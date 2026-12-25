// SPDX-License-Identifier: Apache-2.0
//! Each blend here is stated by the contacts of a ball of a known radius, from
//! the place of its centre, and not by the formula that the proof uses.

use std::collections::HashSet;
use std::f64::consts::{FRAC_PI_2, PI};

use super::{BlendEdge, BlendRails, Proof, Unproven};
use crate::design::ops::shared::Interpolation;
use crate::document::Topology;
use crate::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface,
};
use crate::geometry::nurbs::NurbsCurve;
use crate::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use crate::ids::FaceId;
use crate::math::{interpolate, Point3, Vector3};
use crate::topology::{EdgeCarrier, ParameterInterval};

pub(super) const RESOLUTION: f64 = 1.0e-5;
/// The length of the straight edge, and the radius of the cylinder beside it
/// and of each arc.
pub(super) const LENGTH: f64 = 10.0;
pub(super) const AROUND: f64 = 20.0;

pub(super) const X: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};
pub(super) const Y: Vector3 = Vector3 {
    x: 0.0,
    y: 1.0,
    z: 0.0,
};
pub(super) const Z: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};
pub(super) const ORIGIN: Point3 = Point3 {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};

/// The radius falls from 2 to 1.
pub(super) fn linear(t: f64) -> f64 {
    2.0 - t
}

/// The radius falls from 2 to 1 and is level at both ends.
fn smooth(t: f64) -> f64 {
    2.0 - t * t * (3.0 - 2.0 * t)
}

pub(super) fn plane(origin: Point3, normal: Vector3) -> SolvedSurfaceGeometry {
    let aside = if normal == X { Y } else { X };
    SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(origin, normal, aside).unwrap())
}

pub(super) fn cylinder(axis: Vector3) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Cylinder(CylinderSurface::try_new(ORIGIN, axis, X, AROUND).unwrap())
}

pub(super) fn named<'a>(geometry: &'a Topology, name: &str) -> &'a FaceId {
    let mut faces = geometry.faces.iter().map(|face| &face.id);
    faces.find(|id| id.as_str().ends_with(name)).unwrap()
}

/// Gives the face `name` of the cube the surface `surface`.
pub(super) fn set_surface(geometry: &mut Topology, name: &str, surface: SolvedSurfaceGeometry) {
    let mut faces = geometry.faces.iter();
    let face = faces.find(|face| face.id.as_str().ends_with(name)).unwrap();
    let mut surfaces = geometry.surfaces.iter_mut();
    let carrier = surfaces.find(|carrier| carrier.id == face.surface);
    carrier.unwrap().geometry = SurfaceGeometry::Solved(surface);
}

/// Runs the edge between two faces of the cube straight from each of `points`
/// to the next, at even steps of its parameter from 0 to 1.
pub(super) fn set_border(geometry: &mut Topology, faces: [&str; 2], points: &[Point3]) {
    set_border_over(geometry, faces, points, [0.0, 1.0]);
}

/// As [`set_border`], with the parameter over `range`.
fn set_border_over(geometry: &mut Topology, faces: [&str; 2], points: &[Point3], range: [f64; 2]) {
    let [start, end] = range;
    let last = points.len() - 1;
    let steps = f64::from(u32::try_from(last).unwrap());
    let inner = (0..=u32::try_from(last).unwrap()).map(|step| {
        interpolate(start, end, f64::from(step) / steps)
            .unwrap()
            .get()
    });
    let knots = std::iter::once(start)
        .chain(inner)
        .chain(std::iter::once(end))
        .collect::<Vec<_>>();
    let nurbs = NurbsCurve::from_lanes(1, knots, points.to_vec(), None, false).unwrap();
    let [one, other] = faces.map(|name| {
        let edges = geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.owner_loop.as_str().ends_with(name));
        edges.map(|coedge| &coedge.edge).collect::<HashSet<_>>()
    });
    let border = one.intersection(&other).next().copied().cloned().unwrap();
    let mut edges = geometry.edges.iter_mut();
    let edge = edges.find(|edge| edge.id == border).unwrap();
    let (EdgeCarrier::Bounded(id, _) | EdgeCarrier::Curve(id)) = &edge.carrier else {
        panic!("a border with a curve")
    };
    let id = id.clone();
    let mut curves = geometry.curves.iter_mut();
    let curve = curves.find(|curve| curve.id == id).unwrap();
    curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs));
    edge.carrier = EdgeCarrier::Bounded(id, ParameterInterval::new(range).unwrap());
}

