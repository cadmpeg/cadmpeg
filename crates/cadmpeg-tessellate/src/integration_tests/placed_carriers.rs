// SPDX-License-Identifier: Apache-2.0
//! Faces whose surface is an analytic carrier under a placement.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, SQRT_2};

use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, LineCurve, PlaneSurface, SphereSurface,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, PlacedSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point,
    Sense, Vertex,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::{area, FACETED_AREA_RATIO};
use crate::{Options, Tessellator};

fn id<T>(mint: fn(String) -> Result<T, cadmpeg_ir::ids::IdentityError>, key: &str) -> T {
    mint(format!("test:model:placed#{key}")).unwrap()
}

/// One edge of a test face, in model coordinates: its key, curve, range,
/// start and end vertex keys, the sense of its coedge, and its loop.
type Side = (
    &'static str,
    SolvedCurveGeometry,
    [f64; 2],
    [&'static str; 2],
    Sense,
    &'static str,
);

fn line(origin: Point3, direction: Vector3) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Line(LineCurve::try_new(origin, direction).unwrap())
}

fn circle(center: Point3, normal: Vector3, reference: Vector3, radius: f64) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Circle(CircleCurve::try_new(center, normal, reference, radius).unwrap())
}

/// `basis` under the affine map whose rows are `rows`.
fn placed(basis: SolvedSurfaceGeometry, rows: [[f64; 4]; 3]) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Transformed(
        PlacedSurface::try_new(Box::new(basis), Transform::affine(rows).unwrap()).unwrap(),
    )
}

/// A face on `surface` with `vertices` and `sides`, whose outer loop is
/// `outer` and inner loops `inner`.
fn face_on(
    surface: SolvedSurfaceGeometry,
    vertices: &[(&str, Point3)],
    sides: Vec<Side>,
    outer: &str,
    inner: &[&str],
) -> (CadIr, FaceId) {
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface {
        id: id(SurfaceId::mint, "surface"),
        source_object: None,
        geometry: SurfaceGeometry::Solved(surface),
    });
    for (key, position) in vertices {
        ir.geometry.points.push(Point::new(
            id(PointId::mint, key),
            cadmpeg_ir::units::FinitePoint3::new(*position).unwrap(),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: id(VertexId::mint, key),
            point: id(PointId::mint, key),
            tolerance: None,
        });
    }
    let mut rings: Vec<(&str, Vec<CoedgeId>)> = Vec::new();
    for (key, curve, range, [start, end], sense, owner) in sides {
        ir.geometry.curves.push(Curve {
            id: id(CurveId::mint, key),
            source_object: None,
            parameter_range: None,
            geometry: CurveGeometry::Solved(curve),
        });
        ir.geometry.edges.push(Edge {
            id: id(EdgeId::mint, key),
            carrier: EdgeCarrier::new(Some(id(CurveId::mint, key)), Some(range)).unwrap(),
            ends: Some(EdgeEnds::new(
                id(VertexId::mint, start),
                id(VertexId::mint, end),
            )),
            tolerance: None,
        });
        ir.geometry.coedges.push(Coedge {
            id: id(CoedgeId::mint, key),
            owner_loop: id(LoopId::mint, owner),
            edge: id(EdgeId::mint, key),
            radial_next: id(CoedgeId::mint, key),
            sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
        match rings.iter_mut().find(|(ring, _)| *ring == owner) {
            Some((_, coedges)) => coedges.push(id(CoedgeId::mint, key)),
            None => rings.push((owner, vec![id(CoedgeId::mint, key)])),
        }
    }
    for (owner, coedges) in rings {
        ir.geometry.loops.push(Loop {
            id: id(LoopId::mint, owner),
            face: id(FaceId::mint, "face"),
            boundary: LoopBoundary::Ring(LoopRing::new(coedges, Vec::new()).unwrap()),
        });
    }
    ir.geometry.faces.push(Face {
        non_boundary_wires: Vec::new(),
        id: id(FaceId::mint, "face"),
        shell: id(ShellId::mint, "shell"),
        surface: id(SurfaceId::mint, "surface"),
        sense: Sense::Forward,
        loops: FaceLoops::classified(
            id(LoopId::mint, outer),
            inner.iter().map(|key| id(LoopId::mint, key)).collect(),
        ),
        name: None,
        color: None,
        tolerance: None,
    });
    (ir, id(FaceId::mint, "face"))
}

/// The rectangle `x ∈ [0, 40]`, `y ∈ [0, 20]` at height `z = 20`, on `surface`.
fn top_of_box(surface: SolvedSurfaceGeometry) -> (CadIr, FaceId) {
    let at = |x, y| Point3::new(x, y, 20.0);
    let (x, y) = (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0));
    let vertices = [
        ("a", at(0.0, 0.0)),
        ("b", at(40.0, 0.0)),
        ("c", at(40.0, 20.0)),
        ("d", at(0.0, 20.0)),
    ];
    let sides = vec![
        (
            "front",
            line(at(0.0, 0.0), x),
            [0.0, 40.0],
            ["a", "b"],
            Sense::Forward,
            "outer",
        ),
        (
            "right",
            line(at(40.0, 0.0), y),
            [0.0, 20.0],
            ["b", "c"],
            Sense::Forward,
            "outer",
        ),
        (
            "back",
            line(at(0.0, 20.0), x),
            [0.0, 40.0],
            ["d", "c"],
            Sense::Reversed,
            "outer",
        ),
        (
            "left",
            line(at(0.0, 0.0), y),
            [0.0, 20.0],
            ["a", "d"],
            Sense::Reversed,
            "outer",
        ),
    ];
    face_on(surface, &vertices, sides, "outer", &[])
}

