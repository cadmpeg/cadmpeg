// SPDX-License-Identifier: Apache-2.0

use crate::curve::expression_records;
use crate::curve::fc05_cylinder_cap_pairs;
use crate::curve::parameter_records_with_face_ids;
use crate::curve::pcurve_endpoints;
use crate::curve::topology_prefix_fields;
use crate::curve::topology_rows_with_face_ids;
use crate::curve::CurveExpressionHelix;
use crate::curve::CurveParameterRecord;
use crate::curve::CurveParameterScalar;
use crate::curve::CurveSection;
use crate::curve::CurveTopologyRow;
use crate::curve::FaceDoubt;
use crate::curve::Fc05Circle;
use crate::test_support::surface_row;
use cadmpeg_core::text::NamedCount;
use std::collections::BTreeSet;
use std::num::NonZeroU32;

fn expression_helix(record: &crate::curve::CurveExpressionRecord) -> Option<CurveExpressionHelix> {
    crate::decode::with_service_context(|ctx| crate::curve::expression_helix(ctx, record))
        .expect("decode the expression helix")
}

fn pcurve_quarter_turn_lane_input() -> (CurveParameterRecord, CurveTopologyRow) {
    let mut record = parameter_record(7);
    record.body = vec![0x12; 8];
    record.scalar_tokens = (0..8)
        .map(|offset| CurveParameterScalar {
            value: std::f64::consts::FRAC_PI_2,
            raw: vec![0x12],
            offset,
        })
        .collect();
    let topology = CurveTopologyRow {
        id: 7,
        type_byte: 0,
        feature_id: 1,
        directions: [1, 1],
        faces: [NonZeroU32::new(2), NonZeroU32::new(3)],
        next_edges: [7, 7],
        offset: 1,
    };
    (record, topology)
}

fn parameter_record(curve_id: u32) -> CurveParameterRecord {
    CurveParameterRecord {
        curve_id,
        type_byte: 0,
        body: Vec::new(),
        scalar_tokens: Vec::new(),
        references: Vec::new(),
        opaque_spans: Vec::new(),
        reference_geometry: [Some(0); 2],
        offset: usize::try_from(curve_id).expect("fixture index fits usize"),
        body_offset: usize::try_from(curve_id).expect("fixture index fits usize"),
        suffix_offset: usize::try_from(curve_id).expect("fixture index fits usize"),
        count_framed: false,
    }
}

#[test]
fn typed_parameter_rows_require_unique_identity() {
    let unique = parameter_record(7);
    assert_eq!(
        crate::identity::uniquely_identified_rows(std::slice::from_ref(&unique), |record| record
            .curve_id,)
        .len(),
        1
    );
    let duplicates = [unique.clone(), unique];
    assert!(
        crate::identity::uniquely_identified_rows(&duplicates, |record| record.curve_id).is_empty()
    );
}

#[test]
fn positional_pcurve_repeat_without_a_preceding_scalar_is_retained_with_a_loss() {
    let (mut record, topology) = pcurve_quarter_turn_lane_input();
    record.body[0] = 0xe4;
    record.scalar_tokens[0] = CurveParameterScalar {
        value: 1.0,
        raw: vec![0xe4],
        offset: 0,
    };
    let mut losses = Vec::new();
    assert!(pcurve_endpoints(&[record], &[topology], &mut losses).is_empty());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::PcurveScalarFrameUnresolved.kind()
    );
}

#[test]
fn pcurve_endpoint_slots_must_be_finite() {
    let nan = [0xed, 0x7f, 0xf8, 0, 0, 0, 0, 0, 0];
    let mut record = parameter_record(7);
    record.body.extend_from_slice(&nan);
    record.body.extend([0x0f; 7]);
    record.scalar_tokens.push(CurveParameterScalar {
        value: f64::NAN,
        raw: nan.to_vec(),
        offset: 0,
    });
    for offset in nan.len()..record.body.len() {
        record.scalar_tokens.push(CurveParameterScalar {
            value: 0.0,
            raw: vec![0x0f],
            offset,
        });
    }
    let topology = CurveTopologyRow {
        id: 7,
        type_byte: 0,
        feature_id: 1,
        directions: [1, 1],
        faces: [std::num::NonZeroU32::new(2), std::num::NonZeroU32::new(3)],
        next_edges: [7, 7],
        offset: 1,
    };

    assert!(pcurve_endpoints(&[record], &[topology], &mut Vec::new()).is_empty());
}

#[test]
fn recognizes_only_affine_cylindrical_helix_programs() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x05unused=external\0r=5\0theta=90+t*720\0z=-2+20*t\0note=external+1\0";
    let records = expression_records(payload);
    assert_eq!(
        expression_helix(&records[0]),
        Some(CurveExpressionHelix {
            radius: cadmpeg_ir::scalar::PositiveLength::new(5.0).unwrap(),
            height: cadmpeg_ir::scalar::FiniteReal::new(20.0).expect("finite helix coordinate"),
            z_start: cadmpeg_ir::scalar::FiniteReal::new(-2.0).expect("finite helix coordinate"),
            revolutions: cadmpeg_ir::scalar::PositiveReal::new(2.0).unwrap(),
            start_angle: cadmpeg_ir::scalar::Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
            clockwise: false,
        })
    );

    let constant_functions = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x08\
        \xe0\x0aexpression\0\xf8\x03r=sqrt(25)\0theta=atan(1)+t*360\0z=t*pow(2,3)\0";
    assert_eq!(
        expression_helix(&expression_records(constant_functions)[0]),
        Some(CurveExpressionHelix {
            radius: cadmpeg_ir::scalar::PositiveLength::new(5.0).unwrap(),
            height: cadmpeg_ir::scalar::FiniteReal::new(8.0).expect("finite helix coordinate"),
            z_start: cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite helix coordinate"),
            revolutions: cadmpeg_ir::scalar::PositiveReal::new(1.0).unwrap(),
            start_angle: cadmpeg_ir::scalar::Angle::new(std::f64::consts::FRAC_PI_4).unwrap(),
            clockwise: false,
        })
    );

    let identity_powers = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x08\
        \xe0\x0aexpression\0\xf8\x03r=5^1\0theta=t^1*360\0z=8*t^1\0";
    assert_eq!(
        expression_helix(&expression_records(identity_powers)[0]),
        Some(CurveExpressionHelix {
            radius: cadmpeg_ir::scalar::PositiveLength::new(5.0).unwrap(),
            height: cadmpeg_ir::scalar::FiniteReal::new(8.0).expect("finite helix coordinate"),
            z_start: cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite helix coordinate"),
            revolutions: cadmpeg_ir::scalar::PositiveReal::new(1.0).unwrap(),
            start_angle: cadmpeg_ir::scalar::Angle::new(0.0).unwrap(),
            clockwise: false,
        })
    );

    let nonlinear = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x08\
        \xe0\x0aexpression\0\xf8\x03r=5\0theta=t*t*360\0z=20*t\0";
    assert!(expression_helix(&expression_records(nonlinear)[0]).is_none());

    let sample_alias = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x09\
        \xe0\x0aexpression\0\xf8\x03r=5\0theta=360*t+t*(t-0.5)*(t-1)\0z=20*t\0";
    assert!(expression_helix(&expression_records(sample_alias)[0]).is_none());
}

