//! Now and then, how many groups the record of an indirect dispatch asks for: a line in the log, once
//! a program, for one that passes 65,535 in a dimension ([`super::PART`]) where it is executed as the
//! title made it, or what its parts hold where it runs in parts.
//!
//! The title's own compute passes write the records, on the card: the CPU never sees them. One
//! dispatch in some two hundred ([`taken`]; a frame has about as many) has its record read just before it by
//! one group of a pass of ours, which writes nothing unless the record is over, in system memory. No wait: the title's
//! barrier that orders the clamp's read of a record orders this one's (`crate::barriers` `Read::widen`), and
//! the CPU looks at the words at a later one's turn. `LEONIDA_DISPATCH_WATCH=0` leaves it out.

use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering::*};

use windows::Win32::Graphics::Direct3D12::*;

use crate::barriers::ComputePass;
use crate::host::HostList;

/// Two words a program: the most groups a record of its asked in x over what it runs, and in y or z.
const SOURCE: &str = "
cbuffer Look : register(b0) {
    uint at;
    uint slot;
    uint holds;
};
StructuredBuffer<uint> record : register(t0);
RWStructuredBuffer<uint> notes : register(u0);
[numthreads(1, 1, 1)]
void main() {
    uint3 asked = uint3(record[at], record[at + 1u], record[at + 2u]);
    if (asked.x == 0u || asked.y == 0u || asked.z == 0u) {
        return;
    }
    uint was;
    if (asked.x > holds) {
        InterlockedMax(notes[slot * 2u], asked.x, was);
    }
    uint most = max(asked.y, asked.z);
    if (most > 65535u) {
        InterlockedMax(notes[slot * 2u + 1u], most, was);
    }
}
";

/// The programs there is room for; the others are not looked at (the title has some 400 whose dispatch has one
/// dimension, and a frame about 100).
const SLOTS: usize = 1024;

struct Watch {
    pass: super::Clamp,
    notes: ID3D12Resource,
    /// Its words, mapped for good.
    words: usize,
}

static WATCH: OnceLock<Option<Watch>> = OnceLock::new();

/// Makes the pass ahead ([`super::warm`]).
pub(super) fn warm(host: &'static crate::host::Host) {
    if !crate::perf_flags::dispatch_watch() {
        return;
    }
    WATCH.get_or_init(|| {
        let pass = super::make_from(&host.device, SOURCE)
            .inspect_err(|e| tracing::debug!(error = %e, "indirect: no pass to look at the records with"))
            .ok()?;
        let (notes, words) = host.shared_buffer(crate::hostmem::Pool::Bind, (SLOTS * 8) as u64)?;
        Some(Watch { pass, notes, words: words as usize })
    });
}

/// Whether the dispatch of number `n` is one of those looked at: one in 200, and never the same place of
/// every frame (the golden ratio's multiples fall evenly, whatever a frame's length).
fn taken(n: u32) -> bool {
    n.wrapping_mul(0x9E37_79B9) < u32::MAX / 200
}

/// A program looked at: its hash, what a record of its may ask in x, and whether the log named it.
struct Looked {
    program: String,
    holds: u32,
    said: bool,
}

static LOOKED: Mutex<Vec<Looked>> = Mutex::new(Vec::new());

/// The place of `program` in `looked`, made if there is room; none once the log named it.
fn slot(looked: &mut Vec<Looked>, program: &str, holds: u32) -> Option<usize> {
    match looked.iter().position(|l| l.program == program) {
        Some(at) => {
            looked[at].holds = holds;
            (!looked[at].said).then_some(at)
        }
        None if looked.len() < SLOTS => {
            looked.push(Looked { program: program.to_owned(), holds, said: false });
            Some(looked.len() - 1)
        }
        None => None,
    }
}

