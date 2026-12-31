// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_geometry::{self};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, TAU};

use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, LineCurve, PlaneSurface, SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
use cadmpeg_ir::geometry::surface_payloads::{
    AxisRevolutionSurfaceConstruction, ExtrusionSurfaceConstruction,
    LinearSweepSurfaceConstruction, OffsetSurfaceConstruction, RevolutionSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, PlacedCurve, PlacedSurface, ProceduralCurve, ProceduralSurface,
    SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::TessellationId;
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ProceduralCurveId,
    ProceduralSurfaceId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, UnitVector3};
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh, TessellationTriangleGroup};
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point,
    Sense, Vertex,
};
use cadmpeg_ir::transform::Transform;

use super::trace::{Outlines, MAX_TRACE_STEPS_PER_ITEM};
use crate::support::Support;

const ORIGIN: Point3 = Point3 {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};
const X: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};
const Y: Vector3 = Vector3 {
    x: 0.0,
    y: 1.0,
    z: 0.0,
};
const Z: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};

fn plane(origin: Point3, normal: Vector3, reference: Vector3) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(origin, normal, reference).expect("plane"))
}

fn cylinder(axis: Vector3, reference: Vector3, radius: f64) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(ORIGIN, axis, reference, radius).expect("cylinder"),
    )
}

fn edge_between(surfaces: [SolvedSurfaceGeometry; 2], points: &[Point3], displayed: bool) -> CadIr {
    let mut ir = CadIr::empty();
    let edge = EdgeId::mint("catia:test:edge#0").expect("edge");
    let curve = CurveId::mint("catia:test:curve#0").expect("curve");
    let ends = [points[0], points[points.len() - 1]];
    let vertices = [0, 1].map(|index| {
        let point = PointId::mint(format!("catia:test:point#{index}")).expect("point");
        let vertex = VertexId::mint(format!("catia:test:vertex#{index}")).expect("vertex");
        ir.geometry.points.push(Point::new(
            point.clone(),
            FinitePoint3::new(ends[index]).expect("finite"),
            None,
        ));
        ir.geometry
            .vertices
            .push(Vertex::new(vertex.clone(), point));
        vertex
    });
    let [start, end] = vertices;
    ir.geometry.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
    ));
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(start, end)),
        ..Edge::new(edge.clone(), EdgeCarrier::Curve(curve))
    });
    let mut positions = points.to_vec();
    let mut triangles = Vec::new();
    let mut groups = Vec::new();
    let mut faces = Vec::new();
    for (side, solved) in surfaces.into_iter().enumerate() {
        let id = |kind: &str| format!("catia:test:{kind}#{side}");
        let surface = SurfaceId::mint(id("surface")).expect("surface");
        let face = FaceId::mint(id("face")).expect("face");
        let ring = LoopId::mint(id("loop")).expect("loop");
        let coedge = CoedgeId::mint(id("coedge")).expect("coedge");
        ir.geometry.surfaces.push(Surface::new(
            surface.clone(),
            SurfaceGeometry::Solved(solved),
        ));
        ir.geometry.coedges.push(Coedge::new(
            coedge.clone(),
            ring.clone(),
            edge.clone(),
            coedge.clone(),
            [Sense::Forward, Sense::Reversed][side],
        ));
        ir.geometry.loops.push(Loop {
            id: ring.clone(),
            face: face.clone(),
            boundary: LoopBoundary::Ring(LoopRing::new(vec![coedge], Vec::new()).expect("ring")),
        });
        ir.geometry.faces.push(Face::new(
            face.clone(),
            ShellId::mint("catia:test:shell#0").expect("shell"),
            surface,
            Sense::Forward,
            FaceLoops::unspecified(vec![ring]),
        ));
        let apex = u32::try_from(positions.len()).expect("few points");
        positions.push(Point3::new(100.0, 200.0, f64::from(apex)));
        let first = u32::try_from(triangles.len()).expect("few triangles");
        for index in 1..u32::try_from(points.len()).expect("few points") {
            triangles.push(match side {
                0 => [index - 1, index, apex],
                _ => [index, index - 1, apex],
            });
        }
        let last = u32::try_from(triangles.len()).expect("few triangles");
        groups.push(
            TessellationTriangleGroup::new(Some(side.to_string()), (first..last).collect())
                .with_face(face.clone()),
        );
        faces.push(face);
    }
    if displayed {
        let mesh = TessellationMesh::from_list_lanes(positions, triangles, None).expect("mesh");
        ir.model.tessellations.push(
            Tessellation::new(
                TessellationId::mint("catia:test:tessellation#0").expect("id"),
                mesh,
                Vec::new(),
            )
            .expect("tessellation")
            .with_triangle_groups(groups)
            .expect("groups")
            .with_of(Meshed::Body {
                body: BodyId::mint("catia:test:body#0").expect("body"),
                faces,
            })
            .with_chordal_deflection(Some(0.2))
            .expect("deflection"),
        );
    }
    ir
}

fn complete(ir: &mut CadIr) -> Vec<LossNote> {
    let mut losses = Vec::new();
    crate::test_support::with_service_context(|ctx| {
        super::complete(ctx, ir, &mut Annotations::default(), &mut losses)
    })
    .expect("complete");
    losses
}

fn curve(ir: &CadIr) -> (&SolvedCurveGeometry, [f64; 2]) {
    (
        ir.geometry.curves[0].geometry.solved().expect("solved"),
        ir.geometry.edges[0].param_range().expect("range").get(),
    )
}

/// Parameters over a range, none of them past its end by a rounding step.
fn stations([low, high]: [f64; 2]) -> impl Iterator<Item = f64> {
    (0..=41).map(move |step| (low + (high - low) * f64::from(step) / 41.0).min(high))
}

fn points(ir: &CadIr) -> Vec<Point3> {
    let (curve, range) = curve(ir);
    crate::test_support::with_service_context(|ctx| {
        stations(range)
            .map(|parameter| {
                cadmpeg_ir::eval::decode::curve_point(ctx, curve, parameter)
                    .expect("point")
                    .get()
            })
            .collect()
    })
}

fn assert_image_stays_in_the_ranges(surface: &SurfaceGeometry, image: &PcurveGeometry) {
    let (Some(SolvedSurfaceGeometry::Nurbs(surface)), PcurveGeometry::Nurbs { nurbs }) =
        (surface.solved(), image)
    else {
        return;
    };
    let ranges = [surface.u_knots(), surface.v_knots()]
        .map(|knots| [knots.as_slice()[0], knots.as_slice()[knots.len() - 1]]);
    for pole in nurbs.control_points() {
        for (value, [low, high]) in [pole.get().u, pole.get().v].into_iter().zip(ranges) {
            assert!((low..=high).contains(&value), "{value}");
        }
    }
}

fn assert_every_coedge_has_the_image_of_the_edge(ir: &CadIr, limit: f64, end_limit: f64) {
    let (_, range) = curve(ir);
    let curve_points = points(ir);
    let sides = ir.geometry.coedges.len();
    assert_eq!(ir.geometry.pcurves.len(), sides);
    assert_eq!(
        test_geometry::assert_pcurve_uses_follow_their_coedges(&ir.geometry, end_limit),
        sides
    );
    for (side, pcurve) in ir.geometry.pcurves.iter().enumerate() {
        assert_eq!(pcurve.parameter_range().expect("range").get(), range);
        assert_eq!(ir.geometry.coedges[side].pcurves[0].pcurve, pcurve.id);
        assert_image_stays_in_the_ranges(&ir.geometry.surfaces[side].geometry, &pcurve.geometry);
        crate::test_support::with_service_context(|ctx| {
            for (parameter, expected) in stations(range).zip(&curve_points) {
                let uv = cadmpeg_ir::eval::decode::pcurve_uv(ctx, &pcurve.geometry, parameter)
                    .expect("parameters")
                    .get();
                let image = cadmpeg_ir::eval::decode::surface_point(
                    ctx,
                    &ir.geometry.surfaces[side].geometry,
                    uv.u,
                    uv.v,
                )
                .expect("image")
                .get();
                assert!(image.distance(*expected) < limit);
            }
        });
    }
}

fn count(losses: &[LossNote], code: &str) -> Option<u64> {
    losses
        .iter()
        .find(|loss| loss.code.to_string().ends_with(code))
        .and_then(|loss| loss.count)
}

#[test]
fn two_planes_meet_in_a_line() {
    let mut ir = edge_between(
        [plane(ORIGIN, Z, X), plane(ORIGIN, Y, X)],
        &[Point3::new(1.0, 0.0, 0.0), Point3::new(5.0, 0.0, 0.0)],
        true,
    );
    assert!(complete(&mut ir).is_empty());
    let (curve, range) = curve(&ir);
    assert!(matches!(curve, SolvedCurveGeometry::Line(_)));
    assert_eq!(range, [0.0, 4.0]);
}

#[test]
fn display_points_select_the_long_arc_of_a_coaxial_circle() {
    let arc = (0..=6)
        .map(|step| {
            let angle = 0.75 * TAU * f64::from(step) / 6.0;
            Point3::new(4.0 * angle.cos(), 4.0 * angle.sin(), 2.0)
        })
        .collect::<Vec<_>>();
    let level = plane(Point3::new(0.0, 0.0, 2.0), Z, X);
    let mut ir = edge_between([level, cylinder(Z, X, 4.0)], &arc, true);
    assert!(complete(&mut ir).is_empty());
    let (curve, [low, high]) = curve(&ir);
    let SolvedCurveGeometry::Circle(circle) = curve else {
        panic!("the section is a circle");
    };
    assert_eq!(circle.radius().get(), 4.0);
    assert!((high - low - 0.75 * TAU).abs() < 1.0e-9);
    let middle = points(&ir)[20];
    assert!(middle.x < 0.0);
}

/// An edge between two sides of one sphere, through points at `height` over
/// the plane of the great circle.
fn seam(height: impl Fn(f64) -> f64) -> CadIr {
    let arc = (0..=8)
        .map(|step| {
            let part = f64::from(step) / 8.0;
            let (angle, z) = (0.5 * TAU * part, height(part));
            let reach = (25.0 - z * z).sqrt();
            Point3::new(reach * angle.cos(), reach * angle.sin(), z)
        })
        .collect::<Vec<_>>();
    let sphere = || {
        SolvedSurfaceGeometry::Sphere(SphereSurface::try_new(ORIGIN, Z, X, 5.0).expect("sphere"))
    };
    edge_between([sphere(), sphere()], &arc, true)
}

