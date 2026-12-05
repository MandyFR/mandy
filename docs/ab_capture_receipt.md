# Producing A/B capture receipts

`tools/ab_capture_receipt.py` finalizes the files recorded by one capture supervisor as a
`mandy-ab-capture/1` ZIP. The supervisor supplies facts it observed for the child process it launched.
Invoke the producer after that capture has stopped and its staged inputs are stable.

```powershell
python -I tools/ab_capture_receipt.py --capture generated-a --evidence generated-a/observations.json --output generated-a.zip
```

The capture directory supplies `run.json`, `controller-input.tape`, and the setting files named by the
recorded settings. The supervisor assigns a unique capture name. Use it as the directory name
and ZIP basename. The producer checks that name and the exact recorded `run.json` bytes before
using the supervisor's observations. The recorded replay tape and setting filenames must identify
this capture if they include a directory.

## What the supervisor records

| Input | Fields |
| --- | --- |
| `run.json` | `BaseRevision` (full Git SHA), `BuildSHA256`, `ControllerTapeSHA256`, capture `Mode`, and `Settings`. Record `LEONIDA_INPUT_REPLAY` in `Settings` and the tape digest from capture preparation. |
| Capture identity | `Run` is the capture name. `RunSHA256` is the SHA-256 of the exact `run.json` bytes recorded by the supervisor. |
| Setting files | `SettingFileSHA256` maps each staged setting file basename to the SHA-256 of the bytes the supervisor prepared for that capture. Omit the `menu-settings.txt` entry when the optional file was absent. |
| Pair identity | `Arm` (`A` or `B`), `PlanSHA256`, and `RunnerSHA256`. Use the same prepared plan for both arms. |
| Prepared `Inputs` | `Checkpoint` and `CheckpointSettings`, plus `PsoCompanions`, `Dxil`, `Images`, `DecodedDiskCache`, and `PreparedTtpf` as `State` and `SHA256` records. A present input uses `Present` with its digest. Optional inputs can use `Empty` with its digest or `Absent` or `Disabled` with a null digest. |
| Additional `Inputs` | `PsoLibrary` with `SHA256` and optional `DeferredSHA256`, named `DriverCacheDirectories` with the same state and digest format, and explicit `ZstdDecoderSHA256` and `BcPackMemoryCacheMiB` values (null when unused). |
| Recorded input selection | `PsoLibrarySHA256` as confirmed by the observer, `GraphicsDriver`, `DriverCacheState`, and one selected adapter name in `Observations.AdapterNames`. |
| `Process` | `Id`, observed `StartUtc`, `StopRequestedUtc` and `ExitUtc`, the `ExitCode` read from the launched process handle, and Boolean `ForcedTermination`. Supply `ExitReadError` when the supervisor failed to read a trustworthy exit. |
| `Observations` | `TapeOpenMarkers`, `TapeEndMarkers`, `TitleSuspendedUtc`, Boolean `TargetWindowReached`, and Boolean `DeviceLostMarker`. |

Use UTC or offset-aware ISO 8601 timestamps. Supply null for an unavailable observation. The producer
can save an `Incomplete` receipt while retaining a verified nonzero exit code or termination evidence.
An exit without verified process evidence stays unverified. The producer compares the tape and
setting file digests with the same bytes it writes to the staged ZIP. A missing or mismatched
setting digest, an unexpected setting filename in the digest map, or a mismatched tape digest
causes the producer to return 2 before replacing the output.

The resulting archive contains the receipt, the recorded `run.json`, the replay tape, any referenced
setting files, and `.mandy-checksums.tsv` with each member's byte count and SHA-256. It verifies those
bytes from a staged ZIP before replacing the output. The CLI exit code is 0 for a written archive
regardless of receipt status, and 2 for invalid inputs or an archive error.

## Compare and test

The A/B checker in #3502 takes two archives. For example, declare a change to the prepared cache
with `--expect PreparedTtpf`. [Mandy #3502](https://clearfieldswimming.com/leonida/mandy/pulls/3502)

```powershell
python -I tools/ab_archive_compare.py generated-a.zip generated-b.zip --expect PreparedTtpf
python -I tests/test_ab_capture_receipt.py -v
```

The tests create the inputs, start ordinary synthetic child processes, record their exit through the
process handles, and exercise the producer CLI. With the checker present, they also pass the produced
ZIPs through the comparison CLI. On a producer-only checkout, set `MANDY_AB_TEST_CHECKER` to a
checkout's checker script to run those interoperability cases.

Capture ZIPs retain recorded settings, a replay tape, and process evidence. Use generated inputs for
public archives and reports.
