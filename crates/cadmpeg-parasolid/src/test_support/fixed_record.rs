// SPDX-License-Identifier: Apache-2.0
//! Writers for hand-built fixed-length records.

/// One fixed-length record: a `00 <tag>` header then zeroed payload the caller
/// fills at the documented offsets.
pub(crate) fn record(tag: u8, len: usize) -> Vec<u8> {
    let mut record = [u8::default()].repeat(len);
    record[0] = 0x00;
    record[1] = tag;
    record
}

/// Write a big-endian reference at `at`.
pub(crate) fn put_ref(record: &mut [u8], at: usize, reference: u16) {
    record[at..at + 2].copy_from_slice(&reference.to_be_bytes());
}

/// Write a big-endian `f64` at `at`.
pub(crate) fn put_f64(record: &mut [u8], at: usize, value: f64) {
    record[at..at + 8].copy_from_slice(&value.to_be_bytes());
}

/// Write a big-endian three-vector at `at`.
pub(crate) fn put_vec3(record: &mut [u8], at: usize, xyz: [f64; 3]) {
    for (index, value) in xyz.into_iter().enumerate() {
        put_f64(record, at + index * 8, value);
    }
}
