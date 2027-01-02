//! Broken points (not a number, or endless) taken out of the picture and of how things moved, before an upscaler gets them. It would spread one over those
//! around it and keep it: black or grey squares that stay for some frames.
//!
//! The rule began as the usual engine's (`crates/leonida-gpu`, upscaler_clean.rs), on by itself there too. `shaders/clean.hlsl` looks further for a sound
//! point, 16 away at the most, and gives an endless one the brightest of those beside it. The engine's textures are never written: the upscaler gets
//! copies, in which every sound point is the engine's to the bit. How many broken ones there were stands in the log, which every report has in it.
//! `LEONIDA_NATIVE_RENDER_CLEAN=0`: the engine's own; `=show`: the picture's broken points in colours, no number magenta and endless cyan.
//!
//! With Ray Reconstruction and raw reflections, which are off by themselves, the picture does not come by here (`dlss.rs`, `by_rays`): `rr::light` makes
//! one by the same rule (`shaders/broken.hlsli`). Nothing of it is counted or shown then, only how things moved. With Ray Reconstruction alone it does come by.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::clock;
use super::dlss::held;
use super::left::Left;
use super::passes::{Is, Pass, Seen, texture, turn};
use super::sheet::buffer;

const PROGRAM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/clean.dxil"));
/// The card is through with a copy of the counts made so long ago. (If it is not, what is read are those of a
/// copy before, and the next time has the rest; in place of the first copy it is whatever the new buffer held, which [`Tally::take`] finds out.)
const GONE: Duration = Duration::from_secs(5);
/// The log is told of broken points once in so long.
const SAYS: Duration = Duration::from_secs(60);
/// And so often that there are none.
const SAYS_NONE: Duration = Duration::from_secs(600);
/// How each line of this begins in the log.
const SAID: &str = "PC renderer: what the upscaler gets:";
/// What the program adds to (`NONE` to `MOVED` there).
const COUNTS: usize = 6;
/// Behind them `LAST` and `WHERE`.
const WORDS: usize = 8;

/// A texture of ours, and what it was made for.
struct Copy {
    of: ([u32; 2], DXGI_FORMAT),
    ours: ID3D12Resource,
}

/// How many broken points there were. The program adds to its counts and nobody sets them back; they are copied to where the processor reads them once in
/// [`GONE`], and read so long after that: nothing waits for the card.
struct Counted {
    on_card: ID3D12Resource,
    back: ID3D12Resource,
    copied: Option<Copied>,
    /// What was looked at since.
    looks: [u32; 2],
    /// Of the whole run.
    pictures: u32,
    tally: Tally,
}

/// The last copy of the counts.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Copied {
    when: Instant,
    /// What was looked at since the copy before.
    looks: [u32; 2],
    /// How much of a picture was drawn.
    drawn: [u32; 2],
}

/// What was read of them.
struct Tally {
    began: Instant,
    /// What they were as they were read last. None: not read yet. They need not begin at nought: Windows' software card gave a new buffer with an old picture
    /// in it, and the log would have told of a thousand million broken points.
    before: Option<[u32; COUNTS]>,
    /// How often a picture was looked at in the whole run, and how things moved.
    looked: [u64; 2],
    /// Pictures with a broken point in the whole run.
    with: u64,
    /// A reading rose and was taken: the counts do begin where they were said to.
    proved: bool,
    since: Since,
    /// When the log was told last, and whether it was of broken points.
    said: Option<(Instant, bool)>,
    /// How long after the first picture one was broken, at the most.
    first: Option<Duration>,
}

/// What there was since the log was told last.
#[derive(Clone, Copy, Default)]
struct Since {
    /// How often a picture was looked at, and how things moved.
    looks: [u32; 2],
    counts: [u64; COUNTS],
}

#[derive(Default)]
struct Kept {
    pass: Option<Pass>,
    counted: Option<Counted>,
    /// The picture's and the movement's.
    copies: [Option<Copy>; 2],
}

// SAFETY: D3D12's objects are free-threaded.
unsafe impl Send for Kept {}
// SAFETY: as above.
unsafe impl Send for Copy {}

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);
/// Those that lists on their way may still use.
static LEFT: Left<Copy> = Left::new("broken points");
static REFUSED: AtomicBool = AtomicBool::new(false);

/// What becomes of a broken point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Stays,
    Goes,
    /// The picture's get a colour to be seen by.
    Shown,
}

fn way(switch: Option<&str>) -> Way {
    match switch.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off" | "false") => Way::Stays,
        Some("show") => Way::Shown,
        _ => Way::Goes,
    }
}

fn asked() -> Way {
    static ASKED: OnceLock<Way> = OnceLock::new();
    *ASKED.get_or_init(|| {
        let way = way(std::env::var("LEONIDA_NATIVE_RENDER_CLEAN").ok().as_deref());
        match way {
            Way::Stays => tracing::info!("{SAID} broken points stay in it, and nobody counts them (LEONIDA_NATIVE_RENDER_CLEAN=0)"),
            Way::Shown => tracing::info!("{SAID} the picture's broken points in colours, no number magenta, endless cyan (LEONIDA_NATIVE_RENDER_CLEAN=show)"),
            Way::Goes => {}
        }
        way
    })
}

/// Whether points of this format can be broken: only floats can.
fn can_break(format: DXGI_FORMAT) -> bool {
    matches!(
        format,
        DXGI_FORMAT_R11G11B10_FLOAT | DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R32G32B32A32_FLOAT | DXGI_FORMAT_R16G16_FLOAT | DXGI_FORMAT_R32G32_FLOAT
    )
}

/// Records it into `list`, which is open: what the upscaler is to get in the place of the picture and of how things moved, both at home as the engine's are.
/// None: the engine's own. (`given`: none for one the upscaler does not get. `drawn`: how much of each is of this frame.)
pub(super) fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, given: [Option<Seen>; 2], drawn: [[u32; 2]; 2]) -> [Option<ID3D12Resource>; 2] {
    let way = asked();
    if way == Way::Stays || REFUSED.load(Relaxed) {
        return [None, None];
    }
    match held(&KEPT).get_or_insert_default().record(device, list, given, drawn, way == Way::Shown) {
        Ok(ours) => ours,
        Err(why) => {
            tracing::warn!("PC renderer: broken points stay in what the upscaler gets until the next start: {why}");
            REFUSED.store(true, Relaxed);
            [None, None]
        }
    }
}

