# Scripts: the SCRP format and the script VM

Sources:
- Ghidra's decompilation of `W4/Script.dll`, with doubtful parts checked
  against the disassembly.
- The original developer reference ([engine-api.md](engine-api.md)).
- The data: every check below is run on all 5,695 scripts by
  `cargo test -p wa-script`.

Implemented in `crates/wa-script` (`Script`, `disasm`, `vm`).

| Script.dll | what |
|---|---|
| `0x10001BA0` | interpreter loop and main switch (opcode table `0x10002C40` via byte index `0x10002CA8`) |
| `0x10003930` / `0x100045F0` / `0x10005300` / `0x10005DB0` / `0x10006A80` | typed handlers: u8 / i32 / f32 / i16 / string |
| `0x100037F0` | operand resolver; `0x10003140` address → pointer; `0x100034E0` stack access |
| `0x10007B90` | RunScript (frame setup) |
| `0x100081C0` | run a script for an engine message (event handler entry) |
| `0x10008480` | subscriber message handler; `0x10008820` EVNT dispatch |
| `0x10001000`–`0x10001930` | string pool |

## SCRP resource

```
u32 size          12 + code length
u32 version       1 (never read)
u32 frame_size    bytes of arguments + locals
u32 args_size     4 × declared parameters (checked against the source of every script)
code              size − 12 bytes
"DBG2" u32 len    nlines × {u32 code_offset, u32 source_end, u16 line, u16 ?},
                  nlocals × {u16 len, name, i32 frame_offset, u32 type, u32 ?}
"SRC1" u32 len    the original source text (Windows-1251)
```

Every script ships with its source, about 224,000 lines in a small C-like
language. Parameters come first, optionally after a return type:
`(int anim)`, `int*(int menu, int mode)`. `wa-tool scripts` exports the
sources together with listings.

## Instructions

```
u8  opcode           bit 0x80 = debugger breakpoint (never set in the data)
u8  type<<4 | n      n operands
n × { u8 kind, u32 value }
```

- Length is always `2 + 5n`; jumps are relative to the next instruction.
- Every script ends with `ret`.
- Every jump target is an instruction start. Every line record and every
  string literal is consistent.

**Types:**

| type | meaning |
|---|---|
| 1 | u8 |
| 2 | i32 |
| 3 | f32 |
| 5 | i16 (also used for the UTF-16 units of strings) |
| 8 | string handle |
| 0 | only on `ret` with no value |

**Immediate loading quirk:** a kind-1 operand loads its u32 only for types
1, 2, 3 and 8, and only the low u16 for type 5. For any other type the
operand slot keeps whatever the previous instruction left there.

**Operand kinds:**

| kind | meaning |
|---|---|
| 1 | immediate |
| 2 | variable at address `v` |
| 3 | `[v]`: the variable whose address is stored at `v` |
| 4 | `&v`: the address itself (`fp + v` for locals) |
| 5 | string element: the variable at `v` holds `(string id << 16) \| index` |

**Addresses:**

| range | meaning |
|---|---|
| 0..=0x60 | per-call registers, one dword each. Only 0, 4, 8 and 12 are used; r0 is the condition register |
| > 0x60 | globals in the shared memory |
| < 0 | frame-relative. Arg1 = −4, Arg2 = −8, …, locals below the arguments |

An out-of-range address produces a warning and goes to address 0. It is not
fatal.

**Memory:** one flat block shared by every script and page:
`ScriptMem + ScriptStack` from `book.ini` (65536 + 4000). It is zeroed once
at start-up. The stack grows down from the top; overflowing the reserved
`ScriptStack` area only produces a warning.

### Opcodes

**Untyped (main switch):**

| op | name | effect |
|---|---|---|
| 00 | nop | |
| 0C/0D/0E | land/lor/lxor | `a = a && b` etc., result 0/1 |
| 0F | lnot | `a = !a` |
| 11 | rand | `a = rand() % (b−a+1) + a` if `a < b`, else unchanged. MSVC `rand()`, seed 1 |
| 12 | run | run script `a`. 3 operands: argc = `b`, result → `c`. 2 operands: the argument count is not checked. The caller pushes the arguments and pops them afterwards |
| 13 | call | system function `a` with `b` arguments from the stack (first pushed = first argument); result → `c` if present. Does not pop; the compiler follows with `popn`/`pop` |
| 20 | ret | return `a`, or 0 |
| 42 | popn | `sp += 4a` |
| 43 | pushaddr | push a native pointer to `a`'s address (for `&var` arguments) |
| 50/51/52 | jmp/jz/jnz | relative jump; jz/jnz test r0 |
| 70–74 | strlen, substr, insert, delete, setlen | string functions |
| 75–7A | sin … atan | on an f32, in place |

