# Frequently Asked Questions (Community Q&A)

Answers to the most common questions from Reddit and GitHub Issues.

---

### 1. Why is `leonida`'s RAM usage (~10 GB) and FPS so much better than earlier builds? How does it handle UMA?
Console titles expect a 16 GB **Unified Memory Architecture (UMA)** where CPU and GPU share the same physical RAM. Earlier layers spent heavy CPU/PCIe time comparing, guarding, and mirroring memory pages every frame. `leonida` avoids that overhead in four ways:
1. **Direct Graphics Heap Feed (`heapfeed.rs`):** Feeds the title's graphics heap (`0x10340000+0xae00000`) into a single GPU buffer over the async copy queue at title announcements — no page guards, no byte-by-byte CPU diffing, and no readbacks.
2. **D3D12 Tiled / Reserved Resources (`sparse.rs`):** Ray-tracing acceleration structures (BVH), triangle position pools, and streamed geometry use hardware tiled resources (`Tier 2+`), mapping physical VRAM tiles only where used.
3. **Pooled Placed Textures (`texheap.rs`):** Cuts textures from 64 MB `D3D12MemAlloc` heaps within your GPU's VRAM budget.
4. **Disk-Backed PSO Release + Hot Drawn-Pipeline Residency (`pipeline/make.rs`):** Pipelines are compiled once to disk blobs, before the title by the first start (`leonida first-start`), and not kept in host RAM — saving **~11.7 GB of system RAM** compared to keeping all ~95,000 PSOs resident. Since **v1.1.11**, `leonida` records only the pipelines actual draws and dispatches use (`early-pipelines.txt`) and makes and keeps that hot subset resident when the title creates it, from your 2nd launch onward (with an automatic 4 GiB Windows commit-headroom guard for 16–32 GB PCs; opt-out via `LEONIDA_KEEP_DRAWN_PIPELINES=0`, which then makes every graphics pipeline from its blob at its first draw).

---

### 2. Is Ray Tracing on by default? What resolution does `series-s` vs `series-x` run at?
- **Ray Tracing:** **Yes!** Hardware Ray Tracing (DXR `Tier 1.1+` via `bvh.rs` / `rt.rs`) is **enabled automatically** in both `series-s` and `series-x`; it needs DXR tier 1.1. On a tier 1.0 GPU the game runs with host ray tracing off (dark indirect lighting), and on a GPU with no DXR leonida stops at start (exit code 78, see the troubleshooting guide).
- **Resolution:**
  - **`series-s.cmd`** outputs a `1920x1080` picture (upscaled via DLSS or FSR from internal render scale, e.g. 720p at Quality or 540p at Performance).
  - **`series-x.cmd`** defaults to `3840x2160` (4K) output (upscaled via DLSS or FSR from internal render scale, e.g. 1440p at Quality or 1080p at Performance).
  - **Playing Series X below 4K (to reduce VRAM usage):** You can set output resolution to `2560x1440` (`1440p`), `1920x1080` (`1080p`), `1664x936` (`936p`), or `1280x720` (`720p`) via **`F1` → Display → `Resolution`** (requires restart), `settings.ini` (`resolution = 1440p`), or `$env:LEONIDA_RESOLUTION = '1440p'`. The retail UI pool (`+0x247AD4A`) is patched automatically so HUD/menus stay scaled properly while render-target/G-buffer VRAM drops substantially. Combine with **`--card-budget <MB>`** / **`--stream-budget <MB>`** or **`Texture Detail`** in `F1` if needed.
  - When you press **`Alt + Enter`** for Borderless Fullscreen, the window stretches cleanly to fill your monitor.

---

### 3. How do I go Fullscreen?
- The game starts in Borderless Fullscreen by default.
- Press **`Alt + Enter`** at any time in-game to toggle between Borderless Fullscreen and a window; the choice is kept for the next start (also in **`F1` → Display → `Display mode`**).
- If you had picked a window when it was the default, nothing was saved for it, so the game starts borderless once after the update: pick the window again (**`F1` → Display → `Display mode`** or **`Alt + Enter`**) and it is kept from then on.
- To always start in a window, set `$env:LEONIDA_DISPLAY_MODE = 'windowed'` (for example inside `Leonida\bin\launch.ps1`).

