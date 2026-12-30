//! Ray tracing's savings of CPU time, each behind a switch of its own, on by default but
//! `LEONIDA_RT_FAST_READ` (`0` turns one off):
//!
//! - `LEONIDA_RT_PREBUILD_MEMO` ([`prebuild_known`], [`prebuild_asked`]): the device's
//!   prebuild sizes of a structure, kept by the shape of its inputs (level, flags, counts,
//!   formats, stride, which addresses are present: no address itself, D3D12's prebuild reads
//!   none), and given again for the same shape without asking the driver. The title asks for
//!   the sizes of the same shapes again and again, at its prebuilds and at each build the layer
//!   sizes ([`super::size_job`]); each ask is a call into the driver.
//! - `LEONIDA_RT_ONE_READ` ([`window`], [`windowed`]): a structure's 24-byte inputs
//!   ([`super::header`]) and a geometry's 56-byte description ([`super::describe`]) read from
//!   title memory in one read each, their fields taken from those bytes, instead of a read a
//!   field. A call's build descriptions are read the same way ([`super::Records`]).
//!
//! Adapted from a GPL-3.0 port (see docs/credits.md).

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::*;

// ---- LEONIDA_RT_PREBUILD_MEMO ----

/// The shape of `inputs` (bottom level: its `geometries`) into `k`, the key of its sizes: no
/// address enters it, only whether each is present, so a structure built anew elsewhere keeps
/// its key. False (no key, the device asked) for inputs other than an array of descriptions
/// or of triangles.
fn key_into(
    k: &mut Vec<u64>,
    inputs: &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS,
    geometries: &[D3D12_RAYTRACING_GEOMETRY_DESC],
) -> bool {
    k.clear();
    if inputs.DescsLayout != D3D12_ELEMENTS_LAYOUT_ARRAY {
        return false;
    }
    let present = |a: u64| u64::from(a != 0);
    let head = (u64::from(inputs.Type.0 as u32) << 32) | u64::from(inputs.Flags.0 as u32);
    if inputs.Type == D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL {
        // SAFETY: a top level's inputs are its instance descriptions' address.
        let instances = unsafe { inputs.Anonymous.InstanceDescs };
        k.extend([head, (u64::from(inputs.NumDescs) << 1) | present(instances)]);
        return true;
    }
    if geometries.len() != inputs.NumDescs as usize {
        return false;
    }
    k.reserve(2 + 4 * geometries.len());
    k.push(head);
    k.push(u64::from(inputs.NumDescs) << 1);
    for g in geometries {
        if g.Type != D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES {
            k.clear();
            return false;
        }
        // SAFETY: a description of triangles (checked above).
        let t = unsafe { g.Anonymous.Triangles };
        k.push(
            (u64::from(g.Flags.0 as u32) << 32)
                | (present(t.Transform3x4) << 2)
                | (present(t.IndexBuffer) << 1)
                | present(t.VertexBuffer.StartAddress),
        );
        k.push((u64::from(t.IndexFormat.0 as u32) << 32) | u64::from(t.VertexFormat.0 as u32));
        k.push((u64::from(t.IndexCount) << 32) | u64::from(t.VertexCount));
        k.push(t.VertexBuffer.StrideInBytes);
    }
    true
}

/// The keys' hash: their words mixed one by one.
#[derive(Default)]
struct Words(u64);

impl Hasher for Words {
    fn write(&mut self, bytes: &[u8]) {
        for c in bytes.chunks(8) {
            let mut w = [0u8; 8];
            w[..c.len()].copy_from_slice(c);
            self.write_u64(u64::from_le_bytes(w));
        }
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }

    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// A shape kept: its key, its sizes (result, scratch, update scratch), and whether it was
/// asked for since the hand last passed.
struct Slot {
    key: Arc<[u64]>,
    answer: [u64; 3],
    asked: bool,
}

/// The shapes kept, at most `most`: when full, a new one takes the slot of the first the
/// hand finds not asked for since it last passed (a clock).
struct Memo {
    index: HashMap<Arc<[u64]>, usize, BuildHasherDefault<Words>>,
    slots: Vec<Slot>,
    hand: usize,
    most: usize,
}

/// The most shapes kept.
const MEMO_MOST: usize = 1 << 17;

impl Memo {
    fn new(most: usize) -> Memo {
        Memo { index: HashMap::default(), slots: Vec::new(), hand: 0, most: most.max(1) }
    }

