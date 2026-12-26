//! What Windows moved from the card's memory to the PC's, of this process.
//!
//! The count of the card's memory in use that the system gives a program
//! (`IDXGIAdapter3::QueryVideoMemoryInfo`) is of what was asked for: a heap
//! Windows moved to the PC's memory stays in it, so a run at 7.0 GB of a
//! budget of 7.1 looks well while its render targets are read over the bus. On
//! an RTX 4070 Laptop 8 GB, a run stood at 0.7 frames a second for over a
//! minute with 600 MB of the budget free: 512 MB of the alias pool were in the
//! PC's memory, and the frame rate came back in the second they did.
//!
//! The kernel keeps the figure, for each process and by the priority of the
//! memory (`D3DKMTQueryStatistics`, `d3dkmthk.h`, since Windows 10 1607). It is
//! asked where the layer's other lines on memory are (every few seconds), and
//! said when it begins, when it moves by [`STEP`], once a minute while it
//! lasts, and when all of it is back. Off unless `LEONIDA_CARD_DEMOTED=1`.
//!
//! **A heap can lie there from its making.** Windows gives a heap one piece of the
//! card's memory, and one it finds no hole for goes to the PC's memory, whatever is free
//! in all and whatever the budget says. On an RTX 4070 Laptop 8 GB with a desktop's
//! programs open (driver 621.40, budget 7,180 MB, outside the game), a card filled with
//! heaps of one size took 5,106 MB of 128 MB ones before the next lay in the PC's memory,
//! 6,000 of 64, 6,511 of 32, 7,006 of 16, and all that was asked, 7,166, of 8. Once there
//! it stayed from 1 to 30 s with room for it on the card. So with the switch on, the heaps
//! the layer makes are looked at as they are made ([`made`]) and the line has how many
//! never were on the card.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::ID3D12Device;

/// The least worth a line, in bytes.
const LEAST: u64 = 32 << 20;
/// The change that is said at once.
const STEP: u64 = 64 << 20;
/// How often it is said while it lasts and does not move.
const EVERY: Duration = Duration::from_secs(60);

/// The process's memory of the card's segment group, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Group {
    pub(crate) budget: u64,
    /// Asked for.
    pub(crate) asked: u64,
    /// On the card.
    pub(crate) used: u64,
    /// In the PC's memory instead, by priority class: the least, low, normal,
    /// high, the most.
    pub(crate) demoted: [u64; 5],
}

impl Group {
    pub(crate) fn all(&self) -> u64 {
        self.demoted.iter().sum()
    }
}

/// `D3DKMT_QUERYSTATISTICS`: the kind, the adapter, the process, the answer (a
/// union, 776 bytes), then what is asked about (here a segment group).
#[repr(C)]
struct Query {
    kind: u32,
    adapter: windows::Win32::Foundation::LUID,
    process: *mut std::ffi::c_void,
    answer: [u64; 97],
    group: u32,
    rest: u32,
}
const _: () = assert!(size_of::<Query>() == 0x328 && std::mem::offset_of!(Query, group) == 0x320);
/// `D3DKMT_QUERYSTATISTICS_PROCESS_SEGMENT_GROUP`; its answer: the budget, the
/// bytes asked for, those in use, those demoted by priority class.
const PROCESS_SEGMENT_GROUP: u32 = 9;
/// `D3DKMT_MEMORY_SEGMENT_GROUP_LOCAL`: the card's own memory.
const LOCAL: u32 = 0;

type QueryStatistics = unsafe extern "system" fn(*mut Query) -> i32;

/// `D3DKMTQueryStatistics` of `gdi32.dll`, looked up once: not imported, so that
/// a system without it (Wine) still loads the program.
fn query_statistics() -> Option<QueryStatistics> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    static ENTRY: OnceLock<Option<QueryStatistics>> = OnceLock::new();
    *ENTRY.get_or_init(|| {
        // SAFETY: a system library, and the entry's documented signature with a
        // structure of its layout ([`Query`]).
        unsafe {
            let gdi = LoadLibraryW(windows::core::w!("gdi32.dll")).ok()?;
            let entry = GetProcAddress(gdi, windows::core::s!("D3DKMTQueryStatistics"))?;
            Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, QueryStatistics>(entry))
        }
    })
}

