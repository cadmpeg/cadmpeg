// SPDX-License-Identifier: Apache-2.0
//! Faces on procedural carriers without a solved cache: revolutions and a
//! linear sweep evaluated by the IR, and a constant-radius rolling-ball
//! blend evaluated from its supports and spine, with closed-form areas.

use std::f64::consts::PI;

use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    AxisRevolutionSurfaceConstruction, LinearSweepSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{BodyKind, Sense};
use cadmpeg_ir::CadIr;

use crate::reason::UnavailableReason;
use crate::report::{FaceMeasures, MeasureReport};
use crate::select::Selection;
use crate::test_support::builders::{assert_measured, measure, Builder, Circle, Frame};
use crate::value::Quantity;

const RADIUS: f64 = 10.0;
const TOP_RADIUS: f64 = 4.0;
const HEIGHT: f64 = 30.0;
const BALL: f64 = 3.0;
const LENGTH: f64 = 20.0;

fn only_face(report: &MeasureReport) -> &FaceMeasures {
    let [face] = report.faces().as_slice() else {
        panic!("one face row");
    };
    face
}

fn faces() -> Selection {
    Selection {
        all_faces: true,
        ..Selection::default()
    }
}

fn add_curve(ir: &mut CadIr, name: &str, geometry: SolvedCurveGeometry) -> CurveId {
    let id = CurveId::mint(format!("test:model:curve#{name}")).unwrap();
    ir.geometry.curves.push(Curve {
        id: id.clone(),
        geometry: CurveGeometry::Solved(geometry),
        parameter_range: None,
        source_object: None,
    });
    id
}

/// Replace the geometry of `surface` by the procedural `definition`.
fn make_procedural(
    ir: &mut CadIr,
    surface: &SurfaceId,
    name: &str,
    definition: ProceduralSurfaceDefinition,
) {
    let construction =
        ProceduralSurfaceId::mint(format!("test:model:surface-construction#{name}")).unwrap();
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        definition,
        None,
    ));
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|item| item.id == *surface)
        .unwrap()
        .geometry = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
}

/// A seam-cut band about `+z` between the circle of radius `bottom` at
/// `z = 0` and the circle of radius `top` at `z = HEIGHT`, on a plane the
/// caller replaces.
fn seam_cut_band(bottom: f64, top: f64) -> (CadIr, SurfaceId) {
    let mut builder = Builder::new();
    let low = builder.vertex([bottom, 0.0, 0.0]);
    let high = builder.vertex([top, 0.0, HEIGHT]);
    let lower = builder.circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], bottom, &low);
    let upper = builder.circle(
        [0.0, 0.0, HEIGHT],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        top,
        &high,
    );
    let seam = builder.line(&low, &high);
    let surface = builder.plane([0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    builder.face(
        &surface,
        Sense::Forward,
        &[vec![
            (lower, Sense::Forward),
            (seam.clone(), Sense::Forward),
            (upper, Sense::Reversed),
            (seam, Sense::Reversed),
        ]],
        true,
    );
    (builder.finish(BodyKind::Sheet), surface)
}

fn revolved_line_band(top: f64) -> CadIr {
    let (mut ir, surface) = seam_cut_band(RADIUS, top);
    let slant = Vector3::new(top - RADIUS, 0.0, HEIGHT);
    let directrix = add_curve(
        &mut ir,
        "profile",
        SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(RADIUS, 0.0, 0.0), slant.unit().unwrap()).unwrap(),
        ),
    );
    make_procedural(
        &mut ir,
        &surface,
        "revolution",
        ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                directrix,
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ),
    );
    ir.finalize();
    ir
}

#[test]
fn a_revolution_of_a_parallel_line_measures_the_cylinder_side() {
    let ir = revolved_line_band(RADIUS);
    let report = measure(&ir, &faces());
    let expected = 2.0 * PI * RADIUS * HEIGHT;
    assert_measured(only_face(&report).measures().area(), expected, expected);
}

#[test]
fn a_revolution_of_a_slanted_line_measures_the_cone_frustum_side() {
    let ir = revolved_line_band(TOP_RADIUS);
    let report = measure(&ir, &faces());
    let slant = (RADIUS - TOP_RADIUS).hypot(HEIGHT);
    let expected = PI * (RADIUS + TOP_RADIUS) * slant;
    assert_measured(only_face(&report).measures().area(), expected, expected);
}

#[test]
fn a_linear_sweep_of_a_circle_measures_the_cylinder_side() {
    let (mut ir, surface) = seam_cut_band(RADIUS, RADIUS);
    let directrix = add_curve(
        &mut ir,
        "section",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                RADIUS,
            )
            .unwrap(),
        ),
    );
    make_procedural(
        &mut ir,
        &surface,
        "sweep",
        ProceduralSurfaceDefinition::LinearSweep(
            LinearSweepSurfaceConstruction::try_new(directrix, Vector3::new(0.0, 0.0, 1.0))
                .unwrap(),
        ),
    );
    ir.finalize();
    let report = measure(&ir, &faces());
    let expected = 2.0 * PI * RADIUS * HEIGHT;
    assert_measured(only_face(&report).measures().area(), expected, expected);
}

/// The fillet of radius `BALL` and length `LENGTH` along `+y` between the
/// planes `z = 0` and `x = 0`: rails on both planes and quarter arcs about
/// the spine `(BALL, y, BALL)` at its two ends.
fn plane_fillet() -> CadIr {
    fillet_on_floor(|builder| builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]))
}

