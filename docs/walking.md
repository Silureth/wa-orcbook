# Walking: FreeWalk.dll and the WMAP format

FreeWalk moves the player character (one walker) around a page:
- it plans a path on the page's walk map,
- it chooses one of 8 directions per leg,
- it plays the matching walk and turn animations through the animation
  system, scaled and layered by depth.

Source: Ghidra's decompilation of `W4/FreeWalk.dll`, checked against the
disassembly. Addresses are VAs (image base 0x10000000).

Implemented in `crates/wa-walk` (`WalkMap`, `Walker`). The engine executes
the walker's commands as bus messages and feeds it xAnimationTick and
xAnimationEnd. A regression test boots the service menu, jumps to page 2
and clicks the floor; Thrall walks there and the scripts receive FWDone at
the target.

- Marked **[INF]** = inferred rather than read.
- `trunc` rounds toward zero (MSVC `_ftol`).
- `floor` is the CRT floor.

## Plug-in

- **One walker.** A singleton object (0x100072A4) holds all state.
- **Subscriptions:** `0x8CA1–0x8CB2` (its functions), `9` (xAnimationTick)
  and `2` (xAnimationEnd).
- **No reset on a page change.** State persists until the next
  `FWSetMap`/`FWSetStartPoint`; scripts re-initialise it on every page.
- **Messages it sends:**

| message | args | when |
|---|---|---|
| StartAnimation 0x88D8 | anim, animX, animY, zlayer (0 for portal animations) | first node of an animation |
| MoveAnimation 0x88E7 | anim, ΔanimX, ΔanimY, Δzlayer (relative to the previous node) | later nodes |
| ScaleAnimation 0x88E8 | anim, scale %, pivotX = offX[code], pivotY = offY[code] | every walk node (not portals) |
| StopAnimation 0x88BA | anim | stop or finish |
| event FWDone 0x12 | x, y, animX, animY, pose, scale, zlayer | walk finished (or nothing to do) |
| event FWSkipCustom 0x13 | anim | FWSkipToEnd over a portal animation |
| event FWAreaChanged 0x14 | new area | entering another area, one tick late |

Scripts (`onFWDone(anchorx, anchory, animx, animy, direction, scale,
zlayer)`) treat `direction > 1000` as "a portal animation is playing": the
pose is then the animation id.

## WMAP format

All values are little-endian i32 unless noted. The parser is
`FUN_100013F0`, which copies everything into its own memory.

```
i32 version            ≥ 10000 → portal header follows (10000: 15 maps, 10001: 100; 115 in all)
i32 nPortals           0..13
nPortals × Portal      14 i32
i32 hdr[4]             skipped; always [90,15,10,5] [INF: editor defaults for step/slide]
i32 cellSize           5, 6, 8 or 10 px
i32 nDepth             2..11
nDepth × {i32 y, i32 zlayer, i32 scale}   y strictly descending; y[0] = baseline (480, sometimes 479/560)
0x90 × i32             skipped; always zero
i32 width, i32 height  grid size in cells
rows                   RLE per row: (u8 value, u8 count) pairs until the row is ≥ width cells
```

**Grid:**
- Row 0 is at the **bottom**.
- Pixel → cell: `gx = floor(px/cell)`, `gy = floor((y0 − py)/cell)`.
- Cell → pixel: `px = floor(cell·gx + 0.5)`, `py = floor(y0 − cell·gy + 0.5)`.
- A row is valid (below the horizon) iff `y0 − cell·gy > y[nDepth−1]`.
- Six maps have one more valid row than the grid has rows, and the original
  reads past its buffer there. We treat `gy ≥ height` as 0 (blocked).

**Cell values:**
- **Version 10001:** cells are area ids; 0 = blocked.
- **Version 10000:** cells are bit masks and are converted at load.
  1. `mask` = OR of all cells in rows `0 .. (y0 − y[last] − 1)/cell − 1`
     (1 if that is zero).
  2. Each cell becomes `1 + index of the lowest set bit of (cell ^ mask)`,
     or 0 if `cell ^ mask` is 0.

**Portal** (14 i32): connections between areas, optionally with an
animation, such as climbing a ladder:

```
[0..1] A   [2..3] B       pixel points
[4] pose entering at A (A→B)   [5] pose after leaving at B (A→B)
[6] pose entering at B (B→A)   [7] pose after leaving at A (B→A)
[8..9] anim position A→B       [10..11] anim position B→A
[12] anim A→B                  [13] anim B→A
```

- A→B is allowed iff `anim[12] ≠ 0 || anim[13] == 0`.
- B→A is allowed iff `!(anim[13] == 0 && anim[12] ≠ 0)`.
- With both animations 0 it is a plain walkway between two areas.
- The areas of A and B are computed at load.

**Area lookups:**
- **FWGetArea(x, y):** 0 = off the grid or above the horizon; −1 = blocked;
  otherwise the area id.
- **Pathfinding's `areaChar`:** the same, except an invalid row gives −1.
- **`walkable(gx, gy)`:**
  - 1 when the cell is free (or there is no grid at all);
  - 0 when blocked, or when the row is above the horizon but still on screen;
  - −1 when off-map (`x` out of range, `gy < 0`, or `y0 − cell·gy < 0`).

