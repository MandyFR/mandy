// The interface below follows AMD's Anti-Lag 2.0 SDK (`ffx_antilag2_dx12.h`,
// GPUOpen-LibrariesAndSDKs/AntiLag2-SDK), whose notice is:
//
// This file is part of the Anti-Lag 2.0 SDK.
//
// Copyright (c) 2024 Advanced Micro Devices, Inc. All rights reserved.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.

//! `LEONIDA_ANTILAG2=1`: AMD Anti-Lag 2.0 on an AMD card, opt-in: the driver
//! holds each of the title's frames back, at its start, as long as the work
//! the card has in front of it allows, so that what the player did a moment
//! later is in the frame shown.
//!
//! Ported from Mandy's tree, tag `avant-fork-0912`
//! (`d3d12/crates/leonida-gpu/src/antilag.rs`), opt-in as its code had it
//! (its beta branch turned it on through `beta-defaults.txt`, so that an AMD
//! card tests it). Measured there on an RX 7900 XTX, in a scene where the
//! processor was the limit: no clear change of the frame time, the driver
//! holding the title's thread 0.13 to 0.28 ms a frame; what it gains where
//! the card is the limit, and the latency, were not measured (Mandy's
//! `d3d12/docs/findings.md`, 2026-12-06).
//!
//! The call is made once a frame, where the title's frame-start wait ends
//! ([`crate::frame`], on the title's submit thread): there its frame begins,
//! as in Mandy's. The title's own threads read what the player holds at that
//! point, not the waiting one: in one run on Mandy 86.5 % of their reads came
//! after that wait was logged (which is after the call) and 13.5 % within
//! 2 ms before it. This base also has a hook at the title's in-game tick on
//! its update thread, where Reflex sleeps ([`crate::reflex`]); AMD's SDK asks
//! for the call before the input is read, which that place may fit better.
//! Not moved here: not measured.
//!
//! The how is AMD's public SDK's (`GPUOpen-LibrariesAndSDKs/AntiLag2-SDK`,
//! MIT: `ffx_antilag2_dx12.h`). The driver of an AMD card has `amdxc64.dll`
//! loaded with the device; its `AmdExtD3DCreateInterface` gives
//! `IAmdExtAntiLagApi`, whose one method takes the state (on or off, and a
//! frame limit: none here), sent when it changes, and is called once a frame
//! with nothing, in which the driver waits. With the state off that call has
//! no effect, and is made all the same, as the SDK makes it: the driver's
//! overlay reads a frame without it as no integration at all. Nothing is
//! loaded from disk: an `amdxc64.dll` is used only where the driver itself
//! loaded it.
//!
//! With the switch unset nothing is asked. On another vendor's card, or under
//! Wine or Proton (untested there), nothing is asked either (`CONTRIBUTING.md`
//! Rule 2: an AMD-only path behind the adapter's vendor). With
//! a driver that does not give its interface or does not answer `S_OK` to
//! the state it is started with, the driver is asked once and no more (said
//! once). Off while Streamline presents ([`crate::slfg`]: Reflex paces the
//! title's frames there) or frames are generated ([`crate::dlssfg`]: FSR's,
//! or any other generator's, two or more shown for each of the title's):
//! Anti-Lag 2 would have to be told which shown frames are the title's own
//! (the SDK's `APIData_v2`, or FSR 3.1.1's frame generation telling the
//! driver itself), which this does not do: a later step. `LEONIDA_AB` can
//! turn it (builds with `diagnostics`). Each change of the state the driver
//! takes is said in the log.
//!
//! How long the driver waits is its own: this says where a frame begins. It
//! is not said here what that gains: the gate measures frame rates, not the
//! time from a click to its pixel (AMD's overlay, Alt+Shift+L, and its Frame
//! Latency Meter do). An interface the driver does not start is let go of;
//! any other lives as long as the process: the device does, and nothing
//! ends it.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use windows::Win32::Graphics::Direct3D12::ID3D12Device;
use windows::core::{GUID, Interface};

/// What the SDK's state carries (`APIData_v1`): 32 bytes, which the driver checks.
#[repr(C)]
struct ApiData {
    /// The structure's size.
    size: u32,
    /// 1.
    version: u32,
    /// 1: on. 2: off.
    mode: u32,
    /// Nothing: what C leaves between `mode` and the pointer's 8-byte boundary, said to be 0.
    spare: u32,
    /// A control string of the SDK's own; none here.
    control: *const u8,
    control_len: u32,
    /// A frame limit the driver would keep; 0: none.
    max_fps: u32,
}
const _: () = assert!(std::mem::size_of::<ApiData>() == 32);

