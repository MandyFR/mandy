//! Memory of the game's that the card can be shown where it lies ("Memory" in docs/PC_SYSTEM.md).
//!
//! The console's processors see the same memory. Here the card sees of the game's what the renderer opens for it (`render::space`), and
//! Windows opens memory in two ways, each with a catch. By its address: then it reads the first byte of every page and writes it back, and
//! what another thread wrote there in between is lost. (The engine's heap for small blocks keeps its books in just those places. It lost a
//! step of them now and then, and two threads had the same block.) By the handle of a section: then nobody's bytes are touched, but Windows
//! keeps the section for good, whatever is closed and even when the process is gone: each start of the game cost the PC 2 GB until its next.
//!
//! So a piece is opened by its address when it is new. Before anybody has it, there is nothing in it to lose.
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{OnceLock, PoisonError, RwLock};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER, D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER, D3D12_RESOURCE_STATE_COMMON,
    D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ID3D12Device, ID3D12Device13, ID3D12Heap, ID3D12Pageable, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4};
use windows::core::Interface;

use super::memory::{PAGE, commit, range};
use crate::d3d::err;
use crate::render::ours;
use crate::render::slow::{self, On};

/// Whole pages of 64 KiB, and the heap they are for the card (none: there was no card when they were new). They stay as long as the process does.
#[derive(Clone, Debug)]
pub(crate) struct Piece {
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) heap: Option<ID3D12Heap>,
    /// Whether the card was shown it (it is in reach of the card from then on). For its name in the record of where the card stopped.
    pub(crate) shown: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Where the card has it, about (a buffer at its beginning says so; 0: not known), and whether it stayed in reach of the card from when it
    /// was new ([`stays`]). For the record of where the card stopped.
    pub(crate) card: u64,
    pub(crate) stayed: bool,
}

impl Piece {
    /// The card is shown it: the first time, its name says so.
    pub(crate) fn shown(&self) {
        if !self.shown.swap(true, std::sync::atomic::Ordering::Relaxed)
            && let Some(heap) = &self.heap
        {
            // SAFETY: a live heap.
            let _ = unsafe { heap.SetName(&windows::core::HSTRING::from(format!("title memory piece {:#x}..{:#x} (shown)", self.from, self.to))) };
        }
    }

    /// Its bytes, if it was opened for the card and put away, and the card was not shown it since.
    fn away(&self) -> u64 {
        let away = self.heap.is_some() && !self.stayed && !self.shown.load(Relaxed);
        if away { (self.to - self.from) as u64 } else { 0 }
    }
}

/// The bytes that are put away now, for the log. DXGI does not count them, Task Manager's counter may for a while, and they never were on the card.
pub(crate) fn put_away() -> u64 {
    away_of(PIECES.read().unwrap_or_else(PoisonError::into_inner).values())
}

fn away_of<'a>(pieces: impl Iterator<Item = &'a Piece>) -> u64 {
    pieces.map(Piece::away).sum()
}

/// By where they begin.
static PIECES: RwLock<BTreeMap<usize, Piece>> = RwLock::new(BTreeMap::new());
/// Who opens them.
static CARD: OnceLock<ID3D12Device13> = OnceLock::new();

/// What is new from here on is opened with this device.
pub(crate) fn open_with(device: &ID3D12Device) -> Result<(), String> {
    let device = device.cast().map_err(err("a device that opens memory in place"))?;
    CARD.get_or_init(|| device);
    Ok(())
}

/// The piece an address lies in. (None: nothing is there, or it came from somewhere else.)
pub(crate) fn around(address: usize) -> Option<Piece> {
    let pieces = PIECES.read().unwrap_or_else(PoisonError::into_inner);
    pieces.range(..=address).next_back().map(|(_, piece)| piece).filter(|piece| address < piece.to).cloned()
}

/// New memory in one piece, whole pages of 64 KiB. Its addresses begin on `align` (0: on such a page).
pub(crate) fn new(bytes: usize, align: usize) -> Option<usize> {
    let bytes = bytes.next_multiple_of(PAGE);
    range(bytes, align, false).filter(|&at| fill(at, bytes))
}

