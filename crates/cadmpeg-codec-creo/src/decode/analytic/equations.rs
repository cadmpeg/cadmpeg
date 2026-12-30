// SPDX-License-Identifier: Apache-2.0
//! Carrier equation types and vector/quadric/conic algebra.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::{ConeSurface, CylinderSurface};
use cadmpeg_ir::geometry::revolved::{RevolvedForm, RevolvedProfile};
use cadmpeg_ir::geometry::section::{
    plane_cone, plane_cylinder, CylinderSection, CylinderSectionLimits,
};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;

use crate::decode::quadratic::{cancellation_bound, real_roots, Coefficient, QuadraticRoots};
use crate::plane::PlaneEquation;
use crate::vecmath::{dot, normalize, unit_direction};

use super::planes::point_on_carrier;

const EPS_PLANE_CIRCLE_PARALLEL: f64 = 1.0e-9;
const EPS_PLANE_RESIDUAL: f64 = 1.0e-6;
const EPS_PARAM_UNIQUE: f64 = 1.0e-7;
const EPS_AGREE: f64 = 1.0e-9;
const EPS_ORTHO: f64 = 1.0e-10;
const EPS_NEAR_ZERO: f64 = 1.0e-12;
const EPS_PERPENDICULAR_SINE: f64 = 1.414_213_562_373_095e-5;

const F64_EXPONENT_MASK: u64 = 0x7ff0_0000_0000_0000;

#[derive(Clone, Copy)]
pub(in crate::decode) struct CylinderEquation {
    pub(in crate::decode) origin: [f64; 3],
    pub(in crate::decode) axis: [f64; 3],
    pub(in crate::decode) ref_direction: [f64; 3],
    pub(in crate::decode) radius: f64,
}

impl From<&CylinderSurface> for CylinderEquation {
    fn from(surface: &CylinderSurface) -> Self {
        let frame = surface.frame();
        Self {
            origin: surface.origin().get().into(),
            axis: (*frame.axis().as_raw()).into(),
            ref_direction: (*frame.reference().as_raw()).into(),
            radius: surface.radius().get(),
        }
    }
}

impl From<&crate::surface::PositionalCylinderFrame> for CylinderEquation {
    fn from(frame: &crate::surface::PositionalCylinderFrame) -> Self {
        Self {
            origin: frame.frame().origin(),
            axis: frame.frame().axis(),
            ref_direction: frame.frame().ref_direction(),
            radius: frame.radius().get(),
        }
    }
}

impl CylinderEquation {
    /// Whether two stored cylinders have the same oriented frame, radius, and
    /// axis line within `tolerance` (relative to coordinate and radius scale).
    pub(in crate::decode) fn same_oriented_frame(&self, other: &Self, tolerance: f64) -> bool {
        let close = |a: [f64; 3], b: [f64; 3]| {
            a.into_iter()
                .zip(b)
                .all(|(l, r)| (l - r).abs() <= tolerance * l.abs().max(r.abs()).max(1.0))
        };
        let (Some(axis), Some(other_axis)) =
            (unit_direction(self.axis), unit_direction(other.axis))
        else {
            return false;
        };
        let (Some(ref_dir), Some(other_ref)) = (
            unit_direction(self.ref_direction),
            unit_direction(other.ref_direction),
        ) else {
            return false;
        };
        let scale = self
            .origin
            .into_iter()
            .chain(other.origin)
            .map(f64::abs)
            .fold(1.0, f64::max);
        let radius_scale = self.radius.abs().max(other.radius.abs()).max(1.0);
        close((*axis.as_raw()).into(), (*other_axis.as_raw()).into())
            && close((*ref_dir.as_raw()).into(), (*other_ref.as_raw()).into())
            && (self.radius - other.radius).abs() <= tolerance * radius_scale
            && parallel::lines(
                (Point3::from(self.origin), axis),
                (Point3::from(other.origin), other_axis),
                tolerance,
            )
            .is_some_and(|(sense, distance)| {
                sense == cadmpeg_ir::topology::Sense::Forward && distance <= tolerance * scale
            })
    }

    /// Whether two stored cylinders are one: their radii agree and their axes
    /// are one line.
    pub(in crate::decode) fn is_same(&self, other: &Self) -> bool {
        let (Some(axis), Some(other_axis)) =
            (unit_direction(self.axis), unit_direction(other.axis))
        else {
            return false;
        };
        let within = EPS_AGREE
            * self
                .origin
                .into_iter()
                .chain(other.origin)
                .chain([self.radius, other.radius])
                .map(f64::abs)
                .fold(1.0, f64::max);
        (self.radius - other.radius).abs() <= within
            && parallel::lines(
                (Point3::from(self.origin), axis),
                (Point3::from(other.origin), other_axis),
                EPS_AGREE,
            )
            .is_some_and(|(_, distance)| distance <= within)
    }

    pub(in crate::decode) fn section(
        self,
        plane: PlaneEquation,
    ) -> Option<(CylinderSection, UnitVector3)> {
        let axis = unit_direction(self.axis)?;
        let section = plane_cylinder(
            plane.directed()?,
            (Point3::from(self.origin), axis),
            self.radius,
            CylinderSectionLimits {
                parallel: EPS_ORTHO,
                perpendicular: EPS_PERPENDICULAR_SINE,
                contact: EPS_AGREE,
            },
        )?;
        Some((section, axis))
    }
}

#[derive(Clone, Copy)]
pub(in crate::decode) struct ConeEquation {
    origin: [f64; 3],
    axis: [f64; 3],
    ref_direction: [f64; 3],
    radius: f64,
    ratio: f64,
    half_angle: f64,
}

impl ConeEquation {
    pub(in crate::decode) fn new(
        origin: [f64; 3],
        axis: [f64; 3],
        ref_direction: [f64; 3],
        radius: f64,
        ratio: f64,
        half_angle: f64,
    ) -> Option<Self> {
        (radius.is_finite()
            && ratio.is_finite()
            && ratio > 0.0
            && (0.0..std::f64::consts::FRAC_PI_2).contains(&half_angle))
        .then_some(Self {
            origin,
            axis,
            ref_direction,
            radius,
            ratio,
            half_angle,
        })
    }
    pub(in crate::decode) const fn origin(self) -> [f64; 3] {
        self.origin
    }
    pub(in crate::decode) const fn axis(self) -> [f64; 3] {
        self.axis
    }
    pub(in crate::decode) const fn ref_direction(self) -> [f64; 3] {
        self.ref_direction
    }
    pub(in crate::decode) const fn radius(self) -> f64 {
        self.radius
    }
    pub(in crate::decode) const fn ratio(self) -> f64 {
        self.ratio
    }
    pub(in crate::decode) const fn half_angle(self) -> f64 {
        self.half_angle
    }

    pub(in crate::decode) fn section(self, plane: PlaneEquation) -> Option<SolvedCurveGeometry> {
        let cone = ConeSurface::try_new(
            Point3::from(self.origin),
            *unit_direction(self.axis)?.as_raw(),
            *unit_direction(self.ref_direction)?.as_raw(),
            self.radius,
            self.ratio,
            self.half_angle,
        )
        .ok()?;
        plane_cone(plane.directed()?, &cone, EPS_PERPENDICULAR_SINE)
    }
}

pub(in crate::decode) fn circular_cone(cone: ConeEquation) -> bool {
    (cone.ratio - 1.0).abs() <= EPS_NEAR_ZERO
}

#[derive(Clone, Copy)]
pub(in crate::decode) struct SphereEquation {
    pub(in crate::decode) center: [f64; 3],
    pub(in crate::decode) ref_direction: [f64; 3],
    pub(in crate::decode) radius: f64,
}

#[derive(Clone, Copy)]
pub(in crate::decode) struct TorusEquation {
    pub(in crate::decode) center: [f64; 3],
    pub(in crate::decode) axis: [f64; 3],
    pub(in crate::decode) ref_direction: [f64; 3],
    pub(in crate::decode) major_radius: f64,
    pub(in crate::decode) minor_radius: f64,
}

#[derive(Clone, Copy)]
pub(in crate::decode) enum CarrierEquation {
    Plane(PlaneEquation),
    Cylinder(CylinderEquation),
    Cone(ConeEquation),
    Sphere(SphereEquation),
    Torus(TorusEquation),
}

