# The autopilot benchmark

Laps of `mods/autopilot/circuit.txt`, driven by the title's own driving AI, the same run each time: a way to
measure what a change does in a real drive, with no one at the keys.

1. Build leonida (`cargo build --release`), or set `leonida =` in `bench.ini`.
2. Set `game =` in `bench.ini` (or answer the question at the start), and the laps, vehicle and options.
3. Set the LEONIDA_* variables the run should have (`LEONIDA_UPSCALER=dlss`, `LEONIDA_RESOLUTION=3840x2160`...),
   then start `Run-AutopilotBench.bat`. `LEONIDA_BENCH_<NAME>` overrides a line of `bench.ini`
   (`LEONIDA_BENCH_LAPS=3`).

The run copies the mod to `bench-out\<date>\mods`, enabled there with the benchmark asked of it. The repository's
copy stays disabled. The run turns on the game actions (`LEONIDA_GAME_ACTIONS=1`), presses through the menus, drives
the laps and ends the title. `bench-out\<date>\report.txt` then has:
- each lap's time, frames, average fps, 1% low and worst frame, from the mod;
- the renderer's 5-second windows over the same laps: average fps, the 10th percentile of the windows, the median
  preparation time, the presents' 95th and 99th percentiles and the longest present;
- the errors and device losses in the log, and the LEONIDA_* variables of the run (no paths).

The bench does not start if it sees a `leonida.exe` of the same path running, and after `max_minutes` it stops only what
began with the run. Do not start that same leonida.exe yourself meanwhile: it would be taken for the run's.

It does not see every one: not one whose path Windows keeps from it (started as administrator), nor one started through a
link, whose path is another. Such a one would be measured beside: end it yourself first. The program must be named
`leonida.exe`, or the bench refuses it: two builds are two folders, not two names. (`leonida.cmd` passes too: it is what
stands in for it in the bench's tests, not for a measurement.) The same `leonida.exe`, opened by the player during a
measurement, may be stopped at the maximum delay.

Compare runs on the same save, settings and laps. Keep the first run after a build or a cache wipe apart: it
creates the pipelines.

Each report gives the lap window's lighting: `night seen` when the native log reports distant lamp counts during
the laps, `probably day` when there is a native lap window without that report, or `unknown` for the usual
engine or without a usable native window. A night can go unreported because the count only logs new highs.

To ask for noon and `am_sunny` on either engine, set `fixed_day = true` in bench.ini or
`LEONIDA_BENCH_FIXED_DAY=1`. The mod queues the commands at the wheel before the first lap and releases the hold
when the benchmark stops. Use the bench's own save folder (below). The report records that the hold was requested.

## The saves

The title saves while it is driven. Without `LEONIDA_DATA_DIR` it plays in the player's own folder, on the player's own
saves. Give the bench a folder of its own, with a copy of them (here from where the launcher keeps them unless told
otherwise; `paths.dataDir` in its `launcher-config.json` says where that is):

    New-Item -ItemType Directory -Force E:\bench\data | Out-Null
    Copy-Item "$env:APPDATA\app.mandy.launcher\data\7952987A" E:\bench\data -Recurse
    New-Item -ItemType File E:\bench\data\bench-folder.txt | Out-Null
    $env:LEONIDA_DATA_DIR = 'E:\bench\data'

`bench-folder.txt`, an empty file beside `7952987A`, says that the folder is the bench's to play in: put it in a copy
only, never in a folder you play from. The native engine is not started in a folder without it, nor without
`LEONIDA_DATA_DIR`, nor, file or not, with a folder known to be the player's own under any name (a junction, a relative
part): the bench stops and says why. The usual engine starts all the same, with a warning.

The variables the bench sets for the title are the title's alone: the shell has its own back, whatever becomes of the run.

## The native engine

With `LEONIDA_NATIVE=1` set before the start, the same bench measures the native engine. That engine writes its own
log, `native.log` beside `report.txt` (one for each run), and the report's figures come from it: the frames per second,
the milliseconds a frame, the presents' percentiles, and the card's memory in use (median and most), its budget and
what the PC shares with the card. It has no preparation time.

- `LEONIDA_DATA_DIR` must be a folder of the bench's own (above).
- Its figures come from the windows that lie wholly inside the laps: one that began before the first lap, in the loading,
  or ended after the last is left out, and the report says how many were (`dropped 2`). One that the rounding of its
  figures could have begun too early is out too; a log without fractions of a second has a second left at either end. The average is all their frames
  over all their seconds. A load in the middle of a lap is counted, in both arms of a comparison.
