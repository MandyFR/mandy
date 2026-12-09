# Mandy beta

This branch is `main` plus pull requests that are still being tested. It is rebuilt from scratch, at most once a
day, so its history changes: the launcher's Update keeps your old state as a `backup/before-update-…` branch and
moves on (see docs/launcher.md). To go back to the stable version, set the branch to `main` in the launcher's
Settings (Mandy repository).

**Beta is never proof that a pull request works.** A gain or a crash seen here cannot be pinned on one pull request:
each one is still checked on its own before it is merged into `main`.

When you report a problem, say that you are on beta and paste the launcher's "Copy info" (it names the branch and
its commit), plus the build below.

## This build

- Updated on 2026-12-09 (batch 8): four pull requests that were waiting on code conflicts. #3484 decodes an XMA frame
  that spans two published input buffers across both, instead of taking it for the end of the input. #3544 zeroes only
  the prefix of a staging piece that held something before, not the whole buffer. #3582 has
  `scripts/indirect_census.py` take the Present intervals' statistics from `scripts/present_windows.py` (same
  numbers), so the two agree. #3504 keeps the Series X settings and its 4K interface canvas at 1080p and 1440p
  (`LEONIDA_OUTPUT`), instead of laying the interface out for a smaller screen. Rust changed: the workspace's
  `cargo check --locked` and the tests of the three crates it touches (`leonida-hle`, `leonida-gpu`, `leonida-loader`)
  pass here; `switches.md` regenerated for the staging readback test's folder. The `diag` build was not run on this
  batch.
- Updated on 2026-12-09 (batch 7): five runtime changes. #3379 leaves out the traced shadow passes when the BVH
  builder is not there; #3402 makes other threads wait for the device-loss report (3 s, as an earlier port) before the run
  ends; #2851 adds `LEONIDA_TITLE_MEMORY_SCALE` (1 to 2.5, unset 1); #3198 adds `LEONIDA_MIN_WORKING_SET_MB` (opt-in);
  #3072 reads and detiles only the written levels of a write-watched texture (`LEONIDA_PARTIAL_DETILE`, off). Check:
  the workspace's `cargo check --locked`.
- Updated on 2026-12-09 (batch 6): three documentation pull requests fold measurements into `findings.md` (#3536: the
  process's memory, the thin lists' time, the masked twins' wait budget; #3528: an eight-core PC with an 8 GB card and
  16 GB of RAM; #3311: an 8 GB RTX 4060 through a night of gate runs), #3510 caps texture passes in `play-nvidia.ps1`'s
  play set (24 ms a pass, 8 ms a frame, as an earlier port's launcher sets them; a texture may show a frame or two later in a
  burst), and #3457 adds diagnostics only. Checks: the workspace's `cargo check --locked` and the play script's own
  test, `tests/test_play_texture_smoothing.py`.
- Updated on 2026-12-09 (port, paid lot): the replacement rules by shader hash now run (`6553721062`), and `hle` got
  its input and settings parents (`738a43b704`): SDL pads, input counters, the F10 menu and the storage queue depth.
  Both are behind `vodka`, off by default. **The shader translator's fingerprint changed again**: the next start
  translates every shader once more (minutes), then stays valid.
- Updated on 2026-12-09 (batch 5): #3663 adds `LEONIDA_WC_NO_BACK_ANY=1`: the write-combined path that
  `LEONIDA_WC_NO_BACK` takes when the title's buffer has a card-side copy is taken where it has none, which is the
  case for 2-4 GB cards started with `LEONIDA_CARD_BUFFERS_MB=0`. Off by default; a player who does not set it sees
  no change.
- Updated on 2026-12-09 (batch 4): two corrections. #2999 prints a note when DLSS is asked for and no card is named
  (Windows' default card may be the integrated chip, where DLSS cannot start). #3611 keeps the frame the Vulkan
  runtime composed readable when the present comes back out of date, instead of dropping the sample. Checks: the
  workspace's `cargo check --locked`, `tests/test_leonida_launcher.py`, `tests/test_win_launchers.py`, and `gta6rt`
  built in RelWithDebInfo.
- Updated on 2026-12-09 (later): the launcher's glass pass (`d0a18f30e9`): rounded cards and soft shadows drawn with
  Pillow, a halo background, compact label/value rows, a footer that no longer clips, one caption instead of two, and
  the Runtimes page in two columns. Without Pillow (or in `LEONIDA_LAUNCHER_FLAT=1`) it keeps the flat look.
- Updated on 2026-12-09 (batch 3): five pull requests closed as in beta. Two add files: #2985 (a GPU test record,
  RTX 5050 on Windows 11) and #3665 (the group-packing times on the card in `findings.md`: k=2 or 4, not 8). The
  three others are already in beta by their content, so their merge only records the head: #3419 (the game gate's
  retry and driver control), #3429 (naming the module behind a missed heap view record) and #3539 (valid ambient
  light channels kept). Nothing to rebuild and nothing changes for players: a record, documentation and tools only.
