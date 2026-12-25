//! Constants that end where the title's view of them ends
//! (`LEONIDA_CONSTANTS_END`, on by default).
//!
//! The console bounds a constant view by its size: a read past it gives 0.
//! Here a table's constants in the fed graphics heap are read where they
//! lie, through a view of the whole heap ([`super::Constants::InHeap`]) or a
//! root view, and neither has their end: a program that reads one dword past
//! a view of 80 bytes gets what an earlier frame left in the rest of the 256
//! bytes the title's transient pool hands out. A diagnostics build counts
//! some 450 to 520 such binds a frame in play (`crate::constcheck`
//! `read_past`), most of one buffer that a pass' materials share.
//!
//! Where a stage's fixed reads of a view end past its size (the
//! translation's `HostShader::constant_reads`), that stage reads a copy: the
//! view's bytes in the list's scratch memory with zeros behind them
//! ([`State::ended_constants`]), in a list of its own
//! ([`State::stage_lists`]). Only constants in the transient pool, whose
//! bytes are final at the list's close (`crate::fillclose`); reads at
//! offsets the code computes are as before. The scratch copies of constants
//! read elsewhere get zeros to their 256 bytes too ([`zero_tail`]): that
//! memory is used again from list to list.
//!
//! A compute program reads a table's constants through a root view, which has no end at all: a view of
//! them in a buffer elsewhere showed their 256 bytes, and gave zeros past them. Where its reads end
//! further, it is given such a copy too ([`State::past_the_view`], `LEONIDA_ROOT_CONSTANTS_END`).
//!
//! The idea is another port's (GPL-3.0-or-later, see docs/credits.md).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use super::{HostList, State, constonce};

/// Copies made and used again in their list, since the start.
static MADE: AtomicU64 = AtomicU64::new(0);

/// Root views of constants a program reads past their view's end, since the last line: with zeros
/// there, and as they lie.
pub(crate) static PAST: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// `LEONIDA_ROOT_CONSTANTS_END`, on by default: [`State::past_the_view`].
fn root_ends() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_ROOT_CONSTANTS_END"))
}

/// `LEONIDA_CONSTANTS_END`, read once: on unless it is `0`, `off`, `false`
/// or `no`.
pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = on_from(std::env::var("LEONIDA_CONSTANTS_END").ok().as_deref());
        if !on {
            tracing::info!("table constants: read past their end as they lie in memory (LEONIDA_CONSTANTS_END=0)");
        }
        on
    })
}

fn on_from(value: Option<&str>) -> bool {
    !value.map(str::trim).is_some_and(|v| ["0", "off", "false", "no"].iter().any(|w| v.eq_ignore_ascii_case(w)))
}

/// The bytes a table's list notes for constants of `size` bytes at `address`
/// read in place ([`super::Built::sizes`]): their size where [`State::ended_constants`]
/// can copy them, else 0.
#[inline]
pub(super) fn noted(address: u64, size: u32) -> u32 {
    if on() && crate::regions::in_execute_read(address as usize, size as usize) { size } else { 0 }
}

/// The entries of a table whose constants a stage reads past their end, with
/// the end of its reads: `sizes` by entry ([`noted`]), `reads` the stage's
/// (`TablePlan::constant_reads`: the view's dword in the table, the end, and
/// the reads at computed offsets).
#[inline]
pub(super) fn past<'a>(sizes: &'a [u32], reads: &'a [(u32, u32, u32)]) -> impl Iterator<Item = (u32, u32)> + 'a {
    reads.iter().filter_map(|&(dword, end, _)| {
        let k = dword / 8;
        let size = sizes.get(k as usize).copied().unwrap_or(0);
        (size != 0 && size < end).then_some((k, end))
    })
}

/// The bytes a copy of `size` bytes takes for reads that end at `end`: whole
/// blocks of 256, as a constant buffer view has. None where nothing is read
/// past them, or more than a constant buffer holds.
fn room(size: u32, end: u32) -> Option<u64> {
    (size != 0 && end > size && end <= 1 << 16).then(|| u64::from(end).next_multiple_of(256))
}

/// Zeros from the end of `size` bytes at `to` to `len`, or to the end of
/// their 256 bytes without one.
///
/// # Safety
///
/// `to` has that much room, which nothing else reads or writes now.
pub(super) unsafe fn zero_tail(to: *mut u8, size: u32, len: Option<u64>) {
    let size = size as usize;
    let len = len.map_or(size.next_multiple_of(256), |len| len as usize);
    if size < len {
        // SAFETY: the caller's.
        unsafe { std::ptr::write_bytes(to.add(size), 0, len - size) };
    }
}

/// A copy with zeros behind it: its buffer, the host address of its first
/// byte and its bytes with the zeros.
pub(super) type Ended = (ID3D12Resource, u64, u64);

impl State {
    /// The `size` bytes of constants at title address `address`, in the
    /// transient pool, with zeros behind them up to `end`: their buffer,
    /// offset, host address and bytes. One copy a list for the same bytes
    /// while no title write comes between ([`constonce::Places`]), filled at
    /// the list's close (`HostList::defer_fill`). None with the switch off,
    /// where nothing is read past them, for constants elsewhere, or with no
    /// scratch memory: they are read as before.
    pub(super) fn ended_constants(
        &mut self,
        list: &HostList,
        address: u64,
        size: u32,
        end: u32,
    ) -> Option<(ID3D12Resource, u64, u64, u64)> {
        if noted(address, size) == 0 {
            return None;
        }
        self.copy_with_zeros(list, address, size, end)
    }

