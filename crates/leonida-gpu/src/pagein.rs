//! Read-only committed title textures made resident by the paging queue
//! (`LEONIDA_ASYNC_RESIDENT`, off by default), not on the thread that makes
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
//!   so all it is sent after that wait comes after it);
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
    D3D12_RESIDENCY_FLAG_NONE, ID3D12CommandQueue, ID3D12Device, ID3D12Device3, ID3D12Fence, ID3D12Pageable,
    ID3D12Resource,
};
use windows::core::Interface;

/// A fence of ours and the last value the paging queue was asked to signal.
struct Fence {
    fence: ID3D12Fence,
    value: u64,
}

/// A texture whose residency is pending: its fence's value, and the
/// queues (by address) already told to wait for it.
struct Pending {
    texture: ID3D12Resource,
    fence: Fence,
    waited: Vec<usize>,
}

struct Paging {
    /// Fences whose last value came, for the next textures (one per texture
    /// pending: the paging queue need not signal them in order).
    free: Vec<Fence>,
    pending: Vec<Pending>,
}

static PAGING: Mutex<Paging> = Mutex::new(Paging { free: Vec::new(), pending: Vec::new() });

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
/// that is refused: the caller lets it go and makes it resident.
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
    let mut p = paging();
    if let Err(e) = asked {
        p.free.push(fence);
        drop(p);
        COUNTS[1].fetch_add(1, Ordering::Relaxed);
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            tracing::info!(error = %e, "async residency: EnqueueMakeResident refused: that texture made resident at its creation (said once; counted)");
        }
        return false;
    }
    fence.value = value;
    p.pending.push(Pending { texture: texture.clone(), fence, waited: Vec::new() });
    PENDING.store(p.pending.len() as u64, Ordering::Release);
    COUNTS[0].fetch_add(1, Ordering::Relaxed);
    true
}

/// Takes out the entries whose fence came, their fences back to the free
/// ones; their textures into `done`, let go by the caller out of the lock.
fn prune(p: &mut Paging, done: &mut Vec<ID3D12Resource>) {
    let mut i = 0;
    while i < p.pending.len() {
        let e = &p.pending[i];
        // SAFETY: a plain query (`u64::MAX` once the device is removed).
        if unsafe { e.fence.fence.GetCompletedValue() } >= e.fence.value {
            let e = p.pending.swap_remove(i);
            done.push(e.texture);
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
/// one.
pub(crate) fn gate(queue: &ID3D12CommandQueue) {
    if PENDING.load(Ordering::Acquire) == 0 {
        return;
    }
    let start = std::time::Instant::now();
    let mut done = Vec::new();
    let key = queue.as_raw() as usize;
    let mut fallback = Vec::new();
    {
        let mut p = paging();
        prune(&mut p, &mut done);
        for e in &mut p.pending {
            if e.waited.contains(&key) {
                continue;
            }
            // SAFETY: our queue and a fence of ours.
            match unsafe { queue.Wait(&e.fence.fence, e.fence.value) } {
                Ok(()) => {
                    e.waited.push(key);
                    COUNTS[3].fetch_add(1, Ordering::Relaxed);
                }
                Err(err) => {
                    // No list may run that can read memory still paged in:
                    // this thread waits instead.
                    fallback.push((e.fence.fence.clone(), e.fence.value));
                    static SAID: AtomicBool = AtomicBool::new(false);
                    if !SAID.swap(true, Ordering::Relaxed) {
                        tracing::warn!(error = %err, "async residency: a queue could not be told to wait for a texture's residency: waited here (said once)");
                    }
                }
            }
        }
    }
    for (fence, value) in fallback {
        wait_for(&fence, value);
    }
    drop(done);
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
    let key = texture.as_raw() as usize;
    let wait = {
        let mut p = paging();
        prune(&mut p, &mut done);
        p.pending
            .iter()
            .find(|e| e.texture.as_raw() as usize == key)
            .map(|e| (e.fence.fence.clone(), e.fence.value))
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
mod tests {
    use super::*;

    /// With nothing pending, a view or a submission takes no lock and
    /// waits for nothing; without the switch no texture is made not
    /// resident.
    #[test]
    fn nothing_pending_nothing_waits() {
        assert_eq!(PENDING.load(Ordering::Acquire), 0);
        assert!(paging().pending.is_empty());
        if std::env::var_os("LEONIDA_ASYNC_RESIDENT").is_none() {
            assert!(!crate::perf_flags::async_resident());
        }
    }

    /// On a device: a texture made not resident and enqueued is pending
    /// until the paging queue's fence comes; a queue gated for it is told
    /// to wait once, a view settles it, and the entry is then let go, its
    /// fence kept for the next.
    #[test]
    #[ignore = "requires a D3D12 device"]
    fn an_enqueued_texture_is_waited_for_once_per_queue() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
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
            let mut texture: Option<ID3D12Resource> = None;
            device
                .CreateCommittedResource(
                    &heap,
                    D3D12_HEAP_FLAG_CREATE_NOT_RESIDENT,
                    &desc,
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut texture,
                )
                .expect("texture");
            let texture = texture.expect("texture");
            assert!(enqueue(&device, &texture));
            let queue: ID3D12CommandQueue =
                device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).expect("queue");
            let before = counts()[3];
            gate(&queue);
            gate(&queue);
            // Waited at most once for it (none if it was resident already).
            assert!(counts()[3] - before <= 1);
            settle(&texture);
            let mut done = Vec::new();
            prune(&mut paging(), &mut done);
            assert!(paging().pending.iter().all(|e| e.texture.as_raw() != texture.as_raw()));
            assert!(!paging().free.is_empty());
        }
    }
}
