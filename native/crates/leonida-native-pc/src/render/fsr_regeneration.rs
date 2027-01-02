//! AMD FSR Ray Regeneration ahead of FSR: AMD's network that takes the noise out of traced light, on the cards it is there for, Radeon RX 9000, and on no
//! other. Experimental: off until the player turns it on (`fsr_rr`, `LEONIDA_FSR_RR`).
//!
//! The usual engine has the same (`crates/leonida-gpu/src/regeneration.rs`, which says more): a program of ours takes the engine's picture apart with
//! the surfaces [`super::super::rr`] finds, the library cleans the two halves, and a second program brings back what that says of points that stand out.
//! The engine's own filters stay on. A picture without all of it goes to FSR as ever; what fails is said once, and FSR alone goes on.
//!
//! From an earlier port (GPL-3.0-or-later), checked against AMD's `ffx_denoiser.h` 1.2.1. Nobody here has seen it run.
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex, MutexGuard};

use super::super::left::Left;
use super::super::passes::{Is, Pass, plain, texture, turn};
use super::super::recorder::Renderer;
use super::super::rr;
use super::super::textures::Tex;
use super::super::{card, clock, hooks};
use super::*;

pub(super) const PART: &str = "amd_fidelityfx_denoiser_dx12.dll";

const EFFECT: u64 = 0x5_0000;
pub(super) const CREATE: u64 = EFFECT | 0x01;
const CLEAN: u64 = EFFECT | 0x41;
const DIFFUSE: u64 = EFFECT | 0x44;
const SPECULAR: u64 = EFFECT | 0x45;
/// The headers these descriptions are from: 1.2.1.
const HEADERS: u32 = 1 << 22 | 2 << 12 | 1;
/// The light that falls straight on a surface, scattered and mirrored.
const LIGHTS: u32 = 1 << 1 | 1 << 2;
const AFRESH: u32 = 1;
/// The surfaces' colours are given as they are, not their square roots.
const AS_THEY_ARE: u32 = 1 << 1;

#[repr(C)]
struct Create {
    header: Header,
    version: u32,
    size: [u32; 2],
    lights: u32,
    checkerboard: u32,
    flags: u32,
}

#[repr(C)]
struct Light {
    header: Header,
    noisy: Named,
    clean: Named,
    origin: u32,
}

#[repr(C)]
struct Clean {
    header: Header,
    list: *mut c_void,
    depth: Named,
    vectors: Named,
    normals: Named,
    specular: Named,
    diffuse: Named,
    vectors_scale: [f32; 3],
    jitter: [f32; 2],
    went: [f32; 3],
    of_world: Matrix,
    projection: Matrix,
    bounds: [f32; 2],
    size: [u32; 2],
    number: u32,
    flags: u32,
}

const _: () = {
    assert!(size_of::<Create>() == 40 && size_of::<Light>() == 120 && size_of::<Clean>() == 448);
    assert!(std::mem::offset_of!(Clean, vectors_scale) == 264 && std::mem::offset_of!(Clean, of_world) == 296);
};

type Matrix = [[f32; 4]; 4];

// ---- Whether --------------------------------------------------------------------------------------------------------------------------------

static ASKED: AtomicBool = AtomicBool::new(false);
/// Asked for, to be had, not given up: what recorders gather for it goes by this one word.
static ON: AtomicBool = AtomicBool::new(false);
/// Its version, or why it is not to be had. Nothing: the library was not asked yet.
static THERE: Mutex<Option<Result<String, String>>> = Mutex::new(None);
static GIVEN_UP: Mutex<Option<String>> = Mutex::new(None);
/// How the last picture went that it was asked for.
static LAST: Mutex<Option<Result<(), String>>> = Mutex::new(None);

