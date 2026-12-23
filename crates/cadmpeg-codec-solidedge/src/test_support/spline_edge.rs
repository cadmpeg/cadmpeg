// SPDX-License-Identifier: Apache-2.0
//! Synthetic spline edge records of topology proxies
//! (`docs/formats/solidedge.md` §7.6).

/// A spline edge record with its geometry class identifier and the 13 bytes
/// after its knots. The poles are in metres.
pub(crate) fn spline_edge_record(flag: u32, poles: &[[f64; 3]], knots: &[f64]) -> Vec<u8> {
    let count = |values: usize| u32::try_from(values).unwrap().to_le_bytes();
    let mut bytes = vec![0x2e, 0x54, 0xc8, 0x71, 0x16, 0x3a];
    bytes.extend([0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02]);
    bytes.push(27);
    bytes.extend(count(poles.len()));
    for value in poles.iter().flatten() {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(flag.to_le_bytes());
    bytes.extend(count(knots.len()));
    for value in knots {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0; 13]);
    bytes
}
