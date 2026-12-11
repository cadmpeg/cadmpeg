// SPDX-License-Identifier: Apache-2.0
//! Faces on cylinders and cones whose coedges carry no pcurve, written with
//! the parameter lines of their line and circle edges and the patch pcurves
//! of their NURBS edges on a cylinder or a cone of circular section.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, LineCurve, TorusSurface,
};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, LoopId, PointId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::CadIr;

use super::written;
use crate::loss::RhinoLossCode;

/// The band's height in millimetres.
const HEIGHT: f64 = 20.0;
/// The radius of each support at height 0.
const RADIUS: f64 = 10.0;
/// The half angle of the test cone, 15 degrees.
const HALF_ANGLE: f64 = PI / 12.0;

fn id<T: TryFrom<String>>(kind: &str, key: &str) -> T
where
    T::Error: std::fmt::Debug,
{
    T::try_from(format!("test:band:{kind}#{key}")).expect("identity grammar")
}

/// A support about the z axis through the origin: its radius at height `z`
/// grows by `slope` per unit of height, and its second axis is scaled by
/// `ratio`.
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

/// A document with one sheet body of one face on `support`, with no loop.
fn sheet(support: Support, sense: Sense) -> CadIr {
    let mut ir = CadIr::empty();
    ir.geometry.bodies.push(Body {
        id: id("body", "band"),
        kind: BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.geometry.regions.push(Region::new(
        id("region", "band"),
        id("body", "band"),
        vec![id("shell", "band")],
    ));
    ir.geometry
        .shells
        .push(Shell::new(id("shell", "band"), id("region", "band")));
    ir.geometry.surfaces.push(Surface {
        id: id("surface", "band"),
        geometry: SurfaceGeometry::Solved(support.surface()),
        source_object: None,
    });
    ir.geometry.faces.push(Face {
        id: id("face", "band"),
        shell: id("shell", "band"),
        surface: id("surface", "band"),
        sense,
        loops: FaceLoops::unspecified(Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    });
    ir
}

/// The edge `key` on `curve` over `range`, from vertex `ends.0` to `ends.1`.
fn edge(
    ir: &mut CadIr,
    key: &str,
    curve: SolvedCurveGeometry,
    range: [f64; 2],
    ends: (&str, &str),
) {
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: id("curve", key),
        geometry: CurveGeometry::Solved(curve),
        source_object: None,
    });
    ir.geometry.edges.push(Edge {
        id: id("edge", key),
        carrier: EdgeCarrier::new(Some(id::<CurveId>("curve", key)), Some(range))
            .expect("a bounded edge"),
        ends: Some(EdgeEnds::new(id("vertex", ends.0), id("vertex", ends.1))),
        tolerance: None,
    });
}

fn vertex(ir: &mut CadIr, key: &str, at: Point3) {
    ir.geometry.points.push(Point::new(
        id::<PointId>("point", key),
        FinitePoint3::new(at).expect("a finite vertex"),
        None,
    ));
    ir.geometry.vertices.push(Vertex {
        id: id("vertex", key),
        point: id("point", key),
        tolerance: None,
    });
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
    SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, z),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            support.radius(z),
        )
        .expect("an arc"),
    )
}

/// One rectangular loop of the face in its parameters.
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
        ir.geometry.coedges.push(Coedge {
            id: id("coedge", &edge_key),
            owner_loop: id("loop", key),
            edge: id::<EdgeId>("edge", &edge_key),
            radial_next: id::<CoedgeId>("coedge", &edge_key),
            sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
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

/// A face on `support` with `sense` and the loops `rectangles`.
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

/// Writes `ir`, reads it back, and checks that every face is written and
/// reads back with the measured geometry of the source.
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
        cadmpeg_ir::validate_neutral(&decoded)
            .expect("validate the neutral model")
            .is_ok(),
        "{label}"
    );
}

/// The reason a face whose parameter lines and patch pcurves do not cover
/// its boundary is not written.
const UNCOVERED: &str = "its pcurves span no parameter area of its surface";

/// The start of the loss of the face `test:band:face#band` that is not
/// written for `reason`.
const KEPT_OUT: &str = "test:band:face#band is not written, with the records only it uses: ";

fn assert_kept_out(label: &str, ir: &CadIr, reason: &str) {
    let (_, losses) = written(ir);
    assert!(
        losses.iter().any(|loss| loss.contains(reason)),
        "{label}: {losses:#?}"
    );
}

