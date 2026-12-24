//! A streamed texture's Direct3D 12 texture taken again by the next one of the same description
//! (`LEONIDA_TEX_REUSE`, off).
//!
//! In a fast drive the title changes the levels of thousands of textures a second, and each change is a host texture of
//! its own (`crate::mips`): 19,000 placed in five seconds, 31 microseconds each in the allocator and the driver, and as
//! many destroyed (Core Ultra 7 155H, RTX 4070 Laptop). Their descriptions are few: of 1,143,854 times a run asked how
//! much memory one takes, 1,630 were of a description not asked before.
//!
//! With the switch on, a texture nothing shows any more, and that no submission still running may read, waits here for
//! up to [`KEPT_MS`]: the next texture of the same title description takes it, in the state it lies in, and is filled
//! by its own copies before anything shows it, as one just made is (a piece of a heap placed anew holds what lay there
//! before too). Not taken, it is destroyed as before.
//!
//! **What waits**: textures of [`MOST_ONE`] bytes at most in their resting state, the shader-read one
//! (`crate::texevents::Hosted`), up to the switch's megabytes together ([`DEFAULT_MB`]), the oldest going first. They
//! are pieces taken of the streamed textures' heaps, which the card's budget counts as before. One the compaction moved,
//! or dropped from a heap it empties, never waits: it would hold the heap it was taken out of.
//!
//! **When**: a texture comes here from where it was let go before ([`Leaving`], what `crate::host::retire` drops once
//! the submissions of its time have finished). That was not always its end: a slot of a view heap and a list being
//! recorded hold references of their own on what they show. So one is taken only once the reference it waits with is
//! the last (`crate::host::references`), which is when it would have been destroyed.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::host::FastMap;

/// The megabytes of textures that wait, where the switch does not say.
const DEFAULT_MB: u64 = 32;
/// The most the switch can say.
const MOST_MB: u64 = 512;
/// The largest texture that waits. What a texture costs to make does not go by its size, and the small ones are most of
/// them.
const MOST_ONE: u64 = 256 << 10;
/// How many of a description's are looked at for one that nothing else holds.
const LOOKED_AT: usize = 8;
/// How long a texture waits.
const KEPT_MS: u64 = 1500;
/// How often those that waited too long are looked for.
const LOOK_MS: u64 = 250;
/// How often the line is said, at most.
const LINE_MS: u64 = 5000;

/// The title's description a texture is made from, its filler words left out (`crate::resource::placed_desc_key`): it
/// says all of what is made.
type Key = [u32; 14];

/// The bytes that may wait: what `LEONIDA_TEX_REUSE` says, 0 with it off. Read once.
fn limit() -> u64 {
    #[cfg(test)]
    if let Some(on) = tests::FORCED.get() {
        return u64::from(on) * (DEFAULT_MB << 20);
    }
    static LIMIT: OnceLock<u64> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        let mb = limit_mb(std::env::var("LEONIDA_TEX_REUSE").ok().as_deref());
        if mb != 0 {
            tracing::info!(
                mb,
                "streamed textures: a texture nothing shows any more waits for the next one of its description \
                 (LEONIDA_TEX_REUSE)"
            );
        }
        mb << 20
    })
}

/// `LEONIDA_TEX_REUSE`: off unless a switch word turns it on ([`DEFAULT_MB`]) or a number of megabytes from 2 is given.
fn limit_mb(value: Option<&str>) -> u64 {
    match value.map(str::trim).and_then(|v| v.parse::<u64>().ok()) {
        Some(mb @ 2..) => mb.min(MOST_MB),
        Some(one) => one * DEFAULT_MB,
        None => u64::from(leonida_core::switch::value_on("LEONIDA_TEX_REUSE", value.map(std::ffi::OsStr::new))) * DEFAULT_MB,
    }
}

/// Whether textures wait here at all.
#[inline]
pub(crate) fn on() -> bool {
    limit() != 0
}