/// [`plane_fillet`] with its floor the bilinear NURBS patch of `z = 0` over
/// `[−BALL, 3·BALL] × [−BALL, LENGTH + BALL]`, whose foot points start from
/// the patch's parameter grid.
fn nurbs_floor_fillet() -> CadIr {
    fillet_on_floor(|builder| {
        let knots = vec![0.0, 0.0, 1.0, 1.0];
        let row = |x: f64| vec![([x, -BALL, 0.0], 1.0), ([x, LENGTH + BALL, 0.0], 1.0)];
        builder.nurbs(
            (1, knots.clone()),
            (1, knots),
            &[row(-BALL), row(3.0 * BALL)],
        )
    })
}

/// The fillet of radius `BALL` along `+y` between the floor `floor` makes
/// on `z = 0` and the wall `x = 0`.
fn fillet_on_floor(floor: impl FnOnce(&mut Builder) -> SurfaceId) -> CadIr {
    let mut builder = Builder::new();
    let start_floor = builder.vertex([BALL, 0.0, 0.0]);
    let end_floor = builder.vertex([BALL, LENGTH, 0.0]);
    let end_wall = builder.vertex([0.0, LENGTH, BALL]);
    let start_wall = builder.vertex([0.0, 0.0, BALL]);
    let arc_at = |y: f64| Circle {
        frame: Frame {
            origin: [BALL, y, BALL],
            axis: [0.0, 1.0, 0.0],
            reference: [0.0, 0.0, -1.0],
        },
        radius: BALL,
    };
    let floor_rail = builder.line(&start_floor, &end_floor);
    let end_arc = builder.arc(arc_at(LENGTH), [0.0, PI / 2.0], &end_floor, &end_wall);
    let wall_rail = builder.line(&end_wall, &start_wall);
    let start_arc = builder.arc(arc_at(0.0), [0.0, PI / 2.0], &start_floor, &start_wall);
    let floor = floor(&mut builder);
    let wall = builder.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let surface = builder.plane([0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    builder.face(
        &surface,
        Sense::Forward,
        &[vec![
            (floor_rail, Sense::Forward),
            (end_arc, Sense::Forward),
            (wall_rail, Sense::Forward),
            (start_arc, Sense::Reversed),
        ]],
        true,
    );
    let mut ir = builder.finish(BodyKind::Sheet);
    let spine = add_curve(
        &mut ir,
        "spine",
        SolvedCurveGeometry::Nurbs(
            NurbsCurve::new(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                NurbsPoles3::from_lanes(
                    vec![
                        Point3::new(BALL, 0.0, BALL),
                        Point3::new(BALL, LENGTH, BALL),
                    ],
                    None,
                )
                .unwrap(),
                false,
            )
            .unwrap(),
        ),
    );
    let definition: ProceduralSurfaceDefinition =
        cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "kind": "blend",
            "supports": [
                {"surface": floor.as_str(), "reversed": false},
                {"surface": wall.as_str(), "reversed": false},
            ],
            "spine": spine.as_str(),
            "radius": {"kind": "constant", "signed_radius": BALL},
            "cross_section": "circular",
        }))
        .unwrap();
    make_procedural(&mut ir, &surface, "blend", definition);
    ir.finalize();
    ir
}

#[test]
fn a_rolling_ball_blend_between_perpendicular_planes_measures_a_quarter_cylinder() {
    let ir = plane_fillet();
    let report = measure(&ir, &faces());
    let measures = only_face(&report).measures();
    let expected = BALL * PI / 2.0 * LENGTH;
    assert_measured(measures.area(), expected, expected);
    let bbox = measures.bbox().measured().expect("bounded face").value();
    let lower = bbox
        .min
        .coordinates()
        .map(cadmpeg_ir::scalar::FiniteReal::get);
    let upper = bbox
        .max
        .coordinates()
        .map(cadmpeg_ir::scalar::FiniteReal::get);
    for axis in 0..3 {
        assert!(lower[axis] <= [0.0, 0.0, 0.0][axis]);
        assert!(upper[axis] >= [BALL, LENGTH, BALL][axis]);
    }
}

#[test]
fn a_rolling_ball_blend_on_a_nurbs_floor_measures_a_quarter_cylinder() {
    let ir = nurbs_floor_fillet();
    let report = measure(&ir, &faces());
    let expected = BALL * PI / 2.0 * LENGTH;
    assert_measured(only_face(&report).measures().area(), expected, expected);
}

/// The canal chart of the only face of `ir`.
fn only_canal<'ir>(
    owners: &crate::owners::Owners<'ir>,
) -> crate::canonical::surface::canal::CanalChart<'ir> {
    use crate::canonical::placement::Placement;
    use crate::canonical::surface::Chart;
    use crate::canonical::Carrier;

    let face = &owners.ir.geometry.faces[0];
    let surface = owners.surface(face.surface.as_str()).unwrap();
    let carrier = Carrier::resolve_in(owners, surface, Placement::identity()).unwrap();
    let Chart::Canal(canal) = carrier.chart().unwrap() else {
        panic!("a canal chart");
    };
    (**canal).clone()
}

