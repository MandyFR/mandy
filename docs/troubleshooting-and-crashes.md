# Troubleshooting, Exit Codes & Crash Address Self-Diagnosis

Use this guide to diagnose any startup error, exit code, or mid-game crash in seconds using `Leonida\logs\play.log` and `Leonida\data\7952987A\crashes.log`.

**The game is gone and `crashes.log` has nothing new?** Then it did not crash: it was ended. `Leonida\data\7952987A\last-steps.txt` says by what, on its last lines (`the end: window closed, Alt and F4 held`, `the end: the title exits`, `the end: the card failed: ...`...); with no "the end" in it, it was ended from outside (Task Manager, another program). Its first line says when the title's last update was and where it was: long before the end, the game had frozen first. Those of the three runs before are beside it (`last-steps.1.txt` is the one before this).

---

## 1. Quick Exit Code Lookup Table

| Exit Code (Decimal) | Hex Code | Meaning | Primary Fix |
|---|---|---|---|
| **`-2005270523`** | `0x887A0005` | `DXGI_ERROR_DEVICE_REMOVED` (GPU hung / driver reset) | **NVIDIA:** Run `leonida.exe nv-profile --mb 2048` (or `1024`) as Admin.<br>**AMD / Low VRAM:** Use `series-s.cmd`, leave `stream_budget = default` (automatic; a budget far below it can trigger the `+0x2279daa` crash, section 3), lower **Texture Detail**, delete `Leonida\cache`. |
| **`-2005270522`** | `0x887A0006` | `DXGI_ERROR_DEVICE_HUNG` | See section 2A. Include the removal reason and DRED output from `play.log` when reporting the hang. |
| **`-1073741819`** | `0xC0000005` | Access violation | If `crashes.log` names `amdxc64.dll` during shader compilation on Windows Radeon, see section 2B for the AMD build. |
| **`-1073740791`** | `0xC0000409` | Intentional abort (`WaterTarget: no host copy of the texture; stopping`) | **Laptops/Dual-GPU:** Force `Leonida\bin\leonida.exe` to **High Performance GPU** in Windows Graphics Settings.<br>**8 GB GPUs:** Use `series-s.cmd` and leave the streaming budget in the launcher (or `stream_budget` in the `F1` menu) at default (automatic; a budget far below it can trigger the `+0x2279daa` crash). |
| **`78`** | `0x4E` | leonida's own stop: the graphics card, or its driver, cannot run the game. The `Error:` line of `play.log` says what is missing (no DirectX 12 device, D3D12 enhanced barriers, mesh shaders or barycentrics of shader model 6.6, DirectX ray tracing) and names the cards of the PC with their drivers | Update the graphics driver: an old one hides what a card can do. A card older than NVIDIA RTX 20, AMD RX 6000 or Intel Arc B is not supported (see the GTX 10-Series entry in section 4); nor is one of Intel's Arc A series, whose driver has no barycentrics (an A750 with 32.0.101.9261). For ray tracing alone, `LEONIDA_RT=off` runs anyway: not tried on a card without any (a GTX 1660, which has DXR 1.0, starts by itself). Under Wine/Proton, check `VKD3D_CONFIG` for `nodxr`. |
| **`-2147483645`** | `0x80000003` | Engine breakpoint / assertion (`int3`) | Check the `+0x...` offset in `Leonida\data\7952987A\crashes.log` against **Section 3** below! (Usually missing `ttdb_graphics.ttpf` or custom `resolution` in `settings.ini`). |

---

## 2. Detailed Fixes for Common Errors

### A. Device removed (`0x887A0005`) or device hung (`0x887A0006`)
- **On NVIDIA GPUs:** Almost always caused by NVIDIA's default **512 MiB shader heap** filling up once ~2,200+ ray-tracing/compute pipelines are loaded right after the loading screen.
  - **Fix:** Open **PowerShell as Administrator** and run one command:
    ```powershell
    & "C:\path\to\Leonida\bin\leonida.exe" nv-profile --mb 2048
    ```
    *(Use `--mb 1024` on 8 GB cards.)* Verify it applied by running `& "C:\path\to\Leonida\bin\leonida.exe" nv-profile`.
  - Make sure **Resizable BAR** is enabled in BIOS and Windows **Hardware-Accelerated GPU Scheduling (HAGS)** is on.
- **The card was lost once (since 2.2.0):** nothing to set. For the next runs, or a week, the log keeps what tells where it stood, and says so at the start (`one of the last runs lost the card: ...`, twice). Should it be lost again, attach the `zip-logs`: the report has a line for each list, `BEGUN BY THE CARD AND NOT FINISHED` on the one it stood in, and either `page fault at ...` or `no page fault`. Leave `LEONIDA_D3D12_DRED` unset for this. Only where that list is a very long one is a run with `LEONIDA_D3D12_DRED=1` (slow) the next step.
- **NVIDIA, removal minutes into play with the shader heap already set:** the log line `no breadcrumbs (... 0x887A0004)` in older builds is *not* the reason (it only means device-removed data was off); the reason is the `0x887A0005` after it. To find which part of the layer goes with the removal, run one change at a time from a `cmd` window in the `Leonida` folder, each until it crashes or clearly outlasts the usual time:
  1. Enable `LEONIDA_D3D12_DRED=1` and confirm that `play.log` says `device-removed data on`. Attach that log, including the submission count, breadcrumbs and any fault address. If the breadcrumbs are `[]` and no address is reported, the cause is still unknown. On NVIDIA, include the shader heap size reported at startup.
  2. `set LEONIDA_BYTE_VIEWS=0` — buffer views by element instead of the 1.620 byte-offset views.
  3. `set LEONIDA_SHADER_REPLACE=0` — no replacement shaders (first start rebuilds the affected pipelines).
  Then `series-s.cmd`. The first switch that makes the removal go away names the suspect. The log also names Windows' TDR settings (`TdrLevel`, `TdrDelay`, `TdrDdiDelay`), and warns when a GPU hang would freeze the PC or blue-screen it instead of ending the run with a device removal.