    fn get(&mut self, key: &[u64]) -> Option<[u64; 3]> {
        let &i = self.index.get(key)?;
        let slot = &mut self.slots[i];
        slot.asked = true;
        Some(slot.answer)
    }

    /// Keeps `answer` for `key`; true when it took the slot of another shape. No size for the
    /// structure is no answer to keep: the device is asked again.
    fn put(&mut self, key: &[u64], answer: [u64; 3]) -> bool {
        if answer[0] == 0 {
            return false;
        }
        if let Some(&i) = self.index.get(key) {
            self.slots[i].answer = answer;
            return false;
        }
        let key: Arc<[u64]> = Arc::from(key);
        if self.slots.len() < self.most {
            self.index.insert(key.clone(), self.slots.len());
            self.slots.push(Slot { key, answer, asked: false });
            return false;
        }
        while self.slots[self.hand].asked {
            self.slots[self.hand].asked = false;
            self.hand = (self.hand + 1) % self.slots.len();
        }
        let i = self.hand;
        self.hand = (i + 1) % self.slots.len();
        let old = std::mem::replace(&mut self.slots[i], Slot { key: key.clone(), answer, asked: false });
        self.index.remove(&old.key);
        self.index.insert(key, i);
        true
    }
}

static MEMO: Mutex<Option<Memo>> = Mutex::new(None);
/// Since the start: sizes given from the shapes kept, asked of the device, shapes put out.
static MEMO_COUNTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// Whether the device's answer to the prebuild being made is to be kept ([`prebuild_asked`]).
#[derive(Clone, Copy)]
enum Pending {
    Nothing,
    Keep,
}

thread_local! {
    static KEY: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
    static PENDING: std::cell::Cell<Pending> = const { std::cell::Cell::new(Pending::Nothing) };
}

fn info_words(info: &D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO) -> [u64; 3] {
    [info.ResultDataMaxSizeInBytes, info.ScratchDataSizeInBytes, info.UpdateScratchDataSizeInBytes]
}

fn words_info(w: [u64; 3]) -> D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO {
    D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO {
        ResultDataMaxSizeInBytes: w[0],
        ScratchDataSizeInBytes: w[1],
        UpdateScratchDataSizeInBytes: w[2],
    }
}

/// With `LEONIDA_RT_PREBUILD_MEMO`: the sizes kept for the shape of `inputs` into `info`, true;
/// false when none are kept (the device is asked, then [`prebuild_asked`] keeps its answer) or
/// the switch is off.
pub(super) fn prebuild_known(
    inputs: &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS,
    geometries: &[D3D12_RAYTRACING_GEOMETRY_DESC],
    info: &mut D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO,
) -> bool {
    if !crate::perf_flags::rt_prebuild_memo() {
        return false;
    }
    let (known, pending) = KEY.with(|k| {
        let mut k = k.borrow_mut();
        if !key_into(&mut k, inputs, geometries) {
            return (None, Pending::Nothing);
        }
        match MEMO.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|m| m.get(&k)) {
            Some(known) => (Some(known), Pending::Nothing),
            None => (None, Pending::Keep),
        }
    });
    PENDING.with(|p| p.set(pending));
    let Some(known) = known else {
        return false;
    };
    MEMO_COUNTS[0].fetch_add(1, Ordering::Relaxed);
    *info = words_info(known);
    true
}