#[test]
fn a_reused_foot_grid_charges_and_refuses_as_evaluating_it_again() {
    use crate::budget::PassAllowance;
    use crate::context::Eval;
    use crate::owners::Owners;

    let ir = nurbs_floor_fillet();
    let owners = Owners::new(&ir);
    let canal = only_canal(&owners);
    let ctx = crate::test_support::builders::service_context();
    let centres = [
        [0.5, 1.0, 4.0],
        [3.0, 7.0, 2.0],
        [-0.5, 12.0, 5.0],
        [2.0, 19.0, 1.0],
    ];
    let points = centres.map(|[x, y, z]| Point3::new(x, y, z));
    let recorder = PassAllowance::new(1 << 30);
    let slice = recorder.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &owners.index,
        work: &slice,
    };
    let mut boundaries = vec![0];
    for point in points {
        canal.evaluated_grid_start(&eval, 0, point).unwrap();
        boundaries.push(recorder.used());
    }
    let total = recorder.used();
    let stride = (total / 256).max(1);
    let mut allowances: Vec<usize> = (0..=total + 1).step_by(stride).collect();
    for boundary in boundaries {
        allowances.extend(boundary.saturating_sub(1)..=boundary + 1);
    }
    for allowance in allowances {
        let (fresh, reused) = (PassAllowance::new(allowance), PassAllowance::new(allowance));
        let (fresh_slice, reused_slice) = (fresh.face_slice(), reused.face_slice());
        let at = |work| Eval {
            ctx: &ctx,
            index: &owners.index,
            work,
        };
        for point in points {
            let expected = canal.evaluated_grid_start(&at(&fresh_slice), 0, point);
            let got = canal.kept_grid_start(&at(&reused_slice), 0, point);
            assert_eq!(format!("{expected:?}"), format!("{got:?}"), "{allowance}");
            assert_eq!(
                (fresh.used(), fresh_slice.exhausted(), fresh.exhausted()),
                (reused.used(), reused_slice.exhausted(), reused.exhausted()),
                "{allowance}"
            );
        }
    }
    let key = (canal.blend, canal.placement);
    let (fresh, kept) = (recorder.face_slice(), recorder.face_slice());
    let at = |work| Eval {
        ctx: &ctx,
        index: &owners.index,
        work,
    };
    canal
        .evaluated_grid_start(&at(&fresh), 0, points[0])
        .unwrap();
    canal.kept_grid_start(&at(&kept), 0, points[0]).unwrap();
    assert!(fresh.known_foot_grid(&ctx, key, 0).is_none());
    assert!(kept.known_foot_grid(&ctx, key, 0).is_some());
    ctx.finish_session().expect("session stays unrefused");
}

/// A loop of four segments that cross a canal's parameters slantwise.
fn canal_quadrilateral<'ir>() -> crate::boundary::ResolvedLoop<'ir> {
    use crate::boundary::piece::Piece;
    use crate::boundary::{LoopKind, ResolvedLoop};

    let corners = [[0.05, 0.1], [0.9, 0.02], [0.75, 0.95], [0.2, 0.7]];
    ResolvedLoop {
        kind: LoopKind::Ring,
        pieces: (0..4)
            .map(|i| {
                Piece::segment(
                    corners[i],
                    corners[(i + 1) % 4],
                    Point3::new(0.0, 0.0, 0.0),
                    false,
                )
            })
            .collect(),
        net_shift: [0, 0],
        max_gap: 0.0,
        off_surface: 0.0,
        deviations: Vec::new(),
        directed: true,
        pcurve_order: Vec::new(),
    }
}

/// [`nurbs_floor_fillet`] with a rational cubic spine and a degree-20
/// rational curve on the fillet with oscillating `y` as its last curve.
fn fillet_with_wavy_curve() -> CadIr {
    let mut ir = nurbs_floor_fillet();
    let spine = ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id.as_str().contains("spine"))
        .unwrap();
    spine.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            NurbsPoles3::from_lanes(
                vec![
                    Point3::new(BALL, 0.0, BALL),
                    Point3::new(BALL, LENGTH / 3.0, BALL),
                    Point3::new(BALL, 2.0 * LENGTH / 3.0, BALL),
                    Point3::new(BALL, LENGTH, BALL),
                ],
                Some(vec![1.0, 8.0, 1.0, 1.0]),
            )
            .unwrap(),
            false,
        )
        .unwrap(),
    ));
    let half_pi = PI / 2.0;
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let mut hom = vec![[BALL, 0.0, 1.0], [0.0, 0.0, w], [0.0, BALL, 1.0]];
    for deg in 2..20 {
        let next_deg = f64::from(deg + 1);
        let mut next = Vec::with_capacity(hom.len() + 1);
        next.push(hom[0]);
        for i in 1..hom.len() {
            let alpha = f64::from(u32::try_from(i).unwrap()) / next_deg;
            next.push([
                alpha * hom[i - 1][0] + (1.0 - alpha) * hom[i][0],
                alpha * hom[i - 1][1] + (1.0 - alpha) * hom[i][1],
                alpha * hom[i - 1][2] + (1.0 - alpha) * hom[i][2],
            ]);
        }
        next.push(*hom.last().unwrap());
        hom = next;
    }
    let ys: Vec<f64> = (0..hom.len())
        .map(|i| if (i / 3) % 2 == 0 { 2.0 } else { 18.0 })
        .collect();
    let poles: Vec<Point3> = hom
        .iter()
        .zip(ys)
        .map(|([wx, wz, weight], y)| Point3::new(wx / weight, y, wz / weight))
        .collect();
    let weights: Vec<f64> = hom.iter().map(|[_, _, weight]| *weight).collect();
    let mut knots = vec![0.0; hom.len()];
    knots.extend(std::iter::repeat_n(half_pi, hom.len()));
    let wavy = SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(
            20,
            knots,
            NurbsPoles3::from_lanes(poles, Some(weights)).unwrap(),
            false,
        )
        .unwrap(),
    );
    add_curve(&mut ir, "wavy", wavy);
    ir
}