---

### 4. I don't see `series-s.cmd`, `series-x.cmd`, or `configure.cmd`!
Two possibilities:
1. **Windows hides file extensions by default:** Look for files simply named **`configure`**, **`series-s`**, and **`series-x`** (with gear/command icons) in your `Leonida\` folder.
2. **You downloaded the GitHub *Source code* ZIP instead of the release FULL ZIP:** Always download the **`...-FULL.zip`** asset from [**Releases**](https://git.getmandy.ch/Mandy/Mandy/releases/latest) (not "Source code (zip)"). The FULL zip contains the complete `Leonida\` folder (`configure.cmd`, `series-s.cmd`, `series-x.cmd`, `bin\leonida.exe`, `bin\dlss\`, `bin\fsr\`, and `bin\D3D12\`). Use the smaller **`...-UPDATE.zip`** only when updating an existing `Leonida\` folder.

---

### 5. Do I still need NVIDIA Profile Inspector? Why did Profile Inspector not stop my crashes?
- **With Mandy's `leonida.exe`:** **No** — just run `& "C:\path\to\Leonida\bin\leonida.exe" nv-profile --mb 2048` (or `1024` on 8 GB GPUs) once from an **Administrator PowerShell**.
- **Why manual Profile Inspector failed for many people:** Early guides copied from older builds told users to add another program's name in step 10 instead of **`leonida.exe`**! Because the executable is named **`leonida.exe`**, any other name leaves `leonida.exe` at the default 512 MiB heap (our startup `[advisor]` warns you if `leonida.exe` is still at 512 MiB).
- **Manual NVIDIA Profile Inspector steps (if using stock `leonida.exe`):**
  1. Open `nvidiaProfileInspector.exe`, click **Create new profile** (sun/star icon), name it `leonida`.
  2. Enable the **Show unknown settings** filter icon (top bar) so hidden driver hex keys appear.
  3. Find **`0x001ABC0F`** and set it to **`0x80000000`** (2 GB, for 12 GB+ GPUs) or **`0x40000000`** (1 GB, for 8–10 GB GPUs).
  4. Click **Add application to current profile** and select **`Leonida\bin\leonida.exe`** *(no other name)*.
  5. Click **Apply changes** (top right).
- **If an NVIDIA device-removal crash persists after correcting the shader heap:** follow the [D3D12 device-removal diagnostics](troubleshooting-and-crashes.md#2-detailed-fixes-for-common-errors). `LEONIDA_D3D12_DRED=1` records the command list and faulting GPU address. In older logs, `no breadcrumbs (0x887A0004)` means DRED data was unavailable; it is not necessarily the device-removal reason.

---

### 6. Why does my game crash after 5–10 minutes on an 8 GB GPU (e.g., RTX 3070 Laptop / 4060), or have random frame drops while driving?
- **Crashes after 5–10 minutes:**
  1. Verify the NVIDIA shader heap (`0x001ABC0F`) is actually applied to **`leonida.exe`** (`& "C:\path\to\Leonida\bin\leonida.exe" nv-profile` should say `1024 MiB` or `2048 MiB`, not `512 MiB`).
  2. Leave the streaming budget in the launcher (or `stream_budget` in the `F1` menu) at **default**: on cards under 10 GiB the streaming budget is already lowered automatically to a third of the card's memory. A budget far below it can trigger the `+0x2279daa` crash ([troubleshooting](troubleshooting-and-crashes.md)); lower **Texture Detail** instead. `F1` offers no budget under three quarters of what the card gets by itself, says so beside one that is set all the same, and a game that was refused many loads for a budget you set says it once on the picture, with the way back.
  3. Press **`F1`** in-game and set **Texture Detail** to **`-1`** if VRAM still hits 100%.
  4. On 16 GB RAM PCs, make sure your Windows **Pagefile (Virtual Memory)** is enabled on an SSD (System Managed or 16–32 GB).
- **Stutters / frame drops in new areas:**
  - Update to **v1.1.11+** (or **v1.1.11-amd** on AMD), which includes hot-PSO residency for the pipelines earlier runs drew with (today's list: `early-pipelines.txt`; it eliminates first-use driving hitches from launch #2 onward on 16–32 GB PCs), the `v1.1.9` CPU/frame-time speedups (+12% FPS, -41% spikes), the `v1.1.8` RAM leak (`#795`/`#826`) and 5-second GPU settle hitch (`#464`) fixes, and decoupled XMA audio (`#515` + `LEONIDA_AUDIO_LOCK=1`).
  - Optional tuning flags that **actually exist in `leonida`**: `LEONIDA_PIPELINE_WAIT_MS=8` (8 ms per-frame graphics pipeline wait budget), `LEONIDA_KEPT_MIPS_MB=512` (8–12 GB VRAM relief), `LEONIDA_KEEP_GRAPHICS_PIPELINES=1` (keep every graphics PSO the game makes resident: those earlier runs drew with and those made at a draw, no longer all ~100k — **64 GB+ RAM only**), and `LEONIDA_WAIT_SPIN_US=50` (opt-in polling for all title-imported non-alertable single-object waits; no caller-RVA filter yet; set it in the process environment before launch; off by default, capped at 200 µs; start at 50 µs and benchmark the same route because longer spins can hurt frame time). Finite wait timeouts can be extended by the configured spin window plus one in-flight polling call. *(The older `LEONIDA_WAIT_SPIN` name without `_US`, plus flags copied from other chats/forks such as `LEONIDA_SUBMIT_SPLIT`, `LEONIDA_PASSES_HOT`, `LEONIDA_QUIET_WAITS`, `LEONIDA_TEXTURE_ROOM_PERCENT`, or `LEONIDA_KEEP_PIPELINES`, remain no-ops in `leonida`.)*
  - Ensure the game and `Leonida\cache` are on an **NVMe SSD** (you can move `cache\pipelines` to another SSD with `LEONIDA_PIPELINE_CACHE_DIR` or `pipeline_cache_dir` in `settings.ini`), and optionally run `2b-Optional-Defender-Exclusion-RunAsAdmin.bat` to stop Windows Defender from scanning 75,000 `.blob` writes.
  - Compiled pipelines are kept per GPU and driver version (`cache\pipelines\blobs-<vendor>-<device>-<driver>-<hash>`), and an earlier driver's folder of the same GPU is removed by itself, so you never need to wipe `cache\` after updating GPU drivers. Folders of earlier builds (`blobs-windows-v1-...`, the legacy `blobs\`) are not read any more: you can delete them to reclaim disk space. Nor are the lists earlier builds kept in `cache\pipelines\` (`created-pipelines.bin`, `created-shaders.bin`, `quad-pipelines.txt`, `drawn-pipelines.txt`, and `warm-manifest-v1.bin` in those folders): they can go too.

