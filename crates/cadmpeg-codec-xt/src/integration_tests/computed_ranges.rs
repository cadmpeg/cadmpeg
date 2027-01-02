// SPDX-License-Identifier: Apache-2.0
//! The exactness of a range that a transmit file states, and of one that the
//! decoder takes from the curve.

use std::f64::consts::TAU;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::scalar::{DirectedParameterRange, FiniteVector};
use cadmpeg_ir::Exactness;
use cadmpeg_parasolid::test_support::{transmit::transmit_prefix, xt_nodes::XtNodes};

use super::decode;
use crate::loss::XtLossCode;
use crate::test_support::transmit_file;

type Range = (Option<[f64; 2]>, Option<Exactness>);

fn decoded(nodes: &XtNodes) -> DecodeResult {
    let mut stream = transmit_prefix(b": TRANSMIT FILE", b"SCH_3201255_32001_13006");
    stream.extend(nodes.stream_body());
    decode(&transmit_file("binary", "\n", &stream)).unwrap()
}

fn exactness(decoded: &DecodeResult, id: &str, field: &str) -> Option<Exactness> {
    let annotations = &decoded.source_fidelity().annotations;
    let note = annotations.exactness().get(id)?;
    note.fields()
        .iter()
        .find(|(name, _)| name.as_str() == field)
        .map(|(_, exactness)| *exactness)
}

fn edge_range(decoded: &DecodeResult, name: &str) -> Range {
    let edges = &decoded.ir().geometry.edges;
    let edge = edges
        .iter()
        .find(|edge| edge.id.as_str().ends_with(name))
        .unwrap_or_else(|| panic!("edge {name}: {:?}", decoded.report().losses));
    (
        edge.param_range().map(FiniteVector::get),
        exactness(decoded, edge.id.as_str(), "carrier.param_range"),
    )
}

fn use_range(decoded: &DecodeResult, name: &str) -> Range {
    let coedges = &decoded.ir().geometry.coedges;
    let coedge = coedges
        .iter()
        .find(|coedge| coedge.id.as_str().ends_with(name))
        .unwrap_or_else(|| panic!("coedge {name}: {:?}", decoded.report().losses));
    let [used] = coedge.pcurves.as_slice() else {
        panic!("a pcurve on {name}: {:?}", decoded.report().losses);
    };
    (
        used.parameter_range.map(DirectedParameterRange::endpoints),
        exactness(decoded, coedge.id.as_str(), "pcurves.0.parameter_range"),
    )
}

/// The range of a wire EDGE that is one whole circle.
fn wire_ring(trimmed: bool) -> Range {
    let start = [0.01, 0.0, 0.0];
    let mut nodes = XtNodes::new();
    nodes
        .body(2, 2, 3, 1)
        .shell(3, 2, 1, 1)
        .byte_at(17, 6)
        .edge(6, 7, if trimmed { 15 } else { 14 })
        .fin(7, 1, 1, 1, 1, 8, 6, true)
        .fin(8, 1, 1, 1, 1, 7, 6, false)
        .circle(14, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 0.01)
        .trimmed_curve(15, 14, [start; 2], [0.0, TAU]);
    edge_range(&decoded(&nodes), "#6")
}

#[test]
fn a_wire_ring_range_is_derived_unless_a_trim_states_it() {
    assert_eq!(wire_ring(true), (Some([0.0, TAU]), None));
    assert_eq!(
        wire_ring(false),
        (Some([0.0, TAU]), Some(Exactness::Derived))
    );
}

/// The nodes of one planar triangle. FIN `base` runs along its first side, and
/// `side` pushes the EDGE and the curve of that side.
struct Triangle {
    base: u16,
    corners: [[f64; 2]; 3],
    side: fn(&mut XtNodes, u16),
}

const ORIGIN: [f64; 2] = [0.0, 0.0];
const RIGHT: [f64; 2] = [1.0, 0.0];
const TOP: [f64; 2] = [0.0, 1.0];

fn sheet(triangles: &[Triangle]) -> DecodeResult {
    let lift = |[x, y]: [f64; 2]| [x, y, 0.0];
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, triangles[0].base + 9)
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    for (index, triangle) in triangles.iter().enumerate() {
        let base = triangle.base;
        let face = |at: usize| triangles.get(at).map_or(1, |other| other.base + 9);
        let around = (face(index + 1), index.checked_sub(1).map_or(1, face));
        nodes
            .face(base + 9, 901, base + 8, 100, true, around, 1)
            .loop_(base + 8, base, base + 9, 1);
        // The vertex of a FIN is where it ends.
        for (at, (next, previous)) in (0..).zip([(1, 2), (2, 0), (0, 1)]) {
            let end = triangle.corners[(usize::from(at) + 1) % 3];
            let edge = base + 20 + at;
            nodes.fin(
                base + at,
                base + 8,
                base + next,
                base + previous,
                base + 30 + at,
                1,
                edge,
                true,
            );
            if at == 0 {
                (triangle.side)(&mut nodes, base);
            } else {
                let start = triangle.corners[usize::from(at)];
                let run = [end[0] - start[0], end[1] - start[1]];
                let length = run[0].hypot(run[1]);
                nodes.edge(edge, base + at, base + 50 + at).line(
                    base + 50 + at,
                    lift(start),
                    lift(run.map(|component| component / length)),
                );
            }
            nodes
                .vertex(base + 30 + at, base + at, base + 40 + at)
                .point(base + 40 + at, lift(end));
        }
    }
    decoded(&nodes)
}

/// The range of an EDGE from the origin to the right on a B-curve.
fn spline_side(side: fn(&mut XtNodes, u16)) -> Range {
    edge_range(&triangle(side), "#220")
}

