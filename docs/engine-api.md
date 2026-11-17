# Engine system functions (translated reference)

Translated and summarised from the Russian developer note
`Warcraftdocs/COMPOS~2.DOC` ("Системные функции", "System functions")
that ships with the leaked build. It describes the built-ins scripts can
call. The ids are from the `EVNT` group of every container's symbol table
(`wa-tool symbols <file> --tag EVNT`). The document gives names and
parameters only, so ids not listed here are unknown.

## Functions

| id | name | parameters / notes |
|---|---|---|
| 0x88D8 | StartAnimation | animation id, X offset, Y offset |
| 0x88BA | StopAnimation | animation id |
| | FindAnimation | "does not work" |
| 0x88BC | StartTimer | timer number, interval in **1/100 s**, script id to call (repeating) |
| 0x88BD | StopTimer | timer number |
| 0x88CB | SingleEvent | timer number, interval (1/100 s), script id; fires once |
| 0x88BE | SetCursor | cursor sprite, hot-spot X, hot-spot Y (within the sprite) |
| 0x88BF | GetCursor | returns the cursor sprite id |
| 0x88C0 / 0x88C1 | ShowCursor / HideCursor | |
| | SetSysCursor | "does not work" |
| 0x88C3 / 0x88C4 | ActivateButton / DeactivateButton | button id |
| 0x88C5 | ReloadLibrary | id of the page to unload, id of the page to load. Page ids are defined in `book.ini` |
| 0x88C6 | LoadLibrary | page id |
| 0x88C7 | FreeLibrary | page id |
| 0x88C8 | SetPalette | palette id, brightness in % |
| 0x88C9 | SaveVars | record number |
| 0x88CA | RestoreVars | record number, variable address |
| 0x88CC | GetCursorPos | address of X variable, address of Y variable |
| 0x88CD | SetBackground | background sprite id; 0 = use a flat colour set by SetDefBgColor |
| 0x88CE | SetDefBgColor | palette index; call SetBackground(0) first |
| 0x88CF | ClearSprites (ClearAllSprites) | erase all sprites except the background |
| 0x88D0 | DrawSprite | sprite id, group id, pointer to an array of coordinates |
| 0x88D1 | ClearSprite | sprite id, group id |
| | FlushScreen | restore the screen |

Further names exist in the symbol table without documentation (SaveData,
LoadData, Print, InitString, TextOut, SetFont, SetTextAlign, GetSysInfo,
ScrollScreen, TransformSprite, SetShadingTable, MoveAnimation,
ScaleAnimation, CreateSprite, MoveSprite, DebugTrace, SuspendTimer,
EnableLibrary, SetSoundVolume, Set/GetPaletteFragment,
GetResourcePaletteFragment, SmackerStart/Stop/Suspend, GetAnimInfo,
GetButton, SuspendAnimation, …).

**Pages** ("libraries") are the scene containers (`W4/WarcrNNN/*.rsc`),
loaded and unloaded by id. `book.ini` `[Common] StartUp=99` is the first page.

**Group id** is set by DrawSprite and given again to ClearSprite. All
sprites that remain after an animation ends have group id 0.

## Argument kinds

| kind | meaning |
|---|---|
| Constant | literal value |
| Variable | a variable's value |
| [Variable] | pointer to a variable (indirection) |
| Reference | the address of a variable |
| Animation id / Script id / Button id / Group id | resource ids |

## Operators and statements

`++` `--` `=` `+` `-` `*` `/` `%`, `abs`, square root, negate, `and`, `or`,
`xor`, `not`, `Random`.

- **Run script**: script id, plus up to three optional data arguments.
- **Call**: call a system function (above). **Return**.
- **If** / **Old_If**.
- **Comparisons** `>` `>=` `<` `<=` `!=` (and presumably `==`): compare two
  values and assign the result to a third variable.
- **While variable**: loop while variable ≠ 0.
- **Old_While condition**: loop until the condition holds.

## Standard scripts (event handlers)

- **On AnimationEnd**: Arg1 = id of the finished animation; Arg2 = type
  (0 = ordinary, 1 = "reference track"). Arguments arrive in `Arg1`,
  `Arg2`.
- The `EVNT` resources are named after events (`xAnimationStart`,
  `xAnimationEnd`, `xLButtonUp`, `xRButtonUp`, `xKeyUp`, `xMouseIn`,
  `xLibraryLoad`, `xSmackerFrame`, `xSmackerEnd`, …), so presumably each one
  binds an event to a script.
