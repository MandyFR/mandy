//! The fingerprint of the compatibility DLL ([`super::direct`]): its SHA-256,
//! read through Windows' own hashing (CNG) from the handle we keep open on it,
//! a piece at a time. Only the build the launcher installs is taken.
//!
//! Adapted from skuza-oss/vodka (`dlss/nr/runtime/digest.rs` @ 926b76cb0,
//! GPL-3.0-or-later).

use std::io::Read;

use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_HASH_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash,
    BCryptHashData,
};

/// The compatibility build 310.9.16.0, as the launcher's `dlss-nr-compat` package takes it
/// out of its pinned archive (`launcher/src-tauri/src/runtimes.rs`).
const COMPAT_310_9_16: &str = "CDFA6C1EC784867182164C7836F324F087B5C9F374D0C9FE46F54999FEABF3ED";

/// The fingerprint is one we load: upper-case hex, as [`sha256`] gives it.
pub(super) fn known(digest: &str) -> bool {
    digest == COMPAT_310_9_16
}

struct Hash(BCRYPT_HASH_HANDLE);

impl Drop for Hash {
    fn drop(&mut self) {
        // SAFETY: the handle `BCryptCreateHash` gave, destroyed once.
        unsafe { BCryptDestroyHash(self.0) };
    }
}

/// The SHA-256 of all `reader` gives, in upper-case hex; none where a read or
/// the hashing fails.
pub(super) fn sha256(mut reader: impl Read) -> Option<String> {
    let mut raw: BCRYPT_HASH_HANDLE = std::ptr::null_mut();
    // SAFETY: the system's SHA-256 handle (Windows 10 and later); CNG keeps
    // its own hash object; no key.
    if unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut raw, std::ptr::null_mut(), 0, std::ptr::null(), 0, 0) }
        < 0
    {
        return None;
    }
    let hash = Hash(raw);
    let mut piece = vec![0u8; 256 << 10];
    loop {
        let len = reader.read(&mut piece).ok()?;
        if len == 0 {
            break;
        }
        // SAFETY: the first `len` bytes were just read.
        if unsafe { BCryptHashData(hash.0, piece.as_ptr(), len as u32, 0) } < 0 {
            return None;
        }
    }
    let mut bytes = [0u8; 32];
    // SAFETY: a SHA-256 hash and its 32 bytes.
    if unsafe { BCryptFinishHash(hash.0, bytes.as_mut_ptr(), 32, 0) } < 0 {
        return None;
    }
    Some(bytes.iter().map(|b| format!("{b:02X}")).collect())
}

#[cfg(test)]
mod tests {
    use super::{known, sha256};

    #[test]
    fn only_the_launchers_build_is_known() {
        let pinned = "CDFA6C1EC784867182164C7836F324F087B5C9F374D0C9FE46F54999FEABF3ED";
        assert!(known(pinned));
        assert!(!known(&pinned[..63]));
        assert!(!known(&pinned.to_ascii_lowercase()));
        // NVIDIA's signed DLL is for NGX, not for this loader.
        assert!(!known("2BC19BC09A7B89DD44F73E2AC0108FCC586E2154BDD0830F242F4F040E28789F"));
    }

    #[test]
    fn the_digest_is_sha256() {
        assert_eq!(sha256(&b"abc"[..]).unwrap(), "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD");
        // Longer than one piece: a million times 'a'.
        let mut data = vec![b'a'; 1_000_000];
        assert_eq!(sha256(&data[..]).unwrap(), "CDC76E5C9914FB9281A1C7E284D73E67F1809A48A497200E046D39CCC7112CD0");
        data[999_999] ^= 1;
        assert!(!known(&sha256(&data[..]).unwrap()));
    }
}
