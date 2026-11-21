# Animations (`ANIM`) and the sprite stage

Taken from Ghidra's decompilation of `W4/Play44.dll` and verified by playing
all 9,339 animations in the data to the end of their streams. Implemented
in `crates/wa-anim`. `wa-tool anim` renders an animation with its
sub-animations.

| Play44.dll | what |
|---|---|
| `0x10001000` | animation constructor (parses the header) |
| `0x10001AC0` | tick: both passes over all running animations |
| `0x10001850` | removal (natural end or kill) |
| `0x10001360` | StartAnimation (also used by reference tracks) |
| `0x10011EE0` | sprite engine message dispatcher (message id − 0x88CD → jump table `0x10012D5C` via byte table `0x10012DD8`) |
| `0x10011FCB` | handler for message `0x88D7` (draw an animation sprite) |
| `0x100147B0`, `0x10014BB0` | sprite creation; insertion sorted by layer |
| `0x10013F30` | frame renderer; `0x10015180` per-sprite blit dispatch |

## Format

```
u32 ntracks
u32 nframes
u32 unknown                   never read by the engine
ntracks × { u16 kind, u16 param, u16 persist }
u16 stream…
```

The stream is **frame-major**: on every frame, each track whose hold
counter is 0 reads its next token, in track order. Tokens:

| token | meaning |
|---|---|
| `0xFFFF n` | hold: keep the current value for n frames (this one included). `0xFFFF 0xFFFF` effectively means forever (unused tracks) |
| anything else | the track's new value; its meaning depends on the kind |

| kind | name | value |
|---|---|---|
| 1 | event | event/script id, posted with (animation id, 1-based frame number). Some match `EVNT` resources; most are small custom codes (0x65…) handled by scripts |
| 2 | sound | `WAVE` id, played (message `0x9D0A`) on SoundExt channel `param`; stopped (`0x9D0B`) when the animation ends. See [sound.md](sound.md) |
| 3 | reference | id of an animation to start at this animation's offsets. It is looked up **first among the bundle's own `ANIM` entries** (273 of 357), then top-level ones |
| 4 | sprite | `BMAP` id followed by `i16 x, i16 y` (top-left corner, y downward). 0 removes the sprite. `param` = layer |

Sprite and sound ids resolve within the animation's bundle (the nested
directory) or, for top-level animations, within the container. This holds
for 99.9% of references.

**Bundles:** a top-level `ANIM` entry flagged nested is a directory holding
the frames (`BMAP`), sounds (`WAVE`, chunked) and programs (`ANIM`) of one
animation. The main program has the bundle's own id; the others are
sub-animations its reference tracks start.

## Timing and lifetime

An animation starts with `remaining = nframes + 1`. Each tick does two
passes over **all** running animations:

1. **Events pass**, which does not advance the stream:
   - if `remaining == 0` (the animation was killed), stop its sounds, clear
     its sprites and remove it;
   - if `remaining == 1` (it is finished), stop its sounds, **leave its
     sprites on screen**, remove it and post the `AnimationEnd` event
     (Arg1 = id, Arg2 = 1 if started by a reference track);
   - otherwise peek at the tokens about to be read: post events (kind 1)
     and start sub-animations (kind 3). New animations join this same tick.
2. **Frame pass**:
   - **Killed animations:** one with `remaining == 0` (killed during this
     tick) is removed and its sprites cleared right here, at its place in
     the list.
   - **Restarts:** an animation that restarts itself (StartAnimation on
     its own handle from one of its events) is therefore cleared before
     its replacement, which sits later in the list, draws its first frame.
     Clearing it on the next tick instead would remove the sprites the
     replacement had taken over: Thrall's body vanished during lip-sync.
   - **Ordering:** in both passes the kill check comes before the
     suspended check.
   - Otherwise: `remaining −= 1`, then read the tokens: play sounds;
     draw or move sprites. A sprite track that changes bitmap or reads 0
   retires its old bitmap, which is cleared unless another track drew that
   same bitmap this frame.

A sprite drawn while `remaining == persist` (after the decrement) goes to
group 0 and survives the animation. That happens on frame `nframes + 1 − persist`.

The engine's frame rate is `FPS=8` in `book.ini`.

## Sprite stage rules

- **Layers:** the sprite list is sorted by **descending** layer and drawn
  from the head, so high layers are at the back and **layer 1 is in front**.
  Equal layers draw in creation order; moving a sprite keeps its place
  unless its layer changes.
- **Position:** screen position = token (x, y) + the animation's offsets
  (from StartAnimation or the parent). The engine also passes a pivot and
  a float scale (default 100%) for `ScaleAnimation`.
- **Shading sprites:** bitmaps with flags `(f & 0x70) == 0x20` (in the
  engine's sprite word, `(flags & 0x7000) == 0x2000`) are drawn through
  shading table slot `f & 0xF` (`STBL`, installed by `SetShadingTable`);
  see [graphics-format.md](graphics-format.md). Character shadows are drawn
  this way.

## Still unknown

- Exactly what an event token posts, beyond the EVNT/script id, and how
  scripts receive it. That's for the script VM.
- The u32 header field the engine ignores. It equals the data size in 958
  of 4,286 top-level animations.
- `warcr212` ANIM 0x80EA carries 159 stream words that are never read.