#[test]
fn the_seam_of_one_sphere_is_a_great_circle() {
    let mut ir = seam(|_| 0.0);
    assert!(complete(&mut ir).is_empty());
    let (curve, [low, high]) = curve(&ir);
    let SolvedCurveGeometry::Circle(circle) = curve else {
        panic!("the seam is a circle");
    };
    assert_eq!(circle.center().get(), ORIGIN);
    assert_eq!(circle.radius().get(), 5.0);
    assert!((high - low - 0.5 * TAU).abs() < 1.0e-9);
}

#[test]
fn a_seam_off_the_great_circle_is_no_circle() {
    let mut ir = seam(|part| 0.1 * (TAU * part).sin());
    complete(&mut ir);
    assert!(!matches!(curve(&ir).0, SolvedCurveGeometry::Circle(_)));
}

#[test]
fn a_tangent_plane_touches_a_torus_in_a_circle() {
    let arc =
        [0.0_f64, 0.4, 0.8].map(|angle| Point3::new(9.0 * angle.cos(), 9.0 * angle.sin(), 2.0));
    let torus =
        SolvedSurfaceGeometry::Torus(TorusSurface::try_new(ORIGIN, Z, X, 9.0, 2.0).expect("torus"));
    let level = plane(Point3::new(0.0, 0.0, 2.0), Z, X);
    let mut ir = edge_between([torus, level], &arc, true);
    assert!(complete(&mut ir).is_empty());
    let (curve, _) = curve(&ir);
    let SolvedCurveGeometry::Circle(circle) = curve else {
        panic!("the contact is a circle");
    };
    assert!((circle.radius().get() - 9.0).abs() < 1.0e-9);
}

#[test]
fn a_fit_between_touching_surfaces_stays_on_both() {
    let arc = [(0.0_f64, 9.0), (0.4, 9.03), (0.8, 9.0)]
        .map(|(angle, radius)| Point3::new(radius * angle.cos(), radius * angle.sin(), 2.0));
    let torus =
        SolvedSurfaceGeometry::Torus(TorusSurface::try_new(ORIGIN, Z, X, 9.0, 2.0).expect("torus"));
    let level = plane(Point3::new(0.0, 0.0, 2.0), Z, X);
    let mut ir = edge_between([torus, level], &arc, true);
    assert!(complete(&mut ir).is_empty());
    assert!(matches!(curve(&ir).0, SolvedCurveGeometry::Nurbs(_)));
    for point in points(&ir) {
        assert!((point.z - 2.0).abs() < 1.0e-3);
        assert!(((point.x.hypot(point.y) - 9.0).hypot(point.z) - 2.0).abs() < 1.0e-3);
    }
}

fn ribbon() -> NurbsSurface {
    let rows = [5.0_f64, 6.0]
        .map(|radius| {
            (0..320_u32)
                .map(|pole| {
                    let turns = f64::from(pole) / 8.0;
                    let angle = TAU * turns;
                    Point3::new(radius * angle.cos(), radius * angle.sin(), 0.5 * turns)
                })
                .collect::<Vec<_>>()
        })
        .to_vec();
    let mut across = vec![0.0; 4];
    across.extend((1..=316).map(f64::from));
    across.extend([317.0; 4]);
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(3, across, false),
        NurbsSurfaceLanes::new(rows, None),
        false,
    )
    .expect("ribbon")
}

#[test]
fn a_foot_is_found_on_the_right_turn_of_a_long_surface() {
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface::new(
        SurfaceId::mint("catia:test:surface#0").expect("surface"),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(ribbon())),
    ));
    let index = ModelIndex::new_model_only(&ir);
    let support = Support::new(&index, &ir.geometry.surfaces[0]).expect("support");
    crate::test_support::with_service_context(|ctx| {
        for (u, v) in [(0.0, 41.3), (0.4, 133.7), (1.0, 200.2), (0.7, 311.9)] {
            let uv = Point2::new(u, v);
            let point = support.point(ctx, uv).expect("work").expect("point");
            let foot = support.foot(ctx, point, None).expect("work").expect("foot");
            assert!(foot.point.distance(point) < 1.0e-8);
            assert!((foot.uv.v - v).abs() < 1.0e-6);
        }
    });
}

#[derive(Clone, Copy)]
struct Border {
    last: bool,
    along_v: bool,
}

const BORDERS: [Border; 4] = [
    Border {
        last: false,
        along_v: false,
    },
    Border {
        last: true,
        along_v: false,
    },
    Border {
        last: false,
        along_v: true,
    },
    Border {
        last: true,
        along_v: true,
    },
];

fn turned(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(-30.8, -12.2, 162.8)
        .translated(Vector3::new(6.0, 2.0, -3.0), x / 7.0)
        .translated(Vector3::new(2.0, 3.0, 6.0), y / 7.0)
        .translated(Vector3::new(3.0, -6.0, 2.0), z / 7.0)
}

fn grazed(x: f64) -> Point3 {
    turned(x, 0.06 * x * (10.0 - x), 0.0)
}

/// The surface that leaves the plane `z = 0` along a parabola and rises by the
/// square of the way. Its first knot span beside that border is so narrow that
/// the rounding of the poles gives their directions.
fn grazing(border: Border) -> NurbsSurface {
    const NARROW: f64 = 4.0e-14;
    let mut knots = vec![
        0.0, 0.0, 0.0, 0.0, NARROW, NARROW, NARROW, 1.0, 1.0, 1.0, 1.0,
    ];
    let mut columns = knots[1..10]
        .windows(3)
        .map(|at| {
            let way = 20.0 * (at[0] + at[1] + at[2]) / 3.0;
            let rise = 20.0 * (at[0] * at[1] + at[1] * at[2] + at[2] * at[0]) / 3.0;
            [[0.0, 0.0], [5.0, 3.0], [10.0, 0.0]].map(|[x, y]| turned(x, y + way, rise))
        })
        .collect::<Vec<_>>();
    if border.last {
        columns.reverse();
        knots.reverse();
        for knot in &mut knots {
            *knot = 1.0 - *knot;
        }
    }
    let rows = (0..3)
        .map(|row| columns.iter().map(|column| column[row]).collect())
        .collect();
    let mut surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(3, knots, false),
        NurbsSurfaceLanes::new(rows, None),
        false,
    )
    .expect("surface");
    if border.along_v {
        surface.transpose_parameter_axes();
    }
    surface
}

#[test]
fn a_foot_on_a_narrow_knot_span_has_the_normal_of_the_surface() {
    let up = turned(0.0, 0.0, 1.0).vector_from(turned(0.0, 0.0, 0.0));
    for border in BORDERS {
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(Surface::new(
            SurfaceId::mint("catia:test:surface#0").expect("surface"),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(grazing(border))),
        ));
        let index = ModelIndex::new_model_only(&ir);
        let support = Support::new(&index, &ir.geometry.surfaces[0]).expect("support");
        crate::test_support::with_service_context(|ctx| {
            for point in [0.0, 3.1, 7.7, 10.0].map(grazed) {
                let foot = support.foot(ctx, point, None).expect("work").expect("foot");
                assert!(foot.point.distance(point) < 1.0e-8);
                assert!(foot.normal.cross(up).norm() < 1.0e-6);
            }
        });
    }
}

#[test]
fn an_edge_on_a_narrow_knot_span_takes_the_border() {
    let samples = [0.0, 1.3, 2.9, 4.6, 6.2, 8.1, 10.0].map(grazed);
    let origin = turned(0.0, 0.0, -5.0e-5);
    let below = plane(
        origin,
        turned(0.0, 0.0, 1.0).vector_from(turned(0.0, 0.0, 0.0)),
        turned(1.0, 0.0, 0.0).vector_from(turned(0.0, 0.0, 0.0)),
    );
    for border in BORDERS {
        let surface = SolvedSurfaceGeometry::Nurbs(grazing(border));
        let mut ir = edge_between([surface, below.clone()], &samples, true);
        assert!(complete(&mut ir).is_empty());
        let SolvedCurveGeometry::Nurbs(curve) = curve(&ir).0 else {
            panic!("the section is the border");
        };
        assert_eq!((curve.degree(), curve.control_points().len()), (2, 3));
    }
}

#[test]
fn a_foot_on_a_rolling_ball_has_the_partials_of_its_arc() {
    let construction = ProceduralSurface::new(
        ProceduralSurfaceId::mint("catia:test:construction#ball").expect("id"),
        crate::test_support::test_rolling_ball::rolling_ball([FRAC_PI_2; 2]),
        None,
    );
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface::new(
        SurfaceId::mint("catia:test:surface#ball").expect("surface"),
        SurfaceGeometry::Procedural {
            construction: construction.id.clone(),
            cache: None,
        },
    ));
    ir.geometry.procedural_surfaces.push(construction);
    let index = ModelIndex::new_model_only(&ir);
    let support = Support::new(&index, &ir.geometry.surfaces[0]).expect("support");
    let (sin, cos) = (0.3 * FRAC_PI_2).sin_cos();
    let radial = Vector3::new(cos, sin, 0.0);
    let point = Point3::new(0.0, 0.0, 4.0).translated(radial, 3.0);
    crate::test_support::with_service_context(|ctx| {
        let foot = support
            .foot(ctx, point.translated(radial, 0.05), None)
            .expect("work")
            .expect("foot");
        assert!(foot.point.distance(point) < 1.0e-6);
        assert!((foot.uv.u - 4.0).abs() < 1.0e-6 && (foot.uv.v - 0.3).abs() < 1.0e-6);
        let [along, across] = foot.partials;
        assert!((along - Z).norm() < 1.0e-6);
        let turn = Vector3::new(-sin, cos, 0.0).scale(3.0 * FRAC_PI_2);
        assert!((across - turn).norm() < 1.0e-6);
    });
}