/// Before the dispatch of `program` by the record at `src` in `list`, executed in `parts` parts (1: as the title made
/// it): its record is looked at if it is its turn. Whether a pass was recorded: the list's compute root signature and
/// pipeline are then ours (the caller binds its own again).
pub(crate) fn look(list: &HostList, (src, src_offset): (&ID3D12Resource, u64), program: &str, parts: u32) -> bool {
    static DISPATCHES: AtomicU32 = AtomicU32::new(0);
    if !crate::perf_flags::dispatch_watch() || !taken(DISPATCHES.fetch_add(1, Relaxed)) {
        return false;
    }
    // (A count read to stay under the limit needs no look.)
    if !matches!(super::bounded(program), None | Some(super::Bound::Unread)) {
        return false;
    }
    let Some(Some(watch)) = WATCH.get() else { return false };
    let holds = parts.saturating_mul(super::PART);
    let slot = {
        let mut looked = LOOKED.lock().unwrap_or_else(|e| e.into_inner());
        say(&mut looked, |word| {
            // SAFETY: below `SLOTS * 2`, in the buffer mapped for good; the card writes words whole.
            unsafe { (watch.words as *const u32).add(word).read_volatile() }
        });
        slot(&mut looked, program, holds)
    };
    let Some(slot) = slot else { return false };
    // SAFETY: a live buffer.
    let base = unsafe { src.GetGPUVirtualAddress() };
    let record = base + src_offset;
    if super::validate_layout((2, super::PART_BYTES as u32, 1), src_offset, None).is_none() || !base.is_multiple_of(4) {
        return false;
    }
    #[cfg(feature = "diagnostics")]
    list.note_op(|| "look (ours, how many groups a record asks for)".to_owned());
    // SAFETY: an open list; the record's buffer is the list's, the notes ours for good.
    unsafe { record_look(&watch.pass, &list.list, record, watch.notes.GetGPUVirtualAddress(), [0, slot as u32, holds]) };
    true
}

/// Records the look into `l`: `constants` are the record's place from `record` on (in words), the program's place in
/// the notes and the groups it runs in x.
///
/// # Safety
/// `l` is open; `record` is the address of a record's three words, `notes` of the notes, live while the list runs.
unsafe fn record_look(pass: &super::Clamp, l: &impl ComputePass, record: u64, notes: u64, constants: [u32; 3]) {
    // SAFETY: the caller's.
    unsafe {
        l.bind_pass(&pass.root, &pass.pso);
        l.pass_constants(0, &constants);
        l.pass_srv(1, record);
        l.pass_uav(3, notes);
        l.pass_dispatch(1, 1, 1);
    }
}