/// The last curve of `owners`' document inverted onto `chart` over
/// `[0, π/2]`, as a loop.
fn last_curve_loop<'ir>(
    owners: &crate::owners::Owners<'ir>,
    chart: &crate::canonical::surface::Chart<'ir>,
) -> crate::boundary::ResolvedLoop<'ir> {
    use std::sync::Arc;

    use crate::boundary::piece::{CoedgeUse, Piece};
    use crate::boundary::{LoopKind, ResolvedLoop};
    use crate::budget::PassAllowance;
    use crate::canonical::curve::CurveChart;
    use crate::canonical::placement::Placement;
    use crate::context::Eval;
    use crate::report::UvSource;

    let ir = owners.ir;
    let curve = ir.geometry.curves.last().unwrap();
    let curve = Arc::new(CurveChart::new(curve, Placement::identity()).unwrap());
    let ctx = crate::test_support::builders::service_context();
    let pass = PassAllowance::new(1 << 30);
    let slice = pass.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &owners.index,
        work: &slice,
    };
    let use_ = CoedgeUse {
        coedge: &ir.geometry.coedges[0],
        uv_source: UvSource::InvertedEdgeCurve,
        alpha: crate::tolerance::allowance(ir.tolerances.linear.get(), []),
    };
    ResolvedLoop {
        kind: LoopKind::Ring,
        pieces: Piece::inverted(&eval, chart, &curve, [0.0, PI / 2.0], use_).unwrap(),
        net_shift: [0, 0],
        max_gap: 0.0,
        off_surface: 0.0,
        deviations: Vec::new(),
        directed: true,
        pcurve_order: Vec::new(),
    }
}

/// Assert that the loop integral over `boundary()` on `chart`, to the
/// target of `scale`, reads, charges, refuses and keeps the same with
/// nodes evaluated ahead as in order: at every allowance where `scale` is
/// `converging`, and where it is `failing`, at which the integral fails
/// after nodes evaluated ahead.
fn assert_ahead_matches_in_order<'ir>(
    owners: &crate::owners::Owners<'ir>,
    chart: &crate::canonical::surface::Chart<'ir>,
    boundary: &dyn Fn() -> crate::boundary::ResolvedLoop<'ir>,
    [converging, failing]: [f64; 2],
) {
    use crate::ahead::tally::Tally;
    use crate::ahead::Schedule;
    use crate::area::loop_integral;
    use crate::budget::PassAllowance;
    use crate::context::Eval;
    use crate::test_support::ahead::{scheduled, AHEAD, IN_ORDER, ONE_THREAD};

    let integrate = |scale: f64, allowance: usize, schedule: Schedule| {
        let boundary = boundary();
        let ctx = crate::test_support::builders::service_context();
        let pass = PassAllowance::new(allowance);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        let (area, tally) = scheduled(schedule, || {
            loop_integral(&eval, chart, &boundary, 0.0, scale)
        });
        let outcome = (
            format!("{area:?}"),
            pass.used(),
            slice.exhausted(),
            pass.exhausted(),
        );
        (outcome, tally)
    };
    let (in_order, tally) = integrate(converging, usize::MAX, IN_ORDER);
    assert_eq!(tally, Tally::default());
    assert!(in_order.0.starts_with("Ok"), "{in_order:?}");
    let (one_thread, tally) = integrate(converging, usize::MAX, ONE_THREAD);
    assert_eq!(one_thread, in_order);
    assert_eq!(tally, Tally::default());
    let (ahead, tally) = integrate(converging, usize::MAX, AHEAD);
    assert_eq!(ahead, in_order);
    assert!(tally.batches > 1 && tally.committed > 0, "{tally:?}");
    let full = in_order.1;
    let mut exhausted = 0;
    for allowance in (0..full)
        .step_by((full / 48).max(1))
        .chain([full - 1, full])
    {
        let (expected, _) = integrate(converging, allowance, IN_ORDER);
        let (got, _) = integrate(converging, allowance, AHEAD);
        assert_eq!(got, expected, "{allowance}");
        exhausted += usize::from(expected.2);
    }
    assert!(exhausted > 0);
    for allowance in [usize::MAX, 1 << 24, (1 << 24) + 1] {
        let (expected, _) = integrate(failing, allowance, IN_ORDER);
        let (got, tally) = integrate(failing, allowance, AHEAD);
        assert_eq!(got, expected, "{allowance}");
        assert!(expected.0.starts_with("Err"), "{expected:?}");
        assert!(tally.committed > 0, "{tally:?}");
    }
}

#[test]
fn a_canal_loop_integral_evaluated_ahead_charges_refuses_and_keeps_as_in_order() {
    use std::sync::Arc;

    use crate::canonical::surface::Chart;
    use crate::owners::Owners;

    let ir = fillet_with_wavy_curve();
    let owners = Owners::new(&ir);
    let chart = Chart::Canal(Arc::new(only_canal(&owners)));
    assert_ahead_matches_in_order(&owners, &chart, &canal_quadrilateral, [1.0, 1.0e-4]);
    assert_ahead_matches_in_order(
        &owners,
        &chart,
        &|| last_curve_loop(&owners, &chart),
        [1.0, 1.0e-3],
    );
}

