//! The sound service (SoundExt.dll) and the mixer. See `docs/sound.md`.
//!
//! SoundExt has six channels, each playing at most one sound; starting a
//! sound on a channel replaces what it was playing. Cutscene audio comes
//! from the Smacker player as a separate stream. The mixer runs on the
//! caller's clock: whoever owns the audio output (a device callback, or
//! `wa-tool boot --wav`) pulls frames with [`Mixer::mix`].

use std::collections::VecDeque;
use std::sync::{Arc, MutexGuard};

use wa_rsc::Tag;

use crate::World;

pub const CHANNELS: usize = 6;
/// The channel volume level SoundExt hands the driver (0..=127).
pub const MAX_LEVEL: i32 = 127;
/// Cutscene audio buffered beyond this is dropped (nobody is pulling).
const MAX_STREAM_SECONDS: usize = 10;

/// Decoded sound data.
#[derive(Clone)]
pub struct Clip {
    pub rate: u32,
    pub channels: u16,
    /// Interleaved samples.
    pub samples: Arc<[i16]>,
}

impl Clip {
    fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1) as usize
    }

    /// Left and right of frame `i`.
    fn frame(&self, i: usize) -> (f32, f32) {
        const SCALE: f32 = 1.0 / 32768.0;
        if self.channels >= 2 {
            let k = i * self.channels as usize;
            (self.samples[k] as f32 * SCALE, self.samples[k + 1] as f32 * SCALE)
        } else {
            let s = self.samples[i] as f32 * SCALE;
            (s, s)
        }
    }
}

struct Voice {
    wave: u16,
    clip: Clip,
    /// Position in source frames.
    pos: f64,
}

/// One SoundExt channel.
pub struct Channel {
    voice: Option<Voice>,
    /// Driver volume level 0..=127.
    pub level: i32,
    pub paused: bool,
}

impl Default for Channel {
    fn default() -> Self {
        Channel { voice: None, level: MAX_LEVEL, paused: false }
    }
}

/// Cutscene audio: interleaved floats queued as frames are decoded.
struct Stream {
    id: u32,
    rate: u32,
    channels: usize,
    queue: VecDeque<f32>,
    /// Fractional read position in frames within the queue's front.
    pos: f64,
    paused: bool,
    /// The video ended: drop the stream once drained.
    ended: bool,
}

#[derive(Default)]
pub struct Mixer {
    pub channels: [Channel; CHANNELS],
    streams: Vec<Stream>,
}

/// SetSoundVolume's conversion of hundredths of a decibel to a level:
/// `127 / 2^(−mB / 1000)`, rounded, at most 127. (So 10 dB halves the
/// level; scripts pass `−(100 − volume) × 50`.)
pub fn level_from_millibels(mb: i32) -> i32 {
    let level = (127.0 / 2f64.powf(-mb as f64 * 0.001)).round_ties_even();
    (level as i32).min(MAX_LEVEL)
}

impl Mixer {
    /// 0x9D0A: play `clip` (WAVE `wave`) on `channel`, replacing what it
    /// played. The channel's volume is kept. A pause (0x9D0C) belonged to
    /// the old sound (SoundExt stops that sample and starts a new one), so
    /// the new sound plays: the menu pauses the channels and loading a game
    /// never resumes them.
    pub fn play(&mut self, channel: usize, wave: u16, clip: Clip) {
        if let Some(c) = self.channels.get_mut(channel) {
            c.voice = Some(Voice { wave, clip, pos: 0.0 });
            c.paused = false;
        }
    }

    /// 0x9D0B(wave, channel): stop every channel playing `wave`; with
    /// wave 0, stop `channel` (0 = all channels).
    pub fn stop(&mut self, wave: u16, channel: usize) {
        for (i, c) in self.channels.iter_mut().enumerate() {
            let hit = match &c.voice {
                Some(v) if wave != 0 => v.wave == wave,
                _ if wave != 0 => false,
                _ => channel == 0 || i == channel,
            };
            if hit {
                c.voice = None;
            }
        }
    }

    /// 0x88EE SetSoundVolume(channel, millibels).
    pub fn set_volume(&mut self, channel: usize, millibels: i32) {
        if let Some(c) = self.channels.get_mut(channel) {
            c.level = level_from_millibels(millibels);
        }
    }

    /// 0x9D0C(channel, flag): pause or resume a channel.
    pub fn suspend(&mut self, channel: usize, on: bool) {
        if let Some(c) = self.channels.get_mut(channel) {
            c.paused = on;
        }
    }

