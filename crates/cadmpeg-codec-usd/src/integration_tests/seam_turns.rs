// SPDX-License-Identifier: Apache-2.0
//! Round-trip and measurement checks for full-turn faces with seam edges.

use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, LineCurve, PlaneSurface, TorusSurface,
};
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata,
};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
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
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};
use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection};

use crate::UsdCodec;

const MEASURE_RATIO: f64 = 1e-6;
const SEAM_TOL: f64 = 1e-12;
const TRIM_SLACK: f64 = 1e-10;

fn id<T>(mint: fn(String) -> Result<T, cadmpeg_ir::ids::IdentityError>, key: &str) -> T {
    mint(format!("test:model:seam-turn#{key}")).unwrap()
}

type CoedgeSpec<'a> = (&'a str, &'a str, Sense, &'a str, [f64; 2], &'a str);

struct IrBuilder {
    ir: CadIr,
}

impl IrBuilder {
    fn new(kind: BodyKind, name: &str) -> Self {
        let mut ir = CadIr::empty();
        ir.geometry.shells.push(Shell::new(
            id(ShellId::mint, "shell"),
            id(RegionId::mint, "region"),
        ));
        ir.geometry.regions.push(Region::new(
            id(RegionId::mint, "region"),
            id(BodyId::mint, "body"),
            vec![id(ShellId::mint, "shell")],
        ));
        ir.geometry.bodies.push(Body {
            name: Some(name.to_owned()),
            ..Body::new(id(BodyId::mint, "body"), kind)
        });
        Self { ir }
    }

    fn vertex(&mut self, key: &str, p: Point3) {
        self.ir.geometry.points.push(Point::new(
            id(PointId::mint, key),
            FinitePoint3::new(p).unwrap(),
            None,
        ));
        self.ir
            .geometry
            .vertices
            .push(Vertex::new(id(VertexId::mint, key), id(PointId::mint, key)));
    }

    fn surface(&mut self, key: &str, geometry: SolvedSurfaceGeometry) {
        self.ir.geometry.surfaces.push(Surface::new(
            id(SurfaceId::mint, key),
            SurfaceGeometry::Solved(geometry),
        ));
    }

    fn edge(
        &mut self,
        key: &str,
        curve: SolvedCurveGeometry,
        range: [f64; 2],
        start: &str,
        end: &str,
    ) {
        self.ir.geometry.curves.push(Curve::new(
            id(CurveId::mint, key),
            CurveGeometry::Solved(curve),
        ));
        self.ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(
                id(VertexId::mint, start),
                id(VertexId::mint, end),
            )),
            ..Edge::new(
                id(EdgeId::mint, key),
                EdgeCarrier::new(Some(id(CurveId::mint, key)), Some(range)).unwrap(),
            )
        });
    }

    fn line_pcurve(&mut self, key: &str, from: [f64; 2], to: [f64; 2]) -> [f64; 2] {
        let dir = [to[0] - from[0], to[1] - from[1]];
        self.ir.geometry.pcurves.push(Pcurve {
            id: id(PcurveId::mint, key),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(from[0], from[1]), Point2::new(dir[0], dir[1]))
                    .unwrap(),
            ),
            metadata: PcurveMetadata::general(None, None, None),
        });
        [0.0, 1.0]
    }

    fn circle_pcurve(&mut self, key: &str, radius: f64) -> [f64; 2] {
        self.ir.geometry.pcurves.push(Pcurve {
            id: id(PcurveId::mint, key),
            geometry: PcurveGeometry::Circle(
                CirclePcurve::try_new(
                    Point2::new(0.0, 0.0),
                    Point2::new(1.0, 0.0),
                    Point2::new(0.0, 1.0),
                    radius,
                )
                .unwrap(),
            ),
            metadata: PcurveMetadata::general(None, None, None),
        });
        [0.0, TAU]
    }

    fn face(&mut self, key: &str, surface: &str, sense: Sense, coedges: &[CoedgeSpec<'_>]) {
        let loop_key = format!("{key}-loop");
        let mut ring = Vec::new();
        for &(ckey, edge, csense, pkey, prange, next) in coedges {
            self.ir.geometry.coedges.push(Coedge {
                pcurves: vec![PcurveUse {
                    parameter_range: Some(DirectedParameterRange::new(prange).unwrap()),
                    ..PcurveUse::new(id(PcurveId::mint, pkey))
                }],
                ..Coedge::new(
                    id(CoedgeId::mint, ckey),
                    id(LoopId::mint, &loop_key),
                    id(EdgeId::mint, edge),
                    id(CoedgeId::mint, next),
                    csense,
                )
            });
            ring.push(id(CoedgeId::mint, ckey));
        }
        self.ir.geometry.loops.push(Loop {
            id: id(LoopId::mint, &loop_key),
            face: id(FaceId::mint, key),
            boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).unwrap()),
        });
        self.ir.geometry.faces.push(Face::new(
            id(FaceId::mint, key),
            id(ShellId::mint, "shell"),
            id(SurfaceId::mint, surface),
            sense,
            FaceLoops::classified(id(LoopId::mint, &loop_key), Vec::new()),
        ));
    }

    fn finish(mut self) -> CadIr {
        self.ir.finalize();
        self.ir
    }
}

