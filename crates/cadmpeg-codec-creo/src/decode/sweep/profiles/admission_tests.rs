// SPDX-License-Identifier: Apache-2.0
use super::tests::polyline_geometry;
use super::{
    ProfileEntity, ProfileValidationWork, ValidatedProfile, PROFILE_VALIDATION_WORK_FLOOR,
};
use crate::decode::section::SectionGeometry;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;

fn polygon_curve(points: &[[f64; 2]]) -> ProfileEntity {
    crate::decode::with_service_context(|ctx| {
        ProfileEntity::new(ctx, polyline_geometry(points), false)
    })
    .expect("admission")
    .expect("finite endpoints")
}

#[test]
fn single_nurbs_crossing_spans_cannot_mint_validated_profile() {
    let entity = polygon_curve(&[[0.0, 0.0], [3.0, 3.0], [0.0, 3.0], [2.0, 0.0], [0.0, 0.0]]);
    assert!(
        crate::decode::with_service_context(|ctx| ValidatedProfile::new(
            ctx,
            vec![entity],
            &mut ProfileValidationWork::new(1, PROFILE_VALIDATION_WORK_FLOOR).expect("work")
        ))
        .expect("construct the validated profile")
        .is_none()
    );
}

#[test]
fn single_nurbs_simple_polygon_keeps_area() {
    let entity = polygon_curve(&[[0.0, 0.0], [3.0, 0.0], [3.0, 3.0], [0.0, 3.0], [0.0, 0.0]]);
    let profile = crate::decode::with_service_context(|ctx| {
        ValidatedProfile::new(
            ctx,
            vec![entity],
            &mut ProfileValidationWork::new(1, PROFILE_VALIDATION_WORK_FLOOR).expect("work"),
        )
    })
    .expect("construct the validated profile")
    .expect("simple profile");
    assert!((profile.area() - 9.0).abs() < f64::EPSILON * 64.0);
}

#[test]
fn adjacent_nurbs_entities_cannot_cross_away_from_shared_endpoints() {
    let first = polygon_curve(&[[0.0, 0.0], [3.0, 3.0], [0.0, 3.0]]);
    let second = polygon_curve(&[[0.0, 3.0], [2.0, 0.0], [0.0, 0.0]]);
    assert!(
        crate::decode::with_service_context(|ctx| super::ordered_extrusion_profiles(
            ctx,
            vec![vec![first, second]],
            &mut crate::lane_refusal::LaneRefusals::new()
        ))
        .expect("order the extrusion profiles")
        .is_none()
    );
}

#[test]
fn singular_nurbs_is_excluded_before_profile_intersection() {
    let curve = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
        Some(vec![1.0, -1.0]),
        false,
    )
    .expect("structural curve");
    assert!(
        crate::decode::with_service_context(|ctx| ProfileEntity::new(
            ctx,
            SectionGeometry::Nurbs { curve },
            false
        ))
        .expect("construct the profile entity")
        .is_none()
    );
}

#[test]
fn circular_profile_contains_point_outside_quadrant_diamond() {
    crate::decode::with_service_context(|ctx| {
        let circle = |center: Point2, radius, reversed| {
            ProfileEntity::new(
                ctx,
                SectionGeometry::circle(
                    center,
                    cadmpeg_ir::scalar::Length::new(radius).expect("radius"),
                )
                .expect("circle"),
                reversed,
            )
            .expect("construct the profile entity")
            .expect("finite ends")
        };
        let outer = vec![circle(Point2::new(0.0, 0.0), 1.0, false)];
        assert!(super::profile_strictly_contains(ctx, &outer, [0.7, 0.7]).expect("containment"));
        let hole = vec![circle(Point2::new(0.7, 0.7), 0.001, true)];
        assert!(super::ordered_extrusion_profiles(
            ctx,
            vec![outer, hole],
            &mut crate::lane_refusal::LaneRefusals::new()
        )
        .expect("order the extrusion profiles")
        .is_some());
    });
}

#[test]
fn profile_entity_rejects_overflowed_circle_and_arc_endpoints() {
    use crate::decode::section::SectionGeometry;
    let radius = cadmpeg_ir::scalar::Length::new(1.0e308).expect("finite radius");
    let center = Point2::new(1.0e308, 0.0);
    for geometry in [
        SectionGeometry::circle(center, radius),
        SectionGeometry::arc(
            center,
            radius,
            cadmpeg_ir::scalar::Angle::new(0.0).expect("angle"),
            cadmpeg_ir::scalar::Angle::new(1.0).expect("angle"),
        ),
    ] {
        assert!(
            crate::decode::with_service_context(|ctx| ProfileEntity::new(
                ctx,
                geometry.expect("finite inputs"),
                false
            ))
            .expect("construct the profile entity")
            .is_none()
        );
    }
}

#[test]
fn line_arc_intersect_treats_both_sides_of_tangent_as_touch() {
    let arc = ([0.0, 0.0], 1.0, 0.0, std::f64::consts::PI);
    for y in [1.0 + 1.0e-12, 1.0 - 1.0e-12] {
        assert!(
            super::line_arc_intersect([[-2.0, y], [2.0, y]], arc, 1.0e-9, [None, None]),
            "expected tangent hit at y={y}"
        );
        assert!(
            !super::line_arc_intersect(
                [[-2.0, y], [2.0, y]],
                arc,
                1.0e-9,
                [Some([0.0, 1.0]), None]
            ),
            "expected permitted tangent endpoint to be ignored at y={y}"
        );
    }
}

#[test]
fn arcs_intersect_treats_both_sides_of_tangent_as_touch() {
    let first = ([0.0, 0.0], 1.0, -0.5, 1.0);
    for center_x in [2.0 + 1.0e-12, 2.0 - 1.0e-12] {
        let second = ([center_x, 0.0], 1.0, std::f64::consts::PI - 0.5, 1.0);
        assert!(
            super::arcs_intersect(first, second, 1.0e-9, [None, None]),
            "expected tangent hit at center_x={center_x}"
        );
        assert!(
            !super::arcs_intersect(first, second, 1.0e-9, [Some([1.0, 0.0]), None]),
            "expected permitted tangent contact to be ignored at center_x={center_x}"
        );
    }
}
