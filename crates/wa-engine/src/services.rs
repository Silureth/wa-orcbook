//! Engine services: the system functions scripts call, by message id.
//! Semantics: `docs/engine-core.md` and `docs/sprite-engine.md`.

use wa_rsc::Tag;
use wa_script::Vm;

use crate::{World, msg};

/// Write an i32 through a native pointer argument (`&var` from a script).
fn write_ptr(vm: &mut Vm, ptr: i32, value: i32) {
    if let Some(a) = Vm::address_of_native(ptr) {
        vm.write_i32(a, value);
    }
}

fn cp1252_to_utf16(bytes: &[u8]) -> Vec<u16> {
    const HIGH: [u16; 32] = [
        0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x8D,
        0x017D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A,
        0x0153, 0x9D, 0x017E, 0x0178,
    ];
    bytes.iter().map(|&b| if (0x80..0xA0).contains(&b) { HIGH[(b - 0x80) as usize] } else { b as u16 }).collect()
}

impl World {
    pub(crate) fn service(&mut self, vm: &mut Vm, id: u32, args: &[i32]) -> Option<i32> {
        let a = |i: usize| args.get(i).copied().unwrap_or(0);
        let r = match id {
            // ---- pages
            0x88C6 => self.load_library(vm, a(0) as u32, a(1)),
            0x88C7 => {
                self.deferred.push_back(a(0) as u32);
                0
            }
            0x88C5 => {
                let (status, _) = self.page_status(a(1) as u32);
                if status == 0 {
                    self.deferred.push_back(a(0) as u32);
                    self.deferred.push_back(a(1) as u32 | 0x10000);
                    a(1)
                } else {
                    self.send(vm, msg::LIB_LOAD_ERROR, &[status as i32, 0]);
                    0
                }
            }
            0x88ED => {
                self.libraries.set_enabled(a(0) as u32, a(1) != 0);
                0
            }

            // ---- timers (intervals in 1/100 s)
            0x88BC => {
                self.timers.start(a(0), a(1), a(2), self.now, false);
                0
            }
            0x88CB => {
                self.timers.start(a(0), a(1), a(2), self.now, true);
                0
            }
            0x88BD => {
                self.timers.stop(a(0));
                0
            }
            0x88EC => {
                self.timers.suspend(a(0), a(1) != 0, self.now);
                0
            }

            // ---- palette
            0x88C8 => {
                let bright = Some((a(1) as u32) & 0xFFFF);
                if a(0) & 0xFFFF == 0 {
                    self.palette.set(None, 1, bright);
                    1
                } else if let Some(p) = self.libraries.bytes(Tag::CTBL, a(0) as u16).and_then(|b| wa_gfx::Palette::parse(b).ok()) {
                    self.palette.set(Some(&p.colors), 0, bright);
                    1
                } else {
                    0
                }
            }
            0x88F0 => {
                let (start, count) = (a(1).max(0) as usize, a(2).max(0) as usize);
                let colors: Option<Vec<[u8; 3]>> = Vm::address_of_native(a(0)).and_then(|p| {
                    let mem = vm.memory().get(p as usize..p as usize + 3 * count)?;
                    Some(mem.as_chunks::<3>().0.to_vec())
                });
                let bright = if a(3) == -1 { None } else { Some(a(3) as u32) };
                self.palette.set(colors.as_deref(), start, bright);
                0
            }
            0x88F1 => {
                if let Some(p) = Vm::address_of_native(a(0)) {
                    let start = a(1).clamp(0, 255) as usize;
                    let count = (a(2).max(0) as usize).min(256 - start);
                    for (i, rgb) in self.palette.master[start..start + count].iter().enumerate() {
                        for (k, &c) in rgb.iter().enumerate() {
                            write_byte_at(vm, p + (3 * i + k) as i32, c);
                        }
                    }
                }
                0
            }
            0x88F2 => {
                let colors = self.libraries.bytes(Tag::CTBL, a(0) as u16).and_then(|b| wa_gfx::Palette::parse(b).ok());
                if let (Some(pal), Some(p)) = (colors, Vm::address_of_native(a(1))) {
                    let n = pal.colors.len() as i32;
                    let start = a(2).clamp(0, (n - 1).max(0));
                    let count = a(3).clamp(0, n - start);
                    for (i, rgb) in pal.colors[start as usize..(start + count) as usize].iter().enumerate() {
                        for (k, &c) in rgb.iter().enumerate() {
                            write_byte_at(vm, p + (3 * i + k) as i32, c);
                        }
                    }
                }
                0
            }

            // ---- cursor
            0x88BE => {
                let old = self.cursor.sprite;
                let (new, hot) = (a(0) as u16, (a(1), a(2)));
                if (new != old || hot != self.cursor.hot) && !self.cursor.hidden && old != 0 && old != new {
                    self.stage.clear(old, 1);
                }
                self.cursor.sprite = new;
                self.cursor.hot = hot;
                if new != 0 && !self.cursor.hidden {
                    self.draw_cursor();
                }
                old as i32
            }
            0x88BF => self.cursor.sprite as i32,
            0x88C0 => {
                if self.cursor.hidden {
                    self.cursor.hidden = false;
                    if self.cursor.sprite != 0 {
                        self.draw_cursor();
                    }
                }
                self.cursor.shown = true;
                self.buttons.hover = 0;
                self.buttons.enabled = true;
                self.update_hover(vm);
                0
            }
            0x88C1 => {
                if !self.cursor.hidden {
                    self.cursor.hidden = true;
                    if self.cursor.sprite != 0 {
                        let (sx, sy) = self.stage.scroll;
                        self.stage.shift(self.cursor.sprite, 1, sx + 640 - self.cursor.pos.0, sy + 480 - self.cursor.pos.1, 0);
                    }
                }
                if self.buttons.hover != 0 {
                    let old = self.buttons.hover;
                    self.send(vm, msg::MOUSE_OUT, &[old as i32]);
                }
                self.buttons.hover = 0;
                self.buttons.enabled = false;
                self.cursor.shown = false;
                0
            }
            0x88CC => {
                write_ptr(vm, a(0), self.cursor.pos.0);
                write_ptr(vm, a(1), self.cursor.pos.1);
                0
            }

            // ---- buttons
            0x88C3 | 0x88C4 => {
                self.buttons.set_active(a(0) as u16, id == 0x88C3);
                self.update_hover(vm);
                0
            }
            0x88FF => {
                let object = self.stage.object_at(a(0), a(1)) as u32;
                self.buttons.hit(a(0), a(1), object) as i32
            }

            // ---- screen and sprites
            0x88CD => {
                let px = if a(0) & 0xFFFF == 0 { None } else { self.bitmap(a(0) as u16) };
                let found = px.is_some() as i32;
                self.stage.set_background(px);
                found
            }
            0x88CE => {
                self.stage.default_color = a(0) as u8;
                0
            }
            0x88E4 => {
                self.stage.scroll = (a(0), a(1));
                0
            }
            0x891C | 0x891D | 0x8901 => 0, // we redraw everything every frame
            0x8900 => self.render_sprite_to_sprite(a(0), a(1), a(2), a(3), f32::from_bits(a(4) as u32)),
            0x8912 => self.load_sprite(vm, args),
            0x8913 => self.save_sprite(vm, args),
            0x88D0 => {
                let px = self.bitmap(a(0) as u16);
                self.stage.draw(a(0) as u16, a(1) as u32, a(4) as u16, (a(2), a(3)), (0, 0), None, || px);
                0
            }
            0x88D1 => {
                self.stage.clear(a(0) as u16, a(1) as u32);
                0
            }
            0x88CF => {
                self.stage.sprites.clear();
                0
            }
            0x88E9 => {
                self.stage.create(a(0) as u16, a(1) as u32, a(2), a(3), a(4) as u8);
                1
            }
            0x88EA => {
                self.stage.move_sprite(a(0) as u16, a(1), a(2), a(3), a(4));
                0
            }
            0x88D5 => {
                let size = self.stage.size_of(a(0) as u16).or_else(|| {
                    if self.overrides.is_some() {
                        return self.bitmap(a(0) as u16).map(|p| (p.width, p.height));
                    }
                    let b = self.libraries.bytes(Tag::BMAP, a(0) as u16)?;
                    let h = wa_gfx::BitmapHeader::parse(b).ok()?;
                    Some((h.width as i32, h.height as i32))
                });
                let (w, h) = size.unwrap_or((0, 0));
                write_ptr(vm, a(1), w);
                write_ptr(vm, a(2), h);
                size.is_some() as i32
            }
            0x88E6 => {
                let slot = a(0) as usize;
                if slot < 16 {
                    self.stage.shading[slot] = if a(1) == 0 {
                        None
                    } else {
                        self.libraries.bytes(Tag::STBL, a(1) as u16).and_then(|b| wa_gfx::ShadingTable::parse(b).ok())
                    };
                }
                0
            }
            0x8945 => self.stage.object_at(a(0), a(1)) as i32,
            0x8944 => {
                write_ptr(vm, a(0), self.stage.scroll.0);
                write_ptr(vm, a(1), self.stage.scroll.1);
                0
            }

            // ---- animations
            0x88D8 => self.start_animation(vm, a(0) as u32, a(1), a(2), a(3), a(0) as u32 & 0xFFFF_0000),
            0x88BA => self.stop_animation(a(0) as u32),
            0x88E3 => {
                self.suspend_animation(a(0) as u32, a(1) != 0);
                0
            }
            0x88E7 => {
                self.move_animation(a(0) as u32, a(1), a(2), a(3));
                0
            }
            0x88E8 => {
                self.scale_animation(a(0) as u32, a(1), a(2), a(3));
                0
            }
            0x88FE => {
                let h = a(0) as u32;
                match self.anims.list.iter().find(|i| i.handle == h && i.live()) {
                    Some(i) => {
                        // The 8th is the remaining-frame countdown (+0x2C); scripts
                        // compare it with its value at the start to tell
                        // whether an animation has advanced (Esc skipping).
                        let vals = [i.x, i.y, i.z, i.scale, i.pivot.0, i.pivot.1, i.player.remaining() as i32, 0];
                        for (k, v) in vals.iter().enumerate() {
                            write_ptr(vm, a(k + 1), *v);
                        }
                        1
                    }
                    None => 0,
                }
            }
            0x8905 => {
                let handles: Vec<i32> = self.anims.list.iter().filter(|i| i.live()).map(|i| i.handle as i32).collect();
                if let Some(p) = Vm::address_of_native(a(0)) {
                    let (max, start) = (a(1).max(0) as usize, a(2).max(0) as usize);
                    for (k, h) in handles.iter().skip(start).take(max).enumerate() {
                        vm.write_i32(p + 4 * k as i32, *h);
                    }
                }
                handles.len() as i32
            }

            // ---- tables
            0x9089 => match self.table(a(0) as u16) {
                Some(t) => {
                    write_ptr(vm, a(1), t.cols as i32);
                    write_ptr(vm, a(2), t.rows as i32);
                    1
                }
                None => {
                    write_ptr(vm, a(1), 0);
                    write_ptr(vm, a(2), 0);
                    0
                }
            },
            0x908A => self.table(a(0) as u16).map_or(0, |t| t.get(a(1), a(2))),

            // ---- strings and text
            0x88D9 => {
                let Some(bytes) = self.libraries.bytes(Tag::STR, a(1) as u16) else { return Some(0) };
                let len = u16::from_le_bytes([bytes[0], bytes.get(1).copied().unwrap_or(0)]) as usize;
                let text = cp1252_to_utf16(bytes.get(2..2 + len).unwrap_or(&[]));
                let n = text.len() as i32;
                if let Some(addr) = Vm::address_of_native(a(0)) {
                    let mut h = vm.read_i32(addr).unwrap_or(0);
                    vm.strings.set(&mut h, text);
                    vm.write_i32(addr, h);
                }
                n
            }
            0x88EB => {
                let text = vm.strings.text(a(0)).unwrap_or_default();
                self.log(format!("DebugTrace: {}", printf(&text, &args[1.min(args.len())..])));
                0
            }
            // ---- sound (SoundExt)
            0x9D0A => {
                self.play_sound(a(0) as u16, a(1) as u16);
                0
            }
            0x9D0B => {
                self.mixer().stop(a(0) as u16, a(1) as usize);
                0
            }
            0x88EE => {
                self.mixer().set_volume(a(0) as usize, a(1));
                0
            }
            0x9D0C => {
                self.mixer().suspend(a(0) as usize, a(1) != 0);
                0
            }
            // The buffer pump (play44 sends it every pass) and the driver query.
            0x9D09 | 0x9D0D => 0,

            0x88DD => {
                self.text.align = a(0);
                self.text.multiline = a(1) == 0;
                1
            }
            0x927C => {
                let text = vm.strings.get(a(1)).map(<[u16]>::to_vec).unwrap_or_default();
                self.uni_text_out(a(0) as u16, &text, (a(2), a(3), a(4), a(5)))
            }
            0x927D => self.uni_set_font(a(0) as u16),
            0x9282 => {
                self.text.direction = a(0);
                1
            }
            msg::KA_GET_INI_STRING => self.ka_get_ini_string(vm, args),

            // ---- misc
            0x88D2 => {
                self.exit = true;
                0
            }
            0x88DF => match a(0) {
                1 => {
                    if let Some(p) = Vm::address_of_native(a(1)) {
                        vm.write_i32(p, 0);
                        vm.write_i32(p + 4, 0);
                    }
                    1
                }
                2 => {
                    write_ptr(vm, a(1), 8);
                    1
                }
                6 => {
                    write_ptr(vm, a(1), 1);
                    1
                }
                _ => 0,
            },
            0x88D3 | 0x88D4 => self.save_or_load(vm, id == 0x88D3, args),

            // ---- FreeWalk
            0x8CA3 => {
                if let Some(m) = self.libraries.bytes(Tag::WMAP, a(0) as u16).and_then(|b| wa_walk::WalkMap::parse(b).ok()) {
                    self.walker.set_map(m);
                }
                0
            }
            0x8CA4 => {
                self.walker.set_anim(a(0), a(1) as u16, a(2), a(3), a(4));
                0
            }
            0x8CA5 => {
                self.walker.set_step_size(a(0), a(1), a(2));
                0
            }
            0x8CA6 => {
                self.walker.set_max_slide(a(0), a(1));
                0
            }
            0x8CA7 => {
                let mut cmds = Vec::new();
                self.walker.finish(&mut cmds);
                self.walker_commands(vm, cmds);
                0
            }
            0x8CA8 => self.walker.scale_at(a(0)),
            0x8CA9 => self.walker.zlayer_at(a(0)),
            0x8CAA => {
                self.walker.set_start_point(a(0), a(1));
                0
            }
            0x8CAB => {
                self.walker.pose = a(0);
                0
            }
            0x8CAC => {
                let mut cmds = Vec::new();
                self.walker.walk_to(a(0), a(1), a(2), a(3), &mut cmds);
                self.walker_commands(vm, cmds);
                0
            }
            0x8CAE => {
                write_ptr(vm, a(0), self.walker.pos.0);
                write_ptr(vm, a(1), self.walker.pos.1);
                write_ptr(vm, a(2), self.walker.pose);
                self.walker.walking as i32
            }
            0x8CAF => self.walker.map.area(a(0), a(1)),
            0x8CB0 => {
                self.walker.suspended = a(0) != 0;
                0
            }
            0x8CB1 => {
                let mut cmds = Vec::new();
                self.walker.skip_to_end(&mut cmds);
                self.walker_commands(vm, cmds);
                0
            }

            // ---- Smacker video
            0x88F4 => self.smacker_start(vm, a(0) as u32, a(1), a(2), a(4)),
            0x88F5 => {
                self.smacker_stop(a(0) as u32);
                0
            }
            0x88F6 => {
                self.smacker_suspend(a(0) as u32, a(1) != 0);
                0
            }
            _ => return None,
        };
        Some(r)
    }

