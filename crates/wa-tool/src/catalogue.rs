//! Who says what: ties each sound to the animations that play it, the
//! subtitles shown while it plays, and the speaker the design script names
//! for that line.
//!
//! - **Animations:** every ANIM program in a container (top-level ones and
//!   those inside bundles) is replayed with wa-anim's player, recording
//!   its sound starts and `__StringNext` events by frame.
//! - **Subtitles:** a page's `TextInfo` table (Warcr099 `on__StringNext`)
//!   lists, per animation id, its subtitle strings in order: the n-th
//!   `__StringNext` event of an animation shows the n-th string. Each
//!   event is paired with the sound playing at that frame.
//! - **Speakers:** subtitle strings are named after the line codes of the
//!   design script (`wa05_02b` = WA05_02B). The Russian design documents
//!   in `Warcraftdocs` name the speaker after each code, in capitals. The
//!   script was written before the game, so treat it as a strong hint.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

use wa_anim::{Action, Animation, Player};
use wa_rsc::{Archive, Tag};

/// What the catalogue knows about one sound.
#[derive(Default, Clone)]
pub struct Line {
    /// Names of the animations that play it.
    pub played_by: BTreeSet<String>,
    /// Line codes (subtitle string names), in order of appearance.
    pub codes: Vec<String>,
    pub subtitles: Vec<String>,
    /// The subtitle font of each line (fonts differ in colour).
    pub fonts: Vec<u16>,
    pub speakers: Vec<String>,
    pub speakers_ru: Vec<String>,
}

/// Column names, in the order [`Line::columns`] returns them.
pub const HEADER: [&str; 8] =
    ["played_by", "line_codes", "subtitles", "subtitle_fonts", "speaker", "speaker_ru", "speaker_source", "dialogue"];

impl Line {
    pub fn columns(&self, source: &str) -> Vec<String> {
        vec![
            self.played_by.iter().cloned().collect::<Vec<_>>().join(" "),
            self.codes.join(" "),
            self.subtitles.join(" / "),
            self.fonts.iter().map(|f| f.to_string()).collect::<Vec<_>>().join(" "),
            dedup(&self.speakers).join(", "),
            dedup(&self.speakers_ru).join(", "),
            source.to_string(),
            self.subtitles
                .iter()
                .zip(&self.speakers)
                .map(|(t, s)| format!("{s}: {t}"))
                .collect::<Vec<_>>()
                .join(" / "),
        ]
    }
}

fn dedup(v: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in v {
        if !s.is_empty() && !out.contains(s) {
            out.push(s.clone());
        }
    }
    out
}

/// Line code → speaker (Russian, as written) from the design documents.
pub fn read_design_speakers(dir: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for doc in ["10PAGES.DOC", "SCRIPT.DOC", "RUSCRIPT.DOC"] {
        let Ok(bytes) = std::fs::read(dir.join(doc)) else { continue };
        let text: Vec<char> = bytes.iter().map(|&b| cp1251(b)).collect();
        let mut i = 0;
        while i < text.len() {
            let Some((len, code)) = code_at(&text, i) else {
                i += 1;
                continue;
            };
            // The speaker: the first run of capitalised Cyrillic words
            // before the next code.
            let mut j = i + len;
            let end = (j + 400).min(text.len());
            let mut speaker = None;
            while j < end && code_at(&text, j).is_none() {
                if let Some(name) = caps_run(&text[j..end]) {
                    speaker = Some(name);
                    break;
                }
                j += 1;
            }
            if let Some(s) = speaker.filter(|s| !not_a_speaker(s)) {
                out.entry(code).or_insert(s);
            }
            i += len;
        }
    }
    out
}

