//! A stable, platform-independent hasher for checksums (determinism checks,
//! replays, generated-content snapshots).
//!
//! `std`'s hashers are randomly keyed or unspecified across releases, so they must
//! never feed a checksum. [`StableHasher`] is FNV-1a 64 over little-endian bytes,
//! finished with SplitMix64. Its output is frozen by a test.

use crate::seed::{fnv1a64, splitmix64};

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Streaming FNV-1a 64 with a SplitMix64 finaliser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StableHasher(u64);

impl Default for StableHasher {
    fn default() -> Self {
        Self(FNV_OFFSET)
    }
}

impl StableHasher {
    /// A fresh hasher.
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed raw bytes.
    pub fn write(&mut self, bytes: &[u8]) -> &mut Self {
        for b in bytes {
            self.0 ^= u64::from(*b);
            self.0 = self.0.wrapping_mul(FNV_PRIME);
        }
        self
    }

    /// Feed a `u64` (little-endian).
    pub fn write_u64(&mut self, v: u64) -> &mut Self {
        self.write(&v.to_le_bytes())
    }

    /// Feed an `i64` (little-endian).
    pub fn write_i64(&mut self, v: i64) -> &mut Self {
        self.write(&v.to_le_bytes())
    }

    /// Feed an `f32` by its bit pattern (so `-0.0 != 0.0` and NaN payloads count).
    pub fn write_f32(&mut self, v: f32) -> &mut Self {
        self.write(&v.to_bits().to_le_bytes())
    }

    /// Feed a slice of `f32`s by bit pattern.
    pub fn write_f32s(&mut self, vs: &[f32]) -> &mut Self {
        for v in vs {
            self.write_f32(*v);
        }
        self
    }

    /// Feed a bool as one byte.
    pub fn write_bool(&mut self, v: bool) -> &mut Self {
        self.write(&[u8::from(v)])
    }

    /// Feed a string, length-prefixed so `("ab","c")` and `("a","bc")` differ.
    pub fn write_str(&mut self, s: &str) -> &mut Self {
        self.write_u64(s.len() as u64).write(s.as_bytes())
    }

    /// The well-mixed 64-bit result.
    pub fn finish(&self) -> u64 {
        splitmix64(self.0)
    }
}

/// Hash `bytes` in one go (same as `StableHasher::new().write(bytes).finish()`).
pub fn stable_hash(bytes: &[u8]) -> u64 {
    splitmix64(fnv1a64(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_frozen() {
        // Changing these breaks every stored replay and snapshot.
        assert_eq!(stable_hash(b""), splitmix64(FNV_OFFSET));
        assert_eq!(
            StableHasher::new().write(b"a").finish(),
            splitmix64(0xaf63_dc4c_8601_ec8c)
        );
        assert_eq!(
            StableHasher::new().write_u64(1).finish(),
            0xc2be_3627_c2bf_e353
        );
    }

    #[test]
    fn streaming_matches_one_shot() {
        let mut h = StableHasher::new();
        h.write(b"ab").write(b"cd");
        assert_eq!(h.finish(), stable_hash(b"abcd"));
    }

    #[test]
    fn strings_are_length_prefixed() {
        let mut a = StableHasher::new();
        a.write_str("ab").write_str("c");
        let mut b = StableHasher::new();
        b.write_str("a").write_str("bc");
        assert_ne!(a.finish(), b.finish());
    }

    #[test]
    fn signed_zero_differs() {
        let mut a = StableHasher::new();
        a.write_f32(0.0);
        let mut b = StableHasher::new();
        b.write_f32(-0.0);
        assert_ne!(a.finish(), b.finish());
    }
}
