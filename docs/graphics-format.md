# Graphics: palettes and bitmaps

Taken from the disassembly of `W4/Play44.dll`, then verified by decoding all
380 palettes and all 125,189 bitmaps in the data and checking a sample
visually. Implemented in `crates/wa-gfx`.

| Play44.dll | what |
|---|---|
| `0x10014C30` | bitmap loader: reads the header, dispatches on the method through the jump table at `0x10014E08` |
| `0x100108F0` | LZSS decompressor |
| `0x1000E720` | sprite (method 4) blitter; mirrored and clipped variants follow it |

## Palette (`CTBL`)

`u16 count` (always 256), then `count` × 8-bit RGB. 770 bytes.

**Indices 0 and 255 are key colours, never drawn.** Every blitter in the
engine skips 0 (the destination is left untouched), and the sprite blitter
replaces 255 with the pixel from a second buffer (the scene underneath).
The palettes hold a light-grey placeholder (220, 220, 220) in both slots.
Drawing them literally produces "white spots", which our first export did.
The art respects this: 83 of 95 full-screen backgrounds contain no index 0
at all and none contains 255. The other 12 have 1–69 stray pixels.
Overlay layers use index 0 as their see-through area (25–83% of pixels).

Most scenes have exactly one palette. Some have several (2, 3, 7 or 46),
presumably picked by scripts with `SetPalette`. Eight containers have no
palette at all, because they hold resources shared across scenes and drawn
with the active scene's palette:

- `Warcr211`–`214`: Thrall's walk and turn cycles (`TH*`, `THW*`, `THR*`, …)
- `WARCR092`: probably the interface
- `Warcr209`, `Warcr210`, `warcr301`

## Bitmap (`BMAP`)

```
u8  method    0 = raw, 4 = sprite, 5 = LZSS
u8  flags     0x00 = normal; 0x20 | slot = shading sprite using shading table `slot` (see below)
u16 height
u16 width
u32 size      of the data that follows
```

**Rows are stored bottom-up** (as in a Windows DIB) for every method.

| method | count   | data |
|-------:|--------:|------|
| 0      |   1,127 | width × height raw palette indices, no row padding |
| 5      |   2,504 | LZSS, decompressing to exactly width × height indices |
| 4      | 121,558 | `u32 unpacked_size`, then LZSS, decompressing to the sprite format below |

The loader also has handlers for methods 1, 2, 3 and 6. Method 2 looks
like a row-flip copy. No bitmap in the game data uses any of these four.

Backgrounds are 1280 × 480 (scrolling scenes). There are also 960- and
980-wide ones and one 640 × 960.

### LZSS

Control bits come from u16 little-endian words, least significant bit first;
a new word is loaded after every 16 bits.

```
1          literal byte
0 0 a b    short match: length (ab)+2 = 2..5, distance = next byte + 1 (1..256)
0 1        long match: bytes b0 b1
           distance = ((b1 & 0xF8) << 5 | b0) + 1 (1..8192)
           length   = (b1 & 7) + 2 (3..9); if (b1 & 7) == 0, the next byte is the
                      length, and 0 marks the end of the stream
```

Matches copy forward one byte at a time, so they may overlap their own
output (run-length behaviour).

### Sprite format (method 4, after LZSS)

```
u8   n                  local palette size
n×u8                    local palette (global palette indices)
u16  table_bytes        = (height − 1) × 2
(height−1) × u16        byte length of each row except the last (which takes the rest)
rows (bottom-up), as tokens:
    b < 0x80            one pixel of colour local[b]
    0x80|k n            n pixels of colour local[k]; n = 0 fills the rest of the row
    0xFF n raw…         n raw global indices (supported by the blitter, never used)
```

Transparency comes from the key colours, not from the tokens. local[0]
is 0 in 98% of sprites, so in practice `0x80 n` skips n pixels and
`0x80 0` ends the row. But `0x8k 0` with a real colour fills the rest of
the row with it (206,829 times in the data), and local palettes may contain
255 (203 sprites). Every one of the 12.6 million rows covers exactly the
image width under these rules; the decoder enforces this.

## Shading sprites and tables (`STBL`)

A bitmap with `(flags & 0x70) == 0x20` is a **shading sprite**: its pixel
values are shading levels, not colours. They remap what is already on
screen through the table in slot `flags & 0xF`, which scripts install with
`SetShadingTable(slot, STBL id)`. Character shadows work this way: a
shadow's levels are 127/191/254, and a "to black 50%" table darkens the
floor beneath. Engine code: `0x10014E30` (install), `0x1000EA30`
(sprite-format blit), `0x10005A20` (raw blit).

```
"TBL1"
u32 size        bytes after this field = 4 + rows × 256
u32 shift       rows = 1 << shift (5 → 32 rows in 180 of 197 tables; 2..=5 seen)
rows × 256      row[screen index] = new screen index
```

For a shading pixel `p` (0 = not drawn): `screen = row[(p << shift) >> 8][screen]`.
The tables are named after their effect, e.g. `Sh0bl050` (to black 50%) and
`Shewh100` (to white 100%). Compositing therefore has to happen in palette
indices, not RGB.

## Still unknown

- **Exactly what the second buffer behind index 255 holds.** Most likely
  the clean background, which makes it transparent for our purposes.
- **Whether the 12 backgrounds with stray index-0 pixels showed grey dots in
  the original.** That depends on whether backgrounds are drawn with a plain
  copy or a keyed blit.
- **Which palette applies** when a scene has several, and for the shared
  containers. That's decided by scripts.