    /// xAnimationTick for the walker: play its next node.
    pub(crate) fn walker_tick(&mut self, vm: &mut Vm) {
        let mut cmds = Vec::new();
        self.walker.tick(&mut cmds);
        self.walker_commands(vm, cmds);
    }

    /// Execute what the walker asks for, as FreeWalk's bus messages.
    fn walker_commands(&mut self, vm: &mut Vm, cmds: Vec<wa_walk::Command>) {
        use wa_walk::Command as C;
        for c in cmds {
            match c {
                C::Start { anim, x, y, z } => {
                    self.start_animation(vm, anim as u32, x, y, z, 0);
                }
                C::Move { anim, dx, dy, dz } => self.move_animation(anim as u32, dx, dy, dz),
                C::Scale { anim, scale, px, py } => self.scale_animation(anim as u32, scale, px, py),
                C::Stop { anim } => {
                    self.stop_animation(anim as u32);
                }
                C::Done { x, y, ax, ay, pose, scale, z } => {
                    self.send(vm, 0x12, &[x, y, ax, ay, pose, scale, z]);
                }
                C::SkipCustom { anim } => {
                    self.send(vm, 0x13, &[anim as i32]);
                }
                C::AreaChanged { area } => {
                    self.send(vm, 0x14, &[area]);
                }
            }
        }
    }

