//! Read-only committed title textures made resident by the paging queue
//! (`LEONIDA_ASYNC_RESIDENT`, on by default), not on the thread that makes
//! them. Our `crate::residency` is another thing: the priorities WDDM
//! keeps memory by.
//!
//! A committed texture made resident at its creation waits there, on the
//! title's thread, for its memory to be paged in. Made with
//! `D3D12_HEAP_FLAG_CREATE_NOT_RESIDENT` and handed to
//! `ID3D12Device3::EnqueueMakeResident` ([`enqueue`]) instead, its creation
//! returns at once, and the paging queue signals a fence of ours when the
//! texture is resident. Nothing on the card may touch it before that fence:
//!
//! - every list the host sends could name it: before each
//!   `ExecuteCommandLists`, [`gate`] has the queue wait on the card for the
//!   fences still pending (once per queue and fence: a queue runs in order,
//!   so all it is sent after that wait comes after it); a test of this
//!   module (`every_host_submission_is_gated`) fails on a submission of the
//!   layer's sources with no gate before it;
//! - a view of it written in a slot of a shader-visible heap can be read by
//!   a list already sent (bindless heaps: the title's descriptors are
//!   mirrored into slots its lists in flight index): [`settle`] waits on this
//!   thread for the texture's fence before such a view is written.
//!
//! The texture is handed to the paging queue before it is returned to
//! anyone ([`crate::resource`]'s `host_texture`), so no list or view can
//! name it before it is pending here. Placed textures (`crate::texheap`, the
//! alias pool) follow their heap's residency and are not concerned; nor are
//! targets, depth or unordered textures, which the card writes.
//!
//! What a texture holds is not changed by when it is resident: only where
//! the wait for its memory happens.
//!
//! Adapted from skuza-oss/vodka v0.6.1 (`a3afc7a`, `residency.rs`), itself
//! adapted from work by iPixzl (`a0267cf`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_FENCE_FLAG_NONE, D3D12_HEAP_FLAG_CREATE_NOT_RESIDENT, D3D12_HEAP_FLAG_NONE, D3D12_HEAP_FLAGS,
    D3D12_RESIDENCY_FLAG_NONE, ID3D12Device, ID3D12Device3, ID3D12Fence, ID3D12Pageable,
    ID3D12Resource,
};
use windows::core::Interface;

/// A fence of ours and the last value the paging queue was asked to signal.
struct Fence {
    fence: ID3D12Fence,
    value: u64,
}

/// A texture whose residency is pending: its fence's value, and the
/// queues already told to wait for it.
struct Pending {
    /// Which entry this is, for [`gate`] to find it again after its waits
    /// (put out of the lock).
    id: u64,
    texture: ID3D12Resource,
    fence: Fence,
    /// The queues whose `Wait` for the fence has returned. Each is held
    /// (a reference of ours) as long as the entry is: a queue let go by
    /// the host cannot be freed while its address is here, so another
    /// queue made later at that address is never taken for it. A queue is
    /// known by its `ID3D12CommandQueue` pointer, the interface every
    /// caller of [`gate`] holds; the same queue reached through another
    /// pointer would only be told to wait once more, which is harmless.
    waited: Vec<crate::queues::Queue>,
}

struct Paging {
    /// Fences whose last value came, for the next textures (one per texture
    /// pending: the paging queue need not signal them in order).
    free: Vec<Fence>,
    pending: Vec<Pending>,
    /// The next entry's [`Pending::id`].
    next: u64,
}

static PAGING: Mutex<Paging> = Mutex::new(Paging { free: Vec::new(), pending: Vec::new(), next: 0 });

/// Entries of [`Paging::pending`]: at 0, [`gate`] and [`settle`] return
/// without the lock.
static PENDING: AtomicU64 = AtomicU64::new(0);

/// Textures enqueued, enqueues refused, views that waited, queue waits put.
static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The device's paging interface, with the switch on and where the host
/// has one.
static DEVICE: OnceLock<Option<ID3D12Device3>> = OnceLock::new();

fn paging() -> MutexGuard<'static, Paging> {
    PAGING.lock().unwrap_or_else(|e| e.into_inner())
}