/// `IAmdExtAntiLagApi`.
const IID: GUID = GUID::from_u128(0x44085fbe_e839_40c5_bf38_0ebc5ab4d0a6);

/// `HRESULT (__cdecl* AmdExtD3DCreateInterface)(IUnknown*, REFIID, void**)`: the device, the
/// interface's id, room for it.
type CreateInterface = unsafe extern "C" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32;

/// The interface's one method, `UpdateAntiLagState`.
type Update = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;

/// The interface's vtable, as the SDK declares the interface: `IUnknown`'s three methods, then
/// `UpdateAntiLagState`.
#[repr(C)]
struct Methods {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    update: Update,
}

/// The driver's interface; null where there is none to ask.
static INTERFACE: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

/// What the driver was last told: the state goes to it when it changes, not each frame.
static TOLD: AtomicBool = AtomicBool::new(false);

macro_rules! once {
    ($level:ident, $($arg:tt)*) => {{
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::$level!($($arg)*));
    }};
}

/// The switch.
const SWITCH: &str = "LEONIDA_ANTILAG2";

/// Whether the switch is on, read once.
fn switch_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on(SWITCH))
}

/// Whether the switch is on now: as `LEONIDA_AB`'s phase has it where it names the switch.
fn asked() -> bool {
    #[cfg(all(windows, feature = "diagnostics"))]
    if let Some(on) = crate::ab::pick(SWITCH) {
        return on;
    }
    switch_on()
}

/// Whether the switch is asked for at all: on, or named in `LEONIDA_AB`, whose phases turn it
/// later.
fn at_all() -> bool {
    #[cfg(all(windows, feature = "diagnostics"))]
    if crate::ab::bit(SWITCH).is_some() {
        return true;
    }
    switch_on()
}

/// Whether another paces the title's frames: Streamline's frame generation swap chain is set
/// up ([`crate::slfg::live`]: it has the presents and paces them), or a generator of ours (or
/// AMD's swap chain, [`crate::fsrsc`]) shows two or more for each of the title's.
fn another_paces() -> bool {
    let generated = crate::dlssfg::generated_each().max(u32::from(crate::fsrsc::wants()));
    paced_by_another(crate::slfg::live(), generated)
}

/// The rule of [`another_paces`]: Streamline's swap chain is `streamline_live`, and a generator
/// of ours makes `generated_each` frames to each of the title's (0: none).
fn paced_by_another(streamline_live: bool, generated_each: u32) -> bool {
    streamline_live || generated_each > 0
}

/// The state a frame is told: on where the switch is on and no other paces the title's frames.
fn wanted(switch_on: bool, another_paces: bool) -> bool {
    switch_on && !another_paces
}

/// Whether the driver is asked at all: the switch asked for, the device on an AMD card, and not
/// under Wine or Proton (untested there).
fn to_ask(asked_at_all: bool, amd: bool, wine: bool) -> bool {
    asked_at_all && amd && !wine
}

/// After the device is made, on `amd` whether its adapter is AMD's and `wine` whether this runs
/// under Wine or Proton: the driver's interface, if the switch is asked for, the card is AMD's,
/// the driver has it and it takes its state; said once either way where the switch is asked
/// for (unset: nothing is read or said).
pub(crate) fn start(device: &ID3D12Device, amd: bool, wine: bool) {
    let asked_at_all = at_all();
    if !to_ask(asked_at_all, amd, wine) {
        if asked_at_all {
            let why = if wine {
                "under Wine or Proton"
            } else {
                "not an AMD card"
            };
            tracing::info!(why, "AMD Anti-Lag 2.0 (LEONIDA_ANTILAG2) is not asked for");
        }
        return;
    }
    match find(device).and_then(kept) {
        Ok(interface) => {
            TOLD.store(false, Ordering::Relaxed);
            INTERFACE.store(interface, Ordering::Release);
            tracing::info!("AMD Anti-Lag 2.0 (LEONIDA_ANTILAG2): the driver gives its interface");
        }
        Err(why) => tracing::info!(
            why,
            "AMD Anti-Lag 2.0 (LEONIDA_ANTILAG2) is not had on this PC"
        ),
    }
}

