// SPDX-License-Identifier: Apache-2.0
//! Multi-component intersection candidates and FC14 axis selection.

use crate::vecmath::unit_length;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

use crate::decode::analytic::edges::{conic_frame, nonperiodic_conic_parameter, ConicFrame};
use crate::decode::analytic::equations::{
    circle_parameters, intersect_plane_with_circle, CarrierEquation,
};
use crate::plane::PlaneEquation;
use crate::vecmath::dot;

use cadmpeg_core::decode::exactly_one;

use super::intersection_candidates::Component;
use super::intersections::carrier_intersection_components;

const EPS_ON_CURVE: f64 = 1.0e-7;
const EPS_AXIS_COMPONENT: f64 = 1.0e-10;
const EPS_CENTER_AGREEMENT: f64 = 1.0e-9;

pub(in super::super) fn intersect_plane_with_carrier_components(
    plane: PlaneEquation,
    first: CarrierEquation,
    second: CarrierEquation,
) -> Vec<[f64; 3]> {
    let mut intersections = Vec::new();
    for (geometry, _) in carrier_intersection_components(first, second) {
        let Some((center, axis, radius)) = circle_parameters(&geometry) else {
            continue;
        };
        for point in intersect_plane_with_circle(plane, center, axis, radius) {
            intersections.push(point);
        }
    }
    intersections
}

pub(in super::super) fn curve_contains_points(
    geometry: &CurveGeometry,
    points: [[f64; 3]; 2],
) -> bool {
    curve_contains_points_impl(geometry, points, EPS_ON_CURVE, false)
}

pub(in super::super) fn curve_contains_stored_sample(
    geometry: &CurveGeometry,
    points: [[f64; 3]; 2],
    tolerance: f64,
) -> bool {
    curve_contains_points_impl(geometry, points, tolerance, true)
}

fn curve_contains_points_impl(
    geometry: &CurveGeometry,
    points: [[f64; 3]; 2],
    tolerance: f64,
    position_relative: bool,
) -> bool {
    match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) => {
            let origin = line_curve.origin().get();
            let origin = [origin.x, origin.y, origin.z];
            let direction = unit_length(line_curve.direction());
            points.into_iter().all(|point| {
                let relative: [f64; 3] = std::array::from_fn(|index| point[index] - origin[index]);
                let residual = <[f64; 3]>::from(
                    cadmpeg_ir::math::Vector3::from(relative)
                        .cross(cadmpeg_ir::math::Vector3::from(direction)),
                );
                let scale = if position_relative {
                    point.into_iter().map(f64::abs).fold(1.0, f64::max)
                } else {
                    1.0
                };
                let distance = residual[0].hypot(residual[1]).hypot(residual[2]);
                distance.is_finite() && distance <= tolerance * scale
            })
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)) => {
            let Some(ConicFrame {
                origin: center,
                normal,
                x_axis,
                y_axis,
                scales: radii,
                ..
            }) = conic_frame(geometry).filter(|frame| frame.is_periodic())
            else {
                return false;
            };
            points.into_iter().all(|point| {
                let relative: [f64; 3] = std::array::from_fn(|index| point[index] - center[index]);
                let mut scale = radii.into_iter().fold(1.0, f64::max);
                if position_relative {
                    scale = scale.max(point.into_iter().map(f64::abs).fold(1.0, f64::max));
                }
                let x = dot(relative, x_axis) / radii[0];
                let y = dot(relative, y_axis) / radii[1];
                let radial_ok = if position_relative {
                    let norm = x.hypot(y);
                    let major = radii[0].max(radii[1]);
                    norm.is_finite() && ((norm - 1.0).abs() * major) <= tolerance * scale
                } else {
                    x.mul_add(x, y * y).is_finite()
                        && (x.mul_add(x, y * y) - 1.0).abs() <= tolerance
                };
                dot(relative, normal).abs() <= tolerance * scale && radial_ok
            })
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Parabola(_)) => points
            .into_iter()
            .all(|point| nonperiodic_conic_parameter(geometry, point).is_some()),
        CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(_)) => points
            .into_iter()
            .all(|point| nonperiodic_conic_parameter(geometry, point).is_some()),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) if position_relative => {
            let poles = nurbs.control_points();
            let weights = nurbs.weights().map(|values| {
                values
                    .into_iter()
                    .map(cadmpeg_ir::scalar::NonZeroReal::get)
                    .collect::<Vec<_>>()
            });
            points.into_iter().all(|point| {
                let scale = point.into_iter().map(f64::abs).fold(1.0, f64::max);
                let bound = tolerance * scale;
                bound.is_finite()
                    && cadmpeg_ir::eval::nurbs_contains_point(
                        nurbs.degree(),
                        nurbs.knots().as_slice(),
                        poles.len(),
                        |index| poles.get(index).map(|p| p.get().into()),
                        weights.as_deref(),
                        point,
                        bound,
                    ) == Some(true)
            })
        }
        _ => false,
    }
}

/// The one candidate, of those through `points` where these are known.
pub(in super::super) fn resolve_curve_candidates(
    candidates: impl IntoIterator<Item = Component>,
    points: Option<[[f64; 3]; 2]>,
) -> Option<Component> {
    exactly_one(candidates.into_iter().filter(|(geometry, _)| {
        points.is_none_or(|points| curve_contains_points(geometry, points))
    }))
}