    /// LoadLibrary(page, mode).
    fn load_library(&mut self, vm: &mut Vm, id: u32, mode: i32) -> i32 {
        let (status, _) = self.page_status(id);
        match status {
            0 if mode <= 4 => (self.load_page(vm, id) == 0) as i32,
            0 => {
                self.deferred.push_back(id | 0x10000);
                id as i32
            }
            3 => {
                let disk = self.ini_get("Disks", &id.to_string()).and_then(|v| v.parse().ok()).unwrap_or(1);
                self.send(vm, msg::LIB_LOAD_ERROR, &[3, disk]);
                0
            }
            s => {
                self.send(vm, msg::LIB_LOAD_ERROR, &[s as i32, 0]);
                0
            }
        }
    }

    /// `KAGetIniString(section, key, &result)` from ckauser.dll (not
    /// shipped): reads BOOK.INI and our overrides. The start page uses it
    /// for `[Common] Debug`, which selects the developers' service menu.
    pub(crate) fn ka_get_ini_string(&mut self, vm: &mut Vm, args: &[i32]) -> i32 {
        let text = |id: i32| vm.strings.text(id).unwrap_or_default();
        let (Some(&section), Some(&key), Some(&dest)) = (args.first(), args.get(1), args.get(2)) else { return 0 };
        let value = self.ini_get(&text(section), &text(key)).unwrap_or_default();
        let Some(address) = Vm::address_of_native(dest) else { return 0 };
        let mut handle = vm.read_i32(address).unwrap_or(0);
        vm.strings.set(&mut handle, value.encode_utf16().collect());
        vm.write_i32(address, handle);
        value.encode_utf16().count() as i32
    }

