//! A console without a network cable: the title reaches loopback only.
//!
//! Every way out of Winsock and WinHTTP a title can import or look up by
//! name is vetted here, and so are four crypt32 calls that can go on the
//! network by themselves (`crypt32()`); the rest of the three DLLs is the
//! host's own.
//!
//! * Connects (also by name, by list, `ConnectEx` from `WSAIoctl`) and
//!   datagram sends to anything but 127.0.0.0/8 and ::1 fail with
//!   `WSAENETUNREACH`.
//! * Forward lookups other than `localhost` and IP literals fail with
//!   `WSAHOST_NOT_FOUND`; reverse lookups of other addresses come back
//!   numeric, or fail if a name is required, as with no network.
//! * `WinHttpConnect` to a host that is not loopback fails with
//!   `ERROR_WINHTTP_CANNOT_CONNECT`, so no request (or WebSocket) handle can
//!   exist for one. Proxies are off and proxy auto-detection (WPAD, PAC
//!   downloads) fails with `ERROR_WINHTTP_AUTODETECTION_FAILED`.
//! * A bind to all interfaces is narrowed to loopback, so nothing on the
//!   network can connect in.
//! * `CertGetCertificateChain`, `CertFindChainInStore` and
//!   `CertVerifyRevocation` use what the machine has cached: the host's
//!   crypt32 would fetch issuers, revocation lists and OCSP answers itself
//!   (it loads cryptnet on its own). LDAP certificate stores are refused.
//!   cryptnet is outside the host policy: through our loader a title can
//!   neither load nor import it.
//! * Each kind of block is logged once per host, at info so a release log
//!   shows it: the host only, never a port, path, query or payload. Past
//!   `LISTED_MAX` hosts, blocked calls are only counted.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]
#![allow(clippy::too_many_arguments)]

use std::collections::HashSet;
use std::ffi::{CStr, c_char, c_void};
use std::net::{IpAddr, SocketAddr};
use std::sync::{LazyLock, Mutex};

use windows_sys::Win32::Foundation::{ERROR_BAD_NET_RESP, SetLastError};
use windows_sys::Win32::Security::Cryptography::{
    CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL, CERT_CHAIN_DISABLE_AUTH_ROOT_AUTO_UPDATE,
    CERT_CHAIN_FIND_BY_ISSUER_CACHE_ONLY_URL_FLAG, CERT_CHAIN_REVOCATION_CHECK_CACHE_ONLY,
    CERT_LDAP_STORE_OPENED_FLAG, CERT_STORE_PROV_LDAP_W, CERT_VERIFY_CACHE_ONLY_BASED_REVOCATION,
    CERT_VERIFY_REV_SERVER_OCSP_WIRE_ONLY_FLAG, sz_CERT_STORE_PROV_LDAP_W,
};

use crate::modules::files::host;
use crate::{HleExport, HleModule, hle_export};

const SOCKET_ERROR: i32 = -1;
const INVALID_SOCKET: Socket = !0;
const WSAEINVAL: i32 = 10022;
const WSAEADDRNOTAVAIL: i32 = 10049;
const WSAENETUNREACH: i32 = 10051;
const WSASERVICE_NOT_FOUND: i32 = 10108;
const WSAHOST_NOT_FOUND: i32 = 11001;
const ERROR_WINHTTP_CANNOT_CONNECT: u32 = 12029;
const ERROR_WINHTTP_AUTODETECTION_FAILED: u32 = 12180;
const AF_INET: u16 = 2;
const AF_INET6: u16 = 23;
const NI_NUMERICHOST: i32 = 0x02;
const NI_NAMEREQD: i32 = 0x04;
const SIO_GET_EXTENSION_FUNCTION_POINTER: u32 = 0xC800_0006;
const SIO_GET_MULTIPLE_EXTENSION_FUNCTION_POINTER: u32 = 0xC800_0024;
const WINHTTP_ACCESS_TYPE_NO_PROXY: u32 = 1;
const WINHTTP_OPTION_PROXY: u32 = 38;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);

const WSAID_CONNECTEX: Guid = Guid(
    0x25a2_07b9,
    0xddf3,
    0x4660,
    [0x8e, 0xe9, 0x76, 0xe5, 0x8c, 0x74, 0x06, 0x3e],
);
const WSAID_WSASENDMSG: Guid = Guid(
    0xa441_e712,
    0x754f,
    0x43ca,
    [0x84, 0xa7, 0x0d, 0xee, 0x44, 0xcf, 0x60, 0x6d],
);

type Socket = usize;
type Handle = *mut c_void;

/// How many destinations the log lists; blocked calls to further ones are
/// only counted.
const LISTED_MAX: usize = 256;

/// The destinations the log has listed, and the blocked calls to
/// destinations past [`LISTED_MAX`].
#[derive(Default)]
struct Listed {
    seen: HashSet<(&'static str, String)>,
    unlisted: u64,
}

/// Logs `what` for `destination` the first time, at info so a release log
/// shows it. The destination is a host ([`host_of`], [`shown`]) or a kind of
/// request: never a port, path, query or payload. Tests that reach it take
/// [`crate::tracing_test_lock`].
fn once(what: &'static str, destination: String) {
    static LISTED: LazyLock<Mutex<Listed>> = LazyLock::new(Default::default);
    note_in(&LISTED, what, destination);
}

/// [`once`] with the record of what was listed given (a test's own in tests).
fn note_in(listed: &Mutex<Listed>, what: &'static str, destination: String) {
    let note = listed
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .note(what, &destination);
    match note {
        Note::Listed => tracing::info!(%destination, "network: {what}"),
        Note::Counted(calls) => tracing::info!(
            "network: destinations past the first {LISTED_MAX} are not listed; \
             blocked calls to them so far: {calls}"
        ),
        Note::Quiet => {}
    }
}

/// What a blocked call leaves in the log.
enum Note {
    /// A line for its destination.
    Listed,
    /// The count of blocked calls to destinations past the cap.
    Counted(u64),
    Quiet,
}

impl Listed {
    fn note(&mut self, what: &'static str, destination: &str) -> Note {
        let key = (what, destination.to_owned());
        if self.seen.contains(&key) {
            Note::Quiet
        } else if self.seen.len() < LISTED_MAX {
            self.seen.insert(key);
            Note::Listed
        } else {
            self.unlisted += 1;
            // The 1st, 10th, 100th...: a few lines however many there are.
            let power_of_ten = self
                .unlisted
                .checked_ilog10()
                .is_some_and(|digits| 10u64.pow(digits) == self.unlisted);
            if power_of_ten {
                Note::Counted(self.unlisted)
            } else {
                Note::Quiet
            }
        }
    }
}

fn wsa_error(code: i32) {
    host!("ws2_32.dll", "WSASetLastError": extern "system" fn(i32))(code);
}

fn narrow(text: *const c_char) -> Option<String> {
    (!text.is_null()).then(|| {
        // SAFETY: the title passes a NUL-terminated string.
        unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned()
    })
}

fn wide(text: *const u16) -> Option<String> {
    // SAFETY: the title passes a NUL-terminated string or null.
    (!text.is_null()).then(|| unsafe {
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(text, len))
    })
}

/// An IPv4 or IPv6 `sockaddr` of `len` bytes.
fn socket_addr(addr: *const u8, len: i32) -> Option<SocketAddr> {
    let len = usize::try_from(len).ok()?;
    if addr.is_null() || len < 4 {
        return None;
    }
    // SAFETY: the title passes `len` readable bytes.
    let b = unsafe { std::slice::from_raw_parts(addr, len) };
    let port = u16::from_be_bytes([b[2], b[3]]);
    match u16::from_le_bytes([b[0], b[1]]) {
        AF_INET if len >= 16 => Some((<[u8; 4]>::try_from(&b[4..8]).ok()?, port).into()),
        AF_INET6 if len >= 28 => Some((<[u8; 16]>::try_from(&b[8..24]).ok()?, port).into()),
        _ => None,
    }
}

/// A raw address of family `kind` (`gethostbyaddr` style).
fn raw_ip(addr: *const c_char, len: i32, kind: i32) -> Option<IpAddr> {
    let len = usize::try_from(len).ok()?;
    if addr.is_null() {
        return None;
    }
    // SAFETY: the title passes `len` readable bytes.
    let b = unsafe { std::slice::from_raw_parts(addr.cast::<u8>(), len) };
    match (u16::try_from(kind).ok()?, len) {
        (AF_INET, 4..) => Some(<[u8; 4]>::try_from(&b[..4]).ok()?.into()),
        (AF_INET6, 16..) => Some(<[u8; 16]>::try_from(&b[..16]).ok()?.into()),
        _ => None,
    }
}

fn loopback(ip: IpAddr) -> bool {
    ip.to_canonical().is_loopback()
}

/// `localhost` or a loopback literal (bracketed IPv6 too).
fn loopback_name(name: &str) -> bool {
    let bare = name.trim_start_matches('[').trim_end_matches(']');
    bare.eq_ignore_ascii_case("localhost") || bare.parse().is_ok_and(loopback)
}

/// An address as a log line shows it: the IP alone (IPv4 for an
/// IPv4-mapped one), no port.
fn shown(ip: Option<IpAddr>) -> String {
    ip.map_or_else(
        || "not an IP address".into(),
        |ip| ip.to_canonical().to_string(),
    )
}

/// What a log line shows for a destination that cannot be read as a host
/// with certainty.
const UNCLEAR: &str = "(host not clear)";

