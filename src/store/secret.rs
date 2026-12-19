//! Protection of values that must never sit in the database as plaintext.
//!
//! On Windows this is DPAPI (`CryptProtectData`) scoped to the current user,
//! matching the legacy launcher's `ISecretProtector`. On other platforms the
//! store refuses to persist secrets rather than falling back to plaintext.

use super::error::StoreError;
use sha2::{Digest, Sha256};

/// Encrypt `plain` for the current user.
pub fn protect(plain: &[u8]) -> Result<Vec<u8>, StoreError> {
    imp::protect(plain)
}

/// Decrypt bytes produced by [`protect`] on the same user account.
pub fn unprotect(cipher: &[u8]) -> Result<Vec<u8>, StoreError> {
    imp::unprotect(cipher)
}

/// Lowercase hex encoding (no extra dependency).
pub fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Decode lowercase or uppercase hex.
pub fn from_hex(text: &str) -> Result<Vec<u8>, StoreError> {
    let text = text.trim();
    if text.len() % 2 != 0 {
        return Err(StoreError::Invalid("hex 长度为奇数".to_string()));
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    let bytes = text.as_bytes();
    for pair in bytes.chunks_exact(2) {
        let high = hex_digit(pair[0])?;
        let low = hex_digit(pair[1])?;
        out.push((high << 4) | low);
    }
    Ok(out)
}

/// Stable lookup key for a manifest URL.
///
/// Ordinary URLs are used as-is. URLs that can carry credentials (userinfo,
/// query or fragment) become `sha256:<hex>`; the full value is stored as
/// DPAPI ciphertext and only decrypted for display.
pub fn manifest_key(url: &str) -> String {
    if url.contains('?') || url.contains('@') || url.contains('#') {
        format!("sha256:{}", to_hex(&Sha256::digest(url.as_bytes())))
    } else {
        url.to_string()
    }
}

/// URL safe to put in a log: userinfo, query and fragment are removed.
pub fn redact_url(url: &str) -> String {
    let (scheme, rest) = match url.split_once("://") {
        Some((scheme, rest)) => (format!("{scheme}://"), rest),
        None => (String::new(), url),
    };
    let cut = rest
        .find(|character| character == '?' || character == '#')
        .unwrap_or(rest.len());
    let mut visible = rest[..cut].to_string();
    if let Some(at) = visible.find('@') {
        visible = visible[at + 1..].to_string();
    }
    let mut out = format!("{scheme}{visible}");
    if cut < rest.len() {
        out.push('…');
    }
    out
}

fn hex_digit(byte: u8) -> Result<u8, StoreError> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(StoreError::Invalid("hex 含非法字符".to_string())),
    }
}

#[cfg(windows)]
mod imp {
    use super::StoreError;
    use std::ptr;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    pub(super) fn protect(plain: &[u8]) -> Result<Vec<u8>, StoreError> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: plain.len() as u32,
            pbData: plain.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        let ok = unsafe {
            CryptProtectData(
                &input,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(StoreError::Io(std::io::Error::last_os_error()));
        }
        let bytes = unsafe {
            std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec()
        };
        unsafe {
            LocalFree(output.pbData as *mut _);
        }
        Ok(bytes)
    }

    pub(super) fn unprotect(cipher: &[u8]) -> Result<Vec<u8>, StoreError> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: cipher.len() as u32,
            pbData: cipher.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(StoreError::Io(std::io::Error::last_os_error()));
        }
        let bytes = unsafe {
            std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec()
        };
        unsafe {
            LocalFree(output.pbData as *mut _);
        }
        Ok(bytes)
    }
}

#[cfg(not(windows))]
mod imp {
    use super::StoreError;

    pub(super) fn protect(_plain: &[u8]) -> Result<Vec<u8>, StoreError> {
        Err(StoreError::Invalid(
            "当前平台没有 DPAPI，拒绝以明文保存凭据".to_string(),
        ))
    }

    pub(super) fn unprotect(_cipher: &[u8]) -> Result<Vec<u8>, StoreError> {
        Err(StoreError::Invalid(
            "当前平台没有 DPAPI，无法解开会话凭据".to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips() {
        let bytes = [0u8, 1, 15, 16, 255];
        let text = to_hex(&bytes);
        assert_eq!(text, "00010f10ff");
        assert_eq!(from_hex(&text).unwrap(), bytes);
        assert!(from_hex("abc").is_err());
        assert!(from_hex("zz").is_err());
    }

    #[test]
    fn manifest_keys_hide_tokens_and_redaction_drops_them() {
        assert_eq!(manifest_key("https://example.org/update.json"), "https://example.org/update.json");
        let key = manifest_key("https://user:pass@example.org/update.json?token=abc");
        assert!(key.starts_with("sha256:"));
        assert!(!key.contains("abc"));
        assert!(!key.contains("pass"));
        let redacted = redact_url("https://user:pass@example.org/update.json?token=abc");
        assert_eq!(redacted, "https://example.org/update.json…");
        assert!(!redacted.contains("pass"));
        assert!(!redacted.contains("abc"));
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_round_trips_for_current_user() {
        let plain = b"pdxnext-secret-probe";
        let cipher = protect(plain).unwrap();
        assert_ne!(cipher, plain);
        assert_eq!(unprotect(&cipher).unwrap(), plain);
    }
}