/// The heap flags a read-only committed texture is made with:
/// `CREATE_NOT_RESIDENT` with the switch on and a host that can page in
/// asynchronously; then the caller must [`enqueue`] it before anyone sees
/// it.
pub(crate) fn texture_heap_flags(device: &ID3D12Device) -> D3D12_HEAP_FLAGS {
    let paging = DEVICE.get_or_init(|| {
        if !crate::perf_flags::async_resident() {
            return None;
        }
        device
            .cast::<ID3D12Device3>()
            .inspect_err(|e| tracing::info!(error = %e, "async residency: no ID3D12Device3: textures made resident at their creation"))
            .ok()
    });
    if paging.is_some() { D3D12_HEAP_FLAG_CREATE_NOT_RESIDENT } else { D3D12_HEAP_FLAG_NONE }
}

/// Hands `texture`, made not resident, to the paging queue. `false` when
/// that is refused (no fence could be made, or the paging queue refused
/// it): the caller lets it go and makes it resident, as without the switch,
/// with no second try (`crate::resource`'s `host_texture`).
pub(crate) fn enqueue(device: &ID3D12Device, texture: &ID3D12Resource) -> bool {
    let Some(Some(device3)) = DEVICE.get() else { return false };
    let Ok(pageable) = texture.cast::<ID3D12Pageable>() else { return false };
    // Creation and enqueue go into the driver: out of the lock submissions take.
    let free = paging().free.pop();
    let mut fence = match free {
        Some(fence) => fence,
        // SAFETY: a plain creation.
        None => match unsafe { device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) } {
            Ok(fence) => Fence { fence, value: 0 },
            Err(_) => {
                COUNTS[1].fetch_add(1, Ordering::Relaxed);
                return false;
            }
        },
    };
    let value = fence.value + 1;
    // SAFETY: a live pageable of the device; a fence of ours that only this
    // enqueue signals now.
    let asked = unsafe { device3.EnqueueMakeResident(D3D12_RESIDENCY_FLAG_NONE, &[Some(pageable)], &fence.fence, value) };
    // The value is used up refused or not: should a refused enqueue still
    // signal it later, the next texture's value is past it.
    fence.value = value;
    if let Err(e) = asked {
        paging().free.push(fence);
        COUNTS[1].fetch_add(1, Ordering::Relaxed);
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            tracing::info!(error = %e, "async residency: EnqueueMakeResident refused: that texture made resident at its creation (said once; counted)");
        }
        return false;
    }
    pend(texture.clone(), fence);
    COUNTS[0].fetch_add(1, Ordering::Relaxed);
    true
}

/// `texture` pending until `fence` reaches its value.
fn pend(texture: ID3D12Resource, fence: Fence) {
    let mut p = paging();
    let id = p.next;
    p.next += 1;
    p.pending.push(Pending { id, texture, fence, waited: Vec::new() });
    PENDING.store(p.pending.len() as u64, Ordering::Release);
}

/// What an entry let go held: dropped by the caller out of the lock (a last
/// reference to a texture or a queue goes into the driver).
type Done = Vec<(ID3D12Resource, Vec<crate::queues::Queue>)>;

/// Takes out the entries whose fence came, their fences back to the free
/// ones; what they held into `done`, let go by the caller out of the lock.
fn prune(p: &mut Paging, done: &mut Done) {
    let mut i = 0;
    while i < p.pending.len() {
        let e = &p.pending[i];
        // SAFETY: a plain query (`u64::MAX` once the device is removed).
        if unsafe { e.fence.fence.GetCompletedValue() } >= e.fence.value {
            let e = p.pending.swap_remove(i);
            done.push((e.texture, e.waited));
            p.free.push(e.fence);
        } else {
            i += 1;
        }
    }
    PENDING.store(p.pending.len() as u64, Ordering::Release);
}

