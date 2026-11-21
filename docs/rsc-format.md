# The LBRC resource container (`W4/WarcrNNN/*.rsc`)

Reverse-engineered from the data files of the leaked 1998 build. Every rule
here is checked against all 114 containers by `wa-tool verify` and the
`wa-rsc` integration test: every byte of every file is accounted for.

All integers are little-endian. "Absolute" means an offset from the start of
the file.

## File layout

```
0x00  file header (16 bytes)
0x10  root directory header (16 bytes)
0x20  root tag table
....  root entry records
....  plain payloads            ← header.index_size .. index_size + data_size
....  nested directories        ← appended after the plain payloads (83 files)
```

### File header (0x00)

| off | type    | meaning                                                        |
|-----|---------|----------------------------------------------------------------|
| 0   | `[u8;4]`| magic `LBRC`                                                   |
| 4   | u32     | `index_size`: absolute offset where the index ends            |
| 8   | u32     | `data_size`: bytes of **plain** payloads after the index       |
| 12  | u32     | version, always `0x201`                                        |

`index_size + data_size` is the file length only when the file has no nested
directories. Otherwise the nested directories follow that point. This is why
`WARCR100.rsc` looks like "two files concatenated" in a hex editor.

### Directory

Used for the root (at 0x10) and for every nested directory.

```
u32 tag_count
u32 index_size     root: absolute end of index;  nested: relative to directory start
u32 reserved       always 0
u32 param          root: 0;  nested: usually 80 (also seen 82..171), meaning unknown
tag_count × { [u8;4] tag, u32 offset }    offset is relative to the tag table (dir + 16)
```

Each tag's offset points at a list of 20-byte entry records ending in an
all-zero record. The lists are contiguous, and the last terminator ends at
the directory's `index_size`.

### Entry record (20 bytes)

| off | type | meaning                                             |
|-----|------|-----------------------------------------------------|
| 0   | u32  | offset (see below)                                  |
| 4   | u32  | size                                                |
| 8   | u32  | always 0                                            |
| 12  | u16  | id                                                  |
| 14  | u16  | flags                                               |
| 16  | u32  | 0, or 2 on some nested `BMAP` entries (unknown)     |

**Where the payload is:**

- **Plain entry** (flags bit 1 clear): payload at `base + offset`, where
  `base` is the directory start (0x10 for the root, the nested directory's
  own start for its children).
- **Nested directory** (flags bit 1 set; top-level flags = 3): the directory
  header is at `base + offset − 16`. The stored offset points at the nested
  tag table, just as the root's tag table is at 0x10 + 0x10. `size` covers
  the nested header, its index and all of its children.

Top-level plain entries have flags = 1. Children of nested directories use
flags 0, 0x20 or 0x80 (meaning unknown). Their ids are a separate numbering
that does not match the symbol table.

Nesting is only one level deep in the real data, and every nested directory
sits under `ANIM`. The nested tag sets seen are `ANIM+BMAP+WAVE` (2811),
`ANIM+WAVE` (1431), `ANIM+BMAP` (425) and `ANIM` (58). These look like
self-contained animations (frames plus sound effects).

## Symbol table (tag `87 59 2E 54`, id 0xFFFF)

Present exactly once in every container. It names resources, and in the
`EVNT` group it also lists engine built-ins such as `StartAnimation`,
`SetCursor` and `ActivateButton`, with ids around 0x88xx. All sizes include
their own length field. Strings are a u8 length followed by Windows-1252 text.

```
u32 total_size
u32 group_count
group × { u32 size, [u8;4] tag, pstr type_name, u32 count,
          count × { u32 size, u32 id, pstr name } }
```

## Payload types: what is known so far

| tag    | count  | notes |
|--------|-------:|-------|
| `BMAP` | 31,345 | Bitmaps: raw, LZSS or sprite format. See [graphics-format.md](graphics-format.md). |
| `ANIM` |  9,072 | Animation programs; flag-3 ones are bundles (nested directories with their frames, sounds and sub-programs). See [animation-format.md](animation-format.md). |
| `SCRP` |  5,695 | Script bytecode plus debug info and the original source. See [script-vm.md](script-vm.md). |
| `EVNT` |  3,260 | Event → handler script bindings (id = event id, e.g. `xAnimationEnd`). See [script-vm.md](script-vm.md). |
| `STR ` |  2,423 | u16 length, then Windows-1252 text. |
| `BUTN` |  1,188 | Buttons / hotspots. |
| `DTAB` |    851 | Starts with the magic `DTAB`. |
| `CTBL` |    380 | Palette: u16 count (256), then count × RGB (770 bytes). See [graphics-format.md](graphics-format.md). |
| `WAVE` |    319 | `ADP1` sound, IMA ADPCM. See [audio-format.md](audio-format.md). Nested `WAVE` entries are chunks of one stream. |
| `STBL` |    197 | Shading tables (`TBL1`), used by shading sprites such as shadows. See [graphics-format.md](graphics-format.md). |
| `WMAP` |    115 | Walk maps (grid of areas, depth table, portals). See [walking.md](walking.md). |
| `VARI` |     19 | String-variable initialisers for the script memory (`{u32 0x929, u32 type, u32 count, u32 address}`); the symbol table's VARI group names the globals. |
| `UFI1` |     12 | Bitmap font ("AMIF1.0"); see `sprite-engine.md`. |
| `FONT` |      2 | Font. |

## Prior work

The 2015–16 thread "RSC file format from Warcraft Adventures" on the RGB
Classic Games forum (IllidanS4, Malvineous) found the magic, the 20-byte
records, the "+0x10 depends on byte 0x0E" heuristic (explained above as the
nested-directory flag) and the ADP1 audio. Their tools are no longer online.