    /// The save directory: BOOK.INI `SaveDir`. Windows absolute paths
    /// (the shipped one points at the developers' D: drive) are mapped
    /// into the game folder from their `W4` component on; a Unix absolute
    /// path is used as it is.
    pub fn save_dir(&self) -> std::path::PathBuf {
        let raw = self.ini_get("Common", "SaveDir").unwrap_or_else(|| "_SAVES".into());
        if raw.starts_with('/') {
            return raw.into();
        }
        let parts: Vec<&str> = raw.split(['\\', '/']).filter(|p| !p.is_empty() && !p.ends_with(':')).collect();
        let from = parts.iter().position(|p| p.eq_ignore_ascii_case("W4")).unwrap_or(0);
        let mut dir = self.book.root.clone();
        for p in &parts[from..] {
            dir.push(p);
        }
        dir
    }

    /// SaveData / LoadData(file, ptr, offset, size) → 1 if all bytes moved.
    fn save_or_load(&mut self, vm: &mut Vm, save: bool, args: &[i32]) -> i32 {
        use std::io::{Read, Seek, SeekFrom, Write};
        let a = |i: usize| args.get(i).copied().unwrap_or(0);
        let Some(name) = vm.strings.text(a(0)) else { return 0 };
        let (Some(ptr), offset, size) = (Vm::address_of_native(a(1)), a(2).max(0) as u64, a(3).max(0) as usize) else {
            return 0;
        };
        let dir = self.save_dir();
        let path = dir.join(&name);
        let result = (|| -> std::io::Result<bool> {
            if save {
                std::fs::create_dir_all(&dir)?;
                let data = vm.memory().get(ptr as usize..ptr as usize + size).unwrap_or(&[]).to_vec();
                let mut f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path)?;
                f.seek(SeekFrom::Start(offset))?;
                f.write_all(&data)?;
                Ok(data.len() == size)
            } else {
                let mut f = std::fs::File::open(&path)?;
                f.seek(SeekFrom::Start(offset))?;
                let mut buf = vec![0; size];
                let n = f.read(&mut buf)?;
                for (i, b) in buf[..n].iter().enumerate() {
                    write_byte_at(vm, ptr + i as i32, *b);
                }
                Ok(n == size)
            }
        })();
        result.unwrap_or(false) as i32
    }
}