/// The host a name, `host:port` or URL names, lower-case, as a log line
/// shows it: no scheme, user, password, port, path, query, parameters or
/// fragment, and only the characters of a host name or an IP address.
/// Whatever cannot be read that way with certainty is [`UNCLEAR`], never a
/// guess: a guess could be a user name, a path or a query.
fn host_of(text: &str) -> String {
    host_in(text).map_or_else(|| UNCLEAR.into(), |host| host.to_ascii_lowercase())
}

fn host_in(text: &str) -> Option<String> {
    // A scheme is letters, digits, `+`, `-` and `.` from the start, then
    // `://`; a `://` anywhere else (a URL in a query) is not one.
    let scheme = text
        .find(|c: char| !(c.is_ascii_alphanumeric() || "+-.".contains(c)))
        .unwrap_or(text.len());
    let rest = match text[scheme..].strip_prefix("://") {
        Some(_) if !text.starts_with(|c: char| c.is_ascii_alphabetic()) => return None,
        Some(rest) => rest,
        None => text,
    };
    let end = rest.find(['/', '\\', '?', '#', ';']).unwrap_or(rest.len());
    let (authority, after) = rest.split_at(end);
    // An `@` past the authority means it ended early (a `/` in a password)
    // or the `@` is a path's or a query's: either way not certain.
    if after.contains('@') {
        return None;
    }
    let host_port = match authority.split('@').collect::<Vec<_>>()[..] {
        [host_port] | [_, host_port] => host_port,
        _ => return None,
    };
    let host = if let Some(bracketed) = host_port.strip_prefix('[') {
        let (inside, port) = bracketed.split_once(']')?;
        if !(port.is_empty() || port.strip_prefix(':').is_some_and(digits)) {
            return None;
        }
        inside.parse::<std::net::Ipv6Addr>().ok()?.to_string()
    } else {
        match host_port.split(':').collect::<Vec<_>>()[..] {
            [host] => host.to_owned(),
            [host, port] if digits(port) => host.to_owned(),
            [_, _] => return None,
            // More than one colon: a bare IPv6 address, which has no port.
            _ => host_port.parse::<std::net::Ipv6Addr>().ok()?.to_string(),
        }
    };
    let host = host.strip_suffix('.').unwrap_or(&host);
    let name_like = |c: char| c.is_ascii_alphanumeric() || "-._:".contains(c);
    (!host.is_empty() && host.len() <= 253 && host.chars().all(name_like)).then(|| host.to_owned())
}

/// A port number, or nothing.
fn digits(text: &str) -> bool {
    text.chars().all(|c| c.is_ascii_digit())
}

/// True for a loopback `sockaddr`; otherwise logs it and sets
/// `WSAENETUNREACH`. Other address families count as off the machine.
fn reachable(what: &'static str, addr: *const u8, len: i32) -> bool {
    match socket_addr(addr, len) {
        Some(a) if loopback(a.ip()) => true,
        a => {
            once(what, shown(a.map(|a| a.ip())));
            wsa_error(WSAENETUNREACH);
            false
        }
    }
}

/// Connecting by name: only to loopback. A name would need a lookup
/// (`WSAHOST_NOT_FOUND`), an address a route (`WSAENETUNREACH`).
fn reachable_name(name: Option<String>) -> bool {
    match name {
        Some(name) if !loopback_name(&name) => {
            let literal = name.parse::<IpAddr>().is_ok();
            once("connect blocked", host_of(&name));
            wsa_error(if literal {
                WSAENETUNREACH
            } else {
                WSAHOST_NOT_FOUND
            });
            false
        }
        // No name: the host rejects the call itself.
        _ => true,
    }
}

/// Names answered without asking the network: none, `localhost`, IP
/// literals (connecting to one is vetted separately).
fn resolvable(name: Option<String>) -> bool {
    match name {
        Some(name)
            if !(name.is_empty()
                || name.eq_ignore_ascii_case("localhost")
                || name.parse::<IpAddr>().is_ok()) =>
        {
            once("name lookup blocked", host_of(&name));
            wsa_error(WSAHOST_NOT_FOUND);
            false
        }
        _ => true,
    }
}

/// Reverse lookups ask DNS unless the address is loopback.
fn reverse_resolvable(ip: Option<IpAddr>) -> bool {
    match ip {
        Some(ip) if loopback(ip) => true,
        ip => {
            once("reverse lookup blocked", shown(ip));
            false
        }
    }
}

/// `getnameinfo` flags that keep a host name lookup on the machine: the
/// numeric form, as without a network, or `None` if a name is required.
fn name_info_flags(sa: *const u8, len: i32, host_wanted: bool, flags: i32) -> Option<i32> {
    if !host_wanted
        || flags & NI_NUMERICHOST != 0
        || reverse_resolvable(socket_addr(sa, len).map(|a| a.ip()))
    {
        Some(flags)
    } else if flags & NI_NAMEREQD != 0 {
        wsa_error(WSAHOST_NOT_FOUND);
        None
    } else {
        Some(flags | NI_NUMERICHOST)
    }
}

// Connects.

pub extern "system" fn connect(s: Socket, name: *const u8, len: i32) -> i32 {
    if !reachable("connect blocked", name, len) {
        return SOCKET_ERROR;
    }
    host!("ws2_32.dll", "connect": extern "system" fn(Socket, *const u8, i32) -> i32)(s, name, len)
}

pub extern "system" fn WSAConnect(
    s: Socket,
    name: *const u8,
    len: i32,
    caller_data: *const c_void,
    callee_data: *mut c_void,
    sqos: *const c_void,
    gqos: *const c_void,
) -> i32 {
    if !reachable("connect blocked", name, len) {
        return SOCKET_ERROR;
    }
    host!("ws2_32.dll", "WSAConnect": extern "system" fn(Socket, *const u8, i32, *const c_void, *mut c_void, *const c_void, *const c_void) -> i32)(
        s,
        name,
        len,
        caller_data,
        callee_data,
        sqos,
        gqos,
    )
}

pub extern "system" fn WSAConnectByNameA(
    s: Socket,
    node: *const c_char,
    service: *const c_char,
    local_len: *mut u32,
    local: *mut c_void,
    remote_len: *mut u32,
    remote: *mut c_void,
    timeout: *const c_void,
    reserved: *mut c_void,
) -> i32 {
    if !reachable_name(narrow(node)) {
        return 0;
    }
    host!("ws2_32.dll", "WSAConnectByNameA": extern "system" fn(Socket, *const c_char, *const c_char, *mut u32, *mut c_void, *mut u32, *mut c_void, *const c_void, *mut c_void) -> i32)(
        s, node, service, local_len, local, remote_len, remote, timeout, reserved,
    )
}

pub extern "system" fn WSAConnectByNameW(
    s: Socket,
    node: *const u16,
    service: *const u16,
    local_len: *mut u32,
    local: *mut c_void,
    remote_len: *mut u32,
    remote: *mut c_void,
    timeout: *const c_void,
    reserved: *mut c_void,
) -> i32 {
    if !reachable_name(wide(node)) {
        return 0;
    }
    host!("ws2_32.dll", "WSAConnectByNameW": extern "system" fn(Socket, *const u16, *const u16, *mut u32, *mut c_void, *mut u32, *mut c_void, *const c_void, *mut c_void) -> i32)(
        s, node, service, local_len, local, remote_len, remote, timeout, reserved,
    )
}

/// `SOCKET_ADDRESS`; a `SOCKET_ADDRESS_LIST` is an `i32` count, then these
/// (pointer aligned).
#[repr(C)]
struct SocketAddress {
    addr: *const u8,
    len: i32,
}

/// Every candidate must be loopback.
pub extern "system" fn WSAConnectByList(
    s: Socket,
    list: *const u8,
    local_len: *mut u32,
    local: *mut c_void,
    remote_len: *mut u32,
    remote: *mut c_void,
    timeout: *const c_void,
    reserved: *mut c_void,
) -> i32 {
    if !list.is_null() {
        // SAFETY: the title passes a `SOCKET_ADDRESS_LIST`.
        let entries = unsafe {
            let count = usize::try_from(list.cast::<i32>().read()).unwrap_or(0);
            std::slice::from_raw_parts(list.add(8).cast::<SocketAddress>(), count)
        };
        if !entries
            .iter()
            .all(|e| reachable("connect blocked", e.addr, e.len))
        {
            return 0;
        }
    }
    host!("ws2_32.dll", "WSAConnectByList": extern "system" fn(Socket, *const u8, *mut u32, *mut c_void, *mut u32, *mut c_void, *const c_void, *mut c_void) -> i32)(
        s, list, local_len, local, remote_len, remote, timeout, reserved,
    )
}

pub extern "system" fn WSAJoinLeaf(
    s: Socket,
    name: *const u8,
    len: i32,
    caller_data: *const c_void,
    callee_data: *mut c_void,
    sqos: *const c_void,
    gqos: *const c_void,
    flags: u32,
) -> Socket {
    if !reachable("connect blocked", name, len) {
        return INVALID_SOCKET;
    }
    host!("ws2_32.dll", "WSAJoinLeaf": extern "system" fn(Socket, *const u8, i32, *const c_void, *mut c_void, *const c_void, *const c_void, u32) -> Socket)(
        s,
        name,
        len,
        caller_data,
        callee_data,
        sqos,
        gqos,
        flags,
    )
}

