# Title memory kept by the title's own announcements: what differs from the model it follows

`LEONIDA_EVENT_MEMORY=1` (or `check`, see `event_memory.rs`) keeps a class of title memory from the moments the
title states a range of it written, instead of watching its pages. Off by default, and exclusive with
`LEONIDA_VIEW_FINISH_GUARD` (the guard is not placed when this switch is on) and with `LEONIDA_HEAP_TWIN` (the
heap is not fed when the twin keeps it). The code of each module was ported from another PC port of the same
title (GPL-3.0-or-later, credited in the README); this page lists where ours differs.

## Graphics heap (`leonida-gpu` `heapfeed`, `staging`; `leonida-loader` `heap_events`, `heap_layout`, `heap_sink`)

- The shadow copy of the heap that port keeps (the heap's one copy in its `shadow`, found by title address for every
  title buffer in the heap) is replaced by our own default-heap card buffer, made at the first placement from the
  reservation `event_heap_reserved` notes: by `Host::uav_buffer_in_heap` in the account's `FedHeap` pool, as the
  model makes its copy's buffer. Every title buffer or window in the heap is that one buffer (`heapfeed::place_for`,
  as the buffer objects' are, `objfeed::place_for`): a `Placed` over it at the buffer's offset, so all binds of the
  heap's buffers resolve to the same resource, as in the model, and no buffer is placed over the same memory (before,
  `Host::uav_buffer_from` made one per title buffer, which needed an aliasing barrier of the lists' queue after every
  copy: that list, the model's none, is gone). The copy is now the model's one `Shadow` for the fed heap (`heapfeed::fed_for`, as the model's, made once under a lock of its own
  and answered to every title buffer of the fed part by `shadow::lookup`, after the owned-memory case and before any other
  placement; `holding` finds the buffer that holds an ask, as theirs). Where ours differs: the one `Shadow` is the
  placed shape (`Shadow::fed_copy`, see "The copy queue's sends as the model's" below: `in_place()` true, nothing copied
  either way), with the model's `fed` flag and element-grid buffers (`Lines`, `on_element`) but not its `owned` shape.
  Ported since ("The one Shadow, step 2" below): `holding_span`, `Kept` and the thread's
  kept answers (the model keeps them in a `thread_local` with a destructor, which this tree does not allow: a `thread_local` with a destructor is a
  measured runtime trap (the loader's thread-exit callback takes the shared CRT's only slot, the title then aborts with
  0xC0000409 before its first frame); AGENTS.md forbids it in the runtime; ours keeps `FOUND`, weak answers by
  hash, as before, in tables under a lock with the switch on, see "The copy queue's sends as the model's"),
  `Plan` and `Seen` (ours makes the other copies of `lookup` with the table's write lock held, where the model decides
  under the read lock, makes with none and stores under the write lock), and `copy_holding`. A raw view with no length
  now reaches to the end of the heap (`Shadow::left`, as in the model), not to the end of its buffer. The typed-view grid
  (`on_element`, `Lines`) is there but nothing asks it yet: the descriptors here read a typed view off its element through
  the raw view (`byteviews`, `listed_raw`; a reading not measured in game). The buffer objects' copy queue sends lost
  their aliasing barrier for the same reason (each object's card side is one buffer in a heap of its own).
- The copy queue is the port's: the fed heap's copies go to a copy-type queue of their own (`copy_queue`, made at
  the first send), beside the host's queue that runs the lists, and the lists' queue goes behind them by a fence
  wait at a value already signalled, put once before the lists of the submission that follows the copies
  (`dispatch_late_lists`, the synchronous send; the value is signalled under the submission lock, `Handoff` carries
  it to the sender thread). Copies the later ones cover are left out, those that touch in the card buffer and in
  their upload buffer are joined, and a copy that writes a byte an earlier one of the run writes begins the next run
  (a barrier between runs in one list). The buffer objects', taken buffers' and pieces' copies go there too, in the
  same one send a submission (see "The copy queue's sends as the model's" below). Our runs are the port's clustering
  (its `copy_runs_core` as `copy_queue::grouped_runs`: a copy that overlaps no other goes through no span map); with
  `LEONIDA_COPY_RUNS_GROUPED=0`, the old path, a quick path when no two copies touch and the plain rule otherwise (the
  same runs). Where ours differs: a copy of no length is left out before the clustering, as our plain rule leaves it
  out, where the port clusters it with the others (it can join two groups that touch, and it stays in a run unless a
  later copy reaches its place), so that both sides of the switch give the same runs and no copy of no length is
  recorded; the port's cases for such copies (`any_zero`) are not ported. Its second pass saturates a copy's end as its
  clustering does (the port adds), and debug builds refuse a copy whose end is past 2^64 (no buffer copy is). The copies' wait
  is not put before the card's own sends ahead of a submission, which do not read the heap. Nothing on the CPU waits
  for the copy queue: an upload arena or a recorded list is used again once the submission behind the copies has
  finished, as in the port. The
  frame line `the fed graphics heap's copy queue per frame` (info, once a second at most) counts copies queued (in
  diagnostics builds, of the fed heap's, "N pieces queued, H copies once adjacent ones were joined, X recorded": the
  pieces its feed queued, one a range of an announcement cut around the card's own ranges or the first fill, the
  copies they made once the feed joined adjacent ones, and those recorded once the copy queue joined them too; ours,
  not the model's, `heapfeed::taken_since` and `copy_queue::heap_words`, so that a run shows how many could be
  joined and were) and
  sent, megabytes, the copies and megabytes sent of each class (heap, objects, taken, pieces, the model's
  `COPY_COUNTS`), lists, sends, fence signals, the submissions put behind it and those it had not reached, and the
  time from a fence signal to its being seen reached; the render queue's own wait is not told apart on the PC.
- The fed heap's upload pieces are cut exactly (`staging::Staging::exact`, the feed's staging in `heapfeed::Feed::new`):
  a piece of `len` bytes takes `len` bytes of its arena (one byte for none, where the rounding gave 16); the model
  rounds every piece up to 16 bytes. Ours still rounds for the buffer objects' staging (`objfeed`), as the model. Why: two
  announcements of adjacent heap ranges, cut one after the other from one arena, then touch in their upload buffer as
  they do in the card buffer, and the copy queue's join (above) makes them one copy; with the rounding they touched
  only where the first length was a multiple of 16, so each was a copy of its own, and the copy queue pays a fixed
  cost per copy (about 8,000 copies a frame on one measured run). Nothing relied on the rounding: the pieces are read
  only by `CopyBufferRegion` between two buffers (`copy_queue::send`), which has no alignment rule (D3D12's alignment
  rules are for texture copies, constant, index and indirect-argument reads), and whose destination offsets and
  lengths were already any byte; the CPU writes them through `host::read_into` (`safecopy::copy`, one `rep movsb`, or
  the kernel's read) or, with the check, a plain copy from the model buffer, at any alignment; an arena's room and
  `used` count bytes, `Staging::taken` counts pieces, and `lie` (the check's line of where copies lie) compares
  offsets, not alignment. A test on the software adapter (`host::texsend`) sends two adjacent pieces of the feed as
  one copy from an upload offset not on 16 and reads the card buffer back; the copy engine of a card is not tested.
- The feed joins such copies where they are queued, as the model's (`Feed::push_queued`, `can_coalesce_span`): a copy
  cut from the same arena right after the copy queued last, whose piece begins where that one's ends in the upload
  buffer and whose place begins where that one's ends in the card buffer, makes that copy longer, and `Queued::pieces`
  counts the pieces it holds, so that the submission that takes it takes each of them from its arena
  (`take_queued_pieces`, `Staging::taken` once a piece). A piece of a buffer of its own is never joined, nor two
  copies with a gap between them in either buffer. Where ours differs: `pieces` is `pub(crate)`, the model's is private,
  because a test of the send (`host::texsend`) makes a `Queued` itself; `can_coalesce_span` lets clippy's
  `too_many_arguments` through (its nine arguments are the model's; our clippy denies warnings). In effect, with the
  exact pieces above, every two adjacent announcements cut one after the other join, where the model's join only
  where the first piece's length is a multiple of 16. The copy queue's own join (above) stays. For a plain run of
  adjacent announcements it sent one copy already: the feed's join sends the same copy and bytes, and hands the copy
  queue one copy instead of one an announcement, so its runs, sorts and joins go over fewer copies. It is not the
  same in every case: the feed joins before the copy queue leaves out the copies later ones cover. Where a later
  announcement covers part of a joined copy (a range announced again before the submission), the whole joined copy is
  sent, and the later copy, which meets it, begins a run of its own: A and B adjacent, then A again, are 2 copies of
  30 bytes in 2 runs (a barrier between them in one list, or a second list where the list takes no barrier), where
  they were 2 copies of 20 bytes in 1 run (`host::texsend`,
  `a_joined_copy_that_a_later_announcement_covers_in_part_is_sent_whole_in_a_run_before_it`); A, B, C, then B again
  are 2 copies of 40 bytes in 2 runs, where they were 3 copies of 30 bytes in 1. Where an earlier copy overlapping
  the second of two adjacent pieces made the copy queue split them into two runs, the join makes one copy fewer. The
  card holds the same bytes in every case. The model's feed and copy queue do the same (its `push_queued` joins onto
  the copy queued last whatever is announced after it, and its `copy_send_refs` leaves out covered copies after
  that), only less often, its pieces touching only after a length that is a multiple of 16; ours follows it (no way
  of not joining a copy that a later announcement will cover is known when it is joined). So an A/B of the join reads
  the copy queue line's megabytes sent, copies left out, lists and sends, not only its copies. The check's line of
  where copies lie (`lie`, `LEONIDA_EVENT_MEMORY=check`) counts the copies after the feed's join: its "at it, with
  their upload pieces touching too" now counts only the pairs the feed could not join (another copy queued between
  them), so it drops against a run before the join for the same title. Ours, not the model's: `push_queued` asks
  `can_coalesce_span` before it compares the buffers, where the model compares them first; equal arenas mean one
  buffer, whose interfaces compare by pointer, where two different buffers compare through `QueryInterface` on both
  (the answer is the same). The model's tests are
  ported as they are
  (`heapfeed::queue_tests`, their simulated cuts rounded to 16 as the model's staging rounds; one comment line added
  where a test names the model's `send`, which ours has not), with tests of ours on
  the feed itself (`staging_tests`: adjacent ranges as one copy, a range apart or before as its own; each piece of a
  joined copy taken by a submission's `take_for_send`, so that its arena is cut from again; those that use the
  process's feed or flag empty both before and after, `TestFeed`) and on the send (`host::texsend`: eight adjacent
  announcements are one copy handed to the copy queue and one sent).
- The flag a submission asks first (`heapfeed::queued`) is stored only when the feed's queue turns non-empty, not at
  every copy queued, and `take_for_send` returns at once when the queue is empty, before it takes pieces or clones the
  card buffer (the model's). Both happen under the feed's lock, which also clears the flag with the queue emptied, so
  the flag is never false with copies queued. The model's test with threads
  (`queued_mirror_concurrent_append_and_drain_never_hides_nonempty_queue`) is a mirror of that protocol, not the feed
  itself; ours are on the feed: `the_queued_flag_is_stored_only_when_the_queue_turns_non_empty`, and
  `under_threads_every_piece_queued_is_taken_and_the_flag_is_down_only_with_the_queue_empty` (four threads queue
  16,000 pieces in the process's feed while a fifth takes them when the flag is up). Since the flag is raised only by
  an empty queue's first copy, a take that lowered it after letting the feed's lock go would hide the copies queued
  meanwhile for good, where before the next copy queued raised it again; that test fails on such a take.
- An announcement's range is cut around the card's own ranges (`outside`) into the model's stack-first list
  (`OutsidePieces`: four pieces in place, more in a `Vec`), not a `Vec` an announcement, with an answer at once for a
  range that ends before the first of the card's ranges or begins after the last; the reads' check (`compare`,
  diagnostics) and the flip's (`check`) take the same list. The model's comment that announcements then never
  allocate is corrected in ours: one cut into more than four pieces (across four or more of the card's ranges) still
  does. Its test is the model's
  (`outside_stack_first_matches_reference_and_avoids_heap_alloc`, against the former `outside` over 500 random cases),
  as is the benchmark beside it (ignored, a release run by hand; not run here).
- The model's `holding` and `card_buffer` read `FED` and `RANGE` with no lock now, not the feed's lock: nothing to port
  here. Our counterpart of `holding` is `fed_for`, which answers `FED` without the feed's lock already (`MAKING` is
  taken only while the copy is made, once); `holds`, `made` and `copy_holding` take no lock either; and `card_buffer`'s
  one caller in the model is the heap view, not ported (below). Where ours differs (before this too): `FED` is set by
  `fed_for` once the fill has published `RANGE`, where the model's `fill` sets it first, so `copy_holding` (no caller
  here yet) answers none for a range the heap holds until the first `fed_for` has returned.
- `check` mode (diagnostics builds) counts the title's reads of the heap at each list's submission (`heapfeed::Reads`:
  the ranges of the heap a list's binds ask of a host copy, `HostList::defer_refresh`, compared with the model before
  the copies queued are sent), by part of the heap, with the differing ranges followed to the announcements that cover
  them (`Follow`, settled counts) and the bytes that differ at a flip crossed with the ranges lists read since the flip
  before. The lines are at info, one a second at most, counters and names of parts only. Left out against the model
  followed: the asker's kind and program of each range (our binds do not tell them), the host queue and released parts,
  and the lines that said a differing range in full with its addresses; asks of more than 1 MiB are counted, not
  compared, and unordered views and copy destinations are not told apart from reads (both ask for a refresh). The views
  the source keeps on the heap's buffer are not made.
- Declared drift of the `check` mode against the model (diagnostics builds only; nothing outside them changes):
  - `Follow::stated` takes no event argument and its `Stated` keeps no `event`: the announcement that stated a
    followed run is not kept, only whether it landed, the flips since and whether the bytes are the same. Reason: our
    counts and lines do not say the stating event (the lines that said a range in full are left out, above), so
    nothing would read it.
  - `heapfeed::flipped` does not call `passrec::flip`: ours has no `passrec` module (the model's per-pass recorder,
    not ported: 2,080 lines, called from `draw` (7 sites), `host`, `list`, `queue` and the input module's key; left out of
    the small gaps). `Follow::flipped` returns no lines (the model returns those of the ranges it says in full, left out
    above).
  - `CHECKED` has 5 counters, not the model's 4: besides flips, differing bytes, their pages and those in the card's
    own ranges, ours counts the differing bytes that lie in ranges a list's binds read since the flip before
    (`Feed::read_since`, taken and merged at each check, which runs at a flip). Reason: it tells a difference a list
    may have read from one no list read, which the model's counts do not separate; the line says both.
- Not ported: the heap view (`HostHeap::heap_view`, `fed_bytes`, the list dword's `BYTES_IN_HEAP` and
  `CONSTANTS_IN_HEAP` bits, `heap_view_slot`, `CONSTANTS_REACH`): a raw view of the card buffer at the first dynamic
  slot of a view heap, by which a shader reads a table's constants and a buffer view's bytes at an offset in the heap,
  with no view made at the bind. Measured here: it rests on the model's lists of view slots (`SLOT_TABLES`, a table's
  user-data dword is the offset of its list in a raw buffer the host binds for the stage, and `HostShader::slot_views`),
  and neither `leonida-shader` nor `descriptor` has them (no `SLOT_TABLES`, `slot_views` or `CONSTANTS_IN_HEAP` in the
  tree; the translator reads title memory by pages through `SLOT_MEMORY`, and the draw makes its tables' views itself),
  so an offset in the heap would have no reader. It is the port of that layer, not an adaptation of one call: the
  translator's lowering of table reads (`lower.rs`, `shader.rs`, `opt.rs`), the model's `descriptor/stage.rs` (107 KB,
  no counterpart here), the table fill in `descriptor/host.rs` and the binds of `draw.rs`. Its change of the translator
  invalidates the shader cache, which is accepted.
- The asker of each range in `check` is ported: `Shadow::refresh` and `HostList::defer_refresh` take an `Ask` (`askwhy`: the
  asker's kind and the bytes the title's call declares; zero-sized outside diagnostics builds) from every caller (`draw`,
  `host/place`, `host/card_steps`, `hwrt`, `memory`), and `heapfeed` has `Binding` (the program whose stage binds), `Submitting`
  (the title queue of the submission) and `Released` (a part a queue held), with a line by reader. Differences: the model's
  `fed_read` is `HostList::defer_refresh` noting the range itself here; the model's report on top of `Ask` (the units of a
  batch with their reservations, creations and bytes said written, 39 KB, about 700 lines that read `regions::base_of`,
  `wcheap::states` and `bufobj::seen`, which ours does not have in that shape) is not ported; stages are named "compute" and
  "graphics stage" (ours has no stage kind at the bind), and `Submitting` is set at the title queue's `ExecuteCommandLists`
  and at a held part's release, so a submission posted to another thread (`queue::behind`) has no queue known; `refresh_exact`
  (the model's by-size step) does not exist here.
- `titleviews::shown` is a condition of feeding as the model's (`heapfeed::feeding`: the runtime's views must show all
  the heap's memory, else the heap is not fed, said once). Where ours differs: the runtime tells its views to `inplace`
  (`title_memory_view`, `views_gone`), not to `titleviews`, so with `LEONIDA_EVENT_MEMORY` on those two also keep the
  `titleviews` table (`titleviews::mapped`, the table's part of the model's `title_memory_view`; the call into the
  write watch stays `inplace`'s, once). Not ported: `safecopy::copy_known` for the feed's takes (ours reads through
  `host::read_into`, which is `safecopy::copy` with the kernel's read as the fall back: the same effect where the
  runtime's views are as expected, no check that they are).
- The layer's own writes into title memory go up to the card buffer as announcements do (`heapfeed::layer_wrote`,
  `Event::Layer`): the values a list writes when it has run (`queue::Written::write`, as the model), what shaders wrote
  put back (`shadow::put_changed`, which also makes a buffer object of the class there leave it), and a title copy
  carried out in memory (`host`'s copy step, which already did). Where ours differs: the model has one choke point for
  such writes (`watch::our_write`, which also tells the final ranges, the buffer objects and the textures, and opens
  the guarded blocks once for the whole cover of a merge's runs); ours has no such function (`watch::landing` and
  `watch::writing` open the guards, the final ranges are told by `watch::writing`'s own calls), so the three sites call
  `layer_wrote` themselves and `put_changed` announces the chunk it was given, not the cover of the runs it wrote (more
  bytes, never fewer). The other places where the layer writes title memory (`land`, `texback`, the placed buffers' CPU copy,
  `host/place`) announce too, the way the model's `our_write` does (the buffer object class there leaves it, the fed heap
  is told); the readbacks of the model's `copyback` are not here (see the taken buffers below).
- `CopyMemoryToMemoryX` not placed is, with the switch on, a buffer copy's step (`list::memory_copy`), so its destination is announced (`layer_wrote`) as `CopyBufferRegion`'s. The model's `copy_owned` is ported for this call and, as in the model, for `CopyBufferRegion` and `CopyResource` between two buffers (`list::title_copy`, reached through `list::region_copy` and `list::buffers_copy`; `list::memory_sides`, `HostList::copy_on_card`): a side the GPU owns (`regions::owned`) or a piece is copied on the card between the sides' host copies (none holding a side: not done, `regions::Refused::Copy`), a source in one buffer object of the class too (falling back to the buffer copy's step), after a destination object leaves the class; a copy partly over a taken buffer stays in title memory, counted (`Refused::CopyPart`). As in the model, the two buffer calls take it with the switch off too, where no memory is owned, no piece open and no object in the class, so they stay buffer copy steps. `CopyResource` between textures stays on its own path (a host `CopyResource`), as in the model. Like the model, no ordering step is recorded for later title-memory steps of the same list that read a destination written on the card.
  Where ours differs:
  - The fed heap is no card side: the model copies a side there on the card, ours keeps title memory the heap's truth outside the card's own ranges (a source there is not closed). A buffer-object source into it stays a buffer copy's step, but an owned or piece source into it is copied on the card into the heap's card buffer only (not title memory, so a later announcement over the range writes over it).
  - Not ported, a gap (not forced by our runtime): the model's `CopyBufferRegion` first asks its ray-tracing post-build slots (`rt::size_copied`): an 8-byte copy from a slot it answered is replaced by a write of the host's compacted size into the destination once the list has run, which the title then reads through `Map`. Ours has no `rt` module; `hwrt.rs` answers a post-build request itself (`HwRtManager::emit_postbuild`, `postbuild_answer`: the size told at prebuild for compacted and current size, written with `WriteBufferImmediate` into the slot's host copy and declared written by the card, `Shadow::gpu_writes`), but nothing in it looks at the title's later copy of the slot. That copy is then a plain title copy with no size check: on the card, after the answer in the same list, if a side is owned memory or a piece; otherwise a buffer copy's step at submission, which reads the slot's title memory before the card's answer has gone back there (a stale or zero size for that readback). Whether the slot or the readback destination is taken memory with the switch on (readback objects are taken, `wcheap` `take_rule`, `copyback::readbacks`) is a hypothesis, not measured.
  - Checks: unit tests of the choice (`memory_sides`) and of the routing of the three calls (`title_copy`, `region_copy`, `buffers_copy` with a recording sink and test buffers); `ListCopies` itself (its forwards to `HostList::copy_on_card` and `buffer_copy`) and the destination's announcement at submission are not tested (no list on the software adapter); no in-game run.
- Our page watching is not set on the fed part of the heap: `watch::writes` answers "nothing written" for it.
- The loader's side takes the build's hook table (RVAs and entry bytes of build 1.0.2.1) as it is, in our hook
  format (`heap_layout::HEAP_EVENTS`); a missing entry byte leaves the heap unfed (`heapfeed::hooked` is not
  called).
- The diagnostics hook on the ray-tracing hit records' builder is ported (`heap_events::hit_record_built`, with the material bind's
  `table_looked`, both diagnostics builds only; `leonida_gpu::tableslots`, its report line among the frame lines): the
  slots a material's texture-index table names are counted by what the record at each names. Differences: `Named`
  and `named` read the view heap's record as `descriptor` here holds it (`Outside` is a handle in no shader-visible view
  heap, `Ended` a record whose view is gone), and the held-back slots come from `view_slot_return::waits`, the
  model's `slotfree` being our `view_slot_return`.

## Buffer objects (`leonida-gpu` `regions`, `event_bufobj`, `wcheap`, `objfeed`)

Buffers of the write-combined and coherent heaps that the CPU writes and the GPU only reads are objects of a class
kept from the title's creations, locks and releases. The entries `wcheap::{creating, created, create_ended,
created_borrowed, locked, unlocking, released, buffer_releasing, ring_filling, object_rings_making,
borrowed_releases_seen}` are the ones the loader's detours of those functions call (placed by `wcheap_events`, below;
without the switch nothing is placed). Where ours differs from the model followed:

- The model's copy for an object is a host copy made inside its `shadow`, whose upload memory and per-object lookup
  go through that module. Ours is `objfeed`: a card buffer of the object's own over a default heap, made at the
  first placement (`port::place_for`), whole bytes queued at the first use and at each close of a write lock, and
  sent to the copy queue with the fed heap's copies (`copy_queue`). `shadow` got three
  small calls only: `meets_registered`, the class's leave at `gpu_writes`, and the copies' destination in
  `list::buffer_copy`.
- The object is made at the return of the title's creation only. The model also registers it inside the creation
  when the API makes a resource for it; ours does not, so an object is not known to the layer before the creation
  returns (a buffer used inside its own creation is not placed).
- A list that uses an object while a write lock on it is open is noted (`HostList::note_open_use`, from
  `Shadow` when `event_bufobj::class_holding` finds the object with its lock open), and the object's bytes go up again
  at that list's submission, as the model does.
- The readback objects, the final ranges of the heap (`finals` class), the alias pool's ownership and the
  committed-heap table are not ported: such buffers stay mirrored as before and keep their page watching. Buffers
  the GPU owns are taken now (below). `regions` keeps the two classes the objects lie in and, copied, the table of
  ranges the GPU owns (`take`, `untake`, `owned`, `touches_owned`, `touches_taken`, `in_taken`, `taken_meeting`,
  `taken_now`, with the taken class only: the pool's class is the alias pool's ownership above).
- `Shadow` has the flags `owned` and `taken` and `Shadow::owned_copy` (a card buffer of the range's size on 64 KiB, no
  CPU side), made by `lookup` for a range `regions::owned` says is the GPU's; `update`, `nothing_new`, `writing`,
  `copy_back_with`, `copy_back_done`, `placed_copy` and the shader-write declaration treat it as they treat a copy in
  place (nothing copied either way). Differences: `Host::owned_title_buffer` (and its alias-pool placement,
  `poolheap`, which is the alias pool's block) is `Host::uav_buffer` here; `Shadow::refresh` goes through the ordinary
  deferred step, which then copies nothing, where the model's `owned_use` only holds the copy (`HostList::hold_copy` and
  `Shadow::only_held` do not exist here, and the model's pieces/`uploaded`/`fed` branches of `owned_use` are the
  textures block's and the buffer objects' own copies); the model's `readback` field of a taken copy (`copyback`) is
  not here.
- **Taken buffers** (`wcheap`, `shadow`, `objfeed`): a buffer the title's creation allocates in the write-combined
  heap with a GPU-write bind (unordered access, or a copy destination of 0x104 or 0x108), that is not a ring member
  and not a readback ring, and the members with that bind of the rings made inside four of the title's functions
  (`wcheap::taken_rings_making`, detoured by the loader), is taken at the layer's registration of its resource
  inside the creation (`wcheap::registering`, called by `shadow::register`): `regions::take`, the table entry flagged
  `taken`, its copy made by `lookup` as `Shadow::owned_copy`. Its initial data, and the whole buffer at the close of
  each write lock on it, go up from title memory to the copy through the buffer objects' feed (`objfeed::owned_up`,
  sent ahead of the next submission by the same `Host::small_and_heap_send`, on the copy queue). Its
  release (`wcheap::released`) and a failed creation (`create_ended`) give the range back (`regions::untake`,
  `shadow::let_go_taken`); a creation that allocates over a take whose release was not seen gives it back too
  (`stale_takes`, counted, must be 0). A read lock on a taken buffer is counted (must be 0). Frame line:
  `wcheap::line`. Where ours differs:
  - The model queues the uploads in `shadow`'s own `Sends` (`owned_upload`, `owned_sends`, taken by the submission
    in `small_send`) with the table's lock and the sends' lock nested so that a copy is never in the table while
    its first upload is not queued. Ours has the feed of `objfeed` (one staging, one list or copy-queue send per
    submission, used for the objects since the first step): a copy's first upload is queued under the table's write
    lock in `lookup`, then the feed's lock (the order `port::place_for` already takes them in), and upload memory
    made when the staging is short is made under the table's lock. Not imposed by our runtime in the sense that a
    port of `Sends` into `shadow` would do; chosen because the feed already sends in the order the model needs.
  - `taken_written` requires the lock's opening to have been seen, as the model's (`seen.is_some()` in
    `wcheap::unlocking`, from the table of open locks `wcheap::locked` keeps with their openers).
  - The model's `registering` also takes the readback objects, and ours does (`wcheap::registering`, `copyback::readbacks`):
    see "Readback objects" below.
  - The model's `Registered::Uploaded` (a buffer object registered inside the creation) does not exist here (see
    the object registered at the return of the creation, above).
  - The model's diagnostics (the registry of the heap's buffers with `Buf`, `check::now` hashes of taken ring
    members, `NotFinal` counts) are not here: no `finals` ranges are made by the unlock of ours, and the check
    hashes need the writers' chain (below).
  - The four taken rings' creations are detoured by `wcheap_events` from its own table (`TAKEN_RINGS`), as the
    other buffer events are, not from `heap_layout`; each is optional as the object rings' is (without it, its
    rings' members are mirrored).
  - `cardzones` (profiler zones, 41 KB): the module and its `CardRow` are ported in `leonida-gpu` / `leonida-tracy`,
    with tests in `cardzones.rs`; the frame, list close, draw replay/bind (normal draws marked by their target set),
    per-second report and the landing of title lists' marks are wired. The layer calls are made at every model site
    this port has: the mip handles' copies, the texture events' uploads and the uploads into texture
    objects (`host/texsend`), the readback objects' bytes (`objfeed`), the card copies brought up to date, the copies
    between card copies and the compare (`Host::card_before`), the state preludes, the copies back behind the lists
    and the present's copy; a title list's twin copies of depth textures are named on the list itself
    (`HostList::twin_copy`, `own`). `behind` is put for the graphics queue's wait for the copy queue (`WAIT_COPY`,
    `copy_queue::behind`); the submission's `Sending` is taken by the thread that queues its lists, just before
    its `ExecuteCommandLists` (`dispatch_late_lists`; a `SendingAt` cell carries it to a flight sent by the sender),
    so the wait is the submission's own; the wait bits are per sending thread, as a thread prepares and sends one
    submission at a time. `layers_before` is called after each run's prelude, and `layers_unread` at
    the end of a submission waited for at once.

    Still partial, by what this port has: the model's `sync_list` (the title's waits recorded again) has no list here
    (the host never records those waits again), nor has the model's card-fill prelude (its card fills are not
    ported); `WAIT_OTHER` and `WAIT_FETCH` are not put, as this host has one host queue and a copy queue whose lists
    carry no timestamps, not the model's other and compute host queues. The model names each title phase from its
    application's hooks; those are not ported, so `apps/leonida` gives the title's phase runner one scope, "render
    phases" (`leonida_gpu::title_records`), on the thread that runs it: lists recorded on the other recording threads
    are outside it. A prelude recorded by the async preludes' worker (`LEONIDA_ASYNC_PRELUDES`) and a compare
    recorded by the submit sender (`compare_on_sender`) are not timed: the layer's own lists are kept on the thread
    that prepares the submission, and those two record on other threads. A present's layer is given back
    (`layer_forget`) after its submission if no flight took it: when its composite does not record, or when the
    submission was prepared on another thread. Nothing in `take` depends on any of it.

    The first 3090 run (7 December) found the sums growing without bound: a host list reused for another recording
    kept the previous recording's marks and timestamps. The model's `clear` resets `zones`; this port's
    `HostList::reset` did not, so every reuse added the old marks to the new recording (the report's kinds and
    `marks not taken` grew until the list was full). `HostList::reset` now resets `zones` too, with a test on a
    reset host list (`a_reset_host_list_drops_its_card_marks`). The second 3090 run (7 December)
    confirmed the report: its graphics queue stays at 47-48 ms/frame for ~20 fps at the end (7-14 ms while the
    scene loaded), its kinds stay between ~1 250 and ~1 570, and `marks not taken` is 0 every line. The copy
    queue's 0.00 ms is expected: only graphics lists are card-timed (above); `behind a wait for the copy queue`
    now appears (0.095 ms in 3.2 stretches a frame on the last line), and the `between lists` entries account for
    the graphics queue's gaps (1.85 ms/frame on that line: 0.97 inside a submission, 0.46 before it was sent, 0.42
    sent and not begun).

    The layers a thread prepares are a table under a lock keyed by its thread id (`LAYERS`, a `BTreeMap`), not a
    `thread_local` holding them: each `Layer` holds the list's stamps, whose `Drop` would give the recording thread a
    thread-exit callback, which this runtime forbids (AGENTS.md). A thread's entry exists only while it has layers,
    and is removed when its submission takes them (`layers_sent`), gives them back (`layers_unread`), or forgets one
    (`layer_forget`). The present's copy records its layer on the presenting thread and starts its submission from
    that thread; after the submission `layer_forget` removes it again if a submission prepared elsewhere did not
    take it, so a present does not leave a layer behind. Every list is on the graphics queue (`queues::GRAPHICS`):
    the copy queue's lists carry no timestamps, so its stretches cannot be summed. A list keeps 255 marks without
    `LEONIDA_CARD_TIMES` (the profiler's zones alone) and 4,095 with it; a mark past the limit is dropped and counted
    in the report's `marks not taken`. A list asks for its timestamp heap once a profiler is connected or the sums
    are on; if the heap cannot be made, it does not ask again in that recording (a list that found no profiler
    asks again at its next mark). Normal draws are keyed by a fold of their bound targets and depth
    (`draw::State::targets_key`), not by a pointer or the `| 2` tag an earlier draft added: the key is taken only
    when `cardzones::enabled()` is true. `cardzones::pipeline` leaks each pipeline's joined program names once
    (`Box::leak` in its `OnceLock`): the name lives as long as the pipeline, so the leak is bounded by the pipelines
    made, as the profiler's names are.

    Left as they are: a recording error after a `layer()` in the copy paths (`Host::card_before` and the compares)
    and in the copies back and the preludes does not call `layer_forget`; the layer is not landed, and the next
    submission on that thread takes or gives it back. A mark's name is built before `leonida_tracy::connected()` is
    asked in `marked` (the name is needed only when the list takes it; a disconnected profiler still counts the
    mark), and `SPANS` grows until `report()` takes it, so a run with `LEONIDA_CARD_TIMES` and no report reaching
    it keeps the landed stretches. None of these affects the marks of a submission that runs. `writers` (the
    write-fault chains, 20 KB, diagnostics) is still not ported; the ring watch and the per-creation table are
    `event_bufobj::rings` and `event_bufobj::seen` (below).
- No writers diagnostics, no check hashes; the frame lines (`event_bufobj::line`, `wcheap::line`) count creations,
  uploads and leaves, and the buffers taken.
- **The writers diagnostics** (`crate::writers`, diagnostics builds only): the model's write-fault tables, its
  root-view binder table, `bufobj::Object::left_words`, `wcheap::lock_open_at`, `regions::base_of` and the guard
  faults of `watch`. With `LEONIDA_WRITERS=1`, blocks of write-watched title memory are made read-only after a
  refresh so their first writer faults and is named; binders of root views are walked at every bind. Its final
  ranges are not ported: a write is told as inside an open lock or outside any, and `AT_FINAL`/`AT_OURS` stay zero.
  The check hashes that need those final ranges are still not here; the frame lines (`event_bufobj::line`,
  `wcheap::line`) count creations, uploads and leaves, and the buffers taken.
  - Imposed: the walk of a guard fault's chain (`writers::chain_from`) stops at code outside every module and
    where the stack pointer leaves the thread's stack or does not move up. The model's `fault` takes the top of the
    stack as the return address wherever no unwind data covers the pc; it has no port #2 stubs. Ours has them
    (`port_descriptors`, outside any module, entered by a jump from the middle of a title function), so a guard fault
    there unwound title data, the walk faulted, and diagnostics builds died about a minute into the world.
- **The per-creation table and the ring watch** (`event_bufobj::seen`, `event_bufobj::rings`, diagnostics builds
  only, ported from the model's `bufobj::seen` and `bufobj::rings` as they are at 459db13). `seen` keeps every
  creation in the two heaps with what became of it (registered in a heap, left out and why, a texture, not decided),
  the creator's bind, mem_flags and ring membership (`wcheap::creation_under_way`) and its chain (the object's, kept
  on `event_bufobj::Object` in diagnostics builds as the model's is): told by `wcheap::created` (the model's
  `object_created`) and `wcheap::created_borrowed`, taken out by `wcheap::released` and `wcheap::buffer_releasing`.
  Its `holding` and `meeting` are what the faults of `writers` read; its `pieces` and the rest of the model's
  consumers are still unwired. Its misses come from the model's miss count, ported with it (`event_bufobj::{Miss, counts_miss,
  missed}`, fed by `shadow::lookup` where no registered buffer holds an ask: `shadow::missed`, as the model's, with
  `crossing_of` and `count_miss`). `rings` reads
  the title's thread state at each open of the two watched rings' write lock (`wcheap::watch_rings`,
  `wcheap::watched_ring_locked`, from the loader's detour of the ring lock) and at a list's first use of a member
  under its open lock (`shadow::open_use_watched`, from `Shadow::refresh`); `rings::in_title` is what `writers` reads.
  Lines (debug, once a second, with `LEONIDA_EVENT_MEMORY`, among the event memory lines of `host`'s frame lines,
  which are made with the relay, on by default except on AMD cards, or `LEONIDA_LATE_WAIT`): `event_bufobj::report`
  (the miss count's line, then `seen::report` and `rings::report`). Where ours differs:
  - The modules are `event_bufobj::{seen, rings}`: our `bufobj` is the final ranges' class of
    `LEONIDA_BUFOBJ_FINALS`, and `event_bufobj` is the model's `bufobj`.
  - The miss count: an ask that a buffer object holds whole is not a miss, though no entry of the table holds it
    (an object made at its creation's return, or on borrowed memory, is registered in `event_bufobj` only here; the
    model registers every object in the table, `register_object`); one that begins inside such an object and ends
    past it is a crossing miss, as the model counts it. The model's first line of each asker names the reservation
    (`regions::describe`); ours keeps no table of reservations, so it does not. With `LEONIDA_QUICK_FIND_WINDOWS=1`
    an ask that the thread's remembered windows answer (`found_window`) is not counted (off by default). `find`,
    `find_any` and `lookup` follow their caller (`track_caller`) in diagnostics builds only, where the model does so
    in all builds: a plain build is unchanged, and `pieces::arena_asked` names the caller of `find` too.
  - The report: of the model's `bufobj::report`, only the miss count's line and the lines of `seen` and `rings`; the
    others (the class's counts, the open-lock count by object, the check) are our frame line's or not ported. It is
    called with the event memory lines in `host`, not from `finals::report`.
  - The ring lock is detoured by `wcheap_events` (below), not by the front end; where the model passes the ring and
    the lock to the layer from its detour, ours reads them there too (`ring_lock_at`).
  - A list's first use of an object under an open lock: one site here (`Shadow::refresh`, where
    `HostList::note_open_use` is asked), two in the model (`owned_use`, `used_by`).
  - `event_bufobj::Out` has the model's `Api` and `ReadbackObject`. A creation on borrowed memory with a resource the
    API registered inside it is left out as `Api` (before: as `Over`, the resource's entry being over it); a readback
    object's creation is left out as `ReadbackObject`, kept from its take (before: `wcheap::created` decided again at
    the return and counted it as a GPU-write bind, so the frame line's "left out by a GPU-write bind" no longer
    counts readback objects). A taken buffer's creation keeps its take's answer the same way; no object is made for
    either, as before.
- The per-thread state is plain `Cell`s (no destructor), which is why the creation's object is not kept in a
  `RefCell<Option<Arc>>`; it is not needed without the registration inside the creation.
- A class leave lets the copies placed over the object go (`shadow::in_place_let_go`); what shaders of a list that
  declared writes then write stays in the card side that list holds, and does not come back (the class's rule says
  none does).

### Readers of memory the GPU owns (`leonida-gpu` `draw`, `list`, `host::card_constants`, `host::place`, `regions`, `shadow`, `event_memory`)

A taken buffer's bytes are in its copy on the card alone: a GPU copy into it is made there (`list::memory_sides`), and
title memory keeps what the CPU last wrote. Our readers read title memory there, and a 3090 run with
`LEONIDA_WC_HEAP_SEEN=1` drew a black 3D picture; the copy-destination takes (binds 0x104 and 0x108) alone did it, and
0x104 buffers are read through constant views only. Ported from the model, with what differs:

- A table's constant view (`draw::owned_table_constants`, `on_card`; the model's `table_constants` with `on_card(.., 3)`):
  over memory the GPU owns whose copy is the GPU's, on 256 bytes of the copy with the view's room it is bound there
  (`Shadow::room`, the model's), else copied on the card into the list's constants (`HostList::card_constants_at`).
  A view that meets owned memory and that its copy cannot give (none holds it whole, the copy is not the GPU's, or the
  list's constants have no room) is filled from title memory and counted (`regions::Refused::Constants`, the model's).
  The model's flights branch (`on_card(.., 0)`, bytes flights' shaders write) and its pieces branch are not part of
  this: our pieces keep their own branch just above (`pieces::readable_unwritten`), and `regions` does not hold
  pieces, so nothing of theirs changes.
- A root constant view not on 256 bytes of its copy (`draw::root_read`, `RootRead::Card`; the model's `root_view`):
  copied on the card (`HostList::card_constants`), else filled from title memory and counted. The model asks
  `Shadow::owned()` alone; ours asks `regions::owned` and event memory too (`draw::gpus_own`), because our buffers of
  pieces are `owned` as well and their root views must stay as they are without `LEONIDA_WC_HEAP_SEEN`. The length is
  the model's: the bytes to the copy's end, at most 64 KiB (`State::bind_all` gives a root constant view no engine size,
  so `rootsize::refresh_len` does not cut it). Each such copy can take 64 KiB of the list's 1 MiB: 16 of them fill it, and
  the views after that are filled from title memory and counted (as in the model).
- `HostList::card_constants_at` (`host/card_constants.rs`; the model's `host.rs`): one buffer a list, made the first
  time, used again from its start at the list's reset; copies take its first 1 MiB, `None` when that is full. Ours
  makes the buffer 64 KiB longer than the bytes copies take (`card_constants::TAIL`): a root view has no size, and one
  of the last copy reads up to 64 KiB from its start, which then lies inside the buffer (the model's buffer is 1 MiB,
  and such a read runs past its end). Each list that copies once keeps its buffer for its life, as the model's does: up
  to some 1.06 MiB of the card's memory per host list (the pool held about 630 in one run). Imposed by our runtime: the copy waits
  for everything recorded before it (`place::wait_for_all`, as `HostList::copy_on_card`) where the model records an
  unordered-access barrier (our layer orders its own copies on the card that way, and a copy on the card into the
  owned copy ends with that wait too); the owned copy is put back in the common state after the copy (as
  `copy_on_card`: its use later in the list promotes it again); and the model's `card_reads` (what the list's copies on
  the card read, for the order between its host queues, `Touch`) is not kept: this host has one host queue, and the
  caller's `Shadow::refresh` keeps the copy for the list as the model's does.
- A read back (a texture into a buffer) into memory the GPU owns (`list::owned_read_back`; the model's `read_back`):
  straight into its copy on the card, at the copy's offset, where the title pitches its rows as the host does and the
  offset suits a placed footprint (512 bytes); else not made and counted (`regions::Refused::ReadBack`, the model's).
  The copy is declared written (`Shadow::gpu_writes`: of a readback object it is copied back behind the submission).
  Ours keeps its own steps for the source texture (`twin_use`, the title's upload of it) as for any read back. Imposed:
  the waits around the copy are `HostList::copy_into_owned` (`place::wait_for_all` before, `dest_back_to_common` after,
  as `copy_on_card`) where the model records global barriers (`barriers::wait`, `CopyBefore`, `CopyAfter`): our lists
  are recorded with resource states, and the copy is put back in the common state for its later uses. Not ported
  with it: the model's read back first lets a buffer object of its class leave it (`bufobj::destination`); ours does
  not, as before.
- A copy into a texture from memory the GPU owns (`list::owned_source`, `HostList::owned_source`; the model's
  `owned_footprint_source`): from its copy on the card, in place where the offset suits a placed footprint, else
  through a buffer of the list's own (`HostList::between`, on 64 KiB, where the model makes one of the bytes' size); no
  copy holding it: not made, counted (`Refused::Source`; the model counts it with `Refused::Copy`, the title's buffer
  copies with no host copy, and ours keeps the two apart for the frame line). Imposed as above: the wait before is
  `wait_for_all`; the copy's buffer is put back in the common state after it is read (after the texture copy, in
  place; after the copy into the buffer between, through it).
- The owned copy's state: each of these copies takes it as in the common state, and puts it back there with a
  transition from the copy's state, as `copy_on_card` did before. Where the list had promoted it to another read state
  first (a view of it bound in place), the transition's state before is not the whole of its state: the debug layer
  would say so; the global wait in front orders the work all the same. Not measured under the debug layer yet.
- A constant view copied on the card holds the bytes of the moment its table was made (or its root view bound): a
  table the list already made, or a root view it keeps (`fast_bind`), is used again by later draws of the list without
  a new copy, so a GPU copy into the taken buffer between two passes of one list is not seen by the second pass through
  a copied view (views bound in place read the bytes as they are). The model keeps a constant view's place for the
  whole list too. Not counted yet.
- With `LEONIDA_EVENT_MEMORY` off nothing is taken and these readers return before any of this
  (`owned_table_constants`, `owned_read_back` and `owned_source` ask the switch first; `gpus_own` asks
  `regions::owned`, one relaxed load while nothing is taken, the same without `LEONIDA_WC_HEAP_SEEN`, whose heap labels
  are what makes a take possible). Unit tests: `draw::owned_reader_tests` and `list::tests::owned` (the decisions, with
  copies of no host buffer, with the switch forced on or off whatever the test process's environment says,
  `event_memory::Forced`), `host::card_constants::tests` (the copies, on the software adapter), and three on host
  lists through the callers themselves: the table loop (`descriptor::tests`, `State::tables`), `draw::root_view` and
  `list::read_back`.
- Frame line (`wcheap::line`), per frame: the views bound where they are and copied on the card, the model's
  `CARD_CONSTANTS` 3 to 6 (its line is at debug level and holds the flights' and pieces' counts as well), each counted
  once its copy is recorded; and ours, the read backs made into a copy on the card and the copies into textures that
  read one in place or through a buffer of the list's. Since the start: the views filled from title memory, the read
  backs not made and the copies into textures not made.
- Not ported (ours still reads title memory there, uncounted): rectangle lists whose vertices lie in a taken buffer
  (the model refuses them, `Refused::Rects`), and the model's count of every layer read of title memory inside a
  taken buffer (`regions::stale_read`).

### Readback objects (`leonida-gpu` `copyback::readbacks`, `copyback`; `wcheap`, `shadow`, `objfeed`, `host`)

The model's `copyback::readbacks` (readback objects: taken at their creation, copied back behind the submissions that
write them, landed at the title's address once those have run; a read lock finds the newest copy landed; a lock's
close compares title memory with what the layer left and sends a CPU write up whole) is ported as it is, and the
objects are taken as the GPU's (`wcheap::registering`, in either heap) instead of staying mirrored with page
watching. Where ours differs:

- **Where a readback object's CPU write goes (checked against the model, step 0).** The model sends it as a list of
  its own on the graphics queue, ahead of everything else of the submission (`Host::small_send`: a UAV barrier, the
  copy regions, `ExecuteCommandLists` before the lists, after `graphics_send` has waited for the compute flights that
  may still write it). Ours is the same path: `Host::small_and_heap_send` sends them as a list of their own on the
  host's queue (`objfeed::record`: a UAV barrier, then the copies, no transition), in an `ExecuteCommandLists` of its
  own ahead of the submission's lists (one queue here, so no wait for compute flights; before, the list went first
  among the submission's lists, with a transition back to common). It is only
  made when a lock's close found a CPU write (the vfx triangle collection's seed), not every submission. The list
  that did cost frames was the aliasing barrier list at the head of every submission with copies, which is gone (see
  the graphics heap above).
- The list behind a submission (`copyback::behind`, `HostList::record_behind`) is recorded in a list of the host
  list's own (`HostList::behind`, an allocator and a closed list as the prelude's, made by `Host::make_prelude`) and
  pushed after the last list of the runs in `Host::submit_for`; the model's `open_side` lease and `layouts_submitted`
  (the textures' layouts after the runs, which only the textures' copies need) do not exist here.
- The model sends a readback object's CPU write on the graphics queue (`small_send`, partitioned out by
  `readback()`); ours goes through the buffer objects' feed (`objfeed::owned_up`) with the entry flagged `graphics`:
  `Host::small_and_heap_send` sends those in a list of their own on the host's queue and the others on the copy queue;
  both paths keep the card sides (`Queued::dst`) and the upload buffers of their own until the submission has finished
  (`retire`; the model holds the copies, `keep_small`). Where ours differs, forced: with the submission sender
  (`LEONIDA_SUBMIT_SENDER`, `Host::send_late`), the submissions before may not be on the queue yet when this one is
  prepared, so every send of the block on the host queue first waits for them to be sent (`wait_sent` in
  `Host::send_now`: the texture block's sends at the head of the submission, this one), and the copies, this send and
  the tile mappings go after the submission's own wait for them (`small_and_heap_send` at the model's place, below);
  the model's sends are made by one thread in queue order, so it needs no wait. Only a send waits, not the
  submission's preparation; without the sender nothing is waiting by then and the wait returns at once. Not tested:
  the order it keeps exists only with the sender thread, which no unit test runs.
- The bytes of an upload are read into memory of ours first and hashed beside the upload (`Feed::queue_readback`), as
  the model does for the write-combined upload memory.
- `watch::our_write` does not exist here: `host::write_mapped` opens the guards itself (`watch::writing`). The
  readbacks' landing has its own stand-in, `copyback::readbacks::our_write` (private to that module): it calls
  `event_bufobj::layer_writes` (buffer objects of the class there leave it), `watch::landing` and
  `watch::landing_cells_whole` (the write watch's guarded blocks opened), runs the write, then
  `heapfeed::layer_wrote` (the fed heap and, through it, `texevents` hear it). Reason: ours has no one choke point
  for the layer's writes (see the graphics heap above), so the landing gives the notices the model's
  `watch::our_write` gives, in the same order. It does not tell the final ranges (no `finals` class here).
- **Being fixed:** `title_hash` (`copyback/readbacks.rs`) keeps its scratch buffer in a `thread_local!` of a
  `RefCell<Vec<u8>>`, which has a destructor. A fix that keeps the buffer in a table under a lock instead is on the
  branch `perf/event-memory-fixes` (commit `b7ab26c8b4`, under that branch's head `6834044e0d`), not yet merged into
  beta2. Reason: a `thread_local` with a destructor is a measured runtime trap (the loader's thread-exit callback takes
  the shared CRT's only slot, the title then aborts with 0xC0000409 before its first frame); AGENTS.md forbids it in the
  runtime.
- `Out::Readback` (the class's reason) stands for the model's `Out::ReadbackObject`.
- The model's hardware test of the object is ported (`copyback/readbacks/hardware_tests.rs`,
  `readback_write_ranges_on_hardware`, `#[ignore]`d: it needs a hardware D3D12 adapter, as the crate's other tests of
  a card are). Where ours differs: no `barriers::wait(&list, Wait::CopyAfter)` after each write (ours has no such
  call: the test's lists hold copies only, and each submission is waited for); `regions::reserved` has no `fixed`
  argument; `Host::upload_buffer` takes no pool; `copyback::behind` has no `moved` out-parameter; the delivery is
  `HostList::land_readbacks_for_test` (taken from `read_backs`); the event memory is switched on for the test's
  thread (`event_memory::ON_IN_TEST`). Not run here (no card used); it compiles under clippy's `--all-targets`. Three
  tests of the registry and the close's hash stand in for it where no card is.
- The buffer `title_hash` reads title memory into is a table under a lock indexed by the thread's id (`SCRATCH`, at
  most 64 buffers), taken out for a hash and put back after it, as the texture block's read buffer (`texevents`
  `READ`); the model's is a `thread_local!` with a destructor. `title_hash` runs on the title's threads (a creation, a
  lock's close), where a thread-exit callback of ours makes the title abort with `0xC0000409`. Same bytes read and
  hashed.
- **The textures' readback buffers** (`copyback::buffers`, `mapped`, `writes`, the textures' half of
  `copyback::behind`, `list::copy_into_block`, `barriers::bracket` / `record_textures`) are ported, with
  `LEONIDA_EVENT_MEMORY`. Where ours differs:
  - **The state of each texture at a submission.** The model keeps a layout per subresource, from the entries of the
    barriers each list recorded, applied as the list is submitted (`HostList::layouts_submitted`). Ours has one
    `HostTexture::state`, and it is already set at the submission, not at the recording (the earlier note that it
    moves when the lists are recorded was wrong): the list's own `states` hold the first and the last state it uses
    of each texture, and `HostList::prepare_prelude` (planned for each run's list in order, on the submitting thread,
    under the submission lock, before `copyback::behind`) takes the texture from its real state to the first and
    stores the last as its real state. So after the runs' plans `state` is what the runs leave. No capture is added:
    `barriers::bracket` reads it.
  - `barriers::holds` is the model's table of the accesses each layout holds (a shader's read, a copy's read or
    write; no other access) in host-state form: the common state holds each (no barrier; the host promotes the
    texture at the use), as does a state that names the access. `bracket` takes any other state to COPY_SOURCE and
    back with one legacy transition each way, the whole texture. A state of shader reads alone is one of those: the
    model's host has the title's layouts, whose shader read layout holds a copy's read, where a legacy host state that
    does not name COPY_SOURCE does not. Its diagnostics count (`barriers::stats::BRACKETS`, the model's) is of
    textures, not subresource ranges; its line has no twin counts (ours has no such barriers) and is printed with
    `LEONIDA_EVENT_MEMORY` only (nothing is bracketed without it). `behind` has no `moved` out-parameter (the model
    orders its host queues by it; one host queue here).
  - `HostList::uses` (a command of the title's that uses a texture) fills `wrote` only with the switch on, and also
    moves the host copy to the state of the use (`HostList::transition`): this host has legacy states, which the
    layer sets at each use, where the model's host has the title's layouts. It is called where the model calls it,
    but at two places: the unordered access of a depth texture whose colour twin takes it (`draw.rs` moves neither
    when `twin_use` does; the model calls `uses`), and the frame generation's copies of the frame's depth and motion
    vectors, which ours does not make (its one copy of a title texture, the picture without the interface in
    `fg.rs`, moves it with `ensure_state`). Neither would note anything: a copy's source is a read, and unordered
    access is not a legal state of a depth texture's host copy (`legal_for`), so not a write.
  - The read Map is answered in `resource::map` (with the switch on), and the Map is counted open as any other
    (`texevents::object_mapped`) so that its Unmap pairs with it. The buffer goes with the resource
    (`buffers::forget`, beside `texback::released`).
  - The three cases read by address, the item block and the check go through the front end's replacements (next
    bullet). `texback` keeps landing its kinds into title memory either way; without the replacements it is what
    serves those textures.
  - No in-game run yet: what the exposure targets and the trail map's grids read through the buffer, and the
    copy list behind a submission that has such a buffer (one per submission, with two barriers per texture not in
    COPY_SOURCE), are to be read in game with `LEONIDA_EVENT_MEMORY=1` (frame line `readback buffers of textures`
    in diagnostics builds).
- **The front end's replacements** (`leonida-loader` `event_copyback`, the read-back destination of `event_pager`;
  the sink set by `leonida-hle` `xmem`): the three cases the title reads by address (the ocean's region maps, the water
  query's targets, the water sets A and B), the item block and the check are ported, with `LEONIDA_EVENT_MEMORY`. Seven
  title functions are replaced whole (the init of a region map's CPU view, the water query's setup of its CPU views,
  the creation of a water target with its CPU pointer, set A's clear of its targets, the creation of a water query
  item, an item's copy into its destination, the free of an item's destination) and the query step's one call of the
  CPU address function is retargeted: each asks `buffers::texture_buffer` for `Case::RegionMap`, `QueryTarget` or
  `WaterTarget` where the title took the texture's memory. The read-back destination gives an item over a texture the
  card writes a block (`card_written`, `item_block`), copied in the title's list (`item_copy`,
  `list::copy_into_block`) and given back with the item (`item_free`). The replacements are the model's lines (its
  table's 128 values, compared mechanically); where ours differs:
  - **Placement: optional, all or none.** The model installs them always and stops the run when the build has no
    table or an entry differs. Ours places them only with the switch and the 1.0.2.1 hash, compares the seven entries
    and the call site before anything is written, and when one differs places none, says which in one line at the
    info level, and leaves the title its own functions: `LEONIDA_TEXTURE_BACK` serves those textures as before. Reason:
    every part of the event memory here is optional and leaves the run as it was when it cannot be placed. A failure
    after the comparison panics, as the model's. The start's line of what the switch placed (`event_hooks`) counts them
    as a fourth group (copies back, 8).
  - **Where the code lives.** The model's front end is in its application, with its table in its game crate. Ours is
    in the loader with the table inline (the convention of `event_pager` and `wcheap_events`) and reaches the GPU
    layer through a sink (`event_copyback::Sink`), as the loader does not depend on `leonida-gpu`; the read-back
    destination that gives an item its block is the pager's replacement, already in the loader.
  - **An item's block only with the copies back placed.** The model's read-back destination always gives an item over
    a texture the card writes a block. Ours gives one only when the copies back are placed (`card_written` answers
    false otherwise and the layer is not asked): the item's copy and free are the title's then, which know no block.
    Reason: the two groups are placed apart here (the pager with the texture block, `LEONIDA_EVENT_PAGER=0` places
    none of it). With the pager not placed the title's read-back destination gives no block, and the replaced copy and
    free take the model's lines for a destination that is not a block.
  - The getter's block of an item over a texture the card writes is built by the model's lines in a function of its
    own (`event_copyback::plain_block`, tested), not inline in the read-back destination. Same bytes.
  - The calling thread's block of the title's is `leonida_loader::title_tls_block` (the model's application keeps the
    helper; `apps/leonida` `event_mips`, which had a copy of it, calls the loader's now).
  - **`texback` is not retired.** With the copies back placed, `LEONIDA_TEXTURE_BACK` still copies textures of its
    kinds into title memory (the model has no `texback`): nothing reads those copies through the replaced functions,
    so they are work the model does not do. Kept because its kinds are sizes and formats, not textures, and whether any
    other reader of such textures' title memory remains can only be read in game; `LEONIDA_TEXTURE_BACK=0` leaves it
    out of a run.
  - Names: every title function the model's comments named is named by its role; the three CPU sampler view fills the
    query setup calls are `Calls::fills` (the model names each by the texture it fills).
  - The check (`copyback::check`, diagnostics builds) is the model's; its three read points (the region map sampler,
    the CPU samplers of sets A and B) are detoured in diagnostics builds only, each optional, as the model's, and call
    it through the sink.
  - Not run in game (game runs are stopped on the machine of this port). To read with `LEONIDA_EVENT_MEMORY=1`: at the
    start `event memory: the title's CPU views of the textures the card writes are its readback buffers`, and in the
    line `event memory: N/M hooks placed` no copies back hook named missing; no `copies back: ... stopping`; in
    diagnostics builds the frame lines
    `readback buffers of textures the card writes and the CPU reads` (buffers by case), `readback buffers' copies per
    frame` and `readback buffers' reads checked per frame` (reads before any copy had run, or with a copy two frames
    old not yet run: expected near 0 after the first frames) and `copies back checked, the CPU water query's samplers`;
    in play, boats on the sea and the water's height under the player.
    copy list behind a submission that has such a buffer (one per submission, with two barriers per texture neither in
    COPY_SOURCE nor in the common state), are to be read in game with `LEONIDA_EVENT_MEMORY=1` (frame line
    `readback buffers of textures` in diagnostics builds).
- Frame line (info, once a second at most, `LEONIDA_EVENT_MEMORY`): `readback objects (LEONIDA_EVENT_MEMORY), per
  frame`: copies sent and landed, frames from send to landing, read locks by what they found, CPU writes found at a
  close, objects alive. Diagnostics builds add the model's check lines (hash of title memory at a read lock, compare
  copies).

