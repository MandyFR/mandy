//! How small the structures of the game's files could be (`LEONIDA_NATIVE_RAYS_GAUGE=1`): for who measures, as the structures that are asked about
//! are built with another flag, which can make them another size.
//!
//! They are built at their full size and stay so: the engine asks for a smaller copy of what it makes itself alone. What such copies would save differs from card to
//! card and from place to place, and only the card knows it. So one structure of a file in [`EVERY`], up to [`MOST`] of them, is built as one that could
//! be made smaller, and the card writes down how small. None is: nothing moves, and rays go through the same structures. The line of the log about
//! structures says what came of it, and what it comes to for all that are there.
//!
//! On NVIDIA's cards under Windows alone, which is where such copies would be made first.
use std::sync::atomic::{AtomicU32, AtomicUsize};

use super::*;

const EVERY: usize = 8;
const MOST: usize = 1024;
/// What the card says of each: eight bytes.
const ANSWER: u64 = 8;

pub(in crate::render) struct Gauge {
    pub(in crate::render) buffer: ID3D12Resource,
    answers: usize,
    /// How many structures of files there were, and the full size of each that was asked about.
    seen: AtomicUsize,
    asked: AtomicUsize,
    full: Vec<AtomicU32>,
}

/// Whether a card is asked, of `nvidia`'s or not, for a game `on_wine` or not.
pub(super) fn is_for(nvidia: bool, on_wine: bool, asked: bool) -> bool {
    nvidia && !on_wine && asked
}

impl Gauge {
    pub(super) fn new(device: &ID3D12Device) -> Result<Gauge, String> {
        let desc = super::super::space::buffer_desc(ANSWER * MOST as u64, D3D12_RESOURCE_FLAG_NONE);
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
        let (mut made, mut at): (Option<ID3D12Resource>, _) = (None, std::ptr::null_mut());
        // SAFETY: a plain creation; it stays mapped as long as it lives, and nobody else has it yet.
        unsafe {
            device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut made).map_err(err("the smaller sizes"))?;
            let buffer = made.ok_or("no room for the smaller sizes")?;
            super::super::ours::buffer(D3D12_HEAP_TYPE_READBACK, &buffer, desc.Width);
            buffer.Map(0, None, Some(&mut at)).map_err(err("the smaller sizes for the processor"))?;
            std::ptr::write_bytes(at.cast::<u8>(), 0, desc.Width as usize);
            Ok(Gauge { buffer, answers: at as usize, seen: AtomicUsize::new(0), asked: AtomicUsize::new(0), full: (0..MOST).map(|_| AtomicU32::new(0)).collect() })
        }
    }

    /// One more structure of a file is to be: whether it is one that is asked about.
    pub(super) fn wants(&self) -> bool {
        self.seen.fetch_add(1, Relaxed) % EVERY == EVERY - 1 && self.asked.load(Relaxed) < MOST
    }

    /// Where in the buffer the card's answer goes for a structure that takes `full` bytes; nowhere once there were enough.
    pub(super) fn place(&self, full: u64) -> Option<u64> {
        let n = self.asked.fetch_add(1, Relaxed);
        self.full.get(n)?.store(full.try_into().ok()?, Relaxed);
        Some(ANSWER * n as u64)
    }

    /// Of how many the card has answered, what they take, and what smaller copies of them would.
    pub(in crate::render) fn answered(&self) -> (u64, u64, u64) {
        let asked = self.asked.load(Relaxed).min(MOST);
        self.full[..asked].iter().enumerate().fold((0, 0, 0), |all, (n, full)| {
            // SAFETY: of our buffer, mapped for as long as we have it; the card writes each word whole.
            let small = unsafe { ((self.answers + ANSWER as usize * n) as *const u32).read_volatile() };
            if small == 0 { all } else { (all.0 + 1, all.1 + u64::from(full.load(Relaxed)), all.2 + u64::from(small)) }
        })
    }
}

/// For the log: what the card said, and what it comes to for the structures of files that are there, which take `bytes`.
pub(super) fn in_words((answered, full, small): (u64, u64, u64), bytes: u64) -> String {
    if full == 0 {
        return String::new();
    }
    let would = (u128::from(bytes) * u128::from(small) / u128::from(full)) as u64;
    format!(
        "; those of files take {} MiB, and smaller copies of them would take some {} MiB: the card was asked about {answered}, which take {} KiB and would take {}",
        bytes >> 20,
        would >> 20,
        full >> 10,
        small >> 10
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_nvidias_cards_under_windows_alone() {
        let on: Vec<_> = (0..8).filter(|n| is_for(n & 1 != 0, n & 2 != 0, n & 4 != 0)).collect();
        assert_eq!(on, [5]);
    }

    #[test]
    fn what_all_would_take_goes_by_what_the_card_said() {
        assert_eq!(in_words((0, 0, 0), 80 << 20), "");
        assert_eq!(
            in_words((3, 10 << 20, 4 << 20), 80 << 20),
            "; those of files take 80 MiB, and smaller copies of them would take some 32 MiB: the card was asked about 3, which take 10240 KiB and would take 4096"
        );
    }

    #[test]
    fn one_in_eight_is_asked_about_and_not_without_end() {
        let Some(gpu) = crate::render::testgpu::Gpu::get() else { return };
        let gauge = Gauge::new(&gpu.device).unwrap();
        let wanted = (0..EVERY * MOST).filter(|_| gauge.wants() && gauge.place(1000).is_some()).count();
        assert_eq!((wanted, gauge.answered()), (MOST, (0, 0, 0)), "nothing was answered yet");
        assert!((0..2 * EVERY).all(|_| !gauge.wants()) && gauge.place(1000).is_none());
    }
}