fn helix_radius(program: &[u8]) -> Option<f64> {
    let mut payload =
        b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\xe0\x0aexpression\0\xf8".to_vec();
    payload.push(
        u8::try_from(program.split_inclusive(|byte| *byte == 0).count()).expect("line count"),
    );
    payload.extend_from_slice(program);
    let [record] = expression_records(&payload).try_into().ok()?;
    expression_helix(&record).map(|helix| helix.radius.get())
}

#[test]
fn a_dimensioned_right_side_takes_its_declared_unit_once() {
    let radius = helix_radius(b"rad[in]=2[in]\0r=rad\0theta=t*360\0z=t*10\0").expect("helix");
    assert!((radius - 50.8).abs() <= 1.0e-12 * 50.8, "{radius}");
    let radius = helix_radius(b"rad[in]=2\0r=rad\0theta=t*360\0z=t*10\0").expect("helix");
    assert!((radius - 50.8).abs() <= 1.0e-12 * 50.8, "{radius}");
    assert_eq!(
        helix_radius(b"r=5[mm]+2\0theta=t*360\0z=t*10\0"),
        None,
        "a sum of a length and a number has no value"
    );
}

#[test]
fn a_scoped_or_system_target_supplies_following_curve_equation_lines() {
    assert_eq!(
        helix_radius(b"d7:0=5\0r=d7:0\0theta=t*360\0z=t*10\0"),
        Some(5.0)
    );
    assert_eq!(
        helix_radius(b"d7=5\0r=d7\0theta=t*360\0z=t*10\0"),
        Some(5.0)
    );
}

#[test]
fn a_curve_equation_line_outside_utf_8_leaves_the_other_lines() {
    assert_eq!(
        helix_radius(b"/* rayon \xe9\0r=5\0theta=t*360\0z=t*10\0"),
        Some(5.0)
    );
}

#[test]
fn a_parameter_row_reads_a_packed_curve_id_as_its_topology_row_does() {
    let mut payload = b"topol_ref_data\0".to_vec();
    for id in [&[21][..], &[0xc0, 0x40, 0x00]] {
        payload.extend_from_slice(id);
        payload.extend_from_slice(&[0, 4, 1, 0xf6, 0xff, 1, 2]);
        payload.extend_from_slice(id);
        payload.extend_from_slice(id);
        payload.extend_from_slice(&[0, 0, 0xe3, 0xe1, 0xe3]);
    }
    let face_ids = BTreeSet::from([1, 2]);
    let rows = topology_rows_with_face_ids(&payload, Some(&face_ids));
    let records = crate::decode::with_service_context(|ctx| {
        parameter_records_with_face_ids(ctx, &payload, Some(&face_ids))
    })
    .expect("parameter records");
    assert_eq!(
        rows.iter().map(|row| row.id).collect::<Vec<_>>(),
        [21, 16_384]
    );
    assert_eq!(
        records
            .iter()
            .map(|record| (record.curve_id, record.type_byte, record.body.as_slice()))
            .collect::<Vec<_>>(),
        [(21, 0, &[0xff][..]), (16_384, 0, &[0xff][..])]
    );
}

#[test]
fn a_row_can_state_a_null_reference_geometry() {
    let mut payload = b"topol_ref_data\0".to_vec();
    payload.extend_from_slice(&[
        21, 5, 4, 0xf6, 1, 0xff, 1, 2, 0, 0, 0, 0xf6, 0xe3, 0xe1, 0xe3,
    ]);
    let face_ids = BTreeSet::from([1, 2]);
    let rows = topology_rows_with_face_ids(&payload, Some(&face_ids));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].faces, [1, 2].map(NonZeroU32::new));
    let records = crate::decode::with_service_context(|ctx| {
        parameter_records_with_face_ids(ctx, &payload, Some(&face_ids))
    })
    .expect("parameter records");
    assert_eq!(records[0].reference_geometry, [Some(0), None]);
}

#[test]
fn reciprocal_face_cycles_disambiguate_a_bounded_row_suffix() {
    fn row(payload: &mut Vec<u8>, id: u8, faces: &[u8], next: [u8; 2]) {
        payload.extend_from_slice(&[id, 0, 4, 1, 0xf6, 0xff]);
        payload.extend_from_slice(faces);
        payload.extend_from_slice(&next);
        payload.extend_from_slice(&[0, 0, 0xe3, 0xe1, 0xe3]);
    }
    let fixture = |include_predecessor| {
        let mut payload = b"topol_ref_data\0".to_vec();
        row(&mut payload, 20, &[1, 0x81, 0x2c], [20, 22]);
        row(&mut payload, 21, &[1, 0x81, 0x2d], [21, 23]);
        row(&mut payload, 22, &[1, 0x81, 0x2c], [22, 10]);
        if include_predecessor {
            row(&mut payload, 23, &[1, 0x81, 0x2d], [23, 10]);
        }
        row(&mut payload, 10, &[0x81, 0x2c, 0x81, 0x2d], [20, 21]);
        payload
    };
    let face_ids = BTreeSet::from([1, 44, 300, 301]);
    let rows = topology_rows_with_face_ids(&fixture(true), Some(&face_ids));
    let recovered = rows
        .iter()
        .find(|row| row.id == 10)
        .expect("closed face cycles");
    assert_eq!(recovered.faces, [300, 301].map(NonZeroU32::new));
    assert_eq!(recovered.next_edges, [20, 21]);

    let incomplete = topology_rows_with_face_ids(&fixture(false), Some(&face_ids));
    assert!(incomplete.iter().all(|row| row.id != 10));
}

/// A curve row with the bytes of its identifier, its faces and its next edges.
/// `counted` rows state their point count, so that only one suffix fits.
#[derive(Clone, Copy)]
struct FaceRow {
    id: [u8; 2],
    counted: bool,
    faces: &'static [u8],
    next_edges: [u8; 4],
}

const fn face_row(id: [u8; 2], faces: &'static [u8], next_edges: [u8; 4]) -> FaceRow {
    FaceRow {
        id,
        counted: false,
        faces,
        next_edges,
    }
}

/// `row` with a point count and `faces`.
fn counted(row: FaceRow, faces: &'static [u8]) -> FaceRow {
    FaceRow {
        faces,
        counted: true,
        ..row
    }
}

