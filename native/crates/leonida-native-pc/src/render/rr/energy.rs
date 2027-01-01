//! Mirrored light as bright as the engine makes it, for each point's own ray of this picture.
//!
//! The engine presses its samples together with `x / (1 + s * Y(x))` before it takes their mean, and spreads that again: a mean in which bright
//! samples weigh less. With its filters off, its resolve writes the samples as they are, and Ray Reconstruction takes their plain mean, which is
//! brighter where something bright is mirrored in part. So right behind the resolve each point's own sample is scaled by its weight among its
//! neighbours (`shaders/rr_energy.hlsl`); the mean is the engine's then, and each point still has a sample of its own.
//!
//! A sample that is endlessly bright counts as the brightest there is ([`endless`]), one that is no number as black.
//!
//! **Grain.** While the reflections are raw ([`super::raw`]) a point of a dull surface shows the average of the rays of its own surface around it, so
//! scaled, no wider than the surface spreads what it mirrors ([`Grain`]): the model leaves much of that grain at rest. What mirrors sharply stays as its
//! rays gave it. Six megabytes of the card's at 1707 x 960. (Origin: NOTICE.md.)
//!
//! A point without a ray of this picture keeps what the engine wrote. From an earlier port's `dlss/rr/energy.rs` (GPL-3.0-or-later).
use super::super::rays;
use super::super::records::Says;
use super::*;

/// The engine's resolve, and where its table names the samples, how surfaces are, and what it writes (twice the same).
const RESOLVED: u64 = 0x4031_c6c0_5fa7_ec48;
const SAMPLES: u32 = 6;
const MATERIAL: u32 = 12;
const LIT: [u32; 2] = [15, 17];
/// In the table every program can read: how bright the picture is taken, by what light is scaled, the frame's constants.
const EXPOSURE: u32 = 86;
const SCALES: u32 = 22;
const FRAME: u32 = 129;
/// In the frame's constants: the engine's two `s`, and how many neighbours it takes.
const PRESSED: [u64; 3] = [0x190, 0x90, 0x74];
/// In the resolve's own table: its camera, and how far the rays went.
const CAMERA: u32 = 1;
const WENT: u32 = 5;
/// Where the camera's eleven numbers begin: two that make depth a distance, and nine of the way through a point of the picture.
const WAY: u64 = 8;
/// The dispatch that begins the rays, and where it writes whose they are.
const BEGUN: u64 = TRACED[1];
const WHOSE: u32 = 17;
/// Red, green, blue, alpha in their places.
const PLAIN: u32 = 0x1688;

const PROGRAM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/rr_energy.dxil"));
const FIRST: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/rr_energy_grain.dxil"));
const WIDER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/rr_energy_wider.dxil"));
pub(super) const WORDS: usize = 8;
/// The most the engine's picture of mirrored light holds (9, 9, 9 and 5 bits).
pub(super) const BRIGHTEST: f32 = 65408.0;

/// What a sample without end becomes. `LEONIDA_NATIVE_RR_ENDLESS=0`: black, as it was. (Origin: NOTICE.md.)
fn endless() -> f32 {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var("LEONIDA_NATIVE_RR_ENDLESS").map_or(true, |v| v.trim() != "0")) { BRIGHTEST } else { 0.0 }
}

/// `LEONIDA_NATIVE_RR_RAW_GRAIN=0`: each point of a dull surface has its own ray alone, as it was.
fn grain() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_NATIVE_RR_RAW_GRAIN").map_or(true, |v| v.trim() != "0"))
}

/// Whose the rays are, as told last, and in which frame.
static RAYS: Mutex<Option<(u64, Weak<Tex>)>> = Mutex::new(None);

/// What the program reads and writes, and where the engine's scales are on the card (0: `words` have them).
pub(super) struct Lit<'a> {
    pub(super) samples: &'a Tex,
    pub(super) rays: &'a Tex,
    pub(super) material: (&'a Tex, u32),
    pub(super) exposure: &'a Tex,
    pub(super) lit: &'a Tex,
    pub(super) scales: u64,
    pub(super) words: [u32; WORDS],
    /// What the grain of dull surfaces is taken out by; nothing: it stays.
    pub(super) grain: Option<Grain<'a>>,
}

