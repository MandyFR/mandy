//! The side channels on a 5.1 output whose surround speakers are rear ones
//! (`LEONIDA_AUDIO_51_REAR`).
//!
//! The title gives its sound to Windows as spatial audio objects, one per
//! speaker, and calls the surrounds of a 5.1 set "side left" and "side
//! right". Windows knows two kinds of 5.1 output: with side speakers (mask
//! 0x60F) and with rear ones (0x3F, what many drivers and receivers offer).
//! On the second kind it has no speaker for a side object and drops it, so
//! everything the title sends to the surrounds is silent.
//!
//! On such an output, and only there, the two objects are asked for as "back
//! left" and "back right": the same two channels, by the name the output has
//! them under. A stereo, a 5.1 side, a 7.1 or any other output is not
//! touched: nothing is even hooked. A title that asks for back objects
//! itself is not either. If Windows refuses the stream so renamed, the title
//! gets the one it asked for, as before.
//!
//! The two methods concerned (`ISpatialAudioClient::ActivateSpatialAudioStream`
//! and `ISpatialAudioObjectRenderStream::ActivateSpatialAudioObject`) are
//! reached by their slots in the classes' method tables, when the title sets
//! its output up on a playback device (`crate::spatial_fallback`).
//!
//! The first of them is also where `crate::sound_log` learns of the stream the
//! title makes, on any output: with it on, that method is hooked always.

use std::ffi::c_void;
use std::mem::{ManuallyDrop, offset_of};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use windows::Win32::Media::Audio::{
    IAudioClient, IMMDevice, ISpatialAudioClient, ISpatialAudioClient_Vtbl, ISpatialAudioObjectRenderStream,
    ISpatialAudioObjectRenderStream_Vtbl, SpatialAudioObjectRenderStreamActivationParams, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CLSCTX_ALL, CoTaskMemFree};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{GUID, Interface};
use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};

const E_FAIL: i32 = 0x8000_4005_u32 as i32;

/// `AudioObjectType`: the side pair and the back pair.
const SIDE_LEFT: i32 = 0x20;
const SIDE_RIGHT: i32 = 0x40;
const BACK_LEFT: i32 = 0x80;
const BACK_RIGHT: i32 = 0x100;
const SIDES: i32 = SIDE_LEFT | SIDE_RIGHT;
const BACKS: i32 = BACK_LEFT | BACK_RIGHT;

/// `KSAUDIO_SPEAKER_5POINT1`: front pair, centre, low frequencies, back pair.
const REAR_5_1: u32 = 0x3F;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
/// `cbSize` of a `WAVEFORMATEXTENSIBLE`.
const EXTENSION: u16 = 22;
/// More than any activation parameters take.
const MOST_PARAMS: usize = 64 << 10;

const ACTIVATE_STREAM: usize = offset_of!(ISpatialAudioClient_Vtbl, ActivateSpatialAudioStream) / size_of::<usize>();
const ACTIVATE_OBJECT: usize =
    offset_of!(ISpatialAudioObjectRenderStream_Vtbl, ActivateSpatialAudioObject) / size_of::<usize>();

type ActivateStream =
    unsafe extern "system" fn(*mut c_void, *const PROPVARIANT, *const GUID, *mut *mut c_void) -> i32;
type ActivateObject = unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> i32;

/// Whether an output of this format is a 5.1 one with rear speakers.
fn is_rear(channels: u16, tag: u16, extension: u16, mask: u32) -> bool {
    channels == 6 && tag == WAVE_FORMAT_EXTENSIBLE && extension >= EXTENSION && mask == REAR_5_1
}

/// The objects asked for with the side pair named back; `None` where there is
/// nothing to rename: no side pair, or back objects of the title's own.
fn renamed_mask(mask: i32) -> Option<i32> {
    (mask & SIDES == SIDES && mask & BACKS == 0).then_some(mask & !SIDES | BACKS)
}