#[test]
fn a_half_cylinder_without_pcurves_is_written() {
    let ir = face(Support::CYLINDER, Sense::Forward, &[outer([0.0, PI])]);
    assert_round_trip("half cylinder", &ir);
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

/// A band across the seam with a hole across the seam: the inner loop runs
/// clockwise, and both loops take one window of the angle.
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

/// A face whose normal points to the axis: its loop runs clockwise about
/// the support's outward normal.
#[test]
fn a_reversed_face_without_pcurves_is_written() {
    let mut loop_ = outer([0.0, PI]);
    loop_.clockwise = true;
    let ir = face(Support::CYLINDER, Sense::Reversed, &[loop_]);
    assert_round_trip("reversed half cylinder", &ir);
}

/// The shared solid cylinder, a side face bounded by two closed circles and
/// a seam used twice, with each circle edge stating its one turn.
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

/// A face whose boundary holds a chord, which no parameter line of the
/// cylinder holds, keeps its loss.
#[test]
fn a_face_with_a_chord_keeps_its_loss() {
    let mut loop_ = outer([0.0, PI]);
    loop_.chord = true;
    assert_kept_out(
        "chord",
        &face(Support::CYLINDER, Sense::Forward, &[loop_]),
        UNCOVERED,
    );
}

/// On an elliptic cone a circle is no parameter line, so the face keeps its
/// loss.
#[test]
fn a_face_on_an_elliptic_cone_keeps_its_loss() {
    let elliptic = Support {
        ratio: 2.0,
        ..Support::cone()
    };
    let mut ir = sheet(elliptic, Sense::Forward);
    add_rectangle(&mut ir, Support::cone(), &outer([0.0, PI]));
    ir.finalize();
    assert_kept_out("elliptic cone", &ir, UNCOVERED);
}

/// A cone tip bounded by one closed circle and a seam to the apex has no
/// loop that closes in the parameter plane without a trim along the apex,
/// so it keeps its loss.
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
    let mut ring = Vec::new();
    for (key, edge_key, sense, partner) in uses {
        ir.geometry.coedges.push(Coedge {
            id: id("coedge", key),
            owner_loop: id("loop", "tip"),
            edge: id::<EdgeId>("edge", edge_key),
            radial_next: id::<CoedgeId>("coedge", partner),
            sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
        ring.push(id::<CoedgeId>("coedge", key));
    }
    ir.geometry.loops.push(Loop {
        id: id::<LoopId>("loop", "tip"),
        face: id("face", "band"),
        boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).expect("a ring")),
    });
    ir.geometry.faces[0].loops = FaceLoops::unspecified(vec![id("loop", "tip")]);
    ir.finalize();
    assert_kept_out("cone tip", &ir, UNCOVERED);
}

/// A bore through a block, as a STEP file states it: a reversed cylinder
/// face of radius 4 and height 35 whose loop runs the top circle, the seam
/// down, the bottom circle backwards and the seam up, with no pcurves.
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
    let mut ring = Vec::new();
    for (key, edge_key, sense, partner) in uses {
        ir.geometry.coedges.push(Coedge {
            id: id("coedge", key),
            owner_loop: id("loop", "bore"),
            edge: id::<EdgeId>("edge", edge_key),
            radial_next: id::<CoedgeId>("coedge", partner),
            sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
        ring.push(id::<CoedgeId>("coedge", key));
    }
    ir.geometry.loops.push(Loop {
        id: id::<LoopId>("loop", "bore"),
        face: id("face", "band"),
        boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).expect("a ring")),
    });
    ir.geometry.faces[0].loops = FaceLoops::unspecified(vec![id("loop", "bore")]);
    ir.finalize();
    let (_, losses) = written(&ir);
    assert!(
        !losses.iter().any(|loss| loss.contains("misses")),
        "bore: {losses:#?}"
    );
    assert_round_trip("bore", &ir);
}

/// The cut of the cylinder about the z axis by the plane
/// `z = height + tilt x` over the angles `[lo, hi]`, as a rational quadratic
/// NURBS curve of `spans` equal arcs, at the parameter `[lo, hi]`. The
/// middle control point of each arc is moved away from the axis by the
/// factor `bulge`, which keeps the arc ends on the cylinder.
fn tilted_cut(
    bulge: f64,
    height: f64,
    tilt: f64,
    spans: u32,
    [lo, hi]: [f64; 2],
) -> SolvedCurveGeometry {
    let half = (hi - lo) / (2.0 * f64::from(spans));
    let weight = half.cos();
    let point = |angle: f64, scale: f64| {
        let x = RADIUS * angle.cos() * scale;
        Point3::new(x, RADIUS * angle.sin() * scale, height + tilt * x)
    };
    let mut knots = vec![lo; 3];
    let mut points = Vec::new();
    let mut weights = Vec::new();
    for span in 0..spans {
        let start = lo + 2.0 * half * f64::from(span);
        points.extend([point(start, 1.0), point(start + half, bulge / weight)]);
        weights.extend([1.0, weight]);
        if span + 1 < spans {
            knots.extend([start + 2.0 * half; 2]);
        }
    }
    points.push(point(hi, 1.0));
    weights.push(1.0);
    knots.extend([hi; 3]);
    SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(2, knots, points, Some(weights), false).expect("a NURBS curve"),
    )
}

/// The height of the tilted cut at angle zero and its tilt.
const CUT: (f64, f64) = (15.0, 0.3);

/// A half cylinder whose top edge is a tilted cut in three arcs, which the
/// four arcs of the written patch do not meet.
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

/// A cylinder face over the angles from zero to `end`: its base arc at
/// height zero, generators at both angles up to `heights`, and the edge
/// `top` over `range` from the top of the generator at angle zero to the
/// top of the one at `end`.
fn cylinder_under(end: f64, top: SolvedCurveGeometry, range: [f64; 2], heights: [f64; 2]) -> CadIr {
    support_under(Support::CYLINDER, end, top, range, heights)
}

