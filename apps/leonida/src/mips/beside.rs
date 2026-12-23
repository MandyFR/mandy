//! The tick of the textures' levels beside the title's render thread
//! (`LEONIDA_MIP_TICK_BESIDE`, off by default).
//!
//! The title ends its last render phase with the tick (`tex_mip_tick_q`
//! 0x144FD22D0, not asked for all): it starts the reads of the levels asked
//! for, swaps in those that have landed and gives the old ones back. Nothing
//! else runs meanwhile, and all it calls of the levels is ours. With the switch
//! the phase hands the tick to a thread of the layer's and ends; the render
//! thread sends the phase's list, turns the frame over, and waits for the tick
//! before its next phases ([`over`], in `frame_run_render_phases`). No phase
//! records meanwhile, so every draw is recorded with the levels it has without
//! the switch.
//!
//! The tick is transcribed here, with the function in its middle, as the rest
//! of [`super`], for one reason: it goes by the frame's number, which the title
//! counts up while the tick still runs. It is given the number the phase ended
//! at. It holds the title's lock of the jobs' lists as the title's does, for
//! the threads that ask for levels, and for the title's other calls of its own
//! tick, which stand.
//!
//! Between the phase and the next phases the render thread runs, beside the
//! frame's own few steps, the title's jobs while it waits for some: those run
//! beside the tick on other threads already.

use std::sync::Condvar;
use std::sync::atomic::AtomicU32;
use std::time::{Duration, Instant};

use super::*;

/// The tick handed over, or none.
struct Hand {
    /// The frame's number, while the tick is to be made or runs.
    frame: Option<u32>,
    /// Since the last line: ticks, their time and the longest, the waits for
    /// one, their time and the longest.
    ticks: [Duration; 2],
    waits: [Duration; 2],
    counts: [u32; 2],
    /// Of a hybrid processor: the ticks begun on one of its slower cores.
    slower: u32,
}

static HAND: Mutex<Hand> = Mutex::new(Hand {
    frame: None,
    ticks: [Duration::ZERO; 2],
    waits: [Duration::ZERO; 2],
    counts: [0; 2],
    slower: 0,
});
static ASKED: Condvar = Condvar::new();
static OVER: Condvar = Condvar::new();

/// The render thread came by [`over`] since the last tick: it waits for the
/// next one before its next phases. Without that (the hook of the phases is
/// not placed) the tick is the title's, where it was.
static WAITED_FOR: AtomicBool = AtomicBool::new(false);
/// The thread runs ([`start`]).
static ON: AtomicBool = AtomicBool::new(false);

/// The thread while it makes a tick (0: it does not), for who asks where it
/// is (`crate::phasesample`).
static TICKING: AtomicU32 = AtomicU32::new(0);

pub(crate) fn ticking() -> Option<u32> {
    Some(TICKING.load(Ordering::Relaxed)).filter(|&thread| thread != 0)
}

/// A line every so many ticks.
const SAY_EVERY: u32 = 1024;

fn hand() -> std::sync::MutexGuard<'static, Hand> {
    HAND.lock().unwrap_or_else(|e| e.into_inner())
}

/// Before the render phases: the tick handed over is done.
pub(crate) fn over() {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    WAITED_FOR.store(true, Ordering::Relaxed);
    let mut h = hand();
    if h.frame.is_none() {
        return;
    }
    let began = Instant::now();
    while h.frame.is_some() {
        h = OVER.wait(h).unwrap_or_else(|e| e.into_inner());
    }
    let waited = began.elapsed();
    h.waits = [h.waits[0] + waited, h.waits[1].max(waited)];
    h.counts[1] += 1;
}

