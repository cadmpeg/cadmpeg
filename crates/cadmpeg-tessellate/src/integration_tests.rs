// SPDX-License-Identifier: Apache-2.0
//! Face tessellations over the IR example documents.

use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, HyperbolaCurve, LineCurve, ParabolaCurve,
    PlaneSurface, TorusSurface,
};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::{
    CompositeCurveSegment, CompositeCurveSegments, CompositeCurveTransition, Curve, CurveGeometry,
    SolvedCurveGeometry, SolvedSurfaceGeometry,
};
use cadmpeg_ir::ids::{BodyId, CurveId, FaceId, RegionId, ShellId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Body, BodyKind, FaceLoops, Region, Sense, Shell};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::model::{id, push_vertex};

use crate::plane::{cross, dot, sub};
use crate::{FaceMesh, Options, Tessellator};
use face_records::{
    bilinear_patch, push_corners, push_face, push_loop, push_polygon_side, push_side, push_surface,
};

mod arc_edges;
mod degenerate_edges;
mod derived_pcurves;
mod face_records;
mod lune;
mod placed_carriers;
mod pole_edges;

const AREA_TOLERANCE: f64 = 1e-9;

fn area(mesh: &FaceMesh) -> f64 {
    mesh.triangles
        .iter()
        .map(|[a, b, c]| {
            let (pa, pb, pc) = (mesh.positions[*a], mesh.positions[*b], mesh.positions[*c]);
            let normal = cross(sub(pb, pa), sub(pc, pa));
            dot(normal, normal).sqrt() / 2.0
        })
        .sum()
}

fn facing(mesh: &FaceMesh, triangle: [usize; 3]) -> Vector3 {
    let [a, b, c] = triangle;
    let points: [Point3; 3] = [mesh.positions[a], mesh.positions[b], mesh.positions[c]];
    cross(sub(points[1], points[0]), sub(points[2], points[0]))
}

#[test]
fn each_cube_face_is_two_outward_triangles_of_its_area() {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut tessellator = Tessellator::new(&cube, Options::default());
    let mut total = 0.0;
    for face in &cube.geometry.faces {
        let mesh = tessellator.face(&face.id).unwrap();
        assert_eq!(mesh.triangles.len(), 2, "{}", face.id);
        total += area(&mesh);
        for triangle in &mesh.triangles {
            let normal = facing(&mesh, *triangle);
            let corner = mesh.normals[triangle[0]];
            assert!(dot(normal, corner) > 0.0, "{}", face.id);
        }
        assert!(mesh.deviation <= AREA_TOLERANCE);
    }
    let side = cube
        .geometry
        .points
        .iter()
        .map(|point| point.position().get().x)
        .fold(0.0, f64::max)
        - cube
            .geometry
            .points
            .iter()
            .map(|point| point.position().get().x)
            .fold(f64::INFINITY, f64::min);
    assert!((total - 6.0 * side * side).abs() <= AREA_TOLERANCE * side * side);
}

fn pole_triangle(first: usize) -> (CadIr, FaceId) {
    let corners = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
    ];
    let mut ir = CadIr::empty();
    let patch = bilinear_patch([[corners[0], corners[0]], [corners[1], corners[2]]]);
    push_surface(&mut ir, "patch", patch);
    push_corners(&mut ir, &corners);
    let ring = (0..3)
        .map(|step| push_polygon_side(&mut ir, "triangle", &corners, (first + step) % 3))
        .collect();
    let loop_id = push_loop(&mut ir, "triangle", "triangle", ring);
    let loops = FaceLoops::classified(loop_id, Vec::new());
    let face = push_face(&mut ir, "triangle", "patch", Sense::Forward, loops);
    (ir, face)
}

#[test]
fn a_loop_through_a_collapsed_pole_row_meshes_its_whole_face() {
    for first in 0..3 {
        let (ir, face) = pole_triangle(first);
        let mut tessellator = Tessellator::new(&ir, Options::default());
        let mesh = tessellator.face(&face).unwrap();
        assert!(
            (area(&mesh) - 0.5).abs() <= AREA_TOLERANCE,
            "loop from corner {first}: area {}",
            area(&mesh)
        );
    }
}

fn spindle_strip() -> (CadIr, FaceId) {
    let (major, minor) = (SPINDLE_MAJOR, SPINDLE_MINOR);
    let ring = major + minor * RING.cos();
    let height = minor * RING.sin();
    let mut ir = CadIr::empty();
    let torus = TorusSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        major,
        minor,
    )
    .unwrap();
    push_surface(&mut ir, "spindle", SolvedSurfaceGeometry::Torus(torus));
    push_vertex(&mut ir, "ring", Point3::new(ring.abs(), 0.0, height));
    let circle = CircleCurve::try_new(
        Point3::new(0.0, 0.0, height),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        ring.abs(),
    )
    .unwrap();
    let coedge = push_side(
        &mut ir,
        "ring",
        "ring",
        SolvedCurveGeometry::Circle(circle),
        [0.0, std::f64::consts::TAU],
        ["ring", "ring"],
        Sense::Forward,
    );
    let loop_id = push_loop(&mut ir, "strip", "ring", vec![coedge]);
    let loops = FaceLoops::unspecified(vec![loop_id]);
    let face = push_face(&mut ir, "strip", "spindle", Sense::Forward, loops);
    (ir, face)
}

const SPINDLE_MAJOR: f64 = 0.4;
const SPINDLE_MINOR: f64 = 0.5;
const RING: f64 = 3.2;
const FACETED_AREA_RATIO: f64 = 1.0e-2;

#[test]
fn a_ring_on_a_spindle_inner_sheet_bounds_the_strip_to_its_pole() {
    let (ir, face) = spindle_strip();
    let mut tessellator = Tessellator::new(&ir, Options::default());
    let mesh = tessellator.face(&face).unwrap();
    let pole = std::f64::consts::TAU - (-SPINDLE_MAJOR / SPINDLE_MINOR).acos();
    let steps = 100_000_u32;
    let step = (pole - RING) / f64::from(steps);
    let expected: f64 = (0..steps)
        .map(|index| {
            let v = RING + (f64::from(index) + 0.5) * step;
            (SPINDLE_MAJOR + SPINDLE_MINOR * v.cos()).abs() * SPINDLE_MINOR * step
        })
        .sum::<f64>()
        * std::f64::consts::TAU;
    let found = area(&mesh);
    assert!(
        (found - expected).abs() <= FACETED_AREA_RATIO * expected,
        "area {found}, expected {expected}"
    );
}