/// `ConnectEx` as `WSAIoctl` hands it out: vetted, then the socket's own.
extern "system" fn connect_ex(
    s: Socket,
    name: *const u8,
    len: i32,
    send: *const c_void,
    send_len: u32,
    sent: *mut u32,
    overlapped: *mut c_void,
) -> i32 {
    if !reachable("connect blocked", name, len) {
        return 0;
    }
    let (mut real, mut size) = (0usize, 0u32);
    let ioctl = host!("ws2_32.dll", "WSAIoctl": extern "system" fn(Socket, u32, *const c_void, u32, *mut c_void, u32, *mut u32, *mut c_void, *const c_void) -> i32);
    let guid = WSAID_CONNECTEX;
    let found = ioctl(
        s,
        SIO_GET_EXTENSION_FUNCTION_POINTER,
        (&raw const guid).cast(),
        16,
        (&raw mut real).cast(),
        8,
        &mut size,
        std::ptr::null_mut(),
        std::ptr::null(),
    );
    if found != 0 || real == 0 {
        return 0;
    }
    // SAFETY: the provider's `ConnectEx` for this socket.
    let real = unsafe {
        std::mem::transmute::<
            usize,
            extern "system" fn(
                Socket,
                *const u8,
                i32,
                *const c_void,
                u32,
                *mut u32,
                *mut c_void,
            ) -> i32,
        >(real)
    };
    real(s, name, len, send, send_len, sent, overlapped)
}

/// The `ConnectEx` and `WSASendMsg` pointers it hands out are ours; the
/// multi-pointer query (Registered I/O, whose `RIOSendEx` takes any
/// address) is refused as by an old system. Other controls pass through.
pub extern "system" fn WSAIoctl(
    s: Socket,
    code: u32,
    input: *const c_void,
    input_len: u32,
    output: *mut c_void,
    output_len: u32,
    returned: *mut u32,
    overlapped: *mut c_void,
    completion: *const c_void,
) -> i32 {
    if code == SIO_GET_MULTIPLE_EXTENSION_FUNCTION_POINTER {
        wsa_error(WSAEINVAL);
        return SOCKET_ERROR;
    }
    let result = host!("ws2_32.dll", "WSAIoctl": extern "system" fn(Socket, u32, *const c_void, u32, *mut c_void, u32, *mut u32, *mut c_void, *const c_void) -> i32)(
        s, code, input, input_len, output, output_len, returned, overlapped, completion,
    );
    if result == 0 && code == SIO_GET_EXTENSION_FUNCTION_POINTER && input_len >= 16 {
        // SAFETY: the host just read a GUID from `input` and wrote a pointer to `output`.
        unsafe {
            let ours = match input.cast::<Guid>().read_unaligned() {
                WSAID_CONNECTEX => connect_ex as *const () as usize,
                WSAID_WSASENDMSG => WSASendMsg as *const () as usize,
                _ => return result,
            };
            output.cast::<usize>().write_unaligned(ours);
        }
    }
    result
}

// Datagram sends.

/// Without an address it sends to the connected peer, which `connect` vetted;
/// so does a stream socket whatever `to` says (Winsock ignores it there).
pub extern "system" fn sendto(
    s: Socket,
    buf: *const u8,
    len: i32,
    flags: i32,
    to: *const u8,
    to_len: i32,
) -> i32 {
    if !to.is_null() && !stream(s) && !reachable("datagram blocked", to, to_len) {
        return SOCKET_ERROR;
    }
    host!("ws2_32.dll", "sendto": extern "system" fn(Socket, *const u8, i32, i32, *const u8, i32) -> i32)(
        s, buf, len, flags, to, to_len,
    )
}

pub extern "system" fn WSASendTo(
    s: Socket,
    buffers: *const c_void,
    count: u32,
    sent: *mut u32,
    flags: u32,
    to: *const u8,
    to_len: i32,
    overlapped: *mut c_void,
    completion: *const c_void,
) -> i32 {
    if !to.is_null() && !stream(s) && !reachable("datagram blocked", to, to_len) {
        return SOCKET_ERROR;
    }
    host!("ws2_32.dll", "WSASendTo": extern "system" fn(Socket, *const c_void, u32, *mut u32, u32, *const u8, i32, *mut c_void, *const c_void) -> i32)(
        s, buffers, count, sent, flags, to, to_len, overlapped, completion,
    )
}

/// A connection-oriented socket, whose sends go to the peer `connect` vetted.
fn stream(s: Socket) -> bool {
    const SOL_SOCKET: i32 = 0xffff;
    const SO_TYPE: i32 = 0x1008;
    const SOCK_STREAM: i32 = 1;
    let (mut kind, mut len) = (0i32, 4i32);
    let getsockopt = host!("ws2_32.dll", "getsockopt": extern "system" fn(Socket, i32, i32, *mut i32, *mut i32) -> i32);
    getsockopt(s, SOL_SOCKET, SO_TYPE, &mut kind, &mut len) == 0 && kind == SOCK_STREAM
}

/// The start of a `WSAMSG`: the destination.
#[repr(C)]
struct MessageName {
    name: *const u8,
    len: i32,
}

pub extern "system" fn WSASendMsg(
    s: Socket,
    message: *const c_void,
    flags: u32,
    sent: *mut u32,
    overlapped: *mut c_void,
    completion: *const c_void,
) -> i32 {
    // SAFETY: the title passes a `WSAMSG` or null.
    if let Some(m) = unsafe { message.cast::<MessageName>().as_ref() }
        && !m.name.is_null()
        && !reachable("datagram blocked", m.name, m.len)
    {
        return SOCKET_ERROR;
    }
    host!("ws2_32.dll", "WSASendMsg": extern "system" fn(Socket, *const c_void, u32, *mut u32, *mut c_void, *const c_void) -> i32)(
        s, message, flags, sent, overlapped, completion,
    )
}

/// All interfaces become loopback, the only one an unplugged console has;
/// any other address is not ours (`WSAEADDRNOTAVAIL`).
// shortcut: `[::]` becomes `[::1]`, so a dual-stack listener no longer hears
// 127.0.0.1; bind both families if a title relies on that.
pub extern "system" fn bind(s: Socket, name: *const u8, len: i32) -> i32 {
    let host_bind = host!("ws2_32.dll", "bind": extern "system" fn(Socket, *const u8, i32) -> i32);
    match socket_addr(name, len) {
        Some(a) if loopback(a.ip()) => host_bind(s, name, len),
        Some(a) if a.ip().is_unspecified() => {
            once("bind narrowed to loopback", shown(Some(a.ip())));
            // SAFETY: `socket_addr` checked `len` readable bytes.
            let mut local = unsafe { std::slice::from_raw_parts(name, len as usize) }.to_vec();
            match a {
                SocketAddr::V4(_) => local[4..8].copy_from_slice(&[127, 0, 0, 1]),
                SocketAddr::V6(_) => local[23] = 1,
            }
            host_bind(s, local.as_ptr(), len)
        }
        a => {
            once("bind blocked", shown(a.map(|a| a.ip())));
            wsa_error(WSAEADDRNOTAVAIL);
            SOCKET_ERROR
        }
    }
}

// Forward lookups.

/// A blocked lookup also clears the caller's result slot, so the caller never
/// frees or walks a stale address list.
fn blocked_lookup(result: *mut *mut c_void) -> i32 {
    if !result.is_null() {
        // SAFETY: a non-null result points to the caller's output slot.
        unsafe { result.write(std::ptr::null_mut()) };
    }
    WSAHOST_NOT_FOUND
}

pub extern "system" fn getaddrinfo(
    node: *const c_char,
    service: *const c_char,
    hints: *const c_void,
    result: *mut *mut c_void,
) -> i32 {
    if !resolvable(narrow(node)) {
        return blocked_lookup(result);
    }
    host!("ws2_32.dll", "getaddrinfo": extern "system" fn(*const c_char, *const c_char, *const c_void, *mut *mut c_void) -> i32)(
        node, service, hints, result,
    )
}

pub extern "system" fn GetAddrInfoW(
    node: *const u16,
    service: *const u16,
    hints: *const c_void,
    result: *mut *mut c_void,
) -> i32 {
    if !resolvable(wide(node)) {
        return blocked_lookup(result);
    }
    host!("ws2_32.dll", "GetAddrInfoW": extern "system" fn(*const u16, *const u16, *const c_void, *mut *mut c_void) -> i32)(
        node, service, hints, result,
    )
}

pub extern "system" fn GetAddrInfoExA(
    name: *const c_char,
    service: *const c_char,
    namespace: u32,
    provider: *const c_void,
    hints: *const c_void,
    result: *mut *mut c_void,
    timeout: *const c_void,
    overlapped: *mut c_void,
    completion: *const c_void,
    handle: *mut Handle,
) -> i32 {
    if !resolvable(narrow(name)) {
        return blocked_lookup(result);
    }
    host!("ws2_32.dll", "GetAddrInfoExA": extern "system" fn(*const c_char, *const c_char, u32, *const c_void, *const c_void, *mut *mut c_void, *const c_void, *mut c_void, *const c_void, *mut Handle) -> i32)(
        name, service, namespace, provider, hints, result, timeout, overlapped, completion, handle,
    )
}

pub extern "system" fn GetAddrInfoExW(
    name: *const u16,
    service: *const u16,
    namespace: u32,
    provider: *const c_void,
    hints: *const c_void,
    result: *mut *mut c_void,
    timeout: *const c_void,
    overlapped: *mut c_void,
    completion: *const c_void,
    handle: *mut Handle,
) -> i32 {
    if !resolvable(wide(name)) {
        return blocked_lookup(result);
    }
    host!("ws2_32.dll", "GetAddrInfoExW": extern "system" fn(*const u16, *const u16, u32, *const c_void, *const c_void, *mut *mut c_void, *const c_void, *mut c_void, *const c_void, *mut Handle) -> i32)(
        name, service, namespace, provider, hints, result, timeout, overlapped, completion, handle,
    )
}