fn held<T>(lock: &'static Mutex<T>) -> MutexGuard<'static, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

/// The player wants it, or not any more.
pub(crate) fn ask(on: bool) {
    if ASKED.swap(on, Relaxed) != on {
        *held(&LAST) = None;
        settle();
    }
}

fn settle() {
    let there = matches!(&*held(&THERE), Some(Ok(_)));
    ON.store(ASKED.load(Relaxed) && there && held(&GIVEN_UP).is_none(), Relaxed);
}

/// Whether it is to clean the pictures FSR makes larger.
#[inline]
pub(in super::super) fn on() -> bool {
    ON.load(Relaxed)
}

/// Whether these descriptions are those of a library with this version ("1.2.1"): 1.2 from its first correction on. A later one is not guessed at.
fn known(version: &str) -> bool {
    let last = version.split_whitespace().last().unwrap_or("").trim_start_matches('v');
    let mut parts = last.split('.').map(|part| part.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<u32>());
    matches!((parts.next(), parts.next(), parts.next()), (Some(Ok(1)), Some(Ok(2)), Some(Ok(patch))) if patch >= 1)
}

fn answer(card: bool, windows: Option<u32>, versions: &[String]) -> Result<String, String> {
    if !card {
        return Err("it needs an AMD Radeon RX 9000 card".into());
    }
    if windows.is_none_or(|build| build < 22000) {
        return Err("it needs Windows 11".into());
    }
    match versions.first() {
        None => Err(format!("AMD's library has none here: {PART} is missing beside {LIBRARY}, or the driver is too old")),
        Some(version) if known(version) => Ok(version.clone()),
        Some(version) => Err(format!("AMD's library has version {version}, and 1.2.1 is wanted")),
    }
}

/// The build of Windows.
fn windows_build() -> Option<u32> {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut [u32; 69]) -> i32;
    }
    // (Its size, two numbers, the build, the platform, and a text of 128 letters: 276 bytes.)
    let mut info = [0u32; 69];
    info[0] = 276;
    // SAFETY: a place as large as it says it is.
    (unsafe { RtlGetVersion(&mut info) } == 0).then_some(info[3])
}

/// The library is loaded, and has these versions of it for the card.
pub(super) fn offered(versions: impl FnOnce() -> Vec<String>) {
    let card = card::is_rx_9000();
    let there = answer(card, windows_build(), &if card { versions() } else { Vec::new() });
    if card {
        match &there {
            Ok(version) => tracing::info!("FSR Ray Regeneration: to be had, {version}"),
            Err(why) => tracing::info!("FSR Ray Regeneration: not to be had ({why})"),
        }
    }
    *held(&THERE) = Some(there);
    settle();
}

fn give_up(why: String) {
    tracing::warn!("FSR Ray Regeneration: given up until the game ends: {why}");
    *held(&GIVEN_UP) = Some(why);
    settle();
}

/// What it does now, for the menu.
pub(crate) fn status() -> Option<String> {
    if !ASKED.load(Relaxed) {
        return None;
    }
    Some(match (&*held(&THERE), &*held(&GIVEN_UP), &*held(&LAST)) {
        (Some(Err(why)), ..) => format!("No Ray Regeneration: {why}"),
        (None, ..) => "No Ray Regeneration: AMD's library is not loaded".into(),
        (_, Some(why), _) => format!("No Ray Regeneration: given up until the next start: {why}"),
        _ if !super::super::upscaler::is_fsr() => "No Ray Regeneration: FSR is not the upscaler".into(),
        (_, _, Some(Ok(()))) => "Ray Regeneration: cleans the pictures now".into(),
        (_, _, Some(Err(why))) => format!("No Ray Regeneration: {why}"),
        (_, _, None) => "Ray Regeneration: on, waits for the next picture".into(),
    })
}

fn went(how: Result<(), String>) {
    let mut last = held(&LAST);
    if last.as_ref() != Some(&how) {
        match &how {
            Ok(()) => tracing::info!("FSR Ray Regeneration: cleans the pictures now"),
            Err(why) => tracing::info!("FSR Ray Regeneration: a picture without it: {why}"),
        }
        *last = Some(how);
    }
}

// ---- What it is made of ---------------------------------------------------------------------------------------------------------------------

