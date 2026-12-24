// SPDX-License-Identifier: Apache-2.0

use super::{charged, decode_partition};
use crate::loss::SolidEdgeLossCode;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::topology::Sense;
use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;

const POLE: u16 = 100;

/// A shell of one face per point on one torus, each bounded by its point.
/// Two or more faces meet at a pole of the torus of major radius 3 mm.
fn torus(major: f64, points: &[[f64; 3]]) -> cadmpeg_ir::codec::DecodeResult {
    let mut nodes = XtNodes::new();
    nodes.body(2, 3, 3, 1).shell(3, 2, 1, 10);
    nodes.torus(4, [0.0; 3], [0.0, 0.0, 1.0], major, 0.005, [1.0, 0.0, 0.0]);
    for (i, point) in points.iter().enumerate() {
        let id = 10 + u16::try_from(i).unwrap() * 10;
        let next = if i + 1 == points.len() { 1 } else { id + 10 };
        let previous = if i == 0 { 1 } else { id - 10 };
        nodes.face(id, 3, id + 1, 4, true, (next, previous), 1);
        let pole_loop = if points.len() > 1 { id + 5 } else { 1 };
        nodes.loop_(id + 1, id + 2, id, pole_loop);
        nodes
            .fin(id + 2, id + 1, id + 2, id + 2, id + 3, 1, 1, true)
            .byte_at(22, b'?');
        nodes.vertex(id + 3, id + 2, id + 4).point(id + 4, *point);
        if points.len() > 1 {
            nodes.loop_(id + 5, id + 6, id, 1);
            nodes
                .fin(id + 6, id + 5, id + 6, id + 6, POLE, 1, 1, true)
                .byte_at(22, b'?');
        }
    }
    if points.len() > 1 {
        nodes
            .vertex(POLE, 16, POLE + 1)
            .point(POLE + 1, [0.0, 0.0, 0.004]);
    }
    let description = b": TRANSMIT FILE (partition)";
    let schema = b"SCH_999_999_13006";
    let mut bytes = b"PS".to_vec();
    bytes.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(description);
    bytes.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(schema);
    bytes.extend_from_slice(&nodes.stream_body());
    decode_partition(bytes)
}

#[test]
fn outer_and_inner_spindle_faces_select_their_sheet() {
    for (point, expected) in [([0.008, 0.0, 0.0], true), ([0.002, 0.0, 0.0], false)] {
        let result = torus(0.003, &[point]);
        assert_eq!(result.ir().geometry.faces.len(), 1);
        let constructions = &result.ir().geometry.procedural_surfaces;
        assert_eq!(constructions.len(), 1);
        assert!(matches!(constructions[0].definition(),
            ProceduralSurfaceDefinition::DegenerateTorus { select_outer } if *select_outer == expected));
        assert!(!charged(
            &result,
            SolidEdgeLossCode::SurfaceTorusSheetUnresolved
        ));
        assert!(!charged(
            &result,
            SolidEdgeLossCode::SurfaceTorusSheetAssumed
        ));
    }
}

#[test]
fn a_point_outside_both_tolerances_reports_the_assumed_sheet() {
    let result = torus(0.003, &[[0.0081, 0.0, 0.0]]);
    let constructions = &result.ir().geometry.procedural_surfaces;
    assert_eq!(constructions.len(), 1);
    assert!(matches!(
        constructions[0].definition(),
        ProceduralSurfaceDefinition::DegenerateTorus { select_outer: true }
    ));
    assert!(charged(
        &result,
        SolidEdgeLossCode::SurfaceTorusSheetAssumed
    ));
}

#[test]
fn faces_on_different_sheets_keep_the_plain_torus_and_report_the_reason() {
    let result = torus(0.003, &[[0.008, 0.0, 0.0], [0.002, 0.0, 0.0]]);
    assert_eq!(
        result.ir().geometry.faces.len(),
        2,
        "{:?}",
        result.report().losses
    );
    assert!(result.ir().geometry.procedural_surfaces.is_empty());
    assert!(charged(
        &result,
        SolidEdgeLossCode::SurfaceTorusSheetUnresolved
    ));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("outer sheet") && loss.message.contains("inner sheet")));
}

#[test]
fn boundary_only_at_a_pole_does_not_select_a_sheet() {
    let result = torus(0.003, &[[0.0, 0.0, 0.004]]);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert!(result.ir().geometry.procedural_surfaces.is_empty());
    assert!(charged(
        &result,
        SolidEdgeLossCode::SurfaceTorusSheetUnresolved
    ));
    assert!(result.report().losses.iter().any(|loss| loss
        .message
        .contains("no boundary point away from the poles")));
}

#[test]
fn ordinary_ring_torus_stays_unchanged() {
    let result = torus(0.007, &[[0.012, 0.0, 0.0]]);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert!(result.ir().geometry.procedural_surfaces.is_empty());
    assert!(!charged(
        &result,
        SolidEdgeLossCode::SurfaceTorusSheetUnresolved
    ));
}

/// The torus that a negative major radius selects has the stored normal, so
/// the FACE and surface senses alone give the side of the face.
#[test]
fn a_negative_major_radius_does_not_reverse_its_face_again() {
    let result = torus(-0.007, &[[0.012, 0.0, 0.0]]);
    let geometry = &result.ir().geometry;
    let [surface] = geometry.surfaces.as_slice() else {
        panic!("one surface")
    };
    assert!(matches!(
        surface.geometry.solved(),
        Some(SolvedSurfaceGeometry::Torus(torus)) if torus.parameter_frame_reversed()
    ));
    let [face] = geometry.faces.as_slice() else {
        panic!("one face")
    };
    assert_eq!(face.sense, Sense::Forward);
}
