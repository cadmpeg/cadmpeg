use super::{departure, refine, refine_on_model, Traced, MAX_TRACE_POINTS};
use crate::chart::Chart;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::document::procedural::ProceduralAdmission;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::legacy_cache::LegacyCache;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    LinearSweepSurfaceConstruction, OffsetSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point3, Vector3};

const EPS_ON_SURFACE_MM: f64 = 1.0e-7;
const TARGET_MM: f64 = 5.0e-6;
const REACH_MM: f64 = 1.0;
const RADIUS_MM: f64 = 10.0;

fn plane(height: f64) -> SolvedSurfaceGeometry {
    cadmpeg_test_support::model::xy_plane_at(Point3::new(0.0, 0.0, height))
}

fn cylinder() -> SolvedSurfaceGeometry {
    cadmpeg_test_support::model::z_cylinder(RADIUS_MM)
}

fn chart(count: u32, offset: f64, end_offset: f64) -> NurbsCurve {
    let mut points = Vec::new();
    for step in 0..=count {
        let angle = 0.75 * std::f64::consts::TAU * f64::from(step) / f64::from(count);
        let off = if step == 0 || step == count {
            end_offset
        } else {
            offset
        };
        let radius = RADIUS_MM + off;
        points.push(Point3::new(radius * angle.cos(), radius * angle.sin(), off));
    }
    let mut knots = vec![0.0];
    knots.extend((0..=count).map(f64::from));
    knots.push(f64::from(count));
    NurbsCurve::from_lanes(1, knots, points, None, false).expect("chart")
}

fn context(arena: &DecodeArena) -> DecodeContext<'_> {
    let policy = DecodePolicy::default();
    DecodeContext::from_root_bytes(&[0; 4], arena, &policy)
        .expect("context")
        .0
}

#[test]
fn coarse_chart_is_refined_onto_both_supports() {
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let (plane, cylinder) = (plane(0.0), cylinder());
    let coarse = chart(8, 1.0e-3, 0.0);
    let traced = refine(
        &ctx,
        [&plane, &cylinder],
        &coarse,
        None,
        TARGET_MM,
        REACH_MM,
    )
    .expect("evaluation")
    .expect("refined");
    assert!(traced.curve.control_points().len() > 100);
    assert!(traced.departure <= TARGET_MM);
    for point in traced.curve.control_points() {
        let point = point.get();
        assert!(point.z.abs() < EPS_ON_SURFACE_MM);
        assert!((point.x.hypot(point.y) - RADIUS_MM).abs() < EPS_ON_SURFACE_MM);
    }
    let measured = departure(&ctx, [&plane, &cylinder], &traced.curve)
        .expect("evaluation")
        .expect("departure");
    assert!(measured <= TARGET_MM);
    let before = departure(&ctx, [&plane, &cylinder], &coarse)
        .expect("evaluation")
        .expect("departure");
    assert!(before > 100.0 * TARGET_MM);
    ctx.finish_session().expect("session");
}

#[test]
fn chart_stopping_short_of_its_vertices_continues_to_them() {
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let (plane, cylinder) = (plane(0.0), cylinder());
    let coarse = chart(8, 0.0, 0.0);
    let arc = 0.75 * std::f64::consts::TAU;
    let at = |angle: f64| Point3::new(RADIUS_MM * angle.cos(), RADIUS_MM * angle.sin(), 0.0);
    let (first, second) = (at(-0.01), at(arc + 0.01));
    let traced = refine(
        &ctx,
        [&plane, &cylinder],
        &coarse,
        Some([second, first]),
        TARGET_MM,
        REACH_MM,
    )
    .expect("evaluation")
    .expect("refined");
    let points = traced.curve.control_points();
    assert_eq!(points.first().map(|point| point.get()), Some(first));
    assert_eq!(points.last().map(|point| point.get()), Some(second));
    assert!(traced.range[0] < 0.0);
    assert!(traced.range[1] > 8.0);
    assert!(traced.departure <= TARGET_MM);
    ctx.finish_session().expect("session");
}

#[test]
fn chart_beyond_reach_of_a_support_is_not_refined() {
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let (plane, cylinder) = (plane(0.0), cylinder());
    let far = chart(8, 2.0, 2.0);
    assert!(
        refine(&ctx, [&plane, &cylinder], &far, None, TARGET_MM, 0.5)
            .expect("evaluation")
            .is_none()
    );
    ctx.finish_session().expect("session");
}