const SPLIT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/regeneration_split.dxil"));
const COMPOSE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/regeneration_compose.dxil"));
const LIT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
const FAR: DXGI_FORMAT = DXGI_FORMAT_R32_FLOAT;
const SPLIT_WORDS: usize = 9;

/// The library's context.
struct Cleaner {
    library: &'static Library,
    made: *mut c_void,
}

// SAFETY: the library's name for something, used by one thread at a time.
unsafe impl Send for Cleaner {}

impl Drop for Cleaner {
    /// (Only when the card is through with all it recorded: [`leave`].)
    fn drop(&mut self) {
        // SAFETY: made by the library, and nobody uses it any more.
        unsafe { (self.library.destroy)(&mut self.made, std::ptr::null()) };
    }
}

impl Cleaner {
    fn new(device: &ID3D12Device, size: [u32; 2]) -> Result<Cleaner, String> {
        let library = FSR.get().ok_or("AMD's library is not there")?;
        let mut backend = Backend { header: alone(BACKEND), device: device.as_raw() };
        let mut create = Create { header: Header { kind: CREATE, next: &mut backend.header }, version: HEADERS, size, lights: LIGHTS, checkerboard: 0, flags: 0 };
        let mut made = std::ptr::null_mut();
        let _makes = makes();
        // SAFETY: a chain of our descriptions, there for the call.
        match unsafe { (library.create)(&mut made, &mut create.header, std::ptr::null()) } {
            0 if !made.is_null() => Ok(Cleaner { library, made }),
            said => Err(format!("AMD's library refuses to make it for {size:?} ({said})")),
        }
    }
}

/// All that pictures of one size take.
struct Made {
    size: [u32; 2],
    split: Pass,
    compose: Pass,
    /// Of this picture and of the one before, in turn.
    depth: [ID3D12Resource; 2],
    vectors: ID3D12Resource,
    normals: ID3D12Resource,
    noisy: [ID3D12Resource; 2],
    clean: [ID3D12Resource; 2],
    out: ID3D12Resource,
    cleaner: Cleaner,
}

// SAFETY: D3D12's objects are free-threaded; the library's name is used by whoever has this.
unsafe impl Send for Made {}

impl Made {
    fn new(device: &ID3D12Device, size: [u32; 2]) -> Result<Made, String> {
        let lit = || texture(device, size, LIT);
        Ok(Made {
            size,
            split: Pass::new(device, SPLIT, SPLIT_WORDS as u32, 8, 5)?,
            compose: Pass::new(device, COMPOSE, 2, 10, 1)?,
            depth: [texture(device, size, FAR)?, texture(device, size, FAR)?],
            vectors: lit()?,
            normals: lit()?,
            noisy: [lit()?, lit()?],
            clean: [lit()?, lit()?],
            out: lit()?,
            cleaner: Cleaner::new(device, size)?,
        })
    }
}

/// Those nobody records with any more, which lists on their way may still use.
static LEFT: Left<Made> = Left::new("FSR Ray Regeneration");

/// What the card's memory gives for `size`: AMD's own table has 226 bytes a point for four lights, of which two are asked for; ours are 72, the guides 26.
fn weight(size: [u32; 2]) -> u64 {
    (64 << 20) + u64::from(size[0]) * u64::from(size[1]) * 298
}

// ---- A picture ------------------------------------------------------------------------------------------------------------------------------

/// What the library is told of a picture, and what the next one is measured against.
#[derive(Clone, Copy)]
struct Shot {
    of_world: Matrix,
    projection: Matrix,
    eye: [f32; 3],
    /// The camera's up and back axes in the world.
    axes: [[f32; 3]; 2],
    bounds: [f32; 2],
    jitter: [f32; 2],
    frame: u64,
    number: u32,
    size: [u32; 2],
}

