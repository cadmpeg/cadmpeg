// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::EditableDecodeResult;

use cadmpeg_test_support::wire;

use std::fmt::Write;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::report::Severity;
use sha2::{Digest, Sha256};

use crate::layout::compressed_buffer_prologue as compressed;
use crate::layout::long_chunk_header_wide as long_wide;
use crate::test_support::test_archive::{
    archive, brep_payload, class_wrapper, line_payload, mesh_payload, object_record, point_payload,
    polycurve_payload, BREP_CLASS, EXTRUSION_CLASS, LINE_CLASS, POLYCURVE_CLASS,
};
use crate::test_support::test_dump::{
    MESH_CLASS, NURBS_CURVE_CLASS, POINT_CLASS, REV_SURFACE_CLASS,
};
use crate::RhinoCodec;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

fn decode(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    RhinoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("complete synthetic archive")
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut output, byte| {
            write!(output, "{byte:02x}").expect("writing to String cannot fail");
            output
        })
}

#[test]
fn complete_point_and_bounded_line_archive_decodes_semantics_and_links() {
    let point = object_record(1, POINT_CLASS, &point_payload([1.25, -2.5, 3.75]));
    let line = object_record(
        4,
        LINE_CLASS,
        &line_payload([10.0, 20.0, 30.0], [2.0, 0.0, 0.0], [3.0, 7.0]),
    );
    let result = decode(&archive(&[point, line]));

    assert_eq!(
        result.ir().geometry.points.len(),
        1,
        "{:?}",
        result.report()
    );
    assert_eq!(
        result.ir().geometry.points[0].position().get(),
        cadmpeg_ir::math::Point3::new(1.25, -2.5, 3.75)
    );
    assert_eq!(result.ir().geometry.curves.len(), 1);
    let Some(SolvedCurveGeometry::Nurbs(curve)) = result.ir().geometry.curves[0].geometry.solved()
    else {
        panic!("bounded line must decode to an exact NURBS carrier");
    };
    assert_eq!(curve.degree(), 1);
    assert_eq!(curve.knots().as_slice(), [3.0, 3.0, 7.0, 7.0]);
    assert_eq!(
        curve.control_points(),
        vec![
            cadmpeg_ir::math::Point3::new(10.0, 20.0, 30.0),
            cadmpeg_ir::math::Point3::new(2.0, 0.0, 0.0),
        ]
    );
    assert_eq!(
        result
            .ir()
            .native_unknowns("rhino")
            .expect("required invariant")
            .len(),
        2
    );
    assert!(result
        .ir()
        .native_unknowns("rhino")
        .expect("required invariant")[0]
        .links
        .iter()
        .any(|link| link.as_str() == result.ir().geometry.bodies[0].id.as_str()));
    assert!(result
        .ir()
        .native_unknowns("rhino")
        .expect("required invariant")[1]
        .links
        .iter()
        .any(|link| link.as_str() == result.ir().geometry.curves[0].id.as_str()));
    assert!(result.report().geometry_transferred());
    assert!(cadmpeg_ir::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn retention_caps_store_only_complete_records_with_exact_hashes() {
    let large = object_record(1, [0; 16], &[0x55; 64]);
    let point = object_record(1, POINT_CLASS, &point_payload([1.0, 2.0, 3.0]));
    let bytes = archive(&[large.clone(), point.clone()]);
    let scan = crate::container::scan_owned(bytes).expect("complete archive scan");
    let result = EditableDecodeResult::from(crate::decode::with_expand(&scan, |expand| {
        let mut context = crate::decode::DecodeContext::new(
            cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
            &scan,
            expand,
        )
        .expect("test transaction");
        context
            .set_retention_limits(point.len(), point.len())
            .expect("test retention limits");
        crate::decode::seal_for_test(context.commit().expect("test decode commit"), false)
    }));

    let retained = &result.source_fidelity().retained_records();
    assert_eq!(
        retained
            .values()
            .next()
            .expect("retained record")
            .byte_len(),
        cadmpeg_core::decode::u64_from_index(large.len())
    );
    assert_eq!(
        retained.values().next().expect("retained record").sha256(),
        sha256_hex(&large)
    );
    assert_eq!(
        retained.values().next().expect("retained record").data(),
        None
    );
    assert_eq!(
        retained
            .values()
            .nth(1)
            .expect("retained record")
            .byte_len(),
        cadmpeg_core::decode::u64_from_index(point.len())
    );
    assert_eq!(
        retained.values().nth(1).expect("retained record").sha256(),
        sha256_hex(&point)
    );
    assert_eq!(
        retained.values().nth(1).expect("retained record").data(),
        Some(point.as_slice())
    );

    let two_points = archive(&[point.clone(), point.clone()]);
    let scan = crate::container::scan_owned(two_points).expect("complete archive scan");
    let result = EditableDecodeResult::from(crate::decode::with_expand(&scan, |expand| {
        let mut context = crate::decode::DecodeContext::new(
            cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
            &scan,
            expand,
        )
        .expect("test transaction");
        context
            .set_retention_limits(point.len(), point.len())
            .expect("test retention limits");
        crate::decode::seal_for_test(context.commit().expect("test decode commit"), false)
    }));
    assert_eq!(
        result
            .source_fidelity()
            .retained_records()
            .values()
            .next()
            .expect("retained record")
            .data(),
        Some(point.as_slice())
    );
    assert_eq!(
        result
            .source_fidelity()
            .retained_records()
            .values()
            .nth(1)
            .expect("retained record")
            .data(),
        None
    );
}

#[test]
fn repeat_decode_is_byte_deterministic_for_ir_and_report() {
    let bytes = archive(&[
        object_record(1, POINT_CLASS, &point_payload([1.0, 2.0, 3.0])),
        object_record(
            4,
            LINE_CLASS,
            &line_payload([0.0, 1.0, 2.0], [0.0, 3.0, 0.0], [-2.0, 4.0]),
        ),
    ]);
    let first = decode(&bytes);
    let second = decode(&bytes);

    assert_eq!(
        first
            .ir()
            .to_canonical_json()
            .expect("required invariant")
            .as_bytes(),
        second
            .ir()
            .to_canonical_json()
            .expect("required invariant")
            .as_bytes()
    );
    assert_eq!(
        json::to_vec(first.report()).expect("required invariant"),
        json::to_vec(second.report()).expect("required invariant")
    );
}

#[test]
fn polycurve_nested_past_the_curve_depth_cap_fails_one_object() {
    let mut nested = line_payload([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0]);
    let mut class = LINE_CLASS;
    for _ in 0..40 {
        nested = polycurve_payload(&[0.0, 1.0], &[(class, nested)]);
        class = POLYCURVE_CLASS;
    }
    let result = decode(&archive(&[
        object_record(4, POLYCURVE_CLASS, &nested),
        object_record(1, POINT_CLASS, &point_payload([1.0, 2.0, 3.0])),
    ]));

    assert_eq!(result.ir().geometry.points.len(), 1);
    assert!(result.ir().geometry.curves.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("curve recursion limit exceeded")));
}

#[test]
fn revolution_profile_over_the_join_degree_cap_fails_one_object() {
    // Order 66 is degree 65, one above `MAX_JOIN_DEGREE`.
    let order = 66_i32;
    let mut nurbs = vec![0x10];
    for value in [3, 0, order, order, 0, 0] {
        nurbs.extend(value.to_le_bytes());
    }
    nurbs.extend([0_u8; 48]);
    nurbs.extend((2 * order - 2).to_le_bytes());
    for index in 0..2 * order - 2 {
        let knot = if index < order - 1 { 1.0_f64 } else { 2.0 };
        nurbs.extend(knot.to_le_bytes());
    }
    nurbs.extend(order.to_le_bytes());
    for index in 0..order {
        for value in [f64::from(index), 1.0, 0.0] {
            nurbs.extend(value.to_le_bytes());
        }
    }
    let profile = polycurve_payload(
        &[0.0, 1.0, 2.0],
        &[
            (
                LINE_CLASS,
                line_payload([0.0, 1.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0]),
            ),
            (NURBS_CURVE_CLASS, nurbs),
        ],
    );
    let mut revolution = vec![0x20];
    for value in [
        0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, -10.0, -10.0, -10.0, 10.0, 10.0, 10.0,
    ] {
        revolution.extend(f64::to_le_bytes(value));
    }
    revolution.extend(0_i32.to_le_bytes());
    revolution.push(1);
    revolution.extend(class_wrapper(POLYCURVE_CLASS, &profile));
    let result = decode(&archive(&[
        object_record(8, REV_SURFACE_CLASS, &revolution),
        object_record(1, POINT_CLASS, &point_payload([1.0, 2.0, 3.0])),
    ]));

    assert_eq!(result.ir().geometry.points.len(), 1);
    assert!(result.ir().geometry.surfaces.iter().all(|surface| matches!(
        surface.geometry,
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
    )));
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("MAX_JOIN_DEGREE")),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn required_mesh_channel_failure_is_atomic_and_optional_crc_is_recoverable() {
    let bad_mesh = object_record(0x20, MESH_CLASS, &mesh_payload(3, 5, true, false));
    let point = object_record(1, POINT_CLASS, &point_payload([8.0, 9.0, 10.0]));
    let result = decode(&archive(&[bad_mesh, point]));
    assert!(result.ir().model.tessellations.is_empty());
    assert_eq!(result.ir().geometry.points.len(), 1);
    assert!(result
        .ir()
        .native_unknowns("rhino")
        .expect("required invariant")[0]
        .links
        .is_empty());
    assert!(!result
        .ir()
        .native_unknowns("rhino")
        .expect("required invariant")[1]
        .links
        .is_empty());
    let failures = result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.message
                .contains("4ed7d4e4-e947-11d3-bfe5-0010830122f0")
        })
        .collect::<Vec<_>>();
    let [failure] = failures.as_slice() else {
        panic!("one loss of the mesh record: {failures:?}");
    };
    assert_eq!(
        failure.code,
        cadmpeg_ir::unknown::part::record_unreadable_kind()
    );
    assert!(failure
        .message
        .contains("of class 4ed7d4e4-e947-11d3-bfe5-0010830122f0: mesh failed: "));
    let provenance = failure.provenance.as_ref().expect("failure provenance");
    assert_eq!(wire::field::<String>(&provenance, "format"), "rhino");
    assert_eq!(provenance.tag.as_deref(), Some("object-record"));

    let mut optional_crc = mesh_payload(3, 5, false, false);
    let vertex_buffer = 1 + 8 + 64 + 16 + 64 + 4 + 5 + 4 + 8;
    let normal_buffer = vertex_buffer + 4 + 4 + 1 + 48;
    optional_crc[normal_buffer + compressed::CRC32..normal_buffer + compressed::METHOD]
        .copy_from_slice(&0_u32.to_le_bytes());
    let result = decode(&archive(&[object_record(0x20, MESH_CLASS, &optional_crc)]));
    assert_eq!(
        result.ir().model.tessellations.len(),
        1,
        "{:?}",
        result.report()
    );
    assert!(result.ir().model.tessellations[0]
        .vertex_normals()
        .is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.severity == Severity::Error && loss.message.contains("normals")));
}