/// Before lists are sent to `queue`: the queue waits on the card for every
/// texture still paged in that it was not told to wait for yet. Call it
/// right before `ExecuteCommandLists`, under the queue's lock where it has
/// one (a test, `every_host_submission_is_gated`, holds the host's sources
/// to that).
///
/// The `Wait`s are put out of the paging lock (they go into the driver,
/// and every view and creation takes that lock); an entry is marked waited
/// for by `queue` only once its `Wait` has returned. So a gate of the same
/// queue that finds the mark comes after that `Wait` was put, and lists it
/// sends then run after it; one that does not find it puts a `Wait` of its
/// own (twice for one fence on one queue is harmless).
pub(crate) fn gate(queue: &crate::queues::Queue) {
    if PENDING.load(Ordering::Acquire) == 0 {
        return;
    }
    let start = std::time::Instant::now();
    let mut done = Vec::new();
    let key = queue.as_raw();
    let todo: Vec<(u64, ID3D12Fence, u64)> = {
        let mut p = paging();
        prune(&mut p, &mut done);
        p.pending
            .iter()
            .filter(|e| !e.waited.iter().any(|q| q.as_raw() == key))
            .map(|e| (e.id, e.fence.fence.clone(), e.fence.value))
            .collect()
    };
    drop(done);
    if todo.is_empty() {
        crate::stallcost::add(crate::stallcost::Kind::Gate, start.elapsed());
        return;
    }
    let mut waited = Vec::with_capacity(todo.len());
    for (id, fence, value) in &todo {
        // SAFETY: our queue and a fence of ours.
        match unsafe { queue.Wait(fence, *value) } {
            Ok(()) => {
                waited.push(*id);
                COUNTS[3].fetch_add(1, Ordering::Relaxed);
            }
            Err(err) => {
                // No list may run that can read memory still paged in:
                // this thread waits instead (not marked: the next gate of
                // this queue finds the fence come, or tries again).
                static SAID: AtomicBool = AtomicBool::new(false);
                if !SAID.swap(true, Ordering::Relaxed) {
                    tracing::warn!(error = %err, "async residency: a queue could not be told to wait for a texture's residency: waited here (said once)");
                }
                wait_for(fence, *value);
            }
        }
    }
    if !waited.is_empty() {
        let mut p = paging();
        for e in p.pending.iter_mut().filter(|e| waited.contains(&e.id)) {
            e.waited.push(queue.clone());
        }
    }
    drop(todo);
    crate::stallcost::add(crate::stallcost::Kind::Gate, start.elapsed());
}

/// Before a view of `texture` is written where a list already sent may read
/// it: waits on this thread until the texture is resident, if its residency
/// is still pending.
pub(crate) fn settle(texture: &ID3D12Resource) {
    if PENDING.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut done = Vec::new();
    let key = texture.as_raw();
    let wait = {
        let mut p = paging();
        prune(&mut p, &mut done);
        p.pending.iter().find(|e| e.texture.as_raw() == key).map(|e| (e.fence.fence.clone(), e.fence.value))
    };
    drop(done);
    if let Some((fence, value)) = wait {
        COUNTS[2].fetch_add(1, Ordering::Relaxed);
        let _zone = leonida_tracy::zone!("async residency: a view waits for its texture");
        crate::stallcost::timed(crate::stallcost::Kind::ViewWait, || wait_for(&fence, value));
    }
}

/// Waits on this thread for `fence` to reach `value`.
fn wait_for(fence: &ID3D12Fence, value: u64) {
    // SAFETY: a null event makes the call wait. Where it fails, the value is
    // polled (`u64::MAX` once the device is removed).
    unsafe {
        if fence.SetEventOnCompletion(value, HANDLE::default()).is_err() {
            while fence.GetCompletedValue() < value {
                std::thread::yield_now();
            }
        }
    }
}

