//! Reads the project password from a place that only its owner can read.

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