/// Names in the log each program of `looked` whose notes (`word`) say its record was over, once.
fn say(looked: &mut [Looked], word: impl Fn(usize) -> u32) {
    for (at, l) in looked.iter_mut().enumerate().filter(|(_, l)| !l.said) {
        let [x, other] = [word(at * 2), word(at * 2 + 1)];
        if x <= l.holds && other == 0 {
            continue;
        }
        l.said = true;
        let picture = super::picture();
        let picture = format_args!("{}x{}", picture[0], picture[1]);
        match verdict(x, l.holds, other, super::whole::runs()) {
            Verdict::Whole => tracing::info!(
                program = l.program,
                groups = x,
                %picture,
                "indirect: a dispatch of more than 65,535 groups, which this card runs whole: nothing of it is lost \
                 (said once a program)"
            ),
            Verdict::Lost(lost) => tracing::warn!(
                program = l.program,
                groups = x.max(other),
                runs = l.holds,
                lost,
                %picture,
                "indirect: a dispatch asks for more groups than it is run in: what the last ones draw (the bottom of \
                 the picture, for a program that goes by tiles) keeps what it showed before; please report this line \
                 (said once a program)"
            ),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Verdict {
    /// Every group runs.
    Whole,
    /// So many may not.
    Lost(u32),
}

/// What becomes of a record that asked `x` groups in x where `holds` run by the rules, and `other` in y or z (0: within
/// the limit there), on a card that runs a long x `whole` or not.
fn verdict(x: u32, holds: u32, other: u32, whole: bool) -> Verdict {
    let lost_x = if whole && holds == super::PART { 0 } else { x.saturating_sub(holds) };
    match lost_x.max(other.saturating_sub(super::PART)) {
        0 => Verdict::Whole,
        lost => Verdict::Lost(lost),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{PART, SPLIT, make_from, whole};
    use super::*;

    #[test]
    fn one_dispatch_in_two_hundred_is_looked_at_wherever_a_frame_s_lie() {
        let looked = (0..200_000).filter(|&n| taken(n)).count();
        assert!((900..=1100).contains(&looked), "{looked} of 200,000");
        // Whatever number of them a frame has, each place of it has its turn.
        for frame in [1, 89, 200, 233, 320, 377, 400] {
            let mut turns = vec![0u32; frame];
            (0..2_000 * frame as u32).filter(|&n| taken(n)).for_each(|n| turns[n as usize % frame] += 1);
            let fewest = turns.iter().min().copied().unwrap_or(0);
            assert!(fewest >= 3, "{frame} a frame: one looked at {fewest} times in 2,000 frames");
        }
    }

    #[test]
    fn what_a_long_record_loses() {
        // The card runs it whole: nothing, in one record; what the clamp cut, in parts.
        assert_eq!(verdict(115_200, PART, 0, true), Verdict::Whole);
        assert_eq!(verdict(SPLIT * PART + 9, SPLIT * PART, 0, true), Verdict::Lost(9));
        // The card cuts it.
        assert_eq!(verdict(115_200, PART, 0, false), Verdict::Lost(49_665));
        assert_eq!(verdict(PART + 1, PART, 0, false), Verdict::Lost(1));
        // In y or z no card is known to run it.
        assert_eq!(verdict(0, PART, 70_000, true), Verdict::Lost(4_465));
    }

    #[test]
    fn a_program_is_named_once_and_not_looked_at_again() {
        let mut looked = Vec::new();
        assert_eq!(slot(&mut looked, "a", PART), Some(0));
        assert_eq!(slot(&mut looked, "b", PART), Some(1));
        assert_eq!(slot(&mut looked, "a", 2 * PART), Some(0), "its place again, with the parts it runs in now");
        assert_eq!(looked[0].holds, 2 * PART);
        // Nothing over: nothing said.
        say(&mut looked, |_| 0);
        assert!(looked.iter().all(|l| !l.said));
        // Over in x: `b` alone; what `a` asks its two parts hold.
        say(&mut looked, |word| if word % 2 == 0 { 115_200 } else { 0 });
        assert_eq!(looked.iter().map(|l| l.said).collect::<Vec<_>>(), [false, true]);
        assert_eq!(slot(&mut looked, "b", PART), None);
        assert_eq!(slot(&mut looked, "a", PART), Some(0));
        looked.resize_with(SLOTS, || Looked { program: String::new(), holds: PART, said: true });
        assert_eq!(slot(&mut looked, "c", PART), None, "no room");
    }

    /// The pass on every card of this PC: it notes a record over what it runs, and nothing of one that is not.
    #[test]
    #[ignore = "requires a D3D12 device"]
    fn the_look_notes_the_records_that_are_over() {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
        use windows::core::Interface;
        for (name, vendor, device) in whole::devices() {
            let pass = make_from(&device, SOURCE).expect("compiles");
            let (records, at) = shared(&device);
            let (notes, words) = shared(&device);
            let asked = [
                ([PART, 1, 1], PART),
                ([115_200, 1, 1], PART),
                ([115_200, 1, 1], 2 * PART),
                ([115_200, 0, 1], PART),
                ([3, 70_000, 1], PART),
            ];
            // SAFETY: a device of ours; the buffers hold more than the words written, and outlive the wait.
            unsafe {
                asked.iter().enumerate().for_each(|(i, (record, _))| at.cast::<[u32; 3]>().add(i).write(*record));
                let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
                let allocator: ID3D12CommandAllocator =
                    device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
                let list: ID3D12GraphicsCommandList =
                    device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
                for (i, (_, holds)) in asked.iter().enumerate() {
                    let record = records.GetGPUVirtualAddress() + 12 * i as u64;
                    record_look(&pass, &list, record, notes.GetGPUVirtualAddress(), [0, i as u32, *holds]);
                }
                list.Close().unwrap();
                queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
                let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
                let event = CreateEventW(None, false, false, None).unwrap();
                queue.Signal(&fence, 1).unwrap();
                fence.SetEventOnCompletion(1, event).unwrap();
                WaitForSingleObject(event, INFINITE);
                let _ = CloseHandle(event);
                let noted: Vec<[u32; 2]> = (0..asked.len()).map(|i| words.cast::<[u32; 2]>().add(i).read()).collect();
                println!("{name} ({vendor:#06x}): {noted:?}");
                assert_eq!(noted, [[0, 0], [115_200, 0], [0, 0], [0, 0], [0, 70_000]], "{name}");
            }
        }
    }

    /// A small buffer both the CPU and shaders write.
    fn shared(device: &ID3D12Device) -> (ID3D12Resource, *mut u8) {
        use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: 1024,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let (mut made, mut at): (Option<ID3D12Resource>, _) = (None, std::ptr::null_mut());
        // SAFETY: plain creation and mapping.
        unsafe {
            device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made)
                .expect("a buffer");
            made.as_ref().unwrap().Map(0, None, Some(&mut at)).expect("mapped");
        }
        (made.unwrap(), at.cast())
    }
}
