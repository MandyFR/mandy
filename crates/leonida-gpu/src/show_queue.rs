//! A queue of their own for the presents of leonida's frame generation (`LEONIDA_FG_SHOW_QUEUE=1`, off by default).
//!
//! A swap chain's presents run in order on the queue it is made on. On the graphics queue a picture that is ready waits
//! there behind every list sent before its present: where the card is the limit that is most of the title's next
//! frame, so the title's own picture reached the screen together with the next generated one, whatever the time of the
//! call (RTX 4070 Laptop, 2560x1440, 2x: calls an even 22.5 ms apart, a third of the pictures less than 4 ms behind
//! the one before). Here the swap chain is made on a second direct queue, which has nothing else to do: a picture is
//! put into the window and presented when its time has come, beside the next frame's rendering.
//!
//! - [`crate::dlssfg`]'s pictures are shown from this queue once the graphics queue has made them, each a step behind
//!   the last one shown ([`due`]), not behind the title's present: that comes before the card has made them.
//! - Only the queue a swap chain is made on may write its buffers: a list of another removes the device
//!   (`DXGI_ERROR_ACCESS_DENIED`). A frame presented as it is (no generation, a menu) is drawn by the graphics queue as
//!   ever, into a texture that stands in for the buffer ([`stand_in`]); this queue waits for it, copies it and presents
//!   ([`present_behind`]).
//! - Not with a swap chain that brings a queue of its own (Streamline's, Intel's).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::{DXGI_PRESENT, IDXGISwapChain3};
use windows::core::{HRESULT, Interface};

use crate::host::transition;

struct ShowQueue {
    queue: ID3D12CommandQueue,
    /// Around every call on the queue and every present: the title's thread and the pacer's.
    calls: Mutex<()>,
    /// Signalled on the graphics queue, waited for on this one ([`present_behind`]).
    behind: ID3D12Fence,
    behind_sent: AtomicU64,
    /// Signalled on this one, for [`idle`].
    ran: ID3D12Fence,
    ran_sent: AtomicU64,
    /// The lists that copy the stand-in, each with the value of `ran` behind its last run.
    copies: Mutex<Vec<(ID3D12CommandAllocator, ID3D12GraphicsCommandList, u64)>>,
    /// What stands in for the buffers, and the buffers' width, height and format.
    stand_in: Mutex<Option<(ID3D12Resource, (u64, u32, i32))>>,
}

static QUEUE: OnceLock<Option<ShowQueue>> = OnceLock::new();

/// The window's swap chain is made on it.
static PRESENTS: AtomicBool = AtomicBool::new(false);

/// `LEONIDA_FG_SHOW_QUEUE=1`.
pub(crate) fn asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| says_on(std::env::var("LEONIDA_FG_SHOW_QUEUE").ok().as_deref()))
}

fn says_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
}

fn queue() -> Option<&'static ShowQueue> {
    QUEUE.get().and_then(Option::as_ref)
}

/// The queue to make a plain swap chain on, where this one is asked for; none: the graphics queue, as ever.
pub(crate) fn for_swap_chain(device: &ID3D12Device) -> Option<&'static ID3D12CommandQueue> {
    if !asked() {
        return None;
    }
    let made = QUEUE.get_or_init(|| match make(device) {
        Ok(made) => Some(made),
        Err(e) => {
            tracing::warn!(error = %e, "frame generation: no queue of its own for the presents (LEONIDA_FG_SHOW_QUEUE); they stay on the graphics queue");
            None
        }
    });
    made.as_ref().map(|s| &s.queue)
}

fn make(device: &ID3D12Device) -> windows::core::Result<ShowQueue> {
    // SAFETY: plain object creation. Above the graphics queue: its short lists are not to wait for the long ones there.
    unsafe {
        Ok(ShowQueue {
            queue: device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                Priority: D3D12_COMMAND_QUEUE_PRIORITY_HIGH.0,
                ..Default::default()
            })?,
            calls: Mutex::new(()),
            behind: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
            behind_sent: AtomicU64::new(0),
            ran: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
            ran_sent: AtomicU64::new(0),
            copies: Mutex::new(Vec::new()),
            stand_in: Mutex::new(None),
        })
    }
}

/// A swap chain was made for the window, on this queue or (`false`) on another.
pub(crate) fn swap_chain_made(here: bool) {
    PRESENTS.store(here, Relaxed);
    if here {
        tracing::info!("frame generation: the window's swap chain presents from a queue of its own (LEONIDA_FG_SHOW_QUEUE)");
    }
}

/// Whether the window's swap chain is on this queue.
#[inline]
pub(crate) fn presents() -> bool {
    PRESENTS.load(Relaxed)
}

