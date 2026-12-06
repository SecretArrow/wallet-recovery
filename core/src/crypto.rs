//! Bitcoin Core key derivation and master-key verification.
//!
//! Bit-for-bit compatible with Bitcoin Core's `CCrypter::BytesToKeySHA512AES`
//! (which itself mimics OpenSSL `EVP_BytesToKey` with AES-256-CBC + SHA-512)
//! and with btcrecover's `WalletBitcoinCore` verification:
//!
//! ```text
//! buf   = SHA512(password || salt)          // first round
//! repeat (rounds - 1) times: buf = SHA512(buf)
//! key   = buf[0..32]
//! iv    = buf[32..48]                        // only used when encrypting
//! ```
//!
//! The wallet stores `crypted_key` (48 bytes) = AES-256-CBC encryption of the
//! 32-byte master key (padded with one full block of `0x10`, per PKCS#7).
//! Only the last two ciphertext blocks are needed to verify a candidate:
//!
//! ```text
//! C1 = crypted_key[16..32]   (acts as the CBC IV of the last block)
//! C2 = crypted_key[32..48]
//! found  <=>  AES256-decrypt(key, C2) XOR C1  ==  [0x10; 16]
//! ```

use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes::Aes256;
use sha2::compress512;
use sha2::digest::generic_array::GenericArray;
use sha2::{Digest, Sha512};

use crate::{WrError, WrResult};

pub const SALT_SIZE: usize = 8;
pub const CRYPTED_KEY_SIZE: usize = 48;
pub const MASTER_KEY_SIZE: usize = 32;

/// PKCS#7 padding block for a 32-byte plaintext in 16-byte blocks: 16 bytes of value 16.
const PAD_BLOCK: [u8; 16] = [0x10u8; 16];

/// SHA-512 initial state (FIPS 180-4), used for the raw compression fast path.
const SHA512_IV: [u64; 8] = [
    0x6a09e667f3bcc908,
    0xbb67ae8584caa73b,
    0x3c6ef372fe94f82b,
    0xa54ff53a5f1d36f1,
    0x510e527fade682d1,
    0x9b05688c2b3e6c1f,
    0x1f83d9abfb41bd6b,
    0x5be0cd19137e2179,
];

/// Derive the 64-byte key material exactly like Bitcoin Core.
///
/// `rounds` must be >= 1. The first hash covers `key_data || salt`; every
/// further round hashes the previous 64-byte digest. Each such round is a
/// single SHA-512 block, so the padding tail is precomputed once and the raw
/// compression function is invoked directly (one compression per round).
pub fn derive_key(key_data: &[u8], salt: &[u8], rounds: u32) -> [u8; 64] {
    debug_assert!(rounds >= 1);
    let mut buf: [u8; 64] = {
        let mut h = Sha512::new();
        h.update(key_data);
        h.update(salt);
        h.finalize().into()
    };
    if rounds > 1 {
        // A 64-byte message pads to exactly one 128-byte SHA-512 block:
        // [msg(64) || 0x80 || 47 zeros || 128-bit big-endian bit length (512)]
        let mut block = [0u8; 128];
        block[64] = 0x80;
        block[126] = 0x02; // 512 bits = 0x0200, big-endian in the last 16 bytes
        for _ in 1..rounds {
            block[..64].copy_from_slice(&buf);
            let mut state = SHA512_IV;
            let blocks = [GenericArray::clone_from_slice(&block)];
            compress512(&mut state, &blocks);
            for (i, w) in state.iter().enumerate() {
                buf[i * 8..(i + 1) * 8].copy_from_slice(&w.to_be_bytes());
            }
        }
    }
    buf
}

/// Verify a candidate password against a wallet target.
///
/// `salt` is 8 bytes, `rounds` >= 1, `crypted_key` is the full 48-byte
/// encrypted master key. Returns `true` only when the final padding block
/// decrypts to `[0x10; 16]` (probability of a false positive is ~2^-128).
pub fn verify_password(
    password: &[u8],
    salt: &[u8],
    rounds: u32,
    crypted_key: &[u8; CRYPTED_KEY_SIZE],
) -> bool {
    let key = derive_key(password, salt, rounds);
    let cipher = Aes256::new_from_slice(&key[..32]).expect("32-byte key");
    let mut block = aes::Block::clone_from_slice(&crypted_key[32..48]);
    cipher.decrypt_block(&mut block);
    for (i, b) in block.iter_mut().enumerate() {
        *b ^= crypted_key[16 + i];
    }
    block[..] == PAD_BLOCK[..]
}

