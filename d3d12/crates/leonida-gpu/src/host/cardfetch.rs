//! The fetch inside a flight (`LEONIDA_CARD_FETCH=1`, off by default).
//!
//! Ported from CNF-Larp (GPL-3.0-or-later), crates/larp-gpu/src/host.rs (`inflight_fetch`, `CARD_FETCH`,
//! `CardInflight`, `relay_card_inflight`, `inflight_tickets_landed`), changed for this runtime: the compare's
//! results carry a flag in bit 0 and a hash above it (`torn`), ranges that are only looked at (`picked`) are
//! not landed, the compare can be recorded by the sender, and the shader is written for the embedded root
//! signature the compare uses.
//!
//! With the relay the thread that lands flights fetched the flagged pieces with a list of its own on the
//! queue the submitting thread keeps filling, and the fetch ran behind every flight sent meanwhile. Here the
//! compare's own list does it: right behind the compare, [`CARD_FETCH`] copies each piece the compare flagged
//! into a slot of a buffer in the PC's memory, so when the flight's fence is reached the bytes are there and
//! the landing merges them (`Shadow::card_merge_relay`) with no list, signal or wait of its own. CNF's one
//! run on an RTX 5090 (1,446 pieces, 89 MB a frame): the relay's waits for fetches 78.8 ms a frame to 0, the
//! frame 255-310 ms to 210-232 ms. One series, not measured here.
//!
//! What this file holds is what needs no card: the slots' arithmetic, which pieces a landing takes from which
//! slot, and when the fetch is on. The lists and the merge are in `host.rs`.
//!
//! Where CNF leans on addresses of the title: nowhere in the fetch itself. A piece is named by its copy (the
//! `Arc<Shadow>`, which stands for a range of title addresses) and its number, cut at multiples of 64 KiB of
//! title memory as the compare cuts them, and merged by offset into the copy (`Shadow::card_merge_relay`), as
//! the old fetch's pieces are.

/// The bytes of the PC's memory pieces fetched inside flights go to: 64 MiB, 1,024 slots
/// (`LEONIDA_CARD_FETCH_MB` asks for another size, 4 to 512). A flight whose flagged pieces find no free slot
/// lands the old way.
pub(super) const DEFAULT_BYTES: u64 = 64 << 20;

/// A slot of [`CARD_FETCH`]: a 64 KiB piece as the compare cuts it, widened to 16 bytes at both ends (one more
/// 16-byte step where the copy does not start at a multiple of 16 in its piece).
pub(super) const SLOT: u64 = (64 << 10) + 16;

/// [`CARD_FETCH`]'s table entry for a piece the compare did not flag.
pub(super) const NONE: u32 = 0xffff_ffff;

/// The size asked of the slots' buffer: `LEONIDA_CARD_FETCH_MB` in MiB (4 to 512), else [`DEFAULT_BYTES`].
pub(super) fn asked_bytes(mb: Option<&str>) -> u64 {
    mb.and_then(|v| v.trim().parse::<u64>().ok())
        .map_or(DEFAULT_BYTES, |mb| mb.clamp(4, 512) << 20)
}

/// The slots for `bytes` asked: one per 64 KiB, rounded down to a power of two (at least 1, at most 2^15: the
/// shader's byte offsets into the slots are 32-bit), so that `ticket % slots` runs on without a jump when the
/// 32-bit ticket wraps (2^32 is a multiple of it; with 1,023 slots it would jump by 4 and two tickets in the
/// air could share a slot). The buffer is `slots` times [`SLOT`], a little over `bytes`.
pub(super) fn slots_for(bytes: u64) -> u32 {
    let wanted = (bytes >> 16).clamp(1, 1 << 15);
    1u32 << (63 - wanted.leading_zeros())
}

/// Where piece `i` of `span` starts in its [`CARD_FETCH`] slot, as an offset of the copy: the compare's lower
/// bound of the piece, widened down to 16 bytes, before clamping to the declared range. What
/// `Shadow::card_piece` gives for the piece lies at or above it, and within [`SLOT`] of it.
pub(super) fn piece_from(span: &crate::shadow::CardSpan, i: u32) -> usize {
    let lo = (span.first + i) as usize * 65536;
    let lo = lo.saturating_sub(span.skew as usize);
    lo & !15
}

