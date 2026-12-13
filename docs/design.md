# Translator rules and their proofs

Each rule that changes the code a translated program runs, when the change cannot alter what the program
computes, is listed here with how that was confirmed. A rule that rests on a measurement names the test, its
head and the hardware it ran on.

| Rule | Switch (default) | Where | Why the result is the same | Confirmed by |
|---|---|---|---|---|
| No `UMin(offset, 0x7fffffc0)` on a raw load or store of 32-bit components through a descriptor heap view, when the access is one dword, or when the code bounds its offset by 2^32 less its width | `LEONIDA_CONSTANTS_CBV` bit `4` (on) | `crates/leonida-shader/src/emit/shader.rs` (`Shader::op`, `Shader::heap_access_bounded`), `bitcode.rs` (`Module::from_heap`, `Module::u32_bound`) | See below | Heap-bounds conformance test, 244 cases (`test/heap-view-bounds` at 3d0d51468), RTX 4070, RTX 4060, WARP; `heap_dwords_lose_their_bound_and_root_views_keep_it` |
| No `UMin(offset, limit)` where the code computes the offset so that it is at most the limit already | `LEONIDA_CONSTANTS_CBV` bit `2` (on) | `shader.rs` (`Shader::op`), `bitcode.rs` (`Module::u32_bound`) | `UMin(x, limit)` is `x` for every `x` at most `limit`: the same value on every host, root views included | `offsets_the_code_bounds`, `bounds_left_out_only_where_the_code_bounds_the_offset` |
| The legacy product (`v_mul_legacy_f32`, `v_mac_legacy_f32`, `v_mad_legacy_f32`) as the plain product where the factors prove it exact | `LEONIDA_LEGACY_MUL` (on) | `crates/leonida-shader/src/emit/lmul.rs`, `lower.rs` (`Lower::legacy_mul`) | A positive normal constant times a factor never -0 nor a negative denormal, or two finite factors never below +0 and never denormal: the zero test cannot change the result | `legacy_mul_tests` in `lower.rs` (both forms on the CPU over ±0, denormals, infinities and NaNs) |
| One raw load of two to four dwords for adjacent one-dword raw loads, where the code proves the first dword's byte on four bytes and the last one below 2^32; for that proof, the host's bounds on a view's shift (at most `0xfc`) and on a list entry's offset in the heap view (below 2^30) stated in the code | `LEONIDA_CONSTANTS_CBV` bit `8` (off) | `crates/leonida-shader/src/emit/bitcode/groups.rs` (`Module::group_raw_loads`), `shader.rs` (`Shader::finish`, `SHIFT_MASK`, `IN_HEAP_UNITS`), `lower.rs` (`Lower::shift_at`, `Lower::in_heap`) | See below | `groups::tests` (CPU); `a_table_view_s_fixed_dwords_are_read_in_fours_with_bit_8`, `a_heap_view_s_dwords_are_read_as_one_past_its_shift_with_bit_8` (emitted DXIL, validated by `dxil.dll`); `leonida-gpu` `every_view_shift_the_host_writes_keeps_its_bits_through_the_translator_s_mask`, `every_heap_view_offset_the_host_names_keeps_its_bits_through_the_translator_s_mask`; GPU test `groups_read_what_their_dwords_read_including_across_a_view_s_end` (RTX 3090, driver 621.40; WARP) |
| Table constants read at fixed offsets in their first 32 KiB through constant buffer views | `LEONIDA_CONSTANTS_CBV` bit `1` (off) | `lower.rs` (`Lower::table_constants`, `Lower::table_row`), `leonida-gpu` `descriptor/host.rs` (`HostHeap::window_whole`) | The row lies whole in a 64 KiB window the host makes only where all of it shows; the window shows the same bytes as the raw view | `constants_cbv_changes_only_rows_at_fixed_offsets_and_bounded_offsets`; GPU test `constants_are_the_same_raw_and_through_constant_buffer_views` |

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

