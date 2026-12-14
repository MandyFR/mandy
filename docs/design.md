# Translator rules and their proofs

Each rule that changes the code a translated program runs, when the change cannot alter what the program
computes, is listed here with how that was confirmed. A rule that rests on a measurement names the test, its
head and the hardware it ran on.

| Rule | Switch (default) | Where | Why the result is the same | Confirmed by |
|---|---|---|---|---|
| No `UMin(offset, 0x7fffffc0)` on a raw load or store of 32-bit components through a descriptor heap view, when the access is one dword, or when the code bounds its offset by 2^32 less its width | `LEONIDA_CONSTANTS_CBV` bit `4` (on) | `crates/leonida-shader/src/emit/shader.rs` (`Shader::op`, `Shader::heap_access_bounded`), `bitcode.rs` (`Module::from_heap`, `Module::u32_bound`) | See below | Heap-bounds conformance test, 244 cases (`test/heap-view-bounds` at 3d0d51468), RTX 4070, RTX 4060, WARP; `heap_dwords_lose_their_bound_and_root_views_keep_it` |
| No `UMin(offset, limit)` where the code computes the offset so that it is at most the limit already | `LEONIDA_CONSTANTS_CBV` bit `2` (on) | `shader.rs` (`Shader::op`), `bitcode.rs` (`Module::u32_bound`) | `UMin(x, limit)` is `x` for every `x` at most `limit`: the same value on every host, root views included | `offsets_the_code_bounds`, `bounds_left_out_only_where_the_code_bounds_the_offset` |
| The legacy product (`v_mul_legacy_f32`, `v_mac_legacy_f32`, `v_mad_legacy_f32`) as the plain product where the factors prove it exact | `LEONIDA_LEGACY_MUL` (on) | `crates/leonida-shader/src/emit/lmul.rs`, `lower.rs` (`Lower::legacy_mul`) | A positive normal constant times a factor never -0 nor a negative denormal, or two finite factors never below +0 and never denormal: the zero test cannot change the result | `legacy_mul_tests` in `lower.rs` (both forms on the CPU over ±0, denormals, infinities and NaNs) |
| A table's constants read at fixed offsets in their first 32 KiB, of an entry all lanes share, through constant buffer views | `LEONIDA_CONSTANTS_CBV` bit `1` (on) | `lower.rs` (`Lower::table_constants`, `Lower::table_row`), `leonida-gpu` `descriptor/host.rs` (`HostHeap::window_whole`), `draw.rs` (`table_constants`), `barriers.rs` (`Read::widen_with`, `buffer_wait`), `list.rs` (`barrier`) | The row lies whole in a 64 KiB window the host makes only where all of it shows (constants are named in the heap view only there), or in the constant buffer view behind the constants' single slot, which has the raw view's bytes: the same bytes as the raw view. (An entry named as constants whose record is another view reads zeros there instead: see "Bit 1: an entry named as constants whose record is another view" below.) The constant cache is ordered after writes as the raw read is: every title entry kept as a global barrier (a buffer entry, and the global barrier of a depth texture with a colour twin) whose AccessAfter has SHADER_RESOURCE behind a sync D3D12 allows CONSTANT_BUFFER with (NON_PIXEL_SHADING included, by aggregation) also names CONSTANT_BUFFER, an entry outside the title's mappings or a pair no global barrier takes names every access, a title legacy barrier on a buffer gets a barrier of every access beside its UAV barrier, a copy on the card in a title list is followed by a barrier to every access (`Wait::CopyAfter`), and the fed heap's copies run in ExecuteCommandLists calls of the copy queue that the submission's queue waits for. (Entries with SyncBefore or SyncAfter NONE are dropped, for raw reads as for these.) | `constants_cbv_changes_only_rows_at_fixed_offsets_and_bounded_offsets`, `shader_resource_reads_behind_every_shading_sync_are_constant_buffer_reads_with_bit_1`, `a_legacy_buffer_barrier_orders_constant_buffer_reads_with_bit_1`; GPU test `constants_are_the_same_raw_and_through_constant_buffer_views`; device test `shading_syncs_with_constant_buffer_reads_close_and_run_on_the_device` (ignored); in the game, the picture identical with and without the bit on an RTX 4070, an RTX 3090, an RTX 5070 Ti and an RTX 5090 |
| The console's 16-bit vertex and mesh outputs kept two per dword (one u32 component per console dword), the pixel interpolating each 16-bit value itself | `LEONIDA_HALF_PAIRS` (on on NVIDIA cards outside Wine and Proton, off elsewhere) | `crates/leonida-shader/src/emit/hpairs.rs`, `lower.rs` (`Lower::pair_half`, `packed_layout`), `leonida-gpu` `pipeline/host.rs` (`stage_forms`) | A flat dword is the producer's bits, stored and loaded as they are (bit-exact: even a signalling NaN, which the 32-bit path quiets). An interpolated value takes the same widening (`legacyF16ToF32`), the same weights (`SV_Barycentrics` of the read's own mode) and the same rounding to 16 bits as the host's interpolation, so it is within one f16 ulp of it, and the same value where the driver's barycentrics are the weights its interpolation takes. It rests on the driver: see below | `hpairs_tests.rs` (signatures, stores, loads, which parameters pack, the pixel cost, the translations off pinned); GPU tests through a vertex and a mesh program on an RTX 3090 and WARP (flat dwords bit-exact, interpolated values the same as off in three modes, quad differences, a replaced pixel linking with its producer unpacked, a rectangle list drawn as off); book test `tests/half_pairs_book.rs` (every program of the title's book, see below) |

