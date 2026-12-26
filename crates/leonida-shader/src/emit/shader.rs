//! A DXIL vertex, pixel, compute or mesh shader under construction: the module,
//! the `dx.op` declarations it calls, its signatures and bound resources,
//! and the metadata and container that wrap it up (SM 6.6, validator 1.6).

use super::bitcode::{Attr, Md, Module, Ty, V};
use super::container::{self, Binding, Psv, SigElement};

#[cfg(test)]
thread_local! {
    /// `(sampler, nonuniform)` of each view-heap handle made on this thread
    /// ([`Shader::heap_handle`]), for tests.
    pub(crate) static HEAP_HANDLES: std::cell::RefCell<Vec<(bool, bool)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Where the shader reads its user data: `b0` in this space.
pub const USER_DATA_SPACE: u32 = 0;
/// Where immediate samplers are bound: `s<n>` in this space.
pub const SAMPLER_SPACE: u32 = 0;
/// Where root CBVs and SRVs are bound: `b<root parameter index>` and
/// `t<root parameter index>` in this space.
pub const ROOT_CBV_SPACE: u32 = 1;

/// Where the lists of a program's tables are bound as root constant buffers ([`root_lists`]):
/// `b<root parameter of the table>` in this space, word `k` of the list at dword `k`.
pub const TABLE_LIST_SPACE: u32 = 3;
/// Where the constants its tables name are ([`RootConstants`]): `b<reg>` in this space.
pub const ROOT_CONSTANTS_SPACE: u32 = 2;
/// The words of a list such a buffer shows (64 KiB).
pub const TABLE_LIST_WORDS: u32 = 1 << 14;
/// The tables, and the constant views, a program has in its root at most.
pub const TABLE_LISTS_MOST: usize = 4;
pub const ROOT_CONSTANTS_MOST: usize = 8;
/// The tables in a program of a draw, which shares the root's 64 dwords with another stage.
pub const DRAW_LISTS_MOST: usize = 3;
/// The end of the bytes read through such a view: with up to 15 rows before them, in 64 KiB.
pub const ROOT_CONSTANTS_END: u32 = 65_280;

/// A table's constant view a compute program reads through a root constant buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RootConstants {
    /// The table's root parameter, and the view's entry in it.
    pub table: u8,
    pub entry: u16,
    /// `b<reg>` in [`ROOT_CONSTANTS_SPACE`].
    pub reg: u8,
    /// The end of the bytes the program reads, at places fixed in its code.
    pub end: u32,
    /// The constants begin at the root view's address, a copy of them where they do not lie on 256
    /// bytes, and the code names their rows ([`named_constants`]); else they begin at the row
    /// [`USER_CONSTANT_ROWS`] says.
    pub named: bool,
}

/// The rows a compute program reads of its [`RootConstants`] from which on it is worth a copy of
/// them to name the rows: a program so large runs a few times a frame, small ones thousands.
pub(super) const NAMED_ROWS_LEAST: u32 = 64;

/// `LEONIDA_NAMED_CONSTANTS`: whether a compute program that reads [`NAMED_ROWS_LEAST`] rows of its
/// root constants or more names them ([`RootConstants::named`]). Unset: on NVIDIA's cards, whose
/// instructions take a constant at a place the code names as an operand and load one at any other
/// place. Measured on an RTX 4070 Laptop, four passes over 2560x1440 with 48 rows a pixel: 0.47 ms
/// named, as with none, against 1.04 ms.
pub(super) fn named_constants() -> bool {
    #[cfg(test)]
    if let Some(on) = NAMED_CONSTANTS_TEST.get() {
        return on;
    }
    static ASKED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    ASKED
        .get_or_init(|| super::passes::switch_word(std::env::var("LEONIDA_NAMED_CONSTANTS").ok().as_deref()))
        .unwrap_or_else(super::host_nvidia)
}

#[cfg(test)]
thread_local! {
    /// For tests: what [`named_constants`] answers on this thread.
    pub(crate) static NAMED_CONSTANTS_TEST: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// `RootType::Other` code of a user-data dword the host computes: four bits per [`RootConstants`]
/// register, the rows of 16 bytes its constants begin after the root view's address (which lies
/// on 256 bytes).
pub const USER_CONSTANT_ROWS: u32 = 0x10b;

/// [`constants_cbv`], with [`CBV_VIEWS`] also where compute programs read constants through root
/// constant buffers ([`root_tables`]): what the host's barriers before a read must take in.
pub fn constants_as_cbv() -> u32 {
    constants_cbv() | if root_tables() { CBV_VIEWS } else { 0 }
}

/// Whether compute programs read their table lists, and the constants those name, through root
/// constant buffers where the code fixes the place: unless `LEONIDA_ROOT_TABLES` is `0` or every
/// program is kept in the form replacement shaders take ([`set_replacements_used`]). A program
/// with a replacement is not translated so ([`program_root_tables`]).
pub fn root_tables() -> bool {
    #[cfg(test)]
    if let Some(on) = ROOT_TABLES_TEST.get() {
        return on;
    }
    // (unit tests bind a program's lists and constants themselves, the way they are read without)
    if cfg!(test) {
        return false;
    }
    static ASKED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| !std::env::var("LEONIDA_ROOT_TABLES").is_ok_and(|v| matches!(v.trim(), "0" | "off" | "false" | "no")))
        && !REPLACEMENTS.load(std::sync::atomic::Ordering::Relaxed)
}

/// [`root_tables`] for the program being translated on this thread: not where a replacement is
/// kept for it ([`replaced`]), whose code reads the lists through [`SLOT_TABLES`].
pub(super) fn program_root_tables() -> bool {
    root_tables() && !replaced(super::by_hash::current_hash())
}

/// Whether the program of stage `stage` being translated on this thread reads the words of its
/// tables' lists at places fixed in its code through root constant buffers ([`TABLE_LIST_SPACE`]):
/// every compute program ([`program_root_tables`]); of a draw's, those [`draw_roots`] says, where the
/// root has room for them ([`without_root_lists`]). (The constants the lists name go through the root
/// in compute programs alone, [`RootConstants`].)
pub(super) fn root_lists(stage: crate::native::HwStage) -> bool {
    use crate::native::HwStage;
    match stage {
        HwStage::Cs => program_root_tables(),
        HwStage::Ps | HwStage::Vs | HwStage::Ms => {
            let pixel = stage == HwStage::Ps;
            let asked = pixel && super::by_hash::current_lowering().root_lists
                || draw_roots() >= if pixel { DrawRoots::Pixel } else { DrawRoots::Every };
            asked && !NO_ROOT_LISTS.get() && program_root_tables()
        }
        _ => false,
    }
}

/// The tables whose lists a program of stage `stage` reads through its root at most.
pub(super) fn table_lists_most(stage: crate::native::HwStage) -> usize {
    if stage == crate::native::HwStage::Cs || draw_roots() == DrawRoots::Listed { TABLE_LISTS_MOST } else { DRAW_LISTS_MOST }
}

/// The dwords of a root signature a stage of a draw takes at most where it reads its lists through
/// it: the two stages of a pipeline share 64.
pub(super) fn root_share(stage: crate::native::HwStage) -> u32 {
    if stage == crate::native::HwStage::Ps { 36 } else { 28 }
}

thread_local! {
    static NO_ROOT_LISTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with the lists of a draw's program read through [`SLOT_TABLES`], whatever
/// [`draw_roots`] says.
pub(super) fn without_root_lists<R>(f: impl FnOnce() -> R) -> R {
    crate::ir::scoped(&NO_ROOT_LISTS, true, f)
}

/// Which programs of a draw read their lists through the root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DrawRoots {
    /// The pixel programs `by_hash::ROOT_LISTS` names, whatever their share of it.
    Listed,
    /// Every pixel program.
    Pixel,
    /// The vertex and the mesh programs too.
    Every,
}

/// `LEONIDA_ROOT_TABLES_DRAWS`, a level of [`DrawRoots`] from `0`, the one where it is unset.
pub fn draw_roots() -> DrawRoots {
    #[cfg(test)]
    if let Some(of) = DRAW_ROOTS_TEST.get() {
        return of;
    }
    static ASKED: std::sync::OnceLock<DrawRoots> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| parse_draw_roots(std::env::var("LEONIDA_ROOT_TABLES_DRAWS").ok().as_deref()))
}

/// [`draw_roots`] of the switch's value.
pub(super) fn parse_draw_roots(value: Option<&str>) -> DrawRoots {
    match value.map(str::trim) {
        Some("1") => DrawRoots::Pixel,
        Some("2") => DrawRoots::Every,
        _ => DrawRoots::Listed,
    }
}

#[cfg(test)]
thread_local! {
    /// For tests: what [`draw_roots`] answers on this thread.
    pub(crate) static DRAW_ROOTS_TEST: std::cell::Cell<Option<DrawRoots>> = const { std::cell::Cell::new(Some(DrawRoots::Listed)) };
}

/// `LEONIDA_ROOT_TABLES_PIXEL`, on unless `0`: whether the pixel programs `by_hash::ROOT_LISTS`
/// names read their lists through the root ([`root_lists`]).
pub(super) fn root_tables_pixel() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("LEONIDA_ROOT_TABLES_PIXEL").is_ok_and(|v| matches!(v.trim(), "0" | "off" | "false" | "no")))
}

