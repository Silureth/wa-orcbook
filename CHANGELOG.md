# Changelog

## 1.0.2

- **An icon** ("WA") for `orcbook.exe`, `wa-tool.exe` and the game
  window, and **version information** in the Windows programs (product,
  version, description and copyright, shown in the file's Properties).
- **Security policy** (`SECURITY.md`): report problems privately through
  GitHub's private vulnerability reporting.
- **Dependabot** proposes dependency and GitHub action updates weekly;
  this release includes the first (anyhow, clap and png updated).

## 1.0.1

- **The launcher shows the version** next to its title.
- **Verifiable downloads:** each binary and archive now comes with a
  build provenance attestation (proof that this repository's release
  workflow built it from this tag), the release has a `SHA256SUMS.txt`,
  and the notes link a VirusTotal scan of every download. See "Verifying
  the downloads" below.
- **Dependency audit:** the dependencies are checked against the RustSec
  advisory database on every change and weekly; one dependency moved off
  a version its author had withdrawn.

## 1.0.0

The first release: orcbook plays Warcraft Adventures: Lord of the Clans
on today's Windows and Linux, reading the game's own data files. **No
game data is included**: you need a copy of the game folder (with
`BOOK.INI` and `W4/`). Put `orcbook` there and run it, or pass the
folder: `orcbook path/to/game`.

- **The engine**, reimplemented from scratch: the script VM, sprites and
  animations, walking, text, sound, cutscenes, saving and loading, the
  menus.
- **A launcher** in the game's look: fullscreen or window, window size,
  sound, cutscene set, data fixes, override pack. Saved to `orcbook.ini`
  next to `BOOK.INI`.
- **Both cutscene sets**: the fan Cutscenes Remaster and the leak's
  original videos, with sound. Keep both and switch in the launcher (see
  the README's "Cutscene sets").
- **Data fixes** for bugs in the game data that the original engine
  shows too, each optional (`--original-data-bugs`): the sound menu's
  ON/OFF buttons, four temporary text-to-speech voice lines (silenced,
  subtitles kept), and save thumbnails in the Load menu.
- **Override packs**: replace any sound or picture with your own files,
  without touching the game data. `wa-tool export` writes them in the
  right layout, with an index of who says what in every voice line.
- **Also:** F12 screenshots (a hidden feature of the game), `--trace` for
  bug reports, and `wa-tool` for inspecting and extracting the data.