/// A line code at `i`: `W[ACGS]dd_dd`, then optionally a letter and a
/// digit. Returns its length and the code with the letter in Latin: the
/// documents often type it in Cyrillic (`WA08_05В`). A letter counts only
/// when no capital follows it, since speaker names follow codes directly.
fn code_at(t: &[char], i: usize) -> Option<(usize, String)> {
    let s = t.get(i..i + 7)?;
    let ok = s[0] == 'W'
        && "ACGS".contains(s[1])
        && s[2].is_ascii_digit()
        && s[3].is_ascii_digit()
        && s[4] == '_'
        && s[5].is_ascii_digit()
        && s[6].is_ascii_digit();
    if !ok || i > 0 && t[i - 1].is_ascii_alphanumeric() {
        return None;
    }
    let mut code: String = s.iter().collect();
    let capital = |c: Option<&char>| c.is_some_and(|c| c.is_ascii_uppercase() || ('А'..='Я').contains(c) || *c == 'Ё');
    if let Some(letter) = t.get(i + 7).and_then(|&c| latin_letter(c)) {
        let digit = t.get(i + 8).is_some_and(|c| c.is_ascii_digit());
        let after = if digit { i + 9 } else { i + 8 };
        if !capital(t.get(after)) {
            code.push(letter);
            if digit {
                code.push(t[i + 8]);
            }
            return Some((after - i, code));
        }
    }
    Some((7, code))
}

/// A code letter, Latin or its Cyrillic look-alike.
fn latin_letter(c: char) -> Option<char> {
    const LOOKALIKE: [(char, char); 9] =
        [('А', 'A'), ('В', 'B'), ('С', 'C'), ('Е', 'E'), ('Н', 'H'), ('М', 'M'), ('О', 'O'), ('Р', 'P'), ('Т', 'T')];
    if c.is_ascii_uppercase() {
        return Some(c);
    }
    LOOKALIKE.iter().find(|(cy, _)| *cy == c).map(|(_, l)| *l)
}

/// Capitalised Cyrillic words (3+ letters each) at the start of `t`.
fn caps_run(t: &[char]) -> Option<String> {
    let upper = |c: char| ('А'..='Я').contains(&c) || c == 'Ё';
    if !t.first().copied().is_some_and(upper) {
        return None;
    }
    let mut words = Vec::new();
    let mut k = 0;
    loop {
        let start = k;
        while k < t.len() && (upper(t[k]) || t[k] == '-') {
            k += 1;
        }
        if k - start < 3 {
            break;
        }
        words.push(t[start..k].iter().collect::<String>());
        let gap = k;
        while k < t.len() && (t[k] == ' ' || t[k] == ',') && k - gap < 3 {
            k += 1;
        }
        if !t.get(k).copied().is_some_and(upper) {
            break;
        }
    }
    (!words.is_empty()).then(|| words.join(" "))
}

/// Capitalised headings that are stage directions, not people.
fn not_a_speaker(s: &str) -> bool {
    ["СТРАНИЦ", "МОНТАЖ", "ПЕРСПЕКТИВ", "ИГРОВОЙ", "ПЕРЕХОД", "ВЫХОД", "ИЛИ", "КПП", "ДВЕРЬ", "ОТВЕРСТИЕ"]
        .iter()
        .any(|w| s.contains(w))
}

/// English for the speakers the design script names (stage words such as
/// "close-up of" removed). Unknown names stay empty; the Russian is kept
/// in its own column.
pub fn speaker_en(ru: &str) -> String {
    known_speaker(ru).map(|(_, en)| en.to_string()).unwrap_or_default()
}

/// The Russian name as written in the dictionary (without stage words or
/// the first letter of the speech that follows it), or the heading as is.
fn speaker_ru(ru: &str) -> String {
    known_speaker(ru).map(|(r, _)| r.to_string()).unwrap_or_else(|| ru.to_string())
}