impl CarrierEquation {
    pub(super) fn kind_str(&self) -> &'static str {
        match self {
            Self::Plane(_) => "plane",
            Self::Cylinder(_) => "cylinder",
            Self::Cone(_) => "cone",
            Self::Sphere(_) => "sphere",
            Self::Torus(_) => "torus",
        }
    }

    /// The form of a carrier that turns about an axis. The axis of a sphere is
    /// any axis through its center.
    pub(in crate::decode) fn revolved_form(self) -> Option<RevolvedForm> {
        let ruled = |radius, slope, ratio| RevolvedProfile::Ruled {
            radius,
            slope,
            ratio,
        };
        let circular = |offset, radius| RevolvedProfile::Circular { offset, radius };
        let (origin, axis, reference, profile) = match self {
            Self::Plane(_) => return None,
            Self::Cylinder(cylinder) => (
                cylinder.origin,
                unit_direction(cylinder.axis)?,
                cylinder.ref_direction,
                ruled(cylinder.radius, 0.0, 1.0),
            ),
            Self::Cone(cone) => (
                cone.origin,
                unit_direction(cone.axis)?,
                cone.ref_direction,
                ruled(cone.radius, cone.half_angle.tan(), cone.ratio),
            ),
            Self::Sphere(sphere) => (
                sphere.center,
                UnitVector3::Z_AXIS,
                sphere.ref_direction,
                circular(0.0, sphere.radius),
            ),
            Self::Torus(torus) => (
                torus.center,
                unit_direction(torus.axis)?,
                torus.ref_direction,
                circular(torus.major_radius, torus.minor_radius),
            ),
        };
        let x = (axis.perpendicular_direction(reference.into()))
            .unwrap_or_else(|| axis.derived_reference());
        let (x, z) = (*x.as_raw(), *axis.as_raw());
        Some(RevolvedForm {
            origin: origin.into(),
            x,
            y: z.cross(x),
            z,
            profile,
        })
    }

    pub(in crate::decode) fn distance_and_radius(
        self,
        point: [f64; 3],
    ) -> Option<(f64, Option<f64>)> {
        let point = Point3::from(point);
        if let Self::Plane(plane) = self {
            let (origin, normal) = plane.directed()?;
            let distance = point.vector_from(origin).dot(*normal.as_raw());
            return Some((distance, None));
        }
        let form = self.revolved_form()?;
        let radius = match form.profile {
            RevolvedProfile::Ruled { radius, slope, .. } => {
                let height = point.vector_from(form.origin).dot(form.z);
                let computed = form.radius_at(height).abs().max(radius);
                if slope == 0.0 {
                    computed
                } else {
                    let extent = point.x.abs().max(point.y.abs()).max(point.z.abs());
                    let extent = if radius == 0.0 {
                        extent.max(1.0)
                    } else {
                        extent
                    };
                    computed.max(CONE_APEX_RADIUS_SHARE * extent)
                }
            }
            RevolvedProfile::Circular { offset, radius } => radius.max(offset),
        };
        Some((form.signed_distance(point)?, Some(radius)))
    }
}

/// The share of its coordinates that a point at the apex of a cone has for a radius, so that a
/// tolerance on the radius leaves room for the rounding of the point.
const CONE_APEX_RADIUS_SHARE: f64 = 1.0e-2;

#[derive(Clone, Copy)]
struct QuadricEquation {
    matrix: [[f64; 3]; 3],
    linear: [f64; 3],
    constant: f64,
}

/// A conic in the chart coordinates `u` and `v`.
///
/// Every coefficient is a sum of products of the restricted surface's or
/// curve's own coefficients, so each one carries the magnitudes of those
/// products beside its value. That is what lets both constructors state zero
/// where a sum cancels inside its rounding bound, and what lets `conic_v_roots`
/// hand `real_roots` the `vv` error bar rather than the value alone.
#[derive(Clone, Copy)]
pub(super) struct PlaneConicEquation {
    pub(super) uu: Coefficient,
    pub(super) uv: Coefficient,
    pub(super) vv: Coefficient,
    pub(super) u: Coefficient,
    pub(super) v: Coefficient,
    pub(super) constant: Coefficient,
}

fn matrix_vector(matrix: [[f64; 3]; 3], vector: [f64; 3]) -> [f64; 3] {
    matrix.map(|row| dot(row, vector))
}

fn outer_product(left: [f64; 3], right: [f64; 3]) -> [[f64; 3]; 3] {
    left.map(|left| right.map(|right| left * right))
}

fn abs_dot(left: [f64; 3], right: [f64; 3]) -> f64 {
    left.iter()
        .zip(right)
        .map(|(left, right)| (left * right).abs())
        .sum()
}

fn carrier_quadric(carrier: CarrierEquation) -> Option<QuadricEquation> {
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    match carrier {
        CarrierEquation::Cylinder(cylinder) => {
            let axis = normalize(cylinder.axis)?;
            if !cylinder.radius.is_finite() || cylinder.radius <= 0.0 {
                return None;
            }
            let axis_projection = outer_product(axis, axis);
            let matrix = std::array::from_fn(|row| {
                std::array::from_fn(|column| identity[row][column] - axis_projection[row][column])
            });
            let matrix_origin = matrix_vector(matrix, cylinder.origin);
            Some(QuadricEquation {
                matrix,
                linear: matrix_origin.map(|value| -2.0 * value),
                constant: dot(cylinder.origin, matrix_origin) - cylinder.radius * cylinder.radius,
            })
        }
        CarrierEquation::Cone(cone) => {
            let axis = normalize(cone.axis)?;
            let x_axis = normalize(cone.ref_direction)?;
            if dot(axis, x_axis).abs() > EPS_ORTHO {
                return None;
            }
            let y_axis = <[f64; 3]>::from(
                cadmpeg_ir::math::Vector3::from(axis)
                    .cross(cadmpeg_ir::math::Vector3::from(x_axis)),
            );
            let slope = cone.half_angle.tan();
            let x_projection = outer_product(x_axis, x_axis);
            let y_projection = outer_product(y_axis, y_axis);
            let axis_projection = outer_product(axis, axis);
            let ratio_squared = cone.ratio * cone.ratio;
            let matrix = std::array::from_fn(|row| {
                std::array::from_fn(|column| {
                    x_projection[row][column] + y_projection[row][column] / ratio_squared
                        - slope * slope * axis_projection[row][column]
                })
            });
            let matrix_origin = matrix_vector(matrix, cone.origin);
            let radius_slope = cone.radius * slope;
            Some(QuadricEquation {
                matrix,
                linear: std::array::from_fn(|index| {
                    -2.0 * matrix_origin[index] - 2.0 * radius_slope * axis[index]
                }),
                constant: dot(cone.origin, matrix_origin)
                    + 2.0 * radius_slope * dot(axis, cone.origin)
                    - cone.radius * cone.radius,
            })
        }
        CarrierEquation::Sphere(sphere) => {
            if !sphere.radius.is_finite() || sphere.radius <= 0.0 {
                return None;
            }
            Some(QuadricEquation {
                matrix: identity,
                linear: sphere.center.map(|value| -2.0 * value),
                constant: dot(sphere.center, sphere.center) - sphere.radius * sphere.radius,
            })
        }
        CarrierEquation::Plane(_) | CarrierEquation::Torus(_) => None,
    }
}

fn restrict_quadric_to_plane(
    quadric: QuadricEquation,
    origin: [f64; 3],
    u_axis: [f64; 3],
    v_axis: [f64; 3],
) -> PlaneConicEquation {
    let matrix_origin = matrix_vector(quadric.matrix, origin);
    let matrix_u = matrix_vector(quadric.matrix, u_axis);
    let matrix_v = matrix_vector(quadric.matrix, v_axis);
    PlaneConicEquation {
        uu: Coefficient::summed(dot(u_axis, matrix_u), abs_dot(u_axis, matrix_u)),
        uv: Coefficient::summed(2.0 * dot(u_axis, matrix_v), 2.0 * abs_dot(u_axis, matrix_v)),
        vv: Coefficient::summed(dot(v_axis, matrix_v), abs_dot(v_axis, matrix_v)),
        u: Coefficient::summed(
            2.0 * dot(u_axis, matrix_origin) + dot(quadric.linear, u_axis),
            2.0 * abs_dot(u_axis, matrix_origin) + abs_dot(quadric.linear, u_axis),
        ),
        v: Coefficient::summed(
            2.0 * dot(v_axis, matrix_origin) + dot(quadric.linear, v_axis),
            2.0 * abs_dot(v_axis, matrix_origin) + abs_dot(quadric.linear, v_axis),
        ),
        constant: Coefficient::summed(
            dot(origin, matrix_origin) + dot(quadric.linear, origin) + quadric.constant,
            abs_dot(origin, matrix_origin)
                + abs_dot(quadric.linear, origin)
                + quadric.constant.abs(),
        ),
    }
}

pub(in crate::decode) fn solve_planes(planes: &[PlaneEquation]) -> Option<[f64; 3]> {
    for first in 0..planes.len() {
        let Some(second_start) = first.checked_add(1_usize) else {
            continue;
        };
        for second in second_start..planes.len() {
            let Some(third_start) = second.checked_add(1_usize) else {
                continue;
            };
            for third in third_start..planes.len() {
                let a = planes[first];
                let b = planes[second];
                let c = planes[third];
                let b_cross_c = <[f64; 3]>::from(
                    cadmpeg_ir::math::Vector3::from(b.normal)
                        .cross(cadmpeg_ir::math::Vector3::from(c.normal)),
                );
                let determinant = dot(a.normal, b_cross_c);
                if determinant.abs() <= EPS_AGREE {
                    continue;
                }
                let distances = [
                    dot(a.normal, a.origin),
                    dot(b.normal, b.origin),
                    dot(c.normal, c.origin),
                ];
                let c_cross_a = <[f64; 3]>::from(
                    cadmpeg_ir::math::Vector3::from(c.normal)
                        .cross(cadmpeg_ir::math::Vector3::from(a.normal)),
                );
                let a_cross_b = <[f64; 3]>::from(
                    cadmpeg_ir::math::Vector3::from(a.normal)
                        .cross(cadmpeg_ir::math::Vector3::from(b.normal)),
                );
                let point = [0, 1, 2].map(|axis| {
                    (distances[0] * b_cross_c[axis]
                        + distances[1] * c_cross_a[axis]
                        + distances[2] * a_cross_b[axis])
                        / determinant
                });
                if point.iter().all(|value| value.is_finite())
                    && planes.iter().all(|plane| {
                        let scale = point
                            .into_iter()
                            .chain(plane.origin)
                            .map(f64::abs)
                            .fold(1.0, f64::max);
                        (dot(plane.normal, point) - dot(plane.normal, plane.origin)).abs()
                            <= EPS_PLANE_RESIDUAL.max(EPS_NEAR_ZERO * scale)
                    })
                {
                    return Some(point);
                }
            }
        }
    }
    None
}