**Depth → scale and z-layer** (FWGetScale, FWGetZLayer):
- For a y between two table rows, interpolate with C integer division:
  `(v[i−1]·(y − y[i]) + v[i]·(y[i−1] − y)) / (y[i−1] − y[i])`, where i is the
  first row with `y[i] ≤ y`. An exact match returns v[i].
- Below `y[0]` the result is v[0]; above `y[n−1]` it is v[n−1].
- In the data, z-layer ≈ 1000 − y (smaller = in front).

## Poses and animation codes

- **Directions** clockwise from up: walking 9 N, 10 NE, 11 E, 12 SE, 13 S,
  14 SW, 15 W, 16 NW. Standing poses are 1..8 on the same compass; only the
  diagonals (2, 4, 6, 8) have standing turns.
- **Alternate step cycle:** a negative code −d selects it.
- **Transition code** for a turn `from → to` is
  `sign(from)·(|from|·16 + to)`, or `·256` when `to ≥ 16`.
- **Code table:** 68 known codes (.data 0x10007020):
  - stand 2/4/6/8;
  - walk ±9..±16;
  - walk→stand ±0x92 ±0x98 ±0xA2 ±0xB2 ±0xB4 ±0xC4 ±0xD4 ±0xD6 ±0xE6 ±0xF6
    ±0xF8 ±0x108;
  - stand→walk 0x29 0x2B 0x2A 0x4B 0x4D 0x4C 0x6D 0x6F 0x6E 0x89 0x8F 0x810;
  - stand→stand 0x24 0x26 0x28 0x42 0x46 0x48 0x62 0x64 0x68 0x82 0x84 0x86.
- **`FWSetAnim(code, anim, offX, offY, count)`** sets each code's animation,
  its origin offset (the animation is placed at `pos − off`; scripts use
  300, 300) and how many ticks (frames) one cycle lasts.
- **`emit(from, to)`** appends `count[code]` nodes (at least one) at the same
  position, numbered step 1..count.

## Planning a walk: FWWalkTo(x, y, begPose, endPose)

The steps:
1. **Clear.** Free the old path. This does not stop the current animation.
2. **Already there.** If the target is within one cell, turn in place to
   `endPose`; if that needs nothing, finish immediately (see the end).
3. **Same area.** If start and target are in the same area, plan one
   segment.
4. **Different areas.** Choose a portal chain and an adjusted target:
   - If the target cell is not walkable, slide back along the line towards
     the start and take the first walkable cell (+0.5).
   - If that ends in the start area, it becomes a same-area walk.
   - The chain is a depth-first search over portals that minimises
     `|P−entry| + |A−B| + …`. A portal without animations is returned
     immediately.
   - Then, for each portal up to the first animation-less one:
     1. Walk to its entry point, arriving in the entry pose (turning in
        place if no walking was needed).
     2. Append a portal node: the portal's animation at its animation
        position, code −999.
     3. Continue from the exit point in the exit pose.
   - Finish with a segment to the adjusted target.
5. **Nothing to do.** If the plan is empty, post
   `FWDone(start, 0, 0, pose, scale, z)` and return 0. Otherwise the
   per-tick player executes it.

### A segment (`FUN_10004B20` → `FUN_10003680`)

**a) Search.** A greedy best-first search on the grid. It looks like A*,
but `g` is never incremented, so `f = h = |Δx| + |Δy|` in cells.
- Nodes keep the start's fractional offset.
- The open list is sorted by f; a new node goes before equal ones.
- Neighbours are expanded in the order down, right, up, left (screen
  directions).
- A neighbour is accepted if walkable, or off-map when either endpoint
  is off-map.
- If the open list runs empty, nothing is produced.

**b) Smoothing.** From the target backwards, jump to the farthest ancestor
reachable by an "elbow": a straight or 45° leg, optionally followed by a
second leg. Corners use a line-intersection point. This is `FUN_10003150`
together with `FUN_100033E0`.

The line-of-sight test steps from `a` to `b`:
- `n = max(|⌊Δx⌋|, |⌊Δy⌋|)` points, starting from the unfloored `a`;
- it fails only on blocked cells (off-map passes).

**c) Clean-up.**
1. Drop collinear points.
2. Reverse the list.
3. Snap the first and last points to the exact start and target.

**d) Steps** for each leg (screen dx, dy):

- **Direction:**
  - `|dx| < 0.01`: S if dy > 0, else N;
  - otherwise, with `r = |dy/dx|`: `r < 0.4142` → E/W; `r ≥ 2.4142` → N/S;
    else the matching diagonal.
- **Turning:**
  - Changing to a neighbouring walk direction happens without a turn
    animation.
  - Otherwise the walker stops (walk→stand), turns through standing poses
    (in steps of ±2, or 4), then starts walking (stand→walk).
  - Example: N → S emits 0x98, 0x86, 0x6D.
