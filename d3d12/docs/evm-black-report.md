# LEONIDA_EVENT_MEMORY=1: dark characters on the 3090, mostly black scene on the 4070

Read-only work: I read the code at a402e6543 (crate `d3d12\crates\leonida-gpu\src` unless a path says otherwise) and compared it with ref-larp 56e8ad0. I also read two local logs of the 3090: a memory-on run and a memory-off run. They are different builds, so the counts are only indications. Nothing was built or run.

The bisection so far rules out the fed heap (the 4070 is still black with `LEONIDA_HEAP_TWIN=1`) and the finals (memory off + `LEONIDA_STREAMED_FINALS=1` renders correctly). Everything below stays on without the fed heap.

## 1. Ranked hypotheses

### H1: mip-handle values are taken for memory addresses, so the slots materials pick by index are made null. This has the strongest evidence.
- **What a handle is.** With the texture block placed, a streamed texture's view names a mip handle, not memory. A handle is bit 62, a generation and an index (`mips.rs:240-250`). Handles are handed out one after another (`mips.rs:644-659`).
- **Path (A), stale spans.** Two passes that only Leonida has still treat the handle value as an address. `HostHeap::note_buffer` takes a span from the handle value to that value plus the texture's bytes (`descriptor/host.rs:4100-4143`, `placed_view` at 4106). `Spans::note` with `Rule::Start` (`descriptor/host.rs:1167-1222`, rule read at 1490-1497) then marks every slot whose handle starts within 4 KiB as stale. `unmake_stale` makes those slots null (`descriptor/host.rs:3923-3933`) and drops them from the picked-by-index queue (`descriptor/host.rs:4146-4155`). Only slots no draw table read lately go this way, which means the bindless slots materials pick by index.
- **Path (B), "unmapped".** The picked-by-index pass at `draw.rs:5376-5386` calls `texture::mapped_bytes(handle)`, which returns 0. It then calls `texture_slot_gone`, which makes the slot null after `AWAY_MS` = 3000 (`descriptor/host.rs:3474-3484`).
- **Symptom fit.** All of a character's textures are picked by index, so its albedo is 0: diffuse and ambient go, while Fresnel specular still gives the bright rim. World draws that read through tables are made again at each draw. Sky and water are not streamed mip textures. On the 4070 there is more handle churn, plus H2.
- **Log evidence (release, info):**

  | Line (file:line) | Memory on (VIS-a402-B, ~13 min) | Memory off (GTD, ~26 min) |
  |---|---|---|
  | `a placed texture view makes older views of other memory stale` (`descriptor/host.rs:1210`) | 48 of 48 lines have `start=0x4000…` and `stale_start` one handle before it, on consecutive slots 156, 157, 158 and so on | n/a |
  | `{} slots made stale by a newer view of other memory there` (in `textures picked by index, the queue` at `host.rs:16589-16605`) | 1,944,909 | 111,462 |
  | `{} made slots found unmapped and made null` (same line) | 6,706 | 78 |
  | `{picked_away} passed over unmapped` (fps line, `host.rs:16729`) | about 1.38 M | about 34 K |

- **ref-larp:** has neither path. It has no `Spans` or span-based `note_buffer`, and no picked-by-index pass; its slots are staged views.

### H2: the kept mip textures are never trimmed, so the 8 GB card fills and textures are never made. This is the card-dependent one.
- **Why trim never drops.** `Store::trim` returns at `mips.rs:1695` (`let Some([heaps, taken]) = crate::texheap::bytes() else { return };`). `texheap::texture` has no caller in ours, so the allocator is never made and `bytes()` is always None. ref-larp places these textures through texheap (`resource.rs:2250`), and also has a kept cap that ours lacks (`kept_limit` and `trim_to_limit`, ref `mips.rs:1690-1760`).
- **Measured on the 3090:** kept textures reach about 5.8 GB, and "streamed textures hold 0.0 MB" for the whole run.
- **How a full card turns into black.**
  - A registry or mip host texture whose making fails stays `None` for the rest of the run (`texevents.rs:573-582`: "has none at any later ask", counted in `NOT_MADE`). This happens even though `host_texture` classes `E_OUTOFMEMORY` as a "for now" failure that should be retried (`resource.rs:3696-3700`). Its slot is then null (`descriptor/host.rs:6919-6921`).
  - The room check refuses textures picked by index (`resource.rs:2378-2416`; warn said once, `textures picked by index: the card has no room for more; they wait`, `draw.rs:5122`).
