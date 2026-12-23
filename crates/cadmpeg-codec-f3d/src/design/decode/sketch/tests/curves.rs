// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::sketch::{
    decode_circular_arc, decode_elliptical_arc, decode_line, SketchCurveClass,
    CURRENT_SKETCH_NURBS_TYPE, SKETCH_CIRCULAR_TYPES, SKETCH_ELLIPSE_TYPE, SKETCH_LINE_TYPES,
    SKETCH_TEXT_FRAME_LINE_TYPE_GUID,
};
use crate::records::sketch_geometry::SketchCurveGeometry;
use cadmpeg_ir::math::{Point3, Vector3};

fn tested_decode_sketch_curve_geometry(
    payload: &[u8],
    geometry_shift: usize,
    record_index: u32,
    class: SketchCurveClass,
    record_at: usize,
) -> Result<
    Option<crate::design::decode::sketch::DecodedSketchCurveGeometry>,
    cadmpeg_core::CodecError,
> {
    crate::design::decode::sketch::decode_sketch_curve_geometry(
        payload,
        geometry_shift,
        record_index,
        class,
        record_at,
    )
}

#[test]
fn line_components_refuse_unrepresentable_scaled_endpoints() {
    let mut values = [0.0; 12];
    values[3] = 1.0;
    values[6] = 1.0;
    values[11] = 1.0;
    values[0] = 1.0e308;
    let error = crate::design::decode::sketch::decode_line_components(
        &values,
        Vector3::new(0.0, 0.0, 1.0),
        17,
    )
    .expect_err("scaled start must fit");
    assert!(matches!(error, cadmpeg_core::CodecError::Malformed(_)));
    assert!(error.to_string().contains("byte 17"));
    values[0] = 0.0;
    values[3] = 1.0e308;
    let error = crate::design::decode::sketch::decode_line_components(
        &values,
        Vector3::new(0.0, 0.0, 1.0),
        17,
    )
    .expect_err("scaled end must fit");
    assert!(matches!(error, cadmpeg_core::CodecError::Malformed(_)));
    assert!(error.to_string().contains("byte 17"));
}