/// A curve array with `rows`.
fn face_rows_payload(rows: &[&FaceRow]) -> Vec<u8> {
    let mut payload = b"crv_array\0topol_ref_data\0\xe3\xe1\xe3".to_vec();
    for row in rows {
        payload.extend_from_slice(&row.id);
        payload.extend_from_slice(&[0x08, 0x89, 0x14, 0x01, 0xf6]);
        if row.counted {
            payload.extend_from_slice(&[0xfc, 0x02]);
        }
        payload.extend_from_slice(&[0x39, 0x20, 0x00, 0x2f, 0x14, 0x00, 0x18, 0x18]);
        payload.extend_from_slice(&[0x2f, 0x6f, 0x80, 0x2f, 0x14, 0x00, 0x18, 0x18]);
        payload.extend_from_slice(row.faces);
        payload.extend_from_slice(&row.next_edges);
        payload.extend_from_slice(&[0, 0, 0xe3, 0x82, 0x07, 0xe1, 0xf5, 0x05, 0xf6, 0xe3]);
    }
    payload
}

/// The identifiers and faces of `rows` as they read, in ascending order. The
/// known faces are 61, 1370, 2103, 2107 and 2338. The face 2109 is not known,
/// and the last byte of `88 3d` is the identifier 61.
fn read_faces(rows: &[&FaceRow]) -> Vec<(u32, [Option<u32>; 2])> {
    let payload = face_rows_payload(rows);
    let known = BTreeSet::from([61, 1370, 2103, 2107, 2338]);
    let mut faces: Vec<_> = topology_rows_with_face_ids(&payload, Some(&known))
        .iter()
        .map(|row| (row.id, row.faces.map(|face| face.map(NonZeroU32::get))))
        .collect();
    faces.sort_unstable();
    faces
}

/// The rows in both orders read alike.
fn read_faces_in_both_orders(rows: &[&FaceRow]) -> Vec<(u32, [Option<u32>; 2])> {
    let faces = read_faces(rows);
    let reversed: Vec<_> = rows.iter().rev().copied().collect();
    assert_eq!(read_faces(&reversed), faces);
    faces
}

/// Curve 2423 on 2109 and 2103, with the next edges 2115 and 2405.
const ON_2109_AND_2103: FaceRow = face_row(
    [0x89, 0x77],
    &[0x88, 0x3d, 0x88, 0x37],
    [0x88, 0x43, 0x89, 0x65],
);
/// Curve 2422 on 2109 and 2107, with the next edges 2423 and 2421.
const BEFORE_IT: FaceRow = face_row(
    [0x89, 0x76],
    &[0x88, 0x3d, 0x88, 0x3b],
    [0x89, 0x77, 0x89, 0x75],
);
/// Curve 2115 on 1370 and 2109.
const ON_2109: FaceRow = face_row(
    [0x88, 0x43],
    &[0x85, 0x5a, 0x88, 0x3d],
    [0x98, 0x84, 0x89, 0x76],
);
/// Curve 2405 on 2103 and 2338.
const ON_2103: FaceRow = face_row(
    [0x89, 0x65],
    &[0x88, 0x37, 0x89, 0x22],
    [0x89, 0x66, 0x89, 0x67],
);
/// Curve 2421 on 2107 and 1370.
const ON_2107: FaceRow = face_row(
    [0x89, 0x75],
    &[0x88, 0x3b, 0x85, 0x5a],
    [0x89, 0x66, 0x89, 0x67],
);
/// Curve 2423 with `c0 88 3d`, which ends with 61, 2109 and 34877.
const THREE_BYTES: FaceRow = face_row(
    ON_2109_AND_2103.id,
    &[0xc0, 0x88, 0x3d, 0x88, 0x37],
    ON_2109_AND_2103.next_edges,
);
/// Curve 2115 on 2109 and 34877, so it confirms both longer readings.
const ON_2109_AND_34877: FaceRow = FaceRow {
    counted: true,
    ..face_row(
        ON_2109.id,
        &[0x88, 0x3d, 0xc0, 0x88, 0x3d],
        ON_2109.next_edges,
    )
};

#[test]
fn next_edges_correct_a_face_that_is_the_end_of_a_longer_identifier() {
    assert_eq!(
        read_faces_in_both_orders(&[&ON_2109_AND_2103, &ON_2109, &ON_2103]),
        [
            (2115, [Some(1370), Some(2109)]),
            (2405, [Some(2103), Some(2338)]),
            (2423, [Some(2109), Some(2103)]),
        ]
    );
    // The correction of curve 2423 also settles curve 2422, whose next edge it is.
    assert_eq!(
        read_faces_in_both_orders(&[&BEFORE_IT, &ON_2109_AND_2103, &ON_2109, &ON_2103, &ON_2107])
            [2..],
        [
            (2421, [Some(2107), Some(1370)]),
            (2422, [Some(2109), Some(2107)]),
            (2423, [Some(2109), Some(2103)]),
        ]
    );
}

#[test]
fn a_face_stays_when_the_next_edges_confirm_no_longer_identifier() {
    let stored = (2423, [Some(61), Some(2103)]);
    // A next edge has no row, or two rows.
    for rows in [
        &[&ON_2109_AND_2103, &ON_2103][..],
        &[&ON_2109_AND_2103, &ON_2109],
        &[&ON_2109_AND_2103, &ON_2109, &ON_2109, &ON_2103],
    ] {
        assert!(read_faces_in_both_orders(rows).contains(&stored));
    }
    // A next edge names neither face.
    let on_others = face_row(ON_2109.id, &[0x85, 0x5a, 0x89, 0x22], ON_2109.next_edges);
    assert!(
        read_faces_in_both_orders(&[&ON_2109_AND_2103, &on_others, &ON_2103]).contains(&stored)
    );
}

#[test]
fn a_face_stays_when_the_next_edges_confirm_more_than_one_reading() {
    // Curve 2115 is on 61 and 2109, so it confirms the stored reading too.
    let on_both = FaceRow {
        counted: true,
        ..face_row(ON_2109.id, &[0x3d, 0x88, 0x3d], ON_2109.next_edges)
    };
    let faces = read_faces_in_both_orders(&[&ON_2109_AND_2103, &on_both, &ON_2103]);
    assert_eq!(faces[0], (2115, [Some(61), Some(2109)]));
    assert_eq!(faces[2], (2423, [Some(61), Some(2103)]));

    let faces = read_faces_in_both_orders(&[&THREE_BYTES, &ON_2109_AND_34877, &ON_2103]);
    assert_eq!(faces[0], (2115, [Some(2109), Some(34877)]));
    assert_eq!(faces[2], (2423, [Some(61), Some(2103)]));
}

#[test]
fn a_side_without_a_face_needs_no_confirmation() {
    let one_face = face_row(
        ON_2109_AND_2103.id,
        &[0x88, 0x3d, 0x00],
        ON_2109_AND_2103.next_edges,
    );
    let faces = read_faces_in_both_orders(&[&one_face, &ON_2109, &ON_2103]);
    assert_eq!(faces[2], (2423, [Some(2109), None]));
}