#[test]
fn an_offset_over_an_extrusion_has_points() {
    let directrix = CurveId::mint("catia:test:curve#directrix").expect("curve");
    let line = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 10.0, 10.0],
        vec![ORIGIN, Point3::new(10.0, 0.0, 0.0)],
        None,
        false,
    )
    .expect("directrix");
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve::new(
        directrix.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(line)),
    ));
    let extruded = SurfaceId::mint("catia:test:surface#extruded").expect("surface");
    let along = FiniteVector3::new(Y).expect("direction");
    for (surface, definition) in [
        (
            extruded.clone(),
            ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
                directrix, None, along, None, None,
            )),
        ),
        (
            SurfaceId::mint("catia:test:surface#offset").expect("surface"),
            ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                extruded,
                FiniteReal::new(2.0).expect("distance"),
            )),
        ),
    ] {
        let construction =
            ProceduralSurfaceId::mint(format!("{}:construction", surface.as_str())).expect("id");
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction.clone(),
            definition,
            None,
        ));
        ir.geometry.surfaces.push(Surface::new(
            surface,
            SurfaceGeometry::Procedural {
                construction,
                cache: None,
            },
        ));
    }
    let index = ModelIndex::new_model_only(&ir);
    let support = Support::new(&index, &ir.geometry.surfaces[1]).expect("support");
    crate::test_support::with_service_context(|ctx| {
        let point = support
            .point(ctx, Point2::new(4.0, 3.0))
            .expect("work")
            .expect("point");
        assert!(point.distance(Point3::new(4.0, 3.0, 2.0)) < 1.0e-9);
    });
}

fn branch(radius: f64, angles: [f64; 5], height: impl Fn(f64, f64) -> f64) -> Vec<Point3> {
    angles
        .iter()
        .map(|angle| {
            let (x, y) = (radius * angle.cos(), radius * angle.sin());
            Point3::new(x, y, height(x, y))
        })
        .collect()
}

#[test]
fn an_oblique_plane_cuts_a_cylinder_in_an_ellipse() {
    let samples = branch(3.0, [0.0, 0.5, 1.0, 1.5, 2.0], |x, _| x);
    let normal = Vector3::new(-FRAC_PI_4.sin(), 0.0, FRAC_PI_4.cos());
    let mut ir = edge_between(
        [plane(ORIGIN, normal, Y), cylinder(Z, X, 3.0)],
        &samples,
        true,
    );
    assert!(complete(&mut ir).is_empty());
    let (curve, [low, high]) = curve(&ir);
    let SolvedCurveGeometry::Ellipse(ellipse) = curve else {
        panic!("the section is an ellipse");
    };
    assert!((ellipse.major_radius().get() - 3.0 * 2.0_f64.sqrt()).abs() < 1.0e-9);
    assert!((high - low - 2.0).abs() < 1.0e-9);
}

#[test]
fn equal_cylinders_meet_in_an_ellipse() {
    let samples = branch(3.0, [0.2, 0.5, 1.0, 1.5, 2.0], |x, _| x);
    let mut ir = edge_between([cylinder(Z, X, 3.0), cylinder(X, Y, 3.0)], &samples, true);
    assert!(complete(&mut ir).is_empty());
    assert!(matches!(curve(&ir).0, SolvedCurveGeometry::Ellipse(_)));
    for point in points(&ir) {
        assert!((point.z - point.x).abs() < 1.0e-6);
    }
}

#[test]
fn unequal_cylinders_state_the_measured_distance_of_a_fit() {
    let samples = branch(3.0, [0.0, 0.4, 0.8, 1.2, FRAC_PI_2], |_, y| {
        (25.0 - y * y).sqrt()
    });
    let mut ir = edge_between([cylinder(Z, X, 3.0), cylinder(X, Y, 5.0)], &samples, true);
    assert!(complete(&mut ir).is_empty());
    let tolerance = ir.geometry.edges[0].tolerance.expect("tolerance").get();
    assert!(tolerance < 1.0e-3);
    let curve_points = points(&ir);
    for point in &curve_points {
        assert!((point.x.hypot(point.y) - 3.0).abs() <= 1.5 * tolerance);
        assert!((point.y.hypot(point.z) - 5.0).abs() <= 1.5 * tolerance);
    }
    assert_eq!(curve_points[0], samples[0]);
    assert_eq!(curve_points[41], samples[4]);
    assert_every_coedge_has_the_image_of_the_edge(&ir, 1.0e-2, 1.0e-6);
}

#[test]
fn a_plane_along_the_axis_cuts_a_cone_in_a_hyperbola() {
    let cone = SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(ORIGIN, Z, X, 1.0, 1.0, FRAC_PI_4).expect("cone"),
    );
    let samples =
        [-2.0_f64, -1.0, 0.0, 1.0, 2.0].map(|x| Point3::new(x, 2.0, (x * x + 4.0).sqrt() - 1.0));
    let cut = plane(Point3::new(0.0, 2.0, 0.0), Y, X);
    let mut ir = edge_between([cone, cut], &samples, true);
    assert!(complete(&mut ir).is_empty());
    let SolvedCurveGeometry::Nurbs(curve) = curve(&ir).0 else {
        panic!("the section is a rational span");
    };
    assert_eq!(curve.degree(), 2);
    for point in points(&ir) {
        assert!((point.y - 2.0).abs() < 1.0e-9);
        assert!((point.x.hypot(point.y) - 1.0 - point.z).abs() < 1.0e-9);
    }
}

#[test]
fn an_edge_beside_an_unresolved_surface_is_its_display_polyline() {
    let samples = [0.0, 1.0, 2.0].map(|x| Point3::new(x, x * x, 0.0));
    let unknown = SolvedSurfaceGeometry::Unknown { record: None };
    let mut ir = edge_between([plane(ORIGIN, Z, X), unknown], &samples, true);
    let losses = complete(&mut ir);
    assert_eq!(count(&losses, "geometry.point-run-edge-sampled"), Some(1));
    let (curve, range) = curve(&ir);
    let SolvedCurveGeometry::Polyline(polyline) = curve else {
        panic!("the display points are a polyline");
    };
    assert_eq!(polyline.point_count(), 3);
    assert_eq!(range, [0.0, 2.0]);
}

#[test]
fn an_edge_beside_an_unresolved_surface_is_the_lift_of_its_parameter_curve() {
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
    use cadmpeg_ir::scalar::DirectedParameterRange;

    let helix = |angle: f64| Point3::new(3.0 * angle.cos(), 3.0 * angle.sin(), 0.5 * angle);
    let ends = [helix(0.0), helix(1.0)];
    let unknown = SolvedSurfaceGeometry::Unknown { record: None };
    let mut ir = edge_between([unknown, cylinder(Z, X, 3.0)], &ends, false);
    let line = LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.5)).expect("line");
    let side = IntcurveSupportSide {
        surface: Some(ir.geometry.surfaces[1].id.clone()),
        pcurve: Some(SupportPcurve::new(
            PcurveGeometry::Line(line),
            DirectedParameterRange::new([0.0, 1.0]).ok(),
        )),
        ..IntcurveSupportSide::new()
    };
    let absent = IntcurveSupportSide::new();
    let context = IntcurveSupportContext::without_discontinuities([side, absent], [0.0, 1.0])
        .expect("context");
    let construction = cadmpeg_ir::ids::ProceduralCurveId::mint("catia:test:procedural-curve#0")
        .expect("construction");
    let curve = ir.geometry.curves[0].id.clone();
    let _attached = ir.geometry.add_procedural_curve(
        &curve,
        cadmpeg_ir::geometry::ProceduralCurve::new(
            construction,
            ProceduralCurveDefinition::SurfaceCurve {
                family: SurfaceCurveFamily::Parametric {
                    context,
                    tail: None,
                },
                fit_tolerance: None,
            },
        ),
    );
    assert!(complete(&mut ir).is_empty());
    let found = points(&ir);
    for (index, point) in found.iter().enumerate() {
        let angle = f64::from(u32::try_from(index).expect("few points")) / 41.0;
        assert!(point.distance(helix(angle)) < 1.0e-3);
    }
}

#[test]
fn a_short_edge_needs_no_display_point() {
    let samples = [0.0_f64, 0.01].map(|angle| {
        let (x, y) = (3.0 * angle.cos(), 3.0 * angle.sin());
        Point3::new(x, y, (25.0 - y * y).sqrt())
    });
    let mut ir = edge_between([cylinder(Z, X, 3.0), cylinder(X, Y, 5.0)], &samples, false);
    assert!(complete(&mut ir).is_empty());
    for point in points(&ir) {
        assert!((point.x.hypot(point.y) - 3.0).abs() < 1.0e-4);
        assert!((point.y.hypot(point.z) - 5.0).abs() < 1.0e-4);
        assert!(point.distance(samples[0]) < 0.04);
    }
}

#[test]
fn a_short_edge_on_one_common_surface_is_a_sampled_segment() {
    let samples = [0.0_f64, 0.01].map(|angle| {
        let (x, y) = (3.0 * angle.cos(), 3.0 * angle.sin());
        Point3::new(x, y, 1.0 + y)
    });
    let mut ir = edge_between([cylinder(Z, X, 3.0), cylinder(Z, X, 3.0)], &samples, false);
    let losses = complete(&mut ir);
    assert_eq!(count(&losses, "geometry.point-run-edge-sampled"), Some(1));
    assert!(matches!(curve(&ir).0, SolvedCurveGeometry::Polyline(_)));
}

#[test]
fn an_edge_without_a_section_or_display_points_is_counted() {
    let samples = [ORIGIN, Point3::new(4.0, 0.0, 0.0)];
    let unknown = SolvedSurfaceGeometry::Unknown { record: None };
    let mut ir = edge_between([plane(ORIGIN, Z, X), unknown], &samples, false);
    let losses = complete(&mut ir);
    assert_eq!(
        count(&losses, "geometry.edge-curve-not-transferred"),
        Some(1)
    );
    assert!(ir.geometry.edges[0].param_range().is_none());
}

