# Credits in detail

What Mandy takes from each project, file by file. The short list is in the README's Credits section.

- **[larpcity/larp](https://github.com/larpcity/larp)** (formerly `gamingwithhomie/larp`, GPL-3.0-or-later), by
  gamingwithhomie and the people its own credits name, itself based on CNF's original source (commit
  `1c2a608`) and on [VIctory](https://github.com/Marvisak/VIctory): the whole layer of this branch comes from
  its `v1.3.0` release (`f2d29fe`), renamed. Used with its maintainer's written agreement.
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
- **[XCL](https://github.com/xcl-dev/xcl)** (GPL-2.0-only), by ivall and the XCL team: the decoder of the console
  CPU's instructions and the emulation of those a PC's CPU lacks (`crates/leonida-loader/src/console_insn.rs`)
  are based on its work, and its Direct3D 12 work was read for how the title behaves under another layer.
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
  #729), and the formats kept on their own (`LEONIDA_ALIAS_OWN`, off by default here) with the layout made again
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
  (`LEONIDA_PHASES_LONG_FIRST`, on by default since 2.0.8, `apps/leonida/src/subrender/longfirst.rs`): the choice of the
  longest ready task at the moment a recording thread takes one (its `lpt_worker_lock_and_pick`), the phases' moving
  average (`ema_blend`) and the two threads that keep the title's order (`hoist_room`), adapted. Written here: the
  margin between near equals, the keyed table, the order kept for the view heap's buffer pass
  (`crates/leonida-gpu/src/phaseorder.rs`), the raised priority as a guard (`LEONIDA_PHASE_PRIORITY`, after its idea
  of a boost for the lighting phase) and the model of the title's queue in the tests.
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
- **[GTA VI NativeDB from ScriptHook VI](https://github.com/modpapi/scripthook-vi)**
  ([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)), by modpapi: the vehicle names, models and keys of
  the F4 menu (`crates/leonida-menu/src/vehicles.rs`), from its `vehicles.tsv` for build 1.0.2.1, converted to a
  table; the weather names of the F4 menu come from its lists, and the natives it calls follow the forms its
  trainer uses.
- **[MrEikka/jaxe](https://github.com/MrEikka/jaxe)** (GPL-3.0), by MrEikka: the native Intel XeSS frame
  generation (XeFG with XeLL, `crates/leonida-gpu/src/xefg.rs`) is ported from its `crates/jaxe-gpu/src/xefg.rs`.
  Intel's XeSS SDK DLLs are not part of this repository: the launcher downloads them from Intel's release, under
  Intel's own licence.
- **[a76374915-coder/smoothlarp](https://github.com/a76374915-coder/smoothlarp)** (GPL-3.0), a fork of
  larpcity/larp: its `1cfbb4d` is the source of the fallback when a pipeline cache file cannot be renamed into place
  (`crates/leonida-gpu/src/pipeline/blobs.rs`, `crates/leonida-gpu/src/pipeline/library.rs`).
- **[Kosko4578/yotikz](https://github.com/Kosko4578/yotikz)** (GPL-3.0): its `10f0735e7` is the source of the heap buffer
  views pass shared out to scoped threads (`crates/leonida-gpu/src/viewpass.rs`, `LEONIDA_VIEW_PASS_THREADS`).
- **[ka1qux/clancy-larp](https://github.com/ka1qux/clancy-larp)** (GPL-3.0-or-later): its `71d13b05b0` is the source
  of the mip handles' send finding each texture of a burst through a map of their addresses, in place of a look
  through every one before it (`crate::mips::first_seen`, `Host::mips_send` in `crates/leonida-gpu/src/host.rs`);
  the parity test and the time on the frame-rate line are written here.
- **Kestrel** (GPL-3.0), version 0.15: the early send of the copies queued before a submission to the copy queue
  (`LEONIDA_COPY_EARLY`, `crates/leonida-gpu/src/host.rs` `Host::copy_early`), reimplemented on our submission path.
- The third-party notices inside the files (forks, ports and authors they name) are kept, with that port's own
  name replaced by this one's throughout the code.
- Leonida (`ItsNotRexed/Leonida`, now private) by NotRexed and contributors: the original project, which this
  repository continues.
- [VIctory](https://github.com/Marvisak/VIctory) by Marvisak and its contributors, and the forks whose commits the
  code names where it takes them: [trustno1-coder/VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA),
  [DexNom/VIctory](https://github.com/DexNom/VIctory),
  [Belobug/VIctory-Belobug-AMD](https://github.com/Belobug/VIctory-Belobug-AMD) and the cool_fox renderer.
- [Darner](https://git.gtahub.st/TrustNo1/Darner) by TrustNo1 (GPL-3.0-or-later): among others the `nv-profile`
  command (`crates/leonida-gpu/src/nvprofile.rs`) and the low-commit warning (`crates/leonida-gpu/src/low_commit.rs`);
  the files name the Darner commits they follow.
- [Mesa](https://gitlab.freedesktop.org/mesa/mesa) (MIT): AMD's address library as Mesa ships it, followed by the
  texture layouts (`crates/leonida-formats/src/texture.rs`), and the GFX10 opcode names
  (`crates/leonida-shader/src/gfx10/opcodes.rs`, generated from ACO's `aco_opcodes.py`).
- [fast-bcpack](https://crates.io/crates/fast-bcpack) 0.2.0 (MIT OR Apache-2.0) by Sergey Aksenov, a fork of bcpack-rs by Ahmet Dedeler: the DirectStorage workers' BCPack decoding (`LEONIDA_FAST_BCPACK`, `crates/leonida-formats/src/bcpack_fast.rs`), with our decoder for the streams it refuses. It embeds, by its own notices: the rANS model tables and lane decoder of Microsoft's [silicon-rans](https://github.com/microsoft/silicon-rans) (MIT); the BC6H reconstruction of [gta6x](https://github.com/HolyRoses/gta6-explorer) by HolyRoses (MIT), with the public BC6H field layouts of [bcdec](https://github.com/iOrange/bcdec) by Sergii Kudlai (MIT or Unlicense); the BC2 reconstruction of [Xbox2Windows](https://github.com/R0Y00/Xbox2Windows) by R0Y00 and contributors (MIT); and the decoder of [bcpack-rs](https://github.com/Ahmet-Dedeler/bcpack-rs) by Ahmet Dedeler (MIT) it forks. Their licence texts are in `THIRD-PARTY-NOTICES.txt` at the root.
- [libdeflater](https://crates.io/crates/libdeflater) 1.27.1 (Apache-2.0), with `libdeflate-sys` and Eric Biggers' libdeflate (MIT) built from its C source: the DirectStorage workers' zlib inflate in one call (`LEONIDA_LIBDEFLATE`, `crates/leonida-hle/src/modules/dstorage.rs`), with zlib-rs for the streams it refuses. Licence texts in `THIRD-PARTY-NOTICES.txt`.
- [D3D12 Memory Allocator](https://github.com/GPUOpen-LibrariesAndSDKs/D3D12MemoryAllocator) (MIT) by AMD, vendored
  in `crates/leonida-gpu/d3d12ma/` with its licence and notices.
- The files the launcher downloads when a setting needs them come from their publishers' own releases, under their
  own licences, and are not in this repository: Microsoft's Direct3D 12 Agility SDK, NVIDIA's DLSS, Streamline and
  `nvngx_dlssnr.dll` (from NVIDIA's RTX Remix release), AMD's FidelityFX, Intel's XeSS and SDL3. Two community tools
  come from their authors' own GitHub releases, not from NVIDIA: MFG Unlocker (`dashdogy/MFG-Unlocker`), the DLSS
  INT8 accelerator (`sdli1995/dlssg_for_sm86`) and, only on request, the unsigned openNR build of `nvngx_dlssnr.dll`
  for RTX 20/30/40 cards, from the `NR-v0.10.11` release of `ShyVortex/dlss-unlocked`.
- **[TrustNo1/Darner](https://github.com/TrustNo1/Darner)** (GPL-3.0-or-later): its `f5456b63` is the source of the
  non-uniform handles of views picked by a first-lane read that helper lanes have their own value of
  (`LEONIDA_HELPER_HANDLES`, `Lower::helper_address` in `crates/leonida-shader/src/emit/lower.rs`) and of its test.
- **dilih's fork of larpcity/larp** (GPL-3.0-or-later), version 1.4.2 (`3cce948`): 64-bit integer compares and the
  carry of `v_mad_u64_u32` made dword by dword (`LEONIDA_DWORD_COMPARES`, `Lower::compare64`), which it credits to Tom
  Stefanou (`1c7f13e89`) and DILIH (`79c0c93f9`). Written here: one function for both, and the test over every compare.
- **larp-more-better** (GPL-3.0-or-later), version 0.6.2 (`a712fff`): read for what it does on AMD cards; its copy
  queue without a global barrier on them is the same rule as `LEONIDA_COPY_QUEUE_BARRIER`. The card's own maximum,
  minimum and conversion to 16 bits there (`LEONIDA_OWN_FLOATS`, `max_min_in` and `f16_bits` in
  `crates/leonida-shader/src/emit/lower.rs`) are its `max_min` and `f16_bits`.
  Its version 0.6.3 is the source of the clean-up passes over a finished shader and of their checks
  (`crates/leonida-shader/src/emit/bitcode/`: `opt.rs` and `opt/`, `d2.rs`, `mesh_fold.rs`, `pass.rs`, `reuse.rs`,
  `uniformity.rs`, `uniform_analysis.rs`, `verify.rs`, and `pairs.rs`' group memory), of the programs they treat apart
  (`emit/tune.rs`) and of the interpreter that tests them, and the mesh programs' own vertex and
  primitive counts (`LEONIDA_MESH_EXACT`, `emit/meshexact.rs` and `emit/meshcounts.rs`), the legacy products without their zero test
  with the programs that keep it (`LEONIDA_FLM3`), the native 16-bit operations (`LEONIDA_NATIVE_F16`) and the wave sums
  through group memory after a loop each lane leaves on its own (`LEONIDA_JOINED_SCANS`), and 22 of the rules by program
  in `emit/by_hash/whole.rs` (its last three groups). Kept from here: the forms for AMD hosts, the branches on plain
  conditions, the grouped raw reads and the double-buffered exchanges. Left out: its passes that are off there.