/// The NURBS form of `ir` as read back, after a check that the exact form is
/// valid and has the same measures.
fn round_trip_and_check(ir: &CadIr) -> CadIr {
    let plan = UsdCodec
        .plan(EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("usda-1.0")))
        .unwrap();
    let losses: Vec<_> = plan
        .report()
        .losses
        .iter()
        .map(|loss| (loss.code.to_string(), loss.message.clone()))
        .collect();
    assert!(
        !losses
            .iter()
            .any(|(c, _)| c.ends_with("export.brep-not-written")
                || c.ends_with("export.face-not-written")),
        "{losses:?}"
    );
    let mut written = Vec::new();
    plan.write_to(&mut written).unwrap();
    let read = UsdCodec
        .decode(&mut Cursor::new(written), &DecodeOptions::default())
        .unwrap()
        .ir()
        .clone();
    let nurbs = crate::test_support::nurbs_round_trip(ir);
    for form in [&read, &nurbs] {
        let check = cadmpeg_check::validate::validate_neutral(form).expect("validate read-back");
        assert!(check.is_ok(), "findings: {:#?}", check.findings);
    }
    let (exact, volume) = measure_area_volume(&read);
    let (area, nurbs_volume) = measure_area_volume(&nurbs);
    assert_close(exact, area, "area of the exact form");
    assert_eq!(volume.is_some(), nurbs_volume.is_some());
    if let Some((volume, nurbs_volume)) = volume.zip(nurbs_volume) {
        assert_close(volume, nurbs_volume, "volume of the exact form");
    }
    nurbs
}

fn measure_area_volume(ir: &CadIr) -> (f64, Option<f64>) {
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
        panic!("one body");
    };
    let area = body
        .area()
        .as_ref()
        .unwrap()
        .measured()
        .unwrap_or_else(|| panic!("area: {:?}", body.area()))
        .value()
        .value
        .get();
    let volume = if *body.kind() == BodyKind::Solid {
        Some(
            body.volume()
                .as_ref()
                .unwrap()
                .measured()
                .unwrap_or_else(|| panic!("volume: {:?}", body.volume()))
                .value()
                .value
                .get(),
        )
    } else {
        None
    };
    (area, volume)
}

fn assert_close(got: f64, want: f64, label: &str) {
    assert!(
        (got - want).abs() <= MEASURE_RATIO * want.abs().max(1.0),
        "{label}: got {got}, want {want}"
    );
}

fn find_curved_face_index(read: &CadIr) -> usize {
    read.geometry
        .faces
        .iter()
        .position(|face| {
            read.geometry.surfaces.iter().any(|surface| {
                surface.id == face.surface
                    && matches!(
                        &surface.geometry,
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs))
                            if nurbs.u_degree() > 1 || nurbs.v_degree() > 1
                    )
            })
        })
        .expect("a curved NURBS face")
}

