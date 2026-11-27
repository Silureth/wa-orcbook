# The sprite engine: animations, sprites, screen, text, tables, video

Sources: `W4/play44.dll`, including handlers Ghidra missed (sprite
dispatcher 0x10011EE0, Smacker 0x100109B0, text 0x1001EE00), which were
re-decompiled and checked in the disassembly.
- **[I]** marks inferences.
- "Result" is the value returned to the script.

Builds on [animation-format.md](animation-format.md) and
[graphics-format.md](graphics-format.md).

## Frame order

| when | what |
|---|---|
| every ≥ 10 ms | Smacker poll |
| every 1000/FPS ms | Smacker frame → **animation tick 0x8908** → timers |
| after a frame (or a decoded video frame) | **FlushScreen 0x891C**: render and present |
| every pass | sound service (0x9D09, refills the channel buffers; see [sound.md](sound.md)) |

All messages are synchronous.

**Not handled by any binary:** TextOut 0x88DB, SetFont 0x88DC,
FindAnimation, 0x908B, 0x908C, 0x9283–0x9288. Script calls to them do
nothing.

## Animations (AnimManager, handler 0x100023E0)

**Handles.** A handle is `hi16 << 16 | anim id`; the resource is looked up by
the low 16 bits.
- Script calls pass a plain id (hi16 = 0).
- A sub-animation started by a reference track gets
  `parent.hi16 << 16 | child id`, and its parent is the full parent handle.
- Animation fields: x, y, z (layer offset), pivot, handle, parent,
  suspended, frame counters, scale (%, starts at 100) and the track states.

| function | id | args | behaviour |
|---|---|---|---|
| StartAnimation | 0x88D8 | (handle, x, y, z) | Kills a matching running animation, loads ANIM (missing → result 0), creates it, posts **xAnimationStart 0x1 `{handle, parent ≠ 0}`**, result 1. Id 0 does nothing (result 1). `z` is added to every track's layer |
| StopAnimation | 0x88BA | (handle) | Matches handle 0 = all; otherwise equal hi16 and lo16 = 0, its own id, or its parent's id (so its direct sub-animations too). Sets remaining = 0 and stops sounds (0x9D0B). Removed on the next tick, clearing its sprites (not persistent ones). Result: 1 if anything matched |
| SuspendAnimation | 0x88E3 | (handle, flag) | Same matching. A paused animation does nothing. Sound tracks get 0x9D0C(param, flag) |
| MoveAnimation | 0x88E7 | (handle, dx, dy, dz) | **Relative.** Matches equal hi16 and lo16 = 0 or equal. Moves the animation and its current sprites (0x88EF), recursing into reference tracks (the original recurses with handle `value \| 1`, a quirk) |
| ScaleAnimation | 0x88E8 | (handle, scale %, pivotX, pivotY) | If changed: store, then redraw the current sprites scaled about the pivot. Scripts use pivot (300, 300) |
| GetAnimInfo | 0x88FE | (handle, &x, &y, &z, &scale, &pivX, &pivY, &remaining, &zero) | Exact handle, live animations only (remaining +0x2C ≠ 0, so not stopped). `remaining` is the real frame countdown: scripts' Esc handlers skip an animation only once it differs from its value at the start (0x10001A20). Result 1/0 |
| GetAnimList | 0x8905 | (buf, max, start) | Writes live handles (remaining ≠ 0: a stopped animation drops out at once, before the tick removes it); result = total. wFreePrevPage loops on it until only the music is left (AnimManager handler, case 0x8905) |

**Tick 0x8908:**
1. Post **xAnimationTick 0x9 `{}`** (FreeWalk advances on it).
2. Run the two passes of [animation-format.md](animation-format.md).
   - **Event token:** message id = token, args `(handle, frame)`.
   - **Natural end:** post **xAnimationEnd 0x2 `{handle, parent ≠ 0}`**.
   - **Sprite token:** draws through 0x88D7 with
     `group = handle` (or `handle & 0xFFFF0000` when persistent),
     `layer = track param + z`, position `token xy + animation xy`, pivot
     `pivot − token xy` and scale.

