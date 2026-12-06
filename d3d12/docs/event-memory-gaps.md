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
  placed shape (`Shadow::fed_heap`, the card buffer in its heap at offset 0, `in_place()` true, nothing copied either way), not the model's
  `fed_copy` with `owned` and `fed` flags and its element-grid buffers (`Lines`, `on_element`), which the typed views
  of the next line would need. Still not ported: `holding_span`, `Kept` and the thread's kept answers (the model keeps them
  in a `thread_local` with a destructor, which this tree does not allow; ours keeps `FOUND`, weak answers by hash, as before),
  `Plan` and `Seen` (ours makes the other copies of `lookup` with the table's write lock held, where the model decides
  under the read lock, makes with none and stores under the write lock), and `copy_holding`. A raw view with no length
  now reaches to the end of the heap (`Shadow::left`, as in the model), not to the end of its buffer. No typed-view grid
  (`on_element`, `Lines`) is made, on the reading (not measured in game) that the descriptors here read a typed view off its element through the raw view
  (`byteviews`, `listed_raw`). The buffer objects' copy queue sends and the `LEONIDA_EVENT_COPY_QUEUE=0` list lost
  their aliasing barrier for the same reason (each object's card side is one buffer in a heap of its own).
- The copy queue is the port's: the fed heap's copies go to a copy-type queue of their own (`copy_queue`, made at
  the first send), beside the host's queue that runs the lists, and the lists' queue goes behind them by a fence
  wait at a value already signalled, put once before the lists of the submission that follows the copies
  (`dispatch_late_lists`, the synchronous send; the value is signalled under the submission lock, `Handoff` carries
  it to the sender thread). Copies the later ones cover are left out, those that touch in the card buffer and in
  their upload buffer are joined, and a copy that writes a byte an earlier one of the run writes begins the next run
  (a barrier between runs in one list). The buffer objects' copies (`objfeed`) go there too. Where ours differs: our runs take a quick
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
  batch with their reservations, creations and bytes said written, 39 KB) is not ported; stages are named "compute" and
  "graphics stage" (ours has no stage kind at the bind), and `Submitting` is set at the title queue's `ExecuteCommandLists`
  and at a held part's release, so a submission posted to another thread (`queue::behind`) has no queue known; `refresh_exact`
  (the model's by-size step) does not exist here.
- Not ported: `titleviews::shown` as a condition of feeding (the runtime's views must show all the heap's memory) and
  `safecopy::copy_known` for the feed's takes (ours reads through `host::read_into`, which is `safecopy::copy` with the
  kernel's read as the fall back: the same effect where the runtime's views are as expected, no check that they are).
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
  sent to the copy queue with the fed heap's copies (`copy_queue`; `LEONIDA_EVENT_COPY_QUEUE=0`: recorded in one list that goes first among a submission's lists). `shadow` got three
  small calls only: `meets_registered`, the class's leave at `gpu_writes`, and the copies' destination in
  `list::buffer_copy`.
- The object is made at the return of the title's creation only. The model also registers it inside the creation
  when the API makes a resource for it; ours does not, so an object is not known to the layer before the creation
  returns (a buffer used inside its own creation is not placed).
- No note of lists that use an object while a write lock on it is open, and no upload of its bytes at that list's
  submission. A list recorded inside an open lock reads the bytes of the last close.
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
  sent ahead of the next submission by the same `objfeed::send`, so on the copy queue where there is one). Its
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
  - The model's `taken_written` requires the lock's opening to have been seen (`seen.is_some()` in its unlock);
    ours uploads at the close of any lock that is not a read lock on a taken buffer. Reason: ours does not follow
    the opens of locks on taken buffers (the table of open locks is the final ranges', not ported); an upload more
    is a copy of bytes title memory still holds.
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
  - Not ported and needed by the model's other consumers: `cardzones` (profiler zones, 41 KB: nothing in `take`
    depends on it), `writers` (the write-fault chains, 20 KB, diagnostics), `bufobj::rings` and `bufobj::seen`
    (the ring watch and the per-creation table, diagnostics).
- No writers diagnostics, no per-creation table, no ring watch, no check hashes; the frame lines (`event_bufobj::line`,
  `wcheap::line`) count creations, uploads and leaves, and the buffers taken.
- The per-thread state is plain `Cell`s (no destructor), which is why the creation's object is not kept in a
  `RefCell<Option<Arc>>`; it is not needed without the registration inside the creation.
- A class leave lets the copies placed over the object go (`shadow::in_place_let_go`); what shaders of a list that
  declared writes then write stays in the card side that list holds, and does not come back (the class's rule says
  none does).

### Readback objects (`leonida-gpu` `copyback::readbacks`, `copyback`; `wcheap`, `shadow`, `objfeed`, `host`)

The model's `copyback::readbacks` (readback objects: taken at their creation, copied back behind the submissions that
write them, landed at the title's address once those have run; a read lock finds the newest copy landed; a lock's
close compares title memory with what the layer left and sends a CPU write up whole) is ported as it is, and the
objects are taken as the GPU's (`wcheap::registering`, in either heap) instead of staying mirrored with page
watching. Where ours differs:

- **Where a readback object's CPU write goes (checked against the model, step 0).** The model sends it as a list of
  its own on the graphics queue, ahead of everything else of the submission (`Host::small_send`: a UAV barrier, the
  copy regions, `ExecuteCommandLists` before the lists, after `graphics_send` has waited for the compute flights that
  may still write it). Ours is the same path: `objfeed::send` records those in a list on the host's queue, first among
  the submission's lists (one queue here, so no wait for compute flights). Identical to the model: kept. It is only
  made when a lock's close found a CPU write (the vfx triangle collection's seed), not every submission. The list
  that did cost frames was the aliasing barrier list at the head of every submission with copies, which is gone (see
  the graphics heap above).
