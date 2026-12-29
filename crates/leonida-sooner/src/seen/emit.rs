//! What becomes of the lines a block leaves ([`super::record`]): marks for whoever draws, asks for
//! what is not loaded yet.
//!
//! The title goes over them twice, with a call for the box of each thing far off, one for how
//! urgent each is and an atomic write for each mark. Here it is once over, the marks of a word
//! are written together, and the title is only called for what is rare.
//!
//! (Adapted from a GPL-3.0-or-later port.)
use super::{Line, base, fetch, read, title_fn, write};
use std::arch::x86_64::*;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

const POOLS: usize = 0xABB_E7C0;
const MARKS: usize = 0xAB7_5FB0;
const MAIN: [usize; 2] = [0x8FD_C4E0, 0x98E_6410];
const LIT: [usize; 2] = [0x98E_6418, 0x98E_6420];
const DISTANT: usize = 0x98E_6428;
const CASCADES: usize = 0x8FD_C4E8;
const LOADERS: usize = 0x765_F610;
const REACH: usize = 0x68B_9D64;
const CAMERA_INDEX: usize = 0xA21_0D10;
const CAMERAS: usize = 0xA94_BBB0;
const CAMERA_SIZE: usize = 0x730;
const PARTS: usize = 0xABB_F3B0;
const PART_SIZE: usize = 0x238;
const SCRIPT: usize = 0x76D_5420;
const SOUGHT: usize = 0x98D_781D;
const WATCHED: usize = 0x98D_7814;
const VIEWER: usize = 0x9F3_6120;
const LIMITS: usize = 0x9F3_6104;
const LOADER: [usize; 2] = [0x76D_558C, 0x76D_5590];
const ASKS: Queue = Queue {
    limit: 0x9F1_60C0,
    used: 0x9F1_60C4,
};
const MAKES: Queue = Queue {
    limit: 0x9F1_60F0,
    used: 0x9F1_60F4,
};
const ASKED: usize = 0x9F1_60C8;
const MADE: usize = 0x9F1_60F8;

const CHUNK: usize = 128;
const AHEAD: usize = 6;
const LOCAL: u32 = 0x1_FFFF;
const RANKED: u32 = 0x101E;
const STREAMED: u32 = 0x759E;

const LIVE: u32 = 1;
const PLACED: u64 = 1;
const LOADING: u64 = 1 << 2;
const SETTLED: u64 = 1 << 2 | 1 << 8;
const HELD: u64 = 1 << 37;
const URGENT: u64 = 1 << 40;
const PROXIED: u64 = 1 << 46;
const CLASS: u32 = 33;
const TIER: u32 = 30;

type Bounds = unsafe extern "win64" fn(usize, *mut [__m128; 2]) -> usize;
type Reach = unsafe extern "win64" fn(usize, bool, f32) -> bool;
type Hold = unsafe extern "win64" fn(u32, usize);
type Eye = unsafe extern "win64" fn(*mut __m128) -> usize;
type Near = unsafe extern "win64" fn(*const __m128, usize, u32) -> bool;
type Seen = unsafe extern "win64" fn(usize, *const __m128, *const __m128, f32) -> bool;
type Rank = unsafe extern "win64" fn(
    *const Line,
    usize,
    *const u64,
    u32,
    u32,
    u32,
    *const __m128,
    *const __m128,
    f32,
    u32,
    u8,
    *mut u8,
) -> f32;

/// A thing whose model is not loaded.
#[derive(Clone, Copy)]
#[repr(C)]
struct Ask {
    object: usize,
    id: u32,
    rank: f32,
    main: u8,
    rest: [u8; 7],
}

/// A thing whose model is loaded and which is not made yet.
#[derive(Clone, Copy)]
#[repr(C)]
struct Make {
    object: usize,
    rank: f32,
    rest: u32,
}

/// One of the title's lists that many add to: how long it may be and how long it is.
struct Queue {
    limit: usize,
    used: usize,
}