/// Whether the ticket `k` of [`CARD_FETCH`]'s counter gets a slot, with every ticket below `floor` landed and
/// `slots` slots: the slot is `k % slots`. The tickets of flights still in the air are at or above `floor`
/// (they are taken in the order the compares run, which is the line's: one queue, and flights land in the
/// line's order), so two that get a slot are fewer than `slots` apart and never share one. The arithmetic of
/// the shader.
pub(super) fn gets_slot(k: u32, floor: u32, slots: u32) -> bool {
    k.wrapping_sub(floor) < slots
}

/// The landed mark of [`CARD_FETCH`]'s tickets after ticket `k` landed: one past `k` if that is ahead of
/// `landed`, in wrapping order (tickets in the air are always within 2^31 of the mark), else `landed`.
pub(super) fn raise(landed: u32, k: u32) -> u32 {
    let next = k.wrapping_add(1);
    if (next.wrapping_sub(landed) as i32) > 0 {
        next
    } else {
        landed
    }
}

/// After a fetch the old way taken with the queue's count at `after`, for plans whose highest send is
/// `landed`: up to which send the notes of sends to card copies may go (`crate::shadow::relay_fetched`).
///
/// Without the fetch inside flights every later merge is of a later fetch, whose count is `after` or more:
/// notes up to `after` are of no use, as before. With it, a flight still in the air, sent before the fetch,
/// merges its own slot with "fetched after" its own send, which may be below `after`: it needs the notes of the
/// sends between, or it takes the title's bytes that went up in them for its shaders' writes and puts its older
/// card bytes over them. So the mark goes only to the landed plans' highest send: every flight still to land
/// was sent after it, and every later fetch the old way takes a count at least that high.
pub(super) fn fallback_mark(inflight: bool, after: u64, landed: Option<u64>) -> u64 {
    match (inflight, landed) {
        (false, _) => after,
        (true, Some(landed)) => landed.min(after),
        (true, None) => 0,
    }
}

/// Whether the fetch inside flights is on: asked (`LEONIDA_CARD_FETCH=1`), the flights are sent ahead
/// (`late`), and the old fetch does not go over the copy queue (`LEONIDA_RELAY_COPY=1`: a fetch there runs
/// beside later flights and brings bytes of any of them, which the bookkeeping of [`Brought`] cannot bound).
pub(super) fn wanted(asked: bool, late: bool, relay_copy: bool) -> bool {
    asked && late && !relay_copy
}

/// Which of a plan's ranges get a [`CARD_FETCH`] dispatch, and whether that is every range the landing will
/// take pieces from. A range is `(compared, picked, has_before)`: only compared ranges that are not merely
/// looked at (`picked`) are landed. `on` false: none, and the plan lands the old way.
pub(super) fn dispatches(on: bool, ranges: &[(bool, bool, bool)]) -> (Vec<usize>, bool) {
    if !on {
        return (Vec::new(), false);
    }
    let mut every = true;
    let mut which = Vec::new();
    for (i, &(compared, picked, has_before)) in ranges.iter().enumerate() {
        if !compared || picked {
            continue;
        }
        if has_before {
            which.push(i);
        } else {
            every = false;
        }
    }
    (which, every)
}

/// A range a landing takes pieces from: its copy (the address of its `Shadow`), its first piece, its pieces,
/// and its first piece's dword in the compare's results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Cut {
    pub(super) copy: usize,
    pub(super) first: u32,
    pub(super) pieces: u32,
    pub(super) at: u32,
}

/// A piece of a range to take from its slot: the range (an index into the cuts), the piece in it, its ticket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Pick {
    pub(super) range: usize,
    pub(super) piece: u32,
    pub(super) ticket: u32,
}

/// Why a plan cannot land from its slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    /// The results or the tickets do not reach the range.
    Unread,
    /// A piece the compare flagged has no ticket.
    NoTicket,
    /// A ticket that got no slot: the pieces of the plans in the air filled them.
    NoSlot,
}

