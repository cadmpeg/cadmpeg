// SPDX-License-Identifier: Apache-2.0
//! The tube band of a torus face that two whole-turn circles bound.

use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::geometry::analytic::{CircleCurve, TorusSurface};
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

/// Distance from the torus center to the tube center.
const MAJOR: f64 = 10.0;
/// Tube radius.
const MINOR: f64 = 2.0;
/// Relative agreement of a source area with its closed form.
const RATIO: f64 = 1e-6;
/// Agreement of a written angle knot with the band end it covers, over the
/// slack the writer adds to a parameter box.
const KNOT_SLACK: f64 = 1e-5;

fn id<T>(mint: fn(String) -> Result<T, cadmpeg_ir::ids::IdentityError>, key: &str) -> T {
    mint(format!("test:model:torus-band#{key}")).unwrap()
}

/// Where a whole circle of the torus lies.
#[derive(Clone, Copy)]
enum Place {
    /// The circle about the axis at tube angle `v`; its parameter is `u`.
    Parallel(f64),
    /// The tube circle at angle `u` about the axis; its parameter is `−v`.
    Meridian(f64),
}

/// One loop of a face: one coedge on a whole circle of the torus.
#[derive(Clone, Copy)]
struct Circle {
    key: &'static str,
    place: Place,
    sense: Sense,
}

/// The center, axis, reference direction and radius of the circle at
/// `place`, and the line pcurve of its parameter `t`: origin and direction.
fn circle_frame(place: Place) -> (Point3, Vector3, Vector3, f64, [f64; 2], [f64; 2]) {
    match place {
        Place::Parallel(v) => (
            Point3::new(0.0, 0.0, MINOR * v.sin()),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            MAJOR + MINOR * v.cos(),
            [0.0, v],
            [1.0, 0.0],
        ),
        Place::Meridian(u) => (
            Point3::new(MAJOR * u.cos(), MAJOR * u.sin(), 0.0),
            Vector3::new(-u.sin(), u.cos(), 0.0),
            Vector3::new(u.cos(), u.sin(), 0.0),
            MINOR,
            [u, 0.0],
            [0.0, -1.0],
        ),
    }
}

/// A sheet with one face on the torus about `z` through the origin, with
/// major radius [`MAJOR`] and tube radius [`MINOR`]. Each loop is one
/// coedge on a whole circle, with the line pcurve of the circle's parameter
/// over the edge range `t ∈ [0, 2π]`, run in the coedge direction.
fn band(sense: Sense, circles: &[Circle]) -> CadIr {
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface {
        id: id(SurfaceId::mint, "surface"),
        source_object: None,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                MAJOR,
                MINOR,
            )
            .unwrap(),
        )),
    });
    for circle in circles {
        let key = circle.key;
        let (center, axis, reference, radius, origin, direction) = circle_frame(circle.place);
        let start = Point3::new(
            center.x + radius * reference.x,
            center.y + radius * reference.y,
            center.z + radius * reference.z,
        );
        ir.geometry.points.push(Point::new(
            id(PointId::mint, key),
            cadmpeg_ir::units::FinitePoint3::new(start).unwrap(),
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
                CircleCurve::try_new(center, axis, reference, radius).unwrap(),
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
                LinePcurve::try_new(
                    Point2::new(origin[0], origin[1]),
                    Point2::new(direction[0], direction[1]),
                )
                .unwrap(),
            ),
            metadata: PcurveMetadata::general(None, None, None),
        });
        ir.geometry.coedges.push(Coedge {
            id: id(CoedgeId::mint, key),
            owner_loop: id(LoopId::mint, key),
            edge: id(EdgeId::mint, key),
            radial_next: id(CoedgeId::mint, key),
            sense: circle.sense,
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
            circles
                .iter()
                .map(|circle| id(LoopId::mint, circle.key))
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
        name: Some("Band".to_owned()),
        color: None,
        visible: None,
        unstated: None,
    });
    ir.finalize();
    ir
}

