use super::{departure, refine, MAX_TRACE_POINTS};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};

const EPS_ON_SURFACE_MM: f64 = 1.0e-7;
const TARGET_MM: f64 = 5.0e-6;
const REACH_MM: f64 = 1.0;
const RADIUS_MM: f64 = 10.0;

fn plane(height: f64) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, height),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("plane"),
    )
}

fn cylinder() -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            RADIUS_MM,
        )
        .expect("cylinder"),
    )
}

/// A chart polygon of three quarters of the circle section. Interior
/// points lie `offset` outside the cylinder and above the plane, end
/// points `end_offset`.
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
fn end_points_keep_their_positions_and_state_their_distance() {
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let (plane, cylinder) = (plane(0.0), cylinder());
    let coarse = chart(8, 1.0e-3, 2.0e-3);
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
    let before = coarse.control_points();
    let after = traced.curve.control_points();
    assert_eq!(after.first(), before.first());
    assert_eq!(after.last(), before.last());
    let interior = &after[1..after.len() - 1];
    assert!(interior.len() > 100);
    assert!(interior
        .iter()
        .all(|point| point.get().z.abs() < EPS_ON_SURFACE_MM));
    // An end point 2e-3 above the plane and outside the cylinder.
    assert!(traced.departure >= 2.0e-3);
    assert!(traced.departure <= 3.0e-3);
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
    // The vertices arrive in the order opposite to the chart.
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
fn vertex_inside_the_chart_becomes_a_point_of_the_curve() {
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let (plane, cylinder) = (plane(0.0), cylinder());
    let coarse = chart(8, 0.0, 0.0);
    let angle = 0.75 * std::f64::consts::TAU * 2.4 / 8.0;
    let vertex = Point3::new(RADIUS_MM * angle.cos(), RADIUS_MM * angle.sin(), 0.0);
    let traced = refine(
        &ctx,
        [&plane, &cylinder],
        &coarse,
        Some([vertex, vertex]),
        TARGET_MM,
        REACH_MM,
    )
    .expect("evaluation")
    .expect("refined");
    assert!(traced
        .curve
        .control_points()
        .iter()
        .any(|point| point.get().distance(vertex) < EPS_ON_SURFACE_MM));
    assert!((traced.range[0]).abs() < EPS_ON_SURFACE_MM);
    assert!((traced.range[1] - 8.0).abs() < EPS_ON_SURFACE_MM);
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

#[test]
fn parallel_supports_do_not_trace() {
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let (lower, upper) = (plane(0.0), plane(1.0));
    let coarse = chart(8, 0.0, 0.0);
    assert!(
        refine(&ctx, [&lower, &upper], &coarse, None, TARGET_MM, REACH_MM)
            .expect("evaluation")
            .is_none()
    );
    ctx.finish_session().expect("session");
}

/// Two planes through the origin whose normals differ by `angle` radians, and
/// a straight chart of three segments `offset` from their intersection line.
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
        // The interior points reach both planes; the end points keep their
        // stated positions.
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
fn a_chart_reaches_supports_that_only_touch() {
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let roller = SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, RADIUS_MM),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            RADIUS_MM,
        )
        .expect("cylinder"),
    );
    let chart = line_chart(1.0e-4);
    let floor = plane(0.0);
    let traced = refine(&ctx, [&floor, &roller], &chart, None, TARGET_MM, REACH_MM)
        .expect("evaluation")
        .expect("refined");
    assert!(traced.departure < EPS_ON_SURFACE_MM);
    let lower = plane(-1.0e-3);
    assert!(
        refine(&ctx, [&lower, &roller], &chart, None, TARGET_MM, REACH_MM)
            .expect("evaluation")
            .is_none()
    );
    ctx.finish_session().expect("session");
}

#[test]
fn chart_already_at_the_point_limit_is_not_subdivided() {
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let (plane, cylinder) = (plane(0.0), cylinder());
    // The chord midpoints of this many segments lie about 1.7e-8 mm off the
    // supports, which the tight target rejects.
    let count = u32::try_from(MAX_TRACE_POINTS + 1_000).expect("count");
    let dense = chart(count, 0.0, 0.0);
    let target = 1.0e-9;
    let traced = refine(&ctx, [&plane, &cylinder], &dense, None, target, REACH_MM)
        .expect("evaluation")
        .expect("refined");
    assert_eq!(
        traced.curve.control_points().len(),
        dense.control_points().len()
    );
    assert!(traced.departure > target);
    ctx.finish_session().expect("session");
}

#[test]
fn refinement_stops_at_the_point_limit_and_states_the_departure() {
    let arena = DecodeArena::new();
    let ctx = context(&arena);
    let (plane, cylinder) = (plane(0.0), cylinder());
    let coarse = chart(8, 0.0, 0.0);
    // The target needs millions of points.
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