/// What waits, by description; the oldest of all goes first. `T` is a texture.
struct Waiting<T> {
    /// By their number, in the order they came.
    all: BTreeMap<u64, One<T>>,
    /// Of a description, the numbers of those that wait, oldest first.
    of: FastMap<Key, VecDeque<u64>>,
    bytes: u64,
    next: u64,
}

struct One<T> {
    key: Key,
    texture: T,
    bytes: u64,
    since_ms: u64,
}

impl<T> Waiting<T> {
    fn new() -> Self {
        Self { all: BTreeMap::new(), of: FastMap::default(), bytes: 0, next: 0 }
    }

    /// The oldest of `key`'s that is `free`, of the [`LOOKED_AT`] oldest; whether there were any at all where none is.
    fn take(&mut self, key: &Key, free: impl Fn(&T) -> bool) -> Result<(T, u64), bool> {
        let of = self.of.get_mut(key).ok_or(false)?;
        let all = &self.all;
        let at = of.iter().take(LOOKED_AT).position(|number| all.get(number).is_some_and(|one| free(&one.texture))).ok_or(true)?;
        let number = of.remove(at).ok_or(true)?;
        if of.is_empty() {
            self.of.remove(key);
        }
        let one = self.all.remove(&number).ok_or(true)?;
        self.bytes -= one.bytes;
        Ok((one.texture, one.bytes))
    }

    /// `texture` of `key` waits from `now_ms` on; those that go for it, with it where it alone is past `limit`.
    fn give(&mut self, key: Key, texture: T, bytes: u64, now_ms: u64, limit: u64) -> Vec<T> {
        let number = self.next;
        self.next += 1;
        self.all.insert(number, One { key, texture, bytes, since_ms: now_ms });
        self.of.entry(key).or_default().push_back(number);
        self.bytes += bytes;
        let mut gone = Vec::new();
        while self.bytes > limit {
            gone.extend(self.pop_oldest());
        }
        gone
    }

    /// Those that came before `before_ms`.
    fn older_than(&mut self, before_ms: u64) -> Vec<T> {
        let mut gone = Vec::new();
        while self.all.first_key_value().is_some_and(|(_, one)| one.since_ms < before_ms) {
            gone.extend(self.pop_oldest());
        }
        gone
    }

    fn pop_oldest(&mut self) -> Option<T> {
        let (number, one) = self.all.pop_first()?;
        self.bytes -= one.bytes;
        if let Some(of) = self.of.get_mut(&one.key) {
            // The oldest of all is the oldest of its description.
            debug_assert_eq!(of.front(), Some(&number));
            of.pop_front();
            if of.is_empty() {
                self.of.remove(&one.key);
            }
        }
        Some(one.texture)
    }
}

/// A texture that waits: D3D12 resources are free-threaded.
struct Texture(ID3D12Resource);
// SAFETY: as above.
unsafe impl Send for Texture {}

static WAITING: Mutex<Option<Waiting<Texture>>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Waiting<Texture>) -> R) -> R {
    f(WAITING.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Waiting::new))
}

/// Since the last line: textures taken again; those made for want of one that waited; those too large to wait; those
/// that waited and were let go; the nanoseconds the makes and the destructions took; and of those made, the ones for
/// which some waited that a slot or a list still held.
static COUNTS: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];
const AGAIN: usize = 0;
const MADE: usize = 1;
const LARGE: usize = 2;
const UNUSED: usize = 3;
const MAKING_NS: usize = 4;
const UNMAKING_NS: usize = 5;
const HELD: usize = 6;