- **On AMD GPUs (e.g., RX 6700 XT / 6900 XT / 7000 / 9000):**
  - Launch with **`series-s.cmd`** first (Series X mode allocates significantly larger heaps and ray-tracing pools).
  - Delete `Leonida\cache` after updating drivers or `leonida.exe`.
  - Leave the streaming budget in the launcher (or `stream_budget` in the `F1` menu) at default: on cards under 10 GiB the budget is already lowered automatically, and a budget far below it can trigger the `+0x2279daa` crash (section 3).
- **Which D3D12 runtime runs:** leonida.exe asks Windows for the Agility SDK runtime in `bin\D3D12\` (1.620). If that `D3D12Core.dll` is missing, or is another version, leonida uses Windows' own runtime or the file's version, and says so in the log (`D3D12 runtime: asking Windows for SDK version ...`). To bisect a device removal, `set LEONIDA_AGILITY=0` runs on Windows' own D3D12 runtime instead (it also turns byte-offset buffer views off). Pipelines are saved apart for each runtime: the first start on another one prepares them again. The folder of a runtime (as of a card or a driver) that has not run for seven days is removed: go back to the bundled one within that time and its pipelines are still there.

### B. `exit -1073741819` (`0xC0000005`) on AMD RX 9060 XT / RX 9070 / RX 9070 XT
- **Cause:** AMD's `amdxc64.dll` shader compiler had two null-pointer crashes on RDNA 3/4 drivers:
  1. When a buffer's `getDimensions` size query shared a uniform heap handle with the buffer's loads.
  2. When compiling pixel shader `cad3ecfdcdcf2a7d` (breakable-glass alpha prepass).
- **Fix:**
  1. On the [Releases page](https://git.getmandy.ch/Mandy/Mandy/releases), choose the newest **AMD Radeon [Test]** pre-release. Extract its Windows AMD **UPDATE** zip over your existing Leonida installation, or choose **FULL** for a fresh install. See [release channels](releases.md#channels).
  2. **Delete the entire `Leonida\cache` folder** (mandatory — otherwise previously cached DXIL before the translator fix will still be fed to `amdxc64.dll`!).
  3. Launch `series-s.cmd`.
  4. If a specific new shader hash still faults on an experimental AMD driver, you can skip it via `$env:LEONIDA_LEAVE_OUT = '<16-char-hex-hash>'`.

### C. `exit -1073740791` (`WaterTarget: no host copy of the texture; stopping`)
- Also check your Windows **commit limit**: this title allocates far beyond physical RAM. Press `Win+R`, run `SystemPropertiesPerformance.exe` → Advanced → Virtual memory: use **System managed size**, or a custom pagefile of at least **2× your physical RAM**, on an SSD with free space. A small/disabled pagefile on 16–32 GB machines is a known cause of this exit (and of multi-second freezes while Windows expands commit).
- **Cause:** `leonida` could not allocate the host D3D12 texture/readback copy for `WaterTarget` at startup.
- **Fix 1 (90% of cases — Laptops & Desktop CPUs with iGPUs like Ryzen 7000/9000 or Intel non-F):**
  - Windows routed `leonida.exe` to your integrated Radeon/Intel graphics instead of your dedicated GPU!
  - Go to **Windows Settings > System > Display > Graphics**, click **Add desktop app**, browse to `Leonida\bin\leonida.exe`, and set it to **High Performance**.
- **Fix 2 (Tight VRAM on 6–8 GB GPUs):**
  - Use **`series-s.cmd`** (not `series-x.cmd`).
  - Leave the streaming budget in the launcher (or `stream_budget` in the `F1` menu) at default: on cards under 10 GiB the streaming budget is already lowered to a third of the card's memory (`play.log`: `the title's pool budget lowered from ...`). Do not set it below that value: a starved budget can crash at `+0x2279daa` (section 3). Lower **Texture Detail** in `F10` instead.
  - Close VRAM-heavy background apps (web browsers, Wallpaper Engine, hardware-accelerated overlays).
  - On 8 GB cards and smaller, leonida plans with 512 MB less than the system's budget by default (`LEONIDA_VRAM_MARGIN_MB`; `play.log`: `card memory margin: ...`). Its effect is not measured yet.