fn assert_periodic_nurbs_axis(read: &CadIr, face_index: usize, axis: usize, point_tol: f64) {
    let face = &read.geometry.faces[face_index];
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = &read
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .unwrap()
        .geometry
    else {
        panic!("surface of face {face_index} is not NURBS");
    };
    let (knots, degree) = if axis == 0 {
        (nurbs.u_knots().as_slice(), nurbs.u_degree())
    } else {
        (nurbs.v_knots().as_slice(), nurbs.v_degree())
    };
    let deg = usize::try_from(degree).unwrap();
    let domain = [knots[deg], knots[knots.len() - 1 - deg]];
    assert!(
        (domain[1] - domain[0] - TAU).abs() <= SEAM_TOL,
        "axis {axis} domain {domain:?} is not 2π"
    );
    let (u_count, v_count) = (nurbs.u_count(), nurbs.v_count());
    if axis == 0 {
        for j in 0..v_count {
            let a = nurbs.pole(0, j).unwrap().get();
            let b = nurbs.pole(u_count - 1, j).unwrap().get();
            assert!(
                a.distance(b) <= point_tol,
                "u seam gap at row {j}: {a:?} vs {b:?}"
            );
        }
    } else {
        for i in 0..u_count {
            let a = nurbs.pole(i, 0).unwrap().get();
            let b = nurbs.pole(i, v_count - 1).unwrap().get();
            assert!(
                a.distance(b) <= point_tol,
                "v seam gap at col {i}: {a:?} vs {b:?}"
            );
        }
    }
    let face = &read.geometry.faces[face_index];
    for loop_id in face.loops.stated() {
        let lp = read
            .geometry
            .loops
            .iter()
            .find(|l| l.id == *loop_id)
            .unwrap();
        let LoopBoundary::Ring(ring) = &lp.boundary else {
            continue;
        };
        for cid in ring.coedges() {
            let coedge = read.geometry.coedges.iter().find(|c| c.id == *cid).unwrap();
            for pu in &coedge.pcurves {
                let pc = read
                    .geometry
                    .pcurves
                    .iter()
                    .find(|p| p.id == pu.pcurve)
                    .unwrap();
                let PcurveGeometry::Nurbs { nurbs: pc_nurbs } = &pc.geometry else {
                    continue;
                };
                for pt in pc_nurbs.control_points() {
                    let coord = if axis == 0 { pt.get().u } else { pt.get().v };
                    assert!(
                        coord >= domain[0] - TRIM_SLACK && coord <= domain[1] + TRIM_SLACK,
                        "trim {coord} outside {domain:?}"
                    );
                }
            }
        }
    }
}

fn seamed_solid(label: &str, side: SolvedSurfaceGeometry, [r0, r1]: [f64; 2], h: f64) -> CadIr {
    let slant = Vector3::new(r1 - r0, 0.0, h);
    let mut b = IrBuilder::new(BodyKind::Solid, label);
    b.vertex("bot", Point3::new(r0, 0.0, 0.0));
    b.vertex("top", Point3::new(r1, 0.0, h));
    b.surface("side", side);
    for (key, height) in [("bot", 0.0), ("top", h)] {
        b.surface(
            key,
            SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, height),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            ),
        );
    }
    for (key, height, radius, vertex) in [("c-bot", 0.0, r0, "bot"), ("c-top", h, r1, "top")] {
        b.edge(
            key,
            SolvedCurveGeometry::Circle(
                CircleCurve::try_new(
                    Point3::new(0.0, 0.0, height),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    radius,
                )
                .unwrap(),
            ),
            [0.0, TAU],
            vertex,
            vertex,
        );
    }
    b.edge(
        "seam",
        SolvedCurveGeometry::Line(LineCurve::new(
            FinitePoint3::new(Point3::new(r0, 0.0, 0.0)).unwrap(),
            cadmpeg_ir::units::UnitVector3::normalized(slant).unwrap(),
        )),
        [0.0, slant.norm()],
        "bot",
        "top",
    );
    let p_bot = b.line_pcurve("s-bot", [0.0, 0.0], [TAU, 0.0]);
    let p_s1 = b.line_pcurve("s-s1", [TAU, 0.0], [TAU, h]);
    let p_top = b.line_pcurve("s-top", [0.0, h], [TAU, h]);
    let p_s2 = b.line_pcurve("s-s2", [0.0, 0.0], [0.0, h]);
    let p_disc_b = b.circle_pcurve("d-bot", r0);
    let p_disc_t = b.circle_pcurve("d-top", r1);
    b.face(
        "side",
        "side",
        Sense::Forward,
        &[
            ("sb", "c-bot", Sense::Forward, "s-bot", p_bot, "db"),
            ("ss1", "seam", Sense::Forward, "s-s1", p_s1, "ss2"),
            (
                "st",
                "c-top",
                Sense::Reversed,
                "s-top",
                [p_top[1], p_top[0]],
                "dt",
            ),
            (
                "ss2",
                "seam",
                Sense::Reversed,
                "s-s2",
                [p_s2[1], p_s2[0]],
                "ss1",
            ),
        ],
    );
    b.face(
        "bot",
        "bot",
        Sense::Reversed,
        &[(
            "db",
            "c-bot",
            Sense::Reversed,
            "d-bot",
            [p_disc_b[1], p_disc_b[0]],
            "sb",
        )],
    );
    b.face(
        "top",
        "top",
        Sense::Forward,
        &[("dt", "c-top", Sense::Forward, "d-top", p_disc_t, "st")],
    );
    b.finish()
}

