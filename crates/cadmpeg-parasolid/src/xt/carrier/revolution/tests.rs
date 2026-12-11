// SPDX-License-Identifier: Apache-2.0

use super::axis_revolution_surface_parameters_with_index_and_budget;
use crate::xt::carrier::geometry_work::{GeometryWorkBudget, MAX_ADAPTIVE_GEOMETRY_WORK};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::model_surface_point_by_id;
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::surface_payloads::{
    AxisRevolutionSurfaceConstruction, OffsetSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    procedural_surfaces::ProceduralSurfaceDefinition, Curve, CurveGeometry, ProceduralSurface,
    SolvedCurveGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

const FIT_TOLERANCE: f64 = 1.0e-7;
const OFFSET_DISTANCE: f64 = 0.2;

/// A quadratic profile in the x-z half plane revolved about the z axis
/// through (0, 0, 1), and the offset of that revolution.
fn revolution_model() -> (CadIr, SurfaceId, SurfaceId) {
    revolution_model_with_profile(SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
            vec![
                Point3::new(2.0, 0.0, 0.0),
                Point3::new(2.5, 0.0, 1.0),
                Point3::new(2.5, 0.0, 2.0),
                Point3::new(3.0, 0.0, 3.0),
            ],
            None,
            false,
        )
        .expect("valid profile"),
    ))
}

/// `profile` revolved about the z axis through (0, 0, 1), and the offset of
/// that revolution.
fn revolution_model_with_profile(
    profile_geometry: SolvedCurveGeometry,
) -> (CadIr, SurfaceId, SurfaceId) {
    let profile = CurveId::mint("test:nx:curve#profile").expect("identity grammar");
    let revolution = SurfaceId::mint("test:nx:surface#revolution").expect("identity grammar");
    let offset = SurfaceId::mint("test:nx:surface#revolution-offset").expect("identity grammar");
    let revolution_construction =
        ProceduralSurfaceId::mint("test:nx:procedural#revolution").expect("identity grammar");
    let offset_construction = ProceduralSurfaceId::mint("test:nx:procedural#revolution-offset")
        .expect("identity grammar");
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve {
        id: profile.clone(),
        geometry: CurveGeometry::Solved(profile_geometry),
        parameter_range: None,
        source_object: None,
    });
    for (id, construction) in [
        (&revolution, &revolution_construction),
        (&offset, &offset_construction),
    ] {
        ir.geometry.surfaces.push(Surface {
            id: id.clone(),
            geometry: SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
            source_object: None,
        });
    }
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        revolution_construction,
        ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                profile,
                Point3::new(0.0, 0.0, 1.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .expect("an admitted axis"),
        ),
        None,
    ));
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        offset_construction,
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            revolution.clone(),
            cadmpeg_ir::scalar::FiniteReal::new(OFFSET_DISTANCE).unwrap(),
        )),
        None,
    ));
    (ir, revolution, offset)
}

fn invert(ir: &CadIr, surface: &SurfaceId, uv: Point2, seed: Option<Point2>) -> Option<Point2> {
    crate::test_support::with_decode_context(|ctx| {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let point =
            model_surface_point_by_id(EvaluationAdmission::Standard, &index, surface, uv.u, uv.v)
                .expect("the surface evaluates")
                .get();
        let budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
        let found = axis_revolution_surface_parameters_with_index_and_budget(
            &index,
            surface,
            point,
            seed,
            FIT_TOLERANCE,
            &budget,
        )
        .expect("evaluation stays within session limits")?;
        let image = model_surface_point_by_id(
            EvaluationAdmission::Standard,
            &index,
            surface,
            found.u,
            found.v,
        )
        .expect("the found parameters evaluate")
        .get();
        assert!(Point3::distance(image, point) <= FIT_TOLERANCE);
        Some(found)
    })
}

#[test]
fn an_unseeded_revolution_point_inverts_to_its_angle_and_profile_parameter() {
    let (ir, revolution, _) = revolution_model();
    let uv = Point2::new(2.0, 0.3);
    let found = invert(&ir, &revolution, uv, None).expect("the point inverts");
    assert!((found.u - uv.u).abs() <= FIT_TOLERANCE, "{found:?}");
    assert!((found.v - uv.v).abs() <= FIT_TOLERANCE, "{found:?}");
}