/// [`cylinder_under`] on `support`.
fn support_under(
    support: Support,
    end: f64,
    top: SolvedCurveGeometry,
    range: [f64; 2],
    heights: [f64; 2],
) -> CadIr {
    let mut ir = sheet(support, Sense::Forward);
    let corners = [
        support.at(0.0, 0.0),
        support.at(end, 0.0),
        support.at(end, heights[1]),
        support.at(0.0, heights[0]),
    ];
    for (index, point) in corners.iter().enumerate() {
        vertex(&mut ir, &format!("cut.{index}"), *point);
    }
    let (right, right_range) = line(corners[1], corners[2]);
    let (left, left_range) = line(corners[0], corners[3]);
    let sides = [
        ("low", arc(support, 0.0), [0.0, end], (0, 1), Sense::Forward),
        ("right", right, right_range, (1, 2), Sense::Forward),
        ("high", top, range, (3, 2), Sense::Reversed),
        ("left", left, left_range, (0, 3), Sense::Reversed),
    ];
    let mut ring = Vec::new();
    for (name, curve, range, (from, to), sense) in sides {
        edge(
            &mut ir,
            name,
            curve,
            range,
            (&format!("cut.{from}"), &format!("cut.{to}")),
        );
        ir.geometry.coedges.push(Coedge {
            id: id("coedge", name),
            owner_loop: id("loop", "cut"),
            edge: id::<EdgeId>("edge", name),
            radial_next: id::<CoedgeId>("coedge", name),
            sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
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

/// The cut of the cone [`Support::cone`] by the plane
/// `z = height + tilt x` over the angles `[lo, hi]`, as a rational quadratic
/// NURBS curve of `spans` equal arcs, at the parameter `[lo, hi]`. With
/// `c = RADIUS + slope height` and `e = slope tilt`, its distance from the
/// axis at the angle `φ` is `c / (1 - e cos φ)`.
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

/// A half cone whose top edge is a tilted cut of the cone in three arcs.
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

/// A half cone under a tilted cut, which only its NURBS edge's patch pcurve
/// lets the writer write.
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

/// A NURBS edge whose ends lie on the cylinder and whose middle leaves it
/// has no pcurve on it, so the face keeps its loss.
#[test]
fn a_nurbs_edge_off_the_cylinder_keeps_its_loss() {
    assert_kept_out(
        "edge off the cylinder",
        &half_cylinder_under_a_cut(1.01),
        &format!("{KEPT_OUT}edge test:band:edge#high: the projected pcurve misses its edge by "),
    );
}

/// A whole cylinder side between its base circle and a tilted cut that runs
/// one turn in three arcs, with a seam used both ways.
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
    let mut ring = Vec::new();
    for (key, edge_key, sense, partner) in uses {
        ir.geometry.coedges.push(Coedge {
            id: id("coedge", key),
            owner_loop: id("loop", "side"),
            edge: id::<EdgeId>("edge", edge_key),
            radial_next: id::<CoedgeId>("coedge", partner),
            sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
        ring.push(id::<CoedgeId>("coedge", key));
    }
    ir.geometry.loops.push(Loop {
        id: id::<LoopId>("loop", "side"),
        face: id("face", "band"),
        boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).expect("a ring")),
    });
    ir.geometry.faces[0].loops = FaceLoops::unspecified(vec![id("loop", "side")]);
    ir.finalize();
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
        ir.geometry.coedges.push(Coedge {
            id: id("coedge", key),
            owner_loop: id("loop", "fillet"),
            edge: id::<EdgeId>("edge", edge_key),
            radial_next: id::<CoedgeId>("coedge", key),
            sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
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

/// A face whose patch pcurve would take the identity of a pcurve record
/// that another face uses is not written.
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
        id: id("coedge", "other"),
        owner_loop: id("loop", "other"),
        edge: id::<EdgeId>("edge", "low"),
        radial_next: id::<CoedgeId>("coedge", "other"),
        sense: Sense::Reversed,
        pcurves: vec![cadmpeg_ir::topology::PcurveUse {
            pcurve: taken,
            isoparametric: Some(true),
            parameter_range: None,
        }],
        use_curve: None,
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

/// A straight NURBS edge between the two top corners of the half cylinder
/// crosses the axis, so it has no patch pcurve and the face names it.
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

/// A loop whose refused NURBS edge comes before a chord that no parameter
/// line holds is not covered, and the face keeps the message of an
/// uncovered boundary.
#[test]
fn an_uncovered_loop_outweighs_a_refused_edge() {
    let mut loop_ = outer([0.0, PI]);
    loop_.chord = true;
    let mut ir = face(Support::CYLINDER, Sense::Forward, &[loop_]);
    let edge = ir
        .geometry
        .edges
        .iter()
        .position(|edge| edge.id.as_str().ends_with("outer.high"))
        .expect("the high arc");
    let curve = ir.geometry.edges[edge].curve().cloned().expect("a curve");
    let carrier = ir
        .geometry
        .curves
        .iter_mut()
        .find(|record| record.id == curve)
        .expect("the carrier");
    carrier.geometry = CurveGeometry::Solved(tilted_cut(1.01, HEIGHT, 0.0, 2, [0.0, PI]));
    let ring = ir.geometry.loops[0].coedges().to_vec();
    let high = ring
        .iter()
        .position(|coedge| coedge.as_str().ends_with("outer.high"))
        .expect("the high coedge");
    let rotated = ring[high..].iter().chain(&ring[..high]).cloned().collect();
    ir.geometry.loops[0].boundary =
        LoopBoundary::Ring(LoopRing::new(rotated, Vec::new()).expect("a ring"));
    assert_kept_out("uncovered and refused", &ir, UNCOVERED);
}

/// A one-face sheet on `surface` bounded by two closed circle edges about
/// the z axis, each with one vertex at the circle's start. `low` and `high`
/// give each circle's height, radius and the angle of its vertex. The low
/// ring runs counterclockwise about the axis and the high ring clockwise,
/// or counterclockwise too where `same_way`.
fn band_between(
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
        ir.geometry.coedges.push(Coedge {
            id: id("coedge", key),
            owner_loop: id("loop", key),
            edge: id::<EdgeId>("edge", key),
            radial_next: id::<CoedgeId>("coedge", key),
            sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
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

/// A band of `support` between its rings at heights zero and [`HEIGHT`],
/// with the low vertex at angle zero and the high one at `turn`.
fn band(support: Support, turn: f64) -> CadIr {
    band_between(
        support.surface(),
        [0.0, support.radius(0.0), 0.0],
        [HEIGHT, support.radius(HEIGHT), turn],
        false,
    )
}

/// The test band with the `kind` record, a curve or an edge, of its ring
/// `ring` keyed `key`, and each reference to that record renamed with it.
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

/// The test face with another face of its body whose one loop is the
/// coedge keyed `coedge`, along the edge keyed `edge`, with the pcurve keyed
/// `pcurve` where one is given.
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
                Some(cadmpeg_ir::units::FiniteVector::new([0.0, TAU]).expect("a range")),
                None,
            ),
        });
        vec![PcurveUse {
            pcurve: id("pcurve", key),
            isoparametric: None,
            parameter_range: None,
        }]
    });
    ir.geometry.coedges.push(Coedge {
        id: id("coedge", coedge),
        owner_loop: id("loop", "other"),
        edge: id::<EdgeId>("edge", edge),
        radial_next: id::<CoedgeId>("coedge", coedge),
        sense: Sense::Reversed,
        pcurves,
        use_curve: None,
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

/// The test band as a reversed face: its rings run the other way about the
/// axis, so the material lies on the other side of the surface.
fn reversed(mut ir: CadIr) -> CadIr {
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

/// Asserts that the test band is written with its seam, which runs from the
/// vertex `first` to the vertex `second`.
fn assert_seamed(label: &str, ir: &CadIr, [first, second]: [&str; 2]) {
    assert_round_trip(label, ir);
    let (_, losses) = written(ir);
    let code = RhinoLossCode::WriterSeamEdgeAdded.kind().to_string();
    let added = format!(
        "is written with the seam edge test:band:edge#band.seam, the generator line between \
         its ring vertices test:band:vertex#{first} and test:band:vertex#{second}"
    );
    assert!(
        losses
            .iter()
            .any(|loss| loss.starts_with(&code) && loss.contains(&added)),
        "{label}: {losses:#?}"
    );
}

fn assert_unseamed(label: &str, ir: &CadIr, reason: &str) {
    assert_kept_out(label, ir, reason);
    let (_, losses) = written(ir);
    let code = RhinoLossCode::WriterSeamEdgeAdded.kind().to_string();
    assert!(
        !losses.iter().any(|loss| loss.starts_with(&code)),
        "{label}: {losses:#?}"
    );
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
fn a_cone_band_is_written_with_a_seam_edge() {
    assert_seamed("cone band", &band(Support::cone(), 0.0), ["low", "high"]);
}

/// A band whose source classifies its loops is written with its one loop as
/// the outer loop.
#[test]
fn a_classified_band_is_written_with_a_seam_edge() {
    let mut ir = band(Support::CYLINDER, 0.0);
    ir.geometry.faces[0].loops = FaceLoops::classified(id("loop", "low"), vec![id("loop", "high")]);
    assert_seamed("classified band", &ir, ["low", "high"]);
}

/// A reversed band, as a bore states it, is written with its seam.
#[test]
fn a_reversed_band_is_written_with_a_seam_edge() {
    for (label, support) in [
        ("reversed cylinder band", Support::CYLINDER),
        ("reversed cone band", Support::cone()),
    ] {
        assert_seamed(label, &reversed(band(support, 0.0)), ["low", "high"]);
    }
}

/// A band whose first loop is the upper ring is written with its seam from
/// the upper vertex to the lower.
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

/// Ring vertices on two generators would need a vertex the source does not
/// state, so the band keeps its loss.
#[test]
fn a_band_whose_ring_vertices_lie_on_two_generators_keeps_its_loss() {
    for turn in [PI, FRAC_PI_2] {
        assert_unseamed(
            &format!("band turned by {turn}"),
            &band(Support::CYLINDER, turn),
            UNCOVERED,
        );
    }
}

/// Rings that run the same way about the axis do not close one loop with
/// the seam, so the band keeps its loss.
#[test]
fn a_band_whose_rings_run_the_same_way_keeps_its_loss() {
    let support = Support::CYLINDER;
    let ir = band_between(
        support.surface(),
        [0.0, support.radius(0.0), 0.0],
        [HEIGHT, support.radius(HEIGHT), 0.0],
        true,
    );
    assert_unseamed("rings the same way", &ir, UNCOVERED);
}

/// A high vertex off the cylinder puts the seam line off it beyond the
/// tolerance, so the band keeps its loss.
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
    assert_unseamed("seam off the surface", &ir, UNCOVERED);
}

/// A taken identity of a seam record, or of a pcurve of the joined loop,
/// keeps the band's loss.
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
            &format!("{KEPT_OUT}surface test:band:surface#band: {UNCOVERED}"),
        );
    }
}

/// Ring vertices at one point give a seam of no length, so the band keeps
/// its loss.
#[test]
fn a_band_whose_seam_has_no_length_keeps_its_loss() {
    let mut ir = band(Support::CYLINDER, 0.0);
    let point = ir
        .geometry
        .points
        .iter_mut()
        .find(|point| point.id == id::<PointId>("point", "high"))
        .expect("the high vertex point");
    point.set_position(FinitePoint3::new(Point3::new(RADIUS, 0.0, 0.0)).expect("a point"));
    assert_unseamed("seam of no length", &ir, UNCOVERED);
}

/// A band on a torus between its outer equator and its top circle gets no
/// seam and keeps its loss.
#[test]
fn a_band_on_a_torus_keeps_its_loss() {
    let torus = SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            20.0,
            5.0,
        )
        .expect("a torus"),
    );
    let ir = band_between(torus, [0.0, 25.0, 0.0], [5.0, 20.0, 0.0], false);
    assert_unseamed("torus band", &ir, UNCOVERED);
}

/// A ring loop that states a use of its vertex keeps the band's loss: the
/// joined loop would not state it.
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
            vec![cadmpeg_ir::topology::AnchoredVertexUse {
                vertex: id("vertex", "low"),
                after: id("coedge", "low"),
                pcurves: Vec::new(),
            }],
        )
        .expect("a ring"),
    );
    assert_unseamed("ring with a vertex use", &ir, UNCOVERED);
}

