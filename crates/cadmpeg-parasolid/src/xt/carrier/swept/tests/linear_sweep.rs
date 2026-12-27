// SPDX-License-Identifier: Apache-2.0

use super::super::{scale_is_section_radius, swept_surface_parameters_with_index_and_budget};
use crate::test_support::inversion::invert_surface_point;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::surface_payloads::{
    LinearSweepSurfaceConstruction, OffsetSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    procedural_surfaces::ProceduralSurfaceDefinition, Curve, CurveGeometry, ProceduralSurface,
    SolvedCurveGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

const FIT_TOLERANCE: f64 = 1.0e-7;

const OFFSET_DISTANCE: f64 = 0.9;

fn push_surface(ir: &mut CadIr, name: &str, definition: ProceduralSurfaceDefinition) -> SurfaceId {
    let id = SurfaceId::mint(format!("test:nx:surface#{name}")).expect("identity grammar");
    let construction =
        ProceduralSurfaceId::mint(format!("test:nx:procedural#{name}")).expect("identity grammar");
    ir.geometry.surfaces.push(Surface {
        id: id.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
        source_object: None,
    });
    ir.geometry
        .procedural_surfaces
        .push(ProceduralSurface::new(construction, definition, None));
    id
}

fn sweep_model(directrix: SolvedCurveGeometry) -> (CadIr, SurfaceId, SurfaceId) {
    let curve = CurveId::mint("test:nx:curve#directrix").expect("identity grammar");
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Solved(directrix),
        parameter_range: None,
        source_object: None,
    });
    let sweep = push_surface(
        &mut ir,
        "sweep",
        ProceduralSurfaceDefinition::LinearSweep(
            LinearSweepSurfaceConstruction::try_new(curve, Vector3::new(0.2, 0.0, 1.0))
                .expect("an admitted direction"),
        ),
    );
    let offset = push_surface(
        &mut ir,
        "sweep-offset",
        ProceduralSurfaceDefinition::Offset(
            OffsetSurfaceConstruction::neutral(
                sweep.clone(),
                cadmpeg_ir::scalar::FiniteReal::new(OFFSET_DISTANCE).unwrap(),
            )
            .with_linear_support_extension(true),
        ),
    );
    (ir, sweep, offset)
}

fn ellipse() -> SolvedCurveGeometry {
    cadmpeg_test_support::model::xy_ellipse(Point3::new(1.0, 0.5, 0.0), 0.5, 0.3)
}

fn cubic() -> SolvedCurveGeometry {
    SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.5, 0.0),
                Point3::new(2.0, -0.3, 0.0),
                Point3::new(3.0, 0.4, 0.0),
                Point3::new(4.0, 0.0, 0.0),
            ],
            None,
            false,
        )
        .expect("valid directrix"),
    )
}

fn invert(ir: &CadIr, surface: &SurfaceId, uv: Point2, seed: Option<Point2>) -> Option<Point2> {
    invert_surface_point(
        ir,
        surface,
        uv,
        seed,
        FIT_TOLERANCE,
        swept_surface_parameters_with_index_and_budget,
    )
}

fn assert_parameters(found: Point2, expected: Point2) {
    assert!((found.u - expected.u).abs() <= 1.0e-6, "{found:?}");
    assert!((found.v - expected.v).abs() <= 1.0e-6, "{found:?}");
}

#[test]
fn an_unseeded_point_on_an_ellipse_sweep_inverts_to_its_angle_and_sweep_distance() {
    let (ir, sweep, _) = sweep_model(ellipse());
    let uv = Point2::new(2.2, -1.5);
    assert_parameters(
        invert(&ir, &sweep, uv, None).expect("the point inverts"),
        uv,
    );
}

#[test]
fn an_unseeded_point_on_an_offset_of_an_ellipse_sweep_inverts() {
    let (ir, _, offset) = sweep_model(ellipse());
    let uv = Point2::new(4.0, 0.7);
    assert_parameters(
        invert(&ir, &offset, uv, None).expect("the point inverts"),
        uv,
    );
}

#[test]
fn an_unseeded_point_on_an_offset_of_a_nurbs_sweep_inverts() {
    let (ir, _, offset) = sweep_model(cubic());
    let uv = Point2::new(0.35, 2.5);
    assert_parameters(
        invert(&ir, &offset, uv, None).expect("the point inverts"),
        uv,
    );
}