/// Memory in one piece behind whole pages of a range that have none.
pub(super) fn fill(at: usize, bytes: usize) -> bool {
    if !commit(at, bytes) {
        return false;
    }
    let began = Instant::now();
    let (mut card_at, mut stayed) = (0, false);
    let heap = CARD.get().and_then(|card| match opened(card, at, bytes, stay_budget(card)) {
        Ok((heap, va, kept)) => {
            (card_at, stayed) = (va, kept);
            Some(heap)
        }
        Err(e) => {
            tracing::error!("memory: the card cannot be shown {bytes:#x} bytes at {at:#x}: {e}");
            None
        }
    });
    slow::spent(On::Memory, began);
    if heap.is_some() {
        let n = COUNT.fetch_add(1, Relaxed) + 1;
        let all = ALL.fetch_add(bytes as u64, Relaxed) + bytes as u64;
        if card_at != 0 && (n <= TOLD || bytes >= 64 << 20) {
            tracing::info!(
                "memory: piece {n} for the card: {} KiB at {at:#x}, the card's {card_at:#x}..{:#x}, {}; {} MiB in {n} pieces, {} MiB of them in reach",
                bytes >> 10,
                card_at + bytes as u64,
                if stayed { "stays in reach of the card" } else { "put away until shown" },
                all >> 20,
                KEPT.load(Relaxed) >> 20
            );
        }
    }
    let piece = Piece { from: at, to: at + bytes, heap, shown: Default::default(), card: card_at, stayed };
    PIECES.write().unwrap_or_else(PoisonError::into_inner).insert(at, piece);
    true
}

/// How many pieces the log tells of one by one (and all of 64 MiB or more).
const TOLD: u64 = 48;
/// Pieces with a heap, their bytes, and the bytes of those that stayed in reach of the card from when they were new.
static COUNT: AtomicU64 = AtomicU64::new(0);
static ALL: AtomicU64 = AtomicU64::new(0);
static KEPT: AtomicU64 = AtomicU64::new(0);

/// For the record of where the card stopped: the piece one of the card's addresses lies in, else the nearest below and above it.
pub(crate) fn at_card(va: u64) -> Option<String> {
    let pieces = PIECES.read().unwrap_or_else(PoisonError::into_inner);
    let known = pieces.values().filter(|p| p.card != 0);
    let say = |p: &Piece| {
        format!(
            "piece {:#x}..{:#x} (the card's {:#x}..{:#x}, {})",
            p.from,
            p.to,
            p.card,
            p.card + (p.to - p.from) as u64,
            if p.shown.load(Relaxed) {
                "shown"
            } else if p.stayed {
                "in reach, not shown"
            } else {
                "put away"
            }
        )
    };
    if let Some(p) = known.clone().find(|p| va.wrapping_sub(p.card) < (p.to - p.from) as u64) {
        return Some(format!("in the title's {:#x}, {:#x} into {}", p.from as u64 + (va - p.card), va - p.card, say(p)));
    }
    let below = known.clone().filter(|p| p.card + ((p.to - p.from) as u64) <= va).max_by_key(|p| p.card);
    let above = known.filter(|p| p.card > va).min_by_key(|p| p.card);
    if below.is_none() && above.is_none() {
        return None;
    }
    let mut text = String::from("in no piece");
    if let Some(p) = below {
        text += &format!("; {:#x} past the end of {}", va - (p.card + (p.to - p.from) as u64), say(p));
    }
    if let Some(p) = above {
        text += &format!("; {:#x} before {}", p.card - va, say(p));
    }
    Some(text)
}