---

### 7. How do I switch between Gamepad and Keyboard/Mouse?
- **Automatic (default, `LEONIDA_CONTROLS=auto`):** Both controller and keyboard/mouse work at the same time — just press a button on your controller or move the mouse. Direct 1:1 mouse camera (`LEONIDA_MOUSE_CAMERA=direct`) is on by default in `v1.1.10+` (set `LEONIDA_MOUSE_CAMERA=stick` to restore emulated right-stick).
- **Force Gamepad-only or KBM-only:** Pick **What you play with** (`Auto` / `Keyboard & Mouse` / `Gamepad only`) under **`F1` → Controls → Controller**, or set `$env:LEONIDA_CONTROLS = 'pad'` (or `'mnk'`) in `Leonida\bin\launch.ps1`. You can also choose button prompt icons (`Auto`, `Xbox`, `PlayStation`, `Keys`) right beside it in `F1`. With `Gamepad only` the game ignores the keyboard and the mouse and leaves the pointer free for other programs.

---

### 8. Copying saves crashed Leonida or started a new game from scratch!
- **Started from scratch:** The active profile directory is normally `Leonida\data\7952987A\` when using the bundled `series-s.cmd` / `series-x.cmd` launchers, which set `LEONIDA_DATA_DIR` to the package's `data` folder. For a custom launcher, check its `LEONIDA_DATA_DIR`; `leonida.exe config` prints the effective `data_dir` when run in the same environment. If `LEONIDA_DATA_DIR` is unset, the Windows default is `%LOCALAPPDATA%\leonida\data`. Copy **both** `saves\` **and** `storage\` into that profile directory, with no extra nested folder.
- **Crashed on launch after copying:** Do **NOT** copy `settings.ini` or `temp\` from another port — only copy the **`saves`** and **`storage`** folders! Delete `Leonida\data\7952987A\settings.ini` if you accidentally copied another port's settings file.

---

### 9. Where did the source code come from, and what if I don't trust prebuilt `.exe` files?
- The original `src.zip` (`commit 1c2a608`, `GPL-3.0-or-later`) was published by the original author in Fluxer announcements.
- The `stock-original` branch of the earlier forge was the **exact, unmodified** source archive; this one does not have it.
- Every single line added in Mandy (`main`) is public and auditable via GitHub commit diffs. If you never run prebuilt `.exe` binaries from the internet (good security practice!), simply install Rust + Visual Studio C++ Build Tools + Windows SDK and run `cargo build --release -p leonida` yourself.

---

### 10. Can I disable lens flares or the vignette effect?
The vignette while aiming and at speed: yes. Turn on **No vignette** in `F1` (Quality, Effects; `no_vignette` in `settings.ini`) (at once), or set `LEONIDA_NO_VIGNETTE=1`: the dark edges the title adds when you aim or go fast are left out, and the exposure no longer shifts at those moments. It is off by default. The same option also takes away the vignette the final picture always has (up to 2.1.4 this part had no effect with the shader folder that comes with the package), the dark top, bottom and sides the game gives the picture by the hour and the weather, and the dark edges its own passing screen effects bring. To keep these last ones, turn on **Keep the edges of effects** beside it (`effect_vignettes`, `LEONIDA_EFFECT_VIGNETTES=1`). On another game build than 1.0.2.1 only the vignette the final picture always has goes.

There is currently no confirmed setting that disables the title's lens-flare effects. The settings menu exposes an **Untested** option named **Lens flare resolution shift** (`lens_flares_screen_res_div_exponent`, values `0`–`4`); its description says it divides the flare resolution by a power of two. This is a resolution control, not an on/off switch, and the project marks it untested, so it is not a verified fix for HDR or frame-generation artifacts. If you experiment with it, change only this value at a time and restore the original value if the image gets worse. For a useful bug report, include the Leonida build, GPU/driver, HDR state, frame-generation mode, and a comparison with HDR or frame generation disabled.

---

### 11. Why does one key trigger two actions (for example, Space both jumps and confirms)?
On foot, `controls.ini` bindings are independent, not context-sensitive overrides: if the same physical key is assigned to several actions, every matching Xbox button is sent while that key is held. (In a vehicle some keys change role: the handbrake key sends **A**, and Shift and Ctrl lean.) In the reported configuration, `sprint = SPACE` and `confirm = SPACE` both send **A**, while `jump = SPACE` sends **X**, which is melee in this title, not jump; together, Space sends **A + X**. With the **Modern PC** layout (the default), give actions that should stay separate different keys, for example `sprint = SHIFT`, `confirm = ENTER` and `jump = SPACE` (`jump` is Xbox X), as that layout ships. The **Classic PC** layout binds `sprint = SPACE` on purpose, because under the title's Default pad scheme **A** jumps; on Classic, keep `sprint` on Space and move `confirm` and `jump` off it instead. See [Controls & Input](controls-and-input.md) for the default layout and custom binding instructions.

### 12. Where are the cache and data folders, and can I move them?
- **Defaults:** a direct `leonida.exe` run uses `%LOCALAPPDATA%\leonida\cache` for derived data and `%LOCALAPPDATA%\leonida\data` for saves and settings; on Linux both default under `$XDG_CACHE_HOME/leonida`, else `~/.cache/leonida`. The packaged Windows launchers set them to `Leonida\cache` and `Leonida\data`.
- **Moving them:** set `LEONIDA_CACHE_DIR` and `LEONIDA_DATA_DIR` in the environment that starts `leonida.exe`, or launch `leonida.exe` directly. The compiled pipeline cache can be moved separately with `LEONIDA_PIPELINE_CACHE_DIR` or `pipeline_cache_dir` in `data\<title id>\settings.ini`. `leonida.exe config` prints the paths actually in use.
- **What is safe:** `cache` is derived data and can be recreated; `data` holds saves and must be kept. Both must stay outside the leonida source tree, which refuses game-derived output inside it.