/// Encrypt a 32-byte master key the way Bitcoin Core's `CCrypter::Encrypt`
/// does (AES-256-CBC with the IV taken from the derived key material).
/// Used to build test fixtures and the `make-fixture` command.
pub fn encrypt_master_key(
    password: &[u8],
    salt: &[u8],
    rounds: u32,
    master_key: &[u8; MASTER_KEY_SIZE],
) -> [u8; CRYPTED_KEY_SIZE] {
    let key = derive_key(password, salt, rounds);
    let cipher = Aes256::new_from_slice(&key[..32]).expect("32-byte key");

    // 32-byte plaintext + full padding block -> 48 bytes
    let mut plain = [0u8; 48];
    plain[..32].copy_from_slice(master_key);
    plain[32..].fill(0x10);

    let mut out = [0u8; 48];
    let mut prev: [u8; 16] = key[32..48].try_into().expect("16-byte iv");
    for (i, chunk) in plain.as_chunks::<16>().0.iter().enumerate() {
        let mut block = aes::Block::from(*chunk);
        for (b, p) in block.iter_mut().zip(prev.iter()) {
            *b ^= p;
        }
        cipher.encrypt_block(&mut block);
        out[i * 16..(i + 1) * 16].copy_from_slice(&block);
        prev.copy_from_slice(&block);
    }
    out
}

/// Validate KDF parameters coming from a wallet file.
pub fn validate_kdf_params(rounds: u32, method: u32) -> WrResult<()> {
    if method != 0 {
        return Err(WrError::Wallet(format!(
            "unsupported Bitcoin Core key derivation method {method} (only method 0 is supported)"
        )));
    }
    if rounds == 0 {
        return Err(WrError::Wallet(
            "invalid iteration count 0 in wallet master key".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(password: &str, rounds: u32) {
        let salt = [7u8, 11, 23, 42, 1, 2, 3, 4];
        let master_key: [u8; 32] =
            core::array::from_fn(|i| (i as u8).wrapping_mul(31).wrapping_add(7));
        let crypted = encrypt_master_key(password.as_bytes(), &salt, rounds, &master_key);
        assert!(
            verify_password(password.as_bytes(), &salt, rounds, &crypted),
            "must verify for {password:?} rounds={rounds}"
        );
    }

    #[test]
    fn encrypt_then_verify_roundtrips() {
        roundtrip("correct horse battery staple", 1);
        roundtrip("s3cr3t", 2);
        roundtrip("", 10);
        roundtrip("pässwörd€", 3);
        roundtrip("a".repeat(200).as_str(), 5);
    }

    #[test]
    fn wrong_password_fails() {
        let salt = [1, 2, 3, 4, 5, 6, 7, 8];
        let master_key = [5u8; 32];
        let crypted = encrypt_master_key(b"right", &salt, 50, &master_key);
        assert!(!verify_password(b"wrong", &salt, 50, &crypted));
        assert!(!verify_password(b"righ", &salt, 50, &crypted));
        assert!(!verify_password(b"rightt", &salt, 50, &crypted));
        assert!(!verify_password(b"", &salt, 50, &crypted));
    }

    #[test]
    fn derive_key_known_vector() {
        // Cross-checked against btcrecover's Python implementation:
        // derived = sha512 chain of (password || salt)
        let d = derive_key(b"abc", &[1, 2, 3, 4, 5, 6, 7, 8], 1);
        let mut h = Sha512::new();
        h.update(b"abc");
        h.update([1u8, 2, 3, 4, 5, 6, 7, 8]);
        let expect: [u8; 64] = h.finalize().into();
        assert_eq!(d, expect);

        // rounds = 3: two more chained hashes
        let d3 = derive_key(b"abc", &[1, 2, 3, 4, 5, 6, 7, 8], 3);
        let step: [u8; 64] = Sha512::digest(expect).into();
        let step2: [u8; 64] = Sha512::digest(step).into();
        assert_eq!(d3, step2);
    }

    #[test]
    fn validate_params() {
        assert!(validate_kdf_params(1, 0).is_ok());
        assert!(validate_kdf_params(25000, 0).is_ok());
        assert!(validate_kdf_params(1, 1).is_err());
        assert!(validate_kdf_params(0, 0).is_err());
    }
}
