//! Corrections for bugs in the leaked game data itself, which PlayWin
//! shows too. Each one names the resource it fixes (id and name, so it
//! can't touch anything else). `World::fix_data` turns them all off, to
//! see the data exactly as the original engine shows it.

use wa_rsc::Tag;

use crate::World;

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