/// The plane `z = 0` about `(20, 10, 0)`.
fn ground() -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(20.0, 10.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    )
}

fn meshed(ir: &CadIr, face: &FaceId) -> crate::FaceMesh {
    Tessellator::new(ir, Options::default())
        .face(face)
        .unwrap_or_else(|refusal| panic!("{refusal:?}"))
}

fn meshed_area(ir: &CadIr, face: &FaceId) -> f64 {
    area(&meshed(ir, face))
}

fn assert_close(found: f64, expected: f64) {
    assert!(
        (found - expected).abs() <= FACETED_AREA_RATIO * expected,
        "area {found}, expected {expected}"
    );
}

/// The top face of a box on the plane `z = 0` moved by `(7, −3, 20)` bounds
/// the rectangle `40 × 20` at `z = 20` and meshes it there: every mesh
/// position lies in that rectangle.
#[test]
fn a_face_on_a_moved_plane_meshes_its_area_in_place() {
    let moved = placed(
        ground(),
        [
            [1.0, 0.0, 0.0, 7.0],
            [0.0, 1.0, 0.0, -3.0],
            [0.0, 0.0, 1.0, 20.0],
        ],
    );
    let (ir, face) = top_of_box(moved);
    let mesh = meshed(&ir, &face);
    assert_close(area(&mesh), 800.0);
    for position in &mesh.positions {
        let inside = (-1e-9..=40.0 + 1e-9).contains(&position.x)
            && (-1e-9..=20.0 + 1e-9).contains(&position.y)
            && (position.z - 20.0).abs() <= 1e-9;
        assert!(inside, "{position:?}");
    }
}