#[test]
fn a_complete_body_keeps_its_face_against_the_next_edges() {
    // The last scalar of the body ends with `88`, and `3d` is the face.
    for count in [&[0xfc, 0x02][..], &[]] {
        let mut payload = face_rows_payload(&[&ON_2109, &ON_2103]);
        payload.extend_from_slice(&[0x89, 0x77, 0x08, 0x89, 0x14, 0x01, 0xf6]);
        payload.extend_from_slice(count);
        payload.extend_from_slice(&[0x39, 0x20, 0x00, 0x2f, 0x14, 0x00, 0x18, 0x18]);
        payload.extend_from_slice(&[0x2f, 0x6f, 0x80, 0x18, 0x18, 0x2f, 0x14, 0x88]);
        payload.extend_from_slice(&[0x3d, 0x88, 0x37, 0x88, 0x43, 0x89, 0x65]);
        payload.extend_from_slice(&[0, 0, 0xe3, 0x82, 0x07, 0xe1, 0xf5, 0x05, 0xf6, 0xe3]);
        let known = BTreeSet::from([61, 1370, 2103, 2107, 2338]);
        let rows = topology_rows_with_face_ids(&payload, Some(&known));
        let row = rows.iter().find(|row| row.id == 2423).expect("curve 2423");
        assert_eq!(row.faces, [61, 2103].map(NonZeroU32::new));
    }
}

#[test]
fn next_edges_correct_a_side_that_lost_its_face() {
    // The last byte of `88 00`, face 2048, alone states no face.
    let row = face_row(
        ON_2109_AND_2103.id,
        &[0x88, 0x00, 0x88, 0x37],
        ON_2109_AND_2103.next_edges,
    );
    let on_2048 = face_row(ON_2109.id, &[0x85, 0x5a, 0x88, 0x00], ON_2109.next_edges);
    let on_2048 = FaceRow {
        counted: true,
        ..on_2048
    };
    let faces = read_faces_in_both_orders(&[&row, &on_2048, &ON_2103]);
    assert_eq!(faces[2], (2423, [Some(2048), Some(2103)]));
}

#[test]
fn a_contradicted_face_leaves_a_doubt() {
    // What the next edges of curve 2423 leave in doubt.
    let doubt = |rows: &[&FaceRow]| {
        let payload = face_rows_payload(rows);
        let known = BTreeSet::from([61, 1370, 2103, 2107, 2338]);
        let scalars = crate::scalar::ScalarCache::default();
        let section = CurveSection::new(&payload, &scalars, Some(&known));
        let mut framed = section.framed.iter().filter(|row| {
            let id =
                topology_prefix_fields(&payload[row.start..row.end], 0).map(|prefix| prefix.id);
            id == Some(2423)
        });
        framed.next().expect("curve 2423").face_doubt
    };
    let kept = |contradicted| FaceDoubt {
        replaced: None,
        contradicted,
    };
    let on_others = counted(ON_2109, &[0x85, 0x5a, 0x89, 0x22]);
    let not_on_2103 = counted(ON_2103, &[0x85, 0x5a, 0x89, 0x22]);
    let row = ON_2109_AND_2103;
    assert_eq!(
        doubt(&[&row, &ON_2109, &ON_2103]),
        FaceDoubt {
            replaced: Some([61, 2103].map(NonZeroU32::new)),
            contradicted: [false; 2],
        }
    );
    assert_eq!(doubt(&[&row, &on_others]), kept([true, false]));
    // Two rows of a next edge contradict nothing.
    assert_eq!(doubt(&[&row, &on_others, &on_others]), kept([false; 2]));
    // Only one next edge confirms 2109: the other has no row, or is on others.
    assert_eq!(doubt(&[&row, &ON_2109]), kept([true, false]));
    assert_eq!(
        doubt(&[&row, &ON_2109, &not_on_2103]).contradicted.first(),
        Some(&true)
    );
    // The next edges confirm two longer readings.
    assert_eq!(
        doubt(&[&THREE_BYTES, &ON_2109_AND_34877, &ON_2103]),
        kept([true, false])
    );
    // Of `c0 89 22` the next edges confirm 35106 and 34, and the row reads 2338.
    let three_bytes = face_row(
        row.id,
        &[0x2f, 0x14, 0xc0, 0x89, 0x22, 0x88, 0x37],
        row.next_edges,
    );
    let on_longest = counted(ON_2109, &[0x85, 0x5a, 0xc0, 0x89, 0x22]);
    let on_both_ends = counted(ON_2109, &[0x22, 0xc0, 0x89, 0x22]);
    assert_eq!(
        doubt(&[&three_bytes, &on_longest, &ON_2103]).replaced,
        Some([2338, 2103].map(NonZeroU32::new))
    );
    assert_eq!(
        doubt(&[&three_bytes, &on_both_ends, &ON_2103]),
        kept([true, false])
    );
    // The scalar `2f 14` lacks its last byte if `89 22` is the face 2338. The
    // next edge is on 34, the last byte of `89 22`.
    let longer = face_row(
        row.id,
        &[0x2f, 0x14, 0x89, 0x22, 0x88, 0x37],
        row.next_edges,
    );
    let on_34 = counted(ON_2109, &[0x85, 0x5a, 0x22]);
    assert_eq!(doubt(&[&longer, &on_34, &ON_2103]), kept([true, false]));
    assert_eq!(doubt(&[&longer, &ON_2109, &ON_2103]), kept([false; 2]));
    // The point count fixes the face, so nothing is assumed.
    let certain = counted(ON_2109_AND_2103, ON_2109_AND_2103.faces);
    assert_eq!(doubt(&[&certain, &on_others]), kept([false; 2]));
}

#[test]
fn a_row_with_two_replaced_faces_counts_once() {
    // `c0 41 88 37` is 65 and 2103 or 16776 and 55.
    let row = face_row(
        ON_2109_AND_2103.id,
        &[0xc0, 0x41, 0x88, 0x37],
        ON_2109_AND_2103.next_edges,
    );
    let on_16776 = counted(ON_2109, &[0x85, 0x5a, 0xc0, 0x41, 0x88]);
    let on_55 = counted(ON_2103, &[0x37, 0x89, 0x22]);
    let payload = face_rows_payload(&[&row, &on_16776, &on_55]);
    let known = BTreeSet::from([65, 1370, 2103, 2338]);
    let scalars = crate::scalar::ScalarCache::default();
    let section = CurveSection::new(&payload, &scalars, Some(&known));
    let faces = topology_rows_with_face_ids(&payload, Some(&known))
        .iter()
        .find(|row| row.id == 2423)
        .map(|row| row.faces);
    assert_eq!(faces, Some([16776, 55].map(NonZeroU32::new)));
    let (mut replaced, mut kept) = (NamedCount::default(), NamedCount::default());
    section.name_face_doubts(&mut replaced, &mut kept);
    assert_eq!((replaced.count(), kept.count()), (1, 0));
}