pub extern "system" fn gethostbyname(name: *const c_char) -> *mut c_void {
    if !resolvable(narrow(name)) {
        return std::ptr::null_mut();
    }
    host!("ws2_32.dll", "gethostbyname": extern "system" fn(*const c_char) -> *mut c_void)(name)
}

pub extern "system" fn WSAAsyncGetHostByName(
    window: Handle,
    message: u32,
    name: *const c_char,
    buf: *mut c_char,
    buf_len: i32,
) -> Handle {
    if !resolvable(narrow(name)) {
        return std::ptr::null_mut();
    }
    host!("ws2_32.dll", "WSAAsyncGetHostByName": extern "system" fn(Handle, u32, *const c_char, *mut c_char, i32) -> Handle)(
        window, message, name, buf, buf_len,
    )
}

/// Name-space queries (DNS, also network lists and Bluetooth) are refused
/// as a console without a network answers them. The caller's handle slot
/// is cleared, as a blocked forward lookup's result is ([`blocked_lookup`]):
/// a caller that ends the lookup whatever the begin returned does not end
/// a stale handle.
// shortcut: local name spaces are refused too; pass those through if a title
// needs one.
pub extern "system" fn WSALookupServiceBeginA(
    _restrictions: *const c_void,
    _flags: u32,
    lookup: *mut Handle,
) -> i32 {
    if !lookup.is_null() {
        // SAFETY: a non-null lookup points to the caller's handle slot.
        unsafe { lookup.write(std::ptr::null_mut()) };
    }
    once("name-space query blocked", "any".into());
    wsa_error(WSASERVICE_NOT_FOUND);
    SOCKET_ERROR
}

/// See [`WSALookupServiceBeginA`].
pub extern "system" fn WSALookupServiceBeginW(
    restrictions: *const c_void,
    flags: u32,
    lookup: *mut Handle,
) -> i32 {
    WSALookupServiceBeginA(restrictions, flags, lookup)
}

// Reverse lookups.

pub extern "system" fn gethostbyaddr(addr: *const c_char, len: i32, kind: i32) -> *mut c_void {
    if !reverse_resolvable(raw_ip(addr, len, kind)) {
        wsa_error(WSAHOST_NOT_FOUND);
        return std::ptr::null_mut();
    }
    host!("ws2_32.dll", "gethostbyaddr": extern "system" fn(*const c_char, i32, i32) -> *mut c_void)(
        addr, len, kind,
    )
}

pub extern "system" fn WSAAsyncGetHostByAddr(
    window: Handle,
    message: u32,
    addr: *const c_char,
    len: i32,
    kind: i32,
    buf: *mut c_char,
    buf_len: i32,
) -> Handle {
    if !reverse_resolvable(raw_ip(addr, len, kind)) {
        wsa_error(WSAHOST_NOT_FOUND);
        return std::ptr::null_mut();
    }
    host!("ws2_32.dll", "WSAAsyncGetHostByAddr": extern "system" fn(Handle, u32, *const c_char, i32, i32, *mut c_char, i32) -> Handle)(
        window, message, addr, len, kind, buf, buf_len,
    )
}

pub extern "system" fn getnameinfo(
    sa: *const u8,
    sa_len: i32,
    host: *mut c_char,
    host_len: u32,
    serv: *mut c_char,
    serv_len: u32,
    flags: i32,
) -> i32 {
    let Some(flags) = name_info_flags(sa, sa_len, !host.is_null(), flags) else {
        return WSAHOST_NOT_FOUND;
    };
    host!("ws2_32.dll", "getnameinfo": extern "system" fn(*const u8, i32, *mut c_char, u32, *mut c_char, u32, i32) -> i32)(
        sa, sa_len, host, host_len, serv, serv_len, flags,
    )
}

pub extern "system" fn GetNameInfoW(
    sa: *const u8,
    sa_len: i32,
    host: *mut u16,
    host_len: u32,
    serv: *mut u16,
    serv_len: u32,
    flags: i32,
) -> i32 {
    let Some(flags) = name_info_flags(sa, sa_len, !host.is_null(), flags) else {
        return WSAHOST_NOT_FOUND;
    };
    host!("ws2_32.dll", "GetNameInfoW": extern "system" fn(*const u8, i32, *mut u16, u32, *mut u16, u32, i32) -> i32)(
        sa, sa_len, host, host_len, serv, serv_len, flags,
    )
}

// WinHTTP.

/// The one door to a server: requests, uploads and WebSockets all hang off
/// the handle this returns.
pub extern "system" fn WinHttpConnect(
    session: Handle,
    server: *const u16,
    port: u16,
    reserved: u32,
) -> Handle {
    if let Some(name) = wide(server)
        && !loopback_name(&name)
    {
        once("HTTP connection blocked", host_of(&name));
        // SAFETY: no pointers.
        unsafe { SetLastError(ERROR_WINHTTP_CANNOT_CONNECT) };
        return std::ptr::null_mut();
    }
    host!("winhttp.dll", "WinHttpConnect": extern "system" fn(Handle, *const u16, u16, u32) -> Handle)(
        session, server, port, reserved,
    )
}

/// Sessions never use a proxy: only loopback is reachable, and a proxy
/// (named, or found by auto-detection) would carry it off the machine.
pub extern "system" fn WinHttpOpen(
    agent: *const u16,
    access: u32,
    _proxy: *const u16,
    _bypass: *const u16,
    flags: u32,
) -> Handle {
    if access != WINHTTP_ACCESS_TYPE_NO_PROXY {
        once("HTTP proxy ignored", format!("access type {access}"));
    }
    host!("winhttp.dll", "WinHttpOpen": extern "system" fn(*const u16, u32, *const u16, *const u16, u32) -> Handle)(
        agent,
        WINHTTP_ACCESS_TYPE_NO_PROXY,
        std::ptr::null(),
        std::ptr::null(),
        flags,
    )
}

/// See [`WinHttpOpen`]: a proxy set later is accepted and not used.
pub extern "system" fn WinHttpSetOption(
    handle: Handle,
    option: u32,
    buffer: *const c_void,
    len: u32,
) -> i32 {
    if option == WINHTTP_OPTION_PROXY {
        once("HTTP proxy ignored", "WINHTTP_OPTION_PROXY".into());
        return 1;
    }
    host!("winhttp.dll", "WinHttpSetOption": extern "system" fn(Handle, u32, *const c_void, u32) -> i32)(
        handle, option, buffer, len,
    )
}

/// Proxy auto-detection asks the network (DHCP, DNS, a PAC download).
fn no_auto_proxy() -> u32 {
    once("HTTP proxy auto-detection blocked", "WPAD/PAC".into());
    ERROR_WINHTTP_AUTODETECTION_FAILED
}

pub extern "system" fn WinHttpDetectAutoProxyConfigUrl(_flags: u32, _url: *mut *mut u16) -> i32 {
    // SAFETY: no pointers.
    unsafe { SetLastError(no_auto_proxy()) };
    0
}

pub extern "system" fn WinHttpGetProxyForUrl(
    _session: Handle,
    _url: *const u16,
    _options: *const c_void,
    _info: *mut c_void,
) -> i32 {
    // SAFETY: no pointers.
    unsafe { SetLastError(no_auto_proxy()) };
    0
}

pub extern "system" fn WinHttpGetProxyForUrlEx(
    _resolver: Handle,
    _url: *const u16,
    _options: *const c_void,
    _context: usize,
) -> u32 {
    no_auto_proxy()
}

pub extern "system" fn WinHttpGetProxyForUrlEx2(
    _resolver: Handle,
    _url: *const u16,
    _options: *const c_void,
    _selection_len: u32,
    _selection: *const u8,
    _context: usize,
) -> u32 {
    no_auto_proxy()
}

pub extern "system" fn WinHttpGetProxySettingsEx(
    _resolver: Handle,
    _kind: i32,
    _params: *const c_void,
    _context: usize,
) -> u32 {
    no_auto_proxy()
}

// Certificates.

/// Chain building fetches missing issuers (AIA), revocation lists, OCSP
/// answers and root updates by itself, past the guards above. The title's
/// revocation request stays, answered from the cache, or as unknown and
/// offline, as Windows answers without a network.
const CHAIN_FROM_CACHE: u32 = CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL
    | CERT_CHAIN_REVOCATION_CHECK_CACHE_ONLY
    | CERT_CHAIN_DISABLE_AUTH_ROOT_AUTO_UPDATE;

fn chain_flags(flags: u32) -> u32 {
    flags | CHAIN_FROM_CACHE
}

/// The chain built for each candidate certificate: cached issuers only.
fn find_chain_flags(flags: u32) -> u32 {
    flags | CERT_CHAIN_FIND_BY_ISSUER_CACHE_ONLY_URL_FLAG
}

/// Cached answers only; a server's OCSP from the wire only would
/// contradict that.
fn revocation_flags(flags: u32) -> u32 {
    (flags | CERT_VERIFY_CACHE_ONLY_BASED_REVOCATION) & !CERT_VERIFY_REV_SERVER_OCSP_WIRE_ONLY_FLAG
}

/// Says once, at debug, that `call` runs with cached URLs only. Not a
/// block, so not at info: the call may have needed nothing from the network.
fn cache_only(call: &'static str) {
    static NOTED: Mutex<Vec<&str>> = Mutex::new(Vec::new());
    let mut noted = NOTED.lock().unwrap_or_else(|e| e.into_inner());
    if !noted.contains(&call) {
        noted.push(call);
        tracing::debug!("network: {call} set to use cached URLs only");
    }
}