fn known_speaker(ru: &str) -> Option<(&'static str, &'static str)> {
    let mut name = ru.trim();
    for stage in ["СНОВА ", "КРУПНЫЙ ПЛАН ", "САМ ", "ГОЛОС "] {
        name = name.trim_start_matches(stage).trim();
    }
    const NAMES: [(&str, &str); 29] = [
        ("ТРЭЛЛ", "Thrall"),
        ("БАШЕННЫЙ ОХРАННИК", "Tower guard"),
        ("УПАВШИЙ ОХРАННИК", "Fallen guard"),
        ("СНЕЖНОЕ СУЩЕСТВО", "Snow beast"),
        ("КАРЛИЦА", "Dwarf woman"),
        ("КАРЛИК ОХРАНЫ", "Dwarf guard"),
        ("КАРЛИК", "Dwarf"),
        ("ГЭЗЛОУ", "Gazlowe"),
        ("ОХРАННИК-АРБАЛЕТЧИК", "Crossbow guard"),
        ("ОХРАННИК БАШНИ", "Tower guard"),
        ("ОХРАНА БАШНИ", "Tower guard"),
        ("ОХРАННИК", "Guard"),
        ("ДУМХАММЕР", "Doomhammer"),
        ("ДРЭКТЕР", "Drek'Thar"),
        ("ОГНЕДЫШАЩИЙ", "Firebreather (pseudo-dragon)"),
        ("СНЕЖНЫЙ ЗВЕРЬ", "Snow beast"),
        ("СОБАКА", "Dog"),
        ("НАЗГРЕЛ", "Nazgrel"),
        ("ГРИФОН", "Gryphon"),
        ("ГРИФ", "Gryphon"),
        ("СВЯЩЕННИК", "Priest Mathers"),
        ("ДЕСВИНГ", "Deathwing"),
        ("ОДНОГЛАЗ", "One-Eye"),
        ("ВОИН КЛАНА ВАРСОНГ", "Warsong warrior"),
        ("БЛЕЙДФИСТ", "Bladefist"),
        ("ВЕНДИГО", "Wendigo"),
        ("ГРУМ", "Grom Hellscream"),
        ("ХЕЛСКРИМ", "Grom Hellscream"),
        ("АЛЕКСТРАЗ", "Alexstrasza"),
    ];
    NAMES.iter().find(|(r, _)| name.starts_with(r)).copied()
}

/// Windows-1251 (Cyrillic) to a char; enough for the design documents.
fn cp1251(b: u8) -> char {
    match b {
        0xC0..=0xFF => char::from_u32(0x410 + (b - 0xC0) as u32).unwrap_or('?'),
        0xA8 => 'Ё',
        0xB8 => 'ё',
        0x00..=0x7F => b as char,
        _ => ' ',
    }
}

