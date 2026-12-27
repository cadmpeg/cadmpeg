// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the edges that XT states in another form.

use std::borrow::Cow;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::DegenerateCurve;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, VertexId};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{EdgeCarrier, LoopBoundary, LoopRing};

use super::{exact_edge_pcurve_uses, without_point_edges};

fn cube() -> CadIr {
    cadmpeg_ir::examples::unit_cube().expect("the example cube")
}

/// Adds an edge on a degenerate curve from `start` to `end` to the first loop,
/// after its coedge at `after`.
fn add_degenerate_edge(ir: &mut CadIr, after: usize, start: &VertexId, end: &VertexId) {
    let curve = CurveId::mint("test:model:curve#pole").expect("identity grammar");
    let point = DegenerateCurve::new(ir.geometry.points[0].position());
    ir.geometry.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(point)),
    ));
    let mut edge = ir.geometry.edges[0].clone();
    edge.id = EdgeId::mint("test:model:edge#pole").expect("identity grammar");
    edge.carrier = EdgeCarrier::Curve(curve);
    let ends = edge.ends.as_mut().expect("the edge has vertices");
    ends.start = start.clone();
    ends.end = end.clone();
    let mut coedge = ir.geometry.coedges[0].clone();
    coedge.id = CoedgeId::mint("test:model:coedge#pole").expect("identity grammar");
    coedge.owner_loop = ir.geometry.loops[0].id.clone();
    coedge.edge = edge.id.clone();
    coedge.radial_next = coedge.id.clone();
    let loop_ = &mut ir.geometry.loops[0];
    let mut ring = loop_.coedges().to_vec();
    ring.insert(after + 1, coedge.id.clone());
    loop_.boundary = LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).expect("a ring"));
    ir.geometry.edges.push(edge);
    ir.geometry.coedges.push(coedge);
}

#[test]
fn an_edge_that_is_one_point_leaves_its_loop() {
    let source = cube();
    let vertex = source.geometry.vertices[0].id.clone();
    for after in 0..source.geometry.loops[0].coedges().len() {
        let mut ir = source.clone();
        add_degenerate_edge(&mut ir, after, &vertex, &vertex);
        let (written, points) = without_point_edges(Cow::Owned(ir));
        assert_eq!(points, ["test:model:edge#pole"]);
        assert_eq!(written.geometry.loops, source.geometry.loops);
        assert_eq!(written.geometry.edges, source.geometry.edges);
        assert_eq!(written.geometry.coedges, source.geometry.coedges);
        assert_eq!(written.geometry.curves, source.geometry.curves);
    }
}

#[test]
fn a_degenerate_curve_that_no_edge_uses_stays() {
    let mut ir = cube();
    let vertex = ir.geometry.vertices[0].id.clone();
    add_degenerate_edge(&mut ir, 0, &vertex, &vertex);
    let mut unused = ir.geometry.curves.last().expect("the pole curve").clone();
    unused.id = CurveId::mint("test:model:curve#unused").expect("identity grammar");
    let mut expected = cube().geometry.curves;
    expected.push(unused.clone());
    ir.geometry.curves.push(unused);
    let (written, _) = without_point_edges(Cow::Owned(ir));
    assert_eq!(written.geometry.curves, expected);
}

#[test]
fn a_degenerate_curve_that_another_edge_uses_stays() {
    let mut ir = cube();
    let [start, end] = [0, 1].map(|at: usize| ir.geometry.vertices[at].id.clone());
    add_degenerate_edge(&mut ir, 0, &start, &start);
    let mut long = ir.geometry.edges.last().expect("the pole edge").clone();
    long.id = EdgeId::mint("test:model:edge#long").expect("identity grammar");
    long.ends.as_mut().expect("the edge has vertices").end = end;
    ir.geometry.edges.push(long);
    let curves = ir.geometry.curves.clone();
    let (written, points) = without_point_edges(Cow::Owned(ir));
    assert_eq!(points, ["test:model:edge#pole"]);
    assert_eq!(written.geometry.curves, curves);
}

#[test]
fn a_loop_of_one_point_becomes_a_vertex_loop() {
    let mut ir = cube();
    let curves = ir.geometry.curves.clone();
    let vertex = ir.geometry.vertices[0].id.clone();
    add_degenerate_edge(&mut ir, 0, &vertex, &vertex);
    let pole = CoedgeId::mint("test:model:coedge#pole").expect("identity grammar");
    ir.geometry.loops[0].boundary = LoopBoundary::Ring(LoopRing::single(pole));
    let (written, points) = without_point_edges(Cow::Owned(ir));
    assert_eq!(points.len(), 1);
    assert_eq!(written.geometry.curves, curves);
    assert_eq!(
        written.geometry.loops[0].boundary,
        LoopBoundary::Vertex {
            vertex,
            pcurves: Vec::new()
        }
    );
}

#[test]
fn a_degenerate_edge_between_two_vertices_stays() {
    let mut ir = cube();
    let [start, end] = [0, 1].map(|at: usize| ir.geometry.vertices[at].id.clone());
    add_degenerate_edge(&mut ir, 0, &start, &end);
    let (written, points) = without_point_edges(Cow::Borrowed(&ir));
    assert!(points.is_empty());
    assert_eq!(written.geometry, ir.geometry);
}

#[test]
fn only_an_edge_with_a_curve_and_without_a_tolerance_is_exact() {
    let ir =
        crate::test_support::pcurve::offset_line_pcurve_cube(0.0).expect("a cube with one pcurve");
    let coedge = &ir.geometry.coedges[0];
    assert_eq!(
        exact_edge_pcurve_uses(&ir).into_iter().collect::<Vec<_>>(),
        [&coedge.id]
    );
    let of_edge = |change: fn(&mut cadmpeg_ir::topology::Edge)| {
        let mut ir = ir.clone();
        let edge = ir
            .geometry
            .edges
            .iter_mut()
            .find(|row| row.id == coedge.edge);
        change(edge.expect("the edge of the coedge"));
        ir
    };
    for ir in [
        of_edge(|edge| edge.tolerance = PositiveLength::new(0.01)),
        of_edge(|edge| edge.carrier = EdgeCarrier::Free),
    ] {
        assert!(exact_edge_pcurve_uses(&ir).is_empty());
    }
}