    /// The WAVE id a channel is playing.
    pub fn playing(&self, channel: usize) -> Option<u16> {
        self.channels.get(channel)?.voice.as_ref().map(|v| v.wave)
    }

    /// Queue decoded cutscene audio for video `id`.
    pub fn stream_push(&mut self, id: u32, rate: u32, channels: usize, samples: &[f32]) {
        let s = match self.streams.iter().position(|s| s.id == id) {
            Some(i) => &mut self.streams[i],
            None => {
                self.streams.push(Stream {
                    id,
                    rate,
                    channels: channels.max(1),
                    queue: VecDeque::new(),
                    pos: 0.0,
                    paused: false,
                    ended: false,
                });
                self.streams.last_mut().unwrap()
            }
        };
        s.queue.extend(samples);
        let cap = MAX_STREAM_SECONDS * s.rate as usize * s.channels;
        if s.queue.len() > cap {
            let excess = (s.queue.len() - cap) / s.channels * s.channels;
            s.queue.drain(..excess);
        }
    }

    /// The video stopped: drop its audio now.
    pub fn stream_stop(&mut self, id: u32) {
        self.streams.retain(|s| id != 0 && s.id != id);
    }

    /// The video ended by itself: let its audio play out.
    pub fn stream_end(&mut self, id: u32) {
        for s in self.streams.iter_mut().filter(|s| s.id == id) {
            s.ended = true;
        }
    }

    pub fn stream_pause(&mut self, id: u32, on: bool) {
        for s in self.streams.iter_mut().filter(|s| id == 0 || s.id == id) {
            s.paused = on;
        }
    }

    /// Mix into `out` (interleaved stereo at `rate` Hz, overwritten).
    pub fn mix(&mut self, out: &mut [f32], rate: u32) {
        out.fill(0.0);
        let frames = out.len() / 2;
        let rate = rate.max(1) as f64;
        for c in self.channels.iter_mut() {
            let gain = c.level as f32 / MAX_LEVEL as f32;
            if c.paused {
                continue;
            }
            let Some(v) = c.voice.as_mut() else { continue };
            let step = v.clip.rate as f64 / rate;
            let n = v.clip.frames();
            for f in 0..frames {
                let i = v.pos as usize;
                if i >= n {
                    break;
                }
                let t = (v.pos - i as f64) as f32;
                let (l0, r0) = v.clip.frame(i);
                let (l1, r1) = if i + 1 < n { v.clip.frame(i + 1) } else { (l0, r0) };
                out[2 * f] += (l0 + (l1 - l0) * t) * gain;
                out[2 * f + 1] += (r0 + (r1 - r0) * t) * gain;
                v.pos += step;
            }
            if v.pos as usize >= n {
                c.voice = None;
            }
        }
        for s in self.streams.iter_mut().filter(|s| !s.paused) {
            let step = s.rate as f64 / rate;
            let ch = s.channels;
            let frame = |q: &VecDeque<f32>, i: usize| {
                let l = q[i * ch];
                (l, if ch >= 2 { q[i * ch + 1] } else { l })
            };
            for f in 0..frames {
                let avail = s.queue.len() / ch;
                let i = s.pos as usize;
                if i >= avail {
                    break;
                }
                let t = (s.pos - i as f64) as f32;
                let (l0, r0) = frame(&s.queue, i);
                let (l1, r1) = if i + 1 < avail { frame(&s.queue, i + 1) } else { (l0, r0) };
                out[2 * f] += l0 + (l1 - l0) * t;
                out[2 * f + 1] += r0 + (r1 - r0) * t;
                s.pos += step;
            }
            let used = (s.pos as usize).min(s.queue.len() / ch);
            s.queue.drain(..used * ch);
            s.pos -= used as f64;
        }
        self.streams.retain(|s| !(s.ended && s.queue.len() < s.channels));
        for x in out.iter_mut() {
            *x = x.clamp(-1.0, 1.0);
        }
    }
}

/// Headless audio capture: the mixer's output from `origin` (engine ms)
/// on, pulled up to the engine clock after every step.
pub struct Capture {
    pub rate: u32,
    pub origin: i64,
    /// Interleaved stereo.
    pub samples: Vec<f32>,
}

impl Capture {
    pub fn new(rate: u32, origin: i64) -> Capture {
        Capture { rate, origin, samples: Vec::new() }
    }