#[test]
fn a_face_in_doubt_charges_one_loss_for_each_namespace() {
    // The surface rows 61, 1370, 2103, 2107 and 2338.
    let mut surfaces = b"\xe0\x00srf_array\0\xf8\x05".to_vec();
    for id in [
        &[0x3d][..],
        &[0x85, 0x5a],
        &[0x88, 0x37],
        &[0x88, 0x3b],
        &[0x89, 0x22],
    ] {
        surfaces.push(0xe3);
        surfaces.extend_from_slice(id);
        surfaces.extend_from_slice(&[0x22, 0x04, 0x01, 0x00, 0x00, 0xe3, 0x02, 0xe1]);
    }
    let charged = |section: &str, rows: &[&FaceRow]| {
        let mut payload = surfaces.clone();
        payload.extend_from_slice(&face_rows_payload(rows));
        let scan = crate::container::scan_bytes_ok(crate::test_support::build_prt(
            "test",
            &[(section, payload)],
        ));
        let code = crate::loss::CreoLossCode::TopologyCurveFaceContradicted.kind();
        scan.framing
            .local_work_cap_losses
            .iter()
            .filter(|loss| loss.code == code)
            .count()
    };
    let row = ON_2109_AND_2103;
    let on_others = counted(ON_2109, &[0x85, 0x5a, 0x89, 0x22]);
    let certain = counted(ON_2109_AND_2103, ON_2109_AND_2103.faces);
    for section in ["VisibGeom", "NovisGeom"] {
        // The face is replaced, or it is kept.
        assert_eq!(charged(section, &[&row, &ON_2109, &ON_2103]), 1);
        assert_eq!(charged(section, &[&row, &on_others]), 1);
        // Both curve 2423 and the curve before it get a longer face.
        let two = [&BEFORE_IT, &row, &ON_2109, &ON_2103, &ON_2107];
        assert_eq!(charged(section, &two), 1);
        assert_eq!(charged(section, &[&certain, &on_others]), 0);
    }
}

#[test]
fn a_next_edge_with_a_short_face_does_not_shorten_another_row() {
    // The point count of curve 2422 fixes its face 2109. Its next edge 2423
    // stays on 61, because curve 2115 has no row.
    let before = FaceRow {
        counted: true,
        ..BEFORE_IT
    };
    assert_eq!(
        read_faces_in_both_orders(&[&before, &ON_2109_AND_2103, &ON_2103, &ON_2107])[2..],
        [
            (2422, [Some(2109), Some(2107)]),
            (2423, [Some(61), Some(2103)]),
        ]
    );
}

fn fc05_cap_circle(curve_id: u32, ordinate: f64, offset: usize) -> Fc05Circle {
    Fc05Circle {
        curve_id,
        center_row_frame: [3.0, 4.0],
        radius_mm: 2.0,
        sample_direction_row_frame: cadmpeg_ir::scalar::HypotDirection2::normalized_with_length([
            1.0, 0.0,
        ])
        .expect("unit sample direction")
        .0,
        angle_parameter: crate::curve::Fc05AngleParameterRelation::Consistent {
            sense: crate::curve::ParameterSense::Increasing,
            reference_direction_row_frame: [1.0, 0.0],
        },
        cap_ordinate_row_frame: Some(ordinate),
        point_count: 8,
        max_residual: 0.0,
        offset,
    }
}

fn fc05_cap_topology(curve_id: u32, plane_id: u32, offset: usize) -> CurveTopologyRow {
    CurveTopologyRow {
        id: curve_id,
        type_byte: 5,
        feature_id: 4,
        directions: [1, 0xf6],
        faces: [NonZeroU32::new(10), NonZeroU32::new(plane_id)],
        next_edges: [curve_id, curve_id],
        offset,
    }
}

fn fc05_cap_surface(id: u32, kind: crate::surface::SurfaceKind) -> crate::surface::SurfaceRow {
    surface_row(
        id,
        kind,
        4,
        usize::try_from(id).expect("fixture id fits usize"),
    )
}

#[test]
fn fc05_cap_pairs_require_unique_topology_and_surface_identities() {
    let circles = [
        fc05_cap_circle(20, -5.0, 100),
        fc05_cap_circle(21, 7.0, 200),
    ];
    let topology_rows = [
        fc05_cap_topology(20, 11, 100),
        fc05_cap_topology(21, 12, 200),
    ];
    let surfaces = [
        fc05_cap_surface(10, crate::surface::SurfaceKind::Cylinder),
        fc05_cap_surface(11, crate::surface::SurfaceKind::Plane),
        fc05_cap_surface(12, crate::surface::SurfaceKind::Plane),
    ];

    let mut duplicate_topology = topology_rows.to_vec();
    duplicate_topology.push(fc05_cap_topology(20, 11, 300));
    assert!(fc05_cylinder_cap_pairs(&circles, &duplicate_topology, &surfaces).is_empty());

    let mut duplicate_surfaces = surfaces.to_vec();
    duplicate_surfaces.push(crate::surface::SurfaceRow {
        offset: 20,
        ..fc05_cap_surface(10, crate::surface::SurfaceKind::Cylinder)
    });
    assert!(fc05_cylinder_cap_pairs(&circles, &topology_rows, &duplicate_surfaces).is_empty());

    let duplicate_circles = [
        fc05_cap_circle(20, -5.0, 100),
        fc05_cap_circle(20, 7.0, 150),
        fc05_cap_circle(21, 7.0, 200),
    ];
    assert!(fc05_cylinder_cap_pairs(&duplicate_circles, &topology_rows, &surfaces).is_empty());
}

#[test]
fn numerical_ranges_fc05_cap_agreement_separates_lengths_and_directions() {
    let topology = [
        fc05_cap_topology(20, 11, 100),
        fc05_cap_topology(21, 12, 200),
    ];
    let surfaces = [
        fc05_cap_surface(10, crate::surface::SurfaceKind::Cylinder),
        fc05_cap_surface(11, crate::surface::SurfaceKind::Plane),
        fc05_cap_surface(12, crate::surface::SurfaceKind::Plane),
    ];
    for radius in [1e-6, 1.0, 1e12] {
        let mut caps = [
            fc05_cap_circle(20, -radius * 10., 100),
            fc05_cap_circle(21, radius * 10., 200),
        ];
        for cap in &mut caps {
            cap.center_row_frame = [0.0, 0.0];
            cap.radius_mm = radius;
        }
        assert_eq!(
            fc05_cylinder_cap_pairs(&caps, &topology, &surfaces).len(),
            1
        );
        let mut wrong_radius = caps.clone();
        wrong_radius[1].radius_mm *= 1.0005;
        assert!(fc05_cylinder_cap_pairs(&wrong_radius, &topology, &surfaces).is_empty());
        let mut wrong_center = caps.clone();
        wrong_center[1].center_row_frame[0] = radius * 0.0005;
        assert!(fc05_cylinder_cap_pairs(&wrong_center, &topology, &surfaces).is_empty());
        caps[1].angle_parameter = crate::curve::Fc05AngleParameterRelation::Consistent {
            sense: crate::curve::ParameterSense::Increasing,
            reference_direction_row_frame: [0., 1.],
        };
        assert!(fc05_cylinder_cap_pairs(&caps, &topology, &surfaces).is_empty());
    }
}