fn tilted_planes(angle: f64) -> [SolvedSurfaceGeometry; 2] {
    let tilted = SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(-angle.sin(), 0.0, angle.cos()),
            Vector3::new(angle.cos(), 0.0, angle.sin()),
        )
        .expect("plane"),
    );
    [plane(0.0), tilted]
}

fn line_chart(offset: f64) -> NurbsCurve {
    let points = (0..=3).map(|step| Point3::new(offset, f64::from(step), 0.0));
    let knots = vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0];
    NurbsCurve::from_lanes(1, knots, points.collect(), None, false).expect("chart")
}

#[test]
fn a_chart_reaches_supports_at_a_small_angle() {
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let chart = line_chart(0.5);
    for angle in [0.01_f64, 0.1, 0.3, 1.0] {
        let [lower, upper] = tilted_planes(angle);
        let traced = refine(&ctx, [&lower, &upper], &chart, None, TARGET_MM, REACH_MM)
            .expect("evaluation")
            .expect("refined");
        let points = traced.curve.control_points();
        assert!(points.len() >= 4);
        assert!(points[1..points.len() - 1]
            .iter()
            .all(
                |point| point.get().x.abs() * angle.sin() < EPS_ON_SURFACE_MM
                    && point.get().z.abs() < EPS_ON_SURFACE_MM
            ));
    }
    ctx.finish_session().expect("session");
}

#[test]
fn refinement_stops_at_the_point_limit_and_states_the_departure() {
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let (plane, cylinder) = (plane(0.0), cylinder());
    let coarse = chart(8, 0.0, 0.0);
    let target = 1.0e-12;
    let traced = refine(&ctx, [&plane, &cylinder], &coarse, None, target, REACH_MM)
        .expect("evaluation")
        .expect("refined");
    let points = traced.curve.control_points().len();
    assert!(points <= MAX_TRACE_POINTS);
    assert!(points > MAX_TRACE_POINTS / 2);
    assert!(traced.departure > target);
    ctx.finish_session().expect("session");
}

#[test]
fn short_cubic_section_yields_to_chart_continuation() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let supports = tilted_planes(std::f64::consts::FRAC_PI_2);
    let section = NurbsCurve::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        (0..4)
            .map(|i| Point3::new(0.0, f64::from(i) / 3.0, 0.0))
            .collect(),
        None,
        false,
    )
    .expect("section");
    let ends = [Point3::new(0.0, -1.0, 0.0), Point3::new(0.0, 4.0, 0.0)];
    let candidate = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(section));
    assert!(crate::intersection::reaches_vertices(
        &ctx,
        &candidate,
        Some([Point3::new(0.0, 0.25, 0.0), Point3::new(0.0, 0.75, 0.0)]),
        TARGET_MM,
    )
    .expect("contained vertices"));
    assert!(
        !crate::intersection::reaches_vertices(&ctx, &candidate, Some(ends), TARGET_MM)
            .expect("admission")
    );
    let coarse = line_chart(0.0);
    let traced = refine(
        &ctx,
        [&supports[0], &supports[1]],
        &coarse,
        Some(ends),
        TARGET_MM,
        REACH_MM,
    )
    .expect("evaluation")
    .expect("continuation");
    assert!(traced.departure <= TARGET_MM);
    let continued = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(traced.curve));
    assert!(
        crate::intersection::reaches_vertices(&ctx, &continued, Some(ends), TARGET_MM)
            .expect("admission")
    );
    ctx.finish_session().expect("session");
}

/// Radius of the circle that the offset wall sweeps.
const SECTION_RADIUS_MM: f64 = 10.0;
/// Offset of the swept circle wall, which makes its radius 12.
const WALL_OFFSET_MM: f64 = 2.0;
const SWEPT_TARGET_MM: f64 = 1.0e-4;

fn surface_id(number: u64) -> SurfaceId {
    SurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "brep", "surface"),
        number,
    )
}

fn push_surface(ir: &mut CadIr, number: u64, definition: ProceduralSurfaceDefinition) -> SurfaceId {
    let owner = surface_id(number);
    let construction = ProceduralSurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "brep", "surface-construction"),
        number,
    );
    ir.geometry.surfaces.push(Surface {
        id: owner.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
        source_object: None,
    });
    ProceduralAdmission::new(&ir.geometry)
        .add_surface(
            &mut ir.geometry,
            &owner,
            ProceduralSurface::new(construction, definition, None),
        )
        .expect("evaluation")
        .expect("admitted");
    owner
}