- **What it does not explain:** the 3090, which has room for 5.8 GB.
- **Not involved on either card:** `cardmem::share_pool` and `may_place` have no callers at a402 (`cardmem.rs:242`, `260`). They are not on on the 4070.

### H3: constants that shaders write into GPU-owned memory are filled on the CPU from stale title memory
- **What is GPU-owned with memory on:** taken buffers (`wcheap::registering`, `wcheap.rs:151`, via `regions::take`) and pieces that a program writes. Shader writes to these stay on the card: `gpu_writes` returns early for in-place and owned copies (`shadow.rs:5849`).
- **The readers that go to title memory instead:**
  - A table CBV is copied from title memory into scratch (`draw.rs:7235` → `list.constants`, `host.rs:12425`).
  - A root CBV not on 256 bytes goes to `fill_scratch` (`draw.rs:2933`).
  - Inside a piece a program writes, a table CBV not on 256 bytes is made a null slot (`draw.rs:7227-7232`), and a root CBV reads the piece's system copy (`host.rs:12386`).
- **ref-larp:** reads such constants on the card (`card_constants_at` at `draw.rs:1541`, `piece_constants` at 1418, the dispatch at 1552-1558). The gaps doc says our draw has "only the first two cases".
- **Symptom fit:** per-material constants that the title's compute work writes (diffuse and ambient factors, tint) come out zero or stale. Specular from the global constants survives.

### H4: buffer views off their elements are served from a copy of their own that is wrong with memory on
- **Path:** `view_home` → `shadow::exact` (`descriptor/host.rs:2262-2287` → `shadow.rs:9081-9165`). ref-larp has no `view_home` or `exact`; it uses `on_element`.
- **Inside a piece:** the copy mirrors an address that is never backed, so it reads zeros.
- **Over GPU-owned memory:** the copy reads title memory, which is stale.
- **Symptom fit:** zero per-vertex colour or albedo streams of streamed geometry.
- **Log:** `buffer views off their copy's elements (...): {} asked for per frame, {} copies of their own bytes made per frame, {kept} kept` (`shadow.rs:9188`, info, release). Memory on: about 2 per frame, about 260 kept.

### H5: title GPU copies with a piece on one side give zeros or are refused
- **Why:** the model's `copy_owned` (ref `list.rs:1100-1146`) is not ported.
- **Source is a piece:** `place_copy` → `Placed::prepare` reads the source with `copy_mapped(.., false)` (`host/place.rs:116`, `348`), which gives zeros, and nothing is logged.
- **Destination is a piece:** the copy is refused (`host.rs:15340-15346`). The warn `pieces: a write of the layer's own at a piece's address is refused (...)` (`pieces.rs:1082-1087`) is absent from the 3090 run, so this case did not occur there. The zeros case cannot be seen in the log.

### H6: texture objects the title fills are not filled when their host copy is made (lower)
- **What is missing:** the model calls `texevents::object_made` when the host copy of an evented texture is made (ref `resource.rs:1606-1608`). Our `hosted()` does not (`resource.rs:2089-2277`).
- **Effect:** such a copy holds zeros until its first event, or until the old upload path reaches it.

### Same as the model, or ruled out
- **8-word records:** `staged_record` (descriptor.rs:2269) is their only reader and has only a test caller.
- **`REMADE_AWAY`** (`descriptor/host.rs:3880`): the same decision as the model's.
- **`slotfree::defer`** (`slotfree.rs:126-136`): the same as the model.
- **Port 2's extra "no store told of" records with memory on:** our own unmarked writes. `event_record` (`descriptor.rs:2329-2338`, used by `write_mip_view`) and `slotfree::defer` do not go through `mirror`, so they skip `port_descriptors::mark` (`descriptor.rs:193`). Port 2's fallback then makes the slot through the same hold rules, so this is bookkeeping, not the defect.
- **`placed_record`** uses `mirror` where the model now remakes the slot (ref commit a398502, 2026-12-06, "black squares at load-in"). Low; the gaps doc is out of date on this.
- **Buffer objects:** sound, apart from gaps the model has too.
- **Fed heap and finals:** ruled out by the bisection.

## 2. Cheapest tests, in bisection order