/// The unit cylinder about `z`, turned a quarter about `x` so that its axis
/// runs along `−y` and moved up by 3: its patch over `u ∈ [0, π/2]` and
/// `v ∈ [0, 1]`, at the model points `(cos u, −v, 3 + sin u)`, bounds the
/// area `r · π/2 · h = π/2`.
#[test]
fn a_face_on_a_turned_and_moved_cylinder_meshes_its_area() {
    let cylinder = placed(
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap(),
        ),
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 3.0],
        ],
    );
    let axis = Vector3::new(0.0, -1.0, 0.0);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let vertices = [
        ("low-start", Point3::new(1.0, 0.0, 3.0)),
        ("low-end", Point3::new(0.0, 0.0, 4.0)),
        ("high-end", Point3::new(0.0, -1.0, 4.0)),
        ("high-start", Point3::new(1.0, -1.0, 3.0)),
    ];
    let sides = vec![
        (
            "low",
            circle(Point3::new(0.0, 0.0, 3.0), axis, reference, 1.0),
            [0.0, FRAC_PI_2],
            ["low-start", "low-end"],
            Sense::Forward,
            "outer",
        ),
        (
            "end",
            line(Point3::new(0.0, 0.0, 4.0), axis),
            [0.0, 1.0],
            ["low-end", "high-end"],
            Sense::Forward,
            "outer",
        ),
        (
            "high",
            circle(Point3::new(0.0, -1.0, 3.0), axis, reference, 1.0),
            [0.0, FRAC_PI_2],
            ["high-start", "high-end"],
            Sense::Reversed,
            "outer",
        ),
        (
            "start",
            line(Point3::new(1.0, 0.0, 3.0), axis),
            [0.0, 1.0],
            ["low-start", "high-start"],
            Sense::Reversed,
            "outer",
        ),
    ];
    let (ir, face) = face_on(cylinder, &vertices, sides, "outer", &[]);
    assert_close(meshed_area(&ir, &face), FRAC_PI_2);
}

/// The cone about `z` of radius 1 at the origin that widens up `+z` at half
/// angle `π/4`, moved by 5 along `x`: its band between `z = 0` and `z = 1`,
/// radii 1 and 2 and slant `√2`, bounds the area `π (1 + 2) √2`.
#[test]
fn a_face_on_a_moved_cone_meshes_its_area() {
    let cone = placed(
        SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
                1.0,
                FRAC_PI_4,
            )
            .unwrap(),
        ),
        [
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
    );
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let vertices = [
        ("low", Point3::new(6.0, 0.0, 0.0)),
        ("high", Point3::new(7.0, 0.0, 1.0)),
    ];
    let sides = vec![
        (
            "bottom",
            circle(Point3::new(5.0, 0.0, 0.0), axis, reference, 1.0),
            [0.0, 2.0 * PI],
            ["low", "low"],
            Sense::Forward,
            "lower",
        ),
        (
            "top",
            circle(Point3::new(5.0, 0.0, 1.0), axis, reference, 2.0),
            [0.0, 2.0 * PI],
            ["high", "high"],
            Sense::Reversed,
            "upper",
        ),
    ];
    let (ir, face) = face_on(cone, &vertices, sides, "lower", &["upper"]);
    assert_close(meshed_area(&ir, &face), 3.0 * PI * SQRT_2);
}

/// The sphere of radius 2 about the origin, moved by `(5, 6, 7)`: its upper
/// half above the equator circle bounds the area `2π r² = 8π`, and every
/// mesh position lies on the moved sphere, on or above the equator.
#[test]
fn a_face_on_a_moved_sphere_meshes_its_area_in_place() {
    let sphere = placed(
        SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .unwrap(),
        ),
        [
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, 6.0],
            [0.0, 0.0, 1.0, 7.0],
        ],
    );
    let center = Point3::new(5.0, 6.0, 7.0);
    let vertices = [("seam", Point3::new(7.0, 6.0, 7.0))];
    let sides = vec![(
        "equator",
        circle(
            center,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        ),
        [0.0, 2.0 * PI],
        ["seam", "seam"],
        Sense::Forward,
        "outer",
    )];
    let (ir, face) = face_on(sphere, &vertices, sides, "outer", &[]);
    let mesh = meshed(&ir, &face);
    assert_close(area(&mesh), 8.0 * PI);
    for position in &mesh.positions {
        let (x, y, z) = (
            position.x - center.x,
            position.y - center.y,
            position.z - center.z,
        );
        let radius = (x * x + y * y + z * z).sqrt();
        assert!((radius - 2.0).abs() <= 1e-9 && z >= -1e-9, "{position:?}");
    }
}