    /// [`State::ended_constants`] of constants anywhere in title memory the lists' fills read.
    fn copy_with_zeros(&mut self, list: &HostList, address: u64, size: u32, end: u32) -> Option<(ID3D12Resource, u64, u64, u64)> {
        let len = room(size, end)?;
        let key = constonce::key_of(list);
        if let Some(((buffer, gpu, room), offset)) = self.constants_ended.find_at(key, address, size)
            && room >= len
        {
            return Some((buffer, offset, gpu, room));
        }
        let (buffer, offset, gpu, to) = list.scratch_view(len)?;
        let buffer = buffer.to_owned();
        // SAFETY: `len` bytes of the list's scratch memory just taken; the
        // fill writes the first `size` alone.
        unsafe { zero_tail(to, size, Some(len)) };
        list.defer_fill(to, address as *const u8, size as usize, crate::host::StepFrom::FillTable);
        super::rawviews::constants_filled();
        self.constants_ended.note_at(key, address, size, &(buffer.clone(), gpu, len), offset);
        if MADE.fetch_add(1, Ordering::Relaxed) == 0 {
            tracing::info!(size, end, "table constants: read past their end, zeros there (LEONIDA_CONSTANTS_END; said once)");
        }
        Some((buffer, offset, gpu, len))
    }

    /// The root view of the constants of the table entry `entry` at root parameter `table`, whose view
    /// shows `shown` bytes while program `hash` reads them up to `end`: a copy with zeros behind them,
    /// as a view of them gave. None where they are on the card alone (what shaders write there, memory
    /// the GPU owns), or with the switch off: they are read as they lie, with what follows them.
    pub(super) fn past_the_view(
        &mut self,
        list: &HostList,
        compute: bool,
        (table, entry): (u8, u16),
        (shown, end): (u64, u32),
        hash: &str,
    ) -> Option<u64> {
        if !root_ends() {
            return None;
        }
        let Some(crate::descriptor::View::Constant(address, size)) = self.promoted_view(compute, table, u32::from(entry)) else {
            return None;
        };
        let (from, to) = (address as usize, address as usize + size as usize);
        let on_card = crate::regions::owned(from, size as usize)
            || crate::pieces::holds(address, u64::from(size))
            || crate::host::late() && crate::host::flights_write(from, to);
        let copy = if on_card { None } else { self.copy_with_zeros(list, address, size, end).map(|c| c.2) };
        PAST[usize::from(copy.is_none())].fetch_add(1, Ordering::Relaxed);
        // (Each program once, and not for ever.)
        static SAID: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
        let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
        if said.len() < 64 && !said.iter().any(|s| s == hash) {
            said.push(hash.to_owned());
            tracing::info!(
                program = hash,
                size,
                shown,
                end,
                on_card,
                "root constants: a program reads past the end of its view, {} (LEONIDA_ROOT_CONSTANTS_END)",
                if copy.is_some() { "zeros there" } else { "what follows it on the card" }
            );
        }
        copy
    }

    /// The word a stage's own list holds for the constant view at `handle`,
    /// whose constants the stage reads up to `end`, past their size: a single
    /// slot that shows their copy ([`State::ended_constants`]). None where
    /// there is none: the word the table's list has stands.
    pub(super) fn ended_entry(
        &mut self,
        list: &HostList,
        host: &crate::descriptor::host::HostHeap,
        heap_key: usize,
        handle: u64,
        end: u32,
    ) -> Option<u32> {
        let Some(crate::descriptor::View::Constant(address, size)) = crate::descriptor::view(handle) else {
            return None;
        };
        let (buffer, offset, _, len) = self.ended_constants(list, address, size, end)?;
        self.constants_slot(host, heap_key, &buffer, offset, len as u32).map(|(index, _)| index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stage_reads_past_the_end_only_where_its_reads_pass_the_bound_view_s_size() {
        // By entry: a view of 80 bytes, one of 256, one not noted.
        let sizes = [0, 80, 256, 0];
        let found = |reads: &[(u32, u32, u32)]| past(&sizes, reads).collect::<Vec<_>>();
        assert_eq!(found(&[(8, 84, 0), (16, 256, 0), (24, 4096, 0)]), [(1, 84)]);
        assert_eq!(found(&[(8, 80, 0), (16, 260, 0)]), [(2, 260)]);
        // Reads at computed offsets alone have no end; nor has an entry past the list.
        assert_eq!(found(&[(8, 0, 3), (800, 84, 0)]), []);
    }

    #[test]
    fn a_copy_has_room_for_the_reads_in_whole_blocks() {
        assert_eq!(room(80, 84), Some(256));
        assert_eq!(room(256, 260), Some(512));
        assert_eq!(room(32, 1 << 16), Some(1 << 16));
        for (size, end) in [(80, 80), (80, 16), (0, 16), (80, (1 << 16) + 1), (80, u32::MAX)] {
            assert_eq!(room(size, end), None, "{size} {end}");
        }
    }

    #[test]
    fn the_tail_alone_is_zeroed() {
        for (size, len, end) in [(80u32, None, 256usize), (16, Some(512), 512), (256, None, 256), (257, None, 512), (256, Some(256), 256)] {
            let mut bytes = [0xa5u8; 600];
            // SAFETY: the room is within the array.
            unsafe { zero_tail(bytes.as_mut_ptr(), size, len) };
            assert!(bytes[..size as usize].iter().all(|&b| b == 0xa5), "{size}: the constants");
            assert!(bytes[size as usize..end].iter().all(|&b| b == 0), "{size}: the tail");
            assert!(bytes[end..].iter().all(|&b| b == 0xa5), "{size}: what lies behind");
        }
    }

    #[test]
    fn the_switch_is_on_unless_turned_off() {
        assert!(on_from(None) && on_from(Some("1")) && on_from(Some("")));
        assert!(["0", "off", "False", " no "].iter().all(|v| !on_from(Some(v))));
    }
}
