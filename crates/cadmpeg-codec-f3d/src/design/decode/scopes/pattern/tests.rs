// SPDX-License-Identifier: Apache-2.0
fn append_header(bytes: &mut Vec<u8>, record_index: u32) {
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(b"999");
    bytes.extend_from_slice(&record_index.to_le_bytes());
}
fn append_transform_record(bytes: &mut Vec<u8>, record_index: u32, translation: [f64; 3]) {
    append_header(bytes, record_index);
    for value in [
        1.0,
        0.0,
        0.0,
        translation[0],
        0.0,
        1.0,
        0.0,
        translation[1],
        0.0,
        0.0,
        1.0,
        translation[2],
        0.0,
        0.0,
        0.0,
        1.0,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}
mod rectangular_instance_caps;
