# Frame generation: MFG Unlocker and OptiScaler found automatically

leonida generates frames itself (menu → **Frame generation** / **Frame generator**). On RTX 20/30 cards, where
NVIDIA's DLSS frame generation does not run, players can add two third-party tools themselves: **OptiScaler**
(stands in for DLSS-G and makes the frames with Intel's XeFG) and **MFG Unlocker** (raises XeFG past 2x). The
community method was worked out by maraciuca and ProcyonVan.

leonida ships neither tool and never downloads them: each comes from its own release under its own licence. This
page says what leonida does when it finds them, and which path its own DLSS frame generation takes.

## DLSS frame generation: NVIDIA Streamline, then leonida's own path

On an RTX 40 or 50, DLSS's generated frames go through **NVIDIA Streamline** by default: DLSS-G presents and spaces
them itself. leonida's own path (NGX) is the fallback. On an RTX 4070 Laptop at 1440p, 2x, PresentMon gives an
average jump from one shown interval to the next of 3.0 ms through Streamline against 24.3 ms on the own path, whose
frames arrive in pairs, for 20.8 title frames a second against 22.1 (2026-12-15 and 16, one run each).
An RTX 4060 (1080p, an older build, a virtual display adapter active) showed the opposite the same day: 15.6 frames a
second shown through Streamline at 2x, 32.0 on the own path. The default of each family is one constant of
`crates/leonida-gpu/src/slfg/choice.rs` (`RTX_40`, `RTX_50`).

| | Path |
|---|---|
| `LEONIDA_FG_BACKEND` set, or a path picked in the menu (**Frame generation pacing**) | that one, always |
| RTX 40/50, Windows, Streamline's files complete | Streamline (RTX 40: 3x and up with the MFG Unlocker, below) |
| RTX 40/50, a file missing | own path; the log, the menu and the launcher name the file |
| RTX 40/50, Streamline showed nothing at an earlier start (`LEONIDA_SL_GIVE_UP=0`: never kept) | own path, until the driver, Streamline or Mandy changes |
| RTX 20/30, other cards, Wine, OptiScaler next to `leonida.exe` | as in "What is chosen" below |

The menu's row is on **auto** until it is touched, and auto is written nowhere (`menu_style.ini` has no `fg_backend`
line); leonida's own path picked there is kept as `fg_backend = own`. An `ngx` in a settings file shared from an older
version was that version's default and is read as auto.

- **Loaded where frame generation is on at the start.** The swap chain has to be Streamline's before frame generation
  is turned on. Turned on later in the menu, DLSS goes through the own path until the next start, and the menu says so.
  `LEONIDA_SL_PRELOAD=1` loads it at every start, DLSS-G off until it is asked for: off by default, since the start is
  then some four seconds longer (an RTX 4070 Laptop) and every present goes through its proxy for nothing. With another
  generator chosen at the start (FSR, MVFG, DittoSR, XeFG) nothing of it is loaded. Only the game's process loads it,
  not the ones that make pipelines.
- **Another generator picked in the menu** presents through Streamline's swap chain, DLSS-G off and its resources
  freed; picking DLSS again gives it back.
- **When it does not start** (a file or its signature refused, DLSS-G not supported, the swap chain not its proxy),
  the own path generates in the same run: `frame generation: Streamline is not used in this run (<why>)`.
- **When it starts and shows nothing**, DLSS-G is switched off and on again, as before. Unless
  `LEONIDA_SL_GIVE_UP=0`, after three such cycles and a cooldown (about 30 s of play at 20
  frames a second) without one generated frame since the start, the own path takes over on the same device, and
  `streamline\no-frames.txt` in the data folder keeps it for the next starts, for one driver, one Streamline and one
  build of Mandy; it is deleted once Streamline generates again. Without the window's focus Streamline generates
  nothing and no cycle is made; after 5 s so, the own path has the frames until the focus is back. For the rest of the
  run, and not kept, after 600 presents that had its inputs and at which it was never on (Reflex, a call or its options refused). The own path is DLSS's,
  or FSR's 2x where DLSS cannot generate by itself: an RTX 20/30 whose MFG Unlocker shows nothing. Only for a path
  nobody named, never with OptiScaler.