/// The one object of a renamed stream.
fn renamed(kind: i32) -> i32 {
    match kind {
        SIDE_LEFT => BACK_LEFT,
        SIDE_RIGHT => BACK_RIGHT,
        other => other,
    }
}

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_AUDIO_51_REAR"))
}

/// Whether the output the title sets up now is a 5.1 one with rear speakers.
static REAR: AtomicBool = AtomicBool::new(false);
/// The slots of method tables that lead here, and what was in them.
static HOOKED: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());
/// The last streams made with the pair renamed (the title has one, and makes
/// another when the playback device changes).
static RENAMED: [AtomicUsize; 8] = [const { AtomicUsize::new(0) }; 8];
static NEXT: AtomicUsize = AtomicUsize::new(0);

/// Notes whether `stream` was made with the pair renamed (another one may
/// have been at its address before).
fn note(stream: usize, is_renamed: bool) {
    for held in &RENAMED {
        let _ = held.compare_exchange(stream, 0, Ordering::AcqRel, Ordering::Relaxed);
    }
    if is_renamed {
        RENAMED[NEXT.fetch_add(1, Ordering::Relaxed) % RENAMED.len()].store(stream, Ordering::Release);
    }
}

/// The address of slot `index` of the method table of `object`.
///
/// # Safety
/// `object` is a live COM object.
pub(crate) unsafe fn slot(object: *mut c_void, index: usize) -> *mut usize {
    // SAFETY: a COM object begins with the address of its method table.
    unsafe { (*object.cast::<*mut usize>()).add(index) }
}

/// What was in the slot at `at` before [`hook`].
fn original(at: *mut usize) -> Option<usize> {
    let hooked = HOOKED.lock().unwrap_or_else(PoisonError::into_inner);
    hooked.iter().find(|h| h.0 == at as usize).map(|h| h.1)
}

/// Makes the slot at `at` lead to `to`; whether it does.
///
/// # Safety
/// `at` is a slot of a live method table, and `to` has its method's signature.
pub(crate) unsafe fn hook(at: *mut usize, to: usize) -> bool {
    let mut hooked = HOOKED.lock().unwrap_or_else(PoisonError::into_inner);
    if hooked.iter().any(|h| h.0 == at as usize) {
        return true;
    }
    let mut was = 0;
    // SAFETY: the caller's slot; executable as well, for a table that shares its page with code.
    unsafe {
        if VirtualProtect(at.cast(), size_of::<usize>(), PAGE_EXECUTE_READWRITE, &mut was) == 0 {
            return false;
        }
        // Known before a call can come through the slot.
        hooked.push((at as usize, at.read_volatile()));
        AtomicUsize::from_ptr(at).store(to, Ordering::Release);
        VirtualProtect(at.cast(), size_of::<usize>(), was, &mut was);
    }
    true
}

/// Looks at the playback device the title is about to set its output up on.
///
/// # Safety
/// `device` is null or a live `IMMDevice` for the time of the call.
pub(crate) unsafe fn watch(device: *mut c_void) {
    let log = crate::sound_log::on();
    if device.is_null() || !(on() || log) {
        return;
    }
    // SAFETY: borrowed: never released here.
    let device: ManuallyDrop<IMMDevice> = ManuallyDrop::new(unsafe { IMMDevice::from_raw(device) });
    let rear = unsafe { has_rear_speakers(&device, log) } && on();
    REAR.store(rear, Ordering::Release);
    if !rear && !log {
        return;
    }
    // SAFETY: a client of our own, let go at the end; its class's table stays.
    let hooked = unsafe {
        device
            .Activate::<ISpatialAudioClient>(CLSCTX_ALL, None)
            .is_ok_and(|client| hook(slot(client.as_raw(), ACTIVATE_STREAM), activate_stream as ActivateStream as usize))
    };
    if !hooked && rear {
        tracing::warn!("audio: a 5.1 output with rear speakers, but its spatial client cannot be reached: the surrounds may be silent");
    }
}

