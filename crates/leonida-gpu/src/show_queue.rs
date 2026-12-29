//! A queue of their own for the presents of leonida's frame generation (`LEONIDA_FG_SHOW_QUEUE`, on with an
//! NVIDIA card or a Radeon of RDNA 2 or later on Windows, off elsewhere, where it has not been tried).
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
//! - Not with a swap chain that brings a queue of its own (Intel's). Streamline's is made on the graphics queue, or with
//!   `LEONIDA_SL_PRESENT_QUEUE=1` (off by default, not yet measured) on this one ([`for_streamline`]): on D3D12 DLSS-G
//!   holds the queue that presents until its work for that present has run, so on the graphics queue each frame's
//!   rendering waited behind the generation of the frame before. Here only this queue is held; the graphics queue draws
//!   into the stand-in and waits for its copy alone, which runs behind the generation of the present before: one frame
//!   of generation runs beside the next frame's rendering. Streamline's swap chain stays where it was made, whatever
//!   generator has the frames ([`at_boundary`]).
//! - Only while a generator of ours is asked for frames ([`wanted`]): a frame that is not generated to costs a copy of
//!   the window and a wait of each queue for the other. Frame generation turned on or off in the menu makes the swap
//!   chain again on the other queue, once it has lasted ([`at_boundary`]).

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::{DXGI_PRESENT, IDXGISwapChain3};
use windows::core::{HRESULT, Interface};

use crate::host::transition;

struct ShowQueue {
    queue: crate::queues::Queue,
    /// Around every call on the queue and every present, from a buffer's index to its present ([`Turn`],
    /// [`present_behind`]): the title's thread and the pacer's.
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

/// The queue the window's swap chain is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum On {
    /// Streamline's or Intel's swap chain, theirs to present, on the graphics queue; or none yet.
    Another,
    Graphics,
    /// This one.
    Own,
    /// Streamline's swap chain on this one ([`for_streamline`]).
    Streamline,
}

static SWAP_CHAIN: AtomicU8 = AtomicU8::new(On::Another as u8);

/// Whether the host's card is one it was measured on here (an NVIDIA card, not under Wine or Proton): the default
/// there. For an AMD card see [`by_default`].
static TRIED: AtomicBool = AtomicBool::new(false);

/// The host's card, said as the host is made, before its first present.
pub(crate) fn card(nvidia: bool) {
    TRIED.store(nvidia && !crate::host::on_wine(), Relaxed);
}

/// `LEONIDA_FG_SHOW_QUEUE`, else whether the card is one it was measured on. Read at the first present.
pub(crate) fn asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let default = by_default(TRIED.load(Relaxed), crate::radeon::on_windows());
        says(std::env::var("LEONIDA_FG_SHOW_QUEUE").ok().as_deref(), default)
    })
}

/// The default: on with an NVIDIA card on Windows (`nvidia`, [`TRIED`]), and with an AMD card on Windows (`radeon`)
/// of RDNA 2 or later. It was not run on a Radeon here: two other ports show their frame generation's pictures from a
/// high-priority direct queue as this module does, the frame that is not generated to drawn aside and copied there
/// too, and gave their figures with FSR at 2x: on an RX 7600, 58 to 61 pictures a second reached the screen where 22
/// to 43 of 54 did, the title no slower; on an RX 9070 XT, the slowest hundredth of the frames went from 20 to 28 to
/// 33 a second. Off with an Intel card, an older AMD one or one of no known generation, and under Wine or Proton.
// Adapted: see docs/credits.md.
fn by_default(nvidia: bool, radeon: Option<crate::radeon::Card>) -> bool {
    nvidia || radeon.is_some_and(|card| card.traces())
}

fn says(value: Option<&str>, default: bool) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off" | "false" | "no") => false,
        Some("1" | "on" | "true" | "yes") => true,
        _ => default,
    }
}