pub(super) fn intersect_two_planes_with_quadric(
    first: PlaneEquation,
    second: PlaneEquation,
    carrier: CarrierEquation,
) -> Vec<[f64; 3]> {
    let Some(line) = first.line_with(second) else {
        return Vec::new();
    };
    let line_origin = <[f64; 3]>::from(line.origin().get());
    let direction = <[f64; 3]>::from(*line.direction().as_raw());
    let Some(quadric) = carrier_quadric(carrier) else {
        return Vec::new();
    };
    let matrix_origin = matrix_vector(quadric.matrix, line_origin);
    let matrix_direction = matrix_vector(quadric.matrix, direction);
    let quadratic = Coefficient::summed(
        dot(direction, matrix_direction),
        abs_dot(direction, matrix_direction),
    );
    let linear = Coefficient::summed(
        2.0 * dot(line_origin, matrix_direction) + dot(quadric.linear, direction),
        2.0 * abs_dot(line_origin, matrix_direction) + abs_dot(quadric.linear, direction),
    );
    let constant = Coefficient::summed(
        dot(line_origin, matrix_origin) + dot(quadric.linear, line_origin) + quadric.constant,
        abs_dot(line_origin, matrix_origin)
            + abs_dot(quadric.linear, line_origin)
            + quadric.constant.abs(),
    );
    let mut points = Vec::new();
    for point in real_roots(quadratic, linear, constant)
        .into_iter()
        .map(|parameter| {
            std::array::from_fn(|index| line_origin[index] + parameter * direction[index])
        })
        .filter(|point| {
            point.iter().all(|value| value.is_finite())
                && point_on_carrier(*point, CarrierEquation::Plane(first))
                && point_on_carrier(*point, CarrierEquation::Plane(second))
                && point_on_carrier(*point, carrier)
        })
    {
        points.push(point);
    }
    points
}

fn polynomial_value(coefficients: &[f64], parameter: f64) -> f64 {
    coefficients.iter().rev().fold(0.0, |value, coefficient| {
        value.mul_add(parameter, *coefficient)
    })
}

fn operation_rounding_bound(value: f64) -> f64 {
    f64::EPSILON * value.abs() + f64::from_bits(1)
}

fn inflate_positive_bound(value: f64) -> f64 {
    value + cancellation_bound(value) + f64::from_bits(1)
}

fn polynomial_value_and_bound(coefficients: &[BoundedCoefficient], parameter: f64) -> (f64, f64) {
    coefficients
        .iter()
        .rev()
        .fold((0.0, 0.0), |(value, bound), coefficient| {
            let next_value = value.mul_add(parameter, coefficient.value);
            let propagated = bound.mul_add(parameter.abs(), coefficient.bound);
            (
                next_value,
                inflate_positive_bound(propagated + operation_rounding_bound(next_value)),
            )
        })
}

fn polynomial_value_bound(coefficients: &[BoundedCoefficient], parameter: f64) -> f64 {
    let magnitude = parameter.abs();
    let (coefficient_error, evaluation_terms, _) = coefficients.iter().fold(
        (0.0, 0.0, 1.0),
        |(coefficient_error, evaluation_terms, power), coefficient| {
            (
                coefficient.bound.mul_add(power, coefficient_error),
                coefficient.value.abs().mul_add(power, evaluation_terms),
                power * magnitude,
            )
        },
    );
    coefficient_error + cancellation_bound(evaluation_terms)
}

fn polynomial_interval_value_bound(
    coefficients: &[BoundedCoefficient],
    parameter: f64,
    parameter_error: f64,
) -> f64 {
    let (_, mut bound) = polynomial_value_and_bound(coefficients, parameter);
    let mut derivative = Vec::new();
    derivative.extend_from_slice(coefficients);
    let mut parameter_error_power = 1.0;
    let mut factorial = 1.0;
    for order in 1..coefficients.len() {
        let mut next_derivative = Vec::new();
        next_derivative.extend(derivative.iter().enumerate().skip(1).map(
            |(power, coefficient)| {
                let Ok(power) = u32::try_from(power) else {
                    return BoundedCoefficient {
                        value: f64::INFINITY,
                        bound: f64::INFINITY,
                    };
                };
                let factor = f64::from(power);
                let value = coefficient.value * factor;
                BoundedCoefficient {
                    value,
                    bound: inflate_positive_bound(
                        coefficient.bound * factor + operation_rounding_bound(value),
                    ),
                }
            },
        ));
        derivative = next_derivative;
        let Ok(order) = u32::try_from(order) else {
            return f64::INFINITY;
        };
        parameter_error_power *= parameter_error;
        factorial *= f64::from(order);
        let (derivative_value, derivative_bound) =
            polynomial_value_and_bound(&derivative, parameter);
        let term = inflate_positive_bound(
            (derivative_value.abs() + derivative_bound) * parameter_error_power / factorial,
        );
        bound = inflate_positive_bound(bound + term);
    }
    bound
}

fn polynomial_sign(coefficients: &[BoundedCoefficient], parameter: f64) -> Option<bool> {
    let (value, bound) = polynomial_value_and_bound(coefficients, parameter);
    (value.is_finite() && bound.is_finite() && value.abs() > bound)
        .then_some(value.is_sign_positive())
}

fn polynomial_is_exactly_zero(coefficients: &[BoundedCoefficient], parameter: f64) -> bool {
    if coefficients
        .iter()
        .any(|coefficient| coefficient.bound != 0.0)
    {
        return false;
    }
    let mut value = 0.0;
    for coefficient in coefficients.iter().rev() {
        let parameter_magnitude = parameter.abs();
        let parameter_bits = parameter_magnitude.to_bits();
        let parameter_exponent = parameter_bits & F64_EXPONENT_MASK;
        let parameter_fraction = parameter_bits & !F64_EXPONENT_MASK;
        let parameter_is_power_of_two = parameter_magnitude.is_finite()
            && if parameter_exponent == 0 {
                parameter_fraction.is_power_of_two()
            } else {
                parameter_fraction == 0
            };
        if value != 0.0 && parameter != 0.0 && !parameter_is_power_of_two {
            return false;
        }
        let product = value * parameter;
        if !product.is_finite()
            || (value != 0.0 && parameter != 0.0 && product / parameter != value)
        {
            return false;
        }
        let sum = product + coefficient.value;
        if !sum.is_finite() {
            return false;
        }
        let product_part = sum - coefficient.value;
        let coefficient_part = sum - product_part;
        if (product - product_part) + (coefficient.value - coefficient_part) != 0.0 {
            return false;
        }
        value = sum;
    }
    value == 0.0
}

#[derive(Clone, Copy)]
struct BoundedCoefficient {
    value: f64,
    bound: f64,
}

/// The factor on a coefficient's term magnitudes that bounds its distance from
/// the exact coefficient.
///
/// A product in either polynomial built for `real_polynomial_roots` — the
/// conic resultant and the torus line polynomial — has at most four factors,
/// and each factor is within one `cancellation_bound` of its own exact value,
/// so the bars contribute at most four times that bound against the product of
/// the term magnitudes. The construction's own rounding is three
/// multiplications and at most four additions on each product's path, which is
/// `7 u` against the bound's `128 u`; products of two bars are smaller again by
/// that same ratio. The fifth multiple covers both.
const POLYNOMIAL_ERROR_FACTOR: f64 = 5.0;

#[derive(Clone, Copy)]
struct PolynomialRoot {
    value: f64,
    error: f64,
    /// The error of `value` as the point of the bisection or division that gave
    /// it. It differs from `error` for a station that is not certified as a root.
    position_error: f64,
    stationary: bool,
    multiple: bool,
}