/// A framed object record the decoder gives up charges `record.unreadable`
/// naming its retained source record: a pinned decode refuses with that
/// charge in its report, and a default decode admits the document and reports
/// the charge as the one loss of the record.
#[test]
fn a_given_up_framed_object_record_is_charged_as_unreadable() {
    let bad_mesh = object_record(0x20, MESH_CLASS, &mesh_payload(3, 5, true, false));
    let point = object_record(1, POINT_CLASS, &point_payload([8.0, 9.0, 10.0]));
    let bytes = archive(&[bad_mesh, point]);
    let charged = |losses: &[cadmpeg_ir::report::loss::LossNote]| {
        losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
                && loss.severity == Severity::Error
                && loss
                    .message
                    .split_whitespace()
                    .any(|token| token == "rhino:object:record#000000")
        })
    };
    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;

    let error = RhinoCodec
        .decode(&mut Cursor::new(bytes.as_slice()), &options)
        .expect_err("a pinned decode refuses a given-up framed object record");
    let cadmpeg_ir::codec::DecodeFailure::StrictRejected { rejection } = &error else {
        panic!("a strict refusal is a policy class, not a container defect: {error:?}");
    };
    assert!(charged(&rejection.report().losses), "{error}");

    let result = decode(&bytes);
    assert_eq!(result.ir().geometry.points.len(), 1);
    assert!(charged(&result.report().losses));
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss
                .message
                .contains("4ed7d4e4-e947-11d3-bfe5-0010830122f0"))
            .count(),
        1,
        "{:?}",
        result.report().losses
    );
}