const CYLINDER_RADIUS: f64 = 20.0;
const CYLINDER_LENGTH: f64 = 2000.0;

fn long_quarter_cylinder() -> (CadIr, FaceId) {
    use std::f64::consts::FRAC_PI_2;

    let (r, l) = (CYLINDER_RADIUS, CYLINDER_LENGTH);
    let corners = [
        Point3::new(r, 0.0, 0.0),
        Point3::new(0.0, r, 0.0),
        Point3::new(0.0, r, l),
        Point3::new(r, 0.0, l),
    ];
    let mut ir = CadIr::empty();
    let cylinder = CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        r,
    )
    .unwrap();
    push_surface(
        &mut ir,
        "cylinder",
        SolvedSurfaceGeometry::Cylinder(cylinder),
    );
    push_corners(&mut ir, &corners);
    let circle = |height: f64| {
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, height),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                r,
            )
            .unwrap(),
        )
    };
    let ruling = |at: Point3| {
        SolvedCurveGeometry::Line(LineCurve::try_new(at, Vector3::new(0.0, 0.0, 1.0)).unwrap())
    };
    let sides = [
        (circle(0.0), [0.0, FRAC_PI_2], Sense::Forward),
        (ruling(corners[1]), [0.0, l], Sense::Forward),
        (circle(l), [0.0, FRAC_PI_2], Sense::Reversed),
        (ruling(corners[0]), [0.0, l], Sense::Reversed),
    ];
    let mut ring = Vec::new();
    for (index, (geometry, range, sense)) in sides.into_iter().enumerate() {
        let (from, to) = (index, (index + 1) % 4);
        let ends = if sense == Sense::Forward {
            [from, to]
        } else {
            [to, from]
        };
        let key = index.to_string();
        ring.push(push_side(
            &mut ir, &key, "quarter", geometry, range, ends, sense,
        ));
    }
    let loop_id = push_loop(&mut ir, "quarter", "quarter", ring);
    let loops = FaceLoops::classified(loop_id, Vec::new());
    let face = push_face(&mut ir, "quarter", "cylinder", Sense::Forward, loops);
    (ir, face)
}

#[test]
fn a_long_cylinder_keeps_its_triangles_long_along_the_rulings() {
    let (ir, face) = long_quarter_cylinder();
    let options = Options::default();
    let mut tessellator = Tessellator::new(&ir, options);
    let mesh = tessellator.face(&face).unwrap();
    assert!(mesh
        .positions
        .iter()
        .all(|p| p.z == 0.0 || p.z == CYLINDER_LENGTH));
    let steps =
        std::f64::consts::FRAC_PI_2 / (2.0 * (1.0 - options.chord / CYLINDER_RADIUS).acos());
    assert!(
        cadmpeg_core::convert::f64_from_index(mesh.triangles.len()).unwrap() < 8.0 * steps,
        "{} triangles for {steps} chord steps",
        mesh.triangles.len()
    );
    let exact = CYLINDER_RADIUS * std::f64::consts::FRAC_PI_2 * CYLINDER_LENGTH;
    let chord_area = options.chord * std::f64::consts::FRAC_PI_2 * CYLINDER_LENGTH;
    assert!(
        (area(&mesh) - exact).abs() <= chord_area,
        "area {} against {exact}",
        area(&mesh)
    );
}

#[test]
fn a_face_that_does_not_derive_meshes_under_the_display_options() {
    let (ir, face) = long_quarter_cylinder();
    let display = Options::default();
    let deriving = Options {
        pcurve_tolerance: Some(1e-9),
        ..display
    };
    let traced = Tessellator::new(&ir, display).face(&face).unwrap();
    let kept = Tessellator::new(&ir, deriving)
        .faces_deriving(&[&face], |_| false)
        .remove(0)
        .unwrap();
    assert_eq!(kept, traced);
}

const TUBE_MAJOR: f64 = 40.0;
const TUBE_MINOR: f64 = 6.0;
const TUBE_SWEEP: [f64; 2] = [std::f64::consts::FRAC_PI_2, std::f64::consts::PI];

fn tube_patch(big: f64, small: f64, latitude: f64) -> (CadIr, FaceId) {
    let [first, last] = TUBE_SWEEP;
    let on = |u: f64, v: f64| {
        let ring = big + small * v.cos();
        Point3::new(ring * u.cos(), ring * u.sin(), small * v.sin())
    };
    let corners = [
        on(first, 0.0),
        on(last, 0.0),
        on(last, latitude),
        on(first, latitude),
    ];
    let mut ir = CadIr::empty();
    let torus = TorusSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        big,
        small,
    )
    .unwrap();
    push_surface(&mut ir, "torus", SolvedSurfaceGeometry::Torus(torus));
    push_corners(&mut ir, &corners);
    let parallel = |radius: f64, z: f64| {
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, z),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .unwrap(),
        )
    };
    let meridian = |u: f64| {
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(big * u.cos(), big * u.sin(), 0.0),
                Vector3::new(u.sin(), -u.cos(), 0.0),
                Vector3::new(u.cos(), u.sin(), 0.0),
                small,
            )
            .unwrap(),
        )
    };
    let sides = [
        (
            parallel(big + small, 0.0),
            [first, last],
            [0, 1],
            Sense::Forward,
        ),
        (meridian(last), [0.0, latitude], [1, 2], Sense::Forward),
        (
            parallel(big + small * latitude.cos(), small * latitude.sin()),
            [first, last],
            [3, 2],
            Sense::Reversed,
        ),
        (meridian(first), [0.0, latitude], [0, 3], Sense::Reversed),
    ];
    let mut ring = Vec::new();
    for (index, (geometry, range, ends, sense)) in sides.into_iter().enumerate() {
        let key = index.to_string();
        ring.push(push_side(
            &mut ir,
            &key,
            "half-tube",
            geometry,
            range,
            ends,
            sense,
        ));
    }
    let loop_id = push_loop(&mut ir, "half-tube", "half-tube", ring);
    let loops = FaceLoops::classified(loop_id, Vec::new());
    let face = push_face(&mut ir, "half-tube", "torus", Sense::Forward, loops);
    (ir, face)
}