/// One container's animations: per sound id, the subtitle events paired
/// with it. `durations` gives each sound's length in seconds.
pub fn container_lines(a: &Archive, durations: &HashMap<u16, f64>) -> HashMap<u16, Line> {
    let named = |tag: Tag, id: u16| a.name_of(tag, id).map(str::to_string).unwrap_or_else(|| format!("0x{id:04x}"));
    let string_next = a.symbols().and_then(|s| s.group(Tag::EVNT)?.symbols.iter().find(|x| x.name == "__StringNext").map(|x| x.id));
    // TextInfo: animation id → (string id) in order.
    let mut texts: HashMap<u16, Vec<(u16, u16)>> = HashMap::new();
    for (p, e) in a.walk() {
        let name = a.name_of(Tag::DTAB, e.id).unwrap_or("");
        if p.last().tag != Tag::DTAB || !name.eq_ignore_ascii_case("TextInfo") && !name.eq_ignore_ascii_case("Txt_info") {
            continue;
        }
        if let Some(t) = wa_engine::tables::Table::parse(a.bytes(e)) {
            for r in 0..t.rows as i32 {
                texts.entry(t.get(0, r) as u16).or_default().push((t.get(1, r) as u16, t.get(2, r) as u16));
            }
        }
    }
    let string = |id: u16| -> Option<(String, String)> {
        let e = a.get(Tag::STR, id)?;
        let b = a.bytes(e);
        let text = wa_rsc::text::decode_cp1252(b.get(2..).unwrap_or(&[]));
        Some((a.name_of(Tag::STR, id)?.to_string(), text.trim_end_matches('\0').trim().to_string()))
    };

    let mut lines: HashMap<u16, Line> = HashMap::new();
    for (anim_id, bytes) in programs(a) {
        let Ok(anim) = Animation::parse(bytes) else { continue };
        let mut player = Player::new(Arc::new(anim));
        let (mut starts, mut events) = (Vec::new(), Vec::new());
        for frame in 0..20_000u32 {
            let Ok(actions) = player.tick() else { break };
            for act in actions {
                match act {
                    Action::PlaySound { wave, .. } => starts.push((frame, wave)),
                    Action::Event { id, .. } if Some(id as u32) == string_next => events.push(frame),
                    _ => {}
                }
            }
            if player.is_finished() {
                break;
            }
        }
        for &(_, wave) in &starts {
            lines.entry(wave).or_default().played_by.insert(named(Tag::ANIM, anim_id));
        }
        let strings = texts.get(&anim_id).cloned().unwrap_or_default();
        for (n, &frame) in events.iter().enumerate() {
            let Some(&(string_id, font)) = strings.get(n) else { continue };
            let Some((code, text)) = string(string_id) else { continue };
            // The sound playing at that frame (8 fps): the latest started
            // one still running, else simply the latest.
            let running = |&(start, wave): &(u32, u16)| {
                (frame - start) as f64 <= durations.get(&wave).copied().unwrap_or(0.0) * 8.0 + 1.0
            };
            let before: Vec<(u32, u16)> = starts.iter().copied().filter(|(s, _)| *s <= frame).collect();
            let Some((_, wave)) = before.iter().rev().copied().find(running).or(before.last().copied()) else { continue };
            let line = lines.entry(wave).or_default();
            line.codes.push(code);
            line.subtitles.push(text);
            line.fonts.push(font);
        }
    }
    lines
}

/// Every ANIM program in the container with the id scripts use for it:
/// top-level ones, and every program inside a bundle.
fn programs(a: &Archive) -> Vec<(u16, &[u8])> {
    let mut out = Vec::new();
    let Some(section) = a.root().section(Tag::ANIM) else { return out };
    for e in &section.entries {
        match &e.nested {
            Some(dir) => {
                if let Some(inner) = dir.section(Tag::ANIM) {
                    out.extend(inner.entries.iter().map(|p| (p.id, a.bytes(p))));
                }
            }
            None => out.push((e.id, a.bytes(e))),
        }
    }
    out
}

/// A non-Thrall line whose speaker isn't known (yet).
pub const OTHER: &str = "someone other than Thrall";

/// Character names in animation names (`C03_Zuljin_Mouth`), and how to
/// write them. An interaction animation is named after whom Thrall
/// addresses, so its non-Thrall lines are that character's.
const ANIM_CHARACTERS: [(&str, &str); 21] = [
    ("zuljin", "Zul'jin"),
    ("gazlowe", "Gazlowe"),
    ("ogre", "Ogre"),
    ("clawhand", "Clawhand"),
    ("captain", "Captain"),
    ("drekthar", "Drek'Thar"),
    ("doomhammer", "Doomhammer"),
    ("alex", "Alexstrasza"),
    ("rend", "Rend"),
    ("king", "King"),
    ("bladefist", "Bladefist"),
    ("nazgrel", "Nazgrel"),
    ("orc1", "Orc 1"),
    ("orc2", "Orc 2"),
    ("orcs", "Orcs"),
    ("dwarf1", "Dwarf 1"),
    ("dwarf2", "Dwarf 2"),
    ("dwarf3", "Dwarf 3"),
    ("gnome1", "Gnome 1"),
    ("gnome2", "Gnome 2"),
    ("guard", "Guard"),
];