#[cfg(test)]
thread_local! {
    /// For tests: what [`root_tables`] answers on this thread.
    pub(crate) static ROOT_TABLES_TEST: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// The root SRV `t<SLOT_STRIDES>` in [`ROOT_CBV_SPACE`] of a shader that
/// reads buffers through descriptors it picks from the view heap at an
/// index it computes (SM 6.6 dynamic resources): a raw buffer of
/// [`SLOT_STRIDES_COUNT`] dwords the host keeps, dword `i` the bytes per
/// element of the buffer view at heap slot `i` (0: none or not a buffer).
/// The console's descriptor holds that stride and its hardware multiplies
/// the element index by it; the program's code does not say it, and the
/// used-resource list only names what tables hold. A shader that has this
/// root SRV also tells the host that the buffer views of the whole heap
/// must be ready when it runs, not only those its tables name. The dword's
/// top bits say more of a typed buffer view ([`VIEW_INTEGER`],
/// [`VIEW_SIGNED`]): a reader of the stride takes [`VIEW_STRIDE_BITS`].
pub const SLOT_STRIDES: u8 = 255;
/// Dwords of the [`SLOT_STRIDES`] buffer: heap indices are clamped to it.
pub const SLOT_STRIDES_COUNT: u32 = 1 << 21;
/// The bits of a [`SLOT_STRIDES`] dword that hold the stride.
pub const VIEW_STRIDE_BITS: u32 = (1 << 30) - 1;
/// In a [`SLOT_STRIDES`] dword: a typed buffer view of an integer format
/// (`UINT` or `SINT`), whose 16-bit typed accesses (`_d16`) move the
/// channels' low 16 bits, not halves converted to and from floats (the
/// face network keeps its tensors in `R16G16B16A16_UINT` and `R16_UINT`
/// views). After VIctory 4243a96a (by cool_fox 9a6c829d6).
pub const VIEW_INTEGER: u32 = 1 << 31;
/// With [`VIEW_INTEGER`]: a signed (`SINT`) format.
pub const VIEW_SIGNED: u32 = 1 << 30;

// amd-only: begin
/// The [`SLOT_STRIDES`] dword of a constant buffer view on an AMD host
/// ([`super::amd::HEAP_KINDS`]), so that it is told from a texture or an empty slot (0).
/// This value survives the stride mask, leaves both format flags clear,
/// and lies above the D3D12 maximum buffer element stride (2048).
pub const SLOT_STRIDE_CBV: u32 = VIEW_STRIDE_BITS;

// amd-only: end
/// The root SRV `t<SLOT_SHIFTS>` in [`ROOT_CBV_SPACE`] of a shader that
/// reads a buffer through a descriptor from a table or the view heap: a raw
/// buffer of [`SLOT_STRIDES_COUNT`] dwords the host keeps, dword `i` the
/// bytes (0, 4, 8 or 12) by which the raw view at host view heap slot `i`
/// begins before the console's view it was made from (0 for any other
/// kind of view). D3D12 requires a raw view to begin on 16 bytes; the
/// console's untyped views (structured and raw) begin on any dword (the
/// instance culling's index lists), so the host makes each from
/// the 16 bytes at or below its start. The shader adds the dword to every
/// byte offset through such a view, except where the sum passes 2^32 (an
/// offset the console finds outside the view stays outside it), and takes
/// it from the bytes a size query reports. Root views have their own
/// dword for it ([`USER_VIEW_BIAS`]).
///
/// A slot that shows a host ray-tracing structure has [`SHIFT_STRUCTURE`]
/// there instead.
pub const SLOT_SHIFTS: u8 = 253;

/// The [`SLOT_SHIFTS`] dword of a host view heap slot that shows a host
/// ray-tracing structure (`leonida_gpu::rt::show`), and of no other slot. A
/// replacement that picks a structure from the view heap by a slot it reads
/// from memory (a light record's) traces only a slot with it
/// (`shaders/replace/trace_shadow_rays.hlsli` `shows_structure`): any other
/// descriptor read as a structure is undefined, and on AMD RDNA 2 the walk
/// took its bytes as a node address, page-faulted in the descriptor range
/// and removed the device, or never ended and hung the GPU, at the world's
/// first frames. No raw read goes through such a slot, so no offset takes it.
pub const SHIFT_STRUCTURE: u32 = 0x80;

/// `t<SLOT_TABLES>` in [`ROOT_CBV_SPACE`] is a raw buffer of host view
/// slots the host binds for the stage: a view table's user-data dword is
/// the byte offset of the table's list there times 8, and the descriptor at
/// byte `b` of the table (its address as the console code computes it) is
/// the view at the heap slot in dword `b / 32` of the list. A stage that
/// reads a view table's descriptor lists the slot in
/// [`super::HostShader::root_srvs`]. Sampler tables are not read through
/// lists.
///
/// The dword of a constant view says where its constants lie, and the
/// shader reads them as raw bytes: with [`CONSTANTS_IN_HEAP`] set, at the
/// offset in its low 28 bits, in units of 16 bytes, of the raw view at
/// heap slot [`heap_view_slot`]; otherwise at byte 0 of the raw view at the
/// heap slot the dword names.
///
/// With [`constants_cbv_views`] the same dword, unchanged (hand-written
/// replacements read it as above), also says where a constant buffer view
/// of them is: with [`CONSTANTS_IN_HEAP`] set, in window `offset /
/// CONSTANT_WINDOW` ([`constant_window_slot`]), at `offset %
/// CONSTANT_WINDOW`; otherwise at byte 0 of the view in the slot after the
/// one the dword names.
///
/// The dword of a buffer view may say the same of the view's bytes
/// ([`BYTES_IN_HEAP`]), except where the shader takes the dword as a slot
/// alone ([`super::HostShader::slot_views`]): the host then makes no view
/// of them.
pub const SLOT_TABLES: u8 = 252;

/// The bit of a constant view's dword in a table's list ([`SLOT_TABLES`])
/// that says its constants lie in title memory the card reads in place.
pub const CONSTANTS_IN_HEAP: u32 = 1 << 31;

/// The bit of a buffer view's dword in a table's list ([`SLOT_TABLES`])
/// that says its bytes lie in title memory the card reads in place, in the
/// form of [`CONSTANTS_IN_HEAP`]: the view's first byte is at the offset in
/// the dword's low 28 bits, in units of 16 bytes, of the raw view at heap
/// slot [`heap_view_slot`]. The view has no end there: a read past its
/// bytes reads what lies after them in the title's memory. At no entry of
/// [`super::HostShader::slot_views`].
pub const BYTES_IN_HEAP: u32 = CONSTANTS_IN_HEAP;

/// The most bytes the view at [`heap_view_slot`] may show: a list's dword
/// names an offset in 28 bits of 16 bytes ([`CONSTANTS_IN_HEAP`]), and the
/// translation keeps the byte offset of every raw load below 2^31 - 64.
pub const CONSTANTS_REACH: u64 = 0x7fff_0000;

/// The view-heap slot of the raw view of the title memory the card reads
/// in place (the title's graphics heap), which a table's constants are
/// read through by offset ([`CONSTANTS_IN_HEAP`]): the first slot past the
/// null slot that ends the title's slots ([`view_title_limit`]), the same
/// in every shader translated under one limit. The host makes the view
/// there once and never again.
pub fn heap_view_slot() -> u32 {
    view_title_limit() + 1
}

/// `LEONIDA_CONSTANTS_CBV` (a bitmask: [`CBV_VIEWS`], [`CBV_UNGUARDED`],
/// [`CBV_HEAP_UNGUARDED`], [`CBV_RAW_GROUPS`]); [`CONSTANTS_CBV_DEFAULT`] when unset, empty or not a
/// number, `0` for none. One of [`crate::SWITCHES`]; each program's cache key
/// also takes the bits its own translation takes ([`constants_cbv_for`]).
pub fn constants_cbv() -> u32 {
    #[cfg(test)]
    if let Some(bits) = CONSTANTS_CBV_TEST.get() {
        return bits;
    }
    static BITS: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *BITS.get_or_init(|| parse_constants_cbv(std::env::var("LEONIDA_CONSTANTS_CBV").ok().as_deref()))
}

/// The bits of [`constants_cbv`] when the switch does not say: all four.
/// [`CBV_UNGUARDED`] and [`CBV_HEAP_UNGUARDED`] change no bit a program reads
/// or writes (`docs/design.md`). [`CBV_VIEWS`] reads the same bytes through
/// another view (`docs/design.md`, the constant buffer views' row), and was
/// measured on four cards with the picture identical to the bit's absence:
/// +13 % fps on an RTX 4070 at 4K, a gain on an RTX 3090, an RTX 5070 Ti and
/// an RTX 5090, a loss on none. [`CBV_RAW_GROUPS`] reads the same bits with
/// fewer loads (`docs/design.md`, "Bit 8"), and was measured on earlier trees
/// with the same pass: +3.0 % fps on an RTX 3090 (1920x1088 rendered to
/// 3840x2160, DLSS Performance), +1.1 % on an RTX 5070 Ti, +3.4 % on an RTX
/// 4070 Laptop in one pair (point 6 there). `7` (the
/// default before bit 8) translates without it; `0` (or `6`, the default
/// before bit 1) without bit 1 too, the player's way back: the host then
/// makes no constant buffer views either.
pub const CONSTANTS_CBV_DEFAULT: u32 = CBV_VIEWS | CBV_UNGUARDED | CBV_HEAP_UNGUARDED | CBV_RAW_GROUPS;

/// [`constants_cbv`] of the switch's value `v`.
fn parse_constants_cbv(v: Option<&str>) -> u32 {
    let v = v.unwrap_or_default().trim();
    let parsed = match v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => v.parse().ok(),
    };
    parsed.unwrap_or(CONSTANTS_CBV_DEFAULT)
}

/// [`constants_cbv`] bit: a table's constants read at an offset fixed in the
/// code, in its first [`CONSTANT_WINDOW`] bytes, go through constant buffer
/// views (`cbufferLoadLegacy`), not the raw ones. The console reads them once
/// per wave with scalar loads; a raw load goes through the memory path of
/// buffers, where a constant buffer has a cache and a path of its own. Reads
/// at offsets the code computes, and fixed ones further on, stay raw. The
/// host makes the views ([`constant_window_slot`], the slot behind a single
/// one): this bit is the host's too.
pub const CBV_VIEWS: u32 = 1;

/// [`constants_cbv`] bit: no `UMin` bound on the byte offset (or element) of
/// a raw buffer access whose value the code bounds below the limit already
/// (`super::shader::Shader::op`): the bound then gives that value back, on
/// every host. The lists' dwords (`t<SLOT_TABLES>`), the host's tables by
/// heap slot ([`SLOT_SHIFTS`], [`SLOT_STRIDES`]) and fixed offsets are read so.
pub const CBV_UNGUARDED: u32 = 2;

/// [`constants_cbv`] bit: no `UMin` bound on the byte offset of a raw load or
/// store of 32-bit components through a view of the descriptor heap (not a
/// root view) that is one dword, or whose offset the code bounds by 2^32 less
/// its width ([`Shader::heap_access_bounded`]).
///
/// The heap's views are read by direct heap indexing (`createHandleFromHeap`,
/// the root signature flagged `CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED`:
/// `leonida_gpu` `pipeline/host.rs`, and `super::host` for the tests), through
/// no descriptor range, so no range flag applies: such a view is a descriptor
/// view, which D3D12 bounds-checks (a read past it gives 0, a write is
/// dropped); root views are not checked, so they keep the bound. Every raw
/// view the host makes in the heap is smaller than the bound's 0x7fff_ffc0
/// bytes: at most the 2^27 elements D3D12 lets a buffer view have, 512 MiB
/// (`leonida_gpu` `buffer_view_ok` refuses a title's raw view of more;
/// `raw_at` and the heap view stop there). So a bounded and an unbounded
/// offset past the view both read 0 and write nothing; below it the bound
/// gives the offset back.
///
/// An access of several dwords keeps its bound unless the code bounds its
/// offset: at an offset within its width of 2^32 the hardware wraps inside the
/// access. Measured by the heap-bounds conformance test (244 cases,
/// `test/heap-view-bounds` at 3d0d51468, on an RTX 4070, an RTX 4060 and
/// WARP): a single dword reads and writes the same bits with and without the
/// bound everywhere; raw stores of 2 and 4 dwords at 0xffff_fffc do not (the
/// card writes the view's first dwords, WARP removes the device), and this
/// rule leaves them bounded. `docs/design.md` has the rule and its proof.
pub const CBV_HEAP_UNGUARDED: u32 = 4;

/// [`constants_cbv`] bit: adjacent one-dword raw loads read as one load of two to four dwords
/// (`bitcode::groups`), where the code proves the first dword's byte on four bytes and its last
/// below 2^32; and the host's bounds on the bytes a view's offsets take ([`SHIFT_MASK`],
/// [`IN_HEAP_UNITS`]) stated in the code, which such a proof needs. On by default
/// ([`CONSTANTS_CBV_DEFAULT`]) on every host: D3D gives 0 for each 32-bit component of a raw load
/// out of bounds on its own, and the group's load keeps the one-dword loads' alignment
/// (`docs/design.md`, "Bit 8"). `LEONIDA_CONSTANTS_CBV=7` turns it off alone.
pub const CBV_RAW_GROUPS: u32 = 8;

/// Bits 29 and 30 of a table list's word ([`SLOT_TABLES`]) that names a heap slot, with
/// [`packed_shifts`]: the bytes the slot's raw view begins early by (0, 4, 8 or 12) over 4. A
/// program that reads buffers through tables then needs no read of [`SLOT_SHIFTS`] for them.
pub const PACKED_SHIFT_BITS: u32 = 3 << 29;
/// How far right such a word is shifted for `& 12` to leave the bytes.
pub(super) const PACKED_SHIFT_AT: u32 = 27;

/// `word` (a list's, as the host keeps it) with the shift of its slot's raw view, `shift_of`, in
/// [`PACKED_SHIFT_BITS`]. A word that names bytes by their place in the heap view is left alone,
/// and so is one whose slot shows no raw view (a texture, a structure's mark).
#[inline]
pub fn pack_shift(word: u32, shift_of: impl FnOnce(u32) -> u32) -> u32 {
    if word & BYTES_IN_HEAP != 0 {
        return word;
    }
    word | (shift_of(word) & 12) << PACKED_SHIFT_AT
}

static REPLACEMENTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The programs replacement shaders stand in for, sorted ([`set_replaced`]).
static REPLACED: std::sync::OnceLock<Box<[u64]>> = std::sync::OnceLock::new();