- A drive that was begun anew counts from its last start: the laps before that are not of it. The classic mode counts
  from the first start.
- A game that begins anew goes on in `native-again2.log` and so on, beside `native.log`. The figures come from one of
  them, which can be a `native-againN.log`: one with the benchmark's start, and `native.log` if it has one too.
- `out` must be outside the repository: the native engine writes no log inside it.
- Its first start of a build prepares its programs and pipelines, which can take longer than `max_minutes`: start it
  once before, or set `LEONIDA_BENCH_MAX_MINUTES` higher.
- `-Proof <pattern>` (a regular expression) is the log line that says the measured setting is active. The report has
  that line behind `# proof:`. `-Without <pattern>` is one that must not be there. Take the words the engine says when
  it uses the setting, not the variable's name alone. Both work for the usual engine too.
- A run without its figures has none in its report, but `# no measurement:` and why (the laps not driven to the end, no
  frame times, no line for the setting, or the usual engine played as the native one could not), and exit code 1.

## Two settings or two builds: ABBA

`Run-AutopilotAbba.ps1` runs the benchmark in the order A B B A, `-Pairs` times (3 by default; after
`-Warmup` runs of each arm, A then B, that are left out: each arm's pipeline cache warms), then writes
`abba.txt`: each arm's median per measure and the paired difference B - A, with its 95 % interval and whether
it is a real gap or not told from noise (two pairs at least). Each measured run is checked from its report
(every line of its figures read, each measure that another run has, its arm's settings in the settings line, the build
most of its arm's runs had); a run that fails
is left out with its pair, and `abba.txt` says why. It also warns if the compared runs have different lighting
labels. Exit code 0 with a comparison, 1 without a whole pair.
Mandy's `scripts/game-abba.ps1` (tag `avant-fork-0912`) on this bench: her gate runs and
`d3d12_ab_compare.py` are not on this base, and a failed run's slot is not run again.

Before each run the comparison looks for a `leonida.exe` of either arm. If it sees one it ends there and says which; one
that the bench cannot see (above) is not seen here either, and no promise is made about it.

    powershell -File tools\autopilot-bench\Run-AutopilotAbba.ps1 -A "LEONIDA_X=0" -B "LEONIDA_X=1" -Pairs 3
    powershell -File tools\autopilot-bench\Run-AutopilotAbba.ps1 -LeonidaA <a\leonida.exe> -LeonidaB <b\leonida.exe>

`-A`/`-B` are `LEONIDA_NAME=value;...` (LEONIDA_* names only) for that arm's runs only; a name the other arm
sets takes back the value it had before the session. bench.ini and the LEONIDA_* variables set before give
the rest. The figures of reports and tables are written with a point on every Windows; `-Reread` also reads the
usual engine's reports of before that say `42,5` or `1 234,5`. `-DryRun` prints the order, `-Reread <session folder>` writes the table again from runs already made.

Two settings of the native engine need `-ProofB` (or `-ProofA`), the pattern of the log line that says that arm's
setting is active. With one of them alone, the other arm is only known by that line not being there: that tells on from
off, and its setting is written out (`LEONIDA_NATIVE_X=0`), not left to the default. Two modes that are both active (DLSS
against FSR) need both, `-ProofA` and `-ProofB`, each the line of its own mode. Each run must have its own arm's line and not the other's: a warm-up run that fails this stops the
session, a measured one is left out with its pair. `abba.txt` has the line. The native engine is not compared with the
usual one here.

The whole of it, from the repository's root, with the copy of the saves made as above:

    $env:LEONIDA_DATA_DIR = 'E:\bench\data'
    $env:LEONIDA_NATIVE = '1'
    $env:LEONIDA_BENCH_GAME = 'E:\game\game_scarlett_master.exe'
    $env:LEONIDA_BENCH_MAX_MINUTES = '90'
    powershell -NoProfile -ExecutionPolicy Bypass -File tools\autopilot-bench\Run-AutopilotAbba.ps1 -LeonidaA E:\build\leonida.exe -LeonidaB E:\build\leonida.exe -A 'LEONIDA_NATIVE_X=0' -B 'LEONIDA_NATIVE_X=1' -ProofB 'what the log says with it' -Pairs 3 -Out E:\bench\x

`python -I tools/autopilot-bench/test_autopilot_bench.py` tests both scripts without the game, on invented logs.