### The detours of the buffer objects' events (`leonida-loader` `wcheap_events`)

- Placed from the same table of the 1.0.2.1 image (RVAs and first bytes as they are), with `LEONIDA_EVENT_MEMORY`.
  The creation and the lock are wrapped (the function runs, and its result is told), not replaced whole as the model
  replaces them with its own lines inside; the unlock, the two releases, the ring fill and the creation of the object
  rings are wrapped the same way. The creations of the rings whose members the GPU owns are detoured (four, optional, `TAKEN_RINGS`).
- In diagnostics builds only, as the model: the ring lock of the open-lock watch (`RING_LOCK`, wrapped: a lock that
  succeeded on one of the two watched rings is told with its member, the members' memory, their count and the ring's
  counter), and the watched rings, the thread's flags byte and the two counters (`WATCHED_RINGS`, image offsets as
  the model's table has them), with the title's TLS index. Placed after the five that must be in, optional (without
  it the watched rings' line is empty), and not counted with the group's hooks (`event_hooks`).
- Told only when the first five (release, unlock, ring fill, lock, creation) are all in; a failure there leaves the
  placed ones calling their functions and telling nothing. The release of a buffer on borrowed memory is optional.
- The sink is given when the runtime's modules are made, after the image is loaded, so both the heap events' "all
  hooks in", the borrowed release and the watched rings' thread state are told to the layer when the second of hook
  and sink is there.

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

## Streamed memory: reserved buffers and the host's heaps (`leonida-gpu` `made`, `hostmem`, `heaps`, `sparse`)

First step of the textures-and-streamed-memory block, behind `LEONIDA_EVENT_MEMORY=1` (read once at the start; off
by default). The code is the model's, copied; `made` and `heaps` are byte for byte, `sparse` and `hostmem` differ only
in the lines below, each with its reason. Nothing in the layer takes a reserved buffer yet (its taker, the pieces of
streamed geometry, is a later step, and it is the pieces that test the switch before they ask for a reserved buffer,
as nothing in `Sparse::new` does).

- `sparse`: the model's two environment switches (one that keeps ray-tracing structures whole, one that turns sparse
  buffers off under Wine) are `LEONIDA_RT_WHOLE` and `LEONIDA_WINE_NO_SPARSE`. Reason: our own switch names.
