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
