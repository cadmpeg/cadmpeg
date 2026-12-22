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

/// Relative agreement between measured and exact area or volume.
const MEASURE_RATIO: f64 = 1e-6;
/// Tolerance for exact `2π` knot span and matching seam control points.
const SEAM_TOL: f64 = 1e-12;
/// Tolerance for trim control points inside the written surface domain.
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
            id: id(BodyId::mint, "body"),
            kind,
            transform: None,
            name: Some(name.to_owned()),
            color: None,
            visible: None,
            unstated: None,
        });
        Self { ir }
    }

    fn vertex(&mut self, key: &str, p: Point3) {
        self.ir.geometry.points.push(Point::new(
            id(PointId::mint, key),
            FinitePoint3::new(p).unwrap(),
            None,
        ));
        self.ir.geometry.vertices.push(Vertex {
            id: id(VertexId::mint, key),
            point: id(PointId::mint, key),
            tolerance: None,
        });
    }

    fn surface(&mut self, key: &str, geometry: SolvedSurfaceGeometry) {
        self.ir.geometry.surfaces.push(Surface {
            id: id(SurfaceId::mint, key),
            source_object: None,
            geometry: SurfaceGeometry::Solved(geometry),
        });
    }

    fn edge(
        &mut self,
        key: &str,
        curve: SolvedCurveGeometry,
        range: [f64; 2],
        start: &str,
        end: &str,
    ) {
        self.ir.geometry.curves.push(Curve {
            id: id(CurveId::mint, key),
            source_object: None,
            parameter_range: None,
            geometry: CurveGeometry::Solved(curve),
        });
        self.ir.geometry.edges.push(Edge {
            id: id(EdgeId::mint, key),
            carrier: EdgeCarrier::new(Some(id(CurveId::mint, key)), Some(range)).unwrap(),
            ends: Some(EdgeEnds::new(
                id(VertexId::mint, start),
                id(VertexId::mint, end),
            )),
            tolerance: None,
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
                id: id(CoedgeId::mint, ckey),
                owner_loop: id(LoopId::mint, &loop_key),
                edge: id(EdgeId::mint, edge),
                radial_next: id(CoedgeId::mint, next),
                sense: csense,
                pcurves: vec![PcurveUse {
                    pcurve: id(PcurveId::mint, pkey),
                    isoparametric: None,
                    parameter_range: Some(DirectedParameterRange::new(prange).unwrap()),
                }],
                use_curve: None,
            });
            ring.push(id(CoedgeId::mint, ckey));
        }
        self.ir.geometry.loops.push(Loop {
            id: id(LoopId::mint, &loop_key),
            face: id(FaceId::mint, key),
            boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).unwrap()),
        });
        self.ir.geometry.faces.push(Face {
            non_boundary_wires: Vec::new(),
            id: id(FaceId::mint, key),
            shell: id(ShellId::mint, "shell"),
            surface: id(SurfaceId::mint, surface),
            sense,
            loops: FaceLoops::classified(id(LoopId::mint, &loop_key), Vec::new()),
            name: None,
            color: None,
            tolerance: None,
        });
    }

    fn finish(mut self) -> CadIr {
        self.ir.finalize();
        self.ir
    }
}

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
    let check = cadmpeg_ir::validate::validate_neutral(&read).expect("validate read-back");
    assert!(check.is_ok(), "findings: {:#?}", check.findings);
    read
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

