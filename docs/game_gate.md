# The in-game gate

One command runs the D3D12 runtime (`leonida.exe`) in the game for a set time in the world and says PASS, FAIL or ERROR. The same way on every machine. It is what a change to the render path needs before merge ("300 s in the world, no device loss"). It also gives the numbers an A/B compares: one `summary.json` per run, in one format.

The script is `scripts/game-gate.ps1` (Windows, PowerShell 7). The parser is `tools/game_gate.py` (standard library only). The tests are in `tests/test_game_gate.py`.

## Running it

It needs PowerShell 7 (`pwsh`). Windows PowerShell 5.1 (`powershell.exe`) refuses the script with a message before anything runs, from its `#Requires -Version 7.0` line.

Build the runtime first (`d3d12\scripts\build-nvidia.ps1`). The gate refuses to start without `d3d12\target\diag\leonida.exe`, because the play script would build it inside the timed run. For the same reason it refuses a build noted as made without DLSS (`built-with.txt`) once NVIDIA's SDK is in `d3d12\nvidia-sdk`: the play script makes that build again with DLSS at its next start (not with `-NoDlss` in `-PlayArgs`, and not without cargo).

Make a data template once:
1. Play to the place the runs should start from.
2. Let the title save, and close the game cleanly.
3. Copy `<Data>\data\<title id>` (its `saves` and `storage`) into a folder outside the checkout.

Each run gets a copy of it, so your own saves are never touched. A save is game data: never share or commit it.

```powershell
pwsh -NoProfile -File scripts\game-gate.ps1 run -Game <game folder> -Data <data folder> -DataTemplate <template> `
    -Name base [-PlayArgs '<play-d3d12.ps1 switches>'] [-More 'LEONIDA_X=1;LEONIDA_KEYS=40:Enter,60:Enter'] [-WorldSeconds 300]
