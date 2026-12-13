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
//! * Players share their logs, and this PC's name and addresses are
//!   private: its own name (the title looks it up) and names under it show
//!   as `(this PC's name)`, its own addresses as `(this PC's address)`, other
//!   addresses in its IPv6 networks as `(this PC's network)`, link-local
//!   addresses (an IPv6 one can carry the network card's hardware address) as
//!   `(link-local address)`, and private network addresses as
//!   `(local network address)` (`hidden_address`). If this PC's names
//!   cannot be read, host names show as `(name not checked)`; until its
//!   adapters are read, global IPv6 and public IPv4 addresses show as
//!   `(address not checked)`. The title's debug output, logged by `kernel`,
//!   is scrubbed the same way, and of hardware addresses too (`scrub`). The
//!   blocks stay as they are.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]
#![allow(clippy::too_many_arguments)]

use std::borrow::Cow;
use std::collections::HashSet;
use std::ffi::{CStr, c_char, c_void};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock};

use windows_sys::Win32::Foundation::{
    ERROR_BAD_NET_RESP, ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, ERROR_SUCCESS, GetLastError,
    SetLastError,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_INCLUDE_ALL_INTERFACES, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
    GAA_FLAG_SKIP_FRIENDLY_NAME, GAA_FLAG_SKIP_MULTICAST, ICMP_ECHO_REPLY, ICMPV6_ECHO_REPLY_LH,
    IP_ADAPTER_ADDRESSES_LH, IP_DEST_NET_UNREACHABLE,
};
use windows_sys::Win32::Networking::WinSock::AF_UNSPEC;
use windows_sys::Win32::Security::Cryptography::{
    CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL, CERT_CHAIN_DISABLE_AUTH_ROOT_AUTO_UPDATE,
    CERT_CHAIN_FIND_BY_ISSUER_CACHE_ONLY_URL_FLAG, CERT_CHAIN_REVOCATION_CHECK_CACHE_ONLY,
    CERT_LDAP_STORE_OPENED_FLAG, CERT_STORE_PROV_LDAP_W, CERT_VERIFY_CACHE_ONLY_BASED_REVOCATION,
    CERT_VERIFY_REV_SERVER_OCSP_WIRE_ONLY_FLAG, sz_CERT_STORE_PROV_LDAP_W,
};
use windows_sys::Win32::System::SystemInformation::{
    COMPUTER_NAME_FORMAT, ComputerNameDnsFullyQualified, ComputerNameDnsHostname,
    ComputerNameNetBIOS, ComputerNamePhysicalDnsFullyQualified, ComputerNamePhysicalDnsHostname,
    ComputerNamePhysicalNetBIOS, GetComputerNameExW,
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
/// shows it. The destination is a host ([`host_of`], [`shown`]): never a
/// port, path, query or payload, and never this PC's own name or address
/// ([`shareable_among`]). Tests that reach it take
/// [`crate::tracing_test_lock`].
fn once(what: &'static str, destination: String) {
    note_in(listed(), what, destination);
}

/// [`once`] for a kind of request worded by our code (`any`, `WPAD/PAC`, an
/// access type): never a name ([`Destination::Kind`]).
fn once_kind(what: &'static str, kind: String) {
    note_kind_in(listed(), what, kind);
}

/// The destinations the log has listed, for the whole process.
fn listed() -> &'static Mutex<Listed> {
    static LISTED: LazyLock<Mutex<Listed>> = LazyLock::new(Default::default);
    &LISTED
}

/// What a blocked call's log line names.
enum Destination {
    /// A host or an address the title gave: [`shareable_among`] judges it.
    Host(String),
    /// A kind of request, worded by our code: never a name, shown as it is.
    Kind(String),
}

/// `destination` as a log line shows it, with what this PC goes by given.
fn shown_as(destination: Destination, own: &Own) -> String {
    match destination {
        Destination::Host(host) => shareable_among(host, own),
        Destination::Kind(kind) => kind,
    }
}

/// What a log line shows for this PC's own name, for one of its own
/// addresses, for a link-local address, for an address in this PC's own IPv6
/// network, and for a local network's address. Players share their logs, and
/// these are private: a PC's name often holds its owner's, its addresses and
/// its IPv6 network (the prefix the ISP gave the line) place it, and an IPv6
/// link-local address can carry the network card's hardware address. The
/// title looks its own name up.
const OWN_NAME: &str = "(this PC's name)";
const OWN_ADDRESS: &str = "(this PC's address)";
const LINK_LOCAL: &str = "(link-local address)";
const OWN_NETWORK: &str = "(this PC's network)";
const LOCAL_NETWORK: &str = "(local network address)";
/// What a log line shows for a host name while this PC's names could not
/// be read ([`names_in`]).
const NOT_CHECKED: &str = "(name not checked)";
/// What the title's debug output shows for one of this PC's hardware
/// addresses ([`scrub`]).
const OWN_HARDWARE: &str = "(this PC's hardware address)";
/// What it shows for any other hardware address ([`hardware_at`]).
const HARDWARE: &str = "(hardware address)";
/// What a log line shows for a global IPv6 or public IPv4 address while
/// this PC's adapters are not read ([`hidden_address`]).
const NOT_CHECKED_ADDRESS: &str = "(address not checked)";

/// `destination` as a log line may show it: [`OWN_NAME`] for this PC's own
/// name or a name under its host name ([`own_name`]), in any case, with or
/// without one trailing dot; an address as [`hidden_address`] shows it, with
/// a zone or without, one with leading zeros as [`dotted_quad_hidden`]
/// does. [`note_in`] runs every destination through it before
/// the de-duplication, so no log site can leave it out and every spelling of
/// the name is one destination. While no name of this PC could be read, a
/// host name shows as [`NOT_CHECKED`] ([`host_like`]).
fn shareable_among(destination: String, own: &Own) -> String {
    let host = without_port(&destination);
    let bare = host.strip_suffix('.').unwrap_or(host);
    let address = bare.trim_start_matches('[').trim_end_matches(']');
    let address = address.split_once('%').map_or(address, |(ip, _zone)| ip);
    let hidden = match address.parse::<IpAddr>() {
        Ok(ip) => hidden_address(ip, own),
        // Leading zeros make no address to the parser, one to Windows.
        Err(_) => dotted_quad_hidden(address, own).or_else(|| {
            if own.names.is_empty() {
                host_like(bare).then_some(NOT_CHECKED)
            } else {
                own_name(bare, own).then_some(OWN_NAME)
            }
        }),
    };
    match hidden {
        Some(shown) => shown.into(),
        None if host.len() == destination.len() => destination,
        None => host.to_owned(),
    }
}

/// `destination` without a port: `host:port`, `a.b.c.d:port`,
/// `[address]:port` and `[address]` give the host or address. A destination
/// never carries one ([`note_in`] asserts it in debug builds); in a release
/// build one that does is judged, and shown, without it. Anything else is as
/// given: a bare IPv6 address has more than one ':'.
fn without_port(destination: &str) -> &str {
    if let Some(bracketed) = destination.strip_prefix('[')
        && let Some((inside, after)) = bracketed.split_once(']')
        && (after.is_empty() || after.strip_prefix(':').is_some_and(digits))
    {
        return inside;
    }
    match destination.split_once(':') {
        Some((host, port)) if !port.contains(':') && digits(port) => host,
        _ => destination,
    }
}

/// A name whose first label is of a host name's characters: what a bare
/// computer name looks like, and how its dotted forms start.
fn host_like(name: &str) -> bool {
    let first = name.split('.').next().unwrap_or_default();
    !first.is_empty()
        && first
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
}

/// What a log line shows instead of `ip`, if it must not show it, the first
/// that holds: [`OWN_ADDRESS`] for this PC's own; [`LINK_LOCAL`] for a
/// link-local one (IPv6 fe80::/10, IPv4 169.254.0.0/16); [`OWN_NETWORK`] for
/// one whose first 64 bits are those of one of this PC's own IPv6 addresses
/// (a temporary address made later, the home router's); [`LOCAL_NETWORK`]
/// for one on a local network (10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16,
/// carrier-grade NAT 100.64.0.0/10, fc00::/7, the old site-local fec0::/10);
/// [`NOT_CHECKED_ADDRESS`] for a global IPv6 address while this PC's
/// adapters are not read, as its own are not known then, and for a public
/// IPv4 one then (a PC without NAT holds one). An IPv4-mapped address counts
/// as its IPv4 one. Loopback and the rest are shown.
fn hidden_address(ip: IpAddr, own: &Own) -> Option<&'static str> {
    let ip = ip.to_canonical();
    if own.addresses.contains(&ip) {
        return Some(OWN_ADDRESS);
    }
    match ip {
        IpAddr::V4(ip) if ip.is_link_local() => Some(LINK_LOCAL),
        IpAddr::V4(ip) if ip.is_private() || carrier_grade_nat(ip) => Some(LOCAL_NETWORK),
        // Public, while this PC's own are not known (a PC without NAT holds
        // one; others' are hidden too until then).
        IpAddr::V4(ip)
            if !own.adapters_read
                && !(ip.is_loopback()
                    || ip.is_unspecified()
                    || ip.is_broadcast()
                    || ip.is_multicast()) =>
        {
            Some(NOT_CHECKED_ADDRESS)
        }
        IpAddr::V6(ip) if ip.is_unicast_link_local() => Some(LINK_LOCAL),
        IpAddr::V6(ip) if own.in_network(ip) => Some(OWN_NETWORK),
        IpAddr::V6(ip) if ip.is_unique_local() || site_local(ip) => Some(LOCAL_NETWORK),
        // Global unicast (2000::/3), while this PC's own are not known.
        IpAddr::V6(ip) if !own.adapters_read && ip.segments()[0] & 0xe000 == 0x2000 => {
            Some(NOT_CHECKED_ADDRESS)
        }
        _ => None,
    }
}

/// 100.64.0.0/10, shared by a provider's subscribers behind its NAT.
fn carrier_grade_nat(ip: std::net::Ipv4Addr) -> bool {
    let [first, second, ..] = ip.octets();
    first == 100 && (64..128).contains(&second)
}

/// fec0::/10, IPv6's old site-local addresses: a local network's.
fn site_local(ip: std::net::Ipv6Addr) -> bool {
    ip.segments()[0] & 0xffc0 == 0xfec0
}

/// `name` (without a trailing dot) is this PC's, or a name under its host
/// name (`<host>.lan`, `<host>.home.arpa`, `<host>.<any domain>`): its first
/// label is one of this PC's host names, in any case.
fn own_name(name: &str, own: &Own) -> bool {
    let name = name.to_lowercase();
    let first = name.split('.').next().unwrap_or_default();
    own.names.iter().any(|own| own == first)
}

/// `text` without this PC's names or addresses, for the title's debug
/// output, which is logged and kept for crash reports: each of the names in
/// any case, as a whole word, shows as [`OWN_NAME`]; each of its hardware
/// addresses, as a whole word in any written form, as [`OWN_HARDWARE`]; a
/// run of an address's characters with an address in it that
/// [`hidden_address`] hides (any IPv6 form, an IPv4-mapped one too, glued
/// to others or to more digits), as [`run_hidden`] shows it. Everything else
/// stays as it is.
pub(crate) fn scrub(text: &str) -> Cow<'_, str> {
    scrub_among(text, &own())
}

/// [`scrub`] with what this PC goes by given (made up in tests).
fn scrub_among<'a>(text: &'a str, own: &Own) -> Cow<'a, str> {
    let mut scrubbed = String::new();
    // `text[..kept]` is in `scrubbed` already, as it is or hidden.
    let mut kept = 0;
    // Where the last run of an address's characters met ends, and what of
    // it is hidden: where in `text`, and what shows instead.
    let mut run_end = 0;
    let mut run = None;
    for (at, c) in text.char_indices() {
        if at >= run_end && address_char(c) {
            run_end = at + run_len(&text[at..]);
            run = run_hidden(&text[at..run_end], own)
                .map(|(span, shown)| (at + span.start..at + span.end, shown));
        }
        let rest = &text[at..];
        let before = text[..at].chars().next_back();
        let found = match &run {
            Some((span, shown)) if span.start == at => Some((span.clone(), shown.as_slice())),
            // Names and hardware addresses are whole words.
            _ if before.is_some_and(char::is_alphanumeric) => None,
            _ => {
                let name = name_at(rest, own.names).map(|len| (len, &[OWN_NAME][..]));
                let mine = || name_at(rest, own.hardware).map(|len| (len, &[OWN_HARDWARE][..]));
                let any = || hardware_at(rest, before).map(|len| (len, &[HARDWARE][..]));
                let word = name.or_else(mine).or_else(any);
                word.map(|(len, shown)| (at..at + len, shown))
            }
        };
        if let Some((span, shown)) = found
            && span.end > kept
        {
            scrubbed.push_str(&text[kept..kept.max(span.start)]);
            scrubbed.extend(shown.iter().copied());
            kept = span.end;
        }
    }
    if kept == 0 {
        return Cow::Borrowed(text);
    }
    scrubbed.push_str(&text[kept..]);
    Cow::Owned(scrubbed)
}

/// The most characters an address takes as text: an IPv6 address with an
/// IPv4 one in it. No scan for one looks further from where it starts, so
/// [`scrub`] stays linear in the text; in a longer run of an address's
/// characters, the longest IPv6 address is taken ([`v6_at`]), and the rest
/// of the run is hidden with it ([`run_hidden`]).
const ADDRESS_MAX: usize = 45;

// The bytes the address scans looked at on this thread, and those handed to
// the parser, in tests only: they check that `scrub` stays linear by
// counting, not by timing.
#[cfg(test)]
thread_local! {
    static SCANNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts `bytes` looked at by an address scan or handed to the parser;
/// nothing outside tests.
#[cfg_attr(not(test), allow(unused_variables))]
fn scanned(bytes: usize) {
    #[cfg(test)]
    SCANNED.with(|scanned| scanned.set(scanned.get() + bytes));
}

/// One of an address's characters: a hex digit, '.', ':', or the '%' of a
/// zone.
fn address_char(c: char) -> bool {
    c.is_ascii_hexdigit() || matches!(c, '.' | ':' | '%')
}

/// The length of the run of an address's characters ([`address_char`])
/// that starts `rest`, with the characters of a zone after a '%' (`%12`,
/// `%eth0`, `%en-1`).
fn run_len(rest: &str) -> usize {
    let bytes = rest.as_bytes();
    let zone = |b: &&u8| b.is_ascii_alphanumeric() || **b == b'-' || **b == b'_';
    let mut len = 0;
    loop {
        match bytes.get(len) {
            Some(b'%') => len += 1 + bytes[len + 1..].iter().take_while(zone).count(),
            Some(&b) if address_char(char::from(b)) => len += 1,
            _ => break,
        }
    }
    scanned(len);
    len
}

/// What of `run` ([`run_len`]) is hidden, if an address that
/// [`hidden_address`] hides starts anywhere in it, after a digit or a dot
/// too: from the first such address, with the hex digits glued before it,
/// to the end of the run, so nothing glued to it shows (more groups, a
/// zone, digits, another address). Only the '.', ':' and '%' that end the
/// run stay, and a port after an IPv4 address (`:443`, `.3074`). What shows
/// instead: the labels of the hidden addresses met from left to right, each
/// starting where the one before ends or after, not twice in a row.
fn run_hidden(run: &str, own: &Own) -> Option<(std::ops::Range<usize>, Vec<&'static str>)> {
    let mut first = None;
    // Where the hidden addresses end at the latest, the IPv4 ones too.
    let (mut end, mut v4_end) = (0, 0);
    let mut shown = Vec::new();
    // Where the next label's address may start.
    let mut next = 0;
    for at in 0..run.len() {
        let rest = &run[at..];
        let found = v6_hidden_at(rest, own)
            .map(|(len, label)| (len, label, false))
            .or_else(|| v4_hidden_at(rest, own).map(|(len, label)| (len, label, true)));
        let Some((len, label, v4)) = found else {
            continue;
        };
        first.get_or_insert(at);
        end = end.max(at + len);
        if v4 {
            v4_end = v4_end.max(at + len);
        }
        if at >= next {
            if shown.last() != Some(&label) {
                shown.push(label);
            }
            next = at + len;
        }
    }
    let mut start = first?;
    let bytes = run.as_bytes();
    while start > 0 && bytes[start - 1].is_ascii_hexdigit() {
        start -= 1;
    }
    let tail = run[end..].trim_end_matches(['.', ':', '%']);
    let port = v4_end == end
        && tail.starts_with(['.', ':'])
        && (2..=6).contains(&tail.len())
        && tail[1..].bytes().all(|b| b.is_ascii_digit());
    let stop = if port { end } else { end + tail.len() };
    Some((start..stop, shown))
}

/// The longest IPv6 address that starts `rest` ([`v6_at`]), if
/// [`hidden_address`] hides it: its length, and what shows instead.
fn v6_hidden_at(rest: &str, own: &Own) -> Option<(usize, &'static str)> {
    if !(rest.starts_with(|c: char| c.is_ascii_hexdigit()) || rest.starts_with("::")) {
        return None;
    }
    let (len, ip) = v6_at(rest)?;
    Some((len, hidden_address(IpAddr::V6(ip), own)?))
}

/// An IPv4 address that starts `rest` and that is hidden
/// ([`dotted_quad_hidden`]): its length, and what shows instead. Its fourth
/// part is one to four of the digits there, the most that make one that is
/// hidden, so digits glued after it (a port, another number) let no local
/// address or this PC's own through (`192.168.1.253074`). 19 bytes are
/// looked at at most (four octal parts of four characters), and four ends
/// of them read.
fn v4_hidden_at(rest: &str, own: &Own) -> Option<(usize, &'static str)> {
    if !rest.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let run = rest
        .bytes()
        .take(19)
        .take_while(|&b| b.is_ascii_digit() || b == b'.')
        .count();
    scanned(run);
    let fourth = rest[..run].match_indices('.').nth(2)?.0 + 1;
    let digits = rest[fourth..run]
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count();
    (1..=digits.min(4)).rev().find_map(|len| {
        let end = fourth + len;
        scanned(end);
        Some((end, dotted_quad_hidden(&rest[..end], own)?))
    })
}

/// What shows instead of `text`, if it is four numbers with dots between
/// them and must not show: it is read as an IPv4 address twice, as decimal
/// numbers and as Windows' `inet_addr` reads it, a number with a leading 0
/// in octal (`010` is 8, `0300` is 192; an 8 or a 9, or more than 255
/// (`0400`), makes no octal reading), and hidden if either reading is
/// ([`hidden_address`]), with a known range's label before "(address not
/// checked)". A number has one to three digits, four with a leading 0 (up
/// to `0377`). The parser takes no leading zeros (`192.168.001.005`),
/// Windows does.
fn dotted_quad_hidden(text: &str, own: &Own) -> Option<&'static str> {
    let mut readings = [Some([0u8; 4]); 2];
    let mut parts = 0;
    for part in text.split('.') {
        let octal = part.len() > 1 && part.starts_with('0');
        let longest = if octal { 4 } else { 3 };
        if parts == 4
            || !(1..=longest).contains(&part.len())
            || !part.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        for (reading, radix) in readings.iter_mut().zip([10, if octal { 8 } else { 10 }]) {
            let value = u8::from_str_radix(part, radix).ok();
            *reading = reading.zip(value).map(|(mut octets, value)| {
                octets[parts] = value;
                octets
            });
        }
        parts += 1;
    }
    if parts < 4 {
        return None;
    }
    readings
        .into_iter()
        .flatten()
        .filter_map(|octets| hidden_address(IpAddr::from(octets), own))
        .min_by_key(|&shown| shown == NOT_CHECKED_ADDRESS)
}

