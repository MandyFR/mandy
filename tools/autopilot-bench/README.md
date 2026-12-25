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

The renderer lines in `report.txt` use invariant numbers (dot decimal, comma thousands) whatever the machine's
culture. `Run-AutopilotAbba.ps1` reads those, and legacy comma-decimal reports, without deleting separators blindly.

Compare runs on the same save, settings and laps. Keep the first run after a build or a cache wipe apart: it
creates the pipelines.

## Two settings or two builds: ABBA

`Run-AutopilotAbba.ps1` runs the benchmark in the order A B B A, `-Pairs` times (3 by default; after
`-Warmup` runs of each arm, A then B, that are left out: each arm's pipeline cache warms), then writes
`abba.txt`: each arm's median per measure and the paired difference B - A, with its 95 % interval and whether
it is a real gap or not told from noise (two pairs at least). Each measured run is checked from its report
(all of its fps, preparing, present and errors measures, its arm's settings in the settings line, the build most
of its arm's runs had); a run whose report is missing a measure, or fails another check, is left out with its
pair, and `abba.txt` names the file, metric and reason. Exit code 0 with a comparison, 1 without a whole pair.
Mandy's `scripts/game-abba.ps1` (tag `avant-fork-0912`) on this bench: her gate runs and
`d3d12_ab_compare.py` are not on this base, and a failed run's slot is not run again.

    powershell -File tools\autopilot-bench\Run-AutopilotAbba.ps1 -A "LEONIDA_X=0" -B "LEONIDA_X=1" -Pairs 3
    powershell -File tools\autopilot-bench\Run-AutopilotAbba.ps1 -LeonidaA <a\leonida.exe> -LeonidaB <b\leonida.exe>

`-A`/`-B` are `LEONIDA_NAME=value;...` (LEONIDA_* names only) for that arm's runs only; a name the other arm
sets takes back the value it had before the session. bench.ini and the LEONIDA_* variables set before give
the rest. `-DryRun` prints the order, `-Reread <session folder>` writes the table again from runs already made.

## Tests

`Test-AutopilotBench.ps1` runs synthetic checks under `fr-FR` (without changing the machine's culture): invariant
report emission, round-trip parsing of invariant and legacy comma-decimal reports, malformed numbers, truncated
reports, and `-Reread` excluding an incomplete later pair. It writes only to a temporary directory.

    powershell -NoProfile -ExecutionPolicy Bypass -File tools\autopilot-bench\Test-AutopilotBench.ps1