    pub fn pull(&mut self, world: &World) {
        let want = ((world.now - self.origin).max(0) as u64 * self.rate as u64 / 1000) as usize * 2;
        if want > self.samples.len() {
            let start = self.samples.len();
            self.samples.resize(want, 0.0);
            world.mixer().mix(&mut self.samples[start..], self.rate);
        }
    }
}

impl World {
    pub fn mixer(&self) -> MutexGuard<'_, Mixer> {
        self.sound.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Decode WAVE `id` (all its chunks, inside a bundle).
    pub fn wave_clip(&self, id: u16) -> Option<Clip> {
        if let Some(clip) = self.override_wave(id) {
            return Some(clip);
        }
        let (lib, chunks) = self.libraries.find_chunks(Tag::WAVE, id)?;
        let pcm = match chunks.as_slice() {
            [one] => wa_audio::decode(lib.archive.bytes(one)).ok()?,
            many => wa_audio::decode_chunked(many.iter().map(|e| lib.archive.bytes(e))).ok()?.into_iter().next()?,
        };
        let mut clip = Clip { rate: pcm.sample_rate, channels: pcm.channels, samples: pcm.samples.into() };
        crate::fixes::silence_tts(self, id, &mut clip);
        Some(clip)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(samples: &[i16], rate: u32) -> Clip {
        Clip { rate, channels: 1, samples: samples.into() }
    }

    #[test]
    fn volume_levels_follow_soundext() {
        assert_eq!(level_from_millibels(0), 127);
        assert_eq!(level_from_millibels(-1000), 64); // 63.5 → 64 (ties to even)
        assert_eq!(level_from_millibels(-5000), 4); // volume 0 in the scripts
        assert_eq!(level_from_millibels(500), 127);
    }

    #[test]
    fn plays_replaces_and_stops() {
        let mut m = Mixer::default();
        m.play(0, 7, clip(&[16384; 4], 100));
        m.play(1, 8, clip(&[8192; 4], 100));
        let mut out = [0.0; 4];
        m.mix(&mut out, 100);
        assert_eq!(out, [0.75; 4]);
        // A new sound replaces the channel's old one.
        m.play(0, 9, clip(&[-8192; 4], 100));
        assert_eq!((m.playing(0), m.playing(1)), (Some(9), Some(8)));
        m.stop(8, 0);
        assert_eq!(m.playing(1), None);
        m.stop(0, 0);
        assert_eq!(m.playing(0), None);
    }

    #[test]
    fn sounds_end_and_volume_scales() {
        let mut m = Mixer::default();
        m.set_volume(2, -1000);
        m.play(2, 1, clip(&[16384, 16384], 50));
        // 50 Hz into 100 Hz: two source frames last four output frames.
        let mut out = [0.0; 12];
        m.mix(&mut out, 100);
        let level = 64.0 / 127.0 * 0.5;
        assert!(out[..8].iter().all(|&x| (x - level).abs() < 1e-6), "{out:?}");
        assert_eq!(&out[8..], &[0.0; 4]);
        assert_eq!(m.playing(2), None);
    }

    #[test]
    fn paused_channels_hold_their_place() {
        let mut m = Mixer::default();
        m.play(0, 1, clip(&[100, 200, 300], 10));
        m.suspend(0, true);
        let mut out = [0.0; 2];
        m.mix(&mut out, 10);
        assert_eq!(out, [0.0; 2]);
        m.suspend(0, false);
        m.mix(&mut out, 10);
        assert_eq!(out[0], 100.0 / 32768.0);
    }

    #[test]
    fn a_new_sound_plays_on_a_paused_channel() {
        let mut m = Mixer::default();
        m.play(0, 1, clip(&[100; 4], 10));
        m.suspend(0, true);
        m.play(0, 2, clip(&[200; 4], 10));
        let mut out = [0.0; 2];
        m.mix(&mut out, 10);
        assert_eq!(out[0], 200.0 / 32768.0);
    }

    #[test]
    fn streams_play_out_after_the_video_ends() {
        let mut m = Mixer::default();
        m.stream_push(5, 10, 2, &[0.5, -0.5, 0.25, -0.25]);
        m.stream_end(5);
        let mut out = [0.0; 6];
        m.mix(&mut out, 10);
        assert_eq!(out, [0.5, -0.5, 0.25, -0.25, 0.0, 0.0]);
        assert!(m.streams.is_empty());
    }
}
