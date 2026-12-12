//! Byte arrays on the wire: standard base64 (RFC 4648 section 4, `+/`
//! alphabet, `=` padding) in a JSON string.
//!
//! Used for the scope's quantised phosphor planes and PNG images (P1-13).
//! Every language has a decoder (`base64.b64decode` in Python, `atob` in
//! JavaScript), the size is fixed (`4 * ceil(len / 3)` characters), and it
//! is a third of the size of a JSON array of numbers. Decoding accepts the
//! padding or its absence, and rejects anything outside the alphabet.
//!
//! The `serde` helpers are written for `#[serde(with = "...")]` fields.

use serde::{Deserialize, Deserializer, Serializer};

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Invalid base64 text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Base64Error {
    /// A character outside the alphabet (or `=` before the end), at this byte offset.
    #[error("invalid base64 character at offset {0}")]
    InvalidChar(usize),
    /// The length (without padding) leaves a single dangling character.
    #[error("invalid base64 length")]
    InvalidLength,
}

/// Encode `bytes` as padded standard base64.
pub fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let v = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[((v >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn value(c: u8) -> Option<u32> {
    let v = match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => return None,
    };
    Some(u32::from(v))
}

/// Decode standard base64, with or without `=` padding.
pub fn decode(text: &str) -> Result<Vec<u8>, Base64Error> {
    let bytes = text.as_bytes();
    let body = bytes.len()
        - bytes
            .iter()
            .rev()
            .take(2)
            .take_while(|&&c| c == b'=')
            .count();
    let bytes = &bytes[..body];
    if bytes.len() % 4 == 1 {
        return Err(Base64Error::InvalidLength);
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3 + 2);
    for (k, chunk) in bytes.chunks(4).enumerate() {
        let mut v = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            let d = value(c).ok_or(Base64Error::InvalidChar(k * 4 + i))?;
            v |= d << (18 - 6 * i);
        }
        let [_, b0, b1, b2] = v.to_be_bytes();
        out.extend_from_slice(&[b0, b1, b2][..chunk.len() - 1]);
    }
    Ok(out)
}

/// `#[serde(with = "crate::bytes::base64")]` for `Vec<u8>`.
pub mod base64 {
    use super::*;

    /// Serialise as a base64 string.
    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&encode(bytes))
    }

    /// Deserialise from a base64 string.
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(d)?;
        decode(&text).map_err(serde::de::Error::custom)
    }
}

/// `#[serde(with = "crate::bytes::base64_opt")]` for `Option<Vec<u8>>`.
pub mod base64_opt {
    use super::*;

    /// Serialise as a base64 string, or `null`.
    pub fn serialize<S: Serializer>(bytes: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        match bytes {
            Some(b) => s.serialize_some(&encode(b)),
            None => s.serialize_none(),
        }
    }

    /// Deserialise from a base64 string or `null`.
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|t| decode(&t).map_err(serde::de::Error::custom))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc4648_vectors() {
        // RFC 4648 section 10: the prefixes of "foobar".
        let coded = [
            "", "Zg==", "Zm8=", "Zm9v", "Zm9vYg==", "Zm9vYmE=", "Zm9vYmFy",
        ];
        for (i, coded) in coded.into_iter().enumerate() {
            let plain = &b"foobar"[..i];
            assert_eq!(encode(plain), coded);
            assert_eq!(decode(coded).expect("decode"), plain);
            assert_eq!(
                decode(coded.trim_end_matches('=')).expect("unpadded"),
                plain
            );
        }
    }

    #[test]
    fn every_byte_round_trips() {
        let all: Vec<u8> = (0..=255u8).chain((0..=255u8).rev()).collect();
        for len in 0..all.len() {
            assert_eq!(decode(&encode(&all[..len])).expect("decode"), &all[..len]);
        }
        assert_eq!(encode(&[0xfb, 0xff]), "+/8=");
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(decode("Zm9v!A"), Err(Base64Error::InvalidChar(4)));
        assert_eq!(decode("Zm=v"), Err(Base64Error::InvalidChar(2)));
        assert_eq!(decode("Zm9vY"), Err(Base64Error::InvalidLength));
        assert_eq!(decode("Zg==="), Err(Base64Error::InvalidChar(2)));
    }
}