/// With `LEONIDA_RT_PREBUILD_MEMO`: keeps the device's answer `info` to the prebuild that
/// [`prebuild_known`] found no sizes for, on this thread.
pub(super) fn prebuild_asked(info: &D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO) {
    if !crate::perf_flags::rt_prebuild_memo() {
        return;
    }
    if !matches!(PENDING.with(|p| p.replace(Pending::Nothing)), Pending::Keep) {
        return;
    }
    let misses = MEMO_COUNTS[1].fetch_add(1, Ordering::Relaxed) + 1;
    let evicted = KEY.with(|k| {
        MEMO.lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert_with(|| Memo::new(MEMO_MOST))
            .put(&k.borrow(), info_words(info))
    });
    if evicted && MEMO_COUNTS[2].fetch_add(1, Ordering::Relaxed) == 0 {
        tracing::info!(
            shapes = MEMO_MOST,
            answered = MEMO_COUNTS[0].load(Ordering::Relaxed),
            asked = misses,
            "host ray tracing: the prebuild sizes kept are at their most shapes; a new one takes the place of one \
             not asked for since the hand last passed (LEONIDA_RT_PREBUILD_MEMO)"
        );
    }
}

/// [`MEMO_COUNTS`] when [`line`] last said them, and when (ms).
static SAID: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static SAID_MS: AtomicU64 = AtomicU64::new(0);

/// An INFO line in every build, from the periodic line (`crate::host`), with
/// `LEONIDA_RT_PREBUILD_MEMO` only: the prebuild sizes given from the shapes kept and asked of
/// the device, since the start. At most once a minute, and only when one of them moved.
pub(crate) fn line() {
    if !crate::perf_flags::rt_prebuild_memo() {
        return;
    }
    let now = MEMO_COUNTS.each_ref().map(|c| c.load(Ordering::Relaxed));
    let moved = SAID.iter().zip(now).any(|(s, n)| s.load(Ordering::Relaxed) != n);
    let ms = crate::host::now_ms();
    if !super::refusals_due(moved, SAID_MS.load(Ordering::Relaxed), ms) {
        return;
    }
    SAID_MS.store(ms.max(1), Ordering::Relaxed);
    for (s, n) in SAID.iter().zip(now) {
        s.store(n, Ordering::Relaxed);
    }
    let kept = MEMO.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map_or(0, |m| m.slots.len());
    tracing::info!(
        from_the_shapes_kept = now[0],
        asked_of_the_device = now[1],
        shapes_kept = kept,
        shapes_put_out = now[2],
        "host ray tracing, since the start: prebuild sizes given from those kept by the inputs' shape, asked of \
         the device (LEONIDA_RT_PREBUILD_MEMO)"
    );
}

// ---- LEONIDA_RT_ONE_READ ----

/// The most bytes a window holds.
const WINDOW_MOST: usize = 64;

/// Bytes of title memory read at `at` in one read, that reads inside them are taken from.
#[derive(Clone, Copy)]
struct Window {
    at: u64,
    len: usize,
    bytes: [u8; WINDOW_MOST],
}

thread_local! {
    static WINDOW: std::cell::Cell<Option<Window>> = const { std::cell::Cell::new(None) };
}

/// A window opened by [`window`]: the one before it is back when it drops.
pub(super) struct Opened {
    restore: Option<Option<Window>>,
}

impl Drop for Opened {
    fn drop(&mut self) {
        if let Some(before) = self.restore {
            WINDOW.with(|w| w.set(before));
        }
    }
}

/// With `LEONIDA_RT_ONE_READ`: reads the `len` bytes at `at` ([`super::read_bytes`]), which
/// this thread's reads inside them take ([`windowed`]) until the returned guard drops. No
/// window when the switch is off, `len` is more than a window holds, or the bytes could not
/// be read (each read then reads alone).
pub(super) fn window(at: u64, len: usize) -> Opened {
    if !crate::perf_flags::rt_one_read() || at < 0x1_0000 || len > WINDOW_MOST {
        return Opened { restore: None };
    }
    let before = WINDOW.with(|w| w.get());
    let mut bytes = [0u8; WINDOW_MOST];
    let now = super::read_bytes(at, &mut bytes[..len]).then_some(Window { at, len, bytes });
    WINDOW.with(|w| w.set(now));
    Opened { restore: Some(before) }
}

/// With `LEONIDA_RT_ONE_READ`: the `T` at `at` from this thread's open window, when it holds
/// all of its bytes.
#[inline]
pub(super) fn windowed<T: Copy + Default>(at: u64) -> Option<T> {
    if !crate::perf_flags::rt_one_read() {
        return None;
    }
    let w = WINDOW.with(|w| w.get())?;
    from_window(&w, at)
}