/// The one character an animation's name mentions, if exactly one.
fn character_in(anim_names: &BTreeSet<String>) -> Option<&'static str> {
    let mut found = BTreeSet::new();
    for name in anim_names {
        for token in name.split(['_', '(', ')', '#', '-']) {
            let t = token.to_ascii_lowercase();
            // Whole tokens, allowing a plural or a digit-free variant
            // (Guards, Ogre3 → Ogre).
            let bare = t.trim_end_matches(|c: char| c.is_ascii_digit());
            if let Some((_, n)) = ANIM_CHARACTERS
                .iter()
                .find(|(k, _)| t == *k || bare == *k || t.strip_suffix('s') == Some(k))
            {
                found.insert(*n);
            }
        }
    }
    (found.len() == 1).then(|| *found.iter().next().unwrap())
}

/// Name the "someone other than Thrall" lines of one container: by the
/// character the animation's name mentions, then by the name most lines
/// of the same subtitle font on this page have (each non-Thrall character
/// keeps its colour within a page: 18 of 21 checkable groups agree, the
/// other 3 mix guard variants). Sources are added to each sound's.
pub fn name_others(sounds: &mut [(u16, Line, String)]) {
    let add_source = |src: &mut String, s: &str| {
        if !src.contains(s) {
            if !src.is_empty() {
                src.push_str(" + ");
            }
            src.push_str(s);
        }
    };
    for (_, line, src) in sounds.iter_mut() {
        let Some(who) = character_in(&line.played_by) else { continue };
        let mut changed = false;
        for (k, s) in line.speakers.iter_mut().enumerate() {
            if s == OTHER && line.fonts.get(k).is_some_and(|&f| f != THRALL_FONT) {
                *s = who.to_string();
                changed = true;
            }
        }
        if changed {
            add_source(src, "animation name");
        }
    }
    let mut votes: HashMap<u16, HashMap<String, usize>> = HashMap::new();
    for (_, line, _) in sounds.iter() {
        for (s, &f) in line.speakers.iter().zip(&line.fonts) {
            if f != THRALL_FONT && s != OTHER {
                *votes.entry(f).or_default().entry(s.clone()).or_default() += 1;
            }
        }
    }
    let winner = |f: u16| -> Option<String> {
        let v = votes.get(&f)?;
        let total: usize = v.values().sum();
        let (name, n) = v.iter().max_by_key(|(name, n)| (**n, std::cmp::Reverse((*name).clone())))?;
        (*n >= 2 && *n * 3 >= total * 2).then(|| name.clone())
    };
    for (_, line, src) in sounds.iter_mut() {
        let mut changed = false;
        for k in 0..line.speakers.len() {
            let Some(&f) = line.fonts.get(k) else { continue };
            if line.speakers[k] == OTHER
                && let Some(w) = winner(f)
            {
                line.speakers[k] = w;
                changed = true;
            }
        }
        if changed {
            add_source(src, "same subtitle colour on this page");
        }
    }
}

/// Thrall's subtitle font. In lines whose speaker the design script names,
/// font 2 is Thrall 291 times in 293, and other fonts are never Thrall.
const THRALL_FONT: u16 = 2;

