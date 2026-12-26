// SPDX-License-Identifier: Apache-2.0
//! Records of a hand-built neutral model whose identities read
//! `test:model:KIND#KEY`, and carriers for such a model.

use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, EllipseCurve, LineCurve, PlaneSurface,
    SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{CurveId, EdgeId, IdentityError, PointId, VertexId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
use cadmpeg_ir::transform::Transform;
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

/// Plane at `origin` with normal `+Z` and reference direction `+X`.
///
/// # Panics
///
/// Panics if `origin` is not finite.
#[track_caller]
#[must_use]
pub fn xy_plane_at(origin: Point3) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            origin,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid plane fixture"),
    )
}

/// Plane at the origin with normal `+Z` and reference direction `+X`.
#[track_caller]
#[must_use]
pub fn xy_plane() -> SolvedSurfaceGeometry {
    xy_plane_at(Point3::new(0.0, 0.0, 0.0))
}

/// Cylinder at `origin` with axis `+Z`, reference direction `+X`, and `radius`.
///
/// # Panics
///
/// Panics if `origin` or `radius` states no cylinder.
#[track_caller]
#[must_use]
pub fn z_cylinder_at(origin: Point3, radius: f64) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            origin,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("valid cylinder fixture"),
    )
}

/// Cylinder at the origin with axis `+Z`, reference direction `+X`, and `radius`.
#[track_caller]
#[must_use]
pub fn z_cylinder(radius: f64) -> SolvedSurfaceGeometry {
    z_cylinder_at(Point3::new(0.0, 0.0, 0.0), radius)
}

/// Sphere at the origin with axis `+Z`, reference direction `+X`, and `radius`.
///
/// # Panics
///
/// Panics if `radius` states no sphere.
#[track_caller]
#[must_use]
pub fn z_sphere(radius: f64) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("valid sphere fixture"),
    )
}

/// Torus at the origin with axis `+Z`, reference direction `+X`, and radii.
///
/// # Panics
///
/// Panics if the radii state no torus.
#[track_caller]
#[must_use]
pub fn z_torus(major: f64, minor: f64) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            major,
            minor,
        )
        .expect("valid torus fixture"),
    )
}

/// Cone at the origin with axis `+Z`, reference direction `+X`, `radius`,
/// `ratio`, and `half_angle`.
///
/// # Panics
///
/// Panics if the parameters state no cone.
#[track_caller]
#[must_use]
pub fn z_cone(radius: f64, ratio: f64, half_angle: f64) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
            ratio,
            half_angle,
        )
        .expect("valid cone fixture"),
    )
}

/// Line along `+X` through the origin.
///
/// # Panics
///
/// Panics if the line cannot be constructed.
#[track_caller]
#[must_use]
pub fn x_axis_line() -> SolvedCurveGeometry {
    SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
            .expect("valid line fixture"),
    )
}

/// Circle at `origin` with normal `+Z`, reference direction `+X`, and `radius`.
///
/// # Panics
///
/// Panics if `origin` or `radius` states no circle.
#[track_caller]
#[must_use]
pub fn xy_circle_at(origin: Point3, radius: f64) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            origin,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("valid circle fixture"),
    )
}

/// Circle at the origin with normal `+Z`, reference direction `+X`, and `radius`.
#[track_caller]
#[must_use]
pub fn xy_circle(radius: f64) -> SolvedCurveGeometry {
    xy_circle_at(Point3::new(0.0, 0.0, 0.0), radius)
}

/// Ellipse at `origin` with normal `+Z`, major axis `+X`, and semi-axes.
///
/// # Panics
///
/// Panics if the parameters state no ellipse.
#[track_caller]
#[must_use]
pub fn xy_ellipse(origin: Point3, major: f64, minor: f64) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Ellipse(
        EllipseCurve::try_new(
            origin,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            major,
            minor,
        )
        .expect("valid ellipse fixture"),
    )
}

/// Pure translation by `(x, y, z)`.
///
/// # Panics
///
/// Panics if any coordinate is not finite.
#[track_caller]
#[must_use]
pub fn translate(x: f64, y: f64, z: f64) -> Transform {
    Transform::affine([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]])
        .expect("finite translation")
}

/// Quarter-turn rotation about `+Z` followed by translation `(x, y, z)`.
///
/// # Panics
///
/// Panics if any coordinate is not finite.
#[track_caller]
#[must_use]
pub fn quarter_turn_z(x: f64, y: f64, z: f64) -> Transform {
    Transform::affine([[0.0, -1.0, 0.0, x], [1.0, 0.0, 0.0, y], [0.0, 0.0, 1.0, z]])
        .expect("finite quarter turn")
}

/// Diagonal scale by `(x, y, z)`.
///
/// # Panics
///
/// Panics if any factor is not finite.
#[track_caller]
#[must_use]
pub fn scale_xyz(x: f64, y: f64, z: f64) -> Transform {
    Transform::affine([[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0]])
        .expect("finite scale")
}
