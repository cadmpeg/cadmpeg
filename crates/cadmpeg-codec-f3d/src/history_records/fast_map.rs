// SPDX-License-Identifier: Apache-2.0
//! Fast non-cryptographic hash maps and sets for internal bounded slot tables.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// Fast non-cryptographic hasher for internal bounded slot-index tables.
#[derive(Default)]
pub(crate) struct SlotHasher(u64);

impl SlotHasher {
    #[inline]
    fn mix(&mut self, value: u64) {
        let mixed = self.0.rotate_left(5) ^ value;
        // wrapping-exception: 64-bit multiplicative hash mixing operates modulo 2^64
        self.0 = mixed.wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for SlotHasher {
    #[inline]
    fn finish(&self) -> u64 {
        let mut h = self.0;
        h ^= h >> 33;
        // wrapping-exception: 64-bit multiplicative finalizer operates modulo 2^64
        h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
        h ^= h >> 33;
        // wrapping-exception: 64-bit multiplicative finalizer operates modulo 2^64
        h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        h ^ (h >> 33)
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks {
            let mut buf = [0_u8; 8];
            buf.copy_from_slice(chunk);
            self.mix(u64::from_ne_bytes(buf));
        }
        let rem = chunks.remainder();
        if !rem.is_empty() {
            let mut buf = [0_u8; 8];
            buf[..rem.len()].copy_from_slice(rem);
            self.mix(u64::from_ne_bytes(buf));
        }
    }

    #[inline]
    fn write_i64(&mut self, value: i64) {
        self.mix(u64::from_ne_bytes(value.to_ne_bytes()));
    }

    #[inline]
    fn write_u32(&mut self, value: u32) {
        self.mix(u64::from(value));
    }

    #[inline]
    fn write_u64(&mut self, value: u64) {
        self.mix(value);
    }
}

pub(crate) type FastBuildHasher = BuildHasherDefault<SlotHasher>;
pub(crate) type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
pub(crate) type FastSet<T> = HashSet<T, FastBuildHasher>;

#[cfg(test)]
mod tests {
    use super::FastBuildHasher;
    use std::collections::HashSet;
    use std::hash::BuildHasher;

    #[test]
    fn slot_hasher_distributes_shared_prefix_strings() {
        let builder = FastBuildHasher::default();
        let mut hashes = HashSet::new();
        for i in 0_u32..512 {
            let key = format!("f3d:FusionAssetName/BREP.001:body-{i}");
            hashes.insert(builder.hash_one(key.as_str()));
        }
        assert!(
            hashes.len() >= 510,
            "unexpected collision rate: {}",
            hashes.len()
        );
    }
}