fn from_window<T: Copy + Default>(w: &Window, at: u64) -> Option<T> {
    let off = usize::try_from(at.checked_sub(w.at)?).ok()?;
    let n = size_of::<T>();
    if off.checked_add(n)? > w.len {
        return None;
    }
    let mut v = T::default();
    // SAFETY: `v` is plain data of `n` bytes, and `off + n <= w.len <= WINDOW_MOST`.
    unsafe { std::ptr::copy_nonoverlapping(w.bytes.as_ptr().add(off), (&raw mut v).cast::<u8>(), n) };
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn triangles(vb: u64, ib: u64, tf: u64, vertices: u32, indices: u32) -> D3D12_RAYTRACING_GEOMETRY_DESC {
        D3D12_RAYTRACING_GEOMETRY_DESC {
            Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
            Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE,
            Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
                Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                    Transform3x4: tf,
                    IndexFormat: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT,
                    VertexFormat: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32G32B32_FLOAT,
                    IndexCount: indices,
                    VertexCount: vertices,
                    IndexBuffer: ib,
                    VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE { StartAddress: vb, StrideInBytes: 12 },
                },
            },
        }
    }

    fn bottom(g: &[D3D12_RAYTRACING_GEOMETRY_DESC], flags: i32) -> D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
        D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
            Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
            Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(flags),
            NumDescs: g.len() as u32,
            DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
            Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: g.as_ptr() },
        }
    }

    fn top(count: u32, instances: u64, flags: i32) -> D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
        D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
            Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL,
            Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(flags),
            NumDescs: count,
            DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
            Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { InstanceDescs: instances },
        }
    }

    #[test]
    fn a_shapes_key_ignores_the_addresses_and_keeps_what_sizes_it() {
        let (mut ka, mut kb, mut kc) = (Vec::new(), Vec::new(), Vec::new());
        let a = [triangles(0x1000, 0x2000, 0, 30, 90)];
        let b = [triangles(0x9000_0000, 0x7000, 0, 30, 90)];
        let c = [triangles(0x1000, 0, 0, 30, 90)];
        assert!(key_into(&mut ka, &bottom(&a, 2), &a));
        assert!(key_into(&mut kb, &bottom(&b, 2), &b));
        assert!(key_into(&mut kc, &bottom(&c, 2), &c));
        assert_eq!(ka, kb, "only where the buffers are differs");
        assert_ne!(ka, kc, "an index buffer present or not");
        let mut k = Vec::new();
        for other in [
            [triangles(0x1000, 0x2000, 0x3000, 30, 90)],
            [triangles(0x1000, 0x2000, 0, 31, 90)],
            [triangles(0x1000, 0x2000, 0, 30, 93)],
        ] {
            assert!(key_into(&mut k, &bottom(&other, 2), &other));
            assert_ne!(k, ka, "a transform, the vertices or the indices");
        }
        assert!(key_into(&mut k, &bottom(&a, 4), &a));
        assert_ne!(k, ka, "the flags");
        let two = [a[0], a[0]];
        assert!(key_into(&mut k, &bottom(&two, 2), &two));
        assert_ne!(k, ka, "the geometries");
    }

    #[test]
    fn a_top_levels_key_is_its_count_flags_and_instances_present() {
        let (mut ka, mut kb) = (Vec::new(), Vec::new());
        assert!(key_into(&mut ka, &top(12, 0x1000, 0), &[]));
        assert!(key_into(&mut kb, &top(12, 0x8000, 0), &[]));
        assert_eq!(ka, kb);
        for other in [top(13, 0x1000, 0), top(12, 0, 0), top(12, 0x1000, 2)] {
            assert!(key_into(&mut kb, &other, &[]));
            assert_ne!(ka, kb);
        }
        let mut k = Vec::new();
        let a = [triangles(0x1000, 0x2000, 0, 30, 90)];
        assert!(key_into(&mut k, &top(1, 0x1000, 0), &[]));
        let top_key = k.clone();
        assert!(key_into(&mut k, &bottom(&a, 0), &a));
        assert_ne!(k, top_key, "a top level is not a bottom level");
    }

    #[test]
    fn inputs_it_does_not_key_are_left_to_the_device() {
        let mut k = vec![7];
        let a = [triangles(0x1000, 0x2000, 0, 30, 90)];
        let mut pointers = bottom(&a, 0);
        pointers.DescsLayout = D3D12_ELEMENTS_LAYOUT_ARRAY_OF_POINTERS;
        assert!(!key_into(&mut k, &pointers, &a));
        assert!(k.is_empty());
        let mut fewer = bottom(&a, 0);
        fewer.NumDescs = 2;
        assert!(!key_into(&mut k, &fewer, &a));
        let mut boxes = a;
        boxes[0].Type = D3D12_RAYTRACING_GEOMETRY_TYPE_PROCEDURAL_PRIMITIVE_AABBS;
        assert!(!key_into(&mut k, &bottom(&boxes, 0), &boxes));
        assert!(k.is_empty());
    }

    #[test]
    fn the_memo_puts_out_shapes_not_asked_for_first_and_keeps_its_index_whole() {
        let mut m = Memo::new(3);
        assert!(!m.put(&[1], [10, 11, 12]));
        assert!(!m.put(&[2], [20, 21, 22]));
        assert!(!m.put(&[3], [30, 31, 32]));
        assert!(!m.put(&[2], [25, 26, 27]));
        assert_eq!(m.get(&[2]), Some([25, 26, 27]));
        assert_eq!(m.get(&[1]), Some([10, 11, 12]));
        assert!(m.put(&[4], [40, 41, 42]));
        assert_eq!(m.get(&[3]), None);
        assert_eq!(m.get(&[1]), Some([10, 11, 12]));
        assert_eq!(m.get(&[2]), Some([25, 26, 27]));
        assert_eq!(m.get(&[4]), Some([40, 41, 42]));
        assert!(!m.put(&[5], [0, 256, 0]), "a failed question");
        assert_eq!(m.get(&[5]), None);
        for n in 5..200u64 {
            m.put(&[n, n], [n; 3]);
            assert_eq!(m.get(&[n, n]), Some([n; 3]));
            assert_eq!(m.slots.len(), 3);
            assert_eq!(m.index.len(), 3);
            for (i, slot) in m.slots.iter().enumerate() {
                assert_eq!(m.index.get(&slot.key[..]), Some(&i));
            }
        }
        assert_eq!(MEMO_MOST, 131_072);
    }

    #[test]
    fn sizes_go_through_the_words_and_back() {
        let info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO {
            ResultDataMaxSizeInBytes: 1,
            ScratchDataSizeInBytes: 2,
            UpdateScratchDataSizeInBytes: 3,
        };
        assert_eq!(info_words(&info), [1, 2, 3]);
        assert_eq!(info_words(&words_info([4, 5, 6])), [4, 5, 6]);
    }

    #[test]
    fn a_window_gives_exactly_the_bytes_it_holds() {
        let mut bytes = [0u8; WINDOW_MOST];
        bytes[0..4].copy_from_slice(&0x1234_5678u32.to_le_bytes());
        bytes[16..24].copy_from_slice(&0xdead_beef_cafe_babeu64.to_le_bytes());
        let w = Window { at: 0x10_0000, len: 24, bytes };
        assert_eq!(from_window::<u32>(&w, 0x10_0000), Some(0x1234_5678));
        assert_eq!(from_window::<u64>(&w, 0x10_0010), Some(0xdead_beef_cafe_babe));
        assert_eq!(from_window::<u32>(&w, 0x10_0014), Some(0xdead_beef));
        assert_eq!(from_window::<u32>(&w, 0x10_0016), None, "past its end");
        assert_eq!(from_window::<u32>(&w, 0x0f_fffc), None, "before its start");
        assert_eq!(from_window::<[u32; 6]>(&w, 0x10_0000).map(|v| v[0]), Some(0x1234_5678));
        assert_eq!(from_window::<[u32; 7]>(&w, 0x10_0000), None);
    }
}
