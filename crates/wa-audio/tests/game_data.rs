//! Decodes every sound in the real game data when it is available
//! (`WA_DATA` or `../W4` next to the engine checkout); skipped otherwise.

use std::path::PathBuf;

use wa_rsc::{Archive, Tag};

fn data_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("WA_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../W4"));
    dir.is_dir().then_some(dir)
}

#[test]
fn every_sound_decodes_within_declared_length() {
    let Some(dir) = data_dir() else {
        eprintln!("game data not found; skipping");
        return;
    };
    let (mut top, mut chunked, mut truncated, mut secs) = (0, 0, 0, 0.0);
    for sub in std::fs::read_dir(&dir).unwrap().flatten().filter(|d| d.path().is_dir()) {
        for f in std::fs::read_dir(sub.path()).unwrap().flatten() {
            let path = f.path();
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rsc")) {
                continue;
            }
            let a = Archive::open(&path).unwrap();
            for (p, e) in a.walk() {
                if p.depth() == 0 && p.last().tag == Tag::WAVE {
                    let bytes = a.bytes(e);
                    let h = wa_audio::Header::parse(bytes).unwrap();
                    // The header's length is an upper bound: some sounds were
                    // stored shorter than declared, none longer.
                    assert!(h.stream_len >= bytes.len(), "{} {p}", path.display());
                    truncated += (h.stream_len > bytes.len()) as usize;
                    assert_eq!(h.sample_rate, 22050);
                    secs += wa_audio::decode(bytes).unwrap().duration_secs();
                    top += 1;
                }
                let Some(dir) = &e.nested else { continue };
                let Some(waves) = dir.section(Tag::WAVE) else { continue };
                let mut ids: Vec<u16> = waves.entries.iter().map(|w| w.id).collect();
                ids.dedup();
                for id in ids {
                    let chunks: Vec<&[u8]> =
                        waves.entries.iter().filter(|w| w.id == id).map(|w| a.bytes(w)).collect();
                    let first = wa_audio::Header::parse(chunks[0]).unwrap();
                    let total: usize = chunks.iter().map(|c| c.len()).sum();
                    let sounds = wa_audio::decode_chunked(chunks).unwrap();
                    if sounds.len() == 1 {
                        assert!(first.stream_len >= total, "{} {p} wave {id:#06x}", path.display());
                        truncated += (first.stream_len > total) as usize;
                    }
                    secs += sounds.iter().map(|s| s.duration_secs()).sum::<f64>();
                    chunked += 1;
                }
            }
        }
    }
    eprintln!("{top} standalone + {chunked} chunked sounds ({truncated} shorter than declared), {:.1} minutes", secs / 60.0);
    assert!(top > 0 && chunked > 0);
}