- **3x and up on an RTX 40**, with the built-in MFG Unlocker, go through Streamline too. DLSS-G refuses more frames
  than `nvngx_dlssg.dll` gives as its most when Streamline takes the device: one, below RTX 50. The gate the built-in
  MFG Unlocker opens is another check and does not change that number, however early it is opened. With the unlocker on
  before the start, leonida then raises the number too, in the loaded file and before Streamline reads it; with a file
  it does not know, or the unlocker turned on during the run, Streamline stays at 2x. The menu never shows a 3x that
  does not run. On an RTX 4070 Laptop at 1440p, 3x: 61.2 frames a second shown and a jump of 1.7 ms, against 59.5 and
  14.2 ms on the own path, which had fewer of the title's frames over 100 ms (10 against 18; 2026-12-16, one run
  each). `RTX_40_PAST_2X` in `choice.rs` gives 3x and up back to the own path.

## What is detected, and how

At every start (`leonida run`, before the D3D12 device is made) and on `leonida fg-tools`:

- **MFG Unlocker** is looked for in leonida's own folders only: `<exe>\mfg\winmm.dll`, `<exe>\mfg\MFGUnlocker.dll`,
  `<exe>\..\mfg\winmm.dll`, `<exe>\..\mfg\MFGUnlocker.dll` (where the launcher installs it), then
  `<exe>\winmm.dll`. The `%LOCALAPPDATA%` folders are searched only when the player asks for the unlocker.
- **OptiScaler** is looked for next to `leonida.exe` under the names its installer uses: `dxgi.dll`, `winmm.dll`,
  `version.dll`, `dbghelp.dll`, `d3d12.dll`, `wininet.dll`, `winhttp.dll`, `OptiScaler.dll`, `OptiScaler.asi`; its
  `OptiScaler.ini` next to it is read (`[FrameGen] Enabled`, `FGInput`, `FGOutput`, `[XeFG] InterpolationCount`,
  `[DLSS] RenderPresetOverride` / `RenderPresetForAll`).
- A file counts as a tool **only by its version resource** (`ProductName` = `MFG Unlocker` / `OptiScaler`, or
  `OriginalFilename` = `MFGUnlocker.dll` / `OptiScaler.dll`), never by its file name: `winmm.dll` and `dxgi.dll` are
  names many mods use. Only the PE headers and the `.rsrc` section are read; nothing is loaded to identify it. The
  version shown is the resource's `ProductVersion` (else `FileVersion`).

## What is chosen

The player's own choice always wins over detection:

| Setting | Effect |
|---|---|
| `LEONIDA_MFG_UNLOCKER=1` (or menu On, or a `.dll` path as the value, or `LEONIDA_MFG_UNLOCKER_DLL`) | Unlocker asked for: the usual search, as before. |
| `LEONIDA_MFG_UNLOCKER=0` (`false`, `off`, `no`, or menu Off) | A found unlocker is kept out. |
| `LEONIDA_FG_BACKEND=ngx` / `streamline` (or the menu's backend) | That backend stands; no automatic pick. |

Started from the launcher, its **MFG-Unlocker** option is the authority. The launcher sets it once per PC, on its
first start with a card detected: on for an RTX 20/30, off for every other card; after that the player's own choice
is kept. PLAY passes it to the game as `LEONIDA_MFG_UNLOCKER`: the unlocker's path when the option is on and the DLL
is found (beside leonida.exe in `mfg\`, or the custom DLL chosen in the launcher), `0` when the option is off, so
the game does not turn on an unlocker it finds by itself in `mfg\`. The launcher's frame generation questions
(`fg-tools`, `recommend`) are asked with the same variable.

With nothing set, by card family:

| Card | MFG Unlocker found | OptiScaler with `FGInput=dlssg` (or `nukems`) |
|---|---|---|
| RTX 20/30 | used, as with `LEONIDA_MFG_UNLOCKER=1` | Streamline backend picked |
| RTX 40 | **not used** (DLSS-G 2x of its own; reported in the log) | Streamline backend picked (it is by default too) |
| RTX 50 | **not used** (multi frame generation of its own; reported) | Streamline backend picked (it is by default too) |
| other (GTX, AMD, Intel) | not used | Streamline backend picked if Streamline's files are there |

OptiScaler generating from other inputs (`FGInput=upscaler`, `fsrfg`, ...) changes no backend: leonida says to keep its
own frame generation off. A missing Streamline file, a named `ngx` backend with `FGInput=dlssg`, and a DLSS preset
forced in `OptiScaler.ini` are warned of.

An unlocker on RTX 20/30 without OptiScaler's DLSS-G route is warned of at the start (its own DLSS-G start can fail
there). With frame generation on through Streamline and no generated frame shown for 600 presents (about ten
seconds), the log says so once and the menu's frame generation status says the generator did not start (never with
OptiScaler, whose frames are not in DLSS-G's count).

## FSR through AMD's own swap chain (experimental)

`LEONIDA_FSR_FG_SWAPCHAIN=1` has FSR's frames shown by the frame interpolation swap chain of AMD's FidelityFX runtime
(the same `fsr` folder, no other file) instead of leonida's own pacer. leonida's pacer presents on the graphics queue:
where the card is the limit, the game's own picture waits there behind the next frame's rendering and the pictures come
in pairs. AMD's swap chain presents from a queue and threads of its own and paces both pictures itself.

- **Chosen at start**, when the first swap chain is made, and only where FSR is what generates then: named
  (`LEONIDA_FRAME_GENERATOR=fsr`, the menu's or the launcher's **FSR**), or the default where DLSS cannot generate; with
  frame generation on; not under Wine or Proton, beside OptiScaler, with Streamline or with XeFG. Otherwise one line says
  why (`AMD's swap chain asked for (LEONIDA_FSR_FG_SWAPCHAIN) and not used (...)`) and everything is as without it.
- **Needs presents with tearing.** AMD's swap chain always presents with tearing where Windows has it, so it is not used
  with `LEONIDA_NO_TEARING=1` or with an output larger than the monitor. That is looked at again each time AMD's swap
  chain would be made again in the run (for a window made again, or back from the plain one as below): where it holds
  by then, AMD's swap chain is given up for the run, with a line. Where the plain one is made anyway it is not looked
  at.
- **Not with black bars.** Where the window's shape is not the output's (a 16:9 output on a 16:10 or 21:9 screen) the
  picture lies between black bars in the swap chain's buffer, which AMD's documentation says the generation does not
  take. AMD's swap chain is then not used, or given up for the run when the bars come later, and leonida's pacer, which
  generates before the bars, shows FSR's frames.
- **Only while it generates.** A present through AMD's swap chain does work when it generates nothing too: a copy on
  its queue, the graphics queue made to wait for it, and its wait for the frame before. That is what AMD's source of it
  does; what it costs in the game has not been measured yet. So it is there only while FSR's
  frames are asked of it. Frame generation can be turned off and on in the menu, and another of leonida's generators
  picked, while the game runs: once that has lasted 120 presents in a row, AMD's swap chain is let go between two
  presents and leonida's plain swap chain is made for the window, the one a run without the switch has. Until then
  AMD's generation is off and the presents (leonida's pacer's too) still go through it. Back on FSR with frame
  generation on, for 120 presents in a row, the plain one is let go and AMD's made again; meanwhile leonida's pacer
  shows FSR's frames. Off and on again sooner than that makes no swap chain. A change waits for the presents sent
  ahead and for the graphics queue to run empty, starts the generator in use anew, and leaves the swap chain in the
  same window, in the display mode it is in, with its frame counter going on. The pictures of frame generation that
  still waited are not shown: the log's `frame generation: let go with the swap chain it presented on (...)` line
  gives their number, and the generated ones are in the count of pictures let go. Where the graphics queue does not
  run empty within 2 s nothing is let go, and the change is asked again 120 presents later, then twice as long each
  time (up to 3840), with a line.
- **The interface** stays in the picture: the runtime is given the picture without it (before the interface composite, or
  before the interface planes) and keeps it still in the generated frame.
- **When it fails** (eight generations refused in a row, or 120 presents that ask for none) it is given up for the run:
  at the next present its swap chain is let go, and leonida's own pacer shows FSR's frames on a plain swap chain, as
  without the switch. Where its generation could not be turned off it is given up too, but its swap chain stays while
  its window does and leonida's pacer presents through it: AMD's documentation wants the generation off before the
  swap chain is destroyed, so it is not destroyed under a generation that may still run.
- **Baselines for a comparison.** Take the sides without AMD's swap chain (frame generation off, leonida's pacer,
  another generator) with the switch unset. In a run with the switch, such a side is the plain swap chain only from the
  log's `AMD's swap chain is let go (...)` line on. Before it (the 120 presents above), and in frames without inputs
  while FSR's frames are still asked for (a menu of the title's, the title's own upscaler), the presents go through
  AMD's swap chain, which by AMD's source does more at each present than a plain one (above): take their times as not
  comparable with a run without the switch until that is measured. A change of swap chain itself stalls the frames
  around it and adds to the count of generated pictures let go. With frame generation off at the start AMD's swap
  chain is never made in the run.
- `LEONIDA_FSR_FG_ASYNC=1` runs the generation on the compute queue, beside the next frame, instead of the graphics
  queue.
- Its `Present` waits for the frame before to be shown, as AMD's documentation says: where the card is the limit the
  game's frames run less far ahead. The log's line says the time spent there.

Log lines that show it works: `FSR frame generation: AMD's swap chain presents, from a queue of its own`, `FSR frame
generation: context made for AMD's swap chain`, `FSR frame generation: first frame given to AMD's swap chain`, `FSR frame
generation: generating through AMD's swap chain`, then every 5 s `FSR frame generation, AMD's swap chain: ...` with the
presents and the pictures shown a second (about twice the presents), the frames generated, refused and without inputs.
A change of swap chain: `FSR frame generation: AMD's swap chain is let go (no frames are asked of FSR | another
generator has the frames | given up for the run); a plain swap chain presents from this present`, and `FSR frame
generation: FSR's frames are asked for again; the plain swap chain is let go for AMD's`, each followed by `display mode:
kept, the swap chain alone was made again for the window` and `swap chain: presenting to a window`. A change put off:
`FSR frame generation: the swap chain could not be let go for the other one (...); it stays, and is asked again in N
presents`.

## Native XeSS frame generation (XeFG), without OptiScaler

leonida can also run Intel's XeSS frame generation itself: pick **XeFG** as the frame generator (menu F1 →
**Frame generator**, the launcher, `frame_generator = xefg` in `settings.ini` or `LEONIDA_FRAME_GENERATOR=xefg`) with
frame generation on. Off by default; nothing of it is loaded unless it is picked.

- **Files.** Intel's `libxess_fg.dll` and `libxell.dll` (XeSS SDK 3.0.2, with Intel's `LICENSE.txt`) in a `xess`
  folder beside `leonida.exe`, or where `LEONIDA_XESS_PATH` says. leonida does not ship them: the launcher downloads
  them from Intel's own GitHub release (`XeSS_SDK_3.0.2.zip`, SHA-256 checked for the archive and each file) only when
  XeFG is picked; the files fall under Intel's licence. Their Authenticode signatures are checked before they are
  loaded (`LEONIDA_XESS_VERIFY=0` skips that). `libxess.dll` (XeSS upscaling) is not needed.
- **Chosen at start.** XeFG is a swap chain: Intel's proxy is made in place of leonida's and generates and paces the
  frames itself. It is fixed when the game starts; a change of the generator in the menu applies at the next start.
- **One generator at a time.** While Intel's swap chain presents, leonida's own frame generation (DLSS, FSR, MVFG,
  DittoSR) and Streamline stay off (Streamline is not loaded at all), and NVIDIA Reflex is paused: Intel's latency
  library XeLL, which XeFG needs, sleeps before each frame itself (`LEONIDA_REFLEX_WITH_XEFG=1` keeps both).
- **2x off Intel cards.** On NVIDIA and AMD cards Intel's SDK makes one frame between two (2x): 3x and 4x asked for
  run at 2x, said in the log and the menu, and the menu and the launcher offer only 2x there. Intel Arc goes up to 4x
  (5x and 6x ask for 4x).
- **Inputs.** Depth and motion vectors are the copies leonida takes at its upscaler's dispatch, as for its own
  generators: XeFG needs leonida's upscaler (DLSS, FSR or DittoSR); with the title's own, generation pauses. The
  picture without the interface (HUD-less) is the one before the title's interface: the copy before its interface
  composite, or the first plane of the present when the interface comes as planes over it. Where the picture is
  scaled or letterboxed to the window (16:9 output on a 16:10 monitor, an exposure offset, another size), it goes
  through a texture of leonida's with the back buffer's geometry: the copy drawn as the first plane is, or the back
  buffer copied once the first plane is in it and before the interface planes.
- **When it cannot start.** Without the DLLs, or when Intel's swap chain cannot be made, the log says so once
  (`XeSS frame generation: not started (...)`), the menu says why, and the game runs without frame generation.
- **OptiScaler next to `leonida.exe`.** It has its own swap chain proxy and its own XeFG route: native XeFG steps
  aside (`XeSS frame generation: native XeFG skipped, OptiScaler is next to leonida.exe`) and everything above about
  OptiScaler stands.

Log lines that show it works: `XeSS frame generation: Intel's libxess_fg.dll and libxell.dll loaded`, `XeSS frame
generation: Intel's swap chain presents` (with the multiplier), `XeSS frame generation: first frame tagged (depth,
motion vectors, HUD-less picture, constants)`, `XeSS frame generation: generating (first generated frame
presented)`, then every 5 s the presents and pictures shown a second (pictures about twice the presents while it
generates at 2x), the frames without inputs, those without a HUD-less picture, those tagged with the copy before the
interface composite or with leonida's own HUD-less picture, and XeLL's waits. The overlay's frame generation badge
reads `XeFG FG 2x` while it generates.

The port follows a GPL-3.0 project, credited in the README.

## How to check

- The log (`play.log`) and the console have one line starting `frame generation tools:` with the card family, each
  tool found (path, version, `FGInput`/`FGOutput`), what was chosen and why, and the backend. A folder with neither
  tool has no such line; on an RTX 40/50 it has the one that says whether Streamline was picked, and why not.
- `leonida fg-tools` prints the same line without starting the game; `leonida fg-tools --json` prints one line of
  JSON for the launcher:

  ```json
  {"card":"rtx20_30","mfg_unlocker":{"path":"C:\\Leonida\\mfg\\MFGUnlocker.dll","version":"1.7.3"},
   "optiscaler":{"path":"C:\\Leonida\\bin\\dxgi.dll","version":"0.9.5","ini":{"enabled":true,"fg_input":"dlssg",
   "fg_output":"xefg","interpolation":4,"dlss_preset":null,"route":"through_streamline"}},
   "chosen":{"mfg_unlocker":true,"mfg_unlocker_why":"auto","backend":"streamline","backend_why":"optiscaler"},
   "note":"...","lines":[{"level":"info","text":"..."}],"summary":"frame generation tools: ..."}
  ```

  `card`: `rtx50`, `rtx40`, `rtx20_30`, `other`. `mfg_unlocker_why`: `asked`, `said_off`, `auto`,
  `not_for_this_card`, `none`. `backend_why`: `named`, `optiscaler`, `mfg_unlocker`, `rtx_40_50`, `default`. `route`: `off`,
  `through_streamline`, `its_own`. `mfg_unlocker` / `optiscaler` are `null` when not found, `ini` when there is no
  `OptiScaler.ini`. Run it with the same environment the game gets (`LEONIDA_MFG_UNLOCKER`, `LEONIDA_FG_BACKEND`).