/// A swap chain of ours is to be on this queue now: where the switch says so and a generator of ours is asked for
/// frames. (Off, nothing else is asked.)
pub(crate) fn wanted() -> bool {
    asked() && !GIVEN_UP.load(Relaxed) && crate::dlssfg::ours_generates()
}

/// The window took no swap chain on this queue: not asked for again in this run.
static GIVEN_UP: AtomicBool = AtomicBool::new(false);

/// `LEONIDA_SL_PRESENT_QUEUE`: Streamline's swap chain is made on this queue. Off unless asked for. Read once.
pub(crate) fn streamline_asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| says(std::env::var("LEONIDA_SL_PRESENT_QUEUE").ok().as_deref(), false))
}

/// Streamline's swap chain could not be made on this queue: not asked for again in this run.
static STREAMLINE_GIVEN_UP: AtomicBool = AtomicBool::new(false);

/// Whether Streamline's swap chain goes on this queue: `asked` ([`streamline_asked`]), not `given_up` in this run, and
/// the frame's inputs tagged valid now (`tags_now`, `crate::slfg::tags_now`), so that Streamline copies them on the
/// graphics queue's list: tagged valid until the present, DLSS-G would read the layer's copies here while the graphics
/// queue, no longer held behind it, writes them again for the next frame.
fn streamline_here(asked: bool, given_up: bool, tags_now: bool) -> bool {
    asked && !given_up && tags_now
}

/// The queue to make Streamline's swap chain on, where `LEONIDA_SL_PRESENT_QUEUE` asks for it; none: the graphics
/// queue, as ever.
pub(crate) fn for_streamline(device: &ID3D12Device) -> Option<&'static ID3D12CommandQueue> {
    if !streamline_asked() {
        return None;
    }
    let tags_now = crate::slfg::tags_now();
    if !streamline_here(true, STREAMLINE_GIVEN_UP.load(Relaxed), tags_now) {
        if !tags_now {
            tracing::warn!("Streamline: its swap chain stays on the graphics queue (LEONIDA_SL_PRESENT_QUEUE): the frame's inputs are tagged valid until the present (LEONIDA_SL_TAGS=present)");
        }
        return None;
    }
    made(device)
}

/// Streamline's swap chain could not be made on this queue; the caller makes it on the graphics queue.
pub(crate) fn give_up_streamline(why: &windows::core::Error) {
    STREAMLINE_GIVEN_UP.store(true, Relaxed);
    tracing::warn!(error = %why, "Streamline: no swap chain on the presents' own queue (LEONIDA_SL_PRESENT_QUEUE); it stays on the graphics queue");
}

/// The swap chain could not be made on this queue; the caller makes it on the graphics queue.
pub(crate) fn give_up(why: &windows::core::Error) {
    GIVEN_UP.store(true, Relaxed);
    tracing::warn!(error = %why, "frame generation: no swap chain on the presents' own queue (LEONIDA_FG_SHOW_QUEUE); they stay on the graphics queue");
}

fn queue() -> Option<&'static ShowQueue> {
    QUEUE.get().and_then(Option::as_ref)
}

/// The queue to make a plain swap chain on, where this one is wanted; none: the graphics queue, as ever.
pub(crate) fn for_swap_chain(device: &ID3D12Device) -> Option<&'static ID3D12CommandQueue> {
    if !wanted() {
        return None;
    }
    made(device)
}

/// The queue, made at the first call.
fn made(device: &ID3D12Device) -> Option<&'static ID3D12CommandQueue> {
    let made = QUEUE.get_or_init(|| match make(device) {
        Ok(made) => Some(made),
        Err(e) => {
            tracing::warn!(error = %e, "frame generation: no queue of its own for the presents (LEONIDA_FG_SHOW_QUEUE); they stay on the graphics queue");
            None
        }
    });
    made.as_ref().map(|s| &*s.queue)
}

