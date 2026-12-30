//! Calls of every make-up through [`super::record_jobs`]: with top levels and without, with passes of ours for their inputs and without. The counts of instances with
//! nothing in them ([`super::tells`]) are told by the calls that looked some up and by no other, and no barrier names a state their buffer is not in: only the debug
//! layer would say so, and a device may do anything then.

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::{offset_of, transmute};

use super::nothing::{POINT, triangle};
use super::*;

/// What a list was asked for: whether programs have written the counts on it since it began (it begins with the buffer in its common state), whether a copy may
/// read them now, what barriers said that is not so, and which root view is where.
#[derive(Default)]
struct Books {
    counts: [u64; 2],
    written: bool,
    read: bool,
    bound: [u64; 16],
    wrong: Vec<String>,
}

thread_local! {
    static BOOKS: RefCell<Books> = RefCell::default();
}

type Table = ID3D12GraphicsCommandList_Vtbl;
/// More than any list's table has.
const LONG: usize = 192;
const BARRIER: usize = offset_of!(Table, ResourceBarrier) / 8;
const ROOT: usize = offset_of!(Table, SetComputeRootSignature) / 8;
const VIEW: usize = offset_of!(Table, SetComputeRootUnorderedAccessView) / 8;
const DISPATCH: usize = offset_of!(Table, Dispatch) / 8;
/// Direct3D's own functions.
static OWN: OnceLock<[usize; LONG]> = OnceLock::new();

fn own(entry: usize) -> usize {
    OWN.get().expect("a watched list")[entry]
}

// SAFETY (each of them): Direct3D's own function out of the same place of its table, with what it was called with.
unsafe extern "system" fn barrier(list: *mut c_void, many: u32, all: *const D3D12_RESOURCE_BARRIER) {
    type Own = unsafe extern "system" fn(*mut c_void, u32, *const D3D12_RESOURCE_BARRIER);
    BOOKS.with_borrow_mut(|b| {
        // SAFETY: so many barriers, each of the kind it says.
        for t in unsafe { std::slice::from_raw_parts(all, many as usize) }.iter().filter(|one| one.Type == D3D12_RESOURCE_BARRIER_TYPE_TRANSITION).map(|one| unsafe { &one.Anonymous.Transition }) {
            // SAFETY: a pointer nobody lets go of.
            if t.pResource.as_ref().is_none_or(|r| unsafe { r.GetGPUVirtualAddress() } != b.counts[0]) {
                continue;
            }
            let is = if b.read { D3D12_RESOURCE_STATE_COPY_SOURCE } else if b.written { D3D12_RESOURCE_STATE_UNORDERED_ACCESS } else { D3D12_RESOURCE_STATE_COMMON };
            if t.StateBefore != is {
                b.wrong.push(format!("{:?} for {is:?}", t.StateBefore));
            }
            (b.written, b.read) = (t.StateAfter == D3D12_RESOURCE_STATE_UNORDERED_ACCESS, t.StateAfter == D3D12_RESOURCE_STATE_COPY_SOURCE);
        }
    });
    unsafe { transmute::<usize, Own>(own(BARRIER))(list, many, all) }
}
unsafe extern "system" fn root(list: *mut c_void, signature: *mut c_void) {
    // (With another root signature nothing is bound any more.)
    BOOKS.with_borrow_mut(|b| b.bound = [0; 16]);
    unsafe { transmute::<usize, unsafe extern "system" fn(*mut c_void, *mut c_void)>(own(ROOT))(list, signature) }
}
unsafe extern "system" fn view(list: *mut c_void, place: u32, at: u64) {
    BOOKS.with_borrow_mut(|b| b.bound[place as usize] = at);
    unsafe { transmute::<usize, unsafe extern "system" fn(*mut c_void, u32, u64)>(own(VIEW))(list, place, at) }
}
unsafe extern "system" fn dispatch(list: *mut c_void, x: u32, y: u32, z: u32) {
    BOOKS.with_borrow_mut(|b| {
        if b.bound.iter().any(|at| (b.counts[0]..b.counts[1]).contains(at)) {
            if b.read {
                b.wrong.push("written while a copy may read it".into());
            }
            b.written = true;
        }
    });
    unsafe { transmute::<usize, unsafe extern "system" fn(*mut c_void, u32, u32, u32)>(own(DISPATCH))(list, x, y, z) }
}