#[test]
fn a_patch_whose_bending_varies_meshes_its_area() {
    let (ir, face) = tube_patch(TUBE_MAJOR, TUBE_MINOR, std::f64::consts::PI);
    let mut tessellator = Tessellator::new(&ir, Options::default());
    let mesh = tessellator.face(&face).unwrap();
    let expected = (TUBE_SWEEP[1] - TUBE_SWEEP[0]) * TUBE_MINOR * TUBE_MAJOR * std::f64::consts::PI;
    assert!(
        (area(&mesh) - expected).abs() <= FACETED_AREA_RATIO * expected,
        "area {}, expected {expected}",
        area(&mesh)
    );
}

#[test]
fn a_face_whose_sense_contradicts_its_loop_takes_the_loop_orientation() {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut flipped = cube.clone();
    let face = &mut flipped.geometry.faces[0];
    face.sense = match face.sense {
        Sense::Forward => Sense::Reversed,
        Sense::Reversed => Sense::Forward,
    };
    let id = face.id.clone();
    let expected = Tessellator::new(&cube, Options::default())
        .face(&id)
        .unwrap();
    let mesh = Tessellator::new(&flipped, Options::default())
        .face(&id)
        .unwrap();
    assert!((area(&mesh) - area(&expected)).abs() <= AREA_TOLERANCE);
    for triangle in &mesh.triangles {
        assert!(dot(facing(&mesh, *triangle), expected.normals[0]) > 0.0);
        assert!(dot(mesh.normals[triangle[0]], expected.normals[0]) > 0.0);
    }
}

const BAND_MAJOR: f64 = 5.315_956_317_980_74;
const BAND_MINOR: f64 = 0.95;

fn tube_band() -> (CadIr, FaceId) {
    use std::f64::consts::{FRAC_PI_2, TAU};

    let (big, small) = (BAND_MAJOR, BAND_MINOR);
    let mut ir = CadIr::empty();
    let torus = TorusSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        big,
        small,
    )
    .unwrap();
    push_surface(&mut ir, "torus", SolvedSurfaceGeometry::Torus(torus));
    let mut loops = Vec::new();
    for (index, (u, sense)) in [(FRAC_PI_2, Sense::Forward), (-FRAC_PI_2, Sense::Reversed)]
        .into_iter()
        .enumerate()
    {
        let key = index.to_string();
        push_vertex(
            &mut ir,
            &key,
            Point3::new((big + small) * u.cos(), (big + small) * u.sin(), 0.0),
        );
        let meridian = CircleCurve::try_new(
            Point3::new(big * u.cos(), big * u.sin(), 0.0),
            Vector3::new(u.sin(), -u.cos(), 0.0),
            Vector3::new(u.cos(), u.sin(), 0.0),
            small,
        )
        .unwrap();
        let coedge = push_side(
            &mut ir,
            &key,
            &key,
            SolvedCurveGeometry::Circle(meridian),
            [0.0, TAU],
            [index, index],
            sense,
        );
        loops.push(push_loop(&mut ir, "band", &key, vec![coedge]));
    }
    let loops = FaceLoops::unspecified(loops);
    let face = push_face(&mut ir, "band", "torus", Sense::Forward, loops);
    (ir, face)
}

#[test]
fn a_torus_band_across_its_seam_meshes_its_area() {
    let (ir, face) = tube_band();
    let mut tessellator = Tessellator::new(&ir, Options::default());
    let mesh = tessellator.face(&face).unwrap();
    let expected = 2.0 * std::f64::consts::PI.powi(2) * BAND_MAJOR * BAND_MINOR;
    assert!(
        (area(&mesh) - expected).abs() <= FACETED_AREA_RATIO * expected,
        "area {}, expected {expected}",
        area(&mesh)
    );
}

/// The square `[0.5, 1.5]²` at `z = 0`, traced counterclockwise about `+z`
/// as the declared outer loop of a face on the bilinear NURBS patch
/// `[0, 2]²`, whose normal is `+z`, with the face sense `sense`.
fn square_on_patch(sense: Sense) -> (CadIr, FaceId) {
    let corner = |x: f64, y: f64| Point3::new(x, y, 0.0);
    let square = [
        corner(0.5, 0.5),
        corner(1.5, 0.5),
        corner(1.5, 1.5),
        corner(0.5, 1.5),
    ];
    quad_on_patch(square, sense, true)
}

fn quad_on_patch(corners: [Point3; 4], sense: Sense, declared: bool) -> (CadIr, FaceId) {
    let mut ir = CadIr::empty();
    let pole = |x: f64, y: f64| Point3::new(x, y, 0.0);
    let patch = bilinear_patch([
        [pole(0.0, 0.0), pole(0.0, 2.0)],
        [pole(2.0, 0.0), pole(2.0, 2.0)],
    ]);
    push_surface(&mut ir, "patch", patch);
    push_corners(&mut ir, &corners);
    let ring = (0..4)
        .map(|start| push_polygon_side(&mut ir, "square", &corners, start))
        .collect();
    let loop_id = push_loop(&mut ir, "square", "square", ring);
    let loops = if declared {
        FaceLoops::classified(loop_id, Vec::new())
    } else {
        FaceLoops::unspecified(vec![loop_id])
    };
    let face = push_face(&mut ir, "square", "patch", sense, loops);
    (ir, face)
}

#[test]
fn a_declared_outer_loop_against_the_sense_of_a_patch_bounds_its_face() {
    for sense in [Sense::Forward, Sense::Reversed] {
        let (ir, face) = square_on_patch(sense);
        let mesh = Tessellator::new(&ir, Options::default())
            .face(&face)
            .unwrap();
        assert!(
            (area(&mesh) - 1.0).abs() <= AREA_TOLERANCE,
            "{sense:?}: area {}",
            area(&mesh)
        );
        for triangle in &mesh.triangles {
            assert!(facing(&mesh, *triangle).z > 0.0, "{sense:?}");
        }
    }
}