/// Division by a number that is the same for many.
#[derive(Clone, Copy)]
struct FastDiv {
    mul: u64,
    shift: u8,
    is_one: bool,
}

impl FastDiv {
    #[inline]
    #[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
    fn new(d: u32) -> Self {
        let d = u64::from(d);
        if d <= 1 {
            return Self {
                mul: 0,
                shift: 0,
                is_one: true,
            };
        }
        if d.is_power_of_two() {
            return Self {
                mul: 0,
                shift: d.trailing_zeros() as u8 - 1,
                is_one: false,
            };
        }
        let s = 64 - d.leading_zeros();
        let m_low = (((1u128 << (64 + s)) - 1) / u128::from(d) + 1) as u64;
        Self {
            mul: m_low,
            shift: (s - 1) as u8,
            is_one: false,
        }
    }

    #[inline]
    #[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
    fn div(self, n: u64) -> u64 {
        if self.is_one {
            return n;
        }
        let t = ((u128::from(n) * u128::from(self.mul)) >> 64) as u64;
        (t + ((n - t) >> 1)) >> self.shift
    }
}

/// Where things of a class lie, one after the other, and where their marks are.
#[derive(Clone, Copy)]
struct Pool {
    first: usize,
    div: FastDiv,
    marks_words: usize,
}

/// The marks of one word, until another word's come: four bits for each thing.
struct Marks {
    words: usize,
    word: usize,
    bits: u32,
}

/// Who looks, as the title keeps it for how urgent a thing is.
struct Viewer {
    flags: u32,
    place: u32,
    room: u32,
    at: __m128,
    toward: __m128,
    lens: f32,
    scripted: bool,
    sought: bool,
    watched: bool,
}

/// What leaves the view for what is far off: things that are near.
struct Far {
    views: u64,
    loaders: u64,
    main: u64,
    eye: [__m128; 2],
    reach: f32,
}

const _: () = {
    assert!(size_of::<Ask>() == 0x18);
    assert!(size_of::<Make>() == 0x10);
};

/// What the title reads off a line.
impl Line {
    #[inline]
    #[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
    fn class(&self) -> usize {
        (self.kind >> CLASS & 15) as usize
    }

    #[inline]
    #[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
    fn tier(&self) -> u64 {
        self.kind >> TIER & 7
    }

    #[inline]
    #[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
    fn object(&self) -> usize {
        if self.flags & LIVE != 0 {
            self.object
        } else {
            0
        }
    }
}

impl Queue {
    #[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
    unsafe fn reserve(&self, wanted: usize) -> Option<(usize, usize)> {
        unsafe {
            let used = AtomicU32::from_ptr((base() + self.used) as *mut u32);
            let limit = read::<u32>(base() + self.limit);
            let mut now = used.load(Ordering::Relaxed);
            loop {
                let room = limit.wrapping_sub(now).min(wanted as u32);
                if limit == now || room == 0 {
                    return None;
                }
                match used.compare_exchange(now, now + room, Ordering::SeqCst, Ordering::SeqCst) {
                    Ok(_) => return Some((now as usize, room as usize)),
                    Err(other) => now = other,
                }
            }
        }
    }
}

impl Marks {
    #[inline]
    #[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
    unsafe fn add(&mut self, words: usize, index: usize, bits: u32) {
        let word = index >> 3;
        if word != self.word || words != self.words {
            unsafe { self.flush() };
            self.word = word;
            self.words = words;
        }
        self.bits |= bits << ((index & 7) * 4);
    }

    #[inline]
    #[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
    unsafe fn flush(&mut self) {
        if self.bits != 0 {
            unsafe {
                let target = AtomicU32::from_ptr((self.words + self.word * 4) as *mut u32);
                if target.load(Ordering::Relaxed) & self.bits != self.bits {
                    target.fetch_or(self.bits, Ordering::SeqCst);
                }
            }
            self.bits = 0;
        }
    }
}

