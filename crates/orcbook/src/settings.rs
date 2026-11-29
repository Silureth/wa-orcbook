//! The player's settings, kept in `orcbook.ini` next to BOOK.INI. The
//! launcher shows and saves them; command-line flags override them for a
//! single run.

use std::path::{Path, PathBuf};

use wa_engine::Book;

pub const FILE: &str = "orcbook.ini";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub fullscreen: bool,
    /// Window size as a multiple of 640×480.
    pub scale: u32,
    pub sound: bool,
    /// Folder of the cutscenes to play; empty = the BOOK.INI ones.
    pub cutscenes: String,
    /// Correct bugs in the game data (`--original-data-bugs` turns off).
    pub fix_data: bool,
    /// Use the override pack, if there is one.
    pub overrides: bool,
    /// Start in the developers' service menu.
    pub service_menu: bool,
    /// Show the launcher when orcbook starts.
    pub show_launcher: bool,
}

impl Settings {
    /// Defaults: fullscreen unless BOOK.INI says `RunInWindow=1`.
    pub fn defaults(book: &Book) -> Settings {
        let windowed = book.section("Common").and_then(|s| s.get("RunInWindow")).is_some_and(|v| v.trim() != "0");
        Settings {
            fullscreen: !windowed,
            scale: 2,
            sound: true,
            cutscenes: String::new(),
            fix_data: true,
            overrides: true,
            service_menu: false,
            show_launcher: true,
        }
    }

    pub fn path(book: &Book) -> PathBuf {
        book.root.join(FILE)
    }

    /// The defaults, updated from the settings file if there is one.
    /// Unknown keys and bad values are ignored.
    pub fn load(book: &Book) -> Settings {
        let mut s = Settings::defaults(book);
        if let Ok(text) = std::fs::read_to_string(Settings::path(book)) {
            s.apply(&text);
        }
        s
    }

    fn apply(&mut self, text: &str) {
        for line in text.lines() {
            let line = line.trim();
            let Some((key, value)) = line.split_once('=') else { continue };
            if line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
            let flag = match value {
                "1" | "on" | "yes" | "true" => Some(true),
                "0" | "off" | "no" | "false" => Some(false),
                _ => None,
            };
            match (key.as_str(), flag) {
                ("fullscreen", Some(f)) => self.fullscreen = f,
                ("sound", Some(f)) => self.sound = f,
                ("fix_data", Some(f)) => self.fix_data = f,
                ("overrides", Some(f)) => self.overrides = f,
                ("service_menu", Some(f)) => self.service_menu = f,
                ("show_launcher", Some(f)) => self.show_launcher = f,
                ("scale", _) => {
                    if let Ok(n) = value.parse::<u32>() {
                        self.scale = n.clamp(1, 8);
                    }
                }
                ("cutscenes", _) => self.cutscenes = value.to_string(),
                _ => {}
            }
        }
    }

    pub fn to_text(&self) -> String {
        let b = |f: bool| if f { 1 } else { 0 };
        format!(
            "; orcbook settings, written by the launcher. Command-line flags\n\
             ; override them for one run.\n\
             [orcbook]\n\
             fullscreen={}\n\
             scale={}\n\
             sound={}\n\
             ; a folder of cutscenes to play instead of the BOOK.INI ones (empty = those)\n\
             cutscenes={}\n\
             ; correct bugs in the game data (0 = as the original engine shows them)\n\
             fix_data={}\n\
             overrides={}\n\
             service_menu={}\n\
             show_launcher={}\n",
            b(self.fullscreen),
            self.scale,
            b(self.sound),
            self.cutscenes,
            b(self.fix_data),
            b(self.overrides),
            b(self.service_menu),
            b(self.show_launcher),
        )
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        std::fs::write(path, self.to_text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_defaults() {
        let book = Book::parse("[Common]\r\nRunInWindow=1\r\n", PathBuf::from("."));
        let d = Settings::defaults(&book);
        assert!(!d.fullscreen, "RunInWindow=1 means windowed");
        let mut s = d.clone();
        s.scale = 3;
        s.sound = false;
        s.cutscenes = "original_Cut_Scenes".into();
        s.show_launcher = false;
        let mut back = Settings::defaults(&book);
        back.apply(&s.to_text());
        assert_eq!(back, s);
        // Bad values are ignored, comments skipped, case doesn't matter.
        let mut t = Settings::defaults(&book);
        t.apply("; sound=0\nSCALE=99\nsound=maybe\nFullscreen=on\n");
        assert_eq!((t.scale, t.sound, t.fullscreen), (8, true, true));
    }
}
