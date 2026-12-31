// SPDX-License-Identifier: Apache-2.0
//! Exact closed-face solid round trips.

use std::f64::consts::PI;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::{CircleCurve, DegenerateCurve, TorusSurface};
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{DirectedParameterRange, FinitePoint3};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;
use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection};

use crate::test_support::exchange::{decode_source, written_step};
use crate::StepSchema;

const EPS_VOLUME: f64 = 1.0e-8;

fn id<T>(
    mint: fn(String) -> Result<T, cadmpeg_ir::ids::IdentityError>,
    kind: &str,
    index: usize,
) -> T {
    mint(format!("test:closed:{kind}#{index}")).expect("identity")
}

fn solid(ir: &mut CadIr, surfaces: Vec<(SolvedSurfaceGeometry, Sense)>) {
    let b = ir.geometry.bodies.len();
    let body = id(BodyId::mint, "body", b);
    let region = id(RegionId::mint, "region", b);
    let mut shells = Vec::new();
    for (geometry, sense) in surfaces {
        let index = ir.geometry.faces.len();
        let shell = id(ShellId::mint, "shell", index);
        let surface = id(SurfaceId::mint, "surface", index);
        let face = id(FaceId::mint, "face", index);
        ir.geometry.surfaces.push(Surface::new(
            surface.clone(),
            SurfaceGeometry::Solved(geometry),
        ));
        ir.geometry.faces.push(Face::new(
            face.clone(),
            shell.clone(),
            surface,
            sense,
            FaceLoops::unspecified(Vec::new()),
        ));
        ir.geometry
            .shells
            .push(Shell::new(shell.clone(), region.clone()));
        shells.push(shell);
    }
    ir.geometry
        .regions
        .push(Region::new(region.clone(), body.clone(), shells));
    ir.geometry.bodies.push(Body::new(body, BodyKind::Solid));
}

fn sphere(radius: f64) -> SolvedSurfaceGeometry {
    cadmpeg_test_support::model::z_sphere(radius)
}

fn torus(radius: f64) -> SolvedSurfaceGeometry {
    cadmpeg_test_support::model::z_torus(4.0, radius)
}

const CIRCLE: [(f64, f64); 9] = [
    (1.0, 0.0),
    (1.0, 1.0),
    (0.0, 1.0),
    (-1.0, 1.0),
    (-1.0, 0.0),
    (-1.0, -1.0),
    (0.0, -1.0),
    (1.0, -1.0),
    (1.0, 0.0),
];

fn nurbs(spheroid: bool, reversed: bool) -> SolvedSurfaceGeometry {
    revolved(
        &if spheroid {
            vec![(0.0, -3.0), (2.0, -3.0), (2.0, 0.0), (2.0, 3.0), (0.0, 3.0)]
        } else {
            CIRCLE.iter().map(|(r, z)| (4.0 + r, *z)).collect()
        },
        reversed,
    )
}

fn revolved(profile: &[(f64, f64)], reversed: bool) -> SolvedSurfaceGeometry {
    let weights = [
        1.0,
        std::f64::consts::FRAC_1_SQRT_2,
        1.0,
        std::f64::consts::FRAC_1_SQRT_2,
        1.0,
        std::f64::consts::FRAC_1_SQRT_2,
        1.0,
        std::f64::consts::FRAC_1_SQRT_2,
        1.0,
    ];
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0];
    let mut grid = Vec::new();
    let mut grid_weights = Vec::new();
    for (i, (x, y)) in CIRCLE.into_iter().enumerate() {
        grid.push(
            profile
                .iter()
                .map(|(r, z)| Point3::new(r * x, r * y, *z))
                .collect(),
        );
        grid_weights.push(
            profile
                .iter()
                .enumerate()
                .map(|(j, _)| weights[i] * weights[j])
                .collect(),
        );
    }
    let u = NurbsSurfaceAxis::new(2, knots.clone(), true);
    let v = if profile.len() == CIRCLE.len() {
        NurbsSurfaceAxis::new(2, knots, true)
    } else {
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0], false)
    };
    SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::new(
            u,
            v,
            NurbsPoleGrid::from_lanes(grid, Some(grid_weights)).expect("grid"),
            reversed,
        )
        .expect("NURBS"),
    )
}

