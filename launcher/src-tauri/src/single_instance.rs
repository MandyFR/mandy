//! One launcher at a time: a second one brings the first to the front, and ends.
//!
//! The first holds a named event of this Windows session. The second finds it there, sets it, and the first shows its
//! window. A launcher that starts another in its place (an update, an install) gives the event up before ([`release`]).

use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0},
        System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject},
        UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow},
    },
    core::HSTRING,
};

const NAME: &str = r"Local\app.mandy.launcher";

/// The event, while this launcher is the one that runs.
static HELD: Mutex<Option<Arc<OwnedHandle>>> = Mutex::new(None);

/// The event `name`, and whether it was not there.
fn open(name: &str) -> windows::core::Result<(OwnedHandle, bool)> {
    // SAFETY: a name with its end; the handle is owned from here.
    unsafe {
        let event = CreateEventW(None, false, false, &HSTRING::from(name))?;
        let new = GetLastError() != ERROR_ALREADY_EXISTS;
        Ok((OwnedHandle::from_raw_handle(event.0), new))
    }
}

fn set(event: &OwnedHandle) {
    // SAFETY: a live event.
    let _ = unsafe { SetEvent(HANDLE(event.as_raw_handle())) };
}

/// Whether this launcher is to open. When it is not, the one that runs was asked to come to the front.
pub fn claim() -> bool {
    match open(NAME) {
        Ok((event, true)) => {
            *HELD.lock().unwrap() = Some(Arc::new(event));
            true
        }
        Ok((event, false)) => {
            // Started by the player, this process may give the front away; the first could not take it.
            // SAFETY: no pointer.
            let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
            set(&event);
            false
        }
        // One run as administrator refuses it: two launchers, as ever.
        Err(_) => true,
    }
}

/// Calls `front` each time another launcher is opened, from a thread of its own.
pub fn listen(front: impl Fn() + Send + 'static) {
    let Some(event) = HELD.lock().unwrap().clone() else { return };
    thread::spawn(move || {
        while wait(&event) && HELD.lock().unwrap().is_some() {
            front();
        }
    });
}

fn wait(event: &OwnedHandle) -> bool {
    // SAFETY: a live event, held by the caller.
    unsafe { WaitForSingleObject(HANDLE(event.as_raw_handle()), INFINITE) == WAIT_OBJECT_0 }
}

/// Before another launcher is started in this one's place: it must not find this one.
pub fn release() {
    let Some(event) = HELD.lock().unwrap().take() else { return };
    // The thread that listens holds it too: woken, it ends.
    set(&event);
    let since = Instant::now();
    while Arc::strong_count(&event) > 1 && since.elapsed() < Duration::from_secs(2) {
        thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    /// One test for the whole life of the event: its name is the PC's, not a test's.
    #[test]
    fn a_second_launcher_wakes_the_first_and_one_that_took_its_place_opens() {
        if !claim() {
            eprintln!("skipped: Mandy runs on this PC");
            return;
        }
        let (tell, told) = mpsc::channel();
        listen(move || tell.send(()).unwrap());
        for _ in 0..2 {
            assert!(!open(NAME).unwrap().1, "it is there");
            assert!(!claim(), "a second launcher does not open");
            told.recv_timeout(Duration::from_secs(5)).expect("the first is told");
        }
        release();
        assert!(told.recv_timeout(Duration::from_secs(5)).is_err(), "the thread ended without a call");
        assert!(claim(), "the launcher started in its place opens");
        release();
        assert!(open(NAME).unwrap().1, "and nothing is left of it");
    }
}