#[test]
fn exact_helix_constructor_rejects_nonfinite_axial_coordinates() {
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(CurveExpressionHelix::new(1.0, value, 0.0, 1.0, 0.0, false).is_none());
        assert!(CurveExpressionHelix::new(1.0, 0.0, value, 1.0, 0.0, false).is_none());
    }
    let helix = CurveExpressionHelix::new(1.0, -2.0, 3.0, 1.0, 0.0, false)
        .expect("finite signed coordinates");
    assert_eq!(helix.height.get(), -2.0);
    assert_eq!(helix.z_start.get(), 3.0);
}

#[test]
fn angular_endpoint_frame_keeps_its_complete_boundary() {
    let body = [
        0x1a, 0x70, 0x22, 0x18, 0x0f, 0x18, 0x00, 0x04, 0xb3, 0x0f, 0x0f, 0x0f,
    ];
    let mut payload = b"topol_ref_data\0".to_vec();
    payload.extend_from_slice(&[7, 6, 4, 1, 0xf6]);
    payload.extend_from_slice(&body);
    payload.extend_from_slice(&[10, 11, 7, 7, 0, 0, 0xe3, 0xe1, 0xe3]);
    let faces = BTreeSet::from([10, 11]);
    let parameters = crate::decode::with_service_context(|ctx| {
        parameter_records_with_face_ids(ctx, &payload, Some(&faces))
    })
    .expect("complete parameter frame");
    assert_eq!(parameters.len(), 1);
    assert!(parameters[0].opaque_spans.is_empty());
    let topology = topology_rows_with_face_ids(&payload, Some(&faces));
    let endpoints = crate::curve::pcurve_endpoints(&parameters, &topology, &mut Vec::new());
    assert_eq!(endpoints.len(), 1);
    assert_eq!(
        endpoints[0].face_0_endpoints,
        [
            [f64::from_bits(0x3c70_2222_2222_2222), 0.0],
            [f64::from_bits(0x3fef_ffff_ffff_ffb3), 1.0],
        ]
    );
    assert_eq!(endpoints[0].face_1_endpoints, [[1.0, 0.0], [1.0, 1.0]]);
    let cache = crate::scalar::ScalarCache::default();
    assert!(crate::scalar::sheet_frames::pcurve(&body[..body.len() - 1], &cache).is_none());
    let mut trailing = body.to_vec();
    trailing.push(0x18);
    assert!(crate::scalar::sheet_frames::pcurve(&trailing, &cache).is_none());
    let mut full_width = vec![0x41];
    full_width.extend_from_slice(&0.25_f64.to_be_bytes()[1..]);
    full_width.extend_from_slice(&body[3..]);
    assert!(crate::scalar::sheet_frames::pcurve(&full_width, &cache)
        .expect("complete bounded endpoint body")
        .is_err());
    let mut refused = b"topol_ref_data\0".to_vec();
    refused.extend_from_slice(&[7, 6, 4, 1, 0xf6]);
    refused.extend_from_slice(&full_width);
    refused.extend_from_slice(&[10, 11, 7, 7, 0, 0, 0xe3, 0xe1, 0xe3]);
    let records = crate::decode::with_service_context(|ctx| {
        parameter_records_with_face_ids(ctx, &refused, Some(&faces))
    })
    .expect("retain unresolved literal body");
    let rows = topology_rows_with_face_ids(&refused, Some(&faces));
    let mut losses = Vec::new();
    assert!(crate::curve::pcurve_endpoints(&records, &rows, &mut losses).is_empty());
    assert!(losses.iter().any(|loss| loss.code
        == crate::loss::CreoLossCode::AngularEndpointLiteralUnresolved.kind()
        && loss.message.contains("Curve 7")));
}

#[test]
fn counted_angular_frame_reads_pi_half_with_ec_and_ee_scalars() {
    let cache = crate::scalar::ScalarCache::default();
    let mut body = vec![
        0xfc, 0x02, 0x12, 0x18, 0xec, 0x39, 0xd3, 0x6a, 0x57, 0xd0, 0x0c, 0x00,
    ];
    body.extend_from_slice(&[0xee, 0x3b, 0x29, 0x99, 0x41]);
    body.extend_from_slice(&(-0.25_f64).to_be_bytes()[1..]);
    body.extend_from_slice(&[0x18, 0x18, 0x18]);
    let decoded = crate::curve::two_chart_sample_count(&body, 2, 2, &cache);
    assert!(matches!(
        decoded,
        Some((2, 8, crate::curve::TwoChartScalarMode::Angular))
    ));
    let mut bad_ee = body.clone();
    bad_ee[15] = 0x00;
    assert!(crate::curve::two_chart_sample_count(&bad_ee, 2, 2, &cache).is_none());
}

#[test]
fn counted_two_chart_frame_reads_tenth_constant_and_four_byte_prefix() {
    let cache = crate::scalar::ScalarCache::default();
    let legacy = [
        0xfc, 0x02, 0xeb, 0x3f, 0xf0, 0x00, 0x00, 0x00, 0x0c, 0x9a, 0x18, 0xe4, 0x0f, 0x00, 0x0c,
        0x9a, 0x18, 0xe4,
    ];
    assert!(matches!(
        crate::curve::two_chart_sample_count(&legacy, 2, 2, &cache),
        Some((2, 8, crate::curve::TwoChartScalarMode::Legacy))
    ));
    let mut angular = vec![0xfc, 0x02, 0xeb, 0x3f, 0xf0, 0x00, 0x00, 0x00, 0x0c, 0x9a];
    angular.extend_from_slice(&[0x15, 0x18, 0x0f, 0x00, 0x0c, 0x9a, 0x18, 0xe4]);
    assert!(matches!(
        crate::curve::two_chart_sample_count(&angular, 2, 2, &cache),
        Some((2, 8, crate::curve::TwoChartScalarMode::Angular))
    ));
    let mut truncated = legacy.to_vec();
    truncated.pop();
    assert!(crate::curve::two_chart_sample_count(&truncated, 2, 2, &cache).is_none());
}

