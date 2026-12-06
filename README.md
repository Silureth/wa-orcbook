# wa-orcbook

[![license: MIT / Apache-2.0](https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-blue)](#licence)
[![platform: Windows / Linux](https://img.shields.io/badge/platform-Windows%20%2F%20Linux-blue)](https://github.com/Silureth/wa-orcbook/releases/latest)
[![release](https://img.shields.io/github/v/release/Silureth/wa-orcbook)](https://github.com/Silureth/wa-orcbook/releases/latest)
[![CI](https://github.com/Silureth/wa-orcbook/actions/workflows/ci.yml/badge.svg)](https://github.com/Silureth/wa-orcbook/actions/workflows/ci.yml)
[![dependency audit](https://github.com/Silureth/wa-orcbook/actions/workflows/audit.yml/badge.svg)](https://github.com/Silureth/wa-orcbook/actions/workflows/audit.yml)
[![provenance: attested](https://img.shields.io/badge/provenance-attested-brightgreen)](https://github.com/Silureth/wa-orcbook/attestations)
[![VirusTotal: scan reports](https://img.shields.io/badge/VirusTotal-scan%20reports-blue)](https://github.com/Silureth/wa-orcbook/releases/latest#verifying-the-downloads)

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
| 6 | Playable scenes, walking, cutscenes, saves | in progress: `orcbook` plays the game (tested on Linux/WSL and Windows) with mouse, keyboard, sound, cutscenes, text and saves; next: playing through and fixing what breaks, release builds |

## Playing

```sh
cargo run --release -p orcbook -- /path/to/game        # the folder holding BOOK.INI and W4/
```

orcbook opens with a **launcher**, a settings screen in the game's own
look: display (fullscreen or window), window size, sound, which cutscenes
to play (the standard ones, or any other folder of them next to BOOK.INI
or in W4, such as the leak's originals), data fixes, the override pack,
the developers' service menu, and whether to show the launcher at all.
Click a line to change it (right-click steps back), or use the arrow keys;
Enter or PLAY starts the game. The choices are saved to `orcbook.ini` next
to BOOK.INI (plain text; edit it by hand if you like).

### Cutscene sets

The leaked game exists with two sets of cutscene videos: the **original**
1998 ones (18 files, 8–12 fps, some without sound) and the fan
**Cutscenes Remaster** (all 20, cleaned up, with added sound). orcbook
plays both.

- **Standard** in the launcher means the folder BOOK.INI points at,
  `W4\Cut_Scenes`: whichever set you put there.
- To **switch between sets**, give the other one a folder of its own,
  next to it in `W4` (or next to BOOK.INI, or inside `W4\Cut_Scenes`),
  keeping the file names:

  ```text
  W4\Cut_Scenes\            the remastered files (Mix_complete01.smk, …)
  W4\original_Cut_Scenes\   the original files, same names
  ```

  The launcher's Cutscenes line then offers `original_Cut_Scenes` next
  to Standard; `--cutscenes original_Cut_Scenes` does the same from the
  command line. Any folder of `.smk` files with those names works, and
  cutscenes missing from a set (the originals lack 17 and 22) play from
  the standard folder.
- **"Standard (no other set)"** means no second folder was found; if you
  copied one set over the other in `W4\Cut_Scenes`, that set is the only
  one.

Command-line options override the saved settings for one run, and skip
the launcher (`--launcher` shows it anyway, `--no-launcher` never):

```sh
cargo run --release -p orcbook -- .. --window --scale 3
cargo run --release -p orcbook -- .. --service-menu    # the developers' service menu
cargo run --release -p orcbook -- .. --trace trace.txt # log what the engine does, for bug reports
cargo run --release -p orcbook -- .. --cutscenes original_Cut_Scenes  # another cutscene set, e.g. the leak's originals
```

**Windows:** build natively with `cargo build --release -p orcbook`, or
cross-build from Linux/WSL (needs `mingw-w64`):

```sh
rustup target add x86_64-pc-windows-gnu
cargo build --release -p orcbook --target x86_64-pc-windows-gnu
# → target/x86_64-pc-windows-gnu/release/orcbook.exe; run it from the game folder or pass the folder
```

- **Fullscreen or windowed:** as set in the launcher (by default
  fullscreen unless BOOK.INI says `RunInWindow=1`); `--window` /
  `--fullscreen` override. F11 or Alt+Enter toggles.
- **Scaling:** the picture keeps its 4:3 shape, at whole multiples when it
  fits.
- **Data fixes:** a few bugs and unfinished bits in the game data, which
  PlayWin shows too, are corrected: the sound menu's ON/OFF buttons;
  four temporary text-to-speech voice lines on page 8 play silent
  (subtitles stay); and the Load menu shows each save's thumbnail, a
  feature the developers had switched off. `--original-data-bugs` shows
  the data as it is.
- **Quitting:** closing the window asks the game first, as Alt+F4 did; a
  second close within a second quits regardless.
- **Sound:**
  - **Windows and macOS:** the default output device, through cpal.
  - **Linux:** PulseAudio, or PipeWire's PulseAudio service, through a
    pure-Rust client, so building needs no system packages.
  - `--mute` turns sound off.
- **Linux display:** Wayland or X11. The X11 path needs
  `libxkbcommon-x11` at run time; desktops have it.
- **WSLg:** the player finds WSLg's Wayland socket even without
  `/run/user`. It also turns off its own window decorations there, because
  WSLg's compositor crashes on them.

### Override packs (replacing sounds and pictures)

Put replacement files in an `override` folder next to BOOK.INI; the game
data stays untouched. orcbook loads it at start (`--overrides DIR` for
another folder, `--no-overrides` to ignore it) and reports files it can't
use.

```text
override/<container>/wave/<name>.wav   a sound: integer PCM WAV, any rate, mono or stereo
override/<container>/bmap/<name>.png   a picture: an 8-bit indexed PNG keeps the game's
                                       colours exactly; other PNGs are matched to the palette
```

The easiest start is `wa-tool export`, which writes every sound and picture
in this layout with the right names. Edit a file, then copy it with its two
folders into `override/`:

```sh
wa-tool export ../W4 --sounds -o out/audio    # 3,242 sounds + out/audio/index.csv
wa-tool export ../W4/Warcr005 --images -o out/pics
mkdir -p ../override/warcr005/wave && cp out/audio/warcr005/wave/WC05_06.wav ../override/warcr005/wave/
```

For sounds, `index.csv` says where each one is used and who speaks:

| column | what it holds |
|---|---|
| `found_in`, `played_by` | the animation that holds the sound and those that play it (e.g. `C06_TowerGuards_Eye`: Eye on the tower guards) |
| `line_codes`, `subtitles` | the subtitles shown while it plays, with their line codes from the design script |
| `speaker`, `speaker_source` | from the subtitle colour (Thrall's is distinct) and the design script in `Warcraftdocs` (Russian; names translated, the original in `speaker_ru`) |
| `dialogue` | `speaker: line` for each subtitle |

`speaker_source` says how each name was found: `subtitle colour`
(Thrall's subtitles have their own colour, so his lines are certain),
`design script`, `animation name` (an interaction animation is named after
whom Thrall addresses, e.g. `C03_Zuljin_Mouth`), or `same subtitle colour
on this page`. The last two are inferences: where several of a kind talk
(three ogres, two orcs), they may be lumped under one name.

The temporary text-to-speech lines are the four Thrall replies in page 8's
samophlange conversation menu; see `docs/improvements.md`.

See `crates/wa-engine/src/overrides.rs` for the exact rules.

## Layout

- `crates/wa-rsc`: library for reading `.rsc` containers.
- `crates/wa-audio`: ADP1 (IMA ADPCM) decoder and WAV writer.
- `crates/wa-gfx`: palette, LZSS, bitmap/sprite decoding and UFI1 fonts.
- `crates/wa-anim`: animation track programs and a player that mirrors the engine.
- `crates/wa-script`: scripts (with their embedded source), event bindings, disassembler and the VM.
- `crates/wa-engine`: the engine: BOOK.INI, pages, event bus, timers, input, buttons, palette, stage, animations, services.
- `crates/wa-walk`: walk maps and the FreeWalk walker (pathfinding, 8-direction walking, portals).
- `crates/wa-smk`: Smacker video (SMK2/SMK4) and audio decoder for the cutscenes: Bink audio (the remastered set) and Smacker DPCM (the leak's original set).
- `crates/wa-tool`: command-line inspector and extractor.
- `crates/orcbook`: the player: window (winit + softbuffer), input, sound output.
- `assets/`: orcbook's icon ("WA"), drawn by `tools/make_icon.py` (standard Python; rerun it after changing the design).
- `docs/rsc-format.md`: the container format, byte by byte.
- `docs/audio-format.md`: the ADP1 sound format and its quirks.
- `docs/graphics-format.md`: palettes, bitmaps, LZSS, sprites and shading tables.
- `docs/animation-format.md`: animation programs, timing and sprite layering.
- `docs/engine-api.md`: the engine's script functions (translated from the original Russian notes).
- `docs/script-vm.md`: script format, instruction set, VM semantics and events.
- `docs/engine-core.md`, `docs/sprite-engine.md`, `docs/walking.md`: the engine's services (from the original DLLs).
- `docs/smacker.md`: the cutscene video and audio formats.
- `docs/sound.md`: the six sound channels, volume, and how animations and cutscenes feed the mixer.
- `docs/cutscenes.md`: which page plays which cutscene video, and the in-engine close-up pages.
- `docs/improvements.md`: possible improvements beyond the original (voice replacements, 2× art, smoother motion).

## Usage

```sh
cargo build --release
T=target/release/wa-tool

$T verify ../W4                        # parse everything, check every byte is accounted for
$T info   ../W4/Warcr001/Warcr001.rsc   # summary per tag
$T list   ../W4/Warcr001/Warcr001.rsc --tag ANIM
$T symbols ../W4/Warcr125/warcr125.rsc --tag EVNT   # engine built-in names
$T extract ../W4 -o out                # raw payloads (+ .txt for strings)
$T export  ../W4 --sounds -o out/audio # every sound, in the override layout, + index.csv (who says what)
$T export  ../W4 --images -o out/pics  # every bitmap as an indexed PNG, in the override layout
$T sounds  ../W4 -o out                # every sound as 16-bit WAV
$T images  ../W4 -o out                # every bitmap as PNG
$T images  ../W4/Warcr211 --palette ../W4/Warcr001/Warcr001.rsc   # shared sprites need a scene palette
$T anim    ../W4/Warcr001/Warcr001.rsc 0922 --background 1060      # play an animation → frames + anim.png
$T scripts ../W4 -o out/scripts        # original script sources (.c) + listings (.asm) + events.txt
$T boot .. [--service-menu] [--page N] [--seconds S] [--screenshot out.png] [-q]   # headless boot
$T boot .. --service-menu --click 88,160,1 --click 470,420,15 --shot 16 --seconds 24 --screenshot out/end.png   # page 2, walk
$T boot .. --service-menu --click 88,160,1 --move 500,300,15 --key 32,15.5 --seconds 16 --screenshot out/text.png   # hover a hotspot, pause (space)
$T boot .. --seconds 90 --wav out/intro.wav   # record what the game plays (here the intro cutscene)
$T smk ../W4/Cut_Scenes/Mix_complete01.smk --png-every 100 --wav intro.wav     # decode a cutscene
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

## Licence

MIT or Apache-2.0, at your choice: see `LICENSE-MIT` and `LICENSE-APACHE`.
This covers the engine's code only; the game and its data belong to their
owners and are not part of this repository.
