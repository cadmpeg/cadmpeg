// SPDX-License-Identifier: Apache-2.0
//! Hand-built neutral curves and edges for tests of projection helpers. Each
//! `name` is the fragment of a `test:model:` identity.

use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, VertexId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::CadIr;

fn point_id(name: &str) -> PointId {
    PointId::mint(format!("test:model:point#{name}")).expect("identity grammar")
}

fn vertex_id(name: &str) -> VertexId {
    VertexId::mint(format!("test:model:vertex#{name}")).expect("identity grammar")
}

/// The line through the origin along x.
pub(crate) fn x_axis_line() -> SolvedCurveGeometry {
    SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    )
}

pub(crate) fn add_curve(ir: &mut CadIr, id: &CurveId, geometry: SolvedCurveGeometry) {
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: id.clone(),
        geometry: CurveGeometry::Solved(geometry),
        source_object: None,
    });
}

pub(crate) fn add_point(ir: &mut CadIr, name: &str, position: Point3) {
    ir.geometry.points.push(Point::new(
        point_id(name),
        FinitePoint3::new(position).expect("a finite position is a point"),
        None,
    ));
}

/// Adds the vertex `name` at the point `point`.
pub(crate) fn add_vertex(ir: &mut CadIr, name: &str, point: &str) {
    ir.geometry.vertices.push(Vertex {
        id: vertex_id(name),
        point: point_id(point),
        tolerance: None,
    });
}

/// Adds the edge `name` over `range` of `curve`, from vertex `ends[0]` to vertex
/// `ends[1]`.
pub(crate) fn add_edge(
    ir: &mut CadIr,
    name: &str,
    curve: &CurveId,
    range: [f64; 2],
    ends: [&str; 2],
) {
    ir.geometry.edges.push(Edge {
        id: EdgeId::mint(format!("test:model:edge#{name}")).expect("identity grammar"),
        carrier: EdgeCarrier::new(Some(curve.clone()), Some(range)).unwrap(),
        ends: Some(EdgeEnds::new(vertex_id(ends[0]), vertex_id(ends[1]))),
        tolerance: None,
    });
}