impl Viewer {
    #[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
    unsafe fn now() -> Self {
        unsafe {
            let base = base();
            let at = base + VIEWER;
            Self {
                flags: read(at + 4),
                place: read(at + 8),
                room: read(at + 0xC),
                at: read(at + 0x10),
                toward: read(at + 0x20),
                lens: read(at + 0x30),
                scripted: read::<usize>(base + SCRIPT) != 0,
                sought: read::<u8>(base + SOUGHT) == 1,
                watched: read::<u8>(base + WATCHED) & 1 != 0,
            }
        }
    }

    #[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
    unsafe fn ask(&self, line: &Line, object: usize, main: bool, flags: u32, skip: *mut u8) -> f32 {
        unsafe {
            let rank: Rank = title_fn(0x4E7_CD20);
            rank(
                line,
                object,
                &line.views,
                u32::from(main),
                self.place,
                self.room,
                &self.at,
                &self.toward,
                self.lens,
                flags,
                0,
                skip,
            )
        }
    }

    #[inline]
    #[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
    unsafe fn rank(
        &self,
        line: &Line,
        object: usize,
        main: bool,
        flags: u32,
        skip: *mut u8,
    ) -> f32 {
        unsafe {
            let near = 1.0 / (line.distance + 1e-6);
            let near = if 0.95 > near { near } else { 0.95 };
            if self.scripted || line.kind & PLACED != 0 {
                return self.ask(line, object, main, flags, skip);
            }
            if main {
                if flags & 1 != 0 {
                    return self.ask(line, object, main, flags, skip);
                }
                let seen: Seen = title_fn(0x4E7_D1B0);
                let ahead = flags & 2 != 0 || seen(object, &self.at, &self.toward, self.lens);
                return near + if ahead { 7.0 } else { 6.0 };
            }
            if self.sought || self.watched && line.tier() == 5 {
                return self.ask(line, object, main, flags, skip);
            }
            if line.kind & SETTLED == SETTLED && !matches!(read::<u8>(object + 0x96) & 15, 0 | 5) {
                return near + 5.0;
            }
            near + 1.0
        }
    }
}

/// The part `id` has among the title's, or 0 (`title+0x4f2b2d0`).
#[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
unsafe fn part(id: u32) -> usize {
    unsafe {
        let parts = base() + PARTS + (id >> 17 & 31) as usize * PART_SIZE;
        let width = read::<u32>(parts + 0x14);
        let kind = read::<u8>(parts + 0x4A);
        if width == 0 || kind == 0xFF {
            return 0;
        }
        let row = width.wrapping_mul(id & LOCAL).wrapping_add(u32::from(kind));
        let index = read::<u16>(read::<usize>(parts + 0x20) + row as usize * 2);
        if index == 0xFFFF {
            return 0;
        }
        let list = read::<usize>(parts + 0x30) + usize::from(kind) * 16;
        usize::from(index) * read::<usize>(list + 8) + read::<usize>(list)
    }
}

/// Where a thing is: its place counts from its sector's, 32 wide.
#[inline]
#[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
unsafe fn world(at: usize) -> __m128 {
    unsafe {
        let local = _mm_load_ps((at + 0x70) as *const f32);
        let sectors = _mm_castps_si128(local);
        let sectors = _mm_cvtepi32_ps(_mm_srai_epi32::<16>(_mm_unpackhi_epi16(sectors, sectors)));
        let sectors = _mm_castpd_ps(_mm_permute_pd::<3>(_mm_castps_pd(sectors)));
        _mm_fmadd_ps(sectors, _mm_setr_ps(32.0, 32.0, 0.0, 0.0), local)
    }
}