/// Says that every program is to keep the form replacement shaders are written for: a list's word
/// is the slot alone and is read through [`SLOT_TABLES`], so [`packed_shifts`] and [`root_tables`]
/// are off (`LEONIDA_REPLACE_OWN_FORM=0`). Before the first translation.
pub fn set_replacements_used() {
    REPLACEMENTS.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Says which programs (their hashes, `by_hash::hash`) replacement shaders stand in for. A
/// replacement takes a list's word as the slot alone and the program's translated interface as its
/// own, so these programs are translated in that form ([`replaced`]) and the host gives their
/// stages lists in it; every other program keeps the forms of its own. Before the first
/// translation; a later call changes nothing.
pub fn set_replaced(mut programs: Vec<u64>) {
    programs.sort_unstable();
    programs.dedup();
    let _ = REPLACED.set(programs.into_boxed_slice());
}

/// Whether the program of hash `hash` is one replacement shaders stand in for ([`set_replaced`]).
pub fn replaced(hash: u64) -> bool {
    #[cfg(test)]
    if let Some(of) = REPLACED_TEST.get() {
        return of == hash;
    }
    REPLACED.get().is_some_and(|programs| programs.binary_search(&hash).is_ok())
}

#[cfg(test)]
thread_local! {
    /// For tests: the one program [`replaced`] names on this thread.
    pub(crate) static REPLACED_TEST: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Whether the host puts the shifts of raw views into the words of table lists
/// ([`PACKED_SHIFT_BITS`]) and translations take them from there: unless
/// `LEONIDA_PACKED_SHIFTS` is `0` or every program is kept in the form replacement shaders take
/// ([`set_replacements_used`]). A program with a replacement does not take them, and its stages
/// are given lists without them ([`plain_words`]).
pub fn packed_shifts() -> bool {
    static ASKED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| !std::env::var("LEONIDA_PACKED_SHIFTS").is_ok_and(|v| matches!(v.trim(), "0" | "off" | "false" | "no")))
        && !REPLACEMENTS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether the stages of the program of hash `hash` take a list's words without the shifts the
/// others' hold ([`packed_shifts`]): where a replacement is kept for it ([`replaced`]), whether it
/// runs or the translation does.
pub fn plain_words(hash: u64) -> bool {
    packed_shifts() && replaced(hash)
}

/// [`packed_shifts`] for the program being translated on this thread.
pub(super) fn program_packed_shifts() -> bool {
    packed_shifts() && !replaced(super::by_hash::current_hash())
}

/// `rules` (`by_hash::rules_for`) for the shader cache's key of the program of hash `hash`: marked
/// where a replacement is kept for it, as its translation is then another one ([`replaced`]).
pub(super) fn replaced_keyed(rules: [u8; 32], hash: u64) -> [u8; 32] {
    if !(replaced(hash) && (packed_shifts() || root_tables())) {
        return rules;
    }
    let mut h = blake3::Hasher::new();
    h.update(b"leonida: in the form its replacement takes");
    h.update(&rules);
    *h.finalize().as_bytes()
}

/// With [`CBV_RAW_GROUPS`]: the bits of a dword of the host's table of view shifts
/// ([`SLOT_SHIFTS`]) a program keeps. The host writes 0, 4, 8 or 12 there (`leonida-gpu`
/// `descriptor/host.rs` `raw_window`: a raw view's start below the title's on 16 bytes, from a
/// start on 4), [`SHIFT_STRUCTURE`] for a ray-tracing structure, and nothing else
/// (`write_shift` is the table's one writer, over a table made of zeros): every one of them
/// keeps its bits, and the program then knows a shift below 256 and on four bytes.
pub const SHIFT_MASK: u32 = 0xfc;

/// With [`CBV_RAW_GROUPS`]: the bits of a table list's dword a program keeps as the 16-byte units
/// of its bytes' offset in the heap view ([`BYTES_IN_HEAP`], [`CONSTANTS_IN_HEAP`]). The host names
/// only bytes inside that view (`leonida-gpu` `HostHeap::heap_view`), which shows at most 2^29
/// bytes (`heap_view_bytes`: a raw view has at most 2^27 elements), so the units are at most 2^25:
/// they keep their bits, and the program then knows an offset below 2^30.
pub const IN_HEAP_UNITS: u32 = 0x03ff_ffff;

/// Whether [`CBV_VIEWS`] is set: the host makes the views (whatever
/// `LEONIDA_CONSTANTS_CBV_ONLY` names, [`constants_cbv_for`]).
pub fn constants_cbv_views() -> bool {
    constants_cbv() & CBV_VIEWS != 0
}

/// The bits of [`constants_cbv`] the translation of the program of hash
/// `hash` (`by_hash::hash`) takes: all of them, or with
/// `LEONIDA_CONSTANTS_CBV_ONLY=<file>` (a text file of program hashes, 16 hex
/// digits each, the first word of a line) only for the programs it lists, and
/// none for the others, which are translated as with the switch at `0`. For
/// measurements only; each program's cache key takes its own bits
/// (`by_hash::rules_for`).
pub fn constants_cbv_for(hash: u64) -> u32 {
    static ONLY: std::sync::OnceLock<Option<std::collections::HashSet<u64>>> = std::sync::OnceLock::new();
    let bits = constants_cbv();
    if bits == 0 {
        return 0;
    }
    let only = ONLY.get_or_init(|| {
        let path = std::env::var_os("LEONIDA_CONSTANTS_CBV_ONLY").filter(|p| !p.is_empty())?;
        let text = std::fs::read_to_string(path).unwrap_or_default();
        Some(
            text.lines()
                .filter_map(|l| l.split_whitespace().next())
                .filter_map(|w| u64::from_str_radix(w.trim_start_matches('#'), 16).ok())
                .collect(),
        )
    });
    match only {
        Some(listed) if !listed.contains(&hash) => 0,
        _ => bits,
    }
}

/// The bits of [`constants_cbv`] the program being translated on this
/// thread takes ([`constants_cbv_for`]).
pub(super) fn program_cbv() -> u32 {
    #[cfg(test)]
    if let Some(bits) = CONSTANTS_CBV_TEST.get() {
        return bits;
    }
    constants_cbv_for(super::by_hash::current_hash())
}

#[cfg(test)]
thread_local! {
    /// For tests: what [`constants_cbv`] answers on this thread.
    pub(crate) static CONSTANTS_CBV_TEST: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

/// With [`constants_cbv_views`], the constant buffer views over the memory that
/// [`heap_view_slot`] shows raw: view `i`, at heap slot
/// [`constant_window_slot`] + `i`, shows the 64 KiB (the most a constant
/// buffer view may) from byte `i * CONSTANT_WINDOW` on. A row read at byte
/// `b` < [`CONSTANT_WINDOW`] of constants that begin in a view's first
/// [`CONSTANT_WINDOW`] bytes lies in the view whole; the host names such a
/// place in the heap view only where its window shows all 64 KiB
/// (`leonida_gpu` `HostHeap::window_whole`), so the row is the raw view's
/// row there, byte for byte.
pub const CONSTANT_WINDOW: u32 = 1 << 15;
/// The windows there is room for (256 MiB of memory).
pub const CONSTANT_WINDOWS: u32 = 1 << 13;

/// The host's single slots, from [`heap_view_slot`] on (the host makes as
/// many): those a list names for constants that lie elsewhere than in the
/// heap view.
pub const SINGLE_SLOTS: u32 = 1 << 17;

/// The view-heap slot of the first of [`CONSTANT_WINDOWS`]: behind
/// [`loop_report_slot`]'s, whether or not the host shows that buffer.
pub fn constant_window_slot() -> u32 {
    heap_view_slot() + 2
}

/// The view-heap slot of a null constant buffer view, behind the windows:
/// what the constants of an entry that names no place for them are read
/// through (zeros).
pub fn null_constants_slot() -> u32 {
    constant_window_slot() + CONSTANT_WINDOWS
}

/// Entries of the loop report's buffer ([`loop_report_slot`]), a power of
/// two; an entry is four dwords.
pub const LOOP_REPORT_ENTRIES: u32 = 1 << 16;

/// The view-heap slot of the loop report's buffer ([`super::loop_report`]):
/// the slot after [`heap_view_slot`], the same in every shader translated
/// under one limit. The host shows the buffer there, writable; where it
/// does not, the slot is null and the stores do nothing.
pub fn loop_report_slot() -> u32 {
    heap_view_slot() + 1
}

/// What the loop at console offset `offset` of program `hash` stores when a
/// lane of it is stopped by the iteration limit: the entry it stores to,
/// and the entry's dwords (the hash's halves, the offset, and the three
/// exclusive-ored with a mark, by which [`loop_report_read`] tells an entry
/// two programs wrote at once from a whole one).
pub fn loop_report_entry(hash: u64, offset: u32) -> (u32, [u32; 4]) {
    let (hi, lo) = ((hash >> 32) as u32, hash as u32);
    let entry = (lo ^ offset.wrapping_mul(0x9e37_79b1)) & (LOOP_REPORT_ENTRIES - 1);
    (entry, [hi, lo, offset, hi ^ lo ^ offset ^ LOOP_REPORT_MARK])
}

const LOOP_REPORT_MARK: u32 = 0x4c4f_4f50;

/// The program and loop offset of a loop report entry, if it is whole
/// ([`loop_report_entry`]).
pub fn loop_report_read(d: [u32; 4]) -> Option<(u64, u32)> {
    (d[3] == d[0] ^ d[1] ^ d[2] ^ LOOP_REPORT_MARK).then(|| (u64::from(d[0]) << 32 | u64::from(d[1]), d[2]))
}

/// Buckets of the mesh count report's buffer ([`mesh_report_slot`]): a
/// group adds to bucket `group id & 63`, which keeps the atomics apart.
pub const MESH_REPORT_BUCKETS: u32 = 64;
/// Dwords of one bucket of the mesh count report: the cells of
/// [`mesh_report_cell`], the rest unused.
pub const MESH_REPORT_DWORDS: u32 = 16;

/// The cells of a bucket of the mesh count report (`LEONIDA_MESH_EXACT=report`
/// or `verify`, [`super::mesh_exact`]).
pub mod mesh_report_cell {
    pub const GROUPS: u32 = 0;
    pub const VERTICES: u32 = 1;
    pub const VERTICES_DECLARED: u32 = 2;
    pub const PRIMITIVES: u32 = 3;
    pub const PRIMITIVES_DECLARED: u32 = 4;
    pub const OVER_MAX: u32 = 5;
    pub const UNEQUAL: u32 = 6;
    pub const CUT_PRIMITIVES: u32 = 7;
    pub const CUT_VERTICES: u32 = 8;
    pub const CUT_INDICES: u32 = 9;
    pub const FALLBACK_GROUPS: u32 = 10;
    #[allow(dead_code)]
    pub const USED: u32 = 11;
}

/// The view-heap slot of the mesh count report's buffer: the loop report's
/// ([`loop_report_slot`]), which the host shows for the one or the other.
pub fn mesh_report_slot() -> u32 {
    loop_report_slot()
}

/// Title memory by address (`resource::MEMORY`): console code reads and
/// writes through raw 40-bit addresses it takes from root constants,
/// descriptors and other memory (the ray-tracing structure builder and the
/// programs that walk its structures). The host keeps copies of the title
/// memory shaders use; a shader with such an access finds the copy by the
/// address:
///
/// - the root SRV `t<SLOT_MEMORY>` in [`ROOT_CBV_SPACE`] is a directory of
///   [`MEMORY_PAGES`] entries of two dwords, one per 64 KiB of title
///   address space: the number of the host copy holding that page (0: none
///   yet) and the page's byte offset in that copy;
/// - copy `n` is the raw buffer view at view-heap slot `base + n`, `base`
///   the user-data dword of kind [`USER_MEMORY_BASE`]; slot `base` itself
///   reads zeros and drops writes;
/// - the root UAV `u<SLOT_FAULTS>` takes the page numbers of accesses that
///   found no copy ([`MEMORY_FAULTS`] dwords, dword 0 a sink), which the
///   host reads afterwards to make those copies for the frames to come.
pub const SLOT_MEMORY: u8 = 254;
/// See [`SLOT_MEMORY`].
pub const SLOT_FAULTS: u8 = 253;
/// Entries of the [`SLOT_MEMORY`] directory: title addresses below 128 GiB.
pub const MEMORY_PAGES: u32 = 1 << 21;
/// Dwords of the [`SLOT_FAULTS`] buffer.
pub const MEMORY_FAULTS: u32 = 4096;
/// `RootType::Other` code of a user-data dword the host computes: the view
/// heap slot of the memory copies' views ([`SLOT_MEMORY`]).
pub const USER_MEMORY_BASE: u32 = 0x100;
/// `RootType::Other` code of a user-data dword the host computes: the low
/// 32 bits of the title address of the buffer view at dword `dword` of the
/// descriptor table of root parameter `slot`; [`USER_VIEW_ADDRESS`] + 1:
/// its bits from 32 up. (Console code reads the address out of a buffer
/// descriptor and uses it as a pointer.)
pub const USER_VIEW_ADDRESS: u32 = 0x101;
/// `RootType::Other` code of a user-data dword the host computes: the
/// bytes (0 to 15) by which the raw view the host binds for the root view
/// of root parameter `slot` begins before the title's address. A raw view
/// begins on 16 bytes of its host buffer; the console's root views begin
/// anywhere (the structure builder's counters sit at addresses ending in
/// 4 and c). The shader adds the dword to every byte offset through that
/// view. Asked for every root UAV, and for the root SRVs of programs with
/// a spilled user-data table.
pub const USER_VIEW_BIAS: u32 = 0x103;
/// `RootType::Other` code of a user-data dword the host sets: the number of
/// the first thread group in x. The console dispatches any number of groups
/// in one dimension; the host at most 65,535, so a larger dispatch runs in
/// parts, each with the groups before it here. Asked for by compute programs
/// that are told the x number alone (the one-dimensional ones).
pub const USER_GROUP_BASE: u32 = 0x104;
/// `RootType::Other` code of a user-data dword the host sets: the pixels of
/// a 2 x 2 quad the draw enables (the title's quad sample mask), bit
/// `(x & 1) | (y & 1) << 1` for the pixel at window position (x, y). Asked
/// for by the quad mask variant of a pixel program
/// (`super::translate_quad_masked`) and by the pixel stage a pipeline
/// without one gets in its variant (`super::quad_mask_ps`).
/// (`sites::USER_RTAS` takes 0x105 to 0x108.)
pub const USER_QUAD_MASK: u32 = 0x109;
/// `RootType::Other` code of a user-data dword the host sets to 0. On NVIDIA,
/// every other user-data read of a graphics stage adds it to its row
/// (`lower.rs` `user_at`, `user_zero_wanted`, `super::quad_mask_dword`), so the
/// row is one the driver cannot know when it compiles the program: NVIDIA
/// drivers (seen on generations 20 to 50, drivers 566 to 621) return stale
/// values for some reads of root constants at a row the code names, in pixel
/// programs of mesh-shader pipelines (objects drawn black or flashing). The
/// same rows read at an unknown row are always right.
pub const USER_ZERO: u32 = 0x10a;
/// `RootType::Other` code of a user-data dword the host computes for a replacement shader that
/// declares promoted bindings (`leonida-gpu` `shader_replace`, `.srvs`/`.tsrvs`/`.tuavs`): two bits
/// per raw view, the bytes it begins before the title's view (0, 4, 8 or 12) over 4. No translation
/// declares it. (`USER_CONSTANT_ROWS` takes 0x10b.)
pub const USER_PROMOTED_SHIFTS: u32 = 0x10c;

/// `ShaderFlags` bits (metadata) and their `SFI0` feature bits.
pub(crate) mod flags {
    pub const RAW_BUFFERS: u64 = 1 << 4;
    /// 16-bit types, as the next says native ones.
    pub const LOW_PRECISION: u64 = 1 << 5;
    pub const NATIVE_LOW_PRECISION: u64 = 1 << 23;
    /// Native 16-bit operations.
    pub const NATIVE_16BIT: u64 = LOW_PRECISION | NATIVE_LOW_PRECISION;
    pub const DOUBLES: u64 = 1 << 2;
    /// ForceEarlyDepthStencil (no `SFI0` bit).
    pub const EARLY_DEPTH: u64 = 1 << 3;
    pub const STENCIL_REF: u64 = 1 << 11;
    pub const TYPED_UAV_LOADS: u64 = 1 << 13;
    pub const WAVE_OPS: u64 = 1 << 19;
    pub const BARYCENTRICS: u64 = 1 << 22;
    pub const INT64: u64 = 1 << 20;
    pub const ATOMIC_TYPED64: u64 = 1 << 27;
    pub const ATOMIC_HEAP64: u64 = 1 << 32;
    /// Inline ray queries (`crate::emit::sites`).
    pub const RAYTRACING_TIER_1_1: u64 = 1 << 25;
    /// Rasterizer-ordered views (`Shader::ordered_views`).
    pub const ROVS: u64 = 1 << 18;
    pub const RESOURCE_HEAP: u64 = 1 << 30;
    pub const SAMPLER_HEAP: u64 = 1 << 31;
}

pub(crate) struct Types {
    pub void: Ty,
    pub i1: Ty,
    pub i32: Ty,
    pub f32: Ty,
    pub handle: Ty,
    pub props: Ty,
    pub bind: Ty,
    pub cbuf_ret: Ty,
    pub res_ret: Ty,
}

/// What a mesh shader declares beyond its thread-group size.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mesh {
    pub max_vertices: u32,
    pub max_primitives: u32,
    /// 1 lines, 2 triangles.
    pub topology: u8,
}

/// What a geometry shader declares: triangles in, triangle strips out on
/// stream 0, one instance.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Geometry {
    pub max_vertices: u32,
}

/// The null slot every host view heap keeps at its end (0: no limit). Shaders translated while
/// it is set read that slot for any view index at or past it. A read past a heap's end is
/// undefined: a host that caps its heap (NVIDIA at 1 000 000 views; a retail game's heap is
/// larger) hung its GPU (GPU-based validation: "descriptor heap index out of bounds"), and AMD
/// RDNA3 took a page fault and removed the device.
static VIEW_LIMIT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// See [`VIEW_LIMIT`]: `null_slot` is the last slot of the host's view heap, kept null.
pub fn set_view_heap_limit(null_slot: u32) {
    VIEW_LIMIT.store(null_slot, std::sync::atomic::Ordering::Relaxed);
}

/// See [`VIEW_LIMIT`]: the null slot shaders translated now clamp view indices to (0: none).
pub fn view_heap_limit() -> u32 {
    VIEW_LIMIT.load(std::sync::atomic::Ordering::Relaxed)
}

/// The end of the title's slots in the host's view heap, itself a null
/// slot (0: none). The host's own regions lie past it,
/// so an index a program computes into the heap (root type `ResourceHeap`)
/// is clamped to it; indices read from a table's list are not.
static TITLE_LIMIT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// See [`TITLE_LIMIT`].
pub fn set_view_title_limit(null_slot: u32) {
    TITLE_LIMIT.store(null_slot, std::sync::atomic::Ordering::Relaxed);
}

/// See [`TITLE_LIMIT`].
pub fn view_title_limit() -> u32 {
    TITLE_LIMIT.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) struct Shader {
    pub m: Module,
    pub t: Types,
    pub pixel: bool,
    pub inputs: Vec<SigElement>,
    pub outputs: Vec<SigElement>,
    /// A mesh shader's per-primitive outputs.
    pub prims: Vec<SigElement>,
    /// A mesh shader (`threads` is its thread-group size).
    pub mesh: Option<Mesh>,
    /// A geometry shader (the rectangle stage, `rect.rs`); `pixel` is false.
    pub geometry: Option<Geometry>,
    /// Dwords of user data the shader reads (0: no user-data buffer).
    pub user_data: u32,
    /// Immediate samplers, bound as `s0..` in [`SAMPLER_SPACE`].
    pub samplers: u32,
    /// Bit n: immediate sampler n is a comparison sampler.
    pub cmp_samplers: u64,
    /// Root CBVs read, by root parameter index, with their handles.
    pub root_cbvs: Vec<(u8, V)>,
    /// The table lists and constants read through root constant buffers ([`root_tables`]).
    pub table_lists: Vec<(u8, V)>,
    pub root_constants: Vec<(RootConstants, V)>,
    /// Root SRVs (raw buffers) read, likewise.
    pub root_srvs: Vec<(u8, V)>,
    /// Root UAVs (raw buffers) read or written, likewise.
    pub root_uavs: Vec<(u8, V)>,
    pub flags: u64,
    /// Every UAV heap handle is rasterizer ordered (`by_hash::ORDERED_VIEWS`).
    pub ordered_views: bool,
    // amd-only: begin
    /// Every UAV heap handle is globally coherent (`super::amd::COHERENT_VIEWS`).
    pub coherent_views: bool,
    // amd-only: end
    /// A compute shader with this thread-group size.
    pub threads: Option<[u32; 3]>,
    /// The wave size a compute shader requires (`WaveSize`).
    pub wave_size: Option<u32>,
    /// Thread-group shared memory, in dwords.
    pub lds_dwords: u32,
    lds: Option<V>,
    main: V,
    pub entry: usize,
}

impl Shader {
    /// Whether a compute shader's thread group is declared as one row (see
    /// [`Shader::host_threads`]).
    pub fn flat_group(&self) -> bool {
        match (self.threads, self.wave_size, self.mesh) {
            (Some(t), Some(wave), None) => {
                wave != 0 && t[0] % wave != 0 && t.iter().product::<u32>() % wave == 0
            }
            _ => false,
        }
    }

    /// The thread group the DXIL declares: the console's, except that a
    /// compute shader requiring a wave size its group's width is not a
    /// multiple of (8x4 threads in waves of 32) declares the same threads
    /// in one row, and takes each thread's place in the console's group
    /// from its flat index.
    ///
    /// Such a shader takes a host wave to hold a wave-aligned run of the
    /// group's flat thread indices (`Lower::thread_id`). D3D12 drivers form
    /// waves that way. Vulkan promises full subgroups only to a compute
    /// shader whose group width is a multiple of the subgroup size, and
    /// vkd3d-proton asks for them only then (`state.c`: `cs_workgroup_size[0]
    /// % subgroup_size_alignment`); otherwise the lanes of a wave are the
    /// driver's choice, two threads can take the same place in the group,
    /// and the title's ray-tracing programs, which keep a stack per thread
    /// in shared memory, never finish (seen
    /// under Proton on an NVIDIA GPU: the submission stood on
    /// the card until the title's watchdog ended the run).
    pub fn host_threads(&self) -> Option<[u32; 3]> {
        let t = self.threads?;
        Some(if self.flat_group() { [t.iter().product(), 1, 1] } else { t })
    }

    pub fn new(pixel: bool) -> Self {
        let mut m = Module::default();
        let void = m.void();
        let i1 = m.int(1);
        let i8 = m.int(8);
        let i32 = m.int(32);
        let f32 = m.float();
        let i8p = m.ptr(i8);
        let handle = m.named_struct("dx.types.Handle", vec![i8p]);
        let props = m.named_struct("dx.types.ResourceProperties", vec![i32, i32]);
        let bind = m.named_struct("dx.types.ResBind", vec![i32, i32, i32, i8]);
        let cbuf_ret = m.named_struct("dx.types.CBufRet.i32", vec![i32, i32, i32, i32]);
        let res_ret = m.named_struct("dx.types.ResRet.f32", vec![f32, f32, f32, f32, i32]);
        let main_ty = m.func_ty(void, vec![]);
        m.ptr(main_ty);
        let main = m.function("main", main_ty, None, true);
        let entry = m.new_block();
        Shader {
            m,
            t: Types {
                void,
                i1,
                i32,
                f32,
                handle,
                props,
                bind,
                cbuf_ret,
                res_ret,
            },
            pixel,
            inputs: Vec::new(),
            outputs: Vec::new(),
            prims: Vec::new(),
            mesh: None,
            geometry: None,
            user_data: 0,
            samplers: 0,
            cmp_samplers: 0,
            root_cbvs: Vec::new(),
            table_lists: Vec::new(),
            root_constants: Vec::new(),
            root_srvs: Vec::new(),
            root_uavs: Vec::new(),
            flags: 0,
            ordered_views: false,
            // amd-only: begin
            coherent_views: false,
            // amd-only: end
            threads: None,
            wave_size: None,
            lds_dwords: 0,
            lds: None,
            main,
            entry,
        }
    }

    /// A compute shader written for waves of 64 lanes, rewritten for host waves of 32 whose
    /// threads each carry console lanes `n` and `n + 32` ([`super::bitcode`]'s lane pairs): it
    /// then requires waves of 32 and declares half the console's threads, in one row (a
    /// width that is a multiple of the wave size, so the host fills its waves). A group of
    /// several console waves gets one dword of group memory, from which its host waves take
    /// their console wave's number behind a group barrier of `mode` in the entry block.
    pub fn pair_lanes(&mut self, mode: u32) -> Result<(), &'static str> {
        let threads = self.threads.map(|t| t.iter().product::<u32>());
        let group = match (threads, self.wave_size, self.mesh) {
            (Some(g), Some(64), None) if g % 64 == 0 => g,
            _ => return Err("lane pairs: not a compute program of whole 64-lane waves"),
        };
        let counter = if group > 64 {
            if self.lds_dwords >= 8192 {
                return Err("lane pairs: group shared memory full");
            }
            let (lds, slot) = if self.lds.is_some() {
                let arr = self.m.array(1, self.t.i32);
                self.lds_dwords += 1;
                (self.m.global("pairs", arr, 3), 0)
            } else {
                let slot = self.lds_dwords;
                self.lds_dwords += 1;
                (self.lds(), slot)
            };
            Some((lds, slot, mode))
        } else {
            None
        };
        self.m.pair_lanes(counter)?;
        self.m.lane_pairs = true;
        self.threads = Some([group / 2, 1, 1]);
        self.wave_size = Some(32);
        self.flags |= flags::WAVE_OPS;
        Ok(())
    }

    /// The thread-group shared memory: `[lds_dwords x i32]` in address
    /// space 3.
    pub fn lds(&mut self) -> V {
        if let Some(g) = self.lds {
            return g;
        }
        let arr = self.m.array(self.lds_dwords, self.t.i32);
        let g = self.m.global("lds", arr, 3);
        self.lds = Some(g);
        g
    }

    /// Takes the group memory as the clean-up passes left it.
    fn sync_lds_global(&mut self) {
        match self.m.resolve_lds_state() {
            super::bitcode::LdsState::Valid { global, dwords } => {
                self.lds = Some(global);
                self.lds_dwords = dwords;
            }
            super::bitcode::LdsState::Absent => {
                if self.lds.take().is_some() {
                    self.lds_dwords = 0;
                }
            }
            super::bitcode::LdsState::Unsupported => {}
        }
    }

    /// For [`CBV_HEAP_UNGUARDED`]: whether `args` of `rawBufferLoad` or
    /// `rawBufferStore` (`opcode` 139, 140; `name` with its overload) access a
    /// view of the descriptor heap in 32-bit components at an offset that does
    /// not wrap within the access: one dword, or an offset the code bounds by
    /// 2^32 less the access's bytes ([`super::bitcode::Module::u32_bound`]).
    fn heap_access_bounded(&self, name: &str, opcode: u32, args: &[V]) -> bool {
        let mask_at = match opcode {
            139 => 3,
            140 => 7,
            _ => return false,
        };
        if !(name.ends_with(".f32") || name.ends_with(".i32")) || !args.first().is_some_and(|&h| self.m.from_heap(h)) {
            return false;
        }
        let Some(mask) = args.get(mask_at).and_then(|&m| self.m.int_value(m)) else {
            return false;
        };
        // (Components 0 up to the highest one the mask names.)
        let bytes = 4 * u64::from(8 - (mask as u8).leading_zeros());
        bytes == 4 || u64::from(self.m.u32_bound(args[1])) + bytes <= 1 << 32
    }

    /// Calls `dx.op.<name>` (class and overload) with `opcode` and `args`.
    pub fn op(
        &mut self,
        block: usize,
        name: &str,
        attr: Attr,
        ret: Ty,
        opcode: u32,
        args: &[V],
    ) -> V {
        #[cfg(test)]
        record(|| name.to_owned());
        // A buffer offset or element index stays below 2 GiB of bytes.
        // Offsets the title computes from data wrap to near 2^32 (a record
        // before the first, `(x - 1) * stride`); the console reads zeros
        // there and so does a host that bounds the access, but NVIDIA's
        // card under vkd3d-proton adds such an offset to the buffer's
        // address without bounding it: an MMU fault on memory that is no
        // buffer's, a submission that never ends, and the title's watchdog
        // (its breadcrumbs named a different program every run; the base
        // project's pull requests 526 and 542 measured the same on an RTX
        // 5090). Clamped, the access is still past every host buffer, which
        // is bounded as before.
        let mut bounded_stack = [V::Const(0); 16];
        let bounded_heap: Vec<V>;
        let args = match opcode {
            // rawBufferLoad, rawBufferStore: bytes. bufferLoad, bufferStore:
            // elements of at most 16 bytes. atomicCompareExchange, atomicBinOp:
            // the first coordinate.
            139 | 140 | 68 | 69 | 79 | 78 => {
                let at = if opcode == 78 { 2 } else { 1 };
                let most = if matches!(opcode, 68 | 69) { 0x07ff_ffff } else { 0x7fff_ffc0 };
                let i32t = self.t.i32;
                // (Where the code bounds the value by `most` already, the
                // bound would give it back: left out with `CBV_UNGUARDED`.)
                let bits = if args.len() > at { program_cbv() } else { 0 };
                let bounded = (bits & CBV_UNGUARDED != 0 && self.m.u32_bound(args[at]) <= most)
                    || (bits & CBV_HEAP_UNGUARDED != 0 && self.heap_access_bounded(name, opcode, args));
                if args.len() > at && self.m.type_of(args[at]) == i32t && !bounded {
                    let last = self.m.i32(most);
                    let v = self.op(block, "binary.i32", Attr::ReadNone, i32t, 40, &[args[at], last]);
                    if args.len() <= bounded_stack.len() {
                        bounded_stack[..args.len()].copy_from_slice(args);
                        bounded_stack[at] = v;
                        &bounded_stack[..args.len()]
                    } else {
                        let mut all = args.to_vec();
                        all[at] = v;
                        bounded_heap = all;
                        &bounded_heap[..]
                    }
                } else {
                    args
                }
            }
            _ => args,
        };
        let f = if let Some(f) = self.m.existing_dx_op(name, ret, self.t.i32, args) {
            f
        } else {
            let mut params = Vec::with_capacity(1 + args.len());
            params.push(self.t.i32);
            params.extend(args.iter().map(|&a| self.m.type_of(a)));
            let fty = self.m.func_ty(ret, params);
            self.m.ptr(fty);
            self.m
                .function(&format!("dx.op.{name}"), fty, Some(attr), false)
        };
        let mut all = Vec::with_capacity(1 + args.len());
        all.push(self.m.i32(opcode));
        all.extend_from_slice(args);
        self.m.call(block, f, all)
    }

    /// The handle of the user-data constant buffer, made in the entry block.
    pub fn user_data_handle(&mut self) -> V {
        let bind = [
            self.m.i32(0),
            self.m.i32(0),
            self.m.i32(USER_DATA_SPACE),
            self.m.i8(2), // CBV
        ];
        let bind = self.m.aggregate(self.t.bind, &bind);
        let block = self.entry;
        let (i, f) = (self.m.i32(0), self.m.bool(false));
        let h = self.op(
            block,
            "createHandleFromBinding",
            Attr::ReadNone,
            self.t.handle,
            217,
            &[bind, i, f],
        );
        // The size is known in `finish`, which fixes this placeholder.
        self.annotate(block, h, 13, u32::MAX)
    }

    /// The handle of the root CBV of root parameter `slot`, made in the
    /// entry block.
    pub fn root_cbv_handle(&mut self, slot: u8) -> V {
        if let Some(&(_, h)) = self.root_cbvs.iter().find(|r| r.0 == slot) {
            return h;
        }
        let r = self.m.i32(u32::from(slot));
        let bind = [r, r, self.m.i32(ROOT_CBV_SPACE), self.m.i8(2)];
        let bind = self.m.aggregate(self.t.bind, &bind);
        let f = self.m.bool(false);
        let block = self.entry;
        let h = self.op(
            block,
            "createHandleFromBinding",
            Attr::ReadNone,
            self.t.handle,
            217,
            &[bind, r, f],
        );
        let h = self.annotate(block, h, 13, 65536);
        self.root_cbvs.push((slot, h));
        h
    }

    /// The handle of the root constant buffer `b<reg>` in `space`, made in the entry block.
    fn cbv_in(&mut self, space: u32, reg: u8) -> V {
        let r = self.m.i32(u32::from(reg));
        let bind = [r, r, self.m.i32(space), self.m.i8(2)];
        let bind = self.m.aggregate(self.t.bind, &bind);
        let f = self.m.bool(false);
        let block = self.entry;
        let h = self.op(block, "createHandleFromBinding", Attr::ReadNone, self.t.handle, 217, &[bind, r, f]);
        self.annotate(block, h, 13, 65536)
    }

    /// The handle of the list of the table at root parameter `slot` ([`TABLE_LIST_SPACE`]).
    pub fn table_list_handle(&mut self, slot: u8) -> V {
        if let Some(&(_, h)) = self.table_lists.iter().find(|r| r.0 == slot) {
            return h;
        }
        let h = self.cbv_in(TABLE_LIST_SPACE, slot);
        self.table_lists.push((slot, h));
        h
    }

    /// The handle of the constants `of` ([`ROOT_CONSTANTS_SPACE`]).
    pub fn root_constants_handle(&mut self, of: RootConstants) -> V {
        if let Some(&(_, h)) = self.root_constants.iter().find(|r| r.0.reg == of.reg) {
            return h;
        }
        let h = self.cbv_in(ROOT_CONSTANTS_SPACE, of.reg);
        self.root_constants.push((of, h));
        h
    }

    /// The handle of the root SRV (a raw buffer) of root parameter `slot`.
    pub fn root_srv_handle(&mut self, slot: u8) -> V {
        if let Some(&(_, h)) = self.root_srvs.iter().find(|r| r.0 == slot) {
            return h;
        }
        let r = self.m.i32(u32::from(slot));
        let bind = [r, r, self.m.i32(ROOT_CBV_SPACE), self.m.i8(0)];
        let bind = self.m.aggregate(self.t.bind, &bind);
        let f = self.m.bool(false);
        let block = self.entry;
        let h = self.op(
            block,
            "createHandleFromBinding",
            Attr::ReadNone,
            self.t.handle,
            217,
            &[bind, r, f],
        );
        let h = self.annotate(block, h, 11, 0);
        self.flags |= flags::RAW_BUFFERS;
        self.root_srvs.push((slot, h));
        h
    }

    /// The handle of the host ray-tracing structure `t<slot>` in [`ROOT_CBV_SPACE`]
    /// (`crate::emit::sites::SLOT_RTAS`), made in the entry block.
    pub fn rtas_handle(&mut self, slot: u8) -> V {
        if let Some(&(_, h)) = self.root_srvs.iter().find(|r| r.0 == slot) {
            return h;
        }
        let r = self.m.i32(u32::from(slot));
        let bind = [r, r, self.m.i32(ROOT_CBV_SPACE), self.m.i8(0)];
        let bind = self.m.aggregate(self.t.bind, &bind);
        let f = self.m.bool(false);
        let block = self.entry;
        let h = self.op(
            block,
            "createHandleFromBinding",
            Attr::ReadNone,
            self.t.handle,
            217,
            &[bind, r, f],
        );
        // (shape 16: a ray-tracing structure)
        let h = self.annotate(block, h, 16, 0);
        self.flags |= flags::RAW_BUFFERS | flags::RAYTRACING_TIER_1_1;
        self.root_srvs.push((slot, h));
        h
    }

    /// The acceleration structure in a directly indexed descriptor heap slot.
    pub fn rtas_heap_handle(&mut self, block: usize, index: V) -> V {
        let h = self.heap_handle(block, index, false, false, (16, 0));
        self.flags |= flags::RAYTRACING_TIER_1_1;
        h
    }

    /// The handle of the root UAV (a raw buffer) of root parameter `slot`:
    /// `u<slot>` in [`ROOT_CBV_SPACE`].
    pub fn root_uav_handle(&mut self, slot: u8) -> V {
        if let Some(&(_, h)) = self.root_uavs.iter().find(|r| r.0 == slot) {
            return h;
        }
        let r = self.m.i32(u32::from(slot));
        let bind = [r, r, self.m.i32(ROOT_CBV_SPACE), self.m.i8(1)];
        let bind = self.m.aggregate(self.t.bind, &bind);
        let f = self.m.bool(false);
        let block = self.entry;
        let h = self.op(
            block,
            "createHandleFromBinding",
            Attr::ReadNone,
            self.t.handle,
            217,
            &[bind, r, f],
        );
        let h = self.annotate(block, h, 11 | 0x1000, 0);
        self.flags |= flags::RAW_BUFFERS;
        self.root_uavs.push((slot, h));
        h
    }

    /// The handle of immediate sampler `n` (a comparison sampler when its
    /// bit in `cmp_samplers` is set).
    pub fn sampler_handle(&mut self, block: usize, n: u32) -> V {
        let bind = [
            self.m.i32(n),
            self.m.i32(n),
            self.m.i32(SAMPLER_SPACE),
            self.m.i8(3), // sampler
        ];
        let bind = self.m.aggregate(self.t.bind, &bind);
        let (i, f) = (self.m.i32(n), self.m.bool(false));
        let h = self.op(
            block,
            "createHandleFromBinding",
            Attr::ReadNone,
            self.t.handle,
            217,
            &[bind, i, f],
        );
        let cmp = if self.cmp_samplers >> n & 1 != 0 {
            0x8000
        } else {
            0
        };
        self.annotate(block, h, 14 | cmp, 0)
    }

    pub fn annotate(&mut self, block: usize, h: V, props0: u32, props1: u32) -> V {
        #[cfg(test)]
        record(|| format!("handle {props0:#x} {props1:#x}"));
        let p = [self.m.i32(props0), self.m.i32(props1)];
        let p = self.m.aggregate(self.t.props, &p);
        self.op(
            block,
            "annotateHandle",
            Attr::ReadNone,
            self.t.handle,
            216,
            &[h, p],
        )
    }

    /// A descriptor heap handle, annotated with `props`; `nonuniform` when
    /// the index may differ between lanes (`NonUniformResourceIndex`).
    pub fn heap_handle(
        &mut self,
        block: usize,
        index: V,
        sampler: bool,
        nonuniform: bool,
        props: (u32, u32),
    ) -> V {
        // amd-only: begin
        // (an RX 6000 card: one program's indices are each lane's own, `super::amd::JOINED_INDEX`)
        let nonuniform = nonuniform
            || super::amd::joined_index(
                super::by_hash::current_hash(),
                self.m.int_value(index).is_some(),
                super::amd::host_rdna2(),
                &super::amd::JOINED_INDEX,
            );
        // a pixel program's index alike in every lane, not a constant: read from the first
        // lane, on an AMD host (`super::amd::HEAP_FIRST_LANE`)
        let index = if super::amd::first_lane_index(
            self.pixel,
            nonuniform,
            self.m.int_value(index).is_some(),
            super::lower::in_lane_pairs(),
            super::amd::HEAP_FIRST_LANE.on(),
        ) {
            self.flags |= flags::WAVE_OPS;
            let i32t = self.t.i32;
            self.op(block, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[index])
        } else {
            index
        };
        // amd-only: end
        // a view index past the host heap (`set_view_heap_limit`) reads its null slot instead
        let limit = VIEW_LIMIT.load(std::sync::atomic::Ordering::Relaxed);
        // (as `dx.op.binary` UMin: a compare and select emitted here made the bitcode invalid)
        let index = if !sampler && limit != 0 {
            let null = self.m.i32(limit);
            let i32t = self.t.i32;
            let v = self.op(block, "binary.i32", Attr::ReadNone, i32t, 40, &[index, null]);
            v
        } else if sampler {
            // A sampler heap has at most 2,048 samplers on any host: an
            // index past that (a number read from memory the host has not
            // got yet) stays inside the largest heap there is.
            // shortcut: not the bound heap's own count, which a title
            // heap smaller than 2,048 would need.
            let last = self.m.i32(2047);
            let i32t = self.t.i32;
            let v = self.op(block, "binary.i32", Attr::ReadNone, i32t, 40, &[index, last]);
            v
        } else {
            index
        };
        self.flags |= if sampler {
            flags::SAMPLER_HEAP
        } else {
            flags::RESOURCE_HEAP
        };
        #[cfg(test)]
        HEAP_HANDLES.with(|h| h.borrow_mut().push((sampler, nonuniform)));
        let (s, n) = (self.m.bool(sampler), self.m.bool(nonuniform));
        let h = self.op(
            block,
            "createHandleFromHeap",
            Attr::ReadNone,
            self.t.handle,
            218,
            &[index, s, n],
        );
        // a UAV (bit 12) of a program of ordered views: rasterizer ordered (bit 13)
        let props0 = if self.ordered_views && props.0 & 0x1000 != 0 {
            self.flags |= flags::ROVS;
            props.0 | 0x2000
        } else {
            props.0
        };
        // amd-only: begin
        // a UAV of a program of coherent views: globally coherent (bit 14)
        let props0 = if self.coherent_views && props0 & 0x1000 != 0 { props0 | 0x4000 } else { props0 };
        // amd-only: end
        self.annotate(block, h, props0, props.1)
    }

    /// The mesh count report's buffer ([`mesh_report_slot`]) as a writable raw buffer.
    pub fn mesh_report_handle(&mut self, block: usize) -> V {
        let slot = self.m.i32(mesh_report_slot());
        let (s, n) = (self.m.bool(false), self.m.bool(false));
        let h = self.op(block, "createHandleFromHeap", Attr::ReadNone, self.t.handle, 218, &[slot, s, n]);
        let h = self.annotate(block, h, 11 | 0x1000, 0);
        self.flags |= flags::RESOURCE_HEAP | flags::RAW_BUFFERS;
        h
    }

    /// Stores, in `block`, the loop report's entry of the loop at console
    /// offset `offset` of program `hash` ([`loop_report_entry`]) through the
    /// view at [`loop_report_slot`]. Every lane that gets here stores the
    /// same dwords.
    pub fn report_loop(&mut self, block: usize, hash: u64, offset: u32) {
        let (entry, d) = loop_report_entry(hash, offset);
        let slot = self.m.i32(loop_report_slot());
        let (s, n) = (self.m.bool(false), self.m.bool(false));
        let h = self.op(block, "createHandleFromHeap", Attr::ReadNone, self.t.handle, 218, &[slot, s, n]);
        // (a raw buffer, writable)
        let h = self.annotate(block, h, 11 | 0x1000, 0);
        self.flags |= flags::RESOURCE_HEAP | flags::RAW_BUFFERS;
        let at = self.m.i32(entry * 16);
        let undef = self.m.undef(self.t.i32);
        let [d0, d1, d2, d3] = d.map(|x| self.m.i32(x));
        let (all, align) = (self.m.i8(15), self.m.i32(4));
        let void = self.t.void;
        self.op(block, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[h, at, undef, d0, d1, d2, d3, all, align]);
    }

    /// Kills the pixel in `block` when its bit of `mask` (a [`USER_QUAD_MASK`]
    /// dword) is clear: bit `(x & 1) | (y & 1) << 1` of its window position,
    /// read from input element `position` (`SV_Position`, the pixel's
    /// centre). A killed pixel goes on as a helper of its quad: it writes no
    /// target, no depth or stencil and stores nothing.
    pub fn kill_by_quad_mask(&mut self, block: usize, position: usize, mask: V) {
        use super::bitcode::{Bin, Cast, pred};
        self.inputs[position].usage |= 0b11;
        let one = self.m.i32(1);
        let parity = |s: &mut Self, col: u8| {
            let args = [s.m.i32(position as u32), s.m.i32(0), s.m.i8(col), s.m.undef(s.t.i32)];
            let f = s.op(block, "loadInput.f32", Attr::ReadNone, s.t.f32, 4, &args);
            let i = s.m.cast(block, Cast::FpToUi, f, s.t.i32);
            s.m.bin(block, Bin::And, i, one)
        };
        let x = parity(self, 0);
        let y = parity(self, 1);
        let y = self.m.bin(block, Bin::Shl, y, one);
        let bit = self.m.bin(block, Bin::Or, x, y);
        let shifted = self.m.bin(block, Bin::LShr, mask, bit);
        let keep = self.m.bin(block, Bin::And, shifted, one);
        let zero = self.m.i32(0);
        let kill = self.m.cmp(block, pred::EQ, keep, zero);
        self.op(block, "discard", Attr::NoUnwind, self.t.void, 82, &[kill]);
    }

    /// `LEONIDA_MESH_FOLD` and `LEONIDA_MESH_FOLD_V2`: on Wave32 hosts, folds a 64/96/128-lane mesh shader whose lanes never interact
    /// into a single 32-lane warp looping `threads / 32` times, then hoists every-iteration
    /// lane-free reads into block 0.
    pub(crate) fn try_fold_mesh_wave32(&mut self, passes: u32) -> bool {
        use super::tune::MeshFoldMode;
        let tune_mf = super::tune::current_tune().and_then(|tv| tv.mesh_fold);
        let enable_fold = match tune_mf {
            Some(MeshFoldMode::Off) => false,
            Some(MeshFoldMode::V1 | MeshFoldMode::V1DynTrip | MeshFoldMode::V2UniformHoist) => true,
            None => super::passes::mesh_workgroup_fold_enabled(),
        };
        if passes & super::bitcode::opt::FOLD == 0
            || !enable_fold
            || !super::host_uses_wave32()
        {
            return false;
        }
        let Some(mesh) = self.mesh else {
            return false;
        };
        if mesh.topology != 2 || self.lds_dwords != 0 || self.lds.is_some() {
            return false;
        }
        if self.wave_size.is_some_and(|w| w != 32) {
            return false;
        }
        let Some([threads, 1, 1]) = self.threads else {
            return false;
        };
        if threads <= 32 || threads % 32 != 0 || threads > 128 {
            return false;
        }
        let fold_passes = threads / 32;
        if let Some((preheader, header, latch)) = self.m.fold_mesh_wave32_ex(fold_passes, self.t.i32) {
            let do_v2 = match tune_mf {
                Some(MeshFoldMode::V2UniformHoist) => true,
                Some(MeshFoldMode::Off | MeshFoldMode::V1 | MeshFoldMode::V1DynTrip) => false,
                None => super::passes::mesh_workgroup_fold_v2_enabled(),
            };
            if do_v2 {
                self.m.hoist_folded_mesh_reads_at(preheader, header, latch);
            }
            if super::passes::mesh_fold_dyn() {
                let post = passes
                    & (super::bitcode::opt::FOLD
                        | super::bitcode::opt::DEAD
                        | super::bitcode::opt::LOADS);
                if post != 0 {
                    self.m.optimise_cleanup(post);
                }
            }
            self.threads = Some([32, 1, 1]);
            true
        } else {
            false
        }
    }

    /// The clean-up passes ([`super::bitcode::opt`]) before anything is declared about the code: a
    /// feature whose last use they removed must not be declared (the validator compares the flags
    /// with what the code uses). Returns the passes that ran.
    pub(crate) fn optimise_for_finish(&mut self) -> u32 {
        use super::bitcode::opt;
        let mut passes = super::shader_opt() & opt::MODULE;
        if passes == 0 {
            return 0;
        }
        if super::passes::shader_d2() {
            passes |= opt::D2;
        }
        let ctx = opt::OptContext {
            is_compute: self.threads.is_some() && self.mesh.is_none() && self.geometry.is_none(),
            is_mesh: self.mesh.is_some(),
            threads: self.threads,
            wave_size: self.wave_size,
            host_wave: if super::host_uses_wave32() { 32 } else { 64 },
            title_lds_dwords: self.lds_dwords,
            total_lds_dwords: self.lds_dwords,
        };
        self.m.set_pixel(self.pixel);
        // amd-only: begin
        let hash = super::by_hash::current_hash();
        self.m.local_masks = super::amd::local_lane_masks(hash, super::amd::LOCAL_LANE_MASKS.on());
        // (a program with choices of its own keeps them as they were measured)
        self.m.place_shared = ctx.is_compute
            && !self.m.lane_pairs
            && !self.m.local_masks
            && super::tune::current_tune().is_none()
            && super::amd::PLACE_VALUES.on();
        // amd-only: end
        let cfg = super::bitcode::pass::PassConfig::resolve(passes);
        self.m.run_passes(&cfg, &ctx);
        self.sync_lds_global();
        let exact = self.m.exact_mesh_counts
            && !self.m.lane_pairs
            && self.mesh.is_some_and(|mesh| mesh.topology == 2)
            && passes & opt::FOLD != 0;
        let folded = self.try_fold_mesh_wave32(passes);
        if folded {
            self.m.verify_after("fold_mesh_wave32");
        }
        // Motion runs after folding and never changes thread count or broadcasts.
        if exact
            && !folded
            && self.threads == Some([128, 1, 1])
            && self.lds_dwords == 0
            && cfg.early_counts
            && self.m.checked_rewrite(|m| m.early_mesh_counts())
        {
            self.m.optimise_cleanup(passes & (opt::DEAD | opt::FOLD));
            self.m.verify_after("early_mesh_counts");
        }
        passes
    }

    /// Whether a thread group of this program is several console waves, each cut in host waves that
    /// wait for the whole group to trade what they hold.
    fn waves_wait_apart(&self) -> bool {
        const CONSOLE_WAVE: u32 = 64;
        let threads = self.threads.filter(|_| self.mesh.is_none()).map_or(0, |t| t.iter().product());
        threads > CONSOLE_WAVE && self.wave_size.is_some_and(|wave| wave < CONSOLE_WAVE)
    }

    /// The finished container.
    pub fn finish(mut self) -> Vec<u8> {
        let ud_size = (self.user_data * 4).next_multiple_of(16);
        self.fix_user_data_size(ud_size);
        // The rows two passes compare bit for bit: position, target slice, viewport, clip and cull
        // distances, depth.
        let strict = |kind: u8| matches!(kind, 3 | 4 | 5 | 6 | 7 | 17 | 18 | 19);
        let strict = self.outputs.iter().enumerate().filter(|(_, e)| strict(e.kind)).map(|(row, _)| row as u32).collect();
        self.m.set_strict_outputs(strict);
        let passes = self.optimise_for_finish();
        // One raw load for adjacent dwords (`CBV_RAW_GROUPS`), after the clean-up has made one
        // value of each handle and offset term; the loads and terms it leaves unread go after.
        if program_cbv() & CBV_RAW_GROUPS != 0
            && self.m.group_raw_loads() > 0
            && passes & super::bitcode::opt::DEAD != 0
        {
            self.m.optimise(super::bitcode::opt::DEAD);
        }
        if self.threads.is_some() && self.mesh.is_none() && super::passes::work_gates() && self.m.gate_work() > 0 {
            self.m.verify_after("gate_work");
        }
        if self.pixel && super::passes::layer_gradients() && self.m.layer_gradients() > 0 {
            self.m.verify_after("layer_gradients");
        }
        if super::passes::full_fast_math() {
            self.m.mark_fast_ops();
        }
        super::float_counts::note(|| (self.m.float_counts(), self.flags & flags::RAYTRACING_TIER_1_1 != 0));
        if passes != 0 {
            let used = self.m.usage();
            for (flag, used) in [
                (flags::WAVE_OPS, used.wave_ops),
                (flags::INT64, used.int64),
                (flags::TYPED_UAV_LOADS, used.typed_uav_loads),
                (flags::RESOURCE_HEAP, used.heap_views),
                (flags::SAMPLER_HEAP, used.heap_samplers),
                (flags::ATOMIC_TYPED64 | flags::ATOMIC_HEAP64, used.atomic64),
                (flags::NATIVE_16BIT, used.native_16bit),
            ] {
                if !used {
                    self.flags &= !flag;
                }
            }
            if used.wave_ops {
                self.flags |= flags::WAVE_OPS;
            }
            // amd-only: begin
            // Barycentrics declared for a value nothing reads once the module is clean (a join of the
            // lanes a kill lets go on): an Arc card whose driver has no `SV_Barycentrics` refuses every
            // pipeline that declares them. They come last, so no other input's number changes.
            if super::amd::host_intel() && self.pixel && self.flags & flags::BARYCENTRICS != 0 {
                while self.inputs.last().is_some_and(|e| e.kind == 28) && !self.m.reads_input(self.inputs.len() as u64 - 1) {
                    self.inputs.pop();
                }
                if !self.inputs.iter().any(|e| e.kind == 28) {
                    self.flags &= !flags::BARYCENTRICS;
                }
            }
            // amd-only: end
        }
        let mut resources = None;
        let mut bindings = Vec::new();
        let i32c = |s: &mut Self, v: u32| {
            let c = s.m.i32(v);
            s.m.md_value(c)
        };
        if self.user_data > 0
            || self.samplers > 0
            || !self.root_cbvs.is_empty()
            || !self.table_lists.is_empty()
            || !self.root_constants.is_empty()
            || !self.root_srvs.is_empty()
            || !self.root_uavs.is_empty()
        {
            let empty = self.m.md_str("");
            let mut cbvs = None;
            let mut cbv_list = Vec::new();
            if self.user_data > 0 {
                let arr = self.m.array(self.user_data.next_multiple_of(4), self.t.i32);
                let ty = self.m.named_struct("UserData", vec![arr]);
                let p = self.m.ptr(ty);
                let u = self.m.undef(p);
                let ops = vec![
                    Some(i32c(&mut self, 0)),
                    Some(self.m.md_value(u)),
                    Some(empty),
                    Some(i32c(&mut self, USER_DATA_SPACE)),
                    Some(i32c(&mut self, 0)),
                    Some(i32c(&mut self, 1)),
                    Some(i32c(&mut self, ud_size)),
                    None,
                ];
                cbv_list.push(Some(self.m.md_node(ops)));
                bindings.push(Binding {
                    kind: 2,
                    space: USER_DATA_SPACE,
                    register: 0,
                    dxil_kind: 13,
                });
            }
            let blob = self.m.array(16384, self.t.i32);
            let ty = self.m.named_struct("RootCbv", vec![blob]);
            let p = self.m.ptr(ty);
            let u = self.m.undef(p);
            let in_space = |space: u32| move |reg: u8| (space, reg);
            let cbvs_of: Vec<(u32, u8)> = (self.root_cbvs.iter().map(|r| r.0).map(in_space(ROOT_CBV_SPACE)))
                .chain(self.root_constants.iter().map(|r| r.0.reg).map(in_space(ROOT_CONSTANTS_SPACE)))
                .chain(self.table_lists.iter().map(|r| r.0).map(in_space(TABLE_LIST_SPACE)))
                .collect();
            for (space, slot) in cbvs_of {
                let ops = vec![
                    Some(i32c(&mut self, cbv_list.len() as u32)),
                    Some(self.m.md_value(u)),
                    Some(empty),
                    Some(i32c(&mut self, space)),
                    Some(i32c(&mut self, u32::from(slot))),
                    Some(i32c(&mut self, 1)),
                    Some(i32c(&mut self, 65536)),
                    None,
                ];
                cbv_list.push(Some(self.m.md_node(ops)));
                bindings.push(Binding {
                    kind: 2,
                    space,
                    register: u32::from(slot),
                    dxil_kind: 13,
                });
            }
            if !cbv_list.is_empty() {
                cbvs = Some(self.m.md_node(cbv_list));
            }
            let mut srvs = None;
            if !self.root_srvs.is_empty() {
                let ty = self
                    .m
                    .named_struct("struct.ByteAddressBuffer", vec![self.t.i32]);
                let p = self.m.ptr(ty);
                let u = self.m.undef(p);
                let mut list = Vec::new();
                for (n, (slot, _)) in self.root_srvs.clone().into_iter().enumerate() {
                    // A host ray-tracing structure (`crate::emit::sites`): shape 16, its element
                    // type (tag 0) i32 (4), as the HLSL compiler declares one.
                    let rtas = super::sites::is_rtas_slot(slot);
                    let (u, shape, extra) = if rtas {
                        let ty = self.m.named_struct("struct.RaytracingAccelerationStructure", vec![self.t.i32]);
                        let p = self.m.ptr(ty);
                        let extra = vec![Some(i32c(&mut self, 0)), Some(i32c(&mut self, 4))];
                        (self.m.undef(p), 16, Some(self.m.md_node(extra)))
                    } else {
                        (u, 11, None)
                    };
                    let ops = vec![
                        Some(i32c(&mut self, n as u32)),
                        Some(self.m.md_value(u)),
                        Some(empty),
                        Some(i32c(&mut self, ROOT_CBV_SPACE)),
                        Some(i32c(&mut self, u32::from(slot))),
                        Some(i32c(&mut self, 1)),
                        Some(i32c(&mut self, shape)),
                        Some(i32c(&mut self, 0)),
                        extra,
                    ];
                    list.push(Some(self.m.md_node(ops)));
                    bindings.push(Binding {
                        kind: 4,
                        space: ROOT_CBV_SPACE,
                        register: u32::from(slot),
                        dxil_kind: shape,
                    });
                }
                srvs = Some(self.m.md_node(list));
            }
            let mut uavs = None;
            if !self.root_uavs.is_empty() {
                let ty = self
                    .m
                    .named_struct("struct.RWByteAddressBuffer", vec![self.t.i32]);
                let p = self.m.ptr(ty);
                let u = self.m.undef(p);
                let no = self.m.bool(false);
                let no = self.m.md_value(no);
                let mut list = Vec::new();
                for (n, (slot, _)) in self.root_uavs.clone().into_iter().enumerate() {
                    // Id, variable, name, space, lower bound, range size,
                    // shape (11: raw buffer), globally coherent, counter,
                    // rasterizer ordered, no extra properties.
                    let ops = vec![
                        Some(i32c(&mut self, n as u32)),
                        Some(self.m.md_value(u)),
                        Some(empty),
                        Some(i32c(&mut self, ROOT_CBV_SPACE)),
                        Some(i32c(&mut self, u32::from(slot))),
                        Some(i32c(&mut self, 1)),
                        Some(i32c(&mut self, 11)),
                        Some(no),
                        Some(no),
                        Some(no),
                        None,
                    ];
                    list.push(Some(self.m.md_node(ops)));
                    bindings.push(Binding {
                        kind: 7,
                        space: ROOT_CBV_SPACE,
                        register: u32::from(slot),
                        dxil_kind: 11,
                    });
                }
                uavs = Some(self.m.md_node(list));
            }
            let mut samplers = None;
            if self.samplers > 0 {
                let ty = self.m.named_struct("struct.SamplerState", vec![self.t.i32]);
                let p = self.m.ptr(ty);
                let u = self.m.undef(p);
                let mut list = Vec::new();
                for n in 0..self.samplers {
                    let kind = (self.cmp_samplers >> n & 1) as u32;
                    let ops = vec![
                        Some(i32c(&mut self, n)),
                        Some(self.m.md_value(u)),
                        Some(empty),
                        Some(i32c(&mut self, SAMPLER_SPACE)),
                        Some(i32c(&mut self, n)),
                        Some(i32c(&mut self, 1)),
                        // Sampler kind: 1 comparison.
                        Some(i32c(&mut self, kind)),
                        None,
                    ];
                    list.push(Some(self.m.md_node(ops)));
                    bindings.push(Binding {
                        kind: 1,
                        space: SAMPLER_SPACE,
                        register: n,
                        dxil_kind: 14,
                    });
                }
                samplers = Some(self.m.md_node(list));
            }
            resources = Some(self.m.md_node(vec![srvs, uavs, cbvs, samplers]));
            // PSV0 lists them as the module does: CBVs, samplers, SRVs, UAVs.
            bindings.sort_by_key(|b| match b.kind {
                2 => 0,
                1 => 1,
                7 => 3,
                _ => 2,
            });
        }
        if let Some(r) = resources {
            self.m.named_md("dx.resources", vec![r]);
        }

        let graphics = self.threads.is_none() || self.mesh.is_some();
        if graphics {
            // shortcut: every output is declared to depend on every input; the
            // exact sets need a dependence pass. Drivers read this state.
            let scalars = |els: &[SigElement]| {
                els.iter()
                    .filter_map(|e| e.row.map(|r| r * 4 + u32::from(e.col + e.cols)))
                    .max()
                    .unwrap_or(0)
            };
            let (ni, no) = (scalars(&self.inputs), scalars(&self.outputs));
            let mut view = vec![ni, no];
            // Mesh shaders have no inputs: then the primitive outputs' count.
            if self.mesh.is_some() {
                view.push(scalars(&self.prims));
            }
            for _ in 0..ni {
                for k in 0..no.div_ceil(32) {
                    let bits = (no - 32 * k).min(32);
                    view.push(if bits == 32 {
                        u32::MAX
                    } else {
                        (1 << bits) - 1
                    });
                }
            }
            // A geometry shader lists four streams: the other three have
            // no outputs.
            if self.geometry.is_some() {
                view.extend([0, 0, 0]);
            }
            let arr = self.m.array(view.len() as u32, self.t.i32);
            let elems: Vec<V> = view.iter().map(|&v| self.m.i32(v)).collect();
            let arr = self.m.aggregate(arr, &elems);
            let arr = self.m.md_value(arr);
            let view_node = self.m.md_node(vec![Some(arr)]);
            self.m.named_md("dx.viewIdState", vec![view_node]);
        }

        let native_16bit = self.m.uses_16bit();
        if native_16bit {
            self.flags |= flags::NATIVE_16BIT;
        } else {
            self.flags &= !flags::NATIVE_16BIT;
        }
        let sigs = if graphics {
            let ins = self.signature_md(self.inputs.clone());
            let outs = self.signature_md(self.outputs.clone());
            let prims = self.signature_md(self.prims.clone());
            Some(self.m.md_node(vec![ins, outs, prims]))
        } else {
            None
        };
        // A pixel shader with an SV_StencilRef output (as DXC collects it).
        if self.pixel && self.outputs.iter().any(|o| o.kind == 20) {
            self.flags |= flags::STENCIL_REF;
        }
        // The flag of raw buffers goes by the views declared, as the validator has it: not by
        // those picked from the heap (a compute program may then declare none: `root_tables`),
        // nor by a ray-tracing structure.
        let declared = !self.root_uavs.is_empty() || self.root_srvs.iter().any(|&(slot, _)| !super::sites::is_rtas_slot(slot));
        if declared {
            self.flags |= flags::RAW_BUFFERS;
        } else {
            self.flags &= !flags::RAW_BUFFERS;
        }
        // Entry properties: shader flags (tag 0), geometry state (1),
        // thread-group size (4), wave size (11).
        let mut props = Vec::new();
        if self.flags != 0 {
            props.push(i32c(&mut self, 0));
            let i64t = self.m.int(64);
            let f = self.m.int_const(i64t, self.flags as i64);
            props.push(self.m.md_value(f));
        }
        if let Some(g) = self.geometry {
            // Input primitive (3: triangles), maximum vertices, stream
            // mask, output topology (5: triangle strips), instances.
            props.push(i32c(&mut self, 1));
            let state = [3, g.max_vertices, 1, 5, 1].map(|n| Some(i32c(&mut self, n)));
            props.push(self.m.md_node(state.to_vec()));
        }
        if let Some(threads) = self.host_threads() {
            let t = threads.map(|n| Some(i32c(&mut self, n)));
            let t = self.m.md_node(t.to_vec());
            match self.mesh {
                // Mesh state (tag 9): threads, maximum vertices and
                // primitives, topology, payload bytes.
                Some(mesh) => {
                    props.push(i32c(&mut self, 9));
                    let state = [
                        mesh.max_vertices,
                        mesh.max_primitives,
                        mesh.topology.into(),
                        0,
                    ]
                    .map(|n| Some(i32c(&mut self, n)));
                    let mut node = vec![Some(t)];
                    node.extend(state);
                    props.push(self.m.md_node(node));
                }
                None => {
                    props.push(i32c(&mut self, 4));
                    props.push(t);
                }
            }
        }
        if let Some(n) = self.wave_size {
            props.push(i32c(&mut self, 11));
            let n = Some(i32c(&mut self, n));
            props.push(self.m.md_node(vec![n]));
        }
        let props =
            (!props.is_empty()).then(|| self.m.md_node(props.into_iter().map(Some).collect()));
        let main = self.m.md_value(self.main);
        let name = self.m.md_str("main");
        let entry = self
            .m
            .md_node(vec![Some(main), Some(name), sigs, resources, props]);

        let ident = self.m.md_str("leonida");
        let ident = self.m.md_node(vec![Some(ident)]);
        self.m.named_md("llvm.ident", vec![ident]);
        let one = i32c(&mut self, 1);
        let six = i32c(&mut self, 6);
        let version = self.m.md_node(vec![Some(one), Some(six)]);
        self.m.named_md("dx.version", vec![version]);
        self.m.named_md("dx.valver", vec![version]);
        // Program kinds: 0 pixel, 1 vertex, 2 geometry, 5 compute, 13 mesh.
        let (name, kind) = match (self.threads, self.pixel) {
            _ if self.mesh.is_some() => ("ms", 13u32),
            _ if self.geometry.is_some() => ("gs", 2),
            (Some(_), _) => ("cs", 5u32),
            (None, true) => ("ps", 0),
            (None, false) => ("vs", 1),
        };
        let name = self.m.md_str(name);
        let sm = self.m.md_node(vec![Some(name), Some(six), Some(six)]);
        self.m.named_md("dx.shaderModel", vec![sm]);
        self.m.named_md("dx.entryPoints", vec![entry]);

        // amd-only: begin
        if super::amd::JOIN_EDGES.on() {
            self.m.skip_empty_edges();
        }
        // amd-only: end
        // option-only: begin
        // (one program's joins inside one another, on a Radeon: `amd::NEST_JOINS`)
        if super::amd::nests_joins(super::by_hash::current_hash()) && self.m.nest_joins(super::amd::WIDE_JOIN) > 0 {
            self.m.verify_after("nest_joins");
        }
        // option-only: end
        if let Some(rounds) = super::by_hash::current_lowering().rounds {
            self.m.tighten_loop_limits(super::lower::COMPUTE_LOOP_LIMIT, rounds);
        }
        // Last of all that changes the code: a wait a later pass took for one too many would be
        // missing from one way again.
        if self.waves_wait_apart() && super::passes::even_waits() && self.m.even_waits() > 0 {
            self.m.verify_after("even_waits");
        }
        // dxil-spirv's structurizer (vkd3d-proton v3.1-83 and later) takes
        // the module as the lowering made it, once every loop has one latch.
        self.m.single_latches();
        #[cfg(test)]
        FINISHED.with(|r| {
            if let Some(all) = r.borrow_mut().as_mut() {
                all.push(self.m.raw_loads());
            }
        });
        self.m.verify_after("final");
        let bitcode = self.m.write_with(native_16bit);
        let mut dxil = Vec::with_capacity(24 + bitcode.len());
        dxil.extend((kind << 16 | 0x66).to_le_bytes());
        dxil.extend((((24 + bitcode.len()) / 4) as u32).to_le_bytes());
        dxil.extend(b"DXIL");
        dxil.extend(0x106u32.to_le_bytes());
        dxil.extend(16u32.to_le_bytes());
        dxil.extend((bitcode.len() as u32).to_le_bytes());
        dxil.extend(&bitcode);

        let mut features = 0u64;
        if self.flags & flags::DOUBLES != 0 {
            features |= 0x1;
        }
        if self.flags & flags::STENCIL_REF != 0 {
            features |= 0x200;
        }
        if self.flags & flags::TYPED_UAV_LOADS != 0 {
            features |= 0x800;
        }
        if self.flags & flags::ROVS != 0 {
            features |= 0x1000;
        }
        if self.flags & flags::WAVE_OPS != 0 {
            features |= 0x4000;
        }
        if self.flags & flags::INT64 != 0 {
            features |= 0x8000;
        }
        if self.flags & flags::BARYCENTRICS != 0 {
            features |= 0x2_0000;
        }
        if self.flags & flags::RESOURCE_HEAP != 0 {
            features |= 0x200_0000;
        }
        if self.flags & flags::SAMPLER_HEAP != 0 {
            features |= 0x400_0000;
        }
        if self.flags & flags::ATOMIC_TYPED64 != 0 {
            features |= 0x40_0000;
        }
        if self.flags & flags::ATOMIC_HEAP64 != 0 {
            features |= 0x1000_0000;
        }
        if self.flags & flags::RAYTRACING_TIER_1_1 != 0 {
            features |= 0x10_0000;
        }
        if native_16bit {
            features |= 0x4_0000;
        }
        let sfi0 = features.to_le_bytes();
        let isg1 = container::signature(&self.inputs, true);
        let osg1 = container::signature(&self.outputs, false);
        let flag = if self.pixel {
            self.outputs.iter().any(|o| (17..=19).contains(&o.kind))
        } else {
            self.outputs.iter().any(|o| o.kind == 3)
        };
        let psv0 = container::psv(&Psv {
            stage: kind as u8,
            flag: flag && self.threads.is_none(),
            inputs: &self.inputs,
            outputs: &self.outputs,
            prims: &self.prims,
            mesh: self.mesh.map(|m| (m, self.lds_dwords * 4)),
            geometry: self.geometry.map(|g| g.max_vertices),
            bindings: &bindings,
            threads: self.host_threads().unwrap_or_default(),
            wave_size: self.wave_size,
        });
        let hash = [0u8; 20];
        let psg1 = container::signature(&self.prims, false);
        let mut parts: Vec<(&[u8; 4], &[u8])> =
            vec![(b"SFI0", &sfi0), (b"ISG1", &isg1), (b"OSG1", &osg1)];
        if self.mesh.is_some() {
            parts.push((b"PSG1", &psg1));
        }
        parts.extend([(b"PSV0", &psv0[..]), (b"HASH", &hash), (b"DXIL", &dxil)]);
        container::build(&parts)
    }

    /// The user-data buffer's annotation carries its size, known only now.
    fn fix_user_data_size(&mut self, size: u32) {
        let old = [self.m.i32(13), self.m.i32(u32::MAX)];
        let old = self.m.aggregate(self.t.props, &old);
        let new = [self.m.i32(13), self.m.i32(size)];
        let new = self.m.aggregate(self.t.props, &new);
        self.m.replace_const(old, new);
    }

    fn signature_md(&mut self, elements: Vec<SigElement>) -> Option<Md> {
        if elements.is_empty() {
            return None;
        }
        let mut list = Vec::new();
        for (id, e) in elements.iter().enumerate() {
            let c32 = |s: &mut Self, v: u32| {
                let c = s.m.i32(v);
                Some(s.m.md_value(c))
            };
            let c8 = |s: &mut Self, v: u8| {
                let c = s.m.i8(v);
                Some(s.m.md_value(c))
            };
            let idx = c32(self, e.index);
            let indices = Some(self.m.md_node(vec![idx]));
            let usage = if e.usage != 0 {
                let (tag, mask) = (c32(self, 3), c32(self, u32::from(e.usage)));
                Some(self.m.md_node(vec![tag, mask]))
            } else {
                None
            };
            let ops = vec![
                c32(self, id as u32),
                Some(self.m.md_str(&e.name)),
                c8(self, e.comp),
                c8(self, e.kind),
                indices,
                c8(self, e.interp),
                c32(self, 1),
                c8(self, e.cols),
                c32(self, e.row.unwrap_or(u32::MAX)),
                c8(self, if e.row.is_some() { e.col } else { u8::MAX }),
                usage,
            ];
            list.push(Some(self.m.md_node(ops)));
        }
        Some(self.m.md_node(list))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::bitcode::{Bin, Term};

    fn slow_op(
        s: &mut Shader,
        block: usize,
        name: &str,
        attr: Attr,
        ret: Ty,
        opcode: u32,
        args: &[V],
    ) -> V {
        let mut params = vec![s.t.i32];
        params.extend(args.iter().map(|&a| s.m.type_of(a)));
        let fty = s.m.func_ty(ret, params);
        s.m.ptr(fty);
        let f = s.m.function(&format!("dx.op.{name}"), fty, Some(attr), false);
        let mut all = vec![s.m.i32(opcode)];
        all.extend(args);
        s.m.call(block, f, all)
    }

    fn build_shader(use_fast: bool) -> Vec<u8> {
        let mut s = Shader::new(false);
        s.threads = Some([64, 1, 1]);
        let b = s.entry;
        let h_srv = s.root_srv_handle(0);
        let h_uav = s.root_uav_handle(1);
        let zero = s.m.i32(0);
        let one = s.m.i32(1);
        let undef = s.m.undef(s.t.i32);
        let four = s.m.i32(4);
        let mask = s.m.i8(15);
        let i32t = s.t.i32;
        let res_ret = s.m.named_struct("dx.types.ResRet.i32", vec![i32t, i32t, i32t, i32t, i32t]);
        let voidt = s.t.void;
        let mut acc = zero;
        for step in 0..16u32 {
            let off = s.m.i32(step * 4);
            let loaded = if use_fast {
                s.op(b, "rawBufferLoad.i32", Attr::ReadOnly, res_ret, 139, &[h_srv, off, undef, mask, four])
            } else {
                let last = s.m.i32(0x7fff_ffc0);
                let clamped = slow_op(&mut s, b, "binary.i32", Attr::ReadNone, i32t, 40, &[off, last]);
                slow_op(&mut s, b, "rawBufferLoad.i32", Attr::ReadOnly, res_ret, 139, &[h_srv, clamped, undef, mask, four])
            };
            let v0 = s.m.extract(b, loaded, 0);
            let sum = if use_fast {
                s.op(b, "binary.i32", Attr::ReadNone, i32t, 40, &[v0, acc])
            } else {
                slow_op(&mut s, b, "binary.i32", Attr::ReadNone, i32t, 40, &[v0, acc])
            };
            acc = s.m.bin(b, Bin::Add, sum, one);
        }
        let store_off = s.m.i32(64);
        if use_fast {
            s.op(b, "rawBufferStore.i32", Attr::NoUnwind, voidt, 140, &[h_uav, store_off, undef, acc, acc, acc, acc, mask, four]);
        } else {
            let last = s.m.i32(0x7fff_ffc0);
            let clamped = slow_op(&mut s, b, "binary.i32", Attr::ReadNone, i32t, 40, &[store_off, last]);
            slow_op(&mut s, b, "rawBufferStore.i32", Attr::NoUnwind, voidt, 140, &[h_uav, clamped, undef, acc, acc, acc, acc, mask, four]);
        }
        s.m.terminate(b, Term::Ret);
        s.finish()
    }

    #[test]
    fn shader_op_fast_path_matches_slow_path_bit_exact() {
        // (With the bounds `Shader::op` makes every time, as the slow path does.)
        CONSTANTS_CBV_TEST.set(Some(0));
        let (fast, slow) = (build_shader(true), build_shader(false));
        CONSTANTS_CBV_TEST.set(None);
        assert_eq!(fast, slow);
    }

    #[test]
    fn constants_cbv_is_bits_1_2_4_and_8_unless_the_switch_says() {
        assert_eq!(CONSTANTS_CBV_DEFAULT, CBV_VIEWS | CBV_UNGUARDED | CBV_HEAP_UNGUARDED | CBV_RAW_GROUPS);
        assert_eq!(parse_constants_cbv(None), 15);
        assert_eq!(parse_constants_cbv(Some("")), 15);
        assert_eq!(parse_constants_cbv(Some("on")), 15);
        assert_eq!(parse_constants_cbv(Some(" 15 ")), 15);
        // The way back: the default before bit 8 (one-dword raw loads, and
        // no host bounds stated in the code), none of the rules, or the
        // default before bit 1 (no constant buffer views, so the host makes
        // none either).
        assert_eq!(parse_constants_cbv(Some("7")), 7);
        assert_eq!(parse_constants_cbv(Some("7")) & CBV_RAW_GROUPS, 0);
        assert_eq!(parse_constants_cbv(Some("0")), 0);
        assert_eq!(parse_constants_cbv(Some("6")), 6);
        assert_eq!(parse_constants_cbv(Some("0x6")), 6);
        assert_eq!(parse_constants_cbv(Some("6")) & CBV_VIEWS, 0);
    }

    /// Hand-written offsets of the forms the translation reads the host's
    /// tables and fixed offsets with, and their bounds.
    #[test]
    fn offsets_the_code_bounds() {
        let mut s = Shader::new(false);
        let b = s.entry;
        let i32t = s.t.i32;
        let undef = s.m.undef(i32t);
        let one = s.m.i32(1);
        // A value nothing bounds.
        let x = s.m.bin(b, Bin::Add, undef, one);
        let k = |s: &mut Shader, v: u32| s.m.i32(v);
        let (five, two, four, mask) = (k(&mut s, 5), k(&mut s, 2), k(&mut s, 4), k(&mut s, 0xff));
        // A list's dword: ((user + byte) >> 5) << 2.
        let c = k(&mut s, 1344);
        let sum = s.m.bin(b, Bin::Add, x, c);
        let words = s.m.bin(b, Bin::LShr, sum, five);
        let list = s.m.bin(b, Bin::Shl, words, two);
        assert_eq!(s.m.u32_bound(list), 0x1FFF_FFFC);
        // A heap slot's dword in a table of 2^21: min(slot, 2^21 - 1) << 2.
        let last = k(&mut s, SLOT_STRIDES_COUNT - 1);
        let slot = s.op(b, "binary.i32", Attr::ReadNone, i32t, 40, &[x, last]);
        let table = s.m.bin(b, Bin::Shl, slot, two);
        assert_eq!(s.m.u32_bound(table), 0x7F_FFFC);
        // Masked, then offset; a choice of two bounded values.
        let masked = s.m.bin(b, Bin::And, x, mask);
        let row = k(&mut s, 0x30);
        let at = s.m.bin(b, Bin::Add, masked, row);
        assert_eq!(s.m.u32_bound(at), 0x12F);
        let t = s.m.bool(true);
        let either = s.m.select(b, t, at, list);
        assert_eq!(s.m.u32_bound(either), 0x1FFF_FFFC);
        // Not bounded: a table's constants in the heap view (entry << 4, then
        // a row), a sum that can wrap, a shift by a computed amount.
        let entry = s.m.bin(b, Bin::Shl, x, four);
        let zero = k(&mut s, 0);
        let heap = s.m.select(b, t, entry, zero);
        let rowed = s.m.bin(b, Bin::Add, heap, row);
        assert_eq!(s.m.u32_bound(rowed), u32::MAX);
        let wraps = s.m.bin(b, Bin::Add, list, list);
        assert_eq!(s.m.u32_bound(wraps), 0x3FFF_FFF8);
        let eight = k(&mut s, 8);
        let more = s.m.bin(b, Bin::Mul, wraps, eight);
        assert_eq!(s.m.u32_bound(more), u32::MAX);
        let by = s.m.bin(b, Bin::Shl, one, x);
        assert_eq!(s.m.u32_bound(by), u32::MAX);
    }

    /// With `CBV_UNGUARDED` a raw load is emitted without its `UMin` bound
    /// only at an offset the code bounds below it; without the bit, always
    /// with it.
    #[test]
    fn bounds_left_out_only_where_the_code_bounds_the_offset() {
        let build = |bits: u32| {
            CONSTANTS_CBV_TEST.set(Some(bits));
            let (_, names) = recording(|| {
                let mut s = Shader::new(false);
                s.threads = Some([64, 1, 1]);
                let b = s.entry;
                let h = s.root_srv_handle(0);
                let i32t = s.t.i32;
                let undef = s.m.undef(i32t);
                let (one, two, five, mask, al) = (s.m.i32(1), s.m.i32(2), s.m.i32(5), s.m.i8(1), s.m.i32(4));
                let x = s.m.bin(b, Bin::Add, undef, one);
                let words = s.m.bin(b, Bin::LShr, x, five);
                let bounded = s.m.bin(b, Bin::Shl, words, two);
                let res_ret = s.t.res_ret;
                for off in [bounded, x] {
                    s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, res_ret, 139, &[h, off, undef, mask, al]);
                }
                s.m.terminate(b, Term::Ret);
            });
            CONSTANTS_CBV_TEST.set(None);
            names.into_iter().filter(|n| n.starts_with("rawBufferLoad") || n.starts_with("binary")).collect::<Vec<_>>()
        };
        // (A load is recorded before the bound it makes for its offset.)
        let guarded = ["rawBufferLoad.f32", "binary.i32", "rawBufferLoad.f32", "binary.i32"];
        assert_eq!(build(0), guarded);
        assert_eq!(build(CBV_VIEWS), guarded);
        assert_eq!(build(CBV_UNGUARDED), ["rawBufferLoad.f32", "rawBufferLoad.f32", "binary.i32"]);
    }

    /// With `CBV_HEAP_UNGUARDED` a raw load through a heap view is emitted
    /// without its bound where it is one dword, or wider at an offset the code
    /// bounds by 2^32 less its width; through a root view, always with it.
    #[test]
    fn heap_dwords_lose_their_bound_and_root_views_keep_it() {
        let build = |bits: u32| {
            CONSTANTS_CBV_TEST.set(Some(bits));
            let (_, names) = recording(|| {
                let mut s = Shader::new(false);
                s.threads = Some([64, 1, 1]);
                let b = s.entry;
                let root = s.root_srv_handle(0);
                let slot = s.m.i32(7);
                let heap = s.heap_handle(b, slot, false, false, (11, 0));
                let i32t = s.t.i32;
                let undef = s.m.undef(i32t);
                let (one, four, al) = (s.m.i32(1), s.m.i32(4), s.m.i32(4));
                let (dword, row) = (s.m.i8(1), s.m.i8(15));
                let x = s.m.bin(b, Bin::Add, undef, one);
                // (x >> 4: at most 0x0FFF_FFFF, which a 16-byte row cannot wrap from.)
                let small = s.m.bin(b, Bin::LShr, x, four);
                let res_ret = s.t.res_ret;
                for (h, off, mask) in [(heap, x, dword), (heap, x, row), (heap, small, row), (root, x, dword)] {
                    s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, res_ret, 139, &[h, off, undef, mask, al]);
                }
                s.m.terminate(b, Term::Ret);
            });
            CONSTANTS_CBV_TEST.set(None);
            // (From the first load on: the heap handle may bound its slot.)
            let first = names.iter().position(|n| n.starts_with("rawBufferLoad")).unwrap_or(0);
            names[first..].iter().filter(|n| n.starts_with("rawBufferLoad") || n.starts_with("binary")).cloned().collect::<Vec<_>>()
        };
        let (load, bound) = ("rawBufferLoad.f32", "binary.i32");
        assert_eq!(build(0), [load, bound, load, bound, load, bound, load, bound]);
        assert_eq!(build(CBV_UNGUARDED), [load, bound, load, bound, load, load, bound]);
        assert_eq!(build(CBV_HEAP_UNGUARDED), [load, load, bound, load, load, bound]);
    }

    /// Four dwords at fixed offsets of a root view: the code proves them without the host's
    /// bounds, so only bit 8 itself (`CBV_RAW_GROUPS`) decides whether they are one load. Without
    /// it the module keeps its four loads.
    #[test]
    fn adjacent_dwords_are_one_load_only_with_bit_8() {
        let loads = |bits: u32| {
            CONSTANTS_CBV_TEST.set(Some(bits));
            let (_, mut all) = finishing(|| {
                let mut s = Shader::new(false);
                s.threads = Some([64, 1, 1]);
                let b = s.entry;
                // (views the program can write: the clean-up itself joins the reads of one it cannot)
                let (h_srv, h_uav) = (s.root_uav_handle(0), s.root_uav_handle(1));
                let (iu, fu) = (s.m.undef(s.t.i32), s.m.undef(s.t.f32));
                let (one, four) = (s.m.i8(1), s.m.i32(4));
                let (res_ret, voidt) = (s.t.res_ret, s.t.void);
                let read: Vec<V> = (0..4u32)
                    .map(|k| {
                        let off = s.m.i32(16 + 4 * k);
                        let r = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, res_ret, 139, &[h_srv, off, iu, one, four]);
                        s.m.extract(b, r, 0)
                    })
                    .collect();
                for (k, x) in (0u32..).zip(read) {
                    let at = s.m.i32(4 * k);
                    s.op(b, "rawBufferStore.f32", Attr::NoUnwind, voidt, 140, &[h_uav, at, iu, x, fu, fu, fu, one, four]);
                }
                s.m.terminate(b, Term::Ret);
                s.finish()
            });
            CONSTANTS_CBV_TEST.set(None);
            all.pop().expect("a finished module")
        };
        let masks = |bits| loads(bits).iter().map(|l| l.0).collect::<Vec<_>>();
        assert_eq!(masks(CONSTANTS_CBV_DEFAULT & !CBV_RAW_GROUPS), [1, 1, 1, 1]);
        assert_eq!(masks(CONSTANTS_CBV_DEFAULT | CBV_RAW_GROUPS), [15]);
    }
}

