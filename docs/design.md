# Translator rules and their proofs

Each rule that changes the code a translated program runs, when the change cannot alter what the program
computes, is listed here with how that was confirmed. A rule that rests on a measurement names the test, its
head and the hardware it ran on.

| Rule | Switch (default) | Where | Why the result is the same | Confirmed by |
|---|---|---|---|---|
| No `UMin(offset, 0x7fffffc0)` on a raw load or store of 32-bit components through a descriptor heap view, when the access is one dword, or when the code bounds its offset by 2^32 less its width | `LEONIDA_CONSTANTS_CBV` bit `4` (on) | `crates/leonida-shader/src/emit/shader.rs` (`Shader::op`, `Shader::heap_access_bounded`), `bitcode.rs` (`Module::from_heap`, `Module::u32_bound`) | See below | Heap-bounds conformance test, 244 cases (`test/heap-view-bounds` at 3d0d51468), RTX 4070, RTX 4060, WARP; `heap_dwords_lose_their_bound_and_root_views_keep_it` |
| No `UMin(offset, limit)` where the code computes the offset so that it is at most the limit already | `LEONIDA_CONSTANTS_CBV` bit `2` (on) | `shader.rs` (`Shader::op`), `bitcode.rs` (`Module::u32_bound`) | `UMin(x, limit)` is `x` for every `x` at most `limit`: the same value on every host, root views included | `offsets_the_code_bounds`, `bounds_left_out_only_where_the_code_bounds_the_offset` |
| The legacy product (`v_mul_legacy_f32`, `v_mac_legacy_f32`, `v_mad_legacy_f32`) as the plain product where the factors prove it exact | `LEONIDA_LEGACY_MUL` (on) | `crates/leonida-shader/src/emit/lmul.rs`, `lower.rs` (`Lower::legacy_mul`) | A positive normal constant times a factor never -0 nor a negative denormal, or two finite factors never below +0 and never denormal, or two factors never ±0 nor a denormal (`bitcode.rs` `FloatSign::away`): the zero test cannot change the result. With one factor never ±0 nor a denormal, that factor's compare is left out: it never holds, flushed or not. Those facts hold on every host: none is taken through `FMax`/`FMin` of an operand that may be a NaN, where hosts differ (D3D gives the other operand, Vulkan's GLSL.std.450 `FMax`/`FMin` are undefined) | `legacy_mul_tests` in `lower.rs` (both forms on the CPU over ±0, denormals, infinities and NaNs; `the_instructions_taken_as_away_from_zero_never_give_zero_nor_a_denormal` runs the forms taken as never ±0, and those not taken, on hosts that round adds three ways, flush denormals or not, and give the other operand, the NaN or +0 for a NaN in a maximum; `the_emitted_product_tests_the_factors_that_can_be_zero_and_gives_the_whole_tests_bits` runs the emitted products against the whole test there) |
| The offset through a raw view that begins early, `off + shift` or `off` where the sum passes 2^32, as `UMax(off + shift, off)` (was a compare and a select) | none | `lower.rs` (`shifted_in`), `bitcode/opt.rs` (`FOLD`: `UMax`, `UMin`) | Where the sum passes 2^32 it wraps to `off + shift - 2^32`, below `off`, and the maximum is `off`; otherwise the sum is at least `off`. The same offset for every `off` and `shift`. An offset that is 0 gives the shift, which never passes 2^32: the constant 0 in `shifted_in`, one that folds to 0 in the clean-up (`UMax(x, 0) = x`), where the compare and select folded away before | `shifted_tests` in `lower.rs` (both forms run on the CPU at the edges of every shift the host's tables hold and beyond, up to 2^32 - 1; `Module::u32_bound` takes the same bound for both, so `Shader::op` bounds the access as before; an offset of 0 takes no maximum); `unsigned_maxima_and_minima_fold_with_constants_and_identities` in `opt.rs` |
| No order of ±0 after `FMax`/`FMin` (`v_max_f32`, `v_min_f32`, `v_max3_f32`, `v_min3_f32`; the f16 and packed forms read their operands through `legacyF16ToF32` and keep it) when an operand is a constant other than ±0, or (with `LEONIDA_LEGACY_MUL` on) a value never ±0 nor a denormal | none for constants; `LEONIDA_LEGACY_MUL` (on) for values | `lower.rs` (`max_min_in`, `never_zero_bits`), `bitcode.rs` (`Module::float_sign`) | The order replaces the op's result only when the magnitude bits of both operands are 0, which such an operand never has. It tests the operands' bits, not the result: the result is the op's, whatever the host's `FMax`/`FMin` give for a NaN | `max_min_tests` in `lower.rs` (both forms run on the CPU beside every special constant, on hosts that flush or not and give the other operand, the NaN or +0 for a NaN); the facts tests of the legacy product above |
| A table's constants read at fixed offsets in their first 32 KiB, of an entry all lanes share, through constant buffer views | `LEONIDA_CONSTANTS_CBV` bit `1` (off) | `lower.rs` (`Lower::table_constants`, `Lower::table_row`), `leonida-gpu` `descriptor/host.rs` (`HostHeap::window_whole`), `draw.rs` (`table_constants`), `barriers.rs` (`Read::widen_with`, `buffer_wait`), `list.rs` (`barrier`) | The row lies whole in a 64 KiB window the host makes only where all of it shows (constants are named in the heap view only there), or in the constant buffer view behind the constants' single slot, which has the raw view's bytes: the same bytes as the raw view. The constant cache is ordered after writes as the raw read is: every title entry kept as a global barrier (a buffer entry, and the global barrier of a depth texture with a colour twin) whose AccessAfter has SHADER_RESOURCE behind a sync D3D12 allows CONSTANT_BUFFER with (NON_PIXEL_SHADING included, by aggregation) also names CONSTANT_BUFFER, an entry outside the title's mappings or a pair no global barrier takes names every access, a title legacy barrier on a buffer gets a barrier of every access beside its UAV barrier, a copy on the card in a title list is followed by a barrier to every access (`Wait::CopyAfter`), and the fed heap's copies run in ExecuteCommandLists calls of the copy queue that the submission's queue waits for. (Entries with SyncBefore or SyncAfter NONE are dropped, for raw reads as for these.) | `constants_cbv_changes_only_rows_at_fixed_offsets_and_bounded_offsets`, `shader_resource_reads_behind_every_shading_sync_are_constant_buffer_reads_with_bit_1`, `a_legacy_buffer_barrier_orders_constant_buffer_reads_with_bit_1`; GPU test `constants_are_the_same_raw_and_through_constant_buffer_views`; device test `shading_syncs_with_constant_buffer_reads_close_and_run_on_the_device` (ignored) |

To bisect a difference in a title between a build without the wrap of shifted views, the order of ±0 left
out and the legacy product's rule for factors never ±0 (the rows above) and a build with them: the wrap, the
order left out beside a constant and the `UMax`/`UMin` folds have no switch, and `LEONIDA_LEGACY_MUL=0` turns off
the legacy product rules and the facts the order of zeros reads, the older plain-product rules with them. So
the two builds both at `LEONIDA_LEGACY_MUL=0` differ by the wrap, the order beside constants and the folds
alone. Each build's default against its own `=0` gives the rest, the legacy product rules and those facts
(the newer build's difference less the older one's). Each run needs its own shader cache, warmed: the switch
is part of every program's key (`lmul::keyed`).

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
