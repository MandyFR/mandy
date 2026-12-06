# Title memory kept by the title's own announcements: what differs from the model it follows

`LEONIDA_EVENT_MEMORY=1` (or `check`, see `event_memory.rs`) keeps a class of title memory from the moments the
title states a range of it written, instead of watching its pages. Off by default, and exclusive with
`LEONIDA_VIEW_FINISH_GUARD` (the guard is not placed when this switch is on) and with `LEONIDA_HEAP_TWIN` (the
heap is not fed when the twin keeps it). The code of each module was ported from another PC port of the same
title (GPL-3.0-or-later, credited in the README); this page lists where ours differs.

## Graphics heap (`leonida-gpu` `heapfeed`, `staging`; `leonida-loader` `heap_events`, `heap_layout`, `heap_sink`)

- The shadow copy of the heap that port keeps is replaced by our own default-heap card buffer (made at the first
  placement from the reservation `event_heap_reserved` notes).
- The copy queue is the port's: the fed heap's copies go to a copy-type queue of their own (`copy_queue`, made at
  the first send), beside the host's queue that runs the lists, and the lists' queue goes behind them by a fence
  wait at a value already signalled, put once before the lists of the submission that follows the copies
  (`dispatch_late_lists`, the synchronous send; the value is signalled under the submission lock, `Handoff` carries
  it to the sender thread). Copies the later ones cover are left out, those that touch in the card buffer and in
  their upload buffer are joined, and a copy that writes a byte an earlier one of the run writes begins the next run
  (a barrier between runs in one list). Where ours differs: only the heap's copies go there (the buffer objects'
  copies, `objfeed`, are still one list at the head of the submission); the aliasing barrier the lists' queue took
  after the copies (the title's buffers placed over the heap are used where the copies went in through the heap's
  one buffer) is one list made once, sent first among a submission's lists when copies went; our runs take a quick
  path when no two copies touch and the plain rule otherwise (same runs as the port's clustering); the copies' wait
  is not put before the card's own sends ahead of a submission, which do not read the heap. Nothing on the CPU waits
  for the copy queue: an upload arena or a recorded list is used again once the submission behind the copies has
  finished, as in the port. `LEONIDA_EVENT_COPY_QUEUE=0` sends the copies as before, in a list at the head. The
  frame line `the fed graphics heap's copy queue per frame` (info, once a second at most) counts copies queued and
  sent, megabytes, lists, sends, fence signals, the submissions put behind it and those it had not reached, and the
  time from a fence signal to its being seen reached; the render queue's own wait is not told apart on the PC.
- `check` mode (diagnostics builds) counts the title's reads of the heap at each list's submission (`heapfeed::Reads`:
  the ranges of the heap a list's binds ask of a host copy, `HostList::defer_refresh`, compared with the model before
  the copies queued are sent), by part of the heap, with the differing ranges followed to the announcements that cover
  them (`Follow`, settled counts) and the bytes that differ at a flip crossed with the ranges lists read since the flip
  before. The lines are at info, one a second at most, counters and names of parts only. Left out against the model
  followed: the asker's kind and program of each range (our binds do not tell them), the host queue and released parts,
  and the lines that said a differing range in full with its addresses; asks of more than 1 MiB are counted, not
  compared, and unordered views and copy destinations are not told apart from reads (both ask for a refresh). The views
  the source keeps on the heap's buffer are not made.
- Our page watching is not set on the fed part of the heap: `watch::writes` answers "nothing written" for it.
- The loader's side takes the build's hook table (RVAs and entry bytes of build 1.0.2.1) as it is, in our hook
  format (`heap_layout::HEAP_EVENTS`); a missing entry byte leaves the heap unfed (`heapfeed::hooked` is not
  called).
- The diagnostics hook on the ray-tracing hit record is not ported.

---

<!-- From perf/event-memory-faithful (its memory-port-gaps.md, renamed here: beta2 keeps its own memory-port-gaps.md). -->

## Title memory kept by the title's own announcements: what differs from the model it follows

`LEONIDA_EVENT_MEMORY=1` (or `check`, see `event_memory.rs`) keeps a class of title memory from the moments the
title states a range of it written, instead of watching its pages. Off by default, and exclusive with
`LEONIDA_VIEW_FINISH_GUARD` (the guard is not placed when this switch is on) and with `LEONIDA_HEAP_TWIN` (the
heap is not fed when the twin keeps it). The code of each module was ported from another PC port of the same
title (GPL-3.0-or-later, credited in the README); this page lists where ours differs.

## Graphics heap (`leonida-gpu` `heapfeed`, `staging`; `leonida-loader` `heap_events`, `heap_layout`, `heap_sink`)

- The shadow copy of the heap that port keeps is replaced by our own default-heap card buffer (made at the first
  placement from the reservation `title_heap_reserved` notes).
- The copy queue is the port's: the fed heap's copies go to a copy-type queue of their own (`copy_queue`, made at
  the first send), beside the host's queue that runs the lists, and the lists' queue goes behind them by a fence
  wait at a value already signalled, put once before the lists of the submission that follows the copies
  (`dispatch_late_lists`, the synchronous send; the value is signalled under the submission lock, `Handoff` carries
  it to the sender thread). Copies the later ones cover are left out, those that touch in the card buffer and in
  their upload buffer are joined, and a copy that writes a byte an earlier one of the run writes begins the next run
  (a barrier between runs in one list). Where ours differs: only the heap's copies go there (the buffer objects'
  copies, `objfeed`, are still one list at the head of the submission); the aliasing barrier the lists' queue took
  after the copies (the title's buffers placed over the heap are used where the copies went in through the heap's
  one buffer) is one list made once, sent first among a submission's lists when copies went; our runs take a quick
  path when no two copies touch and the plain rule otherwise (same runs as the port's clustering); the copies' wait
  is not put before the card's own sends ahead of a submission, which do not read the heap. Nothing on the CPU waits
  for the copy queue: an upload arena or a recorded list is used again once the submission behind the copies has
  finished, as in the port. `LEONIDA_EVENT_COPY_QUEUE=0` sends the copies as before, in a list at the head. The
  frame line `the fed graphics heap's copy queue per frame` (info, once a second at most) counts copies queued and
  sent, megabytes, lists, sends, fence signals, the submissions put behind it and those it had not reached, and the
  time from a fence signal to its being seen reached; the render queue's own wait is not told apart on the PC.
- `check` mode (diagnostics builds) counts the title's reads of the heap at each list's submission (`heapfeed::Reads`:
  the ranges of the heap a list's binds ask of a host copy, `HostList::defer_refresh`, compared with the model before
  the copies queued are sent), by part of the heap, with the differing ranges followed to the announcements that cover
  them (`Follow`, settled counts) and the bytes that differ at a flip crossed with the ranges lists read since the flip
  before. The lines are at info, one a second at most, counters and names of parts only. Left out against the model
  followed: the asker's kind and program of each range (our binds do not tell them), the host queue and released parts,
  and the lines that said a differing range in full with its addresses; asks of more than 1 MiB are counted, not
  compared, and unordered views and copy destinations are not told apart from reads (both ask for a refresh). The views
  the source keeps on the heap's buffer are not made.
- Our page watching is not set on the fed part of the heap: `watch::writes` answers "nothing written" for it.
- The loader's side takes the build's hook table (RVAs and entry bytes of build 1.0.2.1) as it is, in our hook
  format (`heap_layout::HEAP_EVENTS`); a missing entry byte leaves the heap unfed (`heapfeed::hooked` is not
  called).
- The diagnostics hook on the ray-tracing hit record is not ported.

## Buffer objects (`leonida-gpu` `regions`, `event_bufobj`, `wcheap`, `objfeed`)

Buffers of the write-combined and coherent heaps that the CPU writes and the GPU only reads are objects of a class
kept from the title's creations, locks and releases. The entries `wcheap::{creating, created, create_ended,
created_borrowed, locked, unlocking, released, buffer_releasing, ring_filling, object_rings_making,
borrowed_releases_seen}` are the ones the loader's detours of those functions call (not placed yet: until they are,
the class stays empty with the switch on and nothing changes). Where ours differs from the model followed:

- The model's copy for an object is a host copy made inside its `shadow`, whose upload memory and per-object lookup
  go through that module. Ours is `objfeed`: a card buffer of the object's own over a default heap, made at the
  first placement (`port::place_for`), whole bytes queued at the first use and at each close of a write lock, and
  recorded in one list that goes first among a submission's lists, ahead of the fed heap's list. `shadow` got three
  small calls only: `meets_registered`, the class's leave at `gpu_writes`, and the copies' destination in
  `list::buffer_copy`.
- The object is made at the return of the title's creation only. The model also registers it inside the creation
  when the API makes a resource for it; ours does not, so an object is not known to the layer before the creation
  returns (a buffer used inside its own creation is not placed).
- No note of lists that use an object while a write lock on it is open, and no upload of its bytes at that list's
  submission. A list recorded inside an open lock reads the bytes of the last close.
- Buffers the GPU owns (a GPU-write bind), the readback objects, the final ranges of the heap (`finals` class), the
  alias pool's ownership and the committed-heap table are not ported: such buffers stay mirrored as before and keep
  their page watching. `regions` keeps only the two classes the objects lie in.
- No writers diagnostics, no per-creation table, no ring watch, no check hashes; the frame line (`event_bufobj::line`)
  counts creations, uploads and leaves.
- The per-thread state is plain `Cell`s (no destructor), which is why the creation's object is not kept in a
  `RefCell<Option<Arc>>`; it is not needed without the registration inside the creation.
- A class leave lets the copies placed over the object go (`shadow::in_place_let_go`); what shaders of a list that
  declared writes then write stays in the card side that list holds, and does not come back (the class's rule says
  none does).

### The detours of the buffer objects' events (`leonida-loader` `wcheap_events`)

- Placed from the same table of the 1.0.2.1 image (RVAs and first bytes as they are), with `LEONIDA_EVENT_MEMORY`.
  The creation and the lock are wrapped (the function runs, and its result is told), not replaced whole as the model
  replaces them with its own lines inside; the unlock, the two releases, the ring fill and the creation of the object
  rings are wrapped the same way. The creation of the rings whose members the GPU owns and the lock of the ring
  watched by the diagnostics are not detoured (not ported).
- Told only when the first five (release, unlock, ring fill, lock, creation) are all in; a failure there leaves the
  placed ones calling their functions and telling nothing. The release of a buffer on borrowed memory is optional.
- The sink is given when the runtime's modules are made, after the image is loaded, so both the heap events' "all
  hooks in" and the borrowed release are told to the layer when the second of hook and sink is there.

## Root view sizes (`leonida-gpu` `event_rootsize`, `draw`, `list`; `leonida-loader` `rootsize_events`)

The engine's setters of root shader resource views store a size beside the address; with `LEONIDA_EVENT_MEMORY` the
loader hears them, the next bind of that kind on that thread at that address takes the size (`Root::View(address,
size)`), and the copy is brought up to date for that many bytes instead of all that is left of its buffer. Where ours
differs from the model followed:

- Not the same as `LEONIDA_ROOT_SIZES` (`rootsize`, hooked by `leonida-loader` `rootsize`): both feed `Root::View`'s
  size. A root shader resource view takes the size of the engine's setter heard by `event_rootsize` first, else the
  one `rootsize` heard (`list::state::srv_size`, also in the thin recording); other root views take only the latter.
- The two setters are wrapped (the title's function runs, then the address and size it stored in its recording
  context are read back and told), not replaced whole. The address told is what the title's own function stored,
  so the window moves it makes are kept.
- The model brings a view of known size up to date by `Step::Exact`: the range is copied whole from title memory
  with nothing asked of the guards or the write watch (`Shadow::take_exact`). Ours does not have that step: the
  ordinary refresh of the smaller range runs (`Shadow::refresh`), which asks the write watch for it. The saving is
  the bytes beyond the size; the cost of asking stays.
- The sizes are used for shader resource views only, in both bind forms of ours (`root_view`, `root_srv_table`);
  the memory directory of a draw (`crate::memory::ready`) still takes every copy it names whole.
- No tallies of binds, uses and fallbacks (the model's diagnostics report); `bound` keeps no address-to-size map.
- The ray-tracing structure builder's binds in the model are not detoured here either (nothing of ours reads
  them).