### D. `Error: no replacement shaders: none of these folders exists`
- **Cause:** A version before 2.1.0 without its `shader-replace` folder. Since then a missing folder is no error: the game reads the `shader-replace` folder beside `leonida.exe` when there is one and runs every shader as translated when there is none, which the log and the first start's lines warn about. The game then runs without what the replacements mend, and slower; the ray traced shadows and reflections stay, as the translations give their rays to the card too (`LEONIDA_SHADER_REPLACE=0` reads none on purpose, so it is no way to play without ray tracing; a folder it names must exist).
- **Fix:** Update, or put the older version's whole package back. To run a source build's `target\release\leonida.exe` in place, see [Running a source build in place](../README.md#running-a-source-build-in-place) for the other runtime files.

### E. Command Prompt Opens and Closes Immediately
- **Cause:** Either `configure.cmd` was never run (`no game-dir.txt`), `game-dir.txt` points to the wrong folder (no `game_scarlett_master.exe`), `options.ini` has an invalid value (`frame_rate` only accepts `30`, `40`, or `60`), or you double-clicked `leonida.exe` directly.
- **Fix:** Run `configure.cmd` first, check `Leonida\options.ini`, and run `series-s.cmd` from an open Command Prompt window to read any error message printed.
- **If the error says `options.ini: not an option: game_dir =`:** remove the `game_dir` line from `options.ini`. The launcher does not accept the game path as an `options.ini` setting; select the folder with `configure.cmd` (which writes `game-dir.txt`). When launching `leonida.exe` directly, the equivalent runtime setting is the `LEONIDA_GAME_DIR` environment variable.

### F. On-screen warning: "Windows is almost out of memory (commit)"
- **What it means:** Windows can promise less than 2 GB more memory to programs. That figure is its *commit*: physical memory and the page files together, with what the files may still grow by (up to 8 GB short of filling their drive). When commit runs out, allocations fail and the game closes with no error of its own. PCs with 16–32 GB of RAM and a small or disabled page file, or a nearly full drive under it, meet it first.
- **What you see:** a dark box near the top left of the picture (under the F3 pill) for 30 seconds, shown again every 5 minutes while commit stays low, and a `Windows is almost out of commit` warning in `play.log` (`free_commit_mb` says what was left). Once commit is 512 MB above the floor again, the box goes and `play.log` says `the low-commit warning is cleared`.
- **Fix:** close other programs, or set the page file as in section C (**System managed size**, or at least 2× your physical RAM). Task Manager → **Performance** → **Memory** → **Committed** shows what is in use and the limit.
- **Switch:** **Low memory warning**, in `F1` (Display, Menus) or the launcher (Settings, Advanced, Menus), hides the box; the memory is as short as before. `LEONIDA_LOW_COMMIT_MB` sets the floor in MB (default `2048`), and `0` turns the warning off. Set in Windows it does not reach a game started from the launcher: write it in Settings, Advanced, **Options passed to the game**.

### G. On-screen warning: "The shaders could not be prepared" or "Drive ... is full"
- **What it means:** the shaders the game needs are made before it starts, about 5 GB on the drive of the shader cache. That drive has not the room, so nothing was made, or not all: the game makes what it lacks while you play, and stutters at every start.
- **Fix:** free the gigabytes the box names on that drive and restart the game: the shaders are then made before it, from where they were left. In the launcher the shader cache can also be put on another drive.
- **With "after two tries":** the graphics driver could not make them. They are tried again after a driver update, or once the shader cache is cleared in the launcher.

### H. On-screen warning: "The graphics card has stopped answering"
- **What it means:** no picture has begun for ten seconds and the graphics card has not finished its work, or its driver holds the game: the last picture stays on the screen, often with the sound going on. It can come back, and the box goes then. If not, the game closes by itself after 30 seconds without a picture (`+0x23cf683` in section 3), or up to two and a half minutes while the driver makes room on a full card.
- **Fix:** restart the game, update the graphics driver, and take off any overclock of the card. If it happens again, send the report: `play.log` says where the card stands (`card wait:`), what it was given and has not finished (`not answered:`), what happened around the game (`around the game:`) and, where the card was lost, what Windows wrote of it (`Windows' log:`).
- **Switch:** `LEONIDA_CARD_NOTICE=0` never shows it.
- **"The game is not frozen: it is still preparing shaders":** the same window, after five seconds. The game needs shaders that are not ready on this PC (a new version or graphics driver, or they were never prepared) and goes on by itself. Windows no longer offers to close it meanwhile. **Compile only** in the launcher prepares them before the game.

### I. On-screen warning: "Your saves cannot be written" or "The shaders cannot be kept"
- **What it means:** the folder named on the second line takes no file. Without the saves' folder, what you play is lost when the game closes; without the shaders', the game stutters at every start.
- **Fix:** allow `leonida.exe` in your antivirus (in Windows Security, *Ransomware protection* blocks programs from the Documents folder), take the *Read-only* mark off the folder, or free some room on its drive.

### J. "The game in this folder is version ..., and only version 1.0.2.1 works"
- **What it means:** the game's executable is not the one of version 1.0.2.1 of the Xbox Series package, the only one leonida knows. Nothing was prepared. With *"it was changed, or it was not copied whole"* the package is the right one and `game_scarlett_master.exe` is not.
- **Fix:** choose the folder of a copy of 1.0.2.1, or put the original executable back.

### K. Sound that crackles only in the game
Turn on **Steadier sound** in `F1` (Display) and restart the game. If it still crackles, send `play.log` from a few minutes
of play: once a minute it says whether blocks of sound came late, whether the mix is over full scale or whether the
playback device went without (`audio: the mix`, `audio: the last 60 s`), and at the start what kind of device Windows gave
the game, on which bus and in what format (`audio: the playback device's own format`).

---

## 3. Diagnosing `exit -2147483645` (`0x80000003`) by Exact Crash Offset

Whenever the game exits with **`-2147483645`**, open **`Leonida\data\7952987A\crashes.log`** in Notepad and look at `#0` at the end of the file. A line `the card was being waited for, for ... s` under the first one says that the graphics card had not finished its work for that long: look at Section 2A, not at the address.
```text
leonida: unhandled exception 0x80000003 at leonida-image-b99f876b74d4a77f.dll+0x3e42541
```
Match the **`+0x...`** offset after `dll` to the table below:

### `+0x3e42541` — Crashes a Few Seconds After the Title Screen
- **Registers:** `rcx = 0x1f31873945e`, `rsi = 0xf98c39ca2f0cd62a`, `rdi = 0x29db39a8e9fc1f17`
- **Exact Cause:** Your game folder is missing **`data\ttdb\graphics\ttdb_graphics.ttpf`** (exact size **`34,411,776` bytes**). Incomplete game dumps sometimes only have `ttdb_peds.ttpf`, `ttdb_props.ttpf`, and `textures_loose.ttpf` inside `data\ttdb\` with no `graphics\` subfolder. When the game looks up a graphics texture database key while entering the world, it hits this exact breakpoint.
- **Fix:** Check `<game_dir>\data\ttdb\graphics\ttdb_graphics.ttpf`. Restore/recheck that file from a complete game package, and verify `Leonida\game-dir.txt` points to the complete game directory.

### `+0x247af2d` — Crashes Immediately at Startup (`System Init, Frame 0`) After Changing Resolution
- **Exact Cause:** On older builds, changing `resolution` away from the console preset's native output size (`3840x2160` on `series-x.cmd`, `1920x1080` on `series-s.cmd`) asserted the UI render-target pool check at `+0x247af2d`. Current builds automatically patch the retail UI pool (`+0x247AD4A` / `+0x247AD45`) for supported presets (`2560x1440`, `1920x1080`, `1664x936`, `1280x720`, plus `3440x1440` and `5120x1440`), so this error now only triggers on older versions or unsupported custom dimensions.
- **Fix:**
  1. Update to a recent build that supports `2560x1440` / `1440p`, `1920x1080` / `1080p`, `1664x936` / `936p`, and `1280x720` / `720p` on Series X, or delete `resolution = ...` from `Leonida\data\7952987A\settings.ini` to reset to console default.
  2. You can also keep output resolution higher and lower the **Upscaling mode** in the `F1` menu (`Quality` / `Balanced` / `Performance`) to reduce internal rendering load.
  3. For **21:9 / 32:9 Ultrawide**, leave `resolution` at `default` (the screen's own size) or choose a wide size; a size the game cannot be given is said in `play.log` (`resolution: … cannot be given to the game`) and another taken.

### `+0x2473e88` — Crashes Seconds After the First Frame, at a High Render Size
- **Registers:** `rcx = 0x80000000`, `rax` above it (for example `0x975d0000`)
- **Exact Cause:** The title's render-target alias pool is full: the render targets alive at one render step (`rax` bytes) are more than the pool (`rcx`, 2 GiB in older builds). Seen at startup on 16+ GB cards with `series-x.cmd`, `resolution = 3840x2160`, `upscaler_mode = native` and every quality option at `ultra`.
- **Fix:** Fixed in Leonida beta: the pool is now the largest the title can count (0xFFFF pages of 64 KiB, 4 GiB less 64 KiB). Its pages are reserved, never committed, so this costs address space and no memory. `play.log` says `hook: alias pool of 0xffff pages (4095 MiB)` at startup (older builds: `0x8000 pages (2048 MiB)`, at debug level only). On an older build, lower the render size (`upscaler_mode = quality` or `balanced`) or set the quality options back to `default`.

### Green/Red Fringes Along Water Edges or Colored Blocks in Focus (≤10 GB Cards)
- **Cause:** On cards whose DXGI local budget is under 10 GiB, leonida automatically enables shared memory for the render-target alias pool (`LEONIDA_ALIAS_SHARE`) to save ~1–1.5 GiB of VRAM. Discarded render targets read without a fresh write can sample leftover data from other pool members, causing green/red fringes along water/object edges or green/yellow blocks in Focus on Series S.
- **Workaround:** Set `LEONIDA_ALIAS_SHARE=0` (in `launch.ps1` / `user.env` or your shell) to give each alias-pool target its own backing memory.

### `+0x2219650` — One of the Game's Own Memory Pools Ran Full
- **Registers:** `rdx` is the size that was asked for, `r8` its alignment. Which pool it is, the calls below it say.
- **Seen with `rdx = 0x882000`, `r8 = 0x10000`, during the boot screens on Series S:** Series S mode does not support native `1920x1080` DLAA (`upscaler_mode = native`).
- **Fix for that one:** Open `Leonida\data\7952987A\settings.ini` and change `upscaler_mode` to `quality` or `performance`, or use `series-x.cmd`.
- **Seen with `rdx = 0x3fa`, `r8 = 0x10`, about a second after the start:** the game was refused the one block it wants for all its shaders (420 MiB on Series S, 900 MiB on Series X), and goes on without it. Either Windows had no memory left to give (the log says `the host refused to commit pages of the arena`: turn the pagefile on, "System managed"), or, up to 2.2.4 on a PC with an integrated GPU, the streaming budget was cut to a third of the few hundred megabytes set aside for it.
- **Fix for that one before the next version:** In the launcher, Settings > Advanced, set "Stream budget" to 2500.
- **With any other size:** the cause is not known. Try the Series X profile and the launcher's full check of the game files, and send us the report.

### `+0x2237178` or `+0x2237320` — Crashes Within 1 Second (`System Init, Frame 0`)
- **Exact Cause:** Package mount failure — `appdata0.rpf` is missing, corrupted, renamed (e.g. `appdata0 (1).rpf`), or `game_scarlett_master.exe` is in a parent folder above the `.rpf` files.
- **Fix:** Keep `game_scarlett_master.exe` in the exact same directory as `appdata0.rpf` and the other `.rpf` archives, and re-run `configure.cmd`.

### `+0x1ce6e13` or `+0x29defb1` — Crashes During Boot or 1–4 Minutes Into Loading Screen
- **Exact Cause:** Truncated or zero-filled `.rpf` files (often `pack\story000_restofworld\story000_restofworld.rpf` or `levels.rpf` from an interrupted copy/extraction that still shows the expected file size).
- **Fix:** Re-verify file integrity and re-copy any corrupted `.rpf` files from your original backup.

### `+0x4dcbc9d` — Crashes About 15 Seconds After Launch (`Frame: 82`)
- **Registers:** `rax = 0x17fb0`, `rbx = 0x50`, `rsi = r8 = 0x6c0`
- **Exact Cause:** The game could not set up your default playback device (it uses Windows spatial audio, `ISpatialAudioClient`, on it) and went on without an audio output. In that mode its audio mix takes the audio stream lock and returns without giving it back (a bug in the game that a console never reaches). The audio thread then waits on that lock forever, nothing empties the effect command buffers the game fills every tick, and the game breaks when one is full.
- **Fix:** Fixed in leonida: the game's early return now goes through its own unlocking exit, so the game keeps running. It has no sound while it has no output, and the log says so (`audio: the title found no audio output it could use`); it may stay silent until the playback device changes or you restart the game. What may help: on the one PC where this was seen, the default playback device had never had its spatial sound set, and setting it once (**Settings → System → Sound → your device → Spatial sound → Windows Sonic for Headphones**, then back to **Off** if you like) made the game's setup succeed from then on. Which step of the setup failed there is not known.

### `+0x3de5030` or `+0x4aad563` — Crashes as a Story Mission Begins or During One
- **Seen on:** any card, with `0xC0000005`. `+0x3de5030` reads `0x2c` or `0x30`, mostly as the mission with the game console begins; `+0x4aad563` reads `0x8`.
- **Exact Cause:** The game's own code reads through something that is not there: a script lets go of two handles it was started without, or a search among entities meets one without a model. Why they are missing is not known.
- **Fix:** Since Leonida 2.2.0 both go on as the game does when there is nothing (`LEONIDA_SCRIPT_GUARD`, on). `play.log` says `script guard: went on past ...` when it happens. If a mission then stays stuck, load your save from before it and tell us, with `play.log` and `last-steps.txt`.

### `+0x19bb7f5` — Crash While Playing in the City
- **Seen on:** an RTX 4080 SUPER, once, with `0xC0000005` reading `0x9c`.
- **Exact Cause:** The game asks twice in a row for a part of an object and looks whether there is one the first time alone. The second time it was gone.
- **Fix:** It goes on as the game does when there is none (`LEONIDA_SCRIPT_GUARD`, on, after Mandy 2.2.2). `play.log` says `script guard: went on past ...` when it happens.

### `+0x3de5cea` or `+0x3de39f1` — Crashes in a Mission's Script
- **Seen on:** any card, with `0xC0000005`. `+0x3de5cea` reads `0x0`; `+0x3de39f1` reads `0x8`, once before the world was there.
- **Exact Cause:** The game's script interpreter calls a method of an object that is gone, or reads an entry of a list that is not there, and looks for neither.
- **Fix:** Since Leonida 2.2.1 the script gets 0 for an answer, "no", and goes its own way for that (`LEONIDA_SCRIPT_GUARD`, on). `play.log` says `answered 0 for a call on an object that is gone N times`, with the script. Where the script's next steps do not show how many answers the call has, it still ends the game, and the report says which steps they are (`the script goes on with step ...`): send it to us.

### `+0x2279daa` — Crashes Minutes Into Play at a Scripted Streaming Wait
- **Seen on:** 6 GB and 8 GB cards with the streaming budget set well below the title's own.
- **Exact Cause:** The title's own streaming deadlock check. During a scripted prestream (prologue, story transitions, heists) the game waits on its stream pool; when the pool is held full by a budget far below what the title is sized for (just under 4000 MB with `series-s.cmd`, just under 6000 MB with `series-x.cmd`), the queued loads stop moving and the title breaks. On cards under 10 GiB the budget is already lowered automatically to a third of the card's memory; a manual `stream_budget` can push it lower still. When a budget asked for at launch is refusing thousands of loads a minute, `play.log` says so once at WARN: `streamed memory: the title's budget of N MB was asked for at launch, and ... streamed loads were refused`.
- **Fix:** Fixed in Leonida 2.2.0: after its `int3` the title's code returns as if nothing had happened (it stops for a debugger only), so the break is stepped over and the game goes on. `play.log` says `the title's frame-stall check stopped for a debugger`. A pool that is too small still loads late:
- **What helps against late loads (and on an older version, likely, not certain):**
  1. Set the streaming budget in the launcher (or `stream_budget` in the `F1` menu) to default; never below the automatic value.
  2. On 6–8 GB cards use `series-s.cmd` and lower **Texture Detail** in `F1` rather than `stream_budget`.
  3. If the card has room (the `card memory` line of `play.log` below its budget), raise `stream_budget` a few hundred MB above the automatic value.
  4. On 16 GB RAM PCs, keep a page file of 16 GB or more on an SSD.

### `+0x2215c35` or `+0x23cf683` — Freeze for 30 Seconds Followed by Crash
- **Exact Cause:** The title's 30-second hang watchdog fired because the main loop stalled (usually heavy first-time shader compilation or disk I/O stall).
- **To see what stalled:** `set LEONIDA_STACKS_AT_KILL=1` prints every thread's stack at the kill. **To ride out a stall:** `set LEONIDA_TITLE_WATCHDOG=0` tells the watchdog to quit (a real hang then no longer ends by itself).
- **Fix:** Simply relaunch — already-compiled pipeline blobs in `Leonida\cache` are kept, so the next start picks up right where it left off.

---

## 4. Visual, Audio & Input Quirks

- **Controller / Keyboard / Mouse Doesn't Respond at Title Screen:**
  - If a controller still doesn't respond afterward, close **Steam** (Steam Input hijacks controllers) and **DS4Windows** (not needed — DualSense & DS4 work natively in Enhanced `leonida.exe`).
- **Grey Screen After the Start:**
  - Expected and not a hang: the title is sitting on its idle screen (IIS), which renders as a plain grey screen until it receives a Start press. Press **Enter** (keyboard) or **Start**/**A** (controller) and the title menu appears. The title is simply waiting, with the process mostly idle and no errors in `play.log`.
  - If the screen stays grey/black for minutes with audio playing but no picture ever appearing (no logos, no menu), that is a different fault — attach `zip-logs` (see How to Report a Bug Properly below) instead of deleting the cache.
- **1440p Monitor Shows a White Picture in Borderless Fullscreen on `series-x.cmd`:**
  - Known quirk when stretching a `3840x2160` Series X swapchain borderless over certain `2560x1440` displays (opening the pause menu temporarily restores it). Borderless is the default start, so this can show without pressing anything.
  - **Workaround:** Play in a window (Windows DWM scales it cleanly without white-out): press `Alt+Enter`, pick it in **`F1` → Display → `Display mode`** (both are kept for the next start), or set `LEONIDA_DISPLAY_MODE=windowed`. Or run `series-s.cmd`.
- **The Picture Tears (a Horizontal Break as the Camera Turns):**
  - On a TV or monitor without G-SYNC or FreeSync, turn on **VSync** (the launcher's Settings → Display, or `F1` → Display) and restart the game. With one of those, leave it off. While it is on, frame generation shows no more frames than the screen's refresh rate: on a 60 Hz screen, 2x then leaves about 30 real frames a second. Under Proton the picture may still tear.
- **Missing Voices / Audio During Phone Calls:**
  - **Fixed in [`v2026.12.05-enhanced-v5`](https://git.getmandy.ch/Mandy/Mandy/releases/latest)+** — ported full `DECODE_CONVERT_OPUS` and `CONVERT_PCM` sample-rate conversion (`xapu.dll`) along with XMA2 overlap-buffer carry/resume (`acphal.dll` / `leonida-formats`). Replace `Leonida\bin\leonida.exe` with the latest release.
  - *(Note: if the caller icon or subtitles shimmer/flicker while FSR Frame Generation is enabled, try toggling **Frame Generation: Off** in `F1`.)*
- **Windows Defender Flagging `leonida.exe` / `leonida.zip`:**
  - False positive: `leonida.exe` is an unsigned Rust compatibility layer that maps and patches an Xbox PE executable in memory, which triggers generic heuristic detections. Full GPL-3.0 source is in this repository if you prefer to audit and run `cargo build --release -p leonida` yourself.
- **GTX 10-Series (Pascal, e.g., GTX 1080 Ti) / Older GPUs Without DXR or Mesh Shaders:**
  - The game heavily uses DirectX 12 Ultimate features (Shader Model 6.6, hardware ray tracing / DXR, tiled resources). Cards without DXR or without SM 6.6 (GTX 10-series, GTX 1650, RX 5000) are not supported by Leonida's GPU layer. A GTX 1660 is between the two: see below. If `logs/play.log` reports `host GPU has no mesh shaders (or no shader model 6.6)`, the host cannot create the affected translated mesh-shader pipeline; missing geometry or black areas can therefore be a hardware-capability limitation, not damaged game textures. Reinstalling the game or clearing its texture cache cannot add these D3D12 features.
  - **What your card can do** stands in one line of `logs/play.log`, before the card is judged: `host device: <card>: driver <version>; the card has shader model 6.6, resource binding tier 3, …; it lacks …`. A card that gives no Direct3D 12 device has none. The line names the tiers of resource binding, tiled resources and ray tracing, wave lanes, enhanced barriers, mesh shaders, barycentrics, 16-bit operations, 64-bit integers, 64-bit atomics on typed images and on views from the heap (`AtomicInt64OnTypedResourceSupported`, `AtomicInt64OnDescriptorHeapResourceSupported`), rasterizer ordered views (`ROVsSupported`), typed loads of `R32G32_UINT` (an image of two 32-bit numbers a pixel is read through the view it is written by: `TypedUAVLoadAdditionalFormats`, and that format's own answer) and doubles (`DoublePrecisionFloatShaderOps`). `it lacks` is what the driver says: a no may also mean a driver from before the question, so look at its version. `not answered` means that this Windows' Direct3D does not know the question. What is lacking is not always a reason to stop: a report from a card nobody has tried is read by it. The Native engine writes the same line, with `native:` in front in `play.log` and `PC renderer:` in `native.log`.
  - On a card with no DXR at all (tier 0.0, e.g. GTX 1650) leonida stops when it makes its GPU device: `play.log` shows `host device: unsupported GPU`, and leonida exits with code 78. `LEONIDA_RT=off` starts the title anyway, with ray tracing off and an estimate of the light in its place; nobody has tried it on such a card, and it may stall or crash once 3D gameplay begins.
  - **A tier 1.0 card (GTX 1660 and its variants) starts the game**, with a `host device: DXR tier 1.0` line in `play.log`: there is no ray tracing, and an estimate made from the picture stands in for its light. Few players have tried it, so say what you see. The title's passes for its rays are left out there and the programs that trace run in a build whose rays find nothing; if a part of the picture is wrong, compare with `LEONIDA_RT_OFF_SKIP=0`. Under Wine/Proton the tier comes from vkd3d-proton: make sure `VKD3D_CONFIG` has no `nodxr`.
- **Linux / Proton (`vkd3d-proton`):**
  - There is no Linux package and no `linux/` folder any more: the releases hold the Windows launcher and `mandy-win64.zip` alone, and nobody of the project plays on Linux. What follows is from players who ran earlier versions under Proton; none of it was tried on 2.2.0.
  - Black world/models but UI fine on Linux = Wine's stub `d3dcompiler_47.dll`: `winetricks -q d3dcompiler_47` installs Microsoft's own.
  - **NVIDIA GPUs with 12 GB VRAM running Series X:** if card memory is exhausted while entering the world, try `LEONIDA_WINE_NO_SPARSE=0` for one run (export it in the shell the game is started from). This restores reserved/tiled buffers; one RTX 5070 12 GB A/B report measured about 0.2–0.6 GiB less whole-card use (#897 of the earlier forge). Treat this as a per-system workaround, not a new default: `LEONIDA_WINE_NO_SPARSE=1` remains the NVIDIA Wine default to avoid a known Proton/vkd3d-proton GPU-VA mapping failure (`intermapRegisterDmaMapping`). If that failure appears, switch back to `1`.
  - **AMD RDNA 2 / RADV warm-cache corruption (`#732`):** `LEONIDA_PIPELINE_BLOBS=0` is no longer read (compiled pipelines are always kept as files): if cached blobs are suspected, close leonida and delete `cache\pipelines\blobs-*` (the next start's first start makes them again).
  - **AMD RADV copy queue (opt-in, `#498`):** set `LEONIDA_RADV_TRANSFER_QUEUE=1` (or `RADV_EXPERIMENTAL=transfer_queue`) on Mesa RADV — reported ~2x frame-time improvement on RX 7900 XTX.
  - **ASRock BC-250 (AMD "Cyan Skillfish", `1002:13fe`, RDNA 1 with ray tracing instructions, Linux only): not tried on the board.** What follows was read in the source of the drivers on 30 December 2026 (Mesa main `0f2233d`, vkd3d-proton `f5210c1`, [DirectMesh](https://github.com/lonewolf0622/Mesh-Shaders-for-Rdna-1-) `4ff18f2`, of which no code was taken); nobody of the project has the board.
    - Mesa's own RADV gives this chip no mesh shaders and no barycentrics, and the game needs both: Mandy stops at the start and says so. It takes a RADV changed for the chip, **DirectMesh** (Mesa 26.2.1). **The launcher asks once whether to install it**, and nothing is downloaded before a yes; PC Setup has it too (**Driver for the BC-250**, *Install the driver*, then *Remove the driver*). It is DirectMesh 1.4, built by [tools/bc250-driver](../tools/bc250-driver/build.sh) from its author's source, about 5.5 MB, and lies in `~/.local/share/mandy/compat/bc250-directmesh-1.4`: the game alone uses it, and the system keeps its own. With it vkd3d-proton should answer all Mandy asks for: shader model 6.6, resource binding tier 3, tiled resources, enhanced barriers, mesh shaders, barycentrics, ray tracing tier 1.1 and waves of 32 to 64 lanes.
    - For another build of that driver, start the launcher itself with `VK_DRIVER_FILES` set to its `.json` file, which goes before the one of PC Setup: the launcher's advanced options do not take this variable. In the `host device:` line of `play.log`, `it lacks` must then name neither mesh shaders nor barycentrics.
    - Do not set `VKD3D_FEATURE_LEVEL=12_2` there: vkd3d-proton then claims mesh shaders and ray tracing whatever the driver has.
    - The launcher sets `VKD3D_CONFIG=single_queue` for this board, and so must you if you start the game without it. Mesa calls the chip's compute queue broken and leaves it out; DirectMesh has it again, for a kernel with fixes of its own. The launcher shuts that queue in the driver it installs (`RADV_QUEUE_DISABLE=compute`). With such a kernel, a `VKD3D_CONFIG` and a `RADV_QUEUE_DISABLE` of your own in the advanced options replace both.
    - The 16 GB are for the processor and the graphics together. RADV calls two thirds of what the kernel lets the graphics have the card's own, whatever the BIOS sets aside: the `gpu` line of `play.log` says how much. Begin with the console profile Series S and textures two levels down, and have swap on (PC Setup).
    - By its own notes DirectMesh refuses mesh programs it has no safe way for, and leaves out indirect draws of some others: parts of the picture may be missing. It also warns that this board can lock up hard when the graphics hang: save your work first.
  - `Unable to read VR Path Registry ... openvrpaths.vrpath` (`#472`) is harmless on non-VR setups — do not install SteamVR; inspect earlier `play.log` lines for the actual error.
- **AMD Radeon `0x887A0006` / `0x887A0005` (`-2005270523`) at World Entry:**
  - Use the **`v1.1.8-amd` (or newer `-amd` pre-release)** build, which adds **`LEONIDA_NO_LIVE_QUADS`** (`#353`/`#430` live-quads kill-form fix) and raw null UAV views (`#761`/`#762`). If it still occurs, run once with `LEONIDA_D3D12_DRED=1` and attach `zip-logs`.
- **240Hz+ DSC Monitor Shows "No Signal" in Borderless Fullscreen:**
  - **Fixed in v1.1.8 (`#804`)** — update to `v1.1.8+`.
- **DualSense R2 Trigger Stuck Stiff / Pressed with `LEONIDA_DS_TRIGGERS=1`:**
  - **Fixed in v1.1.8 (`#875`)** — zero-strength mode `0x26` now emits `effect_off()` (`0x05`) and triggers release cleanly on exit.
- **`controls.ini` Seems Ignored / Wrong Keys:**
  - The log (`logs\play.log`) now tells you exactly: search `controls.ini` — either `loaded custom controls.ini path=... entries=N` or `no controls.ini found (default keybinds in use)` listing every path searched. Put `controls.ini` next to `options.ini` (the `Leonida\` folder root), or set `LEONIDA_CONTROLS_INI` to its full path. In-game, **F1 → Keys** edits and saves it live.
- **Pipelines Compile Again on Every Launch (Same Version):**
  - Check the release's **Shader/pipeline cache** label first (NONE updates never recompile). If it still recompiles: (1) you are launching from a different folder than last time — `cache\` lives in the `Leonida\` folder, so don't alternate between two extracts; (2) something deletes `cache\` (antivirus cleanup, extracting updates over the folder with "delete extra files"); (3) you updated across a FULL-cache release. Copy `cache\` + `data\` + `game-dir.txt` when moving folders.
- **Pipelines That Were Compiled Before Hitch on First Use Again:**
  - The precompile before the title (`leonida first-start`, `leonida warm`) passes over the pipelines it made for this translation and driver (`warm-done.txt`) whose compiled file is on disk (`cache\pipelines\blobs-...\`, or under `LEONIDA_PIPELINE_CACHE_DIR`). A new driver or translation setting makes the first start run again, and so do pipelines the game met while playing that are not made yet, and a change of the replacement shaders (`bin\shader-replace`, which a package update changes, or `LEONIDA_SHADER_REPLACE`); a new leonida build does only when it changes how compiled pipelines are named. `LEONIDA_LEAVE_OUT`, `LEONIDA_SKIP_PIPELINES`, `LEONIDA_NVIDIA_SHADOW_REPLACE` and `LEONIDA_AMD_GLASS_PREPASS` do not: a pipeline they change or let back in that has no compiled file yet is compiled in the game at its first use, once. Under Wine, a change of `VKD3D_CONFIG` or `VKD3D_DISABLE_EXTENSIONS` does not either, and it can make vkd3d-proton refuse the compiled files: each pipeline is then compiled in the game at its first use, once per change. At the end of a run `play.log` says `pipeline misses this run:` with how many the game compiled and the first by name. To make the first start go over the whole list again, close leonida and delete `recipes-done.txt` and `warm-done.txt` in `cache\pipelines\`. Do not delete the rest of `cache\` for this.
- **Stuck in First-Person View After an Update:**
  - It's a saved setting, not your save file: press **F7** to toggle it back, or set `first_person = off` in `data\7952987A\settings.ini` (F1 → Controls → *First-person view* also shows its state). An accidental F7 press is the usual cause.
- **Shadows, Reflections or Other Effects Missing After the Upscaler or Its Quality Was Changed in Play:**
  - For some seconds the card holds the pictures of both sizes. What Windows refused then (`no host texture` with `0x8007000E` in `play.log`) stayed missing up to 2.1.4: start the game again. Since 2.2.0 it is asked for again until there is room (`host textures: those refused for want of memory are there`). Best is still to choose the quality before playing.
- **`... 6 bad; ...` in the First Start's Lines:** that many pipelines ended the driver's compiler twice and are left out. A line for each follows (`bad: compute 0123456789abcdef (pipeline ...): exit code ...`, twenty at most) with the shaders it is made of: send those lines.
- **Black or Odd Patches in the Shade on a Radeon:** since 2.2.2 our replacement shaders are compiled for these cards without the `fast` flag, which let AMD's compiler take guards out. If an effect still looks wrong, look at the same place with `LEONIDA_EXACT_REPLACEMENTS=0`, then with `LEONIDA_SHADER_REPLACE=0`, and say which of the two changes it.
- **Characters' Faces or Whole Effects Missing in Every Run, `not made: listed in warm-bad.txt` in `play.log`:**
  - The driver's compiler ended while the first start made those pipelines, twice, and they were left out for good, even with a new driver. Since 2.2.0 a new driver, a new version, or the update to 2.2.0 itself has them tried again. Before: close leonida and delete `cache\pipelines\warm-bad.txt`.
  - Since 2.2.2 a pipeline left out for one of our replacement shaders gets the game's own shader back (`LEONIDA_SHADER_REPLACE_FALLBACK`). `shader replacement given up on this PC` in `play.log` names it: send that line, the replacement needs a fix for your driver.
- **XeSS Frame Generation Goes Back and Forth Between "FG idle" and 2x:**
  - 2.1.2 to 2.1.4, fixed in 2.2.0. Before: `LEONIDA_XEFG_KEEP_INPUTS=0` in the launcher's **Options passed to the game**.
- **Pixelated / Blocky Shadows (Worse Above 1080p):**
  - Try in order: in-game RT Local Shadows on **Low**, `series-s.cmd` (its shadow setup differs), and F1 *Texture detail* at full. If the blocks appear only while pipelines are still compiling at launch and clear after a minute, that's pipeline warm-up, not settings. Still blocky afterwards? Attach `zip-logs` — we need the first `refused`/`dropped` lines.
  - **NVIDIA sun-shadow workaround (e.g. RTX 3080 Ti, Series X & S):** if coarse square shadow blocks persist on sunlit surfaces, set `directional_screen_space_shadow_quality = 0` and `rt_directional_shadows = low` in `data\7952987A\settings.ini`. Leave `shadow_soft_shadows` at `default`: that is the console's own level, `low` is below it on a Series X, and the two causes of such squares that were found were mended in 2.0.0 and 2.1.0.
- **Stutter or Uneven Frames With OptiScaler Generating Frames (e.g. XeFG 4x):** two frame generators at once give frames out of step. leonida pauses its own frame generation for the session when `OptiScaler.ini` makes OptiScaler generate by itself (`play.log` warns `leonida's frame generation is paused`); if you set `LEONIDA_FRAME_GENERATION` or picked a count in `F1`, turn one of the two off (`docs/frame-generation.md`).
- **Stutter Every 5 Seconds / Progressive Slowdown & Audio Crackle Over Time:**
  - **Update to v1.1.8+**, which removes the blocking 5-second GPU `settle()` hitch (`#464`), fixes the progressive host RAM leak (`#795`/`#826`), decouples XMA audio decoding from mixer stalls (`#515`), and adds `LEONIDA_AUDIO_LOCK=1` (`#860`).
  - For shader-compile hitches while driving, launch with `LEONIDA_PIPELINE_WAIT_MS=8`, keep your Windows pagefile on an SSD with room, and check pacing data in the `F3` panel.

---

## 5. How to Report a Bug Properly (`leonida zip-logs`)

If your issue isn't solved above, bundle your logs with the following steps. The tool masks common Windows and Linux profile paths in text. Review file names and contents for personal information before sharing.

1. Open **PowerShell** or **Command Prompt** and run:
   ```powershell
   & "C:\path\to\Leonida\bin\leonida.exe" zip-logs
   ```
2. Find the generated `leonida-logs-<timestamp>.zip` inside **`Leonida\logs\`**.
3. Open a new issue at **[git.getmandy.ch/Mandy/Mandy/issues](https://git.getmandy.ch/Mandy/Mandy/issues)** and attach:
   - The `leonida-logs-*.zip` file
   - Your **GPU model + VRAM**, **driver version**, **CPU**, and **RAM** (builds that print the header below already have them in the log)
   - Whether you launched **`series-s.cmd`** or **`series-x.cmd`**

The `.bat` launchers from `docs/launchers` run `zip-logs` by themselves when the game ends with a code other than `0`, and print the zip's path before the window closes.

**What the zip holds:** every `*.log` and `*.txt` in `logs\` and `bin\logs\`, `options.ini`, `BUILD.txt`, `controls.ini`, each title's `crashes.log`, `settings.ini` and `last-steps.txt` (what the last four runs did last, and how each ended), and the text files beside the compiled pipelines (`early-pipelines.txt`, `slow-pipelines.txt`, `warm-bad.txt`, `recipes-done.txt`, `recipes-missing.txt`, `library-failed.txt`, `pipeline-tags.txt`, under `cache/pipelines/` in the zip). Compiled pipelines, saves and Aftermath dumps are not included.

### What the first lines of `play.log` say

Each run starts its log with which leonida it is and what it runs on, so a report can be read without asking:

```
leonida           build v1.3.0-amd (AMD build), commit 0123456789ab
exe            leonida.exe 41234432 bytes, SHA-256 <64 hex digits>
os             Windows 10.0 build 26100
cpu            AMD Ryzen 7 7800X3D 8-Core Processor, 16 logical processors
memory         32768 MB of RAM; commit limit 40960 MB (RAM and page file)
launch         --console series-s --execute; LEONIDA_CONTROLS=mnk LEONIDA_DATA_DIR=<path> ...
```

- `leonida`: the release the program was built as. If it is not the version you meant to install, an older copy is being started.
- `exe`: compare the SHA-256 with the release's file to rule out a damaged or modified `leonida.exe`.
- `os`: under Wine or Proton it names Wine's version and the host's kernel.
- `launch`: the options of `leonida run` and every `LEONIDA_*` variable set. A variable whose value is a path is listed by name only.
- `gpu` follows a few lines later, once the D3D12 device is made: the card's name, vendor and device id, driver version, its memory and the budget Windows gives the game.

No computer name, account name or serial number is written.

### "does not translate" lines

`shader: 29 of the title's 29 compute programs without a DXIL part did not translate ... (known, harmless, see #81)` is expected on every run that translates shaders and is not a crash cause. A `WARN ... shader: does not translate` line with a `hash=` is a different program: include it in a report.
