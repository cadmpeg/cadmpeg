// SPDX-License-Identifier: Apache-2.0
//! Faces on cylinders and cones whose coedges carry no pcurve, written with
//! the parameter lines of their line and circle edges.

use std::f64::consts::{FRAC_PI_2, PI};

use cadmpeg_ir::geometry::analytic::{CircleCurve, ConeSurface, CylinderSurface, LineCurve};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId,
    VertexId,
};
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
/// The radius of the band at height 0.
const RADIUS: f64 = 10.0;

fn id<T: TryFrom<String>>(kind: &str, key: &str) -> T
where
    T::Error: std::fmt::Debug,
{
    T::try_from(format!("test:band:{kind}#{key}")).expect("identity grammar")
}

/// A sheet of one face on `support` about the z axis: the arc at height 0 of
/// radius `RADIUS` and the arc at height `HEIGHT` of radius `top` from angle
/// `start` through `sweep`, joined by two straight generators. No coedge
/// carries a pcurve. With `chord`, the generator at the end angle is the
/// chord to the top arc's start instead, which no parameter line holds.
fn band(support: SolvedSurfaceGeometry, top: f64, start: f64, sweep: f64, chord: bool) -> CadIr {
    let end = start + sweep;
    let at = |radius: f64, angle: f64, z: f64| {
        Point3::new(radius * angle.cos(), radius * angle.sin(), z)
    };
    let corners = [
        at(RADIUS, start, 0.0),
        at(RADIUS, end, 0.0),
        at(top, if chord { start } else { end }, HEIGHT),
        at(top, start, HEIGHT),
    ];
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
        geometry: SurfaceGeometry::Solved(support),
        source_object: None,
    });
    for (index, corner) in corners.iter().enumerate() {
        let key = index.to_string();
        ir.geometry.points.push(Point::new(
            id::<PointId>("point", &key),
            FinitePoint3::new(*corner).expect("a finite corner"),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: id("vertex", &key),
            point: id("point", &key),
            tolerance: None,
        });
    }
    let z = Vector3::new(0.0, 0.0, 1.0);
    let x = Vector3::new(1.0, 0.0, 0.0);
    let line = |from: Point3, to: Point3| {
        let delta = to.vector_from(from);
        let length = delta.norm();
        (
            SolvedCurveGeometry::Line(
                LineCurve::try_new(from, delta.scale(1.0 / length)).expect("a line"),
            ),
            [0.0, length],
        )
    };
    let edges = [
        (
            SolvedCurveGeometry::Circle(
                CircleCurve::try_new(Point3::new(0.0, 0.0, 0.0), z, x, RADIUS).expect("an arc"),
            ),
            [start, end],
            (0, 1),
            Sense::Forward,
        ),
        {
            let (curve, range) = line(corners[1], corners[2]);
            (curve, range, (1, 2), Sense::Forward)
        },
        (
            SolvedCurveGeometry::Circle(
                CircleCurve::try_new(Point3::new(0.0, 0.0, HEIGHT), z, x, top).expect("an arc"),
            ),
            [start, end],
            (3, 2),
            Sense::Reversed,
        ),
        {
            let (curve, range) = line(corners[0], corners[3]);
            (curve, range, (0, 3), Sense::Reversed)
        },
    ];
    let mut ring = Vec::new();
    for (index, (curve, range, (from, to), sense)) in edges.into_iter().enumerate() {
        let key = index.to_string();
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: id("curve", &key),
            geometry: CurveGeometry::Solved(curve),
            source_object: None,
        });
        ir.geometry.edges.push(Edge {
            id: id("edge", &key),
            carrier: EdgeCarrier::new(Some(id::<CurveId>("curve", &key)), Some(range))
                .expect("a bounded edge"),
            ends: Some(EdgeEnds::new(
                id::<VertexId>("vertex", &from.to_string()),
                id::<VertexId>("vertex", &to.to_string()),
            )),
            tolerance: None,
        });
        ir.geometry.coedges.push(Coedge {
            id: id("coedge", &key),
            owner_loop: id("loop", "band"),
            edge: id::<EdgeId>("edge", &key),
            radial_next: id::<CoedgeId>("coedge", &key),
            sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
        ring.push(id::<CoedgeId>("coedge", &key));
    }
    ir.geometry.loops.push(Loop {
        id: id::<LoopId>("loop", "band"),
        face: id::<FaceId>("face", "band"),
        boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).expect("a ring")),
    });
    ir.geometry.faces.push(Face {
        id: id("face", "band"),
        shell: id::<ShellId>("shell", "band"),
        surface: id::<SurfaceId>("surface", "band"),
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(vec![id("loop", "band")]),
        name: None,
        color: None,
        tolerance: None,
    });
    let _: (BodyId, RegionId) = (id("body", "band"), id("region", "band"));
    ir.finalize();
    ir
}

fn cylinder() -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            RADIUS,
        )
        .expect("a cylinder"),
    )
}

/// The half angle of the test cone, 15 degrees.
const HALF_ANGLE: f64 = PI / 12.0;

fn cone() -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            RADIUS,
            1.0,
            HALF_ANGLE,
        )
        .expect("a cone"),
    )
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

#[test]
fn a_half_cylinder_without_pcurves_is_written() {
    assert_round_trip("half cylinder", &band(cylinder(), RADIUS, 0.0, PI, false));
}

#[test]
fn a_band_across_the_seam_is_written() {
    assert_round_trip(
        "band across the seam",
        &band(cylinder(), RADIUS, 3.0 * FRAC_PI_2, PI, false),
    );
}

#[test]
fn a_half_cone_without_pcurves_is_written() {
    let top = RADIUS + HEIGHT * HALF_ANGLE.tan();
    assert_round_trip("half cone", &band(cone(), top, 0.0, PI, false));
}

/// The shared solid cylinder, a side face bounded by two closed circles and
/// a seam used twice, with each circle edge stating its one turn.
#[test]
fn a_full_cylinder_without_pcurves_is_written() {
    let mut ir = cadmpeg_test_support::solids::solid_cylinder();
    for edge in &mut ir.geometry.edges {
        if edge.param_range().is_none() {
            edge.carrier = EdgeCarrier::new(edge.curve().cloned(), Some([0.0, 2.0 * PI]))
                .expect("a bounded edge");
        }
    }
    assert_round_trip("full cylinder", &ir);
}

/// A face whose boundary holds a chord, which no parameter line of the
/// cylinder holds, keeps its loss.
#[test]
fn a_face_with_a_chord_keeps_its_loss() {
    let (_, losses) = written(&band(cylinder(), RADIUS, 0.0, PI, true));
    assert!(
        losses
            .iter()
            .any(|loss| loss.contains("span no parameter area")),
        "{losses:#?}"
    );
}