/// The interface once the driver took its state off with exactly `S_OK`, as the SDK's own start
/// keeps it ("Anti-Lag 2.0 is disabled during initialization"; anything but `S_OK` lets it go).
fn kept(interface: *mut c_void) -> Result<*mut c_void, String> {
    let hr = tell(interface, false);
    if hr == 0 {
        return Ok(interface);
    }
    // SAFETY: the driver's interface, which nothing else holds.
    unsafe { release(interface) };
    Err(format!(
        "the driver did not take its state off ({hr:#010x})"
    ))
}

/// The interface of the driver that loaded its own DLL, for `device`.
fn find(device: &ID3D12Device) -> Result<*mut c_void, String> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    // Not loaded from disk: only the driver's own, which it loads with a device on its card.
    // SAFETY: a name.
    let module = unsafe { GetModuleHandleW(windows_sys::w!("amdxc64.dll")) };
    if module.is_null() {
        return Err(
            "the AMD driver's amdxc64.dll is not loaded (Proton and Wine have none)".into(),
        );
    }
    // SAFETY: the exported name.
    let exported = unsafe { GetProcAddress(module, c"AmdExtD3DCreateInterface".as_ptr().cast()) };
    let Some(exported) = exported else {
        return Err(
            "this AMD driver's amdxc64.dll does not export AmdExtD3DCreateInterface".into(),
        );
    };
    // SAFETY: the signature AMD's SDK gives it.
    let create: CreateInterface = unsafe { std::mem::transmute(exported) };
    let mut interface: *mut c_void = std::ptr::null_mut();
    // SAFETY: a live device, the interface's id, and room for what it hands out.
    let hr = unsafe { create(device.as_raw(), &IID, &mut interface) };
    if hr != 0 || interface.is_null() {
        // As at the SDK's own end: whatever was handed out is let go of.
        if !interface.is_null() {
            // SAFETY: what the driver handed out, which nothing else holds.
            unsafe { release(interface) };
        }
        return Err(format!(
            "AmdExtD3DCreateInterface gave {hr:#010x} for IAmdExtAntiLagApi"
        ));
    }
    Ok(interface)
}

/// The interface's one method, `UpdateAntiLagState`.
///
/// # Safety
///
/// `interface` is what the driver gave, or a stand-in with the same shape: its first word is
/// its [`Methods`]' address.
unsafe fn update(interface: *mut c_void, data: *mut c_void) -> i32 {
    // SAFETY: as said.
    unsafe {
        let methods = *(interface as *const *const Methods);
        ((*methods).update)(interface, data)
    }
}

/// `IUnknown::Release` of `interface`: the references left.
///
/// # Safety
///
/// As for [`update`], and a reference of it to let go of.
unsafe fn release(interface: *mut c_void) -> u32 {
    // SAFETY: as said.
    unsafe {
        let methods = *(interface as *const *const Methods);
        ((*methods).release)(interface)
    }
}

/// Tells the driver `on`, as the SDK's state: no frame limit of its own.
fn tell(interface: *mut c_void, on: bool) -> i32 {
    let data = ApiData {
        size: std::mem::size_of::<ApiData>() as u32,
        version: 1,
        mode: if on { 1 } else { 2 },
        spare: 0,
        control: std::ptr::null(),
        control_len: 0,
        max_fps: 0,
    };
    // SAFETY: a live interface, and the state as the SDK passes it.
    unsafe { update(interface, (&data as *const ApiData).cast_mut().cast()) }
}

/// The SDK's call once a frame: with nothing, the driver waits in it where the state is on.
fn wait_in(interface: *mut c_void) -> i32 {
    // SAFETY: a live interface; nothing is what asks for the wait.
    unsafe { update(interface, std::ptr::null_mut()) }
}

/// A frame of the title's begins: the state the switches have it, then the SDK's call.
pub(crate) fn frame_begins() {
    let interface = INTERFACE.load(Ordering::Acquire);
    if interface.is_null() {
        return;
    }
    let paced = another_paces();
    let on = wanted(asked(), paced);
    if !settled(interface, on, paced) {
        return;
    }
    // With the state off as with it on: the driver waits in the call only with it on.
    #[cfg(not(feature = "diagnostics"))]
    waited(interface);
    #[cfg(feature = "diagnostics")]
    {
        let began = std::time::Instant::now();
        let made = waited(interface);
        said::note(on && made, began.elapsed());
    }
}

