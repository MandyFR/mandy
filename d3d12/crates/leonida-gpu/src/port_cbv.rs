//! Ported from Belobug/VIctory-Belobug-AMD 3920dc2 (renderer port 5, GPL-3.0), with `leonida-shader`'s
//! `emit::constants_raw` and the raw twins this layer already has (`LEONIDA_RAW_VIEWS`).
//!
//! Renderer port #5: the title's constant buffers read by the card where the
//! title has them (`LEONIDA_PORT_CBV=1`; refused, off whatever it says, while a
//! table's constants are read through the lists: [`on`], [`refused_warning`]).
//!
//! What the console allows: a constant buffer anywhere on 16 bytes. What
//! D3D12 asks: a constant buffer view on 256. So the layer made every
//! constant buffer a draw's tables name afresh at each submission: a copy of
//! its bytes (out of title memory, on the CPU) into upload memory of its own
//! on 256, and a view of that ([`crate::draw`]'s tables, `defer_constants`):
//! ~23,000 a frame of the city, ~9 MB, and as many steps of the submitting
//! thread. With renderer port 1 (`LEONIDA_PORT_CONSTANTS=1`) the memory they
//! are copied out of is the card's to read in place already.
//!
//! What is done here instead: shaders are translated to read constant buffers
//! as raw bytes (`leonida_shader::emit::constants_raw`): a table's through
//! the raw twin of its slot, a root one as a root SRV. A raw view starts on 16
//! bytes, a root SRV on 4. So a constant buffer of a table in title memory in
//! place is a raw view of the title's bytes, made in the twin of its slot,
//! and nothing is copied or done at submission; a root one is bound at its
//! address as root SRVs are. Constant buffers anywhere else are copied as
//! before (the twin of their slot is a raw view of the copy, as it was).
//! The twin of a title slot that holds a constant buffer view is a raw view
//! of its bytes too (it was a constant buffer view: a raw read through one
//! on AMD has no end).
//!
//! What it assumes: what the card reads of a constant buffer at a draw is
//! what the title's CPU wrote before it submitted, as for every other title
//! buffer in place (renderer port 1): before, the copy at submission was
//! taken then whatever the title wrote after. The title writes its constants
//! into a ring it waits on its fences for.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whether renderer port #5 is on: the shaders' side
/// (`leonida_shader::emit::constants_raw`) and the host's views follow the
/// same switch. Off in this build whatever the switch says, while a table's
/// constants are read through the lists ([`refused_warning`]).
pub(crate) fn on() -> bool {
    leonida_shader::emit::constants_raw()
}

/// Whether a table's constant buffer in title memory in place is given to the
/// card where it is (on with the port; `LEONIDA_PORT_CBV_PLACE=0`: copied as
/// before, and read through the raw twin all the same). With
/// `LEONIDA_AB=<s>,LEONIDA_PORT_CBV_PLACE` (diagnostics builds) on and off
/// while the title runs: both sides measured in one run.
pub(crate) fn in_place_on() -> bool {
    on() && crate::toggled!("LEONIDA_PORT_CBV_PLACE")
}

/// Since the last line: tables' constant buffers given in place, their bytes;
/// copied as before because not in place, because not on 16 bytes; title
/// slots' constant buffers whose twin is a raw view; tables with a constant buffer left in place
/// ([`tables_in_place`]); such tables that stayed fresh because a constant buffer was not readable in place;
/// shadows let go, slots made again; copied as before because the slot has no raw twin ([`Copied::NoRawTwin`]).
static STATS: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];

/// Why a table's constant buffer was copied as before instead of given to the card in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Copied {
    /// No shadow of its memory, or one that is a copy, not title memory in place.
    NotInPlace,
    /// In place, but not on 16 bytes in its buffer (or cut to nothing by its end).
    Unaligned,
    /// In place, but the slot has no raw twin to show it through: the host took no view heap of
    /// 2^22 views ([`crate::descriptor::host`]'s `probe_view_limit`; NVIDIA stops at about a million),
    /// so `raw_views` is 0 and nothing can be read in place, nor any table left in place.
    NoRawTwin,
}

impl Copied {
    /// Its counter in [`STATS`].
    fn slot(self) -> usize {
        match self {
            Copied::NotInPlace => 2,
            Copied::Unaligned => 3,
            Copied::NoRawTwin => 9,
        }
    }
}

/// The start-up warning when renderer port 5 is on (`port_on`) but the host view heaps have no raw twins
/// (`twins`): every table's constant buffer is then copied as before, and [`tables_in_place`] does
/// nothing. `None` otherwise.
pub(crate) fn twinless_warning(port_on: bool, twins: bool) -> Option<&'static str> {
    (port_on && !twins).then_some(
        "renderer port 5 (LEONIDA_PORT_CBV=1) without raw twins: the host takes no view heap of 2^22 views, so no          constant buffer is read in place and tables in place (E1) leave every table fresh",
    )
}