fn construct(ir: &mut CadIr, side: usize, definition: ProceduralSurfaceDefinition) {
    let owner = ir.geometry.surfaces[side].id.clone();
    ir.geometry.surfaces[side].geometry =
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
    let id = format!("catia:test:construction#{side}");
    let construction = ProceduralSurface::new(
        ProceduralSurfaceId::mint(id).expect("construction"),
        definition,
        None,
    );
    ir.geometry
        .add_procedural_surface(&owner, construction)
        .expect("surface construction");
}

fn directrix(ir: &mut CadIr, geometry: SolvedCurveGeometry) -> CurveId {
    let id = CurveId::mint("catia:test:curve#directrix").expect("curve");
    ir.geometry
        .curves
        .push(Curve::new(id.clone(), CurveGeometry::Solved(geometry)));
    id
}

fn swept_cylinders() -> [fn(&mut CadIr) -> ProceduralSurfaceDefinition; 4] {
    fn turn(ir: &mut CadIr, transposed: bool) -> ProceduralSurfaceDefinition {
        let sweep = RevolutionSurfaceConstruction::try_new(
            ruling(ir),
            (
                FinitePoint3::new(ORIGIN).expect("origin"),
                UnitVector3::new(Z).expect("axis"),
            ),
            [-FRAC_PI_2, FRAC_PI_2],
            None,
            None,
            transposed,
            None,
        );
        ProceduralSurfaceDefinition::Revolution(sweep.expect("revolution"))
    }
    fn circle(ir: &mut CadIr) -> CurveId {
        let circle = CircleCurve::try_new(ORIGIN, Z, X, 3.0).expect("circle");
        directrix(ir, SolvedCurveGeometry::Circle(circle))
    }
    fn ruling(ir: &mut CadIr) -> CurveId {
        let ends = [-9.0, 9.0].map(|z| Point3::new(3.0, 0.0, z));
        let knots = vec![-9.0, -9.0, 9.0, 9.0];
        let line = NurbsCurve::from_lanes(1, knots, ends.to_vec(), None, false).expect("line");
        directrix(ir, SolvedCurveGeometry::Nurbs(line))
    }
    [
        |ir| {
            let sweep = LinearSweepSurfaceConstruction::try_new(circle(ir), Z);
            ProceduralSurfaceDefinition::LinearSweep(sweep.expect("sweep"))
        },
        |ir| {
            let sweep = AxisRevolutionSurfaceConstruction::try_new(ruling(ir), ORIGIN, Z);
            ProceduralSurfaceDefinition::AxisRevolution(sweep.expect("revolution"))
        },
        |ir| turn(ir, false),
        |ir| turn(ir, true),
    ]
}

#[test]
fn an_edge_beside_a_swept_construction_is_a_section() {
    let samples = branch(3.0, [-0.8, -0.4, 0.0, 0.4, 0.8], |x, _| x);
    let normal = Vector3::new(-FRAC_PI_4.sin(), 0.0, FRAC_PI_4.cos());
    for definition in swept_cylinders() {
        let mut ir = edge_between(
            [plane(ORIGIN, normal, Y), cylinder(Z, X, 3.0)],
            &samples,
            true,
        );
        let definition = definition(&mut ir);
        construct(&mut ir, 1, definition);
        assert!(complete(&mut ir).is_empty());
        for point in points(&ir) {
            assert!((point.x.hypot(point.y) - 3.0).abs() < 1.0e-3);
            assert!((point.z - point.x).abs() < 1.0e-3);
        }
        assert_eq!(ir.geometry.pcurves.len(), 2);
    }
}

fn state_pcurve(ir: &mut CadIr, pcurve: PcurveGeometry, range: [f64; 2]) {
    let owner = ir.geometry.curves[0].id.clone();
    let sides = [
        IntcurveSupportSide {
            surface: Some(ir.geometry.surfaces[0].id.clone()),
            pcurve: Some(SupportPcurve::new(pcurve, None)),
            ..IntcurveSupportSide::new()
        },
        IntcurveSupportSide::new(),
    ];
    let definition = ProceduralCurveDefinition::SurfaceCurve {
        family: SurfaceCurveFamily::Parametric {
            context: IntcurveSupportContext::without_discontinuities(sides, range)
                .expect("context"),
            tail: None,
        },
        fit_tolerance: None,
    };
    let id = ProceduralCurveId::mint("catia:test:surface-curve#0").expect("construction");
    ir.geometry
        .add_procedural_curve(&owner, ProceduralCurve::new(id, definition))
        .expect("curve construction");
}

fn context(ir: &CadIr) -> &IntcurveSupportContext {
    crate::nurbs::support_context(ir.geometry.procedural_curves[0].definition()).expect("context")
}

fn line_pcurve(origin: Point2, direction: Point2) -> PcurveGeometry {
    test_geometry::line_pcurve(origin, direction)
}

#[test]
fn a_parameter_curve_against_the_edge_keeps_its_interval() {
    let ends = [0.0_f64, 2.0].map(|angle| Point3::new(3.0 * angle.cos(), 3.0 * angle.sin(), 0.0));
    let mut ir = edge_between([cylinder(Z, X, 3.0), plane(ORIGIN, Z, X)], &ends, false);
    state_pcurve(
        &mut ir,
        line_pcurve(Point2::new(2.0, 0.0), Point2::new(-2.0, 0.0)),
        [0.0, 1.0],
    );
    assert!(complete(&mut ir).is_empty());
    for point in points(&ir) {
        assert!((point.x.hypot(point.y) - 3.0).abs() < 1.0e-9);
        assert!(point.z.abs() < 1.0e-9 && point.y > -1.0e-9);
    }
    let range = curve(&ir).1;
    assert!((range[1] - range[0] - 2.0).abs() < 1.0e-9);
    assert_eq!(context(&ir).parameter_range().endpoints(), range);
    let stored = context(&ir).sides()[0].pcurve.as_ref().expect("pcurve");
    let stated = stored.parameter_range.expect("interval");
    assert_eq!(stated.endpoints(), [0.0, 1.0]);
}

#[test]
fn a_plane_along_an_isoline_takes_the_isoline() {
    let row = |x: f64, z: f64| vec![Point3::new(x, 0.0, z), Point3::new(x, 4.0, z)];
    let swept = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(vec![row(0.0, 0.0), row(1.0, 2.0), row(2.0, 0.0)], None),
        false,
    )
    .expect("surface");
    let samples = [0.0_f64, 0.5, 1.0, 1.5, 2.0].map(|x| Point3::new(x, 1.0, x * (2.0 - x)));
    let cut = plane(Point3::new(0.0, 1.0, 0.0), Y, X);
    let mut ir = edge_between([SolvedSurfaceGeometry::Nurbs(swept), cut], &samples, true);
    assert!(complete(&mut ir).is_empty());
    let SolvedCurveGeometry::Nurbs(curve) = curve(&ir).0 else {
        panic!("the section is an isoline");
    };
    assert_eq!((curve.degree(), curve.control_points().len()), (2, 3));
    for point in points(&ir) {
        assert!((point.y - 1.0).abs() < 1.0e-9);
        assert!((point.z - point.x * (2.0 - point.x)).abs() < 1.0e-9);
    }
}

#[test]
fn an_edge_on_a_parameter_line_gives_each_coedge_its_parameter_curve() {
    let along = [0.0, 1.3, 2.9, 4.6, 6.2, 8.1, 10.0];
    let against = [10.0, 8.1, 6.2, 4.6, 2.9, 1.3, 0.0];
    let up = turned(0.0, 0.0, 1.0).vector_from(turned(0.0, 0.0, 0.0));
    let ahead = turned(1.0, 0.0, 0.0).vector_from(turned(0.0, 0.0, 0.0));
    for samples in [along, against] {
        for border in BORDERS {
            let touching = [
                SolvedSurfaceGeometry::Nurbs(grazing(border)),
                plane(turned(0.0, 0.0, 0.0), up, ahead),
            ];
            let mut ir = edge_between(touching, &samples.map(grazed), true);
            assert!(complete(&mut ir).is_empty());
            assert!(matches!(curve(&ir).0, SolvedCurveGeometry::Nurbs(_)));
            assert_every_coedge_has_the_image_of_the_edge(&ir, 1.0e-4, 1.0e-6);
        }
    }
}

#[test]
fn a_stated_edge_curve_with_one_parameter_curve_gives_the_other_coedge_its_own() {
    let up = turned(0.0, 0.0, 1.0).vector_from(turned(0.0, 0.0, 0.0));
    let ahead = turned(1.0, 0.0, 0.0).vector_from(turned(0.0, 0.0, 0.0));
    for border in BORDERS {
        for empty in 0..2 {
            let touching = [
                SolvedSurfaceGeometry::Nurbs(grazing(border)),
                plane(turned(0.0, 0.0, 0.0), up, ahead),
            ];
            let samples = [0.0, 2.9, 6.2, 10.0].map(grazed);
            let mut ir = edge_between(touching, &samples, true);
            complete(&mut ir);
            let stated = curve(&ir).0.clone();
            ir.geometry.coedges[empty].pcurves.clear();

            assert!(complete(&mut ir).is_empty());
            assert_eq!(curve(&ir).0, &stated);
            let uses = |side: usize| ir.geometry.coedges[side].pcurves.len();
            assert_eq!([uses(0), uses(1)], [1, 1]);
            assert_eq!(
                test_geometry::assert_pcurve_uses_follow_their_coedges(&ir.geometry, 1.0e-6),
                2
            );
        }
    }
}

#[test]
fn an_edge_on_a_displayed_border_gives_each_coedge_its_parameter_curve() {
    let samples =
        [0.0, 2.5, 5.0, 7.5, 10.0].map(|x: f64| Point3::new(x, 0.04 * x * (10.0 - x), 0.0));
    let mut ir = edge_between([cornered(0.0), plane(ORIGIN, Z, X)], &samples, true);
    assert!(complete(&mut ir).is_empty());
    assert_every_coedge_has_the_image_of_the_edge(&ir, 1.0e-4, 1.0e-6);
}