## Sprites (SpriteEngine, dispatcher 0x10011EE0)

**Sprites live in world coordinates** (background pixels); the screen shows
`[scroll, scroll + 640×480]`.

- **Each sprite has:** a rect, bitmap id, group (u32), layer (u16), pixels,
  a format word, a scale and a per-sprite table override.
- **Format word:** `bitmap flags << 8 | method` (0 raw, 4 RLE sprite).
  `(w & 0x7000) == 0x2000` is shading with slot `(w >> 8) & 0xF`;
  `w & 0x8000` is an opaque raw copy.

**Order.** The list is sorted by layer, descending as **unsigned** u16, and
drawn from the head.
- The background sprite (layer 0xFFFF) is always first.
- A new sprite goes after existing ones of the same layer.
- **Layer 0 is the front;** a negative z wraps around to the back.

**Matching:**
- **M(id, g)** = same id, same `g` hi16, and (`s.g` lo16 = 0, or `g` = 0, or
  `s.g == g`); the first match back to front wins.
- **"id, hi16 = 0"** = any group whose high word is 0.

| function | id | args | behaviour |
|---|---|---|---|
| DrawSprite | 0x88D0 | (bmp, group, x, y, layer) | M match: take it over (set group, layer, position; the pixels stay). Otherwise decode BMAP and create it. No result |
| internal | 0x88D7 | (bmp, group, layer, pivX, pivY, X, Y, float scale) | As DrawSprite with scaling about the pivot: `s = clamp(scale, 5, 500)/100`, `l = ceil(pX(1−s)) + X`, `r = floor((w−0.1)s + pX(1−s)) + 1 + X` (likewise t/b). Scale 0.0 keeps the old one. Result: 1 if created, 0 if updated |
| ClearSprite | 0x88D1 | (bmp, group) | Removes every sprite with (bmp 0 or id = bmp) and (group 0, or equal, or group lo16 = 0 with equal hi16). `ClearSprite(id, 0)` removes it from all groups |
| ClearAllSprites | 0x88CF | | everything except the background, persistent sprites too |
| CreateSprite | 0x88E9 | (id, format, w, h, fill) | New raw sprite filled with `fill` at (0, 0), group 0, layer 0. Always creates. `CreateSprite(s, 8192, 640, 480, 191)` makes a shading overlay |
| MoveSprite | 0x88EA | (id, dx, dy, dlayer, scale %) | **Relative**; first "id, hi16 = 0" match; group becomes 0; `scale ≠ 0` rescales from the top left |
| GetSpriteSize | 0x88D5 | (bmp, &w, &h) | From a live sprite, else the BMAP header. Result 1/0 |
| RedrawSprite | 0x8901 | (id, group) | mark dirty |
| RecolorSprite | 0x8904 | (id, slot) | Apply the table's last row to the pixels (RLE: to the local palette). Permanent; not redrawn until RedrawSprite |
| SetShadingTable | 0x88E6 | (slot, STBL id or 0) | redraws the shading sprites of that slot |
| SetTranslationTable | 0x8903 | (slot, ptr to TBL1 in script memory) | |
| RenderSprite2Sprite | 0x8900 | (dst, src, x, y, scale % **as f32**) | src: −1 background, −2 screen, a sprite, or a BMAP. dst: −1 background, or a raw sprite. Used for the save menu's thumbnail (screen at 10.0 into 64×48) and F12 screenshots (screen at 100.0 into 640×480) |
| SaveSprite | 0x8913 | (file, id, offset, &size) | Writes `"SPRT", id, group, format, layer, left, top, w, h` (36 bytes) + raw pixels, **rows bottom-up**, at offset. F12 writes it at 1078 − 36 and then a BMP header and palette in front, so the pixels land at the BMP's 1078 |
| LoadSprite | 0x8912 | (file, offset) | Reads that back. Result: the id |
| TransformSprite | 0x88E5 | (dst, src, float m[6]) | affine resample; unused |

**Internal messages:**