/// How far each point is and how far its ray went, and the camera's numbers from [`WAY`] on.
#[derive(Clone, Copy)]
pub(super) struct Grain<'a> {
    pub(super) depth: &'a Tex,
    pub(super) went: &'a Tex,
    pub(super) camera: Camera,
}

/// Where the camera's numbers are: on the card, at this address, or here.
#[derive(Clone, Copy)]
pub(super) enum Camera {
    At(u64),
    Here([f32; 11]),
}

impl Grain<'_> {
    /// `words` and the camera's, as the program has them.
    fn words(&self, words: &[u32; WORDS]) -> [u32; WORDS + 12] {
        let mut all = [0; WORDS + 12];
        all[..WORDS].copy_from_slice(words);
        let Camera::Here([near, bias, way @ ..]) = self.camera else { return all };
        for (axis, (numbers, last)) in way.chunks_exact(3).zip([near, bias, 1.0]).enumerate() {
            let to = WORDS + 4 * axis;
            all[to..to + 3].copy_from_slice(&[numbers[0], numbers[1], numbers[2]].map(f32::to_bits));
            all[to + 3] = last.to_bits();
        }
        all
    }
}

#[derive(Default)]
struct Average {
    passes: Option<[Pass; 2]>,
    /// The first average, of this size.
    made: Option<([u32; 2], ID3D12Resource)>,
    /// Those that lists on their way may still use.
    left: Vec<(Instant, ID3D12Resource)>,
}

/// What is made for one device. (The game has one. Tests have the card and the software adapter in one process, and what one of them made brings the
/// other's driver down.)
struct Kept {
    device: ID3D12Device,
    pass: Option<Pass>,
    average: Average,
}

// SAFETY: D3D12's objects are free-threaded.
unsafe impl Send for Kept {}

static KEPT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

/// What is kept for `device`, nothing yet for a new one.
fn kept_for<'a>(all: &'a mut Vec<Kept>, device: &ID3D12Device) -> &'a mut Kept {
    let at = all.iter().position(|k| k.device == *device).unwrap_or_else(|| {
        all.push(Kept { device: device.clone(), pass: None, average: Average::default() });
        all.len() - 1
    });
    &mut all[at]
}

impl Average {
    /// Has all of it made for a picture of `size`.
    fn ready(&mut self, device: &ID3D12Device, size: [u32; 2]) -> Result<(&mut [Pass; 2], &ID3D12Resource), String> {
        self.left.retain(|(since, _)| since.elapsed() < Duration::from_secs(5));
        if self.made.as_ref().is_some_and(|m| m.0 != size) {
            self.left.extend(self.made.take().map(|m| (Instant::now(), m.1)));
        }
        if self.passes.is_none() {
            let pass = |code, writes| Pass::with_buffers(device, code, WORDS as u32 + 12, 6, writes, [2, 0]);
            self.passes = Some([pass(FIRST, 2)?, pass(WIDER, 1)?]);
        }
        if self.made.is_none() {
            self.made = Some((size, texture(device, size, DXGI_FORMAT_R32_UINT)?));
        }
        match (&mut self.passes, &self.made) {
            (Some(passes), Some((_, made))) => Ok((passes, made)),
            _ => Err("no average".into()),
        }
    }
}

