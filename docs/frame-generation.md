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
