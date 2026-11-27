# The engine core: start-up, pages, timing, input, buttons, palette, saving

Sources: `W4/play44.dll` (the "book" engine) and `PlayWin.exe`, from
Ghidra output re-decompiled with corrected handler signatures and checked
in the disassembly. Addresses: play44 = `10xxxxxx`, PlayWin = `00xxxxxx`.
**[I]** marks inferences.

## The bus

Everything is a message `{u32 size = 12 + 4n, u32 id, u32 n, u32 args[n]}`
on a bus (play44 global 0x1003D2C8).

| bus call | meaning |
|---|---|
| `GetRes(id, tag)` / `ReleaseRes(id, tag)` | fetch / release a resource |
| `Send(msg)` | deliver to every subscriber of the id, in subscription order |
| `Subscribe(obj, first, last)` | `last < first` means just `first` |
| `Unsubscribe` | |

- **Delivery:** handlers write `*result`; the last writer wins, and with no
  subscriber the result is 0.
- **Every event is a synchronous Send.** Nothing is queued, except the
  deferred library operations below and the close request.

## Start-up

1. **The exe** finds the ini: the command line, else `<exe dir>\book.ini`.
   It loads `[DLLs] 0` (play44) and initialises it.
2. **Checks:** `[Common] Memory` (KB) against available memory and `SaveMin`
   (KB) against free disk space.
3. **The window:** a 640×480 8-bit palettised DirectDraw surface,
   fullscreen unless `RunInWindow`. The title comes from `WindowTitle`.
4. **The book initialises** (message 0xC419):
   1. Read `FPS` (**default 10**; the game sets 8).
   2. Register the sprite engine.
   3. Initialise the palette: all black, entry 255 white.
   4. Load `[DLLs] 1, 2, …` until the first empty key: Script, SoundExt,
      FileTool, Convert, FreeWalk.
   5. Register the internal services: input, data tables, Unicode text,
      printing, Smacker, animation, buttons.
   6. Create the save directory.
   7. Load the start page (`StartUp`, default 1) synchronously. All of its
      resource notifications **and `xLibraryLoad(page)`** happen here,
      before the main loop starts.

Ini keys **nobody reads:** `DisplayMode`, `SystemCursor`, `KASection`.
`CH0..CH5` belong to SoundExt; `ScriptMem` and `ScriptStack` to Script.dll.

## Pages (libraries)

- **Lookup:** loaded pages form a list with the **newest first**. GetRes
  searches enabled pages in that order (root directory, then bundles), and
  the first hit wins.
- **Status of a page id:**

  | status | meaning |
  |---|---|
  | 1 | already loaded |
  | 2 | `[Libs]` entry missing |
  | 3 | file missing |
  | 0 | OK |

- **Loading a page:**
  1. Read the container (version ≥ 0x201).
  2. For every root-index entry, in tag-table then entry order, send
     **0x15 `{res_id, tag, owner}`**. Bundle children send none [I].
  3. Send **xLibraryLoad 0x3 `{page}`**.
- **Freeing a page:**
  1. Send **0x16 `{res_id, tag, owner}`** for each loaded entry.
  2. Re-validate the timers.
  3. Send **xLibraryFree 0x4 `{page}`**.

| function | id | args | behaviour |
|---|---|---|---|
| LoadLibrary | 0x88C6 | (page, mode) | Status 0, mode ≤ 4: load now (the game uses 4 for system pages), result 1. Status 0, mode ≥ 5: queue the load (pages use 5), result = page. Status 1 or 2: send **xLibLoadError 0x19 `{status, 0}`**. Status 3: send `{3, [Disks] page}` |
| FreeLibrary | 0x88C7 | (page) | always queued; a page that isn't loaded is ignored |
| ReloadLibrary | 0x88C5 | (free, load) | queue both if `load` is OK, else xLibLoadError. Never used by the game |
| EnableLibrary | 0x88ED | (page or 0 = all, on) | disabled pages stay in memory but GetRes skips them. **Ours:** event dispatch also skips a disabled page's EVNT bindings and falls back to the next one (page 34 swaps Thrall sets 211 → 213; otherwise 211's wFWInit wins and names a script GetRes can't find). Not confirmed in the original's code |

- **The deferred queue** (20 entries, no overflow check) is drained when the
  **outermost script invocation returns** (Script.dll sends 0x9CAF). Entries
  queued during the drain run in the same pass. A failed deferred load is
  silent.

## Main loop and timers

- **When active,** the idle loop calls `tick()` continuously. When inactive,
  nothing runs.
- **`tick()`**, with `period = 1000/FPS` ms (125 ms at FPS 8):

  ```
  run timers(now)
  every 10 ms: Smacker poll
  if now ≥ last + period:
      if now − last > 2·period: last = now        (after a stall)
      last += period
      Smacker frame
      animation frame: post xAnimationTick 0x9 {}, then advance all animations
      run timers(now)
      flush the screen
  sound service; background page streaming
  ```

- **Timers:** 16 slots `{start, interval_ms, count, script}`. The index is
  not bounds-checked.

  | function | id | args | behaviour |
  |---|---|---|---|
  | StartTimer | 0x88BC | (t, interval in 1/100 s, script) | repeating (count −1) |
  | SingleEvent | 0x88CB | same | count 1 |
  | StopTimer | 0x88BD | (t) | |
  | SuspendTimer | 0x88EC | (t, on) | keeps the remaining time |

- **Firing:** slots are checked in index order. When
  `start + interval ≤ now`, the timer fires (count down unless it is −1)
  and `start = now`; it drifts and never catches up. Then:
  - with a script, run it with **Arg1 = timer index**;
  - otherwise send **xTimer 0x11 `{index}`**, which goes through the EVNT
    bindings.