/// Fill in each line's speaker; returns where they came from.
///
/// - A subtitled line: its colour tells Thrall (font 2) from anyone else;
///   for anyone else, the design script names the character, if it has
///   the code. The final game's colour wins over the script, which
///   disagrees in a few places.
/// - No subtitle: the design script by the sound's own name, or Thrall for
///   WG (generic response) sounds.
pub fn attach_speakers(line: &mut Line, sound_name: &str, design: &HashMap<String, String>) -> String {
    let mut sources = BTreeSet::new();
    for (code, &font) in line.codes.clone().iter().zip(&line.fonts.clone()) {
        let ru = lookup(design, code);
        let named = ru.map(|r| speaker_en(r)).filter(|e| !e.is_empty());
        let (en, ru_out, source) = if font == THRALL_FONT {
            ("Thrall".to_string(), "ТРЭЛЛ".to_string(), "subtitle colour")
        } else {
            match named.filter(|e| e != "Thrall") {
                Some(e) => (e, speaker_ru(ru.unwrap()), "design script"),
                None => (OTHER.to_string(), ru.map(|r| speaker_ru(r)).unwrap_or_default(), "subtitle colour"),
            }
        };
        line.speakers.push(en);
        line.speakers_ru.push(ru_out);
        sources.insert(source);
    }
    if line.codes.is_empty() {
        if let Some(ru) = lookup(design, sound_name) {
            line.speakers.push(speaker_en(ru));
            line.speakers_ru.push(speaker_ru(ru));
            sources.insert("design script, by sound name");
        } else if sound_name.to_ascii_lowercase().starts_with("wg") {
            // WG sounds are Thrall's generic responses (wStartGeneric).
            line.speakers.push("Thrall".into());
            sources.insert("generic response (WG)");
        }
    }
    sources.into_iter().collect::<Vec<_>>().join(" + ")
}

/// A design-script entry for a code, allowing the game's variants: a
/// missing `W`, a lowercase letter, a trailing digit (`wa05_02c2`,
/// `A05_02b0`), or no letter at all.
fn lookup<'a>(design: &'a HashMap<String, String>, code: &str) -> Option<&'a String> {
    let c = code.to_uppercase();
    let w = if c.starts_with('W') { c.clone() } else { format!("W{c}") };
    let no_digit = w.trim_end_matches(|ch: char| ch.is_ascii_digit()).to_string();
    let no_letter = no_digit.trim_end_matches(|ch: char| ch.is_ascii_alphabetic()).to_string();
    [&c, &w, &no_digit, &no_letter].into_iter().find_map(|k| design.get(k.as_str()))
}

/// Sorted by container then id, for stable output.
pub type Catalogue = BTreeMap<(String, u16), Vec<String>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_speakers() {
        let t: Vec<char> = "xx WA05_02B  ТРЭЛЛ (рычит) WC05_14C2 text WA08_05В\tТРЭЛЛ WA08_06ТРЭЛЛ".chars().collect();
        assert_eq!(code_at(&t, 3), Some((8, "WA05_02B".into())));
        assert_eq!(code_at(&t, 27), Some((9, "WC05_14C2".into())));
        assert_eq!(code_at(&t, 42), Some((8, "WA08_05B".into())), "a Cyrillic letter");
        assert_eq!(code_at(&t, 57), Some((7, "WA08_06".into())), "Т starts the speaker, not a letter");
        assert_eq!(caps_run(&t[13..]), Some("ТРЭЛЛ".into()));
        assert_eq!(speaker_en("КРУПНЫЙ ПЛАН ТРЭЛЛА"), "Thrall");
        assert_eq!(speaker_en("СНОВА КРУПНЫЙ ПЛАН ДРЭКТЕРА"), "Drek'Thar");
        assert_eq!(speaker_en("ГОЛОС ДУМХАММЕРА"), "Doomhammer");
        assert_eq!(speaker_ru("ТРЭЛЛД"), "ТРЭЛЛ", "the speech's first letter is dropped");
        let design: HashMap<String, String> = [("WA05_02B".to_string(), "ОХРАННИК".to_string())].into();
        assert!(lookup(&design, "wa05_02b").is_some());
        assert!(lookup(&design, "A05_02b0").is_some());
        assert!(lookup(&design, "wa05_02b2").is_some());
        assert_eq!(cp1251(0xC0), 'А');
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
        assert_eq!(character_in(&names(&["C03_Zuljin_Mouth"])), Some("Zul'jin"));
        assert_eq!(character_in(&names(&["A06_Guards", "A13N_Ogre3"])), None, "two characters");
        assert_eq!(character_in(&names(&["C08_Engine_Eye"])), None);
        assert_eq!(character_in(&names(&["C10b_Orc1_Mouth_403"])), Some("Orc 1"));
        assert_eq!(cp1251(0xFF), 'я');
    }
}
