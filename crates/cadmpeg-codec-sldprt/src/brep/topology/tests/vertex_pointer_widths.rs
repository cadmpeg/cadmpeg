// SPDX-License-Identifier: Apache-2.0
//! VERTEX records whose pointers mix widths, and their tolerance slots.

use super::*;

/// A native VERTEX: transmit index, node ID 149, five pointers, the
/// tolerance slot, and the owner pointer.
fn vertex(fields: [u32; 7], first: bool, tolerance: [u8; 8]) -> Vec<u8> {
    let mut bytes = vec![0, 0x12];
    if first {
        bytes.push(0xff);
    }
    crate::test_support::parasolid::wide::pointer(&mut bytes, fields[0]);
    bytes.extend(149_u32.to_be_bytes());
    for reference in &fields[1..6] {
        crate::test_support::parasolid::wide::pointer(&mut bytes, *reference);
    }
    bytes.extend(tolerance);
    crate::test_support::parasolid::wide::pointer(&mut bytes, fields[6]);
    bytes
}

const SHORT_FIELDS: [u32; 7] = [211, 0, 1, 0, 1, 60, 900];

#[test]
fn vertex_mixed_width_pointers_preserve_tolerance_and_owner() {
    for first in [false, true] {
        for wide_slot in 0..7 {
            let mut fields = SHORT_FIELDS;
            fields[wide_slot] = 65_535;
            let bytes = vertex(fields, first, 1.0e-8_f64.to_be_bytes());
            let readings = parse_vertex_candidates(&bytes, 0);
            assert_eq!(readings.len(), 1, "first {first}, wide slot {wide_slot}");
            let reading = &readings[0];
            assert_eq!(reading.record.attr, fields[0]);
            assert_eq!(reading.record.sequence, 149);
            assert_eq!(reading.record.refs, fields[1..6]);
            assert_eq!(reading.record.tolerance_m, Some(1.0e-8));
            assert_eq!(reading.record.owner, fields[6]);
            assert_eq!(reading.end, bytes.len());
            for missing in 1..=2 {
                assert!(parse_vertex_candidates(&bytes[..bytes.len() - missing], 0)
                    .iter()
                    .all(|reading| reading.record.attr != fields[0]));
            }
        }
    }
}

#[test]
fn vertex_null_tolerance_is_an_accurate_vertex() {
    let bytes = vertex(SHORT_FIELDS, false, MAGIC);
    let readings = parse_vertex_candidates(&bytes, 0);
    assert_eq!(readings.len(), 1);
    assert_eq!(readings[0].record.attr, SHORT_FIELDS[0]);
    assert_eq!(readings[0].record.tolerance_m, None);
    assert_eq!(readings[0].end, bytes.len());
}

#[test]
fn vertex_tolerance_slot_frames_only_a_finite_value() {
    for tolerance in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let bytes = vertex(SHORT_FIELDS, false, tolerance.to_be_bytes());
        assert!(
            parse_vertex_candidates(&bytes, 0).is_empty(),
            "tolerance {tolerance}"
        );
    }
    for tolerance in [0.0_f64, -1.0e-8, 1.0, 1.0e-302] {
        let bytes = vertex(SHORT_FIELDS, false, tolerance.to_be_bytes());
        let readings = parse_vertex_candidates(&bytes, 0);
        assert_eq!(readings.len(), 1, "tolerance {tolerance}");
        assert_eq!(readings[0].record.tolerance_m, Some(tolerance));
    }
}
