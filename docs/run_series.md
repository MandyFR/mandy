# Sequential capture acceptance

`scripts/run-series.ps1` runs a sequence of recorded capture plans. For each step it verifies the capture ZIP, creates or checks `observed.json` and `summary.json`, and records their SHA-256 digests. A series reaches `Complete` only after all of its proofs still match and the supervisor has released the slot. The next series goes through `Ready` before `Started` in the same JSONL journal.

The queue requires PowerShell 7.2 or newer, Python 3.10 or newer, and an explicitly supplied, trusted PowerShell capture supervisor. The test suite includes a synthetic supervisor and generated archives.

## Preparing a queue

Use a PowerShell data file with one row per series. Paths in the rows are relative to the manifest. Each ID must match its P5 plan, and `Order` must match its ordered `CaptureArm` fields.

```powershell
@{
    Series = @(
        @{ Id='camera-check'; Owner='operator'; Status='Ready'; Order='A'
           Plan='camera.capture.psd1'; P5Plan='camera.series.json' }
        @{ Id='replay-check'; Owner='operator'; Status='Ready'; Order='A'
           Plan='replay.capture.psd1'; P5Plan='replay.series.json' }
    )
}
```

The P5 plan is UTF-8 JSON with `Schema = "mandy-run-plan/1"`, `Series`, and an ordered `Runs` array. Each step has a unique `Id`, `CaptureArm`, a full `Revision` and `BuildSHA256`, `Mode = "PsoTrial"`, `Window = "DLAA"`, a positive integer `Seconds`, `Input = "Replay"`, `AutoAcceptance`, `Settings`, and `Files`. Use `Settings.Output` for the fixed DLAA target dimensions and `Settings.Upscale = "dlss"`. Optional profile settings are checked against the supervisor and the archived run. The file list records `Role`, `Path`, and `SHA256` for the runtime, replay tape, and other required inputs. Relative paths start at the P5 plan. A prepared save, seeded cache, or replacement shader setting requires the corresponding input role. The default input modes are `Save = "Fresh"`, `Cache = "Cold"`, and `Shaders = "Stock"`. Keep local plans with your run data.

`ReplayWindow` requires a verified exit, the planned DLAA window, a nonempty archived replay tape matching its planned digest, replay start and end markers inside the window, and ordered Present samples on both sides. If an explicit DLSS quality is needed, use `Settings.Quality = "5"` for DLAA. Explicit `FsrFrameGen` values `"off"` and `"0"` both mean disabled. The observer reads DLAA feature and size probes in the window, checks RT and frame-generation evidence, and rejects a reported fallback. For the current RT check, the diagnostic reason must actually appear in the runtime log; the absence of hardware RT settings is not a substitute for that witness. `ReplayWindowWithCamera` also requires camera records linked to Present samples before and after the replay. Choose automatic acceptance when these checks cover the capture criterion. Use the paired evidence workflow for comparisons between arms.

## Capture supervisor interface

The queue checks that the specified supervisor script file still matches the one selected at queue startup. This check is separate from matching the runner fingerprint returned by the trusted supervisor. The supervisor is invoked with these argument sets.

- `-ProjectRoot <folder> -Plan <capture plan> -Arm <A or B> -CaptureP5Probe -CheckRuntime` validates inputs without starting a capture. Return a PowerShell object with `Status = 'Validated'`, `Arm`, `PlanSHA256`, `RunnerSHA256`, and a `Runtime` object containing `Revision`, `SHA256`, and the settings named in the P5 plan.
- `-ProjectRoot <folder> -Plan <capture plan> -Arm <A or B> -CaptureP5Probe -Start -EmitReceipt` runs the capture synchronously. Return one `mandy-series-arm/1` object containing `Arm`, the ZIP path in `Archive`, and the exact ZIP `SHA256`. Publish each ZIP directly in the archive root under a basename absent before dispatch. The supervisor must hold the same shared slot lock throughout capture and release it before returning.

A capture archive includes a `.mandy-checksums.tsv` manifest. Each row has an entry name, byte count and SHA-256 separated by tabs. The verifier checks the complete member inventory and hashes the decompressed bytes without extracting files. The ZIP supplies `run.json`, `comparison-evidence.json` (`mandy-ab-capture/1`), `short-stop.json`, `controller-input.tape`, `stderr.log`, and `frames.txt`. `ReplayWindowWithCamera` also reads `camera.bin` (`cam1` followed by sample dimensions and frame-numbered RGB records). The supervisor enables `LEONIDA_UPSCALE_PROBE` and records the effective RT and frame-generation switches. `frames.txt` must provide strictly increasing positive Present IDs and UTC microseconds.

The A/B receipt ZIP from PR #3576 contains a `mandy-ab-capture/1` record for archive comparison. Queue acceptance also requires the window, runtime log and Present trace, plus camera samples for `ReplayWindowWithCamera`. A compatible supervisor supplies those entries in the same manifest-verified archive. The verifier returns `MissingCaptureEvidence` when a required entry is absent. [Earlier format finding](https://clearfieldswimming.com/leonida/mandy/issues/3312#issuecomment-28704)

Keep the archive, raw logs, proof files and journal local. Use generated inputs and labels for shared examples. The queue accepts an existing proof only when both of its files match the recomputed bytes.

## Checking and starting

A preflight needs the existing shared slot file and archive directory. These example arguments refer to local paths supplied by the operator.

```powershell
$queue = @{
    Manifest = 'queue.psd1'
    CaptureRunner = 'capture-supervisor.ps1'
    ProjectRoot = '.'
    ArchiveRoot = 'private-captures'
    SlotLock = 'capture.lock'
}
& ./scripts/run-series.ps1 @queue
& ./scripts/run-series.ps1 @queue -Start -Ledger 'queue.jsonl'
```

A failed preflight records `Waiting`. A running queue stops with exit code 2 and leaves that series and later series unstarted. An inspection without `-Start` can report all preflights. The queue rechecks both plans and every declared input before each launch. Changed inputs or invalid capture evidence record `Failed` and stop a running queue with exit code 1. The journal is created exclusively, with UTF-8 and LF line endings. Each proof is a directory named `proof-<archive stem>` alongside the completed ZIP.

To recheck a stored proof, run `python -I tools/run_series.py accept` with the plan, archive, proof directory, the pinned digests, and `--verify-only`. Run `python -I -B tests/test_run_series.py -v` for generated fixtures and a PowerShell queue test.