impl Since {
    /// The line for the log. (`first`: of the tally. `place`: where one was in the last picture that had any. `drawn`: how large that was.)
    fn line(&self, first: Option<Duration>, place: u32, drawn: [u32; 2]) -> String {
        let [picture, moves] = self.looks;
        let [none, endless, far, black, with, moved] = self.counts;
        // (Where the card came to a copy later than [`GONE`] its looks were told before its counts. Each picture counted was looked at.)
        let picture = u64::from(picture).max(with);
        let of_picture = match (picture, with) {
            (0, _) => "the picture is not looked at (with raw reflections it never is)".to_owned(),
            (_, 0) => format!("no broken point in {picture} pictures"),
            _ => format!(
                "broken points in {with} of {picture} pictures, the run's first within {} s of its first picture, the last around {},{} of {}x{}: {none} no number, \
                 {endless} endless; {far} of them with no sound one where 2.2.6 and 2.2.7 looked, up to 4 points away (black there), {black} with none up to 16 (black still)",
                first.unwrap_or_default().as_secs_f32().ceil(),
                place & 0xffff,
                place >> 16,
                drawn[0],
                drawn[1]
            ),
        };
        let of_moves = match (moves, moved) {
            (0, _) => "how things moved is not looked at".to_owned(),
            (_, 0) => "none in how things moved".to_owned(),
            _ => format!("{moved} in how things moved"),
        };
        format!("{SAID} {of_picture}; {of_moves} (LEONIDA_NATIVE_RENDER_CLEAN)")
    }
}

impl Tally {
    fn new(began: Instant) -> Tally {
        Tally { began, before: None, looked: [0; 2], with: 0, proved: false, since: Since::default(), said: None, first: None }
    }

    /// Takes in what the program's words were as they were copied, and gives what the log is to be told of it now: that there are broken points at once and
    /// then once in [`SAYS`], that there are none after as long and then once in [`SAYS_NONE`]. (The counts go round at 2^32. More than that between two
    /// copies takes a picture broken all over, in 4K at over 100 a second: the log then says too few.)
    fn take(&mut self, words: [u32; WORDS], copied: Copied, now: Instant) -> Option<String> {
        let counts: [u32; COUNTS] = std::array::from_fn(|n| words[n]);
        self.looked = [0, 1].map(|n| self.looked[n] + u64::from(copied.looks[n]));
        // (The first copy, behind the first picture, says where they begin: that picture is told of in no line.)
        let before = self.before.replace(counts)?;
        let new: [u64; COUNTS] = std::array::from_fn(|n| u64::from(counts[n].wrapping_sub(before[n])));
        let [none, endless, far, black, with, moved] = new;
        // (Numbers that cannot be: more pictures with a broken point than there were pictures, broken points in none, more far from a sound one than there are,
        // or some in how things moved where nobody looked at that. Then the beginning was read before the card had written it, after a stall, and old memory was
        // behind it: they begin here. It is asked only until the beginning has proved itself: later it could but throw true counts away.)
        let cannot_be = self.with + with > self.looked[0] || (with == 0) != (none + endless == 0) || far > none + endless || black > far || moved != 0 && self.looked[1] == 0;
        if !self.proved && cannot_be {
            return None;
        }
        self.proved |= with != 0;
        self.with += with;
        self.since.counts.iter_mut().zip(new).for_each(|(sum, new)| *sum += new);
        self.since.looks = [0, 1].map(|n| self.since.looks[n] + copied.looks[n]);
        // (`PICTURES` of the program.)
        if self.since.counts[4] != 0 && self.first.is_none() {
            self.first = Some(copied.when - self.began);
        }
        let broken = self.since.counts != [0; COUNTS];
        let due = match self.said {
            None => broken || now - self.began >= SAYS,
            Some((_, false)) if broken => true,
            Some((said, _)) => now - said >= if broken { SAYS } else { SAYS_NONE },
        };
        due.then(|| {
            self.said = Some((now, broken));
            std::mem::take(&mut self.since).line(self.first, words[7], copied.drawn)
        })
    }
}

impl Counted {
    fn new(device: &ID3D12Device) -> Result<Counted, String> {
        let [on_card, back] = [D3D12_HEAP_TYPE_DEFAULT, D3D12_HEAP_TYPE_READBACK].map(|kind| buffer(device, 256, kind));
        Ok(Counted { on_card: on_card?, back: back?, copied: None, looks: [0; 2], pictures: 0, tally: Tally::new(Instant::now()) })
    }

    /// The program's words, of which the card made its last copy long ago.
    fn read(&self) -> Option<[u32; WORDS]> {
        let mut p = std::ptr::null_mut();
        // SAFETY: a readback buffer of ours, larger than that. (Mapped, it waits for nobody.)
        unsafe {
            self.back.Map(0, None, Some(&mut p)).ok()?;
            let words = p.cast::<[u32; WORDS]>().read_unaligned();
            self.back.Unmap(0, None);
            Some(words)
        }
    }

    /// Behind the runs of a frame.
    fn follow(&mut self, list: &ID3D12GraphicsCommandList7, drawn: [u32; 2]) -> Option<String> {
        let now = Instant::now();
        if self.copied.is_some_and(|copied| now - copied.when < GONE) {
            return None;
        }
        let line = self.copied.and_then(|copied| self.read().and_then(|words| self.tally.take(words, copied, now)));
        let turned = |[before, after]: [(D3D12_BARRIER_SYNC, D3D12_BARRIER_ACCESS); 2]| {
            let barrier = D3D12_GLOBAL_BARRIER { SyncBefore: before.0, SyncAfter: after.0, AccessBefore: before.1, AccessAfter: after.1 };
            let group = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &barrier } };
            // SAFETY: an open list of ours; the barrier lives for the call.
            unsafe { list.Barrier(&[group]) };
        };
        let (counts, copies) = (
            (D3D12_BARRIER_SYNC_COMPUTE_SHADING, D3D12_BARRIER_ACCESS_UNORDERED_ACCESS),
            (D3D12_BARRIER_SYNC_COPY, D3D12_BARRIER_ACCESS_COPY_SOURCE),
        );
        turned([counts, copies]);
        // SAFETY: an open list of ours, buffers that stay for the run.
        unsafe { list.CopyBufferRegion(&self.back, 0, &self.on_card, 0, 4 * WORDS as u64) };
        turned([copies, counts]);
        self.copied = Some(Copied { when: now, looks: std::mem::take(&mut self.looks), drawn });
        line
    }
}

