// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;

use super::{transmit, TransmitGeometry};
use crate::loss::IronCadLossCode;

/// A sheet body of one face on a spindle torus of major radius 3 mm and minor
/// radius 5 mm, whose one boundary vertex lies at `point`, in metres.
fn spindle_face(point: [f64; 3]) -> TransmitGeometry {
    let mut nodes = XtNodes::new();
    nodes
        .body(2, 3, 3, 5)
        .region(5, 2, 3, (1, 1), b'S')
        .shell(3, 2, 5, 10);
    nodes.torus(4, [0.0; 3], [0.0, 0.0, 1.0], 0.003, 0.005, [1.0, 0.0, 0.0]);
    nodes.face(10, 3, 11, 4, true, (1, 1), 1);
    nodes.loop_(11, 12, 10, 1);
    nodes.fin(12, 11, 12, 12, 13, 1, 1, true).byte_at(22, b'?');
    nodes.vertex(13, 12, 14).point(14, point);
    decode_nodes(&nodes)
}

fn decode_nodes(nodes: &XtNodes) -> TransmitGeometry {
    let mut bytes = b"PS".to_vec();
    for text in [&b": TRANSMIT FILE (partition)"[..], b"SCH_999_999_13006"] {
        bytes.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
        bytes.extend_from_slice(text);
    }
    bytes.extend_from_slice(&nodes.stream_body());
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    transmit(
        &ctx,
        &bytes,
        &cadmpeg_ir::stream_name!("ironcad:test"),
        None,
    )
    .unwrap()
}

#[test]
fn outer_and_inner_spindle_faces_select_their_sheet() {
    for (point, outer) in [([0.008, 0.0, 0.0], true), ([0.002, 0.0, 0.0], false)] {
        let decoded = spindle_face(point);
        assert_eq!(decoded.geometry.faces.len(), 1);
        let [construction] = decoded.geometry.procedural_surfaces.as_slice() else {
            panic!("one construction at {point:?}");
        };
        assert!(matches!(
            construction.definition(),
            ProceduralSurfaceDefinition::DegenerateTorus { select_outer } if *select_outer == outer
        ));
    }
}

#[test]
fn a_boundary_off_both_spindle_sheets_is_assumed_or_unresolved() {
    for (point, sheets, code) in [
        (
            [0.0081, 0.0, 0.0],
            1,
            IronCadLossCode::SurfaceTorusSheetAssumed,
        ),
        (
            [0.005, 0.0, 0.0],
            0,
            IronCadLossCode::SurfaceTorusSheetUnresolved,
        ),
    ] {
        let decoded = spindle_face(point);
        assert_eq!(decoded.geometry.procedural_surfaces.len(), sheets);
        let kind = code.note("").code;
        assert_eq!(
            decoded
                .losses
                .iter()
                .filter(|loss| loss.code == kind)
                .count(),
            1,
            "{:?}",
            decoded.losses
        );
    }
}

/// A triangle in the plane `z = 0` whose bottom edge lies on the chart of the
/// intersection of that plane with the plane `y = 0`. The chart rises 0.1 mm
/// off the triangle halfway, so that no pcurve on the triangle follows it. The
/// FIN of the edge names a straight pcurve on `knots`.
fn charted_triangle(knots: [f64; 2]) -> TransmitGeometry {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let [start, end] = [[0.0; 3], [0.01, 0.0, 0.0]];
    let mut nodes = XtNodes::new();
    nodes
        .body(2, 3, 3, 5)
        .region(5, 2, 3, (1, 1), b'S')
        .shell(3, 2, 5, 10)
        .face(10, 3, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1)
        .fin(30, 20, 31, 32, 50, 1, 40, true)
        .fin(31, 20, 32, 30, 51, 1, 41, true)
        .byte_at(18, 0)
        .byte_at(19, 70)
        .fin(32, 20, 30, 31, 52, 1, 42, true)
        .edge(40, 30, 76)
        .edge(41, 31, 80)
        .edge(42, 32, 77)
        .vertex(50, 30, 60)
        .vertex(51, 31, 61)
        .vertex(52, 32, 62)
        .point(60, start)
        .point(61, end)
        .point(62, [0.0, 0.01, 0.0])
        .line(76, [0.0, 0.01, 0.0], [0.0, -1.0, 0.0])
        .line(77, end, [-half, half, 0.0])
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .plane(101, [0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0])
        .chart(81, (0.0, 1.0), 1e-9, &[start, [0.005, 0.0, 0.0001], end])
        .limit(82, b'L', start)
        .limit(83, b'L', end)
        .intersection(80, [100, 101], 81, (82, 83))
        .planar_nurbs_curve(71, 72, 1, &[[0.0, 0.0], [0.01, 0.0]], &knots, &[2, 2])
        .sp_curve(70, 100, 71);
    decode_nodes(&nodes)
}

#[test]
fn a_support_pcurve_whose_ends_miss_its_curve_is_removed_and_counted() {
    let partial = IronCadLossCode::ParasolidBodyPartial.note("").code;
    for (knots, removed) in [([0.0, 1.0], true), ([0.0, 0.01], false)] {
        let decoded = charted_triangle(knots);
        let [curve] = decoded.geometry.procedural_curves.as_slice() else {
            panic!("one construction on {knots:?}");
        };
        let ProceduralCurveDefinition::Intersection { context, .. } = curve.definition() else {
            panic!("an intersection on {knots:?}");
        };
        let [triangle, wall] = context.sides();
        assert_eq!(triangle.pcurve.is_none(), removed, "{knots:?}");
        assert!(wall.pcurve.is_some());
        let counted = decoded.losses.iter().any(|loss| {
            loss.code == partial && loss.message.starts_with("1 intersection support pcurve(s)")
        });
        assert_eq!(counted, removed, "{:?}", decoded.losses);
    }
}