#[test]
fn invalid_extrusion_profile_is_one_unknown_surface_and_later_point_recovers() {
    let mut malformed = crate::extrusion::tests::archive_payload(2, [true, false], false, false);
    let profile_count = malformed.len() - 4 - 2 - 4;
    malformed[profile_count..profile_count + 4].copy_from_slice(&2_i32.to_le_bytes());
    let body = &malformed[12..malformed.len() - 4];
    let crc = crc32fast::hash(body);
    let end = malformed.len();
    malformed[end - 4..].copy_from_slice(&crc.to_le_bytes());
    let point = object_record(1, POINT_CLASS, &point_payload([3.0, 4.0, 5.0]));
    let result = decode(&archive(&[
        object_record(0x10, EXTRUSION_CLASS, &malformed),
        point,
    ]));
    assert!(result.ir().geometry.procedural_surfaces.is_empty());
    assert!(result.ir().geometry.faces.is_empty());
    assert!(result.ir().geometry.pcurves.is_empty());
    assert_eq!(
        result
            .ir()
            .geometry
            .surfaces
            .iter()
            .filter(|surface| matches!(
                surface.geometry,
                cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                    SolvedSurfaceGeometry::Unknown { .. }
                )
            ))
            .count(),
        1
    );
    assert_eq!(result.ir().geometry.points.len(), 1);
    assert!(cadmpeg_ir::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn semantic_invalid_brep_keeps_only_free_c3_surface_and_later_point() {
    let point = object_record(1, POINT_CLASS, &point_payload([9.0, 8.0, 7.0]));
    let result = decode(&archive(&[
        object_record(0x10, BREP_CLASS, &brep_payload(true)),
        point,
    ]));
    let geometry = &result.ir().geometry;
    assert!(geometry.faces.is_empty());
    assert!(geometry.loops.is_empty());
    assert!(geometry.coedges.is_empty());
    assert!(geometry.edges.is_empty());
    assert!(geometry.pcurves.is_empty());
    assert_eq!(geometry.curves.len(), 3);
    assert_eq!(geometry.surfaces.len(), 1);
    assert_eq!(geometry.points.len(), 1);
    assert!(!result
        .ir()
        .native_unknowns("rhino")
        .expect("required invariant")[0]
        .links
        .is_empty());
    assert!(!result
        .ir()
        .native_unknowns("rhino")
        .expect("required invariant")[1]
        .links
        .is_empty());
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.severity == Severity::Warning && loss.message.contains("Brep topology fallback")
        }),
        "{:?}",
        result.report()
    );
    assert!(cadmpeg_ir::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn archive_failure_recovery_matrix_preserves_exact_unknown_records() {
    let mut malformed_zlib = mesh_payload(3, 0, false, false);
    let common_bytes = 1 + 8 + 64 + 16 + 64 + 4 + 5 + 4 + 8;
    malformed_zlib[common_bytes + compressed::METHOD] = 1;

    let mut missing_child = polycurve_payload(
        &[0.0, 1.0, 2.0],
        &[(
            LINE_CLASS,
            line_payload([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0]),
        )],
    );
    missing_child[1..5].copy_from_slice(&2_i32.to_le_bytes());

    let failures = [
        object_record(1, POINT_CLASS, &[0x20]),
        object_record(0x20, MESH_CLASS, &malformed_zlib),
        object_record(4, POLYCURVE_CLASS, &missing_child),
        object_record(1, POINT_CLASS, &point_payload([f64::NAN, 0.0, 0.0])),
    ];
    for failure in failures {
        let point = object_record(1, POINT_CLASS, &point_payload([6.0, 7.0, 8.0]));
        let result = EditableDecodeResult::from(decode(&archive(&[failure.clone(), point])));
        assert_eq!(
            result.ir().geometry.points.len(),
            1,
            "{:?}",
            result.report()
        );
        assert_eq!(
            result
                .ir()
                .native_unknowns("rhino")
                .expect("required invariant")
                .iter()
                .filter(|record| record.id.as_str().starts_with("rhino:object:record#"))
                .count(),
            2
        );
        let unknown = &result
            .ir()
            .native_unknowns("rhino")
            .expect("required invariant")[0];
        let retained = &result
            .source_fidelity()
            .retained_records()
            .values()
            .next()
            .expect("retained record");
        assert_eq!(
            retained.byte_len(),
            cadmpeg_core::decode::u64_from_index(failure.len())
        );
        assert_eq!(retained.sha256(), sha256_hex(&failure));
        assert_eq!(retained.data(), Some(failure.as_slice()));
        assert!(unknown.links.is_empty());
        assert!(!result
            .ir()
            .native_unknowns("rhino")
            .expect("required invariant")[1]
            .links
            .is_empty());
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.severity >= Severity::Warning));
        assert!(cadmpeg_ir::validate::validate_neutral(result.ir())
            .expect("validate the neutral model")
            .is_ok());
    }
}