/// The box around a thing (`title+0x4f2b110`).
#[inline]
#[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
unsafe fn bounds(object: usize, out: &mut [__m128; 2]) {
    unsafe {
        let base = base();
        let methods = read::<usize>(object);
        let whole = read::<usize>(methods + 0x238);
        if whole != base + 0x4F2_B110 {
            std::mem::transmute::<usize, Bounds>(whole)(object, out);
            return;
        }
        let of = read::<usize>(methods + 0x230);
        let local = if of == base + 0x4F2_B260 {
            read::<usize>(object + 0x20) + 0x30
        } else if of == base + 0x4F2_B280 {
            match part(read(object + 0x9C)) {
                0 => read::<usize>(object + 0x20) + 0x30,
                part => part + 0x20,
            }
        } else {
            std::mem::transmute::<usize, Bounds>(of)(object, out);
            out.as_ptr().addr()
        };
        let (low, high) = (read::<__m128>(local), read::<__m128>(local + 0x10));
        let half = _mm_set1_ps(0.5);
        let plain = _mm_castsi128_ps(_mm_set1_epi32(0x7FFF_FFFF));
        let axes = each!(3, [0x40, 0x50, 0x60], |at| {
            _mm_load_ps((object + at) as *const f32)
        });
        let middle = _mm_mul_ps(_mm_add_ps(high, low), half);
        let size = _mm_mul_ps(_mm_sub_ps(high, low), half);
        let splat = |value: __m128| {
            [
                _mm_permute_ps::<0x00>(value),
                _mm_permute_ps::<0x55>(value),
                _mm_permute_ps::<0xAA>(value),
            ]
        };
        let (at, by) = (splat(middle), splat(size));
        let center = _mm_fmadd_ps(at[0], axes[0], world(object));
        let center = _mm_fmadd_ps(axes[1], at[1], center);
        let center = _mm_fmadd_ps(axes[2], at[2], center);
        let steep = each!(3, axes, |axis| _mm_and_ps(axis, plain));
        let extent = _mm_mul_ps(by[0], steep[0]);
        let extent = _mm_fmadd_ps(by[1], steep[1], extent);
        let extent = _mm_fmadd_ps(by[2], steep[2], extent);
        *out = [_mm_sub_ps(center, extent), _mm_add_ps(center, extent)];
    }
}

impl Far {
    #[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
    unsafe fn now(main: u64, views: u64) -> Self {
        unsafe {
            let base = base();
            let camera = read::<i32>(base + CAMERA_INDEX) as isize * CAMERA_SIZE as isize;
            let at = read::<__m128>((base + CAMERAS + 0xF0).wrapping_add_signed(camera));
            let options: unsafe extern "win64" fn() -> usize = title_fn(0x4F2_B4A0);
            let options = options();
            let eye = |reach: f32| _mm_insert_ps::<0x30>(at, _mm_set_ss(reach));
            Self {
                views,
                loaders: read(base + LOADERS),
                main,
                eye: [eye(read(options + 0xE4)), eye(read(options + 0x11C))],
                reach: read(base + REACH),
            }
        }
    }

    #[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
    unsafe fn drops(&self, line: &Line, object: usize) -> bool {
        unsafe {
            let class = line.class();
            if class == 3 {
                let reach: Reach = title_fn(0x4F2_B550);
                if reach(object, line.views >> 8 & self.main != 0, self.reach) {
                    return true;
                }
            }
            let kept = line.tier() != 4
                || class == 4
                || class == 12 && read::<u8>(object + 0x95) & 0x20 != 0
                || read::<u8>(object + 0xB3) & 2 != 0;
            if kept {
                return false;
            }
            let mut space = [_mm_setzero_ps(); 2];
            bounds(object, &mut space);
            let [low, high] = space;
            let eye = self.eye[usize::from(read::<u8>(object + 0x94) & 1)];
            let half = _mm_set1_ps(0.5);
            let zero = _mm_setzero_ps();
            let plain = _mm_castsi128_ps(_mm_set1_epi32(0x7FFF_FFFF));
            let away = _mm_fnmadd_ps(_mm_add_ps(high, low), half, eye);
            let reach = _mm_mul_ps(eye, eye);
            let away = _mm_fmadd_ps(half, _mm_sub_ps(low, high), _mm_and_ps(plain, away));
            let away = _mm_max_ps(zero, away);
            let away = _mm_blend_ps::<8>(_mm_mul_ps(away, away), zero);
            let away = _mm_hadd_ps(away, away);
            let away = _mm_hadd_ps(away, away);
            let past = _mm_cmp_ps::<_CMP_NLE_US>(away, _mm_permute_ps::<0xFF>(reach));
            _mm_movemask_ps(past) != 0
        }
    }

