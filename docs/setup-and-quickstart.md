# Setup, Quick Start & Save Migration Guide

> **Important:** This repository (**Mandy**, `github.com/MandyFR/mandy`) contains **only** the open-source `leonida.exe` compatibility layer (`GPL-3.0-or-later`). It contains **no** game files, assets, or proprietary SDK DLLs.

---

## 1. Prerequisites & Folder Layout

To run the game, you need **two things**:
1. **Your unpacked game folder** containing `game_scarlett_master.exe`, the `.rpf` archives (`appdata0.rpf`, `common.rpf`, `levels.rpf`, etc.), and `data\ttdb\graphics\ttdb_graphics.ttpf` (`34,411,776` bytes).
2. **The full Leonida runtime folder** (which includes `configure.cmd`, `series-s.cmd`, `series-x.cmd`, `options.ini`, `bin\dlss\` and `bin\fsr\`).

> [!WARNING]
> **Download a `...-FULL.zip` release package (not "Source code (zip)")!**
> Download the **`...-FULL.zip`** for your channel from [**Releases**](https://github.com/MandyFR/mandy/releases/latest) for a first install, or extract **`...-UPDATE.zip`** over an existing `Leonida\` folder to update without losing saves or caches.

Expected `Leonida\` folder layout:
```text
Leonida\
├── configure.cmd
├── series-s.cmd
├── series-x.cmd
├── options.ini
├── controls.ini          (optional — see docs/controls.example.ini)
├── game-dir.txt          (created by configure.cmd)
├── mods\                 (optional — drop .dll / .asi trainers here)
├── mfg\                  (optional — drop external winmm.dll / MFGUnlocker.dll here; also needs bin\streamline\ and LEONIDA_MFG_UNLOCKER=1)
└── bin\
    ├── leonida.exe          <-- replace this with the Mandy release binary
    ├── launch.ps1
    ├── SDL3.dll          (optional — not in the package; for Switch Pro, 8BitDo and generic pads, see docs/controls-and-input.md §3)
    ├── dlss\               (DLSS; can also hold the Streamline DLLs)
    ├── streamline\         (optional — NVIDIA Streamline: sl.interposer.dll, sl.common.dll, sl.dlss_g.dll, sl.reflex.dll, sl.pcl.dll; needed by MFG Unlocker, also what DLSS frame generation uses by default on RTX 40/50)
    ├── fsr\
    └── mfg\                (optional — MFG Unlocker winmm.dll, alternative to Leonida\mfg\)
```

---

## 2. Step-by-Step First Launch

### Step 1 — Point Leonida to your game folder
Double-click **`configure.cmd`** inside your `Leonida\` folder and select your unpacked game directory (the folder containing `game_scarlett_master.exe`). This writes `game-dir.txt`.

### Step 2 — Apply the NVIDIA Shader Heap Fix (NVIDIA GPUs only)
By default, NVIDIA's D3D12 driver limits the shader heap to **512 MiB**, which causes **`exit -2005270523` (`0x887A0005` Device Removed)** right after the loading screen.

With Mandy's `leonida.exe`, you **do not** need NVIDIA Profile Inspector. Open **Windows PowerShell as Administrator** and run **one** line (replace the path with your actual `Leonida\bin\leonida.exe` path):

- **For cards with more than 8 GB VRAM** (RTX 3060 12GB, 3080 10GB, 3080 12GB, 3090, 4070+, 5070+, 5080, 5090):
  ```powershell
  & "C:\path\to\Leonida\bin\leonida.exe" nv-profile --mb 2048
  ```
- **For 8 GB VRAM cards and smaller** (RTX 3060 Ti, 3070, 3070 Ti, 4060, 4060 Ti 8GB):
  ```powershell
  & "C:\path\to\Leonida\bin\leonida.exe" nv-profile --mb 1024
  ```

*(You can check the current setting anytime without admin rights using `& "C:\path\to\Leonida\bin\leonida.exe" nv-profile`.)*

### Step 3 — Laptop / Dual-GPU Users: Dedicated GPU Selection
Since **v1.1.8 (#852)**, `leonida.exe` automatically prefers high-performance hardware D3D12 adapters that support Enhanced Barriers and skips integrated GPUs that lack it. If your laptop still routes `leonida.exe` to an iGPU (e.g., `exit -1073740791` / `WaterTarget`), also set it manually:
1. Open **Windows Settings > System > Display > Graphics**.
2. Click **Add desktop app** and select `Leonida\bin\leonida.exe`.
3. Set GPU preference to **High Performance** (your dedicated RTX / Radeon GPU).

### Step 4 — Choose `series-s.cmd` or `series-x.cmd` by VRAM

| GPU VRAM | Recommended Launcher | Streaming budget (launcher or `F1`) | Recommended `F1` Menu Settings |
|---|---|---|---|
| **16–32 GB** (RTX 4080/4090/5070 Ti/5080/5090, RX 7900/9070 XT) | `series-x.cmd` | default | DLSS/FSR Quality, Frame Gen 2x–4x, Reflex On |
| **12 GB** (RTX 3060 12GB, 4070, 5070, RX 6700 XT / 9060 XT) | `series-s.cmd` *(or `series-x.cmd`)* | default (no automatic lowering at 12 GB; a low budget can trigger the `+0x2279daa` crash) | DLSS/FSR Quality or Balanced, Frame Gen 2x |
| **8–10 GB** (RTX 3070, 3070 Ti, 3080 10GB, 4060 Ti 8GB) | **`series-s.cmd`** | default (automatic on 8 GB: a third of the card's memory; a 10 GB card keeps the title's budget) | DLSS Quality or Balanced, Frame Gen 2x, Texture Detail Default/-1 |
| **6 GB** (RTX 2060, 3060 Laptop, 4050 Laptop — *tight!*) | **`series-s.cmd`** | default (automatic: a third of the card's memory; a budget far below it can trigger the `+0x2279daa` crash) | DLSS Performance, Texture Detail -2, close browsers/overlays |

> [!NOTE]
> **Do I always launch via `series-s.cmd` or `series-x.cmd`?**
> Yes! Do **not** double-click `leonida.exe` directly — `series-s.cmd` and `series-x.cmd` set `LEONIDA_CACHE_DIR`, `LEONIDA_DATA_DIR`, `LEONIDA_DLSS_PATH`, and `LEONIDA_FSR_PATH`. You can right-click `series-s.cmd` or `series-x.cmd` and click **Send to > Desktop (create shortcut)** for one-click launching.
>
> **Prefer separate one-click launchers for KB+M, Xbox, and PlayStation gamepads?** See [docs/launchers/README.md](launchers/README.md) for pure-ASCII `.bat` templates with matching on-screen prompts (`keys` / `xbox` / `playstation` + DualSense adaptive triggers).

### Step 5 — The First Start Prepares the Pipelines
Before the game window opens the first time, `leonida.exe` translates the game's shaders, puts the pipeline recipes shipped with it (`pipeline-recipes.bin`) into your pipeline book and makes every pipeline of it, in processes of its own (`leonida.exe first-start`); the console or the launcher shows the progress. It can take about 30 minutes on a mid-range card. It is done once per shipped list, and again for a new translation or driver, a leonida build that names compiled pipelines otherwise, or other replacement shaders (a folder `LEONIDA_SHADER_REPLACE` names; none by default): after a translation or replacement change that pass goes over the whole list again and compiles only what has no compiled file; after a driver update it compiles the whole list again (compiled pipelines are kept per driver). After a session in which the game met pipelines the list did not hold, the next start makes those before the game (`pipelines: the game met pipelines while playing that are not made yet`). When nothing is due, the start says `pipelines: the list was made before, nothing to make` and goes on. In the game, only a pipeline the list never saw is compiled, when the game first needs it; it is written in your book for the next start. The first start needs `pipeline-recipes.bin` beside `leonida.exe`: without it, it does nothing.

Right after the title starts, it lands on its idle screen, which can look like a plain grey screen that waits for a **Start** press — that is expected, not a hang. Press **Enter** (keyboard) or **Start**/**A** (controller) to continue to the title menu.

---

## 3. Updating GPU Drivers, Moving the Cache, or Updating `leonida.exe`

- **Driver updates:** Compiled pipelines are kept per GPU and driver version (`cache\pipelines\blobs-<vendor>-<device>-<driver>-<hash>`), so a driver update starts a fresh folder (the first start makes the list again) and the earlier driver's folder of the same GPU is removed by itself. Folders of earlier builds (`blobs-windows-v1-...`, the legacy `cache\pipelines\blobs\`) are not read any more: you can delete them to reclaim disk space.
- **Move pipeline cache to another drive (#512):** Set `LEONIDA_PIPELINE_CACHE_DIR=D:\leonida-pipelines` or add `pipeline_cache_dir = D:\leonida-pipelines` in `data\7952987A\settings.ini`.
- **Faster first compilation on Windows:** Optionally run `2b-Optional-Defender-Exclusion-RunAsAdmin.bat` (included in Windows zips) to exclude `cache\pipelines` from real-time antivirus scans.
- **Deleting `Leonida\cache` never touches your saves** — saves always live in `Leonida\data\`.

---

## 4. Migrating Game Saves (from or to another port)

Saves are **100% compatible** between Leonida and the other ports of the game that use the same Xbox save container format — **as long as you copy BOTH `saves` and `storage` into the exact folder level**:

1. **Close the game completely.**
2. Open your source save directory:
   - the `7952987A` folder in the other port's data folder, often `%LOCALAPPDATA%\<its name>\data\7952987A\`
3. Copy **both** the **`saves`** folder and the **`storage`** folder.
4. Paste both folders into the active data directory's `7952987A` folder:
   - **Bundled-launcher example** (`series-s.cmd` / `series-x.cmd`): `Leonida\data\7952987A\saves\` and `Leonida\data\7952987A\storage\`, because those launchers set `LEONIDA_DATA_DIR` to the package's `data` folder.
   - **Custom launcher / custom data directory**: `<data_dir>\7952987A\saves\` and `<data_dir>\7952987A\storage\`, where `<data_dir>` is the effective `LEONIDA_DATA_DIR` value. Run `leonida.exe config` in the same environment to see it.



> [!IMPORTANT]
> If you only copy `saves` without `storage`, or accidentally create an extra nested folder (`Leonida\data\7952987A\7952987A\saves`), the game will treat the profile as empty, start from scratch, and overwrite it! Always keep a backup copy first.

**A `saves-set-aside` folder beside `saves`.** The game replaces only the save it goes on from. Any other that is in the place
of a new one is moved to that folder as it was: one that could not be read as the game asked for it, because another program
held it, one that is damaged, or one that a synchronised folder brought while the game was running. The new save is made all
the same, and the game says on the screen that it kept the other. What another program still holds stays where it is, and is
moved at a later save. Nothing in the folder is ever deleted. To try one again, close the game, put its folder back under
`saves\0009000000000001\<the long folder>` without the number at the end of its name (`SARC0015~f3ad35e1a05a7da0.0` becomes
`SARC0015~f3ad35e1a05a7da0`), and take out the folder of that name that is there first.

**A `v<number>.old-<mark>` folder in each save.** The save before the last one stays there until the next is made. The game goes
back to it by itself where the last one is damaged, or where an antivirus took a file of it away. The mark says which save took
its place, so that it is not mistaken for one that a synchronised folder brings from another PC.

---

## 5. Using `leonida` Inside AmericasLauncher (Optional)

Leonida does not require an external launcher, but if you want to build and launch Mandy from **AmericasLauncher** (credit to `u/xI_AM_AFRICAx`):

1. Close **AmericasLauncher**.
2. Open `<AmericasLauncher>\Data\runners.json` in Notepad.
3. Add a comma `,` after the last `}` entry before the closing `]`, and add:
   ```json
   {
     "id": "leonida",
     "name": "Mandy",
     "gitUrl": "https://github.com/MandyFR/mandy.git",
     "dependencies": [
       { "name": "Git", "wingetId": "Git.Git", "check": "command:git" },
       { "name": "Visual Studio Build Tools (C++)", "wingetId": "Microsoft.VisualStudio.2022.BuildTools", "check": "vsbuildtools" },
       { "name": "Rust (rustup)", "wingetId": "Rustlang.Rustup", "check": "command:rustup" }
     ],
     "buildCommands": [
       "cargo build --release -p leonida"
     ],
     "exe": "target\\release\\leonida.exe",
     "launchArgs": "run \"{gameExe}\" --execute",
     "notes": "Mandy build of leonida (github.com/MandyFR/mandy). Not the original author's original leonida or another fork.",
     "recommended": {}
   }
   ```
4. To skip the intro video as the package's `series-x.cmd` / `series-s.cmd` do, end `launchArgs` with ` -- -skipToIIS`: `"launchArgs": "run \"{gameExe}\" --execute -- -skipToIIS"` (everything after `--` goes to the game). Leave it out to keep the intro.
5. Note that when launching outside `Leonida\bin\`, you must also point `LEONIDA_DLSS_PATH` and `LEONIDA_FSR_PATH` to the folders from the Leonida runtime package.

---

## 6. MFG Unlocker and Streamline DLSS Frame Generation

Use this when you want DLSS Frame Generation / Multi-Frame Generation through [MFG Unlocker](https://github.com/dashdogy/MFG-Unlocker) (typically on RTX 30-series cards), or the built-in unlocker on RTX 40/50. An external unlocker hooks NVIDIA Streamline, not leonida's own NGX path. (On RTX 40/50, Streamline is the default path of DLSS frame generation, unlocker or not: [frame-generation.md](frame-generation.md).) The Streamline backend was merged in #133; from v1.1.7 it is picked automatically for the unlocker when the files are there (#492, #438, #473).

Set this in `Leonida\bin\launch.ps1` (or in the shell before `leonida.exe run`), or turn on **Advanced → More generated frames (MFG Unlocker)** in the `F1` menu:

```powershell
$env:LEONIDA_MFG_UNLOCKER = '1'
```

You do not also have to set `LEONIDA_FG_BACKEND=streamline`. If that variable is unset, and the Streamline DLLs plus an external unlocker DLL are found, leonida picks the Streamline backend itself and logs `frame generation: Streamline backend picked for MFG Unlocker`. If a file is missing, the log names it and the folders searched, and the backend stays as it is (the NGX path, which the unlocker does not hook). When Streamline is missing, the external unlocker DLL is also not loaded, so NGX does not fail with `0xBAD00001`. Setting `LEONIDA_FG_BACKEND` yourself, including to `ngx`, always wins over that pick.

On RTX 40 Ada and RTX 50 Blackwell, `LEONIDA_MFG_UNLOCKER=1` enables leonida's built-in unlocker (`2x`–`6x`) when no external DLL is present; no `winmm.dll` is required then. Turn it on before starting the game: through Streamline, the most frames an RTX 40 generates is fixed when the device is made.

1. **Unlocker DLL (external).** With `LEONIDA_MFG_UNLOCKER=1`, leonida loads the first of these that exists, before the D3D12 device or Streamline starts. In each folder it looks for `winmm.dll`, then `MFGUnlocker.dll`:
   - `<exe dir>\mfg\` (for example `Leonida\bin\mfg\`)
   - `<exe dir>\..\mfg\` (for example `Leonida\mfg\`)
   - `%LOCALAPPDATA%\leonida\mfg\`
   - `%LOCALAPPDATA%\leonida\mfg-unlocker\`
   - the same two folders another port keeps under `%LOCALAPPDATA%`
   - then `<exe dir>\winmm.dll` (beside `leonida.exe`)

   Or set `LEONIDA_MFG_UNLOCKER_DLL` to the full path of that DLL (this alone is enough; `LEONIDA_MFG_UNLOCKER=1` is then not required). A `winmm.dll` beside `leonida.exe` is also the delay-loaded proxy; if that file is already loaded, it is reused as the unlocker.

2. **Streamline DLLs (NVIDIA-signed).** Put all of these in one folder:
   `sl.interposer.dll`, `sl.common.dll`, `sl.dlss_g.dll`, `sl.reflex.dll`, `sl.pcl.dll`, and `nvngx_dlssg.dll`.

   The folder is `LEONIDA_STREAMLINE_DIR` if that is set; otherwise the first of `<exe dir>\streamline`, `<exe dir>\dlss`, and `LEONIDA_DLSS_PATH` that holds `sl.interposer.dll`. leonida checks the Authenticode signature of `sl.interposer.dll` before loading it (`LEONIDA_STREAMLINE_VERIFY=0` skips the check). Anything missing: a warning, and leonida's own NGX path generates instead (the unlocker then typically stays on "Waiting for an active DLSS-G wrapper").

   The DLSS Super Resolution model (`nvngx_dlss.dll`) can stay in the usual `bin\dlss` folder even if Streamline is in `bin\streamline`: Streamline is also given that model folder as a plugin search path (#1080, #1250).

   With the `ngx` backend (no Streamline), `nvngx_dlssg.dll` must be in `bin\dlss\` (`LEONIDA_DLSS_PATH`) as well, beside `nvngx_dlss.dll`. Otherwise NGX loads the driver's own copy (310.2.1) and DLSS frame generation fails with `0xbad00005` (InvalidParameter); the launcher's DLSS runtime installs the package's (310.9.16).

3. **In game.** In the `F1` menu, set the frame generator to DLSS and turn frame generation on. Then choose the multiplier in the **MFG Unlocker menu** (Backspace by default), not only in `F1`.

On some setups an external unlocker stays at 2x even when a higher multiplier is asked for — for example an RTX 30-series card when the title is not on NVIDIA's list. That cap comes from the unlocker / DLSS-G, not from a leonida switch. On RTX 20/30, an external unlocker's NGX detours can also make leonida's DLSS Super Resolution fail with `0xBAD00004` while Streamline frame generation still works (#818, #1080); a warning is logged.

`LEONIDA_FG_BACKEND` also accepts `sl` as a synonym of `streamline`.
