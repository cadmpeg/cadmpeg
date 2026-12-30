// SPDX-License-Identifier: Apache-2.0
//! Synthetic assembly pick bodies for §9.7.

pub(crate) fn ref_plane_body(
    word: u32,
    name: &str,
    point: [f64; 3],
    normal: [f64; 3],
    x_axis: [f64; 3],
) -> Vec<u8> {
    let units: Vec<u16> = name.encode_utf16().collect();
    let mut body = Vec::new();
    body.extend_from_slice(&word.to_le_bytes());
    body.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    for unit in units {
        body.extend_from_slice(&unit.to_le_bytes());
    }
    body.extend_from_slice(&[0x01, 0x19, 0x00, 0x07, 0x00, 0x00, 0x00, 0x0E]);
    for value in point.into_iter().chain(normal).chain(x_axis) {
        body.extend_from_slice(&value.to_le_bytes());
    }
    body.extend_from_slice(&[0_u8; 32]);
    body
}

pub(crate) fn line_proxy_body(
    prefix_len: usize,
    kind: u8,
    start: [f64; 3],
    direction: [f64; 3],
    length: f64,
) -> Vec<u8> {
    let mut body: Vec<u8> = std::iter::repeat_n(0_u8, prefix_len).collect();
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.extend_from_slice(&[0_u8; 11]);
    body.extend_from_slice(&[0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02]);
    body.push(kind);
    for value in start.into_iter().chain(direction).chain([0.0, length]) {
        body.extend_from_slice(&value.to_le_bytes());
    }
    body
}