| Step | Needs a build? | Run (memory on unless said) | What it separates |
|---|---|---|---|
| 1 | No | `LEONIDA_STALE_TEXTURES=0 LEONIDA_TEXTURE_AWAY_MS=999999999` | Both H1 paths off (`descriptor/host.rs:1492` and `3478`). A correct 3090 picture means H1. |
| 1b | No | On the 4070, the same as step 1 | Still black after step 1 means H2 as well. |
| 2 | No | `LEONIDA_EVENT_PAGER=0` (`leonida-loader\src\event_pager.rs:174-177`, used at `event_textures.rs:53`) | Takes out pieces, pager and mips together: no handles, no kept store, no pieces. Splits H1, H2, H4/H5 in pieces and H3 in pieces from everything else. |
| 3 | No | Memory off + `LEONIDA_VIEW_BYTES=0` (`descriptor/host.rs:2238`) | Nulls the off-element views. If characters go dark the same way, the H4 mechanism is enough. |
| 4 | Yes (recompiles shaders) | `LEONIDA_PORT_CBV=1` | Gives in-place constant views to the card where they lie on 16 bytes. Covers part of H3. |

### Diagnostics-only cut points (`LEONIDA_EVM_CUT=<parts>`): each sends one part back to its memory-off path

**Safe alone:**

| Part | Where to cut | What must go with it |
|---|---|---|
| `handles` (H1) | At `descriptor/host.rs:4106`, set `placed_view` to None when `mips::is_handle(at)`. At `draw.rs:5376`, skip the mapped check for handles. | Both together: either path alone still makes slots null. |
| `kept` (H2) | In `Store::trim` (`mips.rs:1695`), when `bytes()` is None, drop the oldest kept textures down to a cap (port `kept_limit`). | Nothing; it is a cache. |
| `taken` | `wcheap::registering` (`wcheap.rs:151`) answers "not taken". | Nothing. GPU-written write-combined buffers and readback objects are then mirrored with copy-back, as with memory off. |
| `bufobj` | Make the entries `wcheap.rs:105` (creating), `365` (created), `393` (created_borrowed), `444` (released), `473` (locked) and `521` (unlocking) no-ops. Then `objfeed::place_for` answers None (`objfeed.rs:162`). | Keep the sink's `pieces::ended` and `texevents::unlocking` calls. |
| `copyback` | `event_copyback::place` (`leonida-loader\src\event_copyback.rs:763`) returns false. | Nothing; `texback` serves those textures, the documented fallback. |
| `rootsize` | `event_rootsize::learned` (`event_rootsize.rs:51`) returns. | Nothing. |
| `capacities` | `apps\leonida\src\event_detours.rs:55` returns. | Nothing. This leaves out the write-combined heap rows, the alias-pool move and the layer's `wcdemand` decommit at free, so the pool size and commit match memory off. |

**Medium, the listed parts must go together:**

| Part | Where to cut | What must go with it |
|---|---|---|
| `texobjects` (H6) | `resource.rs:5175` (the `evented` store in `evented_from_creation`), the covered block at `resource.rs:4796-4807`, `object_unmapped` at `resource.rs:4926-4928`. | `copyback::mapped` at `resource.rs:4893`. Keep objects at a handle (`Backing::Handle`). |
| `placedviews` | `texevents::takes` (`texevents.rs:126`) answers false. That covers `descriptor.rs:2680` and `descriptor/host.rs:5063`, `6854` and `7459`. | Keep the `mips::is_handle` branch. Rests on the arena's pages still being held (the bilan line says 0.0 MB given back). |
| `slotfree` | Skip the event-memory branch at `view_slot_return.rs:130`. | Force `texevents::freed_held` (`descriptor/host.rs:5026`) to false, or the hold never ends. |

**Not safe alone:**
- **pieces:** the front end replaces buffer creation, lock and the root setters, and every reader of a piece address must switch with it. Cut it only with `LEONIDA_EVENT_PAGER=0`.
- **pager:** placed alone it crashes the title (`event_pager.rs:169-173`).
- **mip handles:** handle values reach title code, so they cannot be cut alone.

**Order after step 2:**
- If the picture is still wrong with the texture block out, halve `{taken, bufobj, copyback, rootsize, capacities}` against `{texobjects, placedviews, slotfree}`.
- If step 2 fixes it, use `handles`, `kept`, and a counter for H3 to H5 in pieces: count `pieces::holds` in `view_home` and in the None arm at `draw.rs:7230`.

## 3. Lines the existing logs already have

**Release builds:**

