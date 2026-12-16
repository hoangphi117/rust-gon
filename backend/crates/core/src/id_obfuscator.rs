use sha2::{Digest, Sha256};
use thiserror::Error;

/// Domain size for 7-character Base62 codes: 62^7 = 3,521,614,606,208 (< 2^42).
pub const BASE62_7_SPACE: u64 = 3_521_614_606_208;

const HALF_BITS: u32 = 21;
const HALF_MASK: u32 = (1 << HALF_BITS) - 1;
const ROUNDS: u8 = 4;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ObfuscatorError {
    #[error("SHORT_CODE_SECRET must not be empty")]
    EmptySecret,
    #[error(
        "ID {0} is out of range for 7-character Base62 space (max {max})",
        max = BASE62_7_SPACE - 1
    )]
    OutOfRange(u64),
}

#[derive(Debug, Clone)]
pub struct IdObfuscator {
    key: [u8; 32],
}

impl IdObfuscator {
    pub fn from_secret(secret: &str) -> Result<Self, ObfuscatorError> {
        if secret.trim().is_empty() {
            return Err(ObfuscatorError::EmptySecret);
        }
        let digest = Sha256::digest(secret.as_bytes());
        let mut key = [0u8; 32];
        key.copy_from_slice(&digest);
        Ok(Self { key })
    }

    pub fn obfuscate(&self, id: u64) -> Result<u64, ObfuscatorError> {
        if id >= BASE62_7_SPACE {
            return Err(ObfuscatorError::OutOfRange(id));
        }
        let mut x = self.feistel_encrypt_42(id);
        while x >= BASE62_7_SPACE {
            x = self.feistel_encrypt_42(x);
        }
        Ok(x)
    }

    pub fn deobfuscate(&self, obfuscated: u64) -> Result<u64, ObfuscatorError> {
        if obfuscated >= BASE62_7_SPACE {
            return Err(ObfuscatorError::OutOfRange(obfuscated));
        }
        let mut x = self.feistel_decrypt_42(obfuscated);
        while x >= BASE62_7_SPACE {
            x = self.feistel_decrypt_42(x);
        }
        Ok(x)
    }

    fn round_prf(&self, round: u8, half: u32) -> u32 {
        let mut hasher = Sha256::new();
        hasher.update(self.key);
        hasher.update([round]);
        hasher.update(half.to_be_bytes());
        let hash = hasher.finalize();
        u32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]]) & HALF_MASK
    }

    fn feistel_encrypt_42(&self, x: u64) -> u64 {
        let mut left = ((x >> HALF_BITS) as u32) & HALF_MASK;
        let mut right = (x as u32) & HALF_MASK;
        for round in 0..ROUNDS {
            let next_left = right;
            let next_right = left ^ self.round_prf(round, right);
            left = next_left;
            right = next_right;
        }
        ((left as u64) << HALF_BITS) | (right as u64)
    }

    fn feistel_decrypt_42(&self, x: u64) -> u64 {
        let mut left = ((x >> HALF_BITS) as u32) & HALF_MASK;
        let mut right = (x as u32) & HALF_MASK;
        for round in (0..ROUNDS).rev() {
            let prev_right = left;
            let prev_left = right ^ self.round_prf(round, left);
            left = prev_left;
            right = prev_right;
        }
        ((left as u64) << HALF_BITS) | (right as u64)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use proptest::prelude::*;

    use super::*;
    use crate::base62;

    #[test]
    fn rejects_empty_or_whitespace_secret() {
        assert_eq!(
            IdObfuscator::from_secret("").unwrap_err(),
            ObfuscatorError::EmptySecret
        );
        assert_eq!(
            IdObfuscator::from_secret("   \t\n  ").unwrap_err(),
            ObfuscatorError::EmptySecret
        );
    }

    #[test]
    fn rejects_ids_outside_base62_7_space() {
        let obf = IdObfuscator::from_secret("test-secret-key").unwrap();
        assert_eq!(
            obf.obfuscate(BASE62_7_SPACE),
            Err(ObfuscatorError::OutOfRange(BASE62_7_SPACE))
        );
        assert_eq!(
            obf.obfuscate(u64::MAX),
            Err(ObfuscatorError::OutOfRange(u64::MAX))
        );
        assert_eq!(
            obf.deobfuscate(BASE62_7_SPACE),
            Err(ObfuscatorError::OutOfRange(BASE62_7_SPACE))
        );
    }

    #[test]
    fn consecutive_ids_are_unique_and_non_sequential_seven_char_codes() {
        let obf = IdObfuscator::from_secret("prod-secret-example").unwrap();
        let mut seen = HashSet::with_capacity(10_000);

        for id in 0..10_000u64 {
            let perm = obf.obfuscate(id).expect("in-range ID must obfuscate");
            assert!(perm < BASE62_7_SPACE);
            assert!(seen.insert(perm), "collision detected at id={id}");
            assert_eq!(obf.deobfuscate(perm), Ok(id));
        }

        let c1 = base62::encode(obf.obfuscate(1).unwrap());
        let c2 = base62::encode(obf.obfuscate(2).unwrap());
        let c3 = base62::encode(obf.obfuscate(3).unwrap());
        assert_eq!(c1.len(), base62::MIN_CODE_LENGTH);
        assert_eq!(c2.len(), base62::MIN_CODE_LENGTH);
        assert_eq!(c3.len(), base62::MIN_CODE_LENGTH);
        assert!(!c1.starts_with("000000"));
        assert!(!c2.starts_with("000000"));
        assert!(!c3.starts_with("000000"));
        assert_ne!(c1, c2);
        assert_ne!(c2, c3);
    }

    #[test]
    fn different_secrets_produce_different_outputs() {
        let obf_a = IdObfuscator::from_secret("secret-alpha").unwrap();
        let obf_b = IdObfuscator::from_secret("secret-beta").unwrap();
        assert_ne!(obf_a.obfuscate(42).unwrap(), obf_b.obfuscate(42).unwrap());
    }

    proptest! {
        #[test]
        fn roundtrip_obfuscate_then_deobfuscate_is_bijection(id in 0u64..BASE62_7_SPACE) {
            let obf = IdObfuscator::from_secret("proptest-secret").unwrap();
            let encoded = obf.obfuscate(id).unwrap();
            prop_assert!(encoded < BASE62_7_SPACE);
            prop_assert_eq!(obf.deobfuscate(encoded), Ok(id));
            let short = base62::encode(encoded);
            prop_assert_eq!(short.len(), base62::MIN_CODE_LENGTH);
        }
    }
}