impl Kept {
    fn record(
        &mut self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList7,
        given: [Option<Seen>; 2],
        drawn: [[u32; 2]; 2],
        shown: bool,
    ) -> Result<[Option<ID3D12Resource>; 2], String> {
        drop(LEFT.done());
        // (The card's clock names it: it runs in every frame.)
        clock::part("the cleaning");
        if self.pass.is_none() {
            self.pass = Some(Pass::with_buffers(device, PROGRAM, 6, 1, 1, [0, 1])?);
        }
        if self.counted.is_none() {
            self.counted = Some(Counted::new(device)?);
        }
        let (pass, counted) = (self.pass.as_mut().ok_or("no program")?, self.counted.as_mut().ok_or("no counts")?);
        // SAFETY: a plain question.
        let counts = unsafe { counted.on_card.GetGPUVirtualAddress() };
        let mut made = [None, None];
        for (n, given) in given.into_iter().enumerate() {
            let Some((theirs, format)) = given.filter(|given| can_break(given.1)) else { continue };
            // SAFETY: a plain question.
            let desc = unsafe { theirs.GetDesc() };
            let of = ([desc.Width as u32, desc.Height], format);
            if self.copies[n].as_ref().is_some_and(|copy| copy.of != of) {
                LEFT.put(self.copies[n].take());
            }
            if self.copies[n].is_none() {
                self.copies[n] = Some(Copy { of, ours: texture(device, of.0, format)? });
            }
            let Some(Copy { ours, .. }) = &self.copies[n] else { continue };
            turn(list, theirs, Is::Home, Is::Read);
            turn(list, ours, Is::Home, Is::Written);
            counted.pictures += u32::from(n == 0);
            // (`COLOUR` and `SHOWN` of the program.)
            let words = [of.0[0], of.0[1], drawn[n][0], drawn[n][1], u32::from(n == 0) | u32::from(shown) << 1, counted.pictures];
            pass.run_with(device, list, &words, &[Some((theirs, format))], &[(ours, format)], &[counts], of.0.map(|s| s.div_ceil(8)));
            counted.looks[n] += 1;
            turn(list, ours, Is::Written, Is::Home);
            turn(list, theirs, Is::Read, Is::Home);
            made[n] = Some(ours.clone());
        }
        if made.iter().any(Option::is_some)
            && let Some(line) = counted.follow(list, drawn[0])
        {
            tracing::info!("{line}");
        }
        clock::part("what the upscaler gets");
        Ok(made)
    }
}

#[cfg(test)]
mod tests {
    use super::super::generate::{self, plain as described};
    use super::super::testgpu::{Gpu, committed};
    use super::*;

    const SIZE: [u32; 2] = [64, 64];
    const PITCH: u32 = 1024;
    const COLOUR: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;
    const MOVES: DXGI_FORMAT = DXGI_FORMAT_R32G32_FLOAT;
    const PLAIN: [f32; 4] = [0.5, 0.25, 0.125, 1.0];
    const NONE: f32 = f32::NAN;
    const ENDLESS: f32 = f32::INFINITY;
    /// What a count is that stands in an old picture: 0.5.
    const OLD: u32 = 0x3f00_0000;

    fn points() -> impl Iterator<Item = (u32, u32)> {
        (0..SIZE[0]).flat_map(|x| (0..SIZE[1]).map(move |y| (x, y)))
    }

    fn filled(gpu: &Gpu, format: DXGI_FORMAT, texel: &dyn Fn(u32, u32) -> Vec<f32>) -> ID3D12Resource {
        filled_with(gpu, format, &|x, y| texel(x, y).iter().flat_map(|v| v.to_le_bytes()).collect())
    }

