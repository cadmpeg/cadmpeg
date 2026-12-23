// SPDX-License-Identifier: Apache-2.0

#[test]
fn numerical_followup_pcurve_inverse_preserves_parameter_units_and_large_offsets() {
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    for domain in [1.0, 1e9, 1e200] {
        let line = PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                1,
                vec![0., 0., domain, domain],
                vec![Point2::new(0., 0.), Point2::new(1., 0.)],
                None,
                false,
            )
            .unwrap(),
        };
        let result = super::closest_pcurve_parameter_from_seed(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &line,
            Point2::new(0.5, 0.),
            0.2 * domain,
        )
        .expect("evaluation stays within session limits")
        .unwrap();
        assert!((result / domain - 0.5).abs() < 16. * f64::EPSILON);
        let coarse = super::closest_pcurve_parameter_from_coarse_grid(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &line,
            Point2::new(0.5, 1e200),
        )
        .expect("evaluation stays within session limits")
        .unwrap();
        assert!((coarse / domain - 0.5).abs() < 16. * f64::EPSILON);
    }
}

#[test]
fn numerical_ranges_periodic_blend_parameter_avoids_difference_overflow() {
    assert_eq!(
        super::canonical_periodic_parameter([-1e308, 0.], true, 1e308),
        -1e308
    );
    assert_eq!(
        super::canonical_periodic_parameter([-1e308, 0.], false, 1e308),
        1e308
    );
}

#[test]
fn periodic_blend_lifts_a_finite_parameter_across_a_wide_domain() {
    assert_eq!(
        super::lift_periodic_parameters(
            vec![-f64::MAX],
            [-f64::MAX, f64::MAX],
            true,
            Some(f64::MAX)
        ),
        vec![f64::MAX]
    );
    assert_eq!(
        super::lift_periodic_parameters(vec![-f64::MAX], [-f64::MAX, f64::MAX], true, Some(0.0)),
        vec![-f64::MAX]
    );
}