#[test]
fn named_non_angular_four_column_array_uses_legacy_scalar_mode() {
    let cache = crate::scalar::ScalarCache::default();
    let mut payload = b"crv_array\0\xe0\x01crv_id\0\x07\xe0\x01type\0\x02\
        \xe0\x02crv_pnt_arr\0\xf9\x03\x04"
        .to_vec();
    payload.extend_from_slice(&[
        0x00, 0x0c, 0x9a, 0x18, 0x0f, 0x18, 0x0e, 0x18, 0x0f, 0x18, 0x0f, 0x18, 0x0f, 0x18,
    ]);
    payload.extend_from_slice(
        b"\xe0\x01crv_hdr_geom_ptr[0]\0\x0a\xe0\x01crv_hdr_geom_ptr[1]\0\x0b\
          \xe0\x01next_crv_hdr_ptr[0]\0\x00\xe0\x01next_crv_hdr_ptr[1]\0\x00",
    );
    payload.extend_from_slice(b"topol_ref_data\0");
    let section = crate::curve::CurveSection::new(&payload, &cache, None);
    let mut losses = Vec::new();
    let (samples, angular, legacy_compat) = crate::decode::with_service_context(|ctx| {
        crate::curve::two_chart_pcurve_samples_from_section(ctx, &section, &mut losses)
    })
    .expect("named legacy array");
    assert_eq!(samples.len(), 1);
    assert_eq!(samples[0].samples.len(), 3);
    assert_eq!(samples[0].samples[0], [[0.1, 0.0], [1.0, 0.0]]);
    assert!(angular.is_empty());
    assert!(legacy_compat.is_empty());
    assert!(!losses
        .iter()
        .any(|loss| loss.code == crate::loss::CreoLossCode::TwoChartScalarFrameUnresolved.kind()));

    let mut bad = payload;
    let at = bad
        .windows(b"\xe0\x01crv_hdr_geom_ptr[0]\0".len())
        .position(|w| w == b"\xe0\x01crv_hdr_geom_ptr[0]\0")
        .expect("end marker");
    bad.remove(at - 1);
    let bad_section = crate::curve::CurveSection::new(&bad, &cache, None);
    let mut bad_losses = Vec::new();
    let (bad_samples, _, _) = crate::decode::with_service_context(|ctx| {
        crate::curve::two_chart_pcurve_samples_from_section(ctx, &bad_section, &mut bad_losses)
    })
    .expect("truncated named legacy array");
    assert!(bad_samples.is_empty());
    assert!(bad_losses
        .iter()
        .any(|loss| loss.code == crate::loss::CreoLossCode::TwoChartScalarFrameUnresolved.kind()));
}

#[test]
fn prototype_pcurve_endpoints_rejects_null_and_truncated_curve_id() {
    let tail = b"\xe0\x02crv_pnt_arr\0\xf9\x02\x04\x0f\x0f\x0f\x0f\x0f\x0f\x0f\x0f";
    for (bad_id, suffix) in [(&[0xe1_u8][..], &tail[..]), (&[0x80_u8][..], &[][..])] {
        let mut payload = b"crv_array\0\xe0\x01crv_id\0".to_vec();
        payload.extend_from_slice(bad_id);
        payload.extend_from_slice(suffix);
        let mut losses = Vec::new();
        assert!(
            crate::curve::prototype_pcurve_endpoints(&payload, &mut losses).is_empty(),
            "bad id {bad_id:02x?} should be rejected"
        );
    }
}

#[test]
fn expression_helix_reads_external_dimension_symbol() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x03r=d0\0theta=720*t\0z=5*t\0";
    let mut records = expression_records(payload);
    let mut external = crate::curve::ExternalRelationSymbols::default();
    external.observe(
        "d0".to_owned(),
        Some(crate::curve::CurveExpressionValue::Length(
            cadmpeg_ir::scalar::FiniteReal::new(10.0).unwrap(),
        )),
    );
    crate::decode::with_service_context(|ctx| {
        crate::curve::reevaluate_expression_records(ctx, &mut records, None, None, &external)
    })
    .expect("reevaluate");
    assert_eq!(
        expression_helix(&records[0]).map(|helix| helix.radius.get()),
        Some(10.0)
    );
}

#[test]
fn unframed_boundary_anchored_curve_row_reports_loss() {
    let mut payload = b"crv_array\0topol_ref_data\0".to_vec();
    payload.extend_from_slice(&[
        21, 0, 4, 1, 0xf6, 0xff, 1, 2, 21, 21, 0, 0, 0xe3, 0xe1, 0xe3,
    ]);
    payload.extend_from_slice(&[22, 0, 4, 1, 0xf6, 0xff, 0xe3, 0xe1, 0xe3]);
    payload.extend_from_slice(&[
        23, 0, 4, 1, 0xf6, 0xff, 1, 2, 23, 23, 0, 0, 0xe3, 0xe1, 0xe3,
    ]);
    let bytes = crate::test_support::build_prt("test", &[("VisibGeom", payload.clone())]);
    let scan = crate::container::scan_bytes_ok(bytes);
    let visib_code = crate::loss::CreoLossCode::VisibGeomCurveUntransferred.kind();
    assert!(
        scan.framing
            .local_work_cap_losses
            .iter()
            .any(|loss| loss.code == visib_code),
        "expected VisibGeomCurveUntransferred for the unframed VisibGeom segment, got {:?}",
        scan.framing.local_work_cap_losses
    );
    let novis_bytes = crate::test_support::build_prt("test", &[("NovisGeom", payload)]);
    let novis_scan = crate::container::scan_bytes_ok(novis_bytes);
    let novis_code = crate::loss::CreoLossCode::NovisGeomCurveUntransferred.kind();
    assert!(
        novis_scan
            .framing
            .local_work_cap_losses
            .iter()
            .any(|loss| loss.code == novis_code),
        "expected NovisGeomCurveUntransferred for the unframed NovisGeom segment, got {:?}",
        novis_scan.framing.local_work_cap_losses
    );
    assert!(
        novis_scan
            .framing
            .local_work_cap_losses
            .iter()
            .all(|loss| loss.code != visib_code),
        "NovisGeom framing failure must not be charged as VisibGeomCurveUntransferred"
    );
}

/// A chart-curve row `id` on the faces 1370 and 2109 with the bytes `links`
/// after its compound close.
fn linked_row(id: u8, links: &[u8]) -> Vec<u8> {
    let mut row = vec![0x88, id, 0x00, 0x88, 0x2a, 0x01, 0xf6];
    row.extend_from_slice(&[0x39, 0x20, 0x00, 0x2f, 0x14, 0x00, 0x18, 0x18]);
    row.extend_from_slice(&[0x2f, 0x6f, 0x80, 0x2f, 0x14, 0x00, 0x18, 0x18]);
    row.extend_from_slice(&[0x85, 0x5a, 0x88, 0x3d, 0x98, 0x84, 0x89, 0x76, 0, 0, 0xe3]);
    row.extend_from_slice(links);
    row.extend_from_slice(&[0xe1, 0xf5, 0x05, 0xf6, 0xe3]);
    row
}