fn push_sweep(
    ir: &mut CadIr,
    number: u64,
    directrix: SolvedCurveGeometry,
    direction: Vector3,
) -> SurfaceId {
    let curve = CurveId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "brep", "curve"),
        number,
    );
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Solved(directrix),
        parameter_range: None,
        source_object: None,
    });
    let definition =
        LinearSweepSurfaceConstruction::try_new(curve, direction).expect("linear sweep");
    push_surface(
        ir,
        number,
        ProceduralSurfaceDefinition::LinearSweep(definition),
    )
}

fn line(origin: Point3, direction: Vector3) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Line(LineCurve::try_new(origin, direction).expect("line"))
}

/// The circle of radius 10 about the z axis swept along z and offset outward by
/// 2: the cylinder of radius 12.
fn offset_swept_wall(ir: &mut CadIr) -> SurfaceId {
    let circle = CircleCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        SECTION_RADIUS_MM,
    )
    .expect("circle");
    let sweep = push_sweep(
        ir,
        1,
        SolvedCurveGeometry::Circle(circle),
        Vector3::new(0.0, 0.0, 1.0),
    );
    let offset = OffsetSurfaceConstruction::neutral(
        sweep,
        cadmpeg_ir::scalar::FiniteReal::new(WALL_OFFSET_MM).expect("offset"),
    );
    push_surface(ir, 2, ProceduralSurfaceDefinition::Offset(offset))
}

fn stored_chart(points: Vec<Point3>, fit: f64) -> Chart {
    let last = f64::from(u32::try_from(points.len() - 1).expect("count"));
    let mut knots = vec![0.0];
    knots.extend((0..points.len()).map(|index| f64::from(u32::try_from(index).expect("index"))));
    knots.push(last);
    Chart {
        supports: [2, 3],
        curve: NurbsCurve::from_lanes(1, knots, points, None, false).expect("chart"),
        range: [0.0, last],
        fit: Some(LegacyCache::try_new(fit).expect("fit")),
    }
}

fn refine_in(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    supports: &[SurfaceId; 2],
    chart: &Chart,
    ends: Option<[Point3; 2]>,
) -> Option<Traced> {
    let model = ModelIndex::new_model_only(ir);
    refine_on_model(ctx, &model, supports, chart, ends, 2.0 * SWEPT_TARGET_MM).expect("evaluation")
}

fn points_of(traced: &Traced) -> Vec<Point3> {
    traced
        .curve
        .control_points()
        .into_iter()
        .map(cadmpeg_ir::units::FinitePoint3::get)
        .collect()
}

/// The point at `angle` of the curve in which the cylinder of radius 12 meets
/// the plane `z = x`.
fn swept_section(angle: f64) -> Point3 {
    let radius = SECTION_RADIUS_MM + WALL_OFFSET_MM;
    let x = radius * angle.cos();
    Point3::new(x, radius * angle.sin(), x)
}

/// Points of eight chords of three quarters of that curve.
fn swept_points() -> Vec<Point3> {
    (0..=8_u32)
        .map(|step| swept_section(0.75 * std::f64::consts::TAU * f64::from(step) / 8.0))
        .collect()
}

/// The offset swept wall and the line along (1, 0, 1) swept along y, which is
/// the plane `z = x`.
fn swept_pair(ir: &mut CadIr) -> [SurfaceId; 2] {
    let slope = std::f64::consts::FRAC_1_SQRT_2;
    let cylinder = offset_swept_wall(ir);
    let plane = push_sweep(
        ir,
        3,
        line(Point3::new(0.0, 0.0, 0.0), Vector3::new(slope, 0.0, slope)),
        Vector3::new(0.0, 1.0, 0.0),
    );
    [cylinder, plane]
}

fn assert_on_swept_pair(points: &[Point3]) {
    for point in points {
        let radial = point.x.hypot(point.y);
        assert!((radial - (SECTION_RADIUS_MM + WALL_OFFSET_MM)).abs() < EPS_ON_SURFACE_MM);
        assert!((point.z - point.x).abs() < EPS_ON_SURFACE_MM);
    }
}

#[test]
fn chart_between_swept_walls_is_refined_onto_both() {
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let mut ir = CadIr::empty();
    let pair = swept_pair(&mut ir);
    let mut stored = swept_points();
    stored[4].x += 1.0e-2;
    let traced = refine_in(&ctx, &ir, &pair, &stored_chart(stored, 0.5), None).expect("refined");
    let points = points_of(&traced);
    assert!(points.len() > 100);
    assert_on_swept_pair(&points);
    assert!(traced.departure <= SWEPT_TARGET_MM);
    ctx.finish_session().expect("session");
}

