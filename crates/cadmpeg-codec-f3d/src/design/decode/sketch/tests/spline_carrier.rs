// SPDX-License-Identifier: Apache-2.0

use super::placement::{
    legacy_sketch_nurbs_payload, push_typed_member_reference, tested_decode_carried_sketch_nurbs,
    typed_reference_run_sketch_nurbs_payload,
};
use crate::records::sketch_geometry::SketchCurveGeometry;

/// `payload` in the layout of carrier version 3, which stores no u32 after the
/// fit tolerance at `fit_tolerance_at`.
fn carrier_version_three(mut payload: Vec<u8>, fit_tolerance_at: usize) -> Vec<u8> {
    payload.drain(fit_tolerance_at + 8..fit_tolerance_at + 12);
    payload
}

const CARRIER: &str = "EE518F9E-9CC3-4424-9CAB-2B92426E5312";

fn read(payload: &[u8], carrier_version: Option<u32>) -> Option<(SketchCurveGeometry, usize)> {
    tested_decode_carried_sketch_nurbs(payload, carrier_version, 0)
        .transpose()
        .expect("valid source scaling")
}

#[test]
fn a_sketch_nurbs_reads_in_the_layout_that_it_stores() {
    let plain = (legacy_sketch_nurbs_payload(), 133 + 42);
    let typed = (typed_reference_run_sketch_nurbs_payload(), 133 + 82);
    for (later, fit_tolerance_at) in [plain, typed] {
        let earlier = carrier_version_three(later.clone(), fit_tolerance_at);
        for payload in [earlier, later] {
            // A version that does not agree with the stored bytes, another
            // version, and no version give the same reading.
            for version in [Some(3), Some(4), Some(5), None] {
                let (geometry, end) = read(&payload, version).expect("carried NURBS");
                let SketchCurveGeometry::Nurbs { geometry, .. } = geometry else {
                    panic!("expected NURBS");
                };
                assert_eq!(end, payload.len());
                assert_eq!(geometry.knots(), [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
                assert!((geometry.fit_tolerance().get() - 0.000_1).abs() <= f64::EPSILON);
            }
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
        for version in [Some(3), Some(4)] {
            let mut payload = payload.clone();
            payload[at] ^= 2;
            assert!(read(&payload, version).is_none(), "{what}");
        }
    }
}

#[test]
fn a_sketch_nurbs_reads_each_of_its_last_three_references_as_null() {
    let payload = legacy_sketch_nurbs_payload();
    let references = 133 + 55;
    for null in 0..3 {
        let mut payload = payload.clone();
        let at = references + null * 11;
        payload.splice(at..at + 11, [0]);
        assert!(
            tested_decode_carried_sketch_nurbs(&payload, Some(4), 0)
                .transpose()
                .expect("valid source scaling")
                .is_some(),
            "{null}"
        );
    }
    for reference in [27, 55, 66, 77] {
        let mut payload = payload.clone();
        payload[133 + reference + 1..133 + reference + 5].fill(0);
        assert!(read(&payload, Some(4)).is_some(), "{reference}");
    }
    let mut payload = payload;
    payload.splice(133 + 27..133 + 38, [0]);
    assert!(tested_decode_carried_sketch_nurbs(&payload, Some(4), 0).is_none());
}

#[test]
fn a_sketch_nurbs_edit_writes_at_the_offsets_of_its_carrier_layout() {
    let plain = (legacy_sketch_nurbs_payload(), 133 + 42);
    let typed = (typed_reference_run_sketch_nurbs_payload(), 133 + 82);
    for (later, fit_tolerance_at) in [plain, typed] {
        let earlier = carrier_version_three(later.clone(), fit_tolerance_at);
        for (payload, version) in [(earlier, Some(3)), (later, Some(4))] {
            let read = |bytes: &[u8]| {
                tested_decode_carried_sketch_nurbs(bytes, version, 0)
                    .transpose()
                    .expect("valid source scaling")
                    .expect("carried NURBS")
                    .0
            };
            let edited = edited(read(&payload));
            let mut bytes = payload.clone();
            crate::writer::patch::records::patch_sketch_curves(
                &mut bytes,
                &[crate::writer::patch::edits::SketchCurveEdit {
                    offset: 0,
                    geometry_offset: 133,
                    geometry: edited.clone(),
                }],
            )
            .expect("spline edit");
            assert_eq!(read(&bytes), edited, "{version:?}");
            assert_eq!(bytes.len(), payload.len());
        }
    }
}

#[test]
fn a_sketch_nurbs_record_keeps_its_fit_tolerance_under_each_carrier_version() {
    // With the first Boolean byte set, the token stands where another spline
    // form stores its fit tolerance.
    let mut later = legacy_sketch_nurbs_payload();
    later[133 + 88] = 1;
    let earlier = carrier_version_three(later.clone(), 133 + 42);
    for payload in [&earlier, &later] {
        for version in [3, 4] {
            let (curve, _) = identity(payload, version);
            let Some(SketchCurveGeometry::Nurbs { geometry, .. }) = curve.geometry else {
                panic!("expected NURBS");
            };
            assert!((geometry.fit_tolerance().get() - 0.000_1).abs() <= f64::EPSILON);
        }
    }
}

#[test]
fn a_sketch_nurbs_outside_the_settled_carrier_layout_reports_the_assumption() {
    let plain = (legacy_sketch_nurbs_payload(), 133 + 42, false);
    let typed = (typed_reference_run_sketch_nurbs_payload(), 133 + 82, true);
    for (mut later, fit_tolerance_at, typed) in [plain, typed] {
        later[4..7].copy_from_slice(b"256");
        later[133 + 12..133 + 15].copy_from_slice(b"257");
        let earlier = carrier_version_three(later.clone(), fit_tolerance_at);
        for (payload, version, assumed) in [
            (&earlier, 3, true),
            (&earlier, 4, true),
            (&earlier, 5, true),
            (&later, 3, true),
            (&later, 4, typed),
            (&later, 5, true),
        ] {
            let (curve, reported) = identity(payload, version);
            assert!(curve.geometry.is_some(), "{version}");
            assert_eq!(reported, assumed, "{version}");
        }
        for (state, assumed) in [(0u32, false), (3, false), (1, true), (5, true)] {
            let at = fit_tolerance_at + 8;
            later[at..at + 4].copy_from_slice(&state.to_le_bytes());
            let (curve, reported) = identity(&later, 4);
            assert!(curve.geometry.is_some(), "{state}");
            assert_eq!(reported, assumed || typed, "{state}");
        }
    }
    // One reference in another spelling, or a null one, is not settled.
    const POINT: &str = "C2CEDAE7-1716-47C1-B7B1-07B70081D0FB";
    let plain = legacy_sketch_nurbs_payload();
    let mut typed = Vec::new();
    push_typed_member_reference(&mut typed, 42, POINT);
    for at in [27, 55, 66, 77] {
        for reference in [&typed[..], &[0]] {
            if at == 27 && reference.len() == 1 {
                continue;
            }
            let mut payload = plain.clone();
            payload[4..7].copy_from_slice(b"256");
            payload[133 + 12..133 + 15].copy_from_slice(b"257");
            payload.splice(133 + at..133 + at + 11, reference.iter().copied());
            let (curve, reported) = identity(&payload, 4);
            assert!(curve.geometry.is_some(), "{at}");
            assert!(reported, "{at}");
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
fn a_sketch_nurbs_in_neither_carrier_layout_reports_the_assumption() {
    // The u32 before the fit tolerance is not zero, so no carrier layout
    // fits, and the first Boolean byte gives the form without the sequence.
    let mut payload = legacy_sketch_nurbs_payload();
    payload[133 + 88] = 1;
    payload[133 + 38] = 2;
    for version in [3, 4] {
        let (curve, reported) = identity(&payload, version);
        assert!(curve.geometry.is_some(), "{version}");
        assert!(reported, "{version}");
    }
    // A class tag that names another type gives no carrier version.
    payload[133 + 12..133 + 15].copy_from_slice(b"258");
    for zero in [2, 0] {
        payload[133 + 38] = zero;
        let (curve, reported) = identity(&payload, 4);
        assert!(curve.geometry.is_some(), "{zero}");
        assert!(reported, "{zero}");
    }
}

#[test]
fn a_sketch_nurbs_with_an_unusable_member_in_a_carrier_layout_reports_the_assumption() {
    // The record fits the version 4 layout, but its fit tolerance is negative,
    // and the first Boolean byte gives the form without the sequence.
    let mut payload = legacy_sketch_nurbs_payload();
    payload[133 + 88] = 1;
    payload[133 + 42..133 + 50].copy_from_slice(&(-1.0f64).to_le_bytes());
    for class_tag in [b"257", b"258"] {
        payload[133 + 12..133 + 15].copy_from_slice(class_tag);
        let (curve, reported) = identity(&payload, 4);
        assert!(curve.geometry.is_some());
        assert!(reported);
    }
    // A spline that no form reads reports no assumed form.
    payload[133 + 88] = 0;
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
        let (_, end) = read(&payload, Some(4)).expect("mixed spellings");
        assert_eq!(end, payload.len());
        // A same-segment target is a u32.
        let mut wide = payload.clone();
        wide[at + 5] = 1;
        assert!(read(&wide, Some(4)).is_none(), "{at}");
        // A reference that names another segment is no local reference.
        let mut other = payload.clone();
        other[at + 50] = 1;
        other.splice(at + 51..at + 51, 7u32.to_le_bytes());
        assert!(read(&other, Some(4)).is_none(), "{at}");
    }
}

#[test]
fn the_nested_class_tag_names_the_carrier_version_of_a_sketch_nurbs() {
    let payload = legacy_sketch_nurbs_payload();
    let other = "00000000-0000-0000-0000-000000000001";
    for (type_guid, module, version, stated) in [
        (CARRIER, "Geometry", 3, Some(3)),
        (CARRIER, "Geometry", 4, Some(4)),
        (CARRIER, "MSketch", 3, None),
        (other, "Geometry", 3, None),
    ] {
        let meta = meta(type_guid, module, version);
        assert_eq!(
            crate::design::decode::sketch::sketch_nurbs_carrier_version(&meta, &payload),
            stated
        );
    }
}

#[test]
fn the_base_members_follow_a_sketch_nurbs_of_each_carrier_version() {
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
    let earlier = carrier_version_three(later.clone(), 133 + 42);
    for (payload, version) in [(&earlier, 3), (&later, 4)] {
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
        crate::records::entity_header::SegmentTypeData {
            byte_offset: 0,
            type_guid: type_guid.to_owned().try_into().expect("type GUID"),
            type_guid_offset: 0,
            base_type_guid: crate::records::entity_header::BaseTypeGuid::Absent,
            version,
            version_offset: 0,
            module: module.into(),
            entities: crate::records::identity::ReferenceRun::located(
                entity_ids
                    .iter()
                    .map(|&value| crate::records::identity::Located { value, offset: 0 })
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
) -> (crate::records::sketch_geometry::SketchCurveIdentity, bool) {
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
    let poles = crate::records::sketch_geometry::SketchNurbsPoles::from_wire(
        points,
        geometry.poles().weights().collect(),
    )
    .expect("edited poles");
    SketchCurveGeometry::nurbs_from_parts(
        carrier_reference,
        subtype_class_tag,
        subtype_record_index,
        crate::records::sketch_geometry::SketchNurbsGeometry::from_parts(
            geometry.degree(),
            0.25,
            8,
            geometry.knots().to_vec(),
            poles,
        )
        .expect("edited NURBS"),
    )
}

#[test]
fn a_sketch_nurbs_edit_writes_at_the_offsets_that_the_reader_uses() {
    // The record fits the version 4 layout with an unusable fit tolerance, so
    // it is read in the form without the sequence.
    let mut payload = legacy_sketch_nurbs_payload();
    payload[133 + 88] = 1;
    payload[133 + 42..133 + 50].copy_from_slice(&(-1.0f64).to_le_bytes());
    let geometry = |bytes: &[u8]| identity(bytes, 4).0.geometry.expect("NURBS");
    let edited = edited(geometry(&payload));
    let mut bytes = payload.clone();
    crate::writer::patch::records::patch_sketch_curves(
        &mut bytes,
        &[crate::writer::patch::edits::SketchCurveEdit {
            offset: 0,
            geometry_offset: 133,
            geometry: edited.clone(),
        }],
    )
    .expect("spline edit");
    assert_eq!(geometry(&bytes), edited);
}
