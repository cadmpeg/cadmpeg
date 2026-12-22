// SPDX-License-Identifier: Apache-2.0
//! The pole cap of a sphere face that one circle about the axis bounds.

use std::f64::consts::{FRAC_PI_2, TAU};
use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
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
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};
use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection};

use crate::UsdCodec;

/// Sphere radius.
const RADIUS: f64 = 5.0;
/// Latitude of the circle of a cap.
const LATITUDE: f64 = -0.7;
/// Relative agreement of a source area with its closed form.
const RATIO: f64 = 1e-6;
/// Agreement of a written angle knot with the cap end it covers, over the
/// slack the writer adds to a parameter box.
const KNOT_SLACK: f64 = 1e-5;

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
        non_boundary_wires: Vec::new(),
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

/// The export loss codes and messages of the USD write of `ir`.
fn losses(ir: &CadIr) -> Vec<(String, String)> {
    UsdCodec
        .plan(EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("usda-1.0")))
        .unwrap()
        .report()
        .losses
        .iter()
        .map(|loss| (loss.code.to_string(), loss.message.clone()))
        .collect()
}

fn has(losses: &[(String, String)], code: &str) -> bool {
    losses.iter().any(|(found, _)| found.ends_with(code))
}

/// The area of the body of `ir`.
fn area(ir: &CadIr) -> f64 {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    let report = Measurer::new(
        MeasureInput {
            ir,
            fidelity: None,
            geometry_transferred: true,
        },
        MeasureOptions::default(),
    )
    .measure(&ctx, &Selection::default())
    .unwrap();
    let [body] = report.bodies().as_slice() else {
        panic!("one body")
    };
    let area = body.area().as_ref().unwrap();
    area.measured()
        .unwrap_or_else(|| panic!("{area:?}"))
        .value()
        .value
        .get()
}

/// `ir` written to USD and read back.
fn round_trip(ir: &CadIr) -> CadIr {
    let plan = UsdCodec
        .plan(EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("usda-1.0")))
        .unwrap();
    let mut written = Vec::new();
    plan.write_to(&mut written).unwrap();
    UsdCodec
        .decode(&mut Cursor::new(written), &DecodeOptions::default())
        .unwrap()
        .ir()
        .clone()
}

/// The domain of `v` of the one NURBS surface of `ir`. The knots of an angle
/// are angles (spec §17.3), so this is the latitude interval the face was
/// written on.
fn latitude_domain(ir: &CadIr) -> [f64; 2] {
    let [surface] = ir.geometry.surfaces.as_slice() else {
        panic!("one surface")
    };
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = &surface.geometry else {
        panic!("a NURBS surface")
    };
    let knots = nurbs.v_knots().as_slice();
    let degree = usize::try_from(nurbs.v_degree()).unwrap();
    [knots[degree], knots[knots.len() - 1 - degree]]
}

/// The face is written, the source face is the zone from `v0` to `v1`, and
/// read back the written surface spans that zone in `v`, with each trim
/// curve inside it.
fn assert_zone_written(ir: &CadIr, v0: f64, v1: f64) {
    let losses = losses(ir);
    assert!(!has(&losses, "export.brep-not-written"), "{losses:?}");
    assert!(!has(&losses, "export.face-not-written"), "{losses:?}");
    let area = area(ir);
    let expected = zone_area(v0, v1);
    assert!((area - expected).abs() <= RATIO * area, "{area} {expected}");
    let read = round_trip(ir);
    let domain = latitude_domain(&read);
    for (got, want) in domain.into_iter().zip([v0, v1]) {
        assert!((got - want).abs() <= KNOT_SLACK, "{domain:?} {v0} {v1}");
    }
    let mut trims = 0;
    for pcurve in &read.geometry.pcurves {
        let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
            continue;
        };
        trims += 1;
        for point in nurbs.control_points() {
            let v = point.get().v;
            assert!(
                v >= domain[0] - KNOT_SLACK && v <= domain[1] + KNOT_SLACK,
                "{v} {domain:?}"
            );
        }
    }
    assert!(trims > 0);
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
