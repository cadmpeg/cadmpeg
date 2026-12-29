// SPDX-License-Identifier: Apache-2.0
//! Faces of revolution with a coedge that carries no pcurve, written with the
//! parameter lines of their line and circle edges, the patch pcurves of their
//! other edges on a cylinder or a cone of circular section, and the pcurves that
//! their coedges state.

use crate::test_support::quadratic_arc;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, EllipseCurve, LineCurve,
};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, LoopId, PointId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;

use super::written;
use crate::loss::RhinoLossCode;

const HEIGHT: f64 = 20.0;
const RADIUS: f64 = 10.0;
const HALF_ANGLE: f64 = PI / 12.0;

fn id<T: TryFrom<String>>(kind: &str, key: &str) -> T
where
    T::Error: std::fmt::Debug,
{
    T::try_from(format!("test:band:{kind}#{key}")).expect("identity grammar")
}

#[derive(Clone, Copy)]
struct Support {
    slope: f64,
    ratio: f64,
}

impl Support {
    const CYLINDER: Self = Self {
        slope: 0.0,
        ratio: 1.0,
    };

    fn cone() -> Self {
        Self {
            slope: HALF_ANGLE.tan(),
            ratio: 1.0,
        }
    }

    fn radius(self, z: f64) -> f64 {
        RADIUS + z * self.slope
    }

    fn at(self, angle: f64, z: f64) -> Point3 {
        let radius = self.radius(z);
        Point3::new(radius * angle.cos(), radius * angle.sin(), z)
    }

    fn surface(self) -> SolvedSurfaceGeometry {
        let (origin, z, x) = (
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        if self.slope == 0.0 {
            SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(origin, z, x, RADIUS).expect("a cylinder"),
            )
        } else {
            SolvedSurfaceGeometry::Cone(
                ConeSurface::try_new(origin, z, x, RADIUS, self.ratio, self.slope.atan())
                    .expect("a cone"),
            )
        }
    }
}

fn sheet(support: Support, sense: Sense) -> CadIr {
    let mut ir = CadIr::empty();
    ir.geometry
        .bodies
        .push(Body::new(id("body", "band"), BodyKind::Sheet));
    ir.geometry.regions.push(Region::new(
        id("region", "band"),
        id("body", "band"),
        vec![id("shell", "band")],
    ));
    ir.geometry
        .shells
        .push(Shell::new(id("shell", "band"), id("region", "band")));
    ir.geometry.surfaces.push(Surface::new(
        id("surface", "band"),
        SurfaceGeometry::Solved(support.surface()),
    ));
    ir.geometry.faces.push(Face::new(
        id("face", "band"),
        id("shell", "band"),
        id("surface", "band"),
        sense,
        FaceLoops::unspecified(Vec::new()),
    ));
    ir
}

fn edge(
    ir: &mut CadIr,
    key: &str,
    curve: SolvedCurveGeometry,
    range: [f64; 2],
    ends: (&str, &str),
) {
    ir.geometry
        .curves
        .push(Curve::new(id("curve", key), CurveGeometry::Solved(curve)));
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(id("vertex", ends.0), id("vertex", ends.1))),
        ..Edge::new(
            id("edge", key),
            EdgeCarrier::new(Some(id::<CurveId>("curve", key)), Some(range))
                .expect("a bounded edge"),
        )
    });
}

fn vertex(ir: &mut CadIr, key: &str, at: Point3) {
    ir.geometry.points.push(Point::new(
        id::<PointId>("point", key),
        FinitePoint3::new(at).expect("a finite vertex"),
        None,
    ));
    ir.geometry
        .vertices
        .push(Vertex::new(id("vertex", key), id("point", key)));
}

fn line(from: Point3, to: Point3) -> (SolvedCurveGeometry, [f64; 2]) {
    let delta = to.vector_from(from);
    let length = delta.norm();
    (
        SolvedCurveGeometry::Line(
            LineCurve::try_new(from, delta.scale(1.0 / length)).expect("a line"),
        ),
        [0.0, length],
    )
}

fn arc(support: Support, z: f64) -> SolvedCurveGeometry {
    cadmpeg_test_support::model::xy_circle_at(Point3::new(0.0, 0.0, z), support.radius(z))
}

struct Rectangle<'a> {
    key: &'a str,
    angles: [f64; 2],
    heights: [f64; 2],
    clockwise: bool,
    chord: bool,
}

/// Adds `rectangle` to the face: the arcs at its two heights over its
/// angles and the generators at both angles, run counterclockwise about the
/// outward normal, or clockwise. With `chord`, the generator at the end
/// angle is the chord to the high arc's start instead, which no parameter
/// line holds.
fn add_rectangle(ir: &mut CadIr, support: Support, rectangle: &Rectangle<'_>) {
    let Rectangle {
        key,
        angles: [start, end],
        heights: [low, high],
        clockwise,
        chord,
    } = *rectangle;
    let corner = |index: usize| format!("{key}.{index}");
    let points = [
        support.at(start, low),
        support.at(end, low),
        support.at(if chord { start } else { end }, high),
        support.at(start, high),
    ];
    for (index, point) in points.iter().enumerate() {
        vertex(ir, &corner(index), *point);
    }
    let (right, right_range) = line(points[1], points[2]);
    let (left, left_range) = line(points[0], points[3]);
    let sides = [
        (
            "low",
            arc(support, low),
            [start, end],
            (0, 1),
            Sense::Forward,
        ),
        ("right", right, right_range, (1, 2), Sense::Forward),
        (
            "high",
            arc(support, high),
            [start, end],
            (3, 2),
            Sense::Reversed,
        ),
        ("left", left, left_range, (0, 3), Sense::Reversed),
    ];
    let mut ring = Vec::new();
    for (name, curve, range, (from, to), sense) in sides {
        let edge_key = format!("{key}.{name}");
        edge(ir, &edge_key, curve, range, (&corner(from), &corner(to)));
        let sense = match (clockwise, sense) {
            (true, Sense::Forward) => Sense::Reversed,
            (true, Sense::Reversed) => Sense::Forward,
            (false, sense) => sense,
        };
        ir.geometry.coedges.push(Coedge::new(
            id("coedge", &edge_key),
            id("loop", key),
            id::<EdgeId>("edge", &edge_key),
            id::<CoedgeId>("coedge", &edge_key),
            sense,
        ));
        ring.push(id::<CoedgeId>("coedge", &edge_key));
    }
    if clockwise {
        ring.reverse();
    }
    ir.geometry.loops.push(Loop {
        id: id::<LoopId>("loop", key),
        face: id("face", "band"),
        boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).expect("a ring")),
    });
    let face = &mut ir.geometry.faces[0];
    let mut loops = face.loops.stated().cloned().collect::<Vec<_>>();
    loops.push(id("loop", key));
    face.loops = FaceLoops::unspecified(loops);
}