const STATED_FOUR: &[u8] = b"\xf8\x04\x88\xb1\x89\x14\x98\x18\x98\x43\x82\x05";
const FOUR: &[u8] = b"\x88\xb1\x89\x14\x98\x18\x98\x43\x82\x05";
const STATED_FIVE: &[u8] = b"\xf8\x05\x8b\xa2\x8b\xa3\x8b\xa4\x8b\xa5\x8e\xfd\x81\x63";
const FIVE: &[u8] = b"\x8b\xa1\x8b\xa2\x8b\xa3\x8b\xa4\x8e\xfd\x81\x63";
const NO_LIST: &[u8] = b"\x82\x05";

/// The low bytes of the identifiers of the rows that read, and the number of
/// rows that charge a loss. The rows have the links `rows`.
fn linked_rows(rows: &[&[u8]]) -> (Vec<u32>, usize) {
    linked_rows_after(NO_LIST, rows)
}

/// [`linked_rows`] after a named row with the links `named`.
fn linked_rows_after(named: &[u8], rows: &[&[u8]]) -> (Vec<u32>, usize) {
    let mut payload = b"crv_array\0topol_ref_data\0\xe3".to_vec();
    payload.extend_from_slice(named);
    payload.extend_from_slice(&[0xe1, 0xf5, 0x05, 0xf6, 0xe3]);
    for (id, links) in (1_u8..).zip(rows) {
        payload.extend(linked_row(id, links));
    }
    let scan = crate::container::scan_bytes_ok(crate::test_support::build_prt(
        "test",
        &[("VisibGeom", payload)],
    ));
    let code = crate::loss::CreoLossCode::VisibGeomCurveUntransferred.kind();
    for row in &scan.curves.topology_rows {
        assert_eq!(
            row.faces.map(|face| face.map(NonZeroU32::get)),
            [Some(1370), Some(2109)]
        );
        assert_eq!(row.next_edges, [6276, 2422]);
        assert_eq!(row.feature_id, 2090);
    }
    (
        scan.curves
            .topology_rows
            .iter()
            .map(|row| row.id - 0x800)
            .collect(),
        scan.framing
            .local_work_cap_losses
            .iter()
            .filter(|loss| loss.code == code)
            .count(),
    )
}

#[test]
fn a_link_list_without_a_count_has_the_last_stated_size() {
    assert_eq!(linked_rows(&[STATED_FOUR, FOUR]), (vec![1, 2], 0));
    // Rows with and without a list can stand between the two.
    assert_eq!(
        linked_rows(&[STATED_FOUR, NO_LIST, b"\xf7\x15\x82\x05", FOUR, FOUR]),
        (vec![1, 2, 3, 4, 5], 0)
    );
    // The named row can state the size.
    assert_eq!(
        linked_rows_after(STATED_FOUR, &[NO_LIST, FOUR]),
        (vec![1, 2], 0)
    );
    // The last stated size applies, and an entity link can precede the list.
    let linked = [&[0xf7, 0x15], FIVE].concat();
    assert_eq!(
        linked_rows(&[STATED_FOUR, STATED_FIVE, FIVE, &linked]),
        (vec![1, 2, 3, 4], 0)
    );
}

#[test]
fn a_link_list_of_another_size_keeps_the_loss() {
    // No row states a size.
    assert_eq!(linked_rows(&[NO_LIST, FOUR, NO_LIST]), (vec![1, 3], 1));
    // One link more, and one link fewer, than the stated size asks.
    assert_eq!(linked_rows(&[STATED_FOUR, FIVE, NO_LIST]), (vec![1, 3], 1));
    assert_eq!(linked_rows(&[STATED_FIVE, FOUR, NO_LIST]), (vec![1, 3], 1));
    // A row that does not read can state a size, so the size is not known after it.
    assert_eq!(
        linked_rows(&[STATED_FOUR, FIVE, FOUR, NO_LIST]),
        (vec![1, 4], 2)
    );
}

#[test]
fn a_link_list_size_does_not_pass_to_another_curve_array() {
    let array = |rows: &[&[u8]]| {
        let mut payload = b"crv_array\0topol_ref_data\0\xe3\xe1\xe3".to_vec();
        for (id, links) in (1_u8..).zip(rows) {
            payload.extend(linked_row(id, links));
        }
        payload
    };
    let scan = crate::container::scan_bytes_ok(crate::test_support::build_prt(
        "test",
        &[
            ("VisibGeom", array(&[STATED_FOUR, FOUR])),
            ("NovisGeom", array(&[NO_LIST, FOUR])),
        ],
    ));
    assert_eq!(scan.curves.topology_rows.len(), 2);
    assert_eq!(scan.curves.nonvisible_topology_rows.len(), 1);
    let codes: Vec<_> = scan
        .framing
        .local_work_cap_losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect();
    assert_eq!(
        codes,
        [crate::loss::CreoLossCode::NovisGeomCurveUntransferred.kind()]
    );
}

#[test]
fn unreadable_cross_section_curve_row_reports_or_keeps_valid_rows() {
    let mut payload = b"Sld_Xsections\0crv_array\0\xf2\xf8\x03\
        \xe0\x01crv_id\0\x01\xe0\x01type\0\x02\
        topol_ref_data\0"
        .to_vec();
    payload.extend_from_slice(&[2, 0, 4, 1, 0xf6, 0, 5, 0, 6, 7, 0, 0xe3, 0xe1, 0xe3]);
    payload.extend_from_slice(&[0xff, 0xff, 0xff, 0xe3, 0xe1, 0xe3]);
    let bytes = crate::test_support::build_prt("test", &[("Xsections", payload)]);
    let scan = crate::container::scan_bytes_ok(bytes);
    assert!(
        !scan.curves.cross_section_rows.is_empty()
            || !scan.framing.local_work_cap_losses.is_empty(),
        "expected valid cross-section curve row to be kept or a loss reported"
    );
}

#[test]
fn expression_record_keeps_local_sys_with_e0_in_scalar_tail() {
    let mut payload =
        b"entity(crv_fr_eqn)\0\xe0\x01id\0\x07\xe0\x02local_sys\0\xf9\x04\x03".to_vec();
    // 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, origin.x (0x46 with 0xe0 in tail), 0.0, 0.0
    payload.extend_from_slice(&[0xe4, 0x0f, 0x0f, 0x0f, 0xe4, 0x0f, 0x0f, 0x0f, 0xe4]);
    payload.extend_from_slice(&[0x46, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xe0]);
    payload.extend_from_slice(&[0x0f, 0x0f]);
    payload.extend_from_slice(b"\xe0\x0aexpression\0\xf8\x00");
    let records = expression_records(&payload);
    assert_eq!(records.len(), 1);
    let local_system = records[0].local_system.as_ref().expect("local_sys");
    assert!(
        local_system.explicit_slots.is_some(),
        "expected 12 local_sys slots across 0xe0 tail byte, body={:02x?}",
        local_system.body
    );
}