fn poles(ir: &mut CadIr) {
    pole_pair(ir, 3.0);
}

fn pole_pair(ir: &mut CadIr, height: f64) {
    for (index, z) in [-height, height].into_iter().enumerate() {
        let point = id(PointId::mint, "point", index);
        let vertex = id(VertexId::mint, "vertex", index);
        let lp = id(LoopId::mint, "loop", index);
        ir.geometry.points.push(Point::new(
            point.clone(),
            FinitePoint3::new(Point3::new(0.0, 0.0, z)).expect("point"),
            None,
        ));
        ir.geometry
            .vertices
            .push(Vertex::new(vertex.clone(), point));
        ir.geometry.loops.push(Loop {
            id: lp.clone(),
            face: ir.geometry.faces[0].id.clone(),
            boundary: LoopBoundary::Vertex {
                vertex,
                pcurves: Vec::new(),
            },
        });
        let mut loops: Vec<_> = ir.geometry.faces[0].loops.stated().cloned().collect();
        loops.push(lp);
        ir.geometry.faces[0].loops = FaceLoops::unspecified(loops);
    }
}

fn round_trip(ir: &CadIr, volumes: &[f64]) {
    for schema in [StepSchema::Ap214, StepSchema::Ap242Edition3] {
        let (text, report) = written_step(ir, schema);
        assert!(
            !report
                .losses
                .iter()
                .any(|loss| loss.code.local_code().starts_with("topology.")),
            "{:?}",
            report.losses
        );
        assert_eq!(
            text.matches("= CLOSED_SHELL(").count(),
            ir.geometry.shells.len()
        );
        let decoded = decode_source(text);
        let ir2 = decoded.ir();
        assert_eq!(ir2.geometry.faces.len(), ir.geometry.faces.len());
        assert_eq!(ir2.geometry.bodies.len(), volumes.len());
        assert!(ir2
            .geometry
            .bodies
            .iter()
            .all(|body| body.kind == BodyKind::Solid));
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).expect("context");
        let measured = Measurer::new(
            MeasureInput {
                ir: ir2,
                fidelity: None,
                geometry_transferred: true,
            },
            MeasureOptions::default(),
        )
        .measure(&ctx, &Selection::default())
        .expect("measure");
        for (body, expected) in measured.bodies().iter().zip(volumes) {
            let volume = body
                .volume()
                .as_ref()
                .and_then(|v| v.measured())
                .unwrap_or_else(|| panic!("volume: {body:?}"));
            assert!(
                (volume.value().value.get() - expected).abs()
                    <= volume.numeric_error().get() + EPS_VOLUME * expected.abs(),
                "{body:?}"
            );
        }
    }
}

#[test]
fn full_sphere_round_trips_with_polarity() {
    for radius in [2.0, -2.0] {
        let mut ir = CadIr::empty();
        solid(
            &mut ir,
            vec![(
                sphere(radius),
                if radius > 0.0 {
                    Sense::Forward
                } else {
                    Sense::Reversed
                },
            )],
        );
        round_trip(&ir, &[4.0 * PI * 8.0 / 3.0]);
    }
}

#[test]
fn full_torus_round_trips_with_polarity() {
    for radius in [1.0, -1.0] {
        let mut ir = CadIr::empty();
        solid(&mut ir, vec![(torus(radius), Sense::Forward)]);
        round_trip(&ir, &[8.0 * PI * PI]);
    }
}

#[test]
fn spheroid_with_two_poles_round_trips_with_polarity() {
    for reversed in [false, true] {
        let mut ir = CadIr::empty();
        solid(
            &mut ir,
            vec![(
                nurbs(true, reversed),
                if reversed {
                    Sense::Reversed
                } else {
                    Sense::Forward
                },
            )],
        );
        poles(&mut ir);
        round_trip(&ir, &[16.0 * PI]);
    }
}