fn make(device: &ID3D12Device) -> windows::core::Result<ShowQueue> {
    // SAFETY: plain object creation. Above the graphics queue: its short lists are not to wait for the long ones there.
    unsafe {
        Ok(ShowQueue {
            queue: crate::queues::Queue::new(
                device,
                &D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    Priority: D3D12_COMMAND_QUEUE_PRIORITY_HIGH.0,
                    ..Default::default()
                },
            )?,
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

/// A swap chain was made for the window, `on` that queue: said for each one made, whoever makes it.
pub(crate) fn swap_chain_made(on: On) {
    SWAP_CHAIN.store(on as u8, Relaxed);
    if on == On::Own {
        tracing::info!("frame generation: the window's swap chain presents from a queue of its own (LEONIDA_FG_SHOW_QUEUE)");
    }
    if on == On::Streamline {
        tracing::info!("Streamline: its swap chain presents from a queue of its own, so DLSS-G holds that one and not the graphics queue (LEONIDA_SL_PRESENT_QUEUE)");
    }
}

/// Whether the window's swap chain is on this queue (ours or Streamline's).
#[inline]
pub(crate) fn presents() -> bool {
    on_here(SWAP_CHAIN.load(Relaxed))
}

fn on_here(on: u8) -> bool {
    on == On::Own as u8 || on == On::Streamline as u8
}

/// The presents in a row the other queue must have been wanted for before the swap chain is made again: frame
/// generation turned on and off in the menu makes none meanwhile.
const SETTLED: u32 = 60;

/// How long a change has been wanted, and how often the presenter could not be let go for it.
#[derive(Debug, Default, PartialEq)]
struct Settling {
    differs: u32,
    /// Presents to let pass before it is asked again.
    wait: u32,
    refused: u32,
}

impl Settling {
    /// At a present: whether the swap chain goes now, `here` whether it is on this queue, `wanted` whether it is to be.
    fn change(&mut self, here: bool, wanted: bool) -> bool {
        if here == wanted {
            *self = Settling::default();
            return false;
        }
        if self.wait > 0 {
            self.wait -= 1;
            return false;
        }
        self.differs += 1;
        self.differs >= SETTLED
    }

    /// Whether it `went`. Where it could not it is asked again after as many presents, then twice as many each time.
    fn gone(&mut self, went: bool) {
        self.differs = 0;
        self.refused = if went { 0 } else { self.refused.saturating_add(1) };
        self.wait = if went { 0 } else { SETTLED << (self.refused - 1).min(6) };
    }
}

static SETTLING: Mutex<Settling> = Mutex::new(Settling { differs: 0, wait: 0, refused: 0 });

/// At each present with a presenter, before anything of it is recorded: whether its swap chain is on the queue wanted.
/// `let_go` lets it go, for the caller to make the next one; false where it could not.
pub(crate) fn at_boundary(let_go: impl FnOnce() -> bool) {
    let on = SWAP_CHAIN.load(Relaxed);
    if !asked() || on == On::Another as u8 || on == On::Streamline as u8 || (QUEUE.get().is_some() && queue().is_none()) {
        return;
    }
    let (here, wanted) = (presents(), wanted());
    let mut settling = SETTLING.lock().unwrap_or_else(|e| e.into_inner());
    if !settling.change(here, wanted) {
        return;
    }
    let went = let_go();
    settling.gone(went);
    if went {
        tracing::info!(
            "frame generation: the window's swap chain is made again on {}",
            if wanted { "the presents' own queue (frames are asked of a generator of leonida's)" } else { "the graphics queue (no frames are asked of one)" }
        );
    }
}

/// The texture the graphics queue draws a frame into in place of the swap chain's buffer `back`: one, in the state a
/// buffer rests in, since that queue waits for the copy of it before its next list ([`present_behind`]).
pub(crate) fn stand_in(back: &ID3D12Resource) -> Option<ID3D12Resource> {
    let s = queue()?;
    // SAFETY: a live buffer.
    let mut desc = unsafe { back.GetDesc() };
    let key = (desc.Width, desc.Height, desc.Format.0);
    let held = || s.stand_in.lock().unwrap_or_else(|e| e.into_inner());
    let before = held().clone();
    if let Some((texture, _)) = before.as_ref().filter(|(_, of)| *of == key) {
        return Some(texture.clone());
    }
    if before.is_some() {
        // The copies of the one before have run (outside its lock: a present takes it under the queue's).
        idle();
    }
    desc.Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    desc.Alignment = 0;
    let texture = crate::dlssfg::texture(&desc, D3D12_RESOURCE_STATE_COMMON)?;
    *held() = Some((texture.clone(), key));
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
            // pagein: not gated: the list reads the stand-in alone, a texture of ours never paged out.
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

/// One picture shown by this queue: its buffer found, written and presented, with no present of another thread between.
/// (One that came between would have the two write the same buffer, and an old picture shown by the second present.)
pub(crate) struct Turn {
    s: &'static ShowQueue,
    _calls: std::sync::MutexGuard<'static, ()>,
}

/// Taken before the buffer's index is read, and held up to its present.
pub(crate) fn turn() -> Option<Turn> {
    let s = queue()?;
    Some(Turn { s, _calls: s.calls.lock().unwrap_or_else(|e| e.into_inner()) })
}

impl Turn {
    /// Runs `list`, closed, once `made` has reached its value, and signals `fence` with `value` behind it.
    pub(crate) fn run(
        &self,
        list: &ID3D12GraphicsCommandList,
        made: (&ID3D12Fence, u64),
        fence: &ID3D12Fence,
        value: u64,
    ) -> windows::core::Result<()> {
        let queue = &self.s.queue;
        // SAFETY: a closed list, our queue and the caller's fences.
        unsafe {
            queue.Wait(made.0, made.1)?;
            // pagein: not gated: the list reads frame generation's pictures and the menu's, of ours, never paged out; a
            // wait for the title's textures would hold a picture back behind the streaming.
            queue.ExecuteCommandLists(&[Some(list.cast()?)]);
            queue.Signal(fence, value)
        }
    }

    /// Presents the buffer the list wrote.
    pub(crate) fn present(self, swap_chain: &IDXGISwapChain3, flags: DXGI_PRESENT) -> HRESULT {
        // SAFETY: a live swap chain made on our queue.
        unsafe { swap_chain.Present(0, flags) }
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

    /// What no device is needed to check: the order of the calls that keep the two queues apart.
    #[test]
    fn the_calls_come_in_the_order_the_queues_need() {
        let text = |s: &str| {
            let s = s.replace("\r\n", "\n");
            s.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")
        };
        let here = text(include_str!("show_queue.rs"));
        let here = &here[..here.find("mod tests {").expect("the tests")];
        let (fg, host) = (text(include_str!("dlssfg.rs")), text(include_str!("host.rs")));
        fn body<'a>(source: &'a str, from: &str, to: &str) -> &'a str {
            let at = source.find(from).unwrap_or_else(|| panic!("no `{from}`"));
            &source[at..at + from.len() + source[at + from.len()..].find(to).unwrap_or_else(|| panic!("no `{to}` behind `{from}`"))]
        }
        let in_order = |what: &str, body: &str, steps: &[&str]| {
            let mut from = 0;
            for step in steps {
                let at = body[from..].find(step).unwrap_or_else(|| panic!("{what}: `{step}` is missing, or out of order"));
                from += at + step.len();
            }
        };
        in_order("a frame of the graphics queue's", body(here, "fn present_behind(", "\n}\n"), &[
            "signal(&s.behind, value)",
            "s.calls.lock()",
            "s.queue.Wait(&s.behind, value)",
            "copy_list(s, swap_chain, ran)",
            "s.queue.ExecuteCommandLists(",
            "s.queue.Signal(&s.ran, ran)",
            "swap_chain.Present(",
            "wait(&s.ran, ran)",
        ]);
        in_order("another stand-in", body(here, "fn stand_in(", "\n}\n"), &["idle();", "crate::dlssfg::texture(", "*held() = Some("]);
        in_order("a picture of ours", body(&fg, "fn show_of(", "\n    }\n"), &[
            "Some(_) => match crate::show_queue::turn() {",
            "GetCurrentBackBufferIndex()",
            "self.run_shown(host, turn, made, record)",
            "self.present(host, overlay_ack, turn)",
        ]);
        in_order("its present", body(&fg, "fn present(&self", "\n    }\n"), &["turn.present(", "host.present_swap_chain("]);
        in_order("a frame presented as it is", body(&fg, "let aside = |", "};"), &["p.catch_up(host);", "false"]);
        in_order("a set for the next frame", body(&fg, "fn pictures_for(", "\n    }\n"), &[
            "read: set.read <= finished",
            "waits: batches.iter().any(",
            "match set_for_frame(&states, most_sets(bytes)) {",
        ]);
        in_order("a present of the host's", body(&host, "fn present_swap_chain_with(", "\n    }\n"), &[
            "if crate::show_queue::presents() {",
            "return crate::show_queue::present_behind(",
            "queue.Signal(fence, value)",
            "queue.Wait(fence, value)",
            "with_graphics_lock_for(",
        ]);
        in_order("a resize", body(&host, "if (p.width, p.height, p.format) != (width, height, format) {", "Err(e) =>"), &[
            "crate::dlssfg::before_resize();",
            "crate::show_queue::idle();",
            ".ResizeBuffers(",
        ]);
        in_order("a swap chain let go", body(&host, "fn let_presenter_go(", "\n    }\n"), &[
            "crate::dlssfg::swap_chain_goes();",
            "crate::show_queue::idle();",
            "holders(&p.swap_chain)",
            "return false;",
            "presenter.take()",
            "released(swap_chain)",
        ]);
        in_order("a window destroyed", body(&host, "its window was destroyed", "at_boundary("), &["crate::show_queue::idle();", "*presenter = None;"]);
        in_order("our list on the presents' queue", body(here, "pub(crate) fn run(", "\n    }\n"), &[
            "queue.Wait(made.0, made.1)?;",
            "queue.ExecuteCommandLists(",
            "queue.Signal(fence, value)",
        ]);
        // The present stays under the lock: the block's result, with nothing behind it.
        in_order("a frame's present, under the lock", body(here, "fn present_behind(", "\n}\n"), &["s.calls.lock()", "(swap_chain.Present(interval, flags), ran)\n        }\n    };"]);
        in_order("a swap chain of another's", body(here, "fn at_boundary(", "\n}\n"), &["== On::Another as u8", "return;", "presents()"]);
        in_order("a set shown from", body(&fg, "fn show_of_batch(", "\n    }\n"), &["self.show_of(", "set.read = sent;", "side.retiring.push("]);
        in_order("the swap chain on the other queue", body(&fg, "if p.show.is_some() != crate::show_queue::presents() {", "p.land();"), &[
            "p.drop_waiting();",
            "p.wait();",
            "p.show = if crate::show_queue::presents()",
            "p.pictures = None;",
        ]);
        in_order("the swap chains", body(&host, "let own = || ", "crate::hdr::apply_swap_chain("), &[
            "crate::show_queue::for_swap_chain(",
            "On::Own",
            "crate::show_queue::give_up(&e)",
            "on(&self.queues[crate::queues::GRAPHICS])?",
            "On::Graphics",
            "(Some(intel), _) => {",
            "On::Another",
            "(None, Some(Ok((swap_chain, on)))) => {",
            "crate::show_queue::swap_chain_made(on);",
        ]);
        in_order("Streamline's swap chain", body(&host, "let proxied = ", "let own = || "), &[
            "crate::show_queue::for_streamline(",
            "On::Streamline",
            "crate::show_queue::give_up_streamline(&e)",
            "on(&self.queues[crate::queues::GRAPHICS])",
            "On::Another",
        ]);
        // Its presents go the way of ours on this queue: the stand-in, then `present_behind`.
        in_order("a present of Streamline's", body(&host, "let result = crate::reflex::around_present(|| if streamline {", "crate::slfg::present_took("), &[
            "self.present_swap_chain_with(",
        ]);
        in_order("the graphics queue's picture", &host, &["if crate::show_queue::presents() { crate::show_queue::stand_in(&back)? } else { back };"]);
    }

    #[test]
    fn streamlines_swap_chain_goes_here_only_where_asked_and_its_inputs_are_copied_on_the_list() {
        assert!(streamline_here(true, false, true));
        assert!(!streamline_here(false, false, true), "off by default");
        assert!(!streamline_here(true, true, true), "given up for the run");
        assert!(!streamline_here(true, false, false), "inputs valid until the present");
    }

    #[test]
    fn streamlines_swap_chain_here_presents_from_here_and_stays_where_it_is() {
        assert!(on_here(On::Own as u8));
        assert!(on_here(On::Streamline as u8));
        assert!(!on_here(On::Graphics as u8));
        assert!(!on_here(On::Another as u8));
        // Not made again on the other queue by `at_boundary`: it returns for Streamline's as for another's.
        let text = include_str!("show_queue.rs").replace("\r\n", "\n");
        let at = text.find("pub(crate) fn at_boundary(").expect("at_boundary");
        let body = &text[at..at + text[at..].find("\n}\n").expect("its end")];
        let check = body.find("on == On::Streamline as u8").expect("Streamline's swap chain left where it is");
        assert!(check < body.find("return;").expect("the return"));
    }

    /// An NVIDIA card keeps the answer it had; an Intel card, a Radeon under Wine (none of [`crate::radeon::on_windows`])
    /// and one of no known generation stay on the graphics queue.
    #[test]
    fn a_radeon_that_traces_rays_shows_from_here_and_no_other_cards_default_moves() {
        let radeon = |id| crate::radeon::of_ids(0x1002, id);
        assert!(by_default(true, None), "an NVIDIA card on Windows, as before");
        assert!(!by_default(false, None), "an Intel card, or any card under Wine or Proton, as before");
        assert!(!by_default(false, crate::radeon::of_ids(0x8086, 0xE20B)));
        for id in [0x73BF, 0x7480, 0x744C, 0x7550, 0x1586] {
            assert!(by_default(false, radeon(id)), "{id:#06x}");
        }
        for id in [0x731F, 0x67DF, 0x1234] {
            assert!(!by_default(false, radeon(id)), "{id:#06x}");
        }
    }

    #[test]
    fn the_switch_goes_before_the_cards_default() {
        for default in [false, true] {
            for v in [None, Some(""), Some("2")] {
                assert_eq!(says(v, default), default, "{v:?}");
            }
            for v in ["0", " off ", "FALSE", "no"] {
                assert!(!says(Some(v), default), "{v}");
            }
            for v in ["1", " on ", "TRUE", "yes"] {
                assert!(says(Some(v), default), "{v}");
            }
        }
    }

    #[test]
    fn the_swap_chain_goes_once_the_other_queue_has_been_wanted_long_enough() {
        let mut s = Settling::default();
        for _ in 0..1000 {
            assert!(!s.change(true, true));
            assert!(!s.change(false, false));
        }
        for _ in 1..SETTLED {
            assert!(!s.change(false, true));
        }
        // Off again just before: counted anew.
        assert!(!s.change(false, false));
        for _ in 1..SETTLED {
            assert!(!s.change(false, true));
        }
        assert!(s.change(false, true));
        s.gone(true);
        assert_eq!(s, Settling::default());
    }

    #[test]
    fn a_change_refused_is_asked_again_later_and_later() {
        let mut s = Settling::default();
        let mut presents = || {
            let mut n = 1;
            while !s.change(true, false) {
                n += 1;
            }
            s.gone(false);
            n
        };
        let asked: Vec<u32> = (0..9).map(|_| presents()).collect();
        assert_eq!(asked[..4], [SETTLED, 2 * SETTLED, 3 * SETTLED, 5 * SETTLED]);
        assert_eq!(asked[8], asked[7], "bounded: {asked:?}");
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
