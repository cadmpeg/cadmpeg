// SPDX-License-Identifier: Apache-2.0

use super::super::{model_surface_foot, swept_surface_parameters_with_index_and_budget};
use crate::test_support::inversion::invert_surface_point;
use crate::xt::carrier::offset::foot_axes;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::foot::FootAxis;
use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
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
    ir.geometry.curves.push(Curve::new(
        profile.clone(),
        CurveGeometry::Solved(profile_geometry),
    ));
    for (id, construction) in [
        (&revolution, &revolution_construction),
        (&offset, &offset_construction),
    ] {
        ir.geometry.surfaces.push(Surface::new(
            id.clone(),
            SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
        ));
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
    invert_surface_point(
        ir,
        surface,
        uv,
        seed,
        FIT_TOLERANCE,
        swept_surface_parameters_with_index_and_budget,
    )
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

/// At the seed the radius is so small that the first step goes 4096 turns past
/// the angle of the point.
#[test]
fn a_step_beside_the_axis_keeps_the_angle_in_the_turn_of_its_seed() {
    const ANGLE: f64 = 1.0;
    let slant = LineCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(
            std::f64::consts::FRAC_1_SQRT_2,
            0.0,
            std::f64::consts::FRAC_1_SQRT_2,
        ),
    )
    .expect("line");
    let (ir, revolution, _) = revolution_model_with_profile(SolvedCurveGeometry::Line(slant));
    let beside_axis = ANGLE.sin() / (4096.0 * std::f64::consts::TAU + ANGLE);
    for turn in [0.0, 2.0 * std::f64::consts::TAU] {
        let seed = Point2::new(turn, beside_axis);
        let found = invert_surface_point(
            &ir,
            &revolution,
            Point2::new(ANGLE, 1.0),
            Some(seed),
            FIT_TOLERANCE,
            |index, surface, point, seed, _, budget| {
                let foot =
                    model_surface_foot(index, surface, point, seed.expect("a seed"), None, budget)?;
                Ok(foot.map(|(parameters, _)| parameters))
            },
        )
        .expect("the search ends");
        assert!(
            (found.u - (turn + ANGLE)).abs() <= FIT_TOLERANCE,
            "{found:?}"
        );
        assert!((found.v - 1.0).abs() <= FIT_TOLERANCE, "{found:?}");
    }
}

#[test]
fn a_search_on_a_revolution_stays_in_the_period_around_its_start() {
    use std::f64::consts::PI;

    let circle = CircleCurve::try_new(
        Point3::new(-3.0, 0.0, 1.5),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
    )
    .expect("circle");
    let line =
        LineCurve::try_new(Point3::new(2.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0)).expect("line");
    let seed = Point2::new(8.0, -5.0);
    let turn = |start: f64| Some([start - PI, start + PI]);
    for (profile, along) in [
        (SolvedCurveGeometry::Circle(circle), turn(seed.v)),
        (SolvedCurveGeometry::Line(line), None),
    ] {
        let (ir, revolution, offset) = revolution_model_with_profile(profile);
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        for surface in [&revolution, &offset] {
            let axes = foot_axes(&index, surface, seed, None);
            assert_eq!(axes.map(FootAxis::domain), [turn(seed.u), along]);
            let stated = [[0.0, 1.0], [2.0, 3.0]];
            let axes = foot_axes(&index, surface, seed, Some(stated));
            assert_eq!(axes.map(FootAxis::domain), stated.map(Some));
        }
    }
}