/// A ring on a NURBS curve is no circle about the axis, so the band keeps
/// its loss, though the curve runs one turn about the axis.
#[test]
fn a_band_whose_ring_is_a_nurbs_curve_keeps_its_loss() {
    let mut ir = band(Support::CYLINDER, 0.0);
    let curve = ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == id::<CurveId>("curve", "high"))
        .expect("the high ring curve");
    curve.geometry = CurveGeometry::Solved(tilted_cut(1.0, HEIGHT, 0.0, 3, [0.0, TAU]));
    assert_unseamed("NURBS ring", &ir, UNCOVERED);
}

/// The apex of the test cone.
fn apex() -> Point3 {
    Point3::new(0.0, 0.0, -RADIUS / Support::cone().slope)
}

/// A sector of `support` with `sense` between `angles`, from its arc at
/// height zero to the apex of the test cone: the line up from the apex to
/// the arc's end, the arc back, and the line down from the arc's start to
/// the apex, counterclockwise about the outward normal, or clockwise on a
/// reversed face. Its loop starts at the coedge `first` of the three.
fn cone_sector(support: Support, sense: Sense, angles: [f64; 2], first: usize) -> CadIr {
    let cone = Support::cone();
    let [start, end] = angles;
    let mut ir = sheet(support, sense);
    vertex(&mut ir, "apex", apex());
    vertex(&mut ir, "start", cone.at(start, 0.0));
    vertex(&mut ir, "end", cone.at(end, 0.0));
    let (rise, rise_range) = line(apex(), cone.at(end, 0.0));
    edge(&mut ir, "rise", rise, rise_range, ("apex", "end"));
    edge(
        &mut ir,
        "arc",
        arc(cone, 0.0),
        [start, end],
        ("start", "end"),
    );
    let (fall, fall_range) = line(cone.at(start, 0.0), apex());
    edge(&mut ir, "fall", fall, fall_range, ("start", "apex"));
    let mut uses = vec![
        ("rise", Sense::Forward),
        ("arc", Sense::Reversed),
        ("fall", Sense::Forward),
    ];
    uses.rotate_left(first);
    if sense == Sense::Reversed {
        uses.reverse();
        for (_, use_sense) in &mut uses {
            *use_sense = match use_sense {
                Sense::Forward => Sense::Reversed,
                Sense::Reversed => Sense::Forward,
            };
        }
    }
    for (key, use_sense) in &uses {
        ir.geometry.coedges.push(Coedge {
            id: id("coedge", key),
            owner_loop: id("loop", "sector"),
            edge: id::<EdgeId>("edge", key),
            radial_next: id::<CoedgeId>("coedge", key),
            sense: *use_sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
    }
    ir.geometry.loops.push(Loop {
        id: id::<LoopId>("loop", "sector"),
        face: id("face", "band"),
        boundary: LoopBoundary::Ring(
            LoopRing::new(
                uses.iter()
                    .map(|(key, _)| id::<CoedgeId>("coedge", key))
                    .collect(),
                Vec::new(),
            )
            .expect("a ring"),
        ),
    });
    ir.geometry.faces[0].loops = FaceLoops::unspecified(vec![id("loop", "sector")]);
    ir.finalize();
    ir
}

/// The quarter sector of the test cone from angle zero, listed from its
/// line up from the apex.
fn quarter_sector() -> CadIr {
    cone_sector(Support::cone(), Sense::Forward, [0.0, FRAC_PI_2], 0)
}

/// Asserts that the test face is written, reads back with the measured
/// geometry of the source, and is charged its apex trim at the vertex
/// `test:band:vertex#apex`.
fn assert_apex_trimmed(label: &str, ir: &CadIr) {
    assert_round_trip(label, ir);
    let (_, losses) = written(ir);
    let code = RhinoLossCode::WriterApexTrimAdded.kind().to_string();
    let added = "face test:band:face#band of ";
    let trim = "is written with the singular trim test:band:edge#band.apex at its apex vertex \
                test:band:vertex#apex";
    assert!(
        losses
            .iter()
            .any(|loss| loss.starts_with(&code) && loss.contains(added) && loss.contains(trim)),
        "{label}: {losses:#?}"
    );
}

fn assert_apex_kept_out(label: &str, ir: &CadIr) {
    assert_kept_out(
        label,
        ir,
        &format!("{KEPT_OUT}surface test:band:surface#band: {UNCOVERED}"),
    );
    let (_, losses) = written(ir);
    let code = RhinoLossCode::WriterApexTrimAdded.kind().to_string();
    assert!(
        !losses.iter().any(|loss| loss.starts_with(&code)),
        "{label}: {losses:#?}"
    );
}

#[test]
fn a_cone_sector_is_written_with_an_apex_trim() {
    assert_apex_trimmed("quarter sector", &quarter_sector());
}

/// A sector whose loop meets at the apex between its second and third
/// coedges, or between its first and second, is written as one listed from
/// its line up.
#[test]
fn a_cone_sector_listed_from_any_coedge_is_written_with_an_apex_trim() {
    for first in [1, 2] {
        assert_apex_trimmed(
            &format!("sector from coedge {first}"),
            &cone_sector(Support::cone(), Sense::Forward, [0.0, FRAC_PI_2], first),
        );
    }
}

#[test]
fn a_cone_sector_across_the_seam_is_written_with_an_apex_trim() {
    assert_apex_trimmed(
        "sector across the seam",
        &cone_sector(
            Support::cone(),
            Sense::Forward,
            [3.0 * FRAC_PI_2, 5.0 * FRAC_PI_2],
            0,
        ),
    );
}

/// A sector whose normal points to the axis, as a drill point states it.
#[test]
fn a_reversed_cone_sector_is_written_with_an_apex_trim() {
    assert_apex_trimmed(
        "reversed sector",
        &cone_sector(Support::cone(), Sense::Reversed, [0.0, PI], 0),
    );
}

/// A sector whose lines meet at a vertex off the apex beyond the joint
/// tolerance keeps its loss, though each line lies within its own edge
/// tolerance of the cone.
#[test]
fn a_cone_sector_whose_lines_meet_off_the_apex_keeps_its_loss() {
    let mut ir = quarter_sector();
    let off = Point3::new(1.0e-3, 0.0, apex().z);
    for point in &mut ir.geometry.points {
        if point.id == id::<PointId>("point", "apex") {
            point.set_position(FinitePoint3::new(off).expect("a point"));
        }
    }
    let cone = Support::cone();
    let (rise, rise_range) = line(off, cone.at(FRAC_PI_2, 0.0));
    let (fall, fall_range) = line(cone.at(0.0, 0.0), off);
    for (key, curve, range) in [("rise", rise, rise_range), ("fall", fall, fall_range)] {
        for record in &mut ir.geometry.curves {
            if record.id == id::<CurveId>("curve", key) {
                record.geometry = CurveGeometry::Solved(curve.clone());
            }
        }
        for record in &mut ir.geometry.edges {
            if record.id == id::<EdgeId>("edge", key) {
                record.carrier = EdgeCarrier::new(Some(id::<CurveId>("curve", key)), Some(range))
                    .expect("a bounded edge");
                record.tolerance =
                    Some(cadmpeg_ir::scalar::PositiveLength::new(1.0e-2).expect("a tolerance"));
            }
        }
    }
    assert_apex_kept_out("lines off the apex", &ir);
}

/// A sector with a hole keeps its loss: the apex trim closes only a face of
/// one loop.
#[test]
fn a_cone_sector_with_a_hole_keeps_its_loss() {
    let mut ir = quarter_sector();
    add_rectangle(
        &mut ir,
        Support::cone(),
        &Rectangle {
            key: "hole",
            angles: [PI / 8.0, 3.0 * PI / 8.0],
            heights: [-10.0, -5.0],
            clockwise: true,
            chord: false,
        },
    );
    ir.finalize();
    assert_apex_kept_out("sector with a hole", &ir);
}

/// On an elliptic cone the sector's arc is an ellipse, which is no
/// parameter line, so the face keeps its loss.
#[test]
fn a_cone_sector_on_an_elliptic_cone_keeps_its_loss() {
    let elliptic = Support {
        ratio: 0.5,
        ..Support::cone()
    };
    let mut ir = cone_sector(elliptic, Sense::Forward, [0.0, FRAC_PI_2], 0);
    let end = Point3::new(0.0, 0.5 * RADIUS, 0.0);
    let (rise, rise_range) = line(apex(), end);
    let ellipse = SolvedCurveGeometry::Ellipse(
        cadmpeg_ir::geometry::analytic::EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            RADIUS,
            0.5 * RADIUS,
        )
        .expect("an ellipse"),
    );
    for point in &mut ir.geometry.points {
        if point.id == id::<PointId>("point", "end") {
            point.set_position(FinitePoint3::new(end).expect("a point"));
        }
    }
    for (key, curve, range) in [
        ("rise", rise, rise_range),
        ("arc", ellipse, [0.0, FRAC_PI_2]),
    ] {
        for record in &mut ir.geometry.curves {
            if record.id == id::<CurveId>("curve", key) {
                record.geometry = CurveGeometry::Solved(curve.clone());
            }
        }
        for record in &mut ir.geometry.edges {
            if record.id == id::<EdgeId>("edge", key) {
                record.carrier = EdgeCarrier::new(Some(id::<CurveId>("curve", key)), Some(range))
                    .expect("a bounded edge");
            }
        }
    }
    assert_apex_kept_out("elliptic sector", &ir);
}

/// A sector whose arc is a NURBS curve has no parameter line for it, so the
/// face keeps its loss, though the curve is a circle on the cone.
#[test]
fn a_cone_sector_whose_arc_is_a_nurbs_curve_keeps_its_loss() {
    let mut ir = quarter_sector();
    let curve = ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == id::<CurveId>("curve", "arc"))
        .expect("the arc curve");
    curve.geometry = CurveGeometry::Solved(cone_cut(0.0, 0.0, 1, [0.0, FRAC_PI_2]));
    assert_apex_kept_out("NURBS arc", &ir);
}