/// In place of the tick at the end of the title's last render phase (its tail
/// jump at 0x14011FDC3, `ecx` 0).
extern "system" fn phase_ended(all: u64) -> u64 {
    let t = at();
    if all as u8 != 0 || !WAITED_FOR.swap(false, Ordering::Relaxed) {
        // SAFETY: the function the jump named, with its argument.
        return unsafe { t.call1(t.m.tick.tick, all) };
    }
    // The tick makes the textures' objects with its thread's allocator, which is
    // the title's own on a thread that was given none. A render thread with
    // another keeps the tick: it may be no other thread's to use.
    // SAFETY: the calling thread's own TLS block; the title's global.
    let (own, shared) = unsafe {
        (get::<u64>(crate::hooks::title_tls_block() + t.m.tick.tls_allocator), get::<u64>(t.g(t.m.tick.allocator)))
    };
    if own != 0 && own != shared {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| tracing::warn!("mip tick: the render thread has an allocator of its own and makes the tick itself"));
        // SAFETY: as above.
        return unsafe { t.call1(t.m.tick.tick, all) };
    }
    // (Nothing is left of the one before: `over` came by since.)
    // SAFETY: the title's counter.
    hand_over(unsafe { get(t.g(t.m.tick.frame)) });
    1
}

/// The tick of frame number `frame` is the thread's to make.
pub(super) fn hand_over(frame: u32) {
    hand().frame = Some(frame);
    ASKED.notify_one();
}

/// [`tick`] as the title's code calls one: a panic ends the process, and does
/// not leave the render thread waiting for a thread that is gone.
extern "system" fn served(frame: u32) {
    tick(at(), frame);
}

/// The thread's life: a tick each time one is handed over.
///
/// (In play, on a Core Ultra 7 155H, a tick took 24 to 27 us a read here and
/// 12.6 in the title's place, twice as long at any load: hence the ask for the
/// fast cores, and the line's word on where it ran.)
fn serve() {
    use leonida_hle::modules::placement;
    placement::short_and_waited_for();
    // SAFETY: a plain query.
    let me = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    let t = at();
    let mut h = hand();
    loop {
        let Some(frame) = h.frame else {
            h = ASKED.wait(h).unwrap_or_else(|e| e.into_inner());
            continue;
        };
        drop(h);
        let began = Instant::now();
        // (Made at the first tick: the thread starts before the title does.)
        tls_ready(t);
        let slower = placement::on_a_slower_core() == Some(true);
        TICKING.store(me, Ordering::Relaxed);
        served(frame);
        TICKING.store(0, Ordering::Relaxed);
        let took = began.elapsed();
        h = hand();
        h.slower += u32::from(slower);
        h.frame = None;
        h.ticks = [h.ticks[0] + took, h.ticks[1].max(took)];
        h.counts[0] += 1;
        OVER.notify_all();
        if h.counts[0] == SAY_EVERY {
            let ms = |d: Duration| d.as_secs_f64() * 1e3;
            tracing::info!(
                "mip tick beside the render thread (LEONIDA_MIP_TICK_BESIDE): {SAY_EVERY} ticks of {:.2} ms, the longest {:.2}, {} of \
                 them on a slower core of the processor's; the render thread waited for {} of them before its phases, {:.3} ms a frame, the longest {:.2}",
                ms(h.ticks[0]) / f64::from(SAY_EVERY),
                ms(h.ticks[1]),
                h.slower,
                h.counts[1],
                ms(h.waits[0]) / f64::from(SAY_EVERY),
                ms(h.waits[1]),
            );
            (h.ticks, h.waits, h.counts, h.slower) = Default::default();
        }
    }
}

/// The thread, which [`over`] waits for from here on.
pub(super) fn start() -> Result<(), String> {
    std::thread::Builder::new()
        .name("leonida-mip-tick".into())
        .spawn(serve)
        .map_err(|e| format!("no thread for the textures' tick: {e}"))?;
    ON.store(true, Ordering::Relaxed);
    Ok(())
}

/// Puts the tick beside, if asked (`LEONIDA_MIP_TICK_BESIDE`): the thread, then
/// the phase's jump. Before the title runs, after [`super::install`]'s
/// replacements.
pub(super) fn install(t: &'static At) -> Result<(), String> {
    if !leonida_core::switch::on("LEONIDA_MIP_TICK_BESIDE") {
        return Ok(());
    }
    let k = &t.m.tick;
    let site = leonida_game::mips::CallSite { rva: k.phase_end, target: k.tick };
    start()?;
    // SAFETY: the phase's last instruction, a direct jump, compared by the
    // loader before it is changed; `phase_ended` has the tick's signature; no
    // title code runs yet.
    unsafe { leonida_loader::jump_site(t.f(k.phase_end), &site.jump_bytes(), phase_ended as *const () as usize) }
        .map_err(|e| format!("the jump to the textures' tick at title+{:#x}: {e}", k.phase_end))?;
    tracing::info!("mip tick: made by a thread beside the render thread, which waits for it before its next phases (LEONIDA_MIP_TICK_BESIDE)");
    Ok(())
}