    fn filled_with(gpu: &Gpu, format: DXGI_FORMAT, texel: &dyn Fn(u32, u32) -> Vec<u8>) -> ID3D12Resource {
        let to = generate::texture(&gpu.device, &described(SIZE, format, D3D12_RESOURCE_FLAG_NONE)).unwrap();
        let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(PITCH * SIZE[1]), D3D12_RESOURCE_FLAG_NONE);
        let mut rows = vec![0u8; (PITCH * SIZE[1]) as usize];
        for (x, y) in points() {
            let words = texel(x, y);
            let at = (PITCH * y) as usize + x as usize * words.len();
            rows[at..at + words.len()].copy_from_slice(&words);
        }
        gpu.write_buffer(&buffer, 0, &rows);
        gpu.copy_rows(&to, &buffer, format, SIZE, PITCH, true);
        // (A copy leaves a texture where a copy writes.) SAFETY: an open list, a texture that is there.
        gpu.run(|list| unsafe { super::super::fsr::generated::old(list, &[&to], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON) });
        to
    }

    /// The floats of a texture, `PITCH / 4` in a row.
    fn read(gpu: &Gpu, of: &ID3D12Resource, format: DXGI_FORMAT) -> Vec<f32> {
        rows(gpu, of, format).chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()
    }

    /// Its bytes, `PITCH` in a row.
    fn rows(gpu: &Gpu, of: &ID3D12Resource, format: DXGI_FORMAT) -> Vec<u8> {
        let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(PITCH * SIZE[1]), D3D12_RESOURCE_FLAG_NONE);
        gpu.copy_rows(of, &buffer, format, SIZE, PITCH, false);
        gpu.read_buffer(&buffer, 0, u64::from(PITCH * SIZE[1]))
    }

    /// Both through the program, of which so much is drawn: what comes out, and what was counted (no number, endless, more than 4 away, more than 16, pictures,
    /// movement).
    fn through(gpu: &Gpu, given: [Option<Seen>; 2], drawn: [[u32; 2]; 2], shown: bool) -> ([Option<ID3D12Resource>; 2], [u32; COUNTS]) {
        let (mut kept, mut got) = (begun(gpu, 0), Ok([None, None]));
        gpu.run(|list| got = kept.record(&gpu.device, list, given, drawn, shown));
        let words = words(gpu, &kept);
        (got.unwrap(), std::array::from_fn(|n| words[n]))
    }

    /// With counts that begin there.
    fn begun(gpu: &Gpu, at: u32) -> Kept {
        let counted = Counted::new(&gpu.device).unwrap();
        gpu.write_buffer(&counted.on_card, 0, &[at; WORDS].map(u32::to_le_bytes).concat());
        Kept { counted: Some(counted), ..Kept::default() }
    }

    /// All the program's words as they are on the card.
    fn words(gpu: &Gpu, kept: &Kept) -> [u32; WORDS] {
        let words = gpu.read_buffer(&kept.counted.as_ref().unwrap().on_card, 0, 4 * WORDS as u64);
        std::array::from_fn(|n| u32::from_le_bytes(words[4 * n..][..4].try_into().unwrap()))
    }

    /// A picture through the program: its points, and what was counted.
    fn cleaned(gpu: &Gpu, shown: bool, texel: &dyn Fn(u32, u32) -> [f32; 4]) -> (Vec<[f32; 4]>, [u32; COUNTS]) {
        let picture = filled(gpu, COLOUR, &|x, y| texel(x, y).to_vec());
        let ([Some(clean), None], counts) = through(gpu, [Some((&picture, COLOUR)), None], [SIZE; 2], shown) else { panic!("not the picture alone") };
        (read(gpu, &clean, COLOUR).chunks_exact(4).map(|p| p.try_into().unwrap()).collect(), counts)
    }

    fn at(x: u32, y: u32) -> usize {
        (SIZE[0] * y + x) as usize
    }

    /// A broken point of the picture becomes the mean of those around it but for the brightest, one of the movement stands still, and all others are the
    /// engine's to the bit, one below nought too.
    #[test]
    fn broken_points_go_and_nothing_else() {
        let Some(gpu) = Gpu::get() else { return };
        let of_picture = |x: u32, y: u32| match (x, y) {
            (5, 5) => vec![NONE, 1.0, 1.0, 1.0],
            (6, 5) => vec![90.0, 90.0, 90.0, 1.0],
            (12, 3) => vec![-0.25, 0.5, f32::MIN_POSITIVE, 0.0],
            _ => PLAIN.to_vec(),
        };
        let of_moves = |x: u32, y: u32| if (x, y) == (9, 2) { vec![ENDLESS, 3.0] } else { vec![x as f32 - 4.0, y as f32 * 0.5] };
        let (picture, moves) = (filled(&gpu, COLOUR, &of_picture), filled(&gpu, MOVES, &of_moves));
        let mut got = [None, None];
        gpu.run(|list| got = record(&gpu.device, list, [Some((&picture, COLOUR)), Some((&moves, MOVES))], [SIZE; 2]));
        let [Some(clean), Some(steady)] = &got else { panic!("nothing was made") };
        let (clean, steady) = (read(&gpu, clean, COLOUR), read(&gpu, steady, MOVES));
        for (x, y) in points() {
            let at = |n: u32| (PITCH / 4 * y + x * n) as usize;
            let wanted = if (x, y) == (5, 5) { PLAIN.to_vec() } else { of_picture(x, y) };
            assert_eq!(clean[at(4)..at(4) + 4], wanted[..], "{x} {y}");
            let wanted = if (x, y) == (9, 2) { vec![0.0, 3.0] } else { of_moves(x, y) };
            assert_eq!(steady[at(2)..at(2) + 2], wanted[..], "{x} {y}");
        }
        // What can hold no such point is the engine's own.
        gpu.run(|list| got = record(&gpu.device, list, [Some((&picture, DXGI_FORMAT_R8G8B8A8_UNORM)), None], [SIZE; 2]));
        assert!(got.iter().all(Option::is_none));
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    /// A broken patch of 3, 10 and 20 points across, in the middle of the picture and at its edges, gets the colour around it, and each point is counted as
    /// what it is: those, too, that 2.2.6 and 2.2.7 made black. In a corner only two sides have sound points: there a patch of 20 stays black where they are
    /// more than 16 away.
    #[test]
    fn a_patch_gets_the_colour_around_it_instead_of_black() {
        let Some(gpu) = Gpu::get() else { return };
        for broken in [NONE, ENDLESS] {
            for wide in [3u32, 10, 20] {
                let end = SIZE[0] - wide;
                for from in [[22, 22], [0, 22], [end, 22], [22, 0], [22, end], [0, 0], [end, end]] {
                    let inside = |x: u32, y: u32| x.wrapping_sub(from[0]) < wide && y.wrapping_sub(from[1]) < wide;
                    // (How far it is to the nearest side that is not the picture's own.)
                    let away = |x: u32, y: u32| [x, y].iter().zip(from).flat_map(|(&p, from)| [(from > 0).then(|| p - from + 1), (from < end).then(|| from + wide - p)]).flatten().min().unwrap();
                    let (got, counts) = cleaned(&gpu, false, &|x, y| if inside(x, y) { [1.0, broken, 1.0, 1.0] } else { PLAIN });
                    let (mut far, mut black) = (0, 0);
                    for (x, y) in points() {
                        let is_black = inside(x, y) && away(x, y) > 16;
                        far += u32::from(inside(x, y) && away(x, y) > 4);
                        black += u32::from(is_black);
                        let wanted = if is_black { [0.0, 0.0, 0.0, 1.0] } else { PLAIN };
                        assert_eq!(got[at(x, y)], wanted, "{broken}, {wide} wide from {from:?}: {x} {y}");
                    }
                    // (By hand, in the middle: none of 3, 2 x 2 of 10, 12 x 12 of 20.)
                    assert!(from != [22, 22] || (far, black) == ([0, 4, 144][[3, 10, 20].iter().position(|w| *w == wide).unwrap()], 0));
                    let all = wide * wide;
                    let wanted = if broken.is_nan() { [all, 0, far, black, 1, 0] } else { [0, all, far, black, 1, 0] };
                    assert_eq!(counts, wanted, "{broken}, {wide} wide from {from:?}");
                }
            }
        }
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    /// The same picture gives the same colours to the bit, however often, and none of a patch is darker or brighter than the sound points within 16 of it. Where
    /// it lies a point further in the next picture, over an even slope, none changes by more than the slope does over those.
    #[test]
    fn a_filled_patch_is_steady_from_one_picture_to_the_next() {
        let Some(gpu) = Gpu::get() else { return };
        // (Any light, a lone point of it fifty times as bright.)
        let any = |x: u32, y: u32| {
            let n = (y * SIZE[0] + x).wrapping_mul(0x9E37_79B1) >> 20;
            [0.25 + n as f32 / 4096.0, 0.5, 0.125, 1.0].map(|v| if n.is_multiple_of(97) { v * 50.0 } else { v })
        };
        for broken in [NONE, ENDLESS] {
            let inside = |x: u32, y: u32| (22..42).contains(&x) && (22..42).contains(&y);
            let picture = |x: u32, y: u32| if inside(x, y) { [broken; 4] } else { any(x, y) };
            // (Pictures of one run, which the program knows apart.)
            let given = filled(&gpu, COLOUR, &|x, y| picture(x, y).to_vec());
            let mut kept = Kept::default();
            let [first, second, third] = [0; 3].map(|_| {
                let mut got = [None, None];
                gpu.run(|list| got = kept.record(&gpu.device, list, [Some((&given, COLOUR)), None], [SIZE; 2], false).unwrap());
                let [Some(clean), None] = got else { panic!("not the picture alone") };
                read(&gpu, &clean, COLOUR).chunks_exact(4).map(|p| p.try_into().unwrap()).collect::<Vec<[f32; 4]>>()
            });
            for other in [second, third] {
                assert!(first.iter().flatten().zip(other.iter().flatten()).all(|(a, b)| a.to_bits() == b.to_bits()), "{broken}");
            }
            for (x, y) in points().filter(|(x, y)| inside(*x, *y)) {
                let near = points().filter(|(a, b)| !inside(*a, *b) && a.abs_diff(x).max(b.abs_diff(y)) <= 16).map(|(a, b)| any(a, b)[0]);
                let (least, most) = near.fold((f32::MAX, 0.0f32), |(least, most), v| (least.min(v), most.max(v)));
                let red = first[at(x, y)][0];
                assert!((least * 0.9999..=most * 1.0001).contains(&red), "{broken}, {x} {y}: {red}, not from {least} to {most}");
            }
            let slope = |from: u32| cleaned(&gpu, false, &|x, y| if (from..from + 20).contains(&x) && (22..42).contains(&y) { [broken; 4] } else { [1.0 + x as f32 / 64.0; 4] }).0;
            let (before, after) = (slope(22), slope(23));
            let changes = points().filter(|(x, y)| (23..42).contains(x) && (22..42).contains(y)).map(|(x, y)| (before[at(x, y)][0] - after[at(x, y)][0]).abs() * 64.0);
            // (Worked out apart from this: 10.3 steps of the slope, and 24 for endless light, which takes the brightest.)
            let most = changes.fold(0.0f32, f32::max);
            assert!(most > 1.0 && most < if broken.is_nan() { 10.5 } else { 24.5 }, "{broken}: {most} steps of the slope");
        }
    }

    /// Where every point is broken there is nothing to take, and what comes out is black, not broken. A picture without a broken point counts none.
    #[test]
    fn a_picture_all_broken_is_black_and_a_sound_one_counts_nothing() {
        let Some(gpu) = Gpu::get() else { return };
        let all = SIZE[0] * SIZE[1];
        for (broken, wanted) in [(NONE, [all, 0, all, all, 1, 0]), (ENDLESS, [0, all, all, all, 1, 0])] {
            let (got, counts) = cleaned(&gpu, false, &|_, _| [broken; 4]);
            assert!(got.iter().all(|p| *p == [0.0; 4]), "{broken}");
            assert_eq!(counts, wanted, "{broken}");
        }
        let (got, counts) = cleaned(&gpu, false, &|_, _| PLAIN);
        assert!(got.iter().all(|p| *p == PLAIN) && counts == [0; COUNTS], "{counts:?}");
    }

    /// Between two colours, 20 points wide and with a lamp beside it, a patch gets what is beside each point: worked out by hand.
    #[test]
    fn a_patch_between_two_colours_gets_those_beside_it() {
        let Some(gpu) = Gpu::get() else { return };
        const DARK: [f32; 4] = [0.25, 0.5, 0.125, 1.0];
        const BRIGHT: [f32; 4] = [3.75, 2.25, 1.0, 1.0];
        const LAMP: [f32; 4] = [64.0, 32.0, 16.0, 1.0];
        // A point, what it gets as no number, and as endless light.
        let wanted = [
            // One away: at the left edge, at the right one, there beside the lamp, and at the upper one with two dark ones and a bright one above it.
            ((22, 31), DARK, DARK),
            ((41, 35), BRIGHT, BRIGHT),
            ((41, 30), BRIGHT, LAMP),
            ((31, 22), DARK, BRIGHT),
            // Four away: near two corners, and in line with the lamp.
            ((24, 24), DARK, DARK),
            ((39, 24), BRIGHT, BRIGHT),
            ((38, 30), BRIGHT, LAMP),
            // Sixteen away, in the middle: five dark ones and three bright ones, of which one is left out.
            ((31, 31), [1.25, 1.0, 0.375, 1.0], BRIGHT),
        ];
        for broken in [NONE, ENDLESS] {
            let picture = |x: u32, y: u32| match (x, y) {
                (22..42, 22..42) => [1.0, broken, 1.0, 1.0],
                (42, 30) => LAMP,
                (..32, _) => DARK,
                _ => BRIGHT,
            };
            let (got, counts) = cleaned(&gpu, false, &picture);
            assert_eq!(counts, if broken.is_nan() { [400, 0, 144, 0, 1, 0] } else { [0, 400, 144, 0, 1, 0] });
            for ((x, y), of_none, of_endless) in wanted {
                let (got, wanted) = (got[at(x, y)], if broken.is_nan() { of_none } else { of_endless });
                assert!(got.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 1e-4), "{broken}, {x} {y}: {got:?}, not {wanted:?}");
            }
        }
    }

    /// The same in the formats the engine has for its picture: a sound point comes out to the bit, whatever it holds, and a broken patch gets the colour
    /// around it.
    #[test]
    fn in_the_formats_of_the_engines_picture_too() {
        let Some(gpu) = Gpu::get() else { return };
        // (From halves: a small float is the upper bits of one, without its sign.)
        let small = |h: [u16; 4]| {
            let [r, g, b, _] = h.map(|h| u32::from(h & 0x7fff));
            (r >> 4 | g >> 4 << 11 | b >> 5 << 22).to_le_bytes().to_vec()
        };
        let halves = |h: [u16; 4]| h.iter().flat_map(|h| h.to_le_bytes()).collect::<Vec<u8>>();
        const AROUND: [u16; 4] = [0x3800, 0x3400, 0x3000, 0x3c00];
        let formats: [(DXGI_FORMAT, &dyn Fn([u16; 4]) -> Vec<u8>); 2] = [(DXGI_FORMAT_R11G11B10_FLOAT, &small), (DXGI_FORMAT_R16G16B16A16_FLOAT, &halves)];
        for (format, point) in formats {
            for broken in [0x7e00, 0x7c00] {
                let inside = |x: u32, y: u32| (10..20).contains(&x) && (10..20).contains(&y);
                let sound = |x: u32, y: u32| match (x, y) {
                    (..30, ..30) => point(AROUND),
                    // Black, the least and the most light a point can hold: none of them is a broken one.
                    (_, 40) => point([[0, 0x8000, 1, 0x7bff, 0xfbff, 0x0400][x as usize % 6]; 4]),
                    // Any bits that are a number.
                    _ => point(std::array::from_fn(|n| {
                        let any = ((y * SIZE[0] + x) * 4 + n as u32).wrapping_mul(0x9E37_79B1) >> 16;
                        if any & 0x7c00 == 0x7c00 { any as u16 & !0x4000 } else { any as u16 }
                    })),
                };
                let picture = filled_with(&gpu, format, &|x, y| if inside(x, y) { point([0x3c00, broken, 0x3c00, 0x3c00]) } else { sound(x, y) });
                let ([Some(clean), None], counts) = through(&gpu, [Some((&picture, format)), None], [SIZE; 2], false) else { panic!("not the picture alone") };
                assert_eq!(counts, if broken == 0x7e00 { [100, 0, 4, 0, 1, 0] } else { [0, 100, 4, 0, 1, 0] }, "{format:?}");
                let rows = rows(&gpu, &clean, format);
                for (x, y) in points() {
                    let wanted = if inside(x, y) { point(AROUND) } else { sound(x, y) };
                    let at = (PITCH * y) as usize + x as usize * wanted.len();
                    assert_eq!(rows[at..at + wanted.len()], wanted, "{format:?}, {broken:#x}: {x} {y}");
                }
            }
        }
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    /// Where less than the texture is drawn, what is broken beyond it comes out sound and is not counted, and gives no colour to what is drawn. How things
    /// moved can be as large as what the upscaler makes: it has a border of its own.
    #[test]
    fn what_lies_beyond_the_picture_is_not_counted() {
        let Some(gpu) = Gpu::get() else { return };
        let picture = filled(&gpu, COLOUR, &|x, _| if x < 30 { PLAIN.to_vec() } else if x == 32 { vec![9.0; 4] } else { vec![NONE; 4] });
        let moves = filled(&gpu, MOVES, &|x, _| if x < 40 { vec![1.0; 2] } else { vec![NONE; 2] });
        for (wide, counted) in [(48, 8), (40, 0)] {
            let given = [Some((&picture, COLOUR)), Some((&moves, MOVES))];
            let ([Some(clean), Some(steady)], counts) = through(&gpu, given, [[32, SIZE[1]], [wide, SIZE[1]]], false) else { panic!("not both") };
            let points: Vec<[f32; 4]> = read(&gpu, &clean, COLOUR).chunks_exact(4).map(|p| p.try_into().unwrap()).collect();
            assert!(points.iter().flatten().chain(&read(&gpu, &steady, MOVES)).all(|v| v.is_finite()));
            // (The sound column beside the last one that is drawn lies beyond it.)
            assert_eq!([30, 31].map(|x| points[at(x, 8)]), [[0.5, 0.25, 0.125, 0.0]; 2]);
            // (Of the picture two columns that are drawn are broken, of the movement eight or none.)
            assert_eq!(counts, [2 * SIZE[1], 0, 0, 0, 1, counted * SIZE[1]]);
        }
    }

    /// Endless light gets the brightest sound colour beside it, no number and endless darkness the mean without it; to be seen, each kind has a colour, at
    /// least twice as bright as what is around it.
    #[test]
    fn endless_light_takes_the_brightest_beside_it() {
        let Some(gpu) = Gpu::get() else { return };
        const LAMP: [f32; 4] = [8.0, 6.0, 4.0, 1.0];
        let picture = |x: u32, y: u32| match (x, y) {
            (10, 10) => [ENDLESS, 1.0, 1.0, 1.0],
            (30, 10) => [NONE, ENDLESS, 1.0, 1.0],
            (50, 10) => [f32::NEG_INFINITY, 1.0, 1.0, 1.0],
            (11, 10) | (31, 10) | (51, 10) => LAMP,
            _ => PLAIN,
        };
        let (got, counts) = cleaned(&gpu, false, &picture);
        assert_eq!([10, 30, 50].map(|x| got[at(x, 10)]), [LAMP, PLAIN, PLAIN]);
        assert_eq!(counts, [2, 1, 0, 0, 1, 0]);
        let (got, again) = cleaned(&gpu, true, &picture);
        assert_eq!([10, 30, 50].map(|x| got[at(x, 10)]), [[0.0, 16.25, 16.25, 1.0], [1.25, 0.0, 1.25, 1.0], [1.25, 0.0, 1.25, 1.0]]);
        assert_eq!(again, counts);
        for (x, y) in points().filter(|p| ![(10, 10), (30, 10), (50, 10)].contains(p)) {
            assert_eq!(got[at(x, y)], picture(x, y), "{x} {y}");
        }
    }

    /// The counts go on from one frame to the next, from wherever the card's memory stood when they were begun. Those of the copy before are read as the next
    /// one is made, and go to the log with how much was looked at until then: the first says where they begin.
    #[test]
    fn the_counts_go_on_from_where_they_stood_and_come_back() {
        let Some(gpu) = Gpu::get() else { return };
        let picture = filled(&gpu, COLOUR, &|x, y| if (x, y) == (7, 9) { vec![NONE; 4] } else { PLAIN.to_vec() });
        let moves = filled(&gpu, MOVES, &|x, y| if (x, y) == (1, 1) { vec![NONE; 2] } else { vec![0.0; 2] });
        // (Nought, an old picture's float, and so near the end that they go round.)
        for stood in [0, OLD, u32::MAX] {
            let mut kept = begun(&gpu, stood);
            for frame in 1..=3u32 {
                // (As if the copy before were long ago.)
                if let Some(copied) = kept.counted.as_mut().and_then(|counted| counted.copied.as_mut()) {
                    copied.when -= GONE;
                }
                gpu.run(|list| drop(kept.record(&gpu.device, list, [Some((&picture, COLOUR)), Some((&moves, MOVES))], [SIZE, [32, 32]], false).unwrap()));
                let counted = kept.counted.as_ref().unwrap();
                assert_eq!(counted.copied.map(|c| (c.looks, c.drawn)), Some(([1, 1], SIZE)), "{stood:#x}, frame {frame}");
                let after = |frames: u32| [1, 0, 0, 0, 1, 1].map(|n: u32| stood.wrapping_add(n * frames));
                let [a, b, c, d, e, f] = after(frame);
                assert_eq!(counted.read(), Some([a, b, c, d, e, f, frame, 9 << 16 | 7]), "{stood:#x}, frame {frame}");
                let told = &counted.tally;
                assert_eq!((told.before, told.said.map(|said| said.1)), ((frame > 1).then(|| after(frame - 1)), (frame == 3).then_some(true)), "{stood:#x}, frame {frame}");
            }
        }
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    /// A picture counts once, however many points of it are broken, and only if one is; the last that had any says where one of them was.
    #[test]
    fn a_picture_with_broken_points_counts_once() {
        let Some(gpu) = Gpu::get() else { return };
        let sound = filled(&gpu, COLOUR, &|_, _| PLAIN.to_vec());
        let one = filled(&gpu, COLOUR, &|x, y| if (x, y) == (37, 21) { vec![NONE; 4] } else { PLAIN.to_vec() });
        let many = filled(&gpu, COLOUR, &|x, y| if x > 50 && y > 40 { vec![ENDLESS; 4] } else { PLAIN.to_vec() });
        let mut kept = begun(&gpu, 0);
        let mut after = |picture: &ID3D12Resource| {
            gpu.run(|list| drop(kept.record(&gpu.device, list, [Some((picture, COLOUR)), None], [SIZE; 2], false).unwrap()));
            let [.., pictures, _, last, place] = words(&gpu, &kept);
            (pictures, last, [place & 0xffff, place >> 16])
        };
        assert_eq!(after(&sound), (0, 0, [0, 0]));
        assert_eq!(after(&one), (1, 2, [37, 21]));
        assert_eq!(after(&sound), (1, 2, [37, 21]));
        let (pictures, last, [x, y]) = after(&many);
        assert_eq!((pictures, last, x > 50 && y > 40), (2, 4, true));
        assert_eq!(after(&one), (3, 5, [37, 21]));
    }

    /// The log hears of broken points at once, even right behind a word that there were none, and then once a minute, with all there were in between. Without
    /// any it hears that after a minute and then every ten: a report says by itself how long there were none.
    #[test]
    fn the_log_is_told_once_in_a_while() {
        let began = Instant::now();
        let after = |seconds: u64| began + Duration::from_secs(seconds);
        // (The copy that is read was made five seconds before.)
        // (And the counts stood at an old picture's floats.)
        let take = |tally: &mut Tally, words: [u32; WORDS], looks: [u32; 2], seconds: u64| {
            let words = std::array::from_fn(|n| if n < COUNTS { words[n].wrapping_add(OLD) } else { words[n] });
            tally.take(words, Copied { when: after(seconds - 5), looks, drawn: [1920, 1080] }, after(seconds))
        };
        let new = || {
            let mut tally = Tally::new(began);
            assert_eq!(take(&mut tally, [0; 8], [1, 1], 5), None, "where they begin");
            tally
        };
        let mut tally = new();
        let place = 402 << 16 | 845;
        assert_eq!(take(&mut tally, [0; 8], [300, 300], 30), None);
        let line = take(&mut tally, [0; 8], [300, 300], 60).unwrap();
        assert!(line.ends_with("no broken point in 600 pictures; none in how things moved (LEONIDA_NATIVE_RENDER_CLEAN)"), "{line}");
        let line = take(&mut tally, [30, 4, 20, 2, 5, 0, 700, place], [100, 100], 65).unwrap();
        assert_eq!(
            line,
            "PC renderer: what the upscaler gets: broken points in 5 of 100 pictures, the run's first within 60 s of its first picture, the last around 845,402 of \
             1920x1080: 30 no number, 4 endless; 20 of them with no sound one where 2.2.6 and 2.2.7 looked, up to 4 points away (black there), 2 with none up to 16 \
             (black still); none in how things moved (LEONIDA_NATIVE_RENDER_CLEAN)"
        );
        assert_eq!(take(&mut tally, [31, 4, 20, 2, 6, 0, 710, place], [100, 100], 70), None);
        // (A count goes round at 2^32.)
        assert_eq!(take(&mut tally, [u32::MAX, 4, 20, 2, 7, 0, 720, place], [100, 100], 75), None);
        let line = take(&mut tally, [9, 4, 20, 2, 8, 7, 730, place], [100, 100], 125).unwrap();
        assert!(line.contains(&format!("in 3 of 300 pictures, the run's first within 60 s of its first picture, the last around 845,402 of 1920x1080: {} no number, 0 endless; 0 of them", (1u64 << 32) + 9 - 30)), "{line}");
        assert!(line.contains("; 7 in how things moved"), "{line}");
        // (Only how things moved.)
        let line = take(&mut tally, [9, 4, 20, 2, 8, 9, 730, place], [100, 100], 185).unwrap();
        assert!(line.contains("no broken point in 100 pictures; 2 in how things moved"), "{line}");
        assert_eq!(take(&mut tally, [9, 4, 20, 2, 8, 9, 730, place], [100, 100], 784), None, "nothing new");
        let line = take(&mut tally, [9, 4, 20, 2, 8, 9, 730, place], [100, 100], 785).unwrap();
        assert!(line.contains("no broken point in 200 pictures; none in how things moved"), "{line}");
        // The card came late to a copy: 300 pictures were told as sound before the counts of 320 of them and others came.
        let mut late = new();
        assert!(take(&mut late, [0; 8], [300, 300], 60).unwrap().contains("no broken point in 300 pictures"));
        let line = take(&mut late, [900, 0, 0, 0, 320, 0, 321, place], [300, 300], 65).unwrap();
        assert!(line.contains("broken points in 320 of 320 pictures"), "{line}");
        // The beginning was read before the card had written it, and behind it stood an old picture: nothing is told of that, and the counts begin there.
        let mut early = Tally::new(began);
        let mut raw = |words: [u32; WORDS], seconds: u64| early.take(words, Copied { when: after(seconds - 5), looks: [300, 300], drawn: [1920, 1080] }, after(seconds));
        assert_eq!(raw([0; 8], 5), None);
        assert_eq!(raw([OLD, 7, OLD, 0, OLD, 7, OLD, OLD], 65), None);
        let line = raw([OLD + 30, 7, OLD, 0, OLD + 2, 7, 900, place], 70).unwrap();
        assert!(line.contains("broken points in 2 of 300 pictures") && line.contains(": 30 no number, 0 endless; 0 of them"), "{line}");
        // (Or broken points in no picture, or the old memory in one of the other words alone. What was told of sound pictures before stays.)
        for old in [[5, 0, 0, 0, 0, 0], [0, 0, OLD, 0, 0, 0], [0, 0, 0, OLD, 0, 0], [5, 0, 5, 6, 1, 0], [0, 0, 0, 0, 0, OLD]] {
            let mut early = Tally::new(began);
            let looks = if old[5] == 0 { [300, 300] } else { [300, 0] };
            let mut raw = |words: [u32; COUNTS], seconds: u64| {
                let words = std::array::from_fn(|n| if n < COUNTS { words[n] } else { 0 });
                early.take(words, Copied { when: after(seconds - 5), looks, drawn: [1920, 1080] }, after(seconds))
            };
            assert_eq!([raw([0; 6], 5), raw([0; 6], 30), raw(old, 62)], [None, None, None], "{old:?}");
            let line = raw(old, 67).unwrap();
            assert!(line.contains("no broken point in 600 pictures"), "{old:?}: {line}");
        }
        // Every picture is broken, and two of them are counted twice, as where two frames' runs lay over each other. Nothing of that is thrown away.
        let mut all = new();
        assert!(take(&mut all, [900, 0, 0, 0, 300, 0, 301, place], [300, 300], 65).is_some());
        let line = take(&mut all, [1800, 0, 0, 0, 602, 0, 601, place], [300, 300], 125).unwrap();
        assert!(line.contains("broken points in 302 of 302 pictures") && line.contains(": 900 no number"), "{line}");
        let mut moves_alone = new();
        assert_eq!(take(&mut moves_alone, [0; 8], [0, 100], 59), None);
        let line = take(&mut moves_alone, [0; 8], [0, 100], 60).unwrap();
        assert!(line.contains("the picture is not looked at (with raw reflections it never is); none in how things moved"), "{line}");
    }

    /// The card's clock names the cleaning by itself, and what comes behind it is not taken for it.
    #[test]
    fn the_cards_clock_has_a_name_for_it() {
        let Some(gpu) = Gpu::get() else { return };
        let (picture, moves) = (filled(&gpu, COLOUR, &|_, _| PLAIN.to_vec()), filled(&gpu, MOVES, &|_, _| vec![0.0; 2]));
        let mut kept = Kept::default();
        let names = clock::names_in(&gpu, |list| {
            let made = kept.record(&gpu.device, list, [Some((&picture, COLOUR)), Some((&moves, MOVES))], [SIZE; 2], false).unwrap();
            assert!(made.iter().all(Option::is_some));
        });
        assert_eq!(names, ["lists of our own", "our own: the cleaning", "our own: what the upscaler gets"]);
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
        // (All of its work lies between the two: names alone would be the same behind it.)
        let source = include_str!("clean.rs");
        let source = &source[..source.find("\nmod tests {").expect("the tests")];
        let places = ["clock::part(\"the cleaning\")", "pass.run_with(", "counted.follow(", "clock::part(\"what the upscaler gets\")"].map(|call| {
            assert_eq!(source.matches(call).count(), 1, "{call}");
            source.find(call)
        });
        assert!(places.is_sorted(), "{places:?}");
    }

    #[test]
    fn the_switch_takes_it_off_or_shows_it() {
        assert_eq!([Some("0"), Some(" OFF "), Some("false")].map(way), [Way::Stays; 3]);
        assert_eq!([None, Some("1"), Some(""), Some("anything")].map(way), [Way::Goes; 4]);
        assert_eq!([Some("show"), Some(" Show ")].map(way), [Way::Shown; 2]);
    }
}