fn face(support: Support, sense: Sense, rectangles: &[Rectangle<'_>]) -> CadIr {
    let mut ir = sheet(support, sense);
    for rectangle in rectangles {
        add_rectangle(&mut ir, support, rectangle);
    }
    let loops = ir.geometry.faces[0]
        .loops
        .stated()
        .cloned()
        .collect::<Vec<_>>();
    if let [first, rest @ ..] = loops.as_slice() {
        if !rest.is_empty() {
            ir.geometry.faces[0].loops = FaceLoops::classified(first.clone(), rest.to_vec());
        }
    }
    ir.finalize();
    ir
}

/// The counterclockwise outer loop over `angles` and the whole height.
fn outer(angles: [f64; 2]) -> Rectangle<'static> {
    Rectangle {
        key: "outer",
        angles,
        heights: [0.0, HEIGHT],
        clockwise: false,
        chord: false,
    }
}

fn assert_round_trip(label: &str, ir: &CadIr) {
    let (decoded, losses) = written(ir);
    assert!(
        !losses
            .iter()
            .any(|loss| loss.contains("span no parameter area")),
        "{label}: {losses:#?}"
    );
    assert_eq!(
        decoded.geometry.faces.len(),
        ir.geometry.faces.len(),
        "{label}: {losses:#?}"
    );
    cadmpeg_measure::test_support::round_trip::measures_agree(label, ir, &decoded)
        .expect("the round trip keeps its measured geometry");
    assert!(
        cadmpeg_check::validate::validate_neutral(&decoded)
            .expect("validate the neutral model")
            .is_ok(),
        "{label}"
    );
}

const OPEN_LOOP: &str = "does not close in the parameters of its surface";

const KEPT_OUT: &str = "test:band:face#band is not written, with the records only it uses: ";

fn assert_kept_out(label: &str, ir: &CadIr, reason: &str) {
    let (_, losses) = written(ir);
    assert!(
        losses.iter().any(|loss| loss.contains(reason)),
        "{label}: {losses:#?}"
    );
}

#[test]
fn a_band_across_the_seam_is_written() {
    let ir = face(
        Support::CYLINDER,
        Sense::Forward,
        &[outer([3.0 * FRAC_PI_2, 5.0 * FRAC_PI_2])],
    );
    assert_round_trip("band across the seam", &ir);
}

#[test]
fn a_half_cone_without_pcurves_is_written() {
    let ir = face(Support::cone(), Sense::Forward, &[outer([0.0, PI])]);
    assert_round_trip("half cone", &ir);
}

#[test]
fn a_band_with_a_hole_is_written() {
    let hole = Rectangle {
        key: "the.hole",
        angles: [-PI / 6.0, PI / 6.0],
        heights: [5.0, 15.0],
        clockwise: true,
        chord: false,
    };
    let ir = face(
        Support::CYLINDER,
        Sense::Forward,
        &[outer([3.0 * FRAC_PI_2, 5.0 * FRAC_PI_2]), hole],
    );
    assert_round_trip("band with a hole", &ir);
}

#[test]
fn a_full_cylinder_without_pcurves_is_written() {
    let mut ir = cadmpeg_test_support::solids::solid_cylinder();
    for edge in &mut ir.geometry.edges {
        if edge.param_range().is_none() {
            edge.carrier =
                EdgeCarrier::new(edge.curve().cloned(), Some([0.0, TAU])).expect("a bounded edge");
        }
    }
    assert_round_trip("full cylinder", &ir);
}

#[test]
fn a_face_with_a_chord_keeps_its_loss() {
    let mut loop_ = outer([0.0, PI]);
    loop_.chord = true;
    assert_kept_out(
        "chord",
        &face(Support::CYLINDER, Sense::Forward, &[loop_]),
        &format!("{KEPT_OUT}edge test:band:edge#outer.right: "),
    );
}

#[test]
fn a_cone_tip_keeps_its_loss() {
    let support = Support::cone();
    let apex = Point3::new(0.0, 0.0, -RADIUS / support.slope);
    let mut ir = sheet(support, Sense::Forward);
    vertex(&mut ir, "base", support.at(0.0, 0.0));
    vertex(&mut ir, "apex", apex);
    edge(
        &mut ir,
        "base",
        arc(support, 0.0),
        [0.0, TAU],
        ("base", "base"),
    );
    let (seam, seam_range) = line(support.at(0.0, 0.0), apex);
    edge(&mut ir, "seam", seam, seam_range, ("base", "apex"));
    let uses = [
        ("base", "base", Sense::Reversed, "base"),
        ("seam.down", "seam", Sense::Forward, "seam.up"),
        ("seam.up", "seam", Sense::Reversed, "seam.down"),
    ];
    close_band_loop(&mut ir, "tip", uses);
    assert_kept_out("cone tip", &ir, OPEN_LOOP);
}

#[test]
fn the_apex_of_a_cone_face_that_is_not_written_is_no_point_object() {
    let support = Support::cone();
    let mut ir = sheet(support, Sense::Forward);
    vertex(&mut ir, "base", support.at(0.0, 0.0));
    let apex = Point3::new(0.0, 0.0, -RADIUS / support.slope);
    vertex(&mut ir, "apex", apex);
    edge(
        &mut ir,
        "base",
        arc(support, 0.0),
        [0.0, TAU],
        ("base", "base"),
    );
    ir.geometry.loops.push(Loop {
        id: id::<LoopId>("loop", "apex"),
        face: id("face", "band"),
        boundary: LoopBoundary::Vertex {
            vertex: id("vertex", "apex"),
            pcurves: Vec::new(),
        },
    });
    close_band_loop(&mut ir, "base", [("base", "base", Sense::Reversed, "base")]);
    ir.geometry.faces[0].loops =
        FaceLoops::unspecified(vec![id("loop", "base"), id("loop", "apex")]);
    assert_kept_out("apex", &ir, OPEN_LOOP);
    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.points, [], "{losses:#?}");
    assert!(
        losses
            .iter()
            .any(|loss| loss.contains("test:band:vertex#apex")),
        "{losses:#?}"
    );
}

