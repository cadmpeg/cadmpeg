// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::reference_list::push_list;
use crate::test_support::test_fixtures::{content_at, parse as with_source};

/// A counted reference list: marker, `0x3000`, count, metadata when the
/// count is nonzero, then the references.
fn list(marker: u16, references: &[u32]) -> Vec<u8> {
    let metadata: &[u32] = if marker == 8 { &[16] } else { &[2, 0] };
    let mut bytes = Vec::new();
    push_list(&mut bytes, marker, metadata, references);
    bytes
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

/// The content header stamps a member record carries at each version.
fn stamps(version: u8) -> &'static [i32] {
    match version {
        0..=22 => &[],
        23..=24 => &[-1],
        _ => &[-1, -1],
    }
}

/// The shared member prefix: content header, entity flags, and the value
/// words whose second names the owning spatial sketch.
fn member(version: u8) -> Vec<u8> {
    let mut bytes = content_at(7, version, stamps(version));
    bytes.extend_from_slice(&0x41_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&0x8000_0010_u32.to_le_bytes());
    if version > 21 {
        bytes.extend_from_slice(&0_u32.to_le_bytes());
    }
    bytes
}

/// A spline with a clamped cubic curve block of four poles and a retained
/// tail.
fn spline(version: u8, tail: &[u8]) -> Vec<u8> {
    let mut bytes = member(version);
    bytes.extend_from_slice(&list(2, &[0x8000_0079, 0x8000_007d]));
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(&1e-9_f64.to_le_bytes());
    bytes.extend_from_slice(&8_u32.to_le_bytes());
    bytes.extend_from_slice(&8_u32.to_le_bytes());
    bytes.extend_from_slice(&8_u32.to_le_bytes());
    for knot in [0.0_f64, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0] {
        bytes.extend_from_slice(&knot.to_le_bytes());
    }
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&8_u32.to_le_bytes());
    bytes.extend_from_slice(&4_u32.to_le_bytes());
    bytes.extend_from_slice(&4_u32.to_le_bytes());
    bytes.extend_from_slice(&8_u32.to_le_bytes());
    for pole in [
        [0.0_f64, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [2.0, 1.0, 0.0],
        [3.0, 1.0, 0.0],
    ] {
        for coordinate in pole {
            bytes.extend_from_slice(&coordinate.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&1e-12_f64.to_le_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&0.0_f64.to_le_bytes());
    bytes.extend_from_slice(&1.0_f64.to_le_bytes());
    bytes.extend_from_slice(&0.5_f64.to_le_bytes());
    bytes.extend_from_slice(tail);
    bytes
}

#[test]
fn spline_reads_the_curve_block_and_retains_the_tail() {
    for version in [20_u8, 23, 25, 31] {
        let tail = [0xAA_u8; 12];
        let bytes = spline(version, &tail);
        let parsed = with_source(&bytes, |ctx, source| {
            parse_spline(ctx, source, version).expect("spatial spline")
        });
        assert_eq!(parsed.save_version_major, version);
        assert_eq!(parsed.entity_flags, 0x41);
        assert_eq!(parsed.values.len(), if version > 21 { 3 } else { 2 });
        assert_eq!(parsed.values[1], 0x8000_0010);
        assert_eq!(parsed.points.marker(), 2);
        assert_eq!(parsed.points.references().len(), 2);
        assert_eq!(parsed.state, 1);
        let curve = &parsed.curve;
        assert_eq!(curve.form, 0);
        assert_eq!(curve.degree, 3);
        assert_eq!(curve.tolerance.get(), 1e-9);
        assert_eq!(curve.knot_value, 8);
        assert_eq!(
            curve
                .knots
                .iter()
                .map(|knot| knot.get())
                .collect::<Vec<_>>(),
            [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]
        );
        assert_eq!(curve.weight_value, 0);
        assert!(curve.weights.is_empty());
        assert_eq!(curve.pole_value, 4);
        assert_eq!(curve.poles.len(), 4);
        assert_eq!(curve.poles[3].map(FiniteReal::get), [3.0, 1.0, 0.0]);
        assert_eq!(curve.pole_tolerance.get(), 1e-12);
        assert_eq!(curve.values, [1, 1]);
        assert_eq!(curve.interval.map(FiniteReal::get), [0.0, 1.0]);
        assert_eq!(parsed.terminal_value.get(), 0.5);
        assert_eq!(parsed.tail_len, 12);
        assert_eq!(
            parsed.tail_sha256,
            String::from(Sha256Digest::digest(&tail))
        );
        // Every truncation before the end of the primary block fails; a
        // shorter tail is retained with its own length and digest.
        let primary_end = bytes.len() - tail.len();
        for len in 0..primary_end {
            with_source(&bytes[..len], |ctx, source| {
                assert!(parse_spline(ctx, source, version).is_err());
            });
        }
        for len in primary_end..bytes.len() {
            let parsed = with_source(&bytes[..len], |ctx, source| {
                parse_spline(ctx, source, version).expect("retained tail")
            });
            assert_eq!(
                parsed.tail_len,
                u64::try_from(len - primary_end).expect("length")
            );
        }
    }
}