/// The figures now; `None` where the system does not give them.
pub(crate) fn now(adapter: windows::Win32::Foundation::LUID) -> Option<Group> {
    let ask = query_statistics()?;
    // SAFETY: a plain call: this process's own pseudo handle.
    let process = unsafe { windows::Win32::System::Threading::GetCurrentProcess() }.0;
    let mut query = Query { kind: PROCESS_SEGMENT_GROUP, adapter, process, answer: [0; 97], group: LOCAL, rest: 0 };
    // SAFETY: a structure of the size and the layout the kernel fills in.
    let status = unsafe { ask(&raw mut query) };
    let [budget, asked, used, a, b, c, d, e, ..] = query.answer;
    (status >= 0).then_some(Group { budget, asked, used, demoted: [a, b, c, d, e] })
}

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on("LEONIDA_CARD_DEMOTED"))
}

/// Heaps that lay in the PC's memory from their making, their bytes, and those of them
/// made with the use under the budget, since the start.
static BORN: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// The figures ahead of a heap's making, for [`made`]; `None` with the switch off.
pub(crate) fn before(device: &ID3D12Device) -> Option<Group> {
    if !on() {
        return None;
    }
    // SAFETY: a plain query of a live device.
    now(unsafe { device.GetAdapterLuid() })
}

/// A heap of `bytes` of the card's memory was made since `before`: counted where it lies
/// in the PC's. What another thread's heap or Windows moves meanwhile is taken for it: two
/// looks some microseconds apart, for a line.
pub(crate) fn made(device: &ID3D12Device, before: Option<Group>, bytes: u64) {
    let Some(before) = before else { return };
    // SAFETY: a plain query of a live device.
    let Some(after) = now(unsafe { device.GetAdapterLuid() }) else { return };
    if off_the_card(&before, &after, bytes) {
        BORN[0].fetch_add(1, Relaxed);
        BORN[1].fetch_add(bytes, Relaxed);
        BORN[2].fetch_add(u64::from(before.asked + bytes <= before.budget), Relaxed);
    }
}

/// Whether a heap of `bytes` made between the two lies in the PC's memory: as much more
/// is there, to a megabyte. (One that took the place of another of its size looks the
/// same; one that took a larger one's does not.)
fn off_the_card(before: &Group, after: &Group, bytes: u64) -> bool {
    bytes != 0 && after.all().saturating_sub(before.all()).abs_diff(bytes) < 1 << 20
}

/// What the line says of the heaps [`made`] counted.
fn born_text([heaps, bytes, with_room]: [u64; 3]) -> String {
    if heaps == 0 {
        return String::new();
    }
    format!(
        "; since the start {heaps} heaps of the layer's, {} MB, lay there from their making, {with_room} of them with the \
         budget not reached (no hole on the card as large as the heap)",
        bytes >> 20
    )
}

struct Said {
    /// When it began, and the bytes and the time of the last line; none while
    /// nothing is moved.
    since: Option<(Instant, u64, Instant)>,
}

/// What a look at `at` is worth saying: `None` nothing; else how long some of
/// it has been in the PC's memory, zero bytes standing for all of it back.
fn worth(said: &mut Said, demoted: u64, at: Instant) -> Option<Duration> {
    match &mut said.since {
        None if demoted < LEAST => None,
        None => {
            said.since = Some((at, demoted, at));
            Some(Duration::ZERO)
        }
        Some((began, _, _)) if demoted < LEAST => {
            let lasted = at.saturating_duration_since(*began);
            said.since = None;
            Some(lasted)
        }
        Some((began, last, when)) => {
            if demoted.abs_diff(*last) < STEP && at.saturating_duration_since(*when) < EVERY {
                return None;
            }
            (*last, *when) = (demoted, at);
            Some(at.saturating_duration_since(*began))
        }
    }
}

fn text(g: &Group, lasted: Duration) -> String {
    let mb = |b: u64| b >> 20;
    if g.all() < LEAST {
        return format!(
            "the card's memory: all of this process's is on the card again, {} MB of a budget of {}, after {:.0} s with some of \
             it moved to the PC's memory by Windows",
            mb(g.used),
            mb(g.budget),
            lasted.as_secs_f64()
        );
    }
    let [least, low, normal, high, most] = g.demoted;
    format!(
        "the card's memory: {} MB of this process's are in the PC's memory, moved there by Windows, for {:.0} s: {} of the \
         priority of the render targets and the pool, {} of the textures' and the driver's, {} of what may go first; {} MB on \
         the card of a budget of {}, {} asked for; what is read there every frame comes over the bus (LEONIDA_CARD_DEMOTED)",
        mb(g.all()),
        lasted.as_secs_f64(),
        mb(high + most),
        mb(normal),
        mb(least + low),
        mb(g.used),
        mb(g.budget),
        mb(g.asked)
    )
}

