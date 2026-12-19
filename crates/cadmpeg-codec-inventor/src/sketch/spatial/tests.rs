// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::test_fixtures::{content_at, parse as with_source};

fn record() -> Vec<u8> {
    let mut bytes = content_at(7, 31, &[]);
    bytes.extend_from_slice(&(-7_i32).to_le_bytes());
    bytes.extend_from_slice(&9_u32.to_le_bytes());
    bytes.extend_from_slice(&8_u16.to_le_bytes());
    bytes.extend_from_slice(&0x3000_u16.to_le_bytes());
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend_from_slice(&16_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    for reference in [0x8000_0002_u32, 0x8000_0003] {
        bytes.extend_from_slice(&reference.to_le_bytes());
    }
    for value in [0x1234_u32, 0x5678] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in [-1.0_f64, -2.0, -3.0, 4.0, 5.0, 6.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

#[test]
fn state_header_members_values_and_bounds_exhaust_the_spatial_record() {
    let bytes = record();
    let parsed = with_source(&bytes, |ctx, source| {
        parse(ctx, source, 31).expect("spatial sketch")
    });
    assert_eq!(parsed.save_version_major, 31);
    assert_eq!(parsed.state, -7);
    assert!(parsed.header.stamps.is_empty());
    assert_eq!(parsed.count_value, 9);
    assert_eq!(parsed.entities.marker(), 8);
    assert_eq!(
        parsed
            .entities
            .references()
            .iter()
            .map(|item| item.index())
            .collect::<Vec<_>>(),
        [2, 3]
    );
    assert_eq!(parsed.values, [0x1234, 0x5678]);
    assert_eq!(parsed.lower.map(FiniteReal::get), [-1.0, -2.0, -3.0]);
    assert_eq!(parsed.upper.map(FiniteReal::get), [4.0, 5.0, 6.0]);
    for len in 0..bytes.len() {
        with_source(&bytes[..len], |ctx, source| {
            assert!(parse(ctx, source, 31).is_err());
        });
    }
    let mut extended = bytes;
    extended.push(0);
    with_source(&extended, |ctx, source| {
        assert!(parse(ctx, source, 31).is_err());
    });
}

/// A counted reference list: marker, `0x3000`, count, metadata when the
/// count is nonzero, then the references.
fn list(marker: u16, references: &[u32]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&marker.to_le_bytes());
    bytes.extend_from_slice(&0x3000_u16.to_le_bytes());
    let count = u32::try_from(references.len()).expect("fixture count");
    bytes.extend_from_slice(&count.to_le_bytes());
    if !references.is_empty() {
        if marker == 8 {
            bytes.extend_from_slice(&16_u16.to_le_bytes());
            bytes.extend_from_slice(&0_u16.to_le_bytes());
        } else {
            bytes.extend_from_slice(&2_u32.to_le_bytes());
            bytes.extend_from_slice(&0_u32.to_le_bytes());
        }
    }
    for reference in references {
        bytes.extend_from_slice(&reference.to_le_bytes());
    }
    bytes
}

fn arc(version: u8) -> Vec<u8> {
    let stamps: &[i32] = if version >= 25 {
        &[-1, -1]
    } else if version >= 23 {
        &[-1]
    } else {
        &[]
    };
    let mut bytes = content_at(7, version, stamps);
    bytes.extend_from_slice(&0x40_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&0x8000_0010_u32.to_le_bytes());
    if version > 21 {
        bytes.extend_from_slice(&0_u32.to_le_bytes());
    }
    bytes.extend_from_slice(&list(2, &[0x8000_0079, 0x8000_007d]));
    for value in [1.0_f64, 2.0, 3.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&5.0_f64.to_le_bytes());
    bytes.extend_from_slice(&0.5_f64.to_le_bytes());
    bytes.extend_from_slice(&2.5_f64.to_le_bytes());
    bytes.extend_from_slice(&0x8000_0069_u32.to_le_bytes());
    bytes
}

#[test]
fn arc_fields_exhaust_the_record_at_each_stamp_form() {
    for version in [20_u8, 23, 25, 31] {
        let bytes = arc(version);
        let parsed = with_source(&bytes, |_, source| {
            parse_arc(source, version).expect("spatial arc")
        });
        assert_eq!(parsed.save_version_major, version);
        assert_eq!(parsed.entity_flags, 0x40);
        assert_eq!(parsed.values.len(), if version > 21 { 3 } else { 2 });
        assert_eq!(parsed.values[1], 0x8000_0010);
        assert_eq!(parsed.points.marker(), 2);
        assert_eq!(parsed.points.references().len(), 2);
        assert_eq!(parsed.center.map(FiniteReal::get), [1.0, 2.0, 3.0]);
        assert_eq!(parsed.normal.map(FiniteReal::get), [0.0, 0.0, 1.0]);
        assert_eq!(parsed.direction.map(FiniteReal::get), [1.0, 0.0, 0.0]);
        assert_eq!(parsed.radius.get(), 5.0);
        assert_eq!(parsed.start.get(), 0.5);
        assert_eq!(parsed.end.get(), 2.5);
        assert_eq!(parsed.center_point.index(), 0x69);
        for len in 0..bytes.len() {
            with_source(&bytes[..len], |_, source| {
                assert!(parse_arc(source, version).is_err());
            });
        }
        let mut extended = bytes;
        extended.push(0);
        with_source(&extended, |_, source| {
            assert!(parse_arc(source, version).is_err());
        });
    }
}

fn constraint(version: u8, tail: bool) -> Vec<u8> {
    let mut bytes = content_at(7, version, &[]);
    bytes.extend_from_slice(&(-1_i32).to_le_bytes());
    bytes.extend_from_slice(&0x8000_00f2_u32.to_le_bytes());
    bytes.extend_from_slice(&list(2, &[0x8000_00e0, 0x8000_00ef]));
    bytes.push(0_u8);
    bytes.extend_from_slice(&0x8000_001e_u32.to_le_bytes());
    bytes.extend_from_slice(&list(6, &[]));
    bytes.extend_from_slice(&list(6, &[]));
    if tail {
        bytes.extend_from_slice(&1_u32.to_le_bytes());
    }
    bytes
}

#[test]
fn constraint_envelope_reads_with_and_without_the_trailing_word() {
    // A point-on-curve record from version 21 carries the trailing word.
    let bytes = constraint(25, true);
    let parsed = with_source(&bytes, |_, source| {
        parse_constraint(source, 25, ConstraintKind::PointOnCurve).expect("constraint")
    });
    assert_eq!(parsed.state, -1);
    assert_eq!(parsed.kind, ConstraintKind::PointOnCurve);
    assert_eq!(parsed.entities.references().len(), 2);
    assert_eq!(parsed.sketch.index(), 0x1e);
    assert_eq!(parsed.tail, Some(1));
    // The same envelope without the word reads at version 20, where the
    // trailing word is absent.
    let bytes = constraint(20, false);
    let parsed = with_source(&bytes, |_, source| {
        parse_constraint(source, 20, ConstraintKind::PointOnCurve).expect("constraint")
    });
    assert_eq!(parsed.tail, None);
    assert_eq!(parsed.save_version_major, 20);
    // A fixed relation stores one entity and no trailing word.
    let mut bytes = content_at(7, 23, &[]);
    bytes.extend_from_slice(&(-1_i32).to_le_bytes());
    bytes.extend_from_slice(&0x8000_0303_u32.to_le_bytes());
    bytes.extend_from_slice(&list(2, &[0x8000_005d]));
    bytes.push(0_u8);
    bytes.extend_from_slice(&0x8000_005c_u32.to_le_bytes());
    bytes.extend_from_slice(&list(6, &[]));
    bytes.extend_from_slice(&list(6, &[]));
    let parsed = with_source(&bytes, |_, source| {
        parse_constraint(source, 23, ConstraintKind::Fixed).expect("fixed relation")
    });
    assert_eq!(parsed.kind, ConstraintKind::Fixed);
    assert_eq!(parsed.entities.references().len(), 1);
    assert_eq!(parsed.tail, None);
    // A record that matches neither read stays unread.
    let mut bytes = constraint(25, true);
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    with_source(&bytes, |_, source| {
        assert!(parse_constraint(source, 25, ConstraintKind::PointOnCurve).is_err());
    });
    // Every truncation fails both reads but one: dropping exactly the
    // trailing word leaves a record the shorter read consumes.
    let full = constraint(25, true);
    for len in 0..full.len() {
        if len == full.len() - 4 {
            continue;
        }
        with_source(&full[..len], |_, source| {
            assert!(parse_constraint(source, 25, ConstraintKind::PointOnCurve).is_err());
        });
    }
}