#[test]
fn a_bore_with_its_seam_used_both_ways_is_written() {
    const BORE_RADIUS: f64 = 4.0;
    const BORE_HEIGHT: f64 = 35.0;
    let origin = Point3::new(20.0, 15.0, 0.0);
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let reference = Vector3::new(0.817_868_193_157_977_2, 0.575_405_612_260_174, 0.0);
    let mut ir = sheet(Support::CYLINDER, Sense::Reversed);
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(origin, axis, reference, BORE_RADIUS).expect("a cylinder"),
    ));
    let seam_at = |z: f64| {
        Point3::new(
            origin.x + BORE_RADIUS * reference.x,
            origin.y + BORE_RADIUS * reference.y,
            z,
        )
    };
    vertex(&mut ir, "bottom", seam_at(0.0));
    vertex(&mut ir, "top", seam_at(BORE_HEIGHT));
    let circle = |z: f64| {
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(origin.x, origin.y, z),
                axis,
                reference,
                BORE_RADIUS,
            )
            .expect("a circle"),
        )
    };
    edge(
        &mut ir,
        "top",
        circle(BORE_HEIGHT),
        [0.0, TAU],
        ("top", "top"),
    );
    edge(
        &mut ir,
        "bottom",
        circle(0.0),
        [0.0, TAU],
        ("bottom", "bottom"),
    );
    let (seam, seam_range) = line(seam_at(0.0), seam_at(BORE_HEIGHT));
    edge(&mut ir, "seam", seam, seam_range, ("bottom", "top"));
    let uses = [
        ("top", "top", Sense::Forward, "top"),
        ("seam.down", "seam", Sense::Reversed, "seam.up"),
        ("bottom", "bottom", Sense::Reversed, "bottom"),
        ("seam.up", "seam", Sense::Forward, "seam.down"),
    ];
    close_band_loop(&mut ir, "bore", uses);
    let (_, losses) = written(&ir);
    assert!(
        !losses.iter().any(|loss| loss.contains("misses")),
        "bore: {losses:#?}"
    );
    assert_round_trip("bore", &ir);
}

fn tilted_cut(
    bulge: f64,
    height: f64,
    tilt: f64,
    spans: u32,
    [lo, hi]: [f64; 2],
) -> SolvedCurveGeometry {
    let point = |angle: f64, scale: f64| {
        let x = RADIUS * angle.cos() * scale;
        Point3::new(x, RADIUS * angle.sin() * scale, height + tilt * x)
    };
    let (knots, poles) = quadratic_arc(spans, [lo, hi], |angle, middle| match middle {
        Some(weight) => (point(angle, bulge / weight), weight),
        None => (point(angle, 1.0), 1.0),
    });
    let (points, weights) = poles.into_iter().unzip();
    SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(2, knots, points, Some(weights), false).expect("a NURBS curve"),
    )
}

const CUT: (f64, f64) = (15.0, 0.3);

fn half_cylinder_under_a_cut(bulge: f64) -> CadIr {
    let (height, tilt) = CUT;
    let top = |angle: f64| height + tilt * RADIUS * angle.cos();
    cylinder_under(
        PI,
        tilted_cut(bulge, height, tilt, 3, [0.0, PI]),
        [0.0, PI],
        [top(0.0), top(PI)],
    )
}

fn cylinder_under(end: f64, top: SolvedCurveGeometry, range: [f64; 2], heights: [f64; 2]) -> CadIr {
    support_under(Support::CYLINDER, end, top, range, heights)
}

fn support_under(
    support: Support,
    end: f64,
    top: SolvedCurveGeometry,
    range: [f64; 2],
    heights: [f64; 2],
) -> CadIr {
    let corners = [
        support.at(0.0, 0.0),
        support.at(end, 0.0),
        support.at(end, heights[1]),
        support.at(0.0, heights[0]),
    ];
    let sides = [
        (arc(support, 0.0), [0.0, end]),
        line(corners[1], corners[2]),
        (top, range),
        line(corners[0], corners[3]),
    ];
    four_sided(support.surface(), corners, sides)
}

/// A one-face sheet on `surface` between four corners, listed counterclockwise
/// from the start of the low side. The curves of the low, right, high and left
/// side run toward larger parameters.
fn four_sided(
    surface: SolvedSurfaceGeometry,
    corners: [Point3; 4],
    [low, right, high, left]: [(SolvedCurveGeometry, [f64; 2]); 4],
) -> CadIr {
    let mut ir = sheet(Support::CYLINDER, Sense::Forward);
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(surface);
    for (index, point) in corners.iter().enumerate() {
        vertex(&mut ir, &format!("cut.{index}"), *point);
    }
    let sides = [
        ("low", low, (0, 1), Sense::Forward),
        ("right", right, (1, 2), Sense::Forward),
        ("high", high, (3, 2), Sense::Reversed),
        ("left", left, (0, 3), Sense::Reversed),
    ];
    let mut ring = Vec::new();
    for (name, (curve, range), (from, to), sense) in sides {
        edge(
            &mut ir,
            name,
            curve,
            range,
            (&format!("cut.{from}"), &format!("cut.{to}")),
        );
        ir.geometry.coedges.push(Coedge::new(
            id("coedge", name),
            id("loop", "cut"),
            id::<EdgeId>("edge", name),
            id::<CoedgeId>("coedge", name),
            sense,
        ));
        ring.push(id::<CoedgeId>("coedge", name));
    }
    ir.geometry.loops.push(Loop {
        id: id::<LoopId>("loop", "cut"),
        face: id("face", "band"),
        boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).expect("a ring")),
    });
    ir.geometry.faces[0].loops = FaceLoops::unspecified(vec![id("loop", "cut")]);
    ir.finalize();
    ir
}

#[test]
fn a_half_cylinder_under_a_tilted_cut_is_written() {
    assert_round_trip("half cylinder under a cut", &half_cylinder_under_a_cut(1.0));
}

#[test]
fn a_half_cylinder_under_an_ellipse_is_written() {
    let (height, tilt) = CUT;
    let slant = tilt.hypot(1.0);
    let ellipse = EllipseCurve::try_new(
        Point3::new(0.0, 0.0, height),
        Vector3::new(-tilt / slant, 0.0, 1.0 / slant),
        Vector3::new(1.0 / slant, 0.0, tilt / slant),
        RADIUS * slant,
        RADIUS,
    )
    .expect("the section of the cylinder");
    let top = |angle: f64| height + tilt * RADIUS * angle.cos();
    let ir = cylinder_under(
        PI,
        SolvedCurveGeometry::Ellipse(ellipse),
        [0.0, PI],
        [top(0.0), top(PI)],
    );
    assert_round_trip("half cylinder under an ellipse", &ir);
}