#[test]
fn a_parameter_line_that_ends_beside_zero_gives_each_coedge_its_parameter_curve() {
    let (low, high) = (-1.515_971_652_896_143_8, 1.065_814_103_64e-14);
    let row = |x: f64, z: f64| vec![Point3::new(x, 0.0, z), Point3::new(x, 4.0, z)];
    let swept = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, vec![low, low, low, high, high, high], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(vec![row(0.0, 0.0), row(1.0, 2.0), row(2.0, 0.0)], None),
        false,
    )
    .expect("surface");
    let samples = [0.0_f64, 0.5, 1.0, 1.5, 2.0].map(|x| Point3::new(x, 1.0, x * (2.0 - x)));
    let cut = plane(Point3::new(0.0, 1.0, 0.0), Y, X);
    let mut ir = edge_between([SolvedSurfaceGeometry::Nurbs(swept), cut], &samples, true);
    assert!(complete(&mut ir).is_empty());
    assert_eq!(curve(&ir).1, [low, high]);
    assert_every_coedge_has_the_image_of_the_edge(&ir, 1.0e-4, 1.0e-6);
}

#[test]
fn a_parameter_curve_from_two_stations_reaches_a_collapsed_corner_at_either_end() {
    let poles = [
        ORIGIN,
        Point3::new(5.0, 2.0, 0.0),
        Point3::new(10.0, 0.0, 0.0),
    ];
    let reversed = [poles[2], poles[1], poles[0]];
    let ir = edge_between(
        [cornered(0.0), plane(ORIGIN, Z, X)],
        &[poles[0], poles[2]],
        false,
    );
    let index = ModelIndex::build(&ir);
    let support = Support::new(&index, &ir.geometry.surfaces[0]).expect("support");
    crate::test_support::with_service_context(|ctx| {
        let sides = super::fit::Sides {
            ctx,
            supports: vec![&support],
        };
        for poles in [poles, reversed] {
            let border = NurbsCurve::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                poles.to_vec(),
                None,
                false,
            )
            .expect("border");
            let (_, distance) = super::fit::parameter_curve(
                &sides,
                0,
                &SolvedCurveGeometry::Nurbs(border),
                &[0.0, 1.0],
            )
            .expect("within the session limits")
            .expect("the image of the border");
            assert!(distance < 1.0e-4, "{distance}");
        }
    });
}

#[test]
fn only_a_line_or_a_conic_on_an_analytic_surface_has_a_closed_form() {
    let line = SolvedCurveGeometry::Line(LineCurve::try_new(ORIGIN, X).expect("line"));
    let circle =
        SolvedCurveGeometry::Circle(CircleCurve::try_new(ORIGIN, Z, X, 3.0).expect("circle"));
    let spline = SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![ORIGIN, Point3::new(1.0, 0.0, 0.0)],
            None,
            false,
        )
        .expect("spline"),
    );
    let placed = |basis: SolvedSurfaceGeometry| {
        SolvedSurfaceGeometry::Transformed(
            PlacedSurface::try_new(Box::new(basis), Transform::identity()).expect("placement"),
        )
    };
    let analytic = [plane(ORIGIN, Z, X), cylinder(Z, X, 3.0)];
    let other = [
        cornered(0.0),
        placed(cornered(0.0)),
        SolvedSurfaceGeometry::Unknown { record: None },
    ];
    for curve in [&line, &circle] {
        for surface in &analytic {
            assert!(super::has_closed_form(curve, surface), "{surface:?}");
        }
        for surface in &other {
            assert!(!super::has_closed_form(curve, surface), "{surface:?}");
        }
    }
    let placed_spline = SolvedCurveGeometry::Transformed(
        PlacedCurve::try_new(Box::new(spline.clone()), Transform::identity()).expect("placement"),
    );
    for curve in [&spline, &placed_spline] {
        assert!(!super::has_closed_form(curve, &analytic[0]), "{curve:?}");
    }
}

fn hub(spokes: u32) -> (CadIr, [Point3; 3]) {
    let path = [0.0, 1.0, 2.0].map(|x| Point3::new(10.0 * x, 0.0, 0.0));
    let sides = [plane(ORIGIN, Z, X), plane(ORIGIN, Y, X)];
    let mut ir = edge_between(sides, &[path[0], path[2]], true);
    let mesh = &ir.model.tessellations[0];
    let mut positions = mesh
        .vertices()
        .into_iter()
        .map(FinitePoint3::get)
        .collect::<Vec<_>>();
    let first = u32::try_from(positions.len()).expect("few points");
    positions.extend([path[1], path[1]]);
    positions.extend((0..spokes).map(|spoke| Point3::new(-5.0, f64::from(spoke), 5.0)));
    let mut edges = vec![[0, first], [0, first + 1]];
    edges.extend((2..2 + spokes).map(|spoke| [0, first + spoke]));
    edges.push([1, first]);
    let groups = mesh.triangle_groups().to_vec();
    let mut triangles = mesh.triangles();
    triangles[1] = [0, first, 3];
    let display = TessellationMesh::from_list_lanes(positions, triangles, None).expect("mesh");
    ir.model.tessellations[0] = Tessellation::new(
        TessellationId::mint("catia:test:tessellation#1").expect("id"),
        display,
        Vec::new(),
    )
    .expect("tessellation")
    .with_feature_edges(edges)
    .expect("edges")
    .with_triangle_groups(groups)
    .expect("groups");
    (ir, path)
}

fn hub_trace(ir: &CadIr, outlines: &Outlines, path: [Point3; 3]) -> Option<Vec<Point3>> {
    let [first, second] = [0, 1].map(|side| &ir.geometry.faces[side].id);
    outlines
        .trace(first, Sense::Forward, Some(second), [path[0], path[2]])
        .map(|trace| trace.interior)
}

#[test]
fn the_walks_along_the_display_edges_have_a_bound() {
    let (ir, path) = hub(1000);
    let outlines = Outlines::new(&ir).expect("outlines");
    assert_eq!(hub_trace(&ir, &outlines, path), Some(vec![path[1]]));
    let traced = (0..3 * MAX_TRACE_STEPS_PER_ITEM)
        .take_while(|_| hub_trace(&ir, &outlines, path).is_some())
        .count();
    assert!(traced < 3 * MAX_TRACE_STEPS_PER_ITEM);
    assert!(outlines.exhausted());
}

#[test]
fn a_walk_goes_on_past_a_vertex_where_the_outline_touches_itself() {
    let path = [0.0, 1.0, 2.0].map(|x| Point3::new(10.0 * x, 0.0, 0.0));
    let sides = [plane(ORIGIN, Z, X), plane(ORIGIN, Y, X)];
    let mut ir = edge_between(sides, &path, true);
    let mesh = &ir.model.tessellations[0];
    let mut positions = mesh
        .vertices()
        .into_iter()
        .map(FinitePoint3::get)
        .collect::<Vec<_>>();
    let mut triangles = mesh.triangles();
    let mut groups = mesh.triangle_groups().to_vec();
    for (side, group) in groups.iter_mut().enumerate() {
        let first = u32::try_from(positions.len()).expect("few points");
        let height = 5.0 + f64::from(first);
        positions.extend([9.0, 11.0].map(|x| Point3::new(x, -height, height)));
        group
            .triangles
            .push(u32::try_from(triangles.len()).expect("few triangles"));
        triangles.push(match side {
            0 => [1, first, first + 1],
            _ => [1, first + 1, first],
        });
    }
    let display = TessellationMesh::from_list_lanes(positions, triangles, None).expect("mesh");
    ir.model.tessellations[0] = Tessellation::new(
        TessellationId::mint("catia:test:tessellation#1").expect("id"),
        display,
        Vec::new(),
    )
    .expect("tessellation")
    .with_triangle_groups(groups)
    .expect("groups");
    assert_eq!(
        hub_trace(&ir, &Outlines::new(&ir).expect("outlines"), path),
        Some(vec![path[1]])
    );
}

#[test]
fn a_lifted_pcurve_uses_its_coedge_hint_on_a_self_near_nurbs_surface() {
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
    use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
    use cadmpeg_ir::ids::PcurveId;
    use cadmpeg_ir::scalar::DirectedParameterRange;
    use cadmpeg_ir::topology::PcurveUse;

    let turns = 12;
    let mut rows = Vec::new();
    for i in 0..=turns {
        let angle = std::f64::consts::TAU * (f64::from(i) / 6.0);
        let radius = 3.0 + 0.05 * (f64::from(i) / 6.0);
        rows.push(vec![
            Point3::new(radius * angle.cos(), radius * angle.sin(), -1.0),
            Point3::new(radius * angle.cos(), radius * angle.sin(), 1.0),
        ]);
    }
    let mut u_knots = vec![0.0, 0.0];
    for i in 1..turns {
        u_knots.push(f64::from(i));
    }
    u_knots.push(f64::from(turns));
    u_knots.push(f64::from(turns));
    let ribbon = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, u_knots, false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(rows, None),
        false,
    )
    .expect("ribbon");
    let cut = plane(Point3::new(0.0, 0.0, 0.0), Z, X);
    let u0 = 2.0_f64;
    let u1 = 3.0_f64;
    let pt = |u: f64| {
        crate::test_support::with_service_context(|ctx| {
            cadmpeg_ir::eval::decode::surface_point(
                ctx,
                &SolvedSurfaceGeometry::Nurbs(ribbon.clone()),
                u,
                0.5,
            )
            .expect("point")
            .get()
        })
    };
    let mut ir = edge_between(
        [SolvedSurfaceGeometry::Nurbs(ribbon.clone()), cut],
        &[pt(u0), pt(u1)],
        false,
    );
    let ribbon_line =
        LinePcurve::try_new(Point2::new(u0, 0.5), Point2::new(u1 - u0, 0.0)).expect("ribbon line");
    let plane_line = LinePcurve::try_new(
        Point2::new(pt(u0).x, pt(u0).y),
        Point2::new(pt(u1).x - pt(u0).x, pt(u1).y - pt(u0).y),
    )
    .expect("plane line");
    let pcurve_id = PcurveId::mint("catia:test:pcurve#0").expect("pcurve id");
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry: PcurveGeometry::Line(ribbon_line),
        metadata: PcurveMetadata::general(
            None,
            cadmpeg_ir::scalar::FiniteVector::new([0.0, 1.0]),
            None,
        ),
    });
    ir.geometry.coedges[0].pcurves.push(PcurveUse {
        parameter_range: DirectedParameterRange::new([0.0, 1.0]).ok(),
        ..PcurveUse::new(pcurve_id)
    });
    let sides = [
        IntcurveSupportSide {
            surface: Some(ir.geometry.surfaces[1].id.clone()),
            pcurve: Some(SupportPcurve::new(
                PcurveGeometry::Line(plane_line),
                DirectedParameterRange::new([0.0, 1.0]).ok(),
            )),
            ..IntcurveSupportSide::new()
        },
        IntcurveSupportSide::new(),
    ];
    let context = IntcurveSupportContext::without_discontinuities(sides, [0.0, 1.0]).expect("ctx");
    let construction = cadmpeg_ir::ids::ProceduralCurveId::mint("catia:test:procedural-curve#9")
        .expect("construction");
    let curve_id = ir.geometry.curves[0].id.clone();
    ir.geometry
        .add_procedural_curve(
            &curve_id,
            cadmpeg_ir::geometry::ProceduralCurve::new(
                construction,
                ProceduralCurveDefinition::SurfaceCurve {
                    family: SurfaceCurveFamily::Parametric {
                        context,
                        tail: None,
                    },
                    fit_tolerance: None,
                },
            ),
        )
        .expect("attach procedural curve");
    assert!(complete(&mut ir).is_empty());
    let mid = points(&ir)[20];
    assert!(mid.distance(pt(u0 + (u1 - u0) * (20.0 / 41.0))) < 1.0e-3);
}