/// Issue #1648 repro: a solid cylinder (r = 5 mm, h = 12 mm) whose side face
/// uses one vertical seam edge twice round-trips cleanly with exact `2π` `u`
/// domain, closed seam control points, and exact area and volume on read-back.
#[test]
fn full_turn_cylinder_solid_with_seam_round_trips_and_measures() {
    let (r, h) = (5.0, 12.0);
    let mut b = IrBuilder::new(BodyKind::Solid, "Cylinder");
    b.vertex("bot", Point3::new(r, 0.0, 0.0));
    b.vertex("top", Point3::new(r, 0.0, h));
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
    b.surface(
        "bot",
        SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ),
    );
    b.surface(
        "top",
        SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, h),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ),
    );
    b.edge(
        "c-bot",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                r,
            )
            .unwrap(),
        ),
        [0.0, TAU],
        "bot",
        "bot",
    );
    b.edge(
        "c-top",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, h),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                r,
            )
            .unwrap(),
        ),
        [0.0, TAU],
        "top",
        "top",
    );
    b.edge(
        "seam",
        SolvedCurveGeometry::Line(LineCurve::new(
            FinitePoint3::new(Point3::new(r, 0.0, 0.0)).unwrap(),
            cadmpeg_ir::units::UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        )),
        [0.0, h],
        "bot",
        "top",
    );
    let p_bot = b.line_pcurve("s-bot", [0.0, 0.0], [TAU, 0.0]);
    let p_s1 = b.line_pcurve("s-s1", [TAU, 0.0], [TAU, h]);
    let p_top = b.line_pcurve("s-top", [0.0, h], [TAU, h]);
    let p_s2 = b.line_pcurve("s-s2", [0.0, 0.0], [0.0, h]);
    let p_disc_b = b.circle_pcurve("d-bot", r);
    let p_disc_t = b.circle_pcurve("d-top", r);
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
    let ir = b.finish();
    let read = round_trip_and_check(&ir);
    let side_face = find_curved_face_index(&read);
    assert_periodic_nurbs_axis(&read, side_face, 0, 1e-10);
    let (area, volume) = measure_area_volume(&read);
    assert_close(area, TAU * r * (r + h), "cylinder area");
    assert_close(volume.unwrap(), PI * r * r * h, "cylinder volume");
}

/// A solid cone frustum with a seam edge round-trips with an exact `2π` `u`
/// span, closed seam control points, and exact area and volume on read-back.
#[test]
fn full_turn_cone_frustum_solid_with_seam_round_trips_and_measures() {
    let (r0, r1, h): (f64, f64, f64) = (2.0, 6.0, 8.0);
    let half_angle = ((r1 - r0) / h).atan();
    let mut b = IrBuilder::new(BodyKind::Solid, "Frustum");
    b.vertex("bot", Point3::new(r0, 0.0, 0.0));
    b.vertex("top", Point3::new(r1, 0.0, h));
    b.surface(
        "side",
        SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                r0,
                1.0,
                half_angle,
            )
            .unwrap(),
        ),
    );
    b.surface(
        "bot",
        SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ),
    );
    b.surface(
        "top",
        SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, h),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ),
    );
    b.edge(
        "c-bot",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                r0,
            )
            .unwrap(),
        ),
        [0.0, TAU],
        "bot",
        "bot",
    );
    b.edge(
        "c-top",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, h),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                r1,
            )
            .unwrap(),
        ),
        [0.0, TAU],
        "top",
        "top",
    );
    let slant = Vector3::new(r1 - r0, 0.0, h);
    let seam_len = slant.norm();
    b.edge(
        "seam",
        SolvedCurveGeometry::Line(LineCurve::new(
            FinitePoint3::new(Point3::new(r0, 0.0, 0.0)).unwrap(),
            cadmpeg_ir::units::UnitVector3::normalized(slant).unwrap(),
        )),
        [0.0, seam_len],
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
    let ir = b.finish();
    let read = round_trip_and_check(&ir);
    let side_face = find_curved_face_index(&read);
    assert_periodic_nurbs_axis(&read, side_face, 0, 1e-10);
    let (area, volume) = measure_area_volume(&read);
    let want_area = PI * (r0 + r1) * seam_len + PI * (r0 * r0 + r1 * r1);
    let want_vol = PI * h * (r0 * r0 + r0 * r1 + r1 * r1) / 3.0;
    assert_close(area, want_area, "cone area");
    assert_close(volume.unwrap(), want_vol, "cone volume");
}

/// A full solid torus with `u` and `v` seam edges and a torus elbow sheet with
/// partial `u` and full `v` round-trip cleanly and measure exact area and
/// volume.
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

    // Torus elbow: u in [0, π/2] (partial), v in [0, 2π] (full turn with seam).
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

/// A partial-turn cylinder patch keeps `BOX_MARGIN` on `u` and measures exact
/// area on read-back.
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
