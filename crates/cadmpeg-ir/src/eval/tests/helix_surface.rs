// SPDX-License-Identifier: Apache-2.0

use crate::eval::admission::EvaluationAdmission;
use crate::eval::{model_surface_partials_by_id, model_surface_point_by_id, EvaluationFailure};
use crate::geometry::helix::{
    HelixCircleProfile, HelixFrame, HelixLineProfile, HelixPathConstruction,
    HelixSurfaceConstruction, HelixSurfaceProfile,
};
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::surface_payloads::OffsetSurfaceConstruction;
use crate::geometry::{ProceduralSurface, Surface, SurfaceGeometry};
use crate::ids::{ProceduralSurfaceId, SurfaceId};
use crate::index::ModelIndex;
use crate::math::{Point3, Vector3};
use crate::scalar::FiniteReal;
use crate::CadIr;

/// Profile parameter of the hand-derived values.
const U: f64 = 5.0;
/// Path angle of the hand-derived values.
const T: f64 = std::f64::consts::FRAC_PI_2;
/// Path interval of every fixture.
const PATH: [f64; 2] = [0.0, 4.0 * std::f64::consts::PI];
/// Agreement of an evaluation with its hand-derived value.
const EPS_EXACT: f64 = 1.0e-12;
/// Step of the central differences.
const STEP: f64 = 1.0e-5;
/// Agreement of a partial with its central difference.
const EPS_DIFFERENCE: f64 = 1.0e-7;

/// A helix surface about `(1, -2, 3)` with radius 2, pitch 3 and axis `+z`.
/// `handedness` is `1` for a right-handed path and `-1` for a left-handed one.
fn construction(
    handedness: f64,
    apex_factor: f64,
    profile: HelixSurfaceProfile,
) -> HelixSurfaceConstruction {
    let path = HelixPathConstruction::try_new(
        PATH,
        HelixFrame {
            center: Point3::new(1.0, -2.0, 3.0),
            major: Vector3::new(2.0, 0.0, 0.0),
            minor: Vector3::new(0.0, 2.0 * handedness, 0.0),
            pitch: Vector3::new(0.0, 0.0, 3.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
        },
        apex_factor,
    )
    .expect("admitted path");
    HelixSurfaceConstruction::try_new([0.0, 8.0], PATH, path, profile).expect("admitted surface")
}

/// A line profile whose displacement `x ρ + y τ + z n` is a unit vector at
/// radius 2.
fn line() -> HelixSurfaceProfile {
    HelixSurfaceProfile::Line(
        HelixLineProfile::try_new(Vector3::new(0.18, 0.24, 0.8)).expect("admitted line"),
    )
}

/// A document with the helix surface and its offset by `0.5`.
fn model(
    construction: HelixSurfaceConstruction,
    cache: Option<crate::geometry::SolvedSurfaceGeometry>,
) -> (CadIr, SurfaceId, SurfaceId) {
    let support = SurfaceId::mint("test:model:surface#helix").expect("valid identity");
    let offset = SurfaceId::mint("test:model:surface#helix-offset").expect("valid identity");
    let support_construction =
        ProceduralSurfaceId::mint("test:model:surface-construction#helix").expect("valid identity");
    let offset_construction =
        ProceduralSurfaceId::mint("test:model:surface-construction#helix-offset")
            .expect("valid identity");
    let mut ir = CadIr::empty();
    for (id, construction_id, cache) in [
        (&support, &support_construction, cache),
        (&offset, &offset_construction, None),
    ] {
        ir.geometry.surfaces.push(Surface {
            id: id.clone(),
            source_object: None,
            geometry: SurfaceGeometry::Procedural {
                construction: construction_id.clone(),
                cache,
            },
        });
    }
    ir.geometry.procedural_surfaces = vec![
        ProceduralSurface::new(
            support_construction,
            ProceduralSurfaceDefinition::Helix {
                construction: Box::new(construction),
            },
            None,
        ),
        ProceduralSurface::new(
            offset_construction,
            ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                support.clone(),
                FiniteReal::new(0.5).expect("finite distance"),
            )),
            None,
        ),
    ];
    (ir, support, offset)
}

fn point(index: &ModelIndex<'_>, surface: &SurfaceId, u: f64, v: f64) -> Point3 {
    model_surface_point_by_id(EvaluationAdmission::Standard, index, surface, u, v)
        .expect("surface point")
        .get()
}

/// The stored partials and the central differences of the points agree.
fn assert_partials_match_differences(index: &ModelIndex<'_>, surface: &SurfaceId, u: f64, v: f64) {
    let partials =
        model_surface_partials_by_id(EvaluationAdmission::Standard, index, surface, u, v)
            .expect("surface partials");
    assert!(partials.point.get().distance(point(index, surface, u, v)) <= EPS_EXACT);
    for (partial, [du, dv]) in [(partials.du, [STEP, 0.0]), (partials.dv, [0.0, STEP])] {
        let ahead = point(index, surface, u + du, v + dv);
        let behind = point(index, surface, u - du, v - dv);
        let difference = Vector3::new(
            (ahead.x - behind.x) / (2.0 * STEP),
            (ahead.y - behind.y) / (2.0 * STEP),
            (ahead.z - behind.z) / (2.0 * STEP),
        );
        assert_vector(partial.get(), difference, EPS_DIFFERENCE);
    }
}

