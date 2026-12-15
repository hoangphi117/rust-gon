use thiserror::Error;

pub const ALPHABET: &[u8; 62] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
pub const MIN_CODE_LENGTH: usize = 7;
pub const MAX_CODE_LENGTH: usize = 11;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Base62Error {
    #[error("short code must not be empty")]
    Empty,
    #[error("short code exceeds maximum length of {MAX_CODE_LENGTH} characters")]
    TooLong,
    #[error("short code is not in canonical Base62 form")]
    NonCanonical,
    #[error("invalid Base62 character: {0:?}")]
    InvalidCharacter(char),
    #[error("Base62 value overflows u64")]
    Overflow,
}

const INVALID_DIGIT: u8 = u8::MAX;
const DECODE_TABLE: [u8; 128] = build_decode_table();

const fn build_decode_table() -> [u8; 128] {
    let mut table = [INVALID_DIGIT; 128];
    let mut i = 0;
    while i < ALPHABET.len() {
        table[ALPHABET[i] as usize] = i as u8;
        i += 1;
    }
    table
}

pub fn encode(mut id: u64) -> String {
    let pad_char = ALPHABET[0] as char;
    let mut buf = [pad_char; MAX_CODE_LENGTH];
    let mut pos = MAX_CODE_LENGTH;

    if id == 0 {
        pos -= 1;
    } else {
        while id > 0 {
            pos -= 1;
            buf[pos] = ALPHABET[(id % 62) as usize] as char;
            id /= 62;
        }
    }

    let start = pos.min(MAX_CODE_LENGTH - MIN_CODE_LENGTH);
    buf[start..].iter().collect()
}

pub fn decode(code: &str) -> Result<u64, Base62Error> {
    if code.is_empty() {
        return Err(Base62Error::Empty);
    }
    if code.chars().nth(MAX_CODE_LENGTH).is_some() {
        return Err(Base62Error::TooLong);
    }

    let mut value: u64 = 0;
    let mut len: usize = 0;
    let mut first_byte: u8 = 0;

    for ch in code.chars() {
        if !ch.is_ascii() {
            return Err(Base62Error::InvalidCharacter(ch));
        }
        let byte = ch as u8;
        let digit = DECODE_TABLE[byte as usize];
        if digit == INVALID_DIGIT {
            return Err(Base62Error::InvalidCharacter(ch));
        }
        if len == 0 {
            first_byte = byte;
        }
        len += 1;

        value = value
            .checked_mul(62)
            .and_then(|v| v.checked_add(u64::from(digit)))
            .ok_or(Base62Error::Overflow)?;
    }

    if len < MIN_CODE_LENGTH || (len > MIN_CODE_LENGTH && first_byte == ALPHABET[0]) {
        return Err(Base62Error::NonCanonical);
    }

    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn encode_zero_pads_to_seven_chars() {
        assert_eq!(encode(0), "0000000");
    }

    #[test]
    fn encode_known_values() {
        assert_eq!(encode(1), "0000001");
        assert_eq!(encode(10), "000000a");
        assert_eq!(encode(36), "000000A");
        assert_eq!(encode(61), "000000Z");
        assert_eq!(encode(62), "0000010");
    }

    #[test]
    fn encode_and_decode_boundary_powers_of_62_and_u64_max() {
        let pow6 = 62u64.pow(6);
        let pow7 = 62u64.pow(7);

        assert_eq!(encode(pow7 - 1), "ZZZZZZZ");
        assert_eq!(encode(pow7), "10000000");
        assert_eq!(encode(u64::MAX).len(), MAX_CODE_LENGTH);

        for id in [0, 1, 61, 62, pow6 - 1, pow6, pow7 - 1, pow7, u64::MAX] {
            let encoded = encode(id);
            assert!(encoded.len() >= MIN_CODE_LENGTH && encoded.len() <= MAX_CODE_LENGTH);
            assert_eq!(decode(&encoded), Ok(id), "failed roundtrip for {id}");
        }
    }

    #[test]
    fn decode_canonical_values() {
        assert_eq!(decode("0000000"), Ok(0));
        assert_eq!(decode("0000001"), Ok(1));
        assert_eq!(decode("000000Z"), Ok(61));
        assert_eq!(decode("0000010"), Ok(62));
        assert_eq!(decode("10000000"), Ok(62u64.pow(7)));
    }

    #[test]
    fn decode_rejects_non_canonical_forms() {
        // Too short (missing required 7-char zero padding)
        for short in ["0", "1", "10", "000010"] {
            assert_eq!(
                decode(short),
                Err(Base62Error::NonCanonical),
                "expected NonCanonical for {short:?}"
            );
        }

        // Redundant leading zeros when length exceeds MIN_CODE_LENGTH
        for padded in ["00000000", "00000010", "00000000010"] {
            assert_eq!(
                decode(padded),
                Err(Base62Error::NonCanonical),
                "expected NonCanonical for {padded:?}"
            );
        }
    }

    #[test]
    fn decode_rejects_empty_string() {
        assert_eq!(decode(""), Err(Base62Error::Empty));
    }

    #[test]
    fn decode_rejects_input_exceeding_max_length() {
        assert_eq!(decode(&"0".repeat(12)), Err(Base62Error::TooLong));
        assert_eq!(decode(&"0".repeat(10_000)), Err(Base62Error::TooLong));
        assert_eq!(decode("ZZZZZZZZZZZZ"), Err(Base62Error::TooLong));
    }

    #[test]
    fn decode_rejects_u64_overflow_within_max_length() {
        assert_eq!(decode("ZZZZZZZZZZZ"), Err(Base62Error::Overflow));
    }

    #[test]
    fn decode_rejects_invalid_and_unicode_characters() {
        assert_eq!(decode("0000-01"), Err(Base62Error::InvalidCharacter('-')));
        assert_eq!(decode("0000 01"), Err(Base62Error::InvalidCharacter(' ')));
        assert_eq!(decode("0000_01"), Err(Base62Error::InvalidCharacter('_')));
        assert_eq!(decode("000000é"), Err(Base62Error::InvalidCharacter('é')));
        assert_eq!(
            decode("000000\u{FF10}"),
            Err(Base62Error::InvalidCharacter('\u{FF10}'))
        );

        let err = decode("00000\n1").unwrap_err();
        assert_eq!(err, Base62Error::InvalidCharacter('\n'));
        assert!(!err.to_string().contains('\n'));
        assert!(err.to_string().contains("\\n"));
    }

    proptest! {
        #[test]
        fn roundtrip_encode_then_decode_returns_original_id(
            id in prop_oneof![0u64..1_000_000, any::<u64>()]
        ) {
            let encoded = encode(id);
            prop_assert!(encoded.len() >= MIN_CODE_LENGTH && encoded.len() <= MAX_CODE_LENGTH);
            prop_assert_eq!(decode(&encoded), Ok(id));
        }

        #[test]
        fn decode_never_panics_and_accepts_only_canonical_strings(s in ".*") {
            if let Ok(id) = decode(&s) {
                prop_assert_eq!(encode(id), s);
            }
        }
    }
}