/// A face whose one loop runs clockwise about its oriented normal bounds
/// the patch less the loop. When the loop runs within a thousandth of the
/// patch's sides, that remainder splits apart, so the face is the region
/// the loop encloses.
#[test]
fn a_loop_against_the_face_across_its_patch_bounds_the_region_it_encloses() {
    let corner = |x: f64, y: f64| Point3::new(x, y, 0.0);
    let strip = [
        corner(0.001, 0.001),
        corner(0.5, 0.001),
        corner(0.5, 1.999),
        corner(0.001, 1.999),
    ];
    let (ir, face) = quad_on_patch(strip, Sense::Reversed, false);
    let mesh = Tessellator::new(&ir, Options::default())
        .face(&face)
        .unwrap();
    assert!(
        (area(&mesh) - 0.499 * 1.998).abs() <= AREA_TOLERANCE,
        "area {}",
        area(&mesh)
    );
    for triangle in &mesh.triangles {
        assert!(facing(&mesh, *triangle).z > 0.0);
    }
}

#[test]
fn a_loop_against_the_face_inside_its_patch_is_a_hole() {
    let corner = |x: f64, y: f64| Point3::new(x, y, 0.0);
    let square = [
        corner(0.5, 0.5),
        corner(1.5, 0.5),
        corner(1.5, 1.5),
        corner(0.5, 1.5),
    ];
    let (ir, face) = quad_on_patch(square, Sense::Reversed, false);
    let mesh = Tessellator::new(&ir, Options::default())
        .face(&face)
        .unwrap();
    assert!(
        (area(&mesh) - 3.0).abs() <= AREA_TOLERANCE,
        "area {}",
        area(&mesh)
    );
}

const NOTCH_RADIUS: f64 = 11.43;
const NOTCH_HEIGHT: f64 = 0.348;
const NOTCH_OFFSET: f64 = 10.3124;
const NOTCH_HALF_ANGLE: f64 = 75.0 * std::f64::consts::PI / 180.0;

fn notched_band(sense: Sense) -> (CadIr, FaceId) {
    use std::f64::consts::{PI, TAU};

    let (radius, height, offset) = (NOTCH_RADIUS, NOTCH_HEIGHT, NOTCH_OFFSET);
    let slope = NOTCH_HALF_ANGLE.tan();
    let inner = radius - height * slope;
    let along = (radius * radius - offset * offset).sqrt();
    let corners = [
        Point3::new(-radius, 0.0, 0.0),
        Point3::new(-along, -offset, 0.0),
        Point3::new(along, -offset, 0.0),
        Point3::new(radius, 0.0, 0.0),
        Point3::new(inner, 0.0, height),
        Point3::new(-inner, 0.0, height),
    ];
    let mut ir = CadIr::empty();
    let cone = ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, -1.0),
        Vector3::new(1.0, 0.0, 0.0),
        radius,
        1.0,
        NOTCH_HALF_ANGLE,
    )
    .unwrap();
    push_surface(&mut ir, "cone", SolvedSurfaceGeometry::Cone(cone));
    push_corners(&mut ir, &corners);
    let circle = |z: f64, r: f64| {
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, z),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                r,
            )
            .unwrap(),
        )
    };
    let line = |from: Point3, to: Point3| {
        let chord = sub(to, from);
        (
            SolvedCurveGeometry::Line(LineCurve::new(
                cadmpeg_ir::scalar::FinitePoint3::new(from).unwrap(),
                cadmpeg_ir::scalar::UnitVector3::normalized(chord).unwrap(),
            )),
            [0.0, chord.norm()],
        )
    };
    let low = (offset / radius).asin();
    let reach = (radius / offset).acosh();
    let rise = line(corners[3], corners[4]);
    let fall = line(corners[5], corners[0]);
    let edges = [
        (circle(0.0, radius), [PI, PI + low], [0, 1], Sense::Forward),
        (
            SolvedCurveGeometry::Hyperbola(
                HyperbolaCurve::try_new(
                    Point3::new(0.0, -offset, radius / slope),
                    Vector3::new(0.0, -1.0, 0.0),
                    Vector3::new(0.0, 0.0, -1.0),
                    offset / slope,
                    offset,
                )
                .unwrap(),
            ),
            [-reach, reach],
            [1, 2],
            Sense::Forward,
        ),
        (
            circle(0.0, radius),
            [TAU - low, TAU],
            [2, 3],
            Sense::Forward,
        ),
        (rise.0, rise.1, [3, 4], Sense::Forward),
        (circle(height, inner), [PI, TAU], [5, 4], Sense::Reversed),
        (fall.0, fall.1, [5, 0], Sense::Forward),
    ];
    let mut ring = Vec::new();
    for (index, (geometry, range, ends, coedge_sense)) in edges.into_iter().enumerate() {
        let key = index.to_string();
        ring.push(push_side(
            &mut ir,
            &key,
            "notch",
            geometry,
            range,
            ends,
            coedge_sense,
        ));
    }
    let loop_id = push_loop(&mut ir, "notch", "notch", ring);
    let loops = FaceLoops::classified(loop_id, Vec::new());
    let face = push_face(&mut ir, "notch", "cone", sense, loops);
    (ir, face)
}

#[test]
fn a_cone_band_notched_along_its_axis_meshes_its_area_unfolded() {
    let (radius, offset) = (NOTCH_RADIUS, NOTCH_OFFSET);
    let inner = radius - NOTCH_HEIGHT * NOTCH_HALF_ANGLE.tan();
    let band = std::f64::consts::FRAC_PI_2 * (radius * radius - inner * inner);
    let segment = radius * radius * (offset / radius).acos()
        - offset * (radius * radius - offset * offset).sqrt();
    let expected = (band - segment) / NOTCH_HALF_ANGLE.sin();
    for sense in [Sense::Forward, Sense::Reversed] {
        let (ir, face) = notched_band(sense);
        let mesh = Tessellator::new(&ir, Options::default())
            .face(&face)
            .unwrap();
        let found = area(&mesh);
        assert!(
            (found - expected).abs() <= FACETED_AREA_RATIO * expected,
            "{sense:?}: area {found}, expected {expected}"
        );
        let normal = facing(&mesh, mesh.triangles[0]);
        for triangle in &mesh.triangles {
            assert!(dot(facing(&mesh, *triangle), normal) > 0.0, "{sense:?}");
        }
    }
}