impl Shot {
    /// Whether `before` is this one's history: the picture right before it, of the same size and lens, by a camera that neither jumped nor cut.
    fn follows(&self, before: &Shot) -> bool {
        let far: f32 = (0..3).map(|i| (self.eye[i] - before.eye[i]).powi(2)).sum();
        let turned = |axis: usize| -> f32 { (0..3).map(|i| self.axes[axis][i] * before.axes[axis][i]).sum() };
        let close = |now: f32, old: f32, by: f32| (now / old - 1.0).abs() < by;
        self.frame.checked_sub(before.frame).is_some_and(|gap| gap <= 2)
            && self.size == before.size
            && far < 25.0
            && turned(0) > 0.94
            && turned(1) > 0.94
            && (0..2).all(|i| close(self.projection[i][i], before.projection[i][i], 0.05) && close(self.bounds[i], before.bounds[i], 0.01))
    }

    fn words(&self, before: Option<&Shot>) -> [u32; SPLIT_WORDS] {
        let [w, h] = self.size;
        let old = before.unwrap_or(self);
        let f = f32::to_bits;
        [
            w,
            h,
            f(self.projection[2][2]),
            f(self.projection[3][2]),
            f(1.0 / w as f32),
            f(1.0 / h as f32),
            f(self.jitter[0] - old.jitter[0]),
            f(self.jitter[1] - old.jitter[1]),
            u32::from(before.is_some()),
        ]
    }
}

/// What the engine says of its picture beside the textures.
#[derive(Clone, Copy)]
pub(in super::super) struct Said {
    pub(in super::super) render: [u32; 2],
    pub(in super::super) jitter: [f32; 2],
    pub(in super::super) planes: [f32; 2],
    pub(in super::super) vectors_scale: [f32; 2],
    pub(in super::super) pre_exposure: f32,
    pub(in super::super) reset: bool,
    /// It names a texture for the brightness.
    pub(in super::super) exposure: bool,
    /// What its upscaler was made for.
    pub(in super::super) marks: u32,
}

/// Light, depth the other way round, brightness found by the upscaler, movement of the scene's size and without jitter: this title's.
const MARKS: u32 = 1 | 1 << 3 | 1 << 5;

impl Said {
    fn fits(&self) -> Result<(), String> {
        if self.marks != MARKS || self.vectors_scale != [1.0; 2] || self.pre_exposure != 1.0 || self.exposure {
            return Err("the engine asks for another kind of picture".into());
        }
        if self.render[0] > 3840 || self.render[1] > 2160 {
            return Err("the scene is larger than 3840x2160".into());
        }
        if !self.jitter.iter().all(|j| j.abs() <= 1.0) {
            return Err("the jitter is no point's".into());
        }
        Ok(())
    }
}

/// What stands between the pictures of one of the engine's upscalers.
#[derive(Default)]
pub(in super::super) struct Stage {
    made: Option<Made>,
    making: Option<Receiver<Result<Made, String>>>,
    before: Option<Shot>,
    number: u32,
}

/// Nobody records with these any more.
pub(in super::super) fn leave(stage: Stage) {
    LEFT.put(stage.made);
}

/// Those the card is through with go.
pub(in super::super) fn sweep() {
    drop(LEFT.done());
}

impl Stage {
    /// What there is of the engine's for the picture, if it is to be cleaned; else FSR gets it as it is.
    pub(in super::super) fn find(&mut self, renderer: &Renderer, said: &Said, depth: &Arc<Tex>, vectors: &Arc<Tex>) -> Option<rr::Found> {
        if !on() {
            if self.made.is_some() || self.making.is_some() {
                leave(std::mem::take(self));
                rr::leave();
            }
            return None;
        }
        let found = (|| {
            if !hooks::rays() {
                return Err("ray tracing is off".to_owned());
            }
            said.fits()?;
            self.ready(&renderer.device, said.render)?;
            let found = rr::surfaces(renderer, &rr::Wanted { render: said.render, jitter: said.jitter, depth, vectors, hdr: true, vectors_at_output: false })?;
            // (Another picture's camera would put every point elsewhere.)
            if found.exact { Ok(found) } else { Err("the camera of this picture is not found".into()) }
        })();
        match found {
            Ok(found) => Some(found),
            Err(why) => {
                self.before = None;
                went(Err(why));
                None
            }
        }
    }