/// The points at 17 even fractions of an edge.
fn track(at: impl Fn(f64) -> Point3) -> Vec<Point3> {
    (0..=16_u8).map(|step| at(f64::from(step) / 16.0)).collect()
}

/// The cube, whose right face stands for a blend between its front and its top
/// face, and ends at its bottom and its back face.
pub(super) struct Case {
    pub(super) sides: [SolvedSurfaceGeometry; 2],
    pub(super) ends: [SolvedSurfaceGeometry; 2],
    pub(super) rails: [Vec<Point3>; 2],
}

impl Case {
    pub(super) fn geometry(self) -> Topology {
        let mut geometry = crate::examples::unit_cube().unwrap().geometry;
        let [one, other] = &self.rails;
        set_border(&mut geometry, ["#right", "#front"], one);
        set_border(&mut geometry, ["#right", "#top"], other);
        for (name, at) in [("#bottom", 0), ("#back", one.len() - 1)] {
            set_border(&mut geometry, ["#right", name], &[one[at], other[at]]);
        }
        let [front, top] = self.sides;
        let [bottom, back] = self.ends;
        for (name, surface) in [
            ("#front", front),
            ("#top", top),
            ("#bottom", bottom),
            ("#back", back),
        ] {
            set_surface(&mut geometry, name, surface);
        }
        geometry
    }

    fn prove(self, edge: BlendEdge) -> Proof {
        let geometry = self.geometry();
        let blend = named(&geometry, "#right");
        let rails = BlendRails::new(&geometry);
        rails.prove([blend], edge, RESOLUTION).unwrap()
    }
}

/// A blend of `radius` below a plane and inside a cylinder whose axis lies in
/// the plane, along the straight edge from (20, 0, 0) to (20, 10, 0).
pub(super) fn beside_cylinder(radius: impl Fn(f64) -> f64) -> Case {
    let center = |t: f64| {
        let radius = radius(t);
        let out = ((AROUND - radius).powi(2) - radius * radius).sqrt();
        (radius, out)
    };
    Case {
        sides: [plane(ORIGIN, Z), cylinder(Y)],
        ends: [plane(ORIGIN, Y), plane(Point3::new(0.0, LENGTH, 0.0), Y)],
        rails: [
            track(|t| Point3::new(center(t).1, t * LENGTH, 0.0)),
            track(|t| {
                let (radius, out) = center(t);
                let stretch = AROUND / (AROUND - radius);
                Point3::new(out * stretch, t * LENGTH, -radius * stretch)
            }),
        ],
    }
}

/// `start + (end - start)` is greater than `end` for this range.
#[test]
fn a_border_whose_range_rounds_past_its_end_is_read_to_its_end() {
    let range = [-1.000_000_000_135_890_4, -7.311_447_974_833_74e-11];
    assert!(range[0] + (range[1] - range[0]) > range[1]);
    let case = beside_cylinder(linear);
    let border = case.rails[1].clone();
    let mut geometry = case.geometry();
    set_border_over(&mut geometry, ["#right", "#top"], &border, range);
    let blend = named(&geometry, "#right");
    let proof = BlendRails::new(&geometry)
        .prove([blend], straight(), RESOLUTION)
        .unwrap();
    assert_eq!(proof.unwrap().law, Interpolation::Linear);
}

