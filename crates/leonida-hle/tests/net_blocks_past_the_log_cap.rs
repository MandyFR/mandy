//! The log lists at most 256 blocked destinations; the guard does not stop
//! there. A process of its own, so the process-wide list of logged
//! destinations starts empty and fills up here. Name lookups are left out:
//! if the guard ever let one through, it would ask a real DNS server.

use leonida_hle::modules::net::{WinHttpConnect, connect};
use windows_sys::Win32::Foundation::GetLastError;

const SOCKET_ERROR: i32 = -1;
const INVALID_SOCKET: usize = !0;
const WSAENETUNREACH: i32 = 10051;
const ERROR_WINHTTP_CANNOT_CONNECT: u32 = 12029;
/// More than the log lists.
const DESTINATIONS: u32 = 300;

#[link(name = "ws2_32")]
unsafe extern "system" {
    fn WSAGetLastError() -> i32;
}

/// A `sockaddr_in`.
fn v4(ip: [u8; 4], port: u16) -> [u8; 16] {
    let mut a = [0u8; 16];
    a[..2].copy_from_slice(&2u16.to_le_bytes());
    a[2..4].copy_from_slice(&port.to_be_bytes());
    a[4..8].copy_from_slice(&ip);
    a
}

#[test]
fn calls_past_the_last_logged_destination_stay_blocked() {
    for i in 0..DESTINATIONS {
        let server: Vec<u16> = format!("h{i}.example.invalid")
            .encode_utf16()
            .chain([0])
            .collect();
        // A null session: were the call let through, the host would refuse it
        // before going anywhere.
        let session = std::ptr::null_mut();
        assert!(
            WinHttpConnect(session, server.as_ptr(), 443, 0).is_null(),
            "WinHTTP connect {i}"
        );
        // SAFETY: no pointers.
        let error = unsafe { GetLastError() };
        assert_eq!(error, ERROR_WINHTTP_CANNOT_CONNECT, "WinHTTP connect {i}");

        // 198.18.0.0/15, kept for benchmarks, on an invalid socket: were the
        // call let through, the host would refuse the socket.
        let [_, _, high, low] = i.to_be_bytes();
        let to = v4([198, 18, high, low], 443);
        assert_eq!(
            connect(INVALID_SOCKET, to.as_ptr(), 16),
            SOCKET_ERROR,
            "Winsock connect {i}"
        );
        // SAFETY: no pointers.
        let error = unsafe { WSAGetLastError() };
        assert_eq!(error, WSAENETUNREACH, "Winsock connect {i}");
    }
}
