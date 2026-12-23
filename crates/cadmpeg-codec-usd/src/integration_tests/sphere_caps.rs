// SPDX-License-Identifier: Apache-2.0
//! The pole cap of a sphere face that one circle about the axis bounds.

use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;

use crate::test_support::assert_written_on;

/// Sphere radius.
const RADIUS: f64 = 5.0;
/// Latitude of the circle of a cap.
const LATITUDE: f64 = -0.7;

fn id<T>(mint: fn(String) -> Result<T, cadmpeg_ir::ids::IdentityError>, key: &str) -> T {
    mint(format!("test:model:sphere-cap#{key}")).unwrap()
}

/// One loop of a face: one coedge on the whole circle at latitude `v`.
#[derive(Clone, Copy)]
struct Parallel {
    key: &'static str,
    v: f64,
    sense: Sense,
}

/// A sheet with one face on the sphere of [`RADIUS`] about `z` through the
/// origin. Each loop is one coedge on a whole circle about `z`, with the line
/// pcurve `(t, v)` of the circle's parameter over the edge range
/// `t ∈ [0, 2π]`.
fn sheet(sense: Sense, parallels: &[Parallel]) -> CadIr {
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface {
        id: id(SurfaceId::mint, "surface"),
        source_object: None,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                RADIUS,
            )
            .unwrap(),
        )),
    });
    for parallel in parallels {
        let key = parallel.key;
        let radius = RADIUS * parallel.v.cos();
        let height = RADIUS * parallel.v.sin();
        ir.geometry.points.push(Point::new(
            id(PointId::mint, key),
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(radius, 0.0, height)).unwrap(),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: id(VertexId::mint, key),
            point: id(PointId::mint, key),
            tolerance: None,
        });
        ir.geometry.curves.push(Curve {
            id: id(CurveId::mint, key),
            source_object: None,
            parameter_range: None,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                CircleCurve::try_new(
                    Point3::new(0.0, 0.0, height),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    radius,
                )
                .unwrap(),
            )),
        });
        ir.geometry.edges.push(Edge {
            id: id(EdgeId::mint, key),
            carrier: EdgeCarrier::new(Some(id(CurveId::mint, key)), Some([0.0, TAU])).unwrap(),
            ends: Some(EdgeEnds::new(
                id(VertexId::mint, key),
                id(VertexId::mint, key),
            )),
            tolerance: None,
        });
        ir.geometry.pcurves.push(Pcurve {
            id: id(PcurveId::mint, key),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.0, parallel.v), Point2::new(1.0, 0.0)).unwrap(),
            ),
            metadata: PcurveMetadata::general(None, None, None),
        });
        ir.geometry.coedges.push(Coedge {
            id: id(CoedgeId::mint, key),
            owner_loop: id(LoopId::mint, key),
            edge: id(EdgeId::mint, key),
            radial_next: id(CoedgeId::mint, key),
            sense: parallel.sense,
            pcurves: vec![PcurveUse {
                pcurve: id(PcurveId::mint, key),
                isoparametric: None,
                parameter_range: None,
            }],
            use_curve: None,
        });
        ir.geometry.loops.push(Loop {
            id: id(LoopId::mint, key),
            face: id(FaceId::mint, "face"),
            boundary: LoopBoundary::Ring(
                LoopRing::new(vec![id(CoedgeId::mint, key)], Vec::new()).unwrap(),
            ),
        });
    }
    ir.geometry.faces.push(Face {
        id: id(FaceId::mint, "face"),
        shell: id(ShellId::mint, "shell"),
        surface: id(SurfaceId::mint, "surface"),
        sense,
        loops: FaceLoops::unspecified(
            parallels
                .iter()
                .map(|parallel| id(LoopId::mint, parallel.key))
                .collect(),
        ),
        name: None,
        color: None,
        tolerance: None,
    });
    ir.geometry.shells.push(Shell::new(
        id(ShellId::mint, "shell"),
        id(RegionId::mint, "region"),
    ));
    ir.geometry.regions.push(Region::new(
        id(RegionId::mint, "region"),
        id(BodyId::mint, "sheet"),
        vec![id(ShellId::mint, "shell")],
    ));
    ir.geometry.bodies.push(Body {
        id: id(BodyId::mint, "sheet"),
        kind: BodyKind::Sheet,
        transform: None,
        name: Some("Cap".to_owned()),
        color: None,
        visible: None,
        unstated: None,
    });
    ir.finalize();
    ir
}

/// The area of the zone of the sphere from latitude `v0` to `v1 > v0`:
/// `∫∫ R² cos v du dv`.
fn zone_area(v0: f64, v1: f64) -> f64 {
    TAU * RADIUS * RADIUS * (v1.sin() - v0.sin())
}

/// The face is written, the source face is the zone from `v0` to `v1`, and
/// read back the written surface spans that zone in `v`, with each trim
/// curve inside it.
fn assert_zone_written(ir: &CadIr, v0: f64, v1: f64) {
    assert_written_on(ir, zone_area(v0, v1), 1, [v0, v1]);
}

fn parallel(key: &'static str, v: f64, sense: Sense) -> Parallel {
    Parallel { key, v, sense }
}

/// A forward face whose circle runs toward +u lies left of it in `(u, v)`:
/// on the cap from the circle to the upper pole (spec usd.md §17.2).
#[test]
fn a_forward_cap_left_of_its_circle_is_written_up_to_the_upper_pole() {
    let ir = sheet(Sense::Forward, &[parallel("rim", LATITUDE, Sense::Forward)]);
    assert_zone_written(&ir, LATITUDE, FRAC_PI_2);
}

/// A forward face whose circle runs toward −u lies on the cap down to the
/// lower pole.
#[test]
fn a_forward_cap_left_of_a_reversed_circle_is_written_down_to_the_lower_pole() {
    let ir = sheet(
        Sense::Forward,
        &[parallel("rim", LATITUDE, Sense::Reversed)],
    );
    assert_zone_written(&ir, -FRAC_PI_2, LATITUDE);
}

/// A reversed face lies right of its circle: with the circle toward +u, on
/// the cap down to the lower pole.
#[test]
fn a_reversed_cap_right_of_its_circle_is_written_down_to_the_lower_pole() {
    let ir = sheet(
        Sense::Reversed,
        &[parallel("rim", LATITUDE, Sense::Forward)],
    );
    assert_zone_written(&ir, -FRAC_PI_2, LATITUDE);
}

/// A reversed face whose circle runs toward −u lies on the cap up to the
/// upper pole.
#[test]
fn a_reversed_cap_right_of_a_reversed_circle_is_written_up_to_the_upper_pole() {
    let ir = sheet(
        Sense::Reversed,
        &[parallel("rim", LATITUDE, Sense::Reversed)],
    );
    assert_zone_written(&ir, LATITUDE, FRAC_PI_2);
}

/// A face between two circles about the axis is written on the zone between
/// them, as from the range of its pcurves.
#[test]
fn a_zone_between_two_circles_is_written_between_them() {
    let ir = sheet(
        Sense::Forward,
        &[
            parallel("lower", LATITUDE, Sense::Forward),
            parallel("upper", 0.4, Sense::Reversed),
        ],
    );
    assert_zone_written(&ir, LATITUDE, 0.4);
}