#[test]
fn a_point_the_nearest_spine_start_inverts_takes_less_work_than_the_spine_grid() {
    use crate::budget::PassAllowance;
    use crate::canonical::placement::Placement;
    use crate::canonical::surface::Chart;
    use crate::canonical::Carrier;
    use crate::context::Eval;
    use crate::owners::Owners;

    let ir = nurbs_floor_fillet();
    let owners = Owners::new(&ir);
    let face = &ir.geometry.faces[0];
    let surface = owners.surface(face.surface.as_str()).unwrap();
    let carrier = Carrier::resolve_in(&owners, surface, Placement::identity()).unwrap();
    let chart = carrier.chart().unwrap();
    let Chart::Canal(canal) = &chart else {
        panic!("a canal chart");
    };
    let ctx = crate::test_support::builders::service_context();
    let run = |allowance: usize, measure: &dyn Fn(&Eval<'_, '_>)| {
        let pass = PassAllowance::new(allowance);
        let slice = pass.face_slice();
        measure(&Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        });
        (pass.used(), slice.exhausted())
    };
    for (t, s) in [(0.25, 0.3), (0.6, 0.8)] {
        let point = std::cell::Cell::new(Point3::new(0.0, 0.0, 0.0));
        run(1 << 30, &|eval| {
            point.set(chart.partials(eval, t, s).unwrap().point);
        });
        let inverted = std::cell::Cell::new(None);
        let invert = |eval: &Eval<'_, '_>| {
            inverted.set(
                canal
                    .invert(eval, chart, point.get(), None, 1.0e-6)
                    .unwrap(),
            );
        };
        let (used, _) = run(1 << 30, &invert);
        let uv = inverted.get().expect("an inverted point");
        assert!(
            (uv[0] - t).abs() < 1.0e-9 && (uv[1] - s).abs() < 1.0e-9,
            "{uv:?}"
        );
        let (grid, _) = run(1 << 30, &|eval| canal.spine_grid_frames(eval).unwrap());
        assert!(used < grid, "{used} {grid}");
    }
    ctx.finish_session().expect("session stays unrefused");
}

/// The fillet of radius `BALL` between the floor `z = 0` and the inside of
/// the cylinder of radius `RADIUS` about `+z`, over the quarter turn from
/// `+x` to `+y`: the ball centre runs on the circle of radius
/// `RADIUS − BALL` at height `BALL`.
fn floor_wall_fillet() -> CadIr {
    let centre_radius = RADIUS - BALL;
    let mut builder = Builder::new();
    let floor_start = builder.vertex([centre_radius, 0.0, 0.0]);
    let floor_end = builder.vertex([0.0, centre_radius, 0.0]);
    let wall_end = builder.vertex([0.0, RADIUS, BALL]);
    let wall_start = builder.vertex([RADIUS, 0.0, BALL]);
    let floor_rail = builder.arc(
        Circle {
            frame: Frame::z_up([0.0; 3]),
            radius: centre_radius,
        },
        [0.0, PI / 2.0],
        &floor_start,
        &floor_end,
    );
    let wall_rail = builder.arc(
        Circle {
            frame: Frame::z_up([0.0, 0.0, BALL]),
            radius: RADIUS,
        },
        [0.0, PI / 2.0],
        &wall_start,
        &wall_end,
    );
    let start_cap = builder.arc(
        Circle {
            frame: Frame {
                origin: [centre_radius, 0.0, BALL],
                axis: [0.0, -1.0, 0.0],
                reference: [0.0, 0.0, -1.0],
            },
            radius: BALL,
        },
        [0.0, PI / 2.0],
        &floor_start,
        &wall_start,
    );
    let end_cap = builder.arc(
        Circle {
            frame: Frame {
                origin: [0.0, centre_radius, BALL],
                axis: [1.0, 0.0, 0.0],
                reference: [0.0, 0.0, -1.0],
            },
            radius: BALL,
        },
        [0.0, PI / 2.0],
        &floor_end,
        &wall_end,
    );
    let floor = builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let wall = builder.cylinder(Frame::z_up([0.0; 3]), RADIUS);
    let surface = builder.plane([0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    builder.face(
        &surface,
        Sense::Forward,
        &[vec![
            (floor_rail, Sense::Forward),
            (end_cap, Sense::Forward),
            (wall_rail, Sense::Reversed),
            (start_cap, Sense::Reversed),
        ]],
        true,
    );
    let mut ir = builder.finish(BodyKind::Sheet);
    let spine = add_curve(
        &mut ir,
        "centre-circle",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, BALL),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                centre_radius,
            )
            .unwrap(),
        ),
    );
    let definition: ProceduralSurfaceDefinition =
        cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "kind": "blend",
            "supports": [
                {"surface": floor.as_str(), "reversed": false},
                {"surface": wall.as_str(), "reversed": true},
            ],
            "spine": spine.as_str(),
            "radius": {"kind": "constant", "signed_radius": BALL},
            "cross_section": "circular",
        }))
        .unwrap();
    make_procedural(&mut ir, &surface, "corner-blend", definition);
    ir.finalize();
    ir
}