const FORWARD: [[f64; 3]; 2] = [[0.0; 3], [1.0, 0.0, 0.0]];
const BACKWARD: [[f64; 3]; 2] = [[1.0, 0.0, 0.0], [0.0; 3]];

/// An EDGE without a trim states no range, whichever way it runs on its curve.
#[test]
fn a_range_from_the_domain_of_a_curve_is_derived_unless_a_trim_states_it() {
    let derived = (Some([0.0, 1.0]), Some(Exactness::Derived));
    let along = spline_side(|nodes, fin| {
        nodes.edge(220, fin, 70);
        spline(nodes, FORWARD);
    });
    assert_eq!(along, derived);
    let against = spline_side(|nodes, fin| {
        nodes.edge(220, fin, 70);
        spline(nodes, BACKWARD);
    });
    assert_eq!(against, derived);
    let trimmed = spline_side(|nodes, fin| {
        nodes.edge(220, fin, 75);
        spline(nodes, BACKWARD);
        nodes.trimmed_curve(75, 70, BACKWARD, [0.0, 1.0]);
    });
    assert_eq!(trimmed, (Some([0.0, 1.0]), None));
}

fn charged(decoded: &DecodeResult, code: XtLossCode) -> bool {
    let losses = &decoded.report().losses;
    losses.iter().any(|loss| loss.code == code.kind())
}

/// A triangle whose first EDGE runs from the origin to the right.
fn triangle(side: fn(&mut XtNodes, u16)) -> DecodeResult {
    sheet(&[Triangle {
        base: 200,
        corners: [ORIGIN, RIGHT, TOP],
        side,
    }])
}

/// A tolerance that equals the distance that it covers is rounded apart from
/// the coordinates, here in the 15th digit.
#[test]
fn a_trim_within_the_rounding_of_its_edge_tolerance_keeps_its_range() {
    let covered = triangle(|nodes, fin| {
        let poles = [[0.0, 0.0, 3.000_000_000_000_01e-5], [1.0, 0.0, 0.0]];
        nodes.edge_within(220, fin, 75, 3.0e-5);
        spline(nodes, poles);
        nodes.trimmed_curve(75, 70, poles, [0.0, 1.0]);
    });
    assert_eq!(edge_range(&covered, "#220"), (Some([0.0, 1.0]), None));
    assert!(!charged(&covered, XtLossCode::TopologyEdgeIntervalDropped));

    let missed = triangle(|nodes, fin| {
        let poles = [[0.0, 0.0, 3.000_001e-5], [1.0, 0.0, 0.0]];
        nodes.edge_within(220, fin, 75, 3.0e-5);
        spline(nodes, poles);
        nodes.trimmed_curve(75, 70, poles, [0.0, 1.0]);
    });
    assert_eq!(edge_range(&missed, "#220"), (None, None));
    assert!(charged(&missed, XtLossCode::TopologyEdgeIntervalDropped));
}

/// The trim ends at a corner of the curve that is no vertex. The curve passes
/// the start vertex twice within the allowance, so the vertices give no range.
/// The ends of the whole curve meet them.
#[test]
fn an_edge_whose_trim_misses_takes_the_whole_curve_that_meets_its_vertices() {
    let decoded = triangle(|nodes, fin| {
        let poles = [
            [0.0, 0.0, 2.0e-6],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, -2.0e-6],
            [1.0, 0.0, 0.0],
        ];
        nodes
            .edge(220, fin, 75)
            .nurbs_curve(70, 71, 1, &poles, &[0.0, 1.0, 2.0, 3.0], &[2, 1, 1, 2])
            .trimmed_curve(75, 70, [poles[0], poles[1]], [0.0, 1.0]);
    });
    assert_eq!(
        edge_range(&decoded, "#220"),
        (Some([0.0, 3.0]), Some(Exactness::Derived))
    );
    assert!(charged(
        &decoded,
        XtLossCode::TopologyEdgeIntervalReanchored
    ));
    assert!(!charged(&decoded, XtLossCode::TopologyEdgeIntervalDropped));
}

fn spline(nodes: &mut XtNodes, poles: [[f64; 3]; 2]) {
    nodes.nurbs_curve(70, 71, 1, &poles, &[0.0, 1.0], &[2, 2]);
}

/// Two FINs on one straight parameter-space curve over the knot domain [0, 1],
/// which is 500 mm long. A trim of the first extends it by 0.5 mm. The second
/// states no trim and keeps the stored domain.
#[test]
fn a_use_of_the_stored_domain_of_an_extended_pcurve_is_derived() {
    const TOLERANCE: f64 = 2.0e-3;
    let decoded = sheet(&[
        Triangle {
            base: 200,
            corners: [ORIGIN, [0.5005, 0.0], TOP],
            side: |nodes, fin| {
                nodes
                    .byte_at(18, 0)
                    .byte_at(19, 75)
                    .tolerant_edge(fin + 20, fin, TOLERANCE)
                    .planar_nurbs_curve(80, 81, 1, &[ORIGIN, [0.5, 0.0]], &[0.0, 1.0], &[2, 2])
                    .sp_curve(70, 100, 80)
                    .trimmed_curve(75, 70, [[0.0; 3], [0.5005, 0.0, 0.0]], [0.0, 1.001]);
            },
        },
        Triangle {
            base: 300,
            corners: [ORIGIN, [0.5, 0.0], TOP],
            side: |nodes, fin| {
                nodes
                    .byte_at(18, 0)
                    .byte_at(19, 70)
                    .tolerant_edge(fin + 20, fin, TOLERANCE);
            },
        },
    ]);
    assert_eq!(use_range(&decoded, "#200"), (Some([0.0, 1.001]), None));
    assert_eq!(
        use_range(&decoded, "#300"),
        (Some([0.0, 1.0]), Some(Exactness::Derived))
    );
}