#[test]
fn a_seed_selects_the_angular_turn() {
    let (ir, revolution, _) = revolution_model();
    let uv = Point2::new(-2.5, 0.7);
    let seed = Point2::new(-2.5 + std::f64::consts::TAU + 0.1, 0.65);
    let found = invert(&ir, &revolution, uv, Some(seed)).expect("the point inverts");
    assert!(
        (found.u - (uv.u + std::f64::consts::TAU)).abs() <= FIT_TOLERANCE,
        "{found:?}"
    );
}

#[test]
fn an_offset_of_a_revolution_inverts_through_its_support_meridian() {
    let (ir, _, offset) = revolution_model();
    let uv = Point2::new(1.0, 0.6);
    let found = invert(&ir, &offset, uv, None).expect("the point inverts");
    assert!((found.u - uv.u).abs() <= FIT_TOLERANCE, "{found:?}");
    assert!((found.v - uv.v).abs() <= FIT_TOLERANCE, "{found:?}");
}

#[test]
fn an_unseeded_point_on_a_revolved_circle_inverts() {
    let circle = CircleCurve::try_new(
        Point3::new(-3.0, 0.0, 1.5),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
    )
    .expect("circle");
    let (ir, revolution, offset) =
        revolution_model_with_profile(SolvedCurveGeometry::Circle(circle));
    for surface in [&revolution, &offset] {
        for uv in [Point2::new(2.0, 0.3), Point2::new(-1.0, 4.0)] {
            invert(&ir, surface, uv, None).expect("the point inverts");
        }
    }
}

#[test]
fn an_unseeded_point_on_a_revolved_ellipse_inverts() {
    let ellipse = EllipseCurve::try_new(
        Point3::new(-3.0, 0.0, 1.5),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        1.5,
        0.5,
    )
    .expect("ellipse");
    let (ir, revolution, _) = revolution_model_with_profile(SolvedCurveGeometry::Ellipse(ellipse));
    for uv in [Point2::new(2.5, 1.0), Point2::new(-0.5, 5.0)] {
        invert(&ir, &revolution, uv, None).expect("the point inverts");
    }
}

#[test]
fn an_unseeded_point_on_a_revolved_line_inverts_to_its_line_parameter() {
    let meridian = LineCurve::try_new(
        Point3::new(2.0, 0.0, 0.0),
        Vector3::new(
            std::f64::consts::FRAC_1_SQRT_2,
            0.0,
            std::f64::consts::FRAC_1_SQRT_2,
        ),
    )
    .expect("line");
    let skew = LineCurve::try_new(
        Point3::new(2.0, 1.0, 0.0),
        Vector3::new(
            0.0,
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
        ),
    )
    .expect("line");
    for line in [meridian, skew] {
        let (ir, revolution, _) = revolution_model_with_profile(SolvedCurveGeometry::Line(line));
        for uv in [Point2::new(1.0, 0.5), Point2::new(-2.0, 3.0)] {
            let found = invert(&ir, &revolution, uv, None).expect("the point inverts");
            assert!((found.v - uv.v).abs() <= FIT_TOLERANCE, "{found:?}");
        }
    }
}

#[test]
fn an_unseeded_point_on_a_revolved_radial_line_inverts() {
    let radial =
        LineCurve::try_new(Point3::new(2.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).expect("line");
    let (ir, revolution, _) = revolution_model_with_profile(SolvedCurveGeometry::Line(radial));
    for uv in [Point2::new(1.0, 0.5), Point2::new(-2.0, 3.0)] {
        invert(&ir, &revolution, uv, None).expect("the point inverts");
    }
}

#[test]
fn another_surface_returns_no_parameters_without_work() {
    let (mut ir, revolution, _) = revolution_model();
    ir.geometry.procedural_surfaces.remove(0);
    crate::test_support::with_decode_context(|ctx| {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
        let found = axis_revolution_surface_parameters_with_index_and_budget(
            &index,
            &revolution,
            Point3::new(2.0, 0.0, 1.0),
            None,
            FIT_TOLERANCE,
            &budget,
        )
        .expect("evaluation stays within session limits");
        assert!(found.is_none());
        assert_eq!(budget.consumed(), 0);
    });
}