- Updated on 2026-12-09: the launcher's second pass (`9e1f7c05d1`): `Jouer` gets a state dot and chips, label/value
  rows and a one-line update bar, `Sortie` a short toolbar, the rail drawn glyphs, and a `Runtimes` page with one card
  per component of `tools/runtimes.json` (Verify / Import / Folder, and a checked count). Pillow ships with the build
  (`07dc994639`); a source checkout installs it in the background at startup and keeps the flat look until it lands.
- Updated on 2026-12-09: the expensive half of the port (`87984eb9a5`), off by default behind `vodka`: the settings
  layer, the input statistics, the prompts and three shader modules, with the seam that lets them compile. 24 files
  that need APIs this tree does not carry stay undeclared; the commit lists them and says why.
- **Expect one long first start after this update.** The port changes the shader translator's fingerprint: the cached
  translations no longer count, and the first start translates every shader again and builds their pipelines once more
  (about an hour on some PCs, minutes on others). It is expected, it happens once, and it stays valid afterwards.
- Built on 2026-12-08 from `beta2` at `5160693e93`: beta2 (the memory work, with the vehicle spawn wait) promoted into beta by a commit that keeps both histories and takes beta2's tree (`a19b0801ed`).
- Updated on 2026-12-08: held holes (`LEONIDA_HOLES_KEPT=all`) and pipeline tags (`LEONIDA_PIPELINE_TAGS=1`) on by default (`334d7a6f2e`).
- Updated on 2026-12-08: NVIDIA's shader heap raised at every NVIDIA start, with or without ray tracing (#3637, `0a4d031100`).
- Updated on 2026-12-08: `main` at `1862db42e` merged in (XCL credited for the console instruction decoder; docs only).
- Updated on 2026-12-08: 15 pull requests added on top: #3565, #3574, #3576, #3594, #3601, #3604, #3605, #3606,  #3607, #3612, #3618, #3623, #3633, #3644, #3657. Tools, tests and documentation first; of the runtime changes,
  #3618 is off unless a folder is given, #3623 is opt-in in the code and turned on here by `beta-defaults.txt`,
  #3612's shape cache is on by default (`LEONIDA_SHAPE_CACHE=0` turns it off) and #3644 is a fix, as the table says.
  #3634 (PSO release) is left out: it conflicts in code with #3618 in
  `pipeline.rs` (both move the shader's host code), and comes in once one is fitted onto the other.
- **Expect one long first start after this update.** #3618 adds files to the shader translator, so its fingerprint
  changed: the cached translations no longer count, and the first start translates every shader again and builds their
  pipelines once more (about an hour on some PCs, minutes on others). It is expected, it happens once, and it stays
  valid afterwards. Going back to the beta of before this update and forward again pays it again.
- Updated on 2026-12-08 (later): #3649 (a reusable `Scratch` for BCPack decodes) and #3655 (the shadow snapshot pool
  drops a small return without taking its lock) added. #3429 (naming the module behind a missed heap view record) is
  already in beta by its content: merging it adds nothing.
- Updated on 2026-12-08 (later still): #3630 (the autopilot benchmark follows a recorded line; the mod ships disabled)
  and #3631 (the loader's budgets for a pinned render scale of 1.0 at 3840x2160, DLAA) added. #3645 is left out: it
  touches the shader translator, so it would force one more full recompile; it comes in with T8, in the same
  translator change.
