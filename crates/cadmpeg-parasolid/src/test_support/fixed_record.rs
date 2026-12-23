// SPDX-License-Identifier: Apache-2.0
//! Writers for hand-built fixed-length records.

/// One fixed-length record: a `00 <tag>` header then zeroed payload the caller
/// fills at the documented offsets.
#[must_use]
pub fn record(tag: u8, len: usize) -> Vec<u8> {
    let mut record = [u8::default()].repeat(len);
    record[0] = 0x00;
    record[1] = tag;
    record
}

/// Write a big-endian reference at `at`.
pub fn put_ref(record: &mut [u8], at: usize, reference: u16) {
    record[at..at + 2].copy_from_slice(&reference.to_be_bytes());
}

/// Write a big-endian `f64` at `at`.
pub fn put_f64(record: &mut [u8], at: usize, value: f64) {
    record[at..at + 8].copy_from_slice(&value.to_be_bytes());
}

/// Write a big-endian three-vector at `at`.
pub fn put_vec3(record: &mut [u8], at: usize, xyz: [f64; 3]) {
    for (index, value) in xyz.into_iter().enumerate() {
        put_f64(record, at + index * 8, value);
    }
}

/// A `FACE` record whose pointers are
/// `[next, previous, first loop, shell, surface]`, with sense `+`.
#[must_use]
pub fn face_record(xmt: u16, tolerance: f64, pointers: [u16; 5]) -> Vec<u8> {
    let mut face = record(14, 39);
    put_ref(&mut face, 2, xmt);
    put_f64(&mut face, 10, tolerance);
    for (offset, pointer) in [18, 20, 22, 24, 26].into_iter().zip(pointers) {
        put_ref(&mut face, offset, pointer);
    }
    face[28] = b'+';
    face
}

/// A `LOOP` record whose pointers are `[first fin, face, next loop]`.
#[must_use]
pub fn loop_record(xmt: u16, pointers: [u16; 3]) -> Vec<u8> {
    let mut loop_ = record(15, 16);
    put_ref(&mut loop_, 2, xmt);
    for (offset, pointer) in [10, 12, 14].into_iter().zip(pointers) {
        put_ref(&mut loop_, offset, pointer);
    }
    loop_
}

/// A `FIN` record whose pointers are
/// `[loop, forward, backward, vertex, other, edge, curve]`.
#[must_use]
pub fn fin_record(xmt: u16, pointers: [u16; 7], sense: u8) -> Vec<u8> {
    let mut fin = record(17, 23);
    put_ref(&mut fin, 2, xmt);
    for (offset, pointer) in [6, 8, 10, 12, 14, 16, 18].into_iter().zip(pointers) {
        put_ref(&mut fin, offset, pointer);
    }
    fin[22] = sense;
    fin
}

/// A type-52 cone record about +Z from the origin, with reference +X and a
/// radius of 1 mm.
#[must_use]
pub fn cone_record(xmt: u16, sine: f64, cosine: f64) -> Vec<u8> {
    let mut bytes = record(0x34, 115);
    put_ref(&mut bytes, 2, xmt);
    bytes[18] = b'+';
    put_vec3(&mut bytes, 43, [0.0, 0.0, 1.0]);
    put_f64(&mut bytes, 67, 0.001);
    put_f64(&mut bytes, 75, sine);
    put_f64(&mut bytes, 83, cosine);
    put_vec3(&mut bytes, 91, [1.0, 0.0, 0.0]);
    bytes
}
