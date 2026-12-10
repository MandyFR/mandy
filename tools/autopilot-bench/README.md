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

## Two settings or two builds: ABBA

`Run-AutopilotAbba.ps1` runs the benchmark in the order A B B A, `-Pairs` times (after `-Warmup` runs of A
that are left out, the pipeline cache warming), then writes `abba.txt`: each arm's median per measure and the
paired difference B - A, with its 95 % interval and whether it is a real gap or not told from noise (two
pairs at least).

    powershell -File tools\autopilot-bench\Run-AutopilotAbba.ps1 -A "LEONIDA_X=0" -B "LEONIDA_X=1" -Pairs 3
    powershell -File tools\autopilot-bench\Run-AutopilotAbba.ps1 -LeonidaA <a\leonida.exe> -LeonidaB <b\leonida.exe>

`-A`/`-B` are `NAME=value;...` for that arm's runs only; bench.ini and the LEONIDA_* variables set before give
the rest. `-DryRun` prints the order, `-Reread <session folder>` writes the table again from runs already made.