/// Return finite certified roots and derivative-station candidates in ascending order.
///
/// The degree is stated by each leading coefficient against its own bound: a
/// coefficient inside that bound is the rounding residue of a cancellation and
/// the polynomial is of lower degree. A residue kept as a leading coefficient
/// states roots of order `1 / residue` that no exact polynomial has; a real
/// leading coefficient dropped loses the roots it carries.
fn real_polynomial_roots(
    ctx: &DecodeContext<'_>,
    coefficients: &[BoundedCoefficient],
) -> Result<Vec<PolynomialRoot>, CodecError> {
    let _depth = ctx.enter_nested("creo polynomial root recursion")?;
    let largest = coefficients
        .iter()
        .map(|coefficient| coefficient.value.abs())
        .fold(0.0, f64::max);
    if largest == 0.0 || !largest.is_finite() {
        return Ok(Vec::new());
    }
    // Division by the power of two at the largest coefficient is exact. The
    // largest quotient remains below two for a normal coefficient and below
    // one when every coefficient is subnormal, so the normalization cannot
    // overflow and does not discard a coefficient's significand.
    let normal_scale = f64::from_bits(largest.to_bits() & F64_EXPONENT_MASK);
    let scale = if normal_scale == 0.0 {
        f64::MIN_POSITIVE
    } else {
        normal_scale
    };
    let mut scaled = Vec::new();
    scaled.extend(coefficients.iter().map(|coefficient| BoundedCoefficient {
        value: coefficient.value / scale,
        bound: coefficient.bound / scale,
    }));
    while scaled.len() > 1
        && scaled
            .last()
            .is_some_and(|coefficient| coefficient.value.abs() <= coefficient.bound)
    {
        scaled.pop();
    }
    let Some(degree) = scaled.len().checked_sub(1_usize) else {
        return Ok(Vec::new());
    };
    if degree == 0 {
        return Ok(Vec::new());
    }
    let mut coefficients = Vec::new();
    coefficients.extend(scaled.iter().map(|coefficient| coefficient.value));
    if degree == 1 {
        // The pop loop stopped because the leading coefficient is outside its
        // own bound, so the difference below is positive. The exact root is
        // `-(c0 + e0)/(c1 + e1)` for some `|e| <= bound`, which is within
        // `(b0 + |root| b1)/(|c1| - b1)` of the stated one, and the division
        // itself rounds once.
        let value = -coefficients[0] / coefficients[1];
        let error = (scaled[0].bound + value.abs() * scaled[1].bound)
            / (coefficients[1].abs() - scaled[1].bound)
            + cancellation_bound(value);
        let roots = vec![PolynomialRoot {
            value,
            error,
            position_error: error,
            stationary: false,
            multiple: false,
        }];
        return Ok(roots);
    }
    let mut derivative = Vec::new();
    for (power, coefficient) in scaled.iter().enumerate().skip(1) {
        let Some(power) = cadmpeg_core::convert::f64_from_index(power) else {
            return Err(CodecError::malformed(
                "Creo polynomial power cannot be represented exactly",
            ));
        };
        derivative.push(BoundedCoefficient {
            value: coefficient.value * power,
            bound: coefficient.bound * power,
        });
    }
    let leading = coefficients[degree].abs() - scaled[degree].bound;
    let bound = 1.0
        + scaled[..degree]
            .iter()
            .map(|coefficient| coefficient.value.abs() + coefficient.bound)
            .fold(0.0, f64::max)
            / leading;
    let mut derivative_roots = real_polynomial_roots(ctx, &derivative)?;
    derivative_roots
        .retain(|root| root.value.is_finite() && root.value > -bound && root.value < bound);
    for root in &mut derivative_roots {
        root.stationary = true;
    }
    let mut derivative_values = Vec::new();
    derivative_values.extend(derivative.iter().map(|coefficient| coefficient.value));
    let mut roots = Vec::new();
    let mut gap_lower = -bound;
    let mut gap_lower_sign = polynomial_sign(&scaled, gap_lower);
    let mut gaps = Vec::new();
    for station in derivative_roots {
        let station_lower = station.value - station.error;
        let station_upper = station.value + station.error;
        if gap_lower < station_lower {
            gaps.push((
                gap_lower,
                gap_lower_sign,
                station_lower,
                polynomial_sign(&scaled, station_lower),
            ));
        }
        let (station_value, _) = polynomial_value_and_bound(&scaled, station.value);
        let station_value_bound =
            polynomial_interval_value_bound(&scaled, station.value, station.error);
        let station_lower_sign = polynomial_sign(&scaled, station_lower);
        let station_upper_sign = polynomial_sign(&scaled, station_upper);
        let certified_crossing = station_lower_sign
            .zip(station_upper_sign)
            .is_some_and(|(lower, upper)| lower != upper);
        let certified_touch =
            station_lower_sign
                .zip(station_upper_sign)
                .is_some_and(|(lower, upper)| {
                    lower == upper
                        && if lower {
                            station_value + station_value_bound <= 0.0
                        } else {
                            station_value - station_value_bound >= 0.0
                        }
                });
        let certified_multiple = polynomial_is_exactly_zero(&scaled, station.value)
            && polynomial_is_exactly_zero(&derivative, station.value);
        if certified_crossing || certified_touch || certified_multiple {
            roots.push(PolynomialRoot {
                multiple: certified_multiple,
                ..station
            });
        } else if station_value.is_finite()
            && station_value_bound.is_finite()
            && station_value.abs() <= station_value_bound
        {
            roots.push(PolynomialRoot {
                error: (station.value + bound)
                    .abs()
                    .max((bound - station.value).abs()),
                multiple: false,
                ..station
            });
        }
        gap_lower = gap_lower.max(station_upper);
        gap_lower_sign = polynomial_sign(&scaled, gap_lower);
    }
    gaps.push((
        gap_lower,
        gap_lower_sign,
        bound,
        polynomial_sign(&scaled, bound),
    ));
    for (mut lower, lower_sign, mut upper, upper_sign) in gaps {
        let (Some(mut lower_sign), Some(upper_sign)) = (lower_sign, upper_sign) else {
            continue;
        };
        if lower_sign == upper_sign {
            continue;
        }
        let complete_lower = lower;
        let complete_upper = upper;
        for _ in 0..80 {
            let midpoint = 0.5 * (lower + upper);
            let midpoint_sign = polynomial_sign(&scaled, midpoint)
                .unwrap_or_else(|| polynomial_value(&coefficients, midpoint).is_sign_positive());
            if lower_sign == midpoint_sign {
                lower = midpoint;
                lower_sign = midpoint_sign;
            } else {
                upper = midpoint;
            }
        }
        let value = 0.5 * (lower + upper);
        let derivative_value = polynomial_value(&derivative_values, value).abs();
        let derivative_error = polynomial_value_bound(&derivative, value);
        let coefficient_error = if derivative_value > derivative_error {
            polynomial_value_bound(&scaled, value) / (derivative_value - derivative_error)
        } else {
            (value - complete_lower).max(complete_upper - value)
        };
        let error = (0.5 * (upper - lower).abs())
            .max(coefficient_error)
            .max(cancellation_bound(value));
        roots.push(PolynomialRoot {
            value,
            error,
            position_error: error,
            stationary: false,
            multiple: false,
        });
    }
    roots
        .as_mut_slice()
        .sort_by(|left, right| left.value.total_cmp(&right.value));
    Ok(roots)
}

fn polynomial_product(
    ctx: &DecodeContext<'_>,
    first: &[f64],
    second: &[f64],
) -> Result<Vec<f64>, CodecError> {
    let Some(count) = first
        .len()
        .checked_add(second.len())
        .and_then(|len| len.checked_sub(1))
    else {
        return Ok(Vec::new());
    };
    let mut product = ctx.alloc_filled(count, 0.0, "creo polynomial product")?;
    for (first_power, first_coefficient) in first.iter().enumerate() {
        for (second_power, second_coefficient) in second.iter().enumerate() {
            let slot = first_power
                .checked_add(second_power)
                .ok_or_else(|| CodecError::malformed("Creo polynomial product degree overflow"))?;
            let entry = product.get_mut(slot).ok_or_else(|| {
                CodecError::malformed("Creo polynomial product index out of bounds")
            })?;
            *entry += first_coefficient * second_coefficient;
        }
    }
    Ok(product)
}

const QUARTIC_RESULTANT_PERMUTATIONS: [([usize; 4], f64); 24] = [
    ([0, 1, 2, 3], 1.0),
    ([0, 1, 3, 2], -1.0),
    ([0, 2, 1, 3], -1.0),
    ([0, 2, 3, 1], 1.0),
    ([0, 3, 1, 2], 1.0),
    ([0, 3, 2, 1], -1.0),
    ([1, 0, 2, 3], -1.0),
    ([1, 0, 3, 2], 1.0),
    ([1, 2, 0, 3], 1.0),
    ([1, 2, 3, 0], -1.0),
    ([1, 3, 0, 2], -1.0),
    ([1, 3, 2, 0], 1.0),
    ([2, 0, 1, 3], 1.0),
    ([2, 0, 3, 1], -1.0),
    ([2, 1, 0, 3], -1.0),
    ([2, 1, 3, 0], 1.0),
    ([2, 3, 0, 1], 1.0),
    ([2, 3, 1, 0], -1.0),
    ([3, 0, 1, 2], -1.0),
    ([3, 0, 2, 1], 1.0),
    ([3, 1, 0, 2], 1.0),
    ([3, 1, 2, 0], -1.0),
    ([3, 2, 0, 1], -1.0),
    ([3, 2, 1, 0], 1.0),
];

/// A fixed coefficient slice for one Sylvester matrix entry.
#[derive(Clone, Copy)]
struct SylvesterEntry {
    coefficients: [f64; 3],
    len: usize,
}

impl SylvesterEntry {
    fn as_slice(&self) -> &[f64] {
        &self.coefficients[..self.len]
    }
}