/// How many bytes of pieces stay in reach of the card from when they are new, instead of being put away until the renderer shows them
/// (`LEONIDA_NATIVE_PIECES_STAY`: `1` all, `0` none, else MiB). Unset: 3 GiB on AMD's cards, none on others. A Radeon lost the device reading memory of
/// the title's that was put away and never shown (an RX 6700 XT: the record of where the card stopped named such a piece); what
/// stays in reach reads as what is there. It is held in the computer's memory for good, which is why there is a limit.
fn stay_budget(card: &ID3D12Device13) -> u64 {
    static BUDGET: OnceLock<u64> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        let asked = std::env::var("LEONIDA_NATIVE_PIECES_STAY").ok().map(|v| v.trim().to_owned());
        let budget = budget_for(maker(card), asked.as_deref());
        tracing::info!(
            "memory: pieces of the title's memory stay in reach of the card from when they are new up to {} MiB (LEONIDA_NATIVE_PIECES_STAY: 1 all, 0 none, else MiB)",
            if budget == u64::MAX { u64::MAX } else { budget >> 20 }
        );
        budget
    })
}

/// See [`stay_budget`].
fn budget_for(maker: u32, asked: Option<&str>) -> u64 {
    match asked {
        Some("1") => u64::MAX,
        Some(mb) if mb.parse::<u64>().is_ok() => mb.parse::<u64>().map_or(0, |mb| mb.saturating_mul(1 << 20)),
        _ if maker == 0x1002 => 3 << 30,
        _ => 0,
    }
}

/// Who made the card (0: not to be had).
fn maker(card: &ID3D12Device13) -> u32 {
    // SAFETY: plain queries.
    unsafe {
        let of = |f: IDXGIFactory4| f.EnumAdapterByLuid::<IDXGIAdapter1>(card.GetAdapterLuid())?.GetDesc1();
        CreateDXGIFactory1().and_then(of).map_or(0, |d| d.VendorId)
    }
}