- The list behind a submission (`copyback::behind`, `HostList::record_behind`) is recorded in a list of the host
  list's own (`HostList::behind`, an allocator and a closed list as the prelude's, made by `Host::make_prelude`) and
  pushed after the last list of the runs in `Host::submit_for`; the model's `open_side` lease and `layouts_submitted`
  (the textures' layouts after the runs, which only the textures' copies need) do not exist here.
- The model sends a readback object's CPU write on the graphics queue (`small_send`, partitioned out by
  `readback()`); ours goes through the buffer objects' feed (`objfeed::owned_up`) with the entry flagged `graphics`:
  `objfeed::send` records those in a list on the host's queue, first among the submission's lists, and sends the
  others on the copy queue as before. The feed's one list is now up to two (`send` returns them in order).
- The bytes of an upload are read into memory of ours first and hashed beside the upload (`Feed::queue_readback`), as
  the model does for the write-combined upload memory.
- `watch::our_write` does not exist here: `host::write_mapped` opens the guards itself (`watch::writing`).
- `Out::Readback` (the class's reason) stands for the model's `Out::ReadbackObject`.
- Not ported: the model's hardware test of the object (`readbacks/tests.rs`, needs `barriers` and a device); three
  tests of the registry and the close's hash stand in.
- **The textures' readback buffers are not ported** (`copyback::buffers`, `copyback::mapped`, `copyback::writes`, the
  textures' half of `copyback::behind`, `list::copy_into_block`, `barriers::bracket` / `record_textures`,
  `resource::host_copy_made`). What stops the copy, found by reading both trees:
  - `bracket` moves each host texture from the layout the runs leave it in to the copy-source layout and back; the
    model knows that layout at the submission (`HostList::layouts_submitted`, from its enhanced-barrier tracking).
    Ours has one `HostTexture::state` per texture, moved by the lists when they are recorded
    (`HostList::transition_queued`), not when they are submitted; whether it is the state the runs leave at a
    submission, with other lists being recorded, was not established, and a wrong guess is a validation error or a
    lost device. It needs a per-submission capture of the textures' states first.
  - Of its five cases only two have a caller without the model's front end: the read Map of a texture the host
    writes (`resource::map`, `mapped`) and the item block. The three by-address cases (the ocean's region maps, the
    water query targets, the water sets A and B) are asked by title functions the model's front end replaces whole;
    ours has no such replacements, and its `texback` (the kinds of `LEONIDA_TEXTURE_BACK`) already lands those
    textures into title memory, so the CPU reads of them are not lost today. Replacing `texback` by the buffers for
    the read Map alone would change what the exposure targets and the trail map's grids read, with no way here to
    tell it from a regression short of an in-game run.
  - Left as the next step: the capture of states, then `buffers` with the read Map and the item block, then the
    front end's replacements as optional detours (`leonida-loader`, the form of `wcheap_events`).
- Frame line (info, once a second at most, `LEONIDA_EVENT_MEMORY`): `readback objects (LEONIDA_EVENT_MEMORY), per
  frame`: copies sent and landed, frames from send to landing, read locks by what they found, CPU writes found at a
  close, objects alive. Diagnostics builds add the model's check lines (hash of title memory at a read lock, compare
  copies).

### The detours of the buffer objects' events (`leonida-loader` `wcheap_events`)

- Placed from the same table of the 1.0.2.1 image (RVAs and first bytes as they are), with `LEONIDA_EVENT_MEMORY`.
  The creation and the lock are wrapped (the function runs, and its result is told), not replaced whole as the model
  replaces them with its own lines inside; the unlock, the two releases, the ring fill and the creation of the object
  rings are wrapped the same way. The creations of the rings whose members the GPU owns are detoured (four, optional, `TAKEN_RINGS`); the lock of the ring watched by
  the diagnostics is not (not ported).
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
  streamed textures' allocator heaps are counted as 0 (`crate::texheap`, D3D12 Memory Allocator: not in our layer);
  the kept mip textures' bytes are 0 until the mip handles are ported (the next step); the title's
  write-combined heap line says "committed whole" (the model reads its on-demand commit figures from its
  `wcdemand`, whose counters ours keeps in `leonida-loader`); the card budget's text that ends the line is empty
  (`crate::cardmem`, the model's card budget, is not part of this block). The account's other parts are as the model's.

### What the rest of the block rests on (not ported)

The model's gain is the RAM of textures the title loads whole (the textures its loader function for whole textures makes): their bytes go to the
card when the title places them and the pages that hold only such bytes are given back to the system
(`DiscardVirtualMemory`, `MEM_RESET` where it refuses). That is one design, not five independent modules; each
piece rests on the next:

1. The pages can be given back only if they are ordinary private memory. The model replaces the title's pager
   (its init, its two resource map entries, its span encoding, the read-back destination) with an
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
- **Front end:** the model's front end's mip module (2,756 lines) and its game-side table of mip functions (454) replace the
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

Until pieces and mips (the textures block) are ported, the pager is not placed (`LEONIDA_EVENT_PAGER=1` is off by default); afterwards they are placed together, in the order pieces -> pager -> mips. The pager alone crashes the title at start (a read at address 0).
