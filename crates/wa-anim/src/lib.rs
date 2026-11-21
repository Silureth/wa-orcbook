//! `ANIM` resources: multi-track frame programs, and a player that steps
//! them exactly like the original engine.
//!
//! Reverse-engineered from `Play44.dll`: constructor 0x10001000, tick
//! 0x10001AC0, removal 0x10001850, start 0x10001360. Verified by parsing all
//! 9,339 animations in the game data. See `docs/animation-format.md`.
//!
//! ```text
//! u32 ntracks
//! u32 nframes
//! u32 unknown            ignored by the engine
//! ntracks × { u16 kind, u16 param, u16 persist }
//! u16 stream…            frame-major: each frame, every track whose hold
//!                        counter is 0 reads its next token, in track order
//! ```
//!
//! Tokens: `0xFFFF n` keeps the track's current value for n frames
//! (including this one). Otherwise the token is the track's new value,
//! and sprite tracks follow a non-zero token with `i16 x, i16 y`.

use std::fmt;
use std::sync::Arc;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("animation data truncated")]
    Truncated,
    #[error("animation stream ended before frame {0}")]
    StreamEnded(u32),
}

/// What a track's tokens mean (the `kind` word of its descriptor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    /// Token = event / script id, posted with (animation, frame number).
    Event,
    /// Token = `WAVE` id to play; `param` is passed along (channel?).
    Sound,
    /// Token = id of another animation to start, inheriting this one's
    /// offsets (the docs' "reference track").
    Reference,
    /// Token = `BMAP` id followed by x, y; 0 removes the sprite. `param`
    /// is the drawing layer.
    Sprite,
    /// Unused by the game data; the engine reads one word and ignores it.
    Other(u16),
}