fn straight() -> BlendEdge {
    let at = |y| Point3::new(AROUND, y, 0.0);
    BlendEdge::line(at(0.0), at(LENGTH)).unwrap()
}

/// The point at the distance `out` from the Z axis, the angle `angle`, and the
/// height `z`.
pub(super) fn turned(out: f64, angle: f64, z: f64) -> Point3 {
    Point3::new(out * angle.cos(), out * angle.sin(), z)
}

/// A blend below the plane at the height zero and inside `side`, along the arc
/// of radius 20 from the angle zero through `sweep`. `contacts` gives, for a
/// radius, the distance from the axis of the contact on the plane, and the
/// distance and the height of the contact on `side`.
pub(super) fn along_arc(
    side: SolvedSurfaceGeometry,
    sweep: f64,
    radius: impl Fn(f64) -> f64,
    contacts: impl Fn(f64) -> (f64, [f64; 2]),
) -> Case {
    let across = |angle: f64| {
        let normal = Vector3::new(-angle.sin(), angle.cos(), 0.0);
        SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(ORIGIN, normal, Z).unwrap())
    };
    Case {
        sides: [plane(ORIGIN, Z), side],
        ends: [across(0.0), across(sweep)],
        rails: [
            track(|t| turned(contacts(radius(t)).0, t * sweep, 0.0)),
            track(|t| {
                let [out, height] = contacts(radius(t)).1;
                turned(out, t * sweep, height)
            }),
        ],
    }
}

pub(super) fn in_cylinder(radius: f64) -> (f64, [f64; 2]) {
    (AROUND - radius, [AROUND, -radius])
}

fn circle() -> CircleCurve {
    CircleCurve::try_new(ORIGIN, Z, X, AROUND).unwrap()
}

fn arc(sweep: f64) -> BlendEdge {
    let [start, end] = [0.0, sweep].map(|angle| turned(AROUND, angle, 0.0));
    BlendEdge::arc(&circle(), start, end, RESOLUTION).unwrap()
}

#[track_caller]
pub(super) fn assert_proven(proof: Proof, law: &Interpolation, ends: [f64; 2]) {
    let proven = proof.unwrap();
    assert_eq!(proven.law, *law);
    let shown = proven.ends.unwrap();
    for (shown, expected) in shown.into_iter().zip(ends) {
        assert!((shown - expected).abs() < 1.0e-8, "{shown} for {expected}");
    }
}

#[test]
fn a_straight_edge_beside_a_cylinder_states_the_law_of_its_ball() {
    let edge = straight();
    let proof = beside_cylinder(linear).prove(edge);
    assert_proven(proof, &Interpolation::Linear, [2.0, 1.0]);
    let proof = beside_cylinder(smooth).prove(edge);
    assert_proven(proof, &Interpolation::Smooth, [2.0, 1.0]);
}

#[test]
fn a_border_at_a_linear_distance_beside_a_cylinder_is_no_linear_radius() {
    // A border on the plane at the distance `d` from the edge has the radius
    // `d - d²/40`, 0.025 off the line midway from the distance 3 to 1.
    let radius = |t: f64| {
        let distance = 3.0 - 2.0 * t;
        distance - distance * distance / 40.0
    };
    let proof = beside_cylinder(radius).prove(straight());
    assert_eq!(proof, Err(Unproven::OtherLaw));
}

#[test]
fn one_radius_beside_a_cylinder_states_no_law() {
    let proof = beside_cylinder(|_| 1.5).prove(straight());
    assert_eq!(proof, Err(Unproven::OneRadius));
}

#[test]
fn two_borders_of_different_radii_state_no_law() {
    let mut case = beside_cylinder(linear);
    case.rails[1] = beside_cylinder(|t| 2.5 - t).rails[1].clone();
    assert_eq!(case.prove(straight()), Err(Unproven::OtherLaw));
}