| id | meaning |
|---|---|
| 0x88EF | (bmp, group, dx, dy, dlayer, scale): move an animation sprite |
| 0x8944 | (&x, &y): get the scroll position |
| 0x8945 | (x, y): **the topmost sprite under a world point**. It walks from the front, skips layer-0 sprites, and needs a non-zero pixel. Gives the id, or 0. Mouse clicks use it |
| 0x891D | (l, t, r, b): invalidate (all zero = everything) |
| 0x8947 | get a sprite |
| 0x8948 | add a dirty rect |
| 0x8949 / 0x894A | lock / unlock a pixel buffer (−2 = the screen) |

### Rendering (FlushScreen 0x891C)

The equivalent full-redraw model:
1. Copy the **background** at the scroll position. Index 0 is copied
   literally. Areas outside the background, or the whole screen when there
   is no background, are filled with the default background colour.
2. Draw every sprite in list order, clipped, at `world − scroll`. The pixel
   rules:

| sprite | pixel 0 | pixel 255 | other |
|---|---|---|---|
| raw | skipped | the background pixel underneath (raw sprites are **not drawn** when there is no background) | drawn |
| RLE | skipped | the background pixel (drawn literally when there is no background) | drawn |
| shading | skipped | | remaps the screen through its slot's table (sprite override first) |

- **Scaled sprites** use nearest-neighbour sampling and need a background.
- **These changes don't redraw by themselves** (they show up on the next
  invalidation): SetDefBgColor, RecolorSprite, RenderSprite2Sprite.

## Screen

| function | id | args | behaviour |
|---|---|---|---|
| SetBackground | 0x88CD | (bmp) | **Resets the scroll to (0, 0)** and decodes the bitmap as the background. 0 = none (flat colour). An RLE or flagged bitmap gives a 0xFE-filled buffer of its size. Result: whether it existed |
| SetDefBgColor | 0x88CE | (index) | stored only |
| ScrollScreen | 0x88E4 | (x, y) | **Absolute**, not clamped. Moves the view; everything scrolls (HUD sprites are placed by scripts at `_ScrollX + …`). Also moves the cursor by the delta |
| FlushScreen | 0x891C | | render now |

## Text

- **InitString 0x88D9 (&str, STR id):** STR is a u16 length plus 8-bit
  characters (Windows-1252), turned into a script string.
- **SetTextAlign 0x88DD (h, v):**
  - h: 0 left, 1 centre, 2 right (anything else counts as centre);
  - v: 0 multi-line word wrap, ≠ 0 a single line, cut off.
- **UniSetFont 0x927D (UFI1 id):** load the font into slot 0 (64 slots;
  a font already in another slot is shared) and reset slot 0's colour
  overrides. Result 1, or 0 if the font is missing.
- **UniSetTextDirection 0x9282 (d):** 2 = right to left (mirrors the
  rectangle and swaps the bearings). Never called by the game.
- **0x927E, 0x9280, 0x9281** (a shading table, colour overrides, filling
  other slots) have no symbol names and are never called.
