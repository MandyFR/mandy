//! Host command queues, made and let go of one at a time.
//!
//! NVIDIA's driver loses the device where one thread makes a queue while another lets go of one
//! (RTX 3090, driver 621.40): two threads that did nothing else lost it three times of three,
//! after 19 to 718 queues, and never with one lock around both. Of the layer's own queues all but
//! two stay for the run; those two ask the card about long dispatches and go again, on a thread
//! beside whatever else the start makes (`crate::indirect`). So whoever needs a queue makes a
//! [`Queue`]: the last who has it lets go of it under the lock too, wherever that is. Test
//! `every_queue_is_one_of_these` finds any other in the sources. A frame makes none and so waits
//! for nothing here.
//!
//! Not seen from here: the queues that DXGI, Streamline and Intel's frame generation make for
//! themselves with a swap chain. One of ours that a swap chain is made on is held by that too, and
//! goes with the last of the two; those are the graphics queue and the presents' own, which stay.

use std::mem::ManuallyDrop;
use std::ops::Deref;
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::{IUnknown, Interface};

/// Held while a queue is made or let go of.
static ONE: Mutex<()> = Mutex::new(());

fn alone<T>(f: impl FnOnce() -> T) -> T {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    f()
}

/// A host command queue; its last clone lets go of it, alone.
#[derive(Clone)]
pub(crate) struct Queue(Arc<Held>);

struct Held(ManuallyDrop<ID3D12CommandQueue>);

impl Queue {
    pub(crate) fn new(
        device: &ID3D12Device,
        desc: &D3D12_COMMAND_QUEUE_DESC,
    ) -> windows::core::Result<Queue> {
        // SAFETY: a plain creation; the description lives for the call.
        let queue = alone(|| unsafe { device.CreateCommandQueue(desc) })?;
        Ok(Queue(Arc::new(Held(ManuallyDrop::new(queue)))))
    }

    /// One of a kind, with nothing else asked for.
    pub(crate) fn of_kind(
        device: &ID3D12Device,
        kind: D3D12_COMMAND_LIST_TYPE,
    ) -> windows::core::Result<Queue> {
        Queue::new(
            device,
            &D3D12_COMMAND_QUEUE_DESC {
                Type: kind,
                ..Default::default()
            },
        )
    }
}

impl Deref for Queue {
    type Target = ID3D12CommandQueue;

    fn deref(&self) -> &ID3D12CommandQueue {
        &self.0.0
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: once, and no clone is left; the reference is given back by hand for the count
        // that comes with it.
        let left = alone(|| unsafe {
            let queue = IUnknown::from(ManuallyDrop::take(&mut self.0));
            let release = queue.vtable().Release;
            release(queue.into_raw())
        });
        if left > 0 {
            outlived(left);
        }
    }
}

/// Somebody else lets go of it, beside whatever is done here: a library it was handed to, or a
/// reference taken past [`Queue`], which no test may have.
#[cold]
fn outlived(left: u32) {
    if cfg!(test) && !std::thread::panicking() {
        panic!("a queue is not gone with the last of ours: {left} still have it");
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        tracing::info!(
            left,
            "host queues: one of ours is not gone with us (said once)"
        )
    });
}

#[cfg(test)]
mod tests {
    use std::ffi::c_void;
    use std::sync::TryLockError;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
    use std::time::{Duration, Instant};

    use windows::core::{GUID, HRESULT, IUnknown_Vtbl};

    use super::*;

    #[test]
    fn only_one_thing_is_done_at_a_time() {
        let (now, most) = (&AtomicU32::new(0), &AtomicU32::new(0));
        std::thread::scope(|s| {
            for _ in 0..6 {
                s.spawn(move || {
                    for _ in 0..4 {
                        alone(|| {
                            most.fetch_max(now.fetch_add(1, SeqCst) + 1, SeqCst);
                            std::thread::sleep(Duration::from_millis(1));
                            now.fetch_sub(1, SeqCst);
                        });
                    }
                });
            }
        });
        assert_eq!(most.load(SeqCst), 1);
    }

