// SPDX-License-Identifier: Apache-2.0

use super::placement::{
    legacy_sketch_nurbs_payload, push_typed_member_reference, tested_decode_carried_sketch_nurbs,
    typed_reference_run_sketch_nurbs_payload,
};
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveGeometry;

/// `payload` in the layout without the u32 after the fit tolerance at
/// `fit_tolerance_at`.
fn without_state_word(mut payload: Vec<u8>, fit_tolerance_at: usize) -> Vec<u8> {
    payload.drain(fit_tolerance_at + 8..fit_tolerance_at + 12);
    payload
}

const CARRIER: &str = "EE518F9E-9CC3-4424-9CAB-2B92426E5312";

fn read(payload: &[u8]) -> Option<(SketchCurveGeometry, usize)> {
    tested_decode_carried_sketch_nurbs(payload, 0)
        .transpose()
        .expect("valid source scaling")
}

#[test]
fn a_sketch_nurbs_reads_in_the_layout_that_it_stores() {
    let plain = (legacy_sketch_nurbs_payload(), 133 + 42);
    let typed = (typed_reference_run_sketch_nurbs_payload(), 133 + 82);
    for (later, fit_tolerance_at) in [plain, typed] {
        let shorter = without_state_word(later.clone(), fit_tolerance_at);
        for payload in [shorter, later] {
            let (geometry, end) = read(&payload).expect("carried NURBS");
            let SketchCurveGeometry::Nurbs { geometry, .. } = geometry else {
                panic!("expected NURBS");
            };
            assert_eq!(end, payload.len());
            assert_eq!(geometry.knots(), [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
            assert!((geometry.fit_tolerance().get() - 0.000_1).abs() <= f64::EPSILON);
        }
    }
}

#[test]
fn a_sketch_nurbs_with_other_bytes_in_its_fixed_members_does_not_read() {
    let payload = legacy_sketch_nurbs_payload();
    let flags = 133 + 88;
    for (at, what) in [
        (133 + 8, "class-tag length"),
        (133 + 19, "zero run, first byte"),
        (133 + 26, "zero run, last byte"),
        (133 + 38, "zero u32"),
        (133 + 54, "state byte"),
        (flags, "first Boolean byte"),
        (flags + 1, "second Boolean byte"),
        (flags + 6, "token, first byte"),
        (flags + 13, "token, last byte"),
    ] {
        let mut payload = payload.clone();
        payload[at] ^= 2;
        assert!(read(&payload).is_none(), "{what}");
    }
}

#[test]
fn a_sketch_nurbs_reads_each_of_its_last_three_references_as_null() {
    let payload = legacy_sketch_nurbs_payload();
    // The settled forms have no null reference, or a null third and fourth.
    for (null, settled) in [
        (vec![], true),
        (vec![2, 1], true),
        (vec![0], false),
        (vec![1], false),
        (vec![2], false),
        (vec![2, 1, 0], false),
    ] {
        let mut payload = payload.clone();
        for reference in &null {
            let at = 133 + 55 + reference * 11;
            payload.splice(at..at + 11, [0]);
        }
        assert!(read(&payload).is_some(), "{null:?}");
        assert_eq!(identity(&payload, 4).1, !settled, "{null:?}");
    }
    for reference in [27, 55, 66, 77] {
        let mut payload = payload.clone();
        payload[133 + reference + 1..133 + reference + 5].fill(0);
        assert!(read(&payload).is_some(), "{reference}");
        assert!(!identity(&payload, 4).1, "{reference}");
    }
    let mut payload = payload;
    payload.splice(133 + 27..133 + 38, [0]);
    assert!(read(&payload).is_none());
}

/// `payload` with the record head and the carrier class tag of the plain form,
/// which the table of [`meta`] holds.
fn in_the_test_table(mut payload: Vec<u8>) -> Vec<u8> {
    let plain = legacy_sketch_nurbs_payload();
    payload[..133].copy_from_slice(&plain[..133]);
    payload[133 + 12..133 + 15].copy_from_slice(&plain[133 + 12..133 + 15]);
    payload
}

#[test]
fn a_typed_sketch_nurbs_with_a_null_third_and_fourth_reference_is_settled() {
    let payload = in_the_test_table(typed_reference_run_sketch_nurbs_payload());
    let (third, fourth) = (133 + 95 + 51, 133 + 95 + 2 * 51);
    for (null, settled) in [
        (&[][..], true),
        (&[fourth, third], true),
        (&[third], false),
        (&[fourth], false),
    ] {
        let mut payload = payload.clone();
        for &at in null {
            assert_eq!(payload[at], 1);
            payload.splice(at..at + 51, [0]);
        }
        assert!(read(&payload).is_some(), "{null:?}");
        assert_eq!(identity(&payload, 4).1, !settled, "{null:?}");
    }
}

#[test]
fn a_sketch_nurbs_reads_either_byte_before_its_second_reference_without_a_report() {
    for (payload, at) in [
        (legacy_sketch_nurbs_payload(), 133 + 54),
        (typed_reference_run_sketch_nurbs_payload(), 133 + 94),
    ] {
        for state in [0, 1] {
            let mut payload = in_the_test_table(payload.clone());
            payload[at] = state;
            let (curve, reported) = identity(&payload, 4);
            assert!(curve.geometry.is_some(), "{state}");
            assert!(!reported, "{state}");
        }
    }
}

#[test]
fn a_sketch_nurbs_reads_with_any_u32_after_its_fit_tolerance() {
    for (word, settled) in [(0u32, true), (5, true), (1, false), (3, false)] {
        for (mut payload, at) in [
            (legacy_sketch_nurbs_payload(), 133 + 50),
            (typed_reference_run_sketch_nurbs_payload(), 133 + 90),
        ] {
            payload[at..at + 4].copy_from_slice(&word.to_le_bytes());
            assert!(read(&payload).is_some(), "{word}");
            assert_eq!(
                identity(&in_the_test_table(payload), 4).1,
                !settled,
                "{word}"
            );
        }
    }
}

#[test]
fn a_sketch_nurbs_edit_writes_at_the_offsets_of_its_carrier_layout() {
    let plain = (legacy_sketch_nurbs_payload(), 133 + 42);
    let typed = (typed_reference_run_sketch_nurbs_payload(), 133 + 82);
    for (later, fit_tolerance_at) in [plain, typed] {
        let shorter = without_state_word(later.clone(), fit_tolerance_at);
        for payload in [shorter, later] {
            let edited = edited(read(&payload).expect("carried NURBS").0);
            // The record starts at a nonzero offset of its stream.
            let mut bytes = [&[7; 5][..], &payload].concat();
            patch(&mut bytes, 5, &edited);
            assert_eq!(bytes[..5], [7; 5]);
            assert_eq!(read(&bytes[5..]).expect("carried NURBS").0, edited);
            assert_eq!(bytes.len(), payload.len() + 5);
        }
    }
}

/// Write `geometry` into the curve record at `offset`.
fn patch(bytes: &mut [u8], offset: u64, geometry: &SketchCurveGeometry) {
    crate::writer::patch::records::patch_sketch_curves(
        bytes,
        &[crate::writer::patch::edits::SketchCurveEdit {
            offset,
            geometry_offset: 133,
            geometry: geometry.clone(),
        }],
    )
    .expect("spline edit");
}

#[test]
fn a_sketch_nurbs_record_keeps_its_fit_tolerance_under_each_carrier_version() {
    // With the first Boolean byte set, the token stands where another spline
    // form stores its fit tolerance.
    let mut later = legacy_sketch_nurbs_payload();
    later[133 + 88] = 1;
    let shorter = without_state_word(later.clone(), 133 + 42);
    for payload in [&shorter, &later] {
        for version in [3, 4] {
            let (curve, reported) = identity(payload, version);
            assert!(!reported, "{version}");
            let Some(SketchCurveGeometry::Nurbs { geometry, .. }) = curve.geometry else {
                panic!("expected NURBS");
            };
            assert!((geometry.fit_tolerance().get() - 0.000_1).abs() <= f64::EPSILON);
        }
    }
}

#[test]
fn an_analytic_curve_after_an_inline_typed_reference_reports_the_assumption() {
    const POINT: &str = "C2CEDAE7-1716-47C1-B7B1-07B70081D0FB";
    let line = vec![0.5, 0.875, 0.0, 0.0, -1.75, 0.0, 0.0, -1.0, 0.0];
    let arc = vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 2.0, 0.0, 1.0];
    for (type_guid, version, values, typed) in [
        ("EA3B930A-3383-4AD3-BE25-4B2814EA3985", 0, &line, true),
        ("EA3B930A-3383-4AD3-BE25-4B2814EA3985", 0, &line, false),
        ("F0130424-8B7E-4092-93C9-1CA807482534", 0, &arc, true),
        ("F0130424-8B7E-4092-93C9-1CA807482534", 0, &arc, false),
        (
            "FF23079A-D99C-47AB-940E-2F4E18F022AB",
            2,
            &super::curves::CLOCKWISE_FULL_ELLIPSE.to_vec(),
            true,
        ),
        (
            "FF23079A-D99C-47AB-940E-2F4E18F022AB",
            2,
            &super::curves::CLOCKWISE_FULL_ELLIPSE.to_vec(),
            false,
        ),
    ] {
        let mut table = meta(CARRIER, "Geometry", 4);
        table.types[0].type_guid = type_guid.to_owned().try_into().expect("type GUID");
        table.types[0].version = version;
        table.types[0].module = "Geometry".into();
        table.secondary_records.clear();
        let mut payload = legacy_sketch_nurbs_payload()[..133].to_vec();
        for target in [42, 37] {
            if typed {
                push_typed_member_reference(&mut payload, target, POINT);
            } else {
                crate::test_support::push_marked_reference(&mut payload, target);
            }
            if target == 42 {
                payload.extend(values.iter().flat_map(|value| value.to_le_bytes()));
            }
        }
        let mut losses = Vec::new();
        let curves = crate::design::decode::sketch::decode_sketch_curve_identities_from_stream(
            &payload,
            &table,
            "Design/BulkStream.dat",
            &mut losses,
            &mut Vec::new(),
        )
        .expect("curve frame");
        assert_eq!(curves.len(), 1);
        assert!(curves[0].geometry.is_some(), "{type_guid}");
        let code = crate::loss::F3dLossCode::SketchTypedReferenceCurveAssumed.kind();
        assert_eq!(
            losses.iter().any(|loss| loss.code == code),
            typed,
            "{type_guid}"
        );
    }
}

#[test]
fn a_sketch_nurbs_in_neither_carrier_layout_reads_without_the_sequence() {
    // The u32 before the fit tolerance is not zero, so no carrier layout
    // fits, and the first Boolean byte gives the form without the sequence.
    let mut payload = legacy_sketch_nurbs_payload();
    payload[133 + 88] = 1;
    payload[133 + 38] = 2;
    let (curve, reported) = identity(&payload, 4);
    assert!(curve.geometry.is_some());
    assert!(!reported);
}

#[test]
fn a_sketch_nurbs_with_an_unusable_member_in_a_carrier_layout_reports_the_assumption() {
    // The record fits a layout, but its fit tolerance is negative or not
    // finite in millimetres. The first Boolean byte gives the form without the
    // sequence.
    let mut payload = legacy_sketch_nurbs_payload();
    for tolerance in [-1.0f64, 1e308] {
        payload[133 + 88] = 1;
        payload[133 + 42..133 + 50].copy_from_slice(&tolerance.to_le_bytes());
        let (curve, reported) = identity(&payload, 4);
        let edited = edited(curve.geometry.expect("NURBS"));
        assert!(reported);

        // An edit writes in the form that is read.
        let mut bytes = payload.clone();
        patch(&mut bytes, 0, &edited);
        assert_eq!(bytes[133 + 42..133 + 50], tolerance.to_le_bytes());
        assert_eq!(bytes[133 + 94..133 + 102], 0.025f64.to_le_bytes());
        assert_eq!(identity(&bytes, 4).0.geometry, Some(edited));
    }
    // A spline that no form reads reports no assumed form.
    payload[133 + 88] = 0;
    let refused = crate::design::decode::sketch::read_sketch_nurbs(&payload, 0).err();
    assert!(
        matches!(refused, Some(cadmpeg_core::CodecError::Malformed(_))),
        "{refused:?}"
    );
    let (curve, reported) = identity(&payload, 4);
    assert!(curve.geometry.is_none());
    assert!(!reported);
}

#[test]
fn a_sketch_nurbs_reads_references_in_both_spellings() {
    const POINT: &str = "C2CEDAE7-1716-47C1-B7B1-07B70081D0FB";
    let plain = legacy_sketch_nurbs_payload();
    for at in [27, 55, 66, 77] {
        let at = 133 + at;
        let mut typed = Vec::new();
        push_typed_member_reference(&mut typed, u32::MAX, POINT);
        let mut payload = plain.clone();
        payload.splice(at..at + 11, typed);
        let (_, end) = read(&payload).expect("mixed spellings");
        assert_eq!(end, payload.len());
        assert!(identity(&payload, 4).1, "{at}");
        // A same-segment target is a u32.
        let mut wide = payload.clone();
        wide[at + 5] = 1;
        assert!(read(&wide).is_none(), "{at}");
        // A reference that names another segment is no local reference.
        let mut other = payload.clone();
        other[at + 50] = 1;
        other.splice(at + 51..at + 51, 7u32.to_le_bytes());
        assert!(read(&other).is_none(), "{at}");
    }
}

#[test]
fn the_base_members_follow_a_sketch_nurbs_in_each_layout() {
    let mut later = legacy_sketch_nurbs_payload();
    // The trailer, one point slot, and the version 8 base members of a fixed
    // construction curve.
    later.extend_from_slice(&[0; 26]);
    crate::test_support::push_marked_reference(&mut later, 1205);
    later.extend_from_slice(&[0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1]);
    later.extend_from_slice(&[0; 4]);
    later.push(0);
    later.extend_from_slice(&[0; 12]);
    later.extend_from_slice(&1.0f32.to_le_bytes());
    later.extend_from_slice(&1.0f32.to_le_bytes());
    later.push(0);
    crate::test_support::push_marked_reference(&mut later, 201);
    let shorter = without_state_word(later.clone(), 133 + 42);
    for (payload, version) in [(&shorter, 3), (&later, 4)] {
        let (curve, _) = identity(payload, version);
        assert!(curve.geometry.is_some());
        assert_eq!(curve.construction, Some(true), "{version}");
        assert_eq!(curve.owner_reference, Some(201));
    }
}

/// The type table of a segment whose class tag 256 names the spline class and
/// whose class tag 257 names `type_guid`.
fn meta(type_guid: &str, module: &str, version: u32) -> crate::metastream::MetaStream {
    let row = |type_guid: &str, version, module: &str, entity_ids: &[u64]| {
        cadmpeg_f3d_native::records::entity_header::SegmentTypeData {
            byte_offset: 0,
            type_guid: type_guid.to_owned().try_into().expect("type GUID"),
            type_guid_offset: 0,
            base_type_guid: cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Absent,
            version,
            version_offset: 0,
            module: module.into(),
            entities: cadmpeg_f3d_native::records::identity::ReferenceRun::located(
                entity_ids
                    .iter()
                    .map(|&value| cadmpeg_f3d_native::records::identity::Located {
                        value,
                        offset: 0,
                    })
                    .collect(),
            ),
        }
    };
    let entry = |bulk_offset| crate::metastream::RecordIndexEntry {
        entity_id: 1200,
        bulk_offset,
    };
    crate::metastream::MetaStream {
        types: vec![
            row(
                "D82E012F-6DDD-4AED-BDE1-C0F7F9100B9B",
                3,
                "MSketch",
                &[1200],
            ),
            row(type_guid, version, module, &[]),
            row("9FF71F46-205F-484B-A2B5-A245D0D8FE33", 8, "Geometry", &[]),
        ],
        records: vec![entry(0)],
        secondary_records: vec![entry(141)],
    }
}

/// The one curve of the record `payload` under the carrier version `version`,
/// and whether its layout is reported as assumed.
fn identity(
    payload: &[u8],
    version: u32,
) -> (
    cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity,
    bool,
) {
    let mut losses = Vec::new();
    let mut curves = crate::design::decode::sketch::decode_sketch_curve_identities_from_stream(
        payload,
        &meta(CARRIER, "Geometry", version),
        "Design/BulkStream.dat",
        &mut losses,
        &mut Vec::new(),
    )
    .expect("NURBS frame");
    assert_eq!(curves.len(), 1);
    let assumed = losses
        .iter()
        .any(|loss| loss.code == crate::loss::F3dLossCode::SketchSplineLayoutAssumed.kind());
    (curves.remove(0), assumed)
}

/// `curve` with another fit tolerance and another second point.
fn edited(curve: SketchCurveGeometry) -> SketchCurveGeometry {
    let SketchCurveGeometry::Nurbs {
        carrier_reference,
        subtype_class_tag,
        subtype_record_index,
        geometry,
    } = curve
    else {
        panic!("expected NURBS");
    };
    let mut points = geometry.poles().points().copied().collect::<Vec<_>>();
    points[1].x += 20.0;
    let poles = cadmpeg_f3d_native::records::sketch_geometry::SketchNurbsPoles::from_wire(
        points,
        geometry.poles().weights().collect(),
    )
    .expect("edited poles");
    SketchCurveGeometry::nurbs_from_parts(
        carrier_reference,
        subtype_class_tag,
        subtype_record_index,
        cadmpeg_f3d_native::records::sketch_geometry::SketchNurbsGeometry::from_parts(
            geometry.degree(),
            0.25,
            8,
            geometry.knots().to_vec(),
            poles,
        )
        .expect("edited NURBS"),
    )
}