/// The patch from the angle 0 to `end` between two latitudes of a torus with the
/// radii `major` and `minor`, or of a sphere where `major` is zero.
fn round_patch(major: f64, minor: f64, end: f64, [low, high]: [f64; 2]) -> CadIr {
    let outward = |angle: f64| Vector3::new(angle.cos(), angle.sin(), 0.0);
    let center = |angle: f64| Point3::new(0.0, 0.0, 0.0) + outward(angle).scale(major);
    let at = |angle: f64, latitude: f64| {
        let level = Vector3::new(0.0, 0.0, minor * latitude.sin());
        center(angle) + outward(angle).scale(minor * latitude.cos()) + level
    };
    let parallel = |latitude: f64| {
        let origin = Point3::new(0.0, 0.0, minor * latitude.sin());
        let radius = major + minor * latitude.cos();
        (
            cadmpeg_test_support::model::xy_circle_at(origin, radius),
            [0.0, end],
        )
    };
    let meridian = |angle: f64| {
        let axis = outward(angle - FRAC_PI_2);
        let circle = CircleCurve::try_new(center(angle), axis, outward(angle), minor);
        (
            SolvedCurveGeometry::Circle(circle.expect("a meridian")),
            [low, high],
        )
    };
    let surface = if major == 0.0 {
        cadmpeg_test_support::model::z_sphere(minor)
    } else {
        cadmpeg_test_support::model::z_torus(major, minor)
    };
    four_sided(
        surface,
        [at(0.0, low), at(end, low), at(end, high), at(0.0, high)],
        [parallel(low), meridian(end), parallel(high), meridian(0.0)],
    )
}

#[test]
fn a_patch_of_a_sphere_or_a_torus_without_pcurves_is_written() {
    for (label, major, latitudes) in [
        ("sphere", 0.0, [-0.5, 1.0]),
        ("torus", 30.0, [-0.5, 1.0]),
        ("inner side of a torus", 30.0, [2.0, 4.0]),
    ] {
        assert_round_trip(label, &round_patch(major, RADIUS, 2.0, latitudes));
    }
}

fn state_line(ir: &mut CadIr, key: &str, origin: [f64; 2], direction: [f64; 2]) {
    let line = cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(origin.into(), direction.into());
    let pcurve = id::<cadmpeg_ir::ids::PcurveId>("pcurve", key);
    ir.geometry
        .pcurves
        .push(cadmpeg_ir::geometry::pcurve::Pcurve {
            id: pcurve.clone(),
            geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
                line.expect("a parameter line"),
            ),
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(None, None, None),
        });
    let coedge = ir
        .geometry
        .coedges
        .iter_mut()
        .find(|coedge| coedge.id == id::<CoedgeId>("coedge", key))
        .expect("the coedge");
    coedge.pcurves = vec![cadmpeg_ir::topology::PcurveUse::new(pcurve)];
}

/// The high side as a spline follows no parameter line at its own parameters.
#[test]
fn a_stated_pcurve_stays_beside_the_computed_ones() {
    let mut ir = round_patch(0.0, RADIUS, 2.0, [-0.5, 1.0]);
    let high = ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == id::<CurveId>("curve", "high"))
        .expect("the high side");
    let spline = high
        .geometry
        .solved()
        .map(|curve| curve.to_nurbs([0.0, 2.0], 8));
    high.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        spline.expect("a solved curve").expect("a spline"),
    ));
    assert_kept_out(
        "no pcurve for the spline",
        &ir,
        &format!("{KEPT_OUT}edge test:band:edge#high: it follows no parallel and no meridian"),
    );
    state_line(&mut ir, "high", [0.0, 1.0], [1.0, 0.0]);
    ir.finalize();
    assert_round_trip("one stated pcurve on a sphere", &ir);
}

/// Half a turn of the upper half of a sphere, with a pole edge that states no
/// interval for its parameter line.
#[test]
fn a_pole_edge_without_an_interval_is_written() {
    let end = PI;
    let mut ir = round_patch(0.0, RADIUS, end, [0.0, FRAC_PI_2]);
    let pole = id::<EdgeId>("edge", "high");
    for edge in &mut ir.geometry.edges {
        if edge.id == pole {
            edge.carrier = EdgeCarrier::unbounded(None);
        }
        let ends = edge.ends.as_ref().expect("a bounded edge");
        let joined = |end: &cadmpeg_ir::ids::VertexId| {
            if *end == id("vertex", "cut.3") {
                id("vertex", "cut.2")
            } else {
                end.clone()
            }
        };
        edge.ends = Some(EdgeEnds::new(joined(&ends.start), joined(&ends.end)));
    }
    ir.geometry
        .vertices
        .retain(|vertex| vertex.id != id("vertex", "cut.3"));
    ir.geometry
        .points
        .retain(|point| point.id != id::<PointId>("point", "cut.3"));
    ir.geometry
        .curves
        .retain(|curve| curve.id != id::<CurveId>("curve", "high"));
    state_line(&mut ir, "low", [0.0, 0.0], [1.0, 0.0]);
    state_line(&mut ir, "right", [end, 0.0], [0.0, 1.0]);
    state_line(&mut ir, "high", [0.0, FRAC_PI_2], [1.0, 0.0]);
    state_line(&mut ir, "left", [0.0, 0.0], [0.0, 1.0]);
    ir.finalize();
    assert_round_trip("pole edge without an interval", &ir);
}

/// The generators of a cone turned by `turn` about its axis, against the arcs.
fn cone_with_turned_generators(turn: f64, radii: [f64; 2]) -> CadIr {
    let support = Support::cone();
    let heights = radii.map(|radius| (radius - RADIUS) / support.slope);
    let [low, high] = heights;
    let at = |angle: f64, z: f64| support.at(angle + turn, z);
    let corners = [at(0.0, low), at(PI, low), at(PI, high), at(0.0, high)];
    let sides = [
        (arc(support, low), [0.0, PI]),
        line(corners[1], corners[2]),
        (arc(support, high), [0.0, PI]),
        line(corners[0], corners[3]),
    ];
    four_sided(support.surface(), corners, sides)
}

#[test]
fn the_gap_of_two_edges_is_measured_with_the_radius_where_they_meet() {
    let near_the_apex = cone_with_turned_generators(5.0e-7, [1.0, 1.5]);
    let (decoded, losses) = written(&near_the_apex);
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:#?}");
    assert_kept_out(
        "a gap far from the apex",
        &cone_with_turned_generators(5.0e-8, [1000.0, 1001.0]),
        "from the end of the coedge before it in the parameters of its surface",
    );
}

#[test]
fn two_edges_meet_within_the_tolerance_of_the_edges() {
    let mut ir = face(Support::CYLINDER, Sense::Forward, &[outer([0.0, PI])]);
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let moved = CylinderSurface::try_new(Point3::new(0.0, -5.0e-5, 0.0), axis, reference, RADIUS);
    ir.geometry.surfaces[0].geometry =
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(moved.expect("a cylinder")));
    for edge in &mut ir.geometry.edges {
        edge.tolerance = cadmpeg_ir::scalar::PositiveLength::new(1.0e-4);
    }
    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:#?}");
}