#[test]
fn a_parameter_curve_with_its_own_range_is_lifted_over_that_range() {
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
    use cadmpeg_ir::scalar::DirectedParameterRange;

    let ends = [Point3::new(0.0, 2.0, 0.0), Point3::new(3.0, 2.0, 0.0)];
    let mut ir = edge_between(
        [plane(ORIGIN, Z, X), plane(Point3::new(0.0, 2.0, 0.0), Y, X)],
        &ends,
        false,
    );
    let side = IntcurveSupportSide {
        surface: Some(ir.geometry.surfaces[0].id.clone()),
        pcurve: Some(SupportPcurve::new(
            line_pcurve(Point2::new(0.5, 2.0), Point2::new(1.0, 0.0)),
            DirectedParameterRange::new([-0.5, 2.5]).ok(),
        )),
        ..IntcurveSupportSide::new()
    };
    let absent = IntcurveSupportSide::new();
    let support_ctx = IntcurveSupportContext::without_discontinuities([side, absent], [0.0, 1.0])
        .expect("context");
    let construction = cadmpeg_ir::ids::ProceduralCurveId::mint("catia:test:procedural-curve#0")
        .expect("construction");
    let curve_id = ir.geometry.curves[0].id.clone();
    let _attached = ir.geometry.add_procedural_curve(
        &curve_id,
        cadmpeg_ir::geometry::ProceduralCurve::new(
            construction,
            ProceduralCurveDefinition::SurfaceCurve {
                family: SurfaceCurveFamily::Parametric {
                    context: support_ctx,
                    tail: None,
                },
                fit_tolerance: None,
            },
        ),
    );
    assert!(complete(&mut ir).is_empty());
    let (_, range) = curve(&ir);
    assert_eq!(range, [-0.5, 2.5]);
    assert_eq!(context(&ir).parameter_range().endpoints(), [-0.5, 2.5]);
    let stored = context(&ir).sides()[0].pcurve.as_ref().expect("pcurve");
    assert_eq!(
        stored.parameter_range.expect("interval").endpoints(),
        [-0.5, 2.5]
    );
}

#[test]
fn a_coedge_pcurve_without_a_procedure_lifts_beside_an_unresolved_surface() {
    use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveMetadata};
    use cadmpeg_ir::ids::PcurveId;
    use cadmpeg_ir::scalar::DirectedParameterRange;
    use cadmpeg_ir::scalar::FiniteVector;
    use cadmpeg_ir::topology::PcurveUse;

    let helix = |angle: f64| Point3::new(3.0 * angle.cos(), 3.0 * angle.sin(), 0.5 * angle);
    let ends = [helix(0.0), helix(1.0)];
    let unknown = SolvedSurfaceGeometry::Unknown { record: None };
    let mut ir = edge_between([unknown, cylinder(Z, X, 3.0)], &ends, false);
    let pcurve_id = PcurveId::mint("catia:test:pcurve#0").expect("pcurve id");
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry: line_pcurve(Point2::new(1.0, 0.5), Point2::new(-1.0, -0.5)),
        metadata: PcurveMetadata::general(None, FiniteVector::new([0.0, 1.0]), None),
    });
    ir.geometry.coedges[1].pcurves.push(PcurveUse {
        parameter_range: DirectedParameterRange::new([1.0, 0.0]).ok(),
        ..PcurveUse::new(pcurve_id)
    });
    assert!(complete(&mut ir).is_empty());
    let found = points(&ir);
    for (index, point) in found.iter().enumerate() {
        let angle = f64::from(u32::try_from(index).expect("few points")) / 41.0;
        assert!(point.distance(helix(angle)) < 1.0e-3);
    }
}

#[test]
fn an_offset_past_the_axis_of_its_cylinder_has_no_foot() {
    for sweep in swept_cylinders() {
        let feet = [-4.0, 4.0].map(|distance| {
            let ends = [Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 0.0, 1.0)];
            let mut ir = edge_between([cylinder(Z, X, 1.0), cylinder(Z, X, 1.0)], &ends, false);
            let sweep = sweep(&mut ir);
            construct(&mut ir, 0, sweep);
            let distance = FiniteReal::new(distance).expect("distance");
            let base = ir.geometry.surfaces[0].id.clone();
            let offset = OffsetSurfaceConstruction::neutral(base, distance);
            construct(&mut ir, 1, ProceduralSurfaceDefinition::Offset(offset));
            let index = ModelIndex::new_model_only(&ir);
            let support = Support::new(&index, &ir.geometry.surfaces[1]).expect("support");
            crate::test_support::with_service_context(|ctx| {
                support.foot(ctx, ends[1], None).expect("work")
            })
        });
        let [foot] = feet.into_iter().flatten().collect::<Vec<_>>()[..] else {
            panic!("only the offset away from the axis is a surface");
        };
        assert!((foot.point.x.hypot(foot.point.y) - 7.0).abs() < 1.0e-6);
    }
}

#[test]
fn a_cycle_of_offset_supports_has_no_foot() {
    let surface =
        |ordinal: usize| SurfaceId::mint(format!("catia:test:surface#{ordinal}")).expect("surface");
    let mut ir = CadIr::empty();
    for ordinal in 0..2 {
        let construction =
            ProceduralSurfaceId::mint(format!("catia:test:construction#{ordinal}")).expect("id");
        ir.geometry.surfaces.push(Surface::new(
            surface(ordinal),
            SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
        ));
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction,
            ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                surface(1 - ordinal),
                cadmpeg_ir::scalar::FiniteReal::new(1.0).expect("a distance"),
            )),
            None,
        ));
    }
    let index = ModelIndex::new_model_only(&ir);
    assert!(Support::new(&index, &ir.geometry.surfaces[0]).is_none());
}

#[test]
fn an_undisplayed_ruling_of_two_equal_cylinders_is_an_assumed_line() {
    let samples = [0.0, 0.26].map(|z| Point3::new(3.0, 0.0, z));
    let mut ir = edge_between([cylinder(Z, X, 3.0), cylinder(Z, X, 3.0)], &samples, false);
    let losses = complete(&mut ir);
    assert_eq!(losses.len(), 1);
    assert_eq!(count(&losses, "geometry.edge-section-assumed"), Some(1));
    assert!(matches!(curve(&ir).0, SolvedCurveGeometry::Line(_)));
}

#[test]
fn an_undisplayed_section_is_the_assumed_arc_nearest_to_its_chord() {
    let samples = [0.0_f64, 0.4].map(|angle| {
        let (x, y) = (3.0 * angle.cos(), 3.0 * angle.sin());
        Point3::new(x, y, (25.0 - y * y).sqrt())
    });
    let mut ir = edge_between([cylinder(Z, X, 3.0), cylinder(X, Y, 5.0)], &samples, false);
    let losses = complete(&mut ir);
    assert_eq!(losses.len(), 1);
    assert_eq!(count(&losses, "geometry.edge-section-assumed"), Some(1));
    for point in points(&ir) {
        assert!((point.x.hypot(point.y) - 3.0).abs() < 1.0e-3);
        assert!((point.y.hypot(point.z) - 5.0).abs() < 1.0e-3);
        assert!(point.z > 0.0 && point.x > 2.0);
    }
}

fn cornered(lift: f64) -> SolvedSurfaceGeometry {
    let rows = vec![
        vec![
            ORIGIN,
            Point3::new(5.0, 2.0, 2.0 * lift),
            Point3::new(10.0, 0.0, 0.0),
        ],
        vec![
            ORIGIN,
            Point3::new(5.0, 2.0, 5.0),
            Point3::new(10.0, 5.0, 5.0),
        ],
    ];
    SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(rows, None),
            false,
        )
        .expect("patch"),
    )
}

#[test]
fn an_undisplayed_edge_from_a_collapsed_corner_is_the_assumed_border() {
    for samples in [
        [ORIGIN, Point3::new(10.0, 0.0, 0.0)],
        [Point3::new(10.0, 0.0, 0.0), ORIGIN],
    ] {
        let mut ir = edge_between([cornered(0.0), plane(ORIGIN, Z, X)], &samples, false);
        let losses = complete(&mut ir);
        assert_eq!(losses.len(), 1);
        assert_eq!(count(&losses, "geometry.edge-section-assumed"), Some(1));
        let found = points(&ir);
        assert!(found[0].distance(samples[0]) < 1.0e-6);
        assert!(found[found.len() - 1].distance(samples[1]) < 1.0e-6);
        for point in found {
            assert!((point.y - 0.04 * point.x * (10.0 - point.x)).abs() < 1.0e-6);
            assert!(point.z.abs() < 1.0e-6);
        }
    }
}

