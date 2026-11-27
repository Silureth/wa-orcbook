# Possible improvements

Ideas beyond a faithful reimplementation. None of them is started. Each must be
optional, and the original data must stay untouched: improvements come
from separate files that the engine loads in place of a resource.

They share one engine feature, so that comes first.

## 0. Override packs (the shared base) — done

Built: see the README's "Override packs" section and
`crates/wa-engine/src/overrides.rs`. The layout ended up as
`override/<container>/{wave,bmap}/<name>.{wav,png}`, with `0x<id>` for
unnamed or ambiguous names, and `wa-tool export` writes it. The plan as
first written:

An override folder next to the game data, for example
`override/<container>/<TAG>/<name>.<ext>`:

- `WAVE/a01_01.wav` replaces the sound named `a01_01`;
- `BMAP/TA10009.png` replaces that bitmap (item 7).

Names come from the containers' symbol tables, so every resource already
has one (`wa-tool symbols`). The engine checks the folder when it loads
a resource and falls back to the original. Packs are kept outside the
repo, like the game data.

Effort: small (a lookup in `Libraries` plus WAV/PNG decoding).

## 1. Find and replace the robot voices (items 5 and 6)

Some voice lines are temporary text-to-speech recordings that were never
re-recorded. **Found (confirmed by listening):** they are
Thrall's replies in Gazlowe's "S" conversation menu on page 8 (the
samophlange talk, `onwConvMenuItemSelect` items 601–604):

| item | animation | sound file | line |
|---|---|---|---|
| 601 | `MenuS01` | `warcr008/wave/s01.wav` | I think I'll just sit here and look stupid. |
| 602 | `MenuS02` | `warcr008/wave/s02.wav` | Are you talking to me? |
| 603 | `MenuS03` | `warcr008/wave/s03.wav` | I've got your samophlange right here, shorty. |
| 604 | `A01NC_From07_cont` | `warcr008/wave/a08_01c.wav` | Is this what you want? (the voice starts at 1.4 s; before it, quiet handling sounds) |

`s04.wav` is the same "Is this what you want?" on its own; its animation
`MenuS04` is not used by any script. These are the only `Menu…`
animations, the only sounds named `s…` and the only sounds with
menu-string subtitles in the game, so this is the whole set.

How they were found: not by acoustics. A ranking by flat or held pitch,
format, bandwidth or DC offset put ordinary recordings on top (checked by listening). The giveaway was structural: menu-entry subtitles and `Menu…`
animations instead of the design script's line codes, i.e. lines added
late. (Afterwards, the four do share a fingerprint against Thrall's own
lines: almost no energy below 300 Hz, strong 300–2500 Hz; but shouts and
echo effects look the same.)

**Silenced by default:** orcbook plays
these four lines silent, subtitles still shown, as one of its data fixes
(`crates/wa-engine/src/fixes.rs`; `a08_01c` keeps its first 1.5 s of
handling sounds). `--original-data-bugs` brings the robot voices back.
Rebuilding them from the actor's other recordings isn't practical: he
never says these sentences, and splicing single words would need speech
recognition and sound unnatural.

**Replacing them with real recordings** (an override pack wins over the
silencing): put a WAV under the same name in `override/warcr008/wave/`
(for `a08_01c`, keep its first 1.5 s). Options:

- modern TTS with a matching character voice, or a voice actor reading
  the subtitle text;
- cloning the original actors' voices from their real lines in the game
  would sound closest, but it imitates real people's voices without
  their consent. Better avoided, or only with permission.

The lip-sync animations are timed to the original line length. A
replacement should be about as long, or the mouth stops early or runs on.

## 2. Upscaled graphics, 2× (item 7)

Possible, but it's the largest of these.

**Making the pack** (offline, a script around an image upscaler, for
example a ComfyUI workflow with an ESRGAN-type model for hand-drawn art):

1. `wa-tool images` already decodes every bitmap (125,189) to PNG, with
   transparency.
2. Upscale each one 2×, separately for backgrounds and for sprites
   (characters need a model that keeps outlines clean).
3. Keep the transparency mask exact: upscale it with nearest-neighbour,
   not with the model, or sprites get fringes.
4. Write the results as an override pack.

**What the engine needs:**

- **A full-colour renderer.** The game draws in 256-colour palette
  indices. Shadows and lighting remap those indices through shading
  tables, and palette fades change the colours. Upscaled art is full
  colour, so the engine needs a second, full-colour compositor that does
  shading and fades as colour maths. This is most of the work.
- **A 1280×960 screen**, with everything else unchanged: scripts,
  hotspots, walk maps and sprite positions stay in 640×480 coordinates
  and are scaled at draw time only. Game logic is unaffected.
- **A fallback:** any bitmap without an upscaled version is drawn 2× with
  plain pixel scaling, so a partial pack still works.

**Risks:**

- AI upscaling invents detail, and consecutive animation frames may get
  different details, so animations can shimmer. This needs a consistent
  model and a check frame by frame.
- Text uses bitmap fonts and stays 1× unless the fonts are redrawn.
- The cutscenes are separate 640×480 videos and would need their own
  upscale.

Effort: weeks. The renderer is engine work; the pack is mostly compute
time plus manual checking.

## 3. Higher frame rate (item 8)

The game runs at 8 frames per second (`FPS=8` in BOOK.INI). Every
animation is hand-drawn for that rate, and lip-sync, sound starts and
script events are tied to frame numbers. Raising `FPS` only makes
everything faster and the voices go out of sync. Smoother motion has to
come from **in-between frames**. Logic keeps running at 8 fps, and the
engine shows extra frames in between.

There are two levels:

1. **Interpolated movement** (no new art). Walking, scrolling and
   animations that move a sprite across the screen are position changes.
   The engine can draw those at the display's rate (60 Hz) by
   interpolating positions between ticks. The drawn frames stay the same,
   but the motion glides. This is independent of item 7, and small.
2. **Generated in-between frames.** A frame interpolation model (RIFE or
   FILM type) creates a frame between each pair of animation frames, for
   16 fps. This fits naturally into the same offline pipeline as item 7:
   extract, upscale, interpolate, write the pack. The engine shows the
   in-between bitmap on the half tick.
   - Characters are built from several sprites (body plus mouth, for
     instance), and those must be interpolated as one picture or they
     drift apart.
   - Mouth frames for lip-sync should not be interpolated (a half-open
     mouth between two phonemes looks wrong).
   - Hand-drawn animation often holds or snaps poses on purpose;
     interpolation smooths that away. Some animations should be excluded.
   - The pack doubles in size.

**So, can it be done together with item 7?** The pipeline, yes: one
script can upscale and interpolate in the same pass, and the full-colour
renderer from item 7 is needed anyway (interpolated frames are full
colour). But it's still extra work on top: the in-between scheduling in
the engine, the per-animation exclusions, and the checking. Level 1
(interpolated movement) gets much of the smoothness for little cost and
can come first.

## Suggested order

1. Override packs (base for everything else).
2. Voice-line finder, then TTS replacements.
3. Interpolated movement.
4. Full-colour renderer, then the 2× pack, then generated in-betweens.