/// Tells the driver `on` where that changed since the last frame. Whether the driver has it.
/// `paced`: whether another paces the title's frames, for the log line of a change.
fn settled(interface: *mut c_void, on: bool, paced: bool) -> bool {
    if TOLD.swap(on, Ordering::Relaxed) == on {
        return true;
    }
    if tell(interface, on) < 0 {
        // Not taken: said once, and the next frame says it again.
        TOLD.store(!on, Ordering::Relaxed);
        once!(
            warn,
            "AMD Anti-Lag 2.0: the driver did not take the state it was told"
        );
        return false;
    }
    tracing::info!("AMD Anti-Lag 2.0: {}", state_said(on, paced));
    true
}

/// What the log says of a state the driver took.
fn state_said(on: bool, paced: bool) -> &'static str {
    match (on, paced) {
        (true, _) => "on",
        (false, true) => "off while frame generation or Streamline paces the frames",
        (false, false) => "off (LEONIDA_AB's phase)",
    }
}

/// The frame's call. Whether the driver made it (a success or `S_FALSE`, as the SDK reads it).
fn waited(interface: *mut c_void) -> bool {
    if wait_in(interface) < 0 {
        once!(
            warn,
            "AMD Anti-Lag 2.0: the driver refused the wait for a frame"
        );
        return false;
    }
    true
}

/// What the frames on spent in the driver's wait: said when that stretch of frames ends (with
/// `LEONIDA_AB`, a phase), or five seconds pass in one.
#[cfg(feature = "diagnostics")]
mod said {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    /// A stretch of frames that were all on, or all off.
    pub(super) struct Stretch {
        frames: u64,
        nanos: u64,
        most: u64,
        since: Instant,
        was_on: bool,
    }

    const EVERY: Duration = Duration::from_secs(5);

    pub(super) fn new(on: bool) -> Stretch {
        Stretch {
            frames: 0,
            nanos: 0,
            most: 0,
            since: Instant::now(),
            was_on: on,
        }
    }

    /// A frame's wait, `took` long.
    pub(super) fn waited(stretch: &mut Stretch, took: Duration) {
        let nanos = took.as_nanos() as u64;
        stretch.frames += 1;
        stretch.nanos += nanos;
        stretch.most = stretch.most.max(nanos);
    }

    /// What a stretch says; nothing where no frame waited.
    pub(super) fn line(stretch: &Stretch) -> Option<String> {
        (stretch.frames > 0).then(|| {
            format!(
                "{} frames, {} ms in all, {} ms at most",
                stretch.frames,
                stretch.nanos as f64 / 1e6,
                stretch.most as f64 / 1e6
            )
        })
    }