fn cone_cut(height: f64, tilt: f64, spans: u32, [lo, hi]: [f64; 2]) -> SolvedCurveGeometry {
    let slope = Support::cone().slope;
    let half = (hi - lo) / (2.0 * f64::from(spans));
    let (scale, eccentricity) = (RADIUS + slope * height, slope * tilt);
    let point = |angle: f64, arc_weight: f64| {
        let (cos, sin) = (angle.cos(), angle.sin());
        let weight = arc_weight - eccentricity * cos;
        let x = scale * cos / weight;
        (
            Point3::new(x, scale * sin / weight, height + tilt * x),
            weight,
        )
    };
    let mut knots = vec![lo; 3];
    let mut points = Vec::new();
    let mut weights = Vec::new();
    for span in 0..spans {
        let start = lo + 2.0 * half * f64::from(span);
        for (at, arc_weight) in [(start, 1.0), (start + half, half.cos())] {
            let (position, weight) = point(at, arc_weight);
            points.push(position);
            weights.push(weight);
        }
        if span + 1 < spans {
            knots.extend([start + 2.0 * half; 2]);
        }
    }
    let (last, weight) = point(hi, 1.0);
    points.push(last);
    weights.push(weight);
    knots.extend([hi; 3]);
    SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(2, knots, points, Some(weights), false).expect("a NURBS curve"),
    )
}

fn half_cone_under_a_cut(support: Support) -> CadIr {
    let (height, tilt) = CUT;
    let slope = Support::cone().slope;
    let top = |angle: f64| {
        let cos = f64::cos(angle);
        height + tilt * cos * (RADIUS + slope * height) / (1.0 - slope * tilt * cos)
    };
    support_under(
        support,
        PI,
        cone_cut(height, tilt, 3, [0.0, PI]),
        [0.0, PI],
        [top(0.0), top(PI)],
    )
}

#[test]
fn a_half_cone_under_a_tilted_cut_is_written() {
    assert_round_trip(
        "half cone under a cut",
        &half_cone_under_a_cut(Support::cone()),
    );
}

/// On an elliptic cone a NURBS edge gets no patch pcurve, and the face keeps
/// its loss with that reason. The base is a NURBS circle, and the
/// generators at the angles zero and π lie on both cones.
#[test]
fn a_nurbs_edge_on_an_elliptic_cone_keeps_its_loss() {
    let mut ir = half_cone_under_a_cut(Support::cone());
    let low = ir
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id == id::<EdgeId>("edge", "low"))
        .and_then(|edge| edge.curve().cloned())
        .expect("the base edge's curve");
    let curve = ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == low)
        .expect("the base curve");
    curve.geometry = CurveGeometry::Solved(cone_cut(0.0, 0.0, 3, [0.0, PI]));
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(
        Support {
            ratio: 2.0,
            ..Support::cone()
        }
        .surface(),
    );
    assert_kept_out(
        "elliptic cone under a cut",
        &ir,
        ": its cone has an elliptic section",
    );
}

#[test]
fn a_nurbs_edge_off_the_cylinder_keeps_its_loss() {
    assert_kept_out(
        "edge off the cylinder",
        &half_cylinder_under_a_cut(1.01),
        &format!("{KEPT_OUT}edge test:band:edge#high: the projected pcurve misses its edge by "),
    );
}

#[test]
fn a_cylinder_side_under_a_closed_tilted_cut_is_written() {
    let support = Support::CYLINDER;
    let (height, tilt) = CUT;
    let top = height + tilt * RADIUS;
    let mut ir = sheet(support, Sense::Forward);
    vertex(&mut ir, "bottom", support.at(0.0, 0.0));
    vertex(&mut ir, "top", support.at(0.0, top));
    edge(
        &mut ir,
        "bottom",
        arc(support, 0.0),
        [0.0, TAU],
        ("bottom", "bottom"),
    );
    edge(
        &mut ir,
        "top",
        tilted_cut(1.0, height, tilt, 3, [0.0, TAU]),
        [0.0, TAU],
        ("top", "top"),
    );
    let (seam, seam_range) = line(support.at(0.0, 0.0), support.at(0.0, top));
    edge(&mut ir, "seam", seam, seam_range, ("bottom", "top"));
    let uses = [
        ("bottom", "bottom", Sense::Forward, "bottom"),
        ("seam.up", "seam", Sense::Forward, "seam.down"),
        ("top", "top", Sense::Reversed, "top"),
        ("seam.down", "seam", Sense::Reversed, "seam.up"),
    ];
    close_band_loop(&mut ir, "side", uses);
    assert_round_trip("cylinder side under a closed cut", &ir);
}