#[test]
fn a_rolling_ball_blend_along_a_circular_spine_measures_a_torus_quarter_tube() {
    let ir = floor_wall_fillet();
    let report = measure(&ir, &faces());
    let measures = only_face(&report).measures();
    let expected = PI / 2.0 * BALL * ((RADIUS - BALL) * PI / 2.0 + BALL);
    assert_measured(measures.area(), expected, expected);
}

#[test]
fn a_reused_canal_column_charges_and_refuses_as_computing_it_again() {
    use crate::budget::PassAllowance;
    use crate::canonical::placement::Placement;
    use crate::canonical::surface::Chart;
    use crate::canonical::Carrier;
    use crate::context::Eval;
    use crate::owners::Owners;

    let ir = floor_wall_fillet();
    let owners = Owners::new(&ir);
    let face = &ir.geometry.faces[0];
    let surface = owners.surface(face.surface.as_str()).unwrap();
    let carrier = Carrier::resolve_in(&owners, surface, Placement::identity()).unwrap();
    let Chart::Canal(canal) = carrier.chart().unwrap() else {
        panic!("a canal chart");
    };
    let ctx = crate::test_support::builders::service_context();
    let spine = [0.3, 0.3, 0.9, 0.3, 0.9, 1.2];
    let recorder = PassAllowance::new(1 << 30);
    let slice = recorder.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &owners.index,
        work: &slice,
    };
    let mut boundaries = vec![0];
    for t in spine {
        canal.computed_column(&eval, t).unwrap();
        boundaries.push(recorder.used());
    }
    let total = recorder.used();
    let stride = (total / 512).max(1);
    let mut allowances: Vec<usize> = (0..=total + 1).step_by(stride).collect();
    for boundary in boundaries {
        allowances.extend(boundary.saturating_sub(1)..=boundary + 1);
    }
    let mut reuses = 0;
    for allowance in allowances {
        let (fresh, reused) = (PassAllowance::new(allowance), PassAllowance::new(allowance));
        let (fresh_slice, reused_slice) = (fresh.face_slice(), reused.face_slice());
        let at = |work| Eval {
            ctx: &ctx,
            index: &owners.index,
            work,
        };
        for t in spine {
            let expected = canal.computed_column(&at(&fresh_slice), t);
            let got = match reused_slice.known_canal_column(&ctx, (canal.blend, canal.placement), t)
            {
                Some(column) => {
                    reuses += 1;
                    Ok(column)
                }
                None => canal.column(&at(&reused_slice), t),
            };
            assert_eq!(format!("{expected:?}"), format!("{got:?}"), "{allowance}");
            assert_eq!(
                (fresh.used(), fresh_slice.exhausted(), fresh.exhausted()),
                (reused.used(), reused_slice.exhausted(), reused.exhausted()),
                "{allowance}"
            );
        }
    }
    assert!(reuses > 0);
    ctx.finish_session().expect("session stays unrefused");
}

#[test]
fn a_rejected_canal_point_computes_no_column() {
    use crate::budget::PassAllowance;
    use crate::canonical::placement::Placement;
    use crate::canonical::surface::Chart;
    use crate::canonical::Carrier;
    use crate::context::Eval;
    use crate::owners::Owners;

    let ir = floor_wall_fillet();
    let owners = Owners::new(&ir);
    let face = &ir.geometry.faces[0];
    let surface = owners.surface(face.surface.as_str()).unwrap();
    let carrier = Carrier::resolve_in(&owners, surface, Placement::identity()).unwrap();
    let chart = carrier.chart().unwrap();
    let Chart::Canal(canal) = chart else {
        panic!("a canal chart");
    };
    let key = (canal.blend, canal.placement);
    let ctx = crate::test_support::builders::service_context();
    for (t, s) in [(0.3, 0.2), (0.9, 0.7)] {
        let [whole, kept, rejected] = [(); 3].map(|()| PassAllowance::new(1 << 30));
        let slices = [&whole, &kept, &rejected].map(PassAllowance::face_slice);
        let at = |index: usize| Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slices[index],
        };
        let expected = chart.partials(&at(0), t, s).unwrap();
        let got = chart.partials_unless(&at(1), t, s, |_| false).unwrap();
        assert_eq!(format!("{:?}", Some(expected)), format!("{got:?}"));
        assert_eq!(whole.used(), kept.used());
        let mut shown = None;
        let none = chart
            .partials_unless(&at(2), t, s, |point| {
                shown = Some(point);
                true
            })
            .unwrap();
        assert!(none.is_none());
        assert_eq!(shown, Some(expected.point));
        assert!(slices[1].known_canal_column(&ctx, key, t).is_some());
        assert!(slices[2].known_canal_column(&ctx, key, t).is_none());
    }
    ctx.finish_session().expect("session stays unrefused");
}

