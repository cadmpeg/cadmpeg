// SPDX-License-Identifier: Apache-2.0
//! Synthetic sweep lane records for crate tests.

use super::put_class_declaration;

pub(crate) fn sweep_operand(
    bytes: &mut Vec<u8>,
    component: Option<&str>,
    diameter_m: Option<f64>,
) -> (usize, usize, usize) {
    let contact = put_class_declaration(bytes, 1, "moWireContact_c");
    for value in [0.0f64, 0.0, 1.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in [0u32, 1, u32::MAX] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&2u16.to_le_bytes());
    for value in [0.0f64, 0.0, -1.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    if let Some(component) = component {
        put_class_declaration(bytes, 1, "moGeneralCurveRef_w");
        put_class_declaration(bytes, 1, component);
    } else {
        bytes.extend_from_slice(&[0x23, 0x81, 0x25, 0x81]);
    }
    let prefix = bytes.len();
    bytes.extend_from_slice(&[0x2b, 0x80, 2, 0, 0, 0, 0, 0, 0, 0]);
    bytes.resize(prefix + 81 + 52 + 33, 0);
    bytes[prefix + 45..prefix + 61].fill(0xff);
    let source = prefix + 81;
    bytes[source..source + 4].copy_from_slice(&11u32.to_le_bytes());
    bytes[source + 4..source + 8].copy_from_slice(&7u32.to_le_bytes());
    for at in [32, 36, 40] {
        bytes[source + at..source + at + 4].copy_from_slice(&(-12345i32).to_le_bytes());
    }
    bytes[source + 48..source + 52].copy_from_slice(&16000u32.to_le_bytes());
    let tail = source + 52;
    bytes[tail + 12..tail + 16].fill(0xff);
    bytes[tail + 24..tail + 32].copy_from_slice(&1.0f64.to_le_bytes());
    bytes.extend_from_slice(&[0xff; 8]);
    bytes.extend_from_slice(&[0; 6]);
    let options = bytes.len();
    bytes.resize(options + 105, 0);
    bytes[options + 8..options + 16].copy_from_slice(&1.0f64.to_le_bytes());
    if let Some(diameter_m) = diameter_m {
        bytes[options + 86..options + 90].copy_from_slice(&[1, 0, 0, 0]);
        bytes[options + 90..options + 98].copy_from_slice(&diameter_m.to_le_bytes());
    }
    (contact, source, options)
}

/// Gives the 105 bytes of sweep options `options` the form that holds a twist.
pub(crate) fn put_sweep_twist(options: &mut [u8], twist: f64, turns: f64) {
    options[4] = 8;
    options[34] = 2;
    options[56..60].copy_from_slice(&1u32.to_le_bytes());
    options[60..64].copy_from_slice(&1u32.to_le_bytes());
    options[64..72].copy_from_slice(&twist.to_le_bytes());
    options[72..80].copy_from_slice(&turns.to_le_bytes());
}

pub(crate) fn put_component_reference(
    payload: &mut [u8],
    prefix: usize,
    source: u32,
    timestamp: u32,
) {
    payload[prefix..prefix + 10].copy_from_slice(&[0x2b, 0x80, 2, 0, 0, 0, 0, 0, 0, 0]);
    payload[prefix + 45..prefix + 61].fill(0xff);
    let at = prefix + 81;
    payload[at..at + 4].copy_from_slice(&source.to_le_bytes());
    payload[at + 4..at + 8].copy_from_slice(&timestamp.to_le_bytes());
    payload[at + 16..at + 20].copy_from_slice(&0x65u32.to_le_bytes());
    payload[at + 24..at + 28].fill(0xff);
    for offset in [32, 36, 40] {
        payload[at + offset..at + offset + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    }
    payload[at + 48..at + 52].copy_from_slice(&[0xf8, 0x2a, 0, 0]);
}
