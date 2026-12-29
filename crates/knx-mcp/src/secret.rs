//! Reads the project password from a place that only its owner can read: an
//! encrypted file on Windows, the keychain on a Mac.

use std::fs;
use std::path::Path;

/// Reads a password that Windows has encrypted for the current user.
///
/// PowerShell writes such a file with
/// `Read-Host -AsSecureString | ConvertFrom-SecureString | Set-Content file`.
pub fn read(path: &Path) -> Result<String, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let invalid = || format!("{}: not an encrypted password", path.display());
    let text = text.trim().trim_start_matches('\u{feff}');
    if !text.is_ascii() || text.len() % 2 != 0 {
        return Err(invalid());
    }
    let encrypted: Vec<u8> = (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16))
        .collect::<Result<_, _>>()
        .map_err(|_| invalid())?;
    let plain = decrypt(&encrypted)
        .ok_or_else(|| format!("{}: this user cannot decrypt it", path.display()))?;
    let units: Vec<u16> = plain
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    String::from_utf16(&units).map_err(|_| invalid())
}

/// Service name of the keychain entries.
#[cfg(target_os = "macos")]
const SERVICE: &str = "knxcraft";

/// Reads a password from the keychain of the user. macOS asks the user first,
/// unless the user has allowed this program to read it always.
#[cfg(target_os = "macos")]
pub fn read_keychain(name: &str) -> Result<String, String> {
    use security_framework::passwords::{PasswordOptions, generic_password};

    const NOT_FOUND: i32 = -25300;
    const CANCELED: i32 = -128;

    let options = PasswordOptions::new_generic_password(SERVICE, name);
    let password = generic_password(options).map_err(|error| match error.code() {
        NOT_FOUND => format!("the keychain has no entry {name:?} of the service {SERVICE}"),
        CANCELED => "the user has not allowed access to the keychain".to_owned(),
        code => format!("the keychain cannot be read: {error} ({code})"),
    })?;
    String::from_utf8(password).map_err(|_| "the password is not valid UTF-8".to_owned())
}

#[cfg(not(target_os = "macos"))]
pub fn read_keychain(_: &str) -> Result<String, String> {
    Err("only a Mac has a keychain, use password_file on Windows".to_owned())
}

#[cfg(windows)]
fn decrypt(encrypted: &[u8]) -> Option<Vec<u8>> {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    #[repr(C)]
    struct Blob {
        length: u32,
        data: *mut u8,
    }

    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptUnprotectData(
            input: *const Blob,
            description: *mut *mut u16,
            entropy: *const Blob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }

    /// Fail instead of showing a window.
    const UI_FORBIDDEN: u32 = 1;

    let input = Blob {
        length: u32::try_from(encrypted.len()).ok()?,
        data: encrypted.as_ptr().cast_mut(),
    };
    let mut output = Blob {
        length: 0,
        data: null_mut(),
    };
    // SAFETY: `input` describes a live slice that the function only reads. On
    // success, `output` holds a buffer of its length that belongs to us.
    unsafe {
        if CryptUnprotectData(
            &input,
            null_mut(),
            null(),
            null_mut(),
            null_mut(),
            UI_FORBIDDEN,
            &mut output,
        ) == 0
        {
            return None;
        }
        let plain = std::slice::from_raw_parts(output.data, output.length as usize).to_vec();
        std::ptr::write_bytes(output.data, 0, output.length as usize);
        LocalFree(output.data.cast());
        Some(plain)
    }
}

#[cfg(not(windows))]
fn decrypt(_: &[u8]) -> Option<Vec<u8>> {
    None
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use security_framework::passwords::{delete_generic_password, set_generic_password};

    /// Writes to the keychain of the user, so it only runs when it is asked for.
    #[test]
    #[ignore = "changes the keychain"]
    fn reads_the_keychain() {
        let name = "test entry of knx-mcp";
        let _ = delete_generic_password(SERVICE, name);
        assert!(read_keychain(name).unwrap_err().contains("no entry"));
        set_generic_password(SERVICE, name, "Schlüssel 1".as_bytes()).unwrap();
        let password = read_keychain(name);
        delete_generic_password(SERVICE, name).unwrap();
        assert_eq!(password.as_deref(), Ok("Schlüssel 1"));
    }
}