#[track_caller]
fn measure_full_turn(ir: &CadIr) -> (f64, f64) {
    let read = round_trip_and_check(ir);
    let side_face = find_curved_face_index(&read);
    assert_periodic_nurbs_axis(&read, side_face, 0, 1e-10);
    let (area, volume) = measure_area_volume(&read);
    (area, volume.unwrap())
}

/// Issue #1648 repro: a solid cylinder (r = 5 mm, h = 12 mm) whose side face
/// uses one vertical seam edge twice round-trips cleanly with exact `2π` `u`
/// domain, closed seam control points, and exact area and volume on read-back.
#[test]
fn full_turn_cylinder_solid_with_seam_round_trips_and_measures() {
    let (r, h) = (5.0, 12.0);
    let side = SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            r,
        )
        .unwrap(),
    );
    let (area, volume) = measure_full_turn(&seamed_solid("Cylinder", side, [r, r], h));
    assert_close(area, TAU * r * (r + h), "cylinder area");
    assert_close(volume, PI * r * r * h, "cylinder volume");
}

/// A range of 20,000 turns needs more arc spans than one arc can have. The
/// body keeps its exact B-rep then, without trim curves, and the report names it.
#[test]
fn a_body_whose_pcurve_turns_too_often_keeps_its_faces() {
    let radius = 5.0;
    let side = CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        radius,
    );
    let side = SolvedSurfaceGeometry::Cylinder(side.unwrap());
    let mut ir = seamed_solid("Cylinder", side, [radius; 2], 12.0);
    let is_circle = |pcurve: &&Pcurve| matches!(pcurve.geometry, PcurveGeometry::Circle(_));
    let circle = ir.geometry.pcurves.iter().find(is_circle).unwrap();
    let circle = circle.id.clone();
    let uses = ir.geometry.coedges.iter_mut();
    let turning = uses.flat_map(|coedge| &mut coedge.pcurves);
    for turning in turning.filter(|turning| turning.pcurve == circle) {
        turning.parameter_range = Some(DirectedParameterRange::new([0.0, 20_000.0 * TAU]).unwrap());
    }
    let (text, report) = crate::test_support::encode(&ir);
    let named = |code: &str| {
        let losses = report.losses.iter();
        losses
            .filter(|loss| loss.code.to_string().ends_with(code))
            .count()
    };
    for (code, count) in [
        ("export.brep-untrimmed", 1),
        ("export.brep-not-written", 0),
        ("export.face-not-written", 0),
    ] {
        assert_eq!(named(code), count, "{code}: {:?}", report.losses);
    }
    assert!(text.contains("def PrelimBrep"), "{text}");
}

#[test]
fn full_turn_cone_frustum_solid_with_seam_round_trips_and_measures() {
    let (r0, r1, h): (f64, f64, f64) = (2.0, 6.0, 8.0);
    let half_angle = ((r1 - r0) / h).atan();
    let side = SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            r0,
            1.0,
            half_angle,
        )
        .unwrap(),
    );
    let (area, volume) = measure_full_turn(&seamed_solid("Frustum", side, [r0, r1], h));
    let seam_len = Vector3::new(r1 - r0, 0.0, h).norm();
    let want_area = PI * (r0 + r1) * seam_len + PI * (r0 * r0 + r1 * r1);
    let want_vol = PI * h * (r0 * r0 + r0 * r1 + r1 * r1) / 3.0;
    assert_close(area, want_area, "cone area");
    assert_close(volume, want_vol, "cone volume");
}