    #[inline]
    #[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
    unsafe fn trim(&self, line: &mut Line, object: usize) {
        unsafe {
            if self.drops(line, object) {
                line.views &= !(self.views << 8);
                if line.views >> 8 & !self.loaders == 0 {
                    line.kind |= LOADING;
                }
            }
        }
    }
}

/// A thing that another stands for is seen.
#[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
unsafe fn proxy(object: usize) {
    unsafe {
        let find: unsafe extern "win64" fn(u32) -> usize = title_fn(0x25E_64F0);
        let found = find(read(object + 0x9C));
        if found != 0 {
            write(found + 0x2C, read::<u8>(found + 0x2C) | 4);
        }
    }
}

/// Keeps a thing that shows, or is near.
#[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
unsafe fn hold(line: &Line, object: usize, shown: bool) {
    unsafe {
        if !shown {
            let mut at = _mm_setzero_ps();
            let eye: Eye = title_fn(0x4F2_B0E0);
            let near: Near = title_fn(0x4F2_B390);
            eye(&mut at);
            if !near(&at, line.object, line.flags) {
                return;
            }
        }
        if object != 0 {
            let hold: Hold = title_fn(0x4F2_B340);
            hold(line.class() as u32, object);
        }
    }
}

/// Whether a thing of this class is one that is loaded, in this state.
#[inline]
#[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
fn loads(class: usize, state: u8) -> bool {
    class != 2 || state & 0x3E == 0x18
}