pub(in super::super) fn fc14_held_coordinate(
    coordinates: &[crate::curve::FcCurveCoordinates],
    curve_id: u32,
) -> Option<f64> {
    let record = exactly_one(
        coordinates
            .iter()
            .filter(|record| record.curve_id == curve_id && record.subtype == 0x14),
    )?;
    let mut tokens = record
        .tokens
        .iter()
        .filter(|token| token.raw.first() == Some(&0x2d));
    let first = tokens.next()?;
    (first.value_mm.is_finite()
        && tokens.clone().count() >= 3
        && tokens.all(|token| token.raw == first.raw && token.value_mm == first.value_mm))
    .then_some(first.value_mm)
}

pub(in super::super) fn select_fc14_axis_coordinate_candidate(
    candidates: impl IntoIterator<Item = Component>,
    held_coordinate: f64,
) -> Option<Component> {
    exactly_one(candidates.into_iter().filter(|(geometry, tag)| {
        if *tag != "coaxial_cone_cylinder_secant_circle" {
            return false;
        }
        let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) = geometry else {
            return false;
        };
        let center = circle_curve.center().get();
        let axis = circle_curve.frame().axis().as_raw();
        let axis = [axis.x, axis.y, axis.z];
        let Some(axis_index) = axis.iter().enumerate().find_map(|(index, value)| {
            ((value.abs() - 1.0).abs() <= EPS_AXIS_COMPONENT).then_some(index)
        }) else {
            return false;
        };
        if axis
            .iter()
            .enumerate()
            .any(|(index, value)| index != axis_index && value.abs() > EPS_AXIS_COMPONENT)
        {
            return false;
        }
        let center = [center.x, center.y, center.z];
        let scale = center[axis_index].abs().max(held_coordinate.abs()).max(1.0);
        (center[axis_index] - held_coordinate).abs() <= EPS_CENTER_AGREEMENT * scale
    }))
}

#[cfg(test)]
mod tests {
    use super::{curve_contains_points, CarrierEquation, CurveGeometry, SolvedCurveGeometry};
    use crate::decode::analytic::equations::{ConeEquation, SphereEquation};
    use crate::plane::PlaneEquation;
    use cadmpeg_ir::math::{Point3, Vector3};

    fn cone_sphere_circle_carriers() -> (CarrierEquation, CarrierEquation) {
        let cone = ConeEquation::new(
            [0.0; 3],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            2.0,
            1.0,
            std::f64::consts::FRAC_PI_4,
        )
        .expect("valid test cone");
        let sphere = SphereEquation {
            center: [0.0; 3],
            ref_direction: [1.0, 0.0, 0.0],
            radius: 2.0_f64.sqrt(),
        };
        (CarrierEquation::Cone(cone), CarrierEquation::Sphere(sphere))
    }

    #[test]
    fn plane_carrier_component_intersections_meet_the_carrier_circle_once() {
        let (cone, sphere) = cone_sphere_circle_carriers();
        let plane = PlaneEquation {
            origin: [0.0; 3],
            normal: [1.0, 0.0, 0.0],
        };
        let points = super::intersect_plane_with_carrier_components(plane, cone, sphere);
        assert!(points.contains(&[0.0, -1.0, -1.0]));
        assert!(points.contains(&[0.0, 1.0, -1.0]));
        assert_eq!(points.len(), 2, "each point once: {points:?}");
    }

    #[test]
    fn audit_regression_line_membership_ignores_along_line_origin() {
        let line = |x| {
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    Point3::new(x, 0., 0.),
                    Vector3::new(1., 0., 0.),
                )
                .expect("valid X-axis carrier"),
            ))
        };
        for origin in [0., 1e8] {
            assert!(!curve_contains_points(
                &line(origin),
                [[1e8, 1., 0.], [1e8 + 1., 1., 0.]]
            ));
            assert!(curve_contains_points(
                &line(origin),
                [[1e8, 0., 0.], [1e8 + 1., 0., 0.]]
            ));
        }
    }

    #[test]
    fn stored_sample_circle_check_uses_linear_scale_relative_radial_tolerance() {
        let circle = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(100.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .expect("circle fixture"),
        ));
        let within_linear_scale = [105.000_5, 0.0, 0.0];
        let outside_linear_scale = [105.005, 0.0, 0.0];
        assert!(super::curve_contains_stored_sample(
            &circle,
            [within_linear_scale; 2],
            1.0e-5
        ));
        assert!(!super::curve_contains_stored_sample(
            &circle,
            [outside_linear_scale; 2],
            1.0e-5
        ));
        assert!(!curve_contains_points(&circle, [within_linear_scale; 2]));
    }

    #[test]
    fn stored_sample_nurbs_check_accepts_on_curve_and_rejects_off_curve_points() {
        let curve = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial {
                    points: vec![
                        Point3::new(0.0, 0.0, 0.0),
                        Point3::new(5.0, 10.0, 0.0),
                        Point3::new(10.0, 0.0, 0.0),
                    ],
                },
                false,
            )
            .expect("quadratic NURBS fixture"),
        ));
        let on_curve = [5.0, 5.0, 0.0];
        let off_curve = [5.0, 5.01, 0.0];
        assert!(super::curve_contains_stored_sample(
            &curve,
            [on_curve; 2],
            1.0e-5
        ));
        assert!(!super::curve_contains_stored_sample(
            &curve,
            [off_curve; 2],
            1.0e-5
        ));
        assert!(!curve_contains_points(&curve, [on_curve; 2]));
    }
}
