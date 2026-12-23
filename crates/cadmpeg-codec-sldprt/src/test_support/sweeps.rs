// SPDX-License-Identifier: Apache-2.0
//! Synthetic sweep lane records for crate tests.

/// Appends the declaration of the class `name` and returns its offset.
pub(crate) fn push_class(bytes: &mut Vec<u8>, name: &str) -> usize {
    let offset = bytes.len();
    bytes.extend(super::carchive::declaration(name));
    offset
}

/// Appends the wire contact of a sweep path, its curve wrapper and its
/// options, and returns the offsets of the contact, the component source and
/// the options. `component` declares the wrapper and its child class; the
/// repeated class tags stand for them where it is `None`. `diameter_m` is the
/// diameter of a circular section.
pub(crate) fn sweep_operand(
    bytes: &mut Vec<u8>,
    component: Option<&str>,
    diameter_m: Option<f64>,
) -> (usize, usize, usize) {
    let contact = push_class(bytes, "moWireContact_c");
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
        push_class(bytes, "moGeneralCurveRef_w");
        push_class(bytes, component);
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
    if let Some(diameter_m) = diameter_m {
        bytes[options + 86..options + 90].copy_from_slice(&[1, 0, 0, 0]);
        bytes[options + 90..options + 98].copy_from_slice(&diameter_m.to_le_bytes());
    }
    (contact, source, options)
}