/// Whether the device's own format is 5.1 with rear speakers. With `said`, the device and its format are said, with how
/// often it asks for a buffer.
///
/// # Safety
/// `device` is live.
unsafe fn has_rear_speakers(device: &IMMDevice, said: bool) -> bool {
    // SAFETY: `GetMixFormat` gives memory to free with `CoTaskMemFree`; what follows a format's first
    // fields is read only where `cbSize` says it is there.
    unsafe {
        let Ok(client) = device.Activate::<IAudioClient>(CLSCTX_ALL, None) else { return false };
        let Ok(format) = client.GetMixFormat() else { return false };
        if format.is_null() {
            return false;
        }
        let (channels, tag, extension) = ((*format).nChannels, (*format).wFormatTag, (*format).cbSize);
        let mask = if tag == WAVE_FORMAT_EXTENSIBLE && extension >= EXTENSION {
            std::ptr::addr_of!((*format.cast::<WAVEFORMATEXTENSIBLE>()).dwChannelMask).read_unaligned()
        } else {
            0
        };
        if said {
            // In hundreds of nanoseconds.
            let (mut period, mut least) = (0, 0);
            let _ = client.GetDevicePeriod(Some(&mut period), Some(&mut least));
            let (rate, bits) = ((*format).nSamplesPerSec, (*format).wBitsPerSample);
            let (name, kind) = crate::spatial_fallback::name_and_kind(device);
            tracing::info!(
                device = name.as_deref().unwrap_or("not said"),
                kind,
                rate,
                channels,
                bits,
                speakers = format_args!("{mask:#x}"),
                period_ms = period as f64 / 1e4,
                least_period_ms = least as f64 / 1e4,
                "audio: the playback device's own format"
            );
        }
        CoTaskMemFree(Some(format.cast()));
        is_rear(channels, tag, extension, mask)
    }
}

/// `params` with the pair renamed: the blob they point at now (it must
/// outlive them), the variant that points at it, and the two masks.
///
/// # Safety
/// `params` is null or an activation's parameters.
unsafe fn renamed_params(params: *const PROPVARIANT) -> Option<(Vec<u8>, ManuallyDrop<PROPVARIANT>, i32, i32)> {
    // SAFETY: a `VT_BLOB` points at `cbSize` bytes, those of the activation parameters if they are as many.
    unsafe {
        let given = params.as_ref()?;
        let inner = &*given.Anonymous.Anonymous;
        if inner.vt != VT_BLOB {
            return None;
        }
        let blob = inner.Anonymous.blob;
        let len = blob.cbSize as usize;
        if blob.pBlobData.is_null()
            || !(size_of::<SpatialAudioObjectRenderStreamActivationParams>()..=MOST_PARAMS).contains(&len)
        {
            return None;
        }
        let at = offset_of!(SpatialAudioObjectRenderStreamActivationParams, StaticObjectTypeMask);
        let mask = blob.pBlobData.add(at).cast::<i32>().read_unaligned();
        let now = renamed_mask(mask)?;
        let mut bytes = std::slice::from_raw_parts(blob.pBlobData, len).to_vec();
        bytes.as_mut_ptr().add(at).cast::<i32>().write_unaligned(now);
        // A copy of the caller's variant, never cleared: what else it holds stays the caller's.
        let mut copy = ManuallyDrop::new(std::ptr::read(params));
        (*copy.Anonymous.Anonymous).Anonymous.blob.pBlobData = bytes.as_mut_ptr();
        Some((bytes, copy, mask, now))
    }
}