    /// The software adapter's device.
    fn software() -> ID3D12Device {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows::Win32::Graphics::Dxgi::*;
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain creations.
        unsafe {
            let factory: IDXGIFactory4 =
                CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).expect("a factory");
            let adapter: IDXGIAdapter = factory.EnumWarpAdapter().expect("the software adapter");
            D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).expect("a device");
        }
        device.expect("a device")
    }

    /// Lies with a queue as its private data, and is let go of as the queue goes.
    #[repr(C)]
    struct Witness {
        _table: *const IUnknown_Vtbl,
        had: AtomicU32,
        /// Whether the lock was held then.
        saw: Mutex<Option<bool>>,
    }

    impl Witness {
        const TABLE: &IUnknown_Vtbl = &IUnknown_Vtbl {
            QueryInterface: Witness::asked,
            AddRef: Witness::taken,
            Release: Witness::gone,
        };

        unsafe extern "system" fn asked(
            this: *mut c_void,
            _: *const GUID,
            into: *mut *mut c_void,
        ) -> HRESULT {
            // SAFETY (here and below): Direct3D's calls on what the test gave it, which lives as
            // long as the program.
            unsafe {
                Witness::taken(this);
                *into = this;
            }
            HRESULT(0)
        }

        unsafe extern "system" fn taken(this: *mut c_void) -> u32 {
            unsafe { &*this.cast::<Witness>() }.had.fetch_add(1, SeqCst) + 1
        }

        unsafe extern "system" fn gone(this: *mut c_void) -> u32 {
            let own = unsafe { &*this.cast::<Witness>() };
            let left = own.had.fetch_sub(1, SeqCst) - 1;
            if left == 0 {
                let held = matches!(ONE.try_lock(), Err(TryLockError::WouldBlock));
                *own.saw.lock().unwrap() = Some(held);
            }
            left
        }
    }

    /// Not only what is ours of it goes under the lock: Direct3D's own object does. (A dozen
    /// times: another test may be the one that has the lock.)
    #[test]
    fn the_lock_is_held_as_the_queue_itself_goes() {
        let _one = crate::cardwrite::tests::one_device_test();
        let device = software();
        for _ in 0..12 {
            let queue = Queue::of_kind(&device, D3D12_COMMAND_LIST_TYPE_COPY).expect("a queue");
            let witness: &Witness = Box::leak(Box::new(Witness {
                _table: Witness::TABLE,
                had: AtomicU32::new(1),
                saw: Mutex::new(None),
            }));
            let name = GUID::from_u128(0x6b1f_0c52_9d0e_4c1b_8a55_31e0_7a42_9f10);
            // SAFETY: an object as Direct3D takes it, with one reference, which goes at the end
            // of this.
            unsafe {
                let own = IUnknown::from_raw(std::ptr::from_ref(witness).cast_mut().cast());
                queue
                    .SetPrivateDataInterface(&name, &own)
                    .expect("it lies there");
            }
            let saw = || *witness.saw.lock().unwrap();
            assert_eq!(
                (witness.had.load(SeqCst), saw()),
                (1, None),
                "the queue has it"
            );
            drop(queue);
            assert_eq!(
                saw(),
                Some(true),
                "whether the lock was held as the queue went"
            );
        }
    }

    /// Somebody kept Direct3D's own object: the end of the last `Queue` is not the queue's, and
    /// that shows.
    #[test]
    fn a_queue_that_somebody_keeps_is_noticed() {
        let _one = crate::cardwrite::tests::one_device_test();
        let queue = Queue::of_kind(&software(), D3D12_COMMAND_LIST_TYPE_COPY).expect("a queue");
        let kept: ID3D12CommandQueue = (*queue).clone();
        let went = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(queue)));
        alone(|| drop(kept));
        let why = went.expect_err("nobody noticed");
        let why = why.downcast_ref::<String>().expect("its words");
        assert!(why.contains("1 still have it"), "{why}");
    }

    /// A queue is made only when no other goes, and goes only when no other is made: its last
    /// clone waits for that, the ones before do not.
    #[test]
    fn a_queue_is_made_and_goes_alone() {
        let _one = crate::cardwrite::tests::one_device_test();
        let device = &software();
        let queue = Queue::of_kind(device, D3D12_COMMAND_LIST_TYPE_COPY).expect("a queue");
        let other = queue.clone();
        let [first, last, made] = &[const { AtomicBool::new(false) }; 3];
        let now = || [first, last, made].map(|done| done.load(SeqCst));
        std::thread::scope(|s| {
            let busy = ONE.lock().unwrap_or_else(|e| e.into_inner());
            s.spawn(move || {
                drop(other);
                first.store(true, SeqCst);
                drop(queue);
                last.store(true, SeqCst);
            });
            s.spawn(move || {
                let _queue = Queue::of_kind(device, D3D12_COMMAND_LIST_TYPE_COPY).expect("a queue");
                made.store(true, SeqCst);
            });
            let until = Instant::now() + Duration::from_secs(20);
            while !first.load(SeqCst) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(1));
            }
            // (What does not wait is done by then.)
            std::thread::sleep(Duration::from_millis(50));
            let early = now();
            drop(busy);
            assert_eq!(
                early,
                [true, false, false],
                "the first clone, the last, another queue"
            );
        });
        assert_eq!(now(), [true; 3]);
    }

    /// What is wrong with a line of code outside this file: it makes a queue, or it has one of
    /// Direct3D's own that is not only lent to it (its end would not be under the lock).
    fn wrong(code: &str) -> Option<&'static str> {
        const NAME: &str = "ID3D12CommandQueue";
        if code.contains("CreateCommandQueue") {
            return Some("makes a queue");
        }
        if code.trim_start().starts_with("use ") && !code.contains("ID3D12CommandQueue as ") {
            return None;
        }
        code.match_indices(NAME)
            .any(|(at, _)| {
                // The path before it, then what makes it a loan: `&`, `&mut ` or `&'a `.
                let path = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
                let before = code[..at].trim_end_matches(path).trim_end();
                let life = before.rsplit_once("&'").map(|(_, life)| life);
                !(before.ends_with('&')
                    || before.ends_with("&mut")
                    || life.is_some_and(|l| l.chars().all(|c| c.is_alphanumeric() || c == '_')))
            })
            .then_some("has a queue that is no `Queue`")
    }

    #[test]
    fn a_line_that_makes_or_has_a_queue_is_seen() {
        for line in [
            "let queue: ID3D12CommandQueue = device.CreateCommandQueue(&desc)?;",
            "    .CreateCommandQueue::<ID3D12CommandQueue>(&desc)",
            "let queue = ID3D12Device::CreateCommandQueue(&device, &desc)?;",
            "let queue = call!(device, CreateCommandQueue, &desc)?;",
            "use windows::Win32::Graphics::Direct3D12::ID3D12CommandQueue as Raw;",
            "    queue: ID3D12CommandQueue,",
            "    queues: [ID3D12CommandQueue; 2],",
            "    queue: windows::Win32::Graphics::Direct3D12::ID3D12CommandQueue,",
            "type Done = Vec<(ID3D12Resource, Vec<ID3D12CommandQueue>)>;",
            "fn send<'a>(list: &'a List, queue: ID3D12CommandQueue) {",
        ] {
            assert!(wrong(line).is_some(), "{line}");
        }
        for line in [
            "fn send(queue: &ID3D12CommandQueue) {",
            "    f: impl FnOnce(&windows::Win32::Graphics::Direct3D12::ID3D12CommandQueue) -> R,",
            "fn made() -> Option<&'static ID3D12CommandQueue> {",
            "use windows::Win32::Graphics::Direct3D12::{ID3D12CommandQueue, ID3D12Device};",
            "    queue: Queue,",
        ] {
            assert_eq!(wrong(line), None, "{line}");
        }
    }

    /// Outside this file no code but the tests' makes a queue or has one that is no [`Queue`]. (A
    /// reference taken from one that is only lent, with no word of its type, is not seen here but
    /// where it outlives the `Queue`: [`Held`]'s end.)
    #[test]
    fn every_queue_is_one_of_these() {
        let (mut here, mut found) = (0, Vec::new());
        for (path, _, code, outside) in &crate::pagein::tests::outside_tests() {
            for &i in outside {
                let Some(why) = wrong(&code[i]) else { continue };
                if path.ends_with("queues/one.rs") {
                    here += 1;
                } else {
                    found.push(format!(
                        "{}:{} {why}: {}",
                        path.display(),
                        i + 1,
                        code[i].trim()
                    ));
                }
            }
        }
        assert!(
            here >= 2,
            "{here} lines of this file: the scan no longer sees them"
        );
        assert!(found.is_empty(), "outside queues/one.rs: {found:#?}");
    }
}