**Typed** (u8 / i32 / f32 / i16):

| op | effect |
|---|---|
| 01 / 02 | inc, dec |
| 03 | mov |
| 04 / 05 / 06 / 07 / 08 | add, sub, mul, div, mod |
| 09 / 0A / 0B | abs, sign, neg |
| 10 | sqrt |
| 14–19 | gt, ge, lt, le, eq, ne |
| 21 | element reference |
| 22–27 | not, and, or, xor, shl, shr |
| 30–33 | conversions to i32, f32, u8, u16 |
| 40 / 41 | push, pop |

Quirks we keep:
- **i32 `mod`** returns `abs(a % b)`: the original is missing a `break`.
- **f32 `mod`** sets 0.0.
- **Comparisons and `sign`** always write a 32-bit 0/1 (or −1/0/1) into
  operand 0, even for u8 or f32.
- **u8** compares and divides unsigned; its `shr` is logical.
- **Division by zero** aborts the script, which then returns 0.

**Strings** (type 8): reference-counted UTF-16 strings, ids 1..1999,
copied on write.

| op | effect |
|---|---|
| 03 | copy |
| 04 | append |
| 18 / 19 | eq / ne |
| 40 | push and add a reference |
| 41 | release and pop |
| 60 / 61 | allocate / free, optionally `b` consecutive variables |
| 63 | literal: the text sits in the operands of the following `62` instructions, 60 bytes each. It is 8-bit ANSI text converted to UTF-16 |

## Calls and events

**RunScript(id, argc)** runs a script:
1. Save fp, sp and the current script.
2. If argc is given, adjust it to the declaration (warn on a mismatch).
3. Set `fp = sp + args_size` and `sp = fp − frame_size`, and zero the
   locals.
4. Interpret the code.
5. Restore fp and sp, and store the result at the caller's `sp − 4`.

**Native stand-ins (ours, not the original's).** Before step 1 the VM asks
the host (`Host::native_script`) whether it replaces the script; if so,
its result goes to `sp − 4` directly. Arguments are read with `Vm::arg`:
the first pushed is deepest. The engine uses this for one script whose
compiled code was lost: `Menu_ShootLoad` (Warcr099 0x7715) compiles to
just `return 0;`, because the developers disabled it and the compiler
dropped what followed. Its source survives, so the engine does its job
natively (save thumbnails in the Load menu; `fixes.rs`, off with the
other data fixes).

**Events.** `EVNT` resources bind engine messages (the resource id is the
event id) to scripts. The layout is a 16-byte GUID of the plug-in that
raises the event, then `u32 nargs, nargs × u32 argument type`, then
`u32 nhandlers, nhandlers × {u32 script, u32 filter}`. 17 bindings in
Warcr099 add zero padding.
- The most recently loaded binding for an event wins.
- A handler is chosen by comparing the event's first argument with each
  `filter`; a filter of 0 is the default.
- Arguments whose type has bit 0x40 are native pointers, converted to
  script addresses.
- The handler is run with the event's arguments as Arg1, Arg2, …. For
  example `xAnimationEnd(anim, type)`.

**System functions** (`call`) are messages to the engine: ids from the
symbol table's EVNT group, such as `0x88BD` StopTimer and `0x88C8`
SetPalette, plus ids like 0xE3 (`wMusicFade`) that other plug-ins provide.

## Verification status

- Every script decodes, links and runs in our VM with a stub engine:
  2.6 million system calls, no bad addresses, no stack problems, and no
  unresolved script ids.
  - 61 runs spin forever because they wait on engine state the stub never
    provides (e.g. `do … while (BkgAnim8Last == anim)` with an empty table).
  - 2 runs divide by zero on all-zero arguments.
- Never used by the game data, so untested against real behaviour:
  `lxor`, `substr`/`insert`/`delete`, `cos`…`atan`, string `eq`/`ne`, and
  types 4/6/7.
- The store widths of the conversions to u8/u16 come from the decompiled
  C only.

## Still unknown

- Engine messages 0x8930 (ini read) and 0x9D6F (text conversion) in detail.
- **Global variable names:** the symbol table's VARI group names globals.
  Address `0x64 + 4 × (id − 0x65)` is right for the early ones but drifts
  later on, probably because of arrays. A statistical match against the
  source names 256 of 483 addresses cleanly.
- `DTAB` (tables read by system functions such as `GetTableElement`).