pwsh -NoProfile -File scripts\game-gate.ps1 start <same options>   # detached: returns at once, prints the run folder
pwsh -NoProfile -File scripts\game-gate.ps1 stop -RunDir <run folder>
```

- **The play script's switches.** `-PlayArgs` passes them on as they are, for example `-SeriesS -NoFrameGen`.
- **Reaching the world.** The gate does not drive the menus. Pass key presses with `LEONIDA_KEYS`; they are timed from the start of the process, so allow for the precompile.
- **The caches.** `-Data` keeps its caches (`cache-2`); only the saves are copied. The first start after a translator change translates every shader again: run once before measuring.
- **Ending the run.** It stops when the time in the world reaches `-WorldSeconds`, when a `STOP` file appears in the run folder (`stop`), or after `-MaxMinutes` (45). It checks every 5 s. When two reasons come at the same check, the first of these wins: the title relaunched, the world time (`target`), the memory stop (below), the `STOP` file, the time limit. So a `STOP` file and the world time at the same check give `target`.
- **Memory stop.** It also stops the run, the same clean way and with the reason `memory`, before memory runs out. A memory pile-up has taken a PC's whole Windows down, not only the device. It reads the runtime's memory lines (every 5 s, builds with diagnostics) and stops when:
  - the game's private bytes pass `-StopPrivateMB` (default: the lower of 90 % of this PC's commit limit and 1.25 times its physical memory; with a large page file the limit is far above what a PC survives, and two Windows crashes came at about 100 GB private on a PC with 64 GB);
  - the PC has less than `-StopCommitLeftMB` left to commit for 20 s (default: the larger of 128 MB and 0.25 % of the limit; on a PC with no page file a normal run can leave a few hundred MB);
  - video memory stays over the system's budget for `-StopOverBudgetSeconds` (60).

  0 turns a limit off. The limits go into `run.json` (`memory_stop`) and the summary (`memory.stop_limits`). A run that reaches `-WorldSeconds` at the same check as a limit stops with `target`: it is a measurement, and its memory peaks are in the summary all the same.
- **How it stops.** With `WM_SYSCOMMAND`/`SC_CLOSE`, the runtime's own end: the title is suspended and the pipeline cache saved. It kills the game only if it has not ended 60 s later.
- **Exit code.** 0 PASS, 1 FAIL, 2 ERROR. `start` exits when the detached run is created.

The run folder (under `-RunRoot`, by default `<Data>\gate-runs`, refused inside a checkout) holds:

| File | What |
| --- | --- |
| `run.json` | Name, start time, commit, exe hash, build features, card, driver, options |
| `launch.ps1` | How the game was started |
| `settings.txt` | The play script's `-DryRun` |
| `leonida-settings.txt` | The F1 menu file, when there was one (it changes every run, so the summary warns) |
| `launcher.txt` | The play script's output, with the precompile lines |
| `leonida.log` | The runtime's log, with `LEONIDA_LOG=info,leonida_gpu::frame=debug` (one line per present) |
| `events.jsonl` | What the gate did and saw: the game found, the stop asked for and why, a kill, the exit code |
| `data\` | The run's copy of the template, and the runtime's `crashes.log` |
| `summary.json` | The result, below |
| `memory.csv` | One row per runtime memory line (every 5 s, builds with diagnostics): time, private bytes, of them in physical memory, the PC's memory free and left to commit, the card's video memory budget and in use, the shared memory in use, the objects let go that wait for their submissions, and the reaper thread's queue. Its header is `t_s,private_mb,in_memory_mb,pc_free_mb,pc_commit_left_mb,vram_budget_mb,vram_in_use_mb,shared_in_use_mb,waiting_objects,reaper_queue`. The video memory columns come from the video memory line nearest the memory line, and the last two from the census line nearest it, each within 2 s; a cell is empty when there is none. Only when the run has memory lines: a summary made again from a log without them removes an older `memory.csv` |

## Exporting numeric telemetry

Run `python -I tools/game_gate.py summary <run dir> --archive` to write a verified `run.zip` beside the local
`summary.json`. The archive contains `frame-samples.csv` (time, FPS, draws, drops and pipelines being made),
`presents.csv` (one time per present), `memory.csv` (the sidecar's columns, with a header even when empty) and
`SHA256SUMS`. CSV times are relative to the run start. The ZIP entries are built from parsed numbers and fixed
column names.

The tool stages the ZIP in the run folder, reads the entries back to verify their SHA-256 checksums, and replaces
`run.zip` only after successful verification. An archive error returns code 2 and keeps the written summary and
any previous archive.

## summary.json (`leonida-gate-summary/1`)

Times are seconds since the run started. The summary is a local report and can include caller-supplied run labels
and play arguments. Fault records identify the kind of module involved.

| Field | Meaning |
| --- | --- |
| `run` | Name, start time, commit, `dirty` (a tracked file changed), `untracked` (how many files git does not track), exe hash (16 hex), build features, card, driver, play arguments, `world_seconds` |
| `settings` | The `LEONIDA_*` settings from the runtime's `settings` line, as it shows them (folders hidden). Empty, with a warning, from a runtime without that line |
| `precompile` | From the launcher: shaders in the cache and the seconds that took, pipelines known, made before, to make, made, their seconds and median ms |
| `times.world_at_s` | The world: the first of two frame lines in a row with 500 draws a frame or more. Cutscenes count: a save that opens on one is in the world. Like every time here, it counts from the gate's start, so the precompile is in it (its seconds are `precompile.shaders_s` and `precompile.made_s`) |
| `times.warm_at_s` | From then on, 60 s in the world with no pipeline being made and no wait for one that ran out. Draws dropped for a pipeline the host never has go on all run long and do not count |
| `times.world_s` | Seconds from `world_at_s` to the stop request |
| `times.exit_at_s` | When the game exited. If the gate never saw a game process exit, the time and exit code come from the recorded launcher exit when available |
| `fps` | From the presents, after the first 60 s in the world: frames, median, p5, frame p95 (ms), median of the last 60 s (`end_median`), the first second with fewer than 2 frames, from 60 s in the world on too (`under_2_at_s`), the longest gap with no frame presented from the world on (`longest_present_gap_s`, `longest_gap_at_s`; on purpose from the world on: a freeze on pipeline compiles comes right after arrival, and 10 s with no frame is what a player sees), draws a frame. Without the present lines (a build without diagnostics), the median and p5 come from the frame lines, with a warning |
| `pipelines` | Waits that ran out (`missed_waits`), the most pipelines being made at once |
| `memory` | Peaks over the whole run, from the runtime's memory line and video memory line (every 5 s; builds with diagnostics only, otherwise `source` is null): the process's private bytes and when (`private_max_mb`, `private_max_at_s`), the most of them in physical memory, the least the PC had left to commit and when, the card's video memory in use at its most and when, with the budget the system gave then (`vram_in_use_max_mb`, `vram_max_at_s`, `vram_budget_at_max_mb`), the seconds spent over that budget, and the most of the PC's memory shared with the card in use. The video memory is what the system counts for this process, less than a tool like `nvidia-smi` shows for the whole card. `stop_limits` holds the memory stop's limits from `run.json` (null from a gate without the memory stop). Also, from the runtime's census line, the reaper thread's queue at its longest and when (`reaper_queue_max`, `reaper_queue_max_at_s`) and the most objects let go that wait for their submissions (`waiting_objects_max`); how fast the private bytes grew in the world in MB a minute (`private_mb_per_min_in_world`, a least-squares slope over the memory lines from `world_at_s` to the stop request: on a short run it is the loading's climb, on a long one a pile-up's slope; null with fewer than 3 lines there); and `series`, the name of `memory.csv` (null without memory lines, or when the file could not be written, for example open in another program: `game_gate.py` says so on stderr and writes `summary.json` all the same). The video memory peak and the time over the budget count every video memory line: the one written with each memory line, and the ones the runtime writes right before and after it makes the swap chain, right after the swap chain's buffers are made again for another size or format, and right after the system changes the card's budget by 256 MB or more. `memory.csv` has only the one nearest each memory line, so the summary's peak can come from a line with no row there |
| `crash` | `kind` is `none`, `device_lost`, `panic` or `fault`. It also gives the time, the code, the module kind (`runtime`, `title`, `driver`, `system`, `unknown`) and the access (read/write). `title_watchdog` marks a write at address 0 in the title more than 25 s after the last frame line. `count` is the number of crashes |
| `exit` | The game's exit code, and its kind: `clean`, `device_lost` (0x887A0005), `killed` or `other` |
| `stop` | Why it was stopped (`target`, `stop_file`, `timeout`, `relaunched` or `memory`), whether it was killed, whether the cache was saved, whether the suspend was in time. After a memory stop, `memory_why` is the gate's whole sentence for it, with its numbers: `private bytes 31000 MB, over 30000 MB`, `the PC had under 200 MB left to commit for 25 s` or `video memory over its budget for 60 s`, for example. It is null for the other reasons |
| `verdict` | `result`, `reasons`, `warnings`, `min_world_s` |

## The verdict

**PASS** needs all of these:
- at least `-WorldSeconds` (300) in the world;
- no device loss and no panic;
- no fault before the stop request;
- no gap over 10 s with no frame presented once in the world, so a run frozen on a pipeline compile does not pass;
- the game alive at the stop request: a frame line less than 30 s old.

**FAIL** comes with one or more reasons:
- `device_lost`: a host GPU failure, an out-of-memory command list that did not close, or exit 0x887A0005;
- `panic`;
- `fault_before_stop`;
- `exited_before_stop`;
- `present_gap`;
- `world_time_short`: the time limit came first;
- `memory_stop`: the memory stop ended the run, which was on its way to running out. `world_time_short` and `world_not_reached` are not added to it: the stop is why the run was short;
- `not_alive_at_stop`;
- `world_not_reached`, when the game ended before reaching the world.

**ERROR** means the gate could not judge the build:
- `not_started`;
- `relaunched`: the title restarted itself;
- `stopped_early`: a STOP file before the time;
- `world_not_reached`, when the game was still in the menus at the time limit.

A crash after the stop request is a warning, except a device loss or a panic, which stay FAIL. A kill, a cache not saved and a late suspend are warnings too.

## Comparing two builds: `scripts/bench_compare.py`

`python -I scripts/bench_compare.py --a <checkout or exe A> --b <checkout or exe B> --runs 4 --world-seconds 420
--run-root <folder> --game <dir> --data-template <dir> --data-a <dir> --data-b <dir> [--more "NAME=val;..."]
[--more-a ...] [--more-b ...] [--switch LEONIDA_X] [--play-args=-NoFrameGen] [--dry-run]` runs this gate for each arm from
the arm's own checkout (an exe given must be `<checkout>\d3d12\target\diag\leonida.exe`, the only one the gate
starts): one warm-up per arm (`--warmup-seconds`, 120, not measured), then `--runs` runs per arm in ABBA order, all
with the same `-PlayArgs`, `-More` and `-WorldSeconds`, and each with its own `LEONIDA_FRAME_TIMES` file
(`frame-times.txt` in the run folder). For the driver mod, give `LEONIDA_MODS` (a folder with an enabled copy and its
`gate.txt`: `mode = roam`, a `start`) and `LEONIDA_GAME_ACTIONS=1` in `--more`; its `GATE FAIL` and a failed start
teleport come out as warnings. `scripts/game-abba.ps1` does a similar order over `tools/d3d12_ab_compare.py`; this
one adds the guards, the long frames and a bootstrap per metric.

- **Refused before any run:** `leonida.exe`, `leonida_sm.exe`, `darner.exe` or `cargo.exe` running (`tasklist`), less
  than 5 GB free on the run root's disk, an exe or a checkout's `scripts\game-gate.ps1` missing, no `pwsh`, a run root
  inside a checkout, two checkouts sharing one data folder, both arms the same exe with the same settings, a
  `--switch` name already in the shell's environment (the gate passes it on to both arms). The running programs and
  the free space are checked again before each run. A warm-up that does not PASS, or that misses a `--switch`,
  stops it before the measured runs.
- **`--switch NAME`:** checked in the runs of the arms that set it (else arm B's). When the runtime's settings line
  in `leonida.log` names NAME, it decides alone: the arm's value (hidden or cut values count) passes, another value
  makes the run `INVALID: setting not seen` whatever other lines say. When it does not name it, a run passes if any
  other line names NAME as a whole name (an `A/B phase ... on [NAME]` line, a counter line, the runtime's own words;
  their number is reported). The settings line proves the process got the setting, not that the code reads it. A run
  of the other arm whose settings line names NAME is invalid too (the setting leaked into it). Invalid runs are left
  out. Log lines are never printed.
- **The table** (`<run root>\bench-<time>\bench.md` and `bench.json`, written after each run): per arm, median and mean
  over the counted runs (PASS, summary read, exe unchanged, switch seen) of the fps median, p5, frame p95, frames over
  100 ms and freezes over 1 s (from the frame-times file, from 60 s in the world to the stop request, like `fps`), the
  most video memory and private bytes, PASS/FAIL/ERROR; then B - A over the pairs (1, 2), (3, 4), ... with a 95 %
  percentile bootstrap interval over the pairs (seed 20261205, 10 000 resamples): "out of the noise" when it leaves 0
  out, "in the noise" otherwise, "too few pairs" (no verdict) under 4 pairs. Warnings: a gap over 2 s with no
  frame from the world on, a FAIL or ERROR, an invalid run, unbalanced pairs, fewer than 4 pairs.
- `--play-args` is pasted into the gate's `launch.ps1` and runs as PowerShell code: give only switches you typed.
- `--dry-run` prints the order and every gate command, and the guards' state, without starting anything;
  `--reread <session>` makes the table again from the runs already there. Tests: `python -I tests/test_bench_compare.py`.

## Comparing two A/B capture archives

Use the offline checker on two ZIPs from an A/B capture producer that supplies
`mandy-ab-capture/1` receipts. The A/B producer uses `.mandy-checksums.tsv` to bind
the receipt and its evidence to the ZIP. The [numeric gate export](#exporting-numeric-telemetry)
uses `SHA256SUMS` for its CSV files and writes `summary.json` beside the ZIP.
The repository test fixture shows a complete example archive writer and receipt in
[test_ab_archive_compare.py](../tests/test_ab_archive_compare.py).
Keep the original ZIP names so that the checker can tie each receipt to its run.

| Root member | Required evidence |
| --- | --- |
| `comparison-evidence.json` | `Schema`, the `A` or `B` arm, the `Run` name matching the ZIP basename, the plan, runner, build and tape hashes, the base revision, input identities, and process and shutdown observations. |
| `run.json` | The matching full `BaseRevision`, `BuildSHA256` and `ControllerTapeSHA256`, the `Mode`, and the recorded `Settings`. Set `LEONIDA_INPUT_REPLAY` to the archived tape name or that name under the same run's directory. |
| `controller-input.tape` | The nonempty replay tape matched by both recorded hashes. |
| `.mandy-checksums.tsv` | A tab-separated name, byte count and SHA-256 for each evidence member and each archived settings file. |

~~~powershell
python -I tools/ab_archive_compare.py capture-a.zip capture-b.zip --expect PreparedTtpf
~~~

Repeat `--expect` for every recorded input that should differ. With no
declaration, all recorded inputs must match. The checker verifies the size and
SHA-256 of the evidence members and captured setting files. It binds the receipt to the
archived build, revision, tape, and arm. It compares plan and runner identity,
checkpoint and settings, PSO and DXIL inputs, decoded and prepared caches
separately, recorded runtime settings, and driver and cache evidence.
The checker compares archived setting files by content and trace destinations
by enablement. It also compares the start times and frame count of inline timed
trace schedules. Unverified input files make the comparison incomplete. The
launcher's default menu settings slot inside a fresh run is optional. When
there is an archived menu file, the digest describes the captured contents.
The output contains field names, status flags, and observed exit codes.

| Result | Exit | Meaning |
| --- | ---: | --- |
| `Match` | 0 | Both arms reached the target window and shut down cleanly. The plan matches and the differences are exactly the declared ones. |
| `Different` | 1 | Both arms are complete, with a plan mismatch, an undeclared difference, or a declared change that did not occur. |
| `Incomplete` | 2 | Evidence for one or both arms is missing, invalid, or shows an early exit, forced stop, device loss, or unconfirmed shutdown. |

The checker works on the recorded evidence. Use the resulting JSON for sharing.

## Not in this version

- A fixed route from a saved place. The driver mod (`mods/gate_driver`, docs/lua-modding.md) gets through the menus
  and walks a loop from wherever control comes. The ABBA runner over gate runs is `scripts/game-abba.ps1`
  (docs/measuring_fps.md, section 3).
- A "memory rising" warning.
- The distance walked.
- The Vulkan runtime (`gta6rt`).