/// A loop whose lines meet at the apex on one generator closes without an
/// apex trim, and gets none.
#[test]
fn a_loop_that_meets_at_the_apex_on_one_generator_gets_no_apex_trim() {
    let cone = Support::cone();
    let low = -10.0;
    let mut ir = sheet(cone, Sense::Forward);
    vertex(&mut ir, "apex", apex());
    for (key, angle, z) in [
        ("a", 0.0, 0.0),
        ("b", FRAC_PI_2, 0.0),
        ("c", FRAC_PI_2, low),
        ("d", 0.0, low),
    ] {
        vertex(&mut ir, key, cone.at(angle, z));
    }
    let (rise, rise_range) = line(apex(), cone.at(0.0, 0.0));
    edge(&mut ir, "rise", rise, rise_range, ("apex", "a"));
    edge(&mut ir, "top", arc(cone, 0.0), [0.0, FRAC_PI_2], ("a", "b"));
    let (down, down_range) = line(cone.at(FRAC_PI_2, 0.0), cone.at(FRAC_PI_2, low));
    edge(&mut ir, "down", down, down_range, ("b", "c"));
    edge(
        &mut ir,
        "bottom",
        arc(cone, low),
        [0.0, FRAC_PI_2],
        ("d", "c"),
    );
    let (fall, fall_range) = line(cone.at(0.0, low), apex());
    edge(&mut ir, "fall", fall, fall_range, ("d", "apex"));
    let uses = [
        ("rise", Sense::Forward),
        ("top", Sense::Forward),
        ("down", Sense::Forward),
        ("bottom", Sense::Reversed),
        ("fall", Sense::Forward),
    ];
    for (key, sense) in uses {
        ir.geometry.coedges.push(Coedge {
            id: id("coedge", key),
            owner_loop: id("loop", "slit"),
            edge: id::<EdgeId>("edge", key),
            radial_next: id::<CoedgeId>("coedge", key),
            sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
    }
    ir.geometry.loops.push(Loop {
        id: id::<LoopId>("loop", "slit"),
        face: id("face", "band"),
        boundary: LoopBoundary::Ring(
            LoopRing::new(
                uses.map(|(key, _)| id::<CoedgeId>("coedge", key)).to_vec(),
                Vec::new(),
            )
            .expect("a ring"),
        ),
    });
    ir.geometry.faces[0].loops = FaceLoops::unspecified(vec![id("loop", "slit")]);
    ir.finalize();
    let (decoded, losses) = written(&ir);
    let code = RhinoLossCode::WriterApexTrimAdded.kind().to_string();
    assert!(
        !losses.iter().any(|loss| loss.starts_with(&code)),
        "{losses:#?}"
    );
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:#?}");
}

/// A sector whose line down ends at one vertex record at the apex and
/// whose line up starts at another keeps its loss.
#[test]
fn a_cone_sector_whose_lines_meet_at_two_apex_vertices_keeps_its_loss() {
    let mut ir = quarter_sector();
    vertex(&mut ir, "twin", apex());
    let fall = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.id == id::<EdgeId>("edge", "fall"))
        .expect("the line down");
    fall.ends = Some(EdgeEnds::new(id("vertex", "start"), id("vertex", "twin")));
    ir.finalize();
    assert_apex_kept_out("two apex vertices", &ir);
}

/// A loop of two sectors on the two sides of one generator, which meets
/// at the apex twice, keeps its loss.
#[test]
fn a_loop_that_meets_at_the_apex_twice_keeps_its_loss() {
    let cone = Support::cone();
    let high = 5.0;
    let mut ir = sheet(cone, Sense::Forward);
    vertex(&mut ir, "apex", apex());
    for (key, angle, z) in [
        ("a", 0.0, 0.0),
        ("b", FRAC_PI_2, 0.0),
        ("c", FRAC_PI_2, high),
        ("d", PI, high),
    ] {
        vertex(&mut ir, key, cone.at(angle, z));
    }
    let (rise, rise_range) = line(apex(), cone.at(FRAC_PI_2, 0.0));
    edge(&mut ir, "rise", rise, rise_range, ("apex", "b"));
    edge(
        &mut ir,
        "near",
        arc(cone, 0.0),
        [0.0, FRAC_PI_2],
        ("a", "b"),
    );
    let (fall, fall_range) = line(cone.at(0.0, 0.0), apex());
    edge(&mut ir, "fall", fall, fall_range, ("a", "apex"));
    let (climb, climb_range) = line(apex(), cone.at(PI, high));
    edge(&mut ir, "climb", climb, climb_range, ("apex", "d"));
    edge(&mut ir, "far", arc(cone, high), [FRAC_PI_2, PI], ("c", "d"));
    let (drop, drop_range) = line(cone.at(FRAC_PI_2, high), apex());
    edge(&mut ir, "drop", drop, drop_range, ("c", "apex"));
    let uses = [
        ("rise", Sense::Forward),
        ("near", Sense::Reversed),
        ("fall", Sense::Forward),
        ("climb", Sense::Forward),
        ("far", Sense::Reversed),
        ("drop", Sense::Forward),
    ];
    for (key, sense) in uses {
        ir.geometry.coedges.push(Coedge {
            id: id("coedge", key),
            owner_loop: id("loop", "pair"),
            edge: id::<EdgeId>("edge", key),
            radial_next: id::<CoedgeId>("coedge", key),
            sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
    }
    ir.geometry.loops.push(Loop {
        id: id::<LoopId>("loop", "pair"),
        face: id("face", "band"),
        boundary: LoopBoundary::Ring(
            LoopRing::new(
                uses.map(|(key, _)| id::<CoedgeId>("coedge", key)).to_vec(),
                Vec::new(),
            )
            .expect("a ring"),
        ),
    });
    ir.geometry.faces[0].loops = FaceLoops::unspecified(vec![id("loop", "pair")]);
    ir.finalize();
    assert_apex_kept_out("two apex meetings", &ir);
}

/// An apex vertex off the apex within the document tolerance, on a face of
/// a smaller tolerance, is written with its apex trim: the singular edge
/// takes the vertex's distance from the apex as its tolerance.
#[test]
fn an_apex_vertex_within_the_document_tolerance_is_written_with_an_apex_trim() {
    let mut ir = quarter_sector();
    ir.tolerances = cadmpeg_ir::units::Tolerances::new(1.0e-3, 1.0e-10).expect("tolerances");
    ir.geometry.faces[0].tolerance =
        Some(cadmpeg_ir::scalar::PositiveLength::new(1.0e-5).expect("a tolerance"));
    let off = Point3::new(5.0e-4, 0.0, apex().z);
    for point in &mut ir.geometry.points {
        if point.id == id::<PointId>("point", "apex") {
            point.set_position(FinitePoint3::new(off).expect("a point"));
        }
    }
    let (decoded, losses) = written(&ir);
    let code = RhinoLossCode::WriterApexTrimAdded.kind().to_string();
    assert!(
        losses.iter().any(|loss| loss.starts_with(&code)),
        "{losses:#?}"
    );
    assert!(
        !losses.iter().any(|loss| loss.contains("leaves its vertex")),
        "{losses:#?}"
    );
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:#?}");
}

/// A sector whose two lines run along the axis past the apex, within the
/// document tolerance, keeps its loss: its apex trim would lie inside the
/// written patch.
#[test]
fn a_cone_sector_whose_lines_pass_the_apex_keeps_its_loss() {
    let cone = Support::cone();
    let mut ir = quarter_sector();
    ir.tolerances = cadmpeg_ir::units::Tolerances::new(1.0e-3, 1.0e-10).expect("tolerances");
    let past = Point3::new(0.0, 0.0, apex().z - 5.0e-4);
    for point in &mut ir.geometry.points {
        if point.id == id::<PointId>("point", "apex") {
            point.set_position(FinitePoint3::new(past).expect("a point"));
        }
    }
    for (key, from, to) in [
        ("rise", past, cone.at(FRAC_PI_2, 0.0)),
        ("fall", cone.at(0.0, 0.0), past),
    ] {
        let (curve, range) = line(from, to);
        for record in &mut ir.geometry.curves {
            if record.id == id::<CurveId>("curve", key) {
                record.geometry = CurveGeometry::Solved(curve.clone());
            }
        }
        for record in &mut ir.geometry.edges {
            if record.id == id::<EdgeId>("edge", key) {
                record.carrier = EdgeCarrier::new(Some(id::<CurveId>("curve", key)), Some(range))
                    .expect("a bounded edge");
            }
        }
    }
    ir.finalize();
    assert_apex_kept_out("lines past the apex", &ir);
}

/// A sector of a body that the writer omits after its apex trim is added is
/// charged no apex trim.
#[test]
fn an_apex_trim_of_an_omitted_body_is_not_charged() {
    let mut ir = quarter_sector();
    ir.geometry.bodies[0].transform = Some(
        cadmpeg_ir::transform::Transform::affine([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
        ])
        .expect("finite rows"),
    );
    let (decoded, losses) = written(&ir);
    assert!(decoded.geometry.faces.is_empty(), "{losses:#?}");
    let code = RhinoLossCode::WriterApexTrimAdded.kind().to_string();
    assert!(
        !losses.iter().any(|loss| loss.starts_with(&code)),
        "{losses:#?}"
    );
}

/// A taken identity of the apex edge, of its coedge, or of a pcurve of the
/// loop with the apex coedge keeps the sector's loss.
#[test]
fn a_cone_sector_whose_apex_identity_is_taken_keeps_its_loss() {
    let sector = quarter_sector();
    let mut cases = vec![
        (
            "edge".to_owned(),
            renamed(&sector, "edge", "arc", "band.apex"),
        ),
        (
            "coedge".to_owned(),
            with_other_face(&sector, "arc", "band.apex", None),
        ),
    ];
    for key in ["band.apex", "rise", "arc", "fall"] {
        let pcurve = format!("{key}.analytic");
        cases.push((
            format!("pcurve {pcurve}"),
            with_other_face(&sector, "arc", "other", Some(&pcurve)),
        ));
    }
    for (label, ir) in cases {
        assert_apex_kept_out(&format!("taken {label}"), &ir);
    }
}

/// A sector whose loop states a use of its apex vertex keeps its loss: the
/// loop with the apex trim would not state it.
#[test]
fn a_cone_sector_whose_loop_states_a_vertex_use_keeps_its_loss() {
    let mut ir = quarter_sector();
    let sector = ir
        .geometry
        .loops
        .iter_mut()
        .find(|loop_| loop_.id == id::<LoopId>("loop", "sector"))
        .expect("the sector loop");
    sector.boundary = LoopBoundary::Ring(
        LoopRing::new(
            ["rise", "arc", "fall"]
                .map(|key| id::<CoedgeId>("coedge", key))
                .to_vec(),
            vec![cadmpeg_ir::topology::AnchoredVertexUse {
                vertex: id("vertex", "apex"),
                after: id("coedge", "fall"),
                pcurves: Vec::new(),
            }],
        )
        .expect("a ring"),
    );
    assert_apex_kept_out("sector with a vertex use", &ir);
}