/// Textures enqueued, enqueues refused, views that waited, queue waits put
/// (since the start).
pub(crate) fn counts() -> [u64; 4] {
    COUNTS.each_ref().map(|c| c.load(Ordering::Relaxed))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// One test at a time over the process's pending entries.
    fn one() -> MutexGuard<'static, ()> {
        static ONE: Mutex<()> = Mutex::new(());
        ONE.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// With nothing pending, a view or a submission takes no lock and
    /// waits for nothing; the switch is on unless its variable turns it off
    /// (`0`), and with it off no texture is made not resident.
    #[test]
    fn nothing_pending_nothing_waits() {
        let _one = one();
        assert_eq!(PENDING.load(Ordering::Acquire), 0);
        assert!(paging().pending.is_empty());
        let (on, _) = crate::perf_flags::default_on("LEONIDA_ASYNC_RESIDENT");
        assert_eq!(crate::perf_flags::async_resident(), on);
        if std::env::var_os("LEONIDA_ASYNC_RESIDENT").is_none() {
            assert!(crate::perf_flags::async_resident(), "on by default");
        }
    }

    /// A source: its path, its lines, their code, and which lines are outside test code.
    type Source = (std::path::PathBuf, Vec<String>, Vec<String>, Vec<usize>);

    /// The workspace's sources (`src` of each crate and `apps`), test code
    /// aside: an item under a `#[cfg(test)]`-like attribute (to its closing
    /// brace at its indentation), and a module file declared under one, with
    /// the files below it.
    pub(crate) fn outside_tests() -> Vec<Source> {
        use std::path::{Path, PathBuf};
        fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else { return };
            for entry in entries {
                let path = entry.expect("an entry").path();
                if path.is_dir() {
                    sources(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    out.push(path);
                }
            }
        }
        fn test_attribute(line: &str) -> bool {
            let t = line.trim();
            t.starts_with("#[cfg(")
                && t.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == "test")
                && !t.contains("not(test")
                && !t.contains("any(")
        }
        /// Each line's code: comments (`//` to its end, `/* */` across
        /// lines) taken out, string literals kept.
        fn code_lines(lines: &[String]) -> Vec<String> {
            let mut out = Vec::with_capacity(lines.len());
            let mut in_block = false;
            for line in lines {
                let mut code = String::new();
                let mut chars = line.chars().peekable();
                let mut in_string = false;
                while let Some(c) = chars.next() {
                    if in_block {
                        if c == '*' && chars.peek() == Some(&'/') {
                            chars.next();
                            in_block = false;
                        }
                        continue;
                    }
                    if in_string {
                        code.push(c);
                        if c == '\\' {
                            if let Some(n) = chars.next() {
                                code.push(n);
                            }
                        } else if c == '"' {
                            in_string = false;
                        }
                        continue;
                    }
                    match (c, chars.peek()) {
                        // A char literal of a quote starts no string.
                        ('\'', Some('"')) => {
                            code.push(c);
                            code.extend(chars.next());
                        }
                        ('/', Some('/')) => break,
                        ('/', Some('*')) => {
                            chars.next();
                            in_block = true;
                        }
                        ('"', _) => {
                            in_string = true;
                            code.push(c);
                        }
                        _ => code.push(c),
                    }
                }
                out.push(code);
            }
            out
        }
        fn declared_module(line: &str) -> Option<&str> {
            let t = line.trim();
            let t = t.strip_prefix("pub(crate) ").or_else(|| t.strip_prefix("pub ")).unwrap_or(t);
            let name = t.strip_prefix("mod ")?.strip_suffix(';')?.trim();
            name.chars().all(|c| c.is_alphanumeric() || c == '_').then_some(name)
        }
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files = Vec::new();
        for entry in std::fs::read_dir(workspace.join("crates")).expect("the crates") {
            sources(&entry.expect("a crate").path().join("src"), &mut files);
        }
        sources(&workspace.join("apps"), &mut files);
        assert!(files.len() > 10, "the sources were not found");
        // Each file's lines outside test items, and the module paths (a
        // file without `.rs`, or a directory) declared under a test
        // attribute.
        let mut kept: Vec<Source> = Vec::new();
        let mut test_modules: Vec<PathBuf> = Vec::new();
        for path in &files {
            let text = std::fs::read_to_string(path).expect("a source");
            let lines: Vec<String> = text.lines().map(str::to_owned).collect();
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            let module_dir = if matches!(stem, "mod" | "lib" | "main") {
                path.parent().expect("a directory").to_path_buf()
            } else {
                path.with_extension("")
            };
            let mut outside = Vec::new();
            let mut i = 0;
            while i < lines.len() {
                if test_attribute(&lines[i]) {
                    let mut j = i + 1;
                    while j < lines.len() && lines[j].trim_start().starts_with("#[") {
                        j += 1;
                    }
                    if let Some(item) = lines.get(j) {
                        if let Some(name) = declared_module(item) {
                            // (`#[path = "..."]` names a file beside this one.)
                            let named = lines[i..j].iter().find_map(|l| l.trim().strip_prefix("#[path = \"")?.strip_suffix("\"]"));
                            test_modules.push(match named {
                                Some(file) => path.with_file_name(file).with_extension(""),
                                None => module_dir.join(name),
                            });
                            i = j + 1;
                            continue;
                        }
                        if item.trim_end().ends_with('{') {
                            let indent = item.len() - item.trim_start().len();
                            let mut k = j + 1;
                            while k < lines.len()
                                && !(lines[k].len() - lines[k].trim_start().len() == indent
                                    && lines[k].trim_start().starts_with('}'))
                            {
                                k += 1;
                            }
                            i = k + 1;
                            continue;
                        }
                    }
                }
                outside.push(i);
                i += 1;
            }
            let code = code_lines(&lines);
            kept.push((path.clone(), lines, code, outside));
        }
        kept.retain(|(path, ..)| {
            !test_modules.iter().any(|m| *path == m.with_extension("rs") || path.starts_with(m))
        });
        kept
    }

    /// Every `ExecuteCommandLists` of the sources ([`outside_tests`]) has its queue gated first:
    /// `crate::pagein::gate(` in the code (not a comment) of one of the
    /// eight lines of code before it. A submission without it would let a
    /// list read a texture whose memory is still paged in with
    /// `LEONIDA_ASYNC_RESIDENT` on (a page fault, or a removed device). A
    /// site that sends no list able to name a title texture says so in a
    /// comment among those lines with `pagein: not gated:` and why. The 15
    /// submissions of `crate::host` at least must be found: a scan that sees
    /// fewer is broken.
    #[test]
    fn every_host_submission_is_gated() {
        let mut sites = 0;
        let mut ungated = Vec::new();
        for (path, lines, code, outside) in &outside_tests() {
            for &i in outside {
                if !code[i].contains("ExecuteCommandLists(") {
                    continue;
                }
                sites += 1;
                // The eight lines of code before it (blank and comment-only
                // lines not counted), and the comments among them.
                let mut seen = 0;
                let mut from = i;
                while from > 0 && seen < 8 {
                    from -= 1;
                    if !code[from].trim().is_empty() {
                        seen += 1;
                    }
                }
                let gated = (from..i).any(|j| code[j].contains("crate::pagein::gate("))
                    || (from..i).any(|j| lines[j].contains("pagein: not gated:"));
                if !gated {
                    ungated.push(format!("{}:{}", path.display(), i + 1));
                }
            }
        }
        assert!(sites >= 15, "{sites} submissions found, at least 15 expected: the scan no longer sees them");
        assert!(ungated.is_empty(), "ExecuteCommandLists with no crate::pagein::gate( before it: {ungated:#?}");
    }

    /// On a device: a queue gated for a texture still pending is told to
    /// wait once, not again, and another queue once too; the queue really
    /// waits on the card (a signal sent after the gate does not come before
    /// the texture's fence); a view settles it; the entry is then let go,
    /// its fence kept for the next. Then the same through the paging queue.
    #[test]
    #[ignore = "requires a D3D12 device"]
    fn an_enqueued_texture_is_waited_for_once_per_queue() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
        let _one = one();
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain creation calls; out pointers are ours.
        unsafe {
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).expect("device");
            let device = device.expect("device");
            let Ok(device3) = device.cast::<ID3D12Device3>() else {
                eprintln!("skipped: no ID3D12Device3");
                return;
            };
            let _ = DEVICE.set(Some(device3));
            let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: 256,
                Height: 256,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            };
            let texture = |flags| {
                let mut texture: Option<ID3D12Resource> = None;
                device
                    .CreateCommittedResource(&heap, flags, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut texture)
                    .expect("texture");
                texture.expect("texture")
            };
            let queue = || crate::queues::Queue::of_kind(&device, D3D12_COMMAND_LIST_TYPE_DIRECT).expect("queue");
            let (first, second) = (queue(), queue());

            // A fence of ours the test signals: pending until then, whatever
            // the paging queue's speed.
            let held = texture(D3D12_HEAP_FLAG_NONE);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("fence");
            pend(held.clone(), Fence { fence: fence.clone(), value: 1 });
            let waits = || counts()[3];
            let before = waits();
            gate(&first);
            assert_eq!(waits() - before, 1, "the first gate of a queue waits for the pending texture");
            gate(&first);
            assert_eq!(waits() - before, 1, "a second gate of the same queue does not wait again");
            gate(&second);
            assert_eq!(waits() - before, 2, "another queue is told to wait too");
            // The queue waits on the card: what it is sent after the gate
            // runs after the texture's fence.
            let probe: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("probe");
            first.Signal(&probe, 1).expect("signal");
            std::thread::sleep(std::time::Duration::from_millis(200));
            assert_eq!(probe.GetCompletedValue(), 0, "the queue ran past the gate before the texture was resident");
            fence.Signal(1).expect("signal");
            wait_for(&probe, 1);
            settle(&held);
            let mut done = Vec::new();
            prune(&mut paging(), &mut done);
            drop(done);
            assert!(paging().pending.is_empty());
            assert!(!paging().free.is_empty());

            // Through the paging queue: at most one wait (none once resident).
            let paged = texture(D3D12_HEAP_FLAG_CREATE_NOT_RESIDENT);
            assert!(enqueue(&device, &paged));
            let before = waits();
            gate(&first);
            gate(&first);
            assert!(waits() - before <= 1);
            settle(&paged);
            let mut done = Vec::new();
            prune(&mut paging(), &mut done);
            drop(done);
            assert!(paging().pending.is_empty());
            assert_eq!(PENDING.load(Ordering::Acquire), 0);
        }
    }
}