#[test]
fn full_torus_and_elbow_with_seams_round_trip_and_measure() {
    let (major, minor) = (10.0, 2.0);
    let mut full = IrBuilder::new(BodyKind::Solid, "Torus");
    full.vertex("v", Point3::new(major + minor, 0.0, 0.0));
    full.surface(
        "torus",
        SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                major,
                minor,
            )
            .unwrap(),
        ),
    );
    full.edge(
        "u-seam",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                major + minor,
            )
            .unwrap(),
        ),
        [0.0, TAU],
        "v",
        "v",
    );
    full.edge(
        "v-seam",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(major, 0.0, 0.0),
                Vector3::new(0.0, -1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                minor,
            )
            .unwrap(),
        ),
        [0.0, TAU],
        "v",
        "v",
    );
    let pu0 = full.line_pcurve("u0", [0.0, 0.0], [TAU, 0.0]);
    let pv1 = full.line_pcurve("v1", [TAU, 0.0], [TAU, TAU]);
    let pu1 = full.line_pcurve("u1", [0.0, TAU], [TAU, TAU]);
    let pv0 = full.line_pcurve("v0", [0.0, 0.0], [0.0, TAU]);
    full.face(
        "torus",
        "torus",
        Sense::Forward,
        &[
            ("c0", "u-seam", Sense::Forward, "u0", pu0, "c2"),
            ("c1", "v-seam", Sense::Forward, "v1", pv1, "c3"),
            (
                "c2",
                "u-seam",
                Sense::Reversed,
                "u1",
                [pu1[1], pu1[0]],
                "c0",
            ),
            (
                "c3",
                "v-seam",
                Sense::Reversed,
                "v0",
                [pv0[1], pv0[0]],
                "c1",
            ),
        ],
    );
    let full_ir = full.finish();
    let full_read = round_trip_and_check(&full_ir);
    assert_periodic_nurbs_axis(&full_read, 0, 0, 1e-10);
    assert_periodic_nurbs_axis(&full_read, 0, 1, 1e-10);
    let (area, volume) = measure_area_volume(&full_read);
    assert_close(area, TAU * TAU * major * minor, "torus area");
    assert_close(
        volume.unwrap(),
        2.0 * PI * PI * major * minor * minor,
        "torus volume",
    );

    let mut elbow = IrBuilder::new(BodyKind::Sheet, "Elbow");
    elbow.vertex("a", Point3::new(major + minor, 0.0, 0.0));
    elbow.vertex("b", Point3::new(0.0, major + minor, 0.0));
    elbow.surface(
        "torus",
        SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                major,
                minor,
            )
            .unwrap(),
        ),
    );
    elbow.edge(
        "v-seam",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                major + minor,
            )
            .unwrap(),
        ),
        [0.0, FRAC_PI_2],
        "a",
        "b",
    );
    elbow.edge(
        "end",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, major, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                minor,
            )
            .unwrap(),
        ),
        [0.0, TAU],
        "b",
        "b",
    );
    elbow.edge(
        "start",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(major, 0.0, 0.0),
                Vector3::new(0.0, -1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                minor,
            )
            .unwrap(),
        ),
        [0.0, TAU],
        "a",
        "a",
    );
    let eb0 = elbow.line_pcurve("eb0", [0.0, 0.0], [FRAC_PI_2, 0.0]);
    let eb1 = elbow.line_pcurve("eb1", [FRAC_PI_2, 0.0], [FRAC_PI_2, TAU]);
    let eb2 = elbow.line_pcurve("eb2", [0.0, TAU], [FRAC_PI_2, TAU]);
    let eb3 = elbow.line_pcurve("eb3", [0.0, 0.0], [0.0, TAU]);
    elbow.face(
        "elbow",
        "torus",
        Sense::Forward,
        &[
            ("e0", "v-seam", Sense::Forward, "eb0", eb0, "e2"),
            ("e1", "end", Sense::Forward, "eb1", eb1, "e1"),
            (
                "e2",
                "v-seam",
                Sense::Reversed,
                "eb2",
                [eb2[1], eb2[0]],
                "e0",
            ),
            (
                "e3",
                "start",
                Sense::Reversed,
                "eb3",
                [eb3[1], eb3[0]],
                "e3",
            ),
        ],
    );
    let elbow_ir = elbow.finish();
    let elbow_read = round_trip_and_check(&elbow_ir);
    assert_periodic_nurbs_axis(&elbow_read, 0, 1, 1e-10);
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(elbow_nurbs)) =
        &elbow_read.geometry.surfaces[0].geometry
    else {
        panic!("elbow surface is not NURBS");
    };
    let u_knots = elbow_nurbs.u_knots().as_slice();
    let u_deg = usize::try_from(elbow_nurbs.u_degree()).unwrap();
    assert!(
        u_knots[u_deg] < 0.0 && u_knots[u_knots.len() - 1 - u_deg] > FRAC_PI_2,
        "partial u should keep BOX_MARGIN"
    );
    let (elbow_area, _) = measure_area_volume(&elbow_ir);
    assert_close(elbow_area, PI * PI * major * minor, "elbow area");
}