#[test]
fn a_blend_that_stops_before_the_end_of_an_edge_states_no_law() {
    let at = |y| Point3::new(AROUND, y, 0.0);
    let longer = BlendEdge::line(at(0.0), at(LENGTH + 1.0)).unwrap();
    let proof = beside_cylinder(linear).prove(longer);
    assert_eq!(proof, Err(Unproven::RailsStopShort));
}

#[test]
fn an_arc_between_a_plane_and_a_cylinder_states_its_law_over_the_arc_length() {
    // The second arc is the long way round its circle.
    for sweep in [FRAC_PI_2, 1.5 * PI] {
        let case = |radius: fn(f64) -> f64| along_arc(cylinder(Z), sweep, radius, in_cylinder);
        let edge = arc(sweep);
        let proof = case(linear).prove(edge);
        assert_proven(proof, &Interpolation::Linear, [2.0, 1.0]);
        let proof = case(smooth).prove(edge);
        assert_proven(proof, &Interpolation::Smooth, [2.0, 1.0]);
        let proof = case(linear).prove(edge.reversed());
        assert_proven(proof, &Interpolation::Linear, [1.0, 2.0]);
    }
}

#[test]
fn an_arc_between_a_plane_and_a_cone_states_the_law_of_its_ball() {
    // The cone widens by 0.5 for each millimetre below the plane.
    let slope = 0.5_f64;
    let size = 1.0_f64.hypot(slope);
    let down = Vector3::new(0.0, 0.0, -1.0);
    let cone = ConeSurface::try_new(ORIGIN, down, X, AROUND, 1.0, slope.atan()).unwrap();
    let contacts = |radius: f64| {
        // The centre lies `radius` below the plane and `radius` inside the cone.
        let out = AROUND + radius * slope - radius * size;
        let on_cone = [out + radius / size, -radius + radius * slope / size];
        (out, on_cone)
    };
    let side = SolvedSurfaceGeometry::Cone(cone);
    let case = along_arc(side, FRAC_PI_2, linear, contacts);
    assert_proven(
        case.prove(arc(FRAC_PI_2)),
        &Interpolation::Linear,
        [2.0, 1.0],
    );
}

#[test]
fn an_arc_beside_a_sphere_states_the_law_of_its_ball() {
    // The plane cuts the sphere 15 above its centre.
    let around = 25.0_f64;
    let center = Point3::new(0.0, 0.0, -15.0);
    let sphere = SphereSurface::try_new(center, Z, X, around).unwrap();
    let contacts = |radius: f64| {
        let height = 15.0 - radius;
        let out = ((around - radius).powi(2) - height * height).sqrt();
        let stretch = around / (around - radius);
        (out, [out * stretch, height * stretch - 15.0])
    };
    let side = SolvedSurfaceGeometry::Sphere(sphere);
    let case = along_arc(side, FRAC_PI_2, linear, contacts);
    assert_proven(
        case.prove(arc(FRAC_PI_2)),
        &Interpolation::Linear,
        [2.0, 1.0],
    );
}

#[test]
fn a_face_about_another_axis_than_the_arc_states_no_law() {
    let aside = Point3::new(0.5, 0.0, 0.0);
    let cylinder = CylinderSurface::try_new(aside, Z, X, AROUND).unwrap();
    let torus = TorusSurface::try_new(aside, Z, X, AROUND - 5.0, 5.0).unwrap();
    for side in [
        SolvedSurfaceGeometry::Cylinder(cylinder),
        SolvedSurfaceGeometry::Torus(torus),
    ] {
        let case = along_arc(side, FRAC_PI_2, linear, in_cylinder);
        assert_eq!(case.prove(arc(FRAC_PI_2)), Err(Unproven::NoRails));
    }
}

/// The radii of a chain of an arc and a straight edge that leaves it along its
/// tangent, each at a fraction of its edge.
struct Chain {
    on_arc: fn(f64) -> f64,
    on_line: fn(f64) -> f64,
}