fn accordion_strip(folds: u16, first: u16, last: u16) -> (CadIr, FaceId, Vec<Point3>) {
    let spans = folds;
    let poles: Vec<Point3> = (0..=spans + 1)
        .map(|pole| {
            let x = f64::from(pole) / f64::from(spans + 1);
            let y = if pole % 2 == 0 { 1.0 } else { -1.0 };
            Point3::new(x, y, 0.0)
        })
        .collect();
    let mut knots = vec![0.0, 0.0];
    knots.extend((0..=spans).map(|step| f64::from(step) / f64::from(spans)));
    knots.extend([1.0, 1.0]);
    let lifted = |point: Point3, z: f64| Point3::new(point.x, point.y, z);
    let at_knot = |k: u16, z: f64| {
        let (a, b) = (poles[usize::from(k)], poles[usize::from(k) + 1]);
        Point3::new(f64::midpoint(a.x, b.x), f64::midpoint(a.y, b.y), z)
    };
    let corners = [
        at_knot(first, 0.0),
        at_knot(last, 0.0),
        at_knot(last, 1.0),
        at_knot(first, 1.0),
    ];
    let range = [
        f64::from(first) / f64::from(spans),
        f64::from(last) / f64::from(spans),
    ];
    let mut ir = CadIr::empty();
    let surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(2, knots.clone(), false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsPoleGrid::from_lanes(
            poles
                .iter()
                .map(|pole| vec![lifted(*pole, 0.0), lifted(*pole, 1.0)])
                .collect(),
            None,
        )
        .unwrap(),
        false,
    )
    .unwrap();
    push_surface(&mut ir, "accordion", SolvedSurfaceGeometry::Nurbs(surface));
    push_corners(&mut ir, &corners);
    let profile = |z: f64| {
        SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                2,
                knots.clone(),
                poles.iter().map(|pole| lifted(*pole, z)).collect(),
                None,
                false,
            )
            .unwrap(),
        )
    };
    let ruling = |at: Point3| {
        SolvedCurveGeometry::Line(LineCurve::new(
            cadmpeg_ir::scalar::FinitePoint3::new(at).unwrap(),
            cadmpeg_ir::scalar::UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        ))
    };
    let edges = [
        (profile(0.0), range, [0, 1], Sense::Forward),
        (ruling(corners[1]), [0.0, 1.0], [1, 2], Sense::Forward),
        (profile(1.0), range, [3, 2], Sense::Reversed),
        (ruling(corners[0]), [0.0, 1.0], [0, 3], Sense::Reversed),
    ];
    let mut ring = Vec::new();
    for (index, (geometry, range, ends, sense)) in edges.into_iter().enumerate() {
        let key = index.to_string();
        ring.push(push_side(
            &mut ir,
            &key,
            "accordion",
            geometry,
            range,
            ends,
            sense,
        ));
    }
    let loop_id = push_loop(&mut ir, "accordion", "accordion", ring);
    let loops = FaceLoops::classified(loop_id, Vec::new());
    let face = push_face(&mut ir, "accordion", "accordion", Sense::Forward, loops);
    (ir, face, poles)
}

const ARC_SAMPLES: u16 = 2000;

fn profile_length(poles: &[Point3], first: u16, last: u16) -> f64 {
    let mid =
        |a: Point3, b: Point3| Point3::new(f64::midpoint(a.x, b.x), f64::midpoint(a.y, b.y), 0.0);
    let mut length = 0.0;
    for span in first..last {
        let pole = usize::from(span);
        let (start, control, end) = (
            mid(poles[pole], poles[pole + 1]),
            poles[pole + 1],
            mid(poles[pole + 1], poles[pole + 2]),
        );
        let at = |t: f64| {
            let (before, between, after) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t);
            Point3::new(
                before * start.x + between * control.x + after * end.x,
                before * start.y + between * control.y + after * end.y,
                0.0,
            )
        };
        let mut previous = at(0.0);
        for step in 1..=ARC_SAMPLES {
            let next = at(f64::from(step) / f64::from(ARC_SAMPLES));
            length += next.distance(previous);
            previous = next;
        }
    }
    length
}

#[test]
fn a_loop_start_on_a_closely_folded_surface_inverts_from_the_loop_end() {
    for (folds, first, last) in [(150_u16, 5_u16, 15_u16), (600, 588, 598)] {
        let (ir, face, poles) = accordion_strip(folds, first, last);
        let mesh = Tessellator::new(&ir, Options::default())
            .face(&face)
            .unwrap();
        let expected = profile_length(&poles, first, last);
        let found = area(&mesh);
        assert!(
            (found - expected).abs() <= FACETED_AREA_RATIO * expected,
            "{folds} folds: area {found}, expected {expected}"
        );
    }
}

const SEGMENT_RADIUS: f64 = 30.0;
const SEGMENT_HALF_ANGLE: f64 = 0.015;

fn circular_segment() -> (CadIr, FaceId) {
    let (r, a) = (SEGMENT_RADIUS, SEGMENT_HALF_ANGLE);
    let ends = [
        Point3::new(r * a.cos(), -r * a.sin(), 0.0),
        Point3::new(r * a.cos(), r * a.sin(), 0.0),
    ];
    let mut ir = CadIr::empty();
    let plane = PlaneSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    push_surface(&mut ir, "plane", SolvedSurfaceGeometry::Plane(plane));
    push_corners(&mut ir, &ends);
    let sides = [
        (
            SolvedCurveGeometry::Circle(
                CircleCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new((-a).cos(), (-a).sin(), 0.0),
                    r,
                )
                .unwrap(),
            ),
            [0.0, 2.0 * a],
            [0, 1],
        ),
        (
            SolvedCurveGeometry::Line(
                LineCurve::try_new(ends[1], Vector3::new(0.0, -1.0, 0.0)).unwrap(),
            ),
            [0.0, 2.0 * r * a.sin()],
            [1, 0],
        ),
    ];
    let mut ring = Vec::new();
    for (index, (geometry, range, ends)) in sides.into_iter().enumerate() {
        let key = index.to_string();
        ring.push(push_side(
            &mut ir,
            &key,
            "segment",
            geometry,
            range,
            ends,
            Sense::Forward,
        ));
    }
    let loop_id = push_loop(&mut ir, "segment", "segment", ring);
    let loops = FaceLoops::classified(loop_id, Vec::new());
    let face = push_face(&mut ir, "segment", "plane", Sense::Forward, loops);
    (ir, face)
}