- `sparse`: `crate::host::on_wine` is added to `host.rs` as the model has it. No difference.
- `host.rs`: `Host::tiles_send(unmaps, send)` and `Host::geometry_tiles_sent()` have the model's signatures. The queue set
  differs: ours runs the lists and the mappings on one host queue (`send` is given it, so the model's wait of its
  graphics queue for the compute flights and its mark for the compute queues are not needed), and the copy queue is
  the one `copy_queue` makes. The model's fence for the copy queue is `copy_queue::tiles_sent` (signalled on the host
  queue behind the mappings) and `copy_queue::behind_tiles` (the copy queue's wait for it before a copy into a piece),
  as the model's `geometry_tiles_sent` and `copies_behind_tiles`; the pieces call the second, a later step.
- `hostmem`: the model's, with: the pool names are the English fallbacks (our core has no translation table); the
  streamed textures' allocator heaps are counted as 0 (`crate::texheap`, the vendored D3D12 Memory Allocator; see step 4 below for where it stands);
  the kept mip textures' bytes are 0 until the mip handles are ported (the next step); the title's
  write-combined heap's part has the layer's on-demand figures under `LEONIDA_EVENT_MEMORY` (the layer's `wcdemand`,
  armed by the application's detours, see "Front-end calls wired" below) and says "committed whole" otherwise; the line now ends with the card budget's text
  (`cardmem::line`, see "Front-end calls wired" below). The account's other parts are as the model's.

### What the rest of the block rests on (ported since; what is still missing)

The model's gain is the RAM of textures the title loads whole (the textures its loader function for whole textures makes): their bytes go to the
card when the title places them and the pages that hold only such bytes are given back to the system
(`DiscardVirtualMemory`, `MEM_RESET` where it refuses). That is one design, not five independent modules; each
piece rests on the next:

1. The pages can be given back only if they are ordinary private memory. The model replaces the title's pager
   (its init, its two resource map entries, its span encoding, the read-back destination) with an
   arena of private memory published as both windows. Ported: "The streaming pager replaced by an arena" below
   (before it, ours left the pager to the title, which maps its pool's pages as sections of the runtime, `leonida-hle`
   `xmem`, and a discard on a section's view frees nothing).
2. A texture's bytes are on the card from the place only because the place constructor is replaced whole and hands the
   texture out under a handle (bit 62 of the address field, a generation and an index): the title's views and
   objects then name the handle, and the layer's descriptor, resource and list code resolves it to the host texture
   (`mips`, `texevents`, the application's mip front end and the build tables). Ported: "Texture block, steps 1b
   and 2", "step 3" and "step 2: the three replacements" below.
3. A buffer whose memory lies in the arena is served by pieces of the layer's own buffers at addresses the title
   never had (`pieces`, with the replacements of the buffer creation and lock). Ported with the same steps.

The pager, the handles and the pieces move together (the pager alone leaves the title's streamed buffers with no GPU
address, the handles alone leave the pages shared, and the discard without the handles reads zeros at the first draw
of every texture the title loaded), and they are placed together: `LEONIDA_EVENT_MEMORY=1` places the three or none
(`leonida-loader` `event_textures`), `LEONIDA_EVENT_PAGER=0` none.

- **In the tree (all behind `LEONIDA_EVENT_MEMORY`, nothing of it runs with the switch unset):** `crates/leonida-gpu`
  has `mips` (2,727 lines), `texevents` (4,930), `cardmem`, `texheap`, `pieces` (1,552), `slotfree`, `shows`,
  `titleviews`, `formatviews` and `wcdemand`, and in diagnostics builds `texlevels`, `nullviews` and `writers`
  (`lib.rs`; see "Texture block, steps 1b and 2"). The calls from `descriptor`, `descriptor::host`, `host`, `list`,
  `draw`, `shadow`, `resource` and `heapfeed` into the block are made ("Texture block, step 3 (end)"); the front ends
  are `apps/leonida` `event_pieces`, `event_mips`, `event_tables`, `event_detours` and `leonida-loader`
  `event_textures`, `event_pager`, and for the water's and the ocean's CPU reads of textures the card writes
  `event_copyback` (placed apart, all or none; without it `texback` serves those textures: "Readback objects" above).
  The pages are given back by `mips::given_up` (`DiscardVirtualMemory`, `MEM_RESET`
  where it refuses), and the bilan line says it ("Texture block, step 4").
- **`texheap` was decided:** the D3D12 Memory Allocator is vendored as it is (`crates/leonida-gpu/d3d12ma/`, with its
  licence and notices, `shim.cpp`, the four `d3d12ma_*` entry points) and built by `crates/leonida-gpu/build.rs`, which
  sets `cfg(d3d12ma)` when the C++ code compiles.
- **Our `texture.rs`** (6,103 lines against the model's 549) was matched for the calls `texevents` makes; the
  differences are listed in "Texture block, steps 1b and 2" (`HostTexture`'s `fed`/`feed`, no layout table).
- **Still missing:**
  - `writers` is ported, including its fault tables, its root-view binder table, `bufobj::Object::left_words`,
    `wcheap::lock_open_at`, `regions::base_of` and the guard faults of `watch`. The model's final ranges are not:
    a write there is told as inside an open lock or outside any, and `AT_FINAL`/`AT_OURS` stay zero (module header).
  - `titleviews` is in the build and not fed (the views of the title's physical pages stay `inplace`'s), and the
    model's calls from `watch` into the block are not made ("Texture block, step 3 (end)").
  - `planes` (the model's drawing of the title's display planes into the window's back buffer at a present) is not in
    the tree; it is the present path, not this block, and nothing of the block calls it.
  - The model's `By::Drain`, `stated_late` and their counts, `view_slot_freed`, `slotfree::frame_reset`,
    `shadow::Found` and the flag `fed` on `Shadow`: see the steps below, each with its reason.
  - No in-game gate yet for the block as a whole (300 s without device loss with `LEONIDA_EVENT_MEMORY=1`) before
    any merge to main.

## The streaming pager replaced by an arena (`leonida-gpu` `pager`, `event_bilan`; `leonida-loader` `event_pager`; `leonida-hle` `dstorage`, `xmem`)

Second step of the block, behind `LEONIDA_EVENT_MEMORY=1`. With the switch on, five entries of the title's streaming
pager are replaced whole (init, the two resource map entries, the span encoding and the read-back destination):
the windows A and B become one arena of private memory, committed where the title's pager mapped pool pages and
decommitted where it unmapped them, which is what lets later steps give pages back to the system (a discard of a view
of a section frees nothing). The allocator, its buddy blocks, small pages, budget counters and checks are the model's.
Where ours differs:

- **Placement.** The model's front end replaces the entries from its own hook module with its allocator in the same
  process; ours cannot (`leonida-loader` does not depend on `leonida-gpu`), so the loader holds the table and the
  replacements and reaches the arena and the allocator through a sink `leonida-hle` sets (`xmem::set_pager_sink`),
  the form of the other event hooks here. The sink is set after the image is loaded, so the replacements take it at
  their first call (the pager's init is first). The five entries are compared before the first is written; a mismatch
  leaves the title's pager and says so, a failure after the first write panics, as the model's.
- **The arena** is reserved by `XMemVirtualAlloc` with the title's own flags for its window range (from 4 GiB to
  2^40), so our regions and write watching see it as a plain reservation.
- **Storage reads in flight.** The model's storage queue keeps an index of the addresses its pending reads write;
  ours had none. `dstorage::destinations` is the model's index, added at the enqueue of a read that names an
  address, removed when the read finishes or its queue closes, and `dstorage::destination_in_flight` answers the
  allocator's question. Reads with a page list (the title's span encoding answers 0 now, so none comes) are not
  indexed.
- **The read-back destination** is the model's, with its branch for textures the card writes (a block of the
  layer's, `copyback::buffers::item_block`) taken only when the front end of the copies back is placed
  (`event_copyback::card_written`, see "The front end's replacements" under the readback objects): without it a texture
  the card writes reads the arena or the copy the title asks for, as before.
- **`LEONIDA_EVENT_STREAM_BUDGET_MB`** is the model's launch option that lowers the title's pool budget (and its ten
  category budgets in the same ratio), under our name. Unset, a card with 12 GiB of dedicated memory or less gets
  `pager::DEFAULT_BUDGET`, 2500 MB today (the title's pool is 6236 MB), and a larger card, or one whose memory is
  not known, the title's (`pager::default_budget`); the log line says "default for a card of N GB". The kept mip
  levels' ceiling sees the default as if it were asked for (`mips::kept_limit`). `0` (or any value that is not a
  positive number) keeps the title's on any card. Measured on an RTX 4070 Laptop 8 GB (08/12): 2500 MB with the
  raised ceiling gave 21.1 fps and 44 frames over 100 ms against 17 to 18.6 fps and 171 without; a third of the
  card's memory (about 2222 MB) gave stalls of 2.6 s, hence a fixed figure.
- **At the releases**: the pieces of buffers that lie in a freed block or slot run are released
  (`pieces::released`) and the texture events hear a GPU block unmapped (`texevents::unmapped`), as the model's. Not
  done: the end of ray-tracing structures named in a freed range (ours has no such registry in the pager's reach).
- **Storage reads into mip handles' buffers** (`dstorage`): a read asks `mips::destination` at its enqueue and keeps
  the answer with it to its end (`Read::into`, then `Job::into`); a read into a transient buffer is written there, a
  read aimed at a handle (or running past a buffer) is refused (`E_INVALIDARG`, as the model's), and `mips::landed`
  runs on the worker after the read and before the status entry after it is written. Dropping an unrun read (its queue
  closed) lets go of its hold. Differences, imposed by our storage module: ours serves page-list destinations (the
  model fails them), so those carry no destination and are written as before; and a read into title memory keeps our
  own opening and telling of the written range (`kernel_writing`, `title_memory_written` or `kernel_will_write`, the
  aliases), where the model has `kernel_write_begins`/`kernel_wrote`, which this layer does not have.
- **Final ranges.** The streamed placements and releases (`LEONIDA_STREAMED_FINALS`) are heard whenever the switch
  is on, as the model does (the arena's chunks are the ranges it keeps final).
- **The bilan line** (`event_bilan`): at most once a second, info level, with what is given back (nothing yet: no
  page is given up before the textures are on the card), the pages abandoned, the textures sent at the place (none
  yet) and the arena's committed bytes. The pager's own frame line is at debug level.
- **What to look at, for the tester**: the process's private memory against a run with `LEONIDA_EVENT_MEMORY=0`
  (the arena commits what is handed out, so memory should stay close; a gap would be the model's reads of
  decommitted pages failing, or the title's counters moving apart: the pager's line shows the title's pool count
  and the allocator's own); captures and the title's loading screens, where a block handed out wrongly would
  show first; and the log for "broken invariants", which says an allocator check refused something.

### Lint-only differences

Our clippy runs with `-D warnings`: `hostmem::Pool` carries `#[allow(clippy::enum_variant_names)]` (the variant
`AliasPool`), the pager's two remainders are `is_multiple_of`, `Destinations`' none, and `address_destination`
uses `then_some`. Nothing else changes in the code for them.

## Texture block, step 1: the leaf items the block's files call (`leonida-gpu` `host`, `descriptor`, `descriptor::stage`)

Additive, unused until the block is copied and wired; nothing changes with `LEONIDA_EVENT_MEMORY` unset, and no
existing fix (budget and eviction, alias pool, `LEONIDA_HEAP_TWIN`, the view finish guard, `LEONIDA_SCREEN_EARLY`,
`LEONIDA_COPY_RANGE_SEARCH`) is touched. Nothing here turns one off.

- `host`: `started`, `finished`, `frame_thread` with `on_frame_thread`, `CopyClass` (`Heap`, `Object`, `Pieces`; the
  model's `Taken` is not ported), `CopyUp`, `FastMap`/`FastSet`, `note_buffer` (the log line only; the model also notes
  the object's end for fault reports, which ours has none of). **`reap_now` drops at once**: the model hands a settled
  object to a reaper thread within a byte budget, ours has no such path for single objects.
- `descriptor::stage`: only `KeyHasher` (as the model's), `changed` and `left`. The model keeps a table of staged
  views by address; ours keeps none (a placed view's record names its shape and address by words), so both tell the
  next texture pass of the slots about a single address (`host::levels_changed`) and ignore longer ranges, which
  only the pieces of buffers name (host copies are looked up by address at every draw).
- `descriptor`: `mirror_now` is `mirror` (one way of making a slot); `view_slot_returning` is `view_slot_return`;
  `write_mip_view` writes the record and tells the table writes, without making the slot (the next drain does,
  `mirror_now`) and without the model's note of "the slot's own record"; `writing` tells the table writes on drop.
- `LEONIDA_EVENT_STREAM_BUDGET_MB` (the model's stream budget, `pager::lower_budget`) was already ported, identical
  when set; unset, ours defaults to 2500 MB on cards of 12 GiB or less (above).

### Not done, with what the first analysis missed

The block's own files were copied (kept out of the build, not committed) and 103 name errors counted; the 17-module
analysis listed only calls from the block into other modules. It missed calls the block needs that are not in the list
(`host::{started, finished, frame_thread, note_buffer}`, `Host::{read_now, format_casting}`, the pool-taking buffer
makers `upload_buffer`/`read_back_buffer`/`uav_buffer(pool, size)` which ours does not have, `descriptor::{stage,
writing}`, `resource::{evented, creation, addressed, shape, textures_at, lock_excluded, object_at}`, `queue::presented`
(diagnostics-only in ours), `wcheap::states`, `bufobj::{holding, rings, seen}`, `leonida_core::i18n`), and calls the
other way, from the title's creation and release paths in `resource` into the block (`object_created`, `object_made`,
`object_released`, `object_mapped`/`unmapped`, `mips::{is_handle, object_asked, arena_texture, object_gone}`,
`Backing::Handle`), which are the real integration. `writers` is ported too; its final-range states stay out, as its
module header says.

## Texture block, steps 1b and 2: the block's files in the build, not yet called (`leonida-gpu`)

The thirteen files are in the build (`mips`, `texevents`, `cardmem`, `texheap`, `pieces`, `slotfree`, `shows`,
`titleviews`, `formatviews`, `wcdemand` and, in diagnostics builds only, `texlevels`, `nullviews`, `writers`), and
nothing calls them yet (step 3): the build with `LEONIDA_EVENT_MEMORY` unset behaves as before, and no fix of the
VRAM line (budget and eviction, alias pool, `LEONIDA_HEAP_TWIN`, the view finish guard, `LEONIDA_SCREEN_EARLY`,
`LEONIDA_COPY_RANGE_SEARCH`, `LEONIDA_TEXTURE_BUDGET_MB`) is touched or turned off by anything here.

Where the files differ from the model, because our runtime is shaped otherwise:

- Names of the title's functions and of the other port are left out of every comment of the files: each is named
  by its role ("the video decoder's frame write-back", "the mip loader's job entry").
- `resource`: `Creation`, `creation`, `evented`, `addressed`, `shape`, `textures_at`, `AtAddress`, `object_at`,
  `ObjectAt`, `placed_*`, `host_copy_made` (is our `made_copy`), `host_copy_stated`, `follow_locks`,
  `lock_excluded`, `describe_at`, `host_copy_fed`. `Hosted` has two fields more, `evented` and `locked`. Its
  `host_written` flag is the model's, but only the read Map's checks load it (`resource::host_wrote`, from
  `copyback::mapped` and `buffers::card_written`). Ours keeps its set of the textures the host wrote
  (`texture::HOST_WRITTEN`) beside the flag, and the other readers read the set (`texture::host_wrote`, which in the
  model loads the flag): the uploads from title memory (`upload_from`, `host_write_listed`, under the lock a release
  takes too, by address once the resource is gone), the texture block's readers in `texevents` (an object's Unmap,
  its creation, a made copy's feed), the idle release in `resource`, the title's bytes put under a partial copy in
  `list` (`LEONIDA_COPY_OVER_TITLE`) and two diagnostics texts. The flag and the set differ for an object at a
  handle: the flag is set at its creation, the set never holds it.
  **`creation` has no handle case yet** (`Backing::Handle` comes with the loader's front-end, step 3), and the table
  `ADDRESSED` that `textures_at` and `object_at` read is not filled yet (`create_at_address` fills it in step 3), so
  both answer "none" until then. `placed_host_desc` goes through our `host_form`; `placed_host_texture` cuts the
  texture from the texture heap (see "Texture block: the texture heap and the card's budget" below). Our host copy is moved by legacy states, not layouts, so the one log line that named "host layouts"
  names the host copy's state.
- `HostTexture`: `fed`/`feed` (the model's), `note_list_write`/`take_list_write` (diagnostics). The model's
  `layouts` and `stated` are not ported (ours has no layout table).
- `Shadow::of_pieces` is the model's `Shadow::pieces` (the name is taken by the compare's own method here). As the
  model's, it sets `owned` with `pieces` (memory the GPU owns: nothing is copied into it, put back from it or compared),
  and `Drop` returns at once for it (never counted). Before, ours set `pieces` alone: a buffer of pieces has no host
  copy (`data` is null), and a refresh that did not go through `Shadow::refresh` (the heap pass aside,
  `HostList::refreshes_coming`, puts its refreshes among a list's steps directly) reached `Shadow::update`, which
  copied the range whole into the null pointer (a crash in game at a write to address 0; test
  `a_buffer_of_pieces_is_never_copied_into`); its drop also took counts it never added.
- `Host::{upload_buffer_in, read_back_buffer_in, uav_buffer_in}` take the model's `Pool` and drop it: our buffers
  are those of `upload_buffer`, `read_back_buffer` and `uav_buffer` (no pool is counted apart, no piece of a heap of
  ours, `crate::heaps`, serves them), and ours keep their signatures. The files call the `_in` names.
- `Host::read_now` makes its own allocator and list (ours has no `own_pair`) and signals the host's one queue
  (`card_sent` takes no queue here). `Host::format_casting` is the model's.
- `host::read_title` is `read_into` (ours does not count the reads inside buffers the GPU owns).
- `host::watch_shown` does nothing: ours has no private data on the host's objects (no `Gone`), so `shows` keeps
  its record and never tells a destroyed object's end (diagnostics only).
- `finals::Class` has the model's two values, but every final range of ours is a streamed chunk, so
  `finals::in_class(Class::WcHeap, _)` is false. `regions::is_wc_heap` is the model's; `regions::base_of` is not
  ported (nothing in the files asks it; ours keeps no table of reservations).
- `titleviews` is the model's table of the title's views of its physical pages and stands beside our `inplace` (both
  keep views; `title_memory_view` is still `inplace`'s). It is not fed yet: step 3 decides which of the two the
  runtime tells with `LEONIDA_EVENT_MEMORY`, and does not touch `inplace` with it off. Its call into the write
  watch is ours (`views_mapped(section, offset, len)`).
- `descriptor::host::buffer_null` (the whys of a null buffer view) is the model's numbers, only read by
  `nullviews`; `descriptor::waits`, `descriptor::{MAKINGS, COPY_AT_STATEMENT}` (diagnostics) are the model's;
  `queue::presented` is no longer diagnostics-only.
- The model's text for the texture detail's status line goes through our menu's table (English text as the key,
  `leonida_menu::i18n::tr`), with the four translations of the model's catalog added to it.
- The model's two calls from the block into the ray-tracing side (`window_opened`, `released`) are not in the files
  (the copy left them out): nothing replaces them, ours has no `rt`.
- `texheap`'s four `d3d12ma_*` entry points are declared only with `cfg(d3d12ma)`, which `build.rs` sets when the
  vendored allocator compiles; without it they are stand-ins that refuse (the making answers `E_NOTIMPL`, so
  `allocator` keeps none and `texture`, `bytes` and `blocks` answer `None`), and a build with no C++ compiler links,
  with the texture heap off. The model's `build.rs` compiles the allocator with `cc`'s `compile`, which stops the
  build without a C++ compiler.
- Four lints of our configuration were met in the copied code and fixed as the lint asks (`contains_key` then
  `insert`, a collapsible `if`, `is_multiple_of`, `sort_by_key`): same behaviour.

The pager is placed with the pieces' and the mips' front ends (the next section): `LEONIDA_EVENT_PAGER=0` places none of the three.

## Texture block, step 3 (first part): creation and release calls, the sends, the freed view slots (`leonida-gpu` `resource`, `host/texsend`, `view_slot_return`, `descriptor`; `leonida-loader` `view_slot_return`)

All behind `LEONIDA_EVENT_MEMORY`; with it unset nothing here runs (`event_memory::on()` is tested at each call), and no
fix of the VRAM line (budget and eviction, alias pool, `LEONIDA_HEAP_TWIN`, the view finish guard,
`LEONIDA_SCREEN_EARLY`, `LEONIDA_COPY_RANGE_SEARCH`, `LEONIDA_TEXTURE_BUDGET_MB`) is touched. With the switch on, two of
the title's behaviours change: the title's free of a view slot is held back from its pool (below), and the texture
objects the title creates are told to `texevents` (the host copy of one it fills is then fed from its events).

- `resource`: `Backing::Handle`, `at_handle` (the object at a loaded handle), `create_at_address` fills `ADDRESSED`, tells
  `mips::arena_texture`, and every texture creation (committed, placed, at an address) calls `texevents::object_created`;
  `Drop` calls `object_released` and `mips::object_gone`; `map`/`unmap` call `object_mapped`/`object_unmapped`.
  The buffer-side calls of the model's `resource` (`pieces::holds`, `pieces::readable` at a map) are not made: they come
  with the pieces' front end.
- A **loaded handle's object is an ordinary resource of ours** with a host copy that is the handle's own texture
  (`HostTexture::at_handle`, `rest`): ours moves a texture by the states its uses need (legacy states, no layouts), so
  the title's barriers on it are translated as for any texture. The model passes none to it. A list moves it for each
  use and back to its resting state before it closes, as the model's (`HostList::own_use`, `own_back`), so `mips`' and
  `texevents`' drains find it resting (see "The copy queue's sends as the model's"). It is in no table of textures the host fills (`textures()`, `copied()`): no sweep or idle release takes it.
- `host/texsend.rs` is the model's `small_and_heap_send`, `texture_send`, `texture_drain` and `mips_send`, on the
  model's path: the pieces' bytes go to the copy queue with the other classes' copies (`copy_queue::send`, after
  `copy_queue::behind_tiles` and the tile mappings' send; the host queue goes behind them by the submission's own
  `copy_queue::signal`/`behind`, as the model's `behind_copies`); the mip handles' copies and the texture events' uploads are each a submission of its own, an
  `ExecuteCommandLists` call made at once on the host queue (the model's graphics queue), in the model's order (mips,
  then the drain, then the slots' flips), ahead of the submission's lists and not among them. An earlier version put them
  in lists at the head of the submission's own call: that is the difference that cost 45 % of the frame rate, and it is
  gone. The model sends the textures' uploads on its graphics queue, not on the copy queue (their copies move
  textures between states, which a copy queue cannot do); only the pieces' buffer bytes use the copy queue.
  Differences: The model's `graphics_send` (an order behind its
  compute flights: ours has no compute queue), `sends_signal`, `cardzones`/`submitzones` markers, `keep_small` (the
  recorders are reused once the submission has finished) are left out; `card_sent` is called after each send as the
  model does. `object_send` (the video planes' uploads) is in, and fed by the video write-back hook (below).
- `slotfree` against ours `view_slot_return`: with the switch on, the loader's detour of the title's view slot free is
  placed whatever `LEONIDA_VIEW_SLOT_RETURN` says, tells `view_slot_return::freed`, which calls
  `texevents::slot_freed` and `slotfree::defer`, and does **not** run the title's function (the layer calls it, `slotfree::placed`,
  when no list can name the slot). With the switch off the loader and `view_slot_return` are as they were. Not
  ported: `view_slot_freed` (the model tells the host heap that a slot holding a buffer view changed: ours has no
  such set, the record reads as no view at the next ask), `slotfree::frame_reset` (diagnostics only; ours has no
  frame-reset hook).
- `descriptor::{unmake_shown, remake}` and `HostHeap::{unmake_shown, remake}` (the model's `By` is not needed: ours has
  one way of making a slot).
- Not done yet in this part: the loader's installation (pieces, pager, mips, in this order, all or none), the front ends,
  the calls from `descriptor`, `draw`, `list`, `watch`, `shadow` and `bufobj` into the block (the model has 79 in
  `descriptor/host`, 29 in `draw`, 19 in `descriptor`, 13 in `watch`, 11 in `bufobj`, 9 in `shadow`), and the `Shadow`
  flags `owned`/`taken`. Until they are, nothing creates a handle, so the object at a handle and the sends have nothing to do.

## Texture block, step 3 (end): the calls into the block from the layer, behind `LEONIDA_EVENT_MEMORY` (`leonida-gpu` `descriptor`, `descriptor::host`, `host`, `list`, `draw`, `shadow`, `resource`, `heapfeed`)

Every call tests `crate::event_memory::on()` first; with the switch unset nothing here runs and no fix of the VRAM line
(budget and eviction, alias pool, `LEONIDA_HEAP_TWIN`, the view finish guard, `LEONIDA_SCREEN_EARLY`,
`LEONIDA_COPY_RANGE_SEARCH`, `LEONIDA_TEXTURE_BUDGET_MB`) is touched or replaced. With it on, one old path is skipped on purpose:
`descriptor::host::placed_texture` answers none for a view the registry takes (`texevents::takes`), as the model's does,
so the texture the title placed in memory is never also made as a host texture of the old kind (`resource::texture_at`).

- `descriptor` `create_placed_srv`: a mip handle where the address was goes to `mips::view_of`; a view the registry takes is
  told (`texevents::placed`) and written as the slot's own record (`event_record`: `slot_writing`, the record, `slot_written`,
  under the slot's lock, `HostHeap::apart`) and its slot is made at the next drain; any other view tells `texevents::left`.
  The model's record kind for a mip handle's view (a handle's bits in a placed view's record) is not made: a handle's view is a
  table entry of the views here (`words_for`), which costs a table slot per distinct handle view.
- `descriptor::host::mirror`: the model's judgement of a slot by its record (`freed_held`, `hold` with `Keep` and `Make`,
  `not_shown`/`not_held`, `record_as_made`, `unshown`, `slot_made`), the view of a registry texture made from what `hold` found
  (`make_event_found`, the model's), `REMADE_AWAY` for a slot made again that shows what its record no longer names.
  Ours keeps its own flow around it (the quick path, the kept-view and show-later paths for views of the old kind, the stale
  list of `note_buffer`); the hold is decided before `note_buffer`, as the model's `Keep` returns before it. `remake` sets
  `REMADE_AWAY` (not 0) for a slot that shows something. The quick path is not changed: a slot under a hold has its quick key at 0.
- `host`: `defer_fill` reads a piece's system copy (`pieces::readable`, reader `Fill`); `copy_mapped` refuses a title copy
  to or from a piece's address (`pieces::refused`). `list::defer_write` refuses a write at a piece's address. `resource::map`
  of a buffer at a piece's address returns its system copy (reader `Map`). `heapfeed::layer_wrote` (our one point for the
  layer's own writes into title memory: the model tells this from `watch::our_write`) tells `texevents::ours`.
- `shadow`: `lookup` answers a piece's address with `pieces::answer`; `Shadow::refresh` of a buffer of pieces only keeps its card
  buffer for the list (the model's `owned_use`: `HostList::keep_once`), and `gpu_writes` of one counts the write
  (`pieces::gpu_written`) and returns before every path that reads title memory. (`owned` is set on a buffer of
  pieces since, see `Shadow::of_pieces` above.) The `taken` flag came with the taken buffers (see "Buffer objects"
  above) and the `fed` flag with `Shadow::fed_copy` (see "The copy queue's sends as the model's"); `uploaded` does not
  exist here: a buffer object's copy is the placed shape of `objfeed`.
- `draw`: a table's constant view inside a piece is a constant view of the piece's own buffer where its address is on 256
  bytes, else its system copy is read into the list's scratch memory where no program was declared to write the piece
  (`pieces::readable_unwritten`, reader `Constants`), else the slot is null; the rectangles' expansion reads a piece's system
  copy through the kernel and zeroes the vertices where it is gone (`pieces::rects_gone`). The model's `piece_constants`
  and `table_constants` are one function with the card path of memory the GPU owns: ours has only the first two cases.
- Not done: `titleviews` stays unfed (the views of the title's physical pages are `inplace`'s here, as before; no consumer of
  the block reads `titleviews`); the model's calls from `watch` into it are not made. The ray-tracing readers of a piece's bytes (the vertex
  header and the packed indices, readers `Header` and `PackedIndices`): `hwrt` reads at an address it is given, which for a
  piece's address is not readable and answers none (no geometry for that buffer, no fault). The diagnostics-only calls
  (`nullviews`, `writers`, `texlevels::bind`, `shows::stale_any`) are made where the model makes them in descriptor/host
  only as `shows::wrote` for the slots the registry makes; the other `shows::wrote` sites and the `nullviews` notes are not.
- `host/texsend.rs` sends on the model's path (above). The copies of a piece wait behind the tile mappings
  (`copy_queue::behind_tiles`, now counted by `pieces::copies_waited`).

## Texture block, step 2: the three replacements in the loader and the application (`leonida-loader` `event_textures`, `event_pager`, `wcheap_events`, `rootsize_events`; `apps/leonida` `event_pieces`, `event_mips`, `event_tables`; `leonida-hle` `xmem`)

With `LEONIDA_EVENT_MEMORY=1` the title's pieces functions, streaming pager and mip functions are replaced together or not
at all, in the model's order (pieces, pager, mips; the streamed final ranges' detours after). `LEONIDA_EVENT_PAGER=0`
places none of the three and the pager is no longer off by default; `LEONIDA_EVENT_MEMORY` unset places nothing.

- Where the code lives. The two front ends call the layer, which the loader does not know, so they are in the application
  (`event_pieces`: six functions and thirteen loads; `event_mips`: fifteen functions, eight CPU sampler view fills and two
  call sites) with the build's tables (`event_tables`, 1.0.2.1 only: ours has no `hooks` table crate, the loader's own
  tables are inline). The loader's `event_textures` takes them with `set_front` before the image is loaded, compares every
  entry of the two and of the pager (`Front::check`, `event_pager::postable`) and writes nothing unless all match; a front
  end that is missing, a build that is not 1.0.2.1 or an entry that differs leaves all three to the title and says so in a line at
  the info level. The model checks the pieces' and the mips' tables at their own install and the pager's at its own; here one
  decision covers the three, since the pager's own placement is at the image's load, before the application's hooks.
- Replaced whole, as the model's: the title's creation of a buffer and its lock (the pieces), the two root view setters
  (the pieces). Ours also detours those four entries for the buffer objects (`wcheap_events`) and the root sizes
  (`rootsize_events`); with the three placed those four detours are not placed and the replacements tell the same
  events themselves (`wcheap_events::told_*`, `event_rootsize::learned` and `hooked`). The model's front end keeps flags
  for whether its heap events are hooked; here the events go through the buffer objects' sink, which tells nothing until
  every other detour is in.
- The pager's init reserves a second range of the same size for the pieces' addresses (model: same call), through two
  entries added to `event_pager::Sink` (`open_pieces`, `pieces_not_reserved`), given by `leonida-hle`.
- The model's `rootsize::hooked`/`learned` is `event_rootsize` here (the fed heap's root sizes).
- Names: every function or global of the title that the model's comments named is named by its role; the commented
  addresses and the disassembly labels are left out; the function names of its log lines are roles. The model's front end for
  the pieces reads a buffer's memory field at +0x18 and writes the GPU address at +0x38, as it does (offsets of the title's
  own objects, not names).
- Four lints of our configuration were met in the copied code and fixed as the lint asks (collapsible `if` twice, a
  checked division, `std::ptr::eq`): same behaviour.
- Not copied: the model's `crate::hooks::{resource_at, lock_at}` are the buffer objects' own (`wcheap_events`, now `pub`);
  the model's title TLS block reader is `title_tls_block` in `event_mips`, from `leonida_loader::title_tls_index`.

## Texture block, step 4: the line (`leonida-gpu` `event_bilan`, `mips`, `hostmem`)

`event_bilan::line`, at most once a second at the info level with `LEONIDA_EVENT_MEMORY`, now also says the card's memory of
the blocks: the streamed textures' pool (the host textures' heaps with their free part, `hostmem` account) with the kept mip
textures among them, and the pieces' buffers. Its other figures are fed from the block: the megabytes given back and the
pages given up (`mips::given_up`, which also tells the bilan), and the textures sent at the place (`mips::hand_out_loaded`).
The `hostmem` account's two figures that were 0 for lack of the allocator's counts (`texheap::bytes`, the kept mip textures'
bytes) are read now; without `LEONIDA_EVENT_MEMORY` neither exists, so the account reads as before.

## Texture block, review fixes: what is the model's and what differs

- A failure after the comparison panics, as the model's does. `event_pieces::place` (a load not rewritten, a function not
  replaced) and `event_mips::place` (a call site not changed, a function not replaced) panic where the model's `pieces.rs`
  and `mips.rs` panic, with the same lines: identical to the model. The reason is the model's: every entry was compared
  with the title's bytes before the first write, so a write that then fails means a page that cannot be written, and
  going on would leave the three replacements half placed (a handle reaching title code that takes it for an address);
  nothing is lost by stopping, since no title code has run yet.
- `REMADE_AWAY` is the model's value, `u32::MAX as u64` (generation 0, which no record of a table entry carries and
  no record of another kind can). Ours had `u64::MAX` and nothing needed it; the guards that skip it before reading a
  view at `shown` are kept.
- The condition that keeps a slot shown for a record that names another texture is `shown == REMADE_AWAY` only: the
  other half, `shown != 0 && shown == key`, could not be true there (the making is inside `shown != key`). The model keeps
  the slot by `again && prev_made == key`, a different shape of the same decision (ours has no `again`).
- `By::Drain` is ported (`descriptor::host::By`: `Write`, `Draw`, `Drain`; `HostHeap::mirror_by`, which `mirror` calls with
  `Draw` or `Write`; `descriptor::mirror_now` and `remake`, which the drain's callers make by `Drain`), with `stated_late`
  (`descriptor::STATED_LATE`, taken first by `make_waiting`) and the counts `COPY_AT_WRITE` / `COPY_LEFT_BY_DRAIN`
  (diagnostics). A texture the title fills and has stated written no longer waits when its slot is made at the title's
  write: its copy is made there, and left to the next submission inside a drain, as the model's. Where ours differs:
  the model's `mirror_by` is called by the model's `mirror` of its own heap; ours is `HostHeap::mirror_by` under our
  `mirror(index, handle, for_draw)`, the callers that pass `for_draw` unchanged; the report line of `MAKINGS`
  (`makings_line`) is not ported (the counts are).
- The thread-local notes of the block (`mips` `NOTES`, `ARENA_NOTES`, `texevents` read buffer, `nullviews`' stage) are
  tables under a lock indexed by the thread's id, because a `thread_local` with a destructor is a measured runtime trap
  (the loader's thread-exit callback takes the shared CRT's only slot, the title then aborts with 0xC0000409 before its
  first frame); AGENTS.md forbids it in the runtime. The model has plain `thread_local!` for these. Same behaviour:
  a thread's notes are taken when its place ends; the read buffer is taken out for a read and put back.
- The alias pool's sharing by the card's budget (`cardmem::share_pool`) has no caller yet and runs only
  with `LEONIDA_EVENT_MEMORY` (`may_place` has its callers since: "Texture block: the texture heap and the card's
  budget" below). The model reads its own switch for it; ours is `LEONIDA_EVENT_POOL_SHARE=1` or `0`, as
  `LEONIDA_ALIAS_SHARE` already means the experimental sharing of `poolshare` and keeps that meaning.
- `view_slot_return::freed` says once, at the warn level, that slots are deferred while the push of the title's pool
  (`slotfree`) is not placed: they stay held back. Not in the model.

## Texture block: the texture heap and the card's budget (`leonida-gpu` `resource`, `texheap`, `cardmem`, `shadow`, `mips`)

Until this step nothing called `texheap::texture`: the host textures of the textures the title places
(`texevents::Hosted::texture`, `resource::placed_host_texture`) were made as the title's own textures are (a block of
`crate::pool` or a committed texture), so the allocator was never made and `texheap::bytes` always answered none. With
that, the budget's look counted no heaps, `cardmem::may_grow` was never asked, `mips` `Store::trim` returned before its
reserve (`let Some([heaps, taken]) = crate::texheap::bytes() else { return }`) and dropped kept textures only when the
system reported no budget, and the account's streamed pool read 0 (the figures "read now" in step 4 above stayed 0).

- `resource::placed_host_texture` is the model's `host_texture` for a texture with no title object: the host's form of
  the description (`host_form`, which counts the depth targets that lose their unordered access, as the model's
  `host_desc` there), the copy destination state made legal for its flags, `texheap::texture` (whose `may_grow` lets a
  heap be made while the card's use with it stays at or under the target, and past it places the texture in the free
  space of the heaps there are, a heap made all the same where none has room, counted), the texture named. So the
  card's budget sees these textures, `Store::trim` holds the heaps' free space at the reserve by dropping kept textures,
  least recently kept first, and the account and the budget's line count the heaps.
- `cardmem::may_place` (four fifths of the budget, the launch's where it is lower, counting what it allowed since the
  frame's look) is asked where the model asks it, before a copy of title memory goes to the card's memory: the copies
  of title buffers (`shadow::card_room_for`, the model's `card_for`) and windows in card memory the CPU maps
  (`window_mapped_for`, the model's); and also for ours' windows with a side in the card's memory
  (`window_room_for`, `LEONIDA_CARD_WINDOWS_MB`), which the model does not have: it puts windows on the card only
  mapped. The cards' own figures (`card_room_for`'s 80 or 97 hundredths of the system's budget, the windows' lines)
  are asked first and still decide alone without `LEONIDA_EVENT_MEMORY`: `may_place` says yes at once then (its
  guard, there before this step). With the switch, a copy goes to the card only if both allow it. A title buffer's
  copy the layer's budget turns down is counted and said as the others (`CARD_REFUSED`, which gives up the room the
  texture queue kept for it), its line naming the layer's budget.
- Differences, imposed:
  - Where the allocator is not there (`texheap::present`: a build without `cfg(d3d12ma)`, or an allocator the host
    refused), `placed_host_texture` makes the texture as before (`host_texture`). The model's build stops without the
    C++ compiler and makes no such texture without its allocator; ours builds without it (`build.rs`) and would then
    have no texture for any placed view.
  - The model also notes the texture for its reports of host objects (`host::note_texture`); ours has none (`host`
    has no `Gone`, the private data by which the model reports a destroyed object, as for `watch_shown` above).
  - Each heap placed textures are cut from is waited for until it is mapped into the card's address space before a
    texture in it is handed out (`texheap::mapped_once` calls `host::mapped`, as ours' blocks and committed textures
    did on the old path; `LEONIDA_WAIT_RESIDENT=0`: not). The model does not wait. Ours' runtime has to: lists sent
    before a heap is made read our view heaps as they are, so a slot made with a texture in the new heap is a page
    fault for them until the heap is mapped (the device losses that `host::wait_resident` tells of). The decision is
    the heap's own: the allocator shim also gives the heap a texture is placed in (`d3d12ma_texture`'s `heap`, an out
    parameter of ours), and a heap with no mark of ours (its private data, a GUID) is waited for, then marked. So the
    first placement in a heap waits, on whatever thread, and later ones do not; a heap made at the address of one
    given back is a new object with no mark. A first version counted the heaps' bytes across a making and missed two
    cases: a texture another thread placed in the new heap before its maker waited (the bytes had grown already for
    it), and a heap given back between the two reads, which hid the growth. A texture whose heap's wait fails is let
    go before the budget's counts and the made memory's note count it.
  - Where there is no allocator, the line says the textures are made as the title's own are (info for a build
    without it, warn where the host refused it): the model's line said none is made, which is its behaviour.
- Tests: `resource` `a_placed_texture_is_cut_from_the_texture_heap` (on the card the test's host takes; red before:
  `texheap::bytes` none; it also compares the made description with `placed_host_desc`, the invariant `texevents`
  counts as made unlike), `a_texture_in_a_new_heap_is_handed_out_once_the_heap_is_mapped` (red before the wait),
  `a_texture_in_a_heap_waited_for_already_is_handed_out_with_no_wait` (a guard; these three hold one test mutex, as
  they read the allocator's counts for the whole process), `texheap` `a_heap_is_waited_for_once_until_it_is_mapped`
  (red with a stub that did not wait), `a_heap_whose_wait_failed_is_not_marked_and_is_waited_for_again` (a wait made
  to fail in the test; red against a version that marks the heap before its wait),
  `the_line_without_an_allocator_says_the_textures_are_made_as_before`,
  `shadow` `a_card_copy_asks_the_layers_budget_with_event_memory_only` (red before: the copy
  was made past four fifths of the layer's budget), `cardmem` `tests` (the target, the reserve and the two words, as
  `Figures::grows_within` and `places_within`; characterization, the code was the model's already) and `mips`
  `store_tests` (the reserve's drops and no figures, through `Store::trim_by`, which takes the frame and the three
  readings `trim` makes; characterization).
- With `LEONIDA_EVENT_MEMORY` unset nothing changes: `placed_host_texture` has no caller outside the block, the
  allocator is never made (so `texheap::bytes`, the account and the budget's look read as before), and `may_place`
  says yes before reading anything.
- Not done, on purpose: a texture the host had no memory for is not asked for again. `texevents::Hosted::texture`
  keeps the failed making as the model's does (`made: OnceLock<Option<..>>`, "has none at any later ask"), and ours'
  wait-and-ask-again of the title's own textures (`resource` `NoTexture::ForNow`, `NO_ROOM_AGAIN_MS`) is not carried
  over to it. The model answers the case by room, not by asking again: the heap's allocator makes a heap all the same
  where no heap has room, and the kept textures are dropped for the reserve. A making asked again later would also
  find what the failure dropped gone: the texture thread settles the read as none and takes the entry out of the
  registry (`texevents` `Late`; the title's next placement at the address is a new entry, made again from the
  start, which is the model's way of asking again), and the mip handles' drain skips the uploads and copies of a
  texture it could not make (`host::texsend` `mips_send`), so a texture made at a later ask would show what its heap
  piece held before for the levels whose uploads were skipped.

## Texture block: the kept mip store's ceiling (`leonida-gpu` `mips`), from two later commits of the model

Not in the model's commit the rest of this page follows: its kept-mip cap came in a later commit (an opt-in variable),
and a commit after that made a ceiling apply by default; this port is the second's code, in a commit of its own so
that it can be kept or dropped apart from the rest. The kept store dropped textures only while the heaps' free space
was under what the card's budget asks, and that free space counts every heap's holes, which a texture of another size
may not fit: the store reached 5.8 GB on a 24 GB card and about 4 GB on an 8 GB one.

- `Store::trim` holds the kept side under a ceiling, least recently kept dropped first (`trim_to_limit`):
  `kept_limit`, one twenty-fourth of the card's target between 128 and 512 MiB (320 MiB for a budget of 8 GiB, 512 MiB
  on a 24 GB card), or `LEONIDA_KEPT_MIPS_MB` (MiB, read once; `0` keeps nothing; not a number: the default). The
  figures are still asked once a frame; the ceiling found then holds at every keep of that frame. With no figures
  nothing is kept, as before. The reserve is held after the ceiling, as before; the use and the reserve are added with
  saturation, and the dropped bytes that may not be gone yet are aged before the figures are read.
- Differences: the variable's name (ours' prefix); the module comment's "The limit" says the ceiling (the model's
  did not change it).
- Tests: `mips` `kept_cap_tests` (the model's two) and `store_tests`' two on the ceiling, red before.

## The one Shadow, step 2: `holding_span`, `Kept`, `Plan`, `Seen`, `copy_holding` (`leonida-gpu` `shadow`, `heapfeed`)

- `holding_span`, `Kept` (and its `KEPT` of 4), `Plan`, `Seen` and `copy_holding` are the model's, in `shadow::lookup` (our `planned`
  and the kept answer ahead of `FOUND`) and `heapfeed` (`FED`, set when the fed heap's copy is made, as the model's `OnceLock`).
  Closed: the fed heap's copy is made with no lock of the table held (before, `fed_for` ran under the table's write lock, which
  every recording thread's find waits for), and the table is read, not written, for the answers of every ask after the first.
- Where ours differs, and why:
  - `Kept` is a table under a lock by `host::thread_id()` (16 tables, a thread takes the one of its id; at most 16 threads each;
    the oldest ids go) and not a `thread_local` with a destructor, because a `thread_local` with a destructor is a
    measured runtime trap (the loader's thread-exit callback takes the shared CRT's only slot, the title then aborts
    with 0xC0000409 before its first frame); AGENTS.md forbids it in the runtime. The model's answer is an
    `Rc<Arc<Shadow>>` counted on its thread alone (`Found::Kept`); a table under a lock holds an `Arc` (an `Rc` is not
    `Send`), so the answer takes the copy's own count, as `Found::Shared` does in the model, and `find` keeps returning
    `Arc<Shadow>`: ours has no `Found`. The saving the model's `Rc` makes (no write to the line of the copy's count) is
    not made; the saving of the table's lock is.
  - `OPENED` of the model is `BUFFERS_CHANGED` here, which our `buffers()` (the write lock) already counts.
  - Our write lock is `buffers()` and our read lock `buffers_read()`; the model's are `buffers_mut()` and `buffers()`. Not
    renamed: every other caller of ours uses these names.
  - Our old `Plan` (the stale-pages plan of `CopiedState`) is `StalePlan` now: the name was taken.
  - `Plan` has `Owned`, `Fed` and `Mirrored` only: ours has no buffer objects (`Uploaded`), no `first_sends`, `no_upload`
    nor `owned_upload_held`. A taken buffer's bytes go up with `objfeed::owned_up` under the write lock, as before.
  - `Mirrored` copies are still made under the write lock, as before: their making (`note_carded`, the elision book in
    `shadow/elide`) is registered in the same place as the table's entry, and a copy made and let go would run
    `elide_gone` for a copy `elide::made` never saw. (`LEONIDA_SHADOW_MAKE_UNLOCKED=1` makes them with no lock held, see
    "Mirrored copies made with no lock of the table held".)
  - `Plan::Fed` is decided by `event_memory::on()` and the answer of `heapfeed::fed_for` (which refuses a buffer outside the
    fed part) and not by `feeding`/`heap_buffer` under the read lock: our `fed_for` makes its own decisions (`PART`, `beside`).
    Where it answers `None` the copy is the mirrored one.
  - The model's span-keeping answers only the fed heap (`entry.object.is_none() && shadow.fed`): ours reads `shadow.fed`
    alone (our table's entries have no buffer object). Before `fed` existed here, the answer was the fed copy of
    `heapfeed::copy_holding` (`Arc::ptr_eq`), which now has no caller until the model's in `descriptor::host` and `draw`
    are ported.
  - The comments' addresses of the title's functions (in `view_extent`) are not copied, and `view_extent` and the callers
    of `copy_holding` and of `fed_copy`'s grids (`Lines`, `on_element`) in `descriptor::host` and `draw` are not ported yet.
- Not closed: `Found`. (`fed_copy` with `Lines`, `on_element` and the flag `fed` on `Shadow` are in, see "The copy queue's
  sends as the model's".)
- Closed: `copy_queue::behind` keeps the value waited for by host queue, as the model's `copy_waited` (`behind_copies`), so
  a second host queue is made to wait too. Ours numbers no queues: each queue is held in the table with its value (a
  clone of it, so that its address is not given to another queue while its value is kept). The model's
  `behind_copies` also signals the fence; ours signals under the submission lock (`signal`) and waits on the thread
  that sends the lists (forced, see the copy queue above).
- Texture block, review fixes (B): `texevents::READ` keeps at most 64 buffers (`READ_MOST`: the table was never let go of a
  thread that ended); the child process of `event_textures::tests` is checked to have run 1 test.
- Closed: the fallbacks without the copy queue (`heapfeed::record`, the rest of `objfeed::send`, `texsend::pieces_send` without the
  queue) and the switch `LEONIDA_EVENT_COPY_QUEUE` are removed, as the model has none: the copy queue always carries the copies.
  Where it cannot be made (`copy_queue::queue`), the copies do not go up and it is said once; to diagnose, turn off
  `LEONIDA_EVENT_MEMORY` altogether, which brings the old path back. `copy_queue::available` and `wanted` went with them;
  `heapfeed::send` and `objfeed::send` are now the model's `take_for_send` (see "The copy queue's sends as the model's"). The
  host-queue upload of readback objects (`objfeed::record` for `graphics` copies) is now sent apart, UAV barrier first and no
  transition, as the model's (see "Readback objects").
- Audit of the maintainer (in this order; the first three done, see "The copy queue's sends as the model's"):
  `objfeed` readback uploads in a send of their own; `make_card`, one heap
  per object, for the model's `owned_title_buffer` copies; `AWAY`/`rest_send` for the model's `own_use`/`own_back` in the
  list before it closes; `retire((buffers, textures))` in `texsend` for the buffers alone; the pager's hooks
  (`pieces::released`, `texevents::unmapped`), `watch::our_write` at the landing of readbacks, `object_send`, `take_open_uses`.
- Levers of the copy volume, against the model: `behind_copies` is `copy_queue::signal` + `behind` (the value waited for
  by queue, as the model's); `copy_runs`/`copy_runs_core`/`Spans` is `copy_queue::runs` (present); one list and one signal per
  submission is `copy_queue::send` + `signal` (present); `small_and_heap_send` (one `copy_send_refs` for heap, objects,
  taken and pieces) is present (`Host::small_and_heap_send`); heapfeed `written`/`outside`/`cards_own` are present and as the model's.
  `heap_feed.rs` (`LEONIDA_HEAP_FEED`, own ring and drain thread, `u64` ranges) duplicates `heapfeed.rs` in `cards_own`,
  `written`, `flipped` and the ranges' helpers (`less`, `sorted_joined` for `outside`); `heapfeed.rs` is the closer to the
  model's `heapfeed.rs` (same signatures, same `Event`, same `outside`).

## The copy queue's sends as the model's (`leonida-gpu` `host::texsend`, `copy_queue`, `objfeed`, `heapfeed`, `host`)

- **One send a submission** (the model's `small_and_heap_send` into `copy_send_refs`, its default path,
  with its copy-batching switch on): `Host::small_and_heap_send` takes the pieces' copies (`pieces::take`), the buffer objects'
  and taken buffers' (`objfeed::take_for_send`) and the fed heap's (`heapfeed::take_for_send`), and sends them in one
  `copy_queue::send` with no COM clone per copy (`host::CopyRef`, `texsend::copies_send`), from the model's place in
  `Host::submit_for`: after the preparation that can still queue copies (the deferred steps' CPU copies of title
  memory and the settle's copies back, `heapfeed::layer_wrote`; the snapshots) and after the wait for the submissions
  before, just before the tile mappings' send, with the open uses just before it, as the model's (test
  `the_copies_go_after_the_preparation_that_queues_them`, read off the source: no unit test makes a submission with
  the switch on). Before, ours sent three times (pieces in `event_sends`, the heap's and the objects' after the card's
  own sends); a first version of this port sent at the head of the submission, so what the preparation queued went up
  one submission late. The texture block's own sends stay at the head of the submission (`event_sends`, forced: our
  lists' states and preludes, prepared after them, take the textures as those sends leave them). Where ours differs:
  - `copy_send_refs` is our `copy_queue::send` (its runs, joins and recorders were the model's already); it now joins
    copies of one class only and counts copies and bytes by class, as the model's, and a failed send is `host::fail`, as
    the model's (it was a warning said once). `COPY_LIST_COUNT` and `COPIES_UNSIGNALLED` are our `LISTS`/`SENDS` counts
    and `Queue::unsignalled`.
  - The model's `shadow::owned_sends` is our `objfeed::take_for_send` (the feed of `objfeed` already holds the taken
    buffers' uploads, see the taken buffers above); the model's `send.copy.readback()` is our `Queued::graphics`, and
    its `uploaded()` choice of class is made where the copy is queued (`Queued::class`: `Object` for an object's bytes,
    `Taken` for `owned_up`'s). The model's `copies_behind_tiles` is `copy_queue::behind_tiles`.
  - The model retires the copies (`Arc<Shadow>`) with a byte count (`retire_release`); ours retires the card sides the
    copies go into (`Queued::dst`) and the upload buffers of their own with `retire`, which counts no bytes.
  - An object the lists of one submission used under an open write lock goes up once that submission, however many
    of its lists used it (the model's `sent_objects`, `host::texsend::open_uses_once`); before, each list queued a
    full upload of it (k lists, k staging cuts, copies and counts). Its own function rather than inline in
    `submit_for`, so that a test reaches it (ours has no host to test `submit_for` with). The model's
    `bufobj::lock_event` call in that loop (a count of events on the object, which its check's generations read) is not
    ported: ours has no such check (`event_bufobj::Object` has no `events`).
  - Textures of the layer's own (objects at loaded handles) are moved by the model's `own_use` and `own_back` in the
    list itself (`host::texsend`): before, a list that left one out of its resting state put it in `AWAY`
    (`rest_texture`, from `prepare_prelude`) and the next submission took it back in a send of its own (`rest_send`).
    Where ours differs, glue: our lists move textures by their states and prelude (`HostList::transition_queued`,
    `settle`), so a texture of the layer's own is taken out of that path at both entries (only with the switch on;
    without it, no texture is one) and its `own_use` returns no transition for the caller to record; the list keeps
    the texture's resource until its reset (`keep_once`), as the list's states kept the texture (the `HostTexture` itself
    may now go earlier, at the close: its drop only counts, a texture at a handle is not shared). A move `own_use`
    records changes the list's epoch (`changed_something`), as the states' moves did: the caches of entries found
    readable (`draw`, `entry_ready`, `Listed::ready`, ours alone) trust the epoch, and without it an entry cached while the
    texture rested would be read after a copy, target or unordered use moved it away. The
    choice of `own_use` (`own_move`) is its own function, so that a test reaches it; the route through `settle` is tested
    in a child process with the switch on, the one through `transition_queued` (the same lines) needs a title resource
    at a loaded handle and is not; that `own_back` records its barrier is not seen by a test (the list's commands are
    not read back). `own_back` runs at the close
    after everything the list records, only with the switch on, and always looks at `has_away` (the model does with
    its list-reuse switch on, its default).
  - A buffer object's card side (`objfeed::make_card`) is made by the model's `Host::owned_title_buffer` (ported as it
    is: enhanced-barrier creation, layout undefined, unordered access allowed), placed at 0 of the object's own heap.
    Where ours differs, forced: the heap stays (one per object), because our objects' copies are the placed shape
    (`inplace::Placed` and `Shadow::place` carry the heap, and every title buffer in an object is placed over its
    buffer, `objfeed::place_for`); the model makes an object's copy as a committed buffer (`Shadow::uploaded_copy`,
    `uav_buffer` in its copies' pool) and uses `owned_title_buffer` for the copies of memory the GPU owns
    (`owned_copy`), which ours still makes with `uav_buffer`. Before, ours placed a plain buffer (no unordered
    access, legacy creation in the common state). `owned_title_buffer` needs `ID3D12Device10` (enhanced barriers):
    without it, as in the model, a buffer object gets no card side and stays mirrored (said once), where the legacy
    placed buffer worked before.
  - `Shadow::fed_copy`, `Lines`, `LEAD`, `grid_start` (with the model's five tests), `has_grids` and `on_element` are the
    model's; the fed heap's card buffer is made `LEAD` bytes up a host heap of its own (`heapfeed::make_card`), as the
    model's `fed_copy` makes it. Where ours differs, forced: the buffer is made by `heapfeed` (`make_card`), not by
    `fed_copy`, because every title buffer of the fed part is placed over that buffer (`heapfeed::place_for`) before or
    without the copy; and the copy keeps the placed shape (`Shadow::placed`: `data` is title memory, `in_place()` true)
    instead of the model's `owned` shape (`data` null), because ours reads an in-place copy's bytes at title memory and
    tells in-place copies apart in `draw`, `card_steps`, `cross` and `place` (`in_place()`): the owned shape would send
    those readers to a null pointer (the class of crash `Shadow::of_pieces` had, see above). `has_grids` and `on_element`
    have no caller yet (the typed views of the fed heap in `descriptor::host` are not ported).
  - `shadow::FOUND` (ours, not the model's: the last answers of `lookup` by a hash of the ask) is a `thread_local` of a
    `Vec`, which gives every thread that asks a destructor run at its exit, which the title's threads must not get
    (`0xC0000409`). With the switch on it is plain data instead: `FOUND_TABLES`, tables under a lock by
    `host::thread_id()` (16 tables, at most 16 threads each, the smallest ids go), as `Kept`; the `thread_local` is
    then never touched. Without the switch it stays as it was (default unchanged). The answers are the same (weak, by
    the same hash, ended by the same count); the cost is a lock a thread takes alone in most asks (its table's: the
    table is chosen by the thread's id over 4, as Windows thread ids are multiples of 4). Other `thread_local`s with a
    destructor are still reached on the title's threads with the switch on (`shadow` `TITLE`, `MERGE_WAS`, `watch`
    `FOUND`, and `shadow` `FOUND_WINDOWS` with `LEONIDA_QUICK_FIND_WINDOWS=1`): not changed here.
  - Not ported (measured against the model's code, left out as a second send path of several hundred lines: a switch,
    `pieces_send`, `small_send`, `heapfeed::send` and `copy_send` apart, and the `opt` argument of the copy runs' emit):
    the off path of the model's copy-batching switch (`pieces_send`, `small_send`, `heapfeed::send` apart; ours has no
    such switch, `LEONIDA_EVENT_MEMORY` off is the old path) and the `submitzones` markers. The model's `heapfeed::send`
    since sends its copies borrowed (`copy_send_refs`, no clone of either buffer a copy) and takes its pieces with
    `take_queued_pieces`, as its `take_for_send`: ours has only the one send, whose copies were borrowed already
    (`texsend::copies_send`), and `take_for_send` takes the pieces with `take_queued_pieces` (see the feed's join, in
    "Graphics heap" above).

## Front-end calls wired (storage, pieces, unlock mode, video, budget)

- **Storage reads** into mip handles' buffers: see "The streaming pager replaced by an arena" above.
- **Pieces at the buffer release** (`leonida-loader` `wcheap_events`, `leonida-hle` `xmem`): the buffer release detour
  tells the buffer's address with its resource (`Sink::buffer_releasing(buffer, resource)`), and the sink calls
  `pieces::ended(buffer, memory)` before `wcheap::buffer_releasing`, the model's order. Difference, imposed: the
  loader does not know the layer, so the call goes through the sink, and only once every detour of the buffer objects
  is in (the sink's `READY`), where the model's hook calls both unconditionally.
- **Vertex copies' fills** (`leonida-loader` `streamed`, `leonida-gpu` `streamed::filled`): the model's three fill
  functions (1.0.2.1 RVAs and entries, from its table) are detoured in `streamed::place`, after the window globals are
  stored and before the releases and the placement, each on its own (a fill not placed is said and the rest goes on, as
  the model's). After the function returns, the owner's copy (+32), its vertex buffer object (+32) and that object's
  memory and length (`wcheap_events::resource_at`) go to `streamed::filled`, which feeds `pieces::filled`. Difference,
  imposed: the events reach the layer through the streamed sink (`Sink::filled`), so only once it is set and the
  pager's windows are known.
- **Texture unlock mode** (`wcheap_events::unlock`): `texevents::unlocking(Some(mode))` before the title's unlock runs
  and `unlocking(None)` after it, beside `wcheap::unlocking`, through the sink (`Sink::unlock_mode`); same reason and
  same `READY` condition as above. The model's per-thread mode is a plain-data `thread_local!` (`Cell<u8>`), which has
  no destructor and is kept.
- **Video write-back** (`leonida-loader` `streamed`, `leonida-gpu` `texevents::video_written`, `video_skipped`): the
  model's detour of the video player's frame write-back (its RVA, entry and the player's offsets, 1.0.2.1) is placed in
  `streamed::place`, where the windows are known, as the model places it after its streamed hooks. After the function,
  the player's fields decide as the model's do (no textures, not playing, set index) and the present planes go to
  `video_written`; `Host::object_send` now has its producer. Differences, imposed: the events go through the streamed
  sink (`Sink::video_written`, `video_skipped`, with the loader's own `VideoSkip` mapped to the layer's), so nothing is
  told before the sink is set and the windows are known (the model reads the player first and reads the windows at
  the call).
- **Budget** (`apps/leonida` `run`, `leonida-gpu` `cardmem`, `hostmem`, `pager`):
  - `cardmem::ask`: the model's launch option `--card-budget` is our `LEONIDA_CARD_BUDGET_MB` (the same variable
    `card_budget` reads), passed at the same point (after the console is set, before the title's DLLs load).
  - The texture detail: the model replaces the band choice in its application and reads `cardmem::texture_drop` there.
    Ours already replaces it in the loader (`texture_detail`, `LEONIDA_TEXTURE_DETAIL`, placed at the image's load,
    before the application runs; the loader does not know the layer), so that replacement stays the one band choice
    and the application tells the layer what it takes off (`cardmem::ask_texture_drop(texture_detail::current())`)
    and that it is placed (`texture_drop_placed`, from `texture_detail::placed`). Ours has no settings menu entry for
    it (the model's `Target::TextureDetail`), so the level is the launch's.
  - `wcdemand::arm/allocated/freeing` are called as the model calls them (`apps/leonida` `event_detours::capacities`,
    `event_tables::capacities`; `leonida-hle` `xmem`): the application detours the allocator's two entries after the
    image is loaded, the alloc's first, both or none, arms the layer's `wcdemand` with the allocator object, and names
    that object for the host account's line (`leonida_gpu::title_wc_heap`, before the detours, as the model's); `xmem`
    then reserves the heap without its commit and tells the layer (`wcdemand::on_demand`, `reserved`), and
    `wcdemand::figures` fills the heap's part of that line. Differences, imposed:
    - Placed only under `LEONIDA_EVENT_MEMORY` (the model places it whenever its table has the build). Ours already has
      the loader's book of the same heap on the same two entries (`leonida_loader::wcdemand`, `LEONIDA_WC_ON_DEMAND`,
      placed at the image's load); under the switch the loader's detours are not placed (`wcdemand::place` returns
      first), so each entry has one detour and the heap one book. `xmem` asks the loader's book, then the layer's:
      at most one is armed.
    - The same hook's two other parts are ported as the model's (`event_tables::Capacities` `wc_heap`, `alias_pages`,
      `alias_page_table`, `alias_page_table_uses`; `event_detours::capacities`): the heap's size in the two rows of the
      title's memory-type table patched to 0xF000_0000, each row whose bytes are the console's; then the alias pool's
      page table moved to memory of ours near the image (`detour::near_data`, 0x8000 pages of 8 bytes) and its four
      `lea` aimed there, all four or none (rolled back), and only then the two console models' page counts patched
      to 0x8000. The heap size and the pool are patched whether or not the allocator's detours went in, as the
      model's. Differences, imposed:
      - Placed only under `LEONIDA_EVENT_MEMORY`, like the rest of the hook.
      - The pool's owner: ours already enlarges the same pool from the loader (`leonida_loader::alias_pool`,
        `LEONIDA_ALIAS_POOL`, same table, same four uses, same counts, placed at the image's load). Under the switch
        the loader's is not placed (`alias_pool::place` returns first, with an info line), so the application's hook
        is the pool's one owner. Without the switch, ours as before.
      - The model tells its HLE the pool's page count (`alias_pool_pages`), which arms the handler of touched pages
        at once. Ours keys the pool's allocation on the loader's count (`alias_pool::is_pool_allocation`, read by
        `leonida-hle`'s `xmem`), so the hook stores it there (`alias_pool::given`); `xmem` then claims that
        allocation as the pool, leaves its views uncommitted and arms its handler (`xmem_alias::enable`) at the
        allocation, not before. Under Wine `xmem` makes no pool (sections are committed whole there), as before.
      - The pool's host copies are not shared by this hook: sharing stays `LEONIDA_ALIAS_SHARE=1` with
        `LEONIDA_ALIAS_POOL=1` (`leonida_gpu::poolshare`), which reads only its switches.
      - Interplay to watch, not a change: the loader's levers patch some of the same bytes at the image's load,
        before the hook (`hooks.rs`: Series S' render-target pool row 0x6186268 and its page count 0x1d488ac when the
        render scale passes 2/3; the Series X render-target heap row 0x61862b8 under `LEONIDA_OUTPUT_ASPECT` wider
        than 2560x1440). A row or count a lever already wrote is not the console's, so the hook's compare refuses
        it, says so in a warn line and leaves the lever's value. Not measured in game.
    - The commit registry's `wc_on_demand` counts the loader's book only; the layer's figures are in the host
      account's line.
    - Risk to watch, not a change: the layer's book gives a freed allocation's pages back at the free (the model's),
      where the loader's waits ten seconds because host copies of title memory read a range after the title's free; a
      read of such a page now finds it decommitted, the handler commits a zero page and counts it (`outside` in the
      line). Not measured in game.
  - The pager's debug line says the textures placed in the arena (`texevents::placed_in`) and the loaded textures'
    pages given up (`mips::given_up_bytes`), as the model's.
  - The model's mip-streaming counts are ported (`apps/leonida` `event_detours::mip_counts`, `event_tables::mip_counts`,
    diagnostics builds only, as the model's): the seven detours (add entry, eligibility, lowering of caps, records'
    expiry, handle release, record making, band setting) and the thirteen title globals given to
    `texevents::mips::hooked`, placed after the image is loaded; `texevents::mips::asked`/`queued` and the five others
    now have their callers. Differences, imposed: placed only under `LEONIDA_EVENT_MEMORY`; the loader's own
    `mip_counts` (`LEONIDA_TEX_EVENTS=check`, on two of the same entries, the add entry and the handle release) is not
    placed under that switch, so each entry has one detour; `leonida_gpu::texcheck`'s title counts are then zero (in
    every build, the loader's hooks being off under the switch). The functions are named by role in the table and the
    log lines, not by the title's symbol names.
## Views made once per record (`descriptor/stage.rs`, the lists of view slots)

The model keeps a host view per record in a staged region of the shader-visible view heap, and a draw's tables name
those slots through a raw buffer of host view slots (`t<SLOT_TABLES>`), with a second raw buffer for the bytes by which
a raw view begins early (`t<SLOT_SHIFTS>`). Ours makes a draw's table views itself, at the draw. This port is in three
steps (`descriptor/stage.rs` with the table fill, the translator, the binds of `draw.rs`); the first is not done yet.

- **Slot numbers (imposed).** The model's `SLOT_TABLES` is 252 and its `SLOT_SHIFTS` 253. Here 252 is
  `SLOT_TABLE_STRIDES`, read by the translator already, so changing it would change its output for every shader: only
  moving `SLOT_TABLES` off 252 is forced. 253 is our `SLOT_FAULTS` (a root UAV); a root SRV of the same number would
  not clash in D3D12 (SRVs and UAVs are numbered apart), so 248 for `SLOT_SHIFTS` is a choice, the next free number
  below `SLOT_TABLES` (249), not a constraint. For now both are defined in `descriptor::stage`; the model defines them
  once, in the translator. The translator's change adds them to `leonida-shader` `emit/shader.rs`, and the GPU side
  imports them from there when that change is merged (one definition then). A test checks they meet no other root view
  of the translator.
- **Taken whole from the model when the event memory is on (imposed fork).** The view's port follows the model's
  mechanism as is when `crate::event_memory::on()`, and ours stays as it was when off (same behaviour as beta2, same
  translator output). Each place that keeps both paths is listed here:
  - `Record` and its five carried words (done): `descriptor::write_words` writes the model's eight words
    (`[tag, i, generation, carried..]`, `tablewrites::written(handle, 32)`) for a view's record when on, and the three
    words as before (`written(handle, 12)`) when off; `record` writes zero carried words, `event_record` and
    `placed_record` the words `stage::carry` gives (zero until the staged views come). The readers of the first three
    words (`record_at`, `record_copied`, the reads of `PUBLISHED`, `view`) read what both write and are unchanged; the
    model's `staged_record` (all eight) is added. The copies of slots (`copy_simple`, `titlewrite::put`) already move a
    slot's 32 bytes whole, so the carried words go with them with no second path.
  - Torn reads of a record (review fixes of step 1): with the event memory on, every write of a record by the layer
    (`write_words`, `copy_simple` slot by slot, `slotfree`'s clear of the tag) is counted in one of 64 guard words
    (`descriptor::writing`), and `staged_record` and the three-word readers (`record_words`: `view`, `record_at`, the
    host heap's `record_key`, `texture_slot_made_from` and the making) read through `read_record`, which retries while
    a write in the record's guard word is in progress or finished meanwhile; the first 16 bytes are one aligned 16-byte
    load against the title's own single stores. Off, the reads and writes are as before (imposed fork). `read_record`
    keeps no count of its retries: the model counts each read that had to retry (`READS_RETRIED`, diagnostics builds);
    ours has no diagnostics report for records to put it in, so the retry loop is the model's without the counter.
    Our `Writing` told the table writes 4 bytes when it dropped; that telling moved into `slotfree::defer`, its only
    caller, since `write_words` tells the table writes its own sizes. `staged_record` has no `handle == 0` check, as the model's.
  - `placed_record` makes the slot with `mirror` (the model's `mirror(handle, By::Write)`, a making that compares the
    record's key, `make_from(.., again = false)`), not `remake`: checked against the model's current tree
    (`descriptor.rs` `placed_record`, `host.rs` `mirror_by`), which does not remake there. A texture placed where one of the
    same shape was keeps the slot's key in both; if that shows black squares, the fix is not the model's and needs its own
    decision.
  - A staged region in `HostHeap` (`use_region`): ours has the title's slots, the dynamic slots and, with raw views,
    the twins at `slot + raw`. The region has to come out of the dynamic slots and have its twins.
  - `host::make` that returns the view's resource and the bytes its raw view begins early by: ours is
    `make_twinned_info` with a twin handle and a bias in the strides word (`take_twin_bias`), not a raw view moved in
    its slot, so the model's `Shifts` table and `write_shift` have no writer yet.
  - The texture side of a kept view (`TextureUse`, `TextureSide`, `placed_texture`, `resource::{HostTexture, Twin,
    host_side, made_for_views, alias_of}`), `shadow::Found`, `Shadow::on_element` (for `fed_bytes`),
    `regions::{told, graphics_heap}`: none is in the tree. `heapfeed::copy_holding` is (`heapfeed.rs`, the fed heap's
    one copy from `FED`, asked by `shadow::lookup`'s kept answer; see "The one Shadow, step 2"); its callers in
    `descriptor::host` and `draw` are not.
  - The model's per-thread set of views of per-frame memory is a `thread_local!` of an `Arc` (a destructor): it has to
    be a table under a lock indexed by the thread's id, as the other thread notes of the block are, because a
    `thread_local` with a destructor is a measured runtime trap (the loader's thread-exit callback takes the shared
    CRT's only slot, the title then aborts with 0xC0000409 before its first frame); AGENTS.md forbids it in the runtime.
  - The model's two seqlock tests of the readbacks (`compare_seqlocked`, `test_readback`) are not taken: the code they
    test is not in our `readbacks.rs` (the readbacks here take no seqlock), so there is nothing to run them against.
  - `heapfeed::NOT_FED` is sticky, as the model's: a `feeding` the runtime's views refuse (`titleviews::shown` false)
    cuts the heap off for the session. A heap cut off by one early refusal can cost performance; it cannot show a
    wrong image, as the heap is then read the way it was before the feed.
  - The tests of `titleviews::shown` (contiguous views, a gap, a start outside, a length of 0, `views_gone`) are an
    addition to the model, which has none.
  - No test of `mirror_by` in `By::Drain` (the slot waits and `stated_late` is filled): it needs a made `HostHeap`
    (a Vulkan device) and a texture the title fills and has stated written, so it is for the card test.

## Mirrored copies made with no lock of the table held (`leonida-gpu` `shadow`), behind `LEONIDA_SHADOW_MAKE_UNLOCKED`

- The model's `lookup` (ref-larp `crates/larp-gpu/src/shadow.rs:4454`) decides under the read lock, makes every copy with
  no lock of the table held (`mirrored`, :4666, for any title memory) and stores it under the write lock with the entry
  looked up again (:4535-4608): an entry that changed meanwhile starts the ask over from its plan, a copy another
  thread stored first is the answer, and the copy made and not stored is let go with the table let go (`lost`, :4615).
  Ours did that for the owned and fed copies only (`planned`, see "The one Shadow, step 2"); a mirrored copy, its buffer
  in the PC's memory and with `LEONIDA_CARD_BUFFERS_MIN_KB` its committed buffer on the card, was made under the write
  lock, which every recording thread's find waits for.
- With `LEONIDA_SHADOW_MAKE_UNLOCKED=1` (`shadow::made_unlocked`) ours does the same for mirrored copies. Off (the
  default) the path is the one before, unchanged but for the making being a function of its own (`mirrored`, the model's
  name), the counts of the frame line, and the line "a buffer's host copy is in the card's memory" said at the store
  (still under the lock) rather than inside the making.
- Where ours differs, and why:
  - What `lookup` places before a mirrored copy is made (`placed_copy`: a copy of memory the GPU owns, `port::place_for`,
    `inplace::place_for`) is still made under the write lock, as before, in a first look at the entry: the model has no
    placements, and theirs (the fed heap's and twin's buffers, the buffer objects' card sides, port 1, in place) were
    always made one at a time under that lock. Only when none applies is the lock let go and the mirrored copy made.
    That first look takes the write lock where the model's plan takes the read lock, so with the switch a new copy
    takes the write lock twice (the first look holds it for `holding` and the placements' checks only).
  - The table counts as changed (`BUFFERS_CHANGED`, `changing`) only when a copy is stored: once a making, as without the
    switch. The first look and the look that stores nothing (a copy let go, an ask started over) take the write lock
    without counting: nothing is taken out under them, so no remembered answer can be wrong, and each count voids every
    thread's remembered answers and every list's bound roots (`answers`, `LEONIDA_FAST_BIND`). The model counts each
    opening of its write lock (`buffers_mut`), a copy let go too.
  - `note_carded` and `elide_note_bounds` run for the copy stored, under the write lock before it is stored: a thread
    that finds the copy finds it registered (the model registers it after letting the lock go). A copy let go never ran
    them; its drop gives back what its making counted (`LIVE`, `CARD_BYTES`), and `elide_gone` has nothing to take back
    for a copy never promoted.
  - `Seen` holds the entry's end and class (taken or not), as the model's (`Seen::holds`); ours has no buffer objects in
    the table (the model's `Seen` holds the object). `made_unlocked` also asks for the same registration (`Seen::is`,
    `Entry::serial`, from `insert`): a taken buffer let go and made again at the same start, resource and length while
    its mirrored copy was made (its memory the GPU's again) is another entry, and gets its owned copy, where the model's
    check would store the mirrored copy made for the old one. `planned` (owned and fed copies, made with no lock since
    before this switch) keeps the model's check, so that the path without the switch is as it was: a buffer made again
    alike during an owned making there still gets the copy made for the old one (shaped alike; its upload is still
    sent, as the store reads `upload` then). What the entry notes meanwhile (`upload`, by a write lock's close) is kept:
    only `shadow` is set.
  - A copy let go gives back its card bytes (`CARD_BYTES`, at its drop) but not what `cardmem::may_place` allowed it since
    the layer's last look at the card (`PLACED_SINCE`, with `LEONIDA_EVENT_MEMORY`): 64 KiB or more per copy let go,
    until that look. The model's `may_place` counts the same way.
  - Not closed (left as the model has it): threads that ask at once for a buffer with no copy each make one, and all but
    one are let go. For the small buffers of the title's coherent memory that is 64 KiB on each side per copy let go;
    for a big buffer at world load it is its size on the card per thread, while `card_room_for`'s and
    `cardmem::may_place`'s checks, which the table's lock used to take one at a time, can pass for more copies than the
    card has room for, and another buffer's copy then be refused a card side for good. Watch the frame line's "made and
    let go" per frame: about 0 at load and in play, nothing to do; else make copies with no lock only under a size
    (`card_limits().0` or 1 MiB), or have a second asker wait for the first's making of that buffer.
  - The model's `note_small`/`SMALL` counts and `LOST` (diagnostics) are not ported; the frame line of the copies in the
    card's memory says, per frame, the mirrored copies made, those with a card side, those made and let go (another
    thread's was stored first, or the buffer changed), the longest making and the longest hold of the table's write lock
    by one (`made_report`), in release builds too. It is said only while copies may go to the card's memory (`cards`);
    with `LEONIDA_AB` naming the switch (diagnostics builds) the line says the switch as it is written, and its counts may
    span both phases.
  - Our line "a buffer's host copy is in the card's memory" stays at `info` (the model's is at `debug`): the runs count
    it. It is said for a copy stored, not where the copy is made, so a copy let go does not say it (the model's says it
    in `mirrored`, for both).
- Tests: `shadow::make_unlocked_tests`. Red before the switch: two threads at once get the one copy stored and the other
  is let go; a reader during a making waits for nothing and finds the copy whole; the switch off makes it under the write
  lock; the makings are noted for the line. Red before the review's fixes: the table counted changed once per making,
  not per look; a retry starts over from the plan (an owned copy made with no lock held); the entry's serial (a taken
  buffer made again during the making); the line's words. Written after the code, mutation-checked: a buffer changed
  during the making, an inner buffer registered during it, the making's time and hold as noted per thread, a copy let
  go given back for real (buffers of the software adapter, alone in a child process). A class change during the making
  and a copy placed in the first look are tested too. The small pool's shared side of a copy let go goes back through
  `host::retire` (`pool/small.rs`), which needs a host: not tested here.