/// The start-up warning when renderer port 5 is asked for (`asked`, `LEONIDA_PORT_CBV=1`), which this build refuses
/// ([`on`]). `None` otherwise.
pub(crate) fn refused_warning(asked: bool) -> Option<&'static str> {
    asked.then_some(
        "renderer port 5 (LEONIDA_PORT_CBV=1) is refused and stays off, and tables in place (LEONIDA_TABLES_IN_PLACE) \
         with it: a table's constants are read through the lists, at the slot the list names, where the port would \
         put a constant buffer view",
    )
}

/// A table's constant buffer of `size` bytes was given in place.
pub(crate) fn in_place(size: u32) {
    STATS[0].fetch_add(1, Relaxed);
    STATS[1].fetch_add(u64::from(size), Relaxed);
}

/// A table's constant buffer was copied as before, for the reason `why`.
pub(crate) fn copied(why: Copied) {
    STATS[why.slot()].fetch_add(1, Relaxed);
}

/// `n` shadows held in place were let go because the title's memory changed, or a title slot's constant buffer
/// was made again to show the shadow found now (`remade`): counted for the line of [`tables_in_place`] without
/// `LEONIDA_INPLACE`.
pub(crate) fn let_go(n: u64, remade: u64) {
    if n != 0 {
        STATS[7].fetch_add(n, Relaxed);
    }
    if remade != 0 {
        STATS[8].fetch_add(remade, Relaxed);
    }
}

/// A table with constant buffers was left in place (`placed`) or stayed fresh.
pub(crate) fn table_placed(placed: bool) {
    STATS[if placed { 5 } else { 6 }].fetch_add(1, Relaxed);
}

/// A title slot's constant buffer view got a raw twin.
pub(crate) fn twinned() {
    STATS[4].fetch_add(1, Relaxed);
}

/// Whether the tables that hold constant buffers are no longer made afresh when every one of them is readable in
/// place (`LEONIDA_TABLES_IN_PLACE=1`, off by default; needs [`in_place_on`]). Step E1 of the plan to read
/// descriptor tables through index lists: the title's own slots of such a table are made by `mirror` (the raw twin
/// of a constant buffer view, `constant_twinned`) as the slots of any other table are, and nothing is recorded or
/// copied per draw. Under `LEONIDA_AB` on and off while the title runs.
pub(crate) fn tables_in_place() -> bool {
    in_place_on() && crate::asked!("LEONIDA_TABLES_IN_PLACE")
}

/// Whether the constant buffer a table entry holds (`view`) reads the same through the title's own slot as through
/// a slot made afresh with [`crate::descriptor::host`]'s `constant_raw_at`: a non-null view on 16 bytes, in the
/// memory of a shadow held in place, which `find(address, size)` gives as the offset of the bytes in the buffer and
/// the buffer's width, with at least four bytes of raw view left (a view that overruns its buffer is cut, and one
/// cut to nothing is made by neither). Anything else: `false`, and the table is made afresh as before.
pub(crate) fn readable_in_place(
    view: Option<&crate::descriptor::View>,
    find: impl FnOnce(u64, u32) -> Option<(u64, u64)>,
) -> bool {
    let Some(&crate::descriptor::View::Constant(address, size)) = view else {
        return false;
    };
    if address == 0 || size == 0 || !raw_ok(address) {
        return false;
    }
    let Some((offset, width)) = find(address, size) else {
        return false;
    };
    offset < width
        && raw_ok(offset)
        && u64::from(crate::descriptor::host::constant_bytes(size)).min(width - offset) & !3 != 0
}

/// Whether a constant buffer at host address `gpu` can be a raw view of
/// those bytes: on 16 bytes.
pub(crate) fn raw_ok(gpu: u64) -> bool {
    gpu.is_multiple_of(16)
}