/// Records it; all textures are at home, before and after.
pub(super) fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, l: &Lit) -> Result<(), String> {
    clock::part("how bright mirrored light is");
    let format = |t: &Tex, asked: u32| t.view_format(asked, false, 0).map(|f| DXGI_FORMAT(f as i32)).ok_or("a texture cannot be read");
    let reads = [
        Some((&l.samples.resource, format(l.samples, 0)?)),
        Some((&l.rays.resource, format(l.rays, 42)?)),
        Some((&l.material.0.resource, format(l.material.0, l.material.1)?)),
        Some((&l.exposure.resource, format(l.exposure, 0)?)),
    ];
    let groups = size(l.lit).map(|s| s.div_ceil(16));
    let lit = (&l.lit.resource, DXGI_FORMAT_R32_UINT);
    let mut all = held(&KEPT);
    let kept = kept_for(&mut all, device);
    if let Some(grain) = &l.grain {
        let ([first, wider], between) = kept.average.ready(device, size(l.lit))?;
        let more = [Some((&grain.depth.resource, format(grain.depth, 0)?)), Some((&grain.went.resource, format(grain.went, 0)?))];
        let [samples, rays, material, exposure] = reads;
        let (words, average) = (grain.words(&l.words), (between, DXGI_FORMAT_R32_UINT));
        let buffers = [l.scales, if let Camera::At(at) = grain.camera { at } else { 0 }];
        turn(list, lit.0, Is::Home, Is::Written);
        turn(list, between, Is::Home, Is::Written);
        first.run_with(device, list, &words, &[samples, rays, material, exposure, more[0], more[1]], &[lit, average], &buffers, groups);
        turn(list, lit.0, Is::Written, Is::Written);
        turn(list, between, Is::Written, Is::Read);
        wider.run_with(device, list, &words, &[Some(average), rays, material, exposure, more[0], more[1]], &[lit], &buffers, groups);
        turn(list, between, Is::Read, Is::Home);
        turn(list, lit.0, Is::Written, Is::Home);
        return Ok(());
    }
    let pass = &mut kept.pass;
    if pass.is_none() {
        *pass = Some(Pass::with_buffers(device, PROGRAM, WORDS as u32, 4, 1, [1, 0])?);
    }
    let pass = pass.as_mut().ok_or("no program")?;
    turn(list, lit.0, Is::Home, Is::Written);
    pass.run_with(device, list, &l.words, &reads, &[lit], &[l.scales], groups);
    turn(list, lit.0, Is::Written, Is::Home);
    Ok(())
}

impl Recorder {
    /// The rays begin here: whose they are is kept for the resolve.
    ///
    /// # Safety
    /// As [`Recorder::tell_of_rays`].
    pub(super) unsafe fn rays_begin(&mut self, pipe: Pipe) {
        if self.hashes()[0] != Some(BEGUN) {
            return;
        }
        // SAFETY: the caller's.
        if let Some(Says::Unordered { resource, .. }) = unsafe { self.says(pipe, 1, WHOSE) }
            && let Some(tex) = self.shared().textures.get(resource.object)
        {
            *held(&RAYS) = Some((self.shared().space.frames(), Arc::downgrade(&tex)));
        }
    }

    /// Behind a dispatch: was it the engine's resolve, what it wrote is made as bright as the engine makes it.
    ///
    /// # Safety
    /// As [`Recorder::dispatch`], right behind it, with nothing more to come into its list: that ends here.
    pub(in crate::render) unsafe fn even_out(&mut self, pipe: Pipe) {
        if self.hashes()[0] != Some(RESOLVED) || !filters::raw() {
            return;
        }
        static SAID: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
        // SAFETY: the caller's.
        match unsafe { self.evened(pipe) } {
            Ok(()) if !SAID[0].swap(true, Relaxed) => tracing::info!("Ray Reconstruction: mirrored light is as bright as the engine makes it"),
            Err(why) if !SAID[1].swap(true, Relaxed) => tracing::warn!("Ray Reconstruction: mirrored light may be too bright: {why}"),
            _ => {}
        }
    }