#[test]
fn a_circular_segment_flatter_than_the_chord_tolerance_meshes_its_triangle() {
    let (ir, face) = circular_segment();
    let options = Options::default();
    let (r, a) = (SEGMENT_RADIUS, SEGMENT_HALF_ANGLE);
    let sagitta = r * (1.0 - a.cos());
    assert!(sagitta < options.chord);
    let mesh = Tessellator::new(&ir, options).face(&face).unwrap();
    let triangle = r * a.sin() * sagitta;
    assert!(
        (area(&mesh) - triangle).abs() <= AREA_TOLERANCE * triangle,
        "area {} against {triangle}",
        area(&mesh)
    );
}

#[test]
fn a_partial_face_has_no_mesh() {
    let mut cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let stated = cube.geometry.faces[0]
        .loops
        .stated()
        .cloned()
        .collect::<Vec<_>>();
    cube.geometry.faces[0].loops =
        cadmpeg_ir::topology::FaceLoops::PartialUnspecified { loops: stated };
    let face = cube.geometry.faces[0].id.clone();
    let mut tessellator = Tessellator::new(&cube, Options::default());
    assert!(tessellator.face(&face).is_err());
    let other = cube.geometry.faces[1].id.clone();
    assert!(tessellator.face(&other).is_ok());
}

#[test]
fn a_write_session_refusal_refuses_the_faces_meshed_after_it() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_ir::eval::admission::EvaluationAdmission;

    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let face = &cube.geometry.faces[0].id;
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 0;
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    assert!(ctx.charge_entities(1, "a record past the ceiling").is_err());
    let refusal = Tessellator::new(&cube, Options::default())
        .within(EvaluationAdmission::Write(&ctx))
        .face(face)
        .expect_err("the refused session refuses the face");
    assert!(
        refusal.to_string().contains("a record past the ceiling"),
        "{refusal}"
    );
    assert!(Tessellator::new(&cube, Options::default())
        .face(face)
        .is_ok());
}

#[test]
fn worker_threads_mesh_a_batch_as_the_calling_thread_does() {
    use std::time::Duration;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_core::parallelism::Schedule;
    use cadmpeg_ir::eval::admission::EvaluationAdmission;

    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let faces: Vec<_> = cube.geometry.faces.iter().map(|face| &face.id).collect();
    let mesh = |refused: bool, schedule: Schedule| {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
        if refused {
            assert!(ctx.charge_entities(1, "a record past the ceiling").is_err());
        }
        let mut tessellator =
            Tessellator::new(&cube, Options::default()).within(EvaluationAdmission::Write(&ctx));
        tessellator.schedule = schedule;
        tessellator.faces(&faces)
    };
    for refused in [false, true] {
        let serial = mesh(
            refused,
            Schedule {
                serial_span: Duration::MAX,
                workers: 1,
            },
        );
        assert_eq!(
            serial.iter().filter(|mesh| mesh.is_ok()).count(),
            if refused { 0 } else { faces.len() }
        );
        let parallel = mesh(
            refused,
            Schedule {
                serial_span: Duration::ZERO,
                workers: 4,
            },
        );
        assert_eq!(parallel, serial, "refused session: {refused}");
    }
}

#[test]
fn faces_meshed_ahead_are_the_faces_meshed_on_demand() {
    use std::time::Duration;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_core::parallelism::Schedule;
    use cadmpeg_ir::eval::admission::EvaluationAdmission;

    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let faces: Vec<_> = cube.geometry.faces.iter().map(|face| &face.id).collect();
    let (first, second) = faces.split_at(3);
    let fine = Options::default();
    let coarse = Options {
        chord: 0.1,
        angle: 0.5,
        ..fine
    };
    let mesh = |ahead: bool, write: bool, refuse: bool, asked: [Options; 2]| {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
        let admission = if write {
            EvaluationAdmission::Write(&ctx)
        } else {
            EvaluationAdmission::Standard
        };
        let mut tessellator = Tessellator::new(&cube, fine).within(admission);
        tessellator.schedule = Schedule {
            serial_span: Duration::ZERO,
            workers: 4,
        };
        if ahead {
            tessellator.mesh_ahead(&[(first, fine), (second, coarse)]);
        }
        if refuse {
            assert!(ctx.charge_entities(1, "a record past the ceiling").is_err());
        }
        let mut meshes = Vec::new();
        for (batch, options) in [first, second].into_iter().zip(asked) {
            tessellator.set_options(options);
            meshes.extend(tessellator.faces(batch));
        }
        meshes
    };
    for (write, refuse) in [(false, false), (true, false), (true, true)] {
        for asked in [[fine, coarse], [coarse, fine]] {
            let on_demand = mesh(false, write, refuse, asked);
            assert_eq!(
                on_demand.iter().filter(|mesh| mesh.is_ok()).count(),
                if refuse { 0 } else { faces.len() }
            );
            assert_eq!(
                mesh(true, write, refuse, asked),
                on_demand,
                "write session: {write}, refused: {refuse}, coarse first: {}",
                asked[0] == coarse
            );
        }
    }
}

#[test]
fn refinement_exhaustion_reports_budget_limits() {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let planar = Tessellator::new(&cube, Options::default())
        .face(&cube.geometry.faces[0].id)
        .unwrap();
    assert!(!planar.refinement_exhausted);

    let (ir, face) = long_quarter_cylinder();
    let curved = Tessellator::new(&ir, Options::default())
        .face(&face)
        .unwrap();
    assert!(!curved.refinement_exhausted);
    let capped = Options {
        max_vertices: 3,
        ..Options::default()
    };
    let limited = Tessellator::new(&ir, capped).face(&face).unwrap();
    assert!(limited.refinement_exhausted);
}

