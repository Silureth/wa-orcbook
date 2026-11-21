//! Decodes every frame and all audio of every cutscene in the game folder
//! when available (`../W4/Cut_Scenes`). Slow in debug builds: run with
//! `cargo test --release -p wa-smk`.

use std::path::PathBuf;

#[test]
fn every_cutscene_decodes() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../W4/Cut_Scenes");
    if !dir.is_dir() {
        eprintln!("cutscenes not found; skipping");
        return;
    }
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("smk")))
        .collect();
    files.sort();
    let (mut frames, mut seconds) = (0usize, 0f64);
    for path in &files {
        let data = std::fs::read(path).unwrap();
        let s = std::sync::Arc::new(wa_smk::Smacker::parse(data).unwrap_or_else(|e| panic!("{}: {e}", path.display())));
        let track = s.audio_tracks()[0];
        let mut bink = wa_smk::bink::BinkAudio::new(track.rate, if track.stereo { 2 } else { 1 });
        let mut d = s.decoder();
        while let Some(f) = d.next_frame().unwrap_or_else(|e| panic!("{}: {e}", path.display())) {
            assert!(f.video_bits_left.abs() < 32, "{} frame {}: {} bits left", path.display(), f.index, f.video_bits_left);
            for (_, chunk) in &f.audio {
                let pcm = bink.decode_chunk(chunk).unwrap_or_else(|e| panic!("{} frame {}: {e}", path.display(), f.index));
                let reported = u32::from_le_bytes(chunk[..4].try_into().unwrap()) as usize;
                assert_eq!(pcm.len() * 2, reported, "{} frame {}", path.display(), f.index);
                // A wrong gain would be off by a large factor; a lossy codec
                // may overshoot full scale slightly (max 1.10 in the data).
                assert!(pcm.iter().all(|v| v.abs() <= 1.25), "{} frame {}: level", path.display(), f.index);
                seconds += pcm.len() as f64 / 2.0 / track.rate as f64;
            }
            frames += 1;
        }
    }
    eprintln!("{} cutscenes, {frames} frames, {:.1} minutes of audio", files.len(), seconds / 60.0);
    assert_eq!(files.len(), 20);
}