/// The heap, where the card has it (about: a buffer at its beginning says; 0 if not), and whether it stays in reach of the card. `budget`: [`stay_budget`].
fn opened(card: &ID3D12Device13, at: usize, bytes: usize, budget: u64) -> windows::core::Result<(ID3D12Heap, u64, bool)> {
    // SAFETY: memory of ours that nobody else knows of yet.
    unsafe {
        let heap: ID3D12Heap = card.OpenExistingHeapFromAddress1(at as *const c_void, bytes)?;
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: PAGE as u64,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER,
            ..Default::default()
        };
        let mut probe: Option<ID3D12Resource> = None;
        // (Not asked where none is to stay: nothing is other than before there.)
        let va = match budget {
            0 => 0,
            _ => match card.CreatePlacedResource(&heap, 0, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut probe) {
                Ok(()) => probe.as_ref().map_or(0, |r| r.GetGPUVirtualAddress()),
                Err(_) => 0,
            },
        };
        drop(probe);
        let kept = KEPT.load(Relaxed);
        let stays = budget == u64::MAX || kept.saturating_add(bytes as u64) <= budget;
        // (Named for the record of where the card was when it stopped: a fault in one that was never shown is one in memory put away.)
        let name = format!("title memory piece {at:#x}..{:#x} ({})", at + bytes, if stays { "in reach, not shown yet" } else { "put away until shown" });
        let _ = heap.SetName(&windows::core::HSTRING::from(name));
        // (Much of it the card is never shown: until it is, Windows may do with the pages as with any other. See `render::space`.)
        if stays {
            KEPT.fetch_add(bytes as u64, Relaxed);
            ours::counted(ours::Kind::Kept, &heap, bytes as u64);
        } else {
            card.Evict(&[Some(heap.cast::<ID3D12Pageable>()?)])?;
        }
        Ok((heap, va, stays))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_stay_in_reach_of_amds_cards() {
        assert_eq!((budget_for(0x1002, None), budget_for(0x10de, None)), (3 << 30, 0));
        assert_eq!((budget_for(0x1002, Some("0")), budget_for(0x10de, Some("512")), budget_for(0, Some("1"))), (0, 512 << 20, u64::MAX));
        assert_eq!(budget_for(0x1002, Some("x")), 3 << 30);
    }

    #[test]
    fn a_piece_is_away_from_when_it_is_new_until_the_card_is_shown_it() {
        let Some(gpu) = crate::render::testgpu::Gpu::get() else { return };
        let card: ID3D12Device13 = gpu.device.cast().expect("a device that opens memory in place");
        let bytes = 2 * PAGE;
        let [new, kept, seen] = [0, u64::MAX, 0].map(|budget| {
            let from = range(bytes, 0, false).filter(|&at| commit(at, bytes)).expect("memory");
            let (heap, card, stayed) = opened(&card, from, bytes, budget).expect("opened");
            Piece { from, to: from + bytes, heap: Some(heap), shown: Default::default(), card, stayed }
        });
        assert_eq!((new.away(), kept.away()), (bytes as u64, 0), "one that stays in reach was never put away");
        // (The card knows nothing of one that was new before there was a card.)
        assert_eq!(Piece { heap: None, ..new.clone() }.away(), 0);
        seen.shown();
        assert_eq!(seen.away(), 0);
        assert_eq!(away_of([&new, &kept, &seen].into_iter()), bytes as u64, "of the three one is away");
    }

    /// The log's line of what lies beside the card has what stays in reach, though the card was never shown it; what is put away takes nothing there.
    #[test]
    fn what_stays_in_reach_is_counted_and_what_is_put_away_is_not() {
        let Some(gpu) = crate::render::testgpu::Gpu::get() else { return };
        let books = ours::tests::own_books();
        let card: ID3D12Device13 = gpu.device.cast().expect("a device that opens memory in place");
        let bytes = 4 * PAGE;
        let [away, kept] = [0, u64::MAX].map(|budget| {
            let at = range(bytes, 0, false).filter(|&at| commit(at, bytes)).expect("memory");
            opened(&card, at, bytes, budget).expect("opened")
        });
        assert_eq!((away.2, kept.2), (false, true));
        assert_eq!(books.of(ours::Kind::Kept), [1, bytes as u64, 0]);
        drop(kept);
        assert_eq!(books.of(ours::Kind::Kept), [0; 3]);
    }

    #[test]
    fn an_address_leads_to_its_piece() {
        let at = new(3 * PAGE + 1, 2 << 20).unwrap();
        assert!(at.is_multiple_of(2 << 20) && at >= 1 << 32 && at + 4 * PAGE < 1 << 40);
        let piece = around(at + 4 * PAGE - 1).unwrap();
        assert_eq!((piece.from, piece.to), (at, at + 4 * PAGE));
        assert!(around(at - 1).is_none_or(|p| p.from != at) && around(at + 4 * PAGE).is_none_or(|p| p.from != at));
        // SAFETY: memory of this test's: it is there to its last byte, and empty.
        unsafe {
            let last = (at + 4 * PAGE - 1) as *mut u8;
            assert_eq!(last.read(), 0);
            last.write(5);
        }
    }

    #[test]
    fn pieces_fill_a_range_in_any_order() {
        let at = range(16 * PAGE, 0, false).unwrap();
        // From the middle, up to its neighbours, at both ends, and one that is all there is between two others.
        for (first, pages) in [(6, 2), (8, 1), (0, 1), (15, 1), (3, 3), (1, 2)] {
            assert!(around(at + first * PAGE).is_none() && fill(at + first * PAGE, pages * PAGE), "pages {first} to {}", first + pages);
            let piece = around(at + (first + pages) * PAGE - 1).unwrap();
            assert_eq!((piece.from, piece.to), (at + first * PAGE, at + (first + pages) * PAGE));
            // SAFETY: memory of this test's.
            unsafe { ((at + first * PAGE) as *mut usize).write(first) };
        }
        assert!(around(at + 9 * PAGE).is_none() && around(at + 14 * PAGE).is_none());
        // SAFETY: as above.
        assert!([0, 1, 3, 6, 8, 15].iter().all(|&first| unsafe { ((at + first * PAGE) as *const usize).read() } == first));
    }
}