/// The fillet face `#8830` of `corpus/nist-pmi/step/nist_ctc_04_asme1_ap242-e1.stp`:
/// a reversed quarter of a cylinder of radius 5 between two generators, a
/// quarter circle at one end, and a polynomial cubic quarter circle at the
/// other, which is the face's highest height. The control points of its
/// patch pcurve reach past that height by rounding, and the patch grows to
/// hold them.
#[test]
fn a_fillet_whose_nurbs_edge_bounds_its_height_is_written() {
    let axis = Vector3::new(-0.499_722_453_518_434_03, -0.866_185_586_031_952_2, 0.0);
    let reference = Vector3::new(0.866_185_586_031_952_2, -0.499_722_453_518_434_03, 0.0);
    let mut ir = sheet(Support::CYLINDER, Sense::Reversed);
    ir.tolerances.linear =
        cadmpeg_ir::scalar::PositiveLength::new(0.005).expect("positive finite tolerance");
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(-116.522_440_346_5, 531.305_563_267_3, -5.0),
            axis,
            reference,
            5.0,
        )
        .expect("a cylinder"),
    ));
    let corners = [
        (
            "8774",
            Point3::new(-193.260_412_618_6, 388.287_523_982_5, -5.0),
        ),
        (
            "8313",
            Point3::new(-197.591_340_548_9, 390.786_136_249_9, 0.0),
        ),
        (
            "8322",
            Point3::new(-126.070_515_311_6, 514.755_566_661_2, 0.0),
        ),
        (
            "8808",
            Point3::new(-121.739_587_381_4, 512.256_954_393_7, -5.0),
        ),
    ];
    for (key, point) in corners {
        vertex(&mut ir, key, point);
    }
    let poles = [
        (-193.260_412_618_6, 388.287_523_982_5, -5.0),
        (-193.260_412_618_6, 388.287_523_982_5, -4.345_501_530_5),
        (-193.373_135_080_2, 388.352_556_171_8, -3.691_260_578_2),
        (-193.807_034_674_5, 388.602_882_860_9, -2.481_905_098_1),
        (-194.128_041_086_2, 388.788_078_867_6, -1.927_266_400_1),
        (-194.929_782_994_9, 389.250_622_276_5, -1.001_665_788),
        (-195.410_203_040_6, 389.527_787_687_5, -0.631_068_058_2),
        (-196.457_729_325_8, 390.132_129_775_1, -0.130_136_616_7),
        (-197.024_423_408_5, 390.459_068_668_9, 0.0),
        (-197.591_340_548_9, 390.786_136_249_9, 0.0),
    ]
    .map(|(x, y, z)| Point3::new(x, y, z));
    let (half, quarter) = (3.926_990_817, 1.963_495_408_5);
    let knots = [
        [-half; 4].as_slice(),
        &[-quarter; 2],
        &[0.0; 2],
        &[quarter; 2],
        &[half; 4],
    ]
    .concat();
    let edges = [
        (
            "8327",
            SolvedCurveGeometry::Line(
                LineCurve::try_new(
                    Point3::new(-116.522_440_346_5, 531.305_563_267_3, 0.0),
                    axis,
                )
                .expect("a line"),
            ),
            [19.106_755_957_019_33, 162.227_851_953_125_22],
            ("8322", "8313"),
        ),
        (
            "8820",
            SolvedCurveGeometry::Circle(
                CircleCurve::try_new(
                    Point3::new(-126.070_515_311_6, 514.755_566_661_2, -5.0),
                    axis,
                    reference,
                    5.0,
                )
                .expect("a circle"),
            ),
            [0.0, FRAC_PI_2],
            ("8808", "8322"),
        ),
        (
            "8813",
            SolvedCurveGeometry::Line(
                LineCurve::try_new(Point3::new(-120.0, 515.272_239_188_1, -5.0), axis)
                    .expect("a line"),
            ),
            [3.481_107_101_033_541_7, 146.602_203_097_002_87],
            ("8808", "8774"),
        ),
        (
            "8795",
            SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(3, knots, poles.to_vec(), None, false)
                    .expect("a NURBS curve"),
            ),
            [-half, half],
            ("8774", "8313"),
        ),
    ];
    for (key, curve, range, ends) in edges {
        edge(&mut ir, key, curve, range, ends);
    }
    let uses = [
        ("8822", "8327", Sense::Reversed),
        ("8821", "8820", Sense::Reversed),
        ("8814", "8813", Sense::Forward),
        ("8806", "8795", Sense::Forward),
    ];
    let mut ring = Vec::new();
    for (key, edge_key, sense) in uses {
        ir.geometry.coedges.push(Coedge::new(
            id("coedge", key),
            id("loop", "fillet"),
            id::<EdgeId>("edge", edge_key),
            id::<CoedgeId>("coedge", key),
            sense,
        ));
        ring.push(id::<CoedgeId>("coedge", key));
    }
    ir.geometry.loops.push(Loop {
        id: id::<LoopId>("loop", "fillet"),
        face: id("face", "band"),
        boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).expect("a ring")),
    });
    ir.geometry.faces[0].loops = FaceLoops::unspecified(vec![id("loop", "fillet")]);
    ir.finalize();
    let (_, losses) = written(&ir);
    assert!(
        !losses
            .iter()
            .any(|loss| loss.contains("leaves its NURBS surface parameter domain")),
        "{losses:#?}"
    );
    assert_round_trip("fillet", &ir);
}

#[test]
fn a_half_cylinder_with_a_pcurve_on_one_coedge_is_written() {
    let mut ir = half_cylinder_under_a_cut(1.0);
    state_line(&mut ir, "low", [0.0, 0.0], [1.0, 0.0]);
    ir.finalize();
    assert_round_trip("one stated pcurve", &ir);
}

#[test]
fn a_taken_patch_pcurve_identity_keeps_the_face_out() {
    let mut ir = half_cylinder_under_a_cut(1.0);
    let taken = id::<cadmpeg_ir::ids::PcurveId>("pcurve", "high.analytic");
    ir.geometry
        .pcurves
        .push(cadmpeg_ir::geometry::pcurve::Pcurve {
            id: taken.clone(),
            geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs {
                nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                    1,
                    vec![0.0, 0.0, PI, PI],
                    vec![
                        cadmpeg_ir::math::Point2::new(0.0, 0.0),
                        cadmpeg_ir::math::Point2::new(PI, 0.0),
                    ],
                    None,
                    false,
                )
                .expect("a pcurve"),
            },
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(None, None, None),
        });
    let mut other = ir.geometry.faces[0].clone();
    other.id = id("face", "other");
    other.sense = Sense::Reversed;
    other.loops = FaceLoops::unspecified(vec![id("loop", "other")]);
    ir.geometry.faces.push(other);
    ir.geometry.coedges.push(Coedge {
        pcurves: vec![cadmpeg_ir::topology::PcurveUse {
            isoparametric: Some(true),
            ..cadmpeg_ir::topology::PcurveUse::new(taken)
        }],
        ..Coedge::new(
            id("coedge", "other"),
            id("loop", "other"),
            id::<EdgeId>("edge", "low"),
            id::<CoedgeId>("coedge", "other"),
            Sense::Reversed,
        )
    });
    ir.geometry.loops.push(Loop {
        id: id::<LoopId>("loop", "other"),
        face: id("face", "other"),
        boundary: LoopBoundary::Ring(
            LoopRing::new(vec![id::<CoedgeId>("coedge", "other")], Vec::new()).expect("a ring"),
        ),
    });
    ir.finalize();
    assert_kept_out(
        "taken identity",
        &ir,
        &format!(
            "{KEPT_OUT}edge test:band:edge#high: the identity test:band:pcurve#high.analytic of its patch pcurve is taken"
        ),
    );
}

#[test]
fn a_nurbs_chord_through_the_axis_keeps_the_face_out() {
    let (height, tilt) = CUT;
    let top = |angle: f64| height + tilt * RADIUS * angle.cos();
    let chord = SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, PI, PI],
            vec![
                Support::CYLINDER.at(0.0, top(0.0)),
                Support::CYLINDER.at(PI, top(PI)),
            ],
            None,
            false,
        )
        .expect("a NURBS curve"),
    );
    assert_kept_out(
        "chord through the axis",
        &cylinder_under(PI, chord, [0.0, PI], [top(0.0), top(PI)]),
        &format!(
            "{KEPT_OUT}edge test:band:edge#high: the edge has a piece that keeps a control polygon about or through the axis"
        ),
    );
}

