//! NVIDIA's DLSS in the place of the engine's upscaler, and the engine's calls to it, which go on to AMD's FSR if that is to do it ([`super::fsr`]).
//!
//! The engine can hand its picture to an upscaler that is not its own ([`super::upscaler`]: which, and how large the engine draws for it). It then
//! calls four functions of a library of AMD's (their descriptions are public: `ffx_api.h`, `ffx_upscale.h`). Those four are here and are answered by
//! DLSS, which is recorded in a list of ours where the engine's call stands ([`Recorder::aside`]). The library with NVIDIA's part of it comes with the
//! driver and is called through its exports (`nvsdk_ngx.h`); nothing of it is in this program. From an earlier port's `dlss.rs` (GPL-3.0-or-later).
use std::collections::HashMap;
use std::ffi::{CStr, c_void};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::clean;
use super::clock;
use super::drops;
use super::fsr;
use super::left::Left;
use super::neural;
use super::passes::{Is, plain, turn};
use super::recorder::Recorder;
use super::rr;
use super::sharpen;
use super::sparkles;
use super::stretch;
use super::upscaler::{self, Who};
use super::xess;
use crate::classic::by_mode::{PRESET_DEFAULT as PRESET_K, preset_for};
use crate::classic::mfg::{self, Arch};

pub(crate) type Params = c_void;
type Init = unsafe extern "C" fn(*const u8, i32, *const u8, *const u16, *mut c_void, u32, *const Info) -> u32;
pub(crate) type GetParams = unsafe extern "C" fn(*mut *mut Params) -> u32;
pub(crate) type Destroy = unsafe extern "C" fn(*mut Params) -> u32;
pub(crate) type Create = unsafe extern "C" fn(*mut c_void, i32, *mut Params, *mut *mut c_void) -> u32;
pub(crate) type Evaluate = unsafe extern "C" fn(*mut c_void, *const c_void, *const Params, *const c_void) -> u32;
pub(crate) type Release = unsafe extern "C" fn(*mut c_void) -> u32;

/// `NVSDK_NGX_FeatureCommonInfo`.
#[repr(C)]
struct Info {
    paths: *const *const u16,
    count: u32,
    internal: *mut c_void,
    log: usize,
    level: u32,
    alone: bool,
}

/// The version of the library's interface all this is by.
pub(crate) const VERSION: u32 = 0x15;

/// Places in the table of `NVSDK_NGX_Parameter`: the compiler puts functions of one name in the reverse order.
pub(crate) mod slot {
    pub(in super::super) const SET_POINTER: usize = 0;
    pub(super) const SET_RESOURCE: usize = 1;
    pub(super) const SET_I32: usize = 3;
    pub(super) const SET_U32: usize = 4;
    pub(super) const SET_F32: usize = 6;
    pub(crate) const GET_I32: usize = 11;
    pub(in super::super) const GET_U32: usize = 12;
}

#[derive(Clone, Copy)]
pub(crate) struct Map(pub(crate) *mut Params);

impl Map {
    fn at(self, slot: usize) -> usize {
        // SAFETY: a live object of the library's, its table first; the table has 17 places.
        unsafe { (*(self.0 as *const *const usize)).add(slot).read() }
    }

    pub(crate) fn u32(self, name: &CStr, value: u32) {
        // SAFETY: the table's function for this kind of value, by the library's header; a text with an end.
        unsafe { std::mem::transmute::<usize, unsafe extern "C" fn(*mut Params, *const i8, u32)>(self.at(slot::SET_U32))(self.0, name.as_ptr(), value) }
    }

    pub(crate) fn i32(self, name: &CStr, value: i32) {
        // SAFETY: as above.
        unsafe { std::mem::transmute::<usize, unsafe extern "C" fn(*mut Params, *const i8, i32)>(self.at(slot::SET_I32))(self.0, name.as_ptr(), value) }
    }

    pub(crate) fn f32(self, name: &CStr, value: f32) {
        // SAFETY: as above.
        unsafe { std::mem::transmute::<usize, unsafe extern "C" fn(*mut Params, *const i8, f32)>(self.at(slot::SET_F32))(self.0, name.as_ptr(), value) }
    }

    pub(crate) fn resource(self, name: &CStr, value: *mut c_void) {
        // SAFETY: as above.
        unsafe { std::mem::transmute::<usize, unsafe extern "C" fn(*mut Params, *const i8, *mut c_void)>(self.at(slot::SET_RESOURCE))(self.0, name.as_ptr(), value) }
    }

    /// The library reads what is there when it is called next.
    pub(super) fn pointer(self, name: &CStr, value: *const c_void) {
        // SAFETY: as above.
        unsafe { std::mem::transmute::<usize, unsafe extern "C" fn(*mut Params, *const i8, *const c_void)>(self.at(slot::SET_POINTER))(self.0, name.as_ptr(), value) }
    }

    pub(crate) fn get(self, slot: usize, name: &CStr) -> Option<u32> {
        let mut out = 0u64;
        // SAFETY: as above; no kind of value has more than eight bytes.
        let said = unsafe { std::mem::transmute::<usize, unsafe extern "C" fn(*const Params, *const i8, *mut u64) -> u32>(self.at(slot))(self.0, name.as_ptr(), &mut out) };
        well(said).then_some(out as u32)
    }
}

/// Failures are 0xBAD0_0000 and on.
pub(crate) fn well(said: u32) -> bool {
    said & 0xFFF0_0000 != 0xBAD0_0000
}

#[derive(Clone, Copy)]
pub(super) struct Ngx {
    pub(super) allocate: GetParams,
    /// What it can do.
    pub(super) able: GetParams,
    pub(super) destroy: Destroy,
    pub(super) create: Create,
    pub(super) evaluate: Evaluate,
    pub(super) release: Release,
}

pub(super) static NGX: OnceLock<Ngx> = OnceLock::new();
/// The library is for one thread at a time.
pub(crate) static ONE: Mutex<()> = Mutex::new(());

/// Whether DLSS is what makes the engine's picture large.
pub(crate) fn makes() -> bool {
    there() && upscaler::is_dlss()
}

/// Whether DLSS is to be had.
pub(super) fn there() -> bool {
    NGX.get().is_some()
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The places to look in: where the driver says its part is, and on a Mac (`system`: Windows' folder there) Apple's, which answers to the same names with MetalFX. It
/// comes with D3DMetal (docs/macos.md, "DLSS is to be had").
fn places(mut said: Vec<String>, system: Option<String>) -> Vec<String> {
    said.extend(system.map(|at| format!(r"{at}\nvngx.dll")));
    said
}

/// Windows' own folder, on a Mac.
fn of_a_mac() -> Option<String> {
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut text = [0u16; 260];
    // SAFETY: room for so many.
    let len = crate::panels::on_mac().then(|| unsafe { GetSystemDirectoryW(text.as_mut_ptr(), text.len() as u32) } as usize)?;
    (len > 0 && len < text.len()).then(|| String::from_utf16_lossy(&text[..len]))
}

/// Where the driver says its part is.
fn cores() -> Vec<String> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let keys = [
        (r"SYSTEM\CurrentControlSet\Services\nvlddmkm\Parameters\NGXCore", "NGXPath"),
        (r"SYSTEM\CurrentControlSet\Services\nvlddmkm\NGXCore", "NGXPath"),
        (r"SOFTWARE\NVIDIA Corporation\Global\NGXCore", "FullPath"),
    ];
    let read = |(key, value): (&str, &str)| {
        let (key, value, mut text, mut bytes) = (wide(key), wide(value), vec![0u16; 1024], 2048u32);
        // SAFETY: texts with an end, and room for so many bytes.
        let said = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), text.as_mut_ptr().cast(), &mut bytes) };
        let end = text.iter().position(|&c| c == 0)?;
        (said == 0).then(|| format!(r"{}\_nvngx.dll", String::from_utf16_lossy(&text[..end]).trim_end_matches('\\')))
    };
    keys.into_iter().filter_map(read).collect()
}

