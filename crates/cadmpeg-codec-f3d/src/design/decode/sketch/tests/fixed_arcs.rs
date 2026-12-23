// SPDX-License-Identifier: Apache-2.0
//! The last pad byte of a circular curve tail after one or three point
//! references (`f3d.md` §3.1, DR-4486).

use super::super::{
    decode_sketch_curve_identities_from_stream, planar_curve_tail_for_payload, CircularFixedState,
    PlanarCurveTail, SketchCurveIdentity, CURRENT_SKETCH_CIRCULAR_TYPE,
    PLANAR_ANALYTIC_PAYLOAD_LEN,
};
use crate::loss::F3dLossCode;
use crate::records::sketch_geometry::SketchCurveGeometry;

/// The bytes from the point references of a tail on: `references` marked
/// references, the zero bytes and the last three bytes `pad` of its pad, the
/// curve flag `1` and the reference flag `0`, `marker`, the u32 `lane`, byte
/// `1`, and the closing fields.
fn short_tail(references: usize, pad: [u8; 3], marker: u8, lane: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    for index in 0..references {
        bytes.push(1);
        bytes.extend_from_slice(&u32::try_from(index + 10).unwrap().to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
    }
    if references == 1 {
        bytes.extend_from_slice(&[0; 2]);
    }
    bytes.extend_from_slice(&pad);
    bytes.extend_from_slice(&[1, 0, marker]);
    bytes.extend_from_slice(&lane.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&closing_fields(0));
    bytes
}

/// The u32 count `references`, that many marked references, byte `1`, twelve
/// bytes, f32 `1.0` twice, and five zero bytes.
fn closing_fields(references: u32) -> Vec<u8> {
    let mut bytes = references.to_le_bytes().to_vec();
    for index in 0..references {
        bytes.push(1);
        bytes.extend_from_slice(&(index + 90).to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
    }
    bytes.push(1);
    for value in [0.0f32, 0.4, 0.0, 1.0, 1.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[0; 5]);
    bytes
}

/// The length of [`closing_fields`] without a reference.
const CLOSING_LEN: usize = 30;

fn read(tail: &[u8], line: bool) -> Option<PlanarCurveTail> {
    let mut payload = vec![0xAA; PLANAR_ANALYTIC_PAYLOAD_LEN];
    payload.extend_from_slice(tail);
    planar_curve_tail_for_payload(&payload, 0, PLANAR_ANALYTIC_PAYLOAD_LEN, line)
}

#[test]
fn the_last_pad_byte_of_a_circular_tail_reads_the_tail_and_its_fixed_state() {
    for references in [1, 3] {
        for first in [0, 1] {
            for marker in [0, 1] {
                assert_eq!(
                    read(&short_tail(references, [first, 0, 1], marker, 0), false),
                    Some(PlanarCurveTail {
                        marker,
                        construction: Some(false),
                        short: true,
                        fixed: None,
                        circular: CircularFixedState::Fixed,
                        typed_assumed: false,
                        pad_byte_assumed: first == 1,
                    }),
                    "{references} references, first pad byte {first}"
                );
            }
        }
    }
}

#[test]
fn a_zero_last_pad_byte_states_no_fixed_circular_curve() {
    for references in [1, 3] {
        for lane in [0, 1] {
            let tail = read(&short_tail(references, [0; 3], 0, lane), false).expect("a tail");
            assert_eq!(tail.circular, CircularFixedState::Unstated);
            assert_eq!(tail.fixed, None);
            assert_eq!(tail.construction, Some(lane == 1));
        }
    }
}

#[test]
fn a_first_pad_byte_alone_leaves_a_circular_tail_unread() {
    for references in [1, 3] {
        assert_eq!(
            read(&short_tail(references, [1, 0, 0], 0, 0), false),
            None,
            "{references} references"
        );
    }
}

/// The bytes from the point references of a tail with three opaque bytes on.
fn long_tail(references: usize, pad: [u8; 3], marker: u8, (lane, flag): (u32, u8)) -> Vec<u8> {
    let mut bytes = short_tail(references, pad, marker, 0);
    bytes.truncate(bytes.len() - CLOSING_LEN - 8);
    bytes.extend_from_slice(&[1, 0, 0, marker]);
    bytes.extend_from_slice(&lane.to_le_bytes());
    bytes.push(flag);
    bytes.extend_from_slice(&closing_fields(0));
    bytes
}

#[test]
fn the_last_pad_byte_before_three_opaque_bytes_states_a_fixed_circular_curve() {
    for references in [1, 3] {
        for marker in [0, 1] {
            assert_eq!(
                read(&long_tail(references, [0, 0, 1], marker, (0, 1)), false),
                Some(PlanarCurveTail {
                    marker,
                    construction: Some(false),
                    short: false,
                    fixed: None,
                    circular: CircularFixedState::Fixed,
                    typed_assumed: false,
                    pad_byte_assumed: false,
                }),
                "{references} references"
            );
        }
    }
}

#[test]
fn the_last_pad_byte_leaves_a_circular_construction_tail_unread() {
    for references in [1, 3] {
        for tail in [
            short_tail(references, [0, 0, 1], 0, 1),
            long_tail(references, [0, 0, 1], 0, (1, 1)),
            long_tail(references, [1, 0, 1], 0, (0, 1)),
            long_tail(references, [0, 0, 1], 0, (1, 0)),
            long_tail(references, [0, 0, 1], 0, (0x101, 0)),
        ] {
            assert_eq!(read(&tail, false), None, "{references} references");
        }
    }
}

/// A tail that names curves or points after its lane, as a longer tail does.
#[test]
fn the_references_after_the_lane_belong_to_the_fixed_tail() {
    for references in [1, 3] {
        for (mut tail, count) in [
            (short_tail(references, [0, 0, 1], 0, 0), 1),
            (long_tail(references, [0, 0, 1], 0, (0, 1)), 2),
        ] {
            tail.truncate(tail.len() - CLOSING_LEN);
            let count_at = tail.len();
            tail.extend_from_slice(&closing_fields(count));
            assert!(
                read(&tail, false).is_some_and(|tail| tail.circular == CircularFixedState::Fixed)
            );
            for at in [count_at, count_at + 4, count_at + 9, count_at + 14] {
                let mut changed = tail.clone();
                changed[at] += 1;
                assert_eq!(read(&changed, false), None, "byte {at}");
            }
        }
    }
}

#[test]
fn a_tail_whose_fields_sit_one_byte_off_states_no_fixed_circular_curve() {
    for references in [1, 3] {
        for tail in [
            short_tail(references, [0, 0, 1], 0, 0),
            long_tail(references, [0, 0, 1], 0, (0, 1)),
        ] {
            let fields = 11 * references + if references == 1 { 5 } else { 3 };
            let mut later = tail.clone();
            later.insert(fields, 0);
            let mut earlier = tail.clone();
            earlier.remove(fields);
            let mut after_pad = tail.clone();
            after_pad.insert(fields - 1, 0);
            for moved in [later, earlier, after_pad] {
                assert!(
                    read(&moved, false)
                        .is_none_or(|tail| tail.circular == CircularFixedState::Unstated),
                    "{references} references: {moved:?}"
                );
            }
        }
    }
}

#[test]
fn each_field_after_the_pad_of_a_fixed_circular_tail_has_its_value() {
    let fields = 11 + 5;
    for (short, tail, closing) in [
        (true, short_tail(1, [0, 0, 1], 0, 0), fields + 8),
        (false, long_tail(1, [0, 0, 1], 0, (0, 1)), fields + 9),
    ] {
        let marker = fields + if short { 2 } else { 3 };
        let mut refused = vec![
            (fields, 2),
            (fields + 1, 1),
            (marker, 2),
            (closing - 1, 0),
            (closing + 4, 2),
        ];
        refused.push(if short { (fields, 0) } else { (fields + 2, 1) });
        refused.extend((closing + 17..closing + CLOSING_LEN).map(|at| (at, 7)));
        for (at, value) in refused {
            let mut changed = tail.clone();
            changed[at] = value;
            assert_eq!(read(&changed, false), None, "short {short} byte {at}");
        }
        for end in closing..tail.len() {
            assert_eq!(read(&tail[..end], false), None, "short {short} end {end}");
        }
        for at in closing + 5..closing + 17 {
            let mut changed = tail.clone();
            changed[at] = 7;
            assert!(read(&changed, false).is_some(), "short {short} byte {at}");
        }
    }
}

/// The fixed state stands in the fifth byte after one reference and in the
/// third byte after three.
#[test]
fn a_circle_reads_its_fixed_state_from_the_fifth_byte_after_its_reference() {
    for at in 0..5 {
        let mut tail = short_tail(1, [0; 3], 0, 0);
        tail[11 + at] = 1;
        let read = read(&tail, false);
        if at == 4 {
            assert!(read.is_some_and(|tail| tail.circular == CircularFixedState::Fixed));
        } else {
            assert_eq!(read, None, "byte {at}");
        }
    }
    let mut arc = short_tail(3, [0; 3], 0, 0);
    arc[33 + 2] = 1;
    assert!(read(&arc, false).is_some_and(|tail| tail.circular == CircularFixedState::Fixed));
}

#[test]
fn a_circle_with_its_third_byte_set_keeps_an_unread_tail_and_charges_no_loss() {
    let (curve, losses) = decode_circle(&short_tail(1, [1, 0, 0], 0, 0));
    assert!(matches!(
        curve.geometry,
        Some(SketchCurveGeometry::Arc { .. })
    ));
    assert_eq!(curve.fixed, None);
    assert_eq!(curve.tail_marker, None);
    assert_eq!(curve.construction, None);
    assert!(losses.is_empty(), "{losses:#?}");
}

/// The fields after the pad decide the reading of a fixed tail only: a tail
/// whose last pad byte is `0` is read whatever follows its lane.
#[test]
fn a_zero_last_pad_byte_needs_no_complete_tail() {
    for references in [1, 3] {
        for mut tail in [
            short_tail(references, [0; 3], 1, 0),
            long_tail(references, [0; 3], 1, (0, 1)),
        ] {
            tail.truncate(tail.len() - CLOSING_LEN);
            let whole = read(&tail, false).expect("a tail with a zero last pad byte");
            assert_eq!(whole.circular, CircularFixedState::Unstated);
            assert_eq!(whole.marker, 1);
            assert_eq!(whole.construction, Some(false));
        }
    }
}

/// An older layout stores `0` in the last pad byte and `1` in the byte after
/// it in a circular curve that can be fixed (DR-4486).
#[test]
fn a_byte_after_a_zero_last_pad_byte_states_no_fixed_circular_curve() {
    for references in [1, 3] {
        let fields = 11 * references + if references == 1 { 5 } else { 3 };
        for reference_flag in [0, 1] {
            for mut tail in [
                short_tail(references, [0; 3], 0, 0),
                long_tail(references, [0; 3], 0, (0, 1)),
            ] {
                tail[fields] = 1;
                tail[fields + 1] = reference_flag;
                let (curve, losses) = decode_circle(&tail);
                assert_eq!(curve.fixed, None);
                assert!(losses
                    .iter()
                    .all(|loss| loss.code != F3dLossCode::SketchFixedArcAssumed.kind()));
            }
        }
    }
}

#[test]
fn a_pad_outside_the_stated_values_leaves_a_circular_tail_unread() {
    for references in [1, 3] {
        for pad in [[0, 0, 2], [0, 1, 1], [2, 0, 1]] {
            assert_eq!(
                read(&short_tail(references, pad, 0, 0), false),
                None,
                "{references} references, pad {pad:?}"
            );
        }
    }
    for at in [11, 12] {
        let mut tail = short_tail(1, [0, 0, 1], 0, 0);
        tail[at] = 1;
        assert_eq!(read(&tail, false), None, "byte {at}");
    }
}

#[test]
fn the_last_pad_byte_leaves_a_line_tail_of_one_or_three_references_unread() {
    for references in [1, 3] {
        for tail in [
            short_tail(references, [0, 0, 1], 0, 0),
            long_tail(references, [0, 0, 1], 0, (0, 1)),
        ] {
            assert_eq!(read(&tail, true), None, "{references} references");
        }
    }
}

#[test]
fn a_circular_tail_of_two_references_states_no_fixed_circular_curve() {
    let tail = read(&short_tail(2, [0, 0, 1], 0, 0), false).expect("a tail");
    assert_eq!(tail.circular, CircularFixedState::Unstated);
    assert_eq!(tail.fixed, Some(true));
}

/// Decodes one circular curve record that ends with `tail`.
fn decode_circle(tail: &[u8]) -> (SketchCurveIdentity, Vec<cadmpeg_ir::report::loss::LossNote>) {
    use crate::design::test_support::{design_type, primary_record};
    use crate::test_support::lp_ascii;

    let mut bytes = Vec::new();
    lp_ascii(&mut bytes, "256");
    bytes.extend_from_slice(&41u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 9]);
    bytes.push(1);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for (name, value) in [("crv_primary_id", 41u64), ("crv_secondary_id", 0)] {
        lp_ascii(&mut bytes, name);
        lp_ascii(&mut bytes, "IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in [
        0.0f64, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(tail);
    let (guid, version, module) = CURRENT_SKETCH_CIRCULAR_TYPE;
    let meta = crate::metastream::MetaStream {
        types: vec![design_type(guid, None, version, module, vec![41])],
        records: vec![primary_record(41, 0)],
        secondary_records: Vec::new(),
    };
    let mut losses = Vec::new();
    let curves = decode_sketch_curve_identities_from_stream(
        &bytes,
        &meta,
        "Design/BulkStream.dat",
        &mut losses,
        &mut Vec::new(),
    )
    .unwrap();
    let [curve] = curves.try_into().expect("one curve");
    (curve, losses)
}

#[test]
fn a_circular_record_keeps_the_fields_of_its_fixed_tail() {
    for references in [1, 3] {
        for first in [0, 1] {
            let (curve, losses) = decode_circle(&short_tail(references, [first, 0, 1], 1, 0));
            assert!(matches!(
                curve.geometry,
                Some(SketchCurveGeometry::Arc { .. })
            ));
            assert_eq!(curve.fixed, Some(true));
            assert_eq!(curve.tail_marker, Some(1));
            assert_eq!(curve.construction, Some(false));
            let charged = |code: F3dLossCode| {
                losses
                    .iter()
                    .filter(|loss| loss.code == code.kind())
                    .count()
            };
            assert_eq!(charged(F3dLossCode::SketchFixedArcAssumed), 1);
            assert_eq!(charged(F3dLossCode::SketchCurveTailMarkerAssumed), 1);
            assert_eq!(
                charged(F3dLossCode::SketchCurveTailConstructionAssumed),
                usize::from(first == 1)
            );
            assert_eq!(charged(F3dLossCode::SketchFixedLineUnprojected), 0);
        }
        let (curve, _) = decode_circle(&short_tail(references, [0; 3], 0, 0));
        assert_eq!(curve.fixed, None);
    }
}

#[test]
fn a_circular_record_with_three_opaque_bytes_charges_no_assumed_fixed_state() {
    for references in [1, 3] {
        let (curve, losses) = decode_circle(&long_tail(references, [0, 0, 1], 0, (0, 1)));
        assert_eq!(curve.fixed, Some(true));
        assert_eq!(curve.construction, Some(false));
        assert!(losses.is_empty(), "{losses:#?}");
    }
}