unsafe extern "system" fn activate_stream(
    this: *mut c_void,
    params: *const PROPVARIANT,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    // SAFETY: only `ISpatialAudioClient`'s slot leads here, so these are its method's arguments, handed on.
    unsafe {
        let Some(to) = original(slot(this, ACTIVATE_STREAM)) else { return E_FAIL };
        let to = std::mem::transmute::<usize, ActivateStream>(to);
        let render = iid.as_ref() == Some(&ISpatialAudioObjectRenderStream::IID);
        let wanted = REAR.load(Ordering::Acquire) && render;
        let changed = if wanted { renamed_params(params) } else { None };
        let mut is_renamed = false;
        let mut hr = E_FAIL;
        if let Some((_bytes, params, from, now)) = &changed {
            hr = to(this, &raw const **params, iid, out);
            is_renamed = hr >= 0;
            if is_renamed {
                tracing::info!(
                    from = format_args!("{from:#x}"),
                    to = format_args!("{now:#x}"),
                    "audio: a 5.1 output with rear speakers: the title's side channels go to them (LEONIDA_AUDIO_51_REAR)"
                );
            } else {
                tracing::warn!(
                    hresult = format_args!("{:#010x}", hr as u32),
                    "audio: the output refused the side channels as rear ones; asked for as the title does"
                );
            }
        }
        if !is_renamed {
            hr = to(this, params, iid, out);
        }
        let stream = if hr >= 0 { out.as_ref().copied().unwrap_or_default() } else { std::ptr::null_mut() };
        if !stream.is_null() {
            note(stream as usize, is_renamed);
            if render {
                crate::sound_log::stream_made(stream, params);
            }
            if is_renamed && !hook(slot(stream, ACTIVATE_OBJECT), activate_object as ActivateObject as usize) {
                tracing::warn!("audio: the stream's objects cannot be reached: the surrounds may be silent");
            }
        }
        hr
    }
}

