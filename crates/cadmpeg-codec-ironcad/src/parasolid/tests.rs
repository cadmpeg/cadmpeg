// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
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
    let mut bytes = b"PS".to_vec();
    for text in [&b": TRANSMIT FILE (partition)"[..], b"SCH_999_999_13006"] {
        bytes.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
        bytes.extend_from_slice(text);
    }
    bytes.extend_from_slice(&nodes.stream_body());
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    transmit(&ctx, &bytes, &cadmpeg_ir::stream_name!("ironcad:test")).unwrap()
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
