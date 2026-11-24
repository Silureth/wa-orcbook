//! The animation manager (play44 AnimManager, handler 0x100023E0): running
//! `ANIM` programs, their handles, and what their actions do to the
//! stage and the bus. See `docs/sprite-engine.md`.

use std::sync::Arc;

use wa_anim::{Action, Animation, Player};
use wa_rsc::Tag;
use wa_script::Vm;

use crate::{World, msg};

pub struct Instance {
    /// `hi16 << 16 | animation id`.
    pub handle: u32,
    /// Script start: the high word of the handle; reference track: the
    /// parent's handle.
    pub parent: u32,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub pivot: (i32, i32),
    pub scale: i32,
    pub suspended: bool,
    killed: bool,
    removed: bool,
    pub player: Player,
}

impl Instance {
    /// Still playing: not stopped and not ended. StopAnimation zeroes the
    /// original's remaining-frame count (+0x2C) at once, and GetAnimList
    /// and GetAnimInfo skip such instances even before the tick removes
    /// them (scripts loop on GetAnimList until it drops).
    pub fn live(&self) -> bool {
        !self.killed && !self.removed
    }
}

#[derive(Default)]
pub struct Animations {
    pub list: Vec<Instance>,
}

/// StopAnimation / SuspendAnimation matching.
fn stop_match(i: &Instance, h: u32) -> bool {
    h == 0
        || (h >> 16 == i.handle >> 16
            && (h & 0xFFFF == 0 || h & 0xFFFF == i.handle & 0xFFFF || h & 0xFFFF == i.parent & 0xFFFF))
}

/// MoveAnimation / ScaleAnimation matching.
fn move_match(i: &Instance, h: u32) -> bool {
    h >> 16 == i.handle >> 16 && (h & 0xFFFF == 0 || h & 0xFFFF == i.handle & 0xFFFF)
}

impl World {
    fn load_animation(&self, id: u16) -> Option<Animation> {
        let (lib, entry) = self.libraries.find(Tag::ANIM, id)?;
        let bytes = match &entry.nested {
            // A bundle: its main program has the bundle's own id.
            Some(dir) => {
                let anims = dir.section(Tag::ANIM)?;
                let main = anims.entries.iter().find(|e| e.id == id).or(anims.entries.first())?;
                lib.archive.bytes(main)
            }
            None => lib.archive.bytes(entry),
        };
        Animation::parse(bytes).ok()
    }

    /// StartAnimation core (0x10001360). Returns 0 if the resource is missing.
    pub fn start_animation(&mut self, vm: &mut Vm, handle: u32, x: i32, y: i32, z: i32, parent: u32) -> i32 {
        if handle & 0xFFFF == 0 {
            return 1;
        }
        self.stop_animation(handle);
        let Some(anim) = self.load_animation((handle & 0xFFFF) as u16) else { return 0 };
        let (dx, dy) = crate::fixes::animation_offset(self, (handle & 0xFFFF) as u16);
        self.anims.list.push(Instance {
            handle,
            parent,
            x: x + dx,
            y: y + dy,
            z,
            pivot: (0, 0),
            scale: 100,
            suspended: false,
            killed: false,
            removed: false,
            player: Player::new(Arc::new(anim)),
        });
        self.send(vm, msg::ANIMATION_START, &[handle as i32, (parent != 0) as i32]);
        1
    }

    /// StopAnimation: matching animations are removed on the next tick.
    /// The result is 1 if anything in the list matched, including an
    /// animation already stopped this tick (0x10001750).
    pub fn stop_animation(&mut self, handle: u32) -> i32 {
        let mut any = 0;
        for i in self.anims.list.iter_mut().filter(|i| !i.removed && stop_match(i, handle)) {
            i.killed = true;
            any = 1;
        }
        any
    }

    /// SuspendAnimation: also pauses the channels of its sound tracks
    /// (0x9D0C).
    pub fn suspend_animation(&mut self, handle: u32, on: bool) {
        let mut channels = Vec::new();
        for i in self.anims.list.iter_mut().filter(|i| stop_match(i, handle)) {
            i.suspended = on;
            channels.extend(i.player.sounds().into_iter().map(|(_, param)| param as usize));
        }
        let mut mixer = self.mixer();
        for c in channels {
            mixer.suspend(c, on);
        }
    }

    /// 0x9D0A(wave, channel), sent by animation sound tracks (param =
    /// channel). A missing sound leaves the channel alone.
    pub(crate) fn play_sound(&mut self, wave: u16, channel: u16) {
        match self.wave_clip(wave) {
            Some(clip) => {
                self.log(format!("sound {} on channel {channel}", self.name(Tag::WAVE, wave as u32)));
                self.mixer().play(channel as usize, wave, clip);
            }
            None => self.log(format!("sound {wave:#06x} not found")),
        }
    }

