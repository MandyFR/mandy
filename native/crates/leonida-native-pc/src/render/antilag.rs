//! AMD Anti-Lag 2, for who asks for it (`LEONIDA_NATIVE_ANTILAG2=1`): AMD's driver holds the engine's thread at the start of a tick of the game, before the
//! pads are read, until the card can soon take the frame that tick makes. No frame waits behind another then, and what the player does shows sooner: what
//! Reflex does on an NVIDIA card ([`super::reflex`], which calls [`hold`] and has the hook).
//!
//! The driver gives an object for it with one function, told the mode when that changes and called with nothing where it may wait. `amdxc64.dll` is only used
//! where the driver itself has loaded it, on an AMD card, not under Wine. While pictures are made between the engine's it is off: the driver would have to be
//! told of each picture whether it is one of those. What it gains is not measured here: no AMD card is at hand. Origin: NOTICE.md.

// The interface's numbers and structure are after AMD's Anti-Lag 2.0 SDK (`ffx_antilag2_dx12.h`), whose notice this is:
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

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::ID3D12Device;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::core::{GUID, HRESULT, Interface, s, w};

/// `IAmdExtAntiLagApi`.
const ID: GUID = GUID::from_u128(0x44085fbe_e839_40c5_bf38_0ebc5ab4d0a6);

/// `APIData_v1`.
#[repr(C)]
struct Mode {
    size: u32,
    version: u32,
    mode: u32,
    control: *const u8,
    control_length: u32,
    most_frames: u32,
}

const _: () = assert!(size_of::<Mode>() == 32);

#[repr(C)]
struct Functions {
    unknown: [usize; 3],
    update: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT,
}

/// The driver's object. It stays for the whole run.
struct Api(*mut *const Functions);

// SAFETY: AMD has its function called from a game's own threads; here one at a time ([`STATE`]).
unsafe impl Send for Api {}

impl Api {
    fn new(device: &ID3D12Device) -> Result<Api, String> {
        type Create = unsafe extern "C" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
        // SAFETY: the driver's own library, which is there with a device of its card; its function has AMD's signature.
        let api = unsafe {
            let module = GetModuleHandleW(w!("amdxc64.dll")).map_err(|_| "no driver of AMD's")?;
            let create = GetProcAddress(module, s!("AmdExtD3DCreateInterface")).ok_or("the driver has no interface for it")?;
            let create: Create = std::mem::transmute(create);
            let mut api = std::ptr::null_mut();
            create(device.as_raw(), &ID, &mut api).ok().map_err(|e| format!("the driver does not have it: {e}"))?;
            Api(api.cast())
        };
        if api.0.is_null() {
            return Err("the driver gives nothing for it".into());
        }
        Ok(api)
    }

    fn call(&self, what: *mut c_void) -> Result<(), String> {
        // SAFETY: the driver's object, whose fourth function takes the structure below or nothing.
        unsafe { ((**self.0).update)(self.0.cast(), what) }.ok().map_err(|e| e.to_string())
    }
}

/// What the driver is asked, so that a test can answer in its place.
trait Asked {
    fn mode(&self, on: bool) -> Result<(), String>;
    fn wait(&self);
}

impl Asked for Api {
    fn mode(&self, on: bool) -> Result<(), String> {
        let mode = if on { 1 } else { 2 };
        let mut told = Mode { size: size_of::<Mode>() as u32, version: 1, mode, control: std::ptr::null(), control_length: 0, most_frames: 0 };
        self.call((&raw mut told).cast())
    }

    fn wait(&self) {
        let _ = self.call(std::ptr::null_mut());
    }
}

enum State<A> {
    /// Nobody wanted it yet: the driver has heard nothing.
    New,
    There { api: A, on: bool },
    /// Not on this PC, or the driver said no: it is not asked again.
    None,
}