/// Beside the layer's other lines on memory (`crate::hostmem::second`).
pub(crate) fn second() {
    if !on() {
        return;
    }
    static SAID: Mutex<Said> = Mutex::new(Said { since: None });
    // SAFETY: a plain query of the live device.
    let Some(g) = crate::host::host_if_initialized().and_then(|h| now(unsafe { h.device.GetAdapterLuid() })) else { return };
    if let Some(lasted) = worth(&mut SAID.lock().unwrap_or_else(|e| e.into_inner()), g.all(), Instant::now()) {
        tracing::info!("{}{}", text(&g, lasted), born_text(BORN.each_ref().map(|n| n.load(Relaxed))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_said_when_it_begins_moves_lasts_and_ends() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut said = Said { since: None };
        let mb = |n: u64| n << 20;
        assert_eq!(worth(&mut said, 0, at(0)), None);
        assert_eq!(worth(&mut said, mb(31), at(5)), None, "too little");
        assert_eq!(worth(&mut said, mb(804), at(10)), Some(Duration::ZERO));
        assert_eq!(worth(&mut said, mb(800), at(15)), None);
        assert_eq!(worth(&mut said, mb(512), at(20)), Some(Duration::from_secs(10)));
        assert_eq!(worth(&mut said, mb(512), at(75)), None);
        assert_eq!(worth(&mut said, mb(512), at(80)), Some(Duration::from_secs(70)));
        assert_eq!(worth(&mut said, 0, at(82)), Some(Duration::from_secs(72)));
        assert_eq!(worth(&mut said, 0, at(90)), None);
    }

    #[test]
    fn the_line_names_what_was_moved_by_what_it_is() {
        let g = Group { budget: 7040 << 20, asked: 6416 << 20, used: 5917 << 20, demoted: [0, 1 << 20, 2 << 20, 512 << 20, 0] };
        let line = text(&g, Duration::from_secs(70));
        for part in ["515 MB of this process's are in the PC's memory", "for 70 s", "512 of the priority", "2 of the textures'", "1 of what", "5917 MB on"] {
            assert!(line.contains(part), "{part}: {line}");
        }
        let back = Group { demoted: [0; 5], ..g };
        assert!(text(&back, Duration::from_secs(12)).contains("on the card again, 5917 MB of a budget of 7040, after 12 s"));
    }

    #[test]
    fn a_heap_is_off_the_card_where_the_kernel_put_all_of_it_there() {
        let mb = |n: u64| n << 20;
        let group = |used, normal| Group { budget: mb(7180), asked: mb(used + normal), used: mb(used), demoted: [0, 0, mb(normal), 0, 0] };
        let before = group(6511, 0);
        assert!(off_the_card(&before, &group(6511, 32), mb(32)), "it went there");
        assert!(!off_the_card(&before, &group(6543, 0), mb(32)), "it is on the card");
        assert!(!off_the_card(&before, &group(6367, 176), mb(32)), "it is on the card, in the place of one of 176 MB");
        assert!(!off_the_card(&before, &before, 0));
    }

    #[test]
    fn the_line_has_the_heaps_that_never_were_on_the_card() {
        assert_eq!(born_text([0; 3]), "");
        let text = born_text([5, 160 << 20, 4]);
        assert!(text.starts_with("; since the start 5 heaps of the layer's, 160 MB,") && text.contains(" 4 of them with"), "{text}");
    }

    /// The structure is the kernel's: a heap made here is counted.
    #[test]
    #[ignore = "requires a D3D12 device"]
    fn the_kernel_counts_a_heap_of_ours() {
        use windows::Win32::Graphics::Direct3D12::*;
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain creations on the default adapter.
        let (before, heap, after) = unsafe {
            D3D12CreateDevice(None, windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
            let device = device.unwrap();
            let before = now(device.GetAdapterLuid()).expect("the kernel's figures");
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: 64 << 20,
                Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                ..Default::default()
            };
            let mut heap: Option<ID3D12Heap> = None;
            device.CreateHeap(&desc, &mut heap).unwrap();
            (before, heap, now(device.GetAdapterLuid()).unwrap())
        };
        assert!(before.budget > 0);
        assert!(after.asked >= before.asked + (64 << 20), "{before:?} {after:?}");
        drop(heap);
    }
}
