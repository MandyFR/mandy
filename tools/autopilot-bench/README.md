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

Compare runs on the same save, settings and laps. Keep the first run after a build or a cache wipe apart: it
creates the pipelines.

## The native engine

With `LEONIDA_NATIVE=1` set before the start, the same bench measures the native engine. That engine writes its own
log, `native.log` beside `report.txt` (one for each run), and the report's figures come from it: the frames per second,
the milliseconds a frame, the presents' percentiles, and the card's memory in use (median and most), its budget and
what the PC shares with the card. It has no preparation time.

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
(measures, its arm's settings in the settings line, the build most of its arm's runs had); a run that fails
is left out with its pair, and `abba.txt` says why. Exit code 0 with a comparison, 1 without a whole pair.
Mandy's `scripts/game-abba.ps1` (tag `avant-fork-0912`) on this bench: her gate runs and
`d3d12_ab_compare.py` are not on this base, and a failed run's slot is not run again.

    powershell -File tools\autopilot-bench\Run-AutopilotAbba.ps1 -A "LEONIDA_X=0" -B "LEONIDA_X=1" -Pairs 3
    powershell -File tools\autopilot-bench\Run-AutopilotAbba.ps1 -LeonidaA <a\leonida.exe> -LeonidaB <b\leonida.exe>

`-A`/`-B` are `LEONIDA_NAME=value;...` (LEONIDA_* names only) for that arm's runs only; a name the other arm
sets takes back the value it had before the session. bench.ini and the LEONIDA_* variables set before give
the rest. `-DryRun` prints the order, `-Reread <session folder>` writes the table again from runs already made.

Two settings of the native engine need `-ProofB` (or `-ProofA`), the pattern of the log line that says that arm's
setting is active. Each run must have its own arm's line and not the other's: a warm-up run that fails this stops the
session, a measured one is left out with its pair. `abba.txt` has the line. The native engine is not compared with the
usual one here.

    $env:LEONIDA_NATIVE = '1'
    powershell -File tools\autopilot-bench\Run-AutopilotAbba.ps1 -A "LEONIDA_NATIVE_X=0" -B "LEONIDA_NATIVE_X=1" -ProofB "what the log says with it" -Out E:\bench\x

`python -I tools/autopilot-bench/test_autopilot_bench.py` tests both scripts without the game, on invented logs.
