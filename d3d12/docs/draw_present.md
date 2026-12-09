# Offline draw-to-Present analysis

`scripts/analyze_draw_present.py` associates final descriptor-table draw omissions with recorded Present
operations. Ordered mode on Mandy `main` requires a separate compatible producer of
`mandy-draw-present/1` records. Supply a trace and `frames.txt` from the same capture of one output.
The tool reads the inputs offline and writes JSON to stdout.

```powershell
python -I scripts/analyze_draw_present.py --trace tests/fixtures/draw_present/draw-present.jsonl --frames tests/fixtures/draw_present/frames.txt
```

This generated example has two recorded drops. It associates `synthetic-early` with host frame 101.
`synthetic-late` was submitted after the matched signal and remains unresolved.

By default the trace must end at an `end` marker or a verified `checkpoint`. Use `--allow-unsealed-tail`
to analyze the prefix through the last valid checkpoint when a capture has an open tail. The report
includes the boundary sequence and row count, plus `UnsealedTailDiscarded` when it discards extra records
or an incomplete final line. An `end` marker can extend the verified scope through the entire capture.

Every checkpoint asserts that the producer has emitted all final `drop` and per-preparation
`slots-recovered` records for preparations submitted through that boundary. These outcome records have
preparation identities even though they lack a dispatch sequence. A later outcome with a covered
identity invalidates the trace, including when a subsequent checkpoint or end marker is present.

## Capture records

The trace uses UTF-8 JSON Lines. Queue IDs, list IDs, and fence generations belong to one capture.

| Record | Required fields and meaning |
| --- | --- |
| `capture` | `schema: "mandy-draw-present/1"` and positive `first_seq`. Place it first. |
| `drop` | `list`, `generation`, `preparation`, positive `ordinal`, `kind`, and `reason`. Record the final outcome for a prepared operation. |
| `submit` | `seq`, `queue`, and a nonempty `lists` array of objects with `list`, `generation`, and `preparation`. Include logical submits whose omitted draws leave zero host commands. |
| `signal` | `seq`, `queue`, a `fence` generation ID, and the signaled `value`. |
| `wait-resolved` | `seq`, `queue`, `fence`, waited `value`, and `signal_seq` identifying the observed earlier signal that satisfies the wait. |
| `wait-forced`, `wait-unmatched` | `seq` and `queue`. These count separately and provide no cross-queue ordering evidence. |
| `present` | `seq`, `queue`, the title `token` (zero if unavailable), host `frame`, and Boolean `accepted` for the final DXGI result. |
| `slots-recovered` | `method` of `reaped` or `waited`. Give per-preparation recoveries a `list`, `generation`, and `preparation`. Untagged rows count as global events in the analyzed capture prefix. |
| `checkpoint` | `last_seq`, cumulative event `rows`, `lost: 0`, and `frame`. Place after the Present row with that sequence and frame, once all covered preparation outcomes have been emitted. |
| `end` | `last_seq`, total event `rows`, and `lost: 0`. Place last for a sealed trace. |

`seq` is the order in which the recorded queue operations take effect in the scheduler. Ordered records
must cover every sequence number through the boundary. Event row counts exclude the capture header,
checkpoints, and end marker. `frames.txt` has one `<host-frame> <UTC-microseconds>` row per frame, in
increasing order. The capture supplies the frame-log timestamp and the accepted DXGI result separately.
[DXGI Present](https://learn.microsoft.com/en-us/windows/win32/api/dxgi/nf-dxgi-idxgiswapchain-present)

## Attribution

The report counts final `Draw` omissions with `TableFull`, `TableApart`, `TableShortcut`, or `TableOther`.
It matches each prepared operation to its logical submit. Submitting the same preparation twice counts
two possible omissions and one recorded drop. Give a new preparation its own identity when the list
is prepared again. On the same queue, submission order establishes the association. Across queues,
a resolved wait imports the producing queue's ordering as of the matched
signal, including dependencies it had acquired earlier.
[D3D12 Signal](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12commandqueue-signal) ·
[D3D12 Wait](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12commandqueue-wait)

The first Present ordered after each submission must be accepted, have a nonzero token, and have a
matching frame timestamp to receive the attribution. If that first Present lacks evidence, the report
keeps the omission unresolved. The report also accounts for dropped operations without a submit and
submitted omissions without an ordered Present.

Legacy ZIP audits count `DROPPED` marker rows under the recorded filename's frame and aggregate
descriptor log phrases. `AttributedDrawOmissions` is `null` in this mode.

Ordered reports retain capture IDs and UTC frame timestamps. ZIP audits retain the input archive's
SHA-256. Use generated inputs for public examples.

```powershell
python -I scripts/analyze_draw_present.py --audit-archive capture.zip
python -I tests/test_analyze_draw_present.py -v
```
