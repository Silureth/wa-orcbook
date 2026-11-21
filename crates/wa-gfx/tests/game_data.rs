//! Decodes every palette and bitmap in the real game data when available
//! (`WA_DATA` or `../W4` next to the engine checkout); skipped otherwise.

use std::path::PathBuf;

use wa_gfx::{Bitmap, Font, Method, Palette, ShadingTable};
use wa_rsc::{Archive, Tag};

fn data_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("WA_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../W4"));
    dir.is_dir().then_some(dir)
}

#[test]
fn every_bitmap_and_palette_decodes() {
    let Some(dir) = data_dir() else {
        eprintln!("game data not found; skipping");
        return;
    };
    let (mut palettes, mut tables, mut fonts, mut counts) = (0, 0, 0, [0usize; 3]);
    for sub in std::fs::read_dir(&dir).unwrap().flatten().filter(|d| d.path().is_dir()) {
        for f in std::fs::read_dir(sub.path()).unwrap().flatten() {
            let path = f.path();
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rsc")) {
                continue;
            }
            let a = Archive::open(&path).unwrap();
            for (p, e) in a.walk() {
                match p.last().tag {
                    Tag::CTBL => {
                        assert_eq!(Palette::parse(a.bytes(e)).unwrap().colors.len(), 256);
                        palettes += 1;
                    }
                    Tag::STBL => {
                        let t = ShadingTable::parse(a.bytes(e)).unwrap();
                        assert_eq!(t.rows(), 1 << t.shift);
                        tables += 1;
                    }
                    Tag::UFI1 => {
                        let f = Font::parse(a.bytes(e)).unwrap_or_else(|err| panic!("{} {p}: {err}", path.display()));
                        assert_eq!((f.len(), f.depth), (255, -3));
                        fonts += 1;
                    }
                    Tag::BMAP => {
                        let bm = Bitmap::decode(a.bytes(e)).unwrap_or_else(|err| panic!("{} {p}: {err}", path.display()));
                        assert_eq!(bm.pixels.len(), bm.width * bm.height);
                        counts[match bm.header.method {
                            Method::Raw => 0,
                            Method::Sprite => 1,
                            Method::Lzss => 2,
                        }] += 1;
                    }
                    _ => {}
                }
            }
        }
    }
    eprintln!("{palettes} palettes, {tables} shading tables, {fonts} fonts; bitmaps: {} raw, {} sprite, {} lzss", counts[0], counts[1], counts[2]);
    assert_eq!(palettes, 380);
    assert_eq!(tables, 197);
    assert_eq!(fonts, 12);
    assert_eq!(counts.iter().sum::<usize>(), 125_189);
}