#[test]
fn swept_walls_that_do_not_meet_keep_the_chart() {
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let mut ir = CadIr::empty();
    let cylinder = offset_swept_wall(&mut ir);
    // The line along y at x = 30 swept along z: the plane x = 30.
    let plane = push_sweep(
        &mut ir,
        3,
        line(Point3::new(30.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
        Vector3::new(0.0, 0.0, 1.0),
    );
    let chart = stored_chart(swept_points(), 0.5);
    assert!(refine_in(&ctx, &ir, &[cylinder, plane], &chart, None).is_none());
    ctx.finish_session().expect("session");
}

/// An end point off the supports stays, and no short chord turns off the curve
/// to reach it.
#[test]
fn stored_end_off_the_swept_walls_stays_without_a_spike() {
    const GAP_MM: f64 = 0.01;
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let mut ir = CadIr::empty();
    let pair = swept_pair(&mut ir);
    let mut stored = swept_points();
    stored[0].x += GAP_MM;
    stored[0].z += GAP_MM;
    let end = stored[0];
    let ends = Some([end, stored[8]]);
    let traced = refine_in(&ctx, &ir, &pair, &stored_chart(stored, 0.5), ends).expect("refined");
    let points = points_of(&traced);
    assert_eq!(points[0], end);
    assert_on_swept_pair(&points[1..]);
    assert!(points
        .windows(2)
        .all(|pair| pair[0].distance(pair[1]) > GAP_MM));
    assert!(traced.departure >= GAP_MM && traced.departure < 2.0 * GAP_MM);
    ctx.finish_session().expect("session");
}

/// The stated fit bound of the stored chart admits a vertex that lies off the
/// curve. The refined chart states a departure that still admits it.
#[test]
fn a_vertex_that_the_stored_fit_admits_stays_admitted() {
    const GAP_MM: f64 = 0.02;
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let mut ir = CadIr::empty();
    let pair = swept_pair(&mut ir);
    let stored = swept_points();
    let off = |point: Point3| Point3::new(point.x, point.y, point.z + GAP_MM);
    for angle in [0.0, -0.02] {
        let ends = Some([off(swept_section(angle)), stored[8]]);
        let chart = stored_chart(stored.clone(), 0.5);
        let traced = refine_in(&ctx, &ir, &pair, &chart, ends).expect("refined");
        assert!(traced.departure > 0.5 * GAP_MM);
        assert!(traced.departure < 2.0 * GAP_MM);
        let vertex = ends.expect("ends")[0];
        let nearest = points_of(&traced)
            .into_iter()
            .map(|point| point.distance(vertex))
            .fold(f64::INFINITY, f64::min);
        assert!(nearest <= traced.departure);
    }
    ctx.finish_session().expect("session");
}

/// The chart is exact and its end vertex is 0.3 off the curve, beyond the fit
/// bound: the chart continues on the supports and does not take that gap.
#[test]
fn a_vertex_beyond_the_stored_fit_does_not_widen_the_departure() {
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let mut ir = CadIr::empty();
    let pair = swept_pair(&mut ir);
    let (first, last) = (swept_section(0.0), swept_section(0.01));
    let mut vertex = swept_section(-0.02);
    vertex.z += 0.3;
    let chart = stored_chart(vec![first, last], 0.1);
    let traced = refine_in(&ctx, &ir, &pair, &chart, Some([vertex, last])).expect("refined");
    assert_on_swept_pair(&points_of(&traced));
    assert!(traced.range[0] < 0.0);
    assert!(traced.departure <= SWEPT_TARGET_MM);
    ctx.finish_session().expect("session");
}

/// Two stored points on both sides of the curve move onto one point of it, so
/// their chord has no length on the supports.
#[test]
fn a_chart_whose_chord_collapses_on_the_supports_stays_as_stored() {
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let mut ir = CadIr::empty();
    let pair = swept_pair(&mut ir);
    let off = |angle: f64, scale: f64| {
        let point = swept_section(angle);
        Point3::new(scale * point.x, scale * point.y, scale * point.x)
    };
    let stored = vec![
        swept_section(0.0),
        off(0.3, 1.02),
        off(0.3, 0.98),
        swept_section(0.6),
    ];
    let chart = stored_chart(stored, 0.5);
    assert!(refine_in(&ctx, &ir, &pair, &chart, None).is_none());
    ctx.finish_session().expect("session");
}