impl From<u16> for TrackKind {
    fn from(v: u16) -> Self {
        match v {
            1 => TrackKind::Event,
            2 => TrackKind::Sound,
            3 => TrackKind::Reference,
            4 => TrackKind::Sprite,
            n => TrackKind::Other(n),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Track {
    pub kind: TrackKind,
    pub param: u16,
    /// A sprite drawn while the animation's remaining-frame countdown
    /// equals this value is drawn in group 0, so it survives the
    /// animation. With `nframes` frames that is frame `nframes + 1 − persist`.
    pub persist: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Animation {
    pub frames: u32,
    pub unknown: u32,
    pub tracks: Vec<Track>,
    stream: Vec<u16>,
}

impl Animation {
    pub fn parse(bytes: &[u8]) -> Result<Animation> {
        let u32_at = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
        let ntracks = u32_at(0).ok_or(Error::Truncated)? as usize;
        let frames = u32_at(4).ok_or(Error::Truncated)?;
        let unknown = u32_at(8).ok_or(Error::Truncated)?;
        let desc_end = 12usize.checked_add(ntracks.checked_mul(6).ok_or(Error::Truncated)?).ok_or(Error::Truncated)?;
        let desc = bytes.get(12..desc_end).ok_or(Error::Truncated)?;
        let tracks = desc
            .as_chunks::<6>()
            .0
            .iter()
            .map(|d| Track {
                kind: u16::from_le_bytes([d[0], d[1]]).into(),
                param: u16::from_le_bytes([d[2], d[3]]),
                persist: u16::from_le_bytes([d[4], d[5]]),
            })
            .collect();
        let stream = bytes[desc_end..].as_chunks::<2>().0.iter().map(|&w| u16::from_le_bytes(w)).collect();
        Ok(Animation { frames, unknown, tracks, stream })
    }

    /// Play the whole animation silently and return how many stream words
    /// it uses (the rest, if any, is never read by the engine).
    pub fn words_used(&self) -> Result<usize> {
        let mut p = Player::new(Arc::new(self.clone()));
        while !p.is_finished() {
            p.tick()?;
        }
        Ok(p.pos)
    }

    pub fn stream_len(&self) -> usize {
        self.stream.len()
    }
}

/// Something the engine does as a result of a tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Post event/script `id`; `frame` is 1-based.
    Event { id: u16, frame: u32 },
    /// Start animation `id` at this animation's offsets.
    StartAnimation { id: u16 },
    PlaySound { wave: u16, param: u16 },
    StopSound { wave: u16 },
    /// Draw (or move) a sprite of this animation. `persistent` sprites are
    /// drawn in group 0 and outlive the animation.
    DrawSprite { bitmap: u16, x: i16, y: i16, layer: u16, persistent: bool },
    ClearSprite { bitmap: u16 },
    /// The animation finished naturally (the engine posts `AnimationEnd`).
    /// Its sprites stay on screen.
    Ended,
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Action::Event { id, frame } => write!(f, "event {id:#06x} (frame {frame})"),
            Action::StartAnimation { id } => write!(f, "start anim {id:#06x}"),
            Action::PlaySound { wave, param } => write!(f, "play wave {wave:#06x} ({param})"),
            Action::StopSound { wave } => write!(f, "stop wave {wave:#06x}"),
            Action::DrawSprite { bitmap, x, y, layer, persistent } => {
                write!(f, "draw {bitmap:#06x} at ({x}, {y}) layer {layer}{}", if persistent { " persistent" } else { "" })
            }
            Action::ClearSprite { bitmap } => write!(f, "clear {bitmap:#06x}"),
            Action::Ended => write!(f, "end"),
        }
    }
}

/// Plays one animation instance. Each engine tick is two passes, and with
/// several animations running the engine does pass 1 for all of them
/// before pass 2 for any: call [`Player::events`] on every player, then
/// [`Player::frame`] on every player. [`Player::tick`] does both for a
/// lone animation.
#[derive(Debug, Clone)]
pub struct Player {
    anim: Arc<Animation>,
    pos: usize,
    remaining: u32,
    hold: Vec<u16>,
    current: Vec<u16>,
    /// Last (x, y) of each sprite track (engine track fields +0xC/+0xE).
    positions: Vec<(i16, i16)>,
    finished: bool,
}

impl Player {
    pub fn new(anim: Arc<Animation>) -> Player {
        let n = anim.tracks.len();
        let remaining = anim.frames + 1;
        Player { anim, pos: 0, remaining, hold: vec![0; n], current: vec![0; n], positions: vec![(0, 0); n], finished: false }
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    pub fn animation(&self) -> &Animation {
        &self.anim
    }

    /// The sprites currently shown by sprite tracks: (bitmap, x, y, layer
    /// param). Used to move or rescale a running animation.
    pub fn sprites(&self) -> Vec<(u16, i16, i16, u16)> {
        self.anim
            .tracks
            .iter()
            .enumerate()
            .filter(|(i, t)| t.kind == TrackKind::Sprite && self.current[*i] != 0)
            .map(|(i, t)| (self.current[i], self.positions[i].0, self.positions[i].1, t.param))
            .collect()
    }

    /// Frames left (the engine's `remaining`).
    pub fn remaining(&self) -> u32 {
        self.remaining
    }

    /// Bitmaps of the sound tracks currently playing (for stop/suspend).
    pub fn sounds(&self) -> Vec<(u16, u16)> {
        self.anim
            .tracks
            .iter()
            .enumerate()
            .filter(|(i, t)| t.kind == TrackKind::Sound && self.current[*i] != 0)
            .map(|(i, t)| (self.current[i], t.param))
            .collect()
    }

    /// 1-based number of the frame the next [`Player::frame`] will show.
    pub fn frame_number(&self) -> u32 {
        self.anim.frames + 2 - self.remaining
    }

    fn word(&self, at: usize) -> Result<u16> {
        self.anim.stream.get(at).copied().ok_or(Error::StreamEnded(self.frame_number()))
    }

    /// Pass 1: end handling, then events and sub-animation starts for the
    /// tokens about to be read. Does not advance the stream.
    pub fn events(&mut self) -> Result<Vec<Action>> {
        let mut out = Vec::new();
        if self.finished {
            return Ok(out);
        }
        if self.remaining == 0 {
            return Ok(self.stop());
        }
        if self.remaining == 1 {
            self.finished = true;
            for (t, &cur) in self.anim.tracks.iter().zip(&self.current) {
                if t.kind == TrackKind::Sound && cur != 0 {
                    out.push(Action::StopSound { wave: cur });
                }
            }
            out.push(Action::Ended);
            return Ok(out);
        }
        let frame = self.frame_number();
        let mut p = self.pos;
        for (i, t) in self.anim.tracks.iter().enumerate() {
            if self.hold[i] != 0 {
                continue;
            }
            let token = self.word(p)?;
            p += 1;
            match (token, t.kind) {
                (0xFFFF, _) => p += 1,
                (id, TrackKind::Event) => out.push(Action::Event { id, frame }),
                (id, TrackKind::Reference) => out.push(Action::StartAnimation { id }),
                (id, TrackKind::Sprite) if id != 0 => p += 2,
                _ => {}
            }
        }
        Ok(out)
    }

    /// Pass 2: advance one frame; sounds and sprites.
    pub fn frame(&mut self) -> Result<Vec<Action>> {
        let mut out = Vec::new();
        if self.finished {
            return Ok(out);
        }
        // The engine decrements the countdown first; the persistence test
        // below uses the decremented value.
        let remaining = self.remaining - 1;
        let mut retired = Vec::new();
        let mut drawn = Vec::new();
        for (i, t) in self.anim.tracks.iter().enumerate() {
            if self.hold[i] != 0 {
                self.hold[i] -= 1;
                continue;
            }
            let token = self.word(self.pos)?;
            self.pos += 1;
            if token == 0xFFFF {
                self.hold[i] = self.word(self.pos)?.wrapping_sub(1);
                self.pos += 1;
                continue;
            }
            match t.kind {
                TrackKind::Sound => out.push(Action::PlaySound { wave: token, param: t.param }),
                TrackKind::Sprite if token == 0 => retired.push(self.current[i]),
                TrackKind::Sprite => {
                    let x = self.word(self.pos)? as i16;
                    let y = self.word(self.pos + 1)? as i16;
                    self.pos += 2;
                    self.positions[i] = (x, y);
                    let old = self.current[i];
                    if old != 0 && old != token {
                        retired.push(old);
                    }
                    drawn.push(token);
                    out.push(Action::DrawSprite {
                        bitmap: token,
                        x,
                        y,
                        layer: t.param,
                        persistent: t.persist as u32 == remaining,
                    });
                }
                _ => {}
            }
            self.current[i] = token;
        }
        self.remaining = remaining;
        retired.sort_unstable();
        retired.dedup();
        for bitmap in retired {
            if bitmap != 0 && !drawn.contains(&bitmap) {
                out.push(Action::ClearSprite { bitmap });
            }
        }
        Ok(out)
    }

    /// Both passes.
    pub fn tick(&mut self) -> Result<Vec<Action>> {
        let mut out = self.events()?;
        out.extend(self.frame()?);
        Ok(out)
    }

    /// Kill the animation (StopAnimation): stop its sounds and clear its sprites.
    pub fn stop(&mut self) -> Vec<Action> {
        self.finished = true;
        let mut out = Vec::new();
        for (t, &cur) in self.anim.tracks.iter().zip(&self.current) {
            match t.kind {
                TrackKind::Sound if cur != 0 => out.push(Action::StopSound { wave: cur }),
                TrackKind::Sprite if cur != 0 => out.push(Action::ClearSprite { bitmap: cur }),
                _ => {}
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(frames: u32, tracks: &[(u16, u16, u16)], stream: &[u16]) -> Vec<u8> {
        let mut v = (tracks.len() as u32).to_le_bytes().to_vec();
        v.extend(frames.to_le_bytes());
        v.extend(0u32.to_le_bytes());
        for &(k, p, s) in tracks {
            for w in [k, p, s] {
                v.extend(w.to_le_bytes());
            }
        }
        for w in stream {
            v.extend(w.to_le_bytes());
        }
        v
    }

    fn run(anim: &Animation) -> Vec<Vec<Action>> {
        let mut p = Player::new(Arc::new(anim.clone()));
        let mut out = Vec::new();
        while !p.is_finished() {
            out.push(p.tick().unwrap());
        }
        out
    }

    #[test]
    fn single_sprite_then_clear() {
        // Like RGB02_Clear: 2 frames, one sprite track; draw, then remove.
        let a = Animation::parse(&build(2, &[(4, 0, 1)], &[0x3ec, 0, 480, 0])).unwrap();
        let ticks = run(&a);
        assert_eq!(ticks[0], [Action::DrawSprite { bitmap: 0x3ec, x: 0, y: 480, layer: 0, persistent: false }]);
        assert_eq!(ticks[1], [Action::ClearSprite { bitmap: 0x3ec }]);
        assert_eq!(ticks[2], [Action::Ended]);
        assert_eq!(a.words_used().unwrap(), 4);
    }

    #[test]
    fn holds_events_and_persistent_last_frame() {
        // Like Init_FadeIn: event track holds 1 frame then fires 0x3f4 on
        // frame 2; sprite track holds for the whole animation.
        let a = Animation::parse(&build(2, &[(1, 0, 2), (4, 0, 2)], &[0xffff, 1, 0xffff, 2, 0x3f4])).unwrap();
        let ticks = run(&a);
        assert_eq!(ticks[0], []);
        assert_eq!(ticks[1], [Action::Event { id: 0x3f4, frame: 2 }]);
        assert_eq!(ticks[2], [Action::Ended]);

        // persist = 1: the sprite drawn on the last frame is persistent.
        let a = Animation::parse(&build(2, &[(4, 3, 1)], &[7, 1, 2, 8, 3, 4])).unwrap();
        let ticks = run(&a);
        assert_eq!(ticks[0], [Action::DrawSprite { bitmap: 7, x: 1, y: 2, layer: 3, persistent: false }]);
        assert_eq!(
            ticks[1],
            [Action::DrawSprite { bitmap: 8, x: 3, y: 4, layer: 3, persistent: true }, Action::ClearSprite { bitmap: 7 }]
        );
    }

    #[test]
    fn events_come_before_frames_and_sounds_stop_at_end() {
        let a = Animation::parse(&build(1, &[(2, 5, 1), (3, 0, 1), (1, 0, 1)], &[0x20, 0x30, 0x40])).unwrap();
        let ticks = run(&a);
        assert_eq!(
            ticks[0],
            [
                Action::StartAnimation { id: 0x30 },
                Action::Event { id: 0x40, frame: 1 },
                Action::PlaySound { wave: 0x20, param: 5 }
            ]
        );
        assert_eq!(ticks[1], [Action::StopSound { wave: 0x20 }, Action::Ended]);
    }

    #[test]
    fn hold_forever_and_stop() {
        let a = Animation::parse(&build(3, &[(4, 0, 0), (2, 0, 3)], &[9, -5i16 as u16, 6, 0xffff, 0xffff])).unwrap();
        let mut p = Player::new(Arc::new(a));
        assert_eq!(p.tick().unwrap(), [Action::DrawSprite { bitmap: 9, x: -5, y: 6, layer: 0, persistent: false }]);
        assert_eq!(p.stop(), [Action::ClearSprite { bitmap: 9 }]);
        assert!(p.is_finished());
    }

    #[test]
    fn truncated_stream_is_an_error() {
        let a = Animation::parse(&build(2, &[(4, 0, 1)], &[5, 0])).unwrap();
        assert_eq!(a.words_used(), Err(Error::StreamEnded(1)));
        assert_eq!(Animation::parse(&[1, 0, 0]), Err(Error::Truncated));
    }
}