#[test]
fn doubly_periodic_nurbs_torus_round_trips_with_polarity() {
    for reversed in [false, true] {
        let mut ir = CadIr::empty();
        solid(
            &mut ir,
            vec![(
                nurbs(false, reversed),
                if reversed {
                    Sense::Reversed
                } else {
                    Sense::Forward
                },
            )],
        );
        round_trip(&ir, &[8.0 * PI * PI]);
    }
}

#[test]
fn a_nurbs_torus_that_meets_its_axis_at_the_tube_seam_round_trips() {
    let mut ir = CadIr::empty();
    let profile: Vec<_> = CIRCLE.iter().map(|(r, z)| (1.0 - r, -z)).collect();
    solid(&mut ir, vec![(revolved(&profile, false), Sense::Forward)]);
    round_trip(&ir, &[2.0 * PI * PI]);
}

#[test]
fn hollow_sphere_and_inner_ball_round_trip() {
    let mut ir = CadIr::empty();
    solid(
        &mut ir,
        vec![
            (sphere(5.0), Sense::Forward),
            (sphere(4.0), Sense::Reversed),
        ],
    );
    solid(&mut ir, vec![(sphere(2.0), Sense::Forward)]);
    round_trip(
        &ir,
        &[4.0 * PI * (125.0 - 64.0) / 3.0, 4.0 * PI * 8.0 / 3.0],
    );
}

#[test]
fn a_hollow_sphere_names_its_solid_with_voids_after_its_body() {
    let mut ir = CadIr::empty();
    solid(
        &mut ir,
        vec![
            (sphere(5.0), Sense::Forward),
            (sphere(4.0), Sense::Reversed),
        ],
    );
    ir.geometry.bodies[0].name = Some("Shell".to_owned());
    let text = written_step(&ir, StepSchema::Ap242Edition3).0;
    assert!(text.contains(" = BREP_WITH_VOIDS('Shell',"), "{text}");
    let decoded = decode_source(text.into_bytes());
    assert_eq!(
        decoded.ir().geometry.bodies[0].name.as_deref(),
        Some("Shell")
    );
}

#[test]
fn self_intersecting_loopless_torus_keeps_its_loss() {
    for minor in [4.0, 5.0] {
        let mut ir = CadIr::empty();
        let surface = TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            4.0,
            minor,
        )
        .expect("torus carrier");
        solid(
            &mut ir,
            vec![(SolvedSurfaceGeometry::Torus(surface), Sense::Forward)],
        );
        let (bytes, report) = written_step(&ir, StepSchema::Ap214);
        assert!(report
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::StepLossCode::FaceNoWritableBounds.kind()));
        assert!(!bytes.contains("= ADVANCED_FACE("));
    }
}

fn spindle_pole_domain(sense: Sense) {
    let major: f64 = 2.0;
    let minor: f64 = 5.0;
    let height = (minor * minor - major * major).sqrt();
    let angle = (-major / minor).acos();
    let apple =
        2.0 * PI * (minor * minor * height - height.powi(3) / 3.0 + major * minor * minor * angle);
    let lemon = apple - 2.0 * PI * PI * major * minor * minor;
    let volume = if sense == Sense::Forward {
        apple
    } else {
        lemon
    };
    let mut ir = CadIr::empty();
    solid(
        &mut ir,
        vec![(
            SolvedSurfaceGeometry::Torus(
                TorusSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    major,
                    minor,
                )
                .expect("spun circle carrier"),
            ),
            sense,
        )],
    );
    pole_pair(&mut ir, height);
    round_trip(&ir, &[volume]);
}

#[test]
fn spindle_apple_pole_domain_round_trips_as_an_exact_solid() {
    spindle_pole_domain(Sense::Forward);
}

#[test]
fn spindle_lemon_pole_domain_round_trips_as_an_exact_solid() {
    spindle_pole_domain(Sense::Reversed);
}