/// The round of radius `BALL` on the convex edge where the rods of radius
/// `RADIUS` about `+z` and `+x` meet, over the spine quarter from the apex
/// `(0, RADIUS, 0)`, where the contact directions turn parallel, to the
/// section in the plane `y = 0`. The ball centres run on the ellipse
/// `ρ(cos θ, sin θ, cos θ)` with `ρ = RADIUS − BALL`, and the face spans
/// `θ ∈ [π/2, π]`, where the signed section angle has the opposite sign to
/// that at `θ = 0`.
/// The round between crossed rods, with its spine moved by `spine_offset`
/// along the normal of the centre ellipse.
fn crossed_rod_round(spine_offset: f64) -> CadIr {
    let rho = RADIUS - BALL;
    let rail_radius = RADIUS.hypot(rho);
    let mut builder = Builder::new();
    let apex = builder.vertex([0.0, RADIUS, 0.0]);
    let on_z_rod = builder.vertex([-RADIUS, 0.0, -rho]);
    let on_x_rod = builder.vertex([-rho, 0.0, -RADIUS]);
    let quarter = [PI / 2.0, PI];
    let z_rod_rail = builder.ellipse_arc(
        Frame {
            origin: [0.0; 3],
            axis: [-rho / rail_radius, 0.0, RADIUS / rail_radius],
            reference: [RADIUS / rail_radius, 0.0, rho / rail_radius],
        },
        [rail_radius, RADIUS],
        quarter,
        &apex,
        &on_z_rod,
    );
    let x_rod_rail = builder.ellipse_arc(
        Frame {
            origin: [0.0; 3],
            axis: [-RADIUS / rail_radius, 0.0, rho / rail_radius],
            reference: [rho / rail_radius, 0.0, RADIUS / rail_radius],
        },
        [rail_radius, RADIUS],
        quarter,
        &apex,
        &on_x_rod,
    );
    let section = builder.arc(
        Circle {
            frame: Frame {
                origin: [-rho, 0.0, -rho],
                axis: [0.0, -1.0, 0.0],
                reference: [-1.0, 0.0, 0.0],
            },
            radius: BALL,
        },
        [0.0, PI / 2.0],
        &on_z_rod,
        &on_x_rod,
    );
    let z_rod = builder.cylinder(Frame::z_up([0.0; 3]), RADIUS);
    let x_rod = builder.cylinder(
        Frame {
            origin: [0.0; 3],
            axis: [1.0, 0.0, 0.0],
            reference: [0.0, 1.0, 0.0],
        },
        RADIUS,
    );
    let surface = builder.plane([0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    builder.face(
        &surface,
        Sense::Forward,
        &[vec![
            (x_rod_rail, Sense::Forward),
            (section, Sense::Reversed),
            (z_rod_rail, Sense::Reversed),
        ]],
        true,
    );
    let mut ir = builder.finish(BodyKind::Sheet);
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let spine = add_curve(
        &mut ir,
        "centre-ellipse",
        SolvedCurveGeometry::Ellipse(
            cadmpeg_ir::geometry::analytic::EllipseCurve::try_new(
                Point3::new(-half * spine_offset, 0.0, half * spine_offset),
                Vector3::new(-half, 0.0, half),
                Vector3::new(half, 0.0, half),
                rho * std::f64::consts::SQRT_2,
                rho,
            )
            .unwrap(),
        ),
    );
    let definition: ProceduralSurfaceDefinition =
        cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "kind": "blend",
            "supports": [
                {"surface": z_rod.as_str(), "reversed": true},
                {"surface": x_rod.as_str(), "reversed": true},
            ],
            "spine": spine.as_str(),
            "radius": {"kind": "constant", "signed_radius": -BALL},
            "cross_section": "circular",
        }))
        .unwrap();
    make_procedural(&mut ir, &surface, "rod-round", definition);
    ir.finalize();
    ir
}

#[test]
fn a_round_whose_section_angle_changes_sign_along_its_spine_takes_the_sense_of_its_own_span() {
    let ir = crossed_rod_round(0.0);
    let report = measure(&ir, &faces());
    let face = only_face(&report);
    assert_eq!(*face.orientation().consistent(), Some(true));
}

/// The integral of `|B_t × B_s|` of the closed-form chart of the round between
/// crossed rods, to 30 digits.
const CROSSED_ROD_AREA: f64 = 50.458_607_706_934_24;

#[test]
fn the_area_of_a_round_between_crossed_rods_is_its_closed_form_quadrature() {
    let ir = crossed_rod_round(0.0);
    let report = measure(&ir, &faces());
    assert_measured(
        only_face(&report).measures().area(),
        CROSSED_ROD_AREA,
        CROSSED_ROD_AREA,
    );
}

#[test]
fn a_round_whose_spine_lies_off_its_ball_centres_where_its_contacts_turn_parallel_measures_its_closed_form_area(
) {
    // The ball centres, and so the surface and the edges, do not depend on
    // the spine. Toward the apex the contact directions turn parallel while
    // the spine point stays off the ball centre.
    let ir = crossed_rod_round(1.0e-3);
    let report = measure(&ir, &faces());
    assert_measured(
        only_face(&report).measures().area(),
        CROSSED_ROD_AREA,
        CROSSED_ROD_AREA,
    );
}