/// The Sylvester matrix of the two conics read as quadratics in v, with each
/// entry taken from its coefficient by `entry`.
///
/// Four entries are the shape's own zeros rather than a polynomial that
/// happens to vanish, so they are `None` and the permutations that select them
/// contribute nothing. That is what bounds the determinant's degree: a
/// permutation with no `None` takes column 3 from row 1 or row 3 and column 0
/// from row 0 or row 2, which leaves eight permutations, each of total degree
/// four. The permutations that do select a `None` reach total degree five.
fn sylvester_matrix(
    first: PlaneConicEquation,
    second: PlaneConicEquation,
    entry: impl Fn(Coefficient) -> f64,
) -> [[Option<SylvesterEntry>; 4]; 4] {
    let zero = None;
    let first_y2 = SylvesterEntry {
        coefficients: [entry(first.vv), 0.0, 0.0],
        len: 1,
    };
    let first_y = SylvesterEntry {
        coefficients: [entry(first.v), entry(first.uv), 0.0],
        len: 2,
    };
    let first_constant = SylvesterEntry {
        coefficients: [entry(first.constant), entry(first.u), entry(first.uu)],
        len: 3,
    };
    let second_y2 = SylvesterEntry {
        coefficients: [entry(second.vv), 0.0, 0.0],
        len: 1,
    };
    let second_y = SylvesterEntry {
        coefficients: [entry(second.v), entry(second.uv), 0.0],
        len: 2,
    };
    let second_constant = SylvesterEntry {
        coefficients: [entry(second.constant), entry(second.u), entry(second.uu)],
        len: 3,
    };
    [
        [Some(first_y2), Some(first_y), Some(first_constant), zero],
        [zero, Some(first_y2), Some(first_y), Some(first_constant)],
        [Some(second_y2), Some(second_y), Some(second_constant), zero],
        [zero, Some(second_y2), Some(second_y), Some(second_constant)],
    ]
}

/// The determinant of the Sylvester matrix as a polynomial in u.
///
/// `sign` is the identity for the determinant itself and `f64::abs` for the
/// sum of the magnitudes of the same products, which is what a matrix of term
/// magnitudes folds to.
///
/// The length of the returned vector is the degree the construction reaches
/// plus one. It is stated by the fold rather than allocated ahead of it: each
/// contributing permutation's product extends the determinant to its own
/// length. For two plane conics that length is five, which
/// `conic_resultant_is_a_quartic` pins.
fn sylvester_polynomial(
    ctx: &DecodeContext<'_>,
    matrix: &[[Option<SylvesterEntry>; 4]; 4],
    sign: impl Fn(f64) -> f64,
) -> Result<Vec<f64>, CodecError> {
    let mut determinant = Vec::new();
    for (permutation, permutation_sign) in QUARTIC_RESULTANT_PERMUTATIONS {
        if (0..4).any(|row| matrix[row][permutation[row]].is_none()) {
            continue;
        }
        let mut term = ctx.alloc_filled(1, 1.0, "creo polynomial identity")?;
        for factor in (0..4).filter_map(|row| {
            matrix[row][permutation[row]]
                .as_ref()
                .map(SylvesterEntry::as_slice)
        }) {
            term = polynomial_product(ctx, &term, factor)?;
        }
        if determinant.len() < term.len() {
            determinant.resize(term.len(), 0.0);
        }
        for (entry, coefficient) in determinant.iter_mut().zip(term) {
            *entry += sign(permutation_sign) * coefficient;
        }
    }
    Ok(determinant)
}

fn conic_resultant(
    ctx: &DecodeContext<'_>,
    first: PlaneConicEquation,
    second: PlaneConicEquation,
) -> Result<Vec<BoundedCoefficient>, CodecError> {
    let values = sylvester_polynomial(
        ctx,
        &sylvester_matrix(first, second, Coefficient::stated),
        |sign| sign,
    )?;
    let terms = sylvester_polynomial(
        ctx,
        &sylvester_matrix(first, second, Coefficient::terms),
        f64::abs,
    )?;
    let mut result = Vec::new();
    for (value, terms) in values.into_iter().zip(terms) {
        result.push(BoundedCoefficient {
            value,
            bound: POLYNOMIAL_ERROR_FACTOR * cancellation_bound(terms),
        });
    }
    Ok(result)
}

fn plane_conic_value(conic: PlaneConicEquation, u: f64, v: f64) -> f64 {
    conic.uu.stated() * u * u
        + conic.uv.stated() * u * v
        + conic.vv.stated() * v * v
        + conic.u.stated() * u
        + conic.v.stated() * v
        + conic.constant.stated()
}

#[derive(Clone, Copy)]
struct RefinedParameters {
    point: [f64; 2],
    correction: Option<[f64; 2]>,
}

fn plane_conic_terms(conic: PlaneConicEquation, u: f64, v: f64) -> f64 {
    conic.uu.terms() * u * u
        + conic.uv.terms() * (u * v).abs()
        + conic.vv.terms() * v * v
        + conic.u.terms() * u.abs()
        + conic.v.terms() * v.abs()
        + conic.constant.terms()
}

fn plane_conic_value_bound(conic: PlaneConicEquation, u: f64, v: f64) -> f64 {
    2.0 * cancellation_bound(plane_conic_terms(conic, u, v))
}

fn plane_conic_gradient(conic: PlaneConicEquation, u: f64, v: f64) -> ([f64; 2], [f64; 2]) {
    (
        [
            2.0 * conic.uu.stated() * u + conic.uv.stated() * v + conic.u.stated(),
            conic.uv.stated() * u + 2.0 * conic.vv.stated() * v + conic.v.stated(),
        ],
        [
            2.0 * conic.uu.terms() * u.abs() + conic.uv.terms() * v.abs() + conic.u.terms(),
            conic.uv.terms() * u.abs() + 2.0 * conic.vv.terms() * v.abs() + conic.v.terms(),
        ],
    )
}

fn product_difference_bound(values: [f64; 4], bounds: [f64; 4]) -> f64 {
    let [first, second, third, fourth] = values;
    let [first_bound, second_bound, third_bound, fourth_bound] = bounds;
    first.abs() * second_bound
        + second.abs() * first_bound
        + first_bound * second_bound
        + third.abs() * fourth_bound
        + fourth.abs() * third_bound
        + third_bound * fourth_bound
        + cancellation_bound((first * second).abs() + (third * fourth).abs())
}

struct NewtonSystem {
    values: [f64; 2],
    value_bounds: [f64; 2],
    jacobian: [[f64; 2]; 2],
    jacobian_bounds: [[f64; 2]; 2],
}

const REFINEMENT_STEPS: usize = 12;

fn newton_refine(
    system: impl Fn(f64, f64) -> NewtonSystem,
    mut u: f64,
    mut v: f64,
) -> RefinedParameters {
    let mut correction = None;
    for _ in 0..REFINEMENT_STEPS {
        let NewtonSystem {
            values: [first_value, second_value],
            value_bounds: [first_bound, second_bound],
            jacobian: [[first_u, first_v], [second_u, second_v]],
            jacobian_bounds: [[bound_first_u, bound_first_v], [bound_second_u, bound_second_v]],
        } = system(u, v);
        let determinant = first_u.mul_add(second_v, -(first_v * second_u));
        let determinant_bound = product_difference_bound(
            [first_u, second_v, first_v, second_u],
            [bound_first_u, bound_second_v, bound_first_v, bound_second_u],
        );
        if determinant.abs() <= determinant_bound {
            break;
        }
        let numerator_u = first_v.mul_add(second_value, -(first_value * second_v));
        let numerator_v = first_value.mul_add(second_u, -(first_u * second_value));
        let numerator_u_bound = product_difference_bound(
            [first_v, second_value, first_value, second_v],
            [bound_first_v, second_bound, first_bound, bound_second_v],
        );
        let numerator_v_bound = product_difference_bound(
            [first_value, second_u, first_u, second_value],
            [first_bound, bound_second_u, bound_first_u, second_bound],
        );
        let delta_u = numerator_u / determinant;
        let delta_v = numerator_v / determinant;
        u += delta_u;
        v += delta_v;
        if numerator_u.abs() <= numerator_u_bound && numerator_v.abs() <= numerator_v_bound {
            correction = Some([delta_u.abs(), delta_v.abs()]);
            break;
        }
    }
    RefinedParameters {
        point: [u, v],
        correction,
    }
}

fn plane_conic_residual_bound(conic: PlaneConicEquation, refined: RefinedParameters) -> f64 {
    let [u, v] = refined.point;
    let [correction_u, correction_v] = refined.correction.unwrap_or([0.0, 0.0]);
    let (_, [gradient_u, gradient_v]) = plane_conic_gradient(conic, u, v);
    plane_conic_value_bound(conic, u, v)
        + gradient_u * correction_u
        + gradient_v * correction_v
        + conic.uu.terms() * correction_u * correction_u
        + conic.uv.terms() * correction_u * correction_v
        + conic.vv.terms() * correction_v * correction_v
}

fn plane_conic_pair_system(
    first: PlaneConicEquation,
    second: PlaneConicEquation,
    u: f64,
    v: f64,
) -> NewtonSystem {
    let (first_gradient, first_terms) = plane_conic_gradient(first, u, v);
    let (second_gradient, second_terms) = plane_conic_gradient(second, u, v);
    NewtonSystem {
        values: [
            plane_conic_value(first, u, v),
            plane_conic_value(second, u, v),
        ],
        value_bounds: [
            plane_conic_value_bound(first, u, v),
            plane_conic_value_bound(second, u, v),
        ],
        jacobian: [first_gradient, second_gradient],
        jacobian_bounds: [
            first_terms.map(cancellation_bound),
            second_terms.map(cancellation_bound),
        ],
    }
}

