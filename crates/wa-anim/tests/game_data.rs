//! Plays every animation in the real game data when available (`WA_DATA`
//! or `../W4` next to the engine checkout); skipped otherwise.

use std::path::PathBuf;

use wa_anim::Animation;
use wa_rsc::{Archive, Tag};

fn data_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("WA_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../W4"));
    dir.is_dir().then_some(dir)
}

#[test]
fn every_animation_plays_to_the_end_of_its_stream() {
    let Some(dir) = data_dir() else {
        eprintln!("game data not found; skipping");
        return;
    };
    let (mut count, mut with_slack) = (0, Vec::new());
    for sub in std::fs::read_dir(&dir).unwrap().flatten().filter(|d| d.path().is_dir()) {
        for f in std::fs::read_dir(sub.path()).unwrap().flatten() {
            let path = f.path();
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rsc")) {
                continue;
            }
            let a = Archive::open(&path).unwrap();
            for (p, e) in a.walk() {
                if p.last().tag != Tag::ANIM || e.nested.is_some() {
                    continue;
                }
                let anim = Animation::parse(a.bytes(e)).unwrap();
                let used = anim.words_used().unwrap_or_else(|err| panic!("{} {p}: {err}", path.display()));
                if used != anim.stream_len() {
                    with_slack.push(format!("{} {p}: {used} of {} words", path.display(), anim.stream_len()));
                }
                count += 1;
            }
        }
    }
    eprintln!("{count} animations played; with unused trailing words: {with_slack:?}");
    assert_eq!(count, 9_339);
    // A single animation (warcr212 0x80ea) carries 159 words the engine never reads.
    assert_eq!(with_slack.len(), 1);
}
