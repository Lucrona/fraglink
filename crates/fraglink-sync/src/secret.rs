//! At-rest protection for the device token in the local settings table.
//!
//! On Windows the token is encrypted with DPAPI (`CryptProtectData`, current
//! user scope): the stored blob only decrypts for the same Windows account on
//! the same PC, so copying `fraglink.db` elsewhere doesn't leak the token.
//! Elsewhere (Linux dev/preview builds) it is stored as-is, marked `plain:`.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;

/// What a stored token turned out to be.
#[derive(Clone, PartialEq, Eq)]
pub enum TokenRead {
    /// Stored the way this platform stores it.
    Protected(String),
    /// Written by an older version: store it again with [`protect`].
    LegacyPlain(String),
    /// Corrupt, or can't be decrypted here.
    Invalid,
}

/// A stored sign-in brought back at startup (see [`restore`]).
#[derive(Clone, PartialEq, Eq)]
pub struct Restored {
    pub token: String,
    /// New value for the stored setting (`""` clears it); `None` leaves it alone.
    pub store: Option<String>,
    /// False: signed in for this run only.
    pub persisted: bool,
}

/// Encode a token for storage. `None` if it can't be protected: store nothing.
pub fn protect(token: &str) -> Option<String> {
    encode_with(token, cfg!(windows), encrypt)
}

/// Decode a stored token, saying how it was stored.
pub fn unprotect_status(stored: &str) -> TokenRead {
    decode_with(stored, cfg!(windows), decrypt)
}

/// Decode a stored token. `None` if it is corrupt or can't be decrypted
/// (e.g. the database was copied to another PC or Windows account).
pub fn unprotect(stored: &str) -> Option<String> {
    match unprotect_status(stored) {
        TokenRead::Protected(t) | TokenRead::LegacyPlain(t) => Some(t),
        TokenRead::Invalid => None,
    }
}

/// What startup does with a stored token. `None`: not signed in, leave the setting as it is.
pub fn restore(read: TokenRead, protect: impl FnOnce(&str) -> Option<String>) -> Option<Restored> {
    match read {
        TokenRead::Protected(token) => Some(Restored {
            token,
            store: None,
            persisted: true,
        }),
        TokenRead::LegacyPlain(token) => {
            let new = protect(&token);
            Some(Restored {
                persisted: new.is_some(),
                store: Some(new.unwrap_or_default()),
                token,
            })
        }
        TokenRead::Invalid => None,
    }
}

/// [`protect`] with the platform and the encryption passed in, so tests can cover both.
fn encode_with(
    token: &str,
    windows: bool,
    encrypt: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Option<String> {
    if windows {
        return encrypt(token.as_bytes()).map(|blob| format!("dpapi:{}", B64.encode(blob)));
    }
    Some(format!("plain:{}", B64.encode(token.as_bytes())))
}

fn decode_with(
    stored: &str,
    windows: bool,
    decrypt: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> TokenRead {
    let text = |b: Vec<u8>| String::from_utf8(b).ok();
    if let Some(b) = stored.strip_prefix("plain:") {
        return match B64.decode(b).ok().and_then(text) {
            Some(t) if windows => TokenRead::LegacyPlain(t),
            Some(t) => TokenRead::Protected(t),
            None => TokenRead::Invalid,
        };
    }
    stored
        .strip_prefix("dpapi:")
        .filter(|_| windows)
        .and_then(|b| B64.decode(b).ok())
        .and_then(|b| decrypt(&b))
        .and_then(text)
        .map_or(TokenRead::Invalid, TokenRead::Protected)
}

#[cfg(windows)]
use dpapi::{protect as encrypt, unprotect as decrypt};

#[cfg(not(windows))]
fn encrypt(_: &[u8]) -> Option<Vec<u8>> {
    None
}

#[cfg(not(windows))]
fn decrypt(_: &[u8]) -> Option<Vec<u8>> {
    None
}

#[cfg(windows)]
mod dpapi {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    const ENTROPY: &[u8] = b"fraglink-device-token-v1";

    fn blob(d: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: d.len() as u32,
            pbData: d.as_ptr() as *mut u8,
        }
    }

    unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        v
    }

    pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
        let input = blob(data);
        let entropy = blob(ENTROPY);
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: null_mut(),
        };
        // SAFETY: all pointers are valid for the duration of the call; the output
        // buffer is allocated by Windows and released with LocalFree in `take`.
        let ok = unsafe {
            CryptProtectData(
                &input,
                null(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        (ok != 0).then(|| unsafe { take(out) })
    }

    pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
        let input = blob(data);
        let entropy = blob(ENTROPY);
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: null_mut(),
        };
        // SAFETY: as above.
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                null_mut(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        (ok != 0).then(|| unsafe { take(out) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stand-in for DPAPI: reversible, and not the input.
    fn flip(d: &[u8]) -> Option<Vec<u8>> {
        Some(d.iter().map(|b| !b).collect())
    }

    #[test]
    fn round_trip() {
        let t = "abc_DEF-123";
        let s = protect(t).unwrap();
        assert!(!s.contains(t), "token must not be stored verbatim: {s}");
        #[cfg(windows)]
        assert!(s.starts_with("dpapi:"), "{s}");
        assert!(unprotect_status(&s) == TokenRead::Protected(t.into()));
        assert_eq!(unprotect(&s).as_deref(), Some(t));
    }

    #[test]
    fn garbage_is_rejected() {
        for bad in ["nonsense", "plain:!!!", "dpapi:AAAA", "dpapi:!!!", ""] {
            assert_eq!(unprotect(bad), None, "{bad}");
            assert!(unprotect_status(bad) == TokenRead::Invalid, "{bad}");
        }
    }

    #[test]
    fn a_failed_windows_encryption_stores_nothing() {
        assert_eq!(encode_with("tok", true, |_| None), None);
        let s = encode_with("tok", true, flip).unwrap();
        assert!(s.starts_with("dpapi:"), "{s}");
        assert!(decode_with(&s, true, flip) == TokenRead::Protected("tok".into()));
        assert!(decode_with(&s, true, |_| None) == TokenRead::Invalid);
    }

    #[test]
    fn older_saved_sign_in_is_stored_again() {
        let old = encode_with("tok", false, |_| None).unwrap();
        let read = decode_with(&old, true, flip);
        assert!(read == TokenRead::LegacyPlain("tok".into()));
        let r = restore(read, |t| encode_with(t, true, flip)).unwrap();
        assert_eq!(r.token, "tok");
        assert!(r.persisted);
        assert!(r.store.unwrap().starts_with("dpapi:"));
    }

    #[test]
    fn older_saved_sign_in_is_cleared_when_it_cannot_be_stored_again() {
        let r = restore(TokenRead::LegacyPlain("tok".into()), |t| {
            encode_with(t, true, |_| None)
        })
        .unwrap();
        assert_eq!(r.token, "tok", "still signed in for this run");
        assert!(!r.persisted);
        assert_eq!(r.store.as_deref(), Some(""));
    }

    #[test]
    fn current_and_unreadable_sign_ins_are_left_alone() {
        let r = restore(TokenRead::Protected("tok".into()), |_| panic!("not needed")).unwrap();
        assert!(r.persisted && r.store.is_none());
        assert!(restore(TokenRead::Invalid, |_| panic!("not needed")).is_none());
    }
}