The switch defaults to `6`, bits `2` and `4`. `LEONIDA_CONSTANTS_CBV=0` translates as before both rules. `LEONIDA_CONSTANTS_CBV_ONLY=<file>` limits the
switch to the listed programs, for measurements only.

## Bit 8: why one load reads what the one-dword loads read

1. **What is merged.** Raw loads of one 32-bit dword (component mask 1, alignment 4, no element offset) in
   one block, with no store, atomic, barrier or other call with an effect between them, through the same
   handle value, whose results nothing reads but their first component. Their byte offsets are sums of the
   same terms and of constants `c, c + 4, ...` modulo 2^32 (`add`, `sub` of a constant, an `or` with a
   constant below the lowest bit the other operand can have, an `and` that clears low bits of a sum whose
   constant has none of them). At most four make a group. Any such load is taken, the per-lane ones too; the
   ones found are mostly the scalar loads of several dwords through a table's buffer view (`lower.rs`
   `smem`), lowered one dword at a time. The pass runs in `Shader::finish` after the clean-up passes, also
   with `LEONIDA_SHADER_OPT=0` (only the dead-code pass after it is left out then).
2. **No offset wraps.** `Module::u32_bound` of the first dword's offset plus the group's bytes is at most
   2^32, so each dword's offset is the first one's plus its own bytes, exactly (a group whose last dword
   might pass 2^32 would read zeros where the one-dword load reads the view's start). The select of a shifted
   view (`lower.rs` `shifted`: `select(off + shift <u shift, off, off + shift)`) is read through for dwords
   of the same shift: the bound is the sum's, so no dword's sum wraps either and each select picks its sum.
   A select of any other shape is not read through.
3. **On four bytes.** The first dword's offset has its low two bits known zero, as every dword then does.
4. **The host's bounds, stated.** A view's shift is a dword the program reads from the host (`t253`), and
   a list entry's offset in the heap view is made of a dword of the list (`t252`), so the code cannot bound
   them. The host writes only 0, 4, 8 or 12 as a shift (`raw_window`, `write_shift` its table's one
   writer, over a table made of zeros, which checks it in debug builds) and `SHIFT_STRUCTURE` (`0x80`), and
   names only bytes inside the heap view, at most 2^29 of them (`HostHeap::heap_view`, `heap_view_bytes`).
   With bit 8 the program keeps `shift & 0xfc` and `(entry & 0x03ff_ffff) << 4`: the same values for
   everything the host writes, and bounds the proof can use. Tests in `leonida-gpu` fail if the host could
   write a value the masks change. (A program run without the host's table bound reads an unset root view
   there, with or without bit 8.)
5. **Past a view's end.** Each dword of a wider raw load past a heap view's end reads zero as the one-dword
   load did, where the device bounds-checks per dword (the heap-bounds conformance test: RTX 4070, RTX 4060,
   WARP for raw loads in general). The GPU test runs both forms on the device and on WARP and compares them
   with the memory's dwords: through a view at a slot of its own whose raw view begins 0, 4, 8 or 12 bytes
   early (so groups lie 0, 4, 8 or 12 bytes past 16), with groups of two, three and four dwords that end
   before the view's end, cross it with any number of their dwords in, or begin at it, and through the heap
   view. It passed five runs of five on an RTX 3090 (driver 621.40) and on WARP.

**What bit 8 changes, for an A/B.** The two masks change the DXIL of nearly every program that reads a
table's view, whether or not a load merges, and they give `CBV_UNGUARDED` (bit 2) and `CBV_HEAP_UNGUARDED`
(bit 4) bounds to use: accesses through shifted views at fixed offsets lose their `UMin` where those rules
allow. An A/B of bit 8 measures the merges, the masks and the bounds left out together. Each arm needs its
own warm translations and pipelines, with the switch set to the same string in its warm and measured runs.
With bits 2 and 4 off, offsets keep their `UMin` (a call per load, which the pass cannot see through) and
almost nothing merges: bit 8 alone adds little but the masks.
