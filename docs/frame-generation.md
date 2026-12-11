# Frame generation: MFG Unlocker and OptiScaler found automatically

leonida generates frames itself (menu → **Frame generation** / **Frame generator**). On RTX 20/30 cards, where
NVIDIA's DLSS frame generation does not run, players can add two third-party tools themselves: **OptiScaler**
(stands in for DLSS-G and makes the frames with Intel's XeFG) and **MFG Unlocker** (raises XeFG past 2x). The
community method was worked out by maraciuca and ProcyonVan.

leonida ships neither tool and never downloads them: each comes from its own release under its own licence. This
page says what leonida does when it finds them.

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
| RTX 40 | **not used** (DLSS-G 2x of its own; reported in the log) | Streamline backend picked |
| RTX 50 | **not used** (multi frame generation of its own; reported) | Streamline backend picked |
| other (GTX, AMD, Intel) | not used | Streamline backend picked if Streamline's files are there |

OptiScaler generating from other inputs (`FGInput=upscaler`, `fsrfg`, ...) changes no backend: leonida says to keep its
own frame generation off. A missing Streamline file, a named `ngx` backend with `FGInput=dlssg`, and a DLSS preset
forced in `OptiScaler.ini` are warned of.

An unlocker on RTX 20/30 without OptiScaler's DLSS-G route is warned of at the start (its own DLSS-G start can fail
there). With frame generation on through Streamline and no generated frame shown for 600 presents (about ten
seconds), the log says so once and the menu's frame generation status says the generator did not start (never with
OptiScaler, whose frames are not in DLSS-G's count).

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
  tool found (path, version, `FGInput`/`FGOutput`), what was chosen and why, and the backend. A stock folder prints
  nothing.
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
  `not_for_this_card`, `none`. `backend_why`: `named`, `optiscaler`, `mfg_unlocker`, `default`. `route`: `off`,
  `through_streamline`, `its_own`. `mfg_unlocker` / `optiscaler` are `null` when not found, `ini` when there is no
  `OptiScaler.ini`. Run it with the same environment the game gets (`LEONIDA_MFG_UNLOCKER`, `LEONIDA_FG_BACKEND`).