#[test]
fn a_border_off_the_other_surface_is_no_section() {
    let samples = [ORIGIN, Point3::new(10.0, 0.0, 0.0)];
    let mut ir = edge_between([cornered(0.1), plane(ORIGIN, Z, X)], &samples, false);
    let losses = complete(&mut ir);
    assert_eq!(
        count(&losses, "geometry.edge-curve-not-transferred"),
        Some(1)
    );
    assert_eq!(count(&losses, "geometry.edge-section-assumed"), None);
}

#[test]
fn a_displayed_edge_from_a_collapsed_corner_takes_the_border_without_assumption() {
    let border_point = |x: f64| Point3::new(x, 0.04 * x * (10.0 - x), 0.0);
    for samples in [
        [0.0, 2.5, 5.0, 7.5, 10.0].map(border_point),
        [10.0, 7.5, 5.0, 2.5, 0.0].map(border_point),
    ] {
        for surfaces in [
            [cornered(0.0), plane(ORIGIN, Z, X)],
            [plane(ORIGIN, Z, X), cornered(0.0)],
        ] {
            let mut ir = edge_between(surfaces, &samples, true);
            let losses = complete(&mut ir);
            assert!(losses.is_empty(), "unexpected losses: {losses:?}");
            assert!(matches!(curve(&ir).0, SolvedCurveGeometry::Nurbs(_)));
            let found = points(&ir);
            assert!(found[0].distance(samples[0]) < 1.0e-6);
            assert!(found[found.len() - 1].distance(samples[samples.len() - 1]) < 1.0e-6);
            for point in found {
                assert!((point.y - 0.04 * point.x * (10.0 - point.x)).abs() < 1.0e-6);
                assert!(point.z.abs() < 1.0e-6);
            }
        }
    }
}

#[test]
fn a_displayed_edge_off_a_collapsed_corner_border_is_not_snapped_to_it() {
    let mut samples =
        [0.0, 2.5, 5.0, 7.5, 10.0].map(|x| Point3::new(x, 0.04 * x * (10.0 - x), 0.0));
    samples[2].y += 0.02;
    let mut ir = edge_between([cornered(0.0), plane(ORIGIN, Z, X)], &samples, true);
    let losses = complete(&mut ir);
    assert_eq!(count(&losses, "geometry.point-run-edge-sampled"), Some(1));
    assert_eq!(count(&losses, "geometry.edge-section-assumed"), None);
    assert!(matches!(curve(&ir).0, SolvedCurveGeometry::Polyline(_)));
}

#[test]
fn a_reversed_border_near_zero_evaluates_exact_endpoints() {
    let lo = 1.188_365_815_33e-16_f64;
    let hi = 5.960_474_051_353_392_f64;
    // Confirm the arithmetic that previously overshot the reversed upper knot bound.
    assert!(-hi + (hi - lo) > -lo);
    let rows = vec![
        vec![
            ORIGIN,
            Point3::new(5.0, 2.0, 0.0),
            Point3::new(10.0, 0.0, 0.0),
        ],
        vec![
            ORIGIN,
            Point3::new(5.0, 2.0, 5.0),
            Point3::new(10.0, 5.0, 5.0),
        ],
    ];
    let patch = SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(2, vec![lo, lo, lo, hi, hi, hi], false),
            NurbsSurfaceLanes::new(rows, None),
            false,
        )
        .expect("patch"),
    );
    let border_point = |t: f64| Point3::new(10.0 * t, 4.0 * t * (1.0 - t), 0.0);
    let samples = [1.0, 0.75, 0.5, 0.25, 0.0].map(border_point);
    let mut ir = edge_between([patch, plane(ORIGIN, Z, X)], &samples, true);
    let losses = complete(&mut ir);
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    let (found_curve, [low, high]) = curve(&ir);
    assert!(matches!(found_curve, SolvedCurveGeometry::Nurbs(_)));
    let [start, end] = crate::test_support::with_service_context(|ctx| {
        [low, high].map(|parameter| {
            cadmpeg_ir::eval::decode::curve_point(ctx, found_curve, parameter)
                .expect("endpoint")
                .get()
        })
    });
    assert!(start.distance(samples[0]) < 1.0e-6);
    assert!(end.distance(samples[samples.len() - 1]) < 1.0e-6);
}

#[test]
fn an_edge_that_names_no_curve_takes_a_new_one() {
    let samples = [ORIGIN, Point3::new(4.0, 0.0, 0.0)];
    let mut ir = edge_between([plane(ORIGIN, Z, X), plane(ORIGIN, Y, X)], &samples, false);
    ir.geometry.edges[0].carrier = EdgeCarrier::Free;
    assert!(complete(&mut ir).is_empty());
    assert_eq!(ir.geometry.curves.len(), 2);
    assert_eq!(
        ir.geometry.edges[0].curve(),
        Some(&ir.geometry.curves[1].id)
    );
    assert!(matches!(
        ir.geometry.curves[1].geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
    ));
}

#[test]
fn an_edge_of_three_surfaces_takes_the_pair_that_fixes_it() {
    let samples = [0.0, 4.0].map(|z| Point3::new(3.0, 0.0, z));
    let round = || cylinder(Z, X, 3.0);
    let mut ir = edge_between([round(), round()], &samples, false);
    let mut third = edge_between([plane(ORIGIN, Y, X), round()], &samples, false);
    let rename = |id: &str| id.replace("#0", "#2");
    let mut surface = third.geometry.surfaces.swap_remove(0);
    surface.id = SurfaceId::mint(rename(surface.id.as_str())).expect("surface");
    let mut face = third.geometry.faces.swap_remove(0);
    face.id = FaceId::mint(rename(face.id.as_str())).expect("face");
    face.surface = surface.id.clone();
    let mut ring = third.geometry.loops.swap_remove(0);
    ring.id = LoopId::mint(rename(ring.id.as_str())).expect("loop");
    ring.face = face.id.clone();
    let mut coedge = third.geometry.coedges.swap_remove(0);
    coedge.id = CoedgeId::mint(rename(coedge.id.as_str())).expect("coedge");
    coedge.owner_loop = ring.id.clone();
    ir.geometry.surfaces.push(surface);
    ir.geometry.faces.push(face);
    ir.geometry.loops.push(ring);
    ir.geometry.coedges.push(coedge);
    assert!(complete(&mut ir).is_empty());
    let (curve, [low, high]) = curve(&ir);
    assert!(matches!(curve, SolvedCurveGeometry::Line(_)));
    assert!((high - low - 4.0).abs() < 1.0e-9);
}

#[test]
fn pairs_caps_large_surface_sets() {
    let (all, truncated) = super::pairs(4);
    assert_eq!(all.len(), 6);
    assert!(!truncated);
    let (capped, truncated) = super::pairs(20);
    assert_eq!(capped.len(), super::MAX_SURFACE_PAIRS);
    assert!(truncated);
}

#[test]
fn edge_with_more_than_sixteen_surfaces_still_resolves_early_pair_without_cap_note() {
    let samples = [ORIGIN, Point3::new(10.0, 0.0, 0.0)];
    let mut ir = edge_between([plane(ORIGIN, Z, X), plane(ORIGIN, Y, X)], &samples, false);
    for side in 2..17 {
        let id = |kind: &str| format!("catia:test:{kind}#{side}");
        let surface = SurfaceId::mint(id("surface")).expect("surface");
        let face = FaceId::mint(id("face")).expect("face");
        let ring = LoopId::mint(id("loop")).expect("loop");
        let coedge = CoedgeId::mint(id("coedge")).expect("coedge");
        let scale = f64::from(side).hypot(1.0);
        let normal = Vector3::new(0.0, f64::from(side) / scale, 1.0 / scale);
        ir.geometry.surfaces.push(Surface::new(
            surface.clone(),
            SurfaceGeometry::Solved(plane(ORIGIN, normal, X)),
        ));
        ir.geometry.coedges.push(Coedge::new(
            coedge.clone(),
            ring.clone(),
            ir.geometry.edges[0].id.clone(),
            coedge.clone(),
            Sense::Forward,
        ));
        ir.geometry.loops.push(Loop {
            id: ring.clone(),
            face: face.clone(),
            boundary: LoopBoundary::Ring(LoopRing::new(vec![coedge], Vec::new()).expect("ring")),
        });
        ir.geometry.faces.push(Face::new(
            face,
            ShellId::mint("catia:test:shell#0").expect("shell"),
            surface,
            Sense::Forward,
            FaceLoops::unspecified(vec![ring]),
        ));
    }
    let losses = complete(&mut ir);
    assert!(losses.is_empty(), "{losses:?}");
    let (curve, _) = curve(&ir);
    assert!(matches!(curve, SolvedCurveGeometry::Line(_)));
}

#[test]
fn a_foot_past_a_corner_goes_along_the_nearer_edge() {
    let skew = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(0.6, 0.8, 0.0), Point3::new(0.6, 1.8, 0.0)],
            ],
            None,
        ),
        false,
    )
    .expect("skew surface");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface::new(
        SurfaceId::mint("catia:test:surface#skew").expect("surface"),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(skew)),
    ));
    let index = ModelIndex::new_model_only(&ir);
    let support = Support::new(&index, &ir.geometry.surfaces[0]).expect("support");
    crate::test_support::with_service_context(|ctx| {
        let seed = support
            .foot_at(ctx, Point2::new(0.0, 1.0))
            .expect("work")
            .expect("seed");
        let foot = support
            .foot(ctx, Point3::new(-0.015, 1.045, 0.0), Some(seed))
            .expect("work")
            .expect("foot");
        assert!(
            (foot.uv.u - 0.027).abs() < 1.0e-6 && (foot.uv.v - 1.0).abs() < 1.0e-6,
            "expected (0.027, 1.0), got {:?}",
            foot.uv
        );
    });
}

fn closed_cylinder(periodic: bool) -> NurbsSurface {
    closed_tube(periodic, &[[0.0, 0.0], [0.0, 1.0]])
}

