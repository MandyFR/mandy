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
  (a barrier between runs in one list). The buffer objects' copies (`objfeed`) go there too. Where ours differs: the aliasing barrier the lists' queue took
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
  (a barrier between runs in one list). The buffer objects' copies (`objfeed`) go there too. Where ours differs: the aliasing barrier the lists' queue took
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
  sent to the copy queue with the fed heap's copies (`copy_queue`; `LEONIDA_EVENT_COPY_QUEUE=0`: recorded in one list that goes first among a submission's lists). `shadow` got three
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

## Streamed memory: reserved buffers and the host's heaps (`leonida-gpu` `made`, `hostmem`, `heaps`, `sparse`)

First step of the textures-and-streamed-memory block, behind `LEONIDA_EVENT_MEMORY=1` (read once at the start; off
by default). The code is the model's, copied; `made` and `heaps` are byte for byte, `sparse` and `hostmem` differ only
in the lines below, each with its reason. Nothing in the layer takes a reserved buffer yet (its taker, the pieces of
streamed geometry, is a later step, and it is the pieces that test the switch before they ask for a reserved buffer,
as nothing in `Sparse::new` does).

- `sparse`: the two switches `LARP_RT_WHOLE` and `LARP_WINE_NO_SPARSE` are `LEONIDA_RT_WHOLE` and
  `LEONIDA_WINE_NO_SPARSE`. Reason: the other port's name may not appear.
