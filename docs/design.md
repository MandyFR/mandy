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
| A table's constants read at fixed offsets in their first 32 KiB, of an entry all lanes share, through constant buffer views | `LEONIDA_CONSTANTS_CBV` bit `1` (off) | `lower.rs` (`Lower::table_constants`, `Lower::table_row`), `leonida-gpu` `descriptor/host.rs` (`HostHeap::window_whole`), `draw.rs` (`table_constants`), `barriers.rs` (`Read::widen_with`, `buffer_wait`), `list.rs` (`barrier`) | The row lies whole in a 64 KiB window the host makes only where all of it shows (constants are named in the heap view only there), or in the constant buffer view behind the constants' single slot, which has the raw view's bytes: the same bytes as the raw view. The constant cache is ordered after writes as the raw read is: a title buffer entry whose AccessAfter has SHADER_RESOURCE behind a shading sync (every sync a shader's read may have) also names CONSTANT_BUFFER, an entry outside the title's mappings or a pair no global barrier takes names every access, a title legacy barrier on a buffer gets a barrier of every access beside its UAV barrier, a copy on the card in a title list is followed by a barrier to every access (`Wait::CopyAfter`), and the fed heap's copies run in ExecuteCommandLists calls of the copy queue that the submission's queue waits for. (Entries with SyncBefore or SyncAfter NONE are dropped, for raw reads as for these.) | `constants_cbv_changes_only_rows_at_fixed_offsets_and_bounded_offsets`, `shader_resource_reads_behind_every_shading_sync_are_constant_buffer_reads_with_bit_1`, `a_legacy_buffer_barrier_orders_constant_buffer_reads_with_bit_1`; GPU test `constants_are_the_same_raw_and_through_constant_buffer_views`; device test `shading_syncs_with_constant_buffer_reads_close_and_run_on_the_device` (ignored) |
| A table's buffer view read by scalar loads at offsets fixed in the code, in its first 32 KiB, through the heap view's constant buffer windows, where the list's word names its bytes in the heap view and says their window is whole | `LEONIDA_CONSTANTS_CBV` bit `16` (off) | `lower.rs` (`Lower::window_reads`, `Lower::window_run`, `Lower::window_dwords` with bit `32`), `shader.rs` (`WINDOW_WHOLE`, `CBV_SRV_PER_READ`, `constant_windows`), `leonida-gpu` `draw.rs` (`heap_bytes_word`), `descriptor/host.rs` (`HostHeap::window_whole`), `barriers.rs` (`Read::widen_with`) | See below | `bit_16_reads_a_table_view_s_fixed_dwords_in_rows_of_a_window`, `bit_16_takes_one_branch_for_a_run_of_reads_of_a_view`, `bit_16_reads_a_scalar_load_past_the_cache_raw`, `bit_16_reads_a_chosen_view_raw`, `bit_16_leaves_every_other_read_as_it_is`, `bit_16_with_bit_8_keeps_its_rows_and_groups_its_raw_loads`, `the_window_flag_is_set_only_with_bit_16_and_a_whole_window`, `shader_resource_reads_are_constant_buffer_reads_too_with_bit_1_or_bit_16`; GPU tests `bit_16_reads_what_raw_loads_read_through_windows_whole_or_not`, `bit_16_takes_the_window_path_where_the_list_says_it_is_whole` |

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

1. **What is merged.** Raw loads of one 32-bit dword (component mask 1, alignment 4) in one block, with no
   store, atomic, barrier or other call with an effect between them, through the same handle value, whose
   results nothing reads but their first component. Their byte offsets are sums of the same terms and of
   constants `c, c + 4, ...` modulo 2^32 (`add`, `sub` and disjoint `or` of constants, `and` with a mask of
   low bits). At most four make a group. The scalar loads of several dwords through a table's buffer view
   (`lower.rs` `smem`) are lowered one dword at a time; they are what this finds.
