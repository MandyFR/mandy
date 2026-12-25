//! One launcher at a time on Linux, as `single_instance.rs` on Windows: a second one brings the first to the front, and
//! ends.
//!
//! The first holds a socket whose name is in no folder (Linux's abstract namespace): it is gone with the process,
//! however that ends. The second finds the name taken and connects, and the first shows its window. A launcher that
//! starts another in its place (an install) gives the name up before ([`release`]).

use std::{
    io::{Error, ErrorKind, Read, Result, Write},
    os::{
        fd::AsRawFd,
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixListener, UnixStream},
    },
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

/// The socket, while this launcher is the one that runs.
static HELD: Mutex<Option<Arc<UnixListener>>> = Mutex::new(None);

/// The longest activation token read from a second launcher.
const TOKEN_LIMIT: u64 = 4096;

fn uid() -> libc::uid_t {
    // SAFETY: it only answers, and never fails.
    unsafe { libc::getuid() }
}

/// Each user has a launcher of their own, and the tests a name that is not the launcher's.
fn address() -> Result<SocketAddr> {
    let tests = if cfg!(test) { format!(".test.{}", std::process::id()) } else { String::new() };
    SocketAddr::from_abstract_name(format!("app.mandy.launcher.{}{tests}", uid()))
}

/// Whether the other end is a process of this user: anybody on the PC can take a name, or connect to it.
fn is_ours(stream: &UnixStream) -> bool {
    let mut peer = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut size = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: a live socket, and a buffer of the size given.
    let told = unsafe {
        libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut peer).cast(), &mut size)
    };
    told == 0 && peer.uid == uid()
}

/// Asks the launcher that holds the name to come to the front, with what lets it on Wayland (`token`).
fn wake(token: &str) -> Result<()> {
    let mut stream = UnixStream::connect_addr(&address()?)?;
    if !is_ours(&stream) {
        return Err(Error::from(ErrorKind::PermissionDenied));
    }
    // It may be busy, or not listen yet: the connection alone wakes it, and is kept until it does.
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    let _ = stream.write_all(token.as_bytes());
    Ok(())
}

/// Whether this launcher is to open. When it is not, the one that runs was asked to come to the front.
pub fn claim() -> bool {
    // The one that holds the name may end between the two questions.
    for _ in 0..5 {
        match address().and_then(|address| UnixListener::bind_addr(&address)) {
            Ok(listener) => {
                *HELD.lock().unwrap() = Some(Arc::new(listener));
                return true;
            }
            Err(error) if error.kind() == ErrorKind::AddrInUse => {
                // The desktop gave it to this process for the click that started it.
                match wake(&std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default()) {
                    Ok(()) => return false,
                    Err(error) if error.kind() == ErrorKind::ConnectionRefused => thread::sleep(Duration::from_millis(20)),
                    // Another user's program took the name: two launchers rather than none.
                    Err(_) => return true,
                }
            }
            Err(_) => return true,
        }
    }
    true
}

/// Calls `front` each time another launcher is opened, from a thread of its own, with the desktop's token for the
/// click (empty when there is none).
pub fn listen(front: impl Fn(String) + Send + 'static) {
    let Some(listener) = HELD.lock().unwrap().clone() else { return };
    thread::spawn(move || {
        answer(|| listener.accept().map(|(stream, _)| stream), || HELD.lock().unwrap().is_some(), front);
    });
}

/// Answers each launcher that `next` gives, for as long as the name is `held`. An error (no file left to open, say) is
/// no end: the name would stay taken, and Mandy's icon would do nothing any more.
fn answer(mut next: impl FnMut() -> Result<UnixStream>, held: impl Fn() -> bool, front: impl Fn(String)) {
    loop {
        let stream = next();
        if !held() {
            return;
        }
        let Ok(stream) = stream else {
            thread::sleep(Duration::from_millis(200));
            continue;
        };
        if !is_ours(&stream) {
            continue;
        }
        let mut token = String::new();
        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
        let _ = stream.take(TOKEN_LIMIT).read_to_string(&mut token);
        front(token);
    }
}

/// Before another launcher is started in this one's place: it must not find this one.
pub fn release() {
    let Some(listener) = HELD.lock().unwrap().take() else { return };
    // The thread that listens holds it too: woken, it ends. No other launcher can connect from here.
    // SAFETY: a live socket.
    unsafe { libc::shutdown(listener.as_raw_fd(), libc::SHUT_RDWR) };
    let since = Instant::now();
    while Arc::strong_count(&listener) > 1 && since.elapsed() < Duration::from_secs(2) {
        thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn a_connection_that_fails_does_not_end_the_answers() {
        let (mut second, first) = UnixStream::pair().unwrap();
        second.write_all(b"token").unwrap();
        drop(second);
        let mut calls = [Err(Error::from_raw_os_error(libc::EMFILE)), Ok(first)].into_iter();
        let (tell, told) = mpsc::channel();
        let left = std::cell::Cell::new(3);
        answer(
            || calls.next().unwrap_or_else(|| Err(Error::from(ErrorKind::InvalidInput))),
            || left.replace(left.get() - 1) > 1,
            move |token| tell.send(token).unwrap(),
        );
        assert_eq!(told.try_iter().collect::<Vec<_>>(), ["token"]);
    }

    /// One test for the whole life of the socket: a process has one.
    #[test]
    fn a_second_launcher_wakes_the_first_and_one_that_took_its_place_opens() {
        assert!(claim(), "the first launcher opens");
        // One opened before the first has its window is not lost.
        wake("early").unwrap();
        let (tell, told) = mpsc::channel();
        listen(move |token| tell.send(token).unwrap());
        assert_eq!(told.recv_timeout(Duration::from_secs(5)).expect("the first is told"), "early");
        for _ in 0..2 {
            assert!(!claim(), "a second launcher does not open");
            told.recv_timeout(Duration::from_secs(5)).expect("the first is told");
        }
        release();
        assert!(told.recv_timeout(Duration::from_secs(5)).is_err(), "the thread ended without a call");
        assert_eq!(wake("").unwrap_err().kind(), ErrorKind::ConnectionRefused, "nothing is left of it");
        assert!(claim(), "the launcher started in its place opens");
        release();
    }
}