| Line | Where | Level | What to look for |
|---|---|---|---|
| `a placed texture view makes older views of other memory stale` | `descriptor/host.rs:1210` | info, first 48 | With `start=0x4000...` it is H1. |
| `textures picked by index, the queue: ... {} slots made stale by a newer view of other memory there, ... {} made slots found unmapped and made null` | `host.rs:16589-16605` | info, every 5 s | Compare memory on and off. |
| `... {picked_away} passed over unmapped ...` | `host.rs:16729` | info, fps line | |
| `event memory (LEONIDA_EVENT_MEMORY) since the start: ... on the card the streamed textures hold {} MB ({} MB of it kept mip textures) ... and the pieces' buffers {} MB ...` | `event_bilan.rs:69` | info | H2: on the 4070, watch kept MB against VRAM. |
| `textures picked by index: the card has no room for more; they wait` | `draw.rs:5122` | warn, once | H2 on the 4070. |
| `no host texture` / `a host texture is not resident` | `resource.rs:3917`, `3927` | warn | H2. |
| `no block of texture memory` / `a block of texture memory is not resident` | `pool.rs`, around 978-985 | warn | H2. |
| `buffer views off their copy's elements (they were refused and read zeros; ...)` | `shadow.rs:9188` | info | H4. |
| `pieces: a write of the layer's own at a piece's address is refused (...)` | `pieces.rs:1082-1087` | warn, once per kind | H5 (absent from the 3090 run). |
| `mip handles: a premise is wrong: {}: {} (said once; ...)` | `mips.rs:2547` | warn | The text after the colon says which case. `mips.rs:1031` (a failed read) leaves the finest levels at zero; `mips.rs:900` leaves the slot blurry, not black. |
| `renderer port 2: a view record in the title's heap that no store told of (found by the fallback; made now)` | `port_descriptors.rs:524` | warn | Explained above: bookkeeping. |

**Diagnostics builds, and not wired in ours:** `texevents::report` (`texevents.rs:4164`, with `the host had no memory for {}` at 4319-4326) and `pieces::report` (`pieces.rs:1490`, `1498`) have no caller. ref-larp calls them from `copystat.rs:1373` and `1382`. Wiring them into the hub at `host.rs:7511-7520` under `cfg(diagnostics)` is the smallest patch that makes H2's `NOT_MADE` and the pieces' "written by programs" counts visible.

**Diagnostics builds, wired:** the kept line from `mips::line`, `kept mip textures per frame: ... now {kept} kept textures, {} MB ...; the card: ...` (`mips.rs:2690`, debug).

## Addendum: after test 1 (STALE_TEXTURES=0 + TEXTURE_AWAY_MS=999999999 with memory on, still broken on the 3090)

H1 is ruled out as the cause of the black. Its passes really do read handle values as addresses (that is a cost problem and a real bug), but with them off the picture is still wrong.

### Q1. Who makes a picked-by-index slot that shows a mip-handle view, and who fills its levels?

**Memory on: the texture events' drain makes the slot, not the picked-by-index pass.**
1. The title writes the view. `mips::view_of` → `descriptor::write_mip_view` → `event_record` (`descriptor.rs:2310-2338`) writes the record and queues the slot (`texevents::slot_written`, `texevents.rs:1458`).
2. The next submission's drain makes it (`host/texsend.rs:460`, `mirror_now`). Later it is made again:
   - when the handle's change completes (`texsend.rs:290-294`, `remake` of `slots_showing`);
   - when a hold ends (`texsend.rs:311-314`).
3. The making goes `HostHeap::mirror` → `texevents::takes` (true for handles, `texevents.rs:126-129`) → `hold` → `make_event_found` (`descriptor/host.rs:5063-5075`, `5180`). The slot then shows the registry entry's host texture for the handle.
4. That texture's levels come from `mips`: reads land, are detiled and uploaded, and at completion the kept levels are copied and the textures exchanged. They go out on the drain's sends ahead of the lists.
5. `begun_before` returns None for registry views, because `placed_texture` refuses them (`descriptor/host.rs:7459`). So show-new-later never holds these slots on the neutral texture.

**What the pass's skip does.** At `draw.rs:5379-5385` the pass sees `mapped_bytes(handle)` = 0 and goes to `texture_slot_later`, then `continue`. That happens before any upload or making. It does not leave the slot without a texture: the slot was made by the drain. The only cost is the requeue (3.5 M "passed over unmapped").

**When such a slot is null anyway:**
- `make_event_found` finds no entry yet: null until the drain (`descriptor/host.rs:5181-5186`).
- The entry's host texture could not be made: `NOT_MADE`, `None` for the rest of the run (`texevents.rs:573-582`). This is H2.