use super::{
    BlendContactSeed, BlendContactSeedCache, BlendSectionDomain, BlendSurfaceFrameCache,
    BLEND_SECTION_BOUNDARY_EPSILON, MAX_BLEND_BOUNDARY_POINT_CACHE_ENTRIES,
    MAX_BLEND_CONTACT_SEEDS, MAX_BLEND_SURFACE_FRAME_CACHE_ENTRIES,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

#[test]
fn blend_surface_frame_cache_evicts_old_entries_at_its_bound() {
    let mut cache = BlendSurfaceFrameCache::default();
    let frame = (
        (
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            1.0,
        ),
        0,
    );
    for index in 0..MAX_BLEND_SURFACE_FRAME_CACHE_ENTRIES {
        let surface = SurfaceId::mint(format!("test:model:entity#surface-{index}"))
            .expect("identity grammar");
        cache.remember(
            &surface,
            cadmpeg_core::convert::f64_from_index(index)
                .expect("bounded cache fixture index is exact"),
            false,
            frame,
            7,
        );
    }
    let first = SurfaceId::mint("test:model:entity#surface-0").expect("identity grammar");
    assert_eq!(cache.get(&first, 0.0, false), Some((frame, 7)));

    let newest = SurfaceId::mint("test:model:entity#surface-newest").expect("identity grammar");
    cache.remember(&newest, 0.0, false, frame, 3);
    assert!(cache.get(&first, 0.0, false).is_none());
    assert_eq!(cache.get(&newest, 0.0, false), Some((frame, 3)));
    assert!(cache.get(&newest, -0.0, false).is_none());
}

#[test]
fn blend_boundary_point_cache_evicts_old_entries_at_its_bound() {
    let mut cache = BlendSurfaceFrameCache::default();
    let point = Point3::new(1.0, 2.0, 3.0);
    for index in 0..MAX_BLEND_BOUNDARY_POINT_CACHE_ENTRIES {
        let surface = SurfaceId::mint(format!("test:model:entity#boundary-surface-{index}"))
            .expect("identity grammar");
        cache.remember_boundary_point(
            &surface,
            cadmpeg_core::convert::f64_from_index(index)
                .expect("bounded cache fixture index is exact"),
            index % 2,
            point,
            7,
        );
    }

    let first = SurfaceId::mint("test:model:entity#boundary-surface-0").expect("identity grammar");
    assert_eq!(cache.get_boundary_point(&first, 0.0, 0), Some((point, 7)));

    let newest =
        SurfaceId::mint("test:model:entity#boundary-surface-newest").expect("identity grammar");
    cache.remember_boundary_point(&newest, 0.0, 1, point, 3);
    assert!(cache.get_boundary_point(&first, 0.0, 0).is_none());
    assert_eq!(cache.get_boundary_point(&newest, 0.0, 1), Some((point, 3)));
    assert!(cache.get_boundary_point(&newest, 0.0, 0).is_none());
    assert!(cache.get_boundary_point(&newest, -0.0, 1).is_none());
}

#[test]
fn blend_section_boundary_clamps_only_nearby_roundoff() {
    assert_eq!(
        BlendSectionDomain::Canonical.clamp_near_boundary(-0.5 * BLEND_SECTION_BOUNDARY_EPSILON),
        Some(0.0)
    );
    assert_eq!(
        BlendSectionDomain::Canonical
            .clamp_near_boundary(1.0 + 0.5 * BLEND_SECTION_BOUNDARY_EPSILON),
        Some(1.0)
    );
    assert_eq!(
        BlendSectionDomain::Canonical.clamp_near_boundary(0.25),
        Some(0.25)
    );
    assert_eq!(
        BlendSectionDomain::Canonical.clamp_near_boundary(-2.0 * BLEND_SECTION_BOUNDARY_EPSILON),
        None
    );
    assert_eq!(
        BlendSectionDomain::Canonical
            .clamp_near_boundary(1.0 + 2.0 * BLEND_SECTION_BOUNDARY_EPSILON),
        None
    );
}

#[test]
fn blend_contact_seed_cache_is_bounded_and_uses_the_nearest_chart() {
    let support =
        SurfaceId::mint("test:model:entity#synthetic:seed-support").expect("identity grammar");
    let spine = CurveId::mint("test:model:entity#synthetic:seed-spine").expect("identity grammar");
    let offset_surface =
        SurfaceId::mint("test:model:entity#synthetic:seed-offset").expect("identity grammar");
    let mut cache = BlendContactSeedCache::default();
    for parameter in 0..(MAX_BLEND_CONTACT_SEEDS + 4) {
        let parameter = cadmpeg_core::convert::f64_from_index(parameter)
            .expect("fixture integer is exactly representable");
        cache.remember(BlendContactSeed {
            support: support.as_str().to_owned(),
            spine: spine.as_str().to_owned(),
            parameter,
            offset_surface: offset_surface.as_str().to_owned(),
            parameters: Point2::new(parameter, -parameter),
        });
    }

    assert_eq!(cache.entries.len(), MAX_BLEND_CONTACT_SEEDS);
    assert_eq!(
        cache.seed_for(&support, &spine, 7.1, &offset_surface),
        Some(Point2::new(7.0, -7.0))
    );
}

#[test]
fn numerical_seventh_common_weights_preserve_closest_point() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;

    crate::test_support::with_decode_context(|geometry_ctx| {
        for weight in [1.0e-200, 1.0, 1.0e200] {
            let controls = [
                [-0.25 * weight, 0.0, 0.0, weight],
                [0.75 * weight, 0.0, 0.0, weight],
            ];
            let distance = super::homogeneous_residual_distance(&controls, 0.0, [0.0, 1.0]);
            assert!((distance - 0.25).abs() <= 4.0 * f64::EPSILON);
            let curve = NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
                Some([weight; 2].to_vec()),
                false,
            )
            .unwrap();
            let parameter = super::closest_nurbs_curve_parameter_with_budget(
                &curve,
                Point3::new(0.25, 0.0, 0.0),
                None,
                &super::GeometryWorkBudget::from_context(
                    geometry_ctx,
                    super::MAX_ADAPTIVE_GEOMETRY_WORK,
                ),
            )
            .unwrap();
            assert!((parameter - 0.25).abs() <= 128.0 * f64::EPSILON);
        }
    });
}

#[test]
fn nurbs_closest_parameter_skips_at_local_geometry_work_limit() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;

    let curve = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        None,
        false,
    )
    .expect("valid polynomial curve");

    crate::test_support::with_decode_context(|ctx| {
        let budget = super::GeometryWorkBudget::from_context(ctx, 0);
        let result = super::closest_nurbs_curve_parameter_with_budget(
            &curve,
            Point3::new(0.25, 0.0, 0.0),
            None,
            &budget,
        );
        assert_eq!(result, None);
        assert!(budget.exhausted());
        assert!(ctx.resource_refusal().is_none());
    });
}

mod binomial_numeric;
mod closest_parameters;
mod contact;
mod context;
mod frame_forks;
mod numerical_range;
mod rail_order;

#[test]
fn stated_support_sides_compose_range_thumb_and_node_sense() {
    for (range, thumb, reversed, expected) in [
        (-2.0, 1.0, false, -2.0),
        (2.0, -1.0, false, -2.0),
        (2.0, 1.0, true, -2.0),
        (2.0, -1.0, true, 2.0),
    ] {
        assert_eq!(
            super::stated_support_offset(range, thumb, reversed),
            Some(expected)
        );
    }
}
