# Credits in detail

What Mandy takes from each project, file by file. The short list is in the README's Credits section.

- **[larpcity/larp](https://github.com/larpcity/larp)** (formerly `gamingwithhomie/larp`, GPL-3.0-or-later), by
  gamingwithhomie and the people its own credits name, itself based on CNF's original source (commit
  `1c2a608`) and on [VIctory](https://github.com/Marvisak/VIctory): the whole layer of this branch comes from
  its `v1.3.0` release (`f2d29fe`), renamed. Used with its maintainer's written agreement.
- **[larpcity/larp](https://github.com/larpcity/larp)** (GPL-3.0-or-later): its `542dfac` (after larp#6097, by aptenstudio and vanya890) is the source of `LEONIDA_FG_HISTORY_GAP_MS` (`crates/leonida-gpu/src/slfg.rs`): DLSS-G's history started anew after more than 100 ms between presents. Written here: the switch and the same rule on the NGX path (`dlssfg.rs`).
- **[larpcity/larp](https://github.com/larpcity/larp)** (GPL-3.0-or-later): its `7e525d6` (larp#122, by aptenstudio, Amelo32 and gamerzjet) is the source of `LEONIDA_SL_PRESENT_QUEUE` (`crates/leonida-gpu/src/show_queue.rs`, `host.rs`): Streamline's swap chain on a direct queue of its own, so DLSS-G's hold on the presenting queue is not on the frames' queue. Written here: the swap chain goes on the presents' own queue of `LEONIDA_FG_SHOW_QUEUE`, whose stand-in, copy and fences keep the two queues apart, in place of its proxied second queue, back buffer release values and rotating copies.
- **[larpcity/larp](https://github.com/larpcity/larp)** (GPL-3.0-or-later): its `07e095bbc` (larp#6864, by ExzoTikStyle) and `ed482da14` (larp#148, by aptenstudio) are the source of `LEONIDA_REFLEX_MARKERS` (`crates/leonida-gpu/src/reflex.rs`, `host.rs`, `dlssfg.rs`): a tick's number drawn behind the driver's sleep and only by ticks without Streamline, the submission marked from the frame's first work behind the waits for the frames ahead to the signal behind its final list, the present's markers around the swap chain's call. Written here: per-thread steps instead of a presentation passed through the host, the legacy placement kept behind the switch.
- **[larpcity/larp](https://github.com/larpcity/larp)** (GPL-3.0-or-later): its `ed28be4c8` (larp#6894, by gamingwithhomie, after skuza-oss's `9ce1d88` and skuzadev's `bc10254`) is the source of the two guards on DLSS's inputs (`crates/leonida-gpu/src/dlss.rs`, `usable_pre_exposure`, `feature_render`): a pre-exposure that is not finite and above 0 is given as 1, and a feature's render size is held to its output. Written here in this file's words.
- **[larpcity/larp](https://github.com/larpcity/larp)** (GPL-3.0-or-later): its `2fb9b927a` (larp#6856) is the source of the guard on a BVH geometry's index count (`apps/leonida/src/pieces.rs`, `index_count`): a geometry with neither a packed index object nor an index buffer counts 0 instead of reading address 8. Written here in this file's words.
- **[larpcity/larp](https://github.com/larpcity/larp)** (GPL-3.0-or-later): its `cf0996a2b` (larp#1586, by mihalij, ExzoTikStyle and vanya890) is the source of the recovery from a panic while a pipeline is made (`crates/leonida-gpu/src/pipeline/make.rs`, `Pending::make_unwinding`): the pipeline ends unmade and its waiters are woken, and the worker lives on. Written here in this file's words; its translator-side state restore is not taken.
- **[larpcity/larp](https://github.com/larpcity/larp)** (GPL-3.0-or-later): its `f9b22d54e` (larp#6533, after larp#2010) is the source of three guards on the title's list calls (`crates/leonida-gpu/src/list.rs`): a resource copied onto itself and a depth-stencil clear of neither plane are left out, and a query resolve's range is checked without wrapping (`clears_a_plane`, `resolve_fits`). Written here in this file's words; its same-subresource region and indirect checks are not taken.
- **[larpcity/larp](https://github.com/larpcity/larp)** (GPL-3.0-or-later): its `8f9c7e96b` (larp#6845, by Sergey Aksenov) is the source of `world_load_reads_commit` (`crates/leonida-gpu/src/pipeline/make.rs`, `LEONIDA_KEEP_WORLD_LOAD`): the world's load stops reading the system's commit once it has marked all it may. Written here in this file's words; its faster commit reading in `host.rs` is not taken.
- **[larpcity/larp](https://github.com/larpcity/larp)** (GPL-3.0-or-later): its `98afe781` (larp#4123, by volkra, found by garlique in larp#3845) is the source of `LEONIDA_VOLUME_SLAB_CHAINS` (`crates/leonida-formats/src/texture.rs`, `Layout::tiled`, `slice_base`): each 16-slice slab of a thick 3D texture holds the whole mip chain, as the address library places it. Written here in this file's words, the packed layout kept behind the switch, with tests of our own.
- **[larpcity/larp](https://github.com/larpcity/larp)** (GPL-3.0-or-later): its `c0c3d19b` (larp#6324, by lysergia25, ZerefDragnee1l and vanya890, superseding larp#455) is the source of `LEONIDA_VIEW_GUARDS` (`crates/leonida-gpu/src/viewguard.rs`, `draw.rs`, `shadow.rs`): unset or uncopied root constant buffer views and unset view heap tables bound to zeros, vertex and index buffer views cut to their host copy, and a failed buffer of zeros made again in a later frame. Written here in these files' words, behind a switch, with tests of our own.
- **larp-more-better** v0.6.2 (GPL-3.0-or-later), a fork of larpcity/larp: its guard on the dispatch's inputs to DLSS (`crates/larp-gpu/src/dlss.rs`, in `dispatch`) is the source of `LEONIDA_DLSS_SANE_INPUTS` (`crates/leonida-gpu/src/dlss.rs`, `sanitized`): a jitter that is not finite is 0, a motion vector scale that is not finite or is 0 is 1, a frame time that is not finite or is negative is 16.667 ms. The same values and bounds. Differences, required here: the work is a function of its own (`sanitized`) with a switch (on by default, `0` restores the title's values) and a count of the values replaced, reported at INFO once a minute at most; and the sanitized values also go to the frame generation and neural rendering, which read them from the same dispatch. The pre-exposure guard was already here (`usable_pre_exposure`).
- **larp-more-better** v0.7.0-experimental (GPL-3.0-or-later), a fork of larpcity/larp: its texture heap compaction entered at two free blocks past the card's budget instead of three (`crates/larp-gpu/src/texheap.rs`, `compaction_step_with`) is the source of `LEONIDA_TEXHEAP_COMPACT_SLACK` (`crates/leonida-gpu/src/mips.rs`, `guard_free_bytes`). Written here: the guard's free space made a number of 64 MB heaps read at start-up, 3 by default as before, with no change to the guard's other rules, and tests of our own.
- **larp-more-better** v0.6.2 (GPL-3.0-or-later), a fork of larpcity/larp: its write-combined heap commit on demand
  with a bounded LRU of kept pages and the commit made outside the lock is the source of `LEONIDA_WC_KEEP` and
  `LEONIDA_WC_DEMAND_FAST` (`crates/leonida-gpu/src/wcdemand.rs`), with its tests, adapted: both switches are off
  by default here, and the span arithmetic is checked against overflow.
  For AMD cards, from its later commits (GPL-3.0-or-later): `1759379` and `c17045a` (SnakeD, gamingwithhomie), the
  index of a size query's non-uniform heap handle kept apart by the clean-up passes (`LEONIDA_HEAP_INDICES_APART`,
  `crates/leonida-shader/src/emit/bitcode/opt.rs`; VODKA has it too); `ca64b8f` (ambrosia-works, after cool_fox's
  `1e316ad` and `6becc5f`), the empty blocks between a loop's exits and their join left out (`LEONIDA_JOIN_EDGES`,
  `emit/bitcode.rs`) and the iteration limit met in a loop's own exit (`LEONIDA_LOOP_EXIT`, `Lower::latch_behind` in
  `emit/lower.rs`); `4f8d396` (SnakeD), every stage's root constants ahead of the root
  views and root access denied to the stages a pipeline has not (`LEONIDA_AMD_ROOT`,
  `crates/leonida-gpu/src/pipeline/host.rs`); `cf59e51` (mynzjerko), no global barrier on the copy queue
  (`LEONIDA_COPY_QUEUE_BARRIER`, `host.rs`), found also by larp-more-better and by dilih's fork after LarpCeption; and
  `2447376` (Juliano Laranjeira), the readback items' copies between layout barriers (`LEONIDA_COPY_LAYOUTS`,
  `list.rs`). Written here: the sets that keep the indices' kinds, the layout of one subresource at a point of a list,
  the switches, the parts of the translation's key only AMD hosts take, and the tests.
  Its v0.6.3 (GPL-3.0-or-later) is the source of the alias pool's textures given zeros at the title's discards
  (`LEONIDA_DISCARD_ZERO`, `crates/leonida-gpu/src/barriers/zeros.rs`) and of the two rules of the pool's layout off by
  default (`LEONIDA_ALIAS_OVERLAP_LIMIT`, `LEONIDA_ALIAS_HDR_APART`, `crates/leonida-gpu/src/poolheap/apart.rs`), with
  their tests. Written here: the switches, the clears through our recorded lists, and what the rules cost in the log.
  Its v0.6.2 (`a712fff`) and v0.6.3 (GPL-3.0-or-later) are the source of the FSR fixes in
  `crates/leonida-gpu/src/fsr.rs`, `fsrfg.rs` and `ffx.rs`, with their tests: the fallback to an FSR 3.1 provider
  where the runtime's own pick is refused (`ffx::attempts`, `ffxOverrideVersion`), a reset after a missed or failed
  upscaler dispatch (`LEONIDA_FSR_GAP_RESET`), the order and states of format-aliased upscaler inputs and a resource
  named twice moved once (`LEONIDA_FSR_LEGACY_INPUTS` for the former order), no context made on a removed device, and
  for frame generation the HDR10 picture told as PQ and the checks of a context's and a frame's sizes. Written here:
  the switches, the sanitized pre-exposure and the adaptation to our recorded lists.
  Its v0.6.2 (`a712fff`, GPL-3.0-or-later) is also the source of DLSS Ray Reconstruction (`LEONIDA_DLSS_RR`,
  `crates/leonida-gpu/src/rr.rs`, `rr/gbuffer.rs`, `rr/decode.rs` and the feature's creation and evaluation in
  `dlss.rs`): the G-buffer found by its targets' formats, the layout of its slots, the guides decoded by a compute
  pass, the camera taken from frame generation's record, the NGX parameters and the fallback to Super Resolution.
  Adapted: a switch of its own beside the upscaler, off by default; no hit-distance guide and no change to the
  title's ray-traced reflection shaders (both would change the translation); the decode pass and its shader
  written here. VODKA's ray reconstruction (`779af6e`, GPL-3.0-or-later, skuza-oss) was read for comparison, and
  its notes are why the title's reflection and shadow denoisers keep running under it.
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket, and **VODKA** (`skuza-oss/vodka`, GPL-3.0-or-later), by skuza: the title's reactive mask given to DLSS as the current colour's bias mask (`LEONIDA_DLSS_REACTIVE`, `crates/leonida-gpu/src/dlss.rs`). larp-more-better's `309fb14` (in `v0.7.0-hotfix1`) is the source of the mask read only behind a switch and moved out of a state DLSS cannot read and back after the evaluations; VODKA (`fb9c548`) gives the same mask to Super Resolution and Ray Reconstruction. Written here: the switch, off by default, and the handling in this file's words.
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket: its `v0.8.1` (`82a3657`, `crates/larp-gpu/src/pipeline/host.rs`, credited there to Beer) is the source of the depth bias counted in 24-bit steps for the console's 16-bit depth with stencil (`LEONIDA_DEPTH16_BIAS`, `crates/leonida-gpu/src/pipeline/host.rs`). Written here: the switch, the code and the tests in this file's words.
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket: its `v0.7.0-experimental` (`862f596`, `gbuffer.rs` `keeps_guide_layout`, `barriers.rs`) is the source of `LEONIDA_RR_GUIDE_LAYOUT` (`crates/leonida-gpu/src/rr/gbuffer.rs`, `barriers.rs`): a ray reconstruction guide target the title takes to the undefined layout without discarding it, and with memory of its own, stays in its layout for the guide decode. Written here in these files' words, behind a switch, with tests of our own; its guide layout planning at the dispatch is not taken.
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket: its `v0.7.0-experimental` (`862f596`, `planes.rs` `bar_u_scale`) is the source of `LEONIDA_INTERFACE_SIDE_BARS` (`crates/leonida-gpu/src/planes.rs`): the 16:9 interface plane drawn over a native ultrawide output's whole width, its sides filled in black only where both plane edges are opaque and black on that row. Written here in this file's words, behind a switch, with tests of our own; its 16:10 letterbox and ultrawide resolution patch are not taken.
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket: its `v0.7.0-experimental` (`larp-core/thread_policy.rs` `is_intel_hybrid_or_12th_plus`, `HybridTopology`, `recommended_hybrid_subrender_workers`; `placement.rs` `no_lpe_plan`) is the source of `LEONIDA_HYBRID_THREADS` (`crates/leonida-hle/src/modules/placement.rs` `intel_hybrid`, `low_power`, `preferred`, `recording_threads_for`; `apps/leonida/src/subrender.rs` `held_to`): on an Intel hybrid processor, the low-power efficiency cores left out of the title's threads by CPU sets and the recording threads held to the performance cores. Written here in these files' words, behind a switch, with tests of our own; its tiered CPU sets, priority policy and Intel spin-loop cap (we have no such spin loop) are not taken.
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket: its `v0.7.0-experimental` (`dlssfg.rs` `step_native_map_pause`, `should_recreate_on_eval_platform_error`, its pooled input copies; `xefg.rs` `keep_tagged_copy`) is the source of `LEONIDA_FG_PAUSE_IDLE`, `LEONIDA_FG_PLATFORM_RETRY` and `LEONIDA_XEFG_KEEP_INPUTS` (`crates/leonida-gpu/src/dlssfg.rs` `idle`, `remakes_after`, `pick_copies`; `xefg.rs` `keep_frame`; `hudless.rs`): frame generation paused while the title's frames come without inputs and taken up anew, the feature made anew once after a `PlatformError`, and Intel's swap chain's input copies kept for two frames and not written while held. Written here in these files' words, each behind a switch on by default, with tests of our own; its per-picture v-sync change is not taken (our own paced presents already present at interval 0).
- **[XCL](https://github.com/xcl-dev/xcl)** (GPL-2.0-only), by ivall and the XCL team: the decoder of the console
  CPU's instructions and the emulation of those a PC's CPU lacks (`crates/leonida-loader/src/console_insn.rs`)
  are based on its work, and its Direct3D 12 work was read for how the title behaves under another layer.
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket: its `v0.6.2` (`a712fff`) is the source of the mirrors'
  constants bound again in the piece of the lighting phase that draws them (`rebind_mirror_cbvs` in
  `apps/leonida/src/subrender/split.rs`, its `rebind_deferred_mirror_cbvs`), without which mirrors are black, and
  its notes of what did not pay (a split of phase 25, whose doubled prologue cost more than it gained) were read for
  what is split here.
  Its `v0.6.2` (`a712fff`, GPL-3.0-or-later) is also the source of the DualSense haptics as a whole
  (`crates/leonida-hle/src/modules/gameinput/haptics.rs`): the `PadHaptics` stream to the pad's actuators, the pad
  speaker's `Pad` group and route-6 patches with the police radio (`LEONIDA_DS_SPEAKER`, `LEONIDA_DS_POLICE_RADIO`,
  off by default here), the in-game Vibration & Haptics Strength gate (`feedback.rs`, read in `settings::applying`)
  and the pad's speaker/jack audio path in its output reports (`playstation.rs`). Written here: the F1 live gain and
  mode, the speaker patches written only when asked for, the peak limiter (`LEONIDA_HAPTICS_LIMITER`) and the
  clipped-sample count in the log.
- **VODKA** (`skuza-oss/vodka`, GPL-3.0-or-later), by skuza, and **larpcity/larp** (GPL-3.0-or-later): VODKA's `05788f5`, porting larp's #2004, is the source of `LEONIDA_RT_SANITIZE` (`crates/leonida-gpu/src/rt.rs`): the quantised positions pass writing a NaN, infinite or huge vertex as a NaN vertex (an inactive triangle), and the packed index decode bounded by its buffer's size, its block records and the geometry's vertex count. Written here: one switch, on by default, over both passes, and the once-a-minute count of what they checked. Darner's (GPL-3.0-or-later) `66d7c0c5` and `8da8acbb` were read for the same speckles; they touch a reflection resolve and a skipped miss program leonida does not have.
- **VODKA** (`skuza-oss/vodka`, GPL-3.0-or-later), by skuza: its in-game settings panel (v0.8.1, `da4549a`; `crates/larp-overlay`, `crates/larp-hle/src/settings/menu`) gave the ideas, and only the ideas, of three parts of the F1 menu (`crates/leonida-menu/src/settings.rs`, `crates/leonida-hle/src/settings/cards.rs`, `look.rs`): a card of the frame rate and the card's memory over the detail panel, a mark on a value that is not the default with a button back to it in that panel, and the menu's size and opacity set in the menu itself. Written here in our own code, in the launcher's look (its colours, its Archivo face, pill tabs), with our own words; none of its colours, sizes, icons, fonts or texts is taken.
- **VODKA** (`skuza-oss/vodka`, GPL-3.0-or-later), by skuza: its `82200c5` (v0.8.0, by skuzadev) is the source of `LEONIDA_RT_SLAB_2M` (`crates/leonida-gpu/src/rt.rs`, `heaps.rs`): the buffers prebuilt ray-tracing structures share are 2 MiB on a small card (under 9000 MiB here, 10 GiB there), a structure over half of one gets its own, and a shared 2 MiB buffer takes half of a fixed 4 MiB heap instead of being committed. Reimplemented on our slabs (`Lease::take_with`, `slab_layout`), off by default.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its stacked DLSS Neural Rendering passes (`10616aa`, after its #2531 by amazedturnip, and `e061d58`, v0.8.2; `crates/larp-gpu/src/dlss/nr.rs`, `ask_passes`) are the source of `LEONIDA_DLSS_NR_LEVEL` and `neural_level` (`crates/leonida-gpu/src/dlssnr.rs`, `ask_level`): one to three passes a frame, each a feature of its own over the last one's answer, passes two and three taking turns with one more picture, and a card of 8 GB or less held to one pass. Written here: the passes chained inside our own encode and decode around the network, the extra passes made with the first on its list and dropped one by one when the card has no room or one fails, and the level's texts and tests; its model scale, preset, auto mask and linear-light blend are not taken.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `75aada9` (skuzadev, its #1994) is the source of the swapped-buttons fix in `crates/leonida-hle/src/mapmouse.rs` (`physical_button`): with Windows' primary and secondary buttons swapped, the window's messages name the logical button and `GetAsyncKeyState` the physical one, so the buttons held when the map opens are asked for by their physical key. Written here: only the map's held-button check, the one place that mixes the two.
  Its v0.8.0 launcher preset "PS5 Pro" (`proDetail` in `launcher/src/graphics-presets.ts`, which it adapts from recompdev/tequila v0.3.0 and larp-more-better v0.6.3) is the source of the values `PS5_PRO` has since 2.1.2 (`crates/leonida-game/src/settings.rs`): asynchronous compute and variable-rate shading on, motion blur and the scaling mode left to the title. `volumetrics_raymarch_resolution_unclamped`, on there, is left at the console's off, as recompdev/tequila has it since its `9881cef`. Its Ray Reconstruction with that preset is not taken: measured here to make the ray-traced reflections noisier.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `fcffdc1` (skuzadev) is the source of the grouped 16-bit conversion of the XMA decoder's output (`crates/leonida-formats/src/xma.rs`, `pcm`, `pcm_sse2`): eight samples at once, halves rounded away from zero on the magnitude and the sign put back, the same bits as one at a time. Written here: SSE2 only, with no AVX2 variant or switch, and a test of the two against each other over every rounding step of the output.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `0e53bc9` (skuzadev), absolute frame-cap deadlines, is the source of `LEONIDA_FRAME_CAP_ABSOLUTE` (`crates/leonida-gpu/src/frame.rs`, `wait_until`): a frame wait measured against its tick's own time rather than a length computed before it. Written here: the spin held to 0.5 ms after a sleep to that margin, the ticks started anew after a wait more than an interval late, the switch (off by default) and the pacing line of `LEONIDA_PHASE_STATS`.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `b19a887`, `3a56f63`, `6dfbe0a`, `fd6dff4`, `e81d5d4` and `1d39bf6` (skuzadev, v0.8.0) are the source of `LEONIDA_REFLEX_CPU_BOUND` (`crates/leonida-gpu/src/reflex_cpu.rs`, `reflex.rs` `pause_driver`): the card's busy share from the driver's latency reports, a verdict tied to one generation of the mode, the thresholds 88/96 % and 2/5 ms with calm frames doubled after a short stretch, and the low latency mode paused with the sleep skipped while the processor is the limit. Written here: one switch, off by default, the present's time taken around the swap chain's call, a line a minute with the sleeps skipped and the time saved, and tests of our own; its `always`/`never` policy and its frame-cap and submit-wait inputs are not taken.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `a39824e` (skuzadev, after fantastic-candy's vodka#2764) is the source of the level bits per slice of a streamed texture's change (`crates/leonida-gpu/src/mips.rs`, `LevelBits`): the pieces a change detiled kept as one word of level bits per slice instead of a sorted set of (level, slice) pairs. Written here: a word of 32 levels, slices past the layout's not noted, and a test against the set it replaces.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `15449c1` (v0.7.8, sanleesam's vodka#3802) is the source of `LEONIDA_DRAW_RECORDS` (`apps/leonida/src/draw_records.rs`, `DrawRecordRoom` in `crates/leonida-game/src/hooks.rs`): the title's draw-record pool raised from 20,000 to 40,000 records in the rest of the region it already commits, right after the frame heaps' layout, and a thread's scratch record with the empty record's index where the allocator had none left; the addresses of build 1.0.2.1 are theirs. Written here: the module, the variable's words, the checks and the tests in this file's words.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `3377e4e` (skuzadev, after EmanuelErnesto's larp-more-better#219, `9e8c02b`) is the source of the single detiling of a CPU-read texture's level 0 (`crates/leonida-gpu/src/mips.rs`, `tight_level_zero`): detiled once into the plain image the title reads and its upload's rows copied from there. Written here: the checks in this file's words and a test of the bytes against the two detilings it replaces.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `7971c01` (skuzadev, after EmanuelErnesto's larp-more-better#219, `1b361fb`) is the source of the plain file reads made straight into a mip handle's buffer (`crates/leonida-hle/src/modules/dstorage.rs`, `execute`), with no buffer beside and no copy. Written here: without its range check before the read (a failed read fails the whole buffer at its landing) and with a test of the bytes brought.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `be442fa` (skuzadev, after QuantumOracle's vodka#4088) is the source of `LEONIDA_SLOT_FILTER` (`crates/leonida-gpu/src/texevents.rs`, `slot_filter`, `forget_known`): a count per bucket of the slots the texture registry knows, read without its lock, so that a slot made again or made null that the registry never knew does not take the lock. Written here: the counts kept at the registry's own changes instead of wrapped maps, saturating counts, and the switch, off by default.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `6a18028` (v0.8.0, slashkeyvalue, after vodka-rdna `18c57226` and FrancescoGrazioso's #2060) is the source of `LEONIDA_RT_COMMITTED_GUARD` (`crates/leonida-shader/src/emit/sites.rs`, `committed_guard`): the committed hit's triangle and instance getters read only where a ray query committed a triangle hit, on every host. Written here: the guard leonida already had for Intel cards (`Lower::ray_committed` and the site walks), extended to every host behind a switch, on by default.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza and its contributors (Vados2343, and LiquidChrist's analysis and A/B on an RX 9070 XT): its `d6710c4` (`shaders/replace/`) guards the committed hit getters at 38 sites of 13 replacement shaders, which is the method of `LEONIDA_HLSL_COMMITTED_GUARD`. Written here on our own sources (which differ from its) with our own rewrite, the old reads kept under `#else` and built beside as `committed-unguarded/`.
- **Online play** (`crates/leonida-mp`, `crates/leonida-mp-relay`, `crates/leonida-coop`): **Menyoo DX12** v4.3.2 by joeplenty, <https://github.com/joeplenty/menyoo-dx12> (MIT, Copyright (c) 2026 joeplenty; the licence is in each crate's `LICENSE-MIT`): its wire protocol, relay and co-op engine as its zero-cheats Online build has them, taken as extracted and joined to a port by Darner (`fe02b913`, by davetheshrew, merged in its #1162; commit `bb5fbbd5` read), renamed.
- **The invite's secret** (`crates/leonida-invite`): [**ring**](https://github.com/briansmith/ring) 0.17.14 by Brian Smith and the BoringSSL and OpenSSL authors (Apache-2.0 AND ISC), for X25519, HMAC and HKDF-SHA256, PBKDF2, ChaCha20-Poly1305, the comparison in constant time and the system's random numbers, with its **untrusted** 0.9.0 (ISC, Brian Smith) and **getrandom** 0.2.17 (MIT OR Apache-2.0, The Rand Project Developers). The launcher already had it, for its downloads. The exchange is written here.
- **Tequila** v0.5.0 (GPL-3.0-or-later), by recompdev: its `rtultra.rs` (`PROBE_LATCH`, commits `b0c0fcc` and `1cafbf8`, itself adapted from NEAT v0.2.0, GPL-3.0-or-later) is the source of `LEONIDA_GI_PROBE_LATCH` (`apps/leonida/src/hooks.rs`, `gi_probe_latch`; `gi_probe_latch` in `crates/leonida-game/src/hooks.rs`): the Screen Probes reset's `cmovae r15d, esi` at title+0x1EE805E of build 1.0.2.1 made `mov r15d, esi; nop`, so the GI probe spacing follows the selected quality instead of keeping the smallest one seen. The address and the bytes are theirs. Written here: the table entry, the comparison, the switch (on by default) and the tests in these files' words; its live spacing check (`3eeafdc`) is not taken.
- **Tequila** v0.4.2 (GPL-3.0-or-later), by recompdev: its `e3a51c1` (`crates/larp-gpu/src/draw.rs`, `faint_without_variant`) is the source of `LEONIDA_FAINT_FADE` (`crates/leonida-gpu/src/draw.rs`, `faint_unmade`): a nearly invisible fade is left out while its quad mask variant is made.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `c21b51c` (v0.8.0, its #4232 by v8816) is the source of `LEONIDA_PAGER_SLOT_REST` (`crates/leonida-gpu/src/pager.rs`, `Small::resting`, `State::settle_slots`, `slots_written`): slots of a kept small page given back under a storage read rest until it is done, and are looked at again only when their class would take a new page. Written here in this file's words, behind a switch (on), with tests of our own.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `8824de0` (v0.8.0, adapted from faisalkindi's recompdev/tequila#8, `ceca52de`, GPL-3.0-or-later) is the source of `LEONIDA_DSTORAGE_RETRY_UNCACHED` (`crates/leonida-hle/src/modules/dstorage/inflate_cache.rs`, `read_uncached`, `sector_span`): a failed zlib record read again past the file cache, in whole aligned sectors. Written here in this file's words, behind a switch (on), with tests of our own.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `e4cf540` (v0.8.0, its #4160 by akaydesu) is the source of `LEONIDA_MIP_BIAS_BY_FILTER` (`crates/leonida-gpu/src/mip_bias.rs`, `apply_as`): comparison samplers told by the filter's reduction bits alone, so a plain filter with an unused comparison function takes the texture bias. Written here in this file's words, behind a switch (on), with tests of our own.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `6c9ab45` (v0.8.0) is the source of `LEONIDA_XEFG_STATUS_CHECK` (`crates/leonida-gpu/src/xefg.rs`, `after_present`): a present's XeSS frame generation status used only where the status call succeeded. Written here: the present not counted from it, behind a switch (on), with a test of our own.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `b867175` (v0.8.0, skuzadev, a selective port of its #4270 by Finesse9x) is the source of `LEONIDA_WATCH_LIST_REUSE` (`crates/leonida-gpu/src/watch.rs`, `writes_into`; `shadow.rs`, `Shadow::lend_asking_list`): a refresh puts the write watch's answer in a list it keeps instead of a new one at each asking. Written here: the list kept by each host copy behind a lock tried, not in a thread-local place, a new list where it is held, the room given back past 1,024 entries, the switch (on) and tests of our own; its chunk-mark lists and hashing of the ranges are not taken.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `1b58668` and `b6eba2c` (v0.8.1, skuzadev) are the source of the launcher's DLL search limit (`launcher/src-tauri/build.rs`, `imports_from_system32`; `launcher/src-tauri/src/dll_search.rs`, `system32_only`): the launcher linked with `/DEPENDENTLOADFLAG:0x800` and its later loads by name limited to System32 at the start of `main`, with `SetDefaultDllDirectories` alone so the game keeps its usual search, so a mod's `winmm.dll` or `dxgi.dll` beside it is never loaded into it. Written here in this file's words, with a test that starts a copy of the tests beside unloadable mod DLLs.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: the desktop launcher in
  `launcher/` comes from its `v0.4.13` launcher, renamed and put in Mandy's look. Its Streamline path at `926b76c`
  is the model of leonida's Streamline backend (`crates/leonida-gpu/src/slfg.rs`, `LEONIDA_FG_BACKEND=streamline`):
  Streamline loaded at every start on a card that has it, the factory alone upgraded, two back buffers, the DLSS-G options, Reflex markers used to optimise, the tags valid
  only now with the HUD-less picture, the camera history on a reset, the off-and-on recovery and `LEONIDA_VSYNC`. Its fonts (Archivo) are under
  the SIL Open Font License, kept beside them (`launcher/src/assets/fonts/OFL.txt`). The launcher's monospace font,
  JetBrains Mono, is under the same license (`launcher/src/assets/fonts/OFL-JetBrainsMono.txt`). Its `v0.6.1`
  (`a3afc7a`, itself adapting work by iPixzl, `ba78cbc` and `a0267cf`) is the source of four switches, adapted:
  the narrowed heap search and the allocation-info cache of the placed textures' allocator
  (`LEONIDA_TEXHEAP_NARROW_SEARCH`, `LEONIDA_TEXHEAP_INFO_CACHE`), the asynchronous residency of read-only textures
  (`LEONIDA_ASYNC_RESIDENT`, `crates/leonida-gpu/src/pagein.rs`) and the kept mip read buffers with their storage
  queue change (`LEONIDA_MIPS_READ_POOL`); the first three are on by default since 2.0.3, the last is off. Its `v0.6.2` (`bc10254`, GPL-3.0-or-later, itself adapting work by
  s3lverd and qwe4559999) is the source of three more, on by default since 2.0.3: the longer logs of ended views and copy
  changes (`LEONIDA_STREAM_HISTORY`), the small host copies placed in shared heaps (`LEONIDA_SHADOW_SLABS`,
  `crates/leonida-gpu/src/ownedslab.rs`) and the descriptor readers' 4,096 stripes with parking
  (`LEONIDA_DESCRIPTOR_READ_PARK`). Taken nearly as written there: the logs' index window (`history_window`), the
  bounded look back of one view (`met_in_long`, its `met_in`), the stripe constants and hashing, the last writer's
  wake (`Writing::drop`), `wait_for_writer` and most of these switches' tests. Written here: the switch gate of
  each, the three sets of shared heaps (one per kind of copy, with their bounds and residency priority), the
  ranges of copies let go placed again (`LEONIDA_SHADOW_SLAB_REUSE`, on by default since 2.0.3) and the
  CPU-time line (`crates/leonida-gpu/src/stallcost.rs`). Its `v0.2.1` (`6ac2444`, GPL-3.0-or-later) is the
  source of the asynchronous geometry pipelines in play (`is_depth_tested_geometry`, `is_async_geometry`): a
  draw of depth-tested geometry into colour targets whose pipeline is not made yet is dropped until a worker
  has made it, not waited for (shadow, full-screen and compute passes still wait; `LEONIDA_WAIT_PIPELINES=1`
  waits for all), and of the queueing of the title's creations (`created`, here in play only,
  `LEONIDA_PIPELINE_QUEUE_IN_PLAY`). Written here: the colour write mask, the render-size test, the in-play
  test by the game's tick and the counts of objects drawn late. Its `a89d025` (GPL-3.0-or-later) is the source of the
  in-play cap on the pipeline workers, a sixth of the logical processors from 1 to 3
  (`in_world_worker_cap`, `Work::for_worker`, `LEONIDA_IN_GAME_PIPELINE_WORKERS`; here the cap holds only for
  the pipelines no draw asks for), and its `aa9281b` (GPL-3.0-or-later) of the workers' priority, normal while the game
  loads and below normal in play, and of their placement on a hybrid processor's efficiency cores in play
  (`sync_worker_priority`, `spare_cores`, `LEONIDA_PIPELINE_ECORES`) (`crates/leonida-gpu/src/pipeline/make.rs`,
  `crates/leonida-hle/src/modules/placement.rs`). Its `3fa131b` (v0.6.0) and `0585b40` (v0.7.1), GPL-3.0-or-later, are
  the source of the elastic streamed pool budget of small cards (`LEONIDA_STREAM_BUDGET_ELASTIC`, on by default since
  2.0.3, `crates/leonida-gpu/src/pager.rs`): the 32 MB step a frame while loads are refused and the card has room,
  the 300 calm frames before a step down, the floor at the pool's use, the textures' heaps' room and the check again
  under the title's lock. Written here: the bounds (the automatic third up to the title's own budget), the step down
  while the card is past its target, the switch and the log line.
  Its `0585b40` (v0.7.1, GPL-3.0-or-later) is also the source of stability fixes, on by default since 2.0.5, their
  switches (`crates/leonida-gpu/src/perf_flags.rs`) and log lines written here:
  the ray tracing build's bytes checked again against its range when recorded, in a committed block too
  (`build_write_size`, `LEONIDA_RT_WRITE_RECHECK`, `crates/leonida-gpu/src/rt.rs`).
  The heap of placed buffers tried again a second after a refusal for want of memory, and the heaps' names with a
  number of their own for DRED (`Growth`, `heap_name`, `LEONIDA_HEAP_RETRY`, `crates/leonida-gpu/src/heaps.rs`).
  An incomplete change of mip levels never replacing a complete texture, only that rule of its change of `complete`
  (`keeps_shown`, `LEONIDA_MIPS_KEEP_COMPLETE`, `crates/leonida-gpu/src/mips.rs`).
  The submission passing its turn to trim the kept mip textures while their lock is held, after its #947
  (`trim_store_for_submission`, `LEONIDA_MIPS_TRIM_TRY`, `crates/leonida-gpu/src/mips.rs`).
  Its `f66e98a` (v0.6.0), `ad61e45` (v0.7.0) and
  `0585b40` (v0.7.1), GPL-3.0-or-later, are the source of the alias pool's formats kept apart (on by default since
  2.0.5, `crates/leonida-gpu/src/poolheap.rs`): the shoreline's RGBA32F and R11G11B10 pair kept apart where it
  overlaps in part (rison1337, its #443), the HDR textures of different formats kept apart in tiles (adwen-007, its
  #729), and the formats kept on their own (`LEONIDA_ALIAS_OWN`, on by default since 2.1.0) with the layout made again
  without them where that leaves no heap or no room (its `AliasPolicy`, after clancy-larp `adae0edb`). Written here:
  the rules over our page spans and `shares`, the room check on what the list costs, the log line with each rule's
  heap, and the tests.
  Its `v0.7.2` (GPL-3.0-or-later, itself adapting work by borxR, JamesCicada, hodenbaer and HailLucifer666) is the
  source of four memory changes, written here in our own code: a streamed block given back takes off the counts what it
  was charged and the title's count never wraps below zero (`LEONIDA_PAGER_CHARGED`, on,
  `crates/leonida-gpu/src/pager.rs`); the placed buffers' empty spare heaps given back under card or RAM pressure
  (`LEONIDA_HEAP_SPARE_TRIM`, the card's only and on cards of 2 to 8.5 GiB unless set to `1`, `crates/leonida-gpu/src/heaps.rs`); the textures' compaction listing a sparse heap
  only where its own pool has room, and passing over a texture refused lately (`d3d12ma/shim.cpp`,
  `LEONIDA_TEX_COMPACT_SKIP_REFUSED`, with `LEONIDA_TEX_COMPACT`); and the NVIDIA driver's shader cache views taken out
  of the working set (`LEONIDA_DRIVER_CACHE_TRIM`, off, `crates/leonida-gpu/src/drivercache.rs`).
  Its `8ae22b0` (v0.7.3, GPL-3.0-or-later, its #416) is the source of the audio fixes for processors with two
  threads a core (`crates/leonida-hle/src/modules/audio.rs`): the context's fields merged by compare-exchange
  (`LEONIDA_XMA_ATOMIC_CONTEXT`), the XMA bytes being read registered each on its own, here only the frame being
  copied, against the coprocessor's notification words (`LEONIDA_AUDIO_NOTIFY_WAIT`; there such a word is refused,
  here it waits up to 1 ms and is written), the APU heap's blocks zeroed without its lock
  (`LEONIDA_APU_ALLOC_UNLOCKED`) and the output ring checked against its own allocation (`LEONIDA_XMA_RING_BOUNDS`,
  counted only by default here). Its `0585b40` (v0.7.1) is the source of the DSP input read whole when it overlaps
  its output (`LEONIDA_DSP_INPUT_COPY`, `crates/leonida-hle/src/modules/dsp.rs`). Written here: the wait, the frame's
  extent (`xma::frame_end`), the cap reservation of `LEONIDA_AUDIO_LOCK`, the switches, the counted log lines and the
  tests. All on by default since 2.0.5 except the ring's refusal.
  Its `0585b40` (v0.7.1, GPL-3.0-or-later) is the source of the guard and the bound a pass of the guarded texture
  heap compaction (`LEONIDA_TEX_COMPACT_GUARDED`, on by default since 2.0.5, `crates/leonida-gpu/src/mips.rs`): no pass under
  192 MB of free space in the pools textures move in, a quarter free asked for until the card is past its
  target, at most 32 MB, 48 textures or 4 refusals a pass. Its v0.7.1 `mips/maintenance.rs` is the source of the
  compaction's three steps, for both switches: the textures chosen under the handles' lock (a group whose handles
  show it under different names left), their new places made out of it, and each move shown under the lock again
  only where its handles are as chosen, let go otherwise (`choose`, `place_moves`, `publish_ready`). Written here: the
  switch and its default, `LEONIDA_TEX_COMPACT=0` over it, the placing stopped once past 1 ms, the placements let go after 120 frames waiting, the size checked again once
  placed, the 5 s log line and the tests.
  Its `v0.7.2` (`60e4ffd`, GPL-3.0-or-later) is the source of the two banks of exchange dwords
  of a console wave64 program in two host waves of 32, taken in turn with one group barrier an exchange
  (`LEONIDA_PINGPONG_EXCHANGE`, on by default, `Module::ping_pong_exchanges` in
  `crates/leonida-shader/src/emit/bitcode.rs`). Written here: the second bank placed last within the host's 32 KiB,
  the bank of the lane read's exchange, no bank join past the last exchange, and the tests.
  Its `48588e4` and `1261f8f` (v0.7.1, GPL-3.0-or-later, work of VGLALALA) are the source of the
  breakable-glass prepass left out by default on RX 6000 (RDNA 2) cards, where AMD's driver faults on it and the
  precompile never ends, Navi 33's `0x73F0` kept on the list (`glass_known_good`, `LEONIDA_AMD_GLASS_PREPASS=1`
  puts it back, `crates/leonida-gpu/src/pipeline/make.rs`).
  Its `7e28100` (v0.7.1, work of VGLALALA): branches on a negated condition made plain (`emit/bitcode/opt.rs`).
  Its `0585b40` (v0.7.1), adapting ka1qux's clancy-larp `d2050385`: the view handles of one compute program marked
  non-uniform on RX 6000 cards (`LEONIDA_JOINED_INDEX`, `emit/amd.rs`); and, in its `v0.7.6` form (hodenbaer, its
  #1489, after LeagueRaINi and VGLALALA), the repeated test after a search in people's skinning
  (`LEONIDA_REPEATED_TEST`, `Module::fold_repeated_test` in `emit/bitcode/opt.rs`, written again on our dominator tree).
  The same version, after lemonteaau's `larp-amd` #209 and VGLALALA's `vodka-rdna` `1d86ea3`: buffer reads by heap index
  only where the slot holds that kind of view (`LEONIDA_HEAP_KINDS`, `heap_load_kind` and `raw_heap_load_guard` in
  `emit/lower.rs`, `stride_word` in `crates/leonida-gpu/src/descriptor/host.rs`) and the freed buffer views held for the
  lists in flight (`LEONIDA_HOLD_FREED_BUFFERS`, `Holds` in `crates/leonida-gpu/src/slotfree.rs`), with their tests; our
  heap pass leaves a held slot as it is (`crates/leonida-gpu/src/draw.rs`).
  The same version's RX 7600M XT (`0x73F0`) not taken for an RX 6000 card (`rdna2_device`).
  Its `0f331e0` (v0.7.6, GPL-3.0-or-later) is the source of the long render phases started first
  (`LEONIDA_PHASES_LONG_FIRST`, on by default since 2.1.0, `apps/leonida/src/subrender/longfirst.rs`): the choice of the
  longest ready task at the moment a recording thread takes one (its `lpt_worker_lock_and_pick`), the phases' moving
  average (`ema_blend`) and the two threads that keep the title's order (`hoist_room`), adapted. Written here: the
  margin between near equals, the keyed table, the order kept for the view heap's buffer pass
  (`crates/leonida-gpu/src/phaseorder.rs`), the raised priority as a guard (`LEONIDA_PHASE_PRIORITY`, after its idea
  of a boost for the lighting phase) and the model of the title's queue in the tests.
  Its `0f331e0` with the fixes of `6fe66ca` (GPL-3.0-or-later, the fixes with lixonik, its #2784) is also the source of
  the lighting phase recorded in two to four pieces and phase 11 in two (`LEONIDA_PHASE_SPLIT`,
  `LEONIDA_PHASE_SPLIT_11`, off by default, `apps/leonida/src/subrender/split.rs`), taken nearly as written there: the
  cuts, the pieces as phases of the title's list, the jumped-to stubs and their rollback, the byte checks, the pieces in
  flight, what a later piece is given at its start, the wait at mark 46, the cleared render-target flag and most of the
  tests. The idea and the cuts come from `cuddlyblanket/larp-frontier` and `cuddlyblanket/larp-more-better`. Written
  here: the last piece held until the first is past `title+0x15b5a86` and, ahead of the batch renderer, until both are
  done; the frames with the nested scene kept whole; phase 11's first piece ended by the phase's last step; the barrier
  at each seam; the shared tables' names made up for (`block_bound`); the names the pieces lack (`split/names.rs`); the
  model of what the pieces share in every order.
  Its `ad61e45` (v0.7.0, GPL-3.0-or-later) is the source of the guard around the AMD driver's shader compiler
  (`crates/leonida-gpu/src/pipeline/compiler_guard.rs` and `.c`, `LEONIDA_COMPILER_GUARD`), which VODKA credits to
  iceboerg00's `larp-amd` (`fdfe2bd`, GPL-3.0) through VGLALALA's `vodka-rdna` (`bbd26617`): the creation alone under
  structured exception handling in C, and the filter for a read near address 0 by `amdxc64.dll`, adapted.
  Its `926b76c` is the source of NVIDIA Reflex 2 Frame Warp (`crates/leonida-gpu/src/framewarp.rs` and
  `framewarp/`, `LEONIDA_FRAME_WARP`, off by default): the camera predictor and its tests, the NGX feature 15
  evaluation, the mirrored margins, the distortion field for DLSS frame generation and the resets on a cut, a menu
  or a vehicle, adapted. VODKA credits the online axis calibrator to
  `chasmlol/reflex2-framewarp-reshade` and the camera controls, margins, field, stick predictor and mouse smoother
  to tomk134's `vodka-fw` (`02792df`, `0ede3b2`, GPL-3.0-or-later). Written here: where the inputs are read in
  this layer, the pause where the interface is drawn into the picture, the F1 entry and its texts.
  Its `926b76cb0` (GPL-3.0-or-later) is the source of the direct loader of DLSS 5 Neural Rendering on GeForce RTX
  20, 30 and 40 cards, its own adaptation of the D3D12 direct loader by @Git-Uzair and @morphberry for
  @clshortfuse's openNR compatibility builds: the DLL loaded outside NGX with `LoadLibraryExW` and started with
  `Init_Ext` on the device, its folders opened and kept, its SHA-256 checked against the one known build, its
  `GetModuleFileName` imports answered as NGX's core during our calls, one session at a time (a live one taken
  again), the 610.88 driver floor, the creation's parameters, the making on a list of its own and the card memory
  check (`crates/leonida-gpu/src/dlssnr/direct.rs`, `caller.rs`, `digest.rs`); and of the launcher's
  `dlss-nr-compat` package, its archive, pins and size bounds (`launcher/src-tauri/src/runtimes.rs`). Written
  here: the route beside our NGX path (`dlssnr.rs`), the card test by name, the resolved-path check against NGX's
  folders, the DLL kept loaded instead of a stop when its imports cannot be protected again, the F1 texts, the
  launcher's button and texts, `LEONIDA_DLSS_NR_COMPAT_DIR` and the tests.
  Its `19c68e6` (v0.7.6, GPL-3.0-or-later) is the source of the texture heaps' growth counting the copies of title
  memory admitted onto the card since the frame's look (`LEONIDA_GROW_COUNTS_COPIES`, off,
  `crates/leonida-gpu/src/cardmem.rs`, `may_grow`). Written here: the switch, the count of growths refused for them,
  the sum that cannot wrap and the test.
  Its `efcd2ae` (v0.4.0) and `45c0aaf`, GPL-3.0-or-later, are the source of the fed heap's short ranges taken into
  the PC's memory and sent up as one copy for each run of them in the card buffer (`LEONIDA_FED_GATHER`, off,
  `crates/leonida-gpu/src/heapfeed.rs`, `Gather`). Written here: the gathering under our one feed lock, runs of
  ranges that touch or overlap only (no gap filled), a later range's bytes over an earlier one's, the queuing ahead
  of a longer range and at every send with upload memory made unlocked, the frame line's counts and the tests.
- **[GTA VI NativeDB from ScriptHook VI](https://github.com/modpapi/scripthook-vi)**
  ([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)), by modpapi: the vehicle names, models and keys of
  the F4 menu (`crates/leonida-menu/src/vehicles.rs`), from its `vehicles.tsv` for build 1.0.2.1, converted to a
  table; the people and animals of its Appearance and NPCs pages (`crates/leonida-menu/src/peds.rs`), from its
  `ped_models.tsv`, the same way;
  the weather names of the F4 menu come from its lists, and the natives it calls follow the forms its
  trainer uses.
- **[ViceHook](https://github.com/0x000NULL/vicehook)** (MIT, (c) 2026 Ethan Aldrich): the places of the F4 menu's Teleport page
  (`crates/leonida-menu/src/places.rs`), from its `landmarks.h`, converted to a table; the free flight and the super
  jump (`apps/leonida/src/game_actions/flight.rs`) follow its menu; where a vehicle's gearbox and
  engine are (`Game::vehicle_dash`, for the speedometer mod) comes from its `src/gamefields.cpp`. Its licence text:
  `docs/licenses/ViceHook.txt`.
- **[MrEikka/jaxe](https://github.com/MrEikka/jaxe)** (GPL-3.0), by MrEikka: the native Intel XeSS frame
  generation (XeFG with XeLL, `crates/leonida-gpu/src/xefg.rs`) is ported from its `crates/jaxe-gpu/src/xefg.rs`.
  Intel's XeSS SDK DLLs are not part of this repository: the launcher downloads them from Intel's release, under
  Intel's own licence.
- **larp-more-better** v0.6.2 (`a712fff`, GPL-3.0-or-later): its shown-frame cap for frame generation (`LARP_FRAME_CAP`, `pacing.rs`: the title's frames paced through Reflex's frame limiter so that base x multiplier stays under the refresh, `auto` with the `hz - hz^2/3600` margin) is the idea of `LEONIDA_FG_FRAME_CAP` (`crates/leonida-gpu/src/fgcap.rs`), and its transient tag-drop grace (`LARP_SL_TAG_DROP_GRACE`, `slfg.rs`) the idea of `LEONIDA_SL_TAG_DROP_GRACE`. Written here: both off by default, the limit kept to the multiplier DLSS-G was switched to and given again at a change, the refresh read from the screen the window is on, the grace only where a frame could have been tagged.
- **[larp-more-better](https://git.gtahub.st/larp-more-better/larp-more-better)** (GPL-3.0-or-later): its v0.6.2 is the
  source of the workers woken as the title's main thread waits (`LEONIDA_JOIN_WAKE`) and of that
  thread's raised priority (`LEONIDA_MAIN_PRIORITY`, off by default) (`apps/leonida/src/join_wake.rs`): the idea,
  the places in the title, the layout of its job pools and the spill into the linked one, adapted. Written here: the
  count of the waits and of their time.
  Its v0.6.3 is the source of the mesh programs' own vertex and primitive counts (`LEONIDA_MESH_EXACT`,
  `meshexact.rs` and `meshcounts.rs` in `crates/leonida-shader/src/emit`), with the report and verify modes. Written
  here: the report's reading in `crates/leonida-gpu/src/meshreport.rs`.
- **[a76374915-coder/smoothlarp](https://github.com/a76374915-coder/smoothlarp)** (GPL-3.0), a fork of
  larpcity/larp: its `1cfbb4d` is the source of the fallback when a pipeline cache file cannot be renamed into place
  (`crates/leonida-gpu/src/pipeline/blobs.rs`, `crates/leonida-gpu/src/pipeline/library.rs`).
- **[Kosko4578/yotikz](https://github.com/Kosko4578/yotikz)** (GPL-3.0-or-later): its `10f0735e7` is the source of
  the heap buffer views pass shared out to scoped threads (`crates/leonida-gpu/src/viewpass.rs`,
  `LEONIDA_VIEW_PASS_THREADS`).
- **[ka1qux/clancy-larp](https://github.com/ka1qux/clancy-larp)** (GPL-3.0-or-later): its `71d13b05b0` is the source
  of the mip handles' send finding each texture of a burst through a map of their addresses, in place of a look
  through every one before it (`crate::mips::first_seen`, `Host::mips_send` in `crates/leonida-gpu/src/host.rs`);
  the parity test and the time on the frame-rate line are written here.
- **[larp-more-better](https://git.gtahub.st/larp-more-better/larp-more-better)** (GPL-3.0-or-later), a fork of `larpcity/larp`:
  its `a712fff` (v0.6.2) is the source of the lock to each of the title's shared tables of views
  (`global_table_bound_with_mode`, `LEONIDA_LOCK_SHARD`, `apps/leonida/src/hooks.rs`), taken nearly as written there with its test.
- **[RicerBoy/DropItLikeItsHot](https://github.com/RicerBoy/DropItLikeItsHot)** (GPL-3.0-or-later), its
  `crates/larp-gpu/src/viewpass.rs` and `heappass.rs` of 1.4.2, and **larp-more-better** v0.6.2 (GPL-3.0-or-later),
  its `crates/larp-gpu/src/heapahead.rs`, both after dsvk/bandaid's `heapahead.rs`, and LarpCeption for the copies
  held as one set: the idea of doing the heap buffer views pass's work at the present, on a thread of its own, and of
  handing its copies to the list together (`LEONIDA_VIEW_PASS_AHEAD`, `crates/leonida-gpu/src/viewahead.rs`). No code
  is taken: there the pass goes into a list of its own sent ahead; here it stays in the list that takes it.
  its `a712fff` (v0.6.2) is the source of ray tracing's prebuild sizes kept by the shape of the inputs and of its
  descriptions read from title memory in one read each, in place first (`crates/leonida-gpu/src/rt/opt.rs`, `Records` and
  `read_bytes` in `crates/leonida-gpu/src/rt.rs`, `crates/leonida-gpu/src/bvh.rs`; `LEONIDA_RT_PREBUILD_MEMO`, `LEONIDA_RT_ONE_READ`, `LEONIDA_RT_FAST_READ`),
  taken nearly as written there with their tests; the switches and the counts' line are written here.
  its `a712fff` (v0.6.2) is the source of the work on the card's waits in `crates/leonida-gpu/src/barriers.rs`,
  `crates/leonida-gpu/src/barriers/recorder.rs` and `crates/leonida-gpu/src/rt.rs`: ray-tracing builds and structure
  copies beside each other, with the wait behind them put off (`LEONIDA_RT_PARALLEL_BLAS`), and what they are built for
  (`LEONIDA_RT_FAST_BUILD_TLAS`, `LEONIDA_RT_PREFER_STATIC_TRACE`); one wait between
  buffer copies in a row (`LEONIDA_COPY_BATCH_BARRIERS`); the title's barriers
  joined and narrowed (`LEONIDA_DEEP_BARRIERS`, `LEONIDA_DISPATCH_SCOPES`). Its flush ahead of each
  place that records a command is made here by the list itself (`Recorder`), and the stages, the tests and the device
  tests are written here.
  The parts of large indirect dispatches by the picture's size (`LEONIDA_SMART_SPLIT`,
  `crates/leonida-gpu/src/indirect.rs`) come from the same source.
  larp-more-better v0.6.2 is also where the idea comes from that a mip handle's change of texture is no change for the
  buffers' kept copies (its `stage::mips_changed`; `LEONIDA_MIPS_SEQ_APART`), reimplemented as a count of its own,
  and the copies of those handles recorded in waves between barriers (its `emit_mips_waves`;
  `LEONIDA_MIPS_SEND_WAVES`, `crates/leonida-gpu/src/mipwaves.rs`, written here), and the exchanges told under
  one lock (its `handles_sent`; `LEONIDA_MIPS_SHOWS_TOGETHER`, written here), and the streamed textures' compaction
  on a thread (its `compact_soon`; `LEONIDA_TEX_COMPACT_THREAD`, `crates/leonida-gpu/src/mips.rs`).
- **[larp-more-better](https://git.gtahub.st)** (GPL-3.0-or-later), version 0.6.2, source commit `a712fff`, and 0.6.3: the idea
  and the values of the picture preset "PS5 Pro" (`PS5_PRO` in `crates/leonida-game/src/settings.rs`) and what the
  launcher sets with it (`ps5ProWrites` in `launcher/src/lib/settings/profile.ts`), read from its launcher preset of
  that name. How it is applied and taken back is our own
  ([recommended-settings.md](recommended-settings.md#the-ps5-pro-preset)). Also the holds on two picture settings above
  which the picture breaks, with their variables, reasons and tests (`held`, `clamp_ultra_setting` in
  `crates/leonida-hle/src/settings.rs`), and the guard on local ray-traced shadows raised during a run.
- **Kestrel** (GPL-3.0), version 0.15: the early send of the copies queued before a submission to the copy queue
  (`LEONIDA_COPY_EARLY`, `crates/leonida-gpu/src/host.rs` `Host::copy_early`), reimplemented on our submission path.
- **[larp-more-better/larp-more-better](https://github.com/larp-more-better/larp-more-better)** (GPL-3.0-or-later),
  v0.6.2 (`a712fff`): its `V2_DESC_FAST` is the source of the descriptor paths without a lock
  (`LEONIDA_DESC_FAST`, `crates/leonida-gpu/src/descriptor/desc_fast.rs`): the ring of host copy
  changes read by sequence numbers in place of the mutex-guarded log (`stage.rs`), the atomic bitmap that hands out a
  view heap's dynamic slots (`host.rs`) and their tests, adapted. Written here: the switch, the counts and the minute's
  INFO line, the bound on how far back one view's check looks with `LEONIDA_STREAM_HISTORY`, and the test of a slot
  given back and taken again.
  v0.6.2 (`a712fff`): its `W4_GUEST_READ_FAST` is the source of the AVX2 copy of title memory read in place
  (`LEONIDA_GUEST_READ_FAST`, `crates/leonida-gpu/src/safecopy.rs`): the routine for every length
  (heads of 1, 2, 4, 8 and 16 bytes to a 32 byte boundary, 4 x 32 bytes a turn, the tail), the range of its copy
  instructions in the fault handler and the tests of its bytes and of its faults, adapted. Written here: the switch,
  the counts and the minute's INFO line, and the test that the plain and the fast copy agree.
- **Kelvaroq** (GPL-3.0-or-later), by the Kelvaroq contributors, `0.3.1-test.46` (`233b89f`): the calls on the title's
  host lists written down and made by threads of the layer's (`LEONIDA_DEFERRED_RECORD`, off by default,
  `crates/leonida-gpu/src/deferrec.rs`), from its `deferred_record.rs`, `recording.rs` and `record_workers.rs`: the
  stream of a list with its two sides, the chunks of 256 commands, who makes them (`Owner`), the help of a waiting
  submission, the longest list first, the raised thread, the sections recorded directly and the owned forms of
  barriers, texture copies and targets. Written here: the place they hold in our recorder (`Recorder`, so that no call
  site changes and one that has no method is recorded directly), the commands it has no counterpart for (indirect
  executions, clears, queries, markers and immediate writes as commands of their own), the allocator's `Closer`, the
  panic and drop paths, the counts' line and the tests.
- **Card memory** (`LEONIDA_CARD_HEAP_KINDS`, `LEONIDA_COPY_SLAB_REUSE`, `LEONIDA_BIND_SPARE_TRIM`,
  `LEONIDA_RT_COMPACT_PREBUILT`, `LEONIDA_RT_TRIM_TABLES`, `LEONIDA_SPARSE_FAST_IDLE`,
  `LEONIDA_COPY_ADMIT_RESERVE_MB`, `LEONIDA_PIECES_PAGE_RELEASE`): from
  [skuza-oss/vodka](https://github.com/skuza-oss/vodka) v0.7.7 (`41441a0`, `7132b81`, `f6426ea`, `6cf4b1b`, `a88725f`,
  `658fe2e`, `f5377c8`, GPL-3.0-or-later). `copyslab.rs` and `host/coldspare.rs` are its code and tests with the names
  changed; the compaction of prebuilt structures follows its design on the structure records here, itself adapted by
  VODKA from ka1qux's Clancy (`0d66ded8f507`). VODKA credits the small heaps and the fixed chunks to LarpCity (#5691,
  #5692).
- **[Kosko4578/yotikz](https://github.com/Kosko4578/yotikz)** and
  **[ka1qux/clancy-larp](https://github.com/ka1qux/clancy-larp)** (GPL-3.0-or-later): the idea of writing the fed
  graphics heap's announced ranges in place into a `GPU_UPLOAD` buffer instead of sending copies
  (`LEONIDA_FED_INPLACE`, `crates/leonida-gpu/src/cardwrite.rs`, `crates/leonida-gpu/src/heapfeed.rs`), and the
  host copies of buffer objects and of taken buffers likewise (`LEONIDA_HOSTCOPY_INPLACE`,
  `crates/leonida-gpu/src/shadow.rs`). The idea only: written anew here, no code taken.
- **[larp-more-better/larp-more-better](https://github.com/larp-more-better/larp-more-better)**
  (GPL-3.0-or-later): its `v0.6.2` (`a712fff`) is the source of four things: the count of fed-heap writes in
  flight that each send to the copy queue and each host submission waits out (`LEONIDA_FED_INPLACE_WAIT`), the fed
  heap's writes made outside the feed's lock, into upload memory (`LEONIDA_FED_STAGE_UNLOCKED`) and in place
  (`LEONIDA_FED_INPLACE_UNLOCKED`, `crates/leonida-gpu/src/heapfeed.rs`), the enqueue's batch shared with helper
  threads, with its tests (`LEONIDA_FED_INPLACE_HELPERS`, `crates/leonida-gpu/src/heapfeed/fastcopy.rs`), and the
  aligned AVX2 copy into write-combined memory, with two of its tests (`LEONIDA_FED_INPLACE_AVX2`,
  `crates/leonida-gpu/src/safecopy.rs`); written here: the switches, the counters, the store fence kept before a
  write leaves the count, the settle at a change of the card's own ranges, the write-only mapping the helpers go
  through and the other tests.
- The third-party notices inside the files (forks, ports and authors they name) are kept, with that port's own
  name replaced by this one's throughout the code.
- Leonida (`ItsNotRexed/Leonida`, now private) by NotRexed and contributors: the original project, which this
  repository continues.
- [VIctory](https://github.com/Marvisak/VIctory) by Marvisak and its contributors, and the forks whose commits the
  code names where it takes them: [trustno1-coder/VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA),
  [DexNom/VIctory](https://github.com/DexNom/VIctory),
  [Belobug/VIctory-Belobug-AMD](https://github.com/Belobug/VIctory-Belobug-AMD) and the cool_fox renderer. The pads
  written down and played back (`LEONIDA_INPUT_RECORD`, `LEONIDA_INPUT_REPLAY`,
  `crates/leonida-hle/src/modules/gameinput/tape.rs`) are adapted from trustno1-coder/VIctory-NVIDIA `1082df39e`.
- [Darner](https://git.gtahub.st/TrustNo1/Darner) by TrustNo1 (GPL-3.0-or-later): among others the `nv-profile`
  command (`crates/leonida-gpu/src/nvprofile.rs`), the low-commit warning (`crates/leonida-gpu/src/low_commit.rs`) and
  the mouse turning the camera without the stick (`LEONIDA_MOUSE_CAMERA`);
  the files name the Darner commits they follow.
- [Mesa](https://gitlab.freedesktop.org/mesa/mesa) (MIT): AMD's address library as Mesa ships it, followed by the
  texture layouts (`crates/leonida-formats/src/texture.rs`), and the GFX10 opcode names
  (`crates/leonida-shader/src/gfx10/opcodes.rs`, generated from ACO's `aco_opcodes.py`).
- [fast-bcpack](https://crates.io/crates/fast-bcpack) 0.2.0 (MIT OR Apache-2.0) by Sergey Aksenov, a fork of bcpack-rs by Ahmet Dedeler: the DirectStorage workers' BCPack decoding (`LEONIDA_FAST_BCPACK`, `crates/leonida-formats/src/bcpack_fast.rs`), with our decoder for the streams it refuses. It embeds, by its own notices: the rANS model tables and lane decoder of Microsoft's [silicon-rans](https://github.com/microsoft/silicon-rans) (MIT); the BC6H reconstruction of [gta6x](https://github.com/HolyRoses/gta6-explorer) by HolyRoses (MIT), with the public BC6H field layouts of [bcdec](https://github.com/iOrange/bcdec) by Sergii Kudlai (MIT or Unlicense); the BC2 reconstruction of [Xbox2Windows](https://github.com/R0Y00/Xbox2Windows) by R0Y00 and contributors (MIT); and the decoder of [bcpack-rs](https://github.com/Ahmet-Dedeler/bcpack-rs) by Ahmet Dedeler (MIT) it forks. Their licence texts are in `THIRD-PARTY-NOTICES.txt` at the root.
- [libdeflater](https://crates.io/crates/libdeflater) 1.27.1 (Apache-2.0), with `libdeflate-sys` and Eric Biggers' libdeflate (MIT) built from its C source: the DirectStorage workers' zlib inflate in one call (`LEONIDA_LIBDEFLATE`, `crates/leonida-hle/src/modules/dstorage.rs`), with zlib-rs for the streams it refuses. Licence texts in `THIRD-PARTY-NOTICES.txt`.
- [FidelityFX CAS](https://github.com/GPUOpen-Effects/FidelityFX-CAS) (contrast adaptive sharpening, MIT) by AMD: the
  algorithm of `LEONIDA_SHARPENING_MODE=cas` (`crates/leonida-gpu/src/sharpen.rs`), written again there, no file of
  AMD's taken. Written here: the shader, its linear HDR mapping and the isolated-pixel guard
  (`LEONIDA_SHARPEN_ISOLATED_GUARD`).
- [D3D12 Memory Allocator](https://github.com/GPUOpen-LibrariesAndSDKs/D3D12MemoryAllocator) (MIT) by AMD, vendored
  in `crates/leonida-gpu/d3d12ma/` with its licence and notices.
- The files the launcher downloads when a setting needs them come from their publishers' own releases, under their
  own licences, and are not in this repository: Microsoft's Direct3D 12 Agility SDK, NVIDIA's DLSS, Streamline and
  `nvngx_dlssnr.dll` (from NVIDIA's RTX Remix release), AMD's FidelityFX, Intel's XeSS and SDL3. Two community files
  come from their authors' own GitHub releases, not from NVIDIA: MFG Unlocker (`dashdogy/MFG-Unlocker`) and, only on
  request, the unsigned openNR build of `nvngx_dlssnr.dll`
  for RTX 20/30/40 cards, from the `NR-v0.10.11` release of `ShyVortex/dlss-unlocked`.
- **[larp-more-better/larp-more-better](https://github.com/larp-more-better/larp-more-better)** v0.6.3
  (GPL-3.0-or-later) is the source of four switches: the written pages of buffer objects
  (`LARP_BUFOBJ_DIRTY_UPLOAD`, here `LEONIDA_BUFOBJ_WRITTEN_PAGES`, `crates/leonida-gpu/src/watch.rs`, `shadow.rs`),
  the layer's texture uploads in one call with the title's lists (`LARP_WDDM_BATCH`, here `LEONIDA_SENDS_WITH_LISTS`,
  `host.rs`), three fifths of an 8 GB card for the streamed pool (`auto_stream_budget`, here
  `LEONIDA_STREAM_BUDGET_FIFTHS`, `pager.rs`) and a list's views of the fed heap's bytes used again
  (`LARP_DRAW_BYTE_VIEWS_CACHE`, here `LEONIDA_LIST_BYTE_VIEWS`, `draw.rs`). Written here: the whole object again
  after an upload that did not go up, the written pages of copies in card memory the CPU maps, the compute queue's
  mark moved behind the uploads sent with the lists, what a read needs of the list asked again when a view is used
  again, and the counts. Its pass over the view heap finds the slots a change names by a range index of its own
  (`WatchIndex`), which showed ours was worth having without the looks ahead (`LEONIDA_VIEW_PASS_INDEX`).
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), v0.7.7: the HLSL sources of twenty
  replacement shaders under `shaders/replace` (foliage, pedestrian mesh, full-screen vertex, sort and light
  programs) and their five includes. `0aa7934094794dbf` there is adapted from iws322112, LarpCity #183, by way of
  lucasreis1 and vodka-rdna #51.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** v0.7.7 (GPL-3.0-or-later), by skuza and its contributors,
  is the source of ten switches of the recording and submitting threads, with its tests: a table's
  records read together (`LEONIDA_TABLE_READ_BATCH`, `crates/leonida-gpu/src/descriptor.rs`), staged slots by record
  (`LEONIDA_STAGED_MEMO`, `draw/stagedmemo.rs`), transient tables' lists found again (`LEONIDA_TRANSIENT_TABLES`,
  `draw/transient.rs`), raw views used again and their buffers held once (`LEONIDA_TABLE_RAW_CACHE`,
  `LEONIDA_RAW_VIEW_HOLD`, `draw/rawviews.rs`), no wait for a staged view another thread makes
  (`LEONIDA_ENTRY_BUSY_DIRECT`, `descriptor/stage.rs`), a list's next host list taken at its reset
  (`LEONIDA_LIST_SPARE_LAZY`, `list.rs`), the card's clock on the host's own signals (`LEONIDA_CARD_CLOCK_SHARED`,
  `host.rs`), a submission sent in groups as they are prepared (`LEONIDA_SEND_AS_PREPARED`, `host/sendprep.rs`) and
  the views of slots made again together (`LEONIDA_REMAKE_BATCH`, `descriptor/host/remake.rs`). Written here: what each
  stands under in this tree's lists, the comparison of a table's list found with one built
  (`LEONIDA_TRANSIENT_TABLES=probe`), and a submission kept whole where a buffer object is under an open write lock.
  The fill of a table's constant view made once a list for the same title bytes until a title write in its order
  (`LEONIDA_TABLE_CONSTANTS_ONCE`, `crates/leonida-gpu/src/draw/constonce.rs`) is the idea of larp-more-better
  v0.6.2 (`a712fff`, GPL-3.0-or-later); written here on the list's refresh key, with its tests.
  A set of the render targets the host list has already left out (`LEONIDA_TARGETS_DEDUP`,
  `crates/leonida-gpu/src/draw/omdedup.rs`) is the idea of larp-more-better v0.6.2 (`a712fff`, GPL-3.0-or-later);
  written here on the views' records and host textures, with its tests.
  Its `bc78273` keeps render target and depth views made for the same texture and description; the idea behind
  `LEONIDA_TARGET_VIEW_CACHE` (`crates/leonida-gpu/src/draw/targetviews.rs`), written here per list rather than per
  thread, with the slots a set names kept from its own later views, and its tests.
  Its `2475487` is the source of the plain zlib reads kept across runs in the storage layer's store
  (`LEONIDA_DSTORAGE_STORE_ZLIB`, `LEONIDA_DSTORAGE_ZLIB_CAP_MB`, `crates/leonida-hle/src/modules/dstorage/store.rs`):
  their own budget, the key's place, the smallest size kept and the tests. The drive's free space kept (10 GiB) is this
  tree's. That it is off by default comes from its `fd610c0`, after players' freezes there.
  Its `9ae1b88`, `7fc23cf` and `658fe2e` are the source of the unused staging slots of ended threads given back
  (`LEONIDA_STAGE_EXITED_THREADS`, `sweep_mines` in `descriptor/stage.rs`), of the bounds on the spatial audio
  fallback's passes (`LEONIDA_AUDIO_FALLBACK_GUARD`, `crates/leonida-hle/src/spatial_fallback.rs`) and of the reports
  of a lost device that wait for no lock (`try_snapshot` in `host.rs`, `near_heaps`), with their tests.
  Of `658fe2e` too, the descriptor slots that let go of the alias pool's past placements (`LEONIDA_ALIAS_LET_GO`,
  `poolheap.rs`), and of `7fc23cf` the report of heap corruption made without the heap (`heap_report` in
  `crates/leonida-loader/src/crash.rs`), with their tests. Written here: the longer wait before a slot is tried again,
  and the guard of the lists named on two queues at once (`LEONIDA_LIST_TAKE_GUARD`), whose need its lists show.
  Its `db5079b` is the source of the audio threads' processors, power class and "Pro Audio" class
  (`LEONIDA_AUDIO_FAST_CORES`, `LEONIDA_AUDIO_HIGH_QOS`, `LEONIDA_AUDIO_MMCSS`, `modules/audiothreads.rs`), here for the
  XMA decoder and the title's own threads, this tree having no Opus or convolution workers. Written here: the priority
  given back to the title's threads that make sound (`LEONIDA_AUDIO_TITLE_PRIORITY`) and the count of holes.
  Of its storage layer too (`2475487`, `d494eb0`), with the tests: decoded zlib requests kept in memory, inflated into
  memory that is not initialised (`LEONIDA_INFLATE_CACHE_MB`), and failed reads tried again (`LEONIDA_DSTORAGE_RETRY`),
  both in `dstorage/inflate_cache.rs`; the buffers used again (`LEONIDA_DSTORAGE_SCRATCH`, `dstorage/scratch.rs`, itself
  after eyyun's work in larpcity/larp); the workers' priority by the read (`LEONIDA_DSTORAGE_PRIORITY`, `dstorage.rs`),
  here from below the title's threads up; and unmappings of empty ranges (`LEONIDA_XMEM_EMPTY_CLEAR`, `xmem.rs`). Of its
  `f5377c8`, the room uploads take while they are prepared (`LEONIDA_PIECES_ROOM_SPLIT`, `pieces.rs`).
  Its v0.7.3 is the source of the store's entries written in batches, with the tests (`LEONIDA_DSTORAGE_STORE_BATCH`,
  `dstorage/store.rs`), and its v0.7.6 of the samplers' level bias with an upscaler (`LEONIDA_MIP_BIAS`, off by
  default, `crates/leonida-gpu/src/mip_bias.rs`) and of the console samplers' secondary level bias added to the first
  (`LEONIDA_SECONDARY_MIP_BIAS`, `level_bias` in `crates/leonida-gpu/src/sampler.rs`), with their tests.
  Its v0.7.3 is also the source of the extra DirectStorage workers of a burst (`LEONIDA_DSTORAGE_BURST`, off,
  `crates/leonida-hle/src/modules/dstorage.rs`), of the recording threads held to the processors
  (`LEONIDA_SUBRENDER_BY_CORES`, off, `by_cores` in `apps/leonida/src/subrender.rs`), of the emptied heaps of placed
  buffers released later (`LEONIDA_HEAP_DEFER_RELEASE`, off, `crates/leonida-gpu/src/heapreap.rs`) and of the mip
  handles looked up under a shared lock (`LEONIDA_MIPS_SHARED_READ`, off, `crates/leonida-gpu/src/mips.rs`), adapted.
- The launcher downloads NVIDIA's `nvngx_latewarp.dll` (Reflex 2 Frame Warp), only on request, from the release
  `latewarp-310.7` of `skuza-oss/vodka-runtimes`, with the SHA-256 that project's launcher pins; NVIDIA's signature
  is checked too.
- **[TrustNo1/Darner](https://github.com/TrustNo1/Darner)** (GPL-3.0-or-later): its `f5456b63` is the source of the
  non-uniform handles of views picked by a first-lane read that helper lanes have their own value of
  (`LEONIDA_HELPER_HANDLES`, `Lower::helper_address` in `crates/leonida-shader/src/emit/lower.rs`) and of its test.
  Its `62dfe406` is the source of the frame pool stop at title+0x31f50 resumed once the pool's set-up has written its
  word (`resume_frame_pool` in `crates/leonida-loader/src/crash.rs`): the offsets, the bytes checked there and the
  resume point after the load. Written here: the handler, the bounded wait and the tests.
- **dilih's fork of larpcity/larp** (GPL-3.0-or-later), version 1.4.2 (`3cce948`): 64-bit integer compares and the
  carry of `v_mad_u64_u32` made dword by dword (`LEONIDA_DWORD_COMPARES`, `Lower::compare64`), which it credits to Tom
  Stefanou (`1c7f13e89`) and DILIH (`79c0c93f9`). Written here: one function for both, and the test over every compare.
- **[larp-more-better/larp-more-better](https://github.com/larp-more-better/larp-more-better)** v0.6.3
  (GPL-3.0-or-later): the sites of the ray programs' structure walks (`crates/leonida-shader/src/emit/sites.rs`,
  `emit/sites/`, 64 programs and 397 sites, with the site finder and the tests), their lowering to host ray queries
  (`emit/rayquery.rs`), the box test's slack (`emit/intersect.rs`, `bvh.rs`), the larger budget of the sites' proof
  (`structure_rt_sites` in `structure.rs`) and the lane's own descriptor picks (`resource.rs`), renamed. Left out: the
  triangle positions of shader model 6.10. Written here: the cache key's parts and `leonida translate --strict`.
  Also from it, with their tests: the local shadow atlas' layout, the submerged volume's columns, the decals' finite
  math and the point samples that round (`SHADOW_ATLAS_LAYOUT`, `SUBMERGED_VOLUME_COLUMNS`, `DECAL_FINITE_MATH`,
  `ROUNDED_POINT_SAMPLES` in `emit/by_hash.rs`, and what they do in `emit/lower.rs`), the code rules of twelve more
  programs (`emit/by_hash/code.rs`) with the LDS two of them take, four more programs of `IDLE_LDS_READS`,
  `IDLE_RAW_LOADS`, and the meeting of a one-wave group before it reads what a branch wrote
  (`one_wave_lds_meetings`), and the meetings two host waves leave out between fills and accesses at constant
  addresses (`lds_merged`), the shifts of raw views in the words of table lists (`PACKED_SHIFT_BITS`), and two console
  lanes to a thread where a console wave run in halves would wait or race (`Lowered::unsafe_split`).
  Compute programs' table lists and constants in their root (`select_root_constants`) follow its selection; the host's
  side is written here (`State::root_lists` in `crates/leonida-gpu/src/draw.rs`).
- **larp-more-better** (GPL-3.0-or-later), version 0.6.2 (`a712fff`): read for what it does on AMD cards; its copy
  queue without a global barrier on them is the same rule as `LEONIDA_COPY_QUEUE_BARRIER`. The card's own maximum,
  minimum and conversion to 16 bits there (`LEONIDA_OWN_FLOATS`, `max_min_in` and `f16_bits` in
  `crates/leonida-shader/src/emit/lower.rs`) are its `max_min` and `f16_bits`.
  Its version 0.6.3 is the source of the clean-up passes over a finished shader and of their checks
  (`crates/leonida-shader/src/emit/bitcode/`: `opt.rs` and `opt/`, `d2.rs`, `mesh_fold.rs`, `pass.rs`, `reuse.rs`,
  `uniformity.rs`, `uniform_analysis.rs`, `verify.rs`, and `pairs.rs`' group memory), of the programs they treat apart
  (`emit/tune.rs`) and of the interpreter that tests them, and the mesh programs' own vertex and
  primitive counts (`LEONIDA_MESH_EXACT`, `emit/meshexact.rs` and `emit/meshcounts.rs`), the legacy products without their zero test
  with the programs that keep it (`LEONIDA_FAST_MATH=flm3`, `LEONIDA_FLM3` before), the native 16-bit operations (`LEONIDA_NATIVE_F16`) and the wave sums
  through group memory after a loop each lane leaves on its own (`LEONIDA_JOINED_SCANS`), and 22 of the rules by program
  in `emit/by_hash/whole.rs` (its last three groups). Kept from here: the forms for AMD hosts, the branches on plain
  conditions, the grouped raw reads and the double-buffered exchanges. Left out: its passes that are off there.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its v0.4.5 (`81effbd`,
  `crates/larp-gpu/src/planes.rs`) divides the interface plane by its alpha before the sRGB to PQ conversion and
  weights it again after, which `crates/leonida-gpu/src/planes.rs` now does for the interface laid over an HDR10
  picture (a texel of alpha 0 adds nothing).
- **larp-more-better** v0.6.2 (GPL-3.0-or-later): it tells the player that
  Windows' hardware-accelerated GPU scheduling is off when Streamline refuses frame generation; the idea of that
  notice is from it, and `crates/leonida-gpu/src/fg_notice.rs` has its own wording and code.
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket: its `v0.6.2` (`a712fff`, `apps/larp/src/poolfull.rs`) is the source of the idea behind `LEONIDA_POOL_FULL_NULL` (`apps/leonida/src/pool_take.rs`): the `int3` the title's element-pool take runs on a full pool becomes a jump to its null return, which its callers test. Written here: the table entry, the checks of both sites, the switch and the count; the offsets are the title's, the same build on both sides.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza and its contributors (its issue #2752): its v0.7.7 (`658fe2e`, `crates/larp-gpu/src/shadow.rs` `near`) reads the tables of title memory copies for a device-removed report without waiting for their locks; `crates/leonida-gpu/src/shadow.rs` `near` now does the same, in its own code, with a poisoned lock still read.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `16cf2f1` (`apps/larp/src/hooks.rs` `aim_vignette`, `crates/larp-game/src/hooks.rs` `AimVignette`), which it credits to Darner's `vi_patch` (TrustNo1, GPL-3.0) after ZiZc3's VI-Patch for the PS5 build, is the source of the `no_vignette` option (`LEONIDA_NO_VIGNETTE`, `apps/leonida/src/hooks.rs` `no_vignette`, `crates/leonida-game/src/hooks.rs` `NoVignette`): the `jne` over the `spotmeter_aiming` and `spotmeter_fast` exposure profiles made a `jmp`. The same two places as this project's earlier `LEONIDA_VIPATCH_NO_VIGNETTE` (`1e43600e5`). Written here: the check of each profile's name hash before the write, and the option in `F1`. The same commit's `crates/larp-shader/src/emit/postfx.rs` (`vignette_branch`, which it credits to Darner after VIda and a VIctory build) is the source of the shape the option takes out of the composite's translation (`crates/leonida-shader/src/emit/vignette.rs`: the weight read at byte 0x220, its test with 0 and the `s_cbranch_scc1 +83` made an `s_branch`); rewritten here, with the cache key changed only for the programs it changes.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza and its contributors (its issue #2700 and pull request #3217): its v0.7.7 (`f87f5a6`, `apps/larp/src/hooks.rs` `instance_list`, `crates/larp-game/src/hooks.rs` `InstanceList`) is the source of `LEONIDA_INSTANCE_LIST_GUARD` (`apps/leonida/src/instance_list.rs`): the append to the title's instance array refused past its last 256 records, with at most 256 appends let through at once. The append's offset and bytes and the array's place are the title's, the same build on both sides. Written here: the module, the checks and the tests.
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket: its v0.7.0 (`862f596`, `crates/larp-shader/src/emit/by_hash.rs` and `emit/lower.rs`, with its test `tests/decal_resolve_reciprocals.rs`) is the source of the decal reciprocal guard kept to three machine offsets of the vectorized decal resolve (`DECAL_GUARDED_RECIPROCALS` in `crates/leonida-shader/src/emit/by_hash.rs`), its square roots staying guarded. Written here: the table, the lowering, the digest record and the test on hand-written words; the offsets are the program's, the same build on both sides.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza and its contributors: its v0.7.1 (`0585b40`, `crates/larp-shader/src/emit/by_hash.rs` `WATER_FALLBACK_LOADS` and `emit/lower.rs`), which it adapted from TibixDev's change in iceboerg00/larp-amd #720 (`d13781ef`), is the source of the ray ID check of the water's temporal resolve fallback searches (`RAY_CHECKED_TAPS` in `crates/leonida-shader/src/emit/by_hash.rs`, `Lower::ray_written` in `emit/lower.rs`): light fringes along the water at night. Written here: the table, the lowering, the digest record and the tests on hand-written words; the ten offsets and the two views are the program's, the same build on both sides.
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket: its v0.7.0 (`862f596`, `crates/larp-gpu/d3d12ma/D3D12MemAlloc.cpp` and `LOCAL-CHANGES.md`) found that a missed lookup in the TLSF search of D3D12 Memory Allocator 3.3.0 restarted the worst-case walk at the first list; `crates/leonida-gpu/d3d12ma/D3D12MemAlloc.cpp` now starts both list indices at `m_ListsCount`, as AMD's VulkanMemoryAllocator does in the same function. Written here: the change, the count of lists walked and the test (`texheap.rs`).
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket: its v0.7.0 (`862f596`, `crates/larp-gpu/src/safecopy.rs` `prefetch_range` and `crates/larp-gpu/src/fillclose.rs`) is the source of `LEONIDA_FILL_PREFETCH` (`crates/leonida-gpu/src/safecopy.rs` `prefetch`, `crates/leonida-gpu/src/fillclose.rs`): the sources of the fills at a list's close asked into the cache six fills ahead with `prefetcht0`, the leading lines and the next page's first line. Written here in these files' words: off by default behind a switch, the lines asked (an address every 64 bytes of the first 512, the last byte's line) chosen here, a timing line once a minute in every build for the A/B, and tests of our own.
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket: its v0.7.0 (`862f596`, `crates/larp-gpu/src/cardmem/trim.rs` and `trim/rules.rs`, itself adapted from Kelvaroq's `card_budget/trim.rs`, GPL-3.0-or-later) is the source of `LEONIDA_VRAM_AGE_TRIM` (`crates/leonida-gpu/src/agetrim.rs`, `mips.rs` `Store::age_offer`, `Store::age_drop`): a low-priority thread every 250 ms, pressure levels at 70, 80, 88 and 100% of the budget with idle ages of 60, 20, 5 and 2 s, a downward gap of 4 points, a byte goal per level, the oldest first under per-pass caps, and an age stretch of up to 4x when dropped objects come back within 30 s. Written here in this file's words, off by default, for the kept mip textures only; its trims of recreatable textures and of buffers' card copies, its urgent pass on a refused allocation and its heap drains are not taken.
- **[recompdev/tequila](https://github.com/recompdev/tequila)** (GPL-3.0-or-later), by recompdev: its v0.5.0 (`5ec53af`, `crates/larp-gpu/src/fence.rs` `wait_null_event_with`, `signal_coming`; `framewaits.rs` `signalled`) is the source of `LEONIDA_FENCE_COVERED_WAIT` (`crates/leonida-gpu/src/fence.rs` `wait_null_event_covered`, `announce`; `queue.rs` `signal`): the highest value a queue signal was asked for kept on the fence and lowered when the fence moves back, and a CPU wait without an event that such a signal covers left to that signal instead of settling every submission in the air, looked at again every 2 ms. Written here: the switch, off by default, a settle after 50 ms at most as a safety net, no spin or rewind sequence, and tests of our own.
- **[recompdev/tequila](https://github.com/recompdev/tequila)** (GPL-3.0-or-later), by recompdev: its v0.5.1 stutter work (`b24b3df`) is the source of these ideas, written here in these files' words with tests of our own: a finished DirectStorage read waking the workers refused for staging only when it gave staging back, and status entries written without a new map of failures (`e05e4e2`, `crates/leonida-hle/src/modules/dstorage.rs`, `LEONIDA_DSTORAGE_EXACT_WAKE`); the card memory figures kept by each thread while the frame's look holds (`fbb777c`, `crates/leonida-gpu/src/cardmem.rs`, `LEONIDA_FIGURES_PER_THREAD`); a `GetProcAddress` of a name no module of ours exports sent to the host without the image table's lock (`45bd135`, `crates/leonida-hle/src/modules/kernel.rs`, `LEONIDA_FAST_PROC_LOOKUP`); no query lock at the close of a list no query touched (`1ade8a5`, `crates/leonida-gpu/src/query.rs`); the copyback buffers' in-flight frames kept only for the diagnostics check (`8cda821`, `crates/leonida-gpu/src/copyback/buffers.rs`); the freed view slots held back for AMD cards looked up without one lock for all (`767c8b4`, `crates/leonida-gpu/src/slotfree.rs`; here sets split by record, theirs a bit map).
- **[recompdev/tequila](https://github.com/recompdev/tequila)** (GPL-3.0-or-later), by recompdev and the people its own credits name, a fork of [skuza-oss/vodka](https://github.com/skuza-oss/vodka) (GPL-3.0-or-later, by skuza), itself from larpcity/larp: its v0.5.0 (`5ec53af`, `shaders/replace/`) is the source of the whole set of replacement shaders in `shaders/replace` (124 sources, the `.hlsli` they include, the `.views`, `.interface` and promoted-binding declarations), taken whole on the maintainer's decision (2026-12-20). Within them, as their own comments credited: the two-query facing walk (`facing_walk.hlsli` and the programs that include it) adapted from clemthohere's NEAT v0.2.0 (GPL-3.0-or-later); the rig formula program `0aa7934094794dbf` from iws322112 and lucasreis1; the tiled shadow notes of `191ecaed66eea3b1` from jstBRA and ly05010419; the vector loads and cached view shifts of `trace_shadow_rays.hlsli` from ZerefDragnee1l; `6871d6e4b3ac9a10`, `6f225b641c5b0708` and `water_transmission.hlsli` from VODKA v0.7.7 (`b487da3`); the group liveness and barriers of `559d9f0184e15fe3`, `926c46bab3b86bd6`, `b8f3f7979d6bbc50` and `eae3498e6553afa8` from larp-more-better (cuddlyblanket). Its loader (`crates/larp-gpu/src/shader_replace.rs`, `retired_shaders.rs`) is the source of the retired list (`crates/leonida-gpu/src/retired_shaders.rs`) and of the host gates `WAVE32_ONLY` and `FACE_RIG` (`crates/leonida-gpu/src/shader_replace.rs`, `host_allows`). Written here: the renames to this layer's macros and crates, the heap slots written through `view_heap_layout.hlsli` (`NULL_SLOT`, `TITLE_LIMIT`, `HEAP_VIEW_SLOT` for its literals) so every compiled source keeps a 2,097,152-slot variant, the build leaving out retired sources, the `shadow-atlas-layout` mark, the default folder and the tests. Its `6318f669e4f17d65.pixel` (with its promoted-binding files) replaced our own version of that composite once the promoted bindings were here (2026-12-20).
- **[recompdev/tequila](https://github.com/recompdev/tequila)** (GPL-3.0-or-later), by recompdev, and **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: Tequila v0.5.0 (`5ec53af`, `crates/larp-gpu/src/shader_replace.rs` `read_cbvs`/`read_srvs`/`read_tsrvs`/`read_tuavs`, `apply`; `pipeline/host.rs`; `draw.rs`), after VODKA's `60e4ffd` (v0.7.2-dev, promoted bindings), is the source of the promoted bindings of a replacement shader (`crates/leonida-gpu/src/shader_replace.rs` `Promoted`, `pipeline/host.rs` `promoted_params`, `draw.rs` `State::promoted`): the `.cbvs`, `.srvs`, `.tsrvs` and `.tuavs` files beside a replacement, the views of the title's tables they name bound as root CBVs `b128+ space1`, root SRVs `t128+ space1` on 16 bytes and one-descriptor table views in `space2`, and the user-data dword of the raw views' shifts with its fields, kept as theirs so their sources build unchanged; also the host gate of `577248728544d74b` to NVIDIA. Written here: nothing promoted by the translator (a translation's interface and cache are as before), the dword of shifts under a code of its own (`USER_PROMOTED_SHIFTS`), every table view of a stage in one descriptor table of one range a view, the views made at each bind from the title's records (no per-stage cache, no CPU mirror heap) through this layer's root view, root SRV and table constant paths, views of nothing of the declared shape, and tests of our own.
- **[recompdev/tequila](https://github.com/recompdev/tequila)** (GPL-3.0-or-later), by recompdev, after **NEAT** v0.2.0 ([clemthohere/NEAT-Xbox-compatibility-layer](https://github.com/clemthohere/NEAT-Xbox-compatibility-layer), GPL-3.0-or-later), by clemthohere: Tequila v0.5.0 (`5ec53af`, `crates/larp-gpu/src/raw_shadows.rs`, its hooks in `dlss.rs`, `draw.rs` and `shader_replace.rs`, and `shaders/replace/raw/`), which adapts NEAT's raw shadows (its `crates/larp-gpu/src/raw_shadows.rs`, S3 `3693847`..`c460325`, A4 `0b50429`), is the source of `LEONIDA_RAW_SHADOWS` (`crates/leonida-gpu/src/raw_shadows.rs`, off by default) and of the raw programs in `shaders/replace/raw/`: while DLSS Ray Reconstruction upscales, the sun's and the lamps' shadow traces run raw versions with no history or spatial filter, their blurs pass the words on, and the helper passes between them are left out, each chain deciding at its first trace; `LEONIDA_SUN_LEAF_SHADOWS` for the raw sun traces' foliage test. The shader sources are taken whole, renamed to this layer's heap slots (`view_heap_layout.hlsli`) so each also builds for the 2,097,152-slot heap. Written here: the module in this file's words, Ray Reconstruction's frames told by this layer's evaluation (`crate::dlss`, `crate::rr::wanted`) in place of its G-buffer freshness, the raw programs read only with the switch on and checked against the host pipeline's bindings (`shader_replace::raw_code`), the build's `raw/` subfolder, and tests of our own.
- **[recompdev/tequila](https://github.com/recompdev/tequila)** (GPL-3.0-or-later), by recompdev, and **larp-more-better** v0.8.1 (`82a3657`, GPL-3.0-or-later), by cuddlyblanket, after **rickestrickster/larp** v1.3.0-rr-release (GPL-3.0-or-later), by rickestrickster (the source of both): Tequila v0.5.0 (`5ec53af`, `crates/larp-gpu/src/rrhit.rs`, `rrdecode.rs`, its call in `draw.rs` and the parameter in `dlss.rs`) and larp-more-better's `rrdecode.rs` (the 3x3 filter stopped at another depth or another normal, the sky and the lost rays at the far distance) are the source of `LEONIDA_RR_HIT_DISTANCE` (`crates/leonida-gpu/src/rr/hit.rs`, `rr/decode.rs`, `draw.rs` `observe_rr_hit`, `dlss.rs`, off by default): DLSS Ray Reconstruction is given how far the reflections' rays went (`DLSSD.SpecularHitDistance`). Taken: the program the copy is made at (`CS_TemporalResolve2_Opaque_FrameStatistics`), the place of its hit distance view and of the constant buffer that gives the active region's size, the copy of that region into a ring of textures of ours with the refusal of a size that cannot be told, the stamping of a copy with its frame, and the filter's weights and thresholds (the second port's). Written here: the copy's lifetime by shares held by the lists that name it, instead of a lease and a generation per slot (`rr/hit.rs`), the filter as a second variant of the guide decode shader used only by the frames that have a copy (the pass that always was is unchanged), the switch and the lines said, and tests of our own, among them the variant's output on the software adapter against a model in Rust. The corpus was read for the program's views (its disassembly); nothing of it is kept here.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after frizzynero's Whiskey v0.1.1 (GPL-3.0): its `599d6c4` (v0.8.0) is the source of `LEONIDA_SUN_TILE_PACK` (`crates/leonida-shader/src/emit/by_hash.rs`, `SUN_TILE_PACK`): the two words that keep the upper field of each sun shadow tile's packed flags inside its byte in `2f03a2df10503cef`. Written here: the table beside `CODE`, the switch (on) and the tests in this file's words.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after notgoodatstocks' vodka#4879 and JAXE (`MrEikka/jaxe`, `735b23a27d`): its `339b188` (v0.9.0) is the source of the half conversion of the CPU's primitive corners rounding to nearest even and keeping a NaN (`crates/leonida-gpu/src/primitive.rs`, `f32_to_half`). Written here: the rounding in this file's words and tests of our own, a round trip of every finite half among them.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after smasimar's vodka#4312: its `37b2b2a` (v0.9.0) is the source of the texture release that goes on past the title's flag-0x40 assert (`apps/leonida/src/mips.rs`, `release`): the assert is an `int3` then a jump back into the release, so the release is finished and the memory left to its owner, with one warning, instead of stopping the process. Written here in this file's words.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after HombaGay420's vodka#4782: its `be53e45` (v0.9.0) is the source of `LEONIDA_FIRST_CHANCE_LIMIT` (`crates/leonida-loader/src/crash.rs`, `first_chance`): a lock-free table of 64 faulting instructions, eight full first-chance reports of an access violation per instruction and then a line at each power of two; other codes always reported. Written here: the switch (on), read once at install, and the tests in this file's words.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after larp-more-better v0.8.0 (GPL-3.0-or-later): its `8c0a147` (v0.9.0) is the source of `LEONIDA_ALLOW_TAA_OFF` (`crates/leonida-hle/src/settings.rs`, `jitter_kept`; `crates/leonida-gpu/src/dlss.rs`, `external_requested`): a `taa = 0` of ours kept out of the title's block while DLSS or FSR is to upscale, the title's positive value or 1 written instead, since the title jitters its camera only with TAA on. Written here: the check at both places our values enter the block, the upscaler asked for rather than the one last taken, and tests of our own; the re-queue at a live switch is not taken.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `12b4397` and `2f8e90c` (skuzadev) are the source of `LEONIDA_SL_REFLEX_SLEEP` (`crates/leonida-gpu/src/reflex.rs`, `sl_sleep_now`): no `slReflexSleep` while DLSS frame generation runs through an unlocker, unless Reflex limits the frame rate, the mode and markers kept. Written here: `auto` opt-in (the default sleeps every tick, as before), the unlocker told by an external MFG Unlocker or an RTX 20/30, and tests of our own.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `a38d381` (v0.8.2, after its reports #4149 and #4322) is the source of the RTX 50 exception of `LEONIDA_RT_COMPACT_PREBUILT`'s default (`crates/leonida-gpu/src/perf_flags.rs`, `compact_prebuilt_by_default`): no compaction of the prebuilt bottom levels by default on a Blackwell card, where the copies were reported to lose the device; `1` still turns it on. Written here with this layer's card detection (`crate::mfg::arch`) and a test of our own.
- **[recompdev/tequila](https://github.com/recompdev/tequila)** (GPL-3.0-or-later), by recompdev, after **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later, its #4057): its `6e6c3fd` (v0.5.2) is the source of the mean of the nine local shadow samples, in place of their sum, in `shaders/replace/b1eb5db361c10621.compute.hlsl` and `c07823591d4c66c0.compute.hlsl`. Written here: the comments and the test.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after sanleesam's, pedrovl97-netizen's and fromthemoonx's work and 1tsethan's report on larpcity/larp#3450: its `31c12b6` and the hair part of `2d2073b` (v0.9.0-rc.4, `crates/larp-gpu/src/hairtables.rs`) are the source of `LEONIDA_HAIR_TABLES_NOW` (`crates/leonida-gpu/src/hairtables.rs`), with the tests. Written here: the switch, the program's flag in our host pipelines and the notes.
- **[larp-more-better/larp-more-better](https://github.com/larp-more-better/larp-more-better)** v0.8.1 (`82a3657`, GPL-3.0-or-later), after Htaie's **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)**#4020 (`65c272d`, GPL-3.0-or-later): its `read_levels` and `record_pieces` (`crates/larp-gpu/src/mips.rs`) are the source of `LEONIDA_MIPS_REPAIR` (`read_levels`, `note_pieces` in `crates/leonida-gpu/src/mips.rs`) and of its tests' cases. Its guard of a complete texture was here already (`LEONIDA_MIPS_KEEP_COMPLETE`); its rule for 3D textures is left out. Written here: the switch, the count and the tests without a card.
- **[recompdev/tequila](https://github.com/recompdev/tequila)** (GPL-3.0-or-later), by recompdev: its `24d0938` (v0.5.2, constants read past the size of the view bound) and **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)**'s `c29e142` (v0.9.0-rc.4, zeros in the unused tail of the copies, GPL-3.0-or-later) are the source of the idea of `LEONIDA_CONSTANTS_END`. Written here: `crates/leonida-gpu/src/draw/constend.rs` and its tests, for constants read in place through our table lists.
- **[recompdev/tequila](https://github.com/recompdev/tequila)** (GPL-3.0-or-later), by recompdev: its `bf175f3` (v0.5.2, fallback texture views made again after a mip handle's exchange) is the source of `LEONIDA_SINGLE_VIEWS_FRESH` (`single_stands` in `crates/leonida-gpu/src/draw.rs`) and of its test's case. Written here: the change log we have already in place of a version a handle.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its #2566 (MiB119, `a5b88dd`, `47c8e38` and `06fb0ae`, v0.9.0; `crates/larp-gpu/src/frame/framepace.rs`) is the source of the idea of `LEONIDA_FRAME_PACER` (`crates/leonida-gpu/src/frame/pacer.rs`): the blocking wait for the flip held longer while the title runs under its cap, by a target learnt from the intervals between releases, counted from the last intended release after a small oversleep and from the actual one after a late frame, forgotten after 250 ms, bounded by 50 ms and off during frame generation. Written here: the controller (a target just under the mean interval shown instead of one 3 % over it raised by late frames), no hold for frames that are even already, a hold that costs frames noticed and given up for a while, the switch (off by default), the menu's texts and the tests with a model of the title's threads.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza and its contributors: its fast maths, as they stand in v0.9.0-rc.4 (`2c10381`; `crates/larp-shader/src/emit/`: `FAST_MUL_LEGACY`, `FAST_FP` and `CLASS_CONE_MUL` in `mod.rs`, `bitcode.rs`, `bitcode/opt.rs`, `lower.rs`, `shader.rs`), are the source of `LEONIDA_FAST_MATH=full` (`crates/leonida-shader/src/emit/bitcode/opt/fast_math.rs`, and the median, sine, extrema, 16-bit rounding and legacy product of that mode in `emit/lower.rs`) and of the cards that take fast maths by default (`emit/passes.rs` `fast_math_card`, `emit/amd.rs` `rx_9000_device`). Commit by commit: `15818ed` (the host's product for the legacy one) and `99b03b8` and `175d868` (the fast flags, the card's own operations, the folds), v0.1.0; `c3fd1d4` (v0.1.0) and `efcd2ae` (v0.4.0), which keep the position and the depth as written, after skinned people showed black spots; `f9586a2` (v0.4.0), which keeps what a test for an infinity or a NaN reads and what follows a quotient, a logarithm or a root, after the water's foam spread over the sea, and the bound of a fraction; `0585b40` (v0.7.1), the cone walked before the local marks, after Arkenoz's vodka#1141 (`1dad346e`), and no fast maths on the Radeons but the RX 9000 (ids `7550` and `7590`), after VGLALALA's vodka-rdna#76 (`91aa79c`); `60e4ffd` (v0.7.2), the class tests' cone, the finer bounds, the later removal of zero tests and the null vector's normalisation. Written here: the rules in this file's words on this translator's modules, float modes under one switch keyed by the mode in effect, the products a class test reads kept exact in the later removal too, the class tests and the translation's own tests for a NaN found in the integer code this translator makes of them, the ray tests and the hit normals of ours kept exact, the clip and cull distances among the exact outputs, the programs that keep their rounding (`by_hash::OWN_ROUNDING`) and those that compute with infinities (`by_hash::SOUND_LEGACY_MULS`), the counts over a book (`tests/fast_math_book.rs`) and tests of our own.
- **[recompdev/tequila](https://github.com/recompdev/tequila)** (GPL-3.0-or-later), by recompdev: its `fd7a1c7` (v0.5.2) is the source of the alias pool's tiles kept at their offsets across addresses with no page and pages mapped twice (`page_slots` in `crates/leonida-gpu/src/poolheap.rs`, `covered_pages` in `poolheap/apart.rs`), with the case of its tests. Written here: the places as options in both of our tile layouts, the count in the pool's line and the tests.
- **[recompdev/tequila](https://github.com/recompdev/tequila)** (GPL-3.0-or-later), by recompdev: its `0f20cf2` (v0.5.2) is the source of the bound on the texture shapes kept and of their release outside the lock (`Shapes`, `keep_shape` in `crates/leonida-gpu/src/texevents.rs`), the same 4096. Written here in this file's words, with a test of our own.
- **[recompdev/tequila](https://github.com/recompdev/tequila)** (GPL-3.0-or-later), by recompdev: its `5f62b8b` (v0.5.2) is the source of DirectStorage's copies waiting for the drive given back where memory runs out, and of the work buffers asked for once more after that (`release_queued` in `crates/leonida-hle/src/modules/dstorage/store.rs`, `take_or_release` in `scratch.rs`), with the case of its tests. Its count of the first stage's output in the staging was here already.
- **[recompdev/tequila](https://github.com/recompdev/tequila)** (GPL-3.0-or-later), by recompdev: its `4c2fc50` and `702ab48` (v0.5.2) are the source of the read backs that write the texels copied and no others, at the title's corner and with the source level's own size (`PlacedFootprint::read_back` in `crates/leonida-gpu/src/resource.rs`, `read_back` in `list.rs`), with the cases of its tests. Written here: a host buffer of the copied texels alone, one a slice where only part of each is copied, so that what lands them (`host.rs`) is unchanged.
- **[recompdev/tequila](https://github.com/recompdev/tequila)** (GPL-3.0-or-later), by recompdev: its `e62f0c2` (v0.5.2, card memory the account missed) is why ours was gone through for the same: the pictures without the interface that Streamline's and XeSS's frame generation keep are now counted (`crates/leonida-gpu/src/slfg.rs`, `xefg.rs`). Its panel's texts have no use here.
- **[recompdev/tequila](https://github.com/recompdev/tequila)** (GPL-3.0-or-later), by recompdev: its `b46acf2` (v0.5.2) is the source of the mirrors' constants bound in the last piece of a split lighting phase only once the first is past what they are made from (`mirrors_here` in `apps/leonida/src/subrender/split.rs`, `LEONIDA_PHASE_SPLIT=3` or `4`). Its shared copy of the weights has no use here, where each piece works them out, and its phase 11 split was off here already.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `1b022a5` (v0.9.0; its #3920, by Cheetostain) is the source of the host's zero added to the row the generated quad mask stage reads its mask at, on NVIDIA (`quad_mask_dword` in `crates/leonida-shader/src/emit/mod.rs`), with the test's container. Its other half (derivatives kept lane-dependent) is not taken: our passes leave them out already.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `02b49c4` (v0.9.0; its #4684, by fromthemoonx) is the source of the specular colour's decode in the material masks, `x^2 * (2 - x^2)` (`shaders/replace/f0c91b4d2578f5bf.compute.hlsl`), and of its test. Ray reconstruction's guides had it here already.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `968eb93` (v0.5.0; its #142, by nuntax) is the source of the raw loads that keep their start in the translator, where only their unused last components go (`narrow_raw_loads` in `crates/leonida-shader/src/emit/bitcode/reuse.rs`), which it did for white cutscenes on RTX 50 cards. A precaution here: no program met had such a load.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza (skuzadev), v0.9.0: the source of
  - `LEONIDA_STAND_PREFETCH` (its `d1bcdd2`; `ahead` in `crates/leonida-gpu/src/draw/stagedmemo.rs`, `prefetch` in `crates/leonida-gpu/src/descriptor/stage.rs`);
  - `LEONIDA_DESCRIPTOR_COARSE_STRIPES` (its `e0a93bd`; `stripe_by` and `copy_slots` in `crates/leonida-gpu/src/descriptor.rs`);
  - `LEONIDA_PIECES_READ_IN_PLACE` (its `72b2921`; `read_system` in `crates/leonida-gpu/src/pieces.rs`);
  - `LEONIDA_SKIP_TITLE_CLWB` (its `34f5be7`; `written_back` in `apps/leonida/src/heap_events.rs`);
  - the count of placed views left to texture objects in diagnostics builds alone (its `7d50450`, after Davery239's vodka#3592; `crates/leonida-gpu/src/texevents.rs`, `left`).

  Its `5d661a0` keeps transient tables through streaming too; `LEONIDA_TABLES_KEPT_STREAMING` was written here without it, by the count our standing lists go by, for the staged slots kept by record as well. Written here: the code in these files' words, the switches and the tests.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after uttogg's vodka#3051, iPixzl's vodka#3186 and #3666 and ZakME's larp-more-better#245: `apps/larp/src/subrender.rs` of its v0.9.0-rc.4 is the source of three corrections of the split render phases (`apps/leonida/src/subrender/split.rs`): a viewport for each piece of the lighting (`on_light_vp` and its stub), the last of four pieces held until the first has left the title, and the use of the scene's colour stated again for the second piece of phase 11 (`track_scene_colour`). Written here: the wait as one more of our turns, its place in the model of the orders, and the tests' words.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after BUZZARDGTA's vodka#4360 and Obuk0's barrier: its `ae22008` (v0.9.0-rc.4) is the source of `LEONIDA_FAR_WINDOWS_WAIT` (`Wait::FarWindows` and `is_far_windows` in `crates/leonida-gpu/src/barriers.rs`): the global barrier from the culling's writes to the indirect arguments and the shaders' reads, ahead of each indirect draw of the distant windows' pixel program. Written here: the program known once a pipeline (`HostPipeline::far_windows`), the site in the barrier counts, the tests.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `fabbe24` (v0.9.0, vodka#4814) is the source of DLSS-G's resources freed when frame generation is turned off (`let_go` in `crates/leonida-gpu/src/slfg.rs`). Written here: freed once, also where DLSS-G was off for a menu already, kept through menus, loads and off-and-on cycles; the tests.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after **larp-more-better** v0.8.0 (`b72e757d06`, GPL-3.0-or-later): its `eb7f416` (v0.9.0) is the source of `LEONIDA_FG_PACER_TIMER` (`crates/leonida-gpu/src/fgclock.rs`): the generated pictures' waits on a high-resolution timer with an event that ends them, a bounded spin and the condition variable behind them. Written here for every generator the layer paces itself, with waits that only look at the card left unspun; the tests.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after HombaGay420's vodka#2656: its `42d8d12` (v0.9.0) is the source of `LEONIDA_PSO_FIRST_BIND_LOCK` (`crates/leonida-gpu/src/pipeline/first_bind.rs`): one thread binds a new pipeline first, later binds take one load. Written here: the locks shared by address, the tests.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after VGLALALA's vodka#4657: its `43ba8a2` (v0.9.0) is the source of the waits between two tries of a DirectStorage read Windows refused for want of memory (`read_exact_waiting` in `crates/leonida-hle/src/modules/dstorage.rs`), their lengths and the errors they are for.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after tckqt's vodka#4641 (with HombaGay420): its `098ee80` (v0.9.0) is the source of the crash log's records written whole (`append_record` in `crates/leonida-loader/src/crash.rs`) and of the test with threads that fail together.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza: its `e0a1e09` (v0.9.0-rc.4, vodka#4897) is the source of the warning where RivaTuner Statistics Server is in the game with DLSS frame generation (`warn_of_rtss` in `crates/leonida-gpu/src/slfg.rs`). Said here when Streamline's swap chain is made and when its frame generation goes on.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after hajrs' vodka#1272 and ZerefDragnee1l's larpcity/larp#4133: its `b3f0dd0` (v0.9.0) is the source of the plain samplers past the title's kept as made (`null_slots` in `crates/leonida-gpu/src/descriptor/host.rs`), and of the null block no larger than the fill.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after ryacos' vodka#4202: its `8ba2f2c` (v0.9.0) is the source of `LEONIDA_RR_HOLD_FRAMES` (`RrPicture` in `crates/leonida-gpu/src/dlss.rs`): the last picture kept over a miss of at most two presents while Super Resolution's feature is not there, and of its test's cases.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after justlacia's vodka#4687: its `0494fe7` (v0.9.0) is the source of XeSS frame generation's multiplier cleared on a plain or failed present (`noted` in `crates/leonida-gpu/src/xefg.rs`) and of its test.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after Kal0s-design's vodka#2074 and yadavsachinX's vodka#4703: its `130089c` and `2ee1ff2` (v0.9.0) are the source of the light bar's colour refused where it is no six hexadecimal digits and of a trigger's release sent once more where its report did not go out (`parse_lightbar_color` and `Unreleased` in `crates/leonida-hle/src/modules/gameinput/playstation.rs`), and of their tests' cases.
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after **larp-more-better** v0.8.0 (`b72e757d06`, GPL-3.0-or-later): its `a73b329` (v0.9.0) is the source of `LEONIDA_FG_FORMATS` (`typed_formats` in `crates/leonida-gpu/src/slfg.rs`): the typed formats of DLSS-G's options, given again when they change. Written here: off by default, and changed while the game runs with the other settings of a comparison (`Compared` in `crates/leonida-gpu/src/dlssfg.rs`).
- **[skuza-oss/vodka](https://github.com/skuza-oss/vodka)** (GPL-3.0-or-later), by skuza, after manustik's vodka#4719: its `09726bb` (v0.9.0) is the source of the halves of split barriers kept beside a full one (`is_split` in `crates/leonida-gpu/src/barriers.rs`). Written here: kept from every other barrier that covers them too.
- **[Kosko4578/yotikz](https://github.com/Kosko4578/yotikz)** (GPL-3.0-or-later), by Kosko4578: its `5903495` and `b72499a` (v4.0) are the source of the list of pixel programs that read their tables' lists through a root constant buffer (`crates/leonida-shader/src/emit/by_hash/root_lists.rs`, `LEONIDA_ROOT_TABLES_PIXEL`), measured there on an RTX 4060. Compute programs read theirs so here already (`LEONIDA_ROOT_TABLES`), a buffer a table instead of one window over all of them; written here: the same way for the listed pixel programs, the lists of their pipelines put on 256 bytes, three full-screen programs of our own in the list, the tests.
- **[ka1qux/clancy-larp](https://github.com/ka1qux/clancy-larp)** (GPL-3.0-or-later), by devGiancarloP (its PR #1403): its `34b4b6b` (v1.11.0) is the source of `LEONIDA_VRAM_RESERVE` (`crates/leonida-gpu/src/cardmem/reserve.rs`): the card's memory asked of the system as the process's own, what is asked for, when it is asked again and when it is given up. Written here: an adapter of the module's own, the margin's line for a small card, a test on the device.
- **[Kosko4578/yotikz](https://github.com/Kosko4578/yotikz)** (GPL-3.0-or-later): its `c665af6` is the source of `LEONIDA_BARRIER_GROUPS` (`title_transitions` in `crates/leonida-gpu/src/barriers.rs`, `barrier` in `crates/leonida-gpu/src/list.rs`): the legacy transitions of one barrier call of the title's recorded as one texture group, one host barrier call in place of one each. Written here: the switch, on by default, and the transitions kept in the title's order.
- **[VictoryX-dev/Revive](https://github.com/VictoryX-dev/Revive)** (GPL-3.0) and **[luannzin/port-gellhorn](https://github.com/luannzin/port-gellhorn)** (GPL-3.0): the reports behind `LEONIDA_UPSCALER_RESET_LATER` (`reset_later` in `crates/leonida-gpu/src/dlss.rs`): on AMD cards most lost devices in players' logs came one to three seconds after a change of upscaler in play, and a live change kept the old size's memory. Written here, without their code: the wait for the next start on AMD by default, a reset of the title's own keeping what was taken, the settings' notice, the tests.
- **[TrustNo1/Darner](https://github.com/TrustNo1/Darner)** (GPL-3.0-or-later): its `973d06ff` (trustno1-coder) is the source of the title's frame-stall break at title+0x2279daa stepped over (`frame_stall_break`, `step_over_frame_stall` in `crates/leonida-loader/src/crash.rs`): the place, what the title's code does after it, and the cards it was seen on. Written here: the code known by its print, the counted log line and the tests.
- **[TrustNo1/Darner](https://github.com/TrustNo1/Darner)** (GPL-3.0-or-later): its `d46271c9` (trustno1-coder) is the source of the title's limit on the camera's turn between two frames taken out (`LEONIDA_TURN_LIMIT`, `turn_limit` in `apps/leonida/src/hooks.rs`, `crates/leonida-game/src/hooks.rs`). It credits the finding to SASKOMANDO (SAS CNF LARP LAUNCHER 1.4.2, GPL-3.0, `3c3ed03`) and the patch to moistman7 (larpcity/larp pull request 3362, GPL-3.0-or-later). Written here: the code known by its print, the switch's words and the tests.
- **[TrustNo1/Darner](https://github.com/TrustNo1/Darner)** (GPL-3.0-or-later): its `37806cbd` (trustno1-coder) is the source of the generated pictures left out of a frame whose history starts anew (`LEONIDA_FG_RESET_KEPT`, `crates/leonida-gpu/src/dlssfg.rs`). Written here: on both ways of showing, the switch and the test.
- **[TrustNo1/Darner](https://github.com/TrustNo1/Darner)** (GPL-3.0-or-later): its `4d2c35a2` (trustno1-coder) is the source of the title's own id and storage size standing in for a missing `MicrosoftGame.config` (`Title::beside` in `crates/leonida-hle/src/runtime.rs`). Written here: one reader for the three places that read the file, an id kept where only the size is missing, and the tests.
- **[TrustNo1/Darner](https://github.com/TrustNo1/Darner)** (GPL-3.0-or-later): its `f2ac2531` (trustno1-coder) is the source of a streamed texture made on the storage worker where its read lands (`LEONIDA_MIPS_TEXTURE_AHEAD`, `landed` in `crates/leonida-gpu/src/mips.rs`).
- **[TrustNo1/Darner](https://github.com/TrustNo1/Darner)** (GPL-3.0-or-later): its `5353ce58` (Khaled Abbas, halidrauf) is the source of the small categories of the title's streaming pool kept whole when the pool is lowered (`category_budget` in `crates/leonida-gpu/src/pager.rs`). Written here: the rule by a category's size, for both consoles' pools, and the test; its smaller limit for the card's copies is not taken.
- **[TrustNo1/Darner](https://github.com/TrustNo1/Darner)** (GPL-3.0-or-later): its `a6b2831f` (Jesper-Andersson) and `b5efc9e3` (andrewpozdnakov7-jpg) are the source of DLSS's jitter phases rounded up (`phase_count` in `crates/leonida-gpu/src/dlss.rs`).
- **[TrustNo1/Darner](https://github.com/TrustNo1/Darner)** (GPL-3.0-or-later): its `01760cfa` (Jesper-Andersson) is the source of an SDR range written where the title asks for HDR and does not get it (`SDR_RANGE` in `crates/leonida-hle/src/modules/display.rs`), and its `75bc2fe2` of the HDR values read from the display that holds the game's window (`display_of` in `crates/leonida-gpu/src/hdr.rs`). Written here: the window found among this process's own; its watch for a display changed in play is not taken.
- **[TrustNo1/Darner](https://github.com/TrustNo1/Darner)** (GPL-3.0-or-later): its `b8b2658e` (andrewpozdnakov7-jpg, after Nyutt's pull request 659 and holoslicer's 538) is the source of a frame wait of no time that does not sleep (`wait` in `crates/leonida-gpu/src/frame.rs`).
- **[TrustNo1/Darner](https://github.com/TrustNo1/Darner)** (GPL-3.0-or-later): its `57b3ffe0` (trustno1-coder) is the source of the title's calls that turn Windows' wake boost off answered and not passed on (`LEONIDA_PRIORITY_BOOST`, `crates/leonida-hle/src/modules/placement.rs`), off by default here.
- **[TrustNo1/Darner](https://github.com/TrustNo1/Darner)** (GPL-3.0-or-later): its `b54488bf` (trustno1-coder, after SergeAx's pull request 859) is the source of GPU upload heaps asked for on a Windows before 11 24H2 (`ask_for_upload_heaps` in `crates/leonida-gpu/src/hwinfo.rs`). Written here: only with the runtime we carry, one line at the start, and the test.
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket: its `v0.8.1` (`82a3657`, `crates/larp-gpu/src/sampler.rs`) is the source of "anisotropic point" at a ratio of 1 made as point sampling (`Fields::host` in `crates/leonida-gpu/src/sampler.rs`); its 16x filtering by default is not taken.
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket: its `v0.8.1` (`82a3657`, `crates/larp-gpu/src/rt.rs`, `drops_unbuilt_default_for_vendor`) is the source of ray query dispatches over structures nothing has built dropped on Intel cards too (`LEONIDA_DROP_UNBUILT_RT`, `crates/leonida-gpu/src/rt.rs`).
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket: its `v0.8.0` (`b72e757`, `crates/larp-shader/src/emit/by_hash/cube_arrays.rs`; also in VODKA's v0.7.7) is the source of the far lamps' light profiles sampled as the cube array they are (`LEONIDA_CUBE_ARRAYS`, `CUBE_ARRAYS` in `crates/leonida-shader/src/emit/by_hash.rs`, `cube_face_and_slice` in `lower.rs`): the six programs, and the face operand as the face plus 8 times the slice. Written here: the shape by the program being lowered, the operand parted before the direction is made, for gradients too, the switch in each program's own key, and the tests.
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket: its `v0.8.1` (`82a3657`, `crates/larp-hle/src/crashguard.rs`) is the source of a child entity with no function table passed over (`LEONIDA_CHILD_GUARD`, `apps/leonida/src/child_guard.rs`, `ChildGuard` in `crates/leonida-game/src/hooks.rs`): the two places and where each goes on. Written here: the stubs that also count, their distances worked out from the table, the title's code named by its length and hash, and the tests.
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket: its `v0.8.1` (`82a3657`, `crates/larp-hle/src/recguard.rs`) is the source of the title's record sets kept from passing their 16-bit sizes (`LEONIDA_RECORD_SET_GUARD`, `apps/leonida/src/record_sets.rs`, `RecordSets` in `crates/leonida-game/src/hooks.rs`): the defect, the four functions, a set's fields, and dropping the oldest records with the title's own functions. Written here: only records of the kind that is never replaced are dropped, a lower limit that leaves room for the others, one pass with no memory taken, and the tests; its counts and its report mode are not taken.
- **larp-more-better** (GPL-3.0-or-later), by cuddlyblanket: its `v0.8.1` (`82a3657`, `crates/larp-hle/src/modules/audio/spatial.rs`, its issue #275) is the source of the side channels asked for as rear ones on a 5.1 output with rear speakers (`LEONIDA_AUDIO_51_REAR`, `crates/leonida-hle/src/rear_speakers.rs`): the defect, the output it is on and the two methods. Written here: nothing is hooked on any other output, the device looked at where the title sets its sound up, and the test that calls through stand-in objects; its measurements of the sound are not taken.