const STRAIGHT: f64 = 15.0;
/// The part of the length of the chain that the arc takes.
const JOINT: f64 = AROUND * FRAC_PI_2 / (AROUND * FRAC_PI_2 + STRAIGHT);

impl Chain {
    fn prove(&self, reverse_line: bool) -> Proof {
        let mut geometry = crate::examples::unit_cube().unwrap().geometry;
        // The right face is the blend of the arc and the top face the blend of
        // the line. The front face is the plane above both, the bottom face
        // the cylinder, and the left face the plane that touches it.
        set_surface(&mut geometry, "#front", plane(ORIGIN, Z));
        set_surface(&mut geometry, "#bottom", cylinder(Z));
        let touching = plane(Point3::new(0.0, AROUND, 0.0), Y);
        set_surface(&mut geometry, "#left", touching);
        let elsewhere = plane(Point3::new(0.0, 0.0, -50.0), Z);
        set_surface(&mut geometry, "#back", elsewhere);
        let (on_arc, on_line) = (self.on_arc, self.on_line);
        let on_plane = track(|t| turned(AROUND - on_arc(t), t * FRAC_PI_2, 0.0));
        let on_cylinder = track(|t| turned(AROUND, t * FRAC_PI_2, -on_arc(t)));
        set_border(&mut geometry, ["#right", "#front"], &on_plane);
        set_border(&mut geometry, ["#right", "#bottom"], &on_cylinder);
        let on_plane = track(|t| Point3::new(-t * STRAIGHT, AROUND - on_line(t), 0.0));
        let on_side = track(|t| Point3::new(-t * STRAIGHT, AROUND, -on_line(t)));
        set_border(&mut geometry, ["#top", "#front"], &on_plane);
        set_border(&mut geometry, ["#top", "#left"], &on_side);

        let line = BlendEdge::line(
            Point3::new(0.0, AROUND, 0.0),
            Point3::new(-STRAIGHT, AROUND, 0.0),
        )
        .unwrap();
        let line = if reverse_line { line.reversed() } else { line };
        let blends = ["#right", "#top"].map(|name| named(&geometry, name));
        let rails = BlendRails::new(&geometry);
        rails
            .prove_chain(&blends, &[arc(FRAC_PI_2), line], RESOLUTION)
            .unwrap()
    }
}

#[test]
fn a_chain_states_a_linear_radius_over_its_whole_length() {
    let chain = Chain {
        on_arc: |t| 1.0 + 2.0 * JOINT * t,
        on_line: |t| 1.0 + 2.0 * (JOINT + (1.0 - JOINT) * t),
    };
    for reverse_line in [false, true] {
        let proof = chain.prove(reverse_line);
        assert_proven(proof, &Interpolation::Linear, [1.0, 3.0]);
    }
}

#[test]
fn a_chain_whose_radii_part_at_a_joint_or_turn_there_states_no_law() {
    let beyond: [fn(f64) -> f64; 2] = [
        // The radius steps up at the joint.
        |t| 1.5 + 2.0 * (JOINT + (1.0 - JOINT) * t),
        // The radius runs on from the joint at another rate.
        |t| 1.0 + 2.0 * JOINT + t,
    ];
    for on_line in beyond {
        let chain = Chain {
            on_arc: |t| 1.0 + 2.0 * JOINT * t,
            on_line,
        };
        assert_eq!(chain.prove(false), Err(Unproven::ChainLaw));
    }
}