- **Re-validation:** after start-up and every page free, timers whose script
  no longer resolves are cleared.

## Input and cursor

| input | event | args |
|---|---|---|
| mouse buttons | xLButtonDown/Up 0xA/0xB, xRButtonDown/Up 0xC/0xD | `{button, object}` |
| keys | xKeyDown 0x5, xKeyChar 0x6, xKeyUp 0x7 | `{vk or char, flags}` |

- **Mouse buttons:** the click point plus the scroll offset gives world
  coordinates. `object` is the sprite or animation under the point (sprite
  engine 0x8945) and `button` comes from GetButton. The EVNT filters
  therefore match button ids.
- **Clicks are ignored** while the cursor is hidden, when inactive, and for
  one frame after a repaint.
- **Keys** are ignored only when inactive.
- **Mouse move:** store the world position (for GetCursorPos), update the
  buttons' hover state, and redraw a custom cursor sprite.

| function | id | args | behaviour |
|---|---|---|---|
| SetCursor | 0x88BE | (sprite, hotX, hotY) | 0 = system cursor; otherwise the sprite is drawn in **group 1** at `pos − hot`. Returns the previous sprite |
| GetCursor | 0x88BF | | |
| ShowCursor | 0x88C0 | | a flag, not a counter |
| HideCursor | 0x88C1 | | a custom cursor is moved off screen; also blocks clicks and hover |
| GetCursorPos | 0x88CC | (&x, &y) | the last mouse-move world position |

## Buttons (BUTN)

**Format:** u16 words `d`.

| field | meaning |
|---|---|
| d0 | type = d0 & 0xFFF; bit 15 = initially active |
| d1 | priority: lower is tested first; equal priorities keep load order |
| d2..d6 | unused |
| d7 | number of words that follow |

| type | shape |
|---|---|
| 0 | rectangle (d8, d9, d10, d11) |
| 1 | ellipse in that box |
| 3 | polygon of d7/2 points, winding fill |
| 4 | list of sprite/animation ids, hit when the object under the point is one of them |
| other | never hit |

All coordinates are world coordinates.

**Behaviour:**
- **Loading:** a 0x15 for a BUTN registers the button; a 0x16 removes the
  first button with that id.
- **ActivateButton 0x88C3 / DeactivateButton 0x88C4 (id)** switch every
  button with that id, then re-evaluate hover.
- **GetButton 0x88FF (x, y):** the first active button hit, or 0.
- **Hover:** when the button under the cursor changes, send
  **xMouseOut 0xF `{old}`**, then **xMouseIn 0xE `{new}`**, then
  **xMouseOver 0x10 `{id, x, y}`**. MouseOver also fires on any movement.
  It is re-evaluated on xLibraryLoad, Activate/Deactivate and
  ShowCursor/HideCursor.

## Palette

- **The master palette** has 256 RGB entries plus a brightness percentage.
  Setting colours always forces **entry 0 black and entry 255 white**. The
  output is the master scaled by brightness/100 (clamped to 100).

| function | id | args | behaviour |
|---|---|---|---|
| SetPalette | 0x88C8 | (CTBL id, brightness %) | id 0: only re-apply the brightness to entries 1..254. A missing CTBL gives 0, otherwise 1 |
| SetPaletteFragment | 0x88F0 | (rgb ptr, start, count, brightness; −1 keeps) | |
| GetPaletteFragment | 0x88F1 | (dst, start, count) | unscaled master entries, 3 bytes each. Cutscene pages save their palette with it on pause (`on_wSuspend`) and restore it on resume |
| GetResourcePaletteFragment | 0x88F2 | (ctbl, dst, start, count) | |
| 0x88F3 | | (dst[256], srcPal, dstPal, start, count) | builds a colour-translation table by "redmean" distance over 1..254 (0 = current palette) |

## Other functions

| function | id | args | behaviour |
|---|---|---|---|
| Exit | 0x88D2 | | quit at the next idle. Alt+F4 instead sends **xQuitRequest 0x8 `{}`**; a non-zero handler result vetoes it |
| GetSysInfo | 0x88DF | (kind, ptr) | kind 1: ptr[0] = ptr[1] = 0; kind 2: 8 (bits per pixel); kind 6: 1; result 1 for these, else 0 |
| GetTimeDate | 0x8902 | (&h, &m, &s, &mday, &mon 1..12, &year, &wday with Sunday = 7) | result = a float of seconds (performance counter) |
| InitString | 0x88D9 | (&string var, STR id) | sets the script string from the STR resource; 0 if missing |
| DebugTrace | 0x88EB | (format, …) | printf-like (%d, %f) into the event log |
| SaveVars, RestoreVars | 0x88C9, 0x88CA | | **no handler anywhere**; the scripts never call them |

## Saving

- **SaveData 0x88D3 / LoadData 0x88D4** `(file, ptr, offset, size)` write
  or read `size` bytes at `offset` in a file in the save directory. `file`
  is a script string. The result is 1 when all bytes were transferred.
- **The save directory** is `[Common] SaveDir`. A leading `$` means the
  Windows drive and `~` the ini's drive.
- **The scripts define the file contents** themselves [I, from source]:
  - File names are `Save` + 4 digits.
  - Layout: u32 size, then the raw script globals starting at `__PageCurr`,
    then the 768-byte palette, then a screenshot sprite.

## Unknowns

- GetSysInfo kinds 1 and 6.
- BUTN words d2..d4, and type 2.
- The Smacker poll messages (0x88F8, 0xABE4).
- Whether bundle children send 0x15 or 0x16.
- The exact FileTool open flags.
