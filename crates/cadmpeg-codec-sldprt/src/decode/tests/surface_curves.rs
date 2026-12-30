// SPDX-License-Identifier: Apache-2.0
//! Edges on `SP_CURVE` records and tolerant edges that read a FIN curve.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::CadIr;
use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;

use crate::loss::SldprtLossCode;
use crate::test_support::container::sldprt_with_body;
use crate::SldprtCodec;

fn triangle_on_sp_curve_trimmed(
    edge_41: impl FnOnce(&mut XtNodes),
    fin_31_curve: Option<u8>,
    poles: &[[f64; 2]],
    trim: [f64; 2],
) -> Vec<u8> {
    triangle_on_surface(
        |nodes| {
            nodes.plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        },
        edge_41,
        fin_31_curve,
        poles,
        trim,
    )
}

/// The triangle on the surface 100 that `surface` states. Its parameter-space
/// curve is one span on `poles`, which lie evenly on
/// a line.
fn triangle_on_surface(
    surface: impl FnOnce(&mut XtNodes),
    edge_41: impl FnOnce(&mut XtNodes),
    fin_31_curve: Option<u8>,
    poles: &[[f64; 2]],
    trim: [f64; 2],
) -> Vec<u8> {
    let [from, to] = [poles[0], poles[poles.len() - 1]];
    let order = u16::try_from(poles.len()).unwrap();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1)
        .fin(30, 20, 31, 32, 50, 1, 40, true)
        .fin(31, 20, 32, 30, 51, 1, 41, true);
    if let Some(curve) = fin_31_curve {
        nodes.byte_at(18, 0).byte_at(19, curve);
    }
    nodes.fin(32, 20, 30, 31, 52, 1, 42, true).edge(40, 30, 76);
    edge_41(&mut nodes);
    surface(&mut nodes);
    nodes
        .edge(42, 32, 77)
        .vertex(50, 30, 60)
        .vertex(51, 31, 61)
        .vertex(52, 32, 62)
        .point(60, [0.0, 0.0, 0.0])
        .point(61, [1.0, 0.0, 0.0])
        .point(62, [0.0, 1.0, 0.0])
        .line(76, [0.0, 1.0, 0.0], [0.0, -1.0, 0.0])
        .line(77, [1.0, 0.0, 0.0], [-s, s, 0.0])
        .planar_nurbs_curve(80, 81, order - 1, poles, &[0.0, 1.0], &[order, order])
        .sp_curve(70, 100, 80)
        .sense(trim[0] < trim[1])
        .trimmed_curve(
            75,
            70,
            trim.map(|t| {
                [
                    from[0] + t * (to[0] - from[0]),
                    from[1] + t * (to[1] - from[1]),
                    0.0,
                ]
            }),
            trim,
        );
    nodes.stream_body()
}

fn triangle_on_sp_curve(
    edge_41: impl FnOnce(&mut XtNodes),
    fin_31_curve: Option<u8>,
    from: [f64; 2],
    to: [f64; 2],
) -> Vec<u8> {
    triangle_on_sp_curve_trimmed(edge_41, fin_31_curve, &[from, to], [0.0, 1.0])
}

fn decode_edge_41(body: &[u8]) -> (CadIr, cadmpeg_ir::topology::Edge) {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(body)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir().clone();
    let edge = ir
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id.as_str().ends_with("edge#41"))
        .unwrap_or_else(|| panic!("edge 41: {:?}", decoded.report().losses))
        .clone();
    (ir, edge)
}

fn procedural(ir: &CadIr, edge: &cadmpeg_ir::topology::Edge) -> bool {
    ir.geometry.curves.iter().any(|curve| {
        edge.curve() == Some(&curve.id)
            && matches!(curve.geometry, CurveGeometry::Procedural { .. })
    })
}

#[test]
fn an_edge_on_a_bare_sp_curve_runs_from_the_domain_low_end() {
    let on_sp_curve = |nodes: &mut XtNodes| {
        nodes.edge(41, 31, 70);
    };
    let (ir, edge) = decode_edge_41(&triangle_on_sp_curve(
        on_sp_curve,
        None,
        [0.0, 0.0],
        [1.0, 0.0],
    ));
    assert!(procedural(&ir, &edge));
    assert!(edge
        .ends
        .as_ref()
        .unwrap()
        .start
        .as_str()
        .ends_with("vertex#50"));
    let (_, edge) = decode_edge_41(&triangle_on_sp_curve(
        on_sp_curve,
        None,
        [1.0, 0.0],
        [0.0, 0.0],
    ));
    assert!(edge
        .ends
        .as_ref()
        .unwrap()
        .start
        .as_str()
        .ends_with("vertex#51"));
    assert!(edge
        .ends
        .as_ref()
        .unwrap()
        .end
        .as_str()
        .ends_with("vertex#50"));
}

#[test]
fn a_tolerant_edge_takes_its_fin_curve_and_its_tolerance_in_millimetres() {
    let (ir, edge) = decode_edge_41(&triangle_on_sp_curve(
        |nodes| {
            nodes.tolerant_edge(41, 31, 2.0e-6);
        },
        Some(75),
        [0.0, 0.0],
        [1.0, 0.0],
    ));
    assert!(procedural(&ir, &edge));
    let tolerance = edge.tolerance.expect("a tolerant edge").get();
    assert!((tolerance - 2.0e-3).abs() < 1e-15, "{tolerance}");
}