- **Step length** per animation cycle, with `sC`/`sN` = scale at the
  current/next point:
  - E/W: `stepH·sC/100`
  - N/S: `stepV·(sC+sN)/200`
  - diagonals: `stepD·(sC+sN)/200`
  - Defaults are 90/15/52 (FWSetStepSize); scripts use e.g. 80/32/52.
- **Nodes:**
  - `N = floor(dist/L + 0.5)·count` nodes, where `dist` is the leg length
    and `L = min(step, dist)`.
  - Node i is at `x + trunc(i·dx/N)`, `y + trunc(i·K0 + i²·K1)`, so the
    vertical speed follows the change in scale. Here `c = (sN − sC)/200`,
    `K0 = (1 − c)·dy/N` and `K1 = c·dy/N²`.
  - The code alternates sign (step cycle) after each full cycle; the first
    cycle uses the negative variant.
- **Final pose:** from the last direction and the last step's dx (1/9 →
  8 or 2, 2/10 → 2, 3/4/11/12 → 4, 5/13 → 6 or 4, 6/7/14/15 → 6, 8/16 → 8).
  `endPose` overrides it when non-zero. The walk then turns in place to it.

**Path node layout:** `{animX = x − offX, animY = y − offY, x, y, code,
anim (0 if count is 0), step}`.

### turnInPlace(x, y, from, to) (`FUN_10004530`)

```
if to==0 || from==to: return 0; s=sgn(from); from=|from|; if from>16||to<0||to>16: return 0
if from==0: from=pose; if from==to: return 0
pose = to
if from even: if from is a walk direction { emit(from*s, wrapS(from)); from=wrapS(from); s=1 }
else: k = (to matches from+1, +2, +3 or +4 as walk or stand) ? from+1 : from−1
      emit(from*s, wrapS(k)); from=wrapS(k); s=1
if from≠to:
  if to odd && to not a neighbour of from:
      m = (to == wrapW(from+3)) ? from+2 : from−2; emit(from*s, wrapS(m)); emit(wrapS(m), to); return 1
  if to>8 && to even: emit(from*s, wrapS(to)); emit(wrapS(to), wrapW(to)); return 1
  emit(from*s, to)
return 1
```

Here `wrapW` maps a value into 9..16 and `wrapS` into 1..8.

## Execution: one node per tick (`FUN_100020C0` on xAnimationTick)

```
if suspended: return
if areaPending: areaPending=0; post FWAreaChanged(area)
loop: take the next node (advance), unless waiting for a portal animation;
      if none left: finish(); return
      if node.anim == 0: remember position; continue
      if step == 1: StartAnimation(anim, animX, animY, portal ? 0 : z(y)); if portal: waiting = anim
      else:         MoveAnimation(anim, ΔanimX, ΔanimY, Δz)
      if not portal: ScaleAnimation(anim, scale(y), offX, offY)
      return
```

- **Advancing** updates the position, the pose (the animation id during a
  portal) and the area. An area change sets `areaPending`, so its event goes
  out on the next tick.
- **Portal animations:** `waiting` is cleared when AnimationEnd (msg 2)
  arrives for that animation.
- **`finish()` = FWStopWalk:** free the path, stop the current animation,
  and, if it was walking, post `FWDone(pos, animPos, pose, scale, z)`.
  FWDone therefore fires on the tick after the last node.

## Functions

| id | name (args) → result | behaviour |
|---|---|---|
| 0x8CA1 | (unused) (sx, sy, tx, ty, beg, end) | FWWalkTo with an explicit start |
| 0x8CA2 | (unused) | no-op |
| 0x8CA3 | FWSetMap(map) | load the WMAP; keeps position, path and animations |
| 0x8CA4 | FWSetAnim(code, anim, offX, offY, count) | ignored for unknown codes |
| 0x8CA5 | FWSetStepSize(h, v, diag) | defaults 90/15/52 |
| 0x8CA6 | FWSetMaxSlide(a, b) | stored, never used |
| 0x8CA7 | FWStopWalk() | finish() |
| 0x8CA8 | FWGetScale(y) → scale % | |
| 0x8CA9 | FWGetZLayer(y) → layer | |
| 0x8CAA | FWSetStartPoint(x, y) | position and area; no event |
| 0x8CAB | FWSetStartDirection(pose) | |
| 0x8CAC | FWWalkTo(x, y, beg, end) | scripts pass beg = 0; end = 0 means automatic |
| 0x8CAE | FWGetLocation(&x, &y, &pose) → walking | pointers may be null |
| 0x8CAF | FWGetArea(x, y) → area | |
| 0x8CB0 | FWSuspend(flag) | ticks do nothing while set |
| 0x8CB1 | FWSkipToEnd() | see below |
| 0x8CB2 | (unused) | buggy (mixes pixel and grid units) |

**FWSkipToEnd**, in order:
1. Post FWSkipCustom for the portal animation being waited on and for each
   remaining portal node.
2. Stop the current animation.
3. Jump to the last node: set the position, post FWDone with its values.
4. Clear the path.

## Unknowns

- Whether xAnimationTick fires every engine frame (FreeWalk advances one
  animated node per tick, so the walking speed depends on it).
- The meaning of WMAP `hdr[4]` and the zero block.