/// The area of the tube band from `v0` to `v1 > v0` over a whole turn of
/// `u`: `∫∫ r (R + r cos v) du dv`.
fn band_area(v0: f64, v1: f64) -> f64 {
    TAU * MINOR * (MAJOR * (v1 - v0) + MINOR * (v1.sin() - v0.sin()))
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

/// The domain of parameter `axis` (`0` for `u`, `1` for `v`) of the one
/// NURBS surface of `ir`. The knots of an angle are angles (spec §17.3), so
/// this is the interval of that angle the face was written on.
fn angle_domain(ir: &CadIr, axis: usize) -> [f64; 2] {
    let [surface] = ir.geometry.surfaces.as_slice() else {
        panic!("one surface")
    };
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = &surface.geometry else {
        panic!("a NURBS surface")
    };
    let (knots, degree) = if axis == 0 {
        (nurbs.u_knots().as_slice(), nurbs.u_degree())
    } else {
        (nurbs.v_knots().as_slice(), nurbs.v_degree())
    };
    let degree = usize::try_from(degree).unwrap();
    [knots[degree], knots[knots.len() - 1 - degree]]
}

/// The face is written, the source face has area `expected_area`, and read
/// back the written surface spans `range` of parameter `axis`, with each
/// trim curve inside it.
fn assert_written_on(ir: &CadIr, expected_area: f64, axis: usize, range: [f64; 2]) {
    let losses = losses(ir);
    assert!(!has(&losses, "export.brep-not-written"), "{losses:?}");
    assert!(!has(&losses, "export.face-not-written"), "{losses:?}");
    let area = area(ir);
    assert!(
        (area - expected_area).abs() <= RATIO * area,
        "{area} {expected_area}"
    );
    let read = round_trip(ir);
    let domain = angle_domain(&read, axis);
    for (got, want) in domain.into_iter().zip(range) {
        assert!((got - want).abs() <= KNOT_SLACK, "{domain:?} {range:?}");
    }
    let mut trims = 0;
    for pcurve in &read.geometry.pcurves {
        let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
            continue;
        };
        trims += 1;
        for point in nurbs.control_points() {
            let at = if axis == 0 {
                point.get().u
            } else {
                point.get().v
            };
            assert!(
                at >= domain[0] - KNOT_SLACK && at <= domain[1] + KNOT_SLACK,
                "{at} {domain:?}"
            );
        }
    }
    assert!(trims > 0);
}

/// The face is written on the tube band from `v0` to `v1`.
fn assert_band_written(ir: &CadIr, v0: f64, v1: f64) {
    assert_written_on(ir, band_area(v0, v1), 1, [v0, v1]);
}

const BOTTOM: f64 = -FRAC_PI_2;
const INNER: f64 = PI;

fn parallel(key: &'static str, v: f64, sense: Sense) -> Circle {
    Circle {
        key,
        place: Place::Parallel(v),
        sense,
    }
}

/// A reversed face whose circle at `v = −π/2` runs toward +u and whose
/// circle at `v = π` runs toward −u lies right of both in `(u, v)`: on the
/// band from `π` to `3π/2`, not on the band between the two pcurve values
/// (spec usd.md §17.2).
#[test]
fn a_reversed_band_below_its_inner_circle_is_written_on_that_band() {
    let ir = band(
        Sense::Reversed,
        &[
            parallel("bottom", BOTTOM, Sense::Forward),
            parallel("inner", INNER, Sense::Reversed),
        ],
    );
    assert_band_written(&ir, INNER, BOTTOM + TAU);
}

/// The band does not depend on the order of the two loops.
#[test]
fn the_band_does_not_depend_on_the_order_of_its_loops() {
    let ir = band(
        Sense::Reversed,
        &[
            parallel("inner", INNER, Sense::Reversed),
            parallel("bottom", BOTTOM, Sense::Forward),
        ],
    );
    assert_band_written(&ir, INNER, BOTTOM + TAU);
}

/// A forward face lies left of its loops: with the circle at `v = −π/2`
/// running toward −u and the one at `v = π` toward +u, on the band from `π`
/// to `3π/2`.
#[test]
fn a_forward_band_left_of_loops_that_run_the_other_way_is_written_below_its_inner_circle() {
    let ir = band(
        Sense::Forward,
        &[
            parallel("bottom", BOTTOM, Sense::Reversed),
            parallel("inner", INNER, Sense::Forward),
        ],
    );
    assert_band_written(&ir, INNER, BOTTOM + TAU);
}

/// Where the loops bound the band between their pcurve values, the face is
/// written on that band, as from the range of its pcurves.
#[test]
fn a_band_between_its_pcurve_values_is_written_on_that_band() {
    let ir = band(
        Sense::Forward,
        &[
            parallel("bottom", BOTTOM, Sense::Forward),
            parallel("inner", INNER, Sense::Reversed),
        ],
    );
    assert_band_written(&ir, BOTTOM, INNER);
}

/// Two loops that both have the face on the side toward −v do not decide
/// its band, so the body is not written as a B-rep.
#[test]
fn a_band_whose_loops_have_it_on_the_same_side_is_not_written() {
    let ir = band(
        Sense::Reversed,
        &[
            parallel("bottom", BOTTOM, Sense::Forward),
            parallel("inner", INNER, Sense::Forward),
        ],
    );
    let losses = losses(&ir);
    assert!(
        losses
            .iter()
            .any(|(code, message)| code.ends_with("export.brep-not-written")
                && message.contains("tube band")),
        "{losses:?}"
    );
}

/// Two tube circles bound a sector of the torus about its axis, which keeps
/// the range of its pcurves.
#[test]
fn a_sector_between_two_tube_circles_keeps_the_range_of_its_pcurves() {
    let ir = band(
        Sense::Forward,
        &[
            Circle {
                key: "start",
                place: Place::Meridian(0.0),
                sense: Sense::Forward,
            },
            Circle {
                key: "end",
                place: Place::Meridian(FRAC_PI_2),
                sense: Sense::Reversed,
            },
        ],
    );
    assert_written_on(&ir, PI * PI * MAJOR * MINOR, 0, [0.0, FRAC_PI_2]);
}
