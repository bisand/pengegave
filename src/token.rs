//! Random tokens and secret hashing.

use rand::{RngCore, rngs::OsRng};
use sha2::{Digest, Sha256};

const BASE62: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// 128 random bits as a 22-character base62 string. Used in gift QR codes.
pub fn gift_token() -> String {
    let mut bytes = [0u8; 16];
    OsRng.fill_bytes(&mut bytes);
    base62(u128::from_be_bytes(bytes), 22)
}

/// 256 random bits as hex. Handed to the giver's device once, stored only as a hash.
pub fn device_secret() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// Device secrets are high-entropy random values, so a plain SHA-256 is enough.
pub fn hash_secret(secret: &str) -> String {
    hex::encode(Sha256::digest(secret.as_bytes()))
}

fn base62(mut n: u128, width: usize) -> String {
    let mut out = vec![b'0'; width];
    for slot in out.iter_mut().rev() {
        *slot = BASE62[(n % 62) as usize];
        n /= 62;
    }
    String::from_utf8(out).expect("base62 is ascii")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gift_token_is_22_base62_chars() {
        let t = gift_token();
        assert_eq!(t.len(), 22);
        assert!(t.bytes().all(|b| b.is_ascii_alphanumeric()));
        assert_ne!(t, gift_token());
    }

    #[test]
    fn u128_max_fits_in_22_chars() {
        // 62^22 > 2^128, so the largest value fits without truncation.
        assert_eq!(base62(u128::MAX, 22), "7n42DGM5Tflk9n8mt7Fhc7");
    }
}