**Memory off, for comparison.** The same title slot is a placed view at a real address. It gets an old-kind host texture (`placed_texture` → `resource::texture_at`, `descriptor/host.rs:7463`), and this pass is what uploads its bytes from title memory and checks them again.

### Q2. Smallest diagnostics-only change, if the skip is to be cleaned up (cost only, not the black)

Leave registry views to the texture events, as ref-larp's staged views do:
- **In the pass,** right after the view is resolved at `draw.rs:5376`: `if crate::event_memory::on() && crate::texevents::takes(&view) { host.texture_slot_done(index, write, None); continue; }`.
- **In `HostHeap::note_buffer`** (`descriptor/host.rs:4100-4110`): neither queue (`queue_texture`) nor take a span for a view `texevents::takes` answers true for.

Both should switch together. Test 1 shows this is not the black.

### Q3. Which candidates stay on with `LEONIDA_EVENT_PAGER=0`, and what to cut next

**If `EVENT_PAGER=0` renders correctly,** the defect is in pieces, pager, mips or the kept store:
- H2 (kept store; the 4070) and the piece cases (H3 in pieces, H4 in pieces, H5).
- Next cuts: `kept`, then counters for the piece readers (`draw.rs:7230`, `view_home` with `pieces::holds`).

**If it is still broken,** pieces, handles and the kept store are all gone. What stays on:
- **H3 for taken buffers.** Write-combined buffers with a GPU-write bind are taken (`wcheap::registering`, `wcheap.rs:151`), and shader writes stay on the card side (`shadow.rs:5849`). Table CBVs over them are copied from stale title memory (`draw.rs:7235` → `host.rs:12425`), and so are root CBVs not on 256 bytes (`draw.rs:2933`). ref-larp reads them on the card (`card_constants_at`, ref `draw.rs:1541`). This fits material constants written by compute work. It is the best remaining candidate.
- **H4 for off-element views over taken or object memory.** `shadow::exact` copies are refreshed only from title memory, so they are stale.
- **The texture side:**
  - `texevents` 0x230 placed views at real addresses: the registry texture is filled only at the title's events (view creation, rewrite, release) and from the layer's own writes (`heapfeed::layer_wrote` → `texevents::ours`). A GPU or other write to that memory after the view's creation is not seen.
  - Texture objects fed only at events (H6; `object_made` fill not ported).
- **Same as the model:** `slotfree`, `REMADE_AWAY` and the records.
- **The rest:** copies back, root sizes and `capacities` (layer `wcdemand` decommit at free, alias-pool size).

**Next cut, one build:** cut `taken` alone, at `wcheap::registering` (`wcheap.rs:151` answers "not taken"). It is safe alone: those buffers go back to mirrored with copy-back. If that is correct, it is H3 or H4 over taken memory. If not, cut `texobjects` + `placedviews` together:
- `texevents::takes` returns false (`texevents.rs:126`);
- `resource.rs:5175`, `4796-4807`, `4926-4928`;
- plus `copyback::mapped` at `resource.rs:4893`.

If that is not it either, halve `{bufobj, copyback, rootsize, capacities}`.

**What `LEONIDA_PORT_CBV=1` covers:** only constants whose copy lies in place (`shadow.in_place()`). I did not check whether taken (owned) copies count as in place, so it may not separate H3.

## Addendum 2: the cause is in the pager family (memory on + `LEONIDA_EVENT_PAGER=0` renders correctly on the 3090)

### How closely each module follows ref-larp

I diffed each module against ref-larp with the names mapped (`larp_` → `leonida_`), whitespace ignored.

| Module | Differences from ref-larp |
|---|---|
| `pieces.rs` | None in behaviour. Only `uav_buffer_in` / `upload_buffer_in`, `Shadow::of_pieces` and one `sort_by_key`. |
| `texevents.rs` | None in behaviour. Only a READ table under a lock, `_in` pools, a `match` in place of `contains_key`, and log text. |
| `texlevels.rs` | Identical. |
| `mips.rs` | One difference in behaviour, plus tables under a lock in place of thread-locals and the bilan calls. Ours has no kept cap: ref's `kept_limit` / `trim_to_limit` / `LEONIDA_KEPT_MIPS_MB`, about 128-512 MB, at ref `mips.rs:1690-1760`. Ours keeps everything since the start, about 5.8 GB on the 3090. |