#[test]
fn a_directrix_sample_within_a_wide_tolerance_is_not_the_answer() {
    let (ir, sweep, offset) = sweep_model(cubic());
    let uv = Point2::new(0.35, 2.5);
    for surface in [sweep, offset] {
        let found = invert_surface_point(
            &ir,
            &surface,
            uv,
            None,
            10.0,
            swept_surface_parameters_with_index_and_budget,
        );
        assert_parameters(found.expect("the point inverts"), uv);
    }
}

#[test]
fn a_seed_selects_the_angular_turn_of_an_ellipse_sweep() {
    let (ir, _, offset) = sweep_model(ellipse());
    let uv = Point2::new(1.0, 0.4);
    let turned = Point2::new(uv.u - std::f64::consts::TAU, uv.v);
    let seed = Point2::new(turned.u + 0.05, 0.45);
    assert_parameters(
        invert(&ir, &offset, uv, Some(seed)).expect("the point inverts"),
        turned,
    );
}

#[test]
fn a_deep_stacked_offset_of_a_linear_sweep_inverts() {
    let (mut ir, mut current, _) = sweep_model(ellipse());
    for layer in 0..10 {
        current = push_surface(
            &mut ir,
            &format!("stacked-offset-{layer}"),
            ProceduralSurfaceDefinition::Offset(
                OffsetSurfaceConstruction::neutral(
                    current,
                    cadmpeg_ir::scalar::FiniteReal::new(0.05).unwrap(),
                )
                .with_linear_support_extension(true),
            ),
        );
    }
    let uv = Point2::new(1.2, 0.5);
    assert_parameters(
        invert(&ir, &current, uv, None).expect("10-layer stacked offset sweep should invert"),
        uv,
    );
}

#[test]
fn an_offset_sweep_past_its_center_of_curvature_is_rejected() {
    use cadmpeg_ir::geometry::analytic::CircleCurve;

    let circle = SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("circle"),
    );
    let curve = CurveId::mint("test:nx:curve#circle-directrix").expect("identity grammar");
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Solved(circle),
        parameter_range: None,
        source_object: None,
    });
    let sweep = push_surface(
        &mut ir,
        "circle-sweep",
        ProceduralSurfaceDefinition::LinearSweep(
            LinearSweepSurfaceConstruction::try_new(curve, Vector3::new(0.0, 0.0, 1.0))
                .expect("direction"),
        ),
    );
    let collapsed = push_surface(
        &mut ir,
        "collapsed-offset",
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            sweep,
            cadmpeg_ir::scalar::FiniteReal::new(-3.0).unwrap(),
        )),
    );
    let uv = Point2::new(0.5, 1.0);
    assert!(
        invert(&ir, &collapsed, uv, Some(uv)).is_none(),
        "inverted offset linear sweep past center of curvature must be rejected"
    );
    assert!(
        invert(&ir, &collapsed, uv, None).is_none(),
        "unseeded inverted offset linear sweep past center of curvature must be rejected"
    );
}

fn scale_fits(section: &SolvedCurveGeometry, millimetres: f64) -> bool {
    scale_is_section_radius(EvaluationAdmission::Standard, section, millimetres * 1.0e-3)
        .expect("the evaluation stays within its limits")
}

/// `y = x²` over `-1 <= x <= 1` in two knot spans. Its curvature radius is
/// `(1 + 4x²)^1.5 / 2`.
fn parabola() -> SolvedCurveGeometry {
    SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
            vec![
                Point3::new(-1.0, 1.0, 0.0),
                Point3::new(-0.5, 0.0, 0.0),
                Point3::new(0.5, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
            ],
            None,
            false,
        )
        .expect("valid section"),
    )
}

#[test]
fn a_spline_section_scale_is_its_least_radius_at_span_midpoints_or_at_ends() {
    let section = parabola();
    assert!(scale_fits(&section, 2.0_f64.sqrt()));
    assert!(scale_fits(&section, 5.0_f64.powf(1.5) / 2.0));
    assert!(!scale_fits(&section, 0.5));
    assert!(!scale_fits(&section, 2.0_f64.sqrt() * (1.0 + 1.0e-6)));
}

#[test]
fn a_conic_section_scale_is_its_least_radius() {
    assert!(scale_fits(&ellipse(), 0.3 * 0.3 / 0.5));
    assert!(!scale_fits(&ellipse(), 0.5 * 0.5 / 0.3));
}

#[test]
fn a_straight_section_scale_is_ten_kilometres() {
    let straight = SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(3.0, 4.0, 0.0)],
            None,
            false,
        )
        .expect("valid section"),
    );
    assert!(scale_fits(&straight, 1.0e7));
    assert!(!scale_fits(&straight, 1.0));
}