/// A hardware address that starts `rest` (after `before`) as a whole word,
/// in one of [`hardware_forms`]' ways, in any case: its length. Only one
/// that stands alone: six groups in a longer run of them (a memory dump) are
/// no hardware address.
fn hardware_at(rest: &str, before: Option<char>) -> Option<usize> {
    let bytes = rest.as_bytes();
    let hex = |i: usize| bytes.get(i).is_some_and(u8::is_ascii_hexdigit);
    let grouped = |separator: u8, group: usize, groups: usize| {
        let len = groups * (group + 1) - 1;
        let fits = (0..len).all(|i| {
            if (i + 1) % (group + 1) == 0 {
                bytes.get(i) == Some(&separator)
            } else {
                hex(i)
            }
        });
        let alone = before != Some(char::from(separator))
            && !(bytes.get(len) == Some(&separator) && hex(len + 1));
        (fits && alone).then_some(len)
    };
    let len = grouped(b'-', 2, 6)
        .or_else(|| grouped(b':', 2, 6))
        .or_else(|| grouped(b'.', 4, 3))
        .or_else(|| (0..12).all(hex).then_some(12))?;
    (!rest[len..].starts_with(char::is_alphanumeric)).then_some(len)
}

/// The longest IPv6 address that starts `text`, whatever follows it (a port,
/// a dot, a dump): its length and value. One pass finds how far one can
/// reach under the address grammar (eight ':' at most, one "::", none after
/// the IPv4 part, three '.', four characters in a group, [`ADDRESS_MAX`] in
/// all). Then two ends at most go to the parser: the one with an IPv4 part,
/// taken whole as an IPv4 address alone is (the digits and three dots after
/// the last ':'), and else the longest one without, before any '.', that
/// has an address's groups: eight, or seven at most and "::". That one
/// parses.
fn v6_at(text: &str) -> Option<(usize, std::net::Ipv6Addr)> {
    const NONE: usize = usize::MAX;
    let (mut colons, mut dots, mut group, mut previous) = (0, 0, 0, 0u8);
    // Where the second ':' of "::" is, the first '.', and the byte after the
    // last ':'.
    let (mut double, mut dot, mut last) = (NONE, NONE, 0);
    let reach = text
        .bytes()
        .take(ADDRESS_MAX)
        .enumerate()
        .take_while(|&(at, b)| {
            let more = match b {
                b':' if colons < 8 && dot == NONE && !(previous == b':' && double != NONE) => {
                    if previous == b':' {
                        double = at;
                    }
                    colons += 1;
                    group = 0;
                    last = at + 1;
                    true
                }
                b'.' if dots < 3 => {
                    dot = dot.min(at);
                    dots += 1;
                    group = 0;
                    true
                }
                _ => {
                    group += 1;
                    group <= 4 && b.is_ascii_hexdigit()
                }
            };
            previous = b;
            more
        })
        .count();
    scanned(reach);
    let bytes = text.as_bytes();
    let ipv4 = bytes[last..reach]
        .iter()
        .take_while(|&&b| b.is_ascii_digit() || b == b'.')
        .count();
    let ipv4_part = &bytes[last..last + ipv4];
    // After six groups, or "::".
    if (double != NONE || colons == 6)
        && ipv4_part.iter().filter(|&&b| b == b'.').count() == 3
        && ipv4_part.last().is_some_and(u8::is_ascii_digit)
    {
        let end = last + ipv4;
        scanned(end);
        if let Ok(ip) = text[..end].parse() {
            return Some((end, ip));
        }
    }
    // Every ':' is before the first '.'. A "::" stands for one group at
    // least, and leaves a field empty at the start or the end too.
    let plain = dot.min(reach);
    for end in (2..=plain).rev() {
        if end < plain && bytes[end] == b':' {
            colons -= 1;
        }
        let groups = if double < end {
            colons - usize::from(double == 1) - usize::from(end == double + 1) <= 7
        } else {
            colons == 7
        };
        let ends = bytes[end - 1].is_ascii_hexdigit() || bytes[end - 2..end] == *b"::";
        if groups && ends {
            scanned(end);
            if let Ok(ip) = text[..end].parse() {
                return Some((end, ip));
            }
        }
    }
    None
}

/// The length of the longest of `names` (lower-case: names, or hardware
/// addresses as written) that starts `rest` in any case and ends a word
/// there.
fn name_at(rest: &str, names: &[String]) -> Option<usize> {
    names
        .iter()
        .filter_map(|name| folded_prefix(rest, name))
        .filter(|&len| !rest[len..].starts_with(char::is_alphanumeric))
        .max()
}

/// How much of `text` spells `lower` (lower-case) in any case, if it starts
/// with it.
fn folded_prefix(text: &str, lower: &str) -> Option<usize> {
    let mut want = lower.chars().peekable();
    for (i, c) in text.char_indices() {
        if want.peek().is_none() {
            return Some(i);
        }
        for l in c.to_lowercase() {
            if want.next() != Some(l) {
                return None;
            }
        }
    }
    want.peek().is_none().then_some(text.len())
}

/// This PC's names, every form ([`own_forms`]), read on the calling thread
/// ([`own_names`]).
static NAMES: OnceLock<Vec<String>> = OnceLock::new();
/// How many times [`NAMES`] was read.
static NAME_READS: AtomicU8 = AtomicU8::new(0);
/// This PC's adapters, read on a thread of their own ([`read_own_early`]).
static ADAPTERS: OnceLock<Adapters> = OnceLock::new();
/// How many reads of [`ADAPTERS`] failed.
static ADAPTER_FAILURES: AtomicU8 = AtomicU8::new(0);
/// Whether [`ADAPTERS`] was read again after a failed read.
static ADAPTERS_AGAIN: AtomicBool = AtomicBool::new(false);

/// What this PC goes by, as far as it is known now ([`own_with`]).
fn own() -> Own<'static> {
    own_with(
        own_names(),
        &ADAPTERS,
        &ADAPTER_FAILURES,
        &ADAPTERS_AGAIN,
        read_adapters,
    )
}

/// [`own_from`]. If the adapters' first read failed, the next call starts
/// one more, with `read`, on a thread of its own: no call waits for it.
fn own_with<'a>(
    names: &'a [String],
    adapters: &'static OnceLock<Adapters>,
    failures: &'static AtomicU8,
    again: &'static AtomicBool,
    read: fn() -> Option<Adapters>,
) -> Own<'a> {
    let own = own_from(names, adapters);
    if !own.adapters_read
        && failures.load(Ordering::Relaxed) == 1
        && !again.swap(true, Ordering::Relaxed)
    {
        let _ = read_early(adapters, failures, read);
    }
    own
}

/// What this PC goes by: `names`, and the adapters in `adapters` once they
/// are read. Never waits: until the adapters are read (on a thread of their
/// own, [`read_own_early`]), this PC's own addresses, networks and hardware
/// addresses are not known, and the ranges still hold ([`hidden_address`]).
fn own_from<'a>(names: &'a [String], adapters: &'a OnceLock<Adapters>) -> Own<'a> {
    let adapters = adapters.get();
    Own {
        names,
        addresses: adapters.map_or(&[], |a| a.addresses.as_slice()),
        hardware: adapters.map_or(&[], |a| a.hardware.as_slice()),
        adapters_read: adapters.is_some(),
    }
}

/// This PC's names ([`names_in`]).
fn own_names() -> &'static [String] {
    names_in(&NAMES, &NAME_READS, read_names)
}

/// The names in `cell`, read by `read` on the calling thread if they are not
/// yet: the read is cheap (0.1 to 0.3 ms in a debug test build on one PC)
/// and loads no library, and no thread waits for another. A read that finds
/// no name failed (Windows always gives a NetBIOS name): that call goes on
/// without names ([`NOT_CHECKED`]), and the next call reads once more. If
/// that finds none either, that is final, and one info line says so, naming
/// nothing. `reads` counts the reads.
fn names_in<'a>(
    cell: &'a OnceLock<Vec<String>>,
    reads: &AtomicU8,
    read: fn() -> Vec<String>,
) -> &'a [String] {
    if let Some(names) = cell.get() {
        return names;
    }
    let names = read();
    let read_before = reads.fetch_add(1, Ordering::Relaxed) > 0;
    if names.is_empty() && !read_before {
        return &[];
    }
    let unread = names.is_empty();
    if cell.set(names).is_ok() && unread {
        tracing::info!(
            "network: this PC's names could not be read; host names are \
             logged as {NOT_CHECKED}, and the title's debug output is not \
             cleared of names"
        );
    }
    cell.get().map_or(&[], Vec::as_slice)
}

/// Reads this PC's names, and starts reading [`ADAPTERS`] on a thread of its
/// own, once, while the title loads: the adapters take milliseconds (6 to
/// 25 ms in debug test builds on one PC: they are many), and no title
/// thread waits for them ([`own_from`]).
fn read_own_early() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = own_names();
        if read_early(&ADAPTERS, &ADAPTER_FAILURES, read_adapters).is_err() {
            // No thread: read them here, while the title loads.
            fill(&ADAPTERS, &ADAPTER_FAILURES, read_adapters);
        }
    });
}

/// [`fill`] on a thread of its own (made up in tests).
fn read_early(
    cell: &'static OnceLock<Adapters>,
    failures: &'static AtomicU8,
    read: fn() -> Option<Adapters>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("leonida net: this PC's adapters".into())
        .spawn(move || fill(cell, failures, read))
}

/// Fills `cell` with what `read` gives. Read first, then set: the cell holds
/// only a finished read, and title threads only look ([`own_from`]), so none
/// waits for it. `failures` counts the failed reads; the second is final and
/// said once, naming nothing.
fn fill(cell: &OnceLock<Adapters>, failures: &AtomicU8, read: fn() -> Option<Adapters>) {
    match read() {
        Some(adapters) => {
            let _ = cell.set(adapters);
        }
        None if failures.fetch_add(1, Ordering::Relaxed) == 1 => tracing::info!(
            "network: this PC's adapters could not be read; global IPv6 and \
             public IPv4 addresses are logged as {NOT_CHECKED_ADDRESS}"
        ),
        None => {}
    }
}

/// What this PC goes by, as far as it is known ([`own`]).
#[derive(Clone, Copy, Default)]
struct Own<'a> {
    /// Every form of its name ([`own_forms`]).
    names: &'a [String],
    /// The unicast addresses on its adapters, an IPv4-mapped one as IPv4.
    /// Loopback is left out: no secret, and never blocked.
    addresses: &'a [IpAddr],
    /// Every written form of its adapters' hardware addresses
    /// ([`hardware_forms`]).
    hardware: &'a [String],
    /// Whether its adapters were read: until they are, its global IPv6
    /// addresses are not known ([`hidden_address`]).
    adapters_read: bool,
}

/// This PC's adapters ([`read_adapters`]).
#[derive(Default)]
struct Adapters {
    addresses: Vec<IpAddr>,
    hardware: Vec<String>,
}

impl Own<'_> {
    /// `ip` is in one of this PC's own IPv6 networks: its first 64 bits are
    /// those of one of this PC's own addresses. ([`hidden_address`] asks
    /// after link-local addresses, whose network every link has.)
    fn in_network(&self, ip: std::net::Ipv6Addr) -> bool {
        self.addresses.iter().any(|own| match own {
            IpAddr::V6(own) => own.segments()[..4] == ip.segments()[..4],
            IpAddr::V4(_) => false,
        })
    }
}

/// This PC's NetBIOS, DNS host and fully-qualified DNS names, each also the
/// physical machine's, every form ([`own_forms`]). What Windows cannot give
/// is left out. The caller's last error is kept: a call that logs a line
/// and goes on to the host must find it as it was.
fn read_names() -> Vec<String> {
    // SAFETY: no pointers.
    let last_error = unsafe { GetLastError() };
    let names = [
        ComputerNameNetBIOS,
        ComputerNameDnsHostname,
        ComputerNameDnsFullyQualified,
        ComputerNamePhysicalNetBIOS,
        ComputerNamePhysicalDnsHostname,
        ComputerNamePhysicalDnsFullyQualified,
    ]
    .into_iter()
    .filter_map(computer_name)
    .collect();
    // SAFETY: no pointers.
    unsafe { SetLastError(last_error) };
    own_forms(names)
}

/// This PC's adapters' addresses and hardware addresses; nothing if they
/// could not be read. The caller's last error is kept, as by [`read_names`].
fn read_adapters() -> Option<Adapters> {
    // SAFETY: no pointers.
    let last_error = unsafe { GetLastError() };
    let adapters = adapters();
    // SAFETY: no pointers.
    unsafe { SetLastError(last_error) };
    adapters
}

/// Every way `addresses` (hardware addresses) are written, lower-case (they
/// match in any case): `aa-bb-cc-dd-ee-ff`, `aa:bb:cc:dd:ee:ff`,
/// `aabbccddeeff`, `aabb.ccdd.eeff`.
fn hardware_forms(addresses: &[[u8; 6]]) -> Vec<String> {
    addresses
        .iter()
        .flat_map(|mac| {
            let [a, b, c, d, e, f] = mac.map(|byte| format!("{byte:02x}"));
            [
                format!("{a}-{b}-{c}-{d}-{e}-{f}"),
                format!("{a}:{b}:{c}:{d}:{e}:{f}"),
                format!("{a}{b}{c}{d}{e}{f}"),
                format!("{a}{b}.{c}{d}.{e}{f}"),
            ]
        })
        .collect()
}

/// One form of this PC's name.
fn computer_name(form: COMPUTER_NAME_FORMAT) -> Option<String> {
    let mut len = 0u32;
    // SAFETY: no buffer: asks for the length, NUL included.
    unsafe { GetComputerNameExW(form, std::ptr::null_mut(), &mut len) };
    let mut buf = vec![0u16; len as usize];
    // SAFETY: `buf` holds `len` characters.
    let read = unsafe { GetComputerNameExW(form, buf.as_mut_ptr(), &mut len) } != 0;
    // Once read, `len` leaves the NUL out.
    let name = buf.get(..len as usize).filter(|_| read)?;
    (!name.is_empty()).then(|| String::from_utf16_lossy(name))
}

/// Every form `names` can take in a destination: each name, the host part of
/// a fully-qualified one, and that host with `.local` (multicast DNS);
/// lower-case, without a trailing dot, never empty.
fn own_forms(names: Vec<String>) -> Vec<String> {
    let mut forms: Vec<String> = Vec::new();
    for name in names {
        let name = name.strip_suffix('.').unwrap_or(&name).to_lowercase();
        let host = name.split('.').next().unwrap_or_default().to_owned();
        if host.is_empty() {
            continue;
        }
        let local = format!("{host}.local");
        for form in [name, host, local] {
            if !forms.contains(&form) {
                forms.push(form);
            }
        }
    }
    forms
}

/// The unicast addresses on this PC's adapters, loopback left out, and
/// their hardware addresses; nothing if they could not be read.
fn adapters() -> Option<Adapters> {
    type GetAdaptersAddresses =
        extern "system" fn(u32, u32, *const c_void, *mut IP_ADAPTER_ADDRESSES_LH, *mut u32) -> u32;
    let get = crate::host::function("iphlpapi.dll", "GetAdaptersAddresses")?;
    // SAFETY: iphlpapi exports it with this signature.
    let get = unsafe { std::mem::transmute::<usize, GetAdaptersAddresses>(get) };
    let flags = GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER
        | GAA_FLAG_SKIP_FRIENDLY_NAME
        | GAA_FLAG_INCLUDE_ALL_INTERFACES;
    let mut size = 16 * 1024u32;
    // The list can grow between the call that sizes it and the next.
    for _ in 0..4 {
        // In u64s: the list is 8-byte aligned.
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let list = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        match get(
            u32::from(AF_UNSPEC),
            flags,
            std::ptr::null(),
            list,
            &mut size,
        ) {
            ERROR_SUCCESS => return Some(adapters_in(list)),
            // No adapter at all.
            ERROR_NO_DATA => return Some(Adapters::default()),
            ERROR_BUFFER_OVERFLOW => {}
            _ => break,
        }
    }
    None
}

/// The unicast addresses in a list of adapters `GetAdaptersAddresses` wrote,
/// and the adapters' hardware addresses.
fn adapters_in(list: *const IP_ADAPTER_ADDRESSES_LH) -> Adapters {
    let mut addresses = Vec::new();
    let mut hardware = Vec::new();
    let mut adapter = list;
    // SAFETY (both loops): lists the host wrote, ended by a null `Next`.
    while let Some(a) = unsafe { adapter.as_ref() } {
        let length = a.PhysicalAddressLength as usize;
        if let Ok(mac) = <[u8; 6]>::try_from(a.PhysicalAddress.get(..length).unwrap_or_default())
            && mac != [0; 6]
            && !hardware.contains(&mac)
        {
            hardware.push(mac);
        }
        let mut unicast = a.FirstUnicastAddress.cast_const();
        while let Some(u) = unsafe { unicast.as_ref() } {
            let address = socket_addr(u.Address.lpSockaddr.cast(), u.Address.iSockaddrLength);
            if let Some(ip) = address.map(|a| a.ip().to_canonical())
                && !ip.is_loopback()
                && !addresses.contains(&ip)
            {
                addresses.push(ip);
            }
            unicast = u.Next.cast_const();
        }
        adapter = a.Next.cast_const();
    }
    Adapters {
        addresses,
        hardware: hardware_forms(&hardware),
    }
}

/// [`once`] with the record of what was listed given (a test's own in tests).
fn note_in(listed: &Mutex<Listed>, what: &'static str, destination: String) {
    // With a port, an address would slip past `shareable`. The message never
    // shows the destination: it could be one.
    debug_assert!(
        !destination.contains(':') || destination.parse::<std::net::Ipv6Addr>().is_ok(),
        "a destination is a host or an address, never one with a port"
    );
    let destination = shown_as(Destination::Host(destination), &own());
    record(listed, what, destination);
}

/// [`once_kind`] with the record of what was listed given.
fn note_kind_in(listed: &Mutex<Listed>, what: &'static str, kind: String) {
    record(listed, what, shown_as(Destination::Kind(kind), &own()));
}