fn refine_plane_conic_intersection(
    first: PlaneConicEquation,
    second: PlaneConicEquation,
    u: f64,
    v: f64,
) -> RefinedParameters {
    newton_refine(|u, v| plane_conic_pair_system(first, second, u, v), u, v)
}

/// The pair `first = 0` and `first_u second_v - first_v second_u = 0`, whose
/// root is a contact of the two conics.
///
/// Where the two conics touch they share a point and their gradients are
/// parallel, so the second equation holds there and the pair states the contact
/// as a simple root — which the pair of conics itself does not, because a
/// contact is a double root of both the resultant and the Jacobian. The second
/// equation's derivatives are exact in the conics' coefficients: the second
/// derivatives of a conic are its quadratic coefficients.
fn plane_conic_tangency_system(
    first: PlaneConicEquation,
    second: PlaneConicEquation,
    u: f64,
    v: f64,
) -> NewtonSystem {
    let (first_gradient, first_terms) = plane_conic_gradient(first, u, v);
    let (second_gradient, second_terms) = plane_conic_gradient(second, u, v);
    let [first_u, first_v] = first_gradient;
    let [second_u, second_v] = second_gradient;
    let [first_u_bound, first_v_bound] = first_terms.map(cancellation_bound);
    let [second_u_bound, second_v_bound] = second_terms.map(cancellation_bound);
    let tangency = first_u.mul_add(second_v, -(first_v * second_u));
    let tangency_bound = product_difference_bound(
        [first_u, second_v, first_v, second_u],
        [first_u_bound, second_v_bound, first_v_bound, second_u_bound],
    );
    let tangency_u = 2.0 * first.uu.stated() * second_v + first_u * second.uv.stated()
        - first.uv.stated() * second_u
        - 2.0 * second.uu.stated() * first_v;
    let tangency_v = first.uv.stated() * second_v + 2.0 * second.vv.stated() * first_u
        - 2.0 * first.vv.stated() * second_u
        - second.uv.stated() * first_v;
    let tangency_u_terms = 2.0 * first.uu.terms() * second_v.abs()
        + first_u.abs() * second.uv.terms()
        + first.uv.terms() * second_u.abs()
        + 2.0 * second.uu.terms() * first_v.abs();
    let tangency_v_terms = first.uv.terms() * second_v.abs()
        + 2.0 * second.vv.terms() * first_u.abs()
        + 2.0 * first.vv.terms() * second_u.abs()
        + second.uv.terms() * first_v.abs();
    NewtonSystem {
        values: [plane_conic_value(first, u, v), tangency],
        value_bounds: [plane_conic_value_bound(first, u, v), tangency_bound],
        jacobian: [first_gradient, [tangency_u, tangency_v]],
        jacobian_bounds: [
            [first_u_bound, first_v_bound],
            [
                cancellation_bound(tangency_u_terms),
                cancellation_bound(tangency_v_terms),
            ],
        ],
    }
}

fn refine_plane_conic_tangency(
    first: PlaneConicEquation,
    second: PlaneConicEquation,
    u: f64,
    v: f64,
) -> RefinedParameters {
    newton_refine(
        |u, v| plane_conic_tangency_system(first, second, u, v),
        u,
        v,
    )
}

fn conic_v_roots(conic: PlaneConicEquation, u: f64) -> QuadraticRoots {
    real_roots(
        conic.vv,
        Coefficient::summed(
            conic.uv.stated().mul_add(u, conic.v.stated()),
            u.abs() * conic.uv.terms() + conic.v.terms(),
        ),
        Coefficient::summed(
            conic.uu.stated() * u * u + conic.u.stated() * u + conic.constant.stated(),
            u * u * conic.uu.terms() + u.abs() * conic.u.terms() + conic.constant.terms(),
        ),
    )
}

pub(super) fn common_plane_conic_parameters(
    ctx: &DecodeContext<'_>,
    first: PlaneConicEquation,
    second: PlaneConicEquation,
) -> Result<Vec<[f64; 2]>, CodecError> {
    let resultant = conic_resultant(ctx, first, second)?;
    let mut parameters = Vec::<[f64; 2]>::new();
    for root in real_polynomial_roots(ctx, &resultant)? {
        let u = root.value;
        let first_v_roots = conic_v_roots(first, u);
        let second_v_roots = conic_v_roots(second, u);
        for v in first_v_roots.into_iter().chain(second_v_roots) {
            let mut refined = if root.multiple {
                refine_plane_conic_tangency(first, second, u, v)
            } else {
                refine_plane_conic_intersection(first, second, u, v)
            };
            if refined.correction.is_none() && root.stationary && !root.multiple {
                refined = refine_plane_conic_tangency(first, second, u, v);
            }
            let candidate = refined.point;
            let scale = candidate[0].abs().max(candidate[1].abs()).max(1.0);
            if plane_conic_value(first, candidate[0], candidate[1]).abs()
                <= plane_conic_residual_bound(first, refined)
                && plane_conic_value(second, candidate[0], candidate[1]).abs()
                    <= plane_conic_residual_bound(second, refined)
                && !parameters.iter().any(|known| {
                    (known[0] - candidate[0])
                        .abs()
                        .max((known[1] - candidate[1]).abs())
                        <= EPS_PARAM_UNIQUE * scale
                })
            {
                parameters.push(candidate);
            }
        }
    }
    Ok(parameters)
}

pub(in crate::decode) fn intersect_plane_with_two_quadrics(
    ctx: &DecodeContext<'_>,
    plane: PlaneEquation,
    first: CarrierEquation,
    second: CarrierEquation,
) -> Result<Vec<[f64; 3]>, CodecError> {
    let Some(normal) = normalize(plane.normal) else {
        return Ok(Vec::new());
    };
    let reference_axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let magnitudes = reference_axes.map(|axis| dot(normal, axis).abs());
    let index = if magnitudes[0] <= magnitudes[1] && magnitudes[0] <= magnitudes[2] {
        0
    } else if magnitudes[1] <= magnitudes[2] {
        1
    } else {
        2
    };
    let reference = reference_axes[index];
    let Some(u_axis) = normalize(<[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(normal).cross(cadmpeg_ir::math::Vector3::from(reference)),
    )) else {
        return Ok(Vec::new());
    };
    let v_axis = <[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(normal).cross(cadmpeg_ir::math::Vector3::from(u_axis)),
    );
    let Some(first_quadric) = carrier_quadric(first) else {
        return Ok(Vec::new());
    };
    let Some(second_quadric) = carrier_quadric(second) else {
        return Ok(Vec::new());
    };
    let first_conic = restrict_quadric_to_plane(first_quadric, plane.origin, u_axis, v_axis);
    let second_conic = restrict_quadric_to_plane(second_quadric, plane.origin, u_axis, v_axis);
    let parameters = common_plane_conic_parameters(ctx, first_conic, second_conic)?;
    let mut intersections = Vec::new();
    for [u, v] in parameters {
        let point = std::array::from_fn(|index| {
            plane.origin[index] + u * u_axis[index] + v * v_axis[index]
        });
        if point_on_carrier(point, first) && point_on_carrier(point, second) {
            intersections.push(point);
        }
    }
    Ok(intersections)
}