/// So many lines as the title takes at once, and asks for at their end.
#[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
unsafe fn chunk(lines: &mut [Line], masks: &Masks, viewer: &Viewer, pools: &mut [Pool; 16]) {
    unsafe {
        let base = base();
        let mut marks = Marks {
            words: 0,
            word: 0,
            bits: 0,
        };
        let mut asks = [const { std::mem::MaybeUninit::<Ask>::uninit() }; CHUNK];
        let mut makes = [const { std::mem::MaybeUninit::<Make>::uninit() }; CHUNK];
        let (mut asked, mut made) = (0, 0);
        let count = lines.len();
        for i in 0..count {
            if i + AHEAD < count {
                let next = lines.get_unchecked(i + AHEAD).object();
                if next != 0 {
                    for at in [0x20, 0x90, 0xC8] {
                        fetch(next.wrapping_add(at));
                    }
                }
            }
            let line = lines.get_unchecked_mut(i);
            let object = line.object();
            let shown = line.views >> 8;
            if shown & masks.far.views != 0 {
                masks.far.trim(line, object);
            }
            let shown = line.views >> 8;
            let class = line.class();
            if object != 0 && line.kind & LOADING != 0 {
                let fade = line.views as u8;
                if read::<u8>(object + 0x90) != fade {
                    write(object + 0x90, fade);
                }
                let state = read::<u8>(object + 0x94);
                if state & 0x40 != 0 {
                    write(object + 0x94, state & 0xBF);
                }
            }
            let main = shown & masks.main != 0;
            if main && line.kind & PROXIED != 0 {
                if object != 0 {
                    proxy(object);
                }
                line.flags &= !LIVE;
                continue;
            }
            let lit = shown & masks.lit != 0;
            if object != 0 {
                let pool = pools.get_unchecked_mut(class);
                if pool.first == 0 {
                    let at = read::<usize>(base + POOLS + class * 8);
                    *pool = Pool {
                        first: read(at),
                        div: FastDiv::new(read::<u32>(at + 8)),
                        marks_words: read::<usize>(base + MARKS + class * 16),
                    };
                }
                let index = pool.div.div((object - pool.first) as u64) as usize;
                let bits = 8
                    | u32::from(main)
                    | u32::from(lit) << 1
                    | u32::from(shown & masks.rest != 0) << 2;
                marks.add(pool.marks_words, index, bits);
            }
            if line.kind & HELD != 0 {
                hold(line, object, main || lit);
            }
            if object == 0 || STREAMED >> class & 1 == 0 {
                continue;
            }
            if read::<usize>(object + 0x28) != 0 {
                if RANKED >> class & 1 != 0 {
                    let rank = viewer.rank(line, object, main, viewer.flags, std::ptr::null_mut());
                    write(object + 0xC8, rank);
                }
                continue;
            }
            let model = read::<usize>(object + 0x20);
            if model == 0 || !loads(class, read(object + 0xB4)) {
                continue;
            }
            let state = read::<u8>(model + 0x84);
            let ready = state & 8 != 0;
            if !ready && state & 0x40 != 0 {
                continue;
            }
            let flags = if ready || line.kind & URGENT == 0 {
                viewer.flags
            } else {
                viewer.flags | 2
            };
            let mut skip = 0;
            let rank = viewer.rank(line, object, main, flags, &mut skip);
            let rank = if rank > 0.0 { rank } else { 0.0 };
            let least: f32 = read(base + LIMITS + usize::from(read::<u8>(object + 0x96) & 15) * 4);
            if least > rank || skip != 0 {
                continue;
            }
            if ready {
                makes[made].write(Make {
                    object,
                    rank,
                    rest: 0,
                });
                made += 1;
            } else {
                let owner = usize::from(read::<u8>(object + 0x30));
                let at = read::<usize>(base + POOLS + owner * 8);
                let index = (object - read::<usize>(at)) as u64 / u64::from(read::<u32>(at + 8));
                let index = index as u32 & LOCAL;
                let turn = read::<u32>(read::<usize>(at + 0x28) + index as usize * 4) << 5;
                asks[asked].write(Ask {
                    object,
                    id: (owner as u32 & 31) << 17 | index | turn & 0xFFC0_0000,
                    rank,
                    main: u8::from(line.views >> 8 & masks.loads != 0),
                    rest: [0; 7],
                });
                asked += 1;
            }
        }
        marks.flush();
        if asked != 0
            && let Some((at, room)) = ASKS.reserve(asked)
        {
            let to = read::<usize>(base + ASKED) as *mut Ask;
            std::ptr::copy_nonoverlapping(asks.as_ptr().cast(), to.add(at), room);
        }
        if made != 0
            && let Some((at, room)) = MAKES.reserve(made)
        {
            let to = (base + MADE) as *mut Make;
            std::ptr::copy_nonoverlapping(makes.as_ptr().cast(), to.add(at), room);
        }
    }
}

/// Which views are of which kind.
struct Masks {
    main: u64,
    lit: u64,
    rest: u64,
    loads: u64,
    far: Far,
}

/// # Safety
/// As the title calls its own, with these lines.
#[target_feature(enable = "avx2,fma,popcnt,bmi1,bmi2")]
pub(super) unsafe fn emit(lines: &mut [Line]) {
    unsafe {
        let base = base();
        let mask = |at: usize| AtomicU64::from_ptr((base + at) as *mut u64).load(Ordering::Relaxed);
        let main = mask(MAIN[0]) | mask(MAIN[1]);
        let distant = mask(DISTANT);
        let loader = for_each!(n in [0, 1] => read::<u8>(base + LOADER[n]) & 63);
        let masks = Masks {
            main,
            lit: mask(LIT[0]) | mask(LIT[1]),
            rest: distant | mask(CASCADES),
            loads: 1 << loader[0] | 1 << loader[1],
            far: Far::now(mask(MAIN[1]), distant),
        };
        let viewer = Viewer::now();
        let mut pools = [Pool {
            first: 0,
            div: FastDiv::new(1),
            marks_words: 0,
        }; 16];
        for part in lines.chunks_mut(CHUNK) {
            chunk(part, &masks, &viewer, &mut pools);
        }
    }
}

#[cfg(test)]
mod tests;