So the defect is in how these modules plug into our layer (descriptor/host, draw, shadow, place, host), or in the kept store's size, not in the modules themselves.

### Ranked mechanisms (3090: characters and faces dark, trees, water and sky right)

**R1. Readers of streamed buffers served as pieces.** Characters and cars are the streamed, deformable geometry; vertex copies and meshlet buffers are pieces. Ours lacks the model's card paths:
- **Off-element views:** buffer views off their element (typed off the element, raw off 16 bytes, structured off 16 and the stride) inside a piece go to `view_home` → `shadow::exact` (`descriptor/host.rs:2262-2287` → `shadow.rs:9081-9165`). The mirrored copy is made at the piece's address, which is never backed, so it reads zeros. The model has no `view_home` or `exact`; it uses `on_element`.
- **Table CBV:** a table CBV off 256 bytes in a piece a program writes gets a null slot (`draw.rs:7227-7232`). The model reads it on the card (`card_constants_at`, ref `draw.rs:1541`, dispatch 1552-1558).
- **Root CBV:** a root CBV off 256 bytes reads the piece's system copy (`draw.rs:2933` → `host.rs:12386`), which is stale if a program wrote the piece.
- **Title GPU copies (H5):** a piece as source gives zeros (`host/place.rs:116`, `348`); a piece as destination is refused (`host.rs:15340-15346`). The model's `copy_owned` (ref `list.rs:1100-1146`) is not ported.
- **Raw-address directory:** `memory.rs:292-306` turns piece pages down; ref `memory.rs:305-311` admits them. This only matters for programs that read through SLOT_MEMORY.
- **What the logs can show:** none of the zeros cases logs anything. `buffer views off their copy's elements` (`shadow.rs:9188`) reads 263 kept in the broken run and 364 in the correct one, but it does not say which are pieces.

**R2. The kept store with no cap.** See the table above.
- **Effect:** changes are answered from the store by name (`Store::find`, `mips.rs:1600`) for the whole run, including textures another handle shows now (FROM_SHOWN). If the name ever fails to name one texture's bytes, ours serves the wrong or stale texture far more often than the model, whose store holds only the last 128-512 MB.
- **Premise lines:** `KEPT_OTHER_DESC` and `KEPT_DIFFERENT`, through `mips.rs:2547`.
- **Card dependence:** this is also the 4070 memory problem (H2).

**R3. Levels that never land.**
- **A view swapped in before its reads land** (`mips.rs:900`, the premise you saw): the view is cut to the levels the texture holds (`texevents.rs:1634`, `1645-1668`). That is blurry, not black.
- **A failed read** (`mips.rs:1031`): the change completes without its new levels (`mips.rs:1051-1053`). The finest levels stay at zero, which looks black up close. That fits the player's face more than distant trees.
- **Same as ref-larp:** both code paths are copied unchanged.

**R4. Slot making from registry textures.**
- **The difference:** `make_event_found` (`descriptor/host.rs:6914-6934`) differs from ref's (`descriptor/host.rs:3632-3668`) only in the `fits` and `in_texture` signatures. Ours clamps the counts; ref only checks them.
- **Missing diagnostics:** ours drops ref's `nullviews::made` counts (NO_ENTRY, OTHER_DESC, NO_MEMORY, CREATION, REFUSED, NOT_FILLED). So a slot made from a texture whose levels are not filled yet cannot be seen.

### Cheapest discriminating evidence

**(a) The two logs.** They are `<log>` (memory on, broken, H1 passes off) and `<log>` (EVENT_PAGER=0, correct). `101259` is not in the logs folder. Only info lines are written, so nothing in them separates R1 to R4:
- The only pager-family lines are the `event_bilan` lines. Broken run: 29,859 textures sent at the place, 5,821 MB kept, pieces 528 MB.
- `mip handles: a premise is wrong` (`mips.rs:2547`, warn, once per kind) does not appear in either file. If a later run has it, the text after the colon says which case: `read_into(...)`/`issued` means a failed read (R3, dark); `a view of ... whose reads have not all landed` means blurry only; `KEPT_*` means R2.

**(b) Cuts that are safe alone, for `LEONIDA_EVM_CUT`:**
1. **`pieces`:** at the top of `pieces::make` (`pieces.rs:668`), `return None`.
   - Pager and mips stay on.
   - The front end falls back to the arena's system copy: `event_pieces.rs:187-188` (`piece.unwrap_or(memory)`), `338` (`alias_source(..).unwrap_or(+0x18)`). The ray-tracing builder and the lock read +0x38, which is then that memory.
   - No piece address exists, so `pieces::holds` is false everywhere and every piece reader is out (R1 whole).
   - If the picture is correct with it, the cause is R1.
