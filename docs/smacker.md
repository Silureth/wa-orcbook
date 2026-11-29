# Cutscenes: Smacker video with Bink or Smacker audio

`W4/Cut_Scenes` holds 20 Smacker files (SMK2 and SMK4, 640×480). File
dates from 2016–2025, 12 fps and 48 kHz stereo **Bink audio** show that
most of them come from the fan **Cutscenes Remaster**. The original
cutscenes were 8 fps. BOOK.INI `[Smacks]` maps video ids to files; script
`SmackerStart(id, x, y, 0, flags)` plays them (see
[sprite-engine.md](sprite-engine.md)).

Implemented in `crates/wa-smk` from the public format description, and
verified by decoding all 20 files (20,390 frames, 30.6 minutes of audio):
- every frame's video bitstream is consumed to within one 32-bit word;
- every audio chunk produces exactly its declared size.

The leak's **original cutscenes** (18 files; `Mix_complete17` and `22`
were never part of it) are SMK2 at 8–12 fps with Smacker's own audio
codec, **Smacker DPCM**: mono, 22,050 Hz 8-bit or 22,050/44,100 Hz
16-bit. `CS25_A/B/C` and `Mix_complete10` have no sound in the original;
the remaster added it. All 18 decode: every video frame, and every audio
chunk to exactly its declared size, with audio as long as the video
(e.g. `Mix_complete01`: 240.5 s for 2,886 frames at 12 fps). orcbook plays
either set; the codec comes from the track flags.

`wa-tool smk <file> [--png-every N] [--wav out.wav]` decodes a file.

## Container

```
"SMK2"/"SMK4"  u32 width, height, frames
i32 frame rate   > 0 ms per frame; < 0 units of 10 µs; 0 = 10 fps
u32 flags        1 ring frame, 2 Y interlaced, 4 Y doubled
u32 audio_size[7], u32 trees_size, u32 mmap/mclr/full/type sizes
u32 audio_rate[7]  top byte flags (0x80 compressed, 0x40 present, 0x20 16-bit,
                   0x10 stereo, 0x08 Bink RDFT, 0x04 Bink DCT); low 24 bits = rate
u32 reserved
u32 frame_size[frames (+1 ring)]   low 2 bits are flags (bit 0 = keyframe)
u8  frame_type[...]                bit 0 = palette; bit 1+i = audio track i
trees (trees_size bytes, one LSB-first bitstream): MMap, MClr, Full, Type
frames
```

## Huffman trees

**8-bit trees.** A node is coded as 1 = branch (the 0-child, then the
1-child) or 0 = leaf followed by an 8-bit value. A tree starts with a
"present" bit and ends with a terminator bit.

**Big trees** give 16-bit values:
```
present bit; low-byte tree; high-byte tree; 3 × 16-bit escape values;
nodes (1 = branch, 0 = leaf coded as low tree code + high tree code); terminator
```
- **Escape leaves:** a leaf whose value equals escape k is a reference to a
  3-entry cache. The first matching escape claims the leaf.
- **Cache update:** every decoded value v with `v ≠ cache[0]` shifts into
  the cache (`cache = [v, cache0, cache1]`).
- **Reset:** the caches are reset at the start of every frame.
- **Absent tree:** always 0, and reads no bits.

## A frame

1. **Palette chunk** (if flagged): its length is the first byte × 4,
   including that byte. Then, until 256 entries are done:

   | code | meaning |
   |---|---|
   | `1xxxxxxx` | keep the next n+1 entries |
   | `01xxxxxx` + `src` byte | copy n+1 entries from the previous palette at `src` |
   | `00rrrrrr g b` | one 6-bit colour; each component expands as `v<<2 \| v>>4` |

2. **Audio chunks** for each flagged track: u32 length (including itself),
   then the data.