- The lines below are the beta of 2026-12-04, kept as its history.
- Updated on 2026-12-04: #3420 (LDS exact-first, enlighted) added on top at OreoFR's request, before its in-game run on the RTX 3090.
- Only pull requests that compiled, passed their tests and were accepted by a separate reviewer are in it.
- Updated on 2026-12-04: #3415 and #3416 added on top (no rebuild).
- Updated on 2026-12-04: `main` at `4d9e4d05d` merged in (the launcher's main/beta menu and Auto preset; no rebuild).
- Updated on 2026-12-04: `main` at `7739c45df` merged in (#3427: after *Update Mandy* the launcher restarts itself when its own files changed, also in the installed app, and the status corner shows the new commit).
- Updated on 2026-12-04: `main` at `e1a13ab25` merged in (#3425: the launcher checks for updates by itself every 30 minutes).
- Updated on 2026-12-04: `main` at `c43bc6410` merged in (the DLSS shake fix #3378 is now in main too; the launcher's key-binding page, 8 GB frame-generation warning and Git error help from #3421).
- Updated on 2026-12-04: #3401, #3403, #3406, #3407, #3408, #3412 added on top (no rebuild). #3404 (FSR 4 on AMD) is
  left out: it conflicts in code with #3378 (both add a field to the upscale record and take the same bit of
  it, `list.rs` and `ffx.rs`); it comes in once one of them is moved onto the other.
- Updated on 2026-12-04: #3404 (FSR 4 on AMD) added on top (no rebuild), fitted next to #3378: each has its own bit of
- Updated on 2026-12-04: `main` at `863694e28` merged in (#3428: docs/beta.md, how maintainers fill, check and sync this branch).
- Updated on 2026-12-04: `main` at `f70caeea4` merged in (the night's 34 merges, among them #3437: background shader work off by default on NVIDIA with Developer Mode on; #3433: the low 4 GiB window is listed when a title reservation fails; #3330: Agility SDK 1.621.0 as an option).
- Updated on 2026-12-04: `main` at `30c683055` merged in (#3453: clippy -D warnings clean again on leonida-gpu, no behaviour change).
- Updated on 2026-12-04: #3478 back in (as in `main`): a player crashed the same way on this branch without it, so it is not the cause of the intro crash.
- Updated on 2026-12-04: #3461, #3462 and #3465 (Darner ports) added on top at OreoFR's request, before any in-game run and before a separate review: they need AMD cards and an HDR screen to be checked. Documentation conflicts kept both sides; `switches.md` regenerated.
- Updated on 2026-12-04: `main` at `44c480a5f` merged in (#3469: tests only on the lists' value waits, no change for players).
- Updated on 2026-12-04: `main` at `ebbb84048` merged in (#3470: switches.md regenerated for LEONIDA_WAIT_TEST_CHILD, no change for players).
- Updated on 2026-12-04: `main` at `bba262b94` merged in (the GXDK batch #3472 to #3478: barriers, tiling, counted graphics overflow, samplers, frame waits, Freebuff descriptors, queue tables; in-game gate PASS on an RTX 4060).
- Updated on 2026-12-04: `main` at `00e245be5` merged in (#3291: an opt-in ceiling on a frame's texture passes, LEONIDA_TEXTURE_FRAME_MS; #3480 LEONIDA_DSTORAGE_THREADS and #3481 an indirect census, both off by default; nothing changes for players).
- Updated on 2026-12-04: `main` at `f22b9fa64` merged in (#3482: the texture frame ceiling's review follow-ups, off by default, nothing changes for players).
- Updated on 2026-12-04: `main` at `6491bc1a1` merged in (#3486: LEONIDA_AB phases report CPU time; #3487: the gate ignores crashes.log entries older than the run, LEONIDA_SUSPEND_DEADLINE_MS; nothing changes for players by default).
- Updated on 2026-12-04: `main` at `0036195a7` merged in (#3455: the launcher's What's new page, Direct3D 12 runtime menu, play log, F1/launcher sync, game file checks, mod manager fixes for the installed app; `release.yml` conflict resolved with main's version).
- Updated on 2026-12-05: memory batch at OreoFR's request (no rebuild): `LEONIDA_TEXTURE_NO_WAIT=1` (textures drawn without waiting; set in `d3d12/scripts/play-nvidia.ps1`, beta texture block, since the play set says 0) and `LEONIDA_ALLOCATOR_TRIM=1` (`beta-defaults.txt`). RTX 4070, two pairs on/off: same frame rate, longest frame about 70 ms shorter, 130-220 MB less video memory. `=0` turns either off.
- Updated on 2026-12-05: `main` at `f4b0404e9` merged in (#3483: the gate exports its run numbers; #3500: an ExecuteIndirect census tied to the CPU A/B phases; tools only, nothing changes for players).
- Updated on 2026-12-05: texture smoothing on by default at OreoFR's request (no rebuild): `LEONIDA_TEXTURE_STAGE_MS=24` and `LEONIDA_TEXTURE_FRAME_MS=8` (#3291) in `beta-defaults.txt`, as an earlier port's launcher sets them. RTX 4070, automatic teleport tour, per-frame times: frames over 100 ms 28 -> 10, 99th percentile 113 -> 84 ms, same frame rate (one pair so far). The GXDK batch (#3472-#3478) stays in.
  the upscale record now (#3378's "motion vectors jittered" keeps bit 2, #3404's FSR 4 moved to bit 3, the field of view
  in the high half), and FSR 4's context takes the title's flags, its jitter flag included, as DLSS does. Whichever of
  the two is merged into `main` second needs the same fit.

| Pull request | Head | What it does | On by default here? | How to turn it off |
|---|---|---|---|---|
| #3484 | `24ea1c246` | audio: an XMA frame that spans two published input buffers is decoded across them, instead of being taken for the end of the input | yes (it is the fix) | no switch |
| #3544 | `a2dfa9c39` | the staging pool zeroes only the prefix a piece held before, not the whole buffer it hands out | yes (it is the fix) | no switch |
| #3582 | `baaf9967b` | tools: `indirect_census.py` takes the Present intervals' statistics from `present_windows.py` (same numbers) | tools only, same output | no switch |
| #3504 | `d9cdb7386` | Series X at 1080p or 1440p (`LEONIDA_OUTPUT`) keeps the title's settings and its 4K interface canvas, instead of the layout a smaller screen gets | yes, when that output is asked for | `LEONIDA_OUTPUT=3840x2160`, the title's stock output |
| #3379 | `c42ae891a` | traced shadow passes are left out when the BVH builder is not there (they shaded nothing and clogged the cold pipeline queue) | yes (the behaviour when the switch is unset) | `LEONIDA_SKIP_RT_SHADOW=0` runs them anyway; `=1` leaves them out even with the builder |
| #3402 | `191c904f8` | other threads wait for the device-loss report before the run ends, so the report is written (3,000 ms, as an earlier port) | yes (`LEONIDA_REMOVAL_WAIT_MS`, 3,000 when unset) | `LEONIDA_REMOVAL_WAIT_MS=0` |
| #2851 | `737fcd3dc` | `LEONIDA_TITLE_MEMORY_SCALE=<x>` (1 to 2.5) tells the title it has that many times its console's memory, in whole 2 MiB pages | no: a number the player chooses (1 when unset, as before) | unset it again (or `=1`) |
| #3198 | `c176e9716` | a minimum working set for the process on PCs with little RAM, asked for once at device creation (`LEONIDA_MIN_WORKING_SET_MB`) | no: opt-in (unset or 0: none, as before) | it is off unless set |
| #3072 | `9c6a39587` | a write the write watch sees in a texture reads and detiles only the levels and layers on the pages written, not all of its memory (`LEONIDA_PARTIAL_DETILE`) | no: off by default | `LEONIDA_PARTIAL_DETILE=1` turns it on |
| #3536 | `f9b35a794` | `findings.md`: the recent measurements folded in (the process's memory, the thin lists' time, the masked twins' wait budget), corrected against `main` | not a behaviour | no switch |
| #3528 | `8f282af9c` | `findings.md`: an eight-core PC with an 8 GB card and 16 GB of RAM, through gate runs and switches | not a behaviour | no switch |
| #3311 | `1bf14ce71` | `findings.md`: an 8 GB RTX 4060 through a night of gate runs, its switches measured | not a behaviour | no switch |
| #3510 | `7373f449e` | `play-nvidia.ps1`'s play set caps texture passes: 24 ms a pass and 8 ms a frame, as an earlier port's launcher sets them | yes (both numbers are in the play set) | `LEONIDA_TEXTURE_FRAME_MS=0` takes the frame ceiling off; `LEONIDA_TEXTURE_STAGE_MS=250` restores a pass's 250 ms |
| #3457 | `2cd4c0d55` | diagnostics: the texture queue's class 1 split (never uploaded, waiting for a re-look), the slots held for card room, first arrivals and the last pass's room, on the diagnostics build's five-second line | diagnostics only (`diag` build); nothing drawn changes | no switch |
| #3663 | `14283168f` | `LEONIDA_WC_NO_BACK_ANY=1`: the write-combined path `LEONIDA_WC_NO_BACK` takes with a card-side buffer is taken where there is none (2-4 GB cards with `LEONIDA_CARD_BUFFERS_MB=0`) | **no**: a switch for 2-4 GB cards | it is off: `LEONIDA_WC_NO_BACK_ANY=1` turns it on |
| #2999 | `a3e8e99a5` | `play-nvidia.ps1` says, when DLSS is asked for and no card is named, that Windows' default card may not be the NVIDIA one (a note, not a query) | always: two lines printed at start | no switch |
| #3611 | `d3be81818` | the Vulkan runtime keeps the frame it composed readable when the present comes back out of date, instead of dropping the sample | yes (it is the fix) | no switch |
| #2985 | `eed587858` | a GPU test record: NVIDIA GeForce RTX 5050 on Windows 11 | record only | no switch |
| #3665 | `b04f7a3bf` | `findings.md`: group packing timed on the card (k=2 or 4, not 8), and what memory-heavy programs keep | not a behaviour | no switch |
| #3419 | `a464a9f74` | tools: the game gate retries a pre-world launch and requires driver control for the world; docs and tests with it | tools only, always (already in beta by its content) | no switch |
| #3429 | `f4b9b83b1` | d3d12-gpu: the module behind a missed heap view record is named, and copies carrying a tag off the slot grid are counted | diagnostics only (already in beta by its content) | no switch |
| #3539 | `fac6e85d7` | leonida-gpu: the ambient light's valid channels are kept when a readback returns them | yes (it is the fix; already in beta by its content) | no switch |
| #3399 | `4b9a9c1bd` | the title's graphics heap gets a write-only twin in the card's memory (needs resizable BAR) | **no** (turned off again on 2026-12-04: about 40 % fewer frames a second on an RTX 3090, the card reading the heap from upload memory) | it is off: `LEONIDA_HEAP_TWIN=1` turns it on to test it |
| #3400 | `404daa462` | keeps 512 MB under Windows' video memory budget on cards under 7.5 GB | yes, on those cards only | `LEONIDA_VRAM_MARGIN_MB=0` |
| #3415 | `6e80a61d1` | DLSS mip bias: the title's textures pick sharper mip levels to match the output size when DLSS upscales | yes (beta default), while DLSS upscales | `LEONIDA_MIP_BIAS=0` (`auto-soft` is milder); takes full effect from the next start |
| #3416 | `61f33457c` | diagnostics only, nothing drawn changes: a freeze report in the log after 15 s without a frame, the crash report shows the code around a fault without any of the game's bytes, repeated Streamline messages are logged once then every 1000th | the freeze report yes; the other two always | `LEONIDA_STALL_REPORT=0` turns the freeze report off; the other two have no switch |
| #3406 | `2f1ff310e` | hardware ray tracing: after the runtime answers a DXR postbuild query in the title's buffer, that buffer is set back to its common state, so a later copy from it in the same list is valid | yes (it is the fix; only with hardware ray tracing) | no switch |
| #3407 | `42668568f` | objects the card is done with are released even when one submission's number finishes out of order behind them (they waited for it before) | yes (it is the fix) | no switch |
| #3401 | `ca67a50c7` | hardware ray tracing: a page-mapping copy walks the ray tracing tables once for all the ranges it frees, not once per range | yes (runtime default); only with hardware ray tracing | `LEONIDA_HWRT_FREED_GATHERED=0` |
| #3408 | `41e56ebff` | a short notice on screen when Windows has less than 2 GB of commit memory left (the page file is nearly full) | yes (runtime default, 2048 MB) | `LEONIDA_LOW_COMMIT_MB=0` (another number moves the threshold) |
| #3412 | `402eefcca` | Series S profile with its picture output at 2560x1440 or 3840x2160 through DLSS, instead of 1920x1080 | no: a player's choice (below) | it is off unless asked for |
| #3565 | `f60fdd56` | documentation only: how agents pick and report the tests of a change | not a behaviour | no switch |
| #3574 | `93d99a0a` | tools: the frame's walls (`walls.csv`) in the gate's `summary.json` and numeric telemetry ZIPs | tools only, always | no switch |
| #3576 | `360763c8` | tools: verified A/B capture receipt ZIPs, checked against the other comparator | tools only | no switch |
| #3594 | `c9e26f5e` | a GPU test record: RX 7900 XTX on Windows with AMD LLPC 26.11.2 | record only | no switch |
| #3601 | `65b38e15` | test only: the offline xgameruntime test skips where the session's display power request is not supported | test only | no switch |
| #3604 | `2bf99ffa` | test only: `title_window` skips where the session's window station has no display | test only | no switch |
| #3605 | `72c2f16d` | tests: ask whether the session can show a window, not whether Tk starts | tests only | no switch |
| #3606 | `77edcd0e` | `spirv_opt`: recognise instructions before quoted comments | tool only, same output | no switch |
| #3607 | `b7c906c6` | `shader_meta`: reuse decoded SGPR writes in the dataflow | tool only, same answer | no switch |
| #3612 | `ac7c42e6` | descriptor: a per-thread cache of the placed views' shape numbers | yes (it is a cache; the same numbers, computed once) | `LEONIDA_SHAPE_CACHE=0` |
| #3618 | `1e26dee6` | `LEONIDA_SHADER_REPLACE=<dir>`: a program of the player's own (`<hash>.<stage>.dxil`) in place of the translation, checked before it is used | no: it needs a folder of the player's own programs | it is off unless a folder is given |
| #3623 | `283a09d5` | AMD Anti-Lag 2.0 where the title's frame begins, when the driver gives its interface | yes (beta default; only acts on an AMD card that has it) | `LEONIDA_ANTILAG2=0` |
| #3633 | `bf3ef8c9` | `LEONIDA_VRAM_BUDGET_MB=<MB>`: the card's budget as the texture pool's spare-block rule counts it | no: a number the player chooses (unset, the system's budget, as before) | it is unset by default; unset it again to return |
| #3644 | `5b34cd15` | a save returns when its version is visible, and the flush follows | yes (it is the fix) | no switch |
| #3657 | `cae39020` | tools: verify recorded replay capture archives before advancing a run series | tools only | no switch |
| #3649 | `333181d0` | leonida-formats: a reusable `Scratch` buffer for BCPack decodes, so the histories and lane records are resized instead of allocated again | yes (an allocation cut; `decode` keeps its exact answer) | no switch |
| #3655 | `e0881d3b` | the shadow snapshot pool drops a small return without taking its lock once the pool is full | yes (it is the fix) | no switch |
| #3630 | `0b840a99` | mods/autopilot: the benchmark follows a recorded line, with a full tank, no traffic and a smooth indicator | no: the mod ships disabled (`"enabled": false` in `mods/autopilot/mod.json`); turn it on in the launcher | turn it off again in the launcher, or `"enabled": false` |
| #3631 | `42dc1f05` | the loader gives a pinned render scale of 1.0 at 3840x2160 (DLAA) the budgets it needs, so the title no longer stops a few seconds after start | yes, when the start asks for that render scale (DLAA) | do not pin the render scale to 1 at 4K |
| #3404 | `aa858e69f` | AMD's FSR 4 upscaler (AMD's signed PC DLL, FidelityFX SDK v2.4.0) makes the picture on AMD cards instead of the stretch to the screen | yes, on supported AMD cards only (see below); unchanged on NVIDIA and Intel | `LEONIDA_UPSCALE=stretch` |
| #3403 | `a079dd5cf` | the relay is off on AMD cards when `LEONIDA_RELAY` is not set (Darner's players saw fewer device losses on AMD with it off) | yes on AMD cards (see below); unchanged on NVIDIA and Intel | `LEONIDA_RELAY=2` turns the relay back on |
| #3420 | `6b3ad1688` | shader translation: programs that share work memory (LDS) take the exact path first (about 10 of 2,734 programs change; the two costliest drop from 417/427 barriers to 14/24). The shader cache is rebuilt once on the first start | yes (on by default in the PR itself) | `LEONIDA_LDS_EXACT_FIRST=0` |
| #3461 | `f5cadd592` | AMD cards only: the breakable glass's alpha prepass (pixel shader `cad3ecfdcdcf2a7d`) is not compiled, since AMD's driver compiler crashes on it (Darner's finding) | yes, on AMD cards only; unchanged on NVIDIA and Intel | `LEONIDA_AMD_GLASS_PREPASS=1` compiles it again |
| #3462 | `785efadf7` | HDR10 output: with Windows HDR on for the screen, the picture is sent in HDR10 (PQ), the interface at a paper white of 150 nits; Windows HDR off = one warning line and SDR as before Tested in game by OreoFR (2026-12-05): OK. | yes (beta default), but it only acts when Windows HDR is on for that screen | `LEONIDA_HDR=0` (`LEONIDA_HDR_PAPER_WHITE`, `LEONIDA_HDR_MAX_NITS` tune it) |
| #3465 | `55009cb48` | FSR frame generation can use FSR 4's generator 4.0.2 where the card is offered it (RDNA 4), else FSR 3.1's; F3 shows which one answered. Builds on #3404 | yes on AMD cards (`auto`, see below; AMD's files fetched once); unchanged on NVIDIA and Intel | `LEONIDA_FSR_FRAMEGEN=0`; `=1` keeps FSR 3 |
| #3491 | `34b6c9109` | F3 and F1 in the launcher's look, translated, pad support; the F3 panel in every build (release too: without "Recording" and "Waits pipes", which only diagnostics measure); "compiling" counts real compiles only (20 ms or more), not pipelines loaded from a cache; no violet bar on top; FSR 4 and HDR10 labelled "not tested yet" in F1 | yes (F3 opens the new panel, F1 the new menu) | `LEONIDA_PANEL` (F3) as before |

Switches are set in the launcher's Advanced mode (Settings) or with `-More @{NAME='value'}` on the play scripts.

### Beta defaults

`beta-defaults.txt`, at the repository's root and on this branch only, lists the switches turned on here so that
the pull requests under test are tested: `LEONIDA_MIP_BIAS=1`, `LEONIDA_HDR=1` (the heap twin was taken off this list: see #3399's row). `d3d12\scripts\play-nvidia.ps1`,
which every start on Windows goes through (the launcher and `scripts\play-d3d12.ps1` included), sets each one only
when the start does not set it already, and says at the start which it set ("Beta defaults ..."). A value you set
yourself always wins: in the launcher's Advanced mode, with `-More`, or in the F1 menu's file; `NAME=0` turns one
off. A variable set in your own PowerShell window does not count: the script clears the `LEONIDA_*` variables it does
not set before the start. `scripts/play-linux.sh` does not read the file.

### Try it yourself

- **#3412, Series S at 1440p or 4K:** `-SeriesSOutput 1440` or `-SeriesSOutput 2160` with `-SeriesS` on
  `scripts\play-d3d12.ps1`, or `LEONIDA_SERIES_S_OUTPUT=1440` (or `2160`) in the launcher's Advanced mode. It needs DLSS
  (an NVIDIA RTX card and its files) and more video memory (the script warns under 10 GB for 2160); without DLSS the
  start is refused. It is not on for everyone for those reasons.

### AMD cards

- **#3403, the relay:** every start used to set `LEONIDA_RELAY=2` on every card, so #3403's AMD default could not act.
  On this branch only, `play-nvidia.ps1` leaves `LEONIDA_RELAY` unset when an AMD card is among the cards the game may
  run on (the `-Adapter` one, else all) and you did not choose the relay yourself (`-Quality`, `-More`, the launcher's
  Advanced mode, the F1 menu's file); it prints "Beta (#3403): AMD card ...". The runtime then decides by the card it
  really runs on: relay off on AMD, stage 2 on any other card (the same as before). Expect fewer frames a second on AMD
  with it off (Darner's players measured about half) in exchange for fewer device losses; `LEONIDA_RELAY=2` brings the
  relay back. On NVIDIA and Intel nothing changes.
- **#3465, FSR frame generation:** on this branch only, `play-nvidia.ps1` sets `LEONIDA_FSR_FRAMEGEN=auto` when the
  cards the game may run on hold an AMD card and no NVIDIA card and you did not choose a frame generation yourself
  (FSR's or DLSS's, in Advanced mode, with `-More`, in the F1 menu's file): FSR 4's generator on RDNA 4 (RX 9000), FSR
  3.1's on other Radeon cards. AMD's frame generation files are fetched once when missing. It prints "Beta (#3465): FSR
  frame generation (auto) on <card>". Not run in game yet; `LEONIDA_FSR_FRAMEGEN=0` turns it off.
- **#3404, FSR 4:** on this branch only, `play-nvidia.ps1` sets `LEONIDA_UPSCALE=fsr4` when the card the game runs on
  is AMD's (the `-Adapter` one, else all the cards, with no NVIDIA card among them), the picture would otherwise be
  stretched and you did not choose `LEONIDA_UPSCALE` yourself; it prints "Beta (#3404): FSR 4 on <card>". Supported
  cards, by name (#3404's list): Radeon RX 6000, RX 7000 and RX 9000, and the integrated Radeon 680M, 780M, 890M (any
  `6x0M`/`7x0M`/`8x0M`) and 8060S-style (`80x0S`). The first time, AMD's upscaler DLL (about 55 MB) is fetched once
  with `scripts\get-amd-fidelityfx.ps1 -Upscaler` (size, hash and AMD's signature checked); if that fails the start
  keeps the stretch and says why. On any other AMD card (RX 5000 and older, "AMD Radeon(TM) Graphics" iGPUs) nothing is
  fetched and the start prints "FSR 4: not available on this card, the picture is stretched". The runtime still checks
  the card's vendor and the DLL's signature, and stretches without them. **Untested on AMD so far:** if the picture is
  wrong (smeared, shaking, too dark or too bright), try `LEONIDA_FSR4_FLAGS=0x68` and report it; `LEONIDA_UPSCALE=stretch`
  turns FSR 4 off.
- **Reflex On + Boost (beta only, 2026-12-05, asked by a player):** `LEONIDA_FG_REFLEX=boost` (Launcher > Settings >
  Advanced) asks NVIDIA Reflex for On + Boost (`eLowLatencyWithBoost`: the card keeps its clocks up when the CPU holds
  the frame back) instead of On. Like Reflex itself here, it only acts with DLSS frame generation on; without it, the
  setting does nothing. Off by default (Reflex stays On); `LEONIDA_FG_REFLEX=0` still turns Reflex off. Not run in game yet.

### Heap twin (#3399): a caution

It has not run in game yet. If you see flickering, objects drawn a frame ahead, or stretched faces or bodies, turn it
off with `LEONIDA_HEAP_TWIN=0` and report it (say you are on beta, with the launcher's "Copy info").

## Now in main

- #3378 (DLSS and frame generation follow the title's "motion vectors jittered" flag: the whole-picture shake with DLSS is gone) was merged into `main` in `22182e2f6`; it is no longer a beta-only change.

## How it is made

`main`, then each pull request above merged in that order with `git merge --no-ff`. When two of them conflict on a
generated or documentation file, both sides are kept; a pull request that conflicts in code, fails to build or fails
its tests on top of the others is left out and named here.