/// A one-face sheet on `surface` bounded by two closed circle edges about
/// the z axis, each with one vertex at the circle's start. `low` and `high`
/// give each circle's height, radius and the angle of its vertex. The low
/// ring runs counterclockwise about the axis and the high ring clockwise,
/// or counterclockwise too where `same_way`.
pub(super) fn band_between(
    surface: SolvedSurfaceGeometry,
    low: [f64; 3],
    high: [f64; 3],
    same_way: bool,
) -> CadIr {
    let mut ir = sheet(Support::CYLINDER, Sense::Forward);
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(surface);
    let rings = [
        ("low", low, Sense::Forward),
        (
            "high",
            high,
            if same_way {
                Sense::Forward
            } else {
                Sense::Reversed
            },
        ),
    ];
    for (key, [height, radius, angle], sense) in rings {
        let reference = Vector3::new(angle.cos(), angle.sin(), 0.0);
        vertex(
            &mut ir,
            key,
            Point3::new(radius * reference.x, radius * reference.y, height),
        );
        let circle = CircleCurve::try_new(
            Point3::new(0.0, 0.0, height),
            Vector3::new(0.0, 0.0, 1.0),
            reference,
            radius,
        )
        .expect("a ring");
        edge(
            &mut ir,
            key,
            SolvedCurveGeometry::Circle(circle),
            [0.0, TAU],
            (key, key),
        );
        ir.geometry.coedges.push(Coedge::new(
            id("coedge", key),
            id("loop", key),
            id::<EdgeId>("edge", key),
            id::<CoedgeId>("coedge", key),
            sense,
        ));
        ir.geometry.loops.push(Loop {
            id: id::<LoopId>("loop", key),
            face: id("face", "band"),
            boundary: LoopBoundary::Ring(
                LoopRing::new(vec![id::<CoedgeId>("coedge", key)], Vec::new()).expect("a ring"),
            ),
        });
    }
    ir.geometry.faces[0].loops =
        FaceLoops::unspecified(vec![id("loop", "low"), id("loop", "high")]);
    ir.finalize();
    ir
}

fn band(support: Support, turn: f64) -> CadIr {
    band_between(
        support.surface(),
        [0.0, support.radius(0.0), 0.0],
        [HEIGHT, support.radius(HEIGHT), turn],
        false,
    )
}

fn renamed(band: &CadIr, kind: &str, ring: &str, key: &str) -> CadIr {
    let mut ir = band.clone();
    let geometry = &mut ir.geometry;
    match kind {
        "curve" => {
            let (from, to) = (id::<CurveId>("curve", ring), id::<CurveId>("curve", key));
            for curve in geometry.curves.iter_mut().filter(|curve| curve.id == from) {
                curve.id = to.clone();
            }
            for edge in &mut geometry.edges {
                if edge.carrier.curve() == Some(&from) {
                    edge.carrier = EdgeCarrier::new(Some(to.clone()), Some([0.0, TAU]))
                        .expect("a bounded edge");
                }
            }
        }
        "edge" => {
            let (from, to) = (id::<EdgeId>("edge", ring), id::<EdgeId>("edge", key));
            for edge in geometry.edges.iter_mut().filter(|edge| edge.id == from) {
                edge.id = to.clone();
            }
            for coedge in geometry
                .coedges
                .iter_mut()
                .filter(|coedge| coedge.edge == from)
            {
                coedge.edge = to.clone();
            }
        }
        _ => panic!("no {kind} records in the test band"),
    }
    ir.finalize();
    ir
}

fn with_other_face(band: &CadIr, edge: &str, coedge: &str, pcurve: Option<&str>) -> CadIr {
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
    use cadmpeg_ir::topology::PcurveUse;

    let mut ir = band.clone();
    let mut other = ir.geometry.faces[0].clone();
    other.id = id("face", "other");
    other.sense = Sense::Reversed;
    other.loops = FaceLoops::unspecified(vec![id("loop", "other")]);
    ir.geometry.faces.push(other);
    let pcurves = pcurve.map_or_else(Vec::new, |key| {
        ir.geometry.pcurves.push(Pcurve {
            id: id("pcurve", key),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(
                    cadmpeg_ir::math::Point2::new(0.0, 0.0),
                    cadmpeg_ir::math::Point2::new(1.0, 0.0),
                )
                .expect("a line"),
            ),
            metadata: PcurveMetadata::general(
                None,
                Some(cadmpeg_ir::scalar::FiniteVector::new([0.0, TAU]).expect("a range")),
                None,
            ),
        });
        vec![PcurveUse::new(id("pcurve", key))]
    });
    ir.geometry.coedges.push(Coedge {
        pcurves,
        ..Coedge::new(
            id("coedge", coedge),
            id("loop", "other"),
            id::<EdgeId>("edge", edge),
            id::<CoedgeId>("coedge", coedge),
            Sense::Reversed,
        )
    });
    ir.geometry.loops.push(Loop {
        id: id::<LoopId>("loop", "other"),
        face: id("face", "other"),
        boundary: LoopBoundary::Ring(
            LoopRing::new(vec![id::<CoedgeId>("coedge", coedge)], Vec::new()).expect("a ring"),
        ),
    });
    ir.finalize();
    ir
}

pub(super) fn reversed(mut ir: CadIr) -> CadIr {
    ir.geometry.faces[0].sense = Sense::Reversed;
    for coedge in &mut ir.geometry.coedges {
        coedge.sense = match coedge.sense {
            Sense::Forward => Sense::Reversed,
            Sense::Reversed => Sense::Forward,
        };
    }
    ir.finalize();
    ir
}

fn close_band_loop<'a>(
    ir: &mut CadIr,
    name: &str,
    uses: impl IntoIterator<Item = (&'a str, &'a str, Sense, &'a str)>,
) {
    let mut ring = Vec::new();
    for (key, edge_key, sense, partner) in uses {
        ir.geometry.coedges.push(Coedge::new(
            id("coedge", key),
            id("loop", name),
            id::<EdgeId>("edge", edge_key),
            id::<CoedgeId>("coedge", partner),
            sense,
        ));
        ring.push(id::<CoedgeId>("coedge", key));
    }
    ir.geometry.loops.push(Loop {
        id: id::<LoopId>("loop", name),
        face: id("face", "band"),
        boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).expect("a ring")),
    });
    ir.geometry.faces[0].loops = FaceLoops::unspecified(vec![id("loop", name)]);
    ir.finalize();
}

#[track_caller]
fn assert_no_loss_of(label: &str, ir: &CadIr, code: RhinoLossCode) {
    let (_, losses) = written(ir);
    let code = code.kind().to_string();
    assert!(
        !losses.iter().any(|loss| loss.starts_with(&code)),
        "{label}: {losses:#?}"
    );
}

#[track_caller]
fn assert_written_with_loss(label: &str, ir: &CadIr, code: RhinoLossCode, fragments: &[&str]) {
    assert_round_trip(label, ir);
    let (_, losses) = written(ir);
    let code = code.kind().to_string();
    assert!(
        losses.iter().any(|loss| loss.starts_with(&code)
            && fragments.iter().all(|fragment| loss.contains(fragment))),
        "{label}: {losses:#?}"
    );
}

fn assert_seamed(label: &str, ir: &CadIr, [first, second]: [&str; 2]) {
    let added = format!(
        "is written with the seam edge test:band:edge#band.seam, the generator line between \
         its ring vertices test:band:vertex#{first} and test:band:vertex#{second}"
    );
    assert_written_with_loss(label, ir, RhinoLossCode::WriterSeamEdgeAdded, &[&added]);
}