/// A tube of the radius 1 with a seam, whose centers are the Bezier curve with
/// the poles `[x, z]`.
fn closed_tube(periodic: bool, centers: &[[f64; 2]]) -> NurbsSurface {
    let q = FRAC_PI_2;
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let ring = [
        (1.0, 0.0, 1.0),
        (1.0, 1.0, w),
        (0.0, 1.0, 1.0),
        (-1.0, 1.0, w),
        (-1.0, 0.0, 1.0),
        (-1.0, -1.0, w),
        (0.0, -1.0, 1.0),
        (1.0, -1.0, w),
        (1.0, 0.0, 1.0),
    ];
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(
            2,
            vec![
                0.0,
                0.0,
                0.0,
                q,
                q,
                2.0 * q,
                2.0 * q,
                3.0 * q,
                3.0 * q,
                TAU,
                TAU,
                TAU,
            ],
            periodic,
        ),
        NurbsSurfaceAxis::new(
            u32::try_from(centers.len() - 1).expect("degree"),
            [vec![0.0; centers.len()], vec![1.0; centers.len()]].concat(),
            false,
        ),
        NurbsSurfaceLanes::new(
            ring.iter()
                .map(|&(x, y, _)| {
                    let row = centers.iter();
                    row.map(|&[along, z]| Point3::new(x + along, y, z))
                        .collect()
                })
                .collect(),
            Some(
                ring.iter()
                    .map(|&(_, _, wt)| vec![wt; centers.len()])
                    .collect(),
            ),
        ),
        false,
    )
    .expect("closed cylinder")
}

#[test]
fn a_foot_crosses_the_seam_of_a_closed_spline() {
    for (periodic, seed_u, target_u) in [
        (true, 0.02, TAU - 0.02),
        (false, 0.02, TAU - 0.02),
        (false, TAU - 0.02, 0.02),
    ] {
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(Surface::new(
            SurfaceId::mint("catia:test:surface#closed").expect("surface"),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(closed_cylinder(periodic))),
        ));
        let index = ModelIndex::new_model_only(&ir);
        let support = Support::new(&index, &ir.geometry.surfaces[0]).expect("support");
        crate::test_support::with_service_context(|ctx| {
            let seed = support
                .foot_at(ctx, Point2::new(seed_u, 0.5))
                .expect("work")
                .expect("seed");
            let target = support
                .point(ctx, Point2::new(target_u, 0.5))
                .expect("work")
                .expect("target");
            let foot = support
                .foot(ctx, target, Some(seed))
                .expect("work")
                .expect("foot");
            assert!(
                foot.point.distance(target) < 1.0e-6,
                "periodic {periodic}, from {seed_u}: {:?} at {:?}",
                foot.point,
                foot.uv
            );
            assert!((foot.uv.u - target_u).abs() < 1.0e-6, "{:?}", foot.uv);
        });
    }
}

#[test]
fn an_edge_that_ends_just_past_a_seam_keeps_its_parameter_curve_on_one_side() {
    // The last point passes the seam at the angle zero by less than the limit of
    // a parameter curve. The image ends at the seam, so it misses that point by as much.
    let samples = [2.0_f64, 1.5, 1.0, 0.5, -1.0e-4].map(|angle| {
        let (sine, cosine) = angle.sin_cos();
        Point3::new(cosine, sine, 0.5)
    });
    for against in [false, true] {
        let mut samples = samples;
        if against {
            samples.reverse();
        }
        let surfaces = [
            SolvedSurfaceGeometry::Nurbs(closed_cylinder(false)),
            plane(Point3::new(0.0, 0.0, 0.5), Z, X),
        ];
        let mut ir = edge_between(surfaces, &samples, true);
        assert!(complete(&mut ir).is_empty());
        assert_every_coedge_has_the_image_of_the_edge(&ir, 1.0e-3, 1.1e-4);
    }
}

#[test]
fn an_edge_along_a_seam_is_the_seam_though_its_points_lie_on_both_sides() {
    let samples = [0.0_f64, 0.2, 0.5, 0.8, 1.0].map(|z| {
        let (sine, cosine) = (if z == 0.2 || z == 0.8 {
            -2.0e-6
        } else {
            2.0e-6_f64
        })
        .sin_cos();
        Point3::new(cosine + z * (1.0 - z), sine, z)
    });
    let centers = [[0.0, 0.0], [0.5, 0.5], [0.0, 1.0]];
    let tube = || SolvedSurfaceGeometry::Nurbs(closed_tube(false, &centers));
    let mut ir = edge_between([tube(), tube()], &samples, true);
    assert!(complete(&mut ir).is_empty());
    let SolvedCurveGeometry::Nurbs(found) = curve(&ir).0 else {
        panic!("the seam is a spline");
    };
    assert_eq!((found.degree(), found.control_points().len()), (2, 3));
}

#[test]
fn an_edge_that_starts_at_a_seam_is_the_isoline_though_its_end_foot_is_across() {
    let centers = [[0.0, 0.0], [0.5, 0.5], [0.0, 1.0]];
    let tube = || SolvedSurfaceGeometry::Nurbs(closed_tube(false, &centers));
    let samples = [-2.0e-6_f64, 0.7, 1.4, 2.1, 2.8].map(|turn| {
        let (sine, cosine) = turn.sin_cos();
        Point3::new(cosine + 0.21, sine, 0.3)
    });
    let mut ir = edge_between([tube(), tube()], &samples, true);
    assert!(complete(&mut ir).is_empty());
    let SolvedCurveGeometry::Nurbs(found) = curve(&ir).0 else {
        panic!("the ring is a spline");
    };
    assert_eq!((found.degree(), found.control_points().len()), (2, 9));
}

#[test]
fn upgrade_sampled_replaces_polyline_when_adjacent_surface_gains_a_cache() {
    let row = |x: f64, z: f64| vec![Point3::new(x, 0.0, z), Point3::new(x, 4.0, z)];
    let swept = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(vec![row(0.0, 0.0), row(1.0, 2.0), row(2.0, 0.0)], None),
        false,
    )
    .expect("surface");
    let samples = [0.0_f64, 0.5, 1.0, 1.5, 2.0].map(|x| Point3::new(x, 1.0, x * (2.0 - x)));
    let cut = plane(Point3::new(0.0, 1.0, 0.0), Y, X);
    let mut ir = edge_between([SolvedSurfaceGeometry::Nurbs(swept), cut], &samples, true);
    let poly_samples = cadmpeg_ir::geometry::sampled::PolylineSamples::Unparameterized {
        points: samples
            .iter()
            .copied()
            .map(|p| FinitePoint3::new(p).expect("finite"))
            .collect::<Vec<_>>()
            .try_into()
            .expect("samples"),
    };
    ir.geometry.curves[0].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Polyline(
        cadmpeg_ir::geometry::sampled::PolylineCurve::from_checked_samples(poly_samples, None)
            .expect("polyline"),
    ));
    let mut annotations = Annotations::default();
    let mut losses = vec![super::sampled_loss_note(1)];
    let other_surface = SurfaceId::mint("catia:test:surface#other").expect("other surface");
    let unrelated = std::collections::HashSet::from([other_surface]);
    crate::test_support::with_service_context(|ctx| {
        super::upgrade_sampled(ctx, &mut ir, &mut annotations, &mut losses, &unrelated)
            .expect("upgrade with unrelated surface");
    });
    assert!(matches!(
        ir.geometry.curves[0].geometry.solved(),
        Some(SolvedCurveGeometry::Polyline(_))
    ));
    assert_eq!(count(&losses, "geometry.point-run-edge-sampled"), Some(1));

    let cached = std::collections::HashSet::from([ir.geometry.surfaces[0].id.clone()]);
    crate::test_support::with_service_context(|ctx| {
        super::upgrade_sampled(ctx, &mut ir, &mut annotations, &mut losses, &cached)
            .expect("upgrade with cached surface");
    });
    let SolvedCurveGeometry::Nurbs(nurbs) = curve(&ir).0 else {
        panic!("expected upgraded NURBS isoline");
    };
    assert_eq!((nurbs.degree(), nurbs.control_points().len()), (2, 3));
    assert_eq!(count(&losses, "geometry.point-run-edge-sampled"), None);
}

#[test]
fn a_corner_of_a_parameter_curve_between_the_lift_samples_is_in_the_edge_curve() {
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
    use cadmpeg_ir::scalar::DirectedParameterRange;

    let ends = [Point3::new(0.0, 2.0, 0.0), Point3::new(3.0, 2.0, 0.0)];
    let mut ir = edge_between(
        [plane(ORIGIN, Z, X), plane(Point3::new(0.0, 2.0, 0.0), Y, X)],
        &ends,
        false,
    );
    // The image runs ahead and back between the samples at 57/32 and 58.5/32.
    let pcurve = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.79, 1.8, 1.81, 3.0, 3.0],
        [0.0, 1.79, 2.3, 1.81, 3.0]
            .map(|u| Point2::new(u, 2.0))
            .to_vec(),
        None,
        false,
    )
    .expect("pcurve");
    let side = IntcurveSupportSide {
        surface: Some(ir.geometry.surfaces[0].id.clone()),
        pcurve: Some(SupportPcurve::new(
            PcurveGeometry::Nurbs { nurbs: pcurve },
            DirectedParameterRange::new([0.0, 3.0]).ok(),
        )),
        ..IntcurveSupportSide::new()
    };
    let support_ctx = IntcurveSupportContext::without_discontinuities(
        [side, IntcurveSupportSide::new()],
        [0.0, 1.0],
    )
    .expect("context");
    let construction = cadmpeg_ir::ids::ProceduralCurveId::mint("catia:test:procedural-curve#0")
        .expect("construction");
    let curve_id = ir.geometry.curves[0].id.clone();
    let _attached = ir.geometry.add_procedural_curve(
        &curve_id,
        cadmpeg_ir::geometry::ProceduralCurve::new(
            construction,
            ProceduralCurveDefinition::SurfaceCurve {
                family: SurfaceCurveFamily::Parametric {
                    context: support_ctx,
                    tail: None,
                },
                fit_tolerance: None,
            },
        ),
    );
    assert!(complete(&mut ir).is_empty());
    let (geometry, _) = curve(&ir);
    let corner = crate::test_support::with_service_context(|ctx| {
        cadmpeg_ir::eval::decode::curve_point(ctx, geometry, 1.8)
            .expect("point")
            .get()
    });
    assert!((corner.x - 2.3).abs() < 1.0e-6, "{corner:?}");
}
