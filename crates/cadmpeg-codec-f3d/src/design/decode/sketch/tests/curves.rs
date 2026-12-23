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
        &crate::metastream::MetaStream {
            types: Vec::new(),
            records: Vec::new(),
            secondary_records: Vec::new(),
        },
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
        bytes.extend_from_slice(&curve_members_bytes(9, &[0, 0], &[], 0, 0, 1));
        bytes
    };
    for (referenced, expected_offset) in [(false, 133), (true, 144)] {
        let mut bytes = curve(41, f64::MAX, referenced);
        let sibling_start = bytes.len();
        bytes.extend_from_slice(&curve(42, 1.0, referenced));
        let meta = crate::metastream::MetaStream {
            types: vec![
                design_type(
                    "DCA267ED-D615-4934-B64F-AD805E8003E2",
                    None,
                    2,
                    "Geometry",
                    vec![41, 42],
                ),
                design_type(
                    crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.0,
                    None,
                    9,
                    crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.1,
                    Vec::new(),
                ),
            ],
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
    ids: [u64; 2],
) -> (
    Vec<super::super::SketchCurveIdentity>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
    Vec<crate::design::decode::record::GivenUpFrame>,
) {
    decode_two_curves_in_version(bytes, sibling_start, ids, 9)
}

fn decode_two_curves_in_version(
    bytes: &[u8],
    sibling_start: usize,
    [first, second]: [u64; 2],
    base_version: u32,
) -> (
    Vec<super::super::SketchCurveIdentity>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
    Vec<crate::design::decode::record::GivenUpFrame>,
) {
    use crate::design::test_support::{design_type, primary_record};

    let meta = crate::metastream::MetaStream {
        types: vec![
            design_type(
                "DCA267ED-D615-4934-B64F-AD805E8003E2",
                None,
                2,
                "Geometry",
                vec![first, second],
            ),
            design_type(
                crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.0,
                None,
                base_version,
                crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.1,
                Vec::new(),
            ),
        ],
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

fn marked_slot(record_index: u32) -> Vec<u8> {
    let mut bytes = vec![1];
    bytes.extend_from_slice(&record_index.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes
}

fn inline_typed_slot(record_index: u32, guid: &str) -> Vec<u8> {
    let mut bytes = vec![1];
    bytes.extend_from_slice(&u64::from(record_index).to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(guid.len()).expect("len").to_le_bytes());
    bytes.extend_from_slice(guid.as_bytes());
    bytes.extend_from_slice(&[0; 2]);
    bytes
}

/// Encodes point-reference slots, the versioned base-member head, a counted
/// reference list, and the 22-byte display tail.
fn curve_members_bytes(
    version: u32,
    slots: &[u32],
    extra_refs: &[Vec<u8>],
    construction: u32,
    fixed: u8,
    projected: u8,
) -> Vec<u8> {
    let mut out = Vec::new();
    for &slot in slots {
        if slot == 0 {
            out.push(0);
        } else {
            out.extend_from_slice(&marked_slot(slot));
        }
    }
    out.extend_from_slice(&curve_members_after_slots(
        version,
        extra_refs,
        construction,
        fixed,
        projected,
    ));
    out
}

fn curve_members_after_slots(
    version: u32,
    extra_refs: &[Vec<u8>],
    construction: u32,
    fixed: u8,
    projected: u8,
) -> Vec<u8> {
    let mut out = match version {
        7 => vec![
            u8::try_from(construction).expect("v7 construction"),
            0,
            0,
            fixed,
            0,
            0,
            0,
            1,
        ],
        8 => {
            let mut head = vec![0, 0, fixed, 0, 0, 0];
            head.extend_from_slice(&construction.to_le_bytes());
            head.push(1);
            head
        }
        9 => {
            let mut head = vec![0, 0, fixed, 0, 0, 0, 0];
            head.extend_from_slice(&construction.to_le_bytes());
            head.push(1);
            head
        }
        _ => panic!("unsupported test version {version}"),
    };
    out.extend_from_slice(&u32::try_from(extra_refs.len()).unwrap().to_le_bytes());
    for reference in extra_refs {
        out.extend_from_slice(reference);
    }
    out.push(projected);
    out.extend_from_slice(&[0; 12]);
    out.extend_from_slice(&1.0f32.to_le_bytes());
    out.extend_from_slice(&1.0f32.to_le_bytes());
    out.push(0);
    out
}

#[test]
fn a_curve_construction_flag_stays_within_its_primary_frame() {
    let mut first = curve_record(41);
    let truncated = curve_members_bytes(9, &[10, 11], &[], 0, 0, 1);
    first.extend_from_slice(&truncated[..truncated.len() - 1]);
    let sibling_start = first.len();
    let mut second = curve_record(42);
    second.extend_from_slice(&curve_members_bytes(9, &[10, 11], &[], 1, 0, 1));
    first.extend_from_slice(&second);
    let (curves, losses, _) = decode_two_curves(&first, sibling_start, [41, 42]);
    assert_eq!(curves[0].construction, None);
    assert_eq!(curves[1].construction, Some(true));
    assert_eq!(
        losses
            .iter()
            .filter(|loss| loss.code
                == crate::loss::F3dLossCode::SketchCurveTailConstructionAssumed.kind())
            .count(),
        1
    );
}

#[test]
fn a_fixed_line_tail_states_fixed_only_after_a_unit_auxiliary_normal() {
    let fixed_tail = curve_members_bytes(9, &[10, 11], &[], 0, 1, 1);
    let mut bytes = curve_record(41);
    bytes.extend_from_slice(&fixed_tail);
    let sibling_start = bytes.len();
    let mut compact = curve_record(42);
    compact.truncate(133);
    for value in [1.0f64, 0.0, 0.0, 2.0, 0.0, 0.0, 1.0, 0.0, 0.0] {
        compact.extend_from_slice(&value.to_le_bytes());
    }
    compact.extend_from_slice(&fixed_tail);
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
        .starts_with(&format!("1 sketch curve(s) in {scope} store")));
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
    bytes.extend_from_slice(&curve_members_bytes(9, &[10, 11, 0], &[], 0, 1, 1));
    let (guid, version, module) = super::super::CURRENT_SKETCH_CIRCULAR_TYPE;
    let meta = crate::metastream::MetaStream {
        types: vec![
            design_type(guid, None, version, module, vec![41]),
            design_type(
                crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.0,
                None,
                9,
                crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.1,
                Vec::new(),
            ),
        ],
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
        bytes.extend_from_slice(&curve_members_bytes(9, &[0, 0], &[], 0, 0, 1));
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
    bytes.extend_from_slice(&curve_members_bytes(9, &[0, 0], &[], 0, 0, 1));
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
fn an_analytic_curve_reads_its_values_after_an_inline_typed_reference() {
    let line = vec![0.5, 0.875, 0.0, 0.0, -1.75, 0.0, 0.0, -1.0, 0.0];
    let full_line = [&line[..], &[0.0, 0.0, 1.0]].concat();
    let arc = vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 2.0, 0.0, 1.0];
    for (class, values) in [
        (SketchCurveClass::Line, line),
        (SketchCurveClass::Line, full_line),
        (SketchCurveClass::Circular, arc),
        (SketchCurveClass::Ellipse, CLOCKWISE_FULL_ELLIPSE.to_vec()),
    ] {
        let mut payload = vec![0; 133];
        push_typed_reference(&mut payload, 42);
        for value in &values {
            payload.extend_from_slice(&f64::to_le_bytes(*value));
        }
        push_typed_reference(&mut payload, 37);
        let parsed = tested_decode_sketch_curve_geometry(&payload, 0, 41, class, 0)
            .expect("curve admission")
            .expect("curve after a typed reference");
        assert_eq!(parsed.geometry_offset, 133 + 51);
        assert_eq!(
            parsed.slots.expect("point slots").at,
            133 + 51 + values.len() * 8
        );
        assert_eq!(
            crate::design::decode::sketch::unread_geometry_offset(&payload, 0, Some(class)),
            133 + 51
        );

        // The target of the reference does not select the form.
        let mut zero_target = payload.clone();
        zero_target[134..142].fill(0);
        assert!(
            tested_decode_sketch_curve_geometry(&zero_target, 0, 41, class, 0)
                .expect("curve admission")
                .is_some()
        );

        // A null reference is no wrapper.
        payload[133] = 0;
        assert!(
            tested_decode_sketch_curve_geometry(&payload, 0, 41, class, 0)
                .expect("curve admission")
                .is_none()
        );
    }
}

fn push_typed_reference(payload: &mut Vec<u8>, target: u64) {
    let guid = b"C2CEDAE7-1716-47C1-B7B1-07B70081D0FB";
    payload.push(1);
    payload.extend_from_slice(&target.to_le_bytes());
    payload.extend_from_slice(&36u32.to_le_bytes());
    payload.extend_from_slice(guid);
    payload.extend_from_slice(&[0; 2]);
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

#[test]
fn sketch_curve_members_decode_versions_seven_eight_and_nine() {
    let build = |record_index: u32, version: u32, construction: u32, fixed: u8, extra: usize| {
        let mut bytes = curve_record(record_index);
        let extras = (0..extra)
            .map(|offset| marked_slot(100 + u32::try_from(offset).unwrap()))
            .collect::<Vec<_>>();
        bytes.extend_from_slice(&curve_members_bytes(
            version,
            &[10, 11],
            &extras,
            construction,
            fixed,
            0,
        ));
        bytes
    };
    for version in [7u32, 8, 9] {
        for extra in [0, 1, 2] {
            for (construction, expected, charged) in
                [(0, false, false), (1, true, false), (2, false, true)]
            {
                let mut bytes = build(41, version, construction, 1, extra);
                let sibling_start = bytes.len();
                bytes.extend_from_slice(&build(42, version, 0, 0, extra));
                let (curves, losses, _) =
                    decode_two_curves_in_version(&bytes, sibling_start, [41, 42], version);
                let case = format!("v{version} extra={extra} construction={construction}");
                assert_eq!(curves[0].construction, Some(expected), "{case}");
                assert_eq!(curves[0].fixed, Some(true), "{case}");
                assert_eq!(curves[0].tail_marker, None, "{case}");
                assert_eq!(curves[1].construction, Some(false), "{case}");
                assert_eq!(curves[1].fixed, Some(false), "{case}");
                let codes = losses
                    .iter()
                    .map(|loss| loss.code.clone())
                    .collect::<Vec<_>>();
                if charged {
                    assert_eq!(
                        codes,
                        [crate::loss::F3dLossCode::SketchCurveTailConstructionAssumed.kind()],
                        "{case}"
                    );
                } else {
                    assert!(codes.is_empty(), "{case}: {losses:?}");
                }
            }
        }
    }
}

#[test]
fn sketch_curve_members_accept_inline_typed_slots_and_reference_list() {
    let point_guid = crate::design::decode::sketch::SKETCH_POINT_TYPE_GUID;
    let mut first = curve_record(41);
    first.extend_from_slice(&inline_typed_slot(10, point_guid));
    first.extend_from_slice(&inline_typed_slot(11, point_guid));
    first.extend_from_slice(&curve_members_after_slots(
        9,
        &[inline_typed_slot(12, point_guid)],
        1,
        0,
        0,
    ));
    let sibling_start = first.len();
    let mut second = curve_record(42);
    second.push(0);
    second.extend_from_slice(&inline_typed_slot(13, point_guid));
    second.extend_from_slice(&curve_members_after_slots(9, &[], 0, 0, 1));
    first.extend_from_slice(&second);
    let (curves, losses, _) = decode_two_curves(&first, sibling_start, [41, 42]);
    assert_eq!(curves[0].construction, Some(true));
    assert_eq!(curves[1].construction, Some(false));
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn sketch_curve_members_reject_unknown_versions_and_invalid_fields() {
    use crate::design::test_support::{design_type, primary_record};
    use crate::loss::F3dLossCode;

    let base_row = |version: u32| {
        design_type(
            crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.0,
            None,
            version,
            crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.1,
            Vec::new(),
        )
    };
    let mut valid = curve_record(41);
    valid.extend_from_slice(&curve_members_bytes(9, &[10, 11], &[], 1, 0, 1));
    let line_row = design_type(
        "DCA267ED-D615-4934-B64F-AD805E8003E2",
        None,
        2,
        "Geometry",
        vec![41],
    );
    for types in [
        vec![line_row.clone()],
        vec![line_row.clone(), base_row(6)],
        vec![line_row.clone(), base_row(10)],
        vec![line_row.clone(), base_row(9), base_row(9)],
    ] {
        let meta = crate::metastream::MetaStream {
            types,
            records: vec![primary_record(41, 0)],
            secondary_records: Vec::new(),
        };
        let mut losses = Vec::new();
        let curves = super::super::decode_sketch_curve_identities_from_stream(
            &valid,
            &meta,
            "Design/BulkStream.dat",
            &mut losses,
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(curves[0].construction, None);
        assert_eq!(curves[0].fixed, None);
        assert_eq!(
            losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>(),
            [F3dLossCode::SketchCurveTailConstructionAssumed.kind()]
        );
    }

    let head = 133 + 96 + 22;
    let end = head + 12 + 4;
    let mut bad_payloads = Vec::new();
    for (offset, value) in [
        (133 + 96, 2u8),
        (head, 2),
        (head + 1, 1),
        (head + 2, 2),
        (head + 3, 2),
        (head + 4, 2),
        (head + 5, 1),
        (head + 6, 1),
        (head + 7, 3),
        (head + 11, 2),
        (end, 2),
        (end + 16, 0x40),
        (end + 20, 0x40),
        (end + 21, 1),
    ] {
        let mut bad = valid.clone();
        bad[offset] = value;
        bad_payloads.push(bad);
    }
    let mut zero_slot = curve_record(41);
    zero_slot.extend_from_slice(&marked_slot(0));
    zero_slot.extend_from_slice(&marked_slot(11));
    zero_slot.extend_from_slice(&curve_members_after_slots(9, &[], 1, 0, 1));
    bad_payloads.push(zero_slot);
    let mut null_extra_ref = curve_record(41);
    null_extra_ref.extend_from_slice(&curve_members_bytes(9, &[10, 11], &[vec![0]], 1, 0, 1));
    bad_payloads.push(null_extra_ref);
    let mut huge_count = valid.clone();
    huge_count[head + 12..head + 16].copy_from_slice(&u32::MAX.to_le_bytes());
    bad_payloads.push(huge_count);
    bad_payloads.push(valid[..valid.len() - 1].to_vec());

    let meta = crate::metastream::MetaStream {
        types: vec![line_row, base_row(9)],
        records: vec![primary_record(41, 0)],
        secondary_records: Vec::new(),
    };
    for (case, bad) in bad_payloads.iter().enumerate() {
        let mut losses = Vec::new();
        let curves = super::super::decode_sketch_curve_identities_from_stream(
            bad,
            &meta,
            "Design/BulkStream.dat",
            &mut losses,
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(curves[0].construction, None, "case {case}");
        assert_eq!(curves[0].fixed, None, "case {case}");
        assert_eq!(
            losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>(),
            [F3dLossCode::SketchCurveTailConstructionAssumed.kind()],
            "case {case}"
        );
    }
}

#[test]
fn a_nurbs_curve_reads_its_base_members_after_its_slot_and_trailer() {
    use crate::design::test_support::{design_type, primary_record};
    use crate::test_support::lp_ascii;

    let build = |construction: u32, slot: &[u8]| {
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
        assert_eq!(bytes.len(), 133);
        let base = bytes.len();
        bytes.resize(base + 114, 0);
        bytes[base..base + 8].copy_from_slice(&u64::MAX.to_le_bytes());
        bytes[base + 8..base + 12].copy_from_slice(&3u32.to_le_bytes());
        bytes[base + 12..base + 15].copy_from_slice(b"302");
        bytes[base + 15..base + 19].copy_from_slice(&7u32.to_le_bytes());
        bytes[base + 88] = 1;
        bytes[base + 90..base + 94].copy_from_slice(&1u32.to_le_bytes());
        bytes[base + 94..base + 102].copy_from_slice(&0.125f64.to_le_bytes());
        bytes[base + 102..base + 106].copy_from_slice(&4u32.to_le_bytes());
        bytes[base + 106..base + 110].copy_from_slice(&4u32.to_le_bytes());
        bytes[base + 110..base + 114].copy_from_slice(&8u32.to_le_bytes());
        for knot in [0.0f64, 0.0, 1.0, 1.0] {
            bytes.extend_from_slice(&knot.to_le_bytes());
        }
        for value in [0u32, 0, 8, 2, 2, 8] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for coordinate in [0.0f64, 0.0, 0.0, 1.0, 0.0, 0.0] {
            bytes.extend_from_slice(&coordinate.to_le_bytes());
        }
        bytes.extend_from_slice(&[0; 26]);
        bytes.extend_from_slice(slot);
        bytes.extend_from_slice(&curve_members_after_slots(9, &[], construction, 0, 1));
        bytes
    };
    let (guid, version, module) = CURRENT_SKETCH_NURBS_TYPE;
    let meta = crate::metastream::MetaStream {
        types: vec![
            design_type(guid, None, version, module, vec![41]),
            design_type(
                crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.0,
                None,
                9,
                crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.1,
                Vec::new(),
            ),
        ],
        records: vec![primary_record(41, 0)],
        secondary_records: Vec::new(),
    };
    for (construction, slot) in [(0, marked_slot(10)), (1, marked_slot(10)), (1, vec![0])] {
        let bytes = build(construction, &slot);
        let mut losses = Vec::new();
        let curves = super::super::decode_sketch_curve_identities_from_stream(
            &bytes,
            &meta,
            "Design/BulkStream.dat",
            &mut losses,
            &mut Vec::new(),
        )
        .unwrap();
        assert!(matches!(
            curves[0].geometry,
            Some(SketchCurveGeometry::Nurbs { .. })
        ));
        assert_eq!(curves[0].construction, Some(construction == 1));
        assert!(losses.is_empty(), "{losses:?}");
    }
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
        types: vec![
            design_type(
                SKETCH_ELLIPSE_TYPE.0,
                None,
                SKETCH_ELLIPSE_TYPE.1,
                SKETCH_ELLIPSE_TYPE.2,
                vec![9],
            ),
            design_type(
                crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.0,
                None,
                9,
                crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.1,
                Vec::new(),
            ),
        ],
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
        [crate::loss::F3dLossCode::SketchCurveTailConstructionAssumed.kind()]
    );
}

#[test]
fn an_ellipse_tail_states_construction_only_in_its_documented_form() {
    const FULL: [u32; 5] = [228, 0, 235, 240, 0];
    const ARC: [u32; 5] = [228, 232, 0, 0, 230];
    let unread = Some(crate::loss::F3dLossCode::SketchCurveTailConstructionAssumed.kind());
    let mut bad_flag = curve_members_bytes(9, &ARC, &[], 1, 0, 1);
    *bad_flag.last_mut().unwrap() = 1;
    let bad_construction = curve_members_bytes(9, &ARC, &[], 3, 0, 1);
    let cases = [
        (curve_members_bytes(9, &FULL, &[], 0, 0, 1), Some(false)),
        (curve_members_bytes(9, &FULL, &[], 1, 0, 1), Some(true)),
        (curve_members_bytes(9, &ARC, &[], 0, 0, 1), Some(false)),
        (curve_members_bytes(9, &ARC, &[], 1, 0, 1), Some(true)),
        (bad_construction, None),
        (bad_flag, None),
        (
            curve_members_bytes(9, &[228, 0, 235, 240], &[], 1, 0, 1),
            None,
        ),
        (
            curve_members_bytes(9, &[0, 0, 235, 240, 0], &[], 1, 0, 1)[..20].to_vec(),
            None,
        ),
        (
            curve_members_bytes(9, &[228, 232, 0, 0, 230], &[], 1, 0, 1)
                .into_iter()
                .take(40)
                .collect(),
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
    let tail = curve_members_bytes(9, &[228, 232, 0, 0, 230], &[], 1, 0, 1);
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
    let build = |record_index: u32, construction: u32| {
        let mut bytes = curve_record(record_index);
        bytes.truncate(133);
        for value in [0.0f64, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&curve_members_bytes(9, &[10, 11], &[], construction, 0, 1));
        bytes
    };
    let mut bytes = build(41, 1);
    let sibling_start = bytes.len();
    bytes.extend_from_slice(&build(42, 0));
    let (curves, losses, _) = decode_two_curves(&bytes, sibling_start, [41, 42]);
    assert!(matches!(
        curves[0].geometry,
        Some(SketchCurveGeometry::Line { .. })
    ));
    assert_eq!(curves[0].construction, Some(true));
    assert_eq!(curves[1].construction, Some(false));
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn an_inline_typed_arc_tail_reads_its_base_members() {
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
    let point_guid = crate::design::decode::sketch::SKETCH_POINT_TYPE_GUID;
    bytes.extend_from_slice(&inline_typed_slot(10, point_guid));
    bytes.extend_from_slice(&inline_typed_slot(11, point_guid));
    bytes.extend_from_slice(&inline_typed_slot(12, point_guid));
    bytes.extend_from_slice(&curve_members_after_slots(9, &[], 1, 0, 0));
    let (guid, version, module) = super::super::CURRENT_SKETCH_CIRCULAR_TYPE;
    let meta = crate::metastream::MetaStream {
        types: vec![
            design_type(guid, None, version, module, vec![41]),
            design_type(
                crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.0,
                None,
                9,
                crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.1,
                Vec::new(),
            ),
        ],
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
    assert_eq!(arc.construction, Some(true));
    assert!(losses.is_empty(), "{losses:?}");
}