fn write_byte_at(vm: &mut Vm, address: i32, value: u8) {
    let word = address & !3;
    let shift = 8 * (address & 3);
    if let Some(old) = vm.read_i32(word) {
        let v = (old as u32 & !(0xFF << shift)) | ((value as u32) << shift);
        vm.write_i32(word, v as i32);
    }
}

/// The subset of printf DebugTrace supports: `%d` and `%f` (as int bits).
fn printf(format: &str, args: &[i32]) -> String {
    let mut out = String::new();
    let mut it = args.iter();
    let mut chars = format.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            match chars.next() {
                Some('d') => out.push_str(&it.next().copied().unwrap_or(0).to_string()),
                Some('f') => out.push_str(&f32::from_bits(it.next().copied().unwrap_or(0) as u32).to_string()),
                Some(o) => {
                    out.push('%');
                    out.push(o);
                }
                None => out.push('%'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printf_subset() {
        assert_eq!(printf("x=%d y=%d %%", &[1, -2]), "x=1 y=-2 %%");
    }

    #[test]
    fn byte_writes_keep_neighbours() {
        let mut vm = Vm::new(64, 16);
        vm.write_i32(8, 0x11223344);
        write_byte_at(&mut vm, 9, 0xAA);
        assert_eq!(vm.read_i32(8), Some(0x1122AA44));
    }
}