pub(in crate::decode) fn intersect_two_planes_with_torus(
    ctx: &DecodeContext<'_>,
    first: PlaneEquation,
    second: PlaneEquation,
    torus: TorusEquation,
) -> Result<Vec<[f64; 3]>, CodecError> {
    let Some(line) = first.line_with(second) else {
        return Ok(Vec::new());
    };
    let line_origin = <[f64; 3]>::from(line.origin().get());
    let direction = <[f64; 3]>::from(*line.direction().as_raw());
    let Some(axis) = normalize(torus.axis) else {
        return Ok(Vec::new());
    };
    if torus.major_radius <= 0.0 || torus.minor_radius <= 0.0 {
        return Ok(Vec::new());
    }
    let relative: [f64; 3] = std::array::from_fn(|index| line_origin[index] - torus.center[index]);
    let squared_distance = [dot(relative, relative), 2.0 * dot(relative, direction), 1.0];
    let squared_distance_terms = [
        abs_dot(relative, relative),
        2.0 * abs_dot(relative, direction),
        1.0,
    ];
    let axial = [dot(relative, axis), dot(direction, axis)];
    let axial_terms = [abs_dot(relative, axis), abs_dot(direction, axis)];
    let axial_squared = [
        axial[0] * axial[0],
        2.0 * axial[0] * axial[1],
        axial[1] * axial[1],
    ];
    let axial_squared_terms = [
        axial_terms[0] * axial_terms[0],
        2.0 * axial_terms[0] * axial_terms[1],
        axial_terms[1] * axial_terms[1],
    ];
    let mut shifted_distance = squared_distance;
    shifted_distance[0] +=
        torus.major_radius * torus.major_radius - torus.minor_radius * torus.minor_radius;
    let mut shifted_distance_terms = squared_distance_terms;
    shifted_distance_terms[0] +=
        torus.major_radius * torus.major_radius + torus.minor_radius * torus.minor_radius;
    let mut polynomial = [0.0; 5];
    let mut polynomial_terms = [0.0; 5];
    for (left_power, left) in shifted_distance.into_iter().enumerate() {
        for (right_power, right) in shifted_distance.into_iter().enumerate() {
            let slot = left_power
                .checked_add(right_power)
                .ok_or_else(|| CodecError::malformed("Creo torus polynomial degree overflow"))?;
            let entry = polynomial.get_mut(slot).ok_or_else(|| {
                CodecError::malformed("Creo torus polynomial index out of bounds")
            })?;
            *entry += left * right;
            let term_entry = polynomial_terms.get_mut(slot).ok_or_else(|| {
                CodecError::malformed("Creo torus polynomial term index out of bounds")
            })?;
            *term_entry += shifted_distance_terms[left_power] * shifted_distance_terms[right_power];
        }
    }
    let radial_scale = 4.0 * torus.major_radius * torus.major_radius;
    for power in 0..=2 {
        polynomial[power] -= radial_scale * (squared_distance[power] - axial_squared[power]);
        polynomial_terms[power] +=
            radial_scale * (squared_distance_terms[power] + axial_squared_terms[power]);
    }
    let polynomial = std::array::from_fn::<_, 5, _>(|power| BoundedCoefficient {
        value: polynomial[power],
        bound: POLYNOMIAL_ERROR_FACTOR * cancellation_bound(polynomial_terms[power]),
    });
    let mut points = Vec::new();
    for root in real_polynomial_roots(ctx, &polynomial)? {
        let point = std::array::from_fn(|index| {
            let offset = root.value * direction[index];
            let coordinate = line_origin[index] + offset;
            let coordinate_bound = direction[index].abs() * root.position_error
                + cancellation_bound(line_origin[index].abs() + offset.abs());
            if coordinate.abs() <= coordinate_bound {
                return 0.0;
            }
            coordinate
        });
        if point_on_carrier(point, CarrierEquation::Torus(torus)) {
            points.push(point);
        }
    }
    Ok(points)
}

pub(in crate::decode) fn intersect_plane_with_circle(
    plane: PlaneEquation,
    center: [f64; 3],
    circle_axis: [f64; 3],
    radius: PositiveLength,
) -> Vec<[f64; 3]> {
    let (Some(plane_normal), Some(circle_normal)) =
        (normalize(plane.normal), normalize(circle_axis))
    else {
        return Vec::new();
    };
    let direction = <[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(plane_normal)
            .cross(cadmpeg_ir::math::Vector3::from(circle_normal)),
    );
    let sine = direction[0].hypot(direction[1]).hypot(direction[2]);
    if sine <= EPS_PLANE_CIRCLE_PARALLEL {
        return Vec::new();
    }
    let radius = radius.get();
    let direction = direction.map(|value| value / sine);
    let radial_direction = <[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(circle_normal)
            .cross(cadmpeg_ir::math::Vector3::from(direction)),
    );
    let relative = std::array::from_fn(|index| plane.origin[index] - center[index]);
    let distance = dot(plane_normal, relative) / sine;
    // Match `line_circle_intersections`/`half_chord`'s tangency band so
    // `a_plane_inside_the_tangency_band_states_one_point` keeps its
    // `1 * EPSILON` (touch) vs `16 * EPSILON` (secant/miss) boundary rather
    // than widening to the parallel-normal sine tolerance `EPS_PLANE_CIRCLE_PARALLEL`.
    let contact = 4.5 * f64::EPSILON * radius;
    let parameters = match cadmpeg_ir::numeric::planar::line_circle_contacts(
        Point2::new(distance, 0.0),
        Point2::new(distance, radius),
        Point2::new(0.0, 0.0),
        radius,
        contact,
    ) {
        cadmpeg_ir::numeric::planar::LineCircleContacts::None => return Vec::new(),
        cadmpeg_ir::numeric::planar::LineCircleContacts::Touch(parameter, _) => {
            [parameter.get(), parameter.get()]
        }
        cadmpeg_ir::numeric::planar::LineCircleContacts::Crossings(hits) => {
            hits.map(|(parameter, _)| parameter.get())
        }
    };
    let nearest: [f64; 3] =
        std::array::from_fn(|index| center[index] + distance * radial_direction[index]);
    let mut points = Vec::new();
    for parameter in parameters {
        let signed_chord = parameter * radius;
        let point = std::array::from_fn(|index| nearest[index] + signed_chord * direction[index]);
        if point.iter().all(|value| value.is_finite()) && !points.contains(&point) {
            points.push(point);
        }
    }
    points
}