2. **No offset wraps.** `Module::u32_bound` of the first dword's offset plus the group's bytes is at most
   2^32, so each dword's offset is the first one's plus its own bytes, exactly (a group whose last dword
   might pass 2^32 would read zeros where the one-dword load reads the view's start). The select of a shifted
   view (`lower.rs` `shifted`: `off + shift`, or `off` where that wraps) is read through for dwords of the
   same shift: the bound is the sum's, so no dword's sum wraps either and each select picks its sum.
3. **On four bytes.** The first dword's offset has its low two bits known zero, as every dword then does.
4. **The host's bounds, stated.** A view's shift is a dword the program reads from the host (`t253`), and
   a list entry's offset in the heap view is made of a dword of the list (`t252`), so the code cannot bound
   them. The host writes only 0, 4, 8 or 12 as a shift (`raw_window`, `write_shift` its table's one
   writer, over a table made of zeros) and `SHIFT_STRUCTURE` (`0x80`), and names only bytes inside the heap
   view, at most 2^29 of them (`HostHeap::heap_view`, `heap_view_bytes`). With bit 8 the program keeps
   `shift & 0xfc` and `(entry & 0x03ff_ffff) << 4`: the same values for everything the host writes, and
   bounds the proof can use. Tests in `leonida-gpu` fail if the host could write a value the masks change.
   (A program run without the host's table bound reads an unset root view there, with or without bit 8.)
5. **Past a view's end.** Each dword of a wider raw load past a heap view's end reads zero as the one-dword
   load did, where the device bounds-checks per dword (the heap-bounds conformance test: RTX 4070, RTX 4060,
   WARP for raw loads in general). The GPU test runs both forms on the device and on WARP and compares them
   with the memory's dwords: through a view at a slot of its own whose raw view begins 0, 4, 8 or 12 bytes
   early (so groups lie 0, 4, 8 or 12 bytes past 16), ending before a group, inside it and after it, and
   through the heap view; it passes on an RTX 3090 (driver 621.40) and on WARP. (Its first form bound a
   table of shifts smaller than the slots a program may name, read past through a root view: the card
   faulted and WARP removed its device, in either form.)

The masks also give `CBV_UNGUARDED` (bit 2) and `CBV_HEAP_UNGUARDED` (bit 4) bounds to use: with bit 8,
accesses through shifted views at fixed offsets lose their `UMin` where those rules allow.

## Bit 16: why a window's row reads what the raw load reads

1. **What is read.** A scalar load of one to sixteen dwords (`s_buffer_load_dword[xN]`) through a buffer
   view a table names (`lower.rs` `smem`), at a byte `b` fixed in the code (no `soffset`, on four bytes),
   of a descriptor loaded from the table for the whole wave (not a lane's own, not a choice). Each dword
   with `b < 32 KiB` is read either way, behind a branch on the list's word, which is the same for the
   wave; the other dwords, and every read at a byte the code computes, are the raw loads of bit `16` off.
   Reads that ask past the scalar cache (GLC or DLC) stay raw too.
   One branch covers a run of such reads (`Lower::window_run`): from the first, every such read of the
   same descriptor in its IR block, up to the block's end, a whole-wave section or the first instruction
   that may write memory, wait for other waves or drop or write back a cache (`ends_window_run`). The
   branch's two blocks hold the run's distinct rows (each read once) and all its raw loads; each read
   takes its dwords from the join. Moving a later read up to the first gives the same bytes: the
   descriptor is the same load, the list's word is the host's, and nothing between can change the bytes.
   A later read behind a branch a stripped form left out (a span) is then read by a wave with no lane
   left too: a load with no effect, in bounds of its view. With bit `32` each read has its own branch
   (the first form, kept for A/B, `Lower::window_dwords`). With bit `64` only pixel and compute programs
   read through the windows; vertex and mesh programs are translated as with bit `16` off.
2. **The raw read.** A word in heap form (`BYTES_IN_HEAP`, bit 31) names the view's first byte at
   `B = units * 16` in the heap view, and the raw load reads the heap view's byte `B + b`: the heap form has
   no end. Any other word (a slot of the view's own) is read raw, as before.
3. **The window's row.** Window `w = B >> 15` is a constant buffer view of the 64 KiB from `w * 32 KiB` of
   the same buffer (`HostHeap::heap_view`, at `constant_window_slot() + w`). `B & 0x7fff` is at most
   32 KiB - 16 and `b` is below 32 KiB, so the row `((B & 0x7fff) + b) >> 4` lies in the window whole, and
   component `(b >> 2) & 3` of it is the dword at `B + b`.
4. **Only where the window shows it.** The window shows the heap view's bytes only if all its 64 KiB lie
   in the heap view and it has a slot: `HostHeap::window_whole` (`w` below `whole_windows`). The host sets
   bit 30 of the word (`WINDOW_WHOLE`) only with bit `16` and only then (`draw.rs` `heap_bytes_word`), and
   the program reads the window only where both top bits are set; otherwise the raw load (an offset in the
   heap view's last 32 to 64 KiB, past the windows that have slots, or the host's bit off).
5. **Every other reader drops bit 30.** The translation tells the heap form by bit 31 alone and takes the
   offset as `word << 4` in 32 bits (or `word & 0x03ff_ffff` with bit `8`); a heap-form word names no slot.
   The host tests bit 31 alone (`draw.rs`, `shows.rs`). Hand-written replacements take every entry as a slot
   (`shader_replace.rs`), so the host gives them a list of their own with a view in place of each heap-form
   word of a buffer view (`State::stage_lists`).
6. **The constant cache sees the writes.** With bit `16`, as with bit `1`, the host makes the windows and
   reserves their slots (`constant_windows`), every AccessAfter `SHADER_RESOURCE` with a shading sync
   also names `CONSTANT_BUFFER` (`Read::widen_with`), and a title's legacy barrier on a buffer also
   records a full global barrier (`buffer_barrier_global`).
7. **On the device.** The GPU test runs the raw form and bit `16` (alone and with bit `8`) on the card and
   on WARP and compares every dword with the memory's: words with the flag at the start of each whole
   window, inside it and in its last row below its half; words in heap form without it, in a whole window
   and in the windows that are not whole (their views null), up to the heap view's last row; and a view
   at a slot of its own; in both forms (bit `32` too). A second test puts the windows over the memory's
   complement, so a dword read through a window is told from its raw load: the flag of a whole window
   reads the complement in the window's half, no flag or bit `16` off reads the memory. Both pass on an
   RTX 3090 (driver 621.40) and on WARP. Dropping the flag check, the wrong component, window `B >> 14`,
   a row that leaves out `B`, no raw branch, a run that is always raw (either form) or whose branch
   targets are swapped each fail them; a run that a store does not end, that takes in another
   descriptor or a read past the cache, that reads a row twice or takes the row of a read's first
   byte each fail the translation tests.

Bit `16` changes no other translation (`bit_16_leaves_every_other_read_as_it_is`), and with it off every
program is translated byte for byte as before. With bit `8` the raw loads it keeps are still grouped.