    /// A frame: `on` as the switches had it and the driver made the call, which `took` long. A frame
    /// on is counted, a frame off is not (the driver does nothing in the call then).
    pub(super) fn note(on: bool, took: Duration) {
        static STRETCH: OnceLock<Mutex<Stretch>> = OnceLock::new();
        let mut stretch = STRETCH
            .get_or_init(|| Mutex::new(new(false)))
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if on != stretch.was_on || stretch.since.elapsed() >= EVERY {
            if let Some(line) = line(&stretch) {
                tracing::info!("AMD Anti-Lag 2.0 (LEONIDA_ANTILAG2): the driver's wait: {line}");
            }
            *stretch = new(on);
        }
        if on {
            waited(&mut stretch, took);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests share [`TOLD`] and the stand-in's table: one at a time.
    static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// A stand-in for the driver's interface: its first word is its vtable's address. What it
    /// was asked lies right after that word.
    #[repr(C)]
    struct Fake {
        vtable: *const c_void,
        tell_reply: i32,
        wait_reply: i32,
        waits: u32,
        releases: u32,
        told: Vec<[u32; 8]>,
    }

    /// `IUnknown`'s `QueryInterface`: the stand-in is not asked for it.
    unsafe extern "system" fn unasked_query(
        _: *mut c_void,
        _: *const GUID,
        _: *mut *mut c_void,
    ) -> i32 {
        unreachable!("the stand-in's `IUnknown` methods are not asked")
    }

    /// `IUnknown`'s `AddRef`: as [`unasked_query`].
    unsafe extern "system" fn unasked(_: *mut c_void) -> u32 {
        unreachable!("the stand-in's `IUnknown` methods are not asked")
    }

    /// `IUnknown`'s `Release`: counted.
    unsafe extern "system" fn released(interface: *mut c_void) -> u32 {
        // SAFETY: a `Fake` made by `fake`, with room for the vtable's address.
        let fake = unsafe { &mut *(interface as *mut Fake) };
        fake.releases += 1;
        0
    }

    /// The stand-in's vtable, by position as the SDK declares the interface, not through the
    /// type the code reads it with: `IUnknown`'s `QueryInterface`, `AddRef` and `Release`, then
    /// `UpdateAntiLagState`.
    struct Table([*const c_void; 4]);
    // SAFETY: function addresses only.
    unsafe impl Sync for Table {}
    static FAKE_TABLE: Table = Table([
        unasked_query as *const c_void,
        unasked as *const c_void,
        released as *const c_void,
        taken as *const c_void,
    ]);

    unsafe extern "system" fn taken(interface: *mut c_void, data: *mut c_void) -> i32 {
        // SAFETY: a `Fake` made by `fake`, with room for the vtable's address.
        let fake = unsafe { &mut *(interface as *mut Fake) };
        if data.is_null() {
            fake.waits += 1;
            fake.wait_reply
        } else {
            // SAFETY: the state is 32 bytes, as the driver is told by its first word.
            let words = unsafe { std::slice::from_raw_parts(data as *const u32, 8) };
            fake.told.push(<[u32; 8]>::try_from(words).unwrap());
            fake.tell_reply
        }
    }

    fn fake(tell_reply: i32, wait_reply: i32) -> Fake {
        Fake {
            vtable: FAKE_TABLE.0.as_ptr().cast(),
            tell_reply,
            wait_reply,
            waits: 0,
            releases: 0,
            told: Vec::new(),
        }
    }

    fn interface(fake: &mut Fake) -> *mut c_void {
        (fake as *mut Fake).cast()
    }

    const ON: [u32; 8] = [32, 1, 1, 0, 0, 0, 0, 0];
    const OFF: [u32; 8] = [32, 1, 2, 0, 0, 0, 0, 0];

    #[test]
    fn the_state_is_laid_out_as_amd_sends_it() {
        assert_eq!(std::mem::size_of::<ApiData>(), 32);
        assert_eq!(std::mem::offset_of!(ApiData, version), 4);
        assert_eq!(std::mem::offset_of!(ApiData, mode), 8);
        assert_eq!(
            std::mem::offset_of!(ApiData, spare),
            12,
            "C's padding, said"
        );
        assert_eq!(std::mem::offset_of!(ApiData, control), 16);
        assert_eq!(std::mem::offset_of!(ApiData, control_len), 24);
        assert_eq!(std::mem::offset_of!(ApiData, max_fps), 28);
    }

    /// The id as the SDK's header spells it (`MIDL_INTERFACE("...")`, `ffx_antilag2_dx12.h`).
    const IID_SPELLED: &str = "44085fbe-e839-40c5-bf38-0ebc5ab4d0a6";

    #[test]
    fn the_interface_id_is_the_one_the_sdk_spells() {
        let (a, b, c, d) = (IID.data1, IID.data2, IID.data3, IID.data4);
        let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(
            format!("{a:08x}-{b:04x}-{c:04x}-{}-{}", hex(&d[..2]), hex(&d[2..])),
            IID_SPELLED
        );
    }

    #[test]
    fn the_driver_is_told_once_and_called_once_a_frame() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        let mut fake = fake(0, 1);
        let it = interface(&mut fake);
        TOLD.store(false, Ordering::Relaxed);
        assert!(settled(it, true, false));
        assert!(settled(it, true, false), "said once: the next frame has it");
        assert!(waited(it));
        assert!(waited(it), "`S_FALSE` is a call made, as the SDK reads it");
        assert!(settled(it, false, false));
        assert!(
            waited(it),
            "called with the state off too, as the SDK calls"
        );
        assert_eq!(fake.told, vec![ON, OFF], "on once, off once");
        assert_eq!(
            (fake.waits, fake.releases),
            (3, 0),
            "a call for each frame, kept"
        );
    }

    #[test]
    fn a_state_the_driver_does_not_take_is_said_again_and_no_frame_is_called() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        let mut fake = fake(0x8000_4005u32 as i32, 1);
        let it = interface(&mut fake);
        TOLD.store(false, Ordering::Relaxed);
        assert!(
            !settled(it, true, false),
            "not had before the state is taken"
        );
        assert!(!settled(it, true, false));
        assert_eq!(fake.told, vec![ON, ON], "said again the next frame");
        assert_eq!(fake.waits, 0);
    }