pub(in crate::decode) fn circle_parameters(
    geometry: &CurveGeometry,
) -> Option<([f64; 3], [f64; 3], PositiveLength)> {
    let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) = geometry else {
        return None;
    };
    let center = circle_curve.center().get();
    let axis = circle_curve.frame().axis().as_raw();
    let radius = circle_curve.radius();
    Some((
        [center.x, center.y, center.z],
        [axis.x, axis.y, axis.z],
        radius,
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        BoundedCoefficient, CarrierEquation, ConeEquation, CylinderEquation, PlaneConicEquation,
        SphereEquation, TorusEquation,
    };
    use crate::decode::quadratic::Coefficient;
    use crate::plane::PlaneEquation;
    use cadmpeg_ir::scalar::PositiveLength;
    use std::f64::consts::FRAC_PI_2;

    const ORIGIN: [f64; 3] = [1.0, 2.0, 3.0];
    const AXIS: [f64; 3] = [0.0, 0.0, 1.0];
    const REF_DIRECTION: [f64; 3] = [1.0, 0.0, 0.0];

    fn polynomial_roots(coefficients: &[BoundedCoefficient]) -> Vec<super::PolynomialRoot> {
        crate::decode::with_service_context(|ctx| super::real_polynomial_roots(ctx, coefficients))
            .expect("polynomial roots admitted")
    }

    fn cone(radius: f64, ratio: f64, half_angle: f64) -> Option<ConeEquation> {
        ConeEquation::new(ORIGIN, AXIS, REF_DIRECTION, radius, ratio, half_angle)
    }

    /// A conic whose six coefficients are all nonzero, so no permutation of the
    /// Sylvester matrix drops out through a coefficient that happens to vanish.
    fn dense_conic(coefficients: [f64; 6]) -> PlaneConicEquation {
        let [uu, uv, vv, u, v, constant] = coefficients.map(Coefficient::single);
        PlaneConicEquation {
            uu,
            uv,
            vv,
            u,
            v,
            constant,
        }
    }

    #[test]
    fn a_revolved_form_is_perpendicular_for_the_near_parallel_pair() {
        let s = 1.0 / 3.0_f64.sqrt();
        let form = CarrierEquation::Cylinder(CylinderEquation {
            origin: ORIGIN,
            axis: [s, s, s],
            ref_direction: [s + 2.0e-9, s, s],
            radius: 1.0,
        })
        .revolved_form()
        .expect("a cylinder has a revolved form");
        let dot = form.z.dot(form.x).abs();
        assert!(dot <= 1.0e-15, "|dot| = {dot}");
    }

    #[test]
    fn plane_pair_line_meets_a_sphere_at_two_points() {
        let first = PlaneEquation {
            origin: [0.0; 3],
            normal: [1.0, 0.0, 0.0],
        };
        let second = PlaneEquation {
            origin: [0.0; 3],
            normal: [0.0, 1.0, 0.0],
        };
        let sphere = CarrierEquation::Sphere(SphereEquation {
            center: [0.0; 3],
            ref_direction: [1.0, 0.0, 0.0],
            radius: 1.0,
        });
        assert_eq!(
            super::intersect_two_planes_with_quadric(first, second, sphere),
            [[0.0, 0.0, -1.0], [0.0, 0.0, 1.0]]
        );
    }

    #[test]
    fn polynomial_roots_keep_exact_coefficients_during_normalization() {
        let roots = polynomial_roots(&[
            BoundedCoefficient {
                value: 6.0,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: -5.0,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: 1.0,
                bound: 0.0,
            },
        ]);

        assert_eq!(roots.len(), 2);
        assert_eq!(roots[0].value, 2.0);
        assert_eq!(roots[1].value, 3.0);
    }

    #[test]
    fn polynomial_roots_admit_only_even_roots_stated_by_the_arithmetic() {
        let no_roots = polynomial_roots(&[
            BoundedCoefficient {
                value: 5.0e-12,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: 0.0,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: 1.0,
                bound: 0.0,
            },
        ]);
        assert!(no_roots.is_empty());

        let roots = polynomial_roots(&[
            BoundedCoefficient {
                value: 1.0,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: -2.0,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: 1.0,
                bound: 0.0,
            },
        ]);
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].value, 1.0);
        assert!(roots[0].error <= super::cancellation_bound(1.0));
    }

    #[test]
    fn polynomial_roots_bound_an_uncertain_derivative_station() {
        let roots = polynomial_roots(&[
            BoundedCoefficient {
                value: 0.0,
                bound: 1.0,
            },
            BoundedCoefficient {
                value: 0.0,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: 1.0,
                bound: 0.0,
            },
        ]);

        assert_eq!(roots.len(), 1);
        assert!(roots[0].error > roots[0].position_error);
        assert!(!roots[0].multiple);
        assert!(
            (roots[0].value - roots[0].error..=roots[0].value + roots[0].error).contains(&-1.0)
        );
        assert!((roots[0].value - roots[0].error..=roots[0].value + roots[0].error).contains(&1.0));
    }

    #[test]
    fn polynomial_roots_keep_distinct_roots_closer_than_a_fixed_relative_band() {
        const SECOND_ROOT: f64 = 5.0e-8;
        let roots = polynomial_roots(&[
            BoundedCoefficient {
                value: 0.0,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: -SECOND_ROOT,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: 1.0,
                bound: 0.0,
            },
        ]);

        assert_eq!(roots.len(), 2);
        for (root, expected) in roots.iter().zip([0.0, SECOND_ROOT]) {
            assert!((root.value - expected).abs() <= root.error);
        }
    }

    #[test]
    fn polynomial_root_intervals_cover_exactly_the_clustered_quartic_roots() {
        let roots = polynomial_roots(&[
            BoundedCoefficient {
                value: 156.982_737_423_565_65,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: -177.398_141_926_765_25,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: 75.175_686_368_480_33,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: -14.158_691_457_556_788,
                bound: 0.0,
            },
            BoundedCoefficient {
                value: 1.0,
                bound: 0.0,
            },
        ]);
        let expected = [
            3.537_110_093_263_118,
            3.538_086_303_440_86,
            3.538_796_911_152_453,
            3.544_698_149_700_357,
        ];

        assert_eq!(roots.len(), expected.len());
        assert!(roots.iter().all(|root| !root.multiple));
        assert!(expected
            .iter()
            .all(|expected_root| roots.iter().any(|root| {
                (root.value - root.error..=root.value + root.error).contains(expected_root)
            })));
        assert!(roots
            .iter()
            .all(|root| expected.iter().any(|expected_root| {
                (root.value - root.error..=root.value + root.error).contains(expected_root)
            })));
    }

    #[test]
    fn conic_resultant_is_a_quartic() {
        // The Sylvester matrix of two plane conics read as quadratics in v
        // carries four structural zeros. Every permutation that avoids them has
        // total degree four, so the resultant has five coefficients however
        // dense the conics are.
        let resultant = crate::decode::with_service_context(|ctx| {
            super::conic_resultant(
                ctx,
                dense_conic([1.0, 2.0, 3.0, 5.0, 7.0, 11.0]),
                dense_conic([13.0, -3.0, 2.0, -17.0, 4.0, -6.0]),
            )
        })
        .expect("conic resultant");

        assert_eq!(resultant.len(), 5);
        assert!(resultant[4].value != 0.0);
    }

    #[test]
    fn numerical_followup_torus_line_keeps_a_coordinate_the_plane_pair_states() {
        const OFFSET: f64 = 1.0e-15;
        const EPS_TEST_TORUS_POINT: f64 = 1.0e-9;
        let offset_plane = PlaneEquation {
            origin: [OFFSET, 0.0, 0.0],
            normal: [1.0, 0.0, 0.0],
        };
        let equatorial_plane = PlaneEquation {
            origin: [0.0, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
        };
        let torus = TorusEquation {
            center: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            ref_direction: [1.0, 0.0, 0.0],
            major_radius: 3.0,
            minor_radius: 1.0,
        };

        let mut points = crate::decode::with_service_context(|ctx| {
            super::intersect_two_planes_with_torus(ctx, offset_plane, equatorial_plane, torus)
        })
        .expect("torus intersections admitted");
        points.sort_by(|left, right| left[1].total_cmp(&right[1]));

        assert_eq!(points.len(), 4);
        for (point, expected) in points.iter().zip([-4.0, -2.0, 2.0, 4.0]) {
            assert_eq!(point[0], OFFSET);
            assert_eq!(point[2], 0.0);
            assert!((point[1] - expected).abs() <= EPS_TEST_TORUS_POINT);
        }
    }

    #[test]
    fn half_angle_outside_the_acute_range_is_rejected() {
        assert!(cone(4.0, 1.5, FRAC_PI_2).is_none());
        assert!(cone(4.0, 1.5, FRAC_PI_2 + 0.25).is_none());
        assert!(cone(4.0, 1.5, -0.25).is_none());
        assert!(cone(4.0, 1.5, f64::NAN).is_none());
    }

    const SMALL_SECTION_CIRCLE_RADIUS: f64 = 1.0e-7;
    #[test]
    fn numerical_seventh_plane_circle_preserves_intersection_multiplicity() {
        for radius in [SMALL_SECTION_CIRCLE_RADIUS, 1.0, 1.0e200] {
            let cut = |x| {
                {
                    super::intersect_plane_with_circle(
                        PlaneEquation {
                            origin: [x, 0.0, 0.0],
                            normal: [1.0, 0.0, 0.0],
                        },
                        [0.0; 3],
                        [0.0, 0.0, 1.0],
                        PositiveLength::new(radius).expect("positive circle radius"),
                    )
                }
            };
            let points = cut(0.0);
            assert_eq!(points.len(), 2);
            assert!(points.contains(&[0.0, radius, 0.0]));
            assert!(points.contains(&[0.0, -radius, 0.0]));
            assert_eq!(cut(radius).len(), 1);
            assert!(cut(2.0 * radius).is_empty());
        }
    }

    const TANGENT_CIRCLE_RADIUS: f64 = 4.0;
    #[test]
    fn a_plane_inside_the_tangency_band_states_one_point() {
        let cut = |offset: f64| {
            {
                super::intersect_plane_with_circle(
                    PlaneEquation {
                        origin: [offset, 0.0, 0.0],
                        normal: [1.0, 0.0, 0.0],
                    },
                    [0.0; 3],
                    [0.0, 0.0, 1.0],
                    PositiveLength::new(TANGENT_CIRCLE_RADIUS).expect("positive circle radius"),
                )
            }
        };
        let last_bit = f64::EPSILON * TANGENT_CIRCLE_RADIUS;
        assert_eq!(cut(TANGENT_CIRCLE_RADIUS), vec![[4.0, 0.0, 0.0]]);
        assert_eq!(
            cut(TANGENT_CIRCLE_RADIUS - last_bit),
            vec![[4.0 - last_bit, 0.0, 0.0]]
        );
        assert_eq!(cut(TANGENT_CIRCLE_RADIUS - 16.0 * last_bit).len(), 2);
        assert!(cut(TANGENT_CIRCLE_RADIUS + 16.0 * last_bit).is_empty());
    }

    #[test]
    fn solve_planes_scales_residual_to_coordinate_magnitude() {
        let target = [1.0e12_f64, 1.3e12, -0.7e12];
        let normals = [[1.0_f64, 0.3, -0.2], [-0.4, 1.0, 0.5], [0.2, -0.7, 1.0]]
            .map(|normal| crate::vecmath::normalize(normal).expect("unit normal"));
        let planes: [PlaneEquation; 3] = std::array::from_fn(|i| {
            let n = normals[i];
            let tangent = [n[1], -n[0], 0.0];
            let shift = [1.0e6, 2.0e6, 3.0e6][i];
            PlaneEquation {
                origin: std::array::from_fn(|k| target[k] + tangent[k] * shift),
                normal: n,
            }
        });
        let solved = super::solve_planes(&planes).expect("large-coordinate plane intersection");
        for (actual, expected) in solved.into_iter().zip(target) {
            assert!((actual - expected).abs() <= 1.0e-9 * expected.abs());
        }
        let mut inconsistent = planes.to_vec();
        inconsistent.push(PlaneEquation {
            origin: [target[0], target[1], target[2] + 1.0e-3 * 1.0e12],
            normal: [0.0, 0.0, 1.0],
        });
        assert!(
            super::solve_planes(&inconsistent).is_none(),
            "plane off by 1e-3 * scale must be rejected"
        );
        let scale = 1.0e6_f64;
        let small_offset = [
            PlaneEquation {
                origin: [scale, 0.0, 0.0],
                normal: [1.0, 0.0, 0.0],
            },
            PlaneEquation {
                origin: [0.0, scale, 0.0],
                normal: [0.0, 1.0, 0.0],
            },
            PlaneEquation {
                origin: [0.0, 0.0, scale],
                normal: [0.0, 0.0, 1.0],
            },
            PlaneEquation {
                origin: [scale, scale, scale + 1.0e-4],
                normal: [0.0, 0.0, 1.0],
            },
        ];
        assert!(
            super::solve_planes(&small_offset).is_none(),
            "plane off by 1e-4 mm at 1e6 mm scale must be rejected"
        );
    }

    #[test]
    fn intersect_plane_with_circle_treats_both_sides_of_tangent_band_as_touch() {
        let radius = 4.0;
        let last_bit = f64::EPSILON * radius;
        for offset in [radius + last_bit, radius - last_bit] {
            let plane = PlaneEquation {
                origin: [offset, 0.0, 0.0],
                normal: [1.0, 0.0, 0.0],
            };
            let points = super::intersect_plane_with_circle(
                plane,
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                PositiveLength::new(radius).expect("radius"),
            );
            assert_eq!(points.len(), 1, "offset={offset}: {points:?}");
        }
    }
}