/// A texture of the title's description `title` that waited, with its bytes: in the shader-read state, holding what it
/// last held.
pub(crate) fn take(title: &Key) -> Option<(ID3D12Resource, u64)> {
    // (With one reference, ours, nothing else can take another.)
    match with(|w| w.take(&crate::resource::placed_desc_key(title), |texture| crate::host::references(&texture.0) == 1)) {
        Ok((texture, bytes)) => {
            COUNTS[AGAIN].fetch_add(1, Relaxed);
            Some((texture.0, bytes))
        }
        Err(held) => {
            COUNTS[HELD].fetch_add(u64::from(held), Relaxed);
            None
        }
    }
}

/// None waited: one was made in `took`.
pub(crate) fn made(took: Duration) {
    COUNTS[MADE].fetch_add(1, Relaxed);
    COUNTS[MAKING_NS].fetch_add(took.as_nanos() as u64, Relaxed);
}

/// A texture in the shader-read state on its way here, for `crate::host::retire`: it waits from when this is dropped.
pub(crate) struct Leaving {
    key: Key,
    texture: Option<Texture>,
    bytes: u64,
    limit: u64,
}

/// `texture` of the title's description `title` and of `bytes`, to wait here once nothing on the card may read it; back
/// where it is too large to.
pub(crate) fn leaving(title: &Key, texture: ID3D12Resource, bytes: u64) -> Result<Leaving, ID3D12Resource> {
    if bytes > MOST_ONE {
        COUNTS[LARGE].fetch_add(1, Relaxed);
        return Err(texture);
    }
    Ok(Leaving { key: crate::resource::placed_desc_key(title), texture: Some(Texture(texture)), bytes, limit: limit() })
}

impl Drop for Leaving {
    fn drop(&mut self) {
        let Some(texture) = self.texture.take() else { return };
        let gone = with(|w| w.give(self.key, texture, self.bytes, crate::host::now_ms(), self.limit));
        destroy(gone);
    }
}

/// Lets `gone` go, with no lock held.
fn destroy(gone: Vec<Texture>) {
    if gone.is_empty() {
        return;
    }
    COUNTS[UNUSED].fetch_add(gone.len() as u64, Relaxed);
    let started = Instant::now();
    drop(gone);
    COUNTS[UNMAKING_NS].fetch_add(started.elapsed().as_nanos() as u64, Relaxed);
}

/// Once a submission: those that waited too long go, and every [`LINE_MS`] the line is said.
pub(crate) fn submission() {
    if !on() {
        return;
    }
    static LOOKED: AtomicU64 = AtomicU64::new(0);
    static SAID: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::now_ms();
    let due = |at: &AtomicU64, every: u64| {
        let last = at.load(Relaxed);
        (now.saturating_sub(last) >= every && at.compare_exchange(last, now, Relaxed, Relaxed).is_ok()).then_some(now - last)
    };
    if due(&LOOKED, LOOK_MS).is_none() {
        return;
    }
    destroy(with(|w| w.older_than(now.saturating_sub(KEPT_MS))));
    if let Some(past) = due(&SAID, LINE_MS) {
        let counts = COUNTS.each_ref().map(|c| c.swap(0, Relaxed));
        let waiting = with(|w| [w.all.len() as u64, w.bytes]);
        if let Some(line) = line(past, counts, waiting) {
            tracing::info!("{line}");
        }
    }
}

