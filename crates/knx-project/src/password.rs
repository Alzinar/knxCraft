use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sha2::Sha256;

/// Fixed values of ETS 6.
const SALT: &[u8] = b"21.project.ets.knx.org";
const ITERATIONS: u32 = 65536;

/// The password of a project in the forms used to encrypt its files.
#[derive(Clone)]
pub(crate) struct Password {
    plain: String,
    derived: String,
}

impl Password {
    /// This takes a noticeable time on purpose, as in ETS.
    pub(crate) fn new(password: &str) -> Self {
        let utf16: Vec<u8> = password.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let key: [u8; 32] = pbkdf2::pbkdf2_hmac_array::<Sha256, 32>(&utf16, SALT, ITERATIONS);
        Self {
            plain: password.to_owned(),
            derived: STANDARD.encode(key),
        }
    }

    /// ZIP password for files encrypted with AES, as in ETS 6.
    pub(crate) fn aes_key(&self) -> &[u8] {
        self.derived.as_bytes()
    }

    /// ZIP password for files encrypted with ZipCrypto, as in ETS 4 and 5.
    pub(crate) fn zip_crypto_key(&self) -> &[u8] {
        self.plain.as_bytes()
    }
}

/// Keeps the password out of logs.
impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(..)")
    }
}