fn assert_unseamed(label: &str, ir: &CadIr, reason: &str) {
    assert_kept_out(label, ir, reason);
    assert_no_loss_of(label, ir, RhinoLossCode::WriterSeamEdgeAdded);
}

#[test]
fn a_cylinder_band_is_written_with_a_seam_edge() {
    assert_seamed(
        "cylinder band",
        &band(Support::CYLINDER, 0.0),
        ["low", "high"],
    );
}

#[test]
fn a_reversed_band_is_written_with_a_seam_edge() {
    for (label, support) in [
        ("reversed cylinder band", Support::CYLINDER),
        ("reversed cone band", Support::cone()),
    ] {
        assert_seamed(label, &reversed(band(support, 0.0)), ["low", "high"]);
    }
}

#[test]
fn a_band_listed_from_its_upper_ring_is_written_with_a_seam_edge() {
    for (label, mut ir) in [
        ("upper ring first", band(Support::CYLINDER, 0.0)),
        (
            "reversed, upper ring first",
            reversed(band(Support::cone(), 0.0)),
        ),
    ] {
        ir.geometry.faces[0].loops =
            FaceLoops::unspecified(vec![id("loop", "high"), id("loop", "low")]);
        assert_seamed(label, &ir, ["high", "low"]);
    }
}

#[test]
fn a_band_whose_ring_vertices_lie_on_two_generators_keeps_its_loss() {
    for turn in [PI, FRAC_PI_2] {
        assert_unseamed(
            &format!("band turned by {turn}"),
            &band(Support::CYLINDER, turn),
            OPEN_LOOP,
        );
    }
}

#[test]
fn a_band_whose_rings_run_the_same_way_keeps_its_loss() {
    let support = Support::CYLINDER;
    let ir = band_between(
        support.surface(),
        [0.0, support.radius(0.0), 0.0],
        [HEIGHT, support.radius(HEIGHT), 0.0],
        true,
    );
    assert_unseamed("rings the same way", &ir, OPEN_LOOP);
}

#[test]
fn a_band_whose_seam_leaves_the_surface_keeps_its_loss() {
    let mut ir = band(Support::CYLINDER, 0.0);
    let point = ir
        .geometry
        .points
        .iter_mut()
        .find(|point| point.id == id::<PointId>("point", "high"))
        .expect("the high vertex point");
    point.set_position(FinitePoint3::new(Point3::new(RADIUS + 0.5, 0.0, HEIGHT)).expect("a point"));
    assert_unseamed("seam off the surface", &ir, OPEN_LOOP);
}

#[test]
fn a_band_whose_seam_identity_is_taken_keeps_its_loss() {
    let band = band(Support::CYLINDER, 0.0);
    let mut cases = vec![
        (
            "curve".to_owned(),
            renamed(&band, "curve", "low", "band.seam"),
        ),
        (
            "edge".to_owned(),
            renamed(&band, "edge", "low", "band.seam"),
        ),
    ];
    for key in ["band.seam-forward", "band.seam-reversed"] {
        cases.push((
            format!("coedge {key}"),
            with_other_face(&band, "low", key, None),
        ));
    }
    for key in ["band.seam-forward", "band.seam-reversed", "low", "high"] {
        let pcurve = format!("{key}.analytic");
        cases.push((
            format!("pcurve {pcurve}"),
            with_other_face(&band, "low", "other", Some(&pcurve)),
        ));
    }
    for (label, ir) in cases {
        assert_unseamed(
            &format!("taken {label}"),
            &ir,
            &format!("{KEPT_OUT}the loop of coedge test:band:coedge#low {OPEN_LOOP}"),
        );
    }
}

#[test]
fn a_band_whose_ring_states_a_vertex_use_keeps_its_loss() {
    let mut ir = band(Support::CYLINDER, 0.0);
    let ring = ir
        .geometry
        .loops
        .iter_mut()
        .find(|loop_| loop_.id == id::<LoopId>("loop", "low"))
        .expect("the low loop");
    ring.boundary = LoopBoundary::Ring(
        LoopRing::new(
            vec![id::<CoedgeId>("coedge", "low")],
            vec![cadmpeg_ir::topology::AnchoredVertexUse::new(
                id("vertex", "low"),
                id("coedge", "low"),
            )],
        )
        .expect("a ring"),
    );
    assert_unseamed("ring with a vertex use", &ir, OPEN_LOOP);
}

#[test]
fn sphere_patch_under_a_tilted_circle_is_written() {
    use cadmpeg_ir::geometry::analytic::SphereSurface;

    let origin = Point3::new(0.0, 0.0, 0.0);
    let z = Vector3::new(0.0, 0.0, 1.0);
    let x = Vector3::new(1.0, 0.0, 0.0);
    let sphere = SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(origin, z, x, RADIUS).expect("sphere"),
    );
    let v0 = PI / 6.0;
    let tilt = PI / 6.0;
    let r = RADIUS * v0.cos();
    let center = Point3::new(
        0.0,
        -RADIUS * v0.sin() * tilt.sin(),
        RADIUS * v0.sin() * tilt.cos(),
    );
    let normal = Vector3::new(0.0, -tilt.sin(), tilt.cos());
    let top = CircleCurve::try_new(center, normal, x, r).expect("tilted circle");
    let p_start = Point3::new(r, center.y, center.z);
    let u0 = p_start.y.atan2(p_start.x);
    let v_start = (p_start.z / RADIUS).asin();
    let v_end = v0 + tilt;
    let corners = [
        Point3::new(RADIUS * u0.cos(), RADIUS * u0.sin(), 0.0),
        Point3::new(0.0, RADIUS, 0.0),
        Point3::new(0.0, RADIUS * v_end.cos(), RADIUS * v_end.sin()),
        p_start,
    ];
    let equator = CircleCurve::try_new(origin, z, x, RADIUS).expect("equator");
    let meridian_at = |u: f64| {
        let normal = Vector3::new(u.sin(), -u.cos(), 0.0);
        let x_axis = Vector3::new(u.cos(), u.sin(), 0.0);
        CircleCurve::try_new(origin, normal, x_axis, RADIUS).expect("meridian")
    };
    let sides = [
        (SolvedCurveGeometry::Circle(equator), [u0, FRAC_PI_2]),
        (
            SolvedCurveGeometry::Circle(meridian_at(FRAC_PI_2)),
            [0.0, v_end],
        ),
        (SolvedCurveGeometry::Circle(top), [0.0, FRAC_PI_2]),
        (SolvedCurveGeometry::Circle(meridian_at(u0)), [0.0, v_start]),
    ];
    let ir = four_sided(sphere, corners, sides);
    assert_round_trip("sphere patch under a tilted circle", &ir);
}

mod apex;