fn analytic_payload(values: [f64; 12]) -> Vec<u8> {
    let mut payload = vec![0; 133];
    for value in values {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload
}

#[test]
fn unreadable_curve_geometry_keeps_its_identity_and_sibling_geometry() {
    use crate::design::test_support::{design_type, primary_record};
    use crate::test_support::lp_ascii;

    let curve = |index: u32, start: f64, referenced: bool| {
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, "256");
        bytes.extend_from_slice(&index.to_le_bytes());
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(1);
        bytes.extend_from_slice(&2u32.to_le_bytes());
        for (name, value) in [
            ("crv_primary_id", u64::from(index)),
            ("crv_secondary_id", 0),
        ] {
            lp_ascii(&mut bytes, name);
            lp_ascii(&mut bytes, "IntrinsicMetaTypeuint64");
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        if referenced {
            bytes.push(1);
            bytes.extend_from_slice(&900u32.to_le_bytes());
            bytes.extend_from_slice(&[0; 6]);
        }
        for value in [start, 0.0, 0.0, 2.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    };
    for (referenced, expected_offset) in [(false, 133), (true, 144)] {
        let mut bytes = curve(41, f64::MAX, referenced);
        let sibling_start = bytes.len();
        bytes.extend_from_slice(&curve(42, 1.0, referenced));
        let meta = crate::metastream::MetaStream {
            types: vec![design_type(
                "DCA267ED-D615-4934-B64F-AD805E8003E2",
                None,
                2,
                "Geometry",
                vec![41, 42],
            )],
            records: vec![primary_record(41, 0), primary_record(42, sibling_start)],
            secondary_records: Vec::new(),
        };
        let mut losses = Vec::new();
        let mut given_up = Vec::new();
        let curves = super::super::decode_sketch_curve_identities_from_stream(
            &bytes,
            &meta,
            "Design/BulkStream.dat",
            &mut losses,
            &mut given_up,
        )
        .unwrap();
        assert!(given_up.is_empty());
        assert_eq!(curves.len(), 2);
        assert_eq!(curves[0].record_index, 41);
        assert!(curves[0].geometry.is_none());
        assert_eq!(curves[0].geometry_offset, expected_offset);
        assert_eq!(curves[1].geometry_offset, expected_offset);
        assert!(
            matches!(curves[1].geometry, Some(SketchCurveGeometry::Line { start, .. }) if start.get() == Point3::new(10.0, 0.0, 0.0))
        );
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::SketchCurveUndecoded.kind()
        );
    }
}

/// A curve record whose primary id is `index`.
fn curve_record(index: u32) -> Vec<u8> {
    use crate::test_support::lp_ascii;

    let mut bytes = Vec::new();
    lp_ascii(&mut bytes, "256");
    bytes.extend_from_slice(&index.to_le_bytes());
    bytes.extend_from_slice(&[0; 9]);
    bytes.push(1);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for (name, value) in [
        ("crv_primary_id", u64::from(index)),
        ("crv_secondary_id", 0),
    ] {
        lp_ascii(&mut bytes, name);
        lp_ascii(&mut bytes, "IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in [
        1.0f64, 0.0, 0.0, 2.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

/// Decodes two curve records stored back to back under the entity ids
/// `first` and `second`.
fn decode_two_curves(
    bytes: &[u8],
    sibling_start: usize,
    [first, second]: [u64; 2],
) -> (
    Vec<super::super::SketchCurveIdentity>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
    Vec<crate::design::decode::record::GivenUpFrame>,
) {
    use crate::design::test_support::{design_type, primary_record};

    let meta = crate::metastream::MetaStream {
        types: vec![design_type(
            "DCA267ED-D615-4934-B64F-AD805E8003E2",
            None,
            2,
            "Geometry",
            vec![first, second],
        )],
        records: vec![
            primary_record(first, 0),
            primary_record(second, sibling_start),
        ],
        secondary_records: Vec::new(),
    };
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let curves = super::super::decode_sketch_curve_identities_from_stream(
        bytes,
        &meta,
        "Design/BulkStream.dat",
        &mut losses,
        &mut given_up,
    )
    .unwrap();
    (curves, losses, given_up)
}

#[test]
fn a_curve_construction_flag_stays_within_its_primary_frame() {
    let mut first = curve_record(41);
    first.push(1);
    first.extend_from_slice(&10u32.to_le_bytes());
    first.extend_from_slice(&[0; 6]);
    first.extend_from_slice(&[0; 9]);
    first.extend_from_slice(&[1, 0]);
    let sibling_start = first.len();
    let mut second = curve_record(42);
    second.push(1);
    second.extend_from_slice(&10u32.to_le_bytes());
    second.extend_from_slice(&[0; 6]);
    second.extend_from_slice(&[0; 9]);
    second.extend_from_slice(&1u32.to_le_bytes());
    second.push(1);
    first.extend_from_slice(&second);
    let (curves, _, _) = decode_two_curves(&first, sibling_start, [41, 42]);
    assert_eq!(curves[0].construction, None);
    assert_eq!(curves[1].construction, Some(true));
}

#[test]
fn a_fixed_line_tail_states_fixed_only_after_a_unit_auxiliary_normal() {
    let fixed_tail = |bytes: &mut Vec<u8>| {
        for reference in [10u32, 11] {
            bytes.push(1);
            bytes.extend_from_slice(&reference.to_le_bytes());
            bytes.extend_from_slice(&[0; 6]);
        }
        bytes.extend_from_slice(&[0, 0, 1, 7, 8, 9, 0]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.push(0);
    };
    let mut bytes = curve_record(41);
    fixed_tail(&mut bytes);
    let sibling_start = bytes.len();
    let mut compact = curve_record(42);
    compact.truncate(133);
    for value in [1.0f64, 0.0, 0.0, 2.0, 0.0, 0.0, 1.0, 0.0, 0.0] {
        compact.extend_from_slice(&value.to_le_bytes());
    }
    fixed_tail(&mut compact);
    bytes.extend_from_slice(&compact);
    let (curves, losses, _) = decode_two_curves(&bytes, sibling_start, [41, 42]);
    assert!(matches!(
        curves[1].geometry,
        Some(SketchCurveGeometry::Line { .. })
    ));
    assert_eq!(curves[0].fixed, Some(true));
    assert_eq!(curves[1].fixed, None);
    let fixed_losses = losses
        .iter()
        .filter(|loss| loss.code == crate::loss::F3dLossCode::SketchFixedLineUnprojected.kind())
        .collect::<Vec<_>>();
    assert_eq!(fixed_losses.len(), 1, "{losses:?}");
    let scope = crate::ids::native_scope("Design/BulkStream.dat");
    assert!(fixed_losses[0]
        .message
        .starts_with(&format!("1 planar sketch curve(s) in {scope} store")));
}

#[test]
fn a_two_reference_arc_tail_with_the_fixed_line_byte_states_no_fixed_line() {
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
    for reference in [10u32, 11] {
        bytes.push(1);
        bytes.extend_from_slice(&reference.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
    }
    bytes.extend_from_slice(&[0, 0, 1, 7, 8, 9, 0]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(0);
    let (guid, version, module) = super::super::CURRENT_SKETCH_CIRCULAR_TYPE;
    let meta = crate::metastream::MetaStream {
        types: vec![design_type(guid, None, version, module, vec![41])],
        records: vec![primary_record(41, 0)],
        secondary_records: Vec::new(),
    };
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let curves = super::super::decode_sketch_curve_identities_from_stream(
        &bytes,
        &meta,
        "Design/BulkStream.dat",
        &mut losses,
        &mut given_up,
    )
    .unwrap();
    let [arc] = curves.as_slice() else {
        panic!("one curve: {curves:#?}");
    };
    assert!(matches!(
        arc.geometry,
        Some(SketchCurveGeometry::Arc { .. })
    ));
    assert_eq!(arc.fixed, None);
    assert_eq!(
        losses
            .iter()
            .filter(|loss| loss.code == crate::loss::F3dLossCode::SketchFixedLineUnprojected.kind())
            .count(),
        1,
        "{losses:?}"
    );
}

#[test]
fn a_curve_record_without_a_usable_curve_identity_gives_up_its_frame() {
    let damages: [fn(&mut Vec<u8>); 2] = [|bytes| bytes[29] = b'x', |bytes| bytes[70..78].fill(0)];
    for damage in damages {
        let mut bytes = curve_record(41);
        damage(&mut bytes);
        let sibling_start = bytes.len();
        bytes.extend_from_slice(&curve_record(42));
        let (curves, losses, given_up) = decode_two_curves(&bytes, sibling_start, [41, 42]);
        assert_eq!(
            curves
                .iter()
                .map(|curve| curve.record_index)
                .collect::<Vec<_>>(),
            [42]
        );
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(
            given_up
                .iter()
                .map(crate::design::decode::record::GivenUpFrame::span)
                .collect::<Vec<_>>(),
            [("Design/BulkStream.dat", 0..sibling_start)]
        );
    }
}

#[test]
fn a_curve_record_whose_entity_id_exceeds_u32_gives_up_its_frame() {
    let mut bytes = curve_record(41);
    bytes[7..15].copy_from_slice(&(1u64 << 32).to_le_bytes());
    let sibling_start = bytes.len();
    bytes.extend_from_slice(&curve_record(42));
    let (curves, losses, given_up) = decode_two_curves(&bytes, sibling_start, [1 << 32, 42]);
    assert_eq!(
        curves
            .iter()
            .map(|curve| curve.record_index)
            .collect::<Vec<_>>(),
        [42]
    );
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(
        given_up
            .iter()
            .map(crate::design::decode::record::GivenUpFrame::span)
            .collect::<Vec<_>>(),
        [("Design/BulkStream.dat", 0..sibling_start)]
    );
}

#[test]
fn typed_line_source_reports_scaled_start_overflow_at_record() {
    let payload = analytic_payload([
        f64::MAX,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
    ]);
    match tested_decode_sketch_curve_geometry(&payload, 0, 41, SketchCurveClass::Line, 17) {
        Err(cadmpeg_core::CodecError::Malformed(message)) => {
            assert!(message.contains("byte 17"));
        }
        _ => panic!("scaled line start must be malformed at its source record"),
    }
}

#[test]
fn circular_arc_refuses_unrepresentable_scaled_center_at_source_record() {
    let payload = analytic_payload([
        f64::MAX,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        1.0,
        0.0,
        0.0,
        1.0,
        0.0,
        1.0,
    ]);
    let error = decode_circular_arc(&payload, 17).expect_err("scaled center must fit");
    assert!(matches!(error, cadmpeg_core::CodecError::Malformed(_)));
    assert!(error.to_string().contains("byte 17"));
}

#[test]
fn stable_type_guid_selects_line_when_the_scalar_payload_also_accepts_as_an_arc() {
    let payload = analytic_payload([
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        1.0,
        0.0,
        0.0,
        std::f64::consts::FRAC_1_SQRT_2,
        0.0,
        std::f64::consts::FRAC_1_SQRT_2,
    ]);
    assert!(decode_line(&payload, 0).expect("line parse").is_some());
    assert!(decode_circular_arc(&payload, 0)
        .expect("arc parse")
        .is_some());

    let line = tested_decode_sketch_curve_geometry(&payload, 0, 41, SketchCurveClass::Line, 0)
        .expect("line admission")
        .expect("typed line payload");
    assert_eq!(line.geometry_offset, 133);
    assert_eq!(
        line.geometry,
        SketchCurveGeometry::line(
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 10.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap()
    );

    let circular =
        tested_decode_sketch_curve_geometry(&payload, 0, 41, SketchCurveClass::Circular, 0)
            .expect("arc admission")
            .expect("typed circular payload");
    assert!(matches!(circular.geometry, SketchCurveGeometry::Arc { .. }));
}

#[test]
fn typed_line_accepts_the_referenced_compact_planar_form() {
    let mut payload = vec![0; 133];
    payload.push(1);
    payload.extend_from_slice(&42u32.to_le_bytes());
    payload.extend_from_slice(&[0; 6]);
    for value in [0.5, 0.875, 0.0, 0.0, -1.75, 0.0, 0.0, -1.0, 0.0] {
        payload.extend_from_slice(&f64::to_le_bytes(value));
    }
    payload.push(1);
    payload.extend_from_slice(&37u32.to_le_bytes());
    payload.extend_from_slice(&[0; 6]);

    let parsed = tested_decode_sketch_curve_geometry(&payload, 0, 41, SketchCurveClass::Line, 0)
        .expect("line admission")
        .expect("typed referenced compact line");
    assert_eq!(parsed.geometry_offset, 144);
    assert!(matches!(parsed.geometry, SketchCurveGeometry::Line { .. }));
}

#[test]
fn curve_type_versions_select_only_their_settled_grammars() {
    for (type_guid, version, module) in SKETCH_LINE_TYPES {
        assert_eq!(
            SketchCurveClass::of(type_guid, version, module),
            Some(SketchCurveClass::Line)
        );
    }
    for (type_guid, version, module) in SKETCH_CIRCULAR_TYPES {
        assert_eq!(
            SketchCurveClass::of(type_guid, version, module),
            Some(SketchCurveClass::Circular)
        );
    }
    assert_eq!(
        SketchCurveClass::of(
            SKETCH_ELLIPSE_TYPE.0,
            SKETCH_ELLIPSE_TYPE.1,
            SKETCH_ELLIPSE_TYPE.2
        ),
        Some(SketchCurveClass::Ellipse)
    );
    assert_eq!(
        SketchCurveClass::of(SKETCH_ELLIPSE_TYPE.0, 1, SKETCH_ELLIPSE_TYPE.2),
        None
    );
    assert_eq!(
        SketchCurveClass::of(
            CURRENT_SKETCH_NURBS_TYPE.0,
            CURRENT_SKETCH_NURBS_TYPE.1,
            CURRENT_SKETCH_NURBS_TYPE.2,
        ),
        Some(SketchCurveClass::Nurbs)
    );
    assert_eq!(
        SketchCurveClass::of(SKETCH_TEXT_FRAME_LINE_TYPE_GUID, 0, "MSketch"),
        Some(SketchCurveClass::TextFrameLine)
    );
    assert_eq!(
        SketchCurveClass::of(SKETCH_LINE_TYPES[0].0, 0, "Geometry"),
        None
    );
    assert_eq!(
        SketchCurveClass::of(SKETCH_LINE_TYPES[0].0, 3, "Geometry"),
        None
    );
    assert_eq!(
        SketchCurveClass::of(SKETCH_CIRCULAR_TYPES[0].0, 1, "Geometry"),
        None
    );
    assert_eq!(
        SketchCurveClass::of(CURRENT_SKETCH_NURBS_TYPE.0, 2, CURRENT_SKETCH_NURBS_TYPE.2,),
        None
    );
    assert_eq!(
        SketchCurveClass::of(SKETCH_TEXT_FRAME_LINE_TYPE_GUID, 1, "MSketch"),
        None
    );
    assert_eq!(
        SketchCurveClass::of(SKETCH_LINE_TYPES[0].0, 2, "MSketch"),
        None
    );
}

#[test]
fn line_start_overflow_is_malformed() {
    assert_line_overflow_malformed(
        [
            f64::MAX,
            0.0,
            0.0,
            1.0,
            0.0,
            0.0,
            1.0,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
        ],
        "F3D sketch line at byte 17 overflows millimetres",
    );
}

#[test]
fn line_end_overflow_is_malformed() {
    assert_line_overflow_malformed(
        [
            0.0,
            0.0,
            0.0,
            f64::MAX,
            0.0,
            0.0,
            1.0,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
        ],
        "F3D sketch line at byte 17 overflows millimetres",
    );
}

#[test]
fn line_displacement_overflow_is_malformed() {
    assert_line_overflow_malformed(
        [
            -1.0e307, 0.0, 0.0, 2.0e307, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        "F3D sketch line at byte 17 has an overflowing displacement",
    );
}

fn assert_line_overflow_malformed(values: [f64; 12], expected: &str) {
    assert!(matches!(
        crate::design::decode::sketch::decode_line_components(
            &values,
            Vector3::new(0.0, 0.0, 1.0),
            17
        ),
        Err(cadmpeg_core::CodecError::Malformed(message)) if message == expected
    ));
}

#[test]
fn arc_center_overflow_is_malformed() {
    assert_arc_overflow_malformed([
        f64::MAX,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        1.0,
        0.0,
        0.0,
        1.0,
        0.0,
        1.0,
    ]);
}

#[test]
fn arc_radius_overflow_is_malformed() {
    assert_arc_overflow_malformed([
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        1.0,
        0.0,
        0.0,
        f64::MAX,
        0.0,
        1.0,
    ]);
}

fn assert_arc_overflow_malformed(values: [f64; 12]) {
    let payload = analytic_payload(values);
    let expected = "F3D sketch arc at byte 17 overflows millimetres";
    assert!(matches!(decode_circular_arc(&payload, 17),
        Err(cadmpeg_core::CodecError::Malformed(message)) if message == expected));
}

/// A tail of `references` marked references, the pad, three opaque bytes, and
/// `marker`, placed after a 96-byte payload at `offset`.
fn planar_tail(offset: usize, references: usize, marker: u8) -> Vec<u8> {
    let mut bytes = vec![0xAA; offset + 96];
    for index in 0..references {
        bytes.push(1);
        bytes.extend_from_slice(&u32::try_from(index + 10).unwrap().to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
    }
    bytes.extend(std::iter::repeat_n(0, if references == 1 { 5 } else { 3 }));
    bytes.extend_from_slice(&[7, 8, 9, marker]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(0);
    bytes
}

#[test]
fn the_planar_tail_marker_follows_the_pad_and_three_opaque_bytes() {
    for references in 1..=3 {
        for marker in [0, 1] {
            let bytes = planar_tail(133, references, marker);
            assert_eq!(
                crate::design::decode::sketch::planar_curve_tail(&bytes, 133)
                    .map(|tail| tail.marker),
                Some(marker)
            );
        }
    }
}

#[test]
fn a_planar_tail_with_a_nonzero_pad_or_no_reference_run_has_no_marker() {
    let mut bytes = planar_tail(133, 2, 1);
    let pad = 133 + 96 + 22;
    bytes[pad] = 2;
    assert_eq!(
        crate::design::decode::sketch::planar_curve_tail(&bytes, 133),
        None
    );
    assert_eq!(
        crate::design::decode::sketch::planar_curve_tail(&[0; 300], 133),
        None
    );
}

#[test]
fn the_third_pad_byte_of_a_fixed_line_keeps_its_marker() {
    let third_pad = 133 + 96 + 22 + 2;
    let mut bytes = planar_tail(133, 2, 1);
    bytes[third_pad] = 1;
    let tail =
        crate::design::decode::sketch::planar_curve_tail(&bytes, 133).expect("a fixed line tail");
    assert_eq!(tail.marker, 1);
    assert_eq!(tail.construction, Some(false));
    assert_eq!(tail.fixed, Some(true));
    let mut centerline = planar_tail(133, 2, 1);
    centerline[third_pad - 2] = 1;
    let tail = crate::design::decode::sketch::planar_curve_tail(&centerline, 133)
        .expect("a centerline construction tail");
    assert_eq!(tail.construction, Some(true));
    assert_eq!(tail.fixed, Some(false));
    let plain = crate::design::decode::sketch::planar_curve_tail(&planar_tail(133, 2, 1), 133)
        .expect("a line tail");
    assert_eq!(plain.fixed, Some(false));
    for references in [1, 3] {
        let other =
            crate::design::decode::sketch::planar_curve_tail(&planar_tail(133, references, 1), 133)
                .expect("a tail of one or three references");
        assert_eq!(other.fixed, None, "{references} references");
    }
    for (at, value) in [(third_pad, 2), (third_pad - 1, 1), (third_pad - 2, 2)] {
        let mut refused = planar_tail(133, 2, 1);
        refused[at] = value;
        assert_eq!(
            crate::design::decode::sketch::planar_curve_tail(&refused, 133),
            None
        );
    }
    for references in [1, 3] {
        let mut other = planar_tail(133, references, 1);
        other[133 + 96 + 11 * references + 2] = 1;
        assert_eq!(
            crate::design::decode::sketch::planar_curve_tail(&other, 133),
            None
        );
    }
}

#[test]
fn a_fixed_line_reads_the_two_opaque_byte_form() {
    let mut bytes = lane_tail(&[7, 8], 1);
    bytes[133 + 96 + 22 + 2] = 1;
    let tail = crate::design::decode::sketch::planar_curve_tail(&bytes, 133)
        .expect("a fixed short line tail");
    assert!(tail.short);
    assert_eq!(tail.fixed, Some(true));
    assert_eq!(tail.construction, Some(true));
}

#[test]
fn a_two_opaque_byte_tail_reads_its_lane_for_each_pad() {
    let first_pad = 133 + 96 + 22;
    for (pad, lane, construction, assumed) in [
        ([0, 0], 0, false, false),
        ([0, 1], 0, false, false),
        ([1, 0], 0, false, false),
        ([1, 1], 0, false, true),
        ([0, 0], 1, true, false),
        ([0, 1], 1, true, false),
        ([1, 0], 1, true, true),
        ([1, 1], 1, true, true),
    ] {
        let mut bytes = lane_tail(&[7, 8], lane);
        [bytes[first_pad], bytes[first_pad + 2]] = pad;
        let tail = crate::design::decode::sketch::planar_curve_tail(&bytes, 133)
            .expect("a short line tail");
        assert!(tail.short);
        let case = format!("pad {pad:?} lane {lane}");
        assert_eq!(tail.construction, Some(construction), "{case}");
        assert_eq!(tail.fixed, Some(pad[1] == 1), "{case}");
        assert_eq!(tail.pad_byte_assumed, assumed, "{case}");
    }
}

#[test]
fn a_two_opaque_byte_tail_with_an_open_pad_charges_its_construction_reading() {
    use crate::loss::F3dLossCode;

    let first_pad = 133 + 96 + 22;
    let build = |record_index: u32, pad: [u8; 2], lane: u32| {
        let mut bytes = curve_record(record_index);
        let mut tail = lane_tail(&[7, 8], lane);
        [tail[first_pad], tail[first_pad + 2]] = pad;
        bytes.extend_from_slice(&tail[133 + 96..]);
        bytes
    };
    for (pad, lane, charged) in [
        ([0, 0], 1, false),
        ([1, 0], 0, false),
        ([1, 0], 1, true),
        ([1, 1], 0, true),
        ([1, 1], 1, true),
    ] {
        let mut bytes = build(41, pad, lane);
        let sibling_start = bytes.len();
        bytes.extend_from_slice(&build(42, [0, 0], 0));
        let (curves, losses, _) = decode_two_curves(&bytes, sibling_start, [41, 42]);
        let case = format!("pad {pad:?} lane {lane}");
        assert_eq!(curves[0].construction, Some(lane == 1), "{case}");
        assert_eq!(curves[1].construction, Some(false), "{case}");
        let notes = losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::SketchCurveTailConstructionAssumed.kind())
            .collect::<Vec<_>>();
        assert_eq!(notes.len(), usize::from(charged), "{case}");
        assert!(
            notes.iter().all(|note| note.message.starts_with(
                "1 planar sketch curve(s) in Design/BulkStream.dat store two opaque bytes"
            )),
            "{case}"
        );
    }
}

#[test]
fn a_three_opaque_byte_tail_reads_its_u32_flag_and_first_pad_byte() {
    let first_pad = 133 + 96 + 22;
    for (pad, lane, flag, construction, assumed) in [
        (0, 1u8, 0, false, false),
        (1, 1, 0, true, false),
        (0, 0, 1, false, false),
        (1, 0, 1, true, true),
        (0, 1, 1, true, false),
        (1, 1, 1, true, false),
    ] {
        let mut bytes = planar_tail(133, 2, 0);
        bytes[first_pad] = pad;
        bytes[first_pad + 7] = lane;
        bytes[first_pad + 11] = flag;
        let tail = crate::design::decode::sketch::planar_curve_tail(&bytes, 133)
            .expect("a three-opaque-byte tail");
        assert!(!tail.short);
        let case = format!("pad {pad} u32 {lane} flag {flag}");
        assert_eq!(tail.construction, Some(construction), "{case}");
        assert_eq!(tail.pad_byte_assumed, assumed, "{case}");
    }
}

#[test]
fn a_first_pad_byte_read_as_construction_before_u32_zero_is_charged() {
    let build = |record_index: u32, pad: u8| {
        let mut bytes = curve_record(record_index);
        let tail = planar_tail(133, 2, 0);
        bytes.extend_from_slice(&tail[133 + 96..]);
        let first_pad = bytes.len() - 12;
        bytes[first_pad] = pad;
        bytes[first_pad + 7] = 0;
        bytes[first_pad + 11] = 1;
        bytes
    };
    let mut bytes = build(41, 1);
    let sibling_start = bytes.len();
    bytes.extend_from_slice(&build(42, 0));
    let (curves, losses, _) = decode_two_curves(&bytes, sibling_start, [41, 42]);
    assert_eq!(curves[0].construction, Some(true));
    assert_eq!(curves[1].construction, Some(false));
    let charged = losses
        .iter()
        .filter(|loss| {
            loss.code == crate::loss::F3dLossCode::SketchCurveTailConstructionAssumed.kind()
        })
        .collect::<Vec<_>>();
    assert_eq!(charged.len(), 1);
    assert!(charged[0]
        .message
        .starts_with("1 planar sketch curve(s) in Design/BulkStream.dat store three opaque bytes"));
}

#[test]
fn a_two_opaque_byte_tail_of_one_or_three_references_states_no_fixed_line() {
    for references in [1usize, 3] {
        let mut bytes = vec![0xAA; 133 + 96];
        for index in 0..references {
            bytes.push(1);
            bytes.extend_from_slice(&u32::try_from(index + 10).unwrap().to_le_bytes());
            bytes.extend_from_slice(&[0; 6]);
        }
        bytes.extend(std::iter::repeat_n(0, if references == 1 { 5 } else { 3 }));
        bytes.extend_from_slice(&[7, 8, 0]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[1, 0, 0]);
        let tail = crate::design::decode::sketch::planar_curve_tail(&bytes, 133)
            .expect("a short tail of one or three references");
        assert!(tail.short, "{references} references");
        assert_eq!(tail.fixed, None, "{references} references");
    }
}

#[test]
fn a_truncated_planar_tail_does_not_state_construction() {
    let mut bytes = planar_tail(133, 1, 1);
    bytes.truncate(bytes.len() - 2);
    let tail = crate::design::decode::sketch::planar_curve_tail(&bytes, 133)
        .expect("the marker is present");
    assert_eq!(tail.marker, 1);
    assert_eq!(tail.construction, None);
}

/// A tail of two marked references, the pad, `opaque`, a zero marker, the u32
/// `lane`, and flag byte `1`.
fn lane_tail(opaque: &[u8], lane: u32) -> Vec<u8> {
    let mut bytes = vec![0xAA; 133 + 96];
    for index in 0..2u32 {
        bytes.push(1);
        bytes.extend_from_slice(&(index + 10).to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
    }
    bytes.extend_from_slice(&[0; 3]);
    bytes.extend_from_slice(opaque);
    bytes.push(0);
    bytes.extend_from_slice(&lane.to_le_bytes());
    bytes.extend_from_slice(&[1, 0, 0]);
    bytes
}

#[test]
fn a_planar_tail_with_two_opaque_bytes_moves_its_lane_one_byte_earlier() {
    use crate::design::decode::sketch::{planar_curve_tail, CircularFixedState, PlanarCurveTail};
    for (lane, construction) in [(0, false), (1, true)] {
        assert_eq!(
            planar_curve_tail(&lane_tail(&[1, 0, 0], lane), 133),
            Some(PlanarCurveTail {
                marker: 0,
                construction: Some(construction),
                short: false,
                fixed: Some(false),
                circular: CircularFixedState::Unstated,
                typed_assumed: false,
                pad_byte_assumed: false
            })
        );
        assert_eq!(
            planar_curve_tail(&lane_tail(&[1, 0], lane), 133),
            Some(PlanarCurveTail {
                marker: 0,
                construction: Some(construction),
                short: true,
                fixed: Some(false),
                circular: CircularFixedState::Unstated,
                typed_assumed: false,
                pad_byte_assumed: false
            })
        );
    }
    let mut marked = lane_tail(&[1, 0], 1);
    marked[133 + 96 + 22 + 3 + 2] = 1;
    assert_eq!(
        planar_curve_tail(&marked, 133),
        Some(PlanarCurveTail {
            marker: 1,
            construction: Some(true),
            short: true,
            fixed: Some(false),
            circular: CircularFixedState::Unstated,
            typed_assumed: false,
            pad_byte_assumed: false
        })
    );
}

fn ellipse_payload(values: [f64; 13]) -> Vec<u8> {
    let mut payload = vec![0; 133];
    for value in values {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload
}

const CLOCKWISE_FULL_ELLIPSE: [f64; 13] = [
    0.0,
    0.0,
    0.0,
    1.0,
    0.0,
    0.0,
    0.0,
    -1.0,
    0.0,
    2.0,
    1.0,
    0.0,
    std::f64::consts::TAU,
];

#[test]
fn the_ellipse_class_reads_thirteen_values_in_millimetres() {
    let payload = ellipse_payload(CLOCKWISE_FULL_ELLIPSE);
    let parsed = tested_decode_sketch_curve_geometry(&payload, 0, 41, SketchCurveClass::Ellipse, 0)
        .expect("ellipse admission")
        .expect("typed ellipse payload");
    assert_eq!(parsed.geometry_offset, 133);
    assert_eq!(
        parsed.geometry,
        SketchCurveGeometry::ellipse(
            Point3::new(0.0, 0.0, 0.0),
            [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, -1.0, 0.0)],
            [20.0, 10.0],
            [0.0, std::f64::consts::TAU],
        )
        .unwrap()
    );
}

#[test]
fn the_ellipse_class_reads_a_referenced_analytic_wrapper() {
    let mut payload = vec![0; 133];
    payload.push(1);
    payload.extend_from_slice(&37u32.to_le_bytes());
    payload.extend_from_slice(&[0; 6]);
    payload.extend_from_slice(&ellipse_payload(CLOCKWISE_FULL_ELLIPSE)[133..]);
    let parsed = tested_decode_sketch_curve_geometry(&payload, 0, 41, SketchCurveClass::Ellipse, 0)
        .expect("ellipse admission")
        .expect("typed referenced ellipse");
    assert_eq!(parsed.geometry_offset, 144);
    assert!(matches!(
        parsed.geometry,
        SketchCurveGeometry::Ellipse { .. }
    ));
}

#[test]
fn an_elliptical_arc_keeps_its_start_and_end_parameters() {
    let mut values = CLOCKWISE_FULL_ELLIPSE;
    values[11] = 3.801_07;
    values[12] = 4.745_4;
    let geometry = decode_elliptical_arc(&ellipse_payload(values), 0)
        .expect("ellipse parse")
        .expect("elliptical arc");
    let SketchCurveGeometry::Ellipse {
        start_parameter,
        end_parameter,
        ..
    } = geometry
    else {
        panic!("ellipse geometry");
    };
    assert_eq!(
        [start_parameter.get(), end_parameter.get()],
        [3.801_07, 4.745_4]
    );
}

#[test]
fn a_wrapped_single_turn_elliptical_arc_is_admitted_and_multi_turn_is_refused() {
    let pi = std::f64::consts::PI;
    let tau = std::f64::consts::TAU;
    for [start, end] in [[1.5 * pi, 2.5 * pi], [tau, tau + 0.5 * pi]] {
        let mut values = CLOCKWISE_FULL_ELLIPSE;
        values[11] = start;
        values[12] = end;
        let geometry = decode_elliptical_arc(&ellipse_payload(values), 0)
            .expect("ellipse parse")
            .expect("wrapped elliptical arc");
        let SketchCurveGeometry::Ellipse {
            start_parameter,
            end_parameter,
            ..
        } = geometry
        else {
            panic!("ellipse geometry");
        };
        assert_eq!([start_parameter.get(), end_parameter.get()], [start, end]);
    }
    for [start, end] in [[0.0, 1.5 * tau], [2.2 * tau, 2.4 * tau], [tau, tau]] {
        let mut values = CLOCKWISE_FULL_ELLIPSE;
        values[11] = start;
        values[12] = end;
        assert!(decode_elliptical_arc(&ellipse_payload(values), 0)
            .expect("ellipse parse")
            .is_none());
    }
}

#[test]
fn an_ellipse_payload_outside_the_class_rules_has_no_geometry() {
    let mut skewed = CLOCKWISE_FULL_ELLIPSE;
    skewed[6] = 1.0;
    skewed[7] = 0.0;
    let mut minor_first = CLOCKWISE_FULL_ELLIPSE;
    minor_first[10] = 3.0;
    let mut no_sweep = CLOCKWISE_FULL_ELLIPSE;
    no_sweep[12] = 0.0;
    for values in [skewed, minor_first, no_sweep] {
        assert!(decode_elliptical_arc(&ellipse_payload(values), 0)
            .expect("ellipse parse")
            .is_none());
    }
    let truncated = ellipse_payload(CLOCKWISE_FULL_ELLIPSE);
    assert!(decode_elliptical_arc(&truncated[..truncated.len() - 1], 0)
        .expect("ellipse parse")
        .is_none());
}

#[test]
fn ellipse_center_overflow_is_malformed() {
    let mut values = CLOCKWISE_FULL_ELLIPSE;
    values[0] = f64::MAX;
    let error =
        decode_elliptical_arc(&ellipse_payload(values), 17).expect_err("scaled center must fit");
    assert!(matches!(error, cadmpeg_core::CodecError::Malformed(_)));
    assert!(error.to_string().contains("byte 17"));
}

#[test]
fn ellipse_radius_overflow_is_malformed() {
    let mut values = CLOCKWISE_FULL_ELLIPSE;
    values[9] = f64::MAX;
    values[10] = f64::MAX;
    let error =
        decode_elliptical_arc(&ellipse_payload(values), 17).expect_err("scaled radii must fit");
    assert!(matches!(error, cadmpeg_core::CodecError::Malformed(_)));
    assert!(error.to_string().contains("byte 17"));
}

/// The curves and loss codes that one ellipse record decodes to, with `tail`
/// after its thirteen analytic values.
fn decode_ellipse_record(
    tail: &[u8],
) -> (
    Vec<crate::records::sketch_geometry::SketchCurveIdentity>,
    Vec<cadmpeg_ir::report::loss::LossKind>,
) {
    decode_ellipse_record_in(EllipseForm::Fixed, tail)
}

/// The property and payload form of an ellipse record.
#[derive(Clone, Copy, PartialEq)]
enum EllipseForm {
    Fixed,
    EntityGenesis,
    Referenced,
}

fn decode_ellipse_record_in(
    form: EllipseForm,
    tail: &[u8],
) -> (
    Vec<crate::records::sketch_geometry::SketchCurveIdentity>,
    Vec<cadmpeg_ir::report::loss::LossKind>,
) {
    use crate::design::test_support::{design_type, primary_record};
    use crate::test_support::lp_ascii;

    let mut bytes = Vec::new();
    lp_ascii(&mut bytes, "256");
    bytes.extend_from_slice(&9u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 9]);
    bytes.push(1);
    let genesis = (form == EllipseForm::EntityGenesis).then_some(("EntityGenesis", 2u64));
    let properties = genesis
        .into_iter()
        .chain([("crv_primary_id", 9u64), ("crv_secondary_id", 0)])
        .collect::<Vec<_>>();
    bytes.extend_from_slice(&u32::try_from(properties.len()).unwrap().to_le_bytes());
    for (name, value) in properties {
        lp_ascii(&mut bytes, name);
        lp_ascii(&mut bytes, "IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    if form == EllipseForm::Referenced {
        bytes.push(1);
        bytes.extend_from_slice(&7u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
    }
    for value in CLOCKWISE_FULL_ELLIPSE {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(tail);
    let meta = crate::metastream::MetaStream {
        types: vec![design_type(
            SKETCH_ELLIPSE_TYPE.0,
            None,
            SKETCH_ELLIPSE_TYPE.1,
            SKETCH_ELLIPSE_TYPE.2,
            vec![9],
        )],
        records: vec![primary_record(9, 0)],
        secondary_records: Vec::new(),
    };
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let curves = super::super::decode_sketch_curve_identities_from_stream(
        &bytes,
        &meta,
        "Design/BulkStream.dat",
        &mut losses,
        &mut given_up,
    )
    .unwrap();
    assert!(given_up.is_empty());
    let codes = losses.iter().map(|loss| loss.code.clone()).collect();
    (curves, codes)
}

#[test]
fn an_ellipse_record_reads_its_geometry_and_names_its_unread_tail() {
    let (curves, codes) = decode_ellipse_record(&[]);
    let [curve] = curves.as_slice() else {
        panic!("one curve");
    };
    assert!(matches!(
        curve.geometry,
        Some(SketchCurveGeometry::Ellipse { .. })
    ));
    assert_eq!(curve.construction, None);
    assert_eq!(
        codes,
        [crate::loss::F3dLossCode::SketchEllipseConstructionAssumed.kind()]
    );
}

#[test]
fn an_ellipse_tail_states_construction_only_in_its_documented_form() {
    #[derive(Clone, Copy)]
    enum Slot {
        Reference(u32),
        Null,
    }
    use Slot::{Null, Reference};
    const FULL: [Slot; 5] = [Reference(228), Null, Reference(235), Reference(240), Null];
    const ARC: [Slot; 5] = [Reference(228), Reference(232), Null, Null, Reference(230)];
    let tail = |slots: &[Slot], gap: [u8; 7], lane: u32, flag: u8| {
        let mut bytes = Vec::new();
        for slot in slots {
            match slot {
                Reference(index) => {
                    bytes.push(1);
                    bytes.extend_from_slice(&index.to_le_bytes());
                    bytes.extend_from_slice(&[0; 6]);
                }
                Null => bytes.push(0),
            }
        }
        bytes.extend_from_slice(&gap);
        bytes.extend_from_slice(&lane.to_le_bytes());
        bytes.push(flag);
        bytes.extend_from_slice(&[0; 4]);
        bytes
    };
    let unread = Some(crate::loss::F3dLossCode::SketchEllipseConstructionAssumed.kind());
    let cases = [
        (tail(&FULL, [0; 7], 0, 1), Some(false)),
        (tail(&FULL, [0; 7], 1, 1), Some(true)),
        (tail(&ARC, [0; 7], 0, 1), Some(false)),
        (tail(&ARC, [0; 7], 1, 1), Some(true)),
        (tail(&ARC, [0; 7], 2, 1), None),
        (tail(&ARC, [0; 7], 1, 0), None),
        (tail(&ARC, [0, 0, 0, 1, 1, 0, 0], 0, 1), None),
        (tail(&ARC, [1, 0, 0, 1, 0, 0, 0], 0, 1), None),
        (
            tail(
                &[Reference(228), Null, Null, Null, Reference(230)],
                [0; 7],
                1,
                1,
            ),
            None,
        ),
        (
            tail(
                &[
                    Reference(228),
                    Reference(232),
                    Null,
                    Reference(230),
                    Reference(231),
                ],
                [0; 7],
                1,
                1,
            ),
            None,
        ),
        (tail(&ARC, [0; 7], 1, 1)[..44].to_vec(), None),
        (tail(&ARC, [0; 7], 1, 1)[..46].to_vec(), None),
        (
            tail(
                &[Reference(0), Null, Reference(235), Reference(240), Null],
                [0; 7],
                1,
                1,
            ),
            None,
        ),
        ([&[2][..], &tail(&ARC, [0; 7], 1, 1)[1..]].concat(), None),
        (
            {
                let mut bytes = tail(&ARC, [0; 7], 1, 1);
                bytes[10] = 1;
                bytes
            },
            None,
        ),
    ];
    for (bytes, expected) in cases {
        let (curves, codes) = decode_ellipse_record(&bytes);
        let [curve] = curves.as_slice() else {
            panic!("one curve");
        };
        assert_eq!(curve.construction, expected);
        assert_eq!(
            codes.first().cloned(),
            if expected.is_some() {
                None
            } else {
                unread.clone()
            }
        );
    }
}

#[test]
fn an_ellipse_tail_follows_the_payload_in_each_record_form() {
    let mut tail = vec![1, 228, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    tail.extend_from_slice(&[1, 232, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    tail.extend_from_slice(&[1, 230, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    tail.extend_from_slice(&[0; 7]);
    tail.extend_from_slice(&1u32.to_le_bytes());
    tail.extend_from_slice(&[1, 0, 0, 0, 0]);
    for form in [
        EllipseForm::Fixed,
        EllipseForm::EntityGenesis,
        EllipseForm::Referenced,
    ] {
        let (curves, codes) = decode_ellipse_record_in(form, &tail);
        let [curve] = curves.as_slice() else {
            panic!("one curve");
        };
        assert!(matches!(
            curve.geometry,
            Some(SketchCurveGeometry::Ellipse { .. })
        ));
        assert_eq!(curve.construction, Some(true));
        assert!(codes.is_empty());
    }
}

#[test]
fn a_compact_planar_centerline_line_decodes_construction_at_the_72_byte_tail() {
    let build = |record_index: u32, centerline: u8| {
        let mut bytes = curve_record(record_index);
        bytes.truncate(133);
        for value in [0.0f64, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for reference in [10u32, 11] {
            bytes.push(1);
            bytes.extend_from_slice(&reference.to_le_bytes());
            bytes.extend_from_slice(&[0; 6]);
        }
        bytes.extend_from_slice(&[centerline, 0, 0, 0, 1, 0, 0]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.push(0);
        bytes
    };
    let mut bytes = build(41, 1);
    let sibling_start = bytes.len();
    bytes.extend_from_slice(&build(42, 0));
    let (curves, _, _) = decode_two_curves(&bytes, sibling_start, [41, 42]);
    assert!(matches!(
        curves[0].geometry,
        Some(SketchCurveGeometry::Line { .. })
    ));
    assert_eq!(curves[0].construction, Some(true));
    assert_eq!(curves[1].construction, Some(false));
}

#[test]
fn an_inline_guid_control_frame_line_decodes_as_construction() {
    let build = |record_index: u32,
                 ref_index: u32,
                 guid: &str,
                 pad: [u8; 3],
                 lane: u32,
                 flag: u8,
                 next: u8| {
        let mut bytes = curve_record(record_index);
        bytes.truncate(133);
        for value in [0.0f64, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for offset in 0..2u32 {
            bytes.push(1);
            bytes.extend_from_slice(&(ref_index + offset).to_le_bytes());
            bytes.extend_from_slice(&[0; 4]);
            bytes.extend_from_slice(&u32::try_from(guid.len()).expect("len").to_le_bytes());
            bytes.extend_from_slice(guid.as_bytes());
            bytes.extend_from_slice(&[0; 2]);
        }
        bytes.extend_from_slice(&pad);
        bytes.extend_from_slice(&[0, 0, 0, 0]);
        bytes.extend_from_slice(&lane.to_le_bytes());
        bytes.extend_from_slice(&[flag, next]);
        bytes
    };
    let point_guid = crate::design::decode::sketch::SKETCH_POINT_TYPE_GUID;
    let frame = build(51, 10, point_guid, [1, 0, 0], 0, 0, 1);
    let centerline = build(52, 10, point_guid, [1, 0, 0], 1, 0, 1);
    let mut bytes = frame.clone();
    let sibling_start = bytes.len();
    bytes.extend_from_slice(&centerline);
    let (curves, _, _) = decode_two_curves(&bytes, sibling_start, [51, 52]);
    assert_eq!(curves[0].construction, Some(true));
    assert_eq!(curves[1].construction, Some(true));
    let control = crate::design::decode::sketch::planar_curve_tail_for_test(&frame, 133, 72)
        .expect("a control-frame tail");
    assert!(!control.typed_assumed);
    let typed = crate::design::decode::sketch::planar_curve_tail_for_test(&centerline, 133, 72)
        .expect("a typed tail");
    assert!(typed.typed_assumed);

    for rejected in [
        build(53, 10, point_guid, [0, 0, 0], 0, 0, 1),
        build(54, 10, point_guid, [1, 0, 0], 0, 1, 1),
        build(55, 10, point_guid, [1, 0, 0], 0, 0, 0),
        frame[..frame.len() - 1].to_vec(),
        build(56, 0, point_guid, [1, 0, 0], 0, 0, 1),
        build(
            57,
            10,
            "00000000-0000-0000-0000-000000000000",
            [1, 0, 0],
            0,
            0,
            1,
        ),
    ] {
        assert_eq!(
            crate::design::decode::sketch::planar_curve_tail_for_test(&rejected, 133, 72),
            None
        );
    }
}

/// The fields of a planar tail after inline-typed point references: the
/// pad, three opaque bytes, the marker, the u32 lane, and the flag byte.
struct TypedTail<'a> {
    references: u32,
    pad: &'a [u8],
    opaque: [u8; 3],
    marker: u8,
    lane: u32,
    flag: u8,
}

const PROFILE_SIDE: TypedTail<'static> = TypedTail {
    references: 2,
    pad: &[0, 0, 0],
    opaque: [0, 1, 0],
    marker: 0,
    lane: 1,
    flag: 0,
};

/// A line record whose 96-byte payload is followed by `tail.references`
/// inline-typed point references with record indices from 10 and type
/// `guid`, then the fields of `tail`.
fn typed_reference_line(index: u32, tail: &TypedTail<'_>, guid: &str) -> Vec<u8> {
    let mut bytes = curve_record(index);
    bytes.extend_from_slice(&typed_tail_bytes(tail, guid));
    bytes
}

/// `tail.references` inline-typed point references with record indices from
/// 10 and type `guid`, then the fields of `tail`.
fn typed_tail_bytes(tail: &TypedTail<'_>, guid: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    for offset in 0..tail.references {
        bytes.push(1);
        bytes.extend_from_slice(&u64::from(10 + offset).to_le_bytes());
        bytes.extend_from_slice(&u32::try_from(guid.len()).expect("len").to_le_bytes());
        bytes.extend_from_slice(guid.as_bytes());
        bytes.extend_from_slice(&[0; 2]);
    }
    bytes.extend_from_slice(tail.pad);
    bytes.extend_from_slice(&tail.opaque);
    bytes.push(tail.marker);
    bytes.extend_from_slice(&tail.lane.to_le_bytes());
    bytes.push(tail.flag);
    bytes
}

fn typed_tail(tail: &TypedTail<'_>) -> Option<crate::design::decode::sketch::PlanarCurveTail> {
    let point_guid = crate::design::decode::sketch::SKETCH_POINT_TYPE_GUID;
    crate::design::decode::sketch::planar_curve_tail(
        &typed_reference_line(41, tail, point_guid),
        133,
    )
}

#[test]
fn an_inline_typed_two_reference_tail_reads_its_first_pad_byte_as_construction() {
    let point_guid = crate::design::decode::sketch::SKETCH_POINT_TYPE_GUID;
    let diagonal = TypedTail {
        pad: &[1, 0, 0],
        ..PROFILE_SIDE
    };
    let mut bytes = typed_reference_line(41, &diagonal, point_guid);
    let sibling_start = bytes.len();
    bytes.extend_from_slice(&typed_reference_line(42, &PROFILE_SIDE, point_guid));
    let (curves, losses, _) = decode_two_curves(&bytes, sibling_start, [41, 42]);
    assert_eq!(curves[0].construction, Some(true));
    assert_eq!(curves[1].construction, Some(false));
    assert_eq!(curves[0].tail_marker, Some(0));
    assert_eq!(curves[0].fixed, Some(false));
    let typed = losses
        .iter()
        .filter(|loss| loss.code == crate::loss::F3dLossCode::SketchTypedCurveTailAssumed.kind())
        .collect::<Vec<_>>();
    assert_eq!(typed.len(), 1);
    assert!(typed[0]
        .message
        .starts_with("2 planar sketch-line tail(s) in Design/BulkStream.dat after two"));
}

#[test]
fn an_inline_typed_tail_of_one_three_or_four_references_is_not_read() {
    for (references, pad) in [(1, &[0u8; 5][..]), (3, &[0u8; 3][..]), (4, &[0u8; 3][..])] {
        let other = TypedTail {
            references,
            pad,
            ..PROFILE_SIDE
        };
        assert_eq!(typed_tail(&other), None, "{references} references");
    }
}

#[test]
fn an_inline_typed_tail_with_lane_0x101_or_0x201_leaves_construction_undecoded() {
    for lane in [0x101, 0x201] {
        for pad in [&[0u8, 0, 0][..], &[1, 0, 0][..]] {
            let other = TypedTail {
                pad,
                lane,
                ..PROFILE_SIDE
            };
            let tail = typed_tail(&other).expect("a typed tail");
            assert!(tail.typed_assumed);
            assert_eq!(tail.construction, None, "lane {lane:#x}");
        }
    }
}

#[test]
fn an_inline_typed_tail_with_another_lane_or_a_set_flag_is_not_read() {
    for (lane, flag) in [
        (1, 1),
        (0, 0),
        (2, 0),
        (0x301, 0),
        (0x1_0001, 0),
        (0x101, 1),
    ] {
        let other = TypedTail {
            lane,
            flag,
            ..PROFILE_SIDE
        };
        assert_eq!(typed_tail(&other), None, "lane {lane:#x} flag {flag}");
    }
}

#[test]
fn an_inline_typed_tail_with_a_set_marker_or_other_pad_or_opaque_bytes_is_not_read() {
    for refused in [
        TypedTail {
            marker: 1,
            ..PROFILE_SIDE
        },
        TypedTail {
            pad: &[0, 0, 1],
            ..PROFILE_SIDE
        },
        TypedTail {
            pad: &[2, 0, 0],
            ..PROFILE_SIDE
        },
        TypedTail {
            pad: &[0, 1, 0],
            ..PROFILE_SIDE
        },
        TypedTail {
            opaque: [2, 0, 0],
            ..PROFILE_SIDE
        },
        TypedTail {
            opaque: [0, 0, 0xFF],
            ..PROFILE_SIDE
        },
    ] {
        assert_eq!(typed_tail(&refused), None);
    }
    for opaque in [[0, 0, 0], [1, 1, 1]] {
        let accepted = TypedTail {
            opaque,
            ..PROFILE_SIDE
        };
        assert!(typed_tail(&accepted).is_some(), "opaque {opaque:?}");
    }
}

#[test]
fn an_inline_typed_tail_in_the_two_opaque_byte_form_is_not_read() {
    let point_guid = crate::design::decode::sketch::SKETCH_POINT_TYPE_GUID;
    let mut short = typed_reference_line(41, &PROFILE_SIDE, point_guid);
    let fields = 133 + 96 + 2 * 51 + 3;
    short.truncate(fields);
    short.extend_from_slice(&[0, 0, 1]);
    short.extend_from_slice(&0u32.to_le_bytes());
    short.push(1);
    assert_eq!(
        crate::design::decode::sketch::planar_curve_tail(&short, 133),
        None
    );
}

#[test]
fn an_inline_typed_reference_names_a_sketch_point_record_below_two_to_the_32() {
    let point_guid = crate::design::decode::sketch::SKETCH_POINT_TYPE_GUID;
    let line = typed_reference_line(41, &PROFILE_SIDE, point_guid);
    let first = 133 + 96;
    let damages: [(usize, u8); 7] = [
        (0, 2),
        (5, 1),
        (1, 0),
        (9, 35),
        (13, b'D'),
        (49, 1),
        (50, 1),
    ];
    for reference in [first, first + 51] {
        for (offset, value) in damages {
            let mut refused = line.clone();
            refused[reference + offset] = value;
            if offset == 1 {
                refused[reference + 1..reference + 5].fill(0);
            }
            assert_eq!(
                crate::design::decode::sketch::planar_curve_tail(&refused, 133),
                None,
                "reference at {reference}, byte {offset} = {value}"
            );
        }
    }
    let mut largest = line.clone();
    for reference in [first, first + 51] {
        largest[reference + 1..reference + 5].copy_from_slice(&u32::MAX.to_le_bytes());
    }
    assert!(
        crate::design::decode::sketch::planar_curve_tail(&largest, 133)
            .is_some_and(|tail| tail.typed_assumed)
    );
    let eleven_byte = planar_tail(133, 2, 0);
    let tail = crate::design::decode::sketch::planar_curve_tail(&eleven_byte, 133)
        .expect("an eleven-byte tail");
    assert!(!tail.typed_assumed);
}

#[test]
fn an_inline_typed_tail_followed_by_a_damaged_third_reference_is_not_read() {
    let point_guid = crate::design::decode::sketch::SKETCH_POINT_TYPE_GUID;
    let three = TypedTail {
        references: 3,
        ..PROFILE_SIDE
    };
    let mut line = typed_reference_line(41, &three, point_guid);
    let third = 133 + 96 + 2 * 51;
    line[third + 1..third + 9].copy_from_slice(&0x1_0000u64.to_le_bytes());
    let mut foreign = line.clone();
    foreign[third + 13] = b'D';
    let mut lower_case = line.clone();
    lower_case[third + 13] = b'c';
    let mut cross_segment = foreign.clone();
    cross_segment[third + 49..third + 51].copy_from_slice(&[0, 1]);
    cross_segment.splice(third + 51..third + 51, 2u32.to_le_bytes());
    let cut = line[..third + 13].to_vec();
    for refused in [foreign, lower_case, cross_segment, cut] {
        assert_eq!(
            crate::design::decode::sketch::planar_curve_tail(&refused, 133),
            None
        );
    }
}

#[test]
fn an_inline_typed_tail_that_ends_before_its_flag_byte_is_not_read() {
    let point_guid = crate::design::decode::sketch::SKETCH_POINT_TYPE_GUID;
    let line = typed_reference_line(41, &PROFILE_SIDE, point_guid);
    let pad = 133 + 96 + 2 * 51;
    for end in [pad + 2, pad + 3 + 3, pad + 3 + 3 + 1 + 4] {
        assert_eq!(
            crate::design::decode::sketch::planar_curve_tail(&line[..end], 133),
            None,
            "tail ends at {end}"
        );
    }
}

#[test]
fn an_inline_typed_tail_on_an_arc_record_is_not_read() {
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
    let diagonal = TypedTail {
        pad: &[1, 0, 0],
        ..PROFILE_SIDE
    };
    bytes.extend_from_slice(&typed_tail_bytes(
        &diagonal,
        crate::design::decode::sketch::SKETCH_POINT_TYPE_GUID,
    ));
    let (guid, version, module) = super::super::CURRENT_SKETCH_CIRCULAR_TYPE;
    let meta = crate::metastream::MetaStream {
        types: vec![design_type(guid, None, version, module, vec![41])],
        records: vec![primary_record(41, 0)],
        secondary_records: Vec::new(),
    };
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let curves = super::super::decode_sketch_curve_identities_from_stream(
        &bytes,
        &meta,
        "Design/BulkStream.dat",
        &mut losses,
        &mut given_up,
    )
    .unwrap();
    let [arc] = curves.as_slice() else {
        panic!("one curve: {curves:#?}");
    };
    assert!(matches!(
        arc.geometry,
        Some(SketchCurveGeometry::Arc { .. })
    ));
    assert_eq!(arc.construction, None);
    assert!(!losses
        .iter()
        .any(|loss| loss.code == crate::loss::F3dLossCode::SketchTypedCurveTailAssumed.kind()));
}
