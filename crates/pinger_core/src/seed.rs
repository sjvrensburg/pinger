//! Deterministic seed derivation.
//!
//! Every random decision in the game derives from one campaign [`Seed`] through
//! labelled sub-streams, so adding a new random consumer never shifts the values
//! existing consumers see. The hash is implemented here (FNV-1a + SplitMix64)
//! rather than taken from `std`, because `std`'s hashers are not guaranteed
//! stable across Rust releases and seeds must reproduce forever.
//!
//! Feed a derived seed into `rand_chacha::ChaCha8Rng::seed_from_u64` when a
//! full RNG is needed. Never use `thread_rng`/`rand::rng()` in simulation code.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Seed(pub u64);

impl Seed {
    /// A child seed for a named purpose, e.g. `campaign.derive("sector/3/carve")`.
    pub fn derive(self, label: &str) -> Seed {
        Seed(splitmix64(self.0 ^ fnv1a64(label.as_bytes())))
    }

    /// A child seed for an indexed item, e.g. one per chamber.
    pub fn derive_index(self, index: u64) -> Seed {
        Seed(splitmix64(
            self.0 ^ splitmix64(index.wrapping_add(0x9E37_79B9_7F4A_7C15)),
        ))
    }
}

pub(crate) fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

pub(crate) fn splitmix64(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frozen vectors: if this test fails, every existing seed changed meaning.
    #[test]
    fn derivation_is_frozen() {
        let s = Seed(42);
        assert_eq!(s.derive("sector/0/carve"), s.derive("sector/0/carve"));
        assert_ne!(s.derive("a"), s.derive("b"));
        assert_ne!(s.derive_index(0), s.derive_index(1));
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(splitmix64(0), 0xe220_a839_7b1d_cdaf);
    }
}
