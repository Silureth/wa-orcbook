//! Corrections for bugs and unfinished parts in the leaked game data
//! itself, which PlayWin shows too (misplaced buttons, placeholder
//! voices). Each one names the resource it fixes (id and name, so it
//! can't touch anything else). `World::fix_data` turns them all off, to
//! see the data exactly as the original engine shows it.

use wa_rsc::Tag;

use wa_script::Vm;

use crate::World;
use crate::sound::Clip;

/// Extra (dx, dy) for an animation as it starts.
///
/// Sound menu, "Display text": `Init_Text_on`/`Init_Text_off` draw the
/// ON/OFF buttons at y 321/319, but the toggles `Text_off_on`/`Text_on_off`
/// draw the new state at y 280 (an older menu layout), so after a click a
/// second ON/OFF pair floated over the music slider. Move the toggles to
/// where the matching Init animation draws the same state. Their other
/// track (the previous state, moved off-screen to y 483) stays off-screen.
pub(crate) fn animation_offset(w: &World, id: u16) -> (i32, i32) {
    let (name, offset) = match id {
        0x76D8 => ("Text_off_on", (0, 321 - 280)),
        0x76D9 => ("Text_on_off", (0, 319 - 280)),
        _ => return (0, 0),
    };
    if w.fix_data && w.libraries.name_of(Tag::ANIM, id as u32) == Some(name) { offset } else { (0, 0) }
}

/// The temporary text-to-speech lines (Thrall's replies in Gazlowe's
/// samophlange menu on page 8; see docs/improvements.md), as (container,
/// sound, seconds to keep). The subtitles still show. `a08_01c` keeps its
/// first 1.5 s (handling sounds, then digital silence until the voice at
/// 1.61 s). A real recording in an override pack takes precedence.
const TTS_LINES: [(&str, &str, f64); 5] =
    [("warcr008", "s01", 0.0), ("warcr008", "s02", 0.0), ("warcr008", "s03", 0.0), ("warcr008", "s04", 0.0), ("warcr008", "a08_01c", 1.5)];

/// Silence a text-to-speech placeholder (keeping its length, so nothing
/// else changes).
pub(crate) fn silence_tts(w: &World, id: u16, clip: &mut Clip) {
    if !w.fix_data {
        return;
    }
    let Some((lib, _)) = w.libraries.find_chunks(Tag::WAVE, id) else { return };
    let container = lib.path.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    let Some(name) = lib.archive.name_of(Tag::WAVE, id) else { return };
    let Some(&(_, _, keep)) = TTS_LINES.iter().find(|(c, n, _)| *c == container && n.eq_ignore_ascii_case(name)) else {
        return;
    };
    let from = ((keep * clip.rate as f64) as usize * clip.channels.max(1) as usize).min(clip.samples.len());
    let mut samples = clip.samples.to_vec();
    samples[from..].fill(0);
    clip.samples = samples.into();
}

/// Native stand-ins for scripts whose compiled code was lost (see
/// `Host::native_script`), by id and name so nothing else matches.
/// Menu_ShootLoad: the Load menu's save thumbnails, which the developers
/// disabled (the code also timed itself, so probably for speed on 1998
/// PCs). Off with the other fixes, giving the original's empty corner.
pub(crate) fn native_script(w: &mut World, vm: &mut Vm, id: u32, argc: i32) -> Option<i32> {
    if !w.fix_data || id != 0x7715 || argc != 1 || w.libraries.name_of(Tag::SCRP, id) != Some("Menu_ShootLoad") {
        return None;
    }
    Some(w.load_save_thumbnail(vm, vm.arg(argc, 0)))
}