3. **Video:** an LSB-first bitstream over 4×4 blocks, left to right and top
   to bottom.
   - **Type code:** `type = Type tree`, `run = RUNS[(type >> 2) & 63]`
     (1..59, 128, 256, 512, 1024, 2048) blocks of kind `type & 3`.

   | kind | name | per block |
   |---|---|---|
   | 0 | mono | `colors = MClr` (hi = colour 1, lo = colour 0), `map = MMap` (16 bits, LSB first, rows top-down) |
   | 1 | full | see below |
   | 2 | skip | keep the previous frame's pixels |
   | 3 | solid | fill with colour `type >> 8` |

   **Full blocks:** SMK2 always uses mode 0. SMK4 reads a mode once per run:
   bit 1 → mode 1; else bit 1 → mode 2; else mode 0.

   | mode | pixels |
   |---|---|
   | 0 | 4 rows × (Full = pixels 2–3, Full = pixels 0–1) |
   | 1 (double) | 2 values, each covering 2×2 pixels |
   | 2 (half) | 2 × (Full = right pair, Full = left pair), each pair of rows repeated |

## Bink audio (DCT variant)

**Chunk:** u32 decoded size (bytes of 16-bit samples), then blocks, each
aligned to 32 bits. For a 48 kHz rate:
- `frame_len` N = 2048, `overlap` = N/16 = 128, output N − 128 samples per
  block per channel;
- earlier thresholds: 9 bits below 22050 Hz, 10 bits below 44100 Hz.

**A block:** 2 unused bits, then for each channel:
1. **First coefficients:** two floats `c0, c1` (5-bit exponent, 23-bit
   mantissa, sign bit), each × `root = N/(√N·32768)`.
2. **Band quantisers:** `num_bands` 8-bit indices into
   `q[i] = e^(0.15289165·i)·root`. Band edges are the WMA critical
   frequencies: `bands[i] = critical[i−1]·N/(rate/2) & ~1`, from 2 up to N.
3. **The other coefficients:** from 2 up to N, in runs.
   - **Run length:** 1 bit; if set, a 4-bit index into
     `{2,3,4,5,6,8,9,10,11,12,13,14,15,16,32,64}` × 8; otherwise 8.
   - **Then** a 4-bit width; 0 = all zero. Otherwise each coefficient is
     `width` bits plus a sign bit if non-zero, × the current band's
     quantiser.
4. **Transform:** `c0 *= 2`, then the DCT-III
   `y_k = 2/N · (x_0/2 + Σ x_n cos(π n (k+½)/N))`.
   - The **2/N normalisation was established from the data**: unscaled,
     the 4-minute intro peaks at 1022.3 = 0.998 × 1024. Scaled, all files
     peak at 0.40–1.10, mostly just below 1.0, as mastered audio does.
5. **Cross-fade:** the first 128 samples with the previous block's last
   128, using weights `(ch + i·channels)/(128·channels)`.

**Trimming:** the last chunk of a file can hold more blocks than its
declared size (Mix_Cs07). The excess is cut off.

## Smacker DPCM (original cutscenes)

**Chunk** (self-contained; no state carries over): u32 decoded size in
bytes, then bits, least-significant first:
1. 1 bit: data present (0 = no samples); 1 bit stereo; 1 bit 16-bit.
2. Huffman trees: one per channel for 8-bit, two per channel (low byte,
   then high byte) for 16-bit, channel 0 first. Each: a presence bit (an
   absent tree decodes 0 without reading bits), the tree, one padding
   bit. A tree is read depth-first: 1 = node (the 0-branch, then the
   1-branch), 0 = leaf with an 8-bit value. A one-leaf tree decodes its
   value without reading bits.
3. The first sample of each channel, last channel first: 16 bits with
   the two bytes swapped (16-bit, signed), or 8 bits (8-bit, unsigned).
4. The rest: per sample, channels interleaved, a delta from the
   channel's tree(s) (16-bit: low | high << 8) added to the previous
   sample with 16- or 8-bit wrap-around.

`wa_smk::dpcm::decode_chunk`; `AudioDecoder` picks Bink, DPCM or raw PCM
from the track flags.

## Engine behaviour

- **Decoding target:** frames go into the background buffer at (x, y). A
  screen-sized buffer is made when the page has no background.
- **Palette:** with flag 2 the video's palette replaces the game palette
  when it changes.
- **Pacing:** a video whose rate equals the engine FPS advances one frame
  per engine frame; others follow their own clock.
- **Events:** every frame sends xSmackerFrame(id, frame, newPalette); the
  end sends xSmackerEnd(id), or the video loops with flag 8.
- **Sound:** each frame's audio chunk is decoded and queued in the mixer
  ([sound.md](sound.md)).