    /// Makes what pictures of this size take, beside the game.
    fn ready(&mut self, device: &ID3D12Device, size: [u32; 2]) -> Result<(), String> {
        let not_yet = || Err("it is being made ready".to_owned());
        if let Some(coming) = &self.making {
            let made = match coming.try_recv() {
                Err(TryRecvError::Empty) => return not_yet(),
                Err(TryRecvError::Disconnected) => Err("what makes it ready stopped".to_owned()),
                Ok(made) => made,
            };
            self.making = None;
            match made {
                Ok(made) => self.made = Some(made),
                Err(why) => {
                    give_up(why.clone());
                    return Err(why);
                }
            }
        }
        if self.made.as_ref().is_some_and(|made| made.size == size) {
            return Ok(());
        }
        if self.made.is_some() {
            leave(std::mem::take(self));
        }
        if card::memory_used().zip(card::room()).is_some_and(|([used, _], room)| used + weight(size) > room) {
            return Err("the card has too little memory left".into());
        }
        let (tell, coming) = channel();
        let device = device.clone();
        match std::thread::Builder::new().name("fsr-regeneration".into()).spawn(move || drop(tell.send(Made::new(&device, size)))) {
            Ok(_) => self.making = Some(coming),
            Err(e) => give_up(format!("no thread for it: {e}")),
        }
        not_yet()
    }

    /// Records it into `list`, the engine's textures at home: the picture for FSR in place of the engine's, at home too. `None`: the engine's own stays.
    /// (The picture comes with the same without broken points, `clean.rs`, at home too: what is made here of a broken one is as broken.)
    pub(in super::super) fn record(&mut self, device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, found: &rr::Found, (color, sound): (&Tex, Option<&ID3D12Resource>), said: &Said, frame: u64) -> Option<ID3D12Resource> {
        let before = self.before.take();
        let made = self.made.as_mut().filter(|made| made.size == said.render)?;
        let mut go = || {
            let as_it_is = |t: &Tex, what: &str| t.view_format(0, false, 0).map(|f| plain(DXGI_FORMAT(f as i32))).ok_or_else(|| format!("{what} cannot be read"));
            let (depth, vectors) = found.depth_and_vectors();
            let pictures = [
                Some((sound.unwrap_or(&color.resource), as_it_is(color, "the picture")?)),
                Some((&depth.resource, as_it_is(depth, "depth")?)),
                Some((&vectors.resource, as_it_is(vectors, "movement")?)),
            ];
            let (guides, _) = rr::guides(device, list, found, said.render, &rr::Before { view: None, scale: [1.0; 2], traced: None })?;
            let [diffuse, specular, facing, _] = &guides;
            let now = Shot {
                of_world: found.view.of_world(),
                projection: found.view.projection,
                eye: found.view.place(),
                axes: found.view.up_and_back(),
                bounds: [said.planes[0].min(said.planes[1]), said.planes[0].max(said.planes[1])],
                jitter: said.jitter,
                frame,
                number: self.number,
                size: said.render,
            };
            let before = before.filter(|old| !said.reset && now.follows(old));
            let slot = now.number as usize & 1;
            let groups = said.render.map(|s| s.div_ceil(8));
            clock::part("Ray Regeneration");
            let apart = [&made.depth[slot], &made.vectors, &made.noisy[0], &made.noisy[1], &made.normals];
            apart.iter().for_each(|t| turn(list, t, Is::Home, Is::Written));
            let reads = [
                pictures[0],
                pictures[1],
                pictures[2],
                Some((diffuse, LIT)),
                Some((specular, LIT)),
                Some((facing, LIT)),
                Some((&made.depth[1 - slot], FAR)),
                Some((&found.colours().resource, DXGI_FORMAT_R8G8B8A8_UNORM)),
            ];
            let writes = [(apart[0], FAR), (apart[1], LIT), (apart[2], LIT), (apart[3], LIT), (apart[4], LIT)];
            made.split.run(device, list, &now.words(before.as_ref()), &reads, &writes, groups);
            apart.iter().for_each(|t| turn(list, t, Is::Written, Is::Read));
            let ours = [diffuse, specular];
            ours.iter().for_each(|t| turn(list, t, Is::Home, Is::Read));
            made.clean.iter().for_each(|t| turn(list, t, Is::Home, Is::Written));
            let answer = clean(made, list, &guides, &now, before.as_ref());
            made.clean.iter().for_each(|t| turn(list, t, Is::Written, Is::Home));
            ours.iter().for_each(|t| turn(list, t, Is::Read, Is::Home));
            apart.iter().for_each(|t| turn(list, t, Is::Read, Is::Home));
            if answer != 0 {
                give_up(format!("AMD's library refuses a picture ({answer})"));
                return Err("it failed".to_owned());
            }
            self.number = self.number.wrapping_add(1);
            self.before = Some(now);
            if before.is_none() {
                // (The first of a history: nothing says yet what stands out.)
                return Ok(None);
            }
            turn(list, &made.out, Is::Home, Is::Written);
            let reads = [
                pictures[0],
                Some((diffuse, LIT)),
                Some((specular, LIT)),
                Some((&made.normals, LIT)),
                Some((&made.depth[slot], FAR)),
                Some((&made.vectors, LIT)),
                Some((&made.noisy[0], LIT)),
                Some((&made.noisy[1], LIT)),
                Some((&made.clean[0], LIT)),
                Some((&made.clean[1], LIT)),
            ];
            made.compose.run(device, list, &said.render, &reads, &[(&made.out, LIT)], groups);
            turn(list, &made.out, Is::Written, Is::Home);
            Ok(Some(made.out.clone()))
        };
        match go() {
            Ok(picture) => {
                went(Ok(()));
                picture
            }
            Err(why) => {
                went(Err(why));
                None
            }
        }
    }