/// Has a new list go by the books.
fn watched(l: &HostList, ready: &Ready) {
    // SAFETY: a live list, which begins with where its table is; that lies among Direct3D's constants, with more behind it. The copy stays.
    unsafe {
        let at = windows::core::Interface::as_raw(l.list.raw()).cast::<usize>();
        let mut table = *OWN.get_or_init(|| std::ptr::read_volatile(*at as *const [usize; LONG]));
        [(BARRIER, barrier as *const () as usize), (ROOT, root as *const () as usize), (VIEW, view as *const () as usize), (DISPATCH, dispatch as *const () as usize)].into_iter().for_each(|(entry, ours)| table[entry] = ours);
        *at = Box::leak(Box::new(table)).as_ptr() as usize;
    }
    BOOKS.set(Books { counts: [ready.misses_gpu, ready.misses_gpu + SEEN], ..Books::default() });
}

#[test]
#[ignore = "requires D3D12 with ray tracing (device test)"]
fn every_call_leaves_the_counts_as_it_should() {
    const TITLE: u64 = 0x12_0000_0000;
    let _one = crate::cardwrite::tests::one_device_test();
    let host = host().expect("a D3D12 host");
    let ready = READY.get_or_init(make_ready).as_ref().expect("host ray tracing");
    let (input, data) = host.shared_buffer(crate::hostmem::Pool::RayTracing, 1 << 16).expect("a buffer");
    // SAFETY: a plain question.
    let gpu = unsafe { input.GetGPUVirtualAddress() };
    // SAFETY: places in the buffer's mapping, written while no list runs.
    let put = |at: usize, words: &[u32]| unsafe { std::ptr::copy_nonoverlapping(words.as_ptr(), data.add(at).cast::<u32>(), words.len()) };
    put(0, &POINT.map(f32::to_bits));
    // Two triangles packed in one block, corners 0 to 2 each; six quantised positions, all noughts, behind their head. (What comes of them is of no matter here.)
    put(0x100, &[1, 2, 0, 0, 0, 0, 0, 1 << 7 | 2 << 14, 1 << 7 | 2 << 14, 1 << 16, 2]);
    put(0x200, &[0; 20]);
    let mut dest = TITLE;
    // f: a plain bottom level; d: one whose indices are decoded; p: one whose positions are; t, e: a top level with three instances of nothing, and with none.
    let mut job = |kind: char| {
        dest += 0x1_0000;
        let mut geometry = triangle(gpu);
        // SAFETY: a geometry of triangles.
        let t = unsafe { &mut geometry.Anonymous.Triangles };
        (t.IndexFormat, t.IndexCount) = if kind == 'd' { (DXGI_FORMAT_R16_UINT, 6) } else { (t.IndexFormat, 0) };
        let (top, count) = (matches!(kind, 't' | 'e'), match kind { 't' => 3, 'e' => 0, _ => 1 });
        let mut job = Job {
            dest,
            top,
            flags: 4,
            count,
            geometries: if top { vec![] } else { vec![geometry] },
            decodes: if kind == 'd' { vec![(0, (gpu + 0x100, 0), 2, false, 44)] } else { vec![] },
            positions: if kind == 'p' { vec![(0, (gpu + 0x200, 0), 3, 8, 16)] } else { vec![] },
            transforms: vec![],
            instances: (kind == 't').then_some((gpu + 0x400, 0)),
            array: None,
            info: Default::default(),
            block: None,
            span: None,
            capacity: 0,
            scratch: None,
            posts: vec![],
            #[cfg(feature = "diagnostics")]
            described: vec![],
            #[cfg(feature = "diagnostics")]
            sources: vec![],
        };
        size_job(ready, &mut job);
        job
    };
    // (Two the title gave none, one of a structure the layer does not have.)
    put(0x400, &[[0; 46].as_slice(), &[0x1234_5600, 0x12]].concat());
    let told = || {
        let words = ready.seen.as_ref().expect("memory for the counts").0;
        // SAFETY: four words that stay.
        [0, 1, 2, 3].map(|n| unsafe { (*words.add(n)).load(Ordering::Relaxed) })
    };
    // (Behind a comma: another call on the same list.)
    for call in ["f", "d", "p", "dp", "e", "de", "t", "td", "dt", "pt", "ft", "et", "tt", "dtp", "t,t", "t,d", "d,t", "dt,p,tt"] {
        let before = told();
        let l = host.new_list().expect("a list");
        watched(&l, ready);
        for one in call.split(',') {
            record_jobs(ready, &l, one.chars().map(&mut job).collect(), false);
        }
        l.close();
        host.execute(&[&l]);
        crate::host::settle_for_fence();
        let (now, looked) = (told(), call.matches('t').count() as u32);
        assert_eq!(BOOKS.take().wrong, Vec::<String>::new(), "{call}: states a barrier names");
        assert_eq!([0, 1, 2, 3].map(|n| now[n].wrapping_sub(before[n])), [looked, 2 * looked, 0, 3 * looked], "{call}: told of the counts");
    }
}