/// The title's guard over its pager and a batch of reads: taken without
/// waiting for `count` reads or releases of `bytes` bytes, or not; what was
/// asked for under it goes at its end.
struct Guard<'a> {
    t: &'a At,
    block: Block<16>,
}

impl<'a> Guard<'a> {
    fn begin(t: &'a At, count: u32, bytes: u64) -> Self {
        let mut block = Block::<16>::new();
        // SAFETY: `xmem_pager_guard_begin_q(guard, count, bytes, 0, wait 0)`;
        // the block outlives the guard's end.
        unsafe {
            let f: extern "system" fn(u64, u64, u64, u64, u64) -> u64 = std::mem::transmute(t.f(t.m.tick.guard_begin));
            f(block.at_mut() as u64, count.into(), bytes, 0, 0);
        }
        Guard { t, block }
    }

    fn taken(&self) -> bool {
        self.block.0[4] != 0
    }
}

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        // SAFETY: `xmem_pager_guard_end_q(guard)`, once.
        unsafe { self.t.call1(self.t.m.tick.guard_end, self.block.at_mut() as u64) };
    }
}

/// A job's entries, in its ring's order from its first to its last.
///
/// # Safety
/// The title's job, with its ring, under the title's lock of the lists.
unsafe fn entries(job: usize) -> impl Iterator<Item = Entry> + use<> {
    // SAFETY: by the caller.
    unsafe {
        let (mut i, end) = (get::<u32>(job + 0x68), get::<u32>(job + 0x6C));
        // (A job with none may have no ring.)
        let (list, capacity) = if i == end {
            (0, 0)
        } else {
            let ring = get::<usize>(job + 0x60);
            (get::<usize>(ring), get::<u32>(ring + 0x10))
        };
        std::iter::from_fn(move || {
            if i == end {
                return None;
            }
            let entry = Entry(list + 16 * i as usize);
            i += 1;
            if i == capacity {
                i = 0;
            }
            Some(entry)
        })
    }
}

/// The job goes back to the title's free list, its part of the ring read.
///
/// # Safety
/// As [`entries`]; the job is in no list.
unsafe fn recycle(t: &At, job: usize) {
    let free = t.g(t.m.tick.free);
    // SAFETY: by the caller.
    unsafe {
        put::<u32>(get::<usize>(job + 0x60) + 8, get::<u32>(job + 0x6C));
        put::<usize>(job + 0x60, 0);
        put::<usize>(job, get::<usize>(free));
        put::<usize>(free, job);
    }
}