#[cfg(test)]
thread_local! {
    /// While set ([`recording`]): the `dx.op` calls a translation on this
    /// thread emits, by name, and its handles' properties, in order.
    static RECORDED: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn record(what: impl FnOnce() -> String) {
    RECORDED.with(|r| {
        if let Some(all) = r.borrow_mut().as_mut() {
            all.push(what());
        }
    });
}

#[cfg(test)]
thread_local! {
    /// While set ([`finishing`]): of each module finished on this thread, its raw loads as written
    /// ([`super::bitcode::Module::raw_loads`]).
    static FINISHED: std::cell::RefCell<Option<Vec<Vec<(u8, u32, i64)>>>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f`, and gives the raw loads of each module it finished ([`FINISHED`]) with its result.
#[cfg(test)]
pub(crate) fn finishing<T>(f: impl FnOnce() -> T) -> (T, Vec<Vec<(u8, u32, i64)>>) {
    FINISHED.with(|r| *r.borrow_mut() = Some(Vec::new()));
    let out = f();
    let all = FINISHED.with(|r| r.borrow_mut().take()).unwrap_or_default();
    (out, all)
}

/// Runs `f`, and gives what it emitted ([`RECORDED`]) with its result.
#[cfg(test)]
pub(crate) fn recording<T>(f: impl FnOnce() -> T) -> (T, Vec<String>) {
    RECORDED.with(|r| *r.borrow_mut() = Some(Vec::new()));
    let out = f();
    let all = RECORDED.with(|r| r.borrow_mut().take()).unwrap_or_default();
    (out, all)
}
