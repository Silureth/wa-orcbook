//! Smacker cutscenes (play44 handler 0x100109B0). Frames are decoded
//! into the background buffer at (x, y) in world coordinates, so sprites
//! stay on top. See `docs/sprite-engine.md` § Smacker.

use std::sync::Arc;

use wa_script::Vm;
use wa_smk::AudioDecoder;
use wa_smk::{Decoder, Smacker};

use crate::stage::{Pixels, SCREEN_H, SCREEN_W};
use crate::{World, msg};

/// SmackerStart flags.
const FLAG_USE_PALETTE: i32 = 2;
const FLAG_LOOP: i32 = 8;

pub struct Video {
    pub id: u32,
    decoder: Decoder,
    pos: (i32, i32),
    flags: i32,
    /// Advance one frame per engine frame (the video's rate equals FPS);
    /// otherwise follow the video's own rate.
    lockstep: bool,
    started: i64,
    frame_us: u64,
    decoded: u64,
    pub suspended: bool,
    audio: Option<Audio>,
}

/// The video's soundtrack, fed to the mixer: Bink audio in the remastered
/// cutscenes, Smacker DPCM in the original ones.
struct Audio {
    track: usize,
    rate: u32,
    channels: usize,
    decoder: AudioDecoder,
}

impl Audio {
    fn open(smk: &Smacker) -> Option<Audio> {
        let (t, decoder) = smk.soundtrack()?;
        Some(Audio { track: t.index, rate: t.rate, channels: if t.stereo { 2 } else { 1 }, decoder })
    }
}

impl World {
    /// SmackerStart(id, x, y, unused, flags) → 1 if the video opened.
    pub fn smacker_start(&mut self, vm: &mut Vm, id: u32, x: i32, y: i32, flags: i32) -> i32 {
        // Through ini_get, so run-time settings can point a cutscene at
        // another file (an absolute path is used as it is).
        let Some(rel) = self.ini_get("Smacks", &id.to_string()).or_else(|| self.book.smacks().get(&id).cloned()) else {
            return 0;
        };
        let absolute = std::path::Path::new(&rel).is_absolute().then(|| std::path::PathBuf::from(&rel));
        let opened = absolute
            .or_else(|| self.book.resolve(&rel))
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|data| Smacker::parse(data).ok());
        let Some(smk) = opened else {
            self.send(vm, msg::SMACKER_END, &[id as i32]);
            return 0;
        };
        let smk = Arc::new(smk);
        let frame_us = smk.header.frame_duration_us();
        let lockstep = frame_us == (self.frame_period() * 1000) as u64;
        self.videos.retain(|v| v.id != id);
        self.mixer().stream_stop(id);
        let audio = Audio::open(&smk);
        self.videos.push(Video {
            id,
            decoder: smk.decoder(),
            pos: (x, y),
            flags,
            lockstep,
            started: self.now,
            frame_us,
            decoded: 0,
            suspended: false,
            audio,
        });
        self.send(vm, msg::SMACKER_START, &[id as i32]);
        1
    }

    /// SmackerStop(id or 0 = all): no end event.
    pub fn smacker_stop(&mut self, id: u32) {
        self.videos.retain(|v| id != 0 && v.id != id);
        self.mixer().stream_stop(id);
    }

    pub fn smacker_suspend(&mut self, id: u32, on: bool) {
        let now = self.now;
        for v in self.videos.iter_mut().filter(|v| id == 0 || v.id == id) {
            if v.suspended && !on {
                // Resume where it stopped.
                v.started = now - (v.decoded * v.frame_us / 1000) as i64;
            }
            v.suspended = on;
        }
        self.mixer().stream_pause(id, on);
    }

    /// Decode due frames. `engine_frame` is true on an engine frame tick
    /// (lockstep videos advance then); free-running videos follow their
    /// own clock.
    pub(crate) fn poll_videos(&mut self, vm: &mut Vm, engine_frame: bool) {
        let mut i = 0;
        while i < self.videos.len() {
            let v = &self.videos[i];
            let due = !v.suspended
                && if v.lockstep { engine_frame } else { self.now >= v.started + (v.decoded * v.frame_us / 1000) as i64 };
            if !due {
                i += 1;
                continue;
            }
            match self.videos[i].decoder.next_frame() {
                Ok(Some(f)) => {
                    let v = &mut self.videos[i];
                    v.decoded += 1;
                    let (id, pos, flags) = (v.id, v.pos, v.flags);
                    let (w, h) = (v.decoder.smacker().header.width as i32, v.decoder.smacker().header.height as i32);
                    let palette = (f.palette_changed && flags & FLAG_USE_PALETTE != 0).then_some(v.decoder.palette);
                    if let Some(a) = v.audio.as_mut() {
                        let mut mixer = self.sound.lock().unwrap_or_else(|e| e.into_inner());
                        for (_, chunk) in f.audio.iter().filter(|(t, _)| *t == a.track) {
                            if let Ok(pcm) = a.decoder.decode_chunk(chunk) {
                                mixer.stream_push(id, a.rate, a.channels, &pcm);
                            }
                        }
                    }
                    blit(&mut self.stage.background, self.stage.default_color, &self.videos[i].decoder.pixels, w, h, pos);
                    if let Some(p) = palette {
                        self.palette.set(Some(&p), 0, None);
                    }
                    self.send(vm, msg::SMACKER_FRAME, &[id as i32, f.index as i32, f.palette_changed as i32]);
                    i += 1;
                }
                Ok(None) | Err(_) => {
                    let v = &mut self.videos[i];
                    let ring = v.decoder.smacker().header.flags & wa_smk::FLAG_RING_FRAME != 0;
                    if (v.flags & FLAG_LOOP != 0) ^ ring {
                        v.decoder.rewind();
                        if let Some(a) = v.audio.as_mut() {
                            a.decoder.reset();
                        }
                        v.started = self.now;
                        v.decoded = 0;
                        i += 1;
                    } else {
                        let id = v.id;
                        self.videos.remove(i);
                        self.mixer().stream_end(id);
                        self.send(vm, msg::SMACKER_END, &[id as i32]);
                    }
                }
            }
        }
    }
}

/// Copy a decoded picture into the background buffer at world (x, y),
/// creating a screen-sized background if there is none.
fn blit(background: &mut Option<Pixels>, fill: u8, pixels: &[u8], w: i32, h: i32, (x, y): (i32, i32)) {
    let bg = background.get_or_insert_with(|| Pixels::filled(SCREEN_W.max(x + w), SCREEN_H.max(y + h), fill, 0));
    let (bw, bh) = (bg.width, bg.height);
    let data = Arc::make_mut(&mut bg.data);
    for row in 0..h {
        let ty = y + row;
        if !(0..bh).contains(&ty) {
            continue;
        }
        for col in 0..w {
            let tx = x + col;
            if (0..bw).contains(&tx) {
                data[(ty * bw + tx) as usize] = pixels[(row * w + col) as usize];
            }
        }
    }
}