    #[test]
    fn a_call_the_driver_refuses_is_not_made() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        let mut fake = fake(0, 0x8000_4005u32 as i32);
        let it = interface(&mut fake);
        TOLD.store(false, Ordering::Relaxed);
        assert!(settled(it, true, false));
        assert!(!waited(it));
        assert_eq!(
            (fake.told.clone(), fake.waits),
            (vec![ON], 1),
            "told, called, not had"
        );
    }

    #[test]
    fn an_interface_is_kept_only_for_exactly_s_ok_and_let_go_of_otherwise() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        let mut refused = fake(0x8000_4005u32 as i32, 1);
        assert!(kept(interface(&mut refused)).is_err(), "refused: not kept");
        assert_eq!(
            (refused.told.clone(), refused.releases),
            (vec![OFF], 1),
            "and let go of"
        );
        let mut not_ok = fake(1, 1);
        assert!(
            kept(interface(&mut not_ok)).is_err(),
            "`S_FALSE` is not `S_OK`: not kept, as in the SDK"
        );
        assert_eq!(not_ok.releases, 1, "and let go of");
        let mut taken = fake(0, 1);
        assert!(kept(interface(&mut taken)).is_ok());
        assert_eq!(
            (taken.told.clone(), taken.waits, taken.releases),
            (vec![OFF], 0, 0),
            "off first, no frame's call yet, kept"
        );
    }

    #[test]
    fn the_state_is_on_only_where_the_switch_is_and_no_other_paces_the_frames() {
        assert!(wanted(true, false), "the switch on: on");
        assert!(!wanted(false, false), "the switch off: off");
        assert!(
            !wanted(true, true),
            "off while Streamline presents or frames are generated"
        );
        assert!(!wanted(false, true));
    }

    #[test]
    fn streamline_or_a_generator_of_ours_paces_the_frames() {
        assert!(!paced_by_another(false, 0), "neither: Anti-Lag paces");
        assert!(
            paced_by_another(true, 0),
            "Streamline's swap chain presents"
        );
        assert!(paced_by_another(false, 1), "frames generated, 2x");
        assert!(paced_by_another(false, 3), "frames generated, 4x");
    }

    #[test]
    fn the_driver_is_asked_only_on_an_amd_card_with_the_switch_asked_for() {
        assert!(to_ask(true, true, false));
        assert!(
            !to_ask(true, false, false),
            "another vendor's card: not asked"
        );
        assert!(!to_ask(false, true, false), "the switch unset: not asked");
        assert!(!to_ask(true, true, true), "under Wine or Proton: not asked");
        assert!(!to_ask(false, false, false));
    }

    #[test]
    fn a_state_taken_is_said_with_why_it_is_off() {
        assert_eq!(state_said(true, false), "on");
        assert_eq!(
            state_said(false, true),
            "off while frame generation or Streamline paces the frames"
        );
        assert_eq!(state_said(false, false), "off (LEONIDA_AB's phase)");
    }

    #[test]
    fn with_the_switch_unset_the_driver_is_not_turned_on() {
        assert!(
            std::env::var_os(SWITCH).is_none(),
            "this test needs `LEONIDA_ANTILAG2` unset"
        );
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        let mut fake = fake(0, 1);
        let was = INTERFACE.swap(interface(&mut fake), Ordering::AcqRel);
        TOLD.store(false, Ordering::Relaxed);
        frame_begins();
        INTERFACE.store(was, Ordering::Release);
        assert!(fake.told.is_empty(), "unset: the driver is told no state");
        assert_eq!(
            fake.waits, 1,
            "the SDK's call is made all the same, to no effect"
        );
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn what_the_frames_on_waited_is_said_as_they_end() {
        use std::time::Duration;
        let mut stretch = said::new(true);
        assert_eq!(said::line(&stretch), None, "nothing where no frame waited");
        said::waited(&mut stretch, Duration::from_micros(2_500));
        said::waited(&mut stretch, Duration::from_millis(1));
        assert_eq!(
            said::line(&stretch).as_deref(),
            Some("2 frames, 3.5 ms in all, 2.5 ms at most")
        );
    }
}
