// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the generic projection helpers.

mod mint;

mod emission;

mod derived;

mod intersection;

mod refined_chart;

mod charted_blend;

mod blend_levels;

mod pair_supports;

mod stored_spine_fit;

mod periodic_loop;

mod curve_orientation;
mod cylindrical_pcurve;
mod linear_sweep_patch;

/// The identity profile of the derived-pass tests.
const DERIVED_PASS_PROFILE: crate::xt::identity::ParasolidIdentityProfile<'static> =
    crate::xt::identity::ParasolidIdentityProfile::new("nx");

/// A policy that mints each derived record from its composite key.
struct DerivedPassPolicy;

impl crate::xt::policy::EmittedProjectionHost for DerivedPassPolicy {
    fn profiles(&self) -> crate::xt::identity::XtProfiles<'_> {
        crate::xt::identity::XtProfiles::new(
            &DERIVED_PASS_PROFILE,
            &crate::xt::identity::ParasolidAnnotationProfile,
        )
    }

    fn identity_key(
        &self,
        _site: crate::xt::policy::XtProjectionSite,
        candidate: &crate::xt::policy::IdentityCandidate<'_>,
    ) -> crate::xt::policy::XtKeySources {
        if candidate.composite.is_some() {
            crate::xt::policy::XtKeySources::Composite
        } else {
            crate::xt::policy::XtKeySources::RecordAttr
        }
    }
}
mod edge_free;
mod numerical_range;
mod offset_support;
mod pruned_inverse;
mod spherical_meridian;
mod supports;

#[test]
fn numerical_followup_inverse_ambiguity_is_independent_of_parameter_units() {
    for domain in [1e-200, 1e-12, 1.0, 1e200] {
        assert!(matches!(
            super::unique_inverse_parameter(
                vec![(0.25 * domain, 0.), (0.75 * domain, 0.)],
                0.001,
                [0., domain]
            ),
            super::InverseResolution::Ambiguous
        ));
        assert!(matches!(
            super::unique_inverse_parameter(
                vec![(0.25 * domain, 0.), (0.25 * domain, 0.)],
                0.001,
                [0., domain]
            ),
            super::InverseResolution::Unique(_)
        ));
    }
}

fn with_test_context<T>(f: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T) -> T {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("test context");
    f(&ctx)
}

fn test_nurbs_curve(
    degree: u32,
    knots: Vec<f64>,
    control_points: Vec<cadmpeg_ir::math::Point3>,
    weights: Option<Vec<f64>>,
) -> cadmpeg_ir::geometry::nurbs::NurbsCurve {
    cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        degree,
        knots,
        control_points,
        weights,
        false,
    )
    .expect("valid test NURBS curve")
}

#[test]
fn homogeneous_quadratic_identity_proves_constant_radius() {
    let radius = 2.0;
    let checked_radius = cadmpeg_ir::scalar::PositiveLength::new(radius).expect("positive radius");
    let controls = [
        cadmpeg_ir::math::Point2::new(radius, 0.0),
        cadmpeg_ir::math::Point2::new(radius, radius),
        cadmpeg_ir::math::Point2::new(0.0, radius),
    ];
    let weights = [1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0];
    let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    assert!(super::quadratic_nurbs_has_constant_radius(
        &controls,
        Some(&weights),
        &knots,
        checked_radius,
    ));

    let mut invalid = controls;
    invalid[1].u += 0.01;
    assert!(!super::quadratic_nurbs_has_constant_radius(
        &invalid,
        Some(&weights),
        &knots,
        checked_radius,
    ));
}

#[test]
fn repeated_nurbs_endpoint_candidates_are_ambiguous() {
    let curve = test_nurbs_curve(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
        ],
        None,
    );
    assert!(matches!(
        with_test_context(|ctx| super::nurbs_parameter_at_point(
            ctx,
            &curve,
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0)
        ))
        .expect("inverse evaluation"),
        super::InverseResolution::Ambiguous
    ));
}