unsafe extern "system" fn activate_object(this: *mut c_void, kind: i32, out: *mut *mut c_void) -> i32 {
    // SAFETY: only the render stream's slot leads here, so these are its method's arguments, handed on.
    unsafe {
        let Some(to) = original(slot(this, ACTIVATE_OBJECT)) else { return E_FAIL };
        let is_renamed = RENAMED.iter().any(|s| s.load(Ordering::Acquire) == this as usize);
        std::mem::transmute::<usize, ActivateObject>(to)(this, if is_renamed { renamed(kind) } else { kind }, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicI32;
    use windows::Win32::Media::Audio::AudioObjectType;

    #[test]
    fn only_a_5_1_output_with_rear_speakers_is_one() {
        assert!(is_rear(6, WAVE_FORMAT_EXTENSIBLE, 22, 0x3F));
        // 5.1 with side speakers, 7.1, stereo, a format that says no speakers.
        assert!(!is_rear(6, WAVE_FORMAT_EXTENSIBLE, 22, 0x60F));
        assert!(!is_rear(8, WAVE_FORMAT_EXTENSIBLE, 22, 0x63F));
        assert!(!is_rear(2, WAVE_FORMAT_EXTENSIBLE, 22, 0x3));
        assert!(!is_rear(6, 1, 0, 0x3F));
        assert!(!is_rear(6, WAVE_FORMAT_EXTENSIBLE, 0, 0x3F));
    }

    #[test]
    fn the_side_pair_is_renamed_only_whole_and_with_no_back_pair() {
        // Front pair, centre, low frequencies (0x2, 0x4, 0x8, 0x10) and the sides.
        assert_eq!(renamed_mask(0x7E), Some(0x19E));
        assert_eq!(renamed_mask(0x1E), None);
        assert_eq!(renamed_mask(SIDE_LEFT), None);
        assert_eq!(renamed_mask(0x1FE), None, "7.1: both pairs");
        assert_eq!([renamed(SIDE_LEFT), renamed(SIDE_RIGHT), renamed(0x2)], [BACK_LEFT, BACK_RIGHT, 0x2]);
    }

    static MASK: AtomicI32 = AtomicI32::new(0);
    static KIND: AtomicI32 = AtomicI32::new(0);
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    static REFUSES_BACKS: AtomicBool = AtomicBool::new(false);
    static STREAM: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "system" fn a_stream(
        _: *mut c_void,
        params: *const PROPVARIANT,
        _: *const GUID,
        out: *mut *mut c_void,
    ) -> i32 {
        // SAFETY: the test's own parameters.
        unsafe {
            let blob = (&(*params).Anonymous.Anonymous).Anonymous.blob;
            let params = blob.pBlobData.cast::<SpatialAudioObjectRenderStreamActivationParams>().read_unaligned();
            let mask = { params.StaticObjectTypeMask }.0;
            MASK.store(mask, Ordering::Relaxed);
            CALLS.fetch_add(1, Ordering::Relaxed);
            if REFUSES_BACKS.load(Ordering::Relaxed) && mask & BACKS != 0 {
                return E_FAIL;
            }
            *out = STREAM.load(Ordering::Relaxed) as *mut c_void;
        }
        0
    }

    unsafe extern "system" fn an_object(_: *mut c_void, kind: i32, _: *mut *mut c_void) -> i32 {
        KIND.store(kind, Ordering::Relaxed);
        0
    }

    /// The whole way through two stand-in objects, called by their method tables as the title does.
    #[test]
    fn the_title_s_calls_are_renamed_on_a_rear_output_alone() {
        let mut client_table = vec![0usize; ACTIVATE_STREAM + 1];
        client_table[ACTIVATE_STREAM] = a_stream as ActivateStream as usize;
        let mut stream_table = vec![0usize; ACTIVATE_OBJECT + 1];
        stream_table[ACTIVATE_OBJECT] = an_object as ActivateObject as usize;
        let client = [client_table.as_mut_ptr() as usize];
        let stream = [stream_table.as_mut_ptr() as usize];
        STREAM.store(stream.as_ptr() as usize, Ordering::Relaxed);
        let this = client.as_ptr() as *mut c_void;

        let mut asked: SpatialAudioObjectRenderStreamActivationParams = unsafe { std::mem::zeroed() };
        asked.StaticObjectTypeMask = AudioObjectType(0x7E);
        let mut params = ManuallyDrop::new(PROPVARIANT::default());
        // SAFETY: fields of a variant of ours.
        unsafe {
            (*params.Anonymous.Anonymous).vt = VT_BLOB;
            (*params.Anonymous.Anonymous).Anonymous.blob.cbSize = size_of_val(&asked) as u32;
            (*params.Anonymous.Anonymous).Anonymous.blob.pBlobData = (&raw mut asked).cast();
        }
        // What the title does: a stream, then its side left object.
        let play = |iid: &GUID| {
            CALLS.store(0, Ordering::Relaxed);
            let mut out = std::ptr::null_mut();
            // SAFETY: the stand-ins' tables hold functions of these signatures.
            unsafe {
                let activate: ActivateStream = std::mem::transmute(slot(this, ACTIVATE_STREAM).read());
                assert_eq!(activate(this, &raw const *params, iid, &mut out), 0);
                assert_eq!(out as usize, STREAM.load(Ordering::Relaxed));
                let object: ActivateObject = std::mem::transmute(slot(out, ACTIVATE_OBJECT).read());
                assert_eq!(object(out, SIDE_LEFT, std::ptr::null_mut()), 0);
            }
            (MASK.load(Ordering::Relaxed), KIND.load(Ordering::Relaxed), CALLS.load(Ordering::Relaxed))
        };
        let render = &ISpatialAudioObjectRenderStream::IID;
        // SAFETY: a table of ours, and the method's own signature.
        assert!(unsafe { hook(slot(this, ACTIVATE_STREAM), activate_stream as ActivateStream as usize) });

        REAR.store(true, Ordering::Relaxed);
        assert_eq!(play(render), (0x19E, BACK_LEFT, 1));
        // (A copy: the structure is packed.)
        let mask = { asked.StaticObjectTypeMask };
        assert_eq!(mask.0, 0x7E, "the title's own parameters are as they were");
        // Another interface is not this one.
        assert_eq!(play(&IAudioClient::IID), (0x7E, SIDE_LEFT, 1));
        // Refused: what the title asked for, and its objects by their names.
        REFUSES_BACKS.store(true, Ordering::Relaxed);
        assert_eq!(play(render), (0x7E, SIDE_LEFT, 2));
        // Another output.
        REFUSES_BACKS.store(false, Ordering::Relaxed);
        REAR.store(false, Ordering::Relaxed);
        assert_eq!(play(render), (0x7E, SIDE_LEFT, 1));
    }
}
