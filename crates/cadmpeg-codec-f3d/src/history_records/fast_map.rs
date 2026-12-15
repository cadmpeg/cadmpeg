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
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.mix(u64::from(byte));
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
