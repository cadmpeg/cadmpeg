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

/// A triangle whose bottom edge lies on the intersection of its plane with a
/// wall. The FIN of that edge names a pcurve on the unit interval.
fn charted_triangle(
    chart: [f64; 2],
    error: f64,
    pcurve: [[f64; 2]; 2],
    knots: [f64; 2],
) -> TransmitGeometry {
    let half = std::f64::consts::FRAC_1_SQRT_2;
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
        .point(60, [0.0, 0.0, 0.0])
        .point(61, [0.01, 0.0, 0.0])
        .point(62, [0.0, 0.01, 0.0])
        .line(76, [0.0, 0.01, 0.0], [0.0, -1.0, 0.0])
        .line(77, [0.01, 0.0, 0.0], [-half, half, 0.0])
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .plane(101, [0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0])
        .chart(81, (0.0, 1.0), error, &chart.map(|x| [x, 0.0, 0.0]))
        .intersection(80, [100, 101], 81, (82, 83))
        .limit(82, b'L', [chart[0], 0.0, 0.0])
        .limit(83, b'L', [chart[1], 0.0, 0.0])
        .planar_nurbs_curve(71, 72, 1, &pcurve, &knots, &[2, 2])
        .sp_curve(70, 100, 71);
    decode_nodes(&nodes)
}

#[test]
fn probe_support_pcurves() {
    let mut out = String::new();
    let unit = [0.0, 1.0];
    let on = |a: f64, b: f64, v: f64| [[a, v], [b, v]];
    for (chart, error, pcurve, knots) in [
        ([0.0, 0.01], 1e-9, on(0.0, 0.01, 0.0), unit),
        ([-0.01, 0.01], 1e-9, on(0.0, 0.01, 0.0), unit),
        ([-0.01, 0.02], 1e-9, on(0.0, 0.01, 0.0), unit),
        ([-0.01, 0.02], 1e-9, on(-0.01, 0.02, 0.0), unit),
        ([0.0, 0.01], 1e-9, on(0.0, 0.01, 0.001), unit),
        ([0.0, 0.01], 1e-9, on(0.01, 0.0, 0.0), unit),
        ([0.0, 0.01], 1e-9, on(0.0, 0.01, 2e-5), unit),
        ([0.0, 0.01], 1e-9, on(0.0, 0.01, 2e-5), [0.0, 0.01]),
        ([0.0, 0.01], 1e-4, on(0.0, 0.01, 2e-5), [0.0, 0.01]),
        ([0.0, 0.01], 1e-9, on(0.0, 0.01, 0.0), [0.0, 0.01]),
        ([0.0, 0.01], 1e-9, on(0.0, 0.01, 0.0), [0.0, 0.02]),
        ([-0.01, 0.02], 1e-9, on(0.0, 0.01, 0.0), [0.0, 0.01]),
        ([-0.01, 0.02], 1e-9, on(0.0, 0.01, 0.0), [0.01, 0.02]),
    ] {
        let decoded = charted_triangle(chart, error, pcurve, knots);
        let _ = std::fmt::Write::write_fmt(
            &mut out,
            format_args!(
                "\n== {chart:?} {error} {pcurve:?} {knots:?}\n{:?}\n{:?}\n{:?}\n",
                decoded.geometry.procedural_curves,
                decoded
                    .geometry
                    .coedges
                    .iter()
                    .map(|c| &c.pcurves)
                    .collect::<Vec<_>>(),
                decoded
                    .losses
                    .iter()
                    .map(|l| &l.message)
                    .collect::<Vec<_>>()
            ),
        );
    }
    panic!("{out}");
}
