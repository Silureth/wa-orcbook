# Sound: the ADP1 format

Taken from the disassembly of `W4/SoundExt.dll` (the only audio decoder in
the game; `Play44.dll` does no audio of its own), then checked against all
4,695 sounds in the data. Implemented in `crates/wa-audio`.

| SoundExt.dll | what |
|---|---|
| `0x10001000` | returns the data length: `size − hdr_size − 8` |
| `0x10001030` | reads channel count and per-channel initial state into the decoder struct |
| `0x100010A0` | decoder (stereo path at `0x100010D6`, mono path at `0x10001277`) |
| `0x1000C030` | step-index table (16 × i32) |
| `0x1000C070` | step table (89 × i32) |

## Layout

```
"ADP1"  u32 size            = whole stream length − 8
"hdr "  u32 hdr_size        10 (mono) or 14 (stereo)
        u32 sample_rate     22050 for every sound in the game
        u16 channels        1 or 2 (the decoder rejects anything else)
        channels × { i16 predictor, i16 step_index }
data    IMA ADPCM from offset 16 + hdr_size, with no chunk tag
```

## Decoding

This is standard IMA ADPCM: the usual tables, `diff = step>>3 (+step, +step>>1, +step>>2)`,
the sign in bit 3, the predictor clamped to i16 and the index clamped to 0..88.

- **Mono:** two samples per byte, **low nibble first**.
- **Stereo:** one frame per byte. The **low nibble is left, the high nibble is right**.
- The decoder struct keeps its predictor and index between calls, so a
  sound can be fed in pieces without any loss.

A sanity check confirms the nibble order. Decoded low-first, the audio stays
centred on zero (mean |0.1 s block mean| / RMS ≈ 0.08–0.17). Decoded
high-first, it drifts away from zero (≈ 0.67–0.92).

## Sounds inside animations

The `WAVE` sections of nested `ANIM` directories hold sounds split into
chunks. Consecutive entries share an id (record flags `0x80`):

- The first chunk starts with the ADP1 header. Its `size` field describes
  the **whole** stream, not the chunk.
- Later chunks are raw ADPCM that continues the same decoder state.
  Decoding the chunks separately (as earlier attempts did) causes the
  glitches people reported.

There are 4,361 such sounds, and 319 standalone ones in top-level `WAVE`
sections. That is 336.7 minutes of audio in total.

## Quirks

- **The header's length is an upper bound.** 902 sounds are stored shorter
  than declared, by 1 byte up to several KB; none are stored longer. These
  are mostly animation sounds cut short along with the animation. The
  original decoder trusts the header and reads past the end. We decode only
  the bytes that exist.
- **`c11a_bad`** (Warcr026, ANIM 0x0a89): its sound 0x0a7b is 16 chunks
  that each carry their own ADP1 header, i.e. 16 separate streams. It looks
  like a broken export that the developers labelled "bad" themselves.
  `decode_chunked` treats every chunk that starts with `ADP1` as the start
  of a new sound.

## Still unknown

How the engine schedules animation sound chunks: presumably one chunk per
group of frames. We'll find out when the `ANIM` programs are decoded.