/// Gets the driver's part ready. `models`: folders with `nvngx_dlss.dll`. An error says why DLSS is not to be had.
pub(super) fn prepare(device: &ID3D12Device, models: &[std::path::PathBuf]) -> Result<String, String> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};
    // SAFETY: texts with an end; the driver's own library.
    let found = places(cores(), of_a_mac()).into_iter().find_map(|path| {
        let library = unsafe { LoadLibraryExW(wide(&path).as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
        (!library.is_null()).then_some((library, path))
    });
    let (library, path) = found.ok_or("the driver has no part for it")?;
    let export = |name: &CStr| {
        // SAFETY: a library that stays, a text with an end.
        unsafe { GetProcAddress(library, name.as_ptr().cast()) }.map(|f| f as usize).ok_or_else(|| format!("the driver's part has no {}", name.to_string_lossy()))
    };
    // SAFETY: the exports by their header.
    let (init, ngx) = unsafe {
        (
            std::mem::transmute::<usize, Init>(export(c"NVSDK_NGX_D3D12_Init_ProjectID")?),
            Ngx {
                able: std::mem::transmute::<usize, GetParams>(export(c"NVSDK_NGX_D3D12_GetCapabilityParameters")?),
                allocate: std::mem::transmute::<usize, GetParams>(export(c"NVSDK_NGX_D3D12_AllocateParameters")?),
                destroy: std::mem::transmute::<usize, Destroy>(export(c"NVSDK_NGX_D3D12_DestroyParameters")?),
                create: std::mem::transmute::<usize, Create>(export(c"NVSDK_NGX_D3D12_CreateFeature")?),
                evaluate: std::mem::transmute::<usize, Evaluate>(export(c"NVSDK_NGX_D3D12_EvaluateFeature")?),
                release: std::mem::transmute::<usize, Release>(export(c"NVSDK_NGX_D3D12_ReleaseFeature")?),
            },
        )
    };
    // (It may look into these at any time.)
    let folders: Vec<*const u16> = models.iter().map(|m| wide(&m.to_string_lossy()).leak().as_ptr()).collect();
    let folders = folders.leak();
    let info = Box::leak(Box::new(Info { paths: folders.as_ptr(), count: folders.len() as u32, internal: std::ptr::null_mut(), log: 0, level: 0, alone: false }));
    let data = wide(&std::env::temp_dir().to_string_lossy());
    // SAFETY: texts with an end, a live device, and what stays for good.
    let said = unsafe { init(c"6e0c1f52-5b0a-4c1e-9d63-2f1a7c9b4d10".as_ptr().cast(), 0, c"1.0".as_ptr().cast(), data.as_ptr(), device.as_raw(), VERSION, info) };
    if !well(said) {
        return Err(format!("it does not begin ({said:#x})"));
    }
    let mut can = std::ptr::null_mut();
    // SAFETY: a place for the answer.
    let said = unsafe { (ngx.able)(&mut can) };
    if !well(said) || can.is_null() {
        return Err(format!("it does not say what it can do ({said:#x})"));
    }
    let map = Map(can);
    // (Whether its table is the one we think it is.)
    map.u32(c"mandy.try", 0x1234_5678);
    if map.get(slot::GET_U32, c"mandy.try") != Some(0x1234_5678) {
        return Err("its parameters are laid out in a way we do not know".into());
    }
    let there = map.get(slot::GET_I32, c"SuperSampling.Available");
    let why = map.get(slot::GET_I32, c"SuperSampling.FeatureInitResult");
    let rays = [c"SuperSamplingDenoising.Available", c"SuperSamplingDenoising.NeedsUpdatedDriver", c"SuperSamplingDenoising.FeatureInitResult"].map(|n| map.get(slot::GET_I32, n));
    // (Which card it is has a say in what is told of frame generation, and in the model: this one, not the first that was tried.)
    super::arch::card_is(device);
    // SAFETY: a live device.
    super::unlocker::card_is(unsafe { device.GetAdapterLuid() });
    let generates = super::dlssg::able(map);
    // SAFETY: what it made for us.
    unsafe { (ngx.destroy)(can) };
    if there != Some(1) {
        let missing = missing(why, models.iter().any(|m| m.join(super::nvidia_files::UPSCALER).is_file()));
        if let Some(missing) = &missing {
            super::generate::offered(super::generate::Generator::Dlss, Err(missing.clone()));
        }
        return Err(missing.unwrap_or_else(|| format!("this card or driver has none ({why:x?})")));
    }
    rr::offered(rr::answer(rays, models.iter().any(|m| m.join(super::nvidia_files::RAYS).is_file())));
    let _ = NGX.set(ngx);
    super::dlss_memory::begins(device);
    super::generate::offered(super::generate::Generator::Dlss, generates);
    Ok(path)
}

/// What to do where the card could have DLSS and only the library's file is not there: `why` it is not to be had, and whether the `file` is in one of
/// the folders looked in.
fn missing(why: Option<u32>, file: bool) -> Option<String> {
    /// NVSDK_NGX_Result_FAIL_FeatureNotFound
    const NOT_FOUND: u32 = 0xBAD0_0004;
    (why == Some(NOT_FOUND) && !file).then(|| format!("{} is missing: `mandy get-dlss` fetches it", super::nvidia_files::UPSCALER))
}

/// Gets DLSS ready if it is to be had.
pub(super) fn install(device: &ID3D12Device) {
    let models = super::nvidia_files::folders();
    match prepare(device, &models) {
        Ok(path) => tracing::info!("DLSS: ready ({path}; models: {models:?})"),
        Err(why) => tracing::warn!("DLSS: not to be had: {why}"),
    }
}

/// Our function for one of the library's names.
pub(crate) fn function(name: &str) -> Option<usize> {
    let ours = match name {
        "ffxCreateContext" => create as *const () as usize,
        "ffxDestroyContext" => destroy as *const () as usize,
        "ffxQuery" => query as *const () as usize,
        "ffxDispatch" => dispatch as *const () as usize,
        _ => return None,
    };
    upscaler::any().then_some(ours)
}

const DONE: u32 = 0;
const FAILED: u32 = 1;
const UNKNOWN: u32 = 2;
const WRONG: u32 = 6;

// How the engine describes its upscaler.
const HDR: u32 = 1;
const VECTORS_AT_OUTPUT: u32 = 1 << 1;
const VECTORS_JITTERED: u32 = 1 << 2;
const DEPTH_INVERTED: u32 = 1 << 3;
const AUTO_EXPOSURE: u32 = 1 << 5;

struct Feature {
    handle: usize,
    params: usize,
    render: [u32; 2],
    output: [u32; 2],
    auto_exposure: bool,
    model: u32,
}

#[derive(Default)]
struct Asked {
    flags: u32,
    most: [u32; 2],
    feature: Option<Feature>,
    /// The one that takes the noise out of rays too ([`super::rr`]), since when it has made every picture, and how many that were.
    rays: Option<Feature>,
    steady: Option<(Instant, u32)>,
    /// Pictures in a row it could not make.
    missed: u32,
    /// The camera of the picture right before this one, if that was one with the rays.
    before: Option<rr::View>,
    /// AMD's, or DittoSR's, if that is who does it ([`super::fsr`]).
    fsr: Option<fsr::Context>,
    /// What cleans its pictures first, on the cards that have it ([`fsr::regeneration`]).
    cleaner: fsr::regeneration::Stage,
    /// Intel does it ([`super::xess`]), with this once there was a picture.
    by_xess: bool,
    xess: Option<xess::Upscaler>,
    refused: Option<([u32; 2], [u32; 2], u32)>,
    /// Which made the picture before this one (that with the rays: `true`); none: there is nothing before the next.
    last: Option<bool>,
}

static CONTEXTS: Mutex<Option<HashMap<usize, Asked>>> = Mutex::new(None);
/// How many of them answer the engine's questions themselves ([`query`]): AMD's.
static ANSWER: AtomicUsize = AtomicUsize::new(0);
/// Features nobody records with any more, which lists on their way may still use.
static LEFT: Left<(usize, usize)> = Left::new("DLSS");
/// The same of AMD's contexts.
static LEFT_FSR: Left<fsr::Context> = Left::new("FSR");
static NEXT: AtomicUsize = AtomicUsize::new(1);
static MADE: AtomicU64 = AtomicU64::new(0);

pub(crate) fn held<T>(lock: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

/// A lock nobody has now.
fn free<T>(lock: &'static Mutex<T>) -> Option<std::sync::MutexGuard<'static, T>> {
    match lock.try_lock() {
        Ok(free) => Some(free),
        Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

/// Whether the one with the rays has made all pictures for a while, so that the other can give its memory back. (By the clock too: a card that is
/// full shows few pictures a second, and needs that memory most.)
fn settled(pictures: u32, lasting: Duration) -> bool {
    pictures >= 300 || (pictures >= 20 && lasting >= Duration::from_secs(5))
}

fn leave(feature: Option<Feature>) {
    LEFT.put(feature.map(|f| (f.handle, f.params)));
}

/// Gives back the features the card is through with. The library is ours meanwhile.
fn give_back(ngx: &Ngx) {
    for (handle, params) in LEFT.done() {
        // SAFETY: made by the library for us; the card is through with every list that used them.
        unsafe {
            (ngx.release)(handle as *mut c_void);
            (ngx.destroy)(params as *mut Params);
        }
    }
}

/// What upscalers left goes back where the card is through with it: ten times a second, and whenever the engine ends with one or begins with the next, for
/// that is when a card's memory has to hold the most. Nobody is waited for: while a picture is recorded it is for the next time.
pub(super) fn sweep() {
    swept(NGX.get());
}

fn swept(ngx: Option<&Ngx>) {
    // (The libraries take one thread at a time. Whoever records has the contexts.)
    let Some(_ours) = free(&CONTEXTS) else { return };
    fsr::sweep(&LEFT_FSR);
    xess::sweep();
    rr::sweep();
    sharpen::sweep();
    drops::sweep();
    if let Some(ngx) = ngx.filter(|_| !LEFT.is_empty())
        && let Some(_one) = free(&ONE)
    {
        give_back(ngx);
    }
}

/// # Safety
/// `desc` is one of the engine's descriptions, which has a `T` there.
unsafe fn field<T: Copy>(desc: *const u8, at: usize) -> T {
    // SAFETY: by contract.
    unsafe { desc.add(at).cast::<T>().read_unaligned() }
}

extern "system" fn create(context: *mut usize, desc: *const u8, _memory: usize) -> u32 {
    if context.is_null() || desc.is_null() {
        return WRONG;
    }
    // SAFETY: a description of the engine's, by its kind, and its place for the answer.
    unsafe {
        if field::<u64>(desc, 0) != 0x1_0000 {
            return UNKNOWN;
        }
        sweep();
        let mut asked = Asked { flags: field(desc, 0x10), most: [field(desc, 0x14), field(desc, 0x18)], ..Asked::default() };
        // (The engine begins anew with every reset, which is when another upscaler counts.)
        let who = upscaler::who();
        if let Who::Fsr | Who::Ditto = who {
            let device = super::card::get().map(|card| card.device.clone());
            match device.ok_or("there is no card".to_owned()).and_then(|device| fsr::Context::new(&device, desc, who == Who::Ditto)) {
                Ok(context) => asked.fsr = Some(context),
                Err(why) => tracing::warn!("FSR: not made: {why}{}", if there() { "; DLSS does it" } else { "" }),
            }
        }
        asked.by_xess = who == Who::Xess;
        tracing::info!("upscaler: the engine begins with it: at most {:?}, to {:?}, marks {:#x}", asked.most, [field::<u32>(desc, 0x1C), field::<u32>(desc, 0x20)], asked.flags);
        let name = NEXT.fetch_add(1, Relaxed);
        ANSWER.fetch_add(asked.fsr.is_some().into(), Relaxed);
        held(&CONTEXTS).get_or_insert_default().insert(name, asked);
        context.write(name);
    }
    DONE
}

extern "system" fn destroy(context: *mut usize, _memory: usize) -> u32 {
    if context.is_null() {
        return WRONG;
    }
    // SAFETY: the engine's place for what `create` gave it.
    let name = unsafe { context.replace(0) };
    match held(&CONTEXTS).get_or_insert_default().remove(&name) {
        Some(asked) => {
            ANSWER.fetch_sub(asked.fsr.is_some().into(), Relaxed);
            leave(asked.feature);
            leave(asked.rays);
            xess::leave(asked.xess);
            LEFT_FSR.put(asked.fsr);
            fsr::regeneration::leave(asked.cleaner);
            rr::leave();
            sharpen::leave();
            drops::leave();
        }
        None => return WRONG,
    }
    sweep();
    DONE
}

/// The Halton sequence, by which the picture is moved by parts of a pixel.
fn halton(mut index: i32, base: i32) -> f32 {
    let (mut part, mut sum) = (1.0f32, 0.0f32);
    while index > 0 {
        part /= base as f32;
        sum += part * (index % base) as f32;
        index /= base;
    }
    sum
}

const PHASES_WITH_RAYS: i32 = 32;

/// How many such places there are for a width drawn and a width shown.
fn phases(render: u32, output: u32, rays: bool) -> i32 {
    let by_size = (8 * u128::from(output).pow(2)).div_ceil(u128::from(render.max(1)).pow(2)).min(i32::MAX as u128) as i32;
    if rays { by_size.max(PHASES_WITH_RAYS) } else { by_size }
}

/// Whether a question looks at the contexts at all. Whoever records a picture has them for the whole of the library's call, some tenths of a millisecond, and
/// the engine asks once a frame, from a job of its update, where the next picture lies within a pixel: that is a sum, but for AMD's contexts, which have
/// an answer of their own. (Who asks has the name of his context from [`create`], so its count is there.) (Origin: NOTICE.md.)
/// `LEONIDA_NATIVE_UPSCALER_ANSWERS_AT_ONCE=0`: every question waits for them, as before.
fn asks_context() -> bool {
    static AT_ONCE: OnceLock<bool> = OnceLock::new();
    ANSWER.load(Relaxed) != 0 || !*AT_ONCE.get_or_init(|| super::stays_on("LEONIDA_NATIVE_UPSCALER_ANSWERS_AT_ONCE"))
}

extern "system" fn query(context: *mut usize, desc: *mut u8) -> u32 {
    if desc.is_null() {
        return WRONG;
    }
    let desc = desc.cast_const();
    if !context.is_null() && asks_context() {
        // SAFETY: the engine's place for what `create` gave it.
        let name = unsafe { context.read() };
        let mut all = held(&CONTEXTS);
        // SAFETY: a description of the engine's.
        let said = all.as_mut().and_then(|all| unsafe { all.get_mut(&name)?.fsr.as_mut()?.query(desc) });
        if let Some(DONE) = said {
            return DONE;
        }
    }
    // SAFETY: a description of the engine's, by its kind, with places for the answers.
    unsafe {
        match field::<u64>(desc, 0) {
            0x1_0004 => {
                let out = field::<*mut i32>(desc, 0x18);
                if out.is_null() {
                    return WRONG;
                }
                out.write(phases(field(desc, 0x10), field(desc, 0x14), rr::on()));
            }
            0x1_0005 => {
                let (index, count) = (field::<i32>(desc, 0x10), field::<i32>(desc, 0x14));
                let (x, y) = (field::<*mut f32>(desc, 0x18), field::<*mut f32>(desc, 0x20));
                if count <= 0 || x.is_null() || y.is_null() {
                    return WRONG;
                }
                let index = index.rem_euclid(count) + 1;
                x.write(halton(index, 2) - 0.5);
                y.write(halton(index, 3) - 0.5);
            }
            0x1_0008 => {
                let out = field::<*mut [u64; 2]>(desc, 0x10);
                if out.is_null() {
                    return WRONG;
                }
                out.write_unaligned([0; 2]);
            }
            _ => return UNKNOWN,
        }
    }
    DONE
}

/// What the library calls a size drawn, as a part of the output's.
fn quality(render: [u32; 2], output: [u32; 2]) -> i32 {
    match render[0] as f32 / output[0].max(1) as f32 {
        p if p >= 0.98 => 5,
        p if p >= 0.65 => 2,
        p if p >= 0.57 => 1,
        p if p >= 0.49 => 0,
        _ => 3,
    }
}

/// The preset the last one was made with (its number; 0: the library's own choice).
static GIVEN: AtomicU32 = AtomicU32::new(0);

/// The letter of that preset; none: the library chooses.
pub(super) fn preset() -> Option<String> {
    Some(GIVEN.load(Relaxed)).filter(|&number| number > 0).map(letter)
}

/// No model is chosen.
const OURS: u32 = u32::MAX;
static MODEL: AtomicU32 = AtomicU32::new(OURS);

/// The model the player wants, by the library's number.
pub(crate) fn ask_model(model: Option<u32>) {
    MODEL.store(model.unwrap_or(OURS), Relaxed);
}

/// Who says how bright DLSS is to take the picture. Ray Reconstruction is not concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Brightness {
    /// We do, by its light ([`exposure`]).
    Ours,
    /// The library finds it, as the engine asks of its own upscaler: at night model K then keeps black samples as dark specks.
    Its,
    /// 8 always, right at night and too bright by day.
    Night,
}

/// `LEONIDA_NATIVE_DLSS_AUTO_EXPOSURE`: ours by itself; `1` leaves it to the library, `0` is the night's number always.
fn brightness_of(said: Option<&str>) -> Brightness {
    match said.unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Brightness::Its,
        "0" | "off" | "false" | "no" => Brightness::Night,
        _ => Brightness::Ours,
    }
}

fn brightness() -> Brightness {
    static SAID: OnceLock<Brightness> = OnceLock::new();
    *SAID.get_or_init(|| {
        let who = brightness_of(std::env::var("LEONIDA_NATIVE_DLSS_AUTO_EXPOSURE").ok().as_deref());
        tracing::info!(?who, "PC renderer: who says how bright DLSS is to take the picture (LEONIDA_NATIVE_DLSS_AUTO_EXPOSURE)");
        who
    })
}

/// The preset asked for at a [`quality`]: the player's `model`, else by the usual engine's rule, so that "auto" is one thing in both.
fn given(model: u32, card: Arch, quality: i32) -> u32 {
    if model == OURS { preset_for(card, quality) } else { model }
}

/// Whether the model for a picture drawn at this part of the output's width is J or K, which keep the grain of textures where M averages it.
pub(super) fn keeps_grain(part: f32) -> bool {
    grainy(MODEL.load(Relaxed), mfg::arch(), part)
}

fn grainy(model: u32, card: Arch, part: f32) -> bool {
    let output = [3840u32, 2160];
    TAKEN_BY.contains(&given(model, card, quality(output.map(|of| (of as f32 * part).round() as u32), output)))
}

/// Tells the library the model for a feature of this quality; which it is.
fn tell(map: Map, model: u32, card: Arch, quality: i32) -> u32 {
    let given = given(model, card, quality);
    for name in [
        c"DLSS.Hint.Render.Preset.DLAA",
        c"DLSS.Hint.Render.Preset.Quality",
        c"DLSS.Hint.Render.Preset.Balanced",
        c"DLSS.Hint.Render.Preset.Performance",
        c"DLSS.Hint.Render.Preset.UltraPerformance",
    ] {
        map.u32(name, given);
    }
    given
}

/// The presets that read the number they are given: J and K, says NVIDIA's guide (3.9). L finds it by itself whatever it is given, and of M nothing is
/// said there.
const TAKEN_BY: [u32; 2] = [10, PRESET_K];

/// Who says it for a preset; `refused`: ours cannot be made.
fn who_for(who: Brightness, preset: u32, refused: bool) -> Brightness {
    if who == Brightness::Ours && (refused || !TAKEN_BY.contains(&preset)) { Brightness::Its } else { who }
}

/// How much brighter than given it takes the picture to be (what it makes keeps the engine's brightness), beside what a texture says.
fn exposure_scale(auto_exposure: bool, rays: bool, who: Brightness) -> f32 {
    if who == Brightness::Night && !auto_exposure && !rays { 8.0 } else { 1.0 }
}

fn marks(flags: u32, auto_exposure: bool, rays: bool) -> i32 {
    let marks = [
        (flags & HDR != 0, 1),
        (flags & VECTORS_AT_OUTPUT == 0, 2),
        (flags & VECTORS_JITTERED != 0, 4),
        (flags & DEPTH_INVERTED != 0, 8),
        (auto_exposure && !rays, 64),
    ];
    marks.iter().map(|&(on, bit)| if on { bit } else { 0 }).sum()
}

/// The library is ours, and `list` is open.
fn feature(ngx: &Ngx, flags: u32, list: *mut c_void, render: [u32; 2], output: [u32; 2], auto_exposure: bool, rays: bool) -> Result<Feature, String> {
    let mut params = std::ptr::null_mut();
    // SAFETY: a place for the answer.
    let said = unsafe { (ngx.allocate)(&mut params) };
    if !well(said) || params.is_null() {
        return Err(format!("no parameters ({said:#x})"));
    }
    let map = Map(params);
    super::dlss_memory::give(map);
    for (name, value) in [(c"CreationNodeMask", 1), (c"VisibilityNodeMask", 1), (c"Width", render[0]), (c"Height", render[1]), (c"OutWidth", output[0]), (c"OutHeight", output[1])] {
        map.u32(name, value);
    }
    let quality = quality(render, output);
    map.i32(c"PerfQualityValue", quality);
    map.i32(c"DLSS.Feature.Create.Flags", marks(flags, auto_exposure, rays));
    map.i32(c"DLSS.Enable.Output.Subrects", 0);
    map.i32(c"FreeMemOnReleaseFeature", 1);
    let model = if rays { rr::model() } else { MODEL.load(Relaxed) };
    let given = if rays {
        // (One model for all of it, roughness beside the way surfaces face, depth as the engine has it.)
        map.i32(c"DLSS.Denoise.Mode", 1);
        map.u32(c"DLSS.Roughness.Mode", 1);
        map.u32(c"DLSS.Use.HW.Depth", 1);
        for name in [
            c"RayReconstruction.Hint.Render.Preset.DLAA",
            c"RayReconstruction.Hint.Render.Preset.Quality",
            c"RayReconstruction.Hint.Render.Preset.Balanced",
            c"RayReconstruction.Hint.Render.Preset.Performance",
            c"RayReconstruction.Hint.Render.Preset.UltraPerformance",
            c"RayReconstruction.Hint.Render.Preset.UltraQuality",
        ] {
            map.u32(name, model);
        }
        model
    } else {
        tell(map, model, mfg::arch(), quality)
    };
    let mut handle = std::ptr::null_mut();
    // SAFETY: an open list of ours, the parameters just filled, a place for the answer.
    let said = unsafe { (ngx.create)(list, if rays { 13 } else { 1 }, params, &mut handle) };
    if well(said) && !handle.is_null() {
        GIVEN.store(given, Relaxed);
    }
    if !well(said) || handle.is_null() {
        // SAFETY: made just now.
        unsafe { (ngx.destroy)(params) };
        return Err(format!("{render:?} to {output:?} is refused ({said:#x})"));
    }
    let (what, by_itself) = (if rays { "Ray Reconstruction" } else { "DLSS" }, if model == OURS { " (not chosen)" } else { "" });
    tracing::info!("{what}: made for {render:?} to {output:?}, model {}{by_itself}, number {}", letter(given), MADE.fetch_add(1, Relaxed) + 1);
    Ok(Feature { handle: handle as usize, params: params as usize, render, output, auto_exposure, model })
}

/// A feature of this model for a test, recorded and run; what lets go of it.
#[cfg(test)]
pub(super) fn tried(gpu: &super::testgpu::Gpu, model: u32, render: [u32; 2], output: [u32; 2]) -> impl FnOnce() {
    let ngx = NGX.get().expect("the library");
    ask_model(Some(model));
    let mut made = None;
    gpu.run(|list| made = Some(feature(ngx, HDR | DEPTH_INVERTED, list.as_raw(), render, output, true, false)));
    let made = made.expect("run").expect("a feature");
    move || {
        // SAFETY: made by the library for us, and the card is through with the one list that had it.
        unsafe {
            (ngx.release)(made.handle as *mut c_void);
            (ngx.destroy)(made.params as *mut Params);
        }
    }
}

/// A model for people.
fn letter(model: u32) -> String {
    match model {
        1..=26 => char::from(b'A' + model as u8 - 1).into(),
        _ => "the library's choice".into(),
    }
}

fn once(why: &str) {
    static SAID: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut said = held(&SAID);
    if said.len() < 40 && !said.iter().any(|s| s == why) {
        tracing::warn!("upscaler: a picture without it: {why}");
        said.push(why.to_owned());
    }
}

extern "system" fn dispatch(context: *mut usize, desc: *const u8) -> u32 {
    if context.is_null() || desc.is_null() {
        return WRONG;
    }
    // SAFETY: a description of the engine's.
    if unsafe { field::<u64>(desc, 0) } != 0x1_0001 {
        return UNKNOWN;
    }
    // SAFETY: as above.
    let (name, token) = unsafe { (context.read(), field::<usize>(desc, 0x10)) };
    let mut done = Err("no list of the engine's was found for it".to_owned());
    super::hooks::recording(token, |r| {
        // SAFETY: this thread records into the context; the description is there for the call.
        done = unsafe { evaluate(r, name, desc) };
    });
    match done {
        Ok(()) => DONE,
        Err(why) => {
            once(&why);
            FAILED
        }
    }
}

/// # Safety
/// The recorder's context is this thread's, and `desc` is the engine's description of a picture.
unsafe fn evaluate(r: &mut Recorder, name: usize, desc: *const u8) -> Result<(), String> {
    let renderer = r.renderer();
    // SAFETY: fields of the description, by its header.
    let at = |offset: usize| unsafe { field::<usize>(desc, offset) };
    // SAFETY: as above.
    let pair = |offset: usize| unsafe { field::<[u32; 2]>(desc, offset) };
    // SAFETY: as above.
    let number = |offset: usize| unsafe { field::<f32>(desc, offset) };
    let texture = |offset: usize, what: &str| renderer.texture(at(offset), offset == 0x138).ok_or_else(|| format!("there is no {what} (object {:#x})", at(offset)));
    let (color, depth, vectors, out) = (texture(0x18, "picture")?, texture(0x48, "depth")?, texture(0x78, "movement")?, texture(0x138, "place for it")?);
    let exposure = renderer.textures.get(at(0xA8));
    let (render, output) = (pair(0x178), pair(0x180));
    // SAFETY: as above.
    let reset = unsafe { field::<u8>(desc, 0x198) } != 0;
    let mut all = held(&CONTEXTS);
    let asked = all.as_mut().and_then(|all| all.get_mut(&name)).ok_or("the engine did not begin with it")?;
    // (Nought where the engine has no such mask. Ray Reconstruction takes the first, for raw reflections.)
    // (No longer once Intel's library failed: then it is as if DLSS had been asked for.)
    asked.by_xess &= xess::there();
    if asked.by_xess && !xess::fits(&out.resource, output) {
        // (This picture only: the library is not to blame.)
        return Err(format!("the place for it is smaller than {}x{}, or not to be written", output[0], output[1]));
    }
    let masks = if asked.fsr.is_some() || (rr::on() && rr::raw()) { [0xD8, 0x108].map(|offset| renderer.textures.get(at(offset))) } else { [None, None] };
    let its = asked.flags & AUTO_EXPOSURE != 0 || exposure.is_none();
    // (What it is made for, if it is made now.)
    let most = [asked.most[0].max(render[0]), asked.most[1].max(render[1])];
    // (Where ours cannot be made, the library finds it from the next picture on.)
    let model = given(MODEL.load(Relaxed), mfg::arch(), quality(most, output));
    let who = who_for(brightness(), model, super::exposure::refused());
    let auto_exposure = its && who == Brightness::Its;
    let fits = |f: &Feature, model: u32| f.model == model && f.output == output && render[0] <= f.render[0] && render[1] <= f.render[1] && (f.auto_exposure || !auto_exposure);
    if !asked.feature.as_ref().is_some_and(|f| fits(f, MODEL.load(Relaxed))) {
        leave(asked.feature.take());
        asked.last = asked.last.filter(|rays| *rays);
    }
    if !rr::on() && asked.rays.is_some() {
        rr::leave();
    }
    if !rr::on() || !asked.rays.as_ref().is_some_and(|f| fits(f, rr::model())) {
        leave(asked.rays.take());
        asked.last = asked.last.filter(|rays| !*rays);
    }
    if asked.feature.is_none() && asked.refused == Some((render, output, MODEL.load(Relaxed))) {
        return Err("it was refused for this size and model".into());
    }
    let jitter = [number(0x168), number(0x16C)];
    let (hdr, vectors_at_output) = (asked.flags & HDR != 0, asked.flags & VECTORS_AT_OUTPUT != 0);
    let found = if rr::on() && asked.fsr.is_none() && !asked.by_xess {
        rr::find(&renderer, &rr::Wanted { render, jitter, depth: &depth, vectors: &vectors, hdr, vectors_at_output })
    } else {
        None
    };
    // (AMD's network may clean the picture before AMD's FSR has it.)
    let to_clean = fsr::regeneration::Said {
        render,
        jitter,
        planes: [number(0x19C), number(0x1A0)],
        vectors_scale: [number(0x170), number(0x174)],
        pre_exposure: number(0x194),
        reset,
        exposure: exposure.is_some(),
        marks: asked.flags,
    };
    let cleanable = if asked.fsr.as_ref().is_some_and(fsr::Context::is_amds) { asked.cleaner.find(&renderer, &to_clean, &depth, &vectors) } else { None };
    let used: Vec<_> = [&color, &depth, &vectors, &out]
        .into_iter()
        .chain(&exposure)
        .chain(masks.iter().flatten())
        .chain(found.iter().chain(&cleanable).flat_map(|f| f.textures()))
        .cloned()
        .collect();
    let mut done = Err("no list to be had".to_owned());
    let mut inputs = None;
    let said = super::generate::Said {
        render,
        vectors_size: if asked.flags & VECTORS_AT_OUTPUT != 0 { output } else { render },
        vectors_scale: [number(0x170), number(0x174)],
        jitter: [number(0x168), number(0x16C)],
        reset,
        planes: [number(0x19C), number(0x1A0)],
        fov: number(0x1A4),
        inverted: asked.flags & DEPTH_INVERTED != 0,
        vectors_jittered: asked.flags & VECTORS_JITTERED != 0,
    };
    let as_it_is = |t: &super::textures::Tex| plain(windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(t.view_format(0, false, 0).unwrap_or(t.format) as i32));
    // (Ray Reconstruction has a picture of its own then, `rr::light`.)
    let by_rays = found.is_some() && hdr && rr::raw();
    let record = |list: &ID3D12GraphicsCommandList7| {
        // What it gets of the engine's, without points that are no numbers.
        let given = [Some(&color).filter(|_| !by_rays), Some(&vectors)].map(|t| t.map(|t| (&t.resource, as_it_is(t))));
        let [clean_picture, clean_vectors] = clean::record(&renderer.device, list, given, [render, said.vectors_size]);
        let (color_given, vectors_given) = (clean_picture.as_ref().unwrap_or(&color.resource), clean_vectors.as_ref().unwrap_or(&vectors.resource));
        turn(list, &out.resource, Is::Home, Is::Written);
        if let Some(context) = &mut asked.fsr {
            let cleaned = cleanable.as_ref().and_then(|found| asked.cleaner.record(&renderer.device, list, found, (&color, clean_picture.as_ref()), &to_clean, renderer.space.frames()));
            let others = [exposure.as_ref(), masks[0].as_ref(), masks[1].as_ref()].map(|t| t.map(|t| &t.resource));
            let textures = [Some(color_given), Some(&depth.resource), Some(vectors_given), others[0], others[1], others[2]];
            let mut read: Vec<_> = textures.into_iter().flatten().collect();
            read.sort_by_key(|t| t.as_raw());
            read.dedup_by_key(|t| t.as_raw());
            read.iter().for_each(|t| turn(list, t, Is::Home, Is::Read));
            cleaned.iter().for_each(|t| turn(list, t, Is::Home, Is::Read));
            let [a, b, c, d, e, f] = textures;
            let a = cleaned.as_ref().or(a);
            clock::part("FSR");
            // SAFETY: the engine's description; an open list of ours, which keeps the textures.
            done = unsafe { context.record(list, desc, [a, b, c, d, e, f, Some(&out.resource)], sharpen::strength()) };
            read.iter().for_each(|t| turn(list, t, Is::Read, Is::Home));
            cleaned.iter().for_each(|t| turn(list, t, Is::Read, Is::Home));
            turn(list, &out.resource, Is::Written, Is::Home);
            if done.is_ok() {
                inputs = super::generate::copied(list, &depth, &vectors, said);
            } else {
                asked.cleaner.missed();
            }
            return;
        }
        if asked.by_xess {
            // (As DLSS's below: to be sharpened, the picture goes into a texture of ours first.)
            let between = sharpen::between(&renderer.device, &out, output);
            if let Some(between) = &between {
                turn(list, between, Is::Home, Is::Written);
            }
            let read = [color_given, vectors_given, &depth.resource];
            read.iter().for_each(|t| turn(list, t, Is::Home, Is::Read));
            let or_one = |v: f32| if v.is_finite() && v > 0.0 { v } else { 1.0 };
            let scale = |v: f32| if v == 0.0 { 1.0 } else { v };
            let given = xess::Given {
                jitter,
                vectors_scale: said.vectors_scale.map(scale),
                render,
                upscale: output,
                pre_exposure: or_one(number(0x194)),
                reset,
            };
            let textures = [color_given, vectors_given, &depth.resource, between.as_ref().unwrap_or(&out.resource)];
            clock::part("XeSS");
            done = xess::record(list, &mut asked.xess, asked.flags, textures, &given);
            read.iter().for_each(|t| turn(list, t, Is::Read, Is::Home));
            match &between {
                Some(between) if done.is_ok() => {
                    clock::part("sharpening");
                    sharpen::record(&renderer.device, list, between, &out, output, hdr);
                }
                Some(between) => turn(list, between, Is::Written, Is::Home),
                None => {}
            }
            turn(list, &out.resource, Is::Written, Is::Home);
            match &done {
                Ok(()) => inputs = super::generate::copied(list, &depth, &vectors, said),
                Err(why) => {
                    // (The next picture is another's.)
                    xess::give_up(why);
                    xess::leave(asked.xess.take());
                }
            }
            return;
        }
        let Some(ngx) = NGX.get() else {
            done = Err("neither FSR nor DLSS is there".into());
            turn(list, &out.resource, Is::Written, Is::Home);
            return;
        };
        let one = held(&ONE);
        give_back(ngx);
        // (To be sharpened, the picture goes into a texture of ours first.)
        let between = sharpen::between(&renderer.device, &out, output);
        if let Some(between) = &between {
            turn(list, between, Is::Home, Is::Written);
        }
        // (Rain goes as what is around it does: models J and K make small crosses of drops that say they fell far.)
        let calm_ways = if drops::rains(&renderer.device, drops::wanted(found.is_some(), vectors_at_output, TAKEN_BY.contains(&model))) {
            clock::part("rain");
            let ours = drops::record(&renderer.device, list, (vectors_given, as_it_is(&vectors)), [number(0x170), number(0x174)], render);
            clock::part("what DLSS gets");
            ours
        } else {
            None
        };
        // What both of its kinds are told; the answer of the library.
        let make = |f: &Feature, rays: bool, fresh: bool, picture: &ID3D12Resource, ours: Option<&ID3D12Resource>| {
            let map = Map(f.params as *mut Params);
            map.resource(c"Color", picture.as_raw());
            map.resource(c"Output", between.as_ref().unwrap_or(&out.resource).as_raw());
            map.resource(c"Depth", depth.resource.as_raw());
            map.resource(c"MotionVectors", calm_ways.as_ref().unwrap_or(vectors_given).as_raw());
            let bright = ours.or(exposure.as_ref().map(|t| &t.resource));
            map.resource(c"ExposureTexture", bright.map_or(std::ptr::null_mut(), |t| t.as_raw()));
            let or_one = |v: f32| if v == 0.0 { 1.0 } else { v };
            for (name, value) in [
                (c"Jitter.Offset.X", jitter[0]),
                (c"Jitter.Offset.Y", jitter[1]),
                (c"MV.Scale.X", or_one(number(0x170))),
                (c"MV.Scale.Y", or_one(number(0x174))),
                (c"Sharpness", 0.0),
                (c"DLSS.Pre.Exposure", or_one(number(0x194))),
                (c"DLSS.Exposure.Scale", exposure_scale(f.auto_exposure, rays, brightness())),
                (c"FrameTimeDeltaInMsec", number(0x190)),
            ] {
                map.f32(name, value);
            }
            map.i32(c"Reset", i32::from(reset || fresh));
            map.u32(c"DLSS.Render.Subrect.Dimensions.Width", render[0]);
            map.u32(c"DLSS.Render.Subrect.Dimensions.Height", render[1]);
            clock::part(if found.is_some() { "Ray Reconstruction" } else { "DLSS" });
            // SAFETY: an open list of ours; the feature and the textures stay for as long as the card needs them.
            let said = unsafe { (ngx.evaluate)(list.as_raw(), f.handle as *const c_void, map.0, std::ptr::null()) };
            if well(said) { Ok(()) } else { Err(format!("the library refuses a picture ({said:#x})")) }
        };
        // (Points that flash go first, if the player wants that: the library gets a picture of ours then.)
        let calm = sparkles::record(
            &renderer.device,
            list,
            &sparkles::Picture {
                colour: (color_given, as_it_is(&color)),
                depth: &depth.resource,
                vectors: vectors_given,
                render,
                vectors_scale: said.vectors_scale,
                vectors_at_output,
                inverted: said.inverted,
                reset,
                pre_exposure: number(0x194),
            },
        );
        let picture = calm.as_ref().unwrap_or(color_given);
        done = (|| {
            if let Some(found) = &found {
                let made = (|| {
                    let scale = [0x170, 0x174].map(|at| if number(at) == 0.0 { 1.0 } else { number(at) });
                    let before = asked.before.take().filter(|_| !reset && asked.last == Some(true));
                    let (guides, motion) = rr::guides(&renderer.device, list, found, render, &rr::Before { view: before.as_ref(), scale, traced: Some((jitter, said.inverted)) })?;
                    if asked.rays.is_none() {
                        asked.rays = Some(feature(ngx, asked.flags, list.as_raw(), most, output, auto_exposure, true)?);
                    }
                    let f = asked.rays.as_ref().ok_or("it is not made")?;
                    let map = Map(f.params as *mut Params);
                    let names = [c"DLSS.Input.DiffuseAlbedo", c"DLSS.Input.SpecularAlbedo", c"GBuffer.Normals", c"DLSSD.SpecularHitDistance"];
                    names.iter().zip(&guides).for_each(|(name, guide)| map.resource(name, guide.as_raw()));
                    map.resource(c"GBuffer.Roughness", std::ptr::null_mut());
                    // (It takes how far the rays went, or how what they show moves.)
                    map.resource(c"GBuffer.SpecularMvec", motion.as_ref().map_or(std::ptr::null_mut(), |m| m.as_raw()));
                    if motion.is_some() {
                        map.resource(c"DLSSD.SpecularHitDistance", std::ptr::null_mut());
                    }
                    // (There is a guide for the light under skin, `DLSSD.ScreenSpaceSubsurfaceScatteringGuide`. With what the engine's draws of it add to
                    // the picture in it, the library takes the detail of skin for that light and smooths it away: beards, pores and tattoos were gone.)
                    let (of_world, projection) = (found.view.of_world(), found.view.projection);
                    map.pointer(c"WorldToViewMatrix", of_world.as_ptr().cast());
                    map.pointer(c"ViewToClipMatrix", projection.as_ptr().cast());
                    let clean = if hdr && rr::raw() { rr::light(&renderer.device, list, &color, masks[0].as_deref(), render) } else { None };
                    map.resource(c"DLSS.Input.Bias.Current.Color.Mask", clean.as_ref().map_or(std::ptr::null_mut(), |c| c[1].as_raw()));
                    make(f, true, asked.last != Some(true), clean.as_ref().map_or(picture, |c| &c[0]), None)
                })();
                match made {
                    Ok(()) => {
                        rr::made();
                        asked.last = Some(true);
                        asked.missed = 0;
                        asked.before = found.exact.then_some(found.view);
                        let (since, pictures) = asked.steady.get_or_insert_with(|| (Instant::now(), 0));
                        *pictures = pictures.saturating_add(1);
                        if settled(*pictures, since.elapsed()) {
                            leave(asked.feature.take());
                        }
                        return Ok(());
                    }
                    Err(why) => rr::refused(&why),
                }
            }
            asked.steady = None;
            let missed = asked.missed;
            asked.missed = missed.saturating_add(1);
            // (No DLSS is made for one picture or two: its memory is more than a full card has.)
            if rr::on() && asked.feature.is_none() && stretch::wanted(missed) {
                let format = |f: u32| plain(windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(f as i32));
                let from = (color_given, as_it_is(&color));
                let into = (between.as_ref().unwrap_or(&out.resource), format(out.format));
                match stretch::record(&renderer.device, list, from, render, into, output, jitter) {
                    Ok(()) => {
                        asked.last = None;
                        return Ok(());
                    }
                    Err(why) => once(&why),
                }
            }
            if asked.feature.is_none() {
                match feature(ngx, asked.flags, list.as_raw(), most, output, auto_exposure, false) {
                    Ok(f) => asked.feature = Some(f),
                    Err(why) => {
                        asked.refused = Some((render, output, MODEL.load(Relaxed)));
                        return Err(why);
                    }
                }
            }
            let f = asked.feature.as_ref().ok_or("it is not made")?;
            let fresh = asked.last != Some(false);
            let ours = if its && !f.auto_exposure && who == Brightness::Ours {
                super::exposure::record(&renderer.device, list, (color_given, as_it_is(&color)), render, number(0x194), reset || fresh)
            } else {
                None
            };
            let done = make(f, false, fresh, picture, ours.as_ref());
            asked.last = done.is_ok().then_some(false);
            done
        })();
        drop(one);
        if done.is_ok() {
            // (By a name of its own: it was told of as the sharpening, which comes behind it.)
            if neural::may_record() {
                clock::part("DLSS 5");
            }
            let picture = neural::Picture {
                output: between.as_ref().unwrap_or(&out.resource),
                depth: &depth.resource,
                vectors: vectors_given,
                render,
                vectors_scale: said.vectors_scale,
                vectors_at_output,
                inverted: said.inverted,
                hdr,
                reset,
            };
            neural::record(&renderer.device, ngx, list, &picture);
        }
        clock::part("sharpening");
        match &between {
            Some(between) if done.is_ok() => sharpen::record(&renderer.device, list, between, &out, output, hdr),
            Some(between) => turn(list, between, Is::Written, Is::Home),
            None => {}
        }
        turn(list, &out.resource, Is::Written, Is::Home);
        clock::part("copies for pictures in between");
        if done.is_ok() {
            inputs = super::generate::copied(list, &depth, &vectors, said);
        }
    };
    // SAFETY: the caller's.
    unsafe { r.aside(&used, record) };
    if let Some(inputs) = inputs {
        super::generate::recorded(r.last(), inputs);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classic::by_mode::PRESET_M;

    #[test]
    fn a_missing_file_is_named_and_a_card_without_it_is_not_blamed_on_a_file() {
        let not_found = Some(0xBAD0_0004_u32);
        assert_eq!(missing(not_found, false).as_deref(), Some("nvngx_dlss.dll is missing: `mandy get-dlss` fetches it"));
        // The file is there, and the library does not take it; the card has none; the library did not say.
        for (why, file) in [(not_found, true), (Some(0xBAD0_0001_u32), false), (None, false)] {
            assert_eq!(missing(why, file), None, "{why:x?} {file}");
        }
    }

    /// What the library says with the models of one folder, `LEONIDA_NATIVE_TEST_MODELS`. (It begins once in a program, so this is one for by hand.)
    #[test]
    #[ignore = "asks NVIDIA's library about a folder"]
    fn what_the_library_has_with_a_folder() {
        let folder = std::path::PathBuf::from(std::env::var_os("LEONIDA_NATIVE_TEST_MODELS").expect("LEONIDA_NATIVE_TEST_MODELS names a folder"));
        let Some(gpu) = super::super::testgpu::Gpu::get() else { return };
        println!("{folder:?}: {:?}", prepare(&gpu.device, &[folder.clone()]));
        println!("{:?}", rr::there());
    }

    #[test]
    fn a_mac_has_apples_part_behind_the_drivers_and_a_pc_none() {
        let said = || vec![r"C:\nv\_nvngx.dll".to_owned()];
        assert_eq!(places(said(), None), [r"C:\nv\_nvngx.dll"]);
        assert_eq!(places(said(), Some(r"C:\windows\system32".into())), [r"C:\nv\_nvngx.dll", r"C:\windows\system32\nvngx.dll"]);
        assert_eq!(of_a_mac().is_some(), crate::panels::on_mac());
    }

    #[test]
    fn a_slow_card_gets_the_memory_of_the_one_without_rays_back_as_soon() {
        let seconds = Duration::from_secs;
        assert!(settled(300, seconds(5)) && settled(300, seconds(2)), "at 60 pictures a second and at 150, as ever");
        assert!(settled(35, seconds(5)), "at 7 a second it does not take three quarters of a minute");
        assert!(!settled(35, seconds(4)) && !settled(299, seconds(4)));
        assert!(!settled(3, seconds(9)), "a few pictures say nothing");
    }

    #[test]
    fn places_within_a_pixel_are_as_many_as_the_guide_says() {
        assert_eq!([2560, 1280, 1707].map(|render| phases(render, 2560, false)), [8, 32, 18]);
        assert_eq!([2560, 1280, 1707, 853].map(|render| phases(render, 2560, true)), [32, 32, 32, 73], "Ray Reconstruction wants no fewer than 32");
        let all: Vec<[f32; 2]> = (1..=8).map(|i| [halton(i, 2) - 0.5, halton(i, 3) - 0.5]).collect();
        assert!(all.iter().flatten().all(|v| (-0.5..0.5).contains(v)));
        assert_eq!(all[0][0], 0.0);
    }

    #[test]
    fn ray_reconstruction_is_not_told_to_find_the_exposure() {
        let flags = HDR | DEPTH_INVERTED;
        assert_eq!([true, false].map(|auto_exposure| marks(flags, auto_exposure, false)), [1 | 2 | 8 | 64, 1 | 2 | 8]);
        assert_eq!([true, false].map(|auto_exposure| marks(flags, auto_exposure, true)), [1 | 2 | 8; 2]);
        assert_eq!(marks(VECTORS_AT_OUTPUT | VECTORS_JITTERED, false, true), 4);
        assert_eq!([(true, false), (false, false), (true, true), (false, true)].map(|(own, rays)| exposure_scale(own, rays, Brightness::Night)), [1.0, 8.0, 1.0, 1.0]);
        assert_eq!([Brightness::Ours, Brightness::Its].map(|who| exposure_scale(false, false, who)), [1.0; 2]);
        // Ours goes to the presets that read it; what the player says goes to all.
        let of = |who, refused| [10, PRESET_K, 12, PRESET_M].map(|preset| who_for(who, preset, refused));
        assert_eq!(of(Brightness::Ours, false), [Brightness::Ours, Brightness::Ours, Brightness::Its, Brightness::Its]);
        assert_eq!((of(Brightness::Ours, true), of(Brightness::Night, true)), ([Brightness::Its; 4], [Brightness::Night; 4]));
        assert_eq!([None, Some(""), Some("1"), Some(" Off ")].map(brightness_of), [Brightness::Ours, Brightness::Ours, Brightness::Its, Brightness::Night]);
    }

    const CARDS: [Arch; 4] = [Arch::Blackwell, Arch::Ada, Arch::AmpereTuring, Arch::Other];
    const OUTPUT: [u32; 2] = [3840, 2160];
    /// What the engine draws for that: the full size, Quality, Balanced, Performance, Ultra Performance.
    const DRAWN: [[u32; 2]; 5] = [[3840, 2160], [2560, 1440], [2224, 1256], [1920, 1080], [1280, 720]];

    #[test]
    fn a_model_not_chosen_goes_by_the_quality_and_the_card() {
        let letters = |card| DRAWN.map(|render| letter(given(OURS, card, quality(render, OUTPUT))));
        assert_eq!(CARDS.map(letters), [["K", "M", "M", "M", "L"], ["K", "M", "M", "M", "L"], ["K"; 5], ["K"; 5]], "{CARDS:?}");
    }

    #[test]
    fn grain_is_kept_by_the_models_j_and_k_alone() {
        // (Quality, Balanced, Performance.)
        for part in [0.667, 0.58, 0.5] {
            assert_eq!(CARDS.map(|card| grainy(OURS, card, part)), CARDS.map(|card| !matches!(card, Arch::Ada | Arch::Blackwell)), "{part}");
            assert!(CARDS.iter().all(|&card| grainy(10, card, part) && grainy(PRESET_K, card, part) && !grainy(PRESET_M, card, part)), "{part}");
        }
        assert!(CARDS.iter().all(|&card| grainy(OURS, card, 1.0)), "each card has K for a picture that is not made larger");
    }

    #[test]
    fn a_model_the_player_chose_is_that_at_every_quality_on_every_card() {
        for (card, render) in CARDS.iter().flat_map(|card| DRAWN.map(|render| (*card, render))) {
            // (0 is the library's own choice, which can be asked for too.)
            for model in [0, 10, PRESET_K, 12, PRESET_M] {
                assert_eq!(given(model, card, quality(render, OUTPUT)), model, "{card:?} {render:?}");
            }
        }
    }

    /// Stands in for the library's parameters: it keeps the numbers it is told.
    #[repr(C)]
    struct Told {
        table: Box<[usize; 17]>,
        numbers: HashMap<std::ffi::CString, i64>,
    }

    impl Told {
        fn new() -> Box<Told> {
            let mut table = Box::new([0; 17]);
            table[slot::SET_I32] = told_i32 as *const () as usize;
            table[slot::SET_U32] = told_u32 as *const () as usize;
            table[slot::SET_POINTER] = told_nothing as *const () as usize;
            Box::new(Told { table, numbers: HashMap::new() })
        }

        fn number(&self, name: &CStr) -> i64 {
            self.numbers[name]
        }

        /// The model the library takes at a quality: it reads the word for that one alone.
        fn model(&self, quality: i64) -> u32 {
            let name = match quality {
                5 => c"DLSS.Hint.Render.Preset.DLAA",
                2 => c"DLSS.Hint.Render.Preset.Quality",
                1 => c"DLSS.Hint.Render.Preset.Balanced",
                0 => c"DLSS.Hint.Render.Preset.Performance",
                3 => c"DLSS.Hint.Render.Preset.UltraPerformance",
                _ => panic!("the library has no quality {quality}"),
            };
            self.number(name) as u32
        }
    }

    unsafe extern "C" fn told_nothing(_: *mut Params, _: *const i8, _: *const c_void) {}

    unsafe extern "C" fn told_i32(told: *mut Params, name: *const i8, value: i32) {
        // SAFETY: a `Told` of the test's, and a text with an end.
        unsafe { (*told.cast::<Told>()).numbers.insert(CStr::from_ptr(name).to_owned(), value.into()) };
    }

    unsafe extern "C" fn told_u32(told: *mut Params, name: *const i8, value: u32) {
        // SAFETY: as above.
        unsafe { (*told.cast::<Told>()).numbers.insert(CStr::from_ptr(name).to_owned(), value.into()) };
    }

    #[test]
    fn the_library_is_told_the_model_that_is_said_to_be_given() {
        for (card, render) in CARDS.iter().flat_map(|card| DRAWN.map(|render| (*card, render))) {
            for model in [OURS, 10, 12] {
                let (mut told, quality) = (Told::new(), quality(render, OUTPUT));
                let said = tell(Map((&raw mut *told).cast()), model, card, quality);
                assert_eq!((told.model(quality.into()), said), (given(model, card, quality), given(model, card, quality)), "{card:?} {render:?}");
            }
        }
    }

    /// A library that takes everything.
    fn takes_everything() -> Ngx {
        unsafe extern "C" fn allocate(out: *mut *mut Params) -> u32 {
            // SAFETY: the caller's place for the answer.
            unsafe { out.write(Box::into_raw(Told::new()).cast()) };
            1
        }
        unsafe extern "C" fn free(told: *mut Params) -> u32 {
            // SAFETY: made by `allocate`, and given back once.
            drop(unsafe { Box::from_raw(told.cast::<Told>()) });
            1
        }
        unsafe extern "C" fn make(_: *mut c_void, _: i32, told: *mut Params, out: *mut *mut c_void) -> u32 {
            // SAFETY: the caller's place for the answer.
            unsafe { out.write(told) };
            1
        }
        unsafe extern "C" fn evaluate(_: *mut c_void, _: *const c_void, _: *const Params, _: *const c_void) -> u32 {
            1
        }
        unsafe extern "C" fn release(_: *mut c_void) -> u32 {
            1
        }
        Ngx { allocate, able: allocate, destroy: free, create: make, evaluate, release }
    }

    /// DLSS's went back only with the next picture DLSS made: where another upscaler followed it, never.
    #[test]
    fn what_dlss_left_goes_back_whoever_comes_behind_it() {
        static GIVEN: Mutex<Vec<usize>> = Mutex::new(Vec::new());
        unsafe extern "C" fn release(feature: *mut c_void) -> u32 {
            held(&GIVEN).push(feature as usize);
            1
        }
        unsafe extern "C" fn destroy_params(params: *mut Params) -> u32 {
            held(&GIVEN).push(params as usize);
            1
        }
        let ngx = Ngx { release, destroy: destroy_params, ..takes_everything() };
        let feature = |handle| Some(Feature { handle, params: handle + 1, render: [1; 2], output: [1; 2], auto_exposure: false, model: 0 });
        let mut name = NEXT.fetch_add(1, Relaxed);
        held(&CONTEXTS).get_or_insert_default().insert(name, Asked { feature: feature(0x70), rays: feature(0x80), ..Asked::default() });
        // The engine ends with it. The card may still use both.
        assert_eq!((destroy(&mut name, 0), name), (DONE, 0));
        swept(Some(&ngx));
        assert!(held(&GIVEN).is_empty());
        LEFT.is_older(Duration::from_secs(60));
        {
            let _somebody_records = held(&CONTEXTS);
            swept(Some(&ngx));
            assert!(held(&GIVEN).is_empty());
        }
        // (Another test may have the library just now.)
        let until = Instant::now() + Duration::from_secs(20);
        while held(&GIVEN).is_empty() && Instant::now() < until {
            swept(Some(&ngx));
            std::thread::sleep(Duration::from_millis(5));
        }
        swept(Some(&ngx));
        assert_eq!(*held(&GIVEN), [0x70, 0x71, 0x80, 0x81]);
    }

    /// While somebody records a picture the engine's questions are answered all the same, and with what they are answered else.
    #[test]
    fn a_question_does_not_wait_for_the_picture_that_is_recorded() {
        fn answers(context: *mut usize) -> ([f32; 2], i32) {
            let (mut x, mut y, mut n) = (0f32, 0f32, 0i32);
            let mut asks = [0u64; 8];
            (asks[0], asks[2], asks[3], asks[4]) = (0x1_0005, 7 | 32 << 32, &raw mut x as u64, &raw mut y as u64);
            assert_eq!(query(context, asks.as_mut_ptr().cast()), DONE);
            (asks[0], asks[2], asks[3]) = (0x1_0004, 1706 | 2560 << 32, &raw mut n as u64);
            assert_eq!(query(context, asks.as_mut_ptr().cast()), DONE);
            ([x, y], n)
        }
        let mut name = NEXT.fetch_add(1, Relaxed);
        held(&CONTEXTS).get_or_insert_default().insert(name, Asked::default());
        let usual = answers(std::ptr::null_mut());
        assert_eq!(usual.0, [halton(8, 2) - 0.5, halton(8, 3) - 0.5]);
        // (Else nobody would come to an end here.)
        let meanwhile = {
            let _somebody_records = held(&CONTEXTS);
            let (said, hears) = std::sync::mpsc::channel();
            std::thread::spawn(move || _ = said.send(answers(&mut { name })));
            hears.recv_timeout(Duration::from_secs(20))
        };
        assert_eq!(meanwhile, Ok(usual));
        assert_eq!(destroy(&mut name, 0), DONE);
    }

    /// A feature made with a library that takes everything: what the panel and the log say of its model is what that library was told.
    #[test]
    fn the_panel_and_the_log_name_the_model_a_feature_was_made_with() {
        let ngx = takes_everything();
        // (Another test's feature would have its model said here.)
        let _one = held(&ONE);
        for render in DRAWN {
            let made = feature(&ngx, HDR | DEPTH_INVERTED, std::ptr::null_mut(), render, OUTPUT, false, false).unwrap();
            // SAFETY: `allocate` made it, and `free` has not had it yet.
            let told = unsafe { &*(made.params as *const Told) };
            let taken = told.model(told.number(c"PerfQualityValue"));
            assert_eq!(taken, given(OURS, mfg::arch(), quality(render, OUTPUT)), "{render:?}");
            assert_eq!(preset(), Some(letter(taken)), "{render:?}");
            // SAFETY: nothing has it any more.
            unsafe { (ngx.destroy)(made.params as *mut Params) };
        }
    }

    #[test]
    fn the_engine_s_questions_are_answered() {
        let mut count = 0i32;
        let mut desc = [0u64; 4];
        desc[0] = 0x1_0004;
        desc[2] = 1280 | 2560 << 32;
        desc[3] = &raw mut count as u64;
        assert_eq!((query(std::ptr::null_mut(), desc.as_mut_ptr().cast()), count), (DONE, 32));
        desc[0] = 5;
        assert_eq!(query(std::ptr::null_mut(), desc.as_mut_ptr().cast()), UNKNOWN);
    }

    /// The report on a lost card names the library it stopped in: each of their calls comes right behind its own name.
    #[test]
    fn each_library_records_under_its_own_name() {
        let source = include_str!("dlss.rs").replace("\r\n", "\n");
        let source = &source[..source.find("\nmod tests {").expect("the tests")];
        for (call, name, sites) in [("context.record(", "\"FSR\"", 1), ("xess::record(", "\"XeSS\"", 1), ("(ngx.evaluate)(", "\"DLSS\"", 1), ("neural::record(", "\"DLSS 5\"", 1), ("sharpen::record(", "\"sharpening\"", 2)] {
            let calls: Vec<usize> = source.match_indices(call).map(|(at, _)| at).collect();
            assert_eq!(calls.len(), sites, "{call} another place where it records");
            for at in calls {
                let part = source[..at].rfind("clock::part(").unwrap_or_else(|| panic!("{call} no name before it"));
                let between = &source[part..at];
                assert!(between.lines().next().is_some_and(|line| line.contains(name)), "{call} behind {between}");
                assert!(between.lines().count() < 24, "{call} {} lines behind its name", between.lines().count());
            }
        }
    }
}