/// Two blends below the plane at the height zero and inside the cylinder about
/// the Z axis, each from the first to the second angle of one of `spans`, with
/// the radius that `radius` gives for the angle.
fn on_one_circle(spans: [[f64; 2]; 2], radius: fn(f64) -> f64) -> Topology {
    let mut geometry = crate::examples::unit_cube().unwrap().geometry;
    set_surface(&mut geometry, "#front", plane(ORIGIN, Z));
    for side in ["#bottom", "#left"] {
        set_surface(&mut geometry, side, cylinder(Z));
    }
    let elsewhere = plane(Point3::new(0.0, 0.0, -50.0), Z);
    set_surface(&mut geometry, "#back", elsewhere);
    for ([from, to], [blend, side]) in spans
        .into_iter()
        .zip([["#right", "#bottom"], ["#top", "#left"]])
    {
        let angle = |t: f64| from + (to - from) * t;
        let on_plane = track(|t| turned(AROUND - radius(angle(t)), angle(t), 0.0));
        let on_side = track(|t| turned(AROUND, angle(t), -radius(angle(t))));
        set_border(&mut geometry, [blend, "#front"], &on_plane);
        set_border(&mut geometry, [blend, side], &on_side);
    }
    geometry
}

#[test]
fn a_chain_of_two_arcs_of_one_circle_states_its_law() {
    let angles = [0.0, FRAC_PI_2, 1.5 * PI];
    let [first, second] = [[angles[0], angles[1]], [angles[1], angles[2]]];
    // From 1 to 3 over both arcs.
    let geometry = on_one_circle([first, second], |angle| 1.0 + 2.0 * angle / (1.5 * PI));
    let rails = BlendRails::new(&geometry);
    let edges = [first, second].map(|ends| {
        let [start, end] = ends.map(|angle| turned(AROUND, angle, 0.0));
        BlendEdge::arc(&circle(), start, end, RESOLUTION).unwrap()
    });
    // The rails of the other arc come first for one of the two edges in each
    // order of the blends.
    for names in [["#right", "#top"], ["#top", "#right"]] {
        let blends = names.map(|name| named(&geometry, name));
        let proof = rails.prove_chain(&blends, &edges, RESOLUTION).unwrap();
        assert_proven(proof, &Interpolation::Linear, [1.0, 3.0]);
    }
}

#[test]
fn an_arc_whose_circle_has_blends_all_around_states_no_law() {
    let geometry = on_one_circle([[0.0, FRAC_PI_2], [FRAC_PI_2, 2.0 * PI]], |angle| {
        1.0 + angle / PI
    });
    let rails = BlendRails::new(&geometry);
    let blends = ["#right", "#top"].map(|name| named(&geometry, name));
    let proof = rails.prove(blends, arc(FRAC_PI_2), RESOLUTION).unwrap();
    assert_eq!(proof, Err(Unproven::BothArcs));
}

#[test]
fn a_chain_with_a_gap_or_without_an_end_states_no_law() {
    let geometry = beside_cylinder(linear).geometry();
    let rails = BlendRails::new(&geometry);
    let blends = [named(&geometry, "#right")];
    let at = |y| Point3::new(AROUND, y, 0.0);
    let line = |from, to| BlendEdge::line(at(from), at(to)).unwrap();
    let prove = |edges: &[BlendEdge]| rails.prove_chain(&blends, edges, RESOLUTION).unwrap();
    assert_eq!(
        prove(&[line(0.0, 4.0), line(5.0, 10.0)]),
        Err(Unproven::BrokenChain)
    );
    assert_eq!(
        prove(&[line(0.0, 4.0), line(4.0, 0.0)]),
        Err(Unproven::ClosedEdge)
    );
    assert_eq!(prove(&[]), Err(Unproven::EdgeUnread));
}

#[test]
fn a_face_of_the_cube_has_the_four_faces_beside_it() {
    let geometry = crate::examples::unit_cube().unwrap().geometry;
    let rails = BlendRails::new(&geometry);
    let right = named(&geometry, "#right");
    let beside = rails.neighbors(right);
    assert_eq!(beside.len(), 4);
    assert!(!beside.contains(right) && !beside.contains(named(&geometry, "#left")));
}