/// The pieces of `cuts` (one plan's ranges, in order) to take from their slots: each piece the compare flagged
/// under any of the ranges (two ranges of a plan may hold parts of the same 64 KiB piece; the compare hashes
/// the whole piece for each and stores the hash, so the second may find it stored and not flag it), under every
/// range that holds it, range by range, in the piece's order. `differs` and `table` are indexed by the results'
/// dword (the table's from its first entry, not its counter).
pub(super) fn picks(
    cuts: &[Cut],
    differs: &[u32],
    table: &[u32],
    landed: u32,
    slots: u32,
) -> Result<Vec<Pick>, Refusal> {
    let mut tickets: std::collections::HashMap<(usize, u32), u32> =
        std::collections::HashMap::new();
    for cut in cuts {
        for p in 0..cut.pieces {
            let at = (cut.at + p) as usize;
            let (Some(&flag), Some(&entry)) = (differs.get(at), table.get(at)) else {
                return Err(Refusal::Unread);
            };
            if flag & 1 != 0 {
                if entry == NONE {
                    return Err(Refusal::NoTicket);
                }
                if !gets_slot(entry, landed, slots) {
                    return Err(Refusal::NoSlot);
                }
                tickets.insert((cut.copy, cut.first + p), entry);
            }
        }
    }
    let mut out = Vec::new();
    for (range, cut) in cuts.iter().enumerate() {
        for p in 0..cut.pieces {
            if let Some(&ticket) = tickets.get(&(cut.copy, cut.first + p)) {
                out.push(Pick {
                    range,
                    piece: p,
                    ticket,
                });
            }
        }
    }
    Ok(out)
}

/// The bytes a fetch the old way brought after a flight ran, by copy (the `Shadow`'s address) and offsets, with
/// the number of the last send of title bytes that fetch was known to be behind (`after - 1`).
///
/// A fetch the old way brings the card's bytes as they are now, newer than the slots of plans in the air then,
/// and merging an older slot after it would put a flight's bytes back over a later flight's. So those bytes
/// are left out of the slots of flights whose lists were on the queue ahead of that fetch: the CPU's side holds
/// what the card held after them there. The rest of their slots is merged, newer than anything merged there
/// before. Plans land in the line's order, each plan's slot as it was right behind its own lists, so every
/// merge from a slot is of bytes at least as new as the CPU's side holds.
pub(super) struct Brought<T> {
    held: Vec<(T, usize, usize, u64)>,
}

impl<T> Default for Brought<T> {
    fn default() -> Self {
        Self { held: Vec::new() }
    }
}

impl<T: Clone> Brought<T> {
    /// A fetch the old way, behind sends up to `mark`, brought `[lo, hi)` of `copy`.
    pub(super) fn add(&mut self, copy: &T, lo: usize, hi: usize, mark: u64) {
        self.held.push((copy.clone(), lo, hi, mark));
    }

    /// The flights up to the one sent as `last` have landed: every flight still to land was sent after it, so
    /// what fetches brought up to it concerns none of them.
    pub(super) fn landed(&mut self, last: u64) {
        self.held.retain(|b| b.3 > last);
    }

    /// What of `[lo, hi)` of the copy the plan sent as `sent_as` must not take from its slot: the parts a
    /// fetch the old way brought after the plan ran (those behind a send of its number or later), sorted
    /// before the caller subtracts them.
    pub(super) fn newer(
        &self,
        same: impl Fn(&T) -> bool,
        sent_as: u64,
        lo: usize,
        hi: usize,
    ) -> Vec<(usize, usize)> {
        self.held
            .iter()
            .filter(|b| b.3 >= sent_as && same(&b.0) && b.1 < hi && b.2 > lo)
            .map(|b| (b.1, b.2))
            .collect()
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.held.len()
    }
}

/// Since the last frame-rate line: pieces merged from the slots their flights fetched them to, their bytes,
/// landings that went the old way because a plan's pieces overflowed the slots, landings that fetched the old
/// way (for any reason, overflow too), landings that took everything from the slots.
pub(super) static STATS: [std::sync::atomic::AtomicU64; 5] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 5];