/// The texture the graphics queue draws a frame into in place of the swap chain's buffer `back`: one, in the state a
/// buffer rests in, since that queue waits for the copy of it before its next list ([`present_behind`]).
pub(crate) fn stand_in(back: &ID3D12Resource) -> Option<ID3D12Resource> {
    let s = queue()?;
    // SAFETY: a live buffer.
    let mut desc = unsafe { back.GetDesc() };
    let key = (desc.Width, desc.Height, desc.Format.0);
    let mut made = s.stand_in.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((texture, _)) = made.as_ref().filter(|(_, of)| *of == key) {
        return Some(texture.clone());
    }
    if made.is_some() {
        // The copies of the one before have run.
        idle();
    }
    desc.Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    desc.Alignment = 0;
    let texture = crate::dlssfg::texture(&desc, D3D12_RESOURCE_STATE_COMMON)?;
    *made = Some((texture.clone(), key));
    Some(texture)
}

/// A closed list that copies the stand-in into the current buffer of `swap_chain`, to be behind `value`.
fn copy_list(s: &ShowQueue, swap_chain: &IDXGISwapChain3, value: u64) -> windows::core::Result<ID3D12GraphicsCommandList> {
    let from = s.stand_in.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|(texture, _)| texture.clone());
    let from = from.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_UNEXPECTED))?;
    let mut copies = s.copies.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: plain object creation; a list whose last run has finished; live resources in the states they rest in,
    // which they are left in.
    unsafe {
        let finished = s.ran.GetCompletedValue();
        let place = match copies.iter().position(|(_, _, sent)| *sent <= finished) {
            Some(place) => place,
            None => {
                let mut device: Option<ID3D12Device> = None;
                s.queue.GetDevice(&mut device)?;
                let device = device.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_UNEXPECTED))?;
                let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
                list.Close()?;
                copies.push((allocator, list, 0));
                copies.len() - 1
            }
        };
        let (allocator, list, sent) = &mut copies[place];
        let back = swap_chain.GetBuffer::<ID3D12Resource>(swap_chain.GetCurrentBackBufferIndex())?;
        allocator.Reset()?;
        list.Reset(&*allocator, None)?;
        list.ResourceBarrier(&[
            transition(&from, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_SOURCE),
            transition(&back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_DEST),
        ]);
        list.CopyResource(&back, &from);
        list.ResourceBarrier(&[
            transition(&from, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON),
            transition(&back, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PRESENT),
        ]);
        list.Close()?;
        *sent = value;
        Ok(list.clone())
    }
}

/// Presents the frame the graphics queue drew into the stand-in: behind all that queue was sent. `signal` signals a
/// fence on it; `wait` has it wait for one, so that its next list runs behind the copy of the stand-in.
pub(crate) fn present_behind(
    swap_chain: &IDXGISwapChain3,
    interval: u32,
    flags: DXGI_PRESENT,
    signal: impl FnOnce(&ID3D12Fence, u64) -> windows::core::Result<()>,
    wait: impl FnOnce(&ID3D12Fence, u64) -> windows::core::Result<()>,
) -> HRESULT {
    let Some(s) = queue() else { return windows::Win32::Foundation::E_UNEXPECTED };
    let value = s.behind_sent.fetch_add(1, Relaxed) + 1;
    if let Err(e) = signal(&s.behind, value) {
        return e.code();
    }
    let (result, ran) = {
        let _calls = s.calls.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: our queue and fences, and a live swap chain made on that queue.
        unsafe {
            if let Err(e) = s.queue.Wait(&s.behind, value) {
                return e.code();
            }
            let ran = s.ran_sent.fetch_add(1, Relaxed) + 1;
            let list = match copy_list(s, swap_chain, ran).and_then(|list| list.cast()) {
                Ok(list) => list,
                Err(e) => return e.code(),
            };
            crate::pagein::gate(&s.queue);
            s.queue.ExecuteCommandLists(&[Some(list)]);
            let ran = s.queue.Signal(&s.ran, ran).map(|()| ran);
            (swap_chain.Present(interval, flags), ran)
        }
    };
    match ran.and_then(|ran| wait(&s.ran, ran)) {
        Ok(()) => result,
        Err(e) if result.is_ok() => e.code(),
        Err(_) => result,
    }
}

/// Presents a buffer a list of this queue wrote ([`run`]).
pub(crate) fn present(swap_chain: &IDXGISwapChain3, flags: DXGI_PRESENT) -> HRESULT {
    let Some(s) = queue() else { return windows::Win32::Foundation::E_UNEXPECTED };
    let _calls = s.calls.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: a live swap chain made on our queue.
    unsafe { swap_chain.Present(0, flags) }
}

/// Runs `list`, closed, once `made` has reached its value, and signals `fence` with `value` behind it.
pub(crate) fn run(list: &ID3D12GraphicsCommandList, made: (&ID3D12Fence, u64), fence: &ID3D12Fence, value: u64) -> windows::core::Result<()> {
    let s = queue().ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_UNEXPECTED))?;
    let _calls = s.calls.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: a closed list, our queue and the caller's fences.
    unsafe {
        crate::pagein::gate(&s.queue);
        s.queue.Wait(made.0, made.1)?;
        s.queue.ExecuteCommandLists(&[Some(list.cast()?)]);
        s.queue.Signal(fence, value)
    }
}