/// Logs `destination`, as it shows, for `what` the first time.
fn record(listed: &Mutex<Listed>, what: &'static str, destination: String) {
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
        ipv6_in(inside)?
    } else {
        match host_port.split(':').collect::<Vec<_>>()[..] {
            [host] => host.to_owned(),
            [host, port] if digits(port) => host.to_owned(),
            [_, _] => return None,
            // More than one colon: a bare IPv6 address, which has no port.
            _ => ipv6_in(host_port)?,
        }
    };
    let host = host.strip_suffix('.').unwrap_or(&host);
    let name_like = |c: char| c.is_ascii_alphanumeric() || "-._:".contains(c);
    (!host.is_empty() && host.len() <= 253 && host.chars().all(name_like)).then(|| host.to_owned())
}

/// An IPv6 address without its zone (`%12`, `%25eth0` in a URL). Only a
/// link-local address takes one: the log hides that address anyway
/// ([`shareable_among`]). A zone on another address is not certain.
fn ipv6_in(text: &str) -> Option<String> {
    let (address, zone) = text
        .split_once('%')
        .map_or((text, None), |(address, zone)| (address, Some(zone)));
    let ip = address.parse::<std::net::Ipv6Addr>().ok()?;
    (zone.is_none() || ip.is_unicast_link_local()).then(|| ip.to_string())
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
    once_kind("name-space query blocked", "any".into());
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
        once_kind("HTTP proxy ignored", format!("access type {access}"));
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
        once_kind("HTTP proxy ignored", "WINHTTP_OPTION_PROXY".into());
        return 1;
    }
    host!("winhttp.dll", "WinHttpSetOption": extern "system" fn(Handle, u32, *const c_void, u32) -> i32)(
        handle, option, buffer, len,
    )
}

