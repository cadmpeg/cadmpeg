// SPDX-License-Identifier: Apache-2.0
//! The hasher of identity tables.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::hash::{BuildHasherDefault, Hasher};

/// Fast deterministic hasher for bounded internal document identity tables.
///
/// The final mix makes the low bits, by which a hash table places a key,
/// depend on every byte of the key. Without it they depend mostly on its last
/// bytes, and ids that differ only before a shared tail collide in long probe
/// runs.
#[derive(Default)]
pub struct IdentityHasher(u64);

impl IdentityHasher {
    #[inline]
    fn mix(&mut self, word: u64) {
        let mixed = self.0.rotate_left(5) ^ word;
        // wrapping-exception: 64-bit multiplicative hash mixing operates modulo 2^64
        self.0 = mixed.wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for IdentityHasher {
    #[inline]
    fn finish(&self) -> u64 {
        let folded = self.0 ^ (self.0 >> 32);
        // wrapping-exception: 64-bit multiplicative hash mixing operates modulo 2^64
        let mixed = folded.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed ^ (mixed >> 29)
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks {
            if let Ok(arr) = <[u8; 8]>::try_from(chunk) {
                self.mix(u64::from_ne_bytes(arr));
            }
        }
        let rem = chunks.remainder();
        if !rem.is_empty() {
            let mut tail = [0_u8; 8];
            tail[..rem.len()].copy_from_slice(rem);
            self.mix(u64::from_ne_bytes(tail));
        }
    }

    #[inline]
    fn write_u64(&mut self, value: u64) {
        self.mix(value);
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
    fn write_usize(&mut self, value: usize) {
        self.mix(cadmpeg_core::decode::u64_from_index(value));
    }
}

/// Builds the fast deterministic hasher of identity tables.
pub type FastBuildHasher = BuildHasherDefault<IdentityHasher>;

/// Indexes `records` by the first occurrence of each key returned by `id`,
/// mapping each entry with `value`.
pub fn first_by<'a, K: Eq + std::hash::Hash, T, V>(
    records: &'a [T],
    id: impl Fn(&'a T) -> K,
    value: impl Fn(usize, &'a T) -> V,
) -> std::collections::HashMap<K, V> {
    let mut found = std::collections::HashMap::with_capacity(records.len());
    for (at, record) in records.iter().enumerate() {
        found.entry(id(record)).or_insert_with(|| value(at, record));
    }
    found
}