- **UniTextOut 0x927C (sprite, string, l, t, r, b):** draw text into a raw
  sprite; the rect is sprite-local.

  **Target and rectangle:**
  - **Sprite 0** only measures. The rect becomes (l, 0, r, 0x8000), or
    all zero if all four are zero.
  - **A missing sprite:** measure first. If the height h ≠ 0, create a raw
    sprite (r − l) × h (CreateSprite id, 0, w, h, 0). If l or t ≠ 0,
    MoveSprite it by (l, t) and use (0, 0, r − l, h).
  - **An RLE sprite** is not drawn into (result 0).
  - **All zero** means the whole sprite; otherwise the rect is clipped to
    the sprite, and an empty result returns 0.

  **Lines.** For each line, starting with the current font (slot 0, or
  the last `\F` switch):
  1. **Measure:**
     - Glyph advances add up. The line's ink bottom is the largest
       `c + line height`.
     - A space after a non-space records a break point (the width and ink
       before it).
     - `\r` ends the line; `\n` is skipped.
     - A non-space glyph that pushes the width past r − l overflows.
  2. **On overflow:**
     - With a break point and multi-line mode, the line ends at the break.
     - Otherwise it ends before the overflowing character. If that leaves
       width 0, stop and return the height so far.
  3. **Stop** if `y + ink bottom > b` (the result still counts this line).
  4. **Draw:**
     - x starts at l, `(r − w − l) / 2 + l` or `r − w`.
     - Each glyph is drawn at `(x + a, y + line height + c − h)`, clipped to
       the sprite; the pen advances by `w + a + b`.
     - Only index 0 of a glyph is transparent.
  5. **Next line:**
     - Skip spaces, `\r` and `\n` up to where measuring stopped.
     - y grows by the largest line height among the fonts of the characters
       drawn, so an empty line adds nothing.
     - Single-line mode stops after one line.

  **Escapes** (the game's strings use none):
  - `\F<n>\` switches to slot n's font.
  - `\D\…\D\` reverses the run in place, for right-to-left text.
  - `\H1\` … `\H0\` draws nothing but still advances the pen. Measuring
    does not know `\H`, so it counts the marker characters as text.

  **Result:** the bottom of the last line laid out (its ink bottom),
  minus t.
- **Character codes:** fonts are indexed by the 8-bit Windows-1252 code.
  Strings are UTF-16, so the punctuation that Windows-1252 keeps in
  0x80–0x9F (’ … ™ €) is mapped back to its byte. The STR data uses 0x85
  (…) and 0x92 (’). Four strings contain a stray UTF-8 "’" (E2 80 99),
  which comes out as three glyphs, "â€™", as it would have in 1998.

**UFI1 fonts.** 12 fonts: Antiq10b and Antiq160–167 in warcr099,
Betina24/28 in warcr102/104. All are "AMIF1.0" with 255 glyphs (codes
1–255) and depth −3. Play44 also reads "KARF1.0" fonts (1-bit masks or
2-bit alpha), but the game ships none.

```
"AMIF1.0\0"  u16 count  u8 line height  i8 depth  u8 0xFF
count × { u16 code, u8 w, u8 h, i8 a, i8 b, i8 c, u8 pad, u32 size,
          size bytes: method-4 sprite tokens, uncompressed, rows top-down }
then ~2 KB of editor metadata (ignored)
```

- **Glyph colours:** local palettes are `[0, fill, outline]`, e.g.
  Antiq160 is `[0, F2, F6]` and each Antiq16x has its own fill colour.
- **Depth −3:** palette entries 1 and 2 can be overridden per slot
  (0x9280/0x9281), which the game never does.

**FONT** (two resources in warcr102) is unused by the engine.

## Tables (DTAB)

| function | id | args | result |
|---|---|---|---|
| GetTableDimensions | 0x9089 | (table, &cols, &rows) | 1; missing → 0, 0 and result 0 |
| GetTableElement | 0x908A | (table, col, row) | `data[row·cols + col]`; out of range gives **0x44454144 ("DEAD")**; for a missing table nothing is written |

```
"DTAB" u32 2  u32 cols  u32 rows  i32 data[rows][cols]
"TTAB" u32 2  u32 cols  u32 rows  u32 type[rows][cols]
```

The TTAB cell types are informational only: 2 = int, 0 = empty, or a tag
such as 'ANIM' for a resource reference.

## Smacker video

| function | id | args | behaviour |
|---|---|---|---|
| SmackerStart | 0x88F4 | (id, x, y, unused, flags) | File from BOOK.INI `[Smacks] id`. Frames are decoded **into the background buffer** at (x, y), so sprites stay on top and the background is overwritten. Posts **xSmackerStart 0x1E `{id}`**; on failure xSmackerEnd. Flags: bit 1 = use the video's palette, bit 3 = loop (XOR the file flag) |
| SmackerStop | 0x88F5 | (id, 0 = all) | no End event |
| SmackerSuspend | 0x88F6 | (id or 0, flag) | |

- **Events:** each frame posts **xSmackerFrame 0x20 `{id, frame, newPalette}`**,
  and the end posts **xSmackerEnd 0x1F `{id}`**.
- **Pacing:** a video whose frame rate equals FPS advances one frame per
  engine frame; otherwise it keeps its own rate.

## Unknowns

0x8907; TTAB type 66; the FONT fields; the exact rounding in scaled blits;
right-to-left text output (unused).