#[test]
fn spindle_poles_require_a_resolved_outer_solid_shell() {
    for case in ["one-pole", "off-axis", "sheet", "signed-tube", "horn"] {
        let mut ir = CadIr::empty();
        let surface = TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            if case == "signed-tube" {
                -5.0
            } else if case == "horn" {
                2.0
            } else {
                5.0
            },
        )
        .expect("spindle carrier");
        solid(
            &mut ir,
            vec![(SolvedSurfaceGeometry::Torus(surface), Sense::Forward)],
        );
        pole_pair(&mut ir, if case == "horn" { 0.0 } else { 21.0_f64.sqrt() });
        match case {
            "one-pole" => {
                ir.geometry.faces[0].loops =
                    FaceLoops::unspecified(vec![ir.geometry.loops[0].id.clone()]);
            }
            "off-axis" => {
                ir.geometry.points[0] = Point::new(
                    ir.geometry.points[0].id.clone(),
                    FinitePoint3::new(Point3::new(1.0, 0.0, -21.0_f64.sqrt())).expect("point"),
                    None,
                );
            }
            "sheet" => ir.geometry.bodies[0].kind = BodyKind::Sheet,
            _ => {}
        }
        let (text, report) = written_step(&ir, StepSchema::Ap214);
        if case != "sheet" {
            assert!(
                report
                    .losses
                    .iter()
                    .any(|loss| loss.code
                        == crate::loss::StepLossCode::RegionSolidReducedToSheet.kind()),
                "{case}"
            );
        }
        assert_eq!(text.matches("= ADVANCED_FACE(").count(), 1, "{case}");
        assert!(!text.contains("= CLOSED_SHELL("), "{case}");
        assert!(!text.contains("= DEGENERATE_TOROIDAL_SURFACE("), "{case}");
    }
}

/// A loop of `face` over one edge from a vertex at `at` to the same vertex.
fn one_edge_loop(
    ir: &mut CadIr,
    face: usize,
    at: Point3,
    curve: Option<SolvedCurveGeometry>,
    pcurve: Option<[Point2; 2]>,
) {
    let index = ir.geometry.loops.len();
    let point = id(PointId::mint, "point", index);
    let vertex = id(VertexId::mint, "vertex", index);
    let edge = id(EdgeId::mint, "edge", index);
    let coedge = id(CoedgeId::mint, "coedge", index);
    let lp = id(LoopId::mint, "loop", index);
    let g = &mut ir.geometry;
    g.points.push(Point::new(
        point.clone(),
        FinitePoint3::new(at).expect("point"),
        None,
    ));
    g.vertices.push(Vertex::new(vertex.clone(), point));
    let curve = curve.map(|geometry| {
        let curve = id(CurveId::mint, "curve", index);
        g.curves
            .push(Curve::new(curve.clone(), CurveGeometry::Solved(geometry)));
        curve
    });
    g.edges.push(Edge {
        ends: Some(EdgeEnds::new(vertex.clone(), vertex)),
        ..Edge::new(edge.clone(), EdgeCarrier::unbounded(curve))
    });
    let pcurves = pcurve.map(|points| {
        let pcurve = id(PcurveId::mint, "pcurve", index);
        g.pcurves.push(Pcurve {
            id: pcurve.clone(),
            geometry: PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    points.to_vec(),
                    None,
                    false,
                )
                .expect("pcurve"),
            },
            metadata: PcurveMetadata::default(),
        });
        PcurveUse {
            parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).expect("range")),
            ..PcurveUse::new(pcurve)
        }
    });
    g.coedges.push(Coedge {
        pcurves: pcurves.into_iter().collect(),
        ..Coedge::new(
            coedge.clone(),
            lp.clone(),
            edge,
            coedge.clone(),
            Sense::Forward,
        )
    });
    g.loops.push(Loop {
        id: lp.clone(),
        face: g.faces[face].id.clone(),
        boundary: LoopBoundary::Ring(LoopRing::single(coedge)),
    });
    let mut loops: Vec<_> = g.faces[face].loops.stated().cloned().collect();
    loops.push(lp);
    g.faces[face].loops = FaceLoops::unspecified(loops);
}

fn point_curve(at: Point3) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Degenerate(DegenerateCurve::try_new(at).expect("point curve"))
}

