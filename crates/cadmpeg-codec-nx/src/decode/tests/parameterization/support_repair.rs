// SPDX-License-Identifier: Apache-2.0
//! Decode-owner unit tests.

use super::{
    assert_neutral_model_is_valid, decode_two_support_ext11_intersection, edit_support_sides,
    support_sides, two_point_chart_request,
};
use cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::math::Point2;
use cadmpeg_parasolid::xt::carrier::support_uv::{
    invalidate_inconsistent_support_uv, SerializedSupportUv,
};

fn edit_first_nurbs_lane(
    sides: &mut [IntcurveSupportSide; 2],
    change: impl FnOnce(&mut PcurveNurbs),
) {
    let Some(support) = sides[0].pcurve.as_mut() else {
        panic!("NURBS support lane");
    };
    let PcurveGeometry::Nurbs { nurbs } = &mut support.geometry else {
        panic!("NURBS support lane");
    };
    change(nurbs);
}

#[test]
fn a_support_lane_whose_solved_value_equals_the_null_value_is_complete() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut result = decode_two_support_ext11_intersection();
        result.ir_mut().geometry.procedural_curves[0].edit_definition(|definition| {
            edit_support_sides(definition, |sides| {
                edit_first_nurbs_lane(sides, |nurbs| {
                    nurbs
                        .try_map_control_points(|pole_index, point| {
                            if pole_index == 1 {
                                cadmpeg_ir::units::FinitePoint2::new(Point2::new(
                                    cadmpeg_parasolid::xt::driver::MISSING_TOLERANCE,
                                    cadmpeg_parasolid::xt::driver::MISSING_TOLERANCE,
                                ))
                                .ok_or(())
                            } else {
                                Ok(point)
                            }
                        })
                        .unwrap();
                });
            });
        });
        let stated_lane = support_sides(&result)[0].pcurve.clone();
        let pending = two_point_chart_request(&result, SerializedSupportUv::default());

        cadmpeg_parasolid::xt::carrier::support_uv::complete_support_uv(
            geometry_ctx,
            &mut result.ir_mut(),
            &pending,
        )
        .unwrap();

        assert!(stated_lane.is_some());
        assert_eq!(support_sides(&result)[0].pcurve, stated_lane);
    });
}

#[test]
fn analytic_uv_completion_replaces_a_finite_mismatched_support_lane() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut result = decode_two_support_ext11_intersection();
        result.ir_mut().geometry.procedural_curves[0].edit_definition(|definition| {
            edit_support_sides(definition, |sides| {
                edit_first_nurbs_lane(sides, |nurbs| {
                    nurbs
                        .try_map_control_points(|_, point| {
                            let point = point.get();
                            cadmpeg_ir::units::FinitePoint2::new(Point2::new(
                                point.u + 100.0,
                                point.v,
                            ))
                            .ok_or(())
                        })
                        .unwrap();
                });
            });
        });
        let pending = two_point_chart_request(&result, SerializedSupportUv::default());

        invalidate_inconsistent_support_uv(geometry_ctx, &mut result.ir_mut(), &pending)
            .expect("evaluation stays within session limits");
        cadmpeg_parasolid::xt::carrier::support_uv::complete_support_uv(
            geometry_ctx,
            &mut result.ir_mut(),
            &pending,
        )
        .unwrap();

        assert_neutral_model_is_valid(&result);
    });
}
