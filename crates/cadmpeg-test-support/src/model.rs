// SPDX-License-Identifier: Apache-2.0
//! Records of a hand-built neutral model whose identities read
//! `test:model:KIND#KEY`, and carriers for such a model.

use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, EdgeId, IdentityError, PointId, VertexId};
use cadmpeg_ir::math::{Point3, Vector3};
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

/// The degree-one patch over `u_domain` and `[0, 1]` whose poles are the corners
/// of the square of side `side` at the origin of the plane `z = 0`.
///
/// # Panics
///
/// Panics if `u_domain` or `side` states no surface.
#[track_caller]
pub fn bilinear_surface(u_domain: [f64; 2], side: f64) -> NurbsSurface {
    let [from, to] = u_domain;
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![from, from, to, to], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, side, 0.0)],
                vec![Point3::new(side, 0.0, 0.0), Point3::new(side, side, 0.0)],
            ],
            None,
        ),
        false,
    )
    .expect("a bilinear patch")
}

/// [`bilinear_surface`] of side one over the unit square.
#[must_use]
pub fn unit_square_surface() -> NurbsSurface {
    bilinear_surface([0.0, 1.0], 1.0)
}

/// The circle of radius 10 about `+z` whose parameter 0 lies at `(10, 0, 0)`.
///
/// # Panics
///
/// Panics if the circle is refused.
pub fn radius_ten_circle() -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
        )
        .expect("circle"),
    ))
}

/// The unit square `(0,0) (1,0) (1,1) (0,1)` as a degree-1 curve that
/// returns to its first pole at the end of its knot domain `[0, 4]`.
pub fn square_loop(periodic: bool) -> CurveGeometry {
    square_path(periodic, Point3::new(0.0, 0.0, 0.0))
}

/// The square path from `(0,0)` through `(1,0) (1,1) (0,1)` to `last` over
/// the knot domain `[0, 4]`.
///
/// # Panics
///
/// Panics if `last` is not finite.
pub fn square_path(periodic: bool, last: Point3) -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                last,
            ],
            None,
            periodic,
        )
        .expect("degree-1 path"),
    ))
}