/// The line of a stretch of `past` ms with these [`COUNTS`], `waiting` textures and bytes at its end. None where no
/// texture was made or taken. What was left out is what the makes and destructions of the same stretch took, one by
/// one, times the textures taken again.
fn line(past: u64, counts: [u64; 7], waiting: [u64; 2]) -> Option<String> {
    let [again, made, large, unused, making, unmaking, held] = counts;
    if again + made == 0 {
        return None;
    }
    let one = |ns: u64, n: u64| if n == 0 { 0.0 } else { ns as f64 / n as f64 / 1e3 };
    let (make, unmake) = (one(making, made), one(unmaking, unused));
    Some(format!(
        "streamed textures: taken again (LEONIDA_TEX_REUSE) over {:.1} s: {again} of {} ({:.0} %), about {:.1} ms of the \
         threads' time left out (a make {make:.1} us, a destruction {unmake:.1} us); {held} made while those that waited \
         were still held, {unused} waited for nothing, {large} too large to wait; {} wait now, {:.1} MB",
        past as f64 / 1e3,
        again + made,
        100.0 * again as f64 / (again + made) as f64,
        again as f64 * (make + unmake) / 1e3,
        waiting[0],
        waiting[1] as f64 / f64::from(1 << 20),
    ))
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::core::Interface;

    use super::*;
    use crate::texevents::{Hosted, Maker};

    thread_local! {
        /// The switch for the textures this thread makes and lets go, whatever the environment says.
        pub(super) static FORCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    }

    #[test]
    fn the_switch_is_a_word_or_megabytes() {
        for (value, mb) in [
            (None, 0),
            (Some(""), 0),
            (Some("0"), 0),
            (Some("off"), 0),
            (Some("1"), DEFAULT_MB),
            (Some(" on "), DEFAULT_MB),
            (Some("2"), 2),
            (Some("64"), 64),
            (Some("100000"), MOST_MB),
        ] {
            assert_eq!(limit_mb(value), mb, "{value:?}");
        }
    }

    fn key(width: u32) -> Key {
        let mut key = [0; 14];
        key[4] = width;
        key
    }

    #[test]
    fn the_oldest_of_a_description_that_nothing_holds_is_taken_and_no_other_descriptions() {
        let mut w = Waiting::new();
        for (texture, width) in [(1, 64), (2, 128), (3, 64), (4, 64)] {
            assert!(w.give(key(width), texture, 10, 0, 100).is_empty());
        }
        assert_eq!(w.take(&key(32), |_| true), Err(false));
        assert_eq!(w.take(&key(64), |&t| t == 3), Ok((3, 10)), "1 is held");
        assert_eq!(w.take(&key(64), |_| false), Err(true));
        assert_eq!(w.take(&key(64), |_| true), Ok((1, 10)));
        assert_eq!(w.take(&key(64), |_| true), Ok((4, 10)));
        assert_eq!(w.take(&key(64), |_| true), Err(false));
        assert_eq!((w.all.len(), w.of.len(), w.bytes), (1, 1, 10));
    }

    #[test]
    fn the_oldest_go_past_the_bytes_and_past_the_time() {
        let mut w = Waiting::new();
        for (texture, at) in [(1, 100), (2, 200), (3, 300)] {
            assert!(w.give(key(64), texture, 40, at, 120).is_empty());
        }
        assert_eq!(w.give(key(128), 4, 40, 400, 120), [1]);
        assert_eq!(w.give(key(128), 5, 121, 400, 120), [2, 3, 4, 5], "larger than all that may wait: it goes too");
        assert_eq!((w.all.len(), w.of.len(), w.bytes), (0, 0, 0));
        for (texture, at) in [(6, 100), (7, 200)] {
            w.give(key(64), texture, 40, at, 120);
        }
        assert!(w.older_than(100).is_empty());
        assert_eq!(w.older_than(200), [6]);
        assert_eq!(w.take(&key(64), |_| true), Ok((7, 40)), "one gone is not taken");
        assert_eq!(w.take(&key(64), |_| true), Err(false));
    }

    #[test]
    fn the_line_says_what_was_left_out() {
        assert_eq!(line(5000, [0, 0, 3, 4, 0, 5, 0], [1, 1]), None, "nothing made and nothing taken");
        let line = line(5000, [300, 100, 20, 50, 3_000_000, 500_000, 9], [7, 3 << 19]).unwrap();
        assert!(line.contains("over 5.0 s: 300 of 400 (75 %), about 12.0 ms of the threads' time left out"), "{line}");
        assert!(line.contains("(a make 30.0 us, a destruction 10.0 us); 9 made while those"), "{line}");
        assert!(line.contains("still held, 50 waited for nothing, 20 too large"), "{line}");
        assert!(line.contains("7 wait now, 1.5 MB"), "{line}");
        assert!(super::line(5000, [1, 0, 0, 0, 0, 0, 0], [0, 0]).unwrap().contains("1 of 1 (100 %), about 0.0 ms"));
    }

    /// The description of a 64 by `height` RGBA8 texture of one level: each test here has a height of its own.
    fn title(height: u32) -> Key {
        [3, 0, 0, 0, 64, 0, height, 1 << 16 | 1, 28, 1, 0, 0x109, 0, 0]
    }

    fn hosted(height: u32) -> std::sync::Arc<Hosted> {
        let shape = crate::texevents::handle_shape(&title(height), 0).expect("a console layout");
        Hosted::for_handle(&shape).expect("a texture's description")
    }

    /// Waits until the texture let go is here: a submission of another test's may be running.
    fn arrived(height: u32) {
        let here = || with(|w| w.of.contains_key(&title(height)));
        for _ in 0..1000 {
            if here() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the texture let go never came");
    }

    #[test]
    fn a_texture_nothing_shows_is_the_next_ones_of_its_description() {
        if crate::host::host().is_none() {
            return;
        }
        FORCED.set(Some(true));
        let first = hosted(20);
        let texture = first.texture(Maker::Thread).expect("a texture").clone();
        let made = texture.as_raw();
        assert!(!first.ready() && !first.filled(), "in the copy destination state");
        first.drained();
        drop(first);
        arrived(20);
        // Another description's is one of its own, and so is the next one's while a list or a slot holds the first.
        assert_ne!(hosted(24).texture(Maker::Thread).expect("a texture").as_raw(), made);
        let beside = hosted(20);
        assert_ne!(beside.texture(Maker::Thread).expect("a texture").as_raw(), made);
        assert!(!beside.ready());
        drop(texture);
        let next = hosted(20);
        assert_eq!(next.texture(Maker::Thread).expect("a texture").as_raw(), made);
        assert!(next.ready() && !next.filled(), "in its resting state, with none of its levels yet");
        // Taken once.
        assert_ne!(hosted(20).texture(Maker::Thread).expect("a texture").as_raw(), made);
        // The compaction's go for good, and so does every one with the switch off.
        next.not_again();
        drop(next);
        let off = hosted(20);
        off.texture(Maker::Thread).expect("a texture");
        off.drained();
        FORCED.set(Some(false));
        drop(off);
        std::thread::sleep(Duration::from_millis(50));
        assert!(!with(|w| w.of.contains_key(&title(20))));
    }

    /// On the card: a texture's bytes go up as the mip handles' copies do (`Host::mips_send`: from the state
    /// [`Hosted::ready`] says to the copy's and on to the resting one), it is let go, and the next one of its
    /// description, the same texture, reads back its own bytes.
    #[test]
    fn a_texture_taken_again_holds_its_own_bytes_after_its_copy() {
        let Some(host) = crate::host::host() else { return };
        FORCED.set(Some(true));
        let mut textures = Vec::new();
        for value in [0x11u8, 0xee] {
            let one = hosted(36);
            let texture = one.texture(Maker::Drain).expect("a texture").clone();
            textures.push(texture.as_raw());
            let state = if one.ready() { one.rest() } else { D3D12_RESOURCE_STATE_COPY_DEST };
            assert!(there_and_back(host, &texture, state, one.rest(), value).iter().all(|&b| b == value));
            one.drained();
            drop(one);
            arrived(36);
        }
        assert_eq!(textures[0], textures[1]);
    }

    /// Copies `value` over `texture`, in `state`, leaves it in `rest`, and reads it back.
    fn there_and_back(
        host: &crate::host::Host,
        texture: &ID3D12Resource,
        state: D3D12_RESOURCE_STATES,
        rest: D3D12_RESOURCE_STATES,
        value: u8,
    ) -> Vec<u8> {
        use crate::hostmem::Pool;
        // SAFETY: a list, a fence and buffers of the test's own, all alive until the fence says the list has run; the
        // footprint is the device's for the texture.
        unsafe {
            let (mut footprint, mut bytes) = (D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(), 0u64);
            host.device.GetCopyableFootprints(&texture.GetDesc(), 0, 1, 0, Some(&mut footprint), None, None, Some(&mut bytes));
            let (upload, data) = host.upload_buffer(Pool::Copies, bytes).unwrap();
            data.write_bytes(value, bytes as usize);
            let back = host.read_back_buffer(Pool::Copies, bytes).unwrap();
            let allocator: ID3D12CommandAllocator = host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList =
                host.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            let at = |resource: &ID3D12Resource, buffer: bool| D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(resource),
                Type: if buffer { D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT } else { D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX },
                Anonymous: if buffer {
                    D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint }
                } else {
                    D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 }
                },
            };
            let to = |from, to| {
                if from != to {
                    list.ResourceBarrier(&[crate::host::transition(texture, from, to)]);
                }
            };
            to(state, D3D12_RESOURCE_STATE_COPY_DEST);
            list.CopyTextureRegion(&at(texture, false), 0, 0, 0, &at(&upload, true), None);
            to(D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
            list.CopyTextureRegion(&at(&back, true), 0, 0, 0, &at(texture, false), None);
            to(D3D12_RESOURCE_STATE_COPY_SOURCE, rest);
            list.Close().unwrap();
            let fence: ID3D12Fence = host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            crate::host::sendprep::test_graphics(|queue| {
                queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
                queue.Signal(&fence, 1).unwrap();
            });
            let deadline = Instant::now() + Duration::from_secs(20);
            while fence.GetCompletedValue() < 1 {
                assert!(Instant::now() < deadline, "the copies never ran");
                std::thread::sleep(Duration::from_millis(1));
            }
            let mut mapped = std::ptr::null_mut();
            back.Map(0, None, Some(&mut mapped)).unwrap();
            let (width, height) = (64 * 4, footprint.Footprint.Height as usize);
            let rows = (0..height).flat_map(|y| {
                std::slice::from_raw_parts(mapped.cast::<u8>().add(y * footprint.Footprint.RowPitch as usize), width).to_vec()
            });
            let read: Vec<u8> = rows.collect();
            back.Unmap(0, None);
            read
        }
    }

    #[test]
    #[ignore = "micro-bench on the card"]
    fn what_a_placed_texture_costs() {
        let host = crate::host::host().expect("a device");
        use windows::Win32::Graphics::Dxgi::Common::*;
        let desc = |side: u64, mips: u16| D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: side,
            Height: side as u32,
            DepthOrArraySize: 1,
            MipLevels: mips,
            Format: DXGI_FORMAT_BC7_UNORM_SRGB,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        for (side, mips) in [(64u64, 7u16), (128, 8), (256, 9), (512, 10)] {
            // Some stay, as in the game: the heaps are there already.
            let make = |n: usize| -> Vec<ID3D12Resource> {
                (0..n)
                    .map(|_| crate::texheap::texture(host, &desc(side, mips), D3D12_RESOURCE_STATE_COPY_DEST).expect("a texture").0)
                    .collect()
            };
            let stay = make(500);
            let (mut making, mut unmaking) = (Duration::ZERO, Duration::ZERO);
            for _ in 0..20 {
                let at = Instant::now();
                let some = make(200);
                making += at.elapsed();
                let at = Instant::now();
                drop(some);
                unmaking += at.elapsed();
            }
            let us = |d: Duration| d.as_secs_f64() * 1e6 / 4000.0;
            eprintln!("{side}x{side}: made in {:.1} us, destroyed in {:.1} us", us(making), us(unmaking));
            drop(stay);
        }
    }
}
