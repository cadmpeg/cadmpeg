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

use crate::report::{FaceMeasures, MeasureReport};
use crate::select::Selection;
use crate::test_support::builders::{assert_measured, measure, Builder, Circle, Frame};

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
    let floor = builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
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

/// Runs `calls` canal computations of the fillet in [`floor_wall_fillet`]
/// through a fresh slice and through a reusing slice, under a sweep of pass
/// allowances, and checks that each gives the same value, work and
/// exhaustion. `reused` sets its flag when it computes afresh. Returns the
/// values under an allowance that pays every call.
fn assert_canal_reuse_replays(
    calls: usize,
    fresh: impl Fn(
        &crate::canonical::surface::Chart<'_>,
        &crate::context::Eval<'_, '_>,
        usize,
    ) -> String,
    reused: impl Fn(
        &crate::canonical::surface::Chart<'_>,
        &crate::context::Eval<'_, '_>,
        usize,
        &mut bool,
    ) -> String,
) -> Vec<String> {
    use crate::budget::PassAllowance;
    use crate::canonical::placement::Placement;
    use crate::canonical::Carrier;
    use crate::context::Eval;
    use crate::owners::Owners;

    let ir = floor_wall_fillet();
    let owners = Owners::new(&ir);
    let face = &ir.geometry.faces[0];
    let surface = owners.surface(face.surface.as_str()).unwrap();
    let carrier = Carrier::resolve_in(&owners, surface, Placement::identity()).unwrap();
    let chart = carrier.chart().unwrap();
    let ctx = crate::test_support::builders::service_context();
    let recorder = PassAllowance::new(1 << 30);
    let slice = recorder.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &owners.index,
        work: &slice,
    };
    let mut boundaries = vec![0];
    let mut values = Vec::new();
    for call in 0..calls {
        values.push(fresh(chart, &eval, call));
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
        let (fresh_pass, reused_pass) =
            (PassAllowance::new(allowance), PassAllowance::new(allowance));
        let (fresh_slice, reused_slice) = (fresh_pass.face_slice(), reused_pass.face_slice());
        let at = |work| Eval {
            ctx: &ctx,
            index: &owners.index,
            work,
        };
        for call in 0..calls {
            let expected = fresh(chart, &at(&fresh_slice), call);
            let mut ran = false;
            let got = reused(chart, &at(&reused_slice), call, &mut ran);
            reuses += usize::from(!ran);
            assert_eq!(expected, got, "{allowance}");
            assert_eq!(
                (
                    fresh_pass.used(),
                    fresh_slice.exhausted(),
                    fresh_pass.exhausted()
                ),
                (
                    reused_pass.used(),
                    reused_slice.exhausted(),
                    reused_pass.exhausted()
                ),
                "{allowance}"
            );
        }
    }
    assert!(reuses > 0);
    ctx.finish_session().expect("session stays unrefused");
    values
}

fn fillet_canal<'c, 'ir>(
    chart: &'c crate::canonical::surface::Chart<'ir>,
) -> &'c crate::canonical::surface::canal::CanalChart<'ir> {
    let crate::canonical::surface::Chart::Canal(canal) = chart else {
        panic!("a canal chart");
    };
    canal
}

#[test]
fn a_reused_canal_column_charges_and_refuses_as_computing_it_again() {
    let spine = [0.3, 0.3, 0.9, 0.3, 0.9, 1.2];
    assert_canal_reuse_replays(
        spine.len(),
        |chart, eval, call| {
            format!(
                "{:?}",
                fillet_canal(chart).computed_column(eval, spine[call])
            )
        },
        |chart, eval, call, ran| {
            let canal = fillet_canal(chart);
            let got = eval.work.canal_column(
                eval.ctx,
                (canal.blend, canal.placement),
                spine[call],
                || {
                    *ran = true;
                    canal.computed_column(eval, spine[call])
                },
            );
            format!("{got:?}")
        },
    );
}

#[test]
fn a_reused_canal_inversion_charges_and_refuses_as_computing_it_again() {
    use crate::budget::CanalLift;

    let points = [[0.4, 0.3], [1.0, 0.8], [0.4, 0.3], [1.0, 0.8]];
    let seeds = [None, Some([0.5, 0.5]), None, Some([0.5, 0.5])];
    let point = |chart: &crate::canonical::surface::Chart<'_>,
                 eval: &crate::context::Eval<'_, '_>,
                 call: usize| {
        let [t, s] = points[call];
        fillet_canal(chart)
            .partials(eval, t, s)
            .map(|partials| partials.point)
    };
    let values = assert_canal_reuse_replays(
        points.len(),
        |chart, eval, call| {
            let canal = fillet_canal(chart);
            let point = point(chart, eval, call);
            format!(
                "{:?}",
                point.and_then(|point| canal.computed_invert(
                    eval,
                    chart,
                    point,
                    seeds[call],
                    1.0e-6
                ))
            )
        },
        |chart, eval, call, ran| {
            let canal = fillet_canal(chart);
            let point = point(chart, eval, call);
            let got = point.and_then(|point| {
                eval.work.canal_lift(
                    eval.ctx,
                    (canal.blend, canal.placement),
                    CanalLift::new(point, seeds[call], 1.0e-6),
                    || {
                        *ran = true;
                        canal.computed_invert(eval, chart, point, seeds[call], 1.0e-6)
                    },
                )
            });
            format!("{got:?}")
        },
    );
    assert!(
        values.iter().all(|value| value.starts_with("Ok(Some(")),
        "{values:?}"
    );
}

/// The round of radius `BALL` on the convex edge where the rods of radius
/// `RADIUS` about `+z` and `+x` meet, over the spine quarter from the apex
/// `(0, RADIUS, 0)`, where the contact directions turn parallel, to the
/// section in the plane `y = 0`. The ball centres run on the ellipse
/// `ρ(cos θ, sin θ, cos θ)` with `ρ = RADIUS − BALL`, and the face spans
/// `θ ∈ [π/2, π]`, where the signed section angle has the opposite sign to
/// that at `θ = 0`.
fn crossed_rod_round() -> CadIr {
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
                Point3::new(0.0, 0.0, 0.0),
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
    let ir = crossed_rod_round();
    let report = measure(&ir, &faces());
    let face = only_face(&report);
    assert_eq!(*face.orientation().consistent(), Some(true));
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
