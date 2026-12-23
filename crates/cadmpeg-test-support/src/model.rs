// SPDX-License-Identifier: Apache-2.0
//! Records of a hand-built neutral model whose identities read
//! `test:model:KIND#KEY`.

use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, EdgeId, IdentityError, PointId, VertexId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::CadIr;

/// The identity of the record of `kind` named `key`, built by `mint`.
///
/// # Panics
///
/// Panics if `key` breaks the identity grammar.
#[track_caller]
pub fn id<T>(mint: fn(String) -> Result<T, IdentityError>, kind: &str, key: &str) -> T {
    mint(format!("test:model:{kind}#{key}")).expect("identity grammar")
}

/// Appends the vertex `key` and its point at `position`.
///
/// # Panics
///
/// Panics if `position` is not finite.
#[track_caller]
pub fn push_vertex(ir: &mut CadIr, key: &str, position: Point3) {
    ir.geometry.points.push(Point::new(
        id(PointId::mint, "point", key),
        FinitePoint3::new(position).expect("a finite position"),
        None,
    ));
    ir.geometry.vertices.push(Vertex {
        id: id(VertexId::mint, "vertex", key),
        point: id(PointId::mint, "point", key),
        tolerance: None,
    });
}

/// Appends the curve `key` and the edge `key` that bounds it to `range`, from
/// the vertex `ends[0]` to the vertex `ends[1]`. An edge given `None` states no
/// range.
///
/// # Panics
///
/// Panics if `range` does not bound the curve.
#[track_caller]
pub fn push_edge(
    ir: &mut CadIr,
    key: &str,
    curve: SolvedCurveGeometry,
    range: impl Into<Option<[f64; 2]>>,
    ends: [&str; 2],
) {
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: id(CurveId::mint, "curve", key),
        geometry: CurveGeometry::Solved(curve),
        source_object: None,
    });
    ir.geometry.edges.push(Edge {
        id: id(EdgeId::mint, "edge", key),
        carrier: EdgeCarrier::new(Some(id(CurveId::mint, "curve", key)), range.into())
            .expect("a bounded edge"),
        ends: Some(EdgeEnds::new(
            id(VertexId::mint, "vertex", ends[0]),
            id(VertexId::mint, "vertex", ends[1]),
        )),
        tolerance: None,
    });
}