fn assert_vector(actual: Vector3, expected: Vector3, tolerance: f64) {
    let error = Vector3::new(
        actual.x - expected.x,
        actual.y - expected.y,
        actual.z - expected.z,
    )
    .norm();
    assert!(error <= tolerance, "{actual:?} != {expected:?}: {error}");
}

#[test]
fn linear_helix_surface_has_its_point_and_partials() {
    let turn = 3.0 / std::f64::consts::TAU;
    // handedness, apex factor, point, du, dv
    for (handedness, apex_factor, expected, du, dv) in [
        (
            1.0,
            0.0,
            Point3::new(-1.4, 1.8, 7.75),
            Vector3::new(-0.48, 0.36, 0.8),
            Vector3::new(-3.8, -2.4, turn),
        ),
        (
            -1.0,
            0.0,
            Point3::new(-1.4, -5.8, 7.75),
            Vector3::new(-0.48, -0.36, 0.8),
            Vector3::new(-3.8, 2.4, turn),
        ),
        // The apex factor scales the path radius and leaves the profile.
        (
            1.0,
            0.4,
            Point3::new(-1.4, 2.0, 7.75),
            Vector3::new(-0.48, 0.36, 0.8),
            Vector3::new(-4.0, -2.4 + 0.8 / std::f64::consts::TAU, turn),
        ),
    ] {
        let (ir, surface, offset) = model(construction(handedness, apex_factor, line()), None);
        let index = ModelIndex::build(&ir);
        assert!(point(&index, &surface, U, T).distance(expected) <= EPS_EXACT);
        let partials =
            model_surface_partials_by_id(EvaluationAdmission::Standard, &index, &surface, U, T)
                .expect("helix surface partials");
        assert_vector(partials.du.get(), du, EPS_EXACT);
        assert_vector(partials.dv.get(), dv, EPS_EXACT);

        // The offset follows the normal of du x dv, and its partials read the
        // second partials of the helix surface.
        let normal = du.cross(dv).unit().expect("regular point");
        let displaced = expected + normal.scale(0.5);
        assert!(point(&index, &offset, U, T).distance(displaced) <= EPS_EXACT);
        for surface in [&surface, &offset] {
            assert_partials_match_differences(&index, surface, U, T);
            assert_partials_match_differences(&index, surface, 0.7, 4.0);
        }
    }
}

#[test]
fn settled_circular_helix_surface_has_its_point_and_partials() {
    let turn = 3.0 / std::f64::consts::TAU;
    let half_root = 3.0_f64.sqrt() / 2.0;
    let u = std::f64::consts::FRAC_PI_3;
    let circle = HelixSurfaceProfile::Circle(
        HelixCircleProfile::try_new(0.0, 0.5).expect("admitted circle"),
    );
    // handedness, point, du, dv
    for (handedness, expected, du, dv) in [
        (
            1.0,
            Point3::new(1.0, -0.25, 3.75 + 0.5 * half_root),
            Vector3::new(0.0, 0.5 * half_root, 0.25),
            Vector3::new(-1.75, 0.0, turn),
        ),
        (
            -1.0,
            Point3::new(1.0, -3.75, 3.75 + 0.5 * half_root),
            Vector3::new(0.0, -0.5 * half_root, 0.25),
            Vector3::new(-1.75, 0.0, turn),
        ),
    ] {
        let (ir, surface, offset) = model(construction(handedness, 0.0, circle), None);
        let index = ModelIndex::build(&ir);
        assert!(point(&index, &surface, u, T).distance(expected) <= EPS_EXACT);
        let partials =
            model_surface_partials_by_id(EvaluationAdmission::Standard, &index, &surface, u, T)
                .expect("circular helix surface partials");
        assert_vector(partials.du.get(), du, EPS_EXACT);
        assert_vector(partials.dv.get(), dv, EPS_EXACT);
        for surface in [&surface, &offset] {
            assert_partials_match_differences(&index, surface, u, T);
            assert_partials_match_differences(&index, surface, 2.5, 4.0);
        }
    }
}

#[test]
fn helix_surfaces_without_a_chart_have_no_value() {
    let circle = HelixSurfaceProfile::Circle(
        HelixCircleProfile::try_new(std::f64::consts::PI, 0.5).expect("admitted circle"),
    );
    for (profile, u, t) in [
        (circle, U, T),
        (line(), f64::NAN, T),
        (line(), U, PATH[1] + 1.0),
    ] {
        let (ir, surface, offset) = model(construction(1.0, 0.0, profile), None);
        let index = ModelIndex::build(&ir);
        for surface in [&surface, &offset] {
            assert_eq!(
                model_surface_point_by_id(EvaluationAdmission::Standard, &index, surface, u, t),
                Err(EvaluationFailure::NoValue)
            );
        }
    }
}

#[test]
fn a_solved_cache_replaces_the_helix_construction() {
    let cache = crate::geometry::SolvedSurfaceGeometry::Plane(
        crate::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("admitted plane"),
    );
    let (ir, surface, _) = model(construction(1.0, 0.0, line()), Some(cache));
    let index = ModelIndex::build(&ir);
    assert!(point(&index, &surface, U, T).distance(Point3::new(U, T, 0.0)) <= EPS_EXACT);
}