/// For the frame-rate line.
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    let s: Vec<f64> = STATS.iter().map(|s| s.swap(0, Relaxed) as f64 / frames.max(1e-9)).collect();
    tracing::info!(
        "renderer port 5 (LEONIDA_PORT_CBV=1) per frame: {:.0} tables' constant buffers read by the card in place ({:.1} KB not copied, \
         no step at submission); copied as before: {:.0} not in place, {:.0} not on 16 bytes, {:.0} with no raw twin of their slot;          {:.0} title slots' constant buffers with a raw twin",
        s[0],
        s[1] / 1024.0,
        s[2],
        s[3],
        s[9],
        s[4],
    );
    if tables_in_place() {
        tracing::info!(
            "renderer port 5, tables in place (LEONIDA_TABLES_IN_PLACE=1) per frame: {:.0} tables with constant buffers left to the title's own slots, \
             {:.0} made afresh all the same (a constant buffer not readable in place); \
             {:.1} shadows in place let go because their memory changed, {:.1} title slots' constant buffers made again for the shadow found now",
            s[5],
            s[6],
            s[7],
            s[8],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::descriptor::View;

    fn found(offset: u64, width: u64) -> impl FnOnce(u64, u32) -> Option<(u64, u64)> {
        move |_, _| Some((offset, width))
    }

    #[test]
    fn an_aligned_constant_buffer_in_place_is_readable() {
        let v = View::Constant(0x3500_0010, 64);
        assert!(readable_in_place(Some(&v), found(0x10, 4096)));
        // Cut by the end of its buffer, still four bytes or more.
        assert!(readable_in_place(Some(&v), found(4096 - 16, 4096)));
    }

    #[test]
    fn an_unaligned_constant_buffer_is_not() {
        let v = View::Constant(0x3500_0008, 64);
        assert!(!readable_in_place(Some(&v), found(0x10, 4096)));
        // Aligned in title memory, not in its buffer.
        let v = View::Constant(0x3500_0010, 64);
        assert!(!readable_in_place(Some(&v), found(0x8, 4096)));
    }

    #[test]
    fn a_missing_shadow_or_one_not_in_place_is_not() {
        let v = View::Constant(0x3500_0010, 64);
        assert!(!readable_in_place(Some(&v), |_, _| None));
    }

    #[test]
    fn an_overrun_cut_to_nothing_is_not() {
        let v = View::Constant(0x3500_0010, 64);
        // At the end of its buffer, or past it.
        assert!(!readable_in_place(Some(&v), found(4096, 4096)));
        assert!(!readable_in_place(Some(&v), found(8192, 4096)));
        // Less than a word left.
        assert!(!readable_in_place(Some(&v), found(4092 & !15, 4092 & !15 | 2)));
    }

    #[test]
    fn null_empty_and_other_views_are_not() {
        assert!(!readable_in_place(Some(&View::Constant(0, 64)), found(0, 4096)));
        assert!(!readable_in_place(Some(&View::Constant(0x3500_0010, 0)), found(0x10, 4096)));
        assert!(!readable_in_place(Some(&View::Shader(1, None)), found(0x10, 4096)));
        assert!(!readable_in_place(None, found(0x10, 4096)));
    }

    #[test]
    fn each_reason_to_copy_has_its_own_counter() {
        let slots = [Copied::NotInPlace, Copied::Unaligned, Copied::NoRawTwin].map(Copied::slot);
        assert_eq!(slots, [2, 3, 9]);
        // None of them is a counter of something else (given in place, its bytes, twins, tables, let go).
        assert!(slots.iter().all(|&s| ![0, 1, 4, 5, 6, 7, 8].contains(&s)));
        assert!(slots.iter().all(|&s| s < STATS.len()));
    }

    #[test]
    fn port_five_without_raw_twins_says_so_at_start() {
        // The RTX 3090 case: port 5 on, no heap of 2^22 views, so no raw twins.
        assert!(twinless_warning(true, false).is_some_and(|w| w.contains("tables in place")));
        assert_eq!(twinless_warning(true, true), None);
        assert_eq!(twinless_warning(false, false), None);
    }

    /// Port 5 is refused while a table's constants are read through the lists (`leonida_shader::emit::SLOT_TABLES`):
    /// asked for, it stays off on both sides, the host's views and the shaders' reads (one switch), and tables in
    /// place with it. On, a table's constants were read as raw bytes at the slot its list names, where the port puts
    /// a constant buffer view.
    #[test]
    fn port_five_asked_for_stays_off() {
        const NAME: &str = "port_cbv::tests::port_five_asked_for_stays_off";
        if !crate::shadow::alone::is_child(NAME) {
            return crate::shadow::alone::run(NAME, &[("LEONIDA_PORT_CBV", "1"), ("LEONIDA_TABLES_IN_PLACE", "1")]);
        }
        assert!(!on(), "port 5 is off");
        assert!(!tables_in_place(), "and tables in place with it");
        assert!(leonida_shader::emit::constants_raw_asked(), "asked for, which the start says it refuses");
    }

    #[test]
    fn port_five_asked_for_is_refused_at_start() {
        assert!(
            refused_warning(true).is_some_and(|w| w.contains("LEONIDA_PORT_CBV=1") && w.contains("off")),
            "{:?}",
            refused_warning(true)
        );
        assert_eq!(refused_warning(false), None);
    }

    #[test]
    fn raw_views_need_sixteen_bytes() {
        assert!(raw_ok(0x3500_0010));
        assert!(raw_ok(0x3500_0100));
        assert!(!raw_ok(0x3500_0008));
        assert!(!raw_ok(0x3500_0004));
    }
}
