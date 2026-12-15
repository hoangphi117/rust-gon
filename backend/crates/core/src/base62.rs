use thiserror::Error;

pub const ALPHABET: &[u8; 62] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
pub const MIN_CODE_LENGTH: usize = 7;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Base62Error {
    #[error("short code không được rỗng")]
    Empty,
    #[error("ký tự không hợp lệ trong Base62: '{0}'")]
    InvalidCharacter(char),
    #[error("giá trị Base62 vượt quá giới hạn u64")]
    Overflow,
}

pub fn encode(mut id: u64) -> String {
    let mut buf = Vec::with_capacity(MIN_CODE_LENGTH);
    if id == 0 {
        buf.push(ALPHABET[0]);
    } else {
        while id > 0 {
            let rem = (id % 62) as usize;
            buf.push(ALPHABET[rem]);
            id /= 62;
        }
    }
    while buf.len() < MIN_CODE_LENGTH {
        buf.push(ALPHABET[0]);
    }
    buf.reverse();
    String::from_utf8(buf).expect("Base62 alphabet is valid ASCII")
}

pub fn decode(code: &str) -> Result<u64, Base62Error> {
    if code.is_empty() {
        return Err(Base62Error::Empty);
    }

    let mut value: u64 = 0;
    for ch in code.chars() {
        let digit = match ch {
            '0'..='9' => (ch as u64) - ('0' as u64),
            'a'..='z' => (ch as u64) - ('a' as u64) + 10,
            'A'..='Z' => (ch as u64) - ('A' as u64) + 36,
            other => return Err(Base62Error::InvalidCharacter(other)),
        };
        value = value
            .checked_mul(62)
            .and_then(|v| v.checked_add(digit))
            .ok_or(Base62Error::Overflow)?;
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
    fn decode_known_values() {
        assert_eq!(decode("0000000"), Ok(0));
        assert_eq!(decode("0000001"), Ok(1));
        assert_eq!(decode("000000Z"), Ok(61));
        assert_eq!(decode("0000010"), Ok(62));
        assert_eq!(decode("10"), Ok(62));
    }

    #[test]
    fn decode_rejects_empty_string() {
        assert_eq!(decode(""), Err(Base62Error::Empty));
    }

    #[test]
    fn decode_rejects_invalid_characters() {
        assert_eq!(decode("abc-123"), Err(Base62Error::InvalidCharacter('-')));
        assert_eq!(decode("abc 123"), Err(Base62Error::InvalidCharacter(' ')));
        assert_eq!(decode("abc_123"), Err(Base62Error::InvalidCharacter('_')));
    }

    #[test]
    fn decode_rejects_u64_overflow() {
        assert_eq!(decode("ZZZZZZZZZZZZ"), Err(Base62Error::Overflow));
    }

    proptest! {
        #[test]
        fn roundtrip_encode_then_decode_returns_original_id(id: u64) {
            let encoded = encode(id);
            prop_assert!(encoded.len() >= MIN_CODE_LENGTH);
            prop_assert_eq!(decode(&encoded), Ok(id));
        }
    }
}