impl<A: Asked> State<A> {
    /// A tick is about to begin: the driver is told of a change, and may wait. Whether it could.
    fn tick(&mut self, want: bool, make: impl FnOnce() -> Result<A, String>) -> bool {
        if want && matches!(self, State::New) {
            *self = match make() {
                Ok(api) => State::There { api, on: false },
                Err(why) => {
                    tracing::info!("Anti-Lag 2: not on this PC: {why}");
                    State::None
                }
            };
        }
        let State::There { api, on } = self else { return false };
        if *on != want {
            if let Err(why) = api.mode(want) {
                tracing::warn!("Anti-Lag 2: the driver does not take it: {why}; it stays off");
                *self = State::None;
                return false;
            }
            *on = want;
            tracing::info!("Anti-Lag 2: {}", if want { "on" } else { "off" });
        }
        if *on {
            api.wait();
        }
        *on
    }
}

static STATE: Mutex<State<Api>> = Mutex::new(State::New);
/// Since the last line: how often the driver could wait, and the microseconds it did.
static HELD: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Before the game's tick. `want`: the player wants low latency, and nobody makes pictures between the engine's.
pub(super) fn hold(want: bool) {
    static ASKED: LazyLock<bool> = LazyLock::new(|| leonida_core::switch::on("LEONIDA_NATIVE_ANTILAG2") && !crate::panels::on_wine());
    if !*ASKED || super::card::radeon().is_none() {
        return;
    }
    let began = Instant::now();
    let make = || Api::new(&super::card::get().ok_or("there is no device")?.device);
    if STATE.lock().unwrap_or_else(PoisonError::into_inner).tick(want, make) {
        HELD[0].fetch_add(1, Relaxed);
        HELD[1].fetch_add(began.elapsed().as_micros() as u64, Relaxed);
    }
}

/// What was counted since the last line; none while it is off.
pub(super) fn line() -> Option<String> {
    let [ticks, us] = HELD.each_ref().map(|n| n.swap(0, Relaxed));
    (ticks > 0).then(|| format!("Anti-Lag 2: {ticks} ticks, held {:.1} ms each", us as f64 / 1000.0 / ticks as f64))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    /// What the driver heard: `+` and `-` for the mode, `w` where it may wait.
    #[derive(Clone, Default)]
    struct Driver(Rc<RefCell<String>>, bool);

    impl Asked for Driver {
        fn mode(&self, on: bool) -> Result<(), String> {
            self.0.borrow_mut().push(if on { '+' } else { '-' });
            if self.1 { Err("no".into()) } else { Ok(()) }
        }

        fn wait(&self) {
            self.0.borrow_mut().push('w');
        }
    }

    #[test]
    fn the_driver_hears_of_changes_and_waits_only_while_it_is_on() {
        let driver = Driver::default();
        let mut state = State::New;
        let mut tick = |want| state.tick(want, || Ok(driver.clone()));
        assert_eq!([false, true, true, false, false, true].map(&mut tick), [false, true, true, false, false, true]);
        assert_eq!(*driver.0.borrow(), "+ww-+w");
    }

    #[test]
    fn a_driver_that_does_not_have_it_or_refuses_is_asked_once() {
        let mut state = State::<Driver>::New;
        let asked = std::cell::Cell::new(0);
        for _ in 0..3 {
            assert!(!state.tick(true, || {
                asked.set(asked.get() + 1);
                Err("none".into())
            }));
        }
        assert_eq!(asked.get(), 1);
        let (driver, mut state) = (Driver(Rc::default(), true), State::New);
        assert_eq!([true, true, false].map(|want| state.tick(want, || Ok(driver.clone()))), [false; 3]);
        assert_eq!(*driver.0.borrow(), "+");
    }

    /// On a card of AMD's with a driver that has it: it goes on, waits, and goes off again.
    #[test]
    fn the_driver_takes_what_it_is_told() {
        let Some(gpu) = super::super::testgpu::Gpu::get() else { return };
        let Ok(api) = Api::new(&gpu.device) else { return };
        assert_eq!(api.mode(true), Ok(()));
        (0..3).for_each(|_| api.wait());
        assert_eq!(api.mode(false), Ok(()));
    }
}