#[test]
fn a_quarter_round_fillet_meets_both_limits_without_isotropic_subdivision() {
    let (ir, face) = tube_patch(50.0, 1.0, std::f64::consts::FRAC_PI_2);
    let options = Options {
        chord: 0.2,
        angle: 0.3,
        max_vertices: 4096,
        pcurve_tolerance: None,
    };
    let mesh = Tessellator::new(&ir, options).face(&face).unwrap();
    assert!(!mesh.refinement_exhausted);
    assert!(
        mesh.triangles.len() < 400,
        "{} triangles",
        mesh.triangles.len()
    );
    for &tri in &mesh.triangles {
        for i in 0..3 {
            let (a, b) = (tri[i], tri[(i + 1) % 3]);
            assert!(dot(facing(&mesh, tri), mesh.normals[a]) > 0.0);
            assert!(crate::plane::angle(mesh.normals[a], mesh.normals[b]) <= options.angle);
            let p = crate::plane::mid3(mesh.positions[a], mesh.positions[b]);
            let gap = ((p.x.hypot(p.y) - 50.0).hypot(p.z) - 1.0).abs();
            assert!(gap <= options.chord);
        }
    }
}

#[test]
fn a_batch_reuses_the_first_sampling_of_a_shared_edge() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_ir::eval::admission::EvaluationAdmission;

    let (ir, face) = long_quarter_cylinder();
    let fine = Options::default();
    let coarse = Options {
        angle: 0.5,
        chord: 0.1,
        ..fine
    };
    let run = |workers| {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
        let mut tessellator = Tessellator::new(&ir, fine).within(EvaluationAdmission::Write(&ctx));
        tessellator.schedule.workers = workers;
        tessellator.map_batches(
            &[fine, coarse, coarse],
            3,
            |_| 1,
            |options, batch| {
                batch.set_options(*options);
                batch.faces(&[&face])
            },
        )
    };
    let serial = run(1);
    assert_ne!(serial[1], Tessellator::new(&ir, coarse).faces(&[&face]));
    assert_eq!(serial, run(3));
}

#[test]
fn a_clockwise_patch_on_a_spindle_stays_on_one_sheet() {
    let (mut ir, face) = tube_patch(1.0, 2.0, std::f64::consts::FRAC_PI_4);
    ir.geometry.faces[0].sense = cadmpeg_ir::topology::Sense::Reversed;
    let mesh = Tessellator::new(&ir, Options::default())
        .face(&face)
        .unwrap();
    assert!(!mesh.refinement_exhausted);
    assert!(!mesh.triangles.is_empty());
    assert!(mesh.positions.iter().all(|p| p.x.hypot(p.y) > 2.0));
    for &triangle in &mesh.triangles {
        assert!(triangle
            .iter()
            .all(|&i| dot(facing(&mesh, triangle), mesh.normals[i]) > 0.0));
    }
}

fn tight_torus_fillet(
    major: f64,
    minor: f64,
    phase_shift: f64,
    face_sense: Sense,
    parameter_frame_reversed: bool,
) -> (CadIr, FaceId) {
    let mut ir = CadIr::empty();
    let base = TorusSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        major,
        minor,
    )
    .unwrap();
    let torus = TorusSurface::with_parameter_frame_reversed(
        base.center(),
        *base.frame(),
        base.major_radius(),
        base.minor_radius(),
        parameter_frame_reversed,
    );
    push_surface(&mut ir, "torus", SolvedSurfaceGeometry::Torus(torus));
    let inner_r = major - minor;
    let inner_ref = Vector3::new(phase_shift.cos(), 0.0, -phase_shift.sin());
    let start_inner = Point3::new(-inner_r * inner_ref.x, 0.0, -inner_r * inner_ref.z);
    let start_outer = Point3::new(0.0, -minor, -major);
    push_vertex(&mut ir, "inner", start_inner);
    push_vertex(&mut ir, "outer", start_outer);
    let inner_circle = CircleCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        inner_ref,
        inner_r,
    )
    .unwrap();
    let outer_circle = CircleCurve::try_new(
        Point3::new(0.0, -minor, 0.0),
        Vector3::new(0.0, -1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        major,
    )
    .unwrap();
    let c0 = push_side(
        &mut ir,
        "inner",
        "inner",
        SolvedCurveGeometry::Circle(inner_circle),
        [-std::f64::consts::PI, std::f64::consts::PI],
        ["inner", "inner"],
        Sense::Forward,
    );
    let c1 = push_side(
        &mut ir,
        "outer",
        "outer",
        SolvedCurveGeometry::Circle(outer_circle),
        [
            -std::f64::consts::FRAC_PI_2,
            3.0 * std::f64::consts::FRAC_PI_2,
        ],
        ["outer", "outer"],
        Sense::Forward,
    );
    let loops = FaceLoops::unspecified(vec![
        push_loop(&mut ir, "fillet", "inner", vec![c0]),
        push_loop(&mut ir, "fillet", "outer", vec![c1]),
    ]);
    let face = push_face(&mut ir, "fillet", "torus", face_sense, loops);
    (ir, face)
}