2. **`kept`:** `Store::find` (`mips.rs:1600`) returns None, and `Store::enter` (`mips.rs:1633`) returns false.
   - Every change then reads its own levels, and nothing is shared or kept.
   - A cache, so safe.
   - Porting ref's `kept_limit` with `LEONIDA_KEPT_MIPS_MB=0` does most of it: it drops kept textures but still answers from shown ones.
   - If the picture is correct with it, the cause is R2.
3. **Not safe alone:** mips off while pieces and pager stay. The three are placed all or none (`leonida-loader\src\event_textures.rs`), and nothing has tested a run without handles but with the arena.

**(c) Check modes that already exist:**
- **`LEONIDA_KEPT_CHECK=1`** (diagnostics builds, read at `mips.rs:1740`): a change answered from the store is still read and detiled, and compared with the texture found. A mismatch is the `KEPT_DIFFERENT` premise (`mips.rs:2547`).
- **The texture events' check** (diagnostics builds, always on, `texevents.rs:3711-3717`): entries' bytes are hashed again and compared with their hash at upload. Its output, and texlevels' count of levels present against missing, go through `texevents::report` (`texevents.rs:4164`, which also calls `mips::report` and `texlevels::report`). Nothing calls `texevents::report` in ours; ref calls it from `copystat.rs:1382`.

**Diagnostics wiring for the same exe** (no behaviour change):
1. In the `host.rs:7511-7520` hub, under `cfg(diagnostics)`, call `crate::texevents::report(frames)` and `crate::pieces::report(frames)`. That brings back NOT_MADE, the check, texlevels and the pieces' "written by programs" counts.
2. In `make_event_found`, add ref's `nullviews::made` calls (ref `descriptor/host.rs:3637-3664`) to count NOT_FILLED slots.
3. Add a counter in `view_home` (`descriptor/host.rs:2286`) when `pieces::holds(start, len)`.
4. Add a counter in the None arm at `draw.rs:7230`.

## Addendum 3: the 4070's second cause (cut=kept still black, cut=pieces still dark, EVENT_PAGER=0 right at about 1 fps)

### 1. What in the pager family depends on the card's memory

**a) A host texture that fails once stays missing for the rest of the run. This is the prime suspect.**
- **Where:** `texevents::Hosted::texture` (`texevents.rs:574-582`) is a `OnceLock`. If `resource::placed_host_texture` (`resource.rs:5400-5405` → `host_texture`) fails, it stores `None`, and the comment says it "has none at any later ask". Every registry texture and every mip-handle change texture is a `Hosted`.
- **How `host_texture` fails on a full card:**
  - `CreateCommittedResource` fails (warn `no host texture`, `resource.rs:3917`).
  - The post-create `host::resident` check fails (warn `a host texture is not resident`, `resource.rs:3927`).
  - The pool block path, `pool::texture_with_cast`, fails (warns `no block of texture memory` / `a block of texture memory is not resident`, `pool.rs:979`, `984`).
- **The lost retry:** `host_texture` classes `E_OUTOFMEMORY` as `NoTexture::ForNow`, meant to be asked again (`resource.rs:3696-3700`, `NO_ROOM_AGAIN_MS` = 1000). The `OnceLock` drops that.
- **What the slot shows:** `make_event_found` returns None, so the slot is null (`descriptor/host.rs:6919-6921`). The texture is black for good.
- **Why the 3090 never hits it:** a 24 GB card does not run out.
- **The memory-off path, for contrast:** with `EVENT_PAGER=0`, old-kind textures keep the retry. That gives the right picture but slow, at about 1 fps over budget, which matches Oreo's result.
- **ref-larp:** has the same `OnceLock`, but its registry textures are pieces of D3D12MA heaps (`texheap::texture`, ref `resource.rs:2244-2254`), and it keeps room for them:
  - `cardmem::may_grow` gates making a new heap.
  - "A texture that finds no room there has a heap made all the same."
  - `Store::trim` keeps the reserve free (it reads `texheap::bytes`).
  - `kept_limit` caps the kept store at 128-512 MB.
  - Card copies of title memory go to PC memory past 80 % of the budget (`cardmem::may_place`, called at ref `shadow.rs:306` and `405`).