pub(crate) fn ruled_cube() -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    for (index, surface) in ir.geometry.surfaces.iter_mut().enumerate() {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
            panic!("plane")
        };
        let origin = plane.origin().get();
        let u = *plane.frame().reference().as_raw();
        let v = plane.frame().axis().as_raw().cross(u);
        let curves = [-10.0, 10.0].map(|side| {
            let id = CurveId::mint(format!("test:model:curve#rail-{index}-{side}")).unwrap();
            let poles = [-10.0, 10.0].map(|along| origin.translated(u, along).translated(v, side));
            ir.geometry.curves.push(Curve {
                id: id.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                    NurbsCurve::new(
                        1,
                        vec![-10.0, -10.0, 10.0, 10.0],
                        NurbsPoles3::from_lanes(poles.to_vec(), None).unwrap(),
                        false,
                    )
                    .unwrap(),
                )),
                parameter_range: None,
                source_object: None,
            });
            id
        });
        let construction =
            ProceduralSurfaceId::mint(format!("test:model:construction#ruled-{index}")).unwrap();
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction.clone(),
            ProceduralSurfaceDefinition::Ruled {
                first: curves[0].clone(),
                second: curves[1].clone(),
                cache: None,
            },
            None,
        ));
        surface.geometry = SurfaceGeometry::Procedural {
            construction,
            cache: None,
        };
    }
    for face in &mut ir.geometry.faces {
        let outer = face.loops.stated().next().unwrap().clone();
        face.loops = cadmpeg_ir::topology::FaceLoops::classified(outer, Vec::new());
    }
    ir.finalize();
    ir
}

#[test]
fn cacheless_ruled_cube_has_area_and_volume() {
    let ir = ruled_cube();
    let report = measure(&ir, &Selection::default());
    let body = &report.bodies()[0];
    assert_measured(body.area().as_ref().unwrap(), 600.0, 600.0);
    assert_measured(body.volume().as_ref().unwrap(), 1000.0, 1000.0);
}

#[test]
fn a_missing_ruled_directrix_keeps_the_member_unavailable() {
    let mut ir = ruled_cube();
    ir.geometry
        .curves
        .retain(|curve| !curve.id.as_str().contains("rail-0-"));
    ir.finalize();
    let report = measure(
        &ir,
        &Selection {
            all_faces: true,
            ..Selection::default()
        },
    );
    assert!(report.faces().iter().any(|face| matches!(face.measures().area(), crate::value::Quantity::Unavailable(value) if value.reason() == crate::reason::UnavailableReason::CarrierProceduralUnevaluated)));
}

/// The canal chart of the one face of `ir`.
fn with_canal(
    ir: &CadIr,
    check: impl FnOnce(&crate::canonical::surface::canal::CanalChart<'_>, &crate::context::Eval<'_, '_>),
) {
    use crate::budget::PassAllowance;
    use crate::canonical::placement::Placement;
    use crate::canonical::surface::Chart;
    use crate::canonical::Carrier;
    use crate::context::Eval;
    use crate::owners::Owners;

    let owners = Owners::new(ir);
    let face = &ir.geometry.faces[0];
    let surface = owners.surface(face.surface.as_str()).unwrap();
    let carrier = Carrier::resolve_in(&owners, surface, Placement::identity()).unwrap();
    let Chart::Canal(canal) = carrier.chart().unwrap() else {
        panic!("a canal chart");
    };
    let ctx = crate::test_support::builders::service_context();
    let pass = PassAllowance::new(1 << 30);
    let slice = pass.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &owners.index,
        work: &slice,
    };
    check(canal, &eval);
    ctx.finish_session().expect("session stays unrefused");
}

/// The largest relative gap between the spine partial `B_t` and the
/// central difference of the chart point with step `h`, over `(t, s)`.
fn spine_partial_gap(ir: &CadIr, spine: &[f64], h: f64) -> f64 {
    let mut worst = 0.0_f64;
    with_canal(ir, |canal, eval| {
        for &t in spine {
            for s in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let exact = canal.partials(eval, t, s).unwrap().du;
                let ahead = canal.partials(eval, t + h, s).unwrap().point;
                let behind = canal.partials(eval, t - h, s).unwrap().point;
                let difference = ahead.vector_from(behind).scale(0.5 / h);
                let gap = (exact - difference).norm() / exact.norm();
                worst = worst.max(gap);
            }
        }
    });
    worst
}

#[test]
fn the_spine_partial_of_a_canal_is_the_derivative_of_its_point() {
    // A central difference with step `h` is within `h²·|B_ttt|/6` of the
    // derivative; the points it differences are exact to the centre
    // resolution.
    let quarter = std::f64::consts::FRAC_PI_2;
    for (ir, spine, h) in [
        (plane_fillet(), vec![0.1, 0.5, 0.9], 1.0e-4),
        (floor_wall_fillet(), vec![0.2, 0.7, 1.3], 1.0e-4),
        (
            crossed_rod_round(0.0),
            vec![quarter + 0.3, quarter + 0.9, quarter + 1.4],
            1.0e-4,
        ),
    ] {
        let gap = spine_partial_gap(&ir, &spine, h);
        assert!(gap < 1.0e-7, "{gap}");
    }
}

#[test]
fn the_spine_partial_of_a_fillet_between_planes_is_the_spine_speed() {
    with_canal(&plane_fillet(), |canal, eval| {
        for t in [0.0, 0.3, 1.0] {
            for s in [0.0, 0.4, 1.0] {
                let du = canal.partials(eval, t, s).unwrap().du;
                assert!(
                    (du - Vector3::new(0.0, LENGTH, 0.0)).norm() <= 1.0e-12 * LENGTH,
                    "{du:?}"
                );
            }
        }
    });
}

#[test]
fn a_round_whose_section_degenerates_on_its_boundary_reports_no_section_range() {
    let ir = crossed_rod_round(0.0);
    let report = measure(&ir, &faces());
    let measures = only_face(&report).measures();
    let Some(Quantity::Unavailable(range)) = measures.v_range() else {
        panic!("the section parameter is not determined where the section degenerates");
    };
    assert_eq!(range.reason(), UnavailableReason::EvaluationNoValue);
}
