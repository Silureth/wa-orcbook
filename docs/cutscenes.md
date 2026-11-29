# Cutscenes: which page plays what

Pages 101–131 are the "Cut Scenes" block of the developers' service menu
(page 99). They come in two kinds:

- **Smacker pages** play a video from `W4\Cut_Scenes`, then continue to
  a fixed page.
- **Close-up pages** are drawn by the engine itself (ANIM programs and
  bitmaps, like any adventure page): a zoomed-in view of a poster, a
  bulletin board or a rat hole. They return to the page they came from
  (`__PageNext = __PagePrev`).

Page 100 is the main menu (title screen), not a cutscene.

All of this comes from the page scripts (`wa-tool scripts ../W4`) and
BOOK.INI.

## How a page finds its video

1. The adventure page sets `__PageNext` to the cutscene page (101–127),
   either from a hotspot action, a conversation choice or its
   `LinearIn` script, and leaves.
2. The cutscene page's `_FadeIn` sets `CutScene = N` and calls
   `_SmakerStart(CutScene)`, which calls `SmackerStart(N, 0, 0, 0, 2)`.
3. The engine looks `N` up in BOOK.INI `[Smacks]` (`N=w4\Cut_Scenes\file.smk`)
   and plays the file. The names in BOOK.INI differ in case from the
   files on disk, so the lookup ignores case.
4. On `xSmackerEnd` (or a click to skip), the page continues to its fixed
   next page.

The 17 cutscene pages and the 20 video files map like this. Page 108
plays two videos and page 125 three:

| Page | `[Smacks]` id | File | Entered from | Continues to |
|---|---|---|---|---|
| 101 | 1 | Mix_complete01.smk (intro) | 100, New Game | 1 |
| 103 | 3 | Mix_complete03.smk | 5 | 6 |
| 107 | 7 | Mix_Cs07.smk | 8 (conversation) | 14 |
| 108 | 8, then 81 | Mix_complete08.smk, Mix_081.smk | 17 (exit to 21, if inventory item 23 ≠ −1) | 15 |
| 109 | 9 | Mix_complete09.smk | 22 | 23 |
| 110 | 10 | Mix_complete10.smk | 22 | 22 |
| 111 | 11 | Mix_complete11.smk | 27 | 28 |
| 115 | 15 | Mix_complete15.smk | 31 | 28 |
| 116 | 16 | Mix_complete16.smk | 10 (conversation) | 10 |
| 117 | 17 | Mix_complete17.smk | 27 (exit to 28, if inventory item 64 is set and 47 isn't) | 41 |
| 121 | 21 | Mix_Cs21.smk | 52 | 47 |
| 122 | 22 | Mix_complete22.smk | 47 | 8 |
| 123 | 23 | Mix_complete23.smk | 55 | 55 |
| 124 | 24 | Mix_complete24.smk | 56 | 57 |
| 125 | 251, 252, 253 | CS25_A.smk, CS25_B.smk, CS25_C.smk | 57 | back to 57 |
| 127 | 27 | Mix_complete27.smk (ending) | 57 | 100 (main menu) |
| 151 | 51 | Mix_Cs_.smk | 100 (main menu) | 100 |

`SmackerStart(251, …)` also appears in most cutscene pages, but only as
a commented-out line.

## Close-up pages

| Page | What it is | Entered from |
|---|---|---|
| 102 | Bulletin board / Grom poster (Eye) | 3 |
| 104 | Close-up (S04_*) | 6 |
| 105 | Close-up (plates, S05_*) | 12 |
| 128 | Door, first time only (Sc0103) | 3 |
| 130 | Rat hole (Eye) | 1 |
| 131 | Close-up (A02, A03) | 32 |

No script in this build enters pages **106, 112–114, 118–120 or 129**;
only the service menu reaches them. Traces of them remain: Warcr099's
page load/free rules list 106, 112–114 and 118–120, and pages 13 and 9
check for a return from 106 and 129. They were probably cut or not yet
wired up when the build was made. Page 129 looks like an interactive
variant of page 9 (Warcr099 maps 129 to 9 when reloading) (hotspots: dead orc, shield, necklace, spear).

## Diagram

Blue boxes are Smacker cutscenes, green ones close-ups; a dashed arrow
returns to the page it came from.

```mermaid
flowchart LR
  classDef smk fill:#dbeafe,stroke:#1d4ed8,color:#111
  classDef close fill:#dcfce7,stroke:#15803d,color:#111
  classDef menu fill:#f3f4f6,stroke:#6b7280,color:#111

  M100[100 main menu]:::menu
  C101[101 intro<br/>Mix_complete01]:::smk
  C151[151<br/>Mix_Cs_]:::smk
  C103[103<br/>Mix_complete03]:::smk
  C107[107<br/>Mix_Cs07]:::smk
  C108[108<br/>Mix_complete08 + Mix_081]:::smk
  C109[109<br/>Mix_complete09]:::smk
  C110[110<br/>Mix_complete10]:::smk
  C111[111<br/>Mix_complete11]:::smk
  C115[115<br/>Mix_complete15]:::smk
  C116[116<br/>Mix_complete16]:::smk
  C117[117<br/>Mix_complete17]:::smk
  C121[121<br/>Mix_Cs21]:::smk
  C122[122<br/>Mix_complete22]:::smk
  C123[123<br/>Mix_complete23]:::smk
  C124[124<br/>Mix_complete24]:::smk
  C125[125<br/>CS25_A/B/C]:::smk
  C127[127 ending<br/>Mix_complete27]:::smk

  M100 -- New Game --> C101 --> P1((1))
  M100 --> C151 --> M100
  P1 -. Eye: rat hole .-> X130[130 rat hole]:::close
  P3((3)) -. bulletin board .-> X102[102 bulletin board]:::close
  P3 -. door, first time .-> X128[128 door]:::close
  P5((5)) --> C103 --> P6((6))
  P6 -.-> X104[104]:::close
  P8((8)) -- conversation --> C107 --> P14((14))
  P10((10)) -- conversation --> C116 --> P10
  P12((12)) -.-> X105[105]:::close
  P17((17)) --> C108 --> P15((15))
  P22((22)) --> C109 --> P23((23))
  P22 --> C110 --> P22
  P27((27)) --> C111 --> P28((28))
  P27 --> C117 --> P41((41))
  P31((31)) --> C115 --> P28
  P32((32)) -.-> X131[131]:::close
  P47((47)) --> C122 --> P8
  P52((52)) --> C121 --> P47
  P55((55)) --> C123 --> P55
  P56((56)) --> C124 --> P57((57))
  P57 -.-> C125
  P57 --> C127 --> M100
```

## The remastered videos

The files in `W4\Cut_Scenes` are the fan "Cutscenes Remaster Project"
(the files are dated 2016–2025), not the leak's originals. They run at 12 fps and use Bink audio
(DCT) inside Smacker, which the old SMACKW32.DLL can't play. That's why
the remaster's FAQ says PlayWin needs a newer Smacker DLL. orcbook
decodes them itself (`docs/smacker.md`), so it needs no DLL. It also
plays the leak's original cutscenes (Smacker DPCM audio); the README's
"Cutscene sets" section explains how to keep both and switch.