- **Ours has none of those five:** `texheap::texture` has no caller, `may_grow`, `may_place` and `share_pool` have no callers, `trim` returns at `mips.rs:1695`, and there is no kept cap. So on 8 GB the card fills, and the first texture that fails is null for good.

**b) The room check** (`resource::room`, `resource.rs:2378-2416`, 90 % of the budget) gates only old-kind host copies picked by index (`draw.rs` `heap_textures`). They wait and are asked again (warn once: `textures picked by index: the card has no room for more; they wait`, `draw.rs:5122`). That is slow, not permanently black.

**c) Failed mip reads** land in the mips' transient buffers in PC memory. They do not depend on the card's memory, and they make the finest levels dark, not the whole scene.

**d) Why neither single cut is enough:**
- With cut=kept the store is gone, but the registry and mip textures, pieces (528 MB on the 3090), our pool blocks, render targets and card buffer copies can still pass the budget on 8 GB. Any texture that failed stays null.
- With cut=pieces the kept store still grows without a cap.

### 2. Lines to grep in the 4070 diagnostics log (counts only)

| Line | File:line | Level, build | What it shows |
|---|---|---|---|
| `texture events per frame, releases:` ... `the host had no memory for {}` ... `(expected 0)` | `texevents.rs:4319-4329`, in `texevents::report` | debug, diagnostics | The `NOT_MADE` total since the start. Above 0 confirms (a). |
| `no host texture` (fields `?why`, `?times`) | `resource.rs:3917` | warn, every build | The first time, then at power-of-two counts. |
| `a host texture is not resident` | `resource.rs:3927` | warn, every build | Same counting. |
| `no block of texture memory` / `a block of texture memory is not resident` | `pool.rs:979`, `984` | warn | |
| `kept mip textures per frame: ... now {kept} kept textures, {:.1} MB, {} shown; the card: {} MB in use against a target of {} MB (a budget of {} MB, the reserve {} MB)` | `mips.rs:2684-2697` | debug, diagnostics | Use against target as the scene goes black. |
| `event memory (LEONIDA_EVENT_MEMORY) since the start: ...` | `event_bilan.rs:69` | info, every build | Kept MB and pieces' buffers MB. |
| `textures picked by index: the card has no room for more; they wait` | `draw.rs:5122` | warn, once | Gate (b) fired. |

`make_event_found` has no counts in ours. Ref's `nullviews::made(NO_MEMORY | REFUSED | NOT_FILLED)` (ref `descriptor/host.rs:3637-3664`) would count the null slots directly. Porting those calls is diagnostics-only.

### 3. Cuts

- **`pieces,kept` together:** safe, because the two are independent (buffers through `pieces::make`; textures through `Store::find`/`enter`). It is meaningful: it removes the family's two big card consumers. If the 4070 becomes right with both, the cause is memory pressure, made permanent by (a). If it stays black, look at (a) directly.
- **Safe alone:** only `pieces` and `kept` (and `rootsize`, `copyback`, `capacities`, `taken` and `bufobj` outside the family, as in section 2 of the first part). Pager alone crashes the title (`event_pager.rs:169-173`). Mips alone is not supported: the three are placed all or none in `leonida-loader\src\event_textures.rs`.
- **Smallest test that isolates the 8 GB cause (diagnostics only):** in `Hosted::texture` (`texevents.rs:574-582`), do not cache a failed make when the failure was "for now". Ask again on a later call, at most once a second, the way `NO_ROOM_AGAIN_MS` already throttles memory-off textures. Count each retry and each later success. If the 4070 turns right (and slow, like `EVENT_PAGER=0`), the permanent null is the cause.
  - **Simplest form:** make `made` a `Mutex<Option<ID3D12Resource>>` with a last-try time, in place of the `OnceLock`.
  - **What it needs:** `placed_host_texture` must return `host_texture`'s `NoTexture`, not `.ok()`, so `Refused` stays cached.
- **The real fix:** port the model's budget path: `texheap::texture` in `placed_host_texture`, `may_grow`, `Store::trim` on `texheap::bytes`, `kept_limit`, and `may_place` for card copies.
- **Optional no-build experiment:** `LEONIDA_EVENT_STREAM_BUDGET_MB=<lower>` (`leonida-hle\src\modules\xmem.rs:3678`) lowers the title's streaming pool. Less streamed demand should mean fewer failures, if (a) is the cause.