## Bit 4: why a heap view needs no bound

1. **How heap views are read.** A translated program reads the title's views by SM 6.6 direct heap
   indexing: `createHandleFromHeap`, under a root signature flagged
   `D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED` (`crates/leonida-gpu/src/pipeline/host.rs`,
   `desc` of the root signature; the tests' `crates/leonida-shader/src/emit/host.rs` the same). No descriptor
   range is involved, so no range flag applies. The one table range there is, the lists' `t252`, is
   `DESCRIPTORS_VOLATILE | DATA_VOLATILE`, and bit 4 does not touch it.
2. **What D3D12 does past a view.** A descriptor heap view is bounds-checked: a read past it gives 0 and a
   write is dropped. Root descriptors have no bounds check (Microsoft's "Using descriptors directly in the
   root signature"), so the root views (`t252`, `t253`, `t255`, root SRVs and UAVs) keep their bound.
3. **How large a raw view can be.** D3D12 lets a buffer view have at most 2^27 elements
   (`D3D12_REQ_BUFFER_RESOURCE_TEXEL_COUNT_2_TO_EXP`), 512 MiB for a raw view. Our code enforces it:
   `buffer_view_ok` refuses a title's raw view of more, `HostHeap::raw_at` makes none of more, and the heap
   view stops at 512 MiB (`heap_view_bytes`), in `crates/leonida-gpu/src/descriptor/host.rs`. Tests
   `raw_views_past_the_most_elements_are_refused` and `the_heap_view_stops_at_what_a_raw_view_may_hold`.
4. **So the bound changes nothing.** Every raw heap view is smaller than `0x7fffffc0` bytes. For an offset at
   or past that, the bounded offset (`0x7fffffc0`) and the unbounded one both lie past the view: both read 0
   and write nothing. Below it, `UMin` gives the offset back.
5. **Why wider accesses keep it.** An access of several dwords at an offset within its width of 2^32 wraps
   inside itself on the hardware. The conformance test shows it: 2- and 4-dword raw stores at `0xFFFF_FFFC`
   write the view's first dwords on the card, and WARP removes the device. A single dword gave the same with
   and without the bound on every device tested. Bit 4 therefore drops the bound on a wider access only when
   the code bounds its offset by 2^32 less the access's bytes (`Module::u32_bound`), which excludes exactly
   those stores.

## Bit 1: an entry named as constants whose record is another view

1. **What the shader reads.** With bit 1, a table entry all lanes share that the layout names as a constant
   view, read at a fixed offset in its first 32 KiB, is read through a constant buffer view: the window its
   offset lies in when its dword says `CONSTANTS_IN_HEAP`, else the slot behind the entry's single slot, else
   the null one at `null_constants_slot` (`Lower::table_constants` in `crates/leonida-shader/src/emit/lower.rs`).
2. **What the host puts there.** For a constant view, the slot behind its single holds a constant buffer view
   of the same bytes as the raw view (`Constants::At` in `crates/leonida-gpu/src/draw.rs`), and the title's null
   constant view gets a null one (`State::null_constants`). The title's record may be another kind of view: a
   refused view, a view made at a single slot, or one from `view_entry` or `twin_entry`. For these,
   `State::single` makes the slot behind every single it hands out a null constant buffer view first (test
   `every_single_handed_out_has_a_null_constant_view_behind_it`). Singles go in pairs, and `SINGLES_AT_ONCE` is
   even (checked at compile time), so that slot is always one the list holds. Such an entry reads zeros at
   those rows, and so does a staged one (the null slot), where the raw path (bit 1 off) reads the view's
   bytes. For these entries the result is **not** the same as with bit 1 off. It is defined, though: never a
   descriptor another list left in the slot.
3. **Measured: none on the release route.** A diagnostics build of head 5d732ea4a (bit 1 on by default)
   counted these entries by the arm that gave their dword: named already, staged, refused, a single slot's
   view, `view_entry`, `twin_entry`, and bytes named by their place. The counts are totals, never reset. At
   every bind it also checked the dwords read as constants at fixed offsets whose record is no constant view.
   Both found 0 over about 10 minutes of the autopilot reference drive on an RTX 3090 (4K output, DLSS
   Performance, ray tracing on, 614 reports). Over the same run, tables' constant views were built or walked
   again 23,007 times a frame (median). The counting code is local to that measurement.
4. **Left for later.** `bytes_word` names a buffer view's bytes in the heap view (`BYTES_IN_HEAP`) without the
   `window_whole` check `table_constants` makes, and the shader's window index has no bound. Take an entry
   named as constants that gets such a dword:
   - a row in a window that is not whole reads zeros;
   - past 256 MiB + 32 KiB of the heap view, it would read whatever view lies in that slot.

   The count above found no such entry, and the heap view in that run held 5,567 whole windows (about 174 MiB).
   A host guard at `bytes_word`'s call site would close it: with bit 1, for an entry named as constants in a
   window that is not whole, no `BYTES_IN_HEAP`.

The switch defaults to `7`, bits `1`, `2` and `4`. Bit `1` became a default once measured with the picture identical
on four cards: bit `1` alone +4.2 % fps on an RTX 4070 Laptop at 4K, +4.4 % on an RTX 5070 Ti, -0.45 ms on an RTX
5090, neutral on an RTX 3090, a loss on none; the whole batch with bit `1` is +13 % on the RTX 4070 Laptop and +6.9 %
on the RTX 3090 against the previous default. `LEONIDA_CONSTANTS_CBV=6` translates as the earlier default did (no constant buffer views, and the host
makes none), `LEONIDA_CONSTANTS_CBV=0` as before all three rules. `LEONIDA_CONSTANTS_CBV_ONLY=<file>` limits the
switch to the listed programs, for measurements only.

## 16-bit pairs kept packed (`LEONIDA_HALF_PAIRS`)

The console exports a vertex or mesh program's 16-bit attributes two per dword of a parameter. The translation
declared each 16-bit value a 32-bit component of its own: the export widened each half, the pixel narrowed it back.
With the switch on such a parameter travels as the console packs it, one u32 component per dword: a mesh group's 16-bit
outputs take half the output storage, which is taken per component. It is on by default where the card is NVIDIA's and
the game does not run under Wine or Proton, where it was measured (both cards ran Windows), and off by default on AMD
and Intel cards and under Wine or Proton (vkd3d-proton gives the barycentrics and the vertices' values through its own
path) until it is measured there; `1` turns it on and `0` off on any host (or the words listed in
`docs/environment-variables.md`). The start line says the level and why (the
value, or the card's vendor and Wine). The default is one constant, `hpairs::NVIDIA_DEFAULT_ON`; holding it off again
also changes its test (`on_by_default_on_an_nvidia_host_outside_wine`) and these docs.

**Rare translator events (seen at both levels).** Whole-book runs (`tests/half_pairs_book.rs`, below) and one repro
process have met two kinds of rare event that do not come back when the same programs are translated again:
- access violations and panics, so far all at on: an access violation and a panic ("forward reference outside a
  phi", in the bitcode writer) with the DXIL validator loaded in the process; without it a panic (an index out of
  range in `structure.rs` `meet_in`, which safe code cannot reach unless memory changed under it) and the access
  violation of the first control below; and one more access violation, at on without the validator, in a repro
  process that translated one program alone and then among its neighbours;
- a translation that never ended, once, in main's translator, which has no half-pairs code (second control below).

Two controls, 25 runs each, without the validator, the host taken as NVIDIA's, 4 threads, run side by side:

| Control | Pass position | Level | Passes | Events |
|---|---|---|---|---|
| This branch, passes as set (off then), on, off, unpacked | 1 | off | 25 | 0 |
| | 2 | on | 25 | 1: an access violation in a hash map lookup in `emit::bitcode` |
| | 3 | off | 24 | 0 |
| | 4 | off (producers unpacked) | 24 | 0 |
| Main's translator (2.0.4, before this switch), three passes | 1 | off | 25 | 0 |
| | 2 | off | 25 | 1: a translation that never ended, looping in `bitcode::opt::map_operands` under `Module::merge` (`Module::optimise`) |
| | 3 | off | 24 | 0 |

Over every whole-book pass of this branch, up to the four book runs that verified this change last (producers-unpacked
passes left out), the access violations and panics came 4 in 83 passes at on and 0 in 95 off (one-sided Fisher p about
0.045); after each process's first pass, 4 in 59 at on and 0 in 56 off (p about 0.07); without the validator, 2 in 65
at on and 0 in 77 off (p about 0.2). The hang is an event of the other kind: 1 in 169 off passes with main's 74
counted. Two things confound the level: the validator (two of the four came with it loaded) and the pass position, or
how long the process had translated (none came in a first pass of this branch's or main's book processes, 0 of 88). An
access violation (exit code only, no fault report; where it happened is not recorded) was also seen once in a book
run of another local tree without half-pairs code (other unpublished translator changes, the validator loaded, in a
first pass, after about 1.5 minutes). The two programs at the first control's access violation and at the
`meet_in` panic translate to the same code on and off. The program of the `meet_in` panic, translated at on 200 times
alone and 200 rounds among its 64 neighbours each side on 4 threads (25,800 translations more), gave the same code
every time, the book's. Whether packing changes the rate is not known: one event against one in the matched second
passes cannot show it. The default is on for NVIDIA cards as a judgment from the measured gain, not as a proof that
packing plays no part; `LEONIDA_HALF_PAIRS=0` is the way back. The events are reported in the pull request that adds
this (every program is translated at the first start after an update); the repro tests are below.

How the controls were run. The first is the book test with `LEONIDA_HALF_PAIRS=0`, `LEONIDA_TEST_NVIDIA=1` and
`LEONIDA_TEST_ON_FIRST=1` (its as-set pass is then off). The second ran a copy of the pass loop and fault report of
`each_pass_over_the_book_translates_alike` built against main at 109ab0267 (main has no `hpairs`), with
`LEONIDA_TEST_BOOK`, `LEONIDA_TEST_OUT`, `LEONIDA_TEST_JOBS=4`, `LEONIDA_TEST_NVIDIA=1` and three passes; this
branch's analogue is that test with `LEONIDA_HALF_PAIRS=0`: the same output, not the same code. The repro is
`one_program_translates_alike_alone_and_among_its_neighbours`. Both locations in the table were found by hand: the
access violation from the test's report (module and offset) and the build's symbols, the hang from stack samples
of the stuck thread. The pass loop has no watchdog: a translation that never ends is not reported, the run only does
not end.

**Measured** on earlier builds of this change, when it was off by default, and not re-measured on this head (main's
own changes since then alter most translations in both arms): counted A B B A, the switch unset (A) and `=1` (B), each
arm its own warm cache, 0 errors and 0 pipeline failures, the same refusals in both arms. A 1080p render to a 3840x2160
output (DLSS Performance, preset K), ray tracing on, no frame generation; on the RTX 3090 the card timer
(`LEONIDA_CARD_TIMES=1`) was on in both arms. The builds: on the RTX 3090 (NVIDIA driver 621.40) an executable built
from a local merge of an unpublished earlier version of this branch into a local tree (no public commit); that
version's `hpairs.rs` and `lower.rs` differ from 2cf2e8d36's (whether their translations differ was not checked). On
the RTX 5070 Ti main at fd2cdae4e with 2cf2e8d36 merged; its driver version is not known to us. Each figure is the mean
of the arm's two runs: fps; the frame time is each run's median frame time, present to present (so not 1000 / fps);
the graphics queue's time a frame (on the RTX 3090 as a range); the heaviest mesh and pixel family's card time a
frame.

| Card | fps, off to on | Median frame time | Graphics queue | Heaviest mesh and pixel family, a frame |
|---|---|---|---|---|
| RTX 3090 | 25.2 to 26.6 (+5.6 %) | -2.25 ms | -1.9 to -2.45 ms | 0.97 to 0.67 ms |
| RTX 5070 Ti | 35.58 to 36.85 (+3.6 %) | -1.05 ms | -1.13 ms | 1.65 and 1.88 to 0.89 and 0.89 ms (each run) |

**What the values rest on.** A dword read flat is the producer's bits, stored and loaded as they are. An interpolated
16-bit value is computed by the pixel from the three vertices' dwords (`attributeAtVertex`) and the driver's
barycentrics (`SV_Barycentrics` of the read's own mode), where off the driver interpolated it. Widening and rounding are
the ones off, so the value is within one f16 ulp of the host's own interpolation (the tests' bound, and two ulps for its
quad differences, from which a sample's level of detail comes). On an RTX 3090, and on WARP with the triangle face on,
every value tested is the one off. WARP's barycentrics are wrong at a slant (vertices of different w): there the values
are wrong with the switch on and right off. AMD and Intel cards are not tested (wave64 or otherwise), nor is Wine or Proton
on any card, which is why the measured default leaves the switch off there.

**Limits.**
- Lines and points: a value interpolated on a line or a point reads `attributeAtVertex(2)` (and 1 on a point), which
  D3D12 does not define there. Mesh programs draw triangles only; a vertex program's pipeline that draws lines or
  points and interpolates a packed value is not covered. The book has none: 0 line and 0 point pipelines (D3D12 topology
  types 2 and 1, strips included; the book test counts them).
- Wine and Proton are told apart from Windows by ntdll's `wine_get_version`: a Wine setup that hides it reads as
  Windows and takes the NVIDIA default.
- MSAA: DXIL takes one perspective and one noperspective barycentrics element, so a second mode of the same kind
  (centroid, sample) reads the first one's element. That is the same at one sample a pixel, not under MSAA, where a
  sample read folded into a center element no longer makes the program run per sample. This holds with the switch
  off too.
- A vertex difference (P10, P20) or a flat read of a packed dword's high half fails the program's translation.
- A producer that declares an element in a packed parameter's rows that its pixel does not declare packs nothing
  where the pixel packs: their pipeline does not link.
- A pixel program replaced by hand-written code (`shader_replace`) declares the pairs unpacked. Its pipeline's first
  stage then runs its program's translation unpacked (`translate_unpacked`, a cache entry of its own) where that
  translation packs, so the two link and draw as off. A replaced vertex or mesh program beside a translated pixel that
  packs is not handled (no such replacement exists).
- Rectangle lists: the geometry stage that makes a rectangle's fourth corner (`rect_list_gs`) continues float outputs
  and copies the first vertex's integer ones, so a packed dword would carry the first vertex's two values into the
  rectangle's second triangle. A rectangle-list pipeline whose first stage packs therefore runs both stages unpacked
  (the pixel's quad mask variant too: `translate_quad_masked_unpacked`), which is off's picture
  (`pipeline/host.rs` `stage_forms`). None of the book's 411 rectangle-list pipelines of a vertex and a pixel program
  has a vertex program that packs.
- Cost: about 9 DXIL instructions per interpolated value read; producers lose 24 to 32 each on average.

**The title's book** (`tests/half_pairs_book.rs`, every vertex, mesh and pixel program of the pipelines a run kept):
16,377 programs, none fails to translate either way, and all 85,149 pipelines of a producer and a pixel
link either way. 6,997 programs translate otherwise packed (189 vertex, 3,166 mesh and 3,642 pixel programs),
held by 11,124 of the book's 94,123 pipelines. Off, the translations are byte-identical to main's at
109ab0267, all 16,377: with the host taken as NVIDIA's, with `0` and forced off; with the host taken as not NVIDIA's,
unset (its default there) and forced off. With `1` they are those on, and so they are unset with the host taken as
NVIDIA's. Each of the 3,355 vertex and mesh programs
that pack translates unpacked (`translate_unpacked`) to its translation off. Of its 414 rectangle-list pipelines, 411
have a vertex and a pixel program, and in none of them does the vertex program pack.

**The first start after the update** translates every program again, as after any change of the translator.
Pipelines are named by their code. On an NVIDIA card outside Wine and Proton (or with `1`), those holding a program
that translates otherwise packed (11,124 of the book's 94,123 entries; quad mask variants made from them are not
counted) are made again, and the others keep their names and the driver's blobs. On other cards and under Wine or
Proton the code is the translator's before the switch, so none is made again. These follow from the book's byte
identity and the pipelines' names; no first start was run on a device to count them.

**To bisect** a visual difference on an NVIDIA card, run with `LEONIDA_HALF_PAIRS=0`: every program of the book
translates as before the switch (a program that reads two barycentrics modes of one kind is the exception: see
"Limits", MSAA). Its translations are kept apart from the default's, so the first start with it translates every
program again and makes the pipelines whose code changed again. A difference that goes away with `0` comes from the
packing: report it with the pixel program's hash and its producer's. (On another card, and under Wine or Proton, the
switch is off unless `1`.)

## Translator contract: host-specific forms

The translator lowers each console program for the host GPU it runs on. Most of what it
does is the same on every host; the rules below are forms that depend on the host's
vendor, and each says how it was confirmed. A form for one vendor must leave the DXIL of
every other host byte for byte as it was: that is what its test checks first.

The host's vendor and generation reach the translator from the host device
(`crates/leonida-gpu/src/host.rs`, before any program is translated) and, offline, from
`LEONIDA_HOST_AMD` / `LEONIDA_HOST_RDNA2` (`leonida translate`).

The translation cache's key hashes the translator's sources (`leonida_shader::sources`,
`crates/leonida-gpu/src/shader_cache.rs`), so any line added for AMD would change the key of
every NVIDIA player and make them translate and precompile everything again. The AMD code in
the translator's core sources therefore sits between `// amd-only: begin` and
`// amd-only: end` lines, and a line it replaces is kept as a `// amd-key: <line>` comment.
On a host where no AMD form is on, `sources()` gives each file without those parts, with its
`// amd-key:` lines as the lines they name, and without `emit/amd.rs`
(`emit::amd::key_sources`): the text from before the AMD forms, so the same key. On an AMD
host (or with a form switched on anywhere) it gives the files as they are and a last entry
naming the host and each form. A part marked so must only add code that does nothing with
every form off; anything else goes outside the marks, where it changes the key as before.
`crates/leonida-gpu/tests/translation_key_base.rs` compares the key's sources with those of
a git ref (`LEONIDA_KEY_BASE=<ref>`, SKIP without it).

### AMD hosts (`crates/leonida-shader/src/emit/amd.rs`)

Each form is on by default on an AMD card (`VendorId == 0x1002`) and off on every other;
its switch says `0` or `1` on any card. None has run on an AMD card in this project yet:
each was found needed by other ports of the title on Radeon cards, and is confirmed here
only by tests that build the DXIL on both hosts or check the form's condition.

| Rule | Switch | What changes on an AMD host | Why | Confirmed by |
|---|---|---|---|---|
| Coherent views | `LEONIDA_COHERENT_VIEWS` | In a compute program with a group barrier, a view read and a view write or atomic, every heap UAV is annotated globally coherent (resource property bit 14). | The console runs a thread group on one compute unit; an RDNA host may run it on a work-group processor of two compute units with a vector cache each, so a write before the barrier may not be seen after it by a wave on the other unit. | `coherent_views_on_an_amd_host_only_for_programs_that_meet` (lower.rs): same DXIL on both hosts without the barrier, different with it. |
| First-lane view index | `LEONIDA_HEAP_FIRST_LANE` | In a pixel program, a view index alike in every lane (handle not marked non-uniform) but not a constant is read with `WaveReadLaneFirst` before its clamp and handle. | AMD's Windows compiler (RDNA 2 to 4) was seen to make an address outside the view heap of such an index and remove the device. Every lane holds the same value (scalar registers on the console), so the read changes no result. | `only_a_pixel_programs_uniform_variable_index_is_read_from_the_first_lane` (shader.rs). |
| Structure builder fences | `LEONIDA_BVH_FENCES` | A device memory fence (`dx.op.barrier` mode 2, UAV global fence, no group wait) before each buffer or global atomic of a compute program reading a spilled user-data table (the console's ray tracing structure builder). | Another thread group was seen to read a node before its writes landed. | `only_the_structure_builders_atomics_get_a_fence_and_only_with_the_form` (lower.rs). |
| 32-lane retry | `LEONIDA_WAVE32_RETRY` | A compute program refused for the host's 64-lane waves is translated again, IR included, with the 32-lane forms (those NVIDIA runs), declaring `WaveSize(32)` where its lanes matter. Compute only: the wave size of other stages is the driver's. | RDNA runs waves of 32 and 64; the 32-lane forms are the tested ones. A program that translates the first time is unchanged. | `a_refused_program_is_tried_for_32_lanes_only_on_a_64_lane_host_with_the_form` (mod.rs). |
| No live quads | `LEONIDA_NO_LIVE_QUADS` | A pixel program's killed lanes do not go on with their quad by asking it (`isHelperLane`, quad reads at the kill): they leave at the kill, or every lane goes on (next rule). | With the asking form AMD's Windows driver removed the device seconds into the world. | Translation tests of both kill forms exist already (`structure::without_live_quads`); the switch only picks between them. |
| Kills go on | `LEONIDA_KILLS_GO_ON` (off by default on RX 6000 cards too) | Under the rule above, a program whose kills sit where a quad's lanes are together has every lane go on past them, the killed ones until the export, which discards them; one that does not translate so leaves at the kill. | Leaving at the kill, the lanes beside a killed one lose their quad partners: undefined derivatives past it (thin stepped outlines above tree tops). Not run on RDNA 2 by the ports that had it. | `Lower::quad_live` answers true everywhere under it, as it does already at kills inside per-lane branches. |

Already the rule on every host and kept: a buffer's size query takes a non-uniform handle
of its own (an `amdxc64` crash otherwise; `Lower::size_view_handle`). Integer bit fields,
24-bit multiply-adds and high products have always been lowered as plain shifts, masks and
multiplies here (other ports had `dx.op` forms of them that crashed `amdxc64`).

Known open question for AMD hosts: a pixel program has no `WaveSize`; the translator
lowers its cross-lane code for 64 lanes on a 64-lane host, while the driver picks the
pixel stage's wave size. To be checked on a Radeon card first.
