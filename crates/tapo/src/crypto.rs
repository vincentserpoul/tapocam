//! Pure functions of the camera's "secure" login (`encrypt_type` 3).
//!
//! All hashes are SHA-256 rendered as upper-case hex, concatenated as ASCII.
//! The camera stores `sha256(cloud_password)`; it never sees the password.

use aes::Aes128;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use cbc::cipher::{
    BlockModeDecrypt as _, BlockModeEncrypt as _, KeyIvInit as _, block_padding::Pkcs7,
};
use sha2::{Digest as _, Sha256};

use crate::Error;

/// Upper-case hex SHA-256 of the concatenation of `parts`.
pub fn sha256_upper(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
    }
    hex::encode_upper(h.finalize())
}

/// What the camera stores and what every other value is derived from.
pub fn hash_password(password: &str) -> String {
    sha256_upper(&[password])
}

/// The proof the camera sends back in the first login step. Checking it
/// tells us the password is right *before* we spend a login attempt.
pub fn device_confirm(hashed_pw: &str, cnonce: &str, nonce: &str) -> String {
    let mut s = sha256_upper(&[cnonce, hashed_pw, nonce]);
    s.push_str(nonce);
    s.push_str(cnonce);
    s
}

/// The proof we send in the second login step.
pub fn digest_passwd(hashed_pw: &str, cnonce: &str, nonce: &str) -> String {
    let mut s = sha256_upper(&[hashed_pw, cnonce, nonce]);
    s.push_str(cnonce);
    s.push_str(nonce);
    s
}

/// AES-128-CBC session key and IV for `securePassthrough`.
#[derive(Clone)]
pub struct SessionCipher {
    key: [u8; 16],
    iv: [u8; 16],
}

impl std::fmt::Debug for SessionCipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionCipher(..)")
    }
}

fn derive16(label: &str, cnonce: &str, nonce: &str, hashed_key: &str) -> [u8; 16] {
    let mut h = Sha256::new();
    for p in [label, cnonce, nonce, hashed_key] {
        h.update(p.as_bytes());
    }
    let full: [u8; 32] = h.finalize().into();
    let mut out = [0_u8; 16];
    out.copy_from_slice(full.get(..16).unwrap_or(&[0; 16]));
    out
}

impl SessionCipher {
    pub fn derive(hashed_pw: &str, cnonce: &str, nonce: &str) -> Self {
        let hashed_key = sha256_upper(&[cnonce, hashed_pw, nonce]);
        Self {
            key: derive16("lsk", cnonce, nonce, &hashed_key),
            iv: derive16("ivb", cnonce, nonce, &hashed_key),
        }
    }

    pub fn encrypt_b64(&self, plain: &[u8]) -> String {
        let enc = cbc::Encryptor::<Aes128>::new(&self.key.into(), &self.iv.into());
        B64.encode(enc.encrypt_padded_vec::<Pkcs7>(plain))
    }

    pub fn decrypt_b64(&self, b64: &str) -> Result<Vec<u8>, Error> {
        let raw = B64
            .decode(b64)
            .map_err(|e| Error::Protocol(format!("base64: {e}")))?;
        let dec = cbc::Decryptor::<Aes128>::new(&self.key.into(), &self.iv.into());
        dec.decrypt_padded_vec::<Pkcs7>(&raw)
            .map_err(|e| Error::Protocol(format!("decrypt: {e}")))
    }
}

/// `Tapo_tag` header: binds the exact request body and sequence number.
pub fn request_tag(hashed_pw: &str, cnonce: &str, body: &str, seq: i64) -> String {
    let inner = sha256_upper(&[hashed_pw, cnonce]);
    sha256_upper(&[&inner, body, &seq.to_string()])
}

#[cfg(test)]
mod tests {
    use super::*;

    // Vectors computed independently (Python `hashlib` + `cryptography`)
    // for the fake password "correct horse".
    const PW: &str = "correct horse";
    const CN: &str = "0123456789ABCDEF";
    const NONCE: &str = "6C7DE4265CBDE868";

    #[test]
    fn login_proofs() {
        let hp = hash_password(PW);
        assert_eq!(
            hp,
            "4104D36F8DA2C254349F85836793EBE029E0C957063A34C91C2E9203187B5631"
        );
        assert_eq!(
            device_confirm(&hp, CN, NONCE),
            "E2E7EC7910F3F86997F4C58F0BB0F273F4F939B23879B47DEAAE8D0367BC5EF96C7DE4265CBDE8680123456789ABCDEF"
        );
        assert_eq!(
            digest_passwd(&hp, CN, NONCE),
            "EE27108D19E2F2B8AE1791EB7CC19A425715D31BD42F26AABAA2BB3329A80DE60123456789ABCDEF6C7DE4265CBDE868"
        );
    }

    #[test]
    fn session_cipher_roundtrip() {
        let c = SessionCipher::derive(&hash_password(PW), CN, NONCE);
        assert_eq!(hex::encode(c.key), "8314afb9c3102b24d25df3a4bd877b89");
        assert_eq!(hex::encode(c.iv), "3677fe22f0661998e9853e4535afad16");
        let ct = c.encrypt_b64(br#"{"method":"getDeviceInfo"}"#);
        assert_eq!(ct, "G7G+K7smwyD8YY6kkElS5Uc8S4iiE7EzRoQChYv/8tc=");
        assert_eq!(
            c.decrypt_b64(&ct).unwrap(),
            br#"{"method":"getDeviceInfo"}"#
        );
    }

    #[test]
    fn tag() {
        let body = r#"{"method":"securePassthrough","params":{"request":"abc"}}"#;
        assert_eq!(
            request_tag(&hash_password(PW), CN, body, 7),
            "14FFA73135F0AD484D96C7347651AA7AACB3BD714EAB56CA62C4BB37F6305F73"
        );
    }
}