/// The two poles of `face` at `-height` and `height`, each as one edge.
/// `with` states whether the edges have a curve and a pcurve.
fn pole_edges(ir: &mut CadIr, face: usize, height: f64, with: (bool, bool)) {
    for side in [-1.0, 1.0] {
        let at = Point3::new(0.0, 0.0, side * height);
        let v = side * PI / 2.0;
        one_edge_loop(
            ir,
            face,
            at,
            with.0.then(|| point_curve(at)),
            with.1
                .then_some([Point2::new(0.0, v), Point2::new(2.0 * PI, v)]),
        );
    }
}

#[test]
fn a_sphere_over_the_edges_of_its_poles_round_trips_as_a_solid() {
    for with in [(true, false), (true, true), (false, true)] {
        let mut ir = CadIr::empty();
        solid(&mut ir, vec![(sphere(2.0), Sense::Forward)]);
        pole_edges(&mut ir, 0, 2.0, with);
        let (text, report) = written_step(&ir, StepSchema::Ap214);
        assert_eq!(text.matches("= VERTEX_LOOP(").count(), 2);
        assert!(!text.contains("= EDGE_CURVE("));
        assert!(!report
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::StepLossCode::RegionSolidReducedToSheet.kind()));
        round_trip(&ir, &[4.0 * PI * 8.0 / 3.0]);
    }
}

#[test]
fn a_void_over_the_edges_of_its_poles_round_trips_in_its_solid() {
    for with in [(true, false), (true, true), (false, true)] {
        let mut ir = CadIr::empty();
        solid(
            &mut ir,
            vec![
                (sphere(5.0), Sense::Forward),
                (sphere(4.0), Sense::Reversed),
            ],
        );
        pole_edges(&mut ir, 1, 4.0, with);
        round_trip(&ir, &[4.0 * PI * (125.0 - 64.0) / 3.0]);
    }
}

#[test]
fn a_torus_over_an_edge_at_one_point_round_trips_as_a_solid() {
    let mut ir = CadIr::empty();
    solid(&mut ir, vec![(torus(1.0), Sense::Forward)]);
    let at = Point3::new(5.0, 0.0, 0.0);
    one_edge_loop(&mut ir, 0, at, Some(point_curve(at)), None);
    round_trip(&ir, &[8.0 * PI * PI]);
}

#[test]
fn a_spindle_sheet_over_the_edges_of_its_poles_round_trips_as_a_solid() {
    let (major, minor): (f64, f64) = (2.0, 5.0);
    let height = (minor * minor - major * major).sqrt();
    let angle = (-major / minor).acos();
    let volume =
        2.0 * PI * (minor * minor * height - height.powi(3) / 3.0 + major * minor * minor * angle);
    let mut ir = CadIr::empty();
    let surface = TorusSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        major,
        minor,
    )
    .expect("spindle carrier");
    solid(
        &mut ir,
        vec![(SolvedSurfaceGeometry::Torus(surface), Sense::Forward)],
    );
    pole_edges(&mut ir, 0, height, (true, false));
    round_trip(&ir, &[volume]);
}

#[test]
fn a_sphere_with_an_unmatched_edge_stays_open() {
    let circle = SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("equator"),
    );
    for pole in [false, true] {
        let mut ir = CadIr::empty();
        solid(&mut ir, vec![(sphere(2.0), Sense::Forward)]);
        let equator = Point3::new(2.0, 0.0, 0.0);
        one_edge_loop(&mut ir, 0, equator, Some(circle.clone()), None);
        if pole {
            let at = Point3::new(0.0, 0.0, 2.0);
            one_edge_loop(&mut ir, 0, at, Some(point_curve(at)), None);
        }
        let (text, report) = written_step(&ir, StepSchema::Ap214);
        assert!(report
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::StepLossCode::RegionSolidReducedToSheet.kind()));
        assert_eq!(text.matches("= ADVANCED_FACE(").count(), 1);
        assert!(!text.contains("= CLOSED_SHELL("));
    }
}