    unsafe fn evened(&mut self, pipe: Pipe) -> Result<(), String> {
        // SAFETY: the caller's, all the way down.
        unsafe {
            let r = self.shared();
            let mut seen = |slot: u8, entry: u32, written: bool| match self.says(pipe, slot, entry) {
                Some(Says::Shader { resource, desc }) if !written => r.textures.get(resource.object).map(|t| (t, desc)),
                Some(Says::Unordered { resource, desc }) if written => r.textures.get(resource.object).map(|t| (t, desc)),
                _ => None,
            };
            let missing = |what: &str| format!("{what} not found");
            let (samples, _) = seen(1, SAMPLES, false).ok_or_else(|| missing("its samples are"))?;
            let (material, shown) = seen(1, MATERIAL, false).ok_or_else(|| missing("how surfaces are is"))?;
            let [lit, again] = LIT.map(|entry| seen(1, entry, true).map(|t| t.0));
            let lit = lit.zip(again).filter(|(a, b)| a.id == b.id && a.id != samples.id).ok_or_else(|| missing("what the engine writes is"))?.0;
            let (exposure, _) = seen(0, EXPOSURE, false).ok_or_else(|| missing("how bright the picture is taken is"))?;
            let grained = super::raw() && grain();
            let more = if grained { seen(DEPTH.0, DEPTH.1, false).zip(seen(1, WENT, false)).map(|((depth, _), (went, _))| (depth, went)) } else { None };
            let now = r.space.frames();
            let rays = held(&RAYS).as_ref().filter(|(frame, _)| now.abs_diff(*frame) <= 1).and_then(|(_, t)| Tex::still(t)).ok_or_else(|| missing("whose the rays are is"))?;
            let of = size(&lit);
            if [&samples, &material, &rays].iter().any(|t| size(t) != of) {
                return Err(format!("the engine writes {of:?}, from {:?}, {:?} and {:?}", size(&samples), size(&material), size(&rays)));
            }
            if lit.view_format(42, true, 0) != Some(42) || rays.view_format(42, false, 0) != Some(42) {
                return Err("its textures are of other formats".into());
            }

            let Some(Says::Constant { address, size: bytes }) = self.says(pipe, 0, FRAME) else { return Err(missing("the frame's constants are")) };
            let number = |address: u64| {
                let mut v = [0u8; 4];
                r.space.read(address, v.as_mut_ptr(), 4).then(|| u32::from_le_bytes(v))
            };
            let frame = r.space.title_address(address);
            let mut words = [0; WORDS];
            for (word, at) in words.iter_mut().zip(PRESSED) {
                *word = (at + 4 <= u64::from(bytes)).then(|| number(frame + at)).flatten().ok_or_else(|| missing("the frame's constants are"))?;
            }
            let (format, mapping) = shown.map_or((0, PLAIN), |d| (d[0], d[2]));
            (words[3], words[7]) = (mapping, endless().to_bits());
            // By what light is scaled: the card may have written it, so it is read there if memory of the card's shows it.
            let (scales, _) = self.bytes_said(pipe, 0, SCALES).filter(|(_, bytes)| *bytes >= 8).ok_or_else(|| missing("by what light is scaled is"))?;
            let at = if scales % 4 == 0 && r.space.backed(scales, 8) { r.space.va(scales) } else { 0 };
            if at == 0 {
                let [Some(a), Some(b)] = [0, 4].map(|n| number(scales + n)) else { return Err(missing("by what light is scaled is")) };
                (words[4], words[5], words[6]) = (a, b, 1);
            }

            // (A buffer that is read, not constants: on the card where memory of its shows it, as the scales.)
            let shown = if more.is_some() { self.bytes_said(pipe, 1, CAMERA).filter(|(_, bytes)| *bytes >= WAY + 44) } else { None };
            let camera = shown.and_then(|(address, _)| {
                let from = address + WAY;
                if from % 4 == 0 && r.space.backed(from, 44) {
                    return Some(Camera::At(r.space.va(from)));
                }
                let mut numbers = [0u8; 44];
                r.space.read(from, numbers.as_mut_ptr(), 44).then(|| Camera::Here(std::array::from_fn(|i| f32::from_le_bytes(std::array::from_fn(|b| numbers[4 * i + b])))))
            });
            let grain = more.as_ref().filter(|(depth, went)| size(depth) == of && size(went) == of).zip(camera);
            let grain = grain.map(|((depth, went), camera)| Grain { depth, went, camera });
            if grained {
                static SAID: AtomicBool = AtomicBool::new(false);
                if !SAID.swap(true, Relaxed) {
                    match &grain {
                        Some(g) => tracing::info!(went = g.went.format, "Ray Reconstruction: dull surfaces show the average of their rays"),
                        None => tracing::warn!("Ray Reconstruction: dull surfaces keep their grain: their depth, how far their rays went or the camera is not found"),
                    }
                }
            }

            let mut done = Err("there is no list".to_owned());
            let mut all = vec![samples.clone(), material.clone(), exposure.clone(), rays.clone(), lit.clone()];
            if let Some((depth, went)) = more.as_ref().filter(|_| grain.is_some()) {
                all.extend([depth.clone(), went.clone()]);
            }
            let l = Lit { samples: &samples, rays: &rays, material: (&material, format), exposure: &exposure, lit: &lit, scales: at, words, grain };
            self.aside(&all, |list| {
                rays::barrier(list);
                done = record(&r.device, list, &l);
                if l.grain.is_some() && done.is_err() {
                    // (Nothing of it is in the list yet.)
                    done = record(&r.device, list, &Lit { grain: None, ..l });
                }
            });
            done
        }
    }
}