/// The bytes of the slots' and tickets' buffers, for the commit breakdown (`card_fetch_slots`): memory of the PC
/// the fetch holds for the run once it is on. Nothing is made with the switch off.
pub(super) static RESERVE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// [`CARD_FETCH`], written as [`super::CARD_COMPARE`] is (byte-address buffers, the root signature embedded).
///
/// Run in the compare's list right behind the compare of a declared range (a UAV barrier between): one group
/// per piece (looping where a range has more than 65,535); where `differs` flags the piece (bit 0), its first
/// thread takes a ticket of the counter (`table`'s dword 0) and, if the ticket gets a slot ([`gets_slot`]), the
/// group copies the piece, cut and widened as the compare hashes it, into slot `ticket % slots` of `fetched`.
/// Every piece's entry in `table` (dword 1 + its dword in `differs`) is written: the ticket, also one that got
/// no slot (the landing repeats the test with the plan's `landed`), or [`NONE`].
///
/// shortcut: ticket 0xffff_ffff reads as [`NONE`]; a flagged piece that draws it copies nothing and its landing
/// goes the old way, once every 2^32.
pub(crate) const CARD_FETCH: &str = r#"
#define RS "RootConstants(num32BitConstants=8, b0), SRV(t0), UAV(u0), UAV(u1), UAV(u2)"
#define SLOT 65552u
#define NONE 0xffffffffu
cbuffer Span : register(b0) {
    uint first;    // the first piece
    uint skew;     // where the copy starts in its piece 0
    uint size;     // the bytes of the copy the compare hashes
    uint pieces;
    uint out_at;   // the first piece's dword in `differs`, in bytes
    uint landed;   // every ticket below it is landed
    uint slots;    // slots of `fetched`
    uint groups;   // groups dispatched
};
ByteAddressBuffer now : register(t0);
RWByteAddressBuffer differs : register(u0);
RWByteAddressBuffer table : register(u1);
RWByteAddressBuffer fetched : register(u2);
groupshared uint ticket;
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void main(uint3 group : SV_GroupID, uint t : SV_GroupIndex) {
    [loop]
    for (uint i = group.x; i < pieces; i += groups) {
        if (t == 0u) {
            uint entry = NONE;
            if ((differs.Load(out_at + i * 4u) & 1u) != 0u) {
                uint k;
                table.InterlockedAdd(0u, 1u, k);
                entry = k;
            }
            table.Store(4u + out_at + i * 4u, entry);
            ticket = entry;
        }
        GroupMemoryBarrierWithGroupSync();
        uint k = ticket;
        GroupMemoryBarrierWithGroupSync();
        if (k != NONE && (k - landed) < slots) {
            uint piece = first + i;
            uint lo = piece * 65536u;
            lo = lo > skew ? lo - skew : 0u;
            uint hi = min((piece + 1u) * 65536u - skew, size);
            lo = lo & ~15u;
            hi = (hi + 15u) & ~15u;
            uint into = (k % slots) * SLOT;
            [loop]
            for (uint at = lo + t * 16u; at < hi; at += 1024u) {
                fetched.Store4(into + (at - lo), now.Load4(at));
            }
        }
    }
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn span(first: u32, pieces: u32, skew: u32) -> crate::shadow::CardSpan {
        crate::shadow::CardSpan {
            from: 0,
            to: pieces * 65536,
            first,
            pieces,
            skew,
        }
    }

    #[test]
    fn off_means_no_dispatch_and_no_fetch_inside() {
        assert!(!wanted(false, true, false));
        assert!(!wanted(true, false, false));
        assert!(!wanted(true, true, true));
        assert!(wanted(true, true, false));
        let (which, every) = dispatches(false, &[(true, false, true), (true, false, true)]);
        assert!(which.is_empty());
        assert!(!every);
    }

    #[test]
    fn only_compared_ranges_that_are_landed_get_a_dispatch() {
        // (compared, picked, has_before)
        let ranges = [
            (true, false, true),
            (true, true, true),
            (false, false, false),
            (true, false, true),
        ];
        let (which, every) = dispatches(true, &ranges);
        assert_eq!(which, vec![0, 3]);
        assert!(every);
        // A compared range with no hashes on the card cannot be fetched inside: the plan lands the old way.
        let (which, every) = dispatches(true, &[(true, false, true), (true, false, false)]);
        assert_eq!(which, vec![0]);
        assert!(!every);
        // Ranges only looked at: nothing to fetch, nothing to refuse.
        let (which, every) = dispatches(true, &[(true, true, true)]);
        assert!(which.is_empty());
        assert!(every);
    }

    #[test]
    fn the_slots_are_a_power_of_two_in_range() {
        assert_eq!(slots_for(DEFAULT_BYTES), 1024);
        assert_eq!(slots_for((100 << 16) as u64), 64);
        assert_eq!(slots_for(1), 1);
        assert_eq!(slots_for(u64::MAX), 1 << 15);
        for bytes in [1u64 << 16, 3 << 20, 64 << 20, 511 << 20] {
            assert!(slots_for(bytes).is_power_of_two());
        }
        // The shader's 32-bit offsets hold at the most slots.
        assert!(u64::from(slots_for(u64::MAX)) * SLOT < 1 << 32);
    }

    #[test]
    fn the_size_asked_is_clamped_and_unset_is_the_default() {
        assert_eq!(asked_bytes(None), DEFAULT_BYTES);
        assert_eq!(asked_bytes(Some("junk")), DEFAULT_BYTES);
        assert_eq!(asked_bytes(Some("32")), 32 << 20);
        assert_eq!(asked_bytes(Some("1")), 4 << 20);
        assert_eq!(asked_bytes(Some("100000")), 512 << 20);
    }

    #[test]
    fn a_ticket_gets_a_slot_while_fewer_than_the_slots_are_in_the_air() {
        assert!(gets_slot(10, 10, 4));
        assert!(gets_slot(13, 10, 4));
        assert!(!gets_slot(14, 10, 4));
        assert!(!gets_slot(9, 10, 4));
        // Across the wrap of the 32-bit counter.
        assert!(gets_slot(1, u32::MAX - 1, 4));
        assert!(!gets_slot(3, u32::MAX - 1, 4));
        // The slot of a ticket runs on across the wrap.
        let slots = 1024u32;
        assert_eq!(u32::MAX % slots + 1, slots);
        assert_eq!(0u32 % slots, 0);
    }

    #[test]
    fn the_landed_mark_only_goes_forward_in_wrapping_order() {
        assert_eq!(raise(5, 5), 6);
        assert_eq!(raise(5, 9), 10);
        assert_eq!(raise(10, 3), 10);
        assert_eq!(raise(u32::MAX, u32::MAX), 0);
        assert_eq!(raise(u32::MAX - 1, 2), 3);
    }

    #[test]
    fn a_slot_starts_at_the_compares_lower_bound_widened_to_16() {
        assert_eq!(piece_from(&span(0, 4, 0), 0), 0);
        assert_eq!(piece_from(&span(0, 4, 7), 0), 0);
        assert_eq!(piece_from(&span(0, 4, 7), 1), (65536 - 7) & !15);
        assert_eq!(piece_from(&span(3, 4, 7), 2), (5 * 65536 - 7) & !15);
        // The piece and its widening fit a slot.
        for skew in [0u32, 1, 15, 16, 4095] {
            let from = piece_from(&span(2, 4, skew), 1);
            let lo = 3 * 65536 - skew as usize;
            let to = (lo + 65536 + 15) & !15;
            assert!(lo >= from && (to - from) as u64 <= SLOT);
        }
    }

    #[test]
    fn the_old_fetch_marks_notes_as_before_with_the_switch_off() {
        assert_eq!(fallback_mark(false, 9, Some(4)), 9);
        assert_eq!(fallback_mark(false, 9, None), 9);
        assert_eq!(fallback_mark(true, 9, Some(4)), 4);
        assert_eq!(fallback_mark(true, 3, Some(4)), 3);
        assert_eq!(fallback_mark(true, 9, None), 0);
    }

    fn cut(copy: usize, first: u32, pieces: u32, at: u32) -> Cut {
        Cut {
            copy,
            first,
            pieces,
            at,
        }
    }

    #[test]
    fn only_flagged_pieces_are_taken_in_the_ranges_order() {
        // One range of 5 pieces from piece 10, results at dword 2; 1 and 3 differ.
        let cuts = [cut(1, 10, 5, 2)];
        let mut differs = vec![0u32; 8];
        let mut table = vec![NONE; 8];
        differs[3] = 0b1;
        differs[5] = 0b11;
        table[3] = 40;
        table[5] = 41;
        let got = picks(&cuts, &differs, &table, 40, 8).unwrap();
        assert_eq!(
            got,
            vec![
                Pick {
                    range: 0,
                    piece: 1,
                    ticket: 40
                },
                Pick {
                    range: 0,
                    piece: 3,
                    ticket: 41
                }
            ]
        );
    }

    #[test]
    fn the_hash_above_the_flag_alone_does_not_flag_a_piece() {
        let cuts = [cut(1, 0, 2, 0)];
        let differs = [0xfffe_u32, 0x1_0001];
        let table = [NONE, 7];
        let got = picks(&cuts, &differs, &table, 7, 4).unwrap();
        assert_eq!(
            got,
            vec![Pick {
                range: 0,
                piece: 1,
                ticket: 7
            }]
        );
    }

    #[test]
    fn nothing_flagged_takes_nothing() {
        let cuts = [cut(1, 0, 3, 0), cut(2, 0, 3, 3)];
        let got = picks(&cuts, &[0; 6], &[NONE; 6], 0, 4).unwrap();
        assert!(got.is_empty());
        assert!(picks(&[], &[], &[], 0, 4).unwrap().is_empty());
    }

    #[test]
    fn a_piece_flagged_under_one_range_is_taken_under_every_range_that_holds_it() {
        // Both ranges are of copy 1 and hold pieces 4 and 5 (the second at results 3..5);
        // the first range flagged piece 5, the second found its hash stored for both.
        let cuts = [cut(1, 4, 2, 0), cut(1, 4, 2, 3)];
        let mut differs = vec![0u32; 6];
        let mut table = vec![NONE; 6];
        differs[1] = 1;
        table[1] = 100;
        let got = picks(&cuts, &differs, &table, 100, 8).unwrap();
        assert_eq!(
            got,
            vec![
                Pick {
                    range: 0,
                    piece: 1,
                    ticket: 100
                },
                Pick {
                    range: 1,
                    piece: 1,
                    ticket: 100
                }
            ]
        );
        // Another copy with the same piece numbers is not taken.
        let cuts = [cut(1, 4, 2, 0), cut(2, 4, 2, 3)];
        let got = picks(&cuts, &differs, &table, 100, 8).unwrap();
        assert_eq!(
            got,
            vec![Pick {
                range: 0,
                piece: 1,
                ticket: 100
            }]
        );
    }

    #[test]
    fn a_plan_that_cannot_land_from_its_slots_is_refused_whole() {
        let cuts = [cut(1, 0, 2, 0)];
        // A flag with no ticket written.
        assert_eq!(
            picks(&cuts, &[1, 0], &[NONE, NONE], 0, 4),
            Err(Refusal::NoTicket)
        );
        // A ticket the slots were too few for.
        assert_eq!(
            picks(&cuts, &[0, 1], &[NONE, 9], 5, 4),
            Err(Refusal::NoSlot)
        );
        // Results that do not reach the range.
        assert_eq!(picks(&cuts, &[0], &[NONE], 0, 4), Err(Refusal::Unread));
    }

    #[test]
    fn bytes_the_old_fetch_brought_after_a_flight_ran_are_left_out_of_its_slot() {
        let mut brought: Brought<u8> = Brought::default();
        brought.add(&1, 100, 200, 5);
        brought.add(&2, 100, 200, 5);
        brought.add(&1, 500, 600, 2);
        let same = |want: u8| move |c: &u8| *c == want;
        // A plan sent as 5 or earlier: what a fetch behind send 5 brought came after it.
        assert_eq!(brought.newer(same(1), 5, 0, 1000), vec![(100, 200)]);
        assert_eq!(
            brought.newer(same(1), 2, 0, 1000),
            vec![(100, 200), (500, 600)]
        );
        // A plan sent after the fetch's mark is newer than it.
        assert!(brought.newer(same(1), 6, 0, 1000).is_empty());
        // Other copies and other offsets are not touched.
        assert!(brought.newer(same(3), 1, 0, 1000).is_empty());
        assert!(brought.newer(same(1), 1, 200, 500).is_empty());
        // Landed flights let go of what is older than the next.
        brought.landed(2);
        assert_eq!(brought.len(), 2);
        brought.landed(5);
        assert_eq!(brought.len(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn the_shader_compiles_with_its_embedded_root_signature() {
        use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
        use windows::Win32::Graphics::Direct3D::ID3DBlob;
        let mut code: Option<ID3DBlob> = None;
        let mut errors: Option<ID3DBlob> = None;
        // SAFETY: the source and names live through the call; the out pointers are ours.
        let made = unsafe {
            D3DCompile(
                CARD_FETCH.as_ptr().cast(),
                CARD_FETCH.len(),
                windows::core::s!("card fetch in flight"),
                None,
                None,
                windows::core::s!("main"),
                windows::core::s!("cs_5_1"),
                0,
                0,
                &mut code,
                Some(&mut errors),
            )
        };
        if made.is_err() {
            // SAFETY: the blob's own bytes.
            let text = errors.map(|e| unsafe {
                String::from_utf8_lossy(std::slice::from_raw_parts(
                    e.GetBufferPointer().cast::<u8>(),
                    e.GetBufferSize(),
                ))
                .into_owned()
            });
            panic!("CARD_FETCH does not compile: {text:?}");
        }
        assert!(code.is_some());
    }
}