    /// FSR did not make the picture this one was for.
    pub(in super::super) fn missed(&mut self) {
        self.before = None;
    }
}

/// Where the camera was, seen from where it is.
fn moved(now: &Shot, before: Option<&Shot>) -> [f32; 3] {
    let old = before.unwrap_or(now);
    std::array::from_fn(|i| old.eye[i] - now.eye[i])
}

/// Records the library's part; its answer.
fn clean(made: &Made, list: &ID3D12GraphicsCommandList7, guides: &rr::Guides, now: &Shot, before: Option<&Shot>) -> u32 {
    let light = |kind, i: usize| Light { header: alone(kind), noisy: describe(&made.noisy[i], READ), clean: describe(&made.clean[i], WRITTEN), origin: 0 };
    let (mut diffuse, mut specular) = (light(DIFFUSE, 0), light(SPECULAR, 1));
    diffuse.header.next = &mut specular.header;
    let picture = Clean {
        header: Header { kind: CLEAN, next: &mut diffuse.header },
        list: list.as_raw(),
        depth: describe(&made.depth[now.number as usize & 1], READ),
        vectors: describe(&made.vectors, READ),
        normals: describe(&made.normals, READ),
        specular: describe(&guides[1], READ),
        diffuse: describe(&guides[0], READ),
        vectors_scale: [1.0; 3],
        jitter: now.jitter,
        went: moved(now, before),
        of_world: now.of_world,
        projection: now.projection,
        bounds: now.bounds,
        size: now.size,
        number: now.number,
        flags: AS_THEY_ARE | if before.is_none() { AFRESH } else { 0 },
    };
    // (It wants the place of its name, which it leaves as it is.)
    let mut name = made.cleaner.made;
    // SAFETY: a chain of our descriptions of textures that are there; an open list of ours.
    unsafe { (made.cleaner.library.dispatch)(&mut name, &picture.header) }
}

#[cfg(test)]
#[path = "fsr_regeneration_tests.rs"]
mod tests;