/// crypt32's `CertGetCertificateChain`.
type GetChain = extern "system" fn(
    Handle,
    *const c_void,
    *const c_void,
    Handle,
    *const c_void,
    u32,
    *const c_void,
    *mut *const c_void,
) -> i32;

/// crypt32's `CertFindChainInStore`.
type FindChain =
    extern "system" fn(Handle, u32, u32, u32, *const c_void, *const c_void) -> *const c_void;

/// crypt32's `CertVerifyRevocation`.
type VerifyRevocation =
    extern "system" fn(u32, u32, u32, *const *const c_void, u32, *const c_void, *mut c_void) -> i32;

pub extern "system" fn CertGetCertificateChain(
    engine: Handle,
    cert: *const c_void,
    time: *const c_void,
    additional: Handle,
    para: *const c_void,
    flags: u32,
    reserved: *const c_void,
    chain: *mut *const c_void,
) -> i32 {
    let host = host!("crypt32.dll", "CertGetCertificateChain": GetChain);
    get_chain(
        host, engine, cert, time, additional, para, flags, reserved, chain,
    )
}

/// [`CertGetCertificateChain`] through `host`, the host's (a test's in tests).
fn get_chain(
    host: GetChain,
    engine: Handle,
    cert: *const c_void,
    time: *const c_void,
    additional: Handle,
    para: *const c_void,
    flags: u32,
    reserved: *const c_void,
    chain: *mut *const c_void,
) -> i32 {
    cache_only("CertGetCertificateChain");
    host(
        engine,
        cert,
        time,
        additional,
        para,
        chain_flags(flags),
        reserved,
        chain,
    )
}

pub extern "system" fn CertFindChainInStore(
    store: Handle,
    encoding: u32,
    find_flags: u32,
    find_type: u32,
    find_para: *const c_void,
    previous: *const c_void,
) -> *const c_void {
    let host = host!("crypt32.dll", "CertFindChainInStore": FindChain);
    find_chain(
        host, store, encoding, find_flags, find_type, find_para, previous,
    )
}

/// [`CertFindChainInStore`] through `host`, the host's (a test's in tests).
fn find_chain(
    host: FindChain,
    store: Handle,
    encoding: u32,
    find_flags: u32,
    find_type: u32,
    find_para: *const c_void,
    previous: *const c_void,
) -> *const c_void {
    cache_only("CertFindChainInStore");
    host(
        store,
        encoding,
        find_chain_flags(find_flags),
        find_type,
        find_para,
        previous,
    )
}

pub extern "system" fn CertVerifyRevocation(
    encoding: u32,
    kind: u32,
    count: u32,
    contexts: *const *const c_void,
    flags: u32,
    para: *const c_void,
    status: *mut c_void,
) -> i32 {
    let host = host!("crypt32.dll", "CertVerifyRevocation": VerifyRevocation);
    verify_revocation(host, encoding, kind, count, contexts, flags, para, status)
}

/// [`CertVerifyRevocation`] through `host`, the host's (a test's in tests).
fn verify_revocation(
    host: VerifyRevocation,
    encoding: u32,
    kind: u32,
    count: u32,
    contexts: *const *const c_void,
    flags: u32,
    para: *const c_void,
    status: *mut c_void,
) -> i32 {
    cache_only("CertVerifyRevocation");
    host(
        encoding,
        kind,
        count,
        contexts,
        revocation_flags(flags),
        para,
        status,
    )
}

/// crypt32's `CertOpenStore`.
type OpenStore = extern "system" fn(*const c_char, u32, usize, u32, *const c_void) -> Handle;

pub extern "system" fn CertOpenStore(
    provider: *const c_char,
    encoding: u32,
    legacy_provider: usize,
    flags: u32,
    para: *const c_void,
) -> Handle {
    let host = host!("crypt32.dll", "CertOpenStore": OpenStore);
    open_store(host, provider, encoding, legacy_provider, flags, para)
}

/// [`CertOpenStore`] through `host`, the host's (a test's in tests). An LDAP
/// store would query a directory server: refused as when the server cannot
/// be reached (the host's own answer then, seen on loopback). Every other
/// store passes untouched.
fn open_store(
    host: OpenStore,
    provider: *const c_char,
    encoding: u32,
    legacy_provider: usize,
    flags: u32,
    para: *const c_void,
) -> Handle {
    if ldap_provider(provider) {
        once("LDAP certificate store blocked", ldap_host(flags, para));
        // SAFETY: no pointers.
        unsafe { SetLastError(ERROR_BAD_NET_RESP) };
        return std::ptr::null_mut();
    }
    host(provider, encoding, legacy_provider, flags, para)
}

/// The LDAP store provider: by number, by name (any case), or by number
/// written as a name (`#16`).
fn ldap_provider(provider: *const c_char) -> bool {
    // Numbers are below 0x10000, as resource ids.
    if (provider as usize) < 0x1_0000 {
        return std::ptr::eq(provider.cast(), CERT_STORE_PROV_LDAP_W);
    }
    // SAFETY: not a number, so the title passes a NUL-terminated name; the
    // constant is one too.
    let (name, ldap_name) = unsafe {
        (
            CStr::from_ptr(provider).to_bytes(),
            CStr::from_ptr(sz_CERT_STORE_PROV_LDAP_W.cast()).to_bytes(),
        )
    };
    name.eq_ignore_ascii_case(ldap_name) || numbered(name) == Some(CERT_STORE_PROV_LDAP_W as u64)
}

/// The provider number a `#<number>` name stands for, read as crypt32 reads
/// it (the C runtime's `atol` after the `#`, seen on the host with LDAP on
/// loopback): white space, one sign, then decimal digits up to the first
/// other character, so `#016`, `# 16`, `#+16` and `#16x` are all 16. `None`
/// for a negative or a number too large to be one: crypt32 refuses those.
fn numbered(name: &[u8]) -> Option<u64> {
    let rest = name.strip_prefix(b"#")?;
    let start = rest
        .iter()
        .position(|b| !b" \t\n\x0b\x0c\r".contains(b))
        .unwrap_or(rest.len());
    let (negative, rest) = match &rest[start..] {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        rest => (false, rest),
    };
    let number = rest
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .fold(0u64, |n, d| {
            n.saturating_mul(10).saturating_add(u64::from(d - b'0'))
        });
    (!negative || number == 0).then_some(number)
}

/// The directory an LDAP store names: `para` is its URL, unless the caller
/// passes an LDAP session it opened itself.
fn ldap_host(flags: u32, para: *const c_void) -> String {
    if flags & CERT_LDAP_STORE_OPENED_FLAG != 0 {
        return UNCLEAR.into();
    }
    host_of(&wide(para.cast()).unwrap_or_default())
}

/// The crypt32 calls vetted here: chain building and revocation checks
/// keep to the cache, LDAP stores are refused. The rest of crypt32 is the
/// host's.
// shortcut: other crypt32 calls can go on the network too and pass to the
// host: CertSelectCertificateChains (chain building with the caller's
// flags), CertRetrieveLogoOrBiometricInfo and CryptRetrieveTimeStamp (URL
// fetches), CertVerifyCTLUsage (CTL updates). CertOpenStore with the file
// name, system, system registry or physical provider and a network share
// path (\\machine\...) reads over the local network: left as is. Vet one
// when a title uses it.
pub(crate) fn crypt32() -> HleModule {
    HleModule {
        name: "crypt32",
        dlls: &["crypt32.dll"],
        exports: vec![
            hle_export!(CertOpenStore),
            hle_export!(CertGetCertificateChain),
            hle_export!(CertFindChainInStore),
            hle_export!(CertVerifyRevocation),
        ],
    }
}