#[test]
fn nested_brep_crc_warns_without_blocking_object_or_later_point() {
    let mut payload = brep_payload(false);
    let nested_length = usize::try_from(i64::from_le_bytes(
        payload[(1 + long_wide::DECLARED_LENGTH)..=long_wide::LEN]
            .try_into()
            .expect("required invariant"),
    ))
    .expect("fixture value fits usize");
    let nested_end = 1 + long_wide::LEN + nested_length;
    payload[nested_end - 1] ^= 1;
    let brep = object_record(0x10, BREP_CLASS, &payload);
    let point = object_record(1, POINT_CLASS, &point_payload([1.0, 1.0, 1.0]));
    let result = decode(&archive(&[brep, point]));
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.points.len(), 4);
    assert!(result.report().losses.iter().any(|loss| {
        loss.severity == Severity::Error
            && loss.message.contains("Brep anonymous CRC mismatch")
            && loss.provenance.is_none()
    }));
    assert!(cadmpeg_ir::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn impossible_outer_object_bound_is_blocking() {
    let object = object_record(1, POINT_CLASS, &point_payload([1.0, 2.0, 3.0]));
    let mut bytes = archive(&[object]);
    let typecode = (0x2000_8070_u32 | 0x0000_8000).to_le_bytes();
    let record = bytes
        .windows(typecode.len())
        .position(|window| window == typecode)
        .expect("object record");
    bytes[record + long_wide::DECLARED_LENGTH..record + long_wide::LEN]
        .copy_from_slice(&i64::MAX.to_le_bytes());
    RhinoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect_err("impossible outer object bound must block archive decode");
}