#[test]
fn a_cut_native_transmit_keeps_earlier_nodes_and_reports_stop() {
    let description = b": TRANSMIT FILE (partition)";
    let schema = b"SCH_3401176_13006";
    let mut native = vec![0x41];
    native.extend_from_slice(&u16::try_from(description.len()).unwrap().to_le_bytes());
    native.extend_from_slice(description);
    native.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_le_bytes());
    native.extend_from_slice(schema);
    native.extend_from_slice(&0_u32.to_le_bytes());
    // One complete POINT node (type 29, index 1, node_id 7, 4 null ptrs, xyz)
    native.extend_from_slice(&29_u16.to_le_bytes());
    native.extend_from_slice(&1_u32.to_le_bytes());
    native.extend_from_slice(&7_u32.to_le_bytes());
    for _ in 0..4 {
        native.extend_from_slice(&0_u32.to_le_bytes());
    }
    for value in [0.001_f64, 0.002, 0.003] {
        native.extend_from_slice(&value.to_le_bytes());
    }
    let cut_offset = native.len();
    // Truncated second POINT node.
    native.extend_from_slice(&29_u16.to_le_bytes());
    native.extend_from_slice(&2_u32.to_le_bytes());

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, view) = DecodeContext::from_root_bytes(&native, &arena, &policy).unwrap();
    let decoded = super::decode(&ctx, view, "stream").expect("earlier point must decode");
    assert_eq!(decoded.geometry.points.len(), 1);
    let partial = IronCadLossCode::ParasolidBodyPartial.note("").code;
    assert!(
        decoded.losses.iter().any(|loss| {
            loss.code == partial && loss.message.contains(&format!("byte {cut_offset}"))
        }),
        "expected partial loss at byte {cut_offset}, got {:?}",
        decoded.losses
    );
}

#[test]
fn a_native_transmit_with_nonzero_user_fields_keeps_nodes_and_reports_partial() {
    let description = b": TRANSMIT FILE (partition)";
    let schema = b"SCH_3401176_13006";
    let mut native = vec![0x41];
    native.extend_from_slice(&u16::try_from(description.len()).unwrap().to_le_bytes());
    native.extend_from_slice(description);
    native.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_le_bytes());
    native.extend_from_slice(schema);
    native.extend_from_slice(&1_u32.to_le_bytes());
    // One complete POINT node with one nonzero user-field word after it.
    native.extend_from_slice(&29_u16.to_le_bytes());
    native.extend_from_slice(&1_u32.to_le_bytes());
    native.extend_from_slice(&7_u32.to_le_bytes());
    for _ in 0..4 {
        native.extend_from_slice(&0_u32.to_le_bytes());
    }
    for value in [0.001_f64, 0.002, 0.003] {
        native.extend_from_slice(&value.to_le_bytes());
    }
    native.extend_from_slice(&42_u32.to_le_bytes());
    native.extend_from_slice(&[1, 0, 0, 0, 0, 0]);

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, view) = DecodeContext::from_root_bytes(&native, &arena, &policy).unwrap();
    let decoded = super::decode(&ctx, view, "stream").expect("point with user field must decode");
    assert_eq!(decoded.geometry.points.len(), 1);
    let partial = IronCadLossCode::ParasolidBodyPartial.note("").code;
    assert!(decoded.losses.iter().any(|loss| loss.code == partial));
}

#[test]
fn a_cut_native_transmit_keeps_complete_body_face_and_surface() {
    // Build a minimal neutral-binary transmit containing a body/region/shell/plane/face,
    // then confirm the shared neutral reader keeps all complete nodes before a truncated tail.
    let mut nodes = XtNodes::new();
    nodes
        .body(2, 3, 3, 5)
        .region(5, 2, 3, (1, 1), b'S')
        .shell(3, 2, 5, 10)
        .plane(4, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .face(10, 3, 11, 4, true, (1, 1), 1)
        .loop_(11, 12, 10, 1)
        .fin(12, 11, 12, 12, 13, 1, 1, true)
        .vertex(13, 12, 14)
        .point(14, [0.0; 3]);
    let mut neutral = b"PS".to_vec();
    for text in [&b": TRANSMIT FILE (partition)"[..], b"SCH_999_999_13006"] {
        neutral.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
        neutral.extend_from_slice(text);
    }
    let mut body = nodes.stream_body();
    // Drop the 4-byte terminator [0, 1, 0, 1] and append a truncated node header.
    body.truncate(body.len() - 4);
    body.extend_from_slice(&29_u16.to_be_bytes());
    neutral.extend_from_slice(&body);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&neutral, &arena, &policy).unwrap();
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&neutral)
        .unwrap()
        .expect("complete nodes frame before cut");
    assert!(!records.is_terminated());
    assert!(!records.records().is_empty());
    let decoded = transmit(
        &ctx,
        &neutral,
        &cadmpeg_ir::stream_name!("ironcad:test"),
        Some(cadmpeg_parasolid::records::transcode::TransmitStop {
            offset: neutral.len() - 2,
            reason: cadmpeg_parasolid::records::transcode::TransmitStopReason::Truncated,
        }),
    )
    .expect("earlier body, face, and plane must decode");
    assert_eq!(decoded.geometry.bodies.len(), 1);
    assert_eq!(decoded.geometry.faces.len(), 1);
    assert_eq!(decoded.geometry.surfaces.len(), 1);
    let partial = IronCadLossCode::ParasolidBodyPartial.note("").code;
    assert!(decoded.losses.iter().any(|loss| loss.code == partial));
}