- `sparse`: `crate::host::on_wine` is added to `host.rs` as the model has it. No difference.
- `host.rs`: `Host::tiles_send(unmaps, send)` and `Host::geometry_tiles_sent()` have the model's signatures. The queue set
  differs: ours runs the lists and the mappings on one host queue (`send` is given it, so the model's wait of its
  graphics queue for the compute flights and its mark for the compute queues are not needed), and the copy queue is
  the one `copy_queue` makes. The model's fence for the copy queue is `copy_queue::tiles_sent` (signalled on the host
  queue behind the mappings) and `copy_queue::behind_tiles` (the copy queue's wait for it before a copy into a piece),
  as the model's `geometry_tiles_sent` and `copies_behind_tiles`; the pieces call the second, a later step.
- `hostmem`: the model's, with: the pool names are the English fallbacks (our core has no translation table); the
  streamed textures' allocator heaps are counted as 0 (`crate::texheap`, D3D12 Memory Allocator: not in our layer);
  the kept mip textures' bytes are 0 until the mip handles are ported (the next step); the title's
  write-combined heap line says "committed whole" (the model reads its on-demand commit figures from its
  `wcdemand`, whose counters ours keeps in `leonida-loader`); the card budget's text that ends the line is empty
  (`crate::cardmem`, the model's card budget, is not part of this block). The account's other parts are as the model's.

### What the rest of the block rests on (not ported)

The model's gain is the RAM of textures the title loads whole (`tex_init_loaded_q`'s textures): their bytes go to the
card when the title places them and the pages that hold only such bytes are given back to the system
(`DiscardVirtualMemory`, `MEM_RESET` where it refuses). That is one design, not five independent modules; each
piece rests on the next:

1. The pages can be given back only if they are ordinary private memory. The model replaces the title's pager
   (`xmem_pager_init`, `alloc_resource_map`, `free_resource_map`, `span_encode`, the read-back destination) with an
   arena of private memory published as both windows. Ours leaves the pager to the title, which maps its pool's
   pages as sections of the runtime (`leonida-hle` `xmem`): a discard on a section's view frees nothing.
2. A texture bytes are on the card from the place only because the place constructor is replaced whole and hands the
   texture out under a handle (bit 62 of the address field, a generation and an index): the title's views and
   objects then name the handle, and the layer's descriptor, resource and list code resolves it to the host texture
   (`mips`, `texevents`: about 7,700 lines in the model, `apps` mips replacements 2,800 and the build tables
   about 450). Ours finds a texture by the title address its resource is made at and uploads at its first use.
3. A buffer whose memory lies in the arena is served by pieces of the layer's own buffers at addresses the title
   never had (`pieces`, about 2,100 lines with the replacements of the buffer creation and lock), read in ours from
   title memory through `shadow`.

So the pager, the handles and the pieces move together: the pager alone leaves the title's streamed buffers with no
GPU address, the handles alone leave the pages shared, and the discard without the handles reads zeros at the first
draw of every texture the title loaded. About 17,000 lines of the model remain, with edits in `descriptor`,
`resource`, `list`, `shadow` and `host`. They are not started. Measured for the third pass (the model's `origin/main`, read-only, by `crate::` references):

- **The block is one cycle with no green leaf.** `mips` (gpu 2,775 lines) and `texevents` (4,910) call each other
  (`handle_shows`, `handle_shape`, `handle_released`, `Hosted`, `hold`, `linger`; `texevents` takes `mips::is_handle`
  18 times), and both reach `texlevels` (332), `slotfree` (301), `cardmem` (354), `writers` (469) and `texheap` (191),
  which reach back (`cardmem` -> `texheap`, `mips`, `shadow`, `poolheap`; `texheap` -> `texevents`, `mips`; `slotfree`
  and `texlevels` -> `texevents`). None of the five can be compiled and tested without the others, so a partial port
  would be dead code, not a green step.
- **Missing here, beyond those seven:** `crates/leonida-gpu` has none of `texheap`, `cardmem`, `slotfree`, `texlevels`,
  `writers`, `pieces` (1,552), `shows` (312), `titleviews`, `nullviews`, `formatviews`, `planes`, `wcdemand`.
  The model's `texture.rs` is 549 lines and ours 6,071: `texevents` uses its `mapped_bytes`, `host_wrote`, `used`,
  `detile_into` and `Part`, which must be matched to ours before the copy (the one place where the adaptation is
  large, and each must be listed here with its reason).
- **`texheap` is a native dependency.** It binds a vendored D3D12 memory allocator (`d3d12ma/D3D12MemAlloc.cpp`,
  `shim.cpp`, a `build.rs`; four `d3d12ma_*` entry points). Ours has no such crate or build script. Vendoring a third
  party allocator is a decision for the maintainer before the copy, not an adaptation.
- **Edits in existing modules** (count of references to the block): `host` 35, `descriptor` 19, `resource` 18,
  `shadow` 6, `list` 3, `draw` 3. `frame` and `object` none.
- **Front end:** the model's `apps/larp` `mips.rs` (2,756 lines) and `crates/larp-game` `mips.rs` (454) replace the
  title's mip functions; here that is `leonida-loader` (a hook table like `event_pager.rs`) with a sink set by
  `leonida-hle`, as the pager's.
- **Order to resume:** (1) decide `texheap`; (2) match ours `texture` to the model's seven calls; (3) copy `mips`,
  `texevents`, `texlevels`, `slotfree`, `cardmem`, `writers` and `texheap` together with the `descriptor`/`resource`/
  `host`/`list` edits, compile with the block still unused; (4) the front end behind `LEONIDA_EVENT_MEMORY=1`;
  (5) the in-game gate (300 s without device loss) before any merge.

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
- **The read-back destination** is the model's with its branch for textures the card writes left out (that branch
  reads the layer's read-back block, which this layer has no module for): a texture the card writes reads the
  arena or the copy the title asks for, as before.
- **`LEONIDA_EVENT_STREAM_BUDGET_MB`** is the model's launch option that lowers the title's pool budget (and its ten
  category budgets in the same ratio), under our name; unset: the title's.
- **Not done at the releases yet**, and to come with the steps that need them: the release of the pieces of buffers
  that lie in a freed block or slot run, the end of ray-tracing structures named in it, and the texture events that
  hear a GPU block unmapped. The calls are not made, so a buffer or texture over a freed range is as it was without
  the arena.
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
- `LEONIDA_EVENT_STREAM_BUDGET_MB` (the model's stream budget, `pager::lower_budget`) was already ported, identical;
  suggested values are in `switches.md`.

### Not done, with what the first analysis missed

The block's own files were copied (kept out of the build, not committed) and 103 name errors counted; the 17-module
analysis listed only calls from the block into other modules. It missed calls the block needs that are not in the list
(`host::{started, finished, frame_thread, note_buffer}`, `Host::{read_now, format_casting}`, the pool-taking buffer
makers `upload_buffer`/`read_back_buffer`/`uav_buffer(pool, size)` which ours does not have, `descriptor::{stage,
writing}`, `resource::{evented, creation, addressed, shape, textures_at, lock_excluded, object_at}`, `queue::presented`
(diagnostics-only in ours), `wcheap::states`, `bufobj::{holding, rings, seen}`, `leonida_core::i18n`), and calls the
other way, from the title's creation and release paths in `resource` into the block (`object_created`, `object_made`,
`object_released`, `object_mapped`/`unmapped`, `mips::{is_handle, object_asked, arena_texture, object_gone}`,
`Backing::Handle`), which are the real integration. `writers` keeps only the call-chain helpers (its fault tables need
`bufobj::seen` and the rings' watch: "no writers diagnostics" above).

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
  `lock_excluded`, `describe_at`, `host_copy_fed`. `Hosted` has two fields more, `evented` and `locked`.
  **`creation` has no handle case yet** (`Backing::Handle` comes with the loader's front-end, step 3), and the table
  `ADDRESSED` that `textures_at` and `object_at` read is not filled yet (`create_at_address` fills it in step 3), so
  both answer "none" until then. `placed_host_texture` and `placed_host_desc` go through our `host_texture` and
  `host_form`. Our host copy is moved by legacy states, not layouts, so the one log line that named "host layouts"
  names the host copy's state.
- `HostTexture`: `fed`/`feed` (the model's), `note_list_write`/`take_list_write` (diagnostics). The model's
  `layouts` and `stated` are not ported (ours has no layout table).
- `Shadow::of_pieces` is the model's `Shadow::pieces` (the name is taken by the compare's own method here), and
  `Shadow` has the `pieces` flag only: the model's `owned`, `taken` and `fed` flags, and the branches that read
  them in the compare, the landing and the copies' count, come with the pieces' integration (step 3).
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
- Four lints of our configuration were met in the copied code and fixed as the lint asks (`contains_key` then
  `insert`, a collapsible `if`, `is_multiple_of`, `sort_by_key`): same behaviour.
