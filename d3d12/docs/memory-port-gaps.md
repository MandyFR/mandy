# What differs in the recording-threads port

`LEONIDA_SUBRENDER_WORKERS=6` to `8` gives the title more recording threads than its build has (5, which stays the
default and leaves the title as it is). The way it is done is in `apps/leonida/src/subrender.rs` (the order of the
steps), `leonida-game/src/subrender.rs` (the tables of the one build, `b99f876b...`) and `leonida-loader`
(`relocate`, `replay`, `after`). It was taken from another port of the same game that runs eight threads; this page
is every place where that port's premise does not hold here, or was not checked here yet. Not run in the game yet.

| # | The other port | Here | What a run has to look at |
|---|----------------|------|---------------------------|
| 1 | Reads each table entry when a draw is recorded (`table_lists`) and keeps a lock (`global_tables`) that nulls an entry for a frame. | Without `LEONIDA_EVENT_MEMORY`, the descriptor slots are mirrored when the title writes them (header of `descriptor/host.rs`) and nothing reads a table's entries at record time, so that lock is not taken. With it, the lists of staged views read them at record time (`table_lists`, `d3d12/docs/event-memory-gaps.md`) and the lock is taken (`apps/leonida/src/event_detours.rs` `global_tables`). | A recording thread past the fifth finds its descriptor tables in the mirror as the first five do: no draw with the wrong or an empty table, no `device lost`, over 300 s in the game. |
| 2 | Two host queues (`queues.rs`); the title's async compute is switched off to keep twelve track slots. | One host queue (`queue.rs`). The switch is written the same way, but only for 6 to 8: at 5 the title's async compute is as it was. | `LEONIDA_AB` with 5 and 6 (same save, same place): the frame time and the log's count of lost devices; the title's async compute is off from 6 on, which is a cost to measure, not to assume. |
| 3 | The title's count is 5 and the profile has eight recording threads. | `findings.md` (the profile by thread group) counts "the eight list-recording threads": that is the group the profile found, not the count constant the title is patched at (`count`, immediate 5). The two were not compared here; the patch compares the bytes at that place and the loader keeps 5 if they differ. | The log line `recording threads: N (index bytes ...)` and, in the thread profile, N recording threads that are busy, not the same 5 plus idle ones. |
| 4 | The hooks that follow are written for the unmoved code. | The arrays are moved first (`before_hooks`), which rewrites the operands that address them. A hook of ours whose compared bytes include such an operand would find different bytes and refuse (`not placed`, the log says which). | Any `hook: ... not placed` line that is new with the switch on and absent with 5. |
| 5 | A draw whose pipeline is not ready is dropped inside a time budget (`dropped_once`). | There is no budget; a draw waits (`compute_waits`, 3 s per frame at most). Nothing of the budget was taken. | Frames over 200 ms with the switch on and not off. |
| 6 | The tables carry the title's function names and disassembly in comments. | Only offsets, element sizes, reference counts and the short bytes each place is compared with (the asset policy). The roles are named in words. | None. |
| 7 | Counts of instructions per table come from a scan of the other port's build. | The same offsets are used (the build is the same file, by its hash); `move_data` refuses a table whose count of references differs, and the title then keeps 5. | `recording threads: the title's arrays not moved: ...` in the log means a count differed; send the line. |

If a step fails the title keeps 5 and the log says which step (`recording threads: ...; the title keeps its 5`).
Setters that change every thread's state (`replay`) are run again for the added threads only from the first start of
the recording threads on; `replayed()` counts them.