/// `tex_mip_tick_q(all)` 0x144FD22D0 for `all` 0, at frame number `frame`. (Its
/// answer, whether any list has a job left, is for its other callers.)
fn tick(t: &At, frame: u32) {
    let k = &t.m.tick;
    let (pending, releasing) = (t.g(t.m.globals.jobs_pending), t.g(k.releasing));
    // SAFETY: the title's lists, jobs and rings, under its lock of them, as its
    // function has them.
    unsafe {
        t.call1(k.lock, t.g(k.lock_at) as u64);
        // 0x144FD231A: the jobs waiting, until one is not due, or drops levels
        // whose reads have not landed, or the pager is not free.
        loop {
            let job = get::<usize>(pending);
            if job == 0 || frame < get::<u32>(job + 0x88) {
                break;
            }
            let ready = entries(job).all(|e| {
                let (levels, w) = (e.levels(), e.wanted());
                let drops = e.cur() > w && (w == 0 || t.class(e.texinfo()).n() < w);
                !drops || drop_ready(e.texinfo() as u64, levels) != 0
            });
            if !ready {
                break;
            }
            // 0x144FD23B1
            let guard = Guard::begin(t, get::<u32>(job + 0x8C), get::<u64>(job + 0x80));
            let taken = guard.taken();
            if taken {
                residency_update(get::<usize>(pending) as u64);
            }
            drop(guard);
            if !taken {
                break;
            }
        }
        swap_landed(t, frame);
        // 0x144FD240F: the jobs swapped in, two frames later.
        loop {
            let job = get::<usize>(releasing);
            if job == 0 {
                break;
            }
            let due = get::<u32>(job + 0x88);
            if frame < due {
                break;
            }
            if due != 0 {
                let kept = || entries(job).filter(|e| e.memory() != 0);
                let ready = kept().all(|e| release_ready(u64::from(get::<u32>(e.texinfo())), e.levels(), e.memory()) != 0);
                if !ready {
                    break;
                }
                // 0x144FD24A4: the ranges given back.
                let ranges = kept().filter(|e| {
                    let n = t.class(e.texinfo()).n();
                    e.cur() != 0 && (n >= e.cur() || n >= e.wanted())
                });
                let count = ranges.count() as u32;
                if count != 0 {
                    // 0x144FD24F8
                    let guard = Guard::begin(t, count, 0);
                    if !guard.taken() {
                        break;
                    }
                    kept().for_each(|e| {
                        release_levels(e.texinfo() as u64, e.0 as u64);
                    });
                }
            }
            // 0x144FD256C
            put::<usize>(releasing, get::<usize>(get::<usize>(releasing)));
            recycle(t, job);
        }
        t.call1(k.unlock, t.g(k.lock_at) as u64);
    }
}

/// `tex_mip_swap_in_landed_q` 0x140121F20: the jobs whose reads have all landed,
/// oldest first: their levels swapped in, the textures dropped to none freed.
fn swap_landed(t: &At, frame: u32) {
    let k = &t.m.tick;
    let (reading, releasing) = (t.g(t.m.globals.jobs_reading), t.g(k.releasing));
    // SAFETY: as in [`tick`], whose lock is held.
    unsafe {
        if get::<usize>(reading) == 0 {
            return;
        }
        let guard = Guard::begin(t, 0, 0);
        if !guard.taken() {
            return;
        }
        loop {
            let job = get::<usize>(reading);
            // 0x140121F84
            if job == 0 || t.call0(k.completed) < get::<u64>(job + 0x58) {
                return;
            }
            put::<usize>(reading, get::<usize>(job));
            let mut kept = false;
            for entry in entries(job) {
                let (cur, w) = (entry.cur(), entry.wanted());
                let slots = get::<usize>(t.g(t.m.globals.slots));
                let slot_of = |texinfo: usize| slots + 16 * usize::from(get::<u16>(texinfo + 6));
                if cur != w {
                    // 0x140122015: the title counts the changes asked for.
                    let asked = slot_of(entry.texinfo()) + if cur > w { 11 } else { 10 };
                    (*(asked as *const AtomicU8)).fetch_sub(1, Ordering::SeqCst);
                }
                if w != 0 {
                    // 0x140122081
                    swap_in(entry.texinfo() as u64, entry.0 as u64);
                    kept |= entry.memory() != 0;
                    continue;
                }
                // 0x140122021: dropped to none, under the texinfo's lock.
                let lock = |e: &Entry| t.g(k.slot_locks) as u64 + 4 * (e.levels() & 0x1F8);
                t.call1(k.lock, lock(&entry));
                let (texinfo, slot) = (entry.texinfo(), slot_of(entry.texinfo()));
                let free = get::<u16>(texinfo + 6) != 0 && entry.wanted() == 0 && get::<u32>(slot + 8) == 0;
                let texture = if free { slot_free_memory(texinfo as u64, slot as u64) } else { 0 };
                t.call1(k.unlock, lock(&entry));
                if texture != 0 {
                    t.release_ref(texture);
                }
            }
            if !kept && get::<usize>(releasing) == 0 {
                // 0x1401220E9
                recycle(t, job);
                continue;
            }
            // 0x140122113
            put::<usize>(job, 0);
            let tail = t.g(k.releasing_tail);
            let last = if get::<usize>(releasing) == 0 { releasing } else { get::<usize>(tail) };
            put::<usize>(last, job);
            put::<usize>(tail, job);
            put::<u32>(job + 0x88, if kept { frame.wrapping_add(2) } else { 0 });
        }
    }
}