#[track_caller]
fn assert_torus_mesh_within_limits(mesh: &FaceMesh, major: f64, minor: f64, options: Options) {
    assert!(!mesh.refinement_exhausted, "refinement exhausted");
    assert!(!mesh.fallback_normals, "emitted fallback normals");
    assert!(!mesh.triangles.is_empty());
    let mut max_angle = 0.0_f64;
    let mut max_chord = 0.0_f64;
    for &tri in &mesh.triangles {
        let face_normal = facing(mesh, tri);
        for &corner in &tri {
            assert!(
                dot(face_normal, mesh.normals[corner]) > 0.0,
                "folded triangle {tri:?}"
            );
        }
        for i in 0..3 {
            let (a, b) = (tri[i], tri[(i + 1) % 3]);
            max_angle = max_angle.max(crate::plane::angle(mesh.normals[a], mesh.normals[b]));
            let m = crate::plane::mid3(mesh.positions[a], mesh.positions[b]);
            max_chord = max_chord.max(((m.x.hypot(m.z) - major).hypot(m.y) - minor).abs());
        }
        let c = crate::plane::centroid3(
            mesh.positions[tri[0]],
            mesh.positions[tri[1]],
            mesh.positions[tri[2]],
        );
        max_chord = max_chord.max(((c.x.hypot(c.z) - major).hypot(c.y) - minor).abs());
    }
    assert!(
        max_angle <= options.angle,
        "max edge normal angle {max_angle} > {}",
        options.angle
    );
    assert!(
        max_chord <= options.chord,
        "max chord deviation {max_chord} > {}",
        options.chord
    );
}

#[test]
fn a_tight_minor_radius_torus_fillet_meets_normal_angle_and_chord_limits() {
    let options = Options {
        chord: 0.05,
        angle: 0.35,
        max_vertices: 20_000,
        pcurve_tolerance: None,
    };
    for (major, minor, phase_shift, sense, reversed) in [
        (9.9, 0.1, 0.0, Sense::Forward, false),
        (9.9, 0.1, std::f64::consts::PI / 32.0, Sense::Forward, false),
        (10.45, 0.1, 0.0, Sense::Forward, false),
        (10.7, 0.1, 0.0, Sense::Forward, false),
        (9.9, 0.1, 0.0, Sense::Reversed, false),
        (9.9, 0.1, 0.0, Sense::Forward, true),
    ] {
        let (ir, face) = tight_torus_fillet(major, minor, phase_shift, sense, reversed);
        let mesh = Tessellator::new(&ir, options).face(&face).unwrap();
        assert_torus_mesh_within_limits(&mesh, major, minor, options);
        assert!(
            mesh.positions.len() < 1000,
            "unexpectedly dense mesh ({} vertices) for R={major}, r={minor}, shift={phase_shift}",
            mesh.positions.len()
        );
    }
}

#[test]
fn a_tight_torus_fillet_respects_a_low_vertex_limit() {
    let (ir, face) = tight_torus_fillet(9.9, 0.1, 0.0, Sense::Forward, false);
    let capped = Options {
        chord: 0.05,
        angle: 0.35,
        max_vertices: 100,
        pcurve_tolerance: None,
    };
    let mesh = Tessellator::new(&ir, capped).face(&face).unwrap();
    assert!(mesh.refinement_exhausted);
}

/// The display chord of a planar face whose only edge is `rim`, from its first
/// corner to its last.
fn display_chord(
    mut ir: CadIr,
    rim: SolvedCurveGeometry,
    range: [f64; 2],
    corners: &[Point3],
) -> f64 {
    push_surface(
        &mut ir,
        "plane",
        SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ),
    );
    push_corners(&mut ir, corners);
    let ring = vec![push_side(
        &mut ir,
        "rim",
        "disc",
        rim,
        range,
        [0, corners.len() - 1],
        Sense::Forward,
    )];
    let loop_id = push_loop(&mut ir, "disc", "disc", ring);
    let loops = FaceLoops::classified(loop_id, Vec::new());
    push_face(&mut ir, "disc", "plane", Sense::Forward, loops);
    let body = id(BodyId::mint, "body", "disc");
    let region = id(RegionId::mint, "region", "disc");
    let shell = id(ShellId::mint, "shell", "disc");
    ir.geometry
        .shells
        .push(Shell::new(shell.clone(), region.clone()));
    ir.geometry
        .regions
        .push(Region::new(region, body.clone(), vec![shell]));
    ir.geometry
        .bodies
        .push(Body::new(body.clone(), BodyKind::Sheet));
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    crate::display::display_options(&index, &body).chord
}

#[test]
fn the_display_chord_grows_with_an_edge_that_has_one_vertex() {
    let radius = 1000.0;
    let rim = SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .unwrap(),
    );
    let corner = [Point3::new(radius, 0.0, 0.0)];
    let chord = display_chord(CadIr::empty(), rim, [0.0, std::f64::consts::TAU], &corner);
    // The disc is 2000 mm across, and the chord is 2e-3 of the diagonal.
    assert!(chord > 4.0, "{chord}");
}

#[test]
fn the_display_chord_grows_with_a_polyline_a_composite_and_a_parabola() {
    let corner = [Point3::new(1000.0, 0.0, 0.0)];
    let square = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0], [1.0, 0.0]]
        .map(|[x, y]| Point3::new(1000.0 * x, 1000.0 * y, 0.0));
    let polyline = SolvedCurveGeometry::Polyline(
        PolylineCurve::new(
            PolylineSamples::Unparameterized {
                points: square.to_vec().try_into().unwrap(),
            },
            0.1,
        )
        .unwrap(),
    );
    let chord = display_chord(CadIr::empty(), polyline.clone(), [0.0, 4.0], &corner);
    assert!(chord > 4.0, "polyline {chord}");

    let mut ir = CadIr::empty();
    let child = id(CurveId::mint, "curve", "child");
    ir.geometry
        .curves
        .push(Curve::new(child.clone(), CurveGeometry::Solved(polyline)));
    let composite = SolvedCurveGeometry::Composite {
        segments: CompositeCurveSegments::try_from(vec![CompositeCurveSegment {
            curve: child,
            same_sense: true,
            transition: CompositeCurveTransition::Continuous,
        }])
        .unwrap(),
        self_intersect: None,
    };
    let chord = display_chord(ir, composite, [0.0, 1.0], &corner);
    assert!(chord > 4.0, "composite {chord}");

    // The ends are 2000 mm apart, and the vertex lies 1000 mm from their chord.
    let parabola = SolvedCurveGeometry::Parabola(
        ParabolaCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            250.0,
        )
        .unwrap(),
    );
    let ends = [-1000.0, 1000.0].map(|y| Point3::new(1000.0, y, 0.0));
    let chord = display_chord(CadIr::empty(), parabola, [-2.0, 2.0], &ends);
    assert!(chord > 4.4, "parabola {chord}");
}