/// Winsock imports by ordinal; the Winsock 1.1 numbers are fixed.
fn ordinal(name: &'static str, f: usize) -> HleExport {
    HleExport { name, address: f }
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "net",
        dlls: &["ws2_32.dll", "winhttp.dll"],
        exports: vec![
            hle_export!(connect),
            hle_export!(WSAConnect),
            hle_export!(WSAConnectByNameA),
            hle_export!(WSAConnectByNameW),
            hle_export!(WSAConnectByList),
            hle_export!(WSAJoinLeaf),
            hle_export!(WSAIoctl),
            hle_export!(sendto),
            hle_export!(WSASendTo),
            hle_export!(WSASendMsg),
            hle_export!(bind),
            hle_export!(getaddrinfo),
            hle_export!(GetAddrInfoW),
            hle_export!(GetAddrInfoExA),
            hle_export!(GetAddrInfoExW),
            hle_export!(gethostbyname),
            hle_export!(WSAAsyncGetHostByName),
            hle_export!(WSALookupServiceBeginA),
            hle_export!(WSALookupServiceBeginW),
            hle_export!(gethostbyaddr),
            hle_export!(WSAAsyncGetHostByAddr),
            hle_export!(getnameinfo),
            hle_export!(GetNameInfoW),
            hle_export!(WinHttpConnect),
            hle_export!(WinHttpOpen),
            hle_export!(WinHttpSetOption),
            hle_export!(WinHttpDetectAutoProxyConfigUrl),
            hle_export!(WinHttpGetProxyForUrl),
            hle_export!(WinHttpGetProxyForUrlEx),
            hle_export!(WinHttpGetProxyForUrlEx2),
            hle_export!(WinHttpGetProxySettingsEx),
            ordinal("#2", bind as *const () as usize),
            ordinal("#4", connect as *const () as usize),
            ordinal("#20", sendto as *const () as usize),
            ordinal("#51", gethostbyaddr as *const () as usize),
            ordinal("#52", gethostbyname as *const () as usize),
            ordinal("#102", WSAAsyncGetHostByAddr as *const () as usize),
            ordinal("#103", WSAAsyncGetHostByName as *const () as usize),
        ],
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tracing::span::{Attributes, Id, Record};
    use windows_sys::Win32::Foundation::GetLastError;

    use super::*;

    /// One logged event: level, message, `destination` field.
    type Line = (tracing::Level, String, String);

    /// Records every event on the thread it is the default for.
    struct Capture(Arc<Mutex<Vec<Line>>>);

    impl tracing::Subscriber for Capture {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }

        fn record(&self, _: &Id, _: &Record<'_>) {}

        fn record_follows_from(&self, _: &Id, _: &Id) {}

        fn event(&self, event: &tracing::Event<'_>) {
            #[derive(Default)]
            struct Fields(String, String);
            impl tracing::field::Visit for Fields {
                fn record_debug(
                    &mut self,
                    field: &tracing::field::Field,
                    value: &dyn std::fmt::Debug,
                ) {
                    match field.name() {
                        "message" => self.0 = format!("{value:?}"),
                        "destination" => self.1 = format!("{value:?}"),
                        _ => {}
                    }
                }
            }
            let mut fields = Fields::default();
            event.record(&mut fields);
            self.0.lock().unwrap_or_else(|e| e.into_inner()).push((
                *event.metadata().level(),
                fields.0,
                fields.1,
            ));
        }

        fn enter(&self, _: &Id) {}

        fn exit(&self, _: &Id) {}
    }

    /// What `run` logs. `once` remembers destinations for the whole process,
    /// so every test uses names no other test uses.
    fn logged(run: impl FnOnce()) -> Vec<Line> {
        let _serial = crate::tracing_test_lock();
        let lines = Arc::new(Mutex::new(Vec::new()));
        tracing::subscriber::with_default(Capture(lines.clone()), run);
        let lines = lines.lock().unwrap_or_else(|e| e.into_inner());
        lines.clone()
    }

    fn info(message: &str, destination: &str) -> Line {
        (tracing::Level::INFO, message.into(), destination.into())
    }

    /// A `sockaddr_in`.
    fn v4(ip: [u8; 4], port: u16) -> [u8; 16] {
        let mut a = [0u8; 16];
        a[..2].copy_from_slice(&AF_INET.to_le_bytes());
        a[2..4].copy_from_slice(&port.to_be_bytes());
        a[4..8].copy_from_slice(&ip);
        a
    }

    /// A `sockaddr_in6`.
    fn v6(ip: [u8; 16], port: u16) -> [u8; 28] {
        let mut a = [0u8; 28];
        a[..2].copy_from_slice(&AF_INET6.to_le_bytes());
        a[2..4].copy_from_slice(&port.to_be_bytes());
        a[8..24].copy_from_slice(&ip);
        a
    }

    fn wsa_last_error() -> i32 {
        host!("ws2_32.dll", "WSAGetLastError": extern "system" fn() -> i32)()
    }

    fn utf16(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    #[test]
    fn winhttp_connect_off_the_machine_fails_and_logs_the_host_once_at_info() {
        let lines = logged(|| {
            for (server, port) in [
                ("Upload.Example.invalid", 443),
                ("upload.example.invalid", 443),
                ("upload.example.invalid", 80),
            ] {
                let server = utf16(server);
                let session = std::ptr::null_mut();
                assert!(WinHttpConnect(session, server.as_ptr(), port, 0).is_null());
                // SAFETY: no pointers.
                assert_eq!(unsafe { GetLastError() }, ERROR_WINHTTP_CANNOT_CONNECT);
            }
        });
        assert_eq!(
            lines,
            [info(
                "network: HTTP connection blocked",
                "upload.example.invalid"
            )]
        );
    }

    #[test]
    fn winsock_connect_off_the_machine_fails_and_logs_the_address_once_at_info() {
        let lines = logged(|| {
            for port in [443, 80] {
                let to = v4([192, 0, 2, 7], port);
                assert_eq!(connect(INVALID_SOCKET, to.as_ptr(), 16), SOCKET_ERROR);
                assert_eq!(wsa_last_error(), WSAENETUNREACH);
            }
            let to = v6(
                [0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 7],
                443,
            );
            assert_eq!(connect(INVALID_SOCKET, to.as_ptr(), 28), SOCKET_ERROR);
            assert_eq!(wsa_last_error(), WSAENETUNREACH);
        });
        assert_eq!(
            lines,
            [
                info("network: connect blocked", "192.0.2.7"),
                info("network: connect blocked", "2001:db8::7"),
            ]
        );
    }

    #[test]
    fn name_lookup_off_the_machine_fails_and_logs_the_name_once_at_info() {
        let lines = logged(|| {
            for name in [c"lookup.example.invalid", c"LOOKUP.example.invalid"] {
                let mut result = std::ptr::null_mut();
                let lookup = getaddrinfo(
                    name.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    &mut result,
                );
                assert_eq!(lookup, WSAHOST_NOT_FOUND);
            }
        });
        assert_eq!(
            lines,
            [info(
                "network: name lookup blocked",
                "lookup.example.invalid"
            )]
        );
    }

    #[test]
    fn loopback_stays_reachable_and_logs_nothing() {
        let lines = logged(|| {
            assert!(reachable(
                "connect blocked",
                v4([127, 0, 0, 1], 80).as_ptr(),
                16
            ));
            assert!(reachable(
                "connect blocked",
                v4([127, 3, 2, 1], 80).as_ptr(),
                16
            ));
            let mut v6_loopback = [0u8; 16];
            v6_loopback[15] = 1;
            assert!(reachable(
                "datagram blocked",
                v6(v6_loopback, 80).as_ptr(),
                28
            ));
            for name in ["localhost", "LOCALHOST", "127.0.0.1", "::1", "[::1]"] {
                assert!(loopback_name(name), "{name}");
                assert!(reachable_name(Some(name.into())), "{name}");
            }
            assert!(resolvable(Some("localhost".into())));
            assert!(resolvable(Some("127.0.0.1".into())));
            assert!(reverse_resolvable(Some(IpAddr::from([127, 0, 0, 1]))));
            // The control: what is off the machine is logged on this thread.
            assert!(!reachable_name(Some("control.example.invalid".into())));
        });
        assert_eq!(
            lines,
            [info("network: connect blocked", "control.example.invalid")]
        );
    }

    #[test]
    fn logged_destinations_are_host_names_only() {
        let longest = "a".repeat(253);
        for (given, host) in [
            ("crash.example.invalid", "crash.example.invalid"),
            ("Crash.Example.invalid", "crash.example.invalid"),
            ("crash.example.invalid:443", "crash.example.invalid"),
            (
                "https://user:secret@crash.example.invalid:8443/upload/a.dmp?id=1#x",
                "crash.example.invalid",
            ),
            ("http://crl.example.invalid/ca.crl", "crl.example.invalid"),
            (
                "ldap://dir.example.invalid/CN=ca?certificateRevocationList",
                "dir.example.invalid",
            ),
            ("[2001:db8::7]:443", "2001:db8::7"),
            ("http://[2001:db8::7]:80/x", "2001:db8::7"),
            ("2001:db8::7", "2001:db8::7"),
            ("192.0.2.7:80", "192.0.2.7"),
            ("HTTPS://Crash.Example.invalid/", "crash.example.invalid"),
            // A URL in the query is not the destination.
            (
                "host.example.invalid/a?u=http://other.example.invalid/x",
                "host.example.invalid",
            ),
            (
                "https://host.example.invalid/a?u=http://other.example.invalid/x",
                "host.example.invalid",
            ),
            ("crash.example.invalid.", "crash.example.invalid"),
            ("http://crash.example.invalid.:80/", "crash.example.invalid"),
            ("crash.example.invalid:", "crash.example.invalid"),
            (
                "_service._tcp.example.invalid",
                "_service._tcp.example.invalid",
            ),
            (longest.as_str(), longest.as_str()),
            // Parameters are not part of the host.
            ("host.example.invalid;token=abc", "host.example.invalid"),
            ("http://host.example.invalid;p=1/x", "host.example.invalid"),
        ] {
            assert_eq!(host_of(given), host, "{given}");
        }
    }

    /// Whatever cannot be read as a host with certainty is logged as unclear,
    /// never guessed: a guess could be a user name, a path or a query.
    #[test]
    fn unclear_destinations_are_logged_as_unclear() {
        let too_long = "a".repeat(254);
        for given in [
            // A raw '/' in the password ends the authority early.
            "http://user:pa/ss@host.example.invalid/",
            // '@' after where the authority would end.
            "http://host.example.invalid/a@b",
            "http://host.example.invalid/?q=a@b",
            "http://host.example.invalid#a@b",
            "host.example.invalid/a@b",
            // More than one '@'.
            "http://a@b@host.example.invalid/",
            // Percent-encoding, spaces, other characters.
            "http://%68ost.example.invalid/",
            "host%2eexample.invalid",
            "host example.invalid",
            "h\u{e9}te.example.invalid",
            // Control characters could forge a log line.
            "line.example.invalid\nINFO fake: x",
            "host.example.invalid\u{1b}[31m",
            "host\r.example.invalid",
            "host.example.invalid\0x",
            "\u{7f}",
            // No host.
            "",
            ".",
            "http:///path",
            "http://user@/",
            "\\\\server\\share",
            // Ports that are not numbers.
            "host.example.invalid:8o",
            "http://user:secret/x",
            // Brackets that do not hold an IPv6 address, or trail something.
            "http://[2001:db8::7",
            "[2001:db8::7]x",
            "[2001:db8::7]:44a3",
            "[host.example.invalid]:443",
            // An IPv6 address with a zone, and colons that are not one.
            "fe80::1%12",
            "a:b:c",
            // A scheme that is not one.
            "ht tp://host.example.invalid/",
            "://host.example.invalid/",
            // Longer than a DNS name can be.
            too_long.as_str(),
        ] {
            assert_eq!(host_of(given), "(host not clear)", "{given}");
        }
    }

    #[test]
    fn blocked_name_space_queries_clear_the_handle() {
        let _serial = crate::tracing_test_lock();
        let begins: [extern "system" fn(*const c_void, u32, *mut Handle) -> i32; 2] =
            [WSALookupServiceBeginA, WSALookupServiceBeginW];
        for begin in begins {
            let mut lookup: Handle = std::ptr::dangling_mut::<c_void>().cast();
            assert_eq!(begin(std::ptr::null(), 0, &mut lookup), SOCKET_ERROR);
            assert!(lookup.is_null());
            assert_eq!(begin(std::ptr::null(), 0, std::ptr::null_mut()), SOCKET_ERROR);
        }
    }

    #[test]
    fn blocked_name_lookups_clear_the_result() {
        let _serial = crate::tracing_test_lock();
        let ansi = c"blocked.invalid".as_ptr();
        let wide: Vec<u16> = "blocked.invalid\0".encode_utf16().collect();
        let wide = wide.as_ptr();
        let null = std::ptr::null();
        let null_mut = std::ptr::null_mut();
        let check = |lookup: &dyn Fn(*mut *mut c_void) -> i32| {
            let mut result = std::ptr::dangling_mut::<c_void>();
            assert_eq!(lookup(&mut result), WSAHOST_NOT_FOUND);
            assert!(result.is_null());
            assert_eq!(lookup(std::ptr::null_mut()), WSAHOST_NOT_FOUND);
        };
        check(&|result| getaddrinfo(ansi, std::ptr::null(), null, result));
        check(&|result| GetAddrInfoW(wide, std::ptr::null(), null, result));
        check(&|result| {
            GetAddrInfoExA(
                ansi,
                std::ptr::null(),
                0,
                null,
                null,
                result,
                null,
                null_mut,
                null,
                std::ptr::null_mut(),
            )
        });
        check(&|result| {
            GetAddrInfoExW(
                wide,
                std::ptr::null(),
                0,
                null,
                null,
                result,
                null,
                null_mut,
                null,
                std::ptr::null_mut(),
            )
        });
    }

    #[test]
    fn certificate_chains_use_cached_urls_and_revocation_answers_only() {
        use windows_sys::Win32::Security::Cryptography::{
            CERT_CHAIN_CACHE_END_CERT, CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL,
            CERT_CHAIN_DISABLE_AUTH_ROOT_AUTO_UPDATE,
            CERT_CHAIN_FIND_BY_ISSUER_CACHE_ONLY_URL_FLAG,
            CERT_CHAIN_FIND_BY_ISSUER_COMPARE_KEY_FLAG, CERT_CHAIN_REVOCATION_CHECK_CACHE_ONLY,
            CERT_CHAIN_REVOCATION_CHECK_CHAIN,
        };
        let asked = CERT_CHAIN_REVOCATION_CHECK_CHAIN | CERT_CHAIN_CACHE_END_CERT;
        assert_eq!(
            chain_flags(asked),
            asked
                | CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL
                | CERT_CHAIN_REVOCATION_CHECK_CACHE_ONLY
                | CERT_CHAIN_DISABLE_AUTH_ROOT_AUTO_UPDATE
        );
        let asked = CERT_CHAIN_FIND_BY_ISSUER_COMPARE_KEY_FLAG;
        assert_eq!(
            find_chain_flags(asked),
            asked | CERT_CHAIN_FIND_BY_ISSUER_CACHE_ONLY_URL_FLAG
        );
    }

    #[test]
    fn revocation_checks_use_cached_answers_only() {
        use windows_sys::Win32::Security::Cryptography::{
            CERT_VERIFY_CACHE_ONLY_BASED_REVOCATION, CERT_VERIFY_REV_CHAIN_FLAG,
            CERT_VERIFY_REV_SERVER_OCSP_WIRE_ONLY_FLAG,
        };
        assert_eq!(
            revocation_flags(
                CERT_VERIFY_REV_CHAIN_FLAG | CERT_VERIFY_REV_SERVER_OCSP_WIRE_ONLY_FLAG
            ),
            CERT_VERIFY_REV_CHAIN_FLAG | CERT_VERIFY_CACHE_ONLY_BASED_REVOCATION
        );
    }

    /// The debug line a crypt32 shim leaves the first time it runs.
    fn cache_only_note(call: &str) -> Line {
        (
            tracing::Level::DEBUG,
            format!("network: {call} set to use cached URLs only"),
            String::new(),
        )
    }

    #[test]
    fn the_cache_only_note_is_one_debug_line_per_call() {
        let lines = logged(|| {
            cache_only("NoteTestCall");
            cache_only("NoteTestCall");
        });
        assert_eq!(lines, [cache_only_note("NoteTestCall")]);
    }

    /// A made-up pointer: the fake host functions below only compare them.
    fn marker(n: usize) -> *mut c_void {
        std::ptr::without_provenance_mut(n)
    }

    #[test]
    fn the_chain_shim_hands_the_host_cache_only_flags() {
        use windows_sys::Win32::Security::Cryptography::{
            CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL, CERT_CHAIN_DISABLE_AUTH_ROOT_AUTO_UPDATE,
            CERT_CHAIN_REVOCATION_CHECK_CACHE_ONLY, CERT_CHAIN_REVOCATION_CHECK_CHAIN,
        };
        static GOT: Mutex<Vec<[usize; 8]>> = Mutex::new(Vec::new());
        extern "system" fn host(
            engine: Handle,
            cert: *const c_void,
            time: *const c_void,
            additional: Handle,
            para: *const c_void,
            flags: u32,
            reserved: *const c_void,
            chain: *mut *const c_void,
        ) -> i32 {
            GOT.lock().unwrap_or_else(|e| e.into_inner()).push([
                engine as usize,
                cert as usize,
                time as usize,
                additional as usize,
                para as usize,
                flags as usize,
                reserved as usize,
                chain as usize,
            ]);
            7
        }
        let asked = CERT_CHAIN_REVOCATION_CHECK_CHAIN;
        let lines = logged(|| {
            let result = get_chain(
                host,
                marker(0x10),
                marker(0x20),
                marker(0x30),
                marker(0x40),
                marker(0x50),
                asked,
                marker(0x60),
                marker(0x70).cast(),
            );
            assert_eq!(result, 7);
        });
        let passed = asked
            | CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL
            | CERT_CHAIN_REVOCATION_CHECK_CACHE_ONLY
            | CERT_CHAIN_DISABLE_AUTH_ROOT_AUTO_UPDATE;
        let got = GOT.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert_eq!(
            got,
            [[0x10, 0x20, 0x30, 0x40, 0x50, passed as usize, 0x60, 0x70]]
        );
        // The note is once per process: none if the shim ran before.
        assert!(
            lines
                .iter()
                .all(|line| *line == cache_only_note("CertGetCertificateChain")),
            "{lines:?}"
        );
    }

    #[test]
    fn the_chain_search_shim_hands_the_host_cache_only_flags() {
        use windows_sys::Win32::Security::Cryptography::{
            CERT_CHAIN_FIND_BY_ISSUER, CERT_CHAIN_FIND_BY_ISSUER_CACHE_ONLY_URL_FLAG,
            CERT_CHAIN_FIND_BY_ISSUER_COMPARE_KEY_FLAG,
        };
        static GOT: Mutex<Vec<[usize; 6]>> = Mutex::new(Vec::new());
        extern "system" fn host(
            store: Handle,
            encoding: u32,
            find_flags: u32,
            find_type: u32,
            find_para: *const c_void,
            previous: *const c_void,
        ) -> *const c_void {
            GOT.lock().unwrap_or_else(|e| e.into_inner()).push([
                store as usize,
                encoding as usize,
                find_flags as usize,
                find_type as usize,
                find_para as usize,
                previous as usize,
            ]);
            marker(0x99)
        }
        let asked = CERT_CHAIN_FIND_BY_ISSUER_COMPARE_KEY_FLAG;
        let lines = logged(|| {
            let found = find_chain(
                host,
                marker(0x10),
                0x0001_0001,
                asked,
                CERT_CHAIN_FIND_BY_ISSUER,
                marker(0x20),
                marker(0x30),
            );
            assert_eq!(found as usize, 0x99);
        });
        let passed = asked | CERT_CHAIN_FIND_BY_ISSUER_CACHE_ONLY_URL_FLAG;
        let got = GOT.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert_eq!(
            got,
            [[
                0x10,
                0x0001_0001,
                passed as usize,
                CERT_CHAIN_FIND_BY_ISSUER as usize,
                0x20,
                0x30
            ]]
        );
        // The note is once per process: none if the shim ran before.
        assert!(
            lines
                .iter()
                .all(|line| *line == cache_only_note("CertFindChainInStore")),
            "{lines:?}"
        );
    }

    #[test]
    fn the_revocation_shim_hands_the_host_cache_only_flags() {
        use windows_sys::Win32::Security::Cryptography::{
            CERT_VERIFY_CACHE_ONLY_BASED_REVOCATION, CERT_VERIFY_REV_CHAIN_FLAG,
            CERT_VERIFY_REV_SERVER_OCSP_WIRE_ONLY_FLAG,
        };
        static GOT: Mutex<Vec<[usize; 7]>> = Mutex::new(Vec::new());
        extern "system" fn host(
            encoding: u32,
            kind: u32,
            count: u32,
            contexts: *const *const c_void,
            flags: u32,
            para: *const c_void,
            status: *mut c_void,
        ) -> i32 {
            GOT.lock().unwrap_or_else(|e| e.into_inner()).push([
                encoding as usize,
                kind as usize,
                count as usize,
                contexts as usize,
                flags as usize,
                para as usize,
                status as usize,
            ]);
            7
        }
        let asked = CERT_VERIFY_REV_CHAIN_FLAG | CERT_VERIFY_REV_SERVER_OCSP_WIRE_ONLY_FLAG;
        let lines = logged(|| {
            let result = verify_revocation(
                host,
                0x0001_0001,
                1,
                2,
                marker(0x10).cast(),
                asked,
                marker(0x20),
                marker(0x30),
            );
            assert_eq!(result, 7);
        });
        let passed = CERT_VERIFY_REV_CHAIN_FLAG | CERT_VERIFY_CACHE_ONLY_BASED_REVOCATION;
        let got = GOT.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert_eq!(
            got,
            [[0x0001_0001, 1, 2, 0x10, passed as usize, 0x20, 0x30]]
        );
        // The note is once per process: none if the shim ran before.
        assert!(
            lines
                .iter()
                .all(|line| *line == cache_only_note("CertVerifyRevocation")),
            "{lines:?}"
        );
    }

    #[test]
    fn ldap_certificate_stores_are_refused() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        use windows_sys::Win32::Foundation::ERROR_BAD_NET_RESP;
        use windows_sys::Win32::Security::Cryptography::{
            CERT_STORE_PROV_LDAP_W, CERT_STORE_READONLY_FLAG,
        };
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        extern "system" fn host(
            _: *const c_char,
            _: u32,
            _: usize,
            _: u32,
            _: *const c_void,
        ) -> Handle {
            CALLS.fetch_add(1, Ordering::Relaxed);
            marker(0x99)
        }
        let url = utf16("ldap://Directory.example.invalid:389/CN=ca?cACertificate");
        let lines = logged(|| {
            for provider in [
                CERT_STORE_PROV_LDAP_W.cast(),
                c"Ldap".as_ptr(),
                c"LDAP".as_ptr(),
                c"ldap".as_ptr(),
                // crypt32 reads "#<number>" as the number (atol after the '#').
                c"#16".as_ptr(),
                c"#016".as_ptr(),
                c"#0016".as_ptr(),
                c"#+16".as_ptr(),
                c"# \t16".as_ptr(),
                c"#16x".as_ptr(),
            ] {
                let store = open_store(
                    host,
                    provider,
                    0,
                    0,
                    CERT_STORE_READONLY_FLAG,
                    url.as_ptr().cast(),
                );
                let name = if (provider as usize) < 0x1_0000 {
                    format!("#{} (a number)", provider as usize)
                } else {
                    // SAFETY: a C string literal above.
                    format!("{:?}", unsafe { CStr::from_ptr(provider) })
                };
                assert!(store.is_null(), "provider {name}");
                // SAFETY: no pointers.
                assert_eq!(unsafe { GetLastError() }, ERROR_BAD_NET_RESP);
            }
        });
        assert_eq!(
            CALLS.load(Ordering::Relaxed),
            0,
            "the host's CertOpenStore ran"
        );
        assert_eq!(
            lines,
            [info(
                "network: LDAP certificate store blocked",
                "directory.example.invalid"
            )]
        );
    }

    #[test]
    fn other_certificate_stores_pass_to_the_host_untouched() {
        use windows_sys::Win32::Security::Cryptography::{
            CERT_STORE_PROV_MEMORY, CERT_STORE_PROV_SYSTEM_W, sz_CERT_STORE_PROV_SYSTEM_W,
        };
        static GOT: Mutex<Vec<[usize; 5]>> = Mutex::new(Vec::new());
        extern "system" fn host(
            provider: *const c_char,
            encoding: u32,
            legacy_provider: usize,
            flags: u32,
            para: *const c_void,
        ) -> Handle {
            GOT.lock().unwrap_or_else(|e| e.into_inner()).push([
                provider as usize,
                encoding as usize,
                legacy_provider,
                flags as usize,
                para as usize,
            ]);
            marker(0x99)
        }
        let providers: [*const c_char; 9] = [
            CERT_STORE_PROV_MEMORY.cast(),
            CERT_STORE_PROV_SYSTEM_W.cast(),
            sz_CERT_STORE_PROV_SYSTEM_W.cast(),
            c"Ldapx".as_ptr(),
            // Numbers that are not the LDAP provider, as crypt32 reads them.
            c"#99".as_ptr(),
            c"#2".as_ptr(),
            c"#0x10".as_ptr(),
            c"#-16".as_ptr(),
            c"#4294967312".as_ptr(),
        ];
        for provider in providers {
            let store = open_store(host, provider, 0x0001_0001, 0x10, 0x2_0000, marker(0x20));
            assert_eq!(store as usize, 0x99);
        }
        let got = GOT.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert_eq!(
            got,
            providers.map(|p| [p as usize, 0x0001_0001, 0x10, 0x2_0000, 0x20])
        );
    }

    #[test]
    fn blocked_destinations_past_the_cap_are_counted_not_listed() {
        let listed = Mutex::new(Listed::default());
        let lines = logged(|| {
            for i in 0..LISTED_MAX + 10 {
                note_in(&listed, "connect blocked", format!("h{i}.example.invalid"));
            }
            // Listed already: nothing. Past the cap: counted (11), not logged.
            note_in(&listed, "connect blocked", "h0.example.invalid".into());
            note_in(&listed, "connect blocked", "h300.example.invalid".into());
        });
        assert_eq!(
            lines.len(),
            LISTED_MAX + 2,
            "{:#?}",
            &lines[LISTED_MAX - 1..]
        );
        assert_eq!(
            lines[LISTED_MAX - 1],
            info(
                "network: connect blocked",
                &format!("h{}.example.invalid", LISTED_MAX - 1)
            )
        );
        let unlisted = |calls: u64| {
            info(
                &format!(
                    "network: destinations past the first {LISTED_MAX} are not listed; \
                     blocked calls to them so far: {calls}"
                ),
                "",
            )
        };
        assert_eq!(lines[LISTED_MAX..], [unlisted(1), unlisted(10)]);
    }

    #[test]
    fn certificate_shims_are_what_the_title_gets_by_import_and_by_name() {
        use leonida_loader::{ImportResolver, Provenance, Resolution};
        use leonida_pe::ImportSymbol;
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleA;

        let shims: [(&str, usize); 4] = [
            ("CertOpenStore", CertOpenStore as *const () as usize),
            (
                "CertGetCertificateChain",
                CertGetCertificateChain as *const () as usize,
            ),
            (
                "CertFindChainInStore",
                CertFindChainInStore as *const () as usize,
            ),
            (
                "CertVerifyRevocation",
                CertVerifyRevocation as *const () as usize,
            ),
        ];
        let resolver = crate::HleResolver::default();
        // The host's crypt32, as a title that looks a function up in it gets it.
        assert!(crate::host::function("crypt32.dll", "CertOpenStore").is_some());
        // SAFETY: a NUL-terminated name.
        let crypt32 = unsafe { GetModuleHandleA(c"crypt32.dll".as_ptr().cast()) };
        assert!(!crypt32.is_null());
        for (name, ours) in shims {
            let import = ImportSymbol::Name {
                hint: 0,
                name: name.into(),
            };
            assert_eq!(
                resolver.resolve("CRYPT32.dll", &import),
                Resolution::Found {
                    address: ours,
                    provenance: Provenance::Hle
                },
                "import of crypt32.dll!{name}"
            );
            let symbol = std::ffi::CString::new(name).unwrap();
            let found =
                crate::modules::kernel::GetProcAddress(crypt32.cast(), symbol.as_ptr().cast());
            assert_eq!(found as usize, ours, "GetProcAddress(crypt32.dll, {name})");
        }
    }

    /// cryptnet is outside the host policy: a title can neither load it nor
    /// import from it, so its URL fetches never run.
    #[test]
    fn cryptnet_stays_refused() {
        use leonida_loader::{ImportResolver, Resolution};
        use leonida_pe::ImportSymbol;

        for dll in [c"cryptnet.dll", c"CRYPTNET"] {
            let name = dll.as_ptr().cast();
            assert!(
                crate::modules::kernel::LoadLibraryA(name).is_null(),
                "LoadLibraryA({dll:?})"
            );
            assert!(
                crate::modules::kernel::GetModuleHandleA(name).is_null(),
                "GetModuleHandleA({dll:?})"
            );
        }
        let resolver = crate::HleResolver::default();
        for name in ["CryptRetrieveObjectByUrlA", "CryptRetrieveObjectByUrlW"] {
            let import = ImportSymbol::Name {
                hint: 0,
                name: name.into(),
            };
            assert_eq!(
                resolver.resolve("CRYPTNET.dll", &import),
                Resolution::Missing,
                "import of cryptnet.dll!{name}"
            );
            // No override answers for cryptnet. A cryptnet handle a title got
            // around our loader (ntdll's `LdrLoadDll`, say) would still reach
            // the real functions: `GetProcAddress` falls through to the host
            // for it. That gap is older and wider than cryptnet.
            assert_eq!(
                crate::registry::lookup("cryptnet.dll", name),
                None,
                "GetProcAddress(cryptnet.dll, {name})"
            );
        }
    }
}
