// SPDX-License-Identifier: Apache-2.0
//! Hand-built neutral curves and edges for tests of projection helpers. Each
//! `name` is the fragment of a `test:model:` identity.

use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, VertexId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
use cadmpeg_ir::CadIr;

fn point_id(name: &str) -> PointId {
    PointId::mint(format!("test:model:point#{name}")).expect("identity grammar")
}

fn vertex_id(name: &str) -> VertexId {
    VertexId::mint(format!("test:model:vertex#{name}")).expect("identity grammar")
}

pub(crate) fn x_axis_line() -> SolvedCurveGeometry {
    cadmpeg_test_support::model::x_axis_line()
}

pub(crate) fn add_curve(ir: &mut CadIr, id: &CurveId, geometry: SolvedCurveGeometry) {
    ir.geometry
        .curves
        .push(Curve::new(id.clone(), CurveGeometry::Solved(geometry)));
}

pub(crate) fn add_point(ir: &mut CadIr, name: &str, position: Point3) {
    ir.geometry.points.push(Point::new(
        point_id(name),
        FinitePoint3::new(position).expect("a finite position is a point"),
        None,
    ));
}

pub(crate) fn add_vertex(ir: &mut CadIr, name: &str, point: &str) {
    ir.geometry
        .vertices
        .push(Vertex::new(vertex_id(name), point_id(point)));
}

pub(crate) fn add_edge(
    ir: &mut CadIr,
    name: &str,
    curve: &CurveId,
    range: [f64; 2],
    ends: [&str; 2],
) {
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(vertex_id(ends[0]), vertex_id(ends[1]))),
        ..Edge::new(
            EdgeId::mint(format!("test:model:edge#{name}")).expect("identity grammar"),
            EdgeCarrier::new(Some(curve.clone()), Some(range)).unwrap(),
        )
    });
}
