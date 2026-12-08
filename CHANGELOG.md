# Changelog

What changed for players, day by day. Everything merged into `main` reaches players at their next **Update Mandy**
in the launcher, so this file goes by day (UTC), newest first, one section per day. Whoever merges a pull request
adds its line here ([CONTRIBUTING.md](CONTRIBUTING.md#maintainer-quick-guide)). Setup installer versions are noted
on the day they were made.

## December 8, 2026

### Performance
- Beta: the D3D12 layer no longer takes command allocators anew every 30 seconds. On an RTX 4070 Laptop and an RTX
  3090 this gave about 1 to 1.5 frames per second more and fewer frames over 100 ms. Set `LEONIDA_ALLOCATOR_TRIM=1`
  to turn it back on.
- Beta: the D3D12 layer keeps what Windows already told it about the game's unused memory and asks again only once
  every 8 frames, instead of asking on every frame. The thread that sends work to the card gains 2.6 to 4.7 ms per
  frame on the cards tested (RTX 3090, 4070 Laptop, 5090). Set `LEONIDA_HOLES_KEPT=0` to turn it off.

### Shader compiling
- Beta: the game now keeps a list of which pipelines it used and which ones were slow to compile, as pipeline
  keys only (no shader). The list stays on your PC until you choose to send it; merged from many players' lists,
  it lets a later release precompile more before you play. `LEONIDA_PIPELINE_TAGS=0` turns it off.

## December 6, 2026

### Crashes and device losses
- Fewer device losses and freezes in the D3D12 layer:
  - a texture view with a count of 0 is refused again, so it cannot remove the device; a view that counts more mip
    levels or slices than its texture has is cut to fit instead of being drawn black; a render target view of a mip
    or slice the texture lacks becomes a null view that draws nowhere, and a 3D target view at a deep mip stays valid;
  - a buffer view that ends past 4 GiB is made by byte offset where the device supports it (the runtime removed the
    device for the other form);
  - a replaced DLSS feature is released only after the command lists that evaluated it have run;
  - with no card chosen, the game's device is made on the high-performance card (on a laptop the integrated GPU came
    first and the run ended in device removed), and falls back to the default card when the chosen one refuses;
  - the static sampler check no longer lets go of buffers and pipelines while the card still runs its list, and gives
    up waiting after 180 s instead of freezing the thread;
  - the shader compiler guard knows our own code before its handler is in place, and a pipeline description cut short
    by its stream size no longer reads past the end;
  - a queue's held wait or signal keeps its fence alive, and a queue is freed between passes over the waiting queues;
  - a released command list takes its recorded value waits with it, so a new list at the same address no longer holds
    its queue until the next present; the same event asked for the same value is one wait, not a growing list;
  - a deferred descriptor flip and a waiting descriptor record read the title's memory safely: a page the title
    unmapped meanwhile no longer faults the game.
- No more crash on a shader write into PC memory when the relay is off (the default on AMD).
- The loader: a thread that faulted on a wait loop another thread had just patched goes on instead of crashing, the
  `clwb` patch is one atomic jump, a sparse read no longer consumes a thread's stack guard page, and the warm-up's
  compiler runs on a thread with a 1 GiB stack.
- Cleaner start and exit: the loader waits for the threads it ended before the game's images detach, skips a thread id
  Windows gave to another process, and writes a game patch whole or not at all; a suspend routine unregistered during
  the exit save is skipped instead of called with freed data; a stale handle can no longer be closed after a refused
  display power request.
- The saved pipeline library is no longer cut or zeroed by two saves at once, the book of known pipelines is no longer
  wiped when an antivirus holds its file, and the pipeline label no longer registers a thread-exit callback (which
  could abort the game with 0xC0000409).
- Fewer freezes in storage and threads: a DirectStorage read that panics fails its request instead of its worker,
  a marker turn that panics no longer freezes every later batch, markers play in queue order, and a thread the system
  refuses no longer aborts a pending call from a panic (it fails with an error, or the task runs in place).
- Audio: a voice no longer ends up muted with a buffer ready when the title and the runtime change the same
  decoder word at once.
- Smaller fixes: the adapter's `GetDesc1` and `GetDesc2` answer instead of returning garbage, a refused memory request
  keeps its own error code, an unknown interface or missing runtime method is logged once instead of every frame, and
  with no commit sample yet the runtime no longer reads "unlimited commit".

### Graphics
- The shader translator now carries the high half of a 64-bit multiply-add correctly. Shaders are rebuilt once
  after this update: the first start takes about 25 minutes longer while the pipelines are compiled again.
- Our overlays (F3, F1, trainer menu, mods' drawings) are laid over the frames after frame generation: no more
  ghosting or smearing of the interface under FSR frame generation. `LEONIDA_HUD_AFTER_FG=0` draws them as before.
- The F3 badge names the FSR frame generator FidelityFX really made (3.1 on an NVIDIA card) instead of the DLL's file
  version, and F3 reaches its full panel in the release build too.
- The F1 menu's "own upscaler" row reads as the game's built-in upscaler, with a help line.

### Performance
- Reflex without frame generation is off in the beta again (`LEONIDA_REFLEX=0`): the beta measured 8.5 % slower than
  the main build on an RTX 3090 with the same recipe (35.1 vs 38.4 frames/s, the title waiting 13.9 ms at presents
  against 2.1).
- DirectStorage markers are played by numbered turns, so no worker waits on the lanes while one thread plays them.
- Less work and memory on the title's threads: one decode buffer per audio connection instead of 46 KB a packet,
  audio heap blocks zeroed outside the heap lock, a queue's held entries taken off the front without moving the rest,
  descriptor writes waiting for a host heap kept as one bit a slot, and a shader checked once for the structure builder.
- A pipeline library save started by a worker no longer waits for one already running.
- Copies that ray tracing reads stay on the card: the card total they count against is counted down when a
  copy goes, so later copies are no longer left in PC memory for the rest of the session. The spare buffers of exact
  view copies are bounded to 256 MiB.
- A 4 GB shader cache file is no longer taken for a full cache when the driver's shader cache size is Unlimited; the
  next start no longer empties the game's driver cache and rebuilds every pipeline.

### Launcher
- No black console window beside the launcher: `Launcher.bat` starts it without a console, and the programs it runs
  (build tools check, `taskkill`, `winget`, the runtime build) get no window of their own.
- `leonida.exe` hides a console made for it alone when started from Explorer or a shortcut, and the F1 restart opens
  none under the launcher; `LEONIDA_SHOW_CONSOLE=1` keeps it shown.

### For testers and contributors
- Off by default, for measuring:
  - `LEONIDA_MWAITX_WAIT=1` (or `2`, in steps): an emulated `mwaitx` sleeps on its address, 1 ms at most, instead of
    spinning (about 17.8 ms of processor a frame on an RTX 3090 run);
  - `LEONIDA_TABLES_UNCHANGED=1`: a descriptor table a root slot bound unchanged is not read and hashed again
    (`LEONIDA_TABLES_UNCHANGED_CHECK=1` hashes anyway and counts the misjudged ones);
  - `LEONIDA_NONCOHERENT_NO_BACK=1`: shader writes to non-coherent memory stay on the card (`..._CHECK=1` counts the
    stale reads);
  - `LEONIDA_HEAP_TWIN_SKIP=<list>` keeps parts of the twinned memory out of the heap twin, and the twin's per-frame
    line gains counters;
  - `LEONIDA_NEUTRAL_RETRY=1`: a failed gray stand-in texture is tried again, once a second at most, instead of being
    kept as failed for the whole run;
  - `LEONIDA_RAY_GUARDS=1` neutralises undefined rays before a ray query, `LEONIDA_COUNTED_LOOPS=1` keeps the limit
    a loop that counts to a literal asks for, `LEONIDA_SKIP_MASKED_OUT=1` leaves out a draw whose sample mask keeps no
    pixel;
  - `LEONIDA_VIEW_SLOT_RETURN=1` gives back what a view slot the title frees showed, `LEONIDA_FETCH_PARTS=1` fetches
    only the changed 4 KiB sub-blocks of a piece;
  - `LEONIDA_BASE_LEVEL_MEMO=1`, `LEONIDA_HEAP_SYNC_COALESCE=1` and `LEONIDA_VALUE_BOOK_LAZY=1` each skip repeated
    work on the list threads.
- `LEONIDA_STREAMED_FINALS=1` (title memory the title will not write again, so copies stop asking the write watch) is
  stricter: only whole pages of a chunk are final, a placement or a write of ours ends what was final under its
  bytes, and the line counts the write-watch asks avoided each frame.
- The alias pool stays off in the beta after green and brown blocks showed inside a house; its barrier and discard
  timing, fault replay and copy release got fixes meanwhile.
- Tools (#3585 to #3593): the claims reader ignores code blocks closed with CRLF and applies close and claim lines in
  comment order; the A/B comparison no longer dilutes a phase counter with pairs that logged none and rejects a hidden
  value for a plain setting; bug reports keep every line within the limit; a relative missing path in a report is
  probed in the current folder; the archive scanner validates its limit in the Python API and no longer joins a
  stream as a continuation when it is not one.
- New opt-in switches, all off by default: `LEONIDA_SUBRENDER_WORKERS` (6 to 8 recording threads),
  `LEONIDA_EVENT_MEMORY` (event-driven memory, `check` to compare) and `LEONIDA_EVENT_PAGER` (its streaming pager,
  not to be used yet). See `d3d12/docs/switches.md`.

## December 5, 2026

### Crashes and device losses
- A device loss now says where it happened in the normal build too: `LEONIDA_D3D12_DRED=faults` is read by every
  build, at next to no cost, so the faulting address of a lost device is no longer missing from the log.
- A page-mapping call past the top of the address space is refused instead of panicking a title thread, and a patch
  site past its end is not read; more than eight render targets are cut instead of asking for 32 GB; a narrow text
  path uses the ANSI code page, so a game under a folder with accents gets the bytes it expects.
- XMA voices are decoded on demand when the decoder thread cannot start (none was decoded before).
- The console queue's missing methods exist (suspend, resume, signal with flags, clock calibration, the empty ones):
  a window close no longer logs a failed method, and the queue tables have their full slots.
- The pipeline library's write at the end of the warm-up can no longer keep the game held at its menu.
- Smaller fixes: DLSS frame generation asks again for an amount it refused (#3518), the audio gain default is 1.0 (it
  was 2.0 and crackled) and the audio status block is atomic.

### Graphics
- FSR 3 frame generation reads the depth buffer with the right view type, prepares its barriers and leaves room for
  textures (#3206).
- DLSS frame generation on a nearly full card: the request answered "out of video memory" is taken as set instead of
  being asked again every few presents (each request restarted the count, so almost no frame was generated).
- In the beta, the frame generation changes are on by default (`0` turns each off): 8 back buffers
  (`LEONIDA_FG_BACK_BUFFERS`, `0` keeps 2), DLSS frame generation switched off around a window resize
  (`LEONIDA_FG_RESIZE_OFF`) and switched off and on again when it shows one frame a present for 90 presents
  (`LEONIDA_FG_REARM`), the scene alone tagged as the picture without the interface on Series S
  (`LEONIDA_FG_HUDLESS_PLANES`), and FSR's context made with what the title's upscale says of its inputs
  (`LEONIDA_FSR_FRAMEGEN_TITLE_FLAGS`).
- FSR 3 frame generation gets the colour without the interface on Series X, so generated frames no longer smear the
  HUD (`LEONIDA_FSR_FRAMEGEN_HUDLESS`, `0` turns it off).
- The F1 menu gains Brightness rows (exposure and shadow lift, changed live; `LEONIDA_MENU_BRIGHTNESS=0` hides them)
  and says whether HDR is really shown (F1 and F3; `LEONIDA_HDR_STATE=0` hides it). Its page key is always shown.
- A texture a DirectStorage read fills at another view of the same pages is uploaded again
  (`LEONIDA_DSTORAGE_ALIAS_REFRESH=0` turns it off), and samplers made before the first DLSS upscale take the mip
  ratio the settings ask for.

### Performance
- Reflex without frame generation on by default in the beta (`LEONIDA_REFLEX=1`; turned off again on December 6).
- Idle textures are let go from just under the texture room line, and the line rises once frame generation runs
  (`LEONIDA_ROOM_LINE_FG=0` turns it off); the texture room is 80 % for any frame generation, not only FSR 3, and the
  render-target reserve follows the targets' peak (`LEONIDA_TARGETS_ROOM_FROM_PEAK=0` gives back the flat reserve).
- Memory and textures, on by default in the beta: textures are drawn without waiting and the allocator is trimmed now
  and then (`LEONIDA_TEXTURE_NO_WAIT`, `LEONIDA_ALLOCATOR_TRIM=0`; RTX 4070: same frame rate, a shorter longest frame,
  130 to 220 MB less video memory), and a texture pass stops after 24 ms and all of a frame's passes after 8 ms
  (`LEONIDA_TEXTURE_STAGE_MS`, `LEONIDA_TEXTURE_FRAME_MS`; frames over 100 ms 28 to 10 on an RTX 4070 tour).
- Threads: the title keeps every processor of the process (`LEONIDA_TITLE_AFFINITY_FREE=0` turns it off), its
  requests for a priority above normal are held at normal (`LEONIDA_TITLE_PRIORITY_MAX`; RTX 3090: +0.5 to +1.0
  frames/s), and the list threads number half the logical processors, 4 to 8, instead of a fixed 6.
- Pipelines and lists, on by default in the beta: a list's preludes recorded beside the submitting thread
  (`LEONIDA_ASYNC_PRELUDES`), the pipelines of the early list started from the book (`LEONIDA_PIPELINE_PREFETCH`),
  a pass over the screen queued with the screen workers (`LEONIDA_SCREEN_EARLY`), siblings of a pipeline a draw asks
  for queued ahead (`LEONIDA_PIPELINE_SIBLINGS`) and the book of known pipelines (`LEONIDA_PIPELINE_BOOK`).
- Copies and waits, on by default in the beta: copies found by their kept range (`LEONIDA_COPY_RANGE_SEARCH`), an
  identical page remap skipped (`LEONIDA_REMAP_SKIP_SAME`), read-backs that wait only for remaps of their own range
  (`LEONIDA_TEXBACK_RANGE_LOCK`), the console queue's suspend and resume (`LEONIDA_QUEUE_SUSPEND`), and for hardware
  ray tracing: inputs read as copies, readable pages probed, a refit reading only a source whose build was submitted
  and the RT tables walked once per scatter mapping (`LEONIDA_HWRT_BLAS_DIRECT`, `LEONIDA_HWRT_READABLE_PROBE`,
  `LEONIDA_HW_RT_REFIT_BUILT`, `LEONIDA_HWRT_FREED_GATHERED_SCATTER`).
- The idle texture sweep looks through the textures that have a host copy, not every texture of the run.
- Written pages are published without a temporary vector (#3569).

### Launcher
- PLAY runs the release build; a new **Diagnostic mode** runs the diagnostics build. It frames the launcher window in
  red, shows a pill in the game and asks for crash breadcrumbs (`LEONIDA_D3D12_DRED=light`, much slower); a normal
  start stays on `faults`. The F1 menu's Crash breadcrumbs is On or Off and agrees with it. Texts in French, German,
  Spanish and Portuguese.
- Update Mandy and Tools > Rebuild the runtime build the release build.
- Title memory windows stay off cards under 12 GB on PCs of 20 GB or more (an RTX 3080 10 GB lost 2 GB of its card to
  them) (#3496), and the shader-cache probe runs on the launcher's own thread (#3564).
- A start no longer ends right after the precompile under Windows PowerShell 5.1, and Series X with DLSS no longer
  warns that the world is not lit.

### For testers and contributors
- `build-nvidia.ps1` and `play-d3d12.ps1` take `-Build diag|release` (default `diag`); a missing build is built first,
  and a release build that cannot be made falls back to a diagnostics build already there, and says so.
- Off by default, for measuring:
  - pipeline warm-up: `LEONIDA_PRECOMPILE_ALL=1` (the whole book while the title is held at its menu),
    `LEONIDA_PIPELINE_LET_GO_WARMED=1`, several `LEONIDA_WARM_*` switches (more rounds, retries, quarantine, one make
    per name, only pipelines earlier runs drew with) and `LEONIDA_PRELOAD_SCHEDULE` (slowest first);
  - `LEONIDA_DESERIALIZED_PIPELINES` (compute and graphics pipelines loaded precompiled), `LEONIDA_PIPELINE_COMPUTE_WAIT`
    and `LEONIDA_PIPELINE_BOOST` are off after a grey world on an RTX 5090 and 351 s of dispatches waiting on an
    RTX 4060;
  - memory: `LEONIDA_CARD_BUDGET=1` (one card budget), `LEONIDA_BCPACK_CACHE=1` (decoded results cached on disk),
    `LEONIDA_WC_ON_DEMAND=1`, `LEONIDA_HOST_COPY_CAP_MB`, `LEONIDA_TEXTURE_DETAIL=1|2` (streamed textures coarser),
    and counters: `LEONIDA_COMMIT_BREAKDOWN=1`, `LEONIDA_CLASS_STATS`, `LEONIDA_REMAP_STATS`,
    `LEONIDA_FRESH_TABLE_STATS`, `LEONIDA_TABLE_WRITE_COUNTERS`;
  - lists: `LEONIDA_TABLES_IN_PLACE=1` (tables with constant buffers left to the title's slots), `LEONIDA_CARD_FETCH=1`,
    `LEONIDA_TITLE_NAMES=1` (the title's object names on the host objects), the alias pool
    (`LEONIDA_ALIAS_POOL=1` with `LEONIDA_ALIAS_SHARE=1`: host copies of render targets share memory) and the heap
    twin (`LEONIDA_HEAP_TWIN=1`);
  - audio and input: `LEONIDA_DSP_RAMP=1`, `LEONIDA_DSP_CLIP_STATS=1`, `LEONIDA_RUMBLE_THREAD=1`, `LEONIDA_KEYBOARD=1`
    (the mouse turns the camera 1:1, F2 frees the pointer);
  - picture: `LEONIDA_OUTPUT_ASPECT=16:9|16:10|21:9|32:9|4:3` (Series X, with an F1 row), and
    `LEONIDA_FG_REFLEX=boost` (Reflex On + Boost).
- `LEONIDA_MESH_OUTPUT_STRICT` and `LEONIDA_STRICT_JOINS` turn on only at 1 (`=0` used to turn them on), and
  `LEONIDA_ROOT_SRV_DIRECT=0` keeps the bounded root tables instead of going back to the path that removes the device.
- Tests and build (#3516, #3525, #3553, #3563, #3567): the texture time caps are measurable in the A/B phases
  (passes cut short), the number of LLVM compile jobs can be capped and the launcher's desktop shortcut tests stay off
  the real desktop.

## December 4, 2026

### Crashes and device losses
- Fewer device losses (0x887A0005):
  - command lists handle the memory-value writes and waits the console uses besides the two that were modelled,
    with their mask and engine (#3439);
  - descriptor records that cross a watched page are mirrored whole (#3445), with a GPU test on a real heap (#3448);
  - background shader compilation is off by default on NVIDIA when Windows Developer Mode is on (#3437, with #3301);
  - a removed device is handled cleanly in the fence and replay paths (#2980, #2994).
- No more 0xC0000094 right after the first upscale: the upscaler's jitter phase count can no longer be 0, and a
  refused FidelityFX context gets a safe stand-in (#3443).
- Memory below 4 GiB: the 32-bit window the title needs is held from the start, and a refused large-page commit lets
  the title fall back to small pages instead of failing with 0x8007000E (#3444). When a 32-bit reservation is still
  refused, the log lists what fills that window (#3433).
- The game no longer crashes when its console or log pipe is closed (#3447, #2945, #2946, #2947).
- Smaller fixes: audio capture overflow (#3001), async status race (#3438, from #3395), texture uploads ahead
  (#3432), shader validator errors (#3010), several overflow guards (#3005, #2896, #2892, #2983).
- On AMD cards the beta has fewer device losses: the relay is off by default there (#3403; `LEONIDA_RELAY=2` brings it
  back, at fewer frames a second) and the breakable glass's alpha prepass, which AMD's driver compiler crashes on, is
  not compiled (#3461; `LEONIDA_AMD_GLASS_PREPASS=1` compiles it).
- Hardware ray tracing: a buffer written by a DXR postbuild query is set back to its common state (#3406), and
  objects the card is done with are released even when one submission's number finishes out of order (#3407).
- A freeze report in the log after 15 s without a frame (`LEONIDA_STALL_REPORT=0` turns it off), and a crash report
  that shows the code around the fault without any of the game's bytes (#3416).

### Graphics
- DLSS and frame generation honour FidelityFX's jittered motion vectors flag: no more shaking picture (#3378).
- Mesh pipelines can draw through compute shaders, a fallback path (#3128).
- Agility SDK 1.621.0 can be installed as an option: `Get-D3D12.cmd -Version 1.621.0` (#3330).
- HDR10 output when Windows HDR is on for the screen the game shows on; otherwise one warning line and SDR as before
  (#3462; `LEONIDA_HDR=0` turns it off).
- On supported Radeon cards (RX 6000, 7000 and 9000, and the matching integrated ones) AMD's FSR 4 upscaler makes the
  picture instead of the stretch (#3404; `LEONIDA_UPSCALE=stretch` turns it off), and FSR frame generation is chosen
  by itself, the FSR 4 generator on RX 9000, FSR 3.1's elsewhere (#3465; `LEONIDA_FSR_FRAMEGEN=0` turns it off).
- DLSS mip bias: the title's textures pick sharper mip levels while DLSS upscales (#3415; `LEONIDA_MIP_BIAS=0`).
- F1 and F3 in the launcher's look, in the player's language (English, French, Spanish, Portuguese, German), with
  pad support (#3491).
- A short notice on screen when Windows has less than 2 GB of commit memory left (#3408; `LEONIDA_LOW_COMMIT_MB=0`).

### Performance
- Cards under 7.5 GB keep 512 MB under Windows' video memory budget (#3400; `LEONIDA_VRAM_MARGIN_MB=0`).
- Hardware ray tracing walks its tables once for all the ranges a page-mapping copy frees (#3401;
  `LEONIDA_HWRT_FREED_GATHERED=0`).
- Programs that share work memory take the exact shader path first (#3420; about 10 of 2,734 programs change, the
  shader cache is rebuilt once at the first start; `LEONIDA_LDS_EXACT_FIRST=0`).

### Launcher
- **Auto** preset chosen from your card's video memory and your PC's RAM (#3405).
- Key-binding page, a frame-generation warning on 8 GB cards, clearer Git errors on first download (#3421).
- Missing Rust or C++ build tools are named before the first build (#3187); the build also works when Rust is not
  MSVC-hosted (#3426).
- Updates follow the copy you use (main or beta), are checked every 30 minutes, and the launcher restarts cleanly
  when it changed itself (#3425, #3427, #3303); a failed start now reports the failure to the launcher (#3220).

### For testers and contributors
- `LEONIDA_PRELOAD_SAVE_EVERY=<seconds>` saves the pipeline library during the warm-up, so a stopped warm-up keeps
  its work (#3446).
- Pad recording and replay (#3119), stall traces that name the slow command-list operations (#3136), a 64 MB stack
  for the driver's compiler threads (#2588).
- How the beta branch is filled and kept in step with `main`: `docs/beta.md` (#3428).
- `cargo clippy -D warnings` is clean again on `leonida-gpu` (#3453).
- The game gate keeps its run's numbers in a checked `run.zip` (#3483), and a new tool lines up the
  ExecuteIndirect census with the CPU A/B phases (#3500).
- More GPU and shader tests on the D3D12 layer (raw views read by a shader, a sampler record across two
  watch pages, legacy MAD lowering, the frame-generation fps limit) and a stricter `xtask` policy check
  that keeps data out of source files (#2815, #2975, #3294, #3448, #3295).
- In a release build, the launcher settings that leave passes out (motion blur off by default, water
  transmission, hair shadow masks, ray-tracing resolve) now work too, as they did in diagnostics builds (#3505).
- A new `scripts/bench_compare.py` compares two builds in game, A B B A, and refuses runs that would not
  measure what they claim (#3524).
- Off by default in the beta: the heap twin (#3399, `LEONIDA_HEAP_TWIN=1`) cost about 40 % of the frame rate on an
  RTX 3090, and the Series S profile's 2560x1440 or 3840x2160 output through DLSS (#3412,
  `LEONIDA_SERIES_S_OUTPUT=1440|2160`) is a player's choice. If FSR 4 looks wrong on AMD, try `LEONIDA_FSR4_FLAGS=0x68`.

### Known issues
- 8 GB cards run at the edge of their video memory; 6 GB cards are not enough.
- RDNA 2 (RX 6700 XT / 6800 XT): device loss with the default `LEONIDA_THIN=1`; set `LEONIDA_THIN=0` (#3264).
- With no controller connected, button prompts show PlayStation icons instead of the keyboard's; work-around:
  `LEONIDA_PROMPTS_PAD=xbox` (keyboard icons) or `LEONIDA_PROMPTS=xbox`.
- Cards without shader model 6.6 and mesh shaders (for example the RX 500 series) are not supported.

## December 3, 2026

- Setup v1.0.1 (first installer).