/// Proxy auto-detection asks the network (DHCP, DNS, a PAC download).
fn no_auto_proxy() -> u32 {
    once_kind("HTTP proxy auto-detection blocked", "WPAD/PAC".into());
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

// ICMP echo (`iphlpapi.dll`). The rest of the DLL goes to the host.

/// `ERROR_NETWORK_UNREACHABLE`: what a ping with no route fails with.
const ERROR_NETWORK_UNREACHABLE: u32 = 1231;
/// Where `Status` sits in the reply an echo call fills: after the `Address`
/// field, which is a `u32` for IPv4 (offset 4) and a packed 26-byte
/// `IPV6_ADDRESS_EX` for IPv6 (offset 28).
const ICMP_STATUS_OFFSET: usize = core::mem::offset_of!(ICMP_ECHO_REPLY, Status);
const ICMP6_STATUS_OFFSET: usize = core::mem::offset_of!(ICMPV6_ECHO_REPLY_LH, Status);

/// True for a loopback destination; otherwise logs it. A missing or
/// unreadable address counts as off the machine.
fn icmp_allowed(what: &'static str, ip: Option<IpAddr>) -> bool {
    match ip {
        Some(ip) if loopback(ip) => true,
        ip => {
            once(what, shown(ip));
            false
        }
    }
}

/// The failure of a refused echo: nothing was sent, 0 replies, and a
/// completion event is signaled so that a title waiting on it does not
/// hang (the failure itself is the return value and the last error). A
/// reply buffer that reaches its `Status` field (at `status_offset`) gets
/// `IP_DEST_NET_UNREACHABLE`, which goes with the last error, written
/// before the event is signaled.
fn icmp_refused(event: Handle, reply: *mut c_void, reply_size: u32, status_offset: usize) -> u32 {
    if !reply.is_null() && reply_size as usize >= status_offset + 4 {
        // SAFETY: the title passes a writable reply buffer of `reply_size`
        // bytes, and the 4 bytes at `status_offset` are inside it.
        unsafe {
            reply
                .cast::<u8>()
                .add(status_offset)
                .cast::<u32>()
                .write_unaligned(IP_DEST_NET_UNREACHABLE)
        };
    }
    if !event.is_null() {
        // SAFETY: the title's own event handle; a bad one just fails.
        unsafe { windows_sys::Win32::System::Threading::SetEvent(event) };
    }
    // SAFETY: no pointers.
    unsafe { SetLastError(ERROR_NETWORK_UNREACHABLE) };
    0
}

/// An `IPAddr` (IPv4, network byte order, so little-endian bytes in the
/// `u32` are the dotted quad).
fn ipv4(addr: u32) -> Option<IpAddr> {
    Some(IpAddr::from(addr.to_le_bytes()))
}

/// The `sockaddr_in6` of `Icmp6SendEcho2`.
fn ipv6(addr: *const u8) -> Option<IpAddr> {
    socket_addr(addr, 28)
        .filter(SocketAddr::is_ipv6)
        .map(|a| a.ip())
}

pub extern "system" fn IcmpSendEcho(
    icmp: Handle,
    dest: u32,
    data: *const c_void,
    size: u16,
    options: *const c_void,
    reply: *mut c_void,
    reply_size: u32,
    timeout: u32,
) -> u32 {
    if !icmp_allowed("echo blocked", ipv4(dest)) {
        return icmp_refused(std::ptr::null_mut(), reply, reply_size, ICMP_STATUS_OFFSET);
    }
    host!("iphlpapi.dll", "IcmpSendEcho": extern "system" fn(Handle, u32, *const c_void, u16, *const c_void, *mut c_void, u32, u32) -> u32)(
        icmp, dest, data, size, options, reply, reply_size, timeout,
    )
}

pub extern "system" fn IcmpSendEcho2(
    icmp: Handle,
    event: Handle,
    apc: *const c_void,
    apc_context: *const c_void,
    dest: u32,
    data: *const c_void,
    size: u16,
    options: *const c_void,
    reply: *mut c_void,
    reply_size: u32,
    timeout: u32,
) -> u32 {
    if !icmp_allowed("echo blocked", ipv4(dest)) {
        return icmp_refused(event, reply, reply_size, ICMP_STATUS_OFFSET);
    }
    host!("iphlpapi.dll", "IcmpSendEcho2": extern "system" fn(Handle, Handle, *const c_void, *const c_void, u32, *const c_void, u16, *const c_void, *mut c_void, u32, u32) -> u32)(
        icmp,
        event,
        apc,
        apc_context,
        dest,
        data,
        size,
        options,
        reply,
        reply_size,
        timeout,
    )
}

pub extern "system" fn IcmpSendEcho2Ex(
    icmp: Handle,
    event: Handle,
    apc: *const c_void,
    apc_context: *const c_void,
    source: u32,
    dest: u32,
    data: *const c_void,
    size: u16,
    options: *const c_void,
    reply: *mut c_void,
    reply_size: u32,
    timeout: u32,
) -> u32 {
    if !icmp_allowed("echo blocked", ipv4(dest)) {
        return icmp_refused(event, reply, reply_size, ICMP_STATUS_OFFSET);
    }
    host!("iphlpapi.dll", "IcmpSendEcho2Ex": extern "system" fn(Handle, Handle, *const c_void, *const c_void, u32, u32, *const c_void, u16, *const c_void, *mut c_void, u32, u32) -> u32)(
        icmp,
        event,
        apc,
        apc_context,
        source,
        dest,
        data,
        size,
        options,
        reply,
        reply_size,
        timeout,
    )
}

pub extern "system" fn Icmp6SendEcho2(
    icmp: Handle,
    event: Handle,
    apc: *const c_void,
    apc_context: *const c_void,
    source: *const u8,
    dest: *const u8,
    data: *const c_void,
    size: u16,
    options: *const c_void,
    reply: *mut c_void,
    reply_size: u32,
    timeout: u32,
) -> u32 {
    if !icmp_allowed("echo blocked", ipv6(dest)) {
        return icmp_refused(event, reply, reply_size, ICMP6_STATUS_OFFSET);
    }
    host!("iphlpapi.dll", "Icmp6SendEcho2": extern "system" fn(Handle, Handle, *const c_void, *const c_void, *const u8, *const u8, *const c_void, u16, *const c_void, *mut c_void, u32, u32) -> u32)(
        icmp,
        event,
        apc,
        apc_context,
        source,
        dest,
        data,
        size,
        options,
        reply,
        reply_size,
        timeout,
    )
}

/// Winsock imports by ordinal; the Winsock 1.1 numbers are fixed.
fn ordinal(name: &'static str, f: usize) -> HleExport {
    HleExport { name, address: f }
}

pub(crate) fn module() -> HleModule {
    read_own_early();
    HleModule {
        name: "net",
        dlls: &["ws2_32.dll", "winhttp.dll", "iphlpapi.dll"],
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
            hle_export!(IcmpSendEcho),
            hle_export!(IcmpSendEcho2),
            hle_export!(IcmpSendEcho2Ex),
            hle_export!(Icmp6SendEcho2),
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
    use std::net::Ipv6Addr;
    use std::sync::Arc;

    use tracing::span::{Attributes, Id, Record};
    use windows_sys::Win32::Foundation::GetLastError;

    use super::*;

    /// One logged event: level, message, `destination` field.
    type Line = (tracing::Level, String, String);

    /// What a run logged.
    #[derive(Clone, Default)]
    struct Captured {
        lines: Vec<Line>,
        /// Every field of every event and span, the message too, as
        /// (name, value).
        fields: Vec<(String, String)>,
    }

    /// The fields of one event or span.
    #[derive(Default)]
    struct Fields {
        message: String,
        destination: String,
        all: Vec<(String, String)>,
    }

    impl tracing::field::Visit for Fields {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            let value = format!("{value:?}");
            match field.name() {
                "message" => self.message.clone_from(&value),
                "destination" => self.destination.clone_from(&value),
                _ => {}
            }
            self.all.push((field.name().into(), value));
        }
    }

    /// Records every event and span field on the thread it is the default for.
    struct Capture(Arc<Mutex<Captured>>);

    impl Capture {
        fn keep(&self, fields: Fields, level: Option<tracing::Level>) {
            let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(level) = level {
                captured
                    .lines
                    .push((level, fields.message, fields.destination));
            }
            captured.fields.extend(fields.all);
        }
    }

    impl tracing::Subscriber for Capture {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, span: &Attributes<'_>) -> Id {
            let mut fields = Fields::default();
            span.record(&mut fields);
            self.keep(fields, None);
            Id::from_u64(1)
        }

        fn record(&self, _: &Id, values: &Record<'_>) {
            let mut fields = Fields::default();
            values.record(&mut fields);
            self.keep(fields, None);
        }

        fn record_follows_from(&self, _: &Id, _: &Id) {}

        fn event(&self, event: &tracing::Event<'_>) {
            let mut fields = Fields::default();
            event.record(&mut fields);
            self.keep(fields, Some(*event.metadata().level()));
        }

        fn enter(&self, _: &Id) {}

        fn exit(&self, _: &Id) {}
    }

    /// What `run` logs. `once` remembers destinations for the whole process,
    /// so every test uses names no other test uses.
    fn captured(run: impl FnOnce()) -> Captured {
        let _serial = crate::tracing_test_lock();
        let captured = Arc::new(Mutex::new(Captured::default()));
        tracing::subscriber::with_default(Capture(captured.clone()), run);
        let captured = captured.lock().unwrap_or_else(|e| e.into_inner());
        captured.clone()
    }

    /// The lines `run` logs (see [`captured`]).
    fn logged(run: impl FnOnce()) -> Vec<Line> {
        captured(run).lines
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
        adapters_known();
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
            // A link-local address without its zone (the log then hides the
            // address itself: `shareable`).
            ("fe80::1%12", "fe80::1"),
            ("[fe80::1%12]:443", "fe80::1"),
            ("http://[FE80::1%25eth0]:80/x", "fe80::1"),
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
            // A zone on an address that is not link-local, and colons that
            // are not an address.
            "2001:db8::7%12",
            "[2001:db8::7%12]:443",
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
            assert_eq!(
                begin(std::ptr::null(), 0, std::ptr::null_mut()),
                SOCKET_ERROR
            );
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
        assert_eq!(lines[LISTED_MAX..], [unlisted(1), unlisted(10)]);
    }

    /// The line that counts blocked calls past the cap.
    fn unlisted(calls: u64) -> Line {
        info(
            &format!(
                "network: destinations past the first {LISTED_MAX} are not listed; \
                 blocked calls to them so far: {calls}"
            ),
            "",
        )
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

    // This PC's own names and addresses. Players share their logs; these are
    // private. The tests read them at run time and never print them.

    /// What the log shows instead of this PC's own name or address, or a
    /// link-local address: pinned here, as players read them.
    const OWN_NAME_SHOWN: &str = "(this PC's name)";
    const OWN_ADDRESS_SHOWN: &str = "(this PC's address)";
    const LINK_LOCAL_SHOWN: &str = "(link-local address)";
    const OWN_NETWORK_SHOWN: &str = "(this PC's network)";
    const LOCAL_NETWORK_SHOWN: &str = "(local network address)";

    /// This PC's own names, read here from Windows and not by the code under
    /// test: every form Windows gives (NetBIOS, DNS host and fully qualified,
    /// each also the physical machine's), the host part of a dotted one, and
    /// `<host>.local`.
    fn own_names_from_windows() -> Vec<String> {
        use windows_sys::Win32::System::SystemInformation::{
            ComputerNameDnsFullyQualified, ComputerNameDnsHostname, ComputerNameNetBIOS,
            ComputerNamePhysicalDnsFullyQualified, ComputerNamePhysicalDnsHostname,
            ComputerNamePhysicalNetBIOS, GetComputerNameExW,
        };
        let mut names: Vec<String> = Vec::new();
        for form in [
            ComputerNameNetBIOS,
            ComputerNameDnsHostname,
            ComputerNameDnsFullyQualified,
            ComputerNamePhysicalNetBIOS,
            ComputerNamePhysicalDnsHostname,
            ComputerNamePhysicalDnsFullyQualified,
        ] {
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            // SAFETY: `buf` holds `len` characters.
            if unsafe { GetComputerNameExW(form, buf.as_mut_ptr(), &mut len) } == 0 {
                continue;
            }
            let name = String::from_utf16_lossy(&buf[..len as usize]);
            let host = name.split('.').next().unwrap_or_default().to_owned();
            if host.is_empty() {
                continue;
            }
            let local = format!("{host}.local");
            for name in [name, host, local] {
                if !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                    names.push(name);
                }
            }
        }
        assert!(!names.is_empty(), "Windows gave no name for this PC");
        names
    }

    /// The `names` that a blocked call logs as a host and that the guard
    /// blocks without asking anything: none is loopback or an address. A name
    /// with characters a host name cannot hold is logged as unclear, which
    /// hides it too. At least one.
    fn lookable(names: &[String]) -> Vec<String> {
        let lookable: Vec<String> = names
            .iter()
            .filter(|n| host_of(n) != UNCLEAR && !loopback_name(n) && n.parse::<IpAddr>().is_err())
            .cloned()
            .collect();
        assert!(!lookable.is_empty(), "no name of this PC reads as a host");
        lookable
    }

    /// `name` as a caller may spell it: as given, in mixed case, in upper
    /// case with a trailing dot, in mixed case with a trailing dot.
    fn spellings(name: &str) -> [String; 4] {
        let mixed: String = name
            .chars()
            .enumerate()
            .map(|(i, c)| {
                if i % 2 == 0 {
                    c.to_ascii_uppercase()
                } else {
                    c.to_ascii_lowercase()
                }
            })
            .collect();
        let upper = name.to_ascii_uppercase();
        [
            name.to_owned(),
            mixed.clone(),
            format!("{upper}."),
            format!("{mixed}."),
        ]
    }

    /// The unicast addresses this PC holds, loopback aside, read here with
    /// another call than the code under test makes.
    fn own_addresses_from_windows() -> Vec<IpAddr> {
        use windows_sys::Win32::NetworkManagement::IpHelper::{
            FreeMibTable, GetUnicastIpAddressTable, MIB_UNICASTIPADDRESS_ROW,
            MIB_UNICASTIPADDRESS_TABLE,
        };
        use windows_sys::Win32::Networking::WinSock::{AF_UNSPEC, SOCKADDR_INET};
        let mut table: *mut MIB_UNICASTIPADDRESS_TABLE = std::ptr::null_mut();
        // SAFETY: the host allocates the table; it is freed below.
        assert_eq!(
            unsafe { GetUnicastIpAddressTable(AF_UNSPEC, &mut table) },
            0
        );
        // SAFETY: the table holds `NumEntries` rows.
        let rows = unsafe {
            std::slice::from_raw_parts(
                (&raw const (*table).Table).cast::<MIB_UNICASTIPADDRESS_ROW>(),
                (*table).NumEntries as usize,
            )
        };
        let mut addresses = Vec::new();
        for row in rows {
            let len = size_of::<SOCKADDR_INET>() as i32;
            if let Some(a) = socket_addr((&raw const row.Address).cast(), len) {
                let ip = a.ip().to_canonical();
                if !ip.is_loopback() && !addresses.contains(&ip) {
                    addresses.push(ip);
                }
            }
        }
        // SAFETY: allocated by `GetUnicastIpAddressTable`, not used after.
        unsafe { FreeMibTable(table.cast()) };
        addresses
    }

    /// `text` with every secret in it (any ASCII case) as `<own>`, so that a
    /// failing assertion never prints this PC's own names or addresses.
    fn redacted(text: &str, secrets: &[String]) -> String {
        let lower = text.to_ascii_lowercase();
        let mut secrets: Vec<String> = secrets
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase())
            .collect();
        secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
        let mut out = String::new();
        let mut at = 0;
        while let Some(c) = text[at..].chars().next() {
            if let Some(secret) = secrets.iter().find(|s| lower[at..].starts_with(s.as_str())) {
                out.push_str("<own>");
                at += secret.len();
            } else {
                out.push(c);
                at += c.len_utf8();
            }
        }
        out
    }

    /// `assert_eq!` for logged lines that prints no secret.
    fn assert_lines(got: &[Line], want: &[Line], secrets: &[String]) {
        assert!(
            got == want,
            "logged {}\nwanted {want:?}",
            redacted(&format!("{got:?}"), secrets)
        );
    }

    /// No captured field holds a secret in any case, placeholders aside.
    /// Messages are left to [`assert_lines`], which compares them whole.
    fn assert_kept_out(captured: &Captured, secrets: &[String]) {
        for (name, value) in &captured.fields {
            let placeholder = [
                OWN_NAME_SHOWN,
                OWN_ADDRESS_SHOWN,
                LINK_LOCAL_SHOWN,
                OWN_NETWORK_SHOWN,
                LOCAL_NETWORK_SHOWN,
                NOT_CHECKED_SHOWN,
                OWN_HARDWARE_SHOWN,
            ]
            .contains(&value.as_str());
            if name == "message" || placeholder {
                continue;
            }
            let value = value.to_lowercase();
            for (i, secret) in secrets.iter().enumerate() {
                assert!(
                    !value.contains(&secret.to_lowercase()),
                    "field `{name}` holds secret {i} (not printed)"
                );
            }
        }
    }

    /// Every forward lookup of `name`: each fails with `WSAHOST_NOT_FOUND`
    /// and leaves no result.
    fn look_up(name: &str, label: &str) {
        use std::ptr::{null, null_mut};

        let ansi_name = std::ffi::CString::new(name).unwrap();
        let wide_name = utf16(name);
        let (ansi, wide) = (ansi_name.as_ptr(), wide_name.as_ptr());
        let lookups: [(&str, &dyn Fn(*mut *mut c_void) -> i32); 4] = [
            ("getaddrinfo", &|result| {
                getaddrinfo(ansi, null(), null(), result)
            }),
            ("GetAddrInfoW", &|result| {
                GetAddrInfoW(wide, null(), null(), result)
            }),
            ("GetAddrInfoExA", &|result| {
                GetAddrInfoExA(
                    ansi,
                    null(),
                    0,
                    null(),
                    null(),
                    result,
                    null(),
                    null_mut(),
                    null(),
                    null_mut(),
                )
            }),
            ("GetAddrInfoExW", &|result| {
                GetAddrInfoExW(
                    wide,
                    null(),
                    0,
                    null(),
                    null(),
                    result,
                    null(),
                    null_mut(),
                    null(),
                    null_mut(),
                )
            }),
        ];
        for (via, lookup) in lookups {
            let mut result = std::ptr::dangling_mut::<c_void>();
            wsa_error(0);
            assert_eq!(lookup(&mut result), WSAHOST_NOT_FOUND, "{label}, {via}");
            assert!(result.is_null(), "{label}, {via}");
            assert_eq!(wsa_last_error(), WSAHOST_NOT_FOUND, "{label}, {via}");
        }
        wsa_error(0);
        assert!(gethostbyname(ansi).is_null(), "{label}, gethostbyname");
        assert_eq!(
            wsa_last_error(),
            WSAHOST_NOT_FOUND,
            "{label}, gethostbyname"
        );
        let mut buf = [0 as c_char; 1024];
        wsa_error(0);
        let task = WSAAsyncGetHostByName(null_mut(), 0, ansi, buf.as_mut_ptr(), buf.len() as i32);
        assert!(task.is_null(), "{label}, WSAAsyncGetHostByName");
        assert_eq!(
            wsa_last_error(),
            WSAHOST_NOT_FOUND,
            "{label}, WSAAsyncGetHostByName"
        );
    }

    /// `WinHttpConnect` to `server`: fails as for a server off the machine.
    fn http_connect(server: &str, label: &str) {
        let server = utf16(server);
        // SAFETY: no pointers.
        unsafe { SetLastError(0) };
        let connection = WinHttpConnect(std::ptr::null_mut(), server.as_ptr(), 443, 0);
        assert!(connection.is_null(), "{label}");
        // SAFETY: no pointers.
        let error = unsafe { GetLastError() };
        assert_eq!(error, ERROR_WINHTTP_CANNOT_CONNECT, "{label}");
    }

    /// `WSAConnectByNameA` and `W` to `name` on no socket: both fail with
    /// `error`.
    fn connect_by_name(name: &str, error: i32, label: &str) {
        use std::ptr::{null, null_mut};

        let ansi = std::ffi::CString::new(name).unwrap();
        let wide = utf16(name);
        wsa_error(0);
        let connected = WSAConnectByNameA(
            INVALID_SOCKET,
            ansi.as_ptr(),
            null(),
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
            null_mut(),
        );
        assert_eq!(connected, 0, "{label}, A");
        assert_eq!(wsa_last_error(), error, "{label}, A");
        wsa_error(0);
        let connected = WSAConnectByNameW(
            INVALID_SOCKET,
            wide.as_ptr(),
            null(),
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
            null_mut(),
        );
        assert_eq!(connected, 0, "{label}, W");
        assert_eq!(wsa_last_error(), error, "{label}, W");
    }

    /// A `sockaddr_in` or `sockaddr_in6` for `ip`, and its length.
    fn sockaddr(ip: IpAddr, port: u16) -> ([u8; 28], i32) {
        match ip {
            IpAddr::V4(ip) => {
                let mut a = [0u8; 28];
                a[..16].copy_from_slice(&v4(ip.octets(), port));
                (a, 16)
            }
            IpAddr::V6(ip) => (v6(ip.octets(), port), 28),
        }
    }

    /// `connect`, `sendto` and `bind` to `ip` on no socket: each fails as
    /// for an address off the machine.
    fn winsock_to(ip: IpAddr, label: &str) {
        let (to, len) = sockaddr(ip, 443);
        wsa_error(0);
        assert_eq!(
            connect(INVALID_SOCKET, to.as_ptr(), len),
            SOCKET_ERROR,
            "{label}, connect"
        );
        assert_eq!(wsa_last_error(), WSAENETUNREACH, "{label}, connect");
        wsa_error(0);
        let sent = sendto(INVALID_SOCKET, [0u8].as_ptr(), 1, 0, to.as_ptr(), len);
        assert_eq!(sent, SOCKET_ERROR, "{label}, sendto");
        assert_eq!(wsa_last_error(), WSAENETUNREACH, "{label}, sendto");
        wsa_error(0);
        assert_eq!(
            bind(INVALID_SOCKET, to.as_ptr(), len),
            SOCKET_ERROR,
            "{label}, bind"
        );
        assert_eq!(wsa_last_error(), WSAEADDRNOTAVAIL, "{label}, bind");
    }

    /// `gethostbyaddr` of `ip`: fails with `WSAHOST_NOT_FOUND`.
    fn reverse_look_up(ip: IpAddr, label: &str) {
        let (raw, kind) = match ip {
            IpAddr::V4(ip) => (ip.octets().to_vec(), AF_INET),
            IpAddr::V6(ip) => (ip.octets().to_vec(), AF_INET6),
        };
        wsa_error(0);
        let host = gethostbyaddr(raw.as_ptr().cast(), raw.len() as i32, i32::from(kind));
        assert!(host.is_null(), "{label}");
        assert_eq!(wsa_last_error(), WSAHOST_NOT_FOUND, "{label}");
    }

    /// The title looks its own PC's name up. That stays blocked, as before;
    /// the log shows a placeholder, since players share their logs and the
    /// name is private. Every spelling of it is one destination; other names
    /// are shown as they were.
    #[test]
    fn own_name_lookups_stay_blocked_and_show_a_placeholder() {
        let names = own_names_from_windows();
        // `localhost.localdomain` is not `localhost`: it is looked up, so
        // blocked, and no secret.
        let others = ["neighbour-lookup.example.invalid", "localhost.localdomain"];
        let captured = captured(|| {
            for (i, name) in lookable(&names).iter().enumerate() {
                for (j, spelling) in spellings(name).iter().enumerate() {
                    look_up(spelling, &format!("name {i}, spelling {j}"));
                }
            }
            for other in others {
                look_up(other, other);
            }
        });
        let blocked = |destination| info("network: name lookup blocked", destination);
        assert_lines(
            &captured.lines,
            &[
                blocked(OWN_NAME_SHOWN),
                blocked(others[0]),
                blocked(others[1]),
            ],
            &names,
        );
        assert_kept_out(&captured, &names);
    }

    #[test]
    fn own_name_http_connections_stay_blocked_and_show_a_placeholder() {
        let names = own_names_from_windows();
        let other = "neighbour-http.example.invalid";
        let captured = captured(|| {
            for (i, name) in lookable(&names).iter().enumerate() {
                for (j, spelling) in spellings(name).iter().enumerate() {
                    http_connect(spelling, &format!("name {i}, spelling {j}"));
                }
            }
            http_connect(other, other);
        });
        let blocked = |destination| info("network: HTTP connection blocked", destination);
        assert_lines(
            &captured.lines,
            &[blocked(OWN_NAME_SHOWN), blocked(other)],
            &names,
        );
        assert_kept_out(&captured, &names);
    }

    #[test]
    fn own_name_connects_by_name_stay_blocked_and_show_a_placeholder() {
        let names = own_names_from_windows();
        let other = "neighbour-connect.example.invalid";
        let captured = captured(|| {
            for (i, name) in lookable(&names).iter().enumerate() {
                for (j, spelling) in spellings(name).iter().enumerate() {
                    let label = format!("name {i}, spelling {j}");
                    connect_by_name(spelling, WSAHOST_NOT_FOUND, &label);
                }
            }
            connect_by_name(other, WSAHOST_NOT_FOUND, other);
        });
        let blocked = |destination| info("network: connect blocked", destination);
        assert_lines(
            &captured.lines,
            &[blocked(OWN_NAME_SHOWN), blocked(other)],
            &names,
        );
        assert_kept_out(&captured, &names);
    }

    #[test]
    fn own_name_ldap_stores_stay_refused_and_show_a_placeholder() {
        use std::sync::atomic::{AtomicUsize, Ordering};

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
        let open = |server: &str, label: &str| {
            let url = utf16(&format!("ldap://{server}:389/CN=ca?cACertificate"));
            // SAFETY: no pointers.
            unsafe { SetLastError(0) };
            let provider = CERT_STORE_PROV_LDAP_W.cast();
            let store = open_store(host, provider, 0, 0, 0, url.as_ptr().cast());
            assert!(store.is_null(), "{label}");
            // SAFETY: no pointers.
            assert_eq!(unsafe { GetLastError() }, ERROR_BAD_NET_RESP, "{label}");
        };
        let names = own_names_from_windows();
        let other = "neighbour-ldap.example.invalid";
        let captured = captured(|| {
            for (i, name) in lookable(&names).iter().enumerate() {
                for (j, spelling) in spellings(name).iter().enumerate() {
                    open(spelling, &format!("name {i}, spelling {j}"));
                }
            }
            open(other, other);
        });
        assert_eq!(
            CALLS.load(Ordering::Relaxed),
            0,
            "the host's CertOpenStore ran"
        );
        let blocked = |destination| info("network: LDAP certificate store blocked", destination);
        assert_lines(
            &captured.lines,
            &[blocked(OWN_NAME_SHOWN), blocked(other)],
            &names,
        );
        assert_kept_out(&captured, &names);
    }

    /// Every spelling of this PC's name is one destination, also for the
    /// cap: it takes one place in the list, not one per spelling.
    #[test]
    fn own_name_spellings_are_one_destination_under_the_cap() {
        let names = own_names_from_windows();
        let spelled: Vec<String> = lookable(&names).iter().flat_map(|n| spellings(n)).collect();
        let listed = Mutex::new(Listed::default());
        let captured = captured(|| {
            for i in 0..LISTED_MAX - 2 {
                note_in(&listed, "connect blocked", format!("c{i}.example.invalid"));
            }
            for spelling in &spelled {
                note_in(&listed, "connect blocked", spelling.clone());
            }
            // The name took one place: one is left.
            note_in(&listed, "connect blocked", "last.example.invalid".into());
            note_in(&listed, "connect blocked", "past.example.invalid".into());
        });
        let blocked = |destination: &str| info("network: connect blocked", destination);
        let want: Vec<Line> = (0..LISTED_MAX - 2)
            .map(|i| blocked(&format!("c{i}.example.invalid")))
            .chain([
                blocked(OWN_NAME_SHOWN),
                blocked("last.example.invalid"),
                unlisted(1),
            ])
            .collect();
        assert_lines(&captured.lines, &want, &names);
    }

    /// This PC's own addresses are as private as its name: blocked as before,
    /// and shown as a placeholder wherever a log line would show them.
    #[test]
    fn own_addresses_stay_blocked_and_show_a_placeholder() {
        adapters_known();
        let addresses = own_addresses_from_windows();
        assert!(
            !addresses.is_empty(),
            "this test needs an address on one of this PC's adapters"
        );
        let secrets: Vec<String> = addresses.iter().map(IpAddr::to_string).collect();
        let other = IpAddr::from([192, 0, 2, 77]);
        let captured = captured(|| {
            for (i, &ip) in addresses.iter().enumerate() {
                let label = format!("address {i}");
                winsock_to(ip, &label);
                reverse_look_up(ip, &label);
                let server = match ip {
                    IpAddr::V4(_) => ip.to_string(),
                    IpAddr::V6(_) => format!("[{ip}]"),
                };
                http_connect(&server, &label);
                connect_by_name(&ip.to_string(), WSAENETUNREACH, &label);
            }
            let (to, len) = sockaddr(other, 443);
            assert_eq!(connect(INVALID_SOCKET, to.as_ptr(), len), SOCKET_ERROR);
        });
        assert_lines(
            &captured.lines,
            &[
                info("network: connect blocked", OWN_ADDRESS_SHOWN),
                info("network: datagram blocked", OWN_ADDRESS_SHOWN),
                info("network: bind blocked", OWN_ADDRESS_SHOWN),
                info("network: reverse lookup blocked", OWN_ADDRESS_SHOWN),
                info("network: HTTP connection blocked", OWN_ADDRESS_SHOWN),
                info("network: connect blocked", "192.0.2.77"),
            ],
            &secrets,
        );
        assert_kept_out(&captured, &secrets);
    }

    /// An IPv6 link-local address can carry the network card's hardware
    /// address: any one, this PC's or not, with a zone or without, is shown
    /// as a placeholder.
    #[test]
    fn link_local_addresses_show_a_placeholder_with_or_without_a_zone() {
        adapters_known();
        // Made up, in the form that carries a hardware address (EUI-64).
        let link_local: Ipv6Addr = "fe80::2aa:bbff:fecc:ddee".parse().unwrap();
        assert!(!own_addresses_from_windows().contains(&IpAddr::V6(link_local)));
        let secrets = vec![link_local.to_string(), "bbff:fecc".into()];
        let other = IpAddr::from("2001:db8::77".parse::<Ipv6Addr>().unwrap());
        let captured = captured(|| {
            winsock_to(IpAddr::V6(link_local), "link-local");
            reverse_look_up(IpAddr::V6(link_local), "link-local");
            // IPv4 link-local, one line with the IPv6 ones.
            let v4_link_local = IpAddr::from([169, 254, 9, 9]);
            winsock_to(v4_link_local, "IPv4 link-local");
            reverse_look_up(v4_link_local, "IPv4 link-local");
            http_connect("169.254.9.9", "IPv4 link-local");
            for server in [
                "fe80::2aa:bbff:fecc:ddee%12",
                "[fe80::2aa:bbff:fecc:ddee%2512]",
                "FE80::2AA:BBFF:FECC:DDEE",
            ] {
                http_connect(server, server);
            }
            // With a zone it is not an address to the guard: a name, blocked
            // as one, as before.
            connect_by_name("fe80::2aa:bbff:fecc:ddee%12", WSAHOST_NOT_FOUND, "zoned");
            look_up("fe80::2aa:bbff:fecc:ddee%7", "zoned");
            let (to, len) = sockaddr(other, 443);
            assert_eq!(connect(INVALID_SOCKET, to.as_ptr(), len), SOCKET_ERROR);
        });
        assert_lines(
            &captured.lines,
            &[
                info("network: connect blocked", LINK_LOCAL_SHOWN),
                info("network: datagram blocked", LINK_LOCAL_SHOWN),
                info("network: bind blocked", LINK_LOCAL_SHOWN),
                info("network: reverse lookup blocked", LINK_LOCAL_SHOWN),
                info("network: HTTP connection blocked", LINK_LOCAL_SHOWN),
                info("network: name lookup blocked", LINK_LOCAL_SHOWN),
                info("network: connect blocked", "2001:db8::77"),
            ],
            &secrets,
        );
        assert_kept_out(&captured, &secrets);
    }

    #[test]
    fn own_names_are_matched_whole_in_any_case_with_one_trailing_dot() {
        let own = Own {
            hardware: &[],
            adapters_read: true,
            names: &own_forms(vec![
                "DESK-EXAMPLE".into(),
                "desk-example.corp.example.invalid".into(),
            ]),
            addresses: &[],
        };
        for (destination, shown) in [
            ("desk-example", OWN_NAME_SHOWN),
            ("Desk-Example.", OWN_NAME_SHOWN),
            ("DESK-EXAMPLE.local", OWN_NAME_SHOWN),
            ("desk-example.LOCAL.", OWN_NAME_SHOWN),
            ("desk-example.corp.example.invalid", OWN_NAME_SHOWN),
            ("DESK-EXAMPLE.CORP.EXAMPLE.INVALID.", OWN_NAME_SHOWN),
            // Names under the host name are its too.
            ("desk-example..", OWN_NAME_SHOWN),
            ("desk-example.example.invalid", OWN_NAME_SHOWN),
            ("desk-example.corp", OWN_NAME_SHOWN),
            // Anything else is shown as given.
            ("desk-example2", "desk-example2"),
            ("my-desk-example", "my-desk-example"),
            ("www.desk-example", "www.desk-example"),
            ("corp.example.invalid", "corp.example.invalid"),
            ("(host not clear)", "(host not clear)"),
        ] {
            assert_eq!(
                shareable_among(destination.into(), &own),
                shown,
                "{destination}"
            );
        }
        // Without a name read, a single-label name is not checked; an empty
        // name is never one.
        let unnamed = Own::default();
        assert_eq!(
            shareable_among("desk-example".into(), &unnamed),
            NOT_CHECKED_SHOWN
        );
        assert_eq!(
            own_forms(vec![String::new(), ".".into()]),
            Vec::<String>::new()
        );
    }

    #[test]
    fn own_and_link_local_addresses_are_hidden_and_others_shown() {
        let own = Own {
            hardware: &[],
            adapters_read: true,
            names: &[],
            addresses: &[
                IpAddr::from([192, 0, 2, 10]),
                "2001:db8::10".parse().unwrap(),
            ],
        };
        for (destination, shown) in [
            ("192.0.2.10", OWN_ADDRESS_SHOWN),
            ("::ffff:192.0.2.10", OWN_ADDRESS_SHOWN),
            ("2001:DB8::10", OWN_ADDRESS_SHOWN),
            ("[2001:db8::10]", OWN_ADDRESS_SHOWN),
            ("fe80::1", LINK_LOCAL_SHOWN),
            ("fe80::1%12", LINK_LOCAL_SHOWN),
            ("[FE80::1%12]", LINK_LOCAL_SHOWN),
            ("febf:ffff::1", LINK_LOCAL_SHOWN),
            // In this PC's IPv6 network.
            ("2001:db8::11", OWN_NETWORK_SHOWN),
            // Other addresses, and the edges of fe80::/10.
            ("192.0.2.11", "192.0.2.11"),
            ("2001:db8:0:1::11", "2001:db8:0:1::11"),
            ("fe7f::1", "fe7f::1"),
            ("fec0::1", LOCAL_NETWORK_SHOWN),
            ("0.0.0.0", "0.0.0.0"),
        ] {
            assert_eq!(
                shareable_among(destination.into(), &own),
                shown,
                "{destination}"
            );
        }
    }

    const NET_UNREACHABLE: u32 = 1231;
    const WAIT_OBJECT_0: u32 = 0;

    fn icmp_v4(a: [u8; 4]) -> u32 {
        u32::from_le_bytes(a)
    }

    fn sockaddr_in6(ip: [u8; 16]) -> [u8; 28] {
        let mut sa = [0u8; 28];
        sa[..2].copy_from_slice(&AF_INET6.to_le_bytes());
        sa[8..24].copy_from_slice(&ip);
        sa
    }

    fn last_error() -> u32 {
        // SAFETY: plain call.
        unsafe { windows_sys::Win32::Foundation::GetLastError() }
    }

    fn event() -> Handle {
        // SAFETY: a fresh manual-reset unsignaled event.
        unsafe {
            windows_sys::Win32::System::Threading::CreateEventW(
                std::ptr::null(),
                1,
                0,
                std::ptr::null(),
            )
        }
    }

    fn signaled(event: Handle) -> bool {
        // SAFETY: our own event handle.
        let wait = unsafe { windows_sys::Win32::System::Threading::WaitForSingleObject(event, 0) };
        wait == WAIT_OBJECT_0
    }

    fn close_event(event: Handle) {
        // SAFETY: our own event handle, closed once.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(event) };
    }

    /// One refused call: its name, its result, the last error read right
    /// after it, and the fresh event it was given (`None` for the
    /// synchronous `IcmpSendEcho`). The caller checks the event with
    /// [`signaled`] and closes it with [`close_event`].
    type RefusedCall = (&'static str, u32, u32, Option<Handle>);

    /// Every ICMP shim, called one after the other with a destination off
    /// the machine and a null ICMP handle (so a call that got through to
    /// the host would fail loudly instead of pinging anything). Each
    /// async call gets a fresh event of its own, and each call's last
    /// error is read right after it, before the next call overwrites it.
    fn refused_calls(
        dest4: u32,
        dest6: *const u8,
        reply: *mut c_void,
        reply_size: u32,
    ) -> [RefusedCall; 4] {
        let null = std::ptr::null();
        let none = std::ptr::null_mut();
        let result = IcmpSendEcho(none, dest4, null, 0, null, reply, reply_size, 0);
        let send_echo = ("IcmpSendEcho", result, last_error(), None);
        let echo2_event = event();
        let result = IcmpSendEcho2(
            none,
            echo2_event,
            null,
            null,
            dest4,
            null,
            0,
            null,
            reply,
            reply_size,
            0,
        );
        let send_echo2 = ("IcmpSendEcho2", result, last_error(), Some(echo2_event));
        let echo2ex_event = event();
        let result = IcmpSendEcho2Ex(
            none,
            echo2ex_event,
            null,
            null,
            0,
            dest4,
            null,
            0,
            null,
            reply,
            reply_size,
            0,
        );
        let send_echo2_ex = ("IcmpSendEcho2Ex", result, last_error(), Some(echo2ex_event));
        let echo6_event = event();
        let result = Icmp6SendEcho2(
            none,
            echo6_event,
            null,
            null,
            std::ptr::null::<u8>(),
            dest6,
            null,
            0,
            null,
            reply,
            reply_size,
            0,
        );
        let send_echo6 = ("Icmp6SendEcho2", result, last_error(), Some(echo6_event));
        [send_echo, send_echo2, send_echo2_ex, send_echo6]
    }

    #[test]
    fn icmp_is_routed_by_import_to_our_shims() {
        let resolver = crate::HleResolver::default();
        for name in [
            "IcmpSendEcho",
            "IcmpSendEcho2",
            "IcmpSendEcho2Ex",
            "Icmp6SendEcho2",
        ] {
            let symbol = leonida_pe::ImportSymbol::Name {
                hint: 0,
                name: name.into(),
            };
            assert_eq!(
                resolver.classify("iphlpapi.dll", &symbol),
                Some(leonida_loader::Provenance::Hle),
                "{name}"
            );
            assert_eq!(
                resolver.classify("IPHLPAPI.DLL", &symbol),
                Some(leonida_loader::Provenance::Hle),
                "{name} (upper case)"
            );
        }
    }

    /// Four numbers with leading zeros make an address to Windows, whose
    /// `inet_addr` reads `010` as octal 8 and `0300` as 192: a destination
    /// written so is judged as one, in both readings, as `scrub` judges it,
    /// whether the adapters are read or not.
    #[test]
    fn destinations_with_leading_zeros_are_judged_as_addresses() {
        let names = own_forms(vec!["DESK-EXAMPLE".into()]);
        let addresses = [IpAddr::from([192, 0, 2, 10])];
        let read = Own {
            names: &names,
            addresses: &addresses,
            hardware: &[],
            adapters_read: true,
        };
        let unread = Own {
            adapters_read: false,
            ..read
        };
        for (destination, shown, unread_shown) in [
            ("192.168.001.005", LOCAL_NETWORK_SHOWN, LOCAL_NETWORK_SHOWN),
            ("010.000.000.001", LOCAL_NETWORK_SHOWN, LOCAL_NETWORK_SHOWN),
            // 12.0.0.1 as decimal numbers, 10.0.0.1 in octal.
            ("012.000.000.001", LOCAL_NETWORK_SHOWN, LOCAL_NETWORK_SHOWN),
            ("192.000.002.010", OWN_ADDRESS_SHOWN, OWN_ADDRESS_SHOWN),
            (
                "[192.168.001.005]",
                LOCAL_NETWORK_SHOWN,
                LOCAL_NETWORK_SHOWN,
            ),
            // Octal parts of four characters: 192.168.1.5, and 192.0.2.10.
            ("0300.0250.1.5", LOCAL_NETWORK_SHOWN, LOCAL_NETWORK_SHOWN),
            (
                "0300.0250.001.005",
                LOCAL_NETWORK_SHOWN,
                LOCAL_NETWORK_SHOWN,
            ),
            ("0300.0250.01.05", LOCAL_NETWORK_SHOWN, LOCAL_NETWORK_SHOWN),
            ("0300.0.02.012", OWN_ADDRESS_SHOWN, OWN_ADDRESS_SHOWN),
            // Public in both readings, and no reading at all (256 in octal).
            (
                "001.002.003.004",
                "001.002.003.004",
                NOT_CHECKED_ADDRESS_SHOWN,
            ),
            ("0400.0.0.1", "0400.0.0.1", "0400.0.0.1"),
        ] {
            for (own, shown) in [(&read, shown), (&unread, unread_shown)] {
                let got = shareable_among(destination.into(), own);
                let read = own.adapters_read;
                assert_eq!(got, shown, "{destination} (adapters read: {read})");
            }
        }
    }

    /// The names, addresses and hardware addresses are read from Windows,
    /// and reading them keeps the caller's last error: a call that logs a
    /// line and goes on to the host must find it as it was.
    #[test]
    fn this_pcs_names_and_adapters_are_read_keeping_the_last_error() {
        const MARK: u32 = 0x2000_4321;
        // SAFETY: no pointers.
        unsafe { SetLastError(MARK) };
        let names = read_names();
        // SAFETY: no pointers.
        assert_eq!(unsafe { GetLastError() }, MARK, "names");
        // SAFETY: no pointers.
        unsafe { SetLastError(MARK) };
        let adapters = read_adapters().expect("adapters not read");
        // SAFETY: no pointers.
        assert_eq!(unsafe { GetLastError() }, MARK, "adapters");
        for (i, name) in own_names_from_windows().iter().enumerate() {
            assert!(names.contains(&name.to_lowercase()), "name {i} not read");
        }
        for (i, ip) in own_addresses_from_windows().iter().enumerate() {
            assert!(adapters.addresses.contains(ip), "address {i} not read");
        }
        assert!(adapters.addresses.iter().all(|ip| !ip.is_loopback()));
        let hardware = own_hardware_from_windows();
        assert!(!hardware.is_empty(), "no network card on this PC");
        for (i, &mac) in hardware.iter().enumerate() {
            for form in written_hardware(mac) {
                let form = form.to_lowercase();
                assert!(
                    adapters.hardware.contains(&form),
                    "hardware address {i} not read"
                );
            }
        }
    }

    /// The first 64 bits of an IPv6 address name the household's network
    /// (the prefix the ISP gave the line): any address in one of this PC's
    /// own IPv6 networks is hidden, a temporary address made after the read
    /// or the router's included.
    #[test]
    fn addresses_in_this_pcs_ipv6_networks_are_hidden() {
        let own = Own {
            hardware: &[],
            adapters_read: true,
            names: &[],
            addresses: &[
                "2001:db8:1:2::10".parse().unwrap(),
                "fd12:3456:789a:1::5".parse().unwrap(),
                "fe80::abcd".parse().unwrap(),
                IpAddr::from([192, 0, 2, 10]),
            ],
        };
        for (destination, shown) in [
            ("2001:db8:1:2::10", OWN_ADDRESS_SHOWN),
            ("2001:db8:1:2::99", OWN_NETWORK_SHOWN),
            ("2001:db8:1:2:aaaa:bbbb:cccc:dddd", OWN_NETWORK_SHOWN),
            ("[2001:DB8:1:2::1]", OWN_NETWORK_SHOWN),
            ("fd12:3456:789a:1::6", OWN_NETWORK_SHOWN),
            // Other networks, and no network rule for IPv4.
            ("2001:db8:1:3::10", "2001:db8:1:3::10"),
            ("2001:db8:2:2::10", "2001:db8:2:2::10"),
            // Another unique-local network: a local network's address.
            ("fd12:3456:789a:2::5", LOCAL_NETWORK_SHOWN),
            ("192.0.2.11", "192.0.2.11"),
        ] {
            assert_eq!(
                shareable_among(destination.into(), &own),
                shown,
                "{destination}"
            );
        }
    }

    #[test]
    fn other_iphlpapi_functions_stay_on_the_host() {
        let resolver = crate::HleResolver::default();
        for name in [
            "GetAdaptersInfo",
            "GetIpNetTable",
            "IcmpCreateFile",
            "IcmpCloseHandle",
        ] {
            let symbol = leonida_pe::ImportSymbol::Name {
                hint: 0,
                name: name.into(),
            };
            assert_eq!(
                resolver.classify("iphlpapi.dll", &symbol),
                Some(leonida_loader::Provenance::Host),
                "{name}"
            );
        }
    }

    /// A name under one of this PC's host names (`<host>.lan`,
    /// `<host>.home.arpa`, `<host>.<any domain>`) names this PC too.
    #[test]
    fn names_under_this_pcs_host_name_are_hidden() {
        let own = Own {
            hardware: &[],
            adapters_read: true,
            names: &own_forms(vec!["DESK-EXAMPLE".into()]),
            addresses: &[],
        };
        for (destination, shown) in [
            ("desk-example.lan", OWN_NAME_SHOWN),
            ("Desk-Example.home.arpa.", OWN_NAME_SHOWN),
            ("DESK-EXAMPLE.fritz.box", OWN_NAME_SHOWN),
            ("desk-example.corp.example.invalid", OWN_NAME_SHOWN),
            // The host name must be the whole first label.
            ("desk-example2.lan", "desk-example2.lan"),
            ("www.desk-example.lan", "www.desk-example.lan"),
            ("lan.desk-example", "lan.desk-example"),
        ] {
            assert_eq!(
                shareable_among(destination.into(), &own),
                shown,
                "{destination}"
            );
        }
    }

    /// The rules for names and addresses, on made-up names that do not
    /// depend on this machine.
    #[test]
    fn own_name_and_address_rules_hold_without_this_machine() {
        // A fully-qualified name alone still gives the host name.
        let fqdn_only = Own {
            hardware: &[],
            adapters_read: true,
            names: &own_forms(vec!["desk-example.corp.example.invalid".into()]),
            addresses: &[],
        };
        for destination in [
            "desk-example",
            "DESK-EXAMPLE.",
            "desk-example.corp.example.invalid",
        ] {
            let shown = shareable_among(destination.into(), &fqdn_only);
            assert_eq!(shown, OWN_NAME_SHOWN, "{destination}");
        }
        // A name given with a trailing dot.
        let dotted = Own {
            hardware: &[],
            adapters_read: true,
            names: &own_forms(vec!["DESK-EXAMPLE.".into()]),
            addresses: &[],
        };
        for destination in ["desk-example", "Desk-Example."] {
            let shown = shareable_among(destination.into(), &dotted);
            assert_eq!(shown, OWN_NAME_SHOWN, "{destination}");
        }
        // This PC's own link-local address is its address first.
        let link_local = Own {
            hardware: &[],
            adapters_read: true,
            names: &[],
            addresses: &["fe80::abcd".parse().unwrap()],
        };
        for (destination, shown) in [
            ("fe80::abcd", OWN_ADDRESS_SHOWN),
            ("fe80::abcd%3", OWN_ADDRESS_SHOWN),
            ("fe80::abce", LINK_LOCAL_SHOWN),
        ] {
            let got = shareable_among(destination.into(), &link_local);
            assert_eq!(got, shown, "{destination}");
        }
    }

    /// A destination never carries a port: a log site that passes one would
    /// slip an address past [`shareable_among`], so debug builds refuse it.
    #[test]
    #[cfg(debug_assertions)]
    fn destinations_with_a_port_are_refused_in_debug_builds() {
        let _serial = crate::tracing_test_lock();
        for destination in [
            "192.0.2.10:443",
            "[2001:db8::1]:443",
            "host.example.invalid:443",
        ] {
            let listed = Mutex::new(Listed::default());
            let noted = std::panic::catch_unwind(|| {
                note_in(&listed, "connect blocked", destination.into());
            });
            assert!(noted.is_err(), "{destination} was taken");
        }
        let listed = Mutex::new(Listed::default());
        for destination in [
            "host.example.invalid",
            "192.0.2.10",
            "2001:db8::1",
            "(host not clear)",
            "access type 3",
        ] {
            note_in(&listed, "connect blocked", destination.into());
        }
    }

    /// The title's debug output goes to the log and to crash reports, both
    /// shared: this PC's name and addresses never reach either.
    #[test]
    fn title_debug_output_hides_this_pcs_name_and_addresses() {
        use crate::modules::kernel::{OutputDebugStringA, OutputDebugStringW};

        adapters_known();
        let names = own_names_from_windows();
        let addresses = own_addresses_from_windows();
        let hardware = own_hardware_from_windows();
        let mut secrets = names.clone();
        secrets.extend(addresses.iter().map(IpAddr::to_string));
        secrets.extend(hardware.iter().flat_map(|&mac| written_hardware(mac)));
        secrets.push("fe80::2aa:bbff:fecc:ddee".into());
        let mut said = Vec::new();
        let mut want = Vec::new();
        for name in lookable(&names) {
            for spelling in spellings(&name) {
                let dot = if spelling.ends_with('.') { "." } else { "" };
                said.push(format!("boot on {spelling} done"));
                want.push(format!("boot on {OWN_NAME_SHOWN}{dot} done"));
            }
        }
        for ip in &addresses {
            // An IPv6 address takes brackets before a port, as written.
            let (open, close) = if ip.is_ipv6() { ("[", "]") } else { ("", "") };
            let upper = ip.to_string().to_uppercase();
            said.push(format!("bound to {open}{ip}{close}:3074, {upper}"));
            want.push(format!(
                "bound to {open}{OWN_ADDRESS_SHOWN}{close}:3074, {OWN_ADDRESS_SHOWN}"
            ));
        }
        for &mac in &hardware {
            let [dashes, colons, bare, dots] = written_hardware(mac);
            said.push(format!("nic {dashes} / {colons} / {bare} / {dots}."));
            let hw = OWN_HARDWARE_SHOWN;
            want.push(format!("nic {hw} / {hw} / {hw} / {hw}."));
        }
        said.push("peer fe80::2aa:bbff:fecc:ddee%12.".into());
        want.push(format!("peer {LINK_LOCAL_SHOWN}."));
        let captured = captured(|| {
            for text in &said {
                let ansi = std::ffi::CString::new(format!("{text}\n")).unwrap();
                OutputDebugStringA(ansi.as_ptr().cast());
                OutputDebugStringW(utf16(&format!("{text}\r\n")).as_ptr());
            }
        });
        let want: Vec<Line> = want
            .iter()
            .flat_map(|line| [line, line])
            .map(|line| (tracing::Level::INFO, line.clone(), String::new()))
            .collect();
        assert_lines(&captured.lines, &want, &secrets);
        assert_kept_out(&captured, &secrets);
    }

    /// Times the reads of this PC's names (on the calling thread) and
    /// adapters (on a thread of their own). By hand: `cargo test -p
    /// leonida-hle --lib -- --ignored --nocapture the_reads_are_timed`.
    #[test]
    #[ignore = "a timing, not a check"]
    fn the_reads_are_timed() {
        fn timed<T>(what: &str, read: fn() -> T) {
            let mut took: Vec<std::time::Duration> = (0..20)
                .map(|_| {
                    let start = std::time::Instant::now();
                    std::hint::black_box(read());
                    start.elapsed()
                })
                .collect();
            let first = took[0];
            took.sort();
            eprintln!(
                "{what}: first {first:?}, then min {:?}, median {:?}, max {:?} over {} reads",
                took[0],
                took[took.len() / 2],
                took[took.len() - 1],
                took.len()
            );
        }
        timed("read_names", read_names);
        timed("read_adapters", read_adapters);
    }

    #[test]
    fn scrub_hides_this_pcs_names_and_addresses_in_free_text() {
        let own = Own {
            hardware: &[],
            adapters_read: true,
            names: &own_forms(vec![
                "DESK-EXAMPLE".into(),
                "desk-example.corp.example.invalid".into(),
            ]),
            addresses: &[
                IpAddr::from([192, 0, 2, 10]),
                "2001:db8:1:2::10".parse().unwrap(),
                "fe80::abcd".parse().unwrap(),
            ],
        };
        for (text, scrubbed) in [
            ("DESK-EXAMPLE says hi", "(this PC's name) says hi"),
            ("on desk-example.", "on (this PC's name)."),
            (
                "host=Desk-Example.Corp.Example.Invalid;",
                "host=(this PC's name);",
            ),
            ("desk-example.local:5353", "(this PC's name):5353"),
            ("\\\\DESK-EXAMPLE\\share", "\\\\(this PC's name)\\share"),
            ("desk-example.lan", "(this PC's name).lan"),
            ("from 192.0.2.10:443", "from (this PC's address):443"),
            ("v6 [2001:DB8:1:2::10]:443", "v6 [(this PC's address)]:443"),
            ("mapped ::ffff:192.0.2.10.", "mapped (this PC's address)."),
            (
                "peer 2001:db8:1:2::99, router",
                "peer (this PC's network), router",
            ),
            ("gateway 192.168.1.1.", "gateway (local network address)."),
            ("auto 169.254.3.4", "auto (link-local address)"),
            (
                "ll fe80::1%12 own fe80::abcd",
                "ll (link-local address) own (this PC's address)",
            ),
        ] {
            assert_eq!(scrub_among(text, &own), scrubbed, "{text}");
        }
        // A name given with a trailing dot: a dot after it stays the text's.
        let dotted = Own {
            hardware: &[],
            adapters_read: true,
            names: &own_forms(vec!["DESK-EXAMPLE.".into()]),
            addresses: &[],
        };
        let scrubbed = scrub_among("on Desk-Example. ok", &dotted);
        assert_eq!(scrubbed, "on (this PC's name). ok");
        // Whole words only, and runs with no hidden address in them; the
        // rest stays as it is.
        for text in [
            "desk-example2 and my_desk-exampleX and xdesk-example",
            "192.0.2.99, version 10.0.26300.1",
            "peer 2001:db8:1:3::99 at 12:30:45",
            "172.32.0.1 and 127.0.0.1",
            "nothing here",
            "",
        ] {
            let scrubbed = scrub_among(text, &own);
            assert!(matches!(scrubbed, Cow::Borrowed(t) if t == text), "{text}");
        }
    }

    /// What a crash report keeps of the title's debug output is scrubbed
    /// as the log line is.
    #[test]
    fn kept_title_output_is_scrubbed_too() {
        static KEPT: Mutex<Vec<String>> = Mutex::new(Vec::new());
        fn keep(line: &str) {
            KEPT.lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(line.to_owned());
        }
        let names = own_names_from_windows();
        let name = lookable(&names).swap_remove(0).to_uppercase();
        let text = format!("  host {name} peer fe80::2aa:bbff:fecc:ddee \r\n");
        let captured = captured(|| crate::modules::kernel::title_said_to(&text, keep));
        let kept = KEPT.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let want = format!("host {OWN_NAME_SHOWN} peer {LINK_LOCAL_SHOWN}");
        assert!(
            kept == [want.clone()],
            "kept {}",
            redacted(&format!("{kept:?}"), &names)
        );
        let logged = (tracing::Level::INFO, format!("  {want}"), String::new());
        assert_lines(&captured.lines, &[logged], &names);
    }

    /// Link-local addresses (IPv4 169.254.0.0/16 too) and local-network
    /// addresses (10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, fc00::/7) are
    /// hidden whoever holds them; this PC's own show as its address.
    /// Loopback stays shown.
    #[test]
    fn link_local_and_local_network_addresses_are_hidden() {
        let own = Own {
            hardware: &[],
            adapters_read: true,
            names: &[],
            addresses: &[
                IpAddr::from([192, 168, 1, 20]),
                IpAddr::from([169, 254, 7, 7]),
                "fd00::20".parse().unwrap(),
            ],
        };
        for (destination, shown) in [
            // IPv4 link-local, and its edges.
            ("169.254.0.0", LINK_LOCAL_SHOWN),
            ("169.254.255.255", LINK_LOCAL_SHOWN),
            ("::ffff:169.254.1.2", LINK_LOCAL_SHOWN),
            ("169.253.255.255", "169.253.255.255"),
            ("169.255.0.0", "169.255.0.0"),
            // Local networks, and their edges.
            ("10.0.0.0", LOCAL_NETWORK_SHOWN),
            ("10.255.255.255", LOCAL_NETWORK_SHOWN),
            ("9.255.255.255", "9.255.255.255"),
            ("11.0.0.0", "11.0.0.0"),
            ("172.16.0.0", LOCAL_NETWORK_SHOWN),
            ("172.31.255.255", LOCAL_NETWORK_SHOWN),
            ("172.15.255.255", "172.15.255.255"),
            ("172.32.0.0", "172.32.0.0"),
            ("192.168.0.0", LOCAL_NETWORK_SHOWN),
            ("192.168.255.255", LOCAL_NETWORK_SHOWN),
            ("192.167.255.255", "192.167.255.255"),
            ("192.169.0.0", "192.169.0.0"),
            ("::ffff:10.1.2.3", LOCAL_NETWORK_SHOWN),
            ("::ffff:172.16.0.1", LOCAL_NETWORK_SHOWN),
            ("::FFFF:192.168.1.1", LOCAL_NETWORK_SHOWN),
            ("fc00::", LOCAL_NETWORK_SHOWN),
            (
                "fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                LOCAL_NETWORK_SHOWN,
            ),
            (
                "fbff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                "fbff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
            ),
            ("fe00::1", "fe00::1"),
            // This PC's own win.
            ("192.168.1.20", OWN_ADDRESS_SHOWN),
            ("::ffff:192.168.1.20", OWN_ADDRESS_SHOWN),
            ("169.254.7.7", OWN_ADDRESS_SHOWN),
            ("fd00::20", OWN_ADDRESS_SHOWN),
            ("192.168.1.21", LOCAL_NETWORK_SHOWN),
            // Loopback, as before.
            ("127.0.0.1", "127.0.0.1"),
            ("::1", "::1"),
        ] {
            assert_eq!(
                shareable_among(destination.into(), &own),
                shown,
                "{destination}"
            );
        }
    }

    /// Local-network addresses that are not this PC's, at the log sites.
    #[test]
    fn local_network_addresses_show_a_placeholder() {
        let made_up: [IpAddr; 4] = [
            IpAddr::from([10, 250, 251, 252]),
            IpAddr::from([172, 31, 250, 1]),
            IpAddr::from([192, 168, 254, 253]),
            "fdfe:dcba:9876:5432::1".parse().unwrap(),
        ];
        let own = own_addresses_from_windows();
        assert!(made_up.iter().all(|ip| !own.contains(ip)));
        let secrets: Vec<String> = made_up.iter().map(IpAddr::to_string).collect();
        let captured = captured(|| {
            for (i, ip) in made_up.into_iter().enumerate() {
                let label = format!("address {i}");
                winsock_to(ip, &label);
                reverse_look_up(ip, &label);
                let server = match ip {
                    IpAddr::V4(_) => ip.to_string(),
                    IpAddr::V6(_) => format!("[{ip}]"),
                };
                http_connect(&server, &label);
            }
        });
        let blocked = |what: &str| info(&format!("network: {what}"), LOCAL_NETWORK_SHOWN);
        assert_lines(
            &captured.lines,
            &[
                blocked("connect blocked"),
                blocked("datagram blocked"),
                blocked("bind blocked"),
                blocked("reverse lookup blocked"),
                blocked("HTTP connection blocked"),
            ],
            &secrets,
        );
        assert_kept_out(&captured, &secrets);
    }

    /// The adapters take milliseconds to read (they are many): they are read
    /// on a thread of their own.
    #[test]
    fn this_pcs_adapters_are_read_on_a_thread_of_their_own() {
        static ADAPTERS_HERE: OnceLock<Adapters> = OnceLock::new();
        static READ_ON: Mutex<Option<String>> = Mutex::new(None);
        static FAILURES: AtomicU8 = AtomicU8::new(0);
        fn read() -> Option<Adapters> {
            let name = std::thread::current().name().map(str::to_owned);
            *READ_ON.lock().unwrap_or_else(|e| e.into_inner()) = name;
            Some(Adapters::default())
        }
        let reader = read_early(&ADAPTERS_HERE, &FAILURES, read).expect("no thread");
        reader.join().unwrap();
        assert!(ADAPTERS_HERE.get().is_some(), "nothing read");
        let read_on = READ_ON.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert_eq!(read_on.as_deref(), Some("leonida net: this PC's adapters"));
    }

    /// A title thread never waits for the adapters' reader: until it is
    /// done, this PC's own addresses are not known, and the ranges still
    /// hold.
    #[test]
    fn a_title_thread_never_waits_for_the_adapters() {
        use std::sync::atomic::AtomicBool;

        static ADAPTERS_HERE: OnceLock<Adapters> = OnceLock::new();
        static STARTED: AtomicBool = AtomicBool::new(false);
        static RELEASE: AtomicBool = AtomicBool::new(false);
        static FAILURES: AtomicU8 = AtomicU8::new(0);
        fn slow() -> Option<Adapters> {
            STARTED.store(true, Ordering::SeqCst);
            while !RELEASE.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Some(Adapters {
                addresses: vec![IpAddr::from([192, 0, 2, 10])],
                hardware: Vec::new(),
            })
        }
        let reader = read_early(&ADAPTERS_HERE, &FAILURES, slow).expect("no thread");
        while !STARTED.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let (answer, answered) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let own = own_from(&[], &ADAPTERS_HERE);
            let _ = answer.send(own.addresses.len());
        });
        let during = answered.recv_timeout(std::time::Duration::from_secs(2));
        RELEASE.store(true, Ordering::SeqCst);
        reader.join().unwrap();
        assert_eq!(during, Ok(0), "waited for the reader");
        let after = own_from(&[], &ADAPTERS_HERE);
        assert_eq!(after.addresses, [IpAddr::from([192, 0, 2, 10])]);
    }

    /// What a log line shows for a single-label name while this PC's names
    /// could not be read.
    const NOT_CHECKED_SHOWN: &str = "(name not checked)";

    /// A destination with a port is judged, and shown, without it: in
    /// release builds too, where the port assertion is gone.
    #[test]
    fn ports_are_stripped_before_the_destination_is_judged() {
        for (given, host) in [
            ("192.168.1.5:80", "192.168.1.5"),
            ("192.0.2.5:80", "192.0.2.5"),
            ("[fe80::1]:443", "fe80::1"),
            ("[2001:db8::1]", "2001:db8::1"),
            ("host.example.invalid:443", "host.example.invalid"),
            ("host.example.invalid:", "host.example.invalid"),
            // No port: as given.
            ("2001:db8::1", "2001:db8::1"),
            ("fe80::1%12", "fe80::1%12"),
            ("host.example.invalid", "host.example.invalid"),
            ("host:8o", "host:8o"),
            ("(host not clear)", "(host not clear)"),
        ] {
            assert_eq!(without_port(given), host, "{given}");
        }
        let own = Own {
            hardware: &[],
            adapters_read: true,
            names: &own_forms(vec!["DESK-EXAMPLE".into()]),
            addresses: &[IpAddr::from([192, 0, 2, 10])],
        };
        for (destination, shown) in [
            ("192.168.1.5:80", LOCAL_NETWORK_SHOWN),
            ("[fe80::1]:443", LINK_LOCAL_SHOWN),
            ("192.0.2.10:3074", OWN_ADDRESS_SHOWN),
            ("desk-example:443", OWN_NAME_SHOWN),
            ("Desk-Example.lan:80", OWN_NAME_SHOWN),
            // Shown, without the port.
            ("192.0.2.5:80", "192.0.2.5"),
            ("host.example.invalid:443", "host.example.invalid"),
        ] {
            assert_eq!(
                shareable_among(destination.into(), &own),
                shown,
                "{destination}"
            );
        }
    }

    /// While this PC's names could not be read, a host name is not shown:
    /// a bare computer name is one label, and its dotted forms start with
    /// it. Kinds of request and placeholders are. Nothing read: the ranges
    /// still hold, a global IPv6 address is not checked, IPv4 is shown.
    #[test]
    fn names_are_not_checked_while_this_pcs_names_are_unread() {
        let unread = Own::default();
        for (destination, shown) in [
            ("desk-example", NOT_CHECKED_SHOWN),
            ("DESK-EXAMPLE.", NOT_CHECKED_SHOWN),
            ("desk-example:443", NOT_CHECKED_SHOWN),
            ("another_pc", NOT_CHECKED_SHOWN),
            ("desk-example.lan", NOT_CHECKED_SHOWN),
            ("www.example.invalid", NOT_CHECKED_SHOWN),
            // Kinds of request and placeholders, as today.
            ("(host not clear)", "(host not clear)"),
            ("access type 3", "access type 3"),
            ("WPAD/PAC", "WPAD/PAC"),
            // Addresses: the ranges need no read; the rest is shown.
            ("192.168.1.5", LOCAL_NETWORK_SHOWN),
            ("169.254.1.1", LINK_LOCAL_SHOWN),
            ("fe80::1", LINK_LOCAL_SHOWN),
            ("192.0.2.7", NOT_CHECKED_ADDRESS_SHOWN),
            ("2001:db8::7", NOT_CHECKED_ADDRESS_SHOWN),
        ] {
            assert_eq!(
                shareable_among(destination.into(), &unread),
                shown,
                "{destination}"
            );
        }
        // Once read, names are checked as usual.
        let read = Own {
            hardware: &[],
            adapters_read: true,
            names: &own_forms(vec!["DESK-EXAMPLE".into()]),
            addresses: &[],
        };
        for (destination, shown) in [
            ("desk-example", OWN_NAME_SHOWN),
            ("another-pc", "another-pc"),
            ("desk-example.lan", OWN_NAME_SHOWN),
        ] {
            assert_eq!(
                shareable_among(destination.into(), &read),
                shown,
                "{destination}"
            );
        }
    }

    /// A read that finds no name failed (Windows always gives a NetBIOS
    /// name): that call goes on without names, and the next call reads once
    /// more. If that finds none either, it is final, and one info line says
    /// so, naming nothing.
    #[test]
    fn a_failed_read_is_tried_once_more_on_the_next_call_and_said_once() {
        use std::sync::atomic::AtomicUsize;

        static NEVER: OnceLock<Vec<String>> = OnceLock::new();
        static NEVER_TRIES: AtomicU8 = AtomicU8::new(0);
        static NEVER_READS: AtomicUsize = AtomicUsize::new(0);
        fn never() -> Vec<String> {
            NEVER_READS.fetch_add(1, Ordering::Relaxed);
            Vec::new()
        }
        let lines = logged(|| {
            for call in 1..=3 {
                assert!(names_in(&NEVER, &NEVER_TRIES, never).is_empty());
                let reads = NEVER_READS.load(Ordering::Relaxed);
                assert_eq!(reads, call.min(2), "reads after call {call}");
            }
        });
        assert_eq!(
            lines,
            [info(
                "network: this PC's names could not be read; host names are \
                 logged as (name not checked), and the title's debug output is \
                 not cleared of names",
                ""
            )]
        );

        static LATE: OnceLock<Vec<String>> = OnceLock::new();
        static LATE_TRIES: AtomicU8 = AtomicU8::new(0);
        static LATE_READS: AtomicUsize = AtomicUsize::new(0);
        fn late() -> Vec<String> {
            match LATE_READS.fetch_add(1, Ordering::Relaxed) {
                0 => Vec::new(),
                _ => own_forms(vec!["DESK-EXAMPLE".into()]),
            }
        }
        let names = own_forms(vec!["DESK-EXAMPLE".into()]);
        let lines = logged(|| {
            assert!(names_in(&LATE, &LATE_TRIES, late).is_empty(), "call 1");
            assert_eq!(names_in(&LATE, &LATE_TRIES, late), names, "call 2");
            assert_eq!(names_in(&LATE, &LATE_TRIES, late), names, "call 3");
        });
        assert_eq!(LATE_READS.load(Ordering::Relaxed), 2, "reads");
        assert!(lines.is_empty(), "{lines:?}");
    }

    /// Carrier-grade NAT (100.64.0.0/10) and old site-local IPv6
    /// (fec0::/10) are local networks too.
    #[test]
    fn carrier_grade_nat_and_site_local_addresses_are_local_network() {
        let own = Own {
            hardware: &[],
            adapters_read: true,
            names: &own_forms(vec!["DESK-EXAMPLE".into()]),
            addresses: &[],
        };
        for (destination, shown) in [
            ("100.64.0.0", LOCAL_NETWORK_SHOWN),
            ("100.127.255.255", LOCAL_NETWORK_SHOWN),
            ("100.100.1.1", LOCAL_NETWORK_SHOWN),
            ("::ffff:100.64.0.1", LOCAL_NETWORK_SHOWN),
            ("100.63.255.255", "100.63.255.255"),
            ("100.128.0.0", "100.128.0.0"),
            ("fec0::", LOCAL_NETWORK_SHOWN),
            ("fec0::1", LOCAL_NETWORK_SHOWN),
            (
                "feff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                LOCAL_NETWORK_SHOWN,
            ),
            ("febf:ffff::1", LINK_LOCAL_SHOWN),
            ("ff02::1", "ff02::1"),
        ] {
            assert_eq!(
                shareable_among(destination.into(), &own),
                shown,
                "{destination}"
            );
        }
    }

    /// An address written after a label (`IPv6:`, `src:`) or after a dot,
    /// or with a port after a dot, is still found.
    #[test]
    fn scrub_finds_addresses_after_labels_and_dots() {
        let own = Own {
            hardware: &[],
            adapters_read: true,
            names: &own_forms(vec!["DESK-EXAMPLE".into()]),
            addresses: &[
                IpAddr::from([192, 0, 2, 10]),
                "2001:db8:1:2::10".parse().unwrap(),
                "fe80::abcd".parse().unwrap(),
            ],
        };
        for (text, scrubbed) in [
            ("IPv6:2001:db8:1:2::10", "IPv6:(this PC's address)"),
            ("src:fe80::abcd", "src:(this PC's address)"),
            ("Interface:fe80::1", "Interface:(link-local address)"),
            ("Source:2001:db8:1:2::99", "Source:(this PC's network)"),
            ("id:fd00::1", "id:(local network address)"),
            (
                "Connecting...192.168.1.5",
                "Connecting...(local network address)",
            ),
            ("host.192.168.1.5", "host.(local network address)"),
            ("192.168.1.5.3074", "(local network address).3074"),
            ("to 192.0.2.10.5", "to (this PC's address).5"),
            // A port has five digits at most; with more, the run goes.
            ("192.168.1.5.12345", "(local network address).12345"),
            ("192.168.1.5:12345", "(local network address):12345"),
            ("192.168.1.5.123456", "(local network address)"),
            ("192.168.1.5:123456", "(local network address)"),
        ] {
            assert_eq!(scrub_among(text, &own), scrubbed, "{text}");
        }
        // Nothing hidden in them: as written.
        for text in ["version 10.0.26300.1", "public 2001:db8:1:3::99"] {
            let scrubbed = scrub_among(text, &own);
            assert!(matches!(scrubbed, Cow::Borrowed(t) if t == text), "{text}");
        }
    }

    /// What the log shows instead of one of this PC's hardware addresses.
    const OWN_HARDWARE_SHOWN: &str = "(this PC's hardware address)";

    /// Starts the read of this PC's adapters, as loading the title does
    /// ([`module`]), and waits for it: tests that look for this PC's own
    /// addresses need it done.
    fn adapters_known() {
        read_own_early();
        let start = std::time::Instant::now();
        while ADAPTERS.get().is_none() {
            assert!(start.elapsed().as_secs() < 10, "adapters never read");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// The hardware addresses of this PC's network cards, read here with
    /// another call than the code under test makes.
    fn own_hardware_from_windows() -> Vec<[u8; 6]> {
        use windows_sys::Win32::NetworkManagement::IpHelper::{
            FreeMibTable, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2,
        };
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        // SAFETY: the host allocates the table; it is freed below.
        assert_eq!(unsafe { GetIfTable2(&mut table) }, 0);
        // SAFETY: the table holds `NumEntries` rows.
        let rows = unsafe {
            std::slice::from_raw_parts(
                (&raw const (*table).Table).cast::<MIB_IF_ROW2>(),
                (*table).NumEntries as usize,
            )
        };
        let mut hardware = Vec::new();
        for row in rows {
            // Bit 0: a network card, not a virtual interface.
            let card = row.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
            let mac = <[u8; 6]>::try_from(&row.PhysicalAddress[..6]).unwrap();
            if card && row.PhysicalAddressLength == 6 && mac != [0; 6] && !hardware.contains(&mac) {
                hardware.push(mac);
            }
        }
        // SAFETY: allocated by `GetIfTable2`, not used after.
        unsafe { FreeMibTable(table.cast()) };
        hardware
    }

    /// `mac` as text is written: `AA-BB-CC-DD-EE-FF`, `aa:bb:cc:dd:ee:ff`,
    /// `AABBCCDDEEFF`, `aabb.ccdd.eeff` (made here, not by the code under
    /// test).
    fn written_hardware(mac: [u8; 6]) -> [String; 4] {
        let hex: Vec<String> = mac.iter().map(|b| format!("{b:02x}")).collect();
        [
            hex.join("-").to_uppercase(),
            hex.join(":"),
            hex.concat().to_uppercase(),
            format!(
                "{}{}.{}{}.{}{}",
                hex[0], hex[1], hex[2], hex[3], hex[4], hex[5]
            ),
        ]
    }

    /// Kinds of request our code words (`any`, `WINHTTP_OPTION_PROXY`) are
    /// never names: shown as they are, even while this PC's names are unread.
    #[test]
    fn kinds_of_request_are_never_judged_as_names() {
        let unread = Own::default();
        for kind in ["any", "WINHTTP_OPTION_PROXY", "WPAD/PAC", "access type 3"] {
            let shown = shown_as(Destination::Kind(kind.into()), &unread);
            assert_eq!(shown, kind);
        }
        let host = shown_as(Destination::Host("any".into()), &unread);
        assert_eq!(host, NOT_CHECKED_SHOWN);
    }

    /// This PC's hardware addresses in debug output, however written.
    #[test]
    fn scrub_hides_this_pcs_hardware_addresses_as_written() {
        let hardware = [[0x0a, 0x1b, 0x2c, 0x3d, 0x4e, 0x5f]];
        assert_eq!(
            hardware_forms(&hardware),
            [
                "0a-1b-2c-3d-4e-5f",
                "0a:1b:2c:3d:4e:5f",
                "0a1b2c3d4e5f",
                "0a1b.2c3d.4e5f"
            ]
        );
        let own = Own {
            hardware: &hardware_forms(&hardware),
            adapters_read: true,
            ..Own::default()
        };
        for (text, scrubbed) in [
            (
                "mac 0A-1B-2C-3D-4E-5F up",
                "mac (this PC's hardware address) up",
            ),
            (
                "mac=0a:1b:2c:3d:4e:5f;",
                "mac=(this PC's hardware address);",
            ),
            ("MAC:0A1B2C3D4E5F", "MAC:(this PC's hardware address)"),
            (
                "cisco 0a1b.2c3d.4e5f.",
                "cisco (this PC's hardware address).",
            ),
            (
                "uuid 1b4e28ba-2fa1-11d2-883f-0a1b2c3d4e5f",
                "uuid 1b4e28ba-2fa1-11d2-883f-(this PC's hardware address)",
            ),
        ] {
            assert_eq!(scrub_among(text, &own), scrubbed, "{text}");
        }
        for text in ["x0a1b2c3d4e5f", "0a1b2c3d4e5f00", "nothing here"] {
            let scrubbed = scrub_among(text, &own);
            assert!(matches!(scrubbed, Cow::Borrowed(t) if t == text), "{text}");
        }
    }

    /// Times [`scrub_among`] on lines of made-up debug output (text, a hex
    /// dump with ':', dotted numbers) of 100 to 4,000 bytes, with made-up
    /// names, addresses and hardware addresses. By hand, in an optimized
    /// build: `cargo test -p leonida-hle --release --lib -- --ignored
    /// --nocapture scrub_is_timed`.
    #[test]
    #[ignore = "a timing, not a check"]
    fn scrub_is_timed() {
        let names = own_forms(vec![
            "DESK-EXAMPLE".into(),
            "desk-example.corp.example.invalid".into(),
            "DESK-EXAMPLE-NB".into(),
            "desk-example-phys.corp.example.invalid".into(),
        ]);
        let addresses: Vec<IpAddr> = (1..=11u8)
            .map(|i| IpAddr::from([192, 0, 2, i]))
            .chain((1..=11u8).map(|i| IpAddr::from([0x2001, 0xdb8, 0, 0, 0, 0, 0, u16::from(i)])))
            .collect();
        let macs: Vec<[u8; 6]> = (1..=10).map(|i| [0x02, 0, 0x5e, 0x10, 0x20, i]).collect();
        let hardware = hardware_forms(&macs);
        let own = Own {
            names: &names,
            addresses: &addresses,
            hardware: &hardware,
            adapters_read: true,
        };
        eprintln!(
            "scrub: {} names, {} addresses, {} hardware forms",
            names.len(),
            addresses.len(),
            hardware.len()
        );
        let lines = [
            (
                "text",
                "Loading texture pack 42 from cache, frame 1234 took 16.7 ms; peer 203.0.113.5 ok. ",
            ),
            ("hex dump", "de:ad:be:ef:"),
            ("dotted numbers", "1..2..3..4.."),
        ];
        for (kind, unit) in lines {
            for len in [100, 1000, 2000, 4000] {
                let line = &unit.repeat(len / unit.len() + 1)[..len];
                let calls = (400_000 / len).max(20);
                let mut took: Vec<std::time::Duration> = (0..calls)
                    .map(|_| {
                        let start = std::time::Instant::now();
                        std::hint::black_box(scrub_among(std::hint::black_box(line), &own));
                        start.elapsed()
                    })
                    .collect();
                took.sort();
                eprintln!(
                    "scrub, {kind}, {len} bytes: min {:?}, median {:?}, p99 {:?} over {calls} calls",
                    took[0],
                    took[calls / 2],
                    took[calls * 99 / 100]
                );
            }
        }
    }

    /// What the log shows for a global IPv6 address while this PC's adapters
    /// are not read, and for a hardware address not known as this PC's.
    const NOT_CHECKED_ADDRESS_SHOWN: &str = "(address not checked)";
    const HARDWARE_SHOWN: &str = "(hardware address)";

    /// Until this PC's adapters are read, or if the read failed, its own
    /// addresses and network are not known: a global IPv6 address and a
    /// public IPv4 address (a PC without NAT holds one) show as not checked.
    /// The ranges still hold.
    #[test]
    fn global_addresses_are_not_checked_while_the_adapters_are_unread() {
        let names = own_forms(vec!["DESK-EXAMPLE".into()]);
        let unread = Own {
            names: &names,
            ..Own::default()
        };
        for (destination, shown) in [
            ("2001:db8::7", NOT_CHECKED_ADDRESS_SHOWN),
            ("2600:1f18::1", NOT_CHECKED_ADDRESS_SHOWN),
            ("[2001:db8::7]:443", NOT_CHECKED_ADDRESS_SHOWN),
            ("fd00::1", LOCAL_NETWORK_SHOWN),
            ("fe80::1", LINK_LOCAL_SHOWN),
            ("192.0.2.7", NOT_CHECKED_ADDRESS_SHOWN),
            ("::ffff:192.0.2.7", NOT_CHECKED_ADDRESS_SHOWN),
            ("203.0.113.5:443", NOT_CHECKED_ADDRESS_SHOWN),
            ("10.1.2.3", LOCAL_NETWORK_SHOWN),
            ("100.64.0.1", LOCAL_NETWORK_SHOWN),
            ("169.254.1.1", LINK_LOCAL_SHOWN),
            ("ff02::1", "ff02::1"),
            ("::1", "::1"),
            ("127.0.0.1", "127.0.0.1"),
            ("0.0.0.0", "0.0.0.0"),
            ("255.255.255.255", "255.255.255.255"),
            ("224.0.0.1", "224.0.0.1"),
            ("desk-example", OWN_NAME_SHOWN),
        ] {
            assert_eq!(
                shareable_among(destination.into(), &unread),
                shown,
                "{destination}"
            );
        }
        let read = Own {
            adapters_read: true,
            ..unread
        };
        assert_eq!(shareable_among("2001:db8::7".into(), &read), "2001:db8::7");
        assert_eq!(shareable_among("192.0.2.7".into(), &read), "192.0.2.7");
        let text = "peer 2001:db8::7 or 203.0.113.5 up";
        assert_eq!(
            scrub_among(text, &unread),
            "peer (address not checked) or (address not checked) up"
        );
        assert!(matches!(scrub_among(text, &read), Cow::Borrowed(t) if t == text));
    }

    /// Any hardware address in debug output is hidden, this PC's or not: a
    /// known one of this PC's as its own, any other as a hardware address.
    /// Only one that stands alone, not a group in a longer run (a dump).
    #[test]
    fn scrub_hides_every_hardware_address() {
        let hardware = hardware_forms(&[[0x0a, 0x1b, 0x2c, 0x3d, 0x4e, 0x5f]]);
        let own = Own {
            hardware: &hardware,
            adapters_read: true,
            ..Own::default()
        };
        for (text, scrubbed) in [
            (
                "mine 0a:1b:2c:3d:4e:5f",
                "mine (this PC's hardware address)",
            ),
            ("other 00-11-22-33-44-55.", "other (hardware address)."),
            ("other AA:BB:CC:DD:EE:FF;", "other (hardware address);"),
            ("other 001122334455", "other (hardware address)"),
            ("other aabb.ccdd.eeff", "other (hardware address)"),
            ("other 0a:1b:2c:3d:4e:5e", "other (hardware address)"),
        ] {
            assert_eq!(scrub_among(text, &own), scrubbed, "{text}");
        }
        for text in [
            "0a:1b:2c:3d:4e",
            "00112233445",
            "0011223344556",
            "g01122334455",
            "aabb.ccdd.eef",
            "00-11-22:33-44-55",
            "de:ad:be:ef:de:ad:be:ef",
            "aa-bb-cc-dd-ee-ff-00",
        ] {
            let scrubbed = scrub_among(text, &own);
            assert!(matches!(scrubbed, Cow::Borrowed(t) if t == text), "{text}");
        }
        assert_eq!(HARDWARE_SHOWN, "(hardware address)");
    }

    /// A failed read of the adapters is said once, at the second failure,
    /// naming nothing.
    #[test]
    fn a_failed_adapter_read_is_said_once() {
        use std::sync::atomic::AtomicUsize;

        static CELL: OnceLock<Adapters> = OnceLock::new();
        static FAILURES: AtomicU8 = AtomicU8::new(0);
        static READS: AtomicUsize = AtomicUsize::new(0);
        fn fail() -> Option<Adapters> {
            READS.fetch_add(1, Ordering::Relaxed);
            None
        }
        let lines = logged(|| {
            for _ in 0..3 {
                fill(&CELL, &FAILURES, fail);
            }
        });
        assert_eq!(READS.load(Ordering::Relaxed), 3, "reads");
        assert!(CELL.get().is_none());
        assert_eq!(
            lines,
            [info(
                "network: this PC's adapters could not be read; global IPv6 and \
                 public IPv4 addresses are logged as (address not checked)",
                ""
            )]
        );
    }

    /// After a failed read of the adapters, the next call starts one more
    /// read, on a thread of its own; no call waits for it.
    #[test]
    fn a_failed_adapter_read_is_tried_once_more() {
        use std::sync::atomic::AtomicUsize;

        static CELL: OnceLock<Adapters> = OnceLock::new();
        static FAILURES: AtomicU8 = AtomicU8::new(0);
        static AGAIN: AtomicBool = AtomicBool::new(false);
        static READS: AtomicUsize = AtomicUsize::new(0);
        fn late() -> Option<Adapters> {
            match READS.fetch_add(1, Ordering::Relaxed) {
                0 => None,
                _ => Some(Adapters {
                    addresses: vec![IpAddr::from([192, 0, 2, 10])],
                    hardware: Vec::new(),
                }),
            }
        }
        // The first read, as the reader thread makes it, fails.
        fill(&CELL, &FAILURES, late);
        for _ in 0..3 {
            let _ = own_with(&[], &CELL, &FAILURES, &AGAIN, late);
        }
        let start = std::time::Instant::now();
        while CELL.get().is_none() {
            assert!(start.elapsed().as_secs() < 5, "not read again");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!(READS.load(Ordering::Relaxed), 2, "reads");
        let own = own_with(&[], &CELL, &FAILURES, &AGAIN, late);
        assert!(own.adapters_read);
        assert_eq!(own.addresses, [IpAddr::from([192, 0, 2, 10])]);
    }

    /// From each place in a run, `scrub` looks at no more than an address's
    /// length of text and hands the parser a few ends of it, whatever the
    /// text holds, so it stays linear: a long run of hex and ':' (a memory
    /// dump), of numbers and dots, of groups and dotted parts that make no
    /// address, or of glued addresses costs no more per byte than a short
    /// one. Counted (the bytes scanned and those parsed), not timed, so a
    /// busy machine changes nothing; `scrub_is_timed` times it by hand.
    #[test]
    fn scrub_stays_linear_on_long_runs() {
        let names = own_forms(vec!["DESK-EXAMPLE".into()]);
        let addresses = [IpAddr::from([192, 0, 2, 10])];
        let own = Own {
            names: &names,
            addresses: &addresses,
            hardware: &[],
            adapters_read: true,
        };
        let long = |unit: &str| unit.repeat(4000 / unit.len() + 1)[..4000].to_owned();
        for text in [
            long("de:ad:be:ef:"),
            long("0123abcd:"),
            long("1..2..3..4.."),
            long("12:34.56:78."),
            format!("::{}", long("1.")),
            long("Loading texture pack 42 from cache; peer 203.0.113.5 ok. "),
            // Dotted parts of hex after "::": no IPv4 part.
            long("1:2:3:4:5:6:7::aaaa.bbbb.cccc.dddd "),
            // Long groups and "::", eight groups and more.
            long("ffff:ffff:ffff:ffff::eeee:eeee:eeee:"),
            // IPv4 parts that do not parse.
            long("1:2:3:4:5:6::1.2.3.999 "),
            // Addresses found inside hidden ones.
            long("fe80::1:2:3:4:5:6:192.168.1.5 "),
            // Addresses glued to each other, to zones, to more digits.
            long("fe80::1.2.3.4.192.168.1.5"),
            long("192.168.1.5.192.168.1.6"),
            long("192.168.1.5192.168.1.6"),
            long("1192.168.1.5 192.168.1.253074 "),
            long("2001:db8::1:2:3:4:5:6:7:8"),
            long("fe80::1%12192.168.1.5"),
            long("fe80::1%eth0.192.168.1.5"),
            long("1111:2222:3333:4444:5555:6666:7777::1111.2222.3333.4444 "),
            // Eight long groups again and again: the most counted yet.
            long("1111:2222:3333:4444:5555:6666:7777:8888:"),
            // Octal parts of four characters, and runs of them.
            long("0300.0250.0001.0005 0300.0.02.0012 "),
            long("0377.0377.0377.0377."),
        ] {
            let what = &text[..24];
            SCANNED.with(|scanned| scanned.set(0));
            std::hint::black_box(scrub_among(&text, &own));
            let scanned = SCANNED.with(std::cell::Cell::get);
            assert!(scanned > 0, "{what:?}: nothing counted");
            // 231 per byte, from the code. A run is scanned once (1 a byte).
            // From each place in it, an IPv6 scan reads 45 bytes at most and
            // hands the parser two ends at most (`v6_at`), and an IPv4 scan
            // reads 19 at most (four parts of four characters, octal), then
            // four ends of them at most, each once for both its readings
            // (`v4_hidden_at`): 1 + 45 + 2 * 45 + 19 + 4 * 19 = 231.
            assert!(
                scanned <= 231 * text.len(),
                "{what:?}: {scanned} bytes looked at for {} bytes of text",
                text.len()
            );
        }
    }

    /// An IPv6 scan hands the parser two ends at most, each no longer than
    /// its reach, whatever follows "::" or the last ':': what the bound of
    /// `scrub_stays_linear_on_long_runs` stands on.
    #[test]
    fn an_ipv6_scan_parses_two_ends_at_most() {
        for text in [
            "1:2:3:4:5:6:7::aaaa.bbbb.cccc.dddd",
            "1111:2222:3333:4444:5555:6666:7777::1111.2222.3333.4444",
            "ffff:ffff:ffff:ffff::eeee:eeee:eeee:ffff",
            "1:2:3:4:5:6:7::8888:9",
            "1:2:3:4:5:6::1.2.3.999",
            "fe80::1:2:3:4:5:6:192.168.1.5",
            "::ffff:192.168.1.2555",
            "1:2:3:4:5:6:7:8:9",
        ] {
            SCANNED.with(|scanned| scanned.set(0));
            std::hint::black_box(v6_at(text));
            let scanned = SCANNED.with(std::cell::Cell::get);
            let reach = text.len().min(ADDRESS_MAX);
            assert!(scanned <= 3 * reach, "{text}: {scanned} bytes");
        }
    }

    /// From each place, `scrub` takes the longest address of at most 45
    /// characters, so one with more of an address's characters glued after
    /// it (':', '.', hex) is still found; what is glued after it (a zone,
    /// groups, digits) is hidden with it, but for a port after an IPv4 one
    /// and the '.' or ':' that end the run.
    #[test]
    fn scrub_takes_the_longest_address_and_its_zone() {
        let names = own_forms(vec!["DESK-EXAMPLE".into()]);
        let own = Own {
            names: &names,
            addresses: &[],
            hardware: &[],
            adapters_read: true,
        };
        let longest = "fe80:0000:0000:0000:0000:0000:192.168.100.200";
        assert_eq!(longest.len(), 45);
        for (text, scrubbed) in [
            (format!("{longest}:"), "(link-local address):"),
            // A port after the IPv4 part.
            (format!("at {longest}.7"), "at (link-local address).7"),
            (format!("{longest}a"), "(link-local address)"),
            // Eight groups, then ':' and more: no port after an IPv6
            // address without brackets.
            (
                "peer fe80:0:0:0:0:0:0:1:80 up".into(),
                "peer (link-local address) up",
            ),
            // Eight ':' ("::" at the end).
            (
                "ll fe80:1:2:3:4:5:6:: up".into(),
                "ll (link-local address) up",
            ),
            ("ll fe80::1%12 up".into(), "ll (link-local address) up"),
            ("ll fe80::1%eth0.".into(), "ll (link-local address)."),
            (
                "url [fe80::1%25eth0]:80".into(),
                "url [(link-local address)]:80",
            ),
            ("ula fd00::1%3".into(), "ula (local network address)"),
            (
                "glued fd00::1:abcdef".into(),
                "glued (local network address)",
            ),
            // A second "::" ends the address; the rest of the run goes too.
            ("two fe80::1::2 up".into(), "two (link-local address) up"),
        ] {
            assert_eq!(scrub_among(&text, &own), scrubbed, "{text}");
        }
    }

    /// Addresses glued to each other, to a zone, to more groups or to more
    /// digits, wherever the second one starts (after a digit or a dot too):
    /// the whole run goes, and no digit of any of them shows, whether this
    /// PC's adapters are read or not.
    #[test]
    fn scrub_hides_an_address_that_starts_inside_another() {
        let names = own_forms(vec!["DESK-EXAMPLE".into()]);
        let read = Own {
            names: &names,
            addresses: &[],
            hardware: &[],
            adapters_read: true,
        };
        let unread = Own {
            adapters_read: false,
            ..read
        };
        let glued = [
            "peer fe80::a:b:c:d:e:192.168.1.5 up",
            "peer fe80::aaaa:bbbb:cccc:dddd:1:10.20.30.40 up",
            "peer fe80::1:2:3:4:5:fd00:1:2:3:4:5:6:7 up",
            "via fe80::1%192.168.1.5 up",
            "via fe80::1.2.3.4.192.168.1.5 up",
            "via 192.168.1.5.192.168.1.6 up",
            "via 192.168.1.5192.168.1.6 up",
            "via 1192.168.1.5 up",
            "via 192.168.1.253074 up",
            "via fe80::1%12192.168.1.5 up",
            "via fe80::1%eth0.192.168.1.5 up",
        ];
        for (own, text) in glued
            .iter()
            .flat_map(|&text| [(&read, text), (&unread, text)])
        {
            let scrubbed = scrub_among(text, own);
            assert!(
                !scrubbed.contains(|c: char| c.is_ascii_digit()),
                "{text} (adapters read: {}): {scrubbed}",
                own.adapters_read
            );
        }
        // A global one with more groups than an address holds, while the
        // adapters are unread.
        let text = "peer 2001:db8::1:2:3:4:5:6:7:8 up";
        assert_eq!(scrub_among(text, &unread), "peer (address not checked) up");
    }

    /// A run of an address's characters with no hidden address in it stays
    /// as written: a memory dump, version numbers, times, a public IPv4
    /// address once the adapters are read.
    #[test]
    fn scrub_leaves_runs_without_a_hidden_address_as_written() {
        let names = own_forms(vec!["DESK-EXAMPLE".into()]);
        let addresses = [IpAddr::from([192, 0, 2, 10])];
        let own = Own {
            names: &names,
            addresses: &addresses,
            hardware: &[],
            adapters_read: true,
        };
        let dump = "de:ad:be:ef:".repeat(40);
        for text in [
            dump.as_str(),
            "0000:1111:2222:3333:4444:5555:6666:7777:8888:9999:aaaa:bbbb",
            "00007ff6a1b2c3d4:00000000:fffffffe deadbeef.cafebabe",
            "build 10.0.19041.1 (10.0.26100.2894) at 12:30:45.678",
            "OS 10.0.22631, driver 31.0.15.4601",
            "peer 203.0.113.5:443 and 8.8.8.8 ok",
        ] {
            let scrubbed = scrub_among(text, &own);
            assert!(matches!(scrubbed, Cow::Borrowed(t) if t == text), "{text}");
        }
    }

    /// Fail closed: a number that holds a hidden IPv4 address, after a digit
    /// or a dot, or with more digits after it, is hidden, even where it is a
    /// version number or another address.
    #[test]
    fn scrub_hides_numbers_that_hold_a_hidden_address() {
        let names = own_forms(vec!["DESK-EXAMPLE".into()]);
        let addresses = [IpAddr::from([192, 0, 2, 10])];
        let own = Own {
            names: &names,
            addresses: &addresses,
            hardware: &[],
            adapters_read: true,
        };
        for (text, scrubbed) in [
            ("1.192.0.2.10", "1.(this PC's address)"),
            (
                "1192.0.2.10 and 192.0.2.100",
                "(this PC's address) and (this PC's address)",
            ),
            ("build 6.10.0.1.4", "build 6.(local network address)"),
            ("v1.10.0.0.12", "v1.(local network address)"),
            (
                "version 2.1.192.168.0.1",
                "version 2.1.(local network address)",
            ),
        ] {
            assert_eq!(scrub_among(text, &own), scrubbed, "{text}");
        }
    }

    /// An IPv4 address written with leading zeros is judged as decimal
    /// numbers and as Windows' `inet_addr` reads it, a number with a leading
    /// 0 in octal (`010` is 8, `0300` is 192, and an 8 or a 9 makes no octal
    /// one): hidden if either reading is, whether the adapters are read or
    /// not, with the run and port rules of any address. Public in both
    /// readings, it shows once the adapters are read, as any public address
    /// does; with no reading (`0400` is 256), it is no address.
    #[test]
    fn scrub_hides_ipv4_addresses_written_with_leading_zeros() {
        let names = own_forms(vec!["DESK-EXAMPLE".into()]);
        let addresses = [IpAddr::from([192, 0, 2, 10])];
        let read = Own {
            names: &names,
            addresses: &addresses,
            hardware: &[],
            adapters_read: true,
        };
        let unread = Own {
            adapters_read: false,
            ..read
        };
        for own in [&read, &unread] {
            for (text, scrubbed) in [
                ("peer 192.168.001.005 up", "peer (local network address) up"),
                ("peer 010.000.000.001 up", "peer (local network address) up"),
                // 12.0.0.1 as decimal numbers, 10.0.0.1 in octal.
                ("peer 012.000.000.001 up", "peer (local network address) up"),
                ("me 192.000.002.010 up", "me (this PC's address) up"),
                (
                    "glued 1192.168.001.005 up",
                    "glued (local network address) up",
                ),
                (
                    "mapped ::ffff:192.168.001.005 up",
                    "mapped ::ffff:(local network address) up",
                ),
                // Octal parts of four characters: 192.168.1.5, and 192.0.2.10.
                ("peer 0300.0250.1.5 up", "peer (local network address) up"),
                (
                    "peer 0300.0250.001.005 up",
                    "peer (local network address) up",
                ),
                ("peer 0300.0250.01.05 up", "peer (local network address) up"),
                (
                    "peer 0300.0250.0001.0005 up",
                    "peer (local network address) up",
                ),
                ("me 0300.0.02.012 up", "me (this PC's address) up"),
                ("me 0300.0.02.0012 up", "me (this PC's address) up"),
            ] {
                let read = own.adapters_read;
                assert_eq!(scrub_among(text, own), scrubbed, "{text} (read: {read})");
            }
        }
        for (text, scrubbed) in [
            ("at 192.168.001.005:3074", "at (local network address):3074"),
            ("at 010.000.000.001.3074", "at (local network address).3074"),
            ("at 192.168.001.005.123456", "at (local network address)"),
            ("at 0300.0250.1.5:3074", "at (local network address):3074"),
            // 256 in octal, 400 as a decimal number: no reading.
            ("at 0400.0.0.1 up", "at 0400.0.0.1 up"),
        ] {
            assert_eq!(scrub_among(text, &read), scrubbed, "{text}");
        }
        // 1.2.3.4; 11.2.3.4 or 9.2.3.4; 8.8.8.8 (no octal reading).
        for text in [
            "peer 001.002.003.004 up",
            "peer 011.002.003.004 up",
            "peer 008.008.008.008 up",
        ] {
            let scrubbed = scrub_among(text, &read);
            assert!(matches!(scrubbed, Cow::Borrowed(t) if t == text), "{text}");
            assert_eq!(scrub_among(text, &unread), "peer (address not checked) up");
        }
    }

    #[test]
    fn get_proc_address_gets_the_shims_and_leaves_the_rest_to_the_host() {
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
        // SAFETY: System32's own DLL, NUL-terminated names.
        let module = unsafe { LoadLibraryA(c"iphlpapi.dll".as_ptr().cast()) };
        assert!(!module.is_null());
        for name in [
            c"IcmpSendEcho",
            c"IcmpSendEcho2",
            c"IcmpSendEcho2Ex",
            c"Icmp6SendEcho2",
        ] {
            let ours = crate::modules::kernel::GetProcAddress(module, name.as_ptr().cast());
            let expected = crate::registry::lookup("iphlpapi.dll", name.to_str().unwrap());
            assert_eq!(Some(ours as usize), expected, "{name:?}");
        }
        for name in [c"GetAdaptersInfo", c"IcmpCreateFile"] {
            let routed = crate::modules::kernel::GetProcAddress(module, name.as_ptr().cast());
            // SAFETY: as above.
            let host = unsafe { GetProcAddress(module, name.as_ptr().cast()) };
            assert_eq!(
                Some(routed as usize),
                host.map(|f| f as *const () as usize),
                "{name:?}"
            );
            assert!(!routed.is_null());
        }
    }

    #[test]
    fn icmp_off_the_machine_is_refused_without_sending() {
        let _serial = crate::tracing_test_lock();
        let off4 = [
            icmp_v4([8, 8, 8, 8]),
            icmp_v4([192, 168, 1, 1]),
            icmp_v4([0, 0, 0, 0]),
        ];
        let mut off6 = vec![
            sockaddr_in6([
                0x20, 0x01, 0x48, 0x60, 0x48, 0x60, 0, 0, 0, 0, 0, 0, 0, 0, 0x88, 0x88,
            ]),
            sockaddr_in6([0; 16]),
        ];
        // An IPv4-mapped address of a public host is still off the machine.
        off6.push(sockaddr_in6([
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 8, 8, 8, 8,
        ]));
        for dest4 in off4 {
            for sa in &off6 {
                let calls = refused_calls(dest4, sa.as_ptr(), std::ptr::null_mut(), 0);
                for (name, result, error, call_event) in calls {
                    // Read before the next call: this call's event is its
                    // own, checked and closed before the asserts.
                    let event_signaled = call_event.map(signaled);
                    if let Some(e) = call_event {
                        close_event(e);
                    }
                    assert_eq!(result, 0, "{name} must fail");
                    assert_eq!(error, NET_UNREACHABLE, "{name} error code");
                    assert_ne!(event_signaled, Some(false), "{name} event");
                }
            }
        }
    }

    #[test]
    fn icmp_to_a_missing_address_is_refused() {
        let _serial = crate::tracing_test_lock();
        let none = std::ptr::null_mut();
        let null = std::ptr::null();
        let result = Icmp6SendEcho2(
            none,
            none,
            null,
            null,
            std::ptr::null::<u8>(),
            std::ptr::null::<u8>(),
            null,
            0,
            null,
            std::ptr::null_mut(),
            0,
            0,
        );
        assert_eq!(result, 0);
        assert_eq!(last_error(), NET_UNREACHABLE);
    }

    /// Each shim, IPv4 and IPv6, lets a loopback destination through to the
    /// host. The ICMP handle is null, so the host fails the call with
    /// `ERROR_INVALID_PARAMETER` (87) and nothing is sent; a shim that
    /// refused loopback too would answer 1231 instead.
    #[test]
    fn every_icmp_shim_passes_loopback_to_the_host() {
        let _serial = crate::tracing_test_lock();
        const INVALID_PARAMETER: u32 = 87;
        let mut loopback6 = [0u8; 16];
        loopback6[15] = 1;
        let sa6 = sockaddr_in6(loopback6);
        let calls = refused_calls(
            icmp_v4([127, 0, 0, 1]),
            sa6.as_ptr(),
            std::ptr::null_mut(),
            0,
        );
        for (name, result, error, call_event) in calls {
            if let Some(e) = call_event {
                close_event(e);
            }
            assert_eq!(result, 0, "{name} fails on a null handle");
            assert_eq!(error, INVALID_PARAMETER, "{name} must reach the host");
        }
    }

    #[test]
    fn a_refused_async_echo_does_not_leave_its_event_waiting() {
        let _serial = crate::tracing_test_lock();
        let sa = sockaddr_in6([0x20, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
        let calls = refused_calls(icmp_v4([8, 8, 8, 8]), sa.as_ptr(), std::ptr::null_mut(), 0);
        for (index, (name, result, error, call_event)) in calls.into_iter().enumerate() {
            // Each async call had a fresh event: check it, then close it.
            let event_signaled = call_event.map(signaled);
            if let Some(e) = call_event {
                close_event(e);
            }
            assert_eq!(result, 0, "{name}");
            assert_eq!(error, NET_UNREACHABLE, "{name} error code");
            if index == 0 {
                assert_eq!(event_signaled, None, "{name} is synchronous");
            } else {
                assert_eq!(
                    event_signaled,
                    Some(true),
                    "{name} left its event unsignaled"
                );
            }
        }
    }

    /// A loopback destination is let through to the host, not refused:
    /// the decision the shims make, `icmp_allowed` on [`ipv4`]/[`ipv6`]
    /// of the destination as each shim reads it. A real echo to the
    /// host needs a handle from `IcmpCreateFile`, the host's own call.
    #[test]
    fn a_loopback_echo_is_let_through_to_the_host() {
        let _serial = crate::tracing_test_lock();
        for dest in [[127, 0, 0, 1], [127, 9, 9, 9]] {
            assert!(
                icmp_allowed("t", ipv4(icmp_v4(dest))),
                "{dest:?} must reach the host"
            );
        }
        // ::1, and ::ffff:127.0.0.1 / ::ffff:127.9.9.9 as `sockaddr_in6` bytes.
        let mut mapped1 = [0u8; 16];
        mapped1[10..12].copy_from_slice(&[0xff, 0xff]);
        mapped1[12..].copy_from_slice(&[127, 0, 0, 1]);
        let mut mapped9 = mapped1;
        mapped9[12..].copy_from_slice(&[127, 9, 9, 9]);
        for ip in [
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
            mapped1,
            mapped9,
        ] {
            let sa = sockaddr_in6(ip);
            assert!(
                icmp_allowed("t", ipv6(sa.as_ptr())),
                "{ip:?} must reach the host"
            );
        }
        // The same path refuses what is off the machine.
        assert!(!icmp_allowed("t", ipv4(icmp_v4([8, 8, 8, 8]))));
        let public6 = sockaddr_in6([0x20, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
        assert!(!icmp_allowed("t", ipv6(public6.as_ptr())));
    }

    const SENTINEL: u32 = 0xffff_ffff;

    /// Words in the reply buffers of the test below (48 bytes).
    const REPLY_WORDS: usize = 12;

    /// A refused echo writes `IP_DEST_NET_UNREACHABLE` (11002) at the
    /// `Status` field of the reply (byte 4 of an `ICMP_ECHO_REPLY`, byte 28
    /// of an `ICMPV6_ECHO_REPLY_LH`) and nothing else; a buffer that stops
    /// short of it, or a null one, is left alone.
    #[test]
    fn a_refused_echo_writes_its_status_where_the_reply_has_one() {
        let _serial = crate::tracing_test_lock();
        // The offsets are written out from the Win32 layout, not taken from
        // the shim's own constants, so a wrong constant is caught here.
        assert_eq!((ICMP_STATUS_OFFSET, ICMP6_STATUS_OFFSET), (4, 28));
        let none = std::ptr::null_mut();
        let null = std::ptr::null();
        let dest4 = icmp_v4([8, 8, 8, 8]);
        let sa6 = sockaddr_in6([0x20, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
        let mut replies: Vec<([u32; REPLY_WORDS], &'static str, u32, Option<Handle>, usize)> =
            Vec::new();
        let mut reply = [SENTINEL; REPLY_WORDS];
        let result = IcmpSendEcho(none, dest4, null, 0, null, reply.as_mut_ptr().cast(), 48, 0);
        replies.push((reply, "IcmpSendEcho", result, None, 4));
        let mut reply = [SENTINEL; REPLY_WORDS];
        let echo2_event = event();
        let result = IcmpSendEcho2(
            none,
            echo2_event,
            null,
            null,
            dest4,
            null,
            0,
            null,
            reply.as_mut_ptr().cast(),
            48,
            0,
        );
        replies.push((reply, "IcmpSendEcho2", result, Some(echo2_event), 4));
        let mut reply = [SENTINEL; REPLY_WORDS];
        let echo2ex_event = event();
        let result = IcmpSendEcho2Ex(
            none,
            echo2ex_event,
            null,
            null,
            0,
            dest4,
            null,
            0,
            null,
            reply.as_mut_ptr().cast(),
            48,
            0,
        );
        replies.push((reply, "IcmpSendEcho2Ex", result, Some(echo2ex_event), 4));
        let mut reply = [SENTINEL; REPLY_WORDS];
        let echo6_event = event();
        let result = Icmp6SendEcho2(
            none,
            echo6_event,
            null,
            null,
            std::ptr::null::<u8>(),
            sa6.as_ptr(),
            null,
            0,
            null,
            reply.as_mut_ptr().cast(),
            48,
            0,
        );
        replies.push((reply, "Icmp6SendEcho2", result, Some(echo6_event), 28));
        for (reply, name, result, call_event, offset) in replies {
            let event_signaled = call_event.map(signaled);
            if let Some(e) = call_event {
                close_event(e);
            }
            assert_eq!(result, 0, "{name} must fail");
            assert_ne!(event_signaled, Some(false), "{name} event");
            let mut expected = [SENTINEL; REPLY_WORDS];
            expected[offset / 4] = IP_DEST_NET_UNREACHABLE;
            assert_eq!(reply[offset / 4], IP_DEST_NET_UNREACHABLE, "{name} Status");
            assert_eq!(reply, expected, "{name} outside Status");
        }
        // Smaller than a Status, or null: nothing written, still refused.
        let mut reply = [SENTINEL; REPLY_WORDS];
        let result = IcmpSendEcho(none, dest4, null, 0, null, reply.as_mut_ptr().cast(), 7, 0);
        assert_eq!(result, 0);
        assert_eq!(last_error(), NET_UNREACHABLE);
        assert_eq!(reply, [SENTINEL; REPLY_WORDS]);
        let result = Icmp6SendEcho2(
            none,
            std::ptr::null_mut(),
            null,
            null,
            std::ptr::null::<u8>(),
            sa6.as_ptr(),
            null,
            0,
            null,
            reply.as_mut_ptr().cast(),
            31,
            0,
        );
        assert_eq!(result, 0);
        assert_eq!(last_error(), NET_UNREACHABLE);
        assert_eq!(reply, [SENTINEL; REPLY_WORDS]);
        let result = IcmpSendEcho(none, dest4, null, 0, null, std::ptr::null_mut(), 16, 0);
        assert_eq!(result, 0);
        assert_eq!(last_error(), NET_UNREACHABLE);
    }

    #[test]
    fn loopback_destinations_are_the_only_ones_let_through() {
        let _serial = crate::tracing_test_lock();
        assert!(icmp_allowed("t", Some(IpAddr::from([127, 0, 0, 1]))));
        assert!(icmp_allowed("t", Some(IpAddr::from([127, 9, 9, 9]))));
        assert!(icmp_allowed("t", Some("::1".parse().unwrap())));
        assert!(icmp_allowed("t", Some("::ffff:127.0.0.1".parse().unwrap())));
        assert!(!icmp_allowed("t", Some(IpAddr::from([10, 0, 0, 1]))));
        assert!(!icmp_allowed("t", None));
    }
}