#[test]
fn a_tolerant_edge_whose_fins_name_no_curve_has_no_curve() {
    let (_, edge) = decode_edge_41(&triangle_on_sp_curve(
        |nodes| {
            nodes.tolerant_edge(41, 31, 2.0e-6);
        },
        None,
        [0.0, 0.0],
        [1.0, 0.0],
    ));
    assert_eq!(edge.curve(), None);
}

#[test]
fn a_fin_trim_states_its_use_from_parm_1_to_parm_2() {
    let use_range = |from: [f64; 2], to: [f64; 2], trim: [f64; 2]| {
        let (ir, _) = decode_edge_41(&triangle_on_sp_curve_trimmed(
            |nodes| {
                nodes.tolerant_edge(41, 31, 2.0e-6);
            },
            Some(75),
            &[from, to],
            trim,
        ));
        let coedge = ir
            .geometry
            .coedges
            .iter()
            .find(|coedge| coedge.id.as_str().ends_with("coedge#31"))
            .expect("coedge 31");
        coedge.pcurves[0]
            .parameter_range
            .expect("a stated use range")
            .endpoints()
    };
    assert_eq!(use_range([0.0, 0.0], [1.0, 0.0], [0.0, 1.0]), [0.0, 1.0]);
    assert_eq!(use_range([1.0, 0.0], [0.0, 0.0], [1.0, 0.0]), [1.0, 0.0]);
}

/// The trim runs along the line that a curve of degree 1 goes on as.
#[test]
fn a_trim_past_a_curve_that_does_not_go_on_as_a_line_is_reported() {
    let line: &[[f64; 2]] = &[[-1.0, 0.0], [0.0, 0.0]];
    let raised: &[[f64; 2]] = &[[-1.0, 0.0], [-0.5, 0.0], [0.0, 0.0]];
    for (poles, charged) in [(line, false), (raised, true)] {
        let body = triangle_on_sp_curve_trimmed(
            |nodes| {
                nodes.tolerant_edge(41, 31, 2.0e-6);
            },
            Some(75),
            poles,
            [1.0, 2.0],
        );
        let decoded = SldprtCodec
            .decode(
                &mut Cursor::new(sldprt_with_body(&body)),
                &DecodeOptions::default(),
            )
            .unwrap();
        let dropped = SldprtLossCode::TopologyPcurveIntervalDropped.kind();
        let losses = &decoded.report().losses;
        assert_eq!(losses.iter().any(|loss| loss.code == dropped), charged);
    }
}

#[test]
fn an_edge_on_a_linear_sweep_has_a_solved_curve() {
    /// The section of the sweep, as record 210.
    type Section = fn(&mut XtNodes);
    let line: Section = |nodes| {
        nodes.line(210, [0.0, 0.0, -0.25], [1.0, 0.0, 0.0]);
    };
    let spline: Section = |nodes| {
        nodes.nurbs_curve(
            210,
            220,
            1,
            &[[0.0, 0.0, -0.25], [0.5, 0.5, -0.25], [1.0, 0.0, -0.25]],
            &[0.0, 0.5, 1.0],
            &[2, 1, 2],
        );
    };
    let circle: Section = |nodes| {
        nodes.circle(
            210,
            [0.5, 0.0, -0.25],
            [0.0, 0.0, -1.0],
            [-1.0, 0.0, 0.0],
            0.5,
        );
    };
    let ellipse: Section = |nodes| {
        nodes.ellipse(
            210,
            [0.5, 0.0, -0.25],
            [0.0, 0.0, -1.0],
            [-1.0, 0.0, 0.0],
            0.5,
            0.25,
        );
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let half_turn = std::f64::consts::PI;
    for (section, end, height) in [
        (line, 1.0, 0.0),
        (spline, 1.0, 500.0),
        (circle, half_turn, 500.0),
        (ellipse, half_turn, 250.0),
    ] {
        let (ir, edge) = decode_edge_41(&triangle_on_surface(
            |nodes| {
                section(nodes);
                nodes.swept_surface(100, 210, [0.0, 0.0, 1.0]);
            },
            |nodes| {
                nodes.edge(41, 31, 70);
            },
            None,
            &[[0.0, 0.25], [end, 0.25]],
            [0.0, 1.0],
        ));
        let curve = ir
            .geometry
            .curves
            .iter()
            .find(|curve| Some(&curve.id) == edge.curve())
            .expect("a curve on edge 41");
        assert!(curve.geometry.solved().is_some());
        for (t, expected) in [
            (0.0, [0.0, 0.0, 0.0]),
            (0.5, [500.0, height, 0.0]),
            (1.0, [1000.0, 0.0, 0.0]),
        ] {
            let point = cadmpeg_ir::eval::decode::curve_point(&ctx, &curve.geometry, t)
                .expect("a point")
                .get();
            assert!(
                point.distance(expected.into()) <= 1.0e-5,
                "{height} {t}: {point:?}"
            );
        }
    }
}