/// Waits until the queue has run all it was sent, presents included (bounded): before the swap chain's buffers are made
/// again, or it is let go.
pub(crate) fn idle() {
    let Some(s) = queue() else { return };
    let value = {
        let _calls = s.calls.lock().unwrap_or_else(|e| e.into_inner());
        let value = s.ran_sent.fetch_add(1, Relaxed) + 1;
        // SAFETY: our queue and fence.
        if unsafe { s.queue.Signal(&s.ran, value) }.is_err() {
            return;
        }
        value
    };
    let until = Instant::now() + Duration::from_secs(2);
    // SAFETY: our fence (a removed device's reads as done).
    while unsafe { s.ran.GetCompletedValue() } < value {
        if Instant::now() >= until {
            tracing::warn!("frame generation: the presents' queue still runs after 2 s");
            return;
        }
        std::thread::sleep(Duration::from_micros(200));
    }
}

/// How far behind its time a picture may be shown and still count as on time: the next one's is taken from the time,
/// not from the call, so that waits that end late do not add up.
const ON_TIME: Duration = Duration::from_millis(3);

/// When a picture the card has made is shown: `gap` behind the last one (`last`), or now where there is none or that
/// is past. With `more` than one frame's pictures made and waiting the gap is a quarter less, until they are caught up
/// with.
pub(crate) fn due(now: Instant, last: Option<Instant>, gap: Duration, more: bool) -> Instant {
    let gap = if more { gap * 3 / 4 } else { gap };
    last.map_or(now, |last| now.max(last + gap))
}

/// The time the picture due at `due` and shown at `now` counts as shown at.
pub(crate) fn shown_at(due: Instant, now: Instant, last: Option<Instant>, gap: Duration) -> Instant {
    // (`due` is never before the call that asked: lateness is against the last one's step.)
    match last.map(|last| last + gap) {
        Some(time) if now >= time && now - time <= ON_TIME => time,
        _ => now.max(due),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn it_is_off_unless_the_switch_says_on() {
        for v in [None, Some(""), Some("0"), Some("off"), Some("2")] {
            assert!(!says_on(v), "{v:?}");
        }
        for v in ["1", " on ", "TRUE", "yes"] {
            assert!(says_on(Some(v)), "{v}");
        }
    }

    #[test]
    fn a_picture_is_due_a_gap_behind_the_last_one_shown() {
        let t = Instant::now();
        assert_eq!(due(t, None, 20 * MS, false), t);
        assert_eq!(due(t + 5 * MS, Some(t), 20 * MS, false), t + 20 * MS);
        assert_eq!(due(t + 30 * MS, Some(t), 20 * MS, false), t + 30 * MS, "late: at once");
        assert_eq!(due(t + 5 * MS, Some(t), 20 * MS, true), t + 15 * MS, "behind: a quarter less");
    }

    #[test]
    fn a_call_a_little_late_does_not_move_the_next_one() {
        let t = Instant::now();
        assert_eq!(shown_at(t + 20 * MS, t + 21 * MS, Some(t), 20 * MS), t + 20 * MS);
        assert_eq!(shown_at(t + 30 * MS, t + 30 * MS, Some(t), 20 * MS), t + 30 * MS, "late: from now on");
        assert_eq!(shown_at(t + 15 * MS, t + 15 * MS, Some(t), 20 * MS), t + 15 * MS, "early, to catch up");
        assert_eq!(shown_at(t, t, None, 20 * MS), t);
    }

    /// A card always a frame and more behind, each frame made a little early or late: the pictures come out evenly, in
    /// order, two to a frame, and what waits does not grow.
    #[test]
    fn uneven_frames_come_out_evenly() {
        let t = Instant::now();
        let frame = 44.0;
        let off = [0.0, 3.0, -2.0, 5.0, -4.0, 1.0, 4.0, -3.0];
        let made: Vec<f64> = (0..200).map(|i| 50.0 + frame * i as f64 + off[i % off.len()]).collect();
        let at = |ms: f64| t + Duration::from_secs_f64(ms / 1000.0);
        let gap = Duration::from_secs_f64(frame / 2000.0);
        let (mut now, mut last, mut shown, mut most) = (t, None, Vec::new(), 0usize);
        for (i, &made_at) in made.iter().enumerate() {
            for _ in 0..2 {
                now = now.max(at(made_at));
                let waiting = made[i..].iter().filter(|&&m| at(m) <= now).count();
                most = most.max(waiting);
                let time = due(now, last, gap, waiting > 1);
                // The wait ends up to a millisecond late.
                now = time + Duration::from_micros(700);
                last = Some(shown_at(time, now, last, gap));
                shown.push(now);
            }
        }
        assert!(most <= 2, "{most} frames waited");
        let gaps: Vec<f64> = shown.windows(2).skip(40).map(|w| (w[1] - w[0]).as_secs_f64() * 1000.0).collect();
        assert!(gaps.iter().all(|g| (15.0..=29.0).contains(g)), "{gaps:?}");
    }
}
