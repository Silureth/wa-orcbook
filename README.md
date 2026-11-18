# wa-orcbook

A from-scratch, portable reimplementation of the Animation Magic engine used by
the cancelled 1998 *Warcraft Adventures: Lord of the Clans*, written in Rust.
The goal is to run the original, unmodified data files on modern Windows,
Linux and macOS, in the spirit of ScummVM and OpenMW.

**This repository contains no game data.** You need your own copy of the
game folder; the engine reads its `W4/` directory.

## Status

| step | what | state |
|------|------|-------|
| 1 | `.rsc` container parsing and extraction | ✅ done, all 114 containers verified |
| 2 | Audio (`WAVE` / ADP1) | ✅ done, all 4,695 sounds decode (5.6 hours) |
| 3 | Palettes and bitmaps (`CTBL`, `BMAP`) | ✅ done, all 125,189 bitmaps decode |
| 4 | Animations (`ANIM`) and shading (`STBL`) | ✅ done, all 9,339 animations play; `wa-tool anim` renders them |
| 5 | Script VM (`SCRP`, `EVNT`) | ✅ VM done: all 5,695 scripts decode and run (engine functions still stubbed); original sources exported |
| 6 | Playable scenes, walking, cutscenes, saves | in progress: boots into the game headless; the service menu renders; next: Smacker video, text, walking, sound, a window |

## Layout

- `crates/wa-rsc`: library for reading `.rsc` containers.
- `crates/wa-audio`: ADP1 (IMA ADPCM) decoder and WAV writer.
- `crates/wa-gfx`: palette, LZSS and bitmap/sprite decoding.
- `crates/wa-anim`: animation track programs and a player that mirrors the engine.
- `crates/wa-script`: scripts (with their embedded source), event bindings, disassembler and the VM.
- `crates/wa-engine`: the engine: BOOK.INI, pages, event bus, timers, input, buttons, palette, stage, animations, services.
- `crates/wa-walk`: walk maps (the FreeWalk walker comes next).
- `crates/wa-tool`: command-line inspector and extractor.
- `docs/rsc-format.md`: the container format, byte by byte.
- `docs/audio-format.md`: the ADP1 sound format and its quirks.
- `docs/graphics-format.md`: palettes, bitmaps, LZSS, sprites and shading tables.
- `docs/animation-format.md`: animation programs, timing and sprite layering.
- `docs/engine-api.md`: the engine's script functions (translated from the original Russian notes).
- `docs/script-vm.md`: script format, instruction set, VM semantics and events.
- `docs/engine-core.md`, `docs/sprite-engine.md`, `docs/walking.md`: the engine's services (from the original DLLs).

## Usage

```sh
cargo build --release
T=target/release/wa-tool

$T verify ../W4                        # parse everything, check every byte is accounted for
$T info   ../W4/Warcr001/Warcr001.rsc   # summary per tag
$T list   ../W4/Warcr001/Warcr001.rsc --tag ANIM
$T symbols ../W4/Warcr125/warcr125.rsc --tag EVNT   # engine built-in names
$T extract ../W4 -o out                # raw payloads (+ .txt for strings)
$T sounds  ../W4 -o out                # every sound as 16-bit WAV
$T images  ../W4 -o out                # every bitmap as PNG
$T images  ../W4/Warcr211 --palette ../W4/Warcr001/Warcr001.rsc   # shared sprites need a scene palette
$T anim    ../W4/Warcr001/Warcr001.rsc 0922 --background 1060      # play an animation → frames + anim.png
$T scripts ../W4 -o out/scripts        # original script sources (.c) + listings (.asm) + events.txt
$T boot .. [--service-menu] [--page N] [--seconds S] [--screenshot out.png] [-q]   # headless boot
```

## Tests

`cargo test` runs the unit tests on synthetic containers. When the game's
`W4` folder sits next to this checkout (or `WA_DATA` points to it), it also
checks every real container, decodes every sound, palette, shading table and bitmap, plays every animation, and decodes and runs every script; otherwise those tests are skipped.

## The developers' service menu

Page 99 contains the original developers' launcher: it jumps to any
adventure page, cutscene or game-start point. The game shows it when
`[Common] Debug=1` (read through `KAGetIniString`); `wa-tool boot
--service-menu` turns it on without editing BOOK.INI.