#[test]
fn partial_turn_cylinder_keeps_margin_and_measures() {
    let (r, h) = (3.0, 5.0);
    let mut b = IrBuilder::new(BodyKind::Sheet, "HalfCylinder");
    b.vertex("p0", Point3::new(r, 0.0, 0.0));
    b.vertex("p1", Point3::new(-r, 0.0, 0.0));
    b.vertex("p2", Point3::new(-r, 0.0, h));
    b.vertex("p3", Point3::new(r, 0.0, h));
    b.surface(
        "side",
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                r,
            )
            .unwrap(),
        ),
    );
    b.edge(
        "bot",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                r,
            )
            .unwrap(),
        ),
        [0.0, PI],
        "p0",
        "p1",
    );
    b.edge(
        "right",
        SolvedCurveGeometry::Line(LineCurve::new(
            FinitePoint3::new(Point3::new(-r, 0.0, 0.0)).unwrap(),
            cadmpeg_ir::units::UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        )),
        [0.0, h],
        "p1",
        "p2",
    );
    b.edge(
        "top",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, h),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                r,
            )
            .unwrap(),
        ),
        [0.0, PI],
        "p3",
        "p2",
    );
    b.edge(
        "left",
        SolvedCurveGeometry::Line(LineCurve::new(
            FinitePoint3::new(Point3::new(r, 0.0, 0.0)).unwrap(),
            cadmpeg_ir::units::UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        )),
        [0.0, h],
        "p0",
        "p3",
    );
    let pb = b.line_pcurve("pb", [0.0, 0.0], [PI, 0.0]);
    let pr = b.line_pcurve("pr", [PI, 0.0], [PI, h]);
    let pt = b.line_pcurve("pt", [0.0, h], [PI, h]);
    let pl = b.line_pcurve("pl", [0.0, 0.0], [0.0, h]);
    b.face(
        "side",
        "side",
        Sense::Forward,
        &[
            ("c0", "bot", Sense::Forward, "pb", pb, "c0"),
            ("c1", "right", Sense::Forward, "pr", pr, "c1"),
            ("c2", "top", Sense::Reversed, "pt", [pt[1], pt[0]], "c2"),
            ("c3", "left", Sense::Reversed, "pl", [pl[1], pl[0]], "c3"),
        ],
    );
    let ir = b.finish();
    let read = round_trip_and_check(&ir);
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) =
        &read.geometry.surfaces[0].geometry
    else {
        panic!("not NURBS");
    };
    let u_knots = nurbs.u_knots().as_slice();
    let u_deg = usize::try_from(nurbs.u_degree()).unwrap();
    assert!(u_knots[u_deg] < 0.0 && u_knots[u_knots.len() - 1 - u_deg] > PI);
    let (area, _) = measure_area_volume(&read);
    assert_close(area, PI * r * h, "half cylinder area");
}
