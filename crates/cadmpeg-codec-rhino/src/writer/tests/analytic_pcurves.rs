// SPDX-License-Identifier: Apache-2.0
//! Faces on cylinders and cones whose coedges carry no pcurve, written with
//! the parameter lines of their line and circle edges.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::geometry::analytic::{CircleCurve, ConeSurface, CylinderSurface, LineCurve};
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

fn assert_kept_out(label: &str, ir: &CadIr) {
    let (_, losses) = written(ir);
    assert!(
        losses
            .iter()
            .any(|loss| loss.contains("span no parameter area")),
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
    assert_kept_out("chord", &face(Support::CYLINDER, Sense::Forward, &[loop_]));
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
    assert_kept_out("elliptic cone", &ir);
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
    assert_kept_out("cone tip", &ir);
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