    /// MoveAnimation (relative).
    pub fn move_animation(&mut self, handle: u32, dx: i32, dy: i32, dz: i32) {
        let mut moves = Vec::new();
        for i in self.anims.list.iter_mut().filter(|i| !i.removed && move_match(i, handle)) {
            i.x += dx;
            i.y += dy;
            i.z += dz;
            for (bmp, ..) in i.player.sprites() {
                moves.push((bmp, i.handle));
            }
        }
        for (bmp, group) in moves {
            self.stage.shift(bmp, group, dx, dy, dz);
        }
    }

    /// ScaleAnimation: rescale the current sprites about the pivot.
    pub fn scale_animation(&mut self, handle: u32, scale: i32, px: i32, py: i32) {
        let mut redraw = Vec::new();
        for i in self.anims.list.iter_mut().filter(|i| !i.removed && move_match(i, handle)) {
            if i.scale == scale {
                continue;
            }
            i.scale = scale;
            i.pivot = (px, py);
            for (bmp, tx, ty, param) in i.player.sprites() {
                let layer = (param as i32 + i.z) as u16;
                redraw.push((bmp, i.handle, layer, (tx as i32 + i.x, ty as i32 + i.y), (px - tx as i32, py - ty as i32)));
            }
        }
        for (bmp, group, layer, pos, pivot) in redraw {
            self.stage.draw(bmp, group, layer, pos, pivot, Some(scale as f64), || None);
        }
    }

    /// The animation tick (0x8908): xAnimationTick, then the events pass
    /// for all animations, then the frame pass for all.
    pub fn animation_tick(&mut self, vm: &mut Vm) {
        self.send(vm, msg::ANIMATION_TICK, &[]);

        // Events pass; animations started here join this tick.
        let mut n = 0;
        while n < self.anims.list.len() {
            let inst = &mut self.anims.list[n];
            n += 1;
            // A killed animation is cleaned up even when suspended.
            if inst.removed || (inst.suspended && !inst.killed) {
                continue;
            }
            let (handle, parent) = (inst.handle, inst.parent);
            let actions = if inst.killed {
                inst.removed = true;
                inst.player.stop()
            } else {
                match inst.player.events() {
                    Ok(a) => a,
                    Err(e) => {
                        inst.removed = true;
                        self.log(format!("animation {handle:#x}: {e}"));
                        continue;
                    }
                }
            };
            let (x, y, z) = (inst.x, inst.y, inst.z);
            for a in actions {
                match a {
                    Action::Event { id, frame } => {
                        self.send(vm, id as u32, &[handle as i32, frame as i32]);
                    }
                    Action::StartAnimation { id } => {
                        let child = (handle & 0xFFFF_0000) | id as u32;
                        self.start_animation(vm, child, x, y, z, handle);
                    }
                    Action::Ended => {
                        if let Some(i) = self.anims.list.iter_mut().find(|i| i.handle == handle && !i.removed) {
                            i.removed = true;
                        }
                        self.send(vm, msg::ANIMATION_END, &[handle as i32, (parent != 0) as i32]);
                    }
                    Action::ClearSprite { bitmap } => self.stage.clear(bitmap, handle),
                    // 0x9D0B(wave, 0) when the animation ends or is killed.
                    Action::StopSound { wave } => self.mixer().stop(wave, 0),
                    _ => {}
                }
            }
        }

        // Frame pass. An animation killed during this tick (typically one
        // that restarted itself: StartAnimation on a running handle) is
        // cleaned up here, at its place in the list, so its sprites are
        // gone before the instance that replaced it draws; clearing it on
        // the next tick would remove sprites the new instance has taken
        // over (play44 0x10001D11).
        for n in 0..self.anims.list.len() {
            let inst = &mut self.anims.list[n];
            if inst.removed {
                continue;
            }
            if inst.killed {
                inst.removed = true;
                let handle = inst.handle;
                for a in inst.player.stop() {
                    match a {
                        Action::ClearSprite { bitmap } => self.stage.clear(bitmap, handle),
                        Action::StopSound { wave } => self.mixer().stop(wave, 0),
                        _ => {}
                    }
                }
                continue;
            }
            if inst.suspended {
                continue;
            }
            let (handle, x, y, z, pivot, scale) = (inst.handle, inst.x, inst.y, inst.z, inst.pivot, inst.scale);
            let actions = match inst.player.frame() {
                Ok(a) => a,
                Err(e) => {
                    inst.removed = true;
                    self.log(format!("animation {handle:#x}: {e}"));
                    continue;
                }
            };
            for a in actions {
                match a {
                    Action::DrawSprite { bitmap, x: tx, y: ty, layer, persistent } => {
                        let group = if persistent { handle & 0xFFFF_0000 } else { handle };
                        let layer = (layer as i32 + z) as u16;
                        let px = self.bitmap(bitmap);
                        self.stage.draw(
                            bitmap,
                            group,
                            layer,
                            (tx as i32 + x, ty as i32 + y),
                            (pivot.0 - tx as i32, pivot.1 - ty as i32),
                            Some(scale as f64),
                            || px,
                        );
                    }
                    Action::ClearSprite { bitmap } => self.stage.clear(bitmap, handle),
                    Action::PlaySound { wave, param } => self.play_sound(wave, param),
                    _ => {}
                }
            }
        }
        self.anims.list.retain(|i| !i.removed);
    }
}
