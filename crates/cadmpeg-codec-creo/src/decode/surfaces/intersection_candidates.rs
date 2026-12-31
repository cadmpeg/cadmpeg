// SPDX-License-Identifier: Apache-2.0
//! The components of carrier intersections that run along or about an axis.

use crate::vecmath::{add, cross, normalize, scale, sub};
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::revolved::apex_height;
use cadmpeg_ir::geometry::revolved::{RevolvedForm, RevolvedProfile};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::{
    circle_intersections, circle_touch, line_circle_contacts, line_crossing, LineCircleContacts,
};
use cadmpeg_ir::scalar::reference::derive_reference_direction;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::{power_of_two_bound, scale_power_of_two};

use crate::decode::analytic::equations::{
    circular_cone, CarrierEquation, ConeEquation, CylinderEquation, TorusEquation,
};
use crate::plane::PlaneEquation;
use crate::vecmath::dot;

const EPS_APEX_PLANE_ROUNDOFF: f64 = 8.0 * f64::EPSILON;
const EPS_AXIS_ALIGNMENT: f64 = 1.0e-10;
const EPS_AXIS_ORTHO: f64 = 1.0e-10;
const EPS_CONTACT: f64 = 1.0e-9;
const EPS_DETERMINANT: f64 = 1.0e-12;
const EPS_GEOMETRY_AGREEMENT: f64 = 1.0e-9;
const EPS_METRIC_AGREEMENT: f64 = 1.0e-10;
const EPS_PARALLEL_SINE: f64 = 1.0e-12;
const EPS_RADIUS_NONZERO: f64 = 1.0e-12;
const EPS_SLOPE_NONZERO: f64 = 1.0e-12;

/// One component of an intersection, with the name of its construction.
pub(in super::super) type Component = (CurveGeometry, &'static str);

#[derive(Clone, Debug, Default)]
pub(in super::super) enum FixedCandidates<T> {
    #[default]
    Empty,
    One(T),
    Two([T; 2]),
    Three([T; 3]),
    Four([T; 4]),
}

impl<T> FixedCandidates<T> {
    #[cfg(test)]
    pub(in super::super) fn as_slice(&self) -> &[T] {
        self
    }

    fn push(&mut self, value: T) -> bool {
        match std::mem::replace(self, Self::Empty) {
            Self::Empty => *self = Self::One(value),
            Self::One(first) => *self = Self::Two([first, value]),
            Self::Two([first, second]) => *self = Self::Three([first, second, value]),
            Self::Three([first, second, third]) => {
                *self = Self::Four([first, second, third, value]);
            }
            Self::Four(values) => {
                *self = Self::Four(values);
                return false;
            }
        }
        true
    }
}

impl<T> std::ops::Deref for FixedCandidates<T> {
    type Target = [T];

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Empty => &[],
            Self::One(value) => std::slice::from_ref(value),
            Self::Two(values) => values,
            Self::Three(values) => values,
            Self::Four(values) => values,
        }
    }
}

impl<T> FromIterator<T> for FixedCandidates<T> {
    fn from_iter<I: IntoIterator<Item = T>>(source: I) -> Self {
        let mut candidates = Self::Empty;
        for candidate in source {
            let inserted = candidates.push(candidate);
            debug_assert!(inserted, "candidate root bound exceeded");
        }
        candidates
    }
}

impl<T> IntoIterator for FixedCandidates<T> {
    type Item = T;
    type IntoIter = std::iter::Flatten<std::array::IntoIter<Option<T>, 4>>;

    fn into_iter(self) -> Self::IntoIter {
        let slots = match self {
            Self::Empty => [None, None, None, None],
            Self::One(first) => [Some(first), None, None, None],
            Self::Two([first, second]) => [Some(first), Some(second), None, None],
            Self::Three([first, second, third]) => [Some(first), Some(second), Some(third), None],
            Self::Four([first, second, third, fourth]) => {
                [Some(first), Some(second), Some(third), Some(fourth)]
            }
        };
        slots.into_iter().flatten()
    }
}

pub(super) fn line_candidate(
    origin: [f64; 3],
    direction: [f64; 3],
    tag: &'static str,
) -> Option<Component> {
    LineCurve::try_new(Point3::from(origin), Vector3::from(direction))
        .ok()
        .map(|line| (CurveGeometry::Solved(SolvedCurveGeometry::Line(line)), tag))
}

pub(super) fn circle_candidate(
    center: [f64; 3],
    axis: [f64; 3],
    reference: [f64; 3],
    radius: f64,
    tag: &'static str,
) -> Option<Component> {
    Some((
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::from(center),
                Vector3::from(axis),
                Vector3::from(reference),
                radius,
            )
            .ok()?,
        )),
        tag,
    ))
}

/// The figure of a carrier in one plane: across a direction it runs along, or
/// through an axis it turns about, where `v` runs along that axis.
#[derive(Clone, Copy)]
enum Figure {
    Line([Point2; 2]),
    Circle(Point2, f64),
}

impl Figure {
    /// The figure with `u` multiplied. A circle takes only a factor of one or
    /// minus one.
    fn widened(self, factor: f64) -> Self {
        let widen = |point: Point2| Point2::new(factor * point.u, point.v);
        match self {
            Self::Line(ends) => Self::Line(ends.map(widen)),
            Self::Circle(center, radius) => Self::Circle(widen(center), radius),
        }
    }

    /// The points where the figures meet, each with whether they only touch
    /// there. A chord too shallow to tell from a contact is one contact.
    fn meets(self, other: Self) -> FixedCandidates<(Point2, bool)> {
        let contact = |point: FinitePoint2| std::iter::once((point.get(), true)).collect();
        let crossings = |points: [Option<FinitePoint2>; 2]| {
            let points = points.into_iter().flatten();
            points.map(|point| (point.get(), false)).collect()
        };
        match (self, other) {
            (Self::Line([a, b]), Self::Line([c, d])) => {
                crossings([line_crossing(a, b, c, d, EPS_PARALLEL_SINE), None])
            }
            (Self::Line([start, end]), Self::Circle(center, radius))
            | (Self::Circle(center, radius), Self::Line([start, end])) => {
                match line_circle_contacts(start, end, center, radius, EPS_CONTACT) {
                    LineCircleContacts::None => FixedCandidates::default(),
                    LineCircleContacts::Touch(_, point) => contact(point),
                    LineCircleContacts::Crossings(hits) => {
                        crossings(hits.map(|(_, point)| Some(point)))
                    }
                }
            }
            (Self::Circle(first, first_radius), Self::Circle(second, second_radius)) => {
                if (second.u - first.u).hypot(second.v - first.v) <= EPS_CONTACT {
                    return FixedCandidates::default();
                }
                circle_touch(first, first_radius, second, second_radius, EPS_CONTACT).map_or_else(
                    || {
                        crossings(
                            circle_intersections(first, first_radius, second, second_radius)
                                .unwrap_or_default(),
                        )
                    },
                    contact,
                )
            }
        }
    }
}

/// The power of two next above a length. Division by it is exact.
fn length_unit(length: f64) -> Option<f64> {
    Some(scale_power_of_two(1.0, power_of_two_bound(length)?)?.get())
}

/// The sense in which one direction runs along another, or `None` where they
/// are not parallel.
fn axis_sense(first: [f64; 3], second: [f64; 3]) -> Option<f64> {
    let alignment = dot(first, second);
    ((alignment.abs() - 1.0).abs() <= EPS_AXIS_ALIGNMENT).then(|| 1.0_f64.copysign(alignment))
}

/// The figure of `form` through `axis`, in units of `unit` from `base`, a point
/// of the axis. `None` where the form does not turn about that axis.
fn meridian(form: RevolvedForm, base: [f64; 3], axis: [f64; 3], unit: f64) -> Option<Figure> {
    let offset = sub(form.origin.into(), base).map(|value| value / unit);
    let rise = dot(offset, axis);
    if Vector3::from(sub(offset, scale(axis, rise))).norm() > EPS_CONTACT {
        return None;
    }
    let sense = axis_sense(form.z.into(), axis);
    Some(match form.profile {
        RevolvedProfile::Ruled { radius, slope, .. } => {
            let slope = sense? * slope;
            let radius = radius / unit - slope * rise;
            Figure::Line([Point2::new(radius, 0.0), Point2::new(radius + slope, 1.0)])
        }
        RevolvedProfile::Circular { offset, radius } => {
            if offset != 0.0 {
                sense?;
            }
            Figure::Circle(Point2::new(offset / unit, rise), radius / unit)
        }
    })
}

/// The width of the sections of `second` along the reference of `first`, in
/// units of its own radius, where the sections of both cones have one shape.
fn similar_section_width(
    first: RevolvedForm,
    second: RevolvedForm,
    ratios: [f64; 2],
) -> Option<f64> {
    let [[xx, xy], [yx, yy]] = [first.x, first.y]
        .map(|direction| [direction.dot(second.x), direction.dot(second.y) / ratios[1]]);
    let [along, across] = [xx.mul_add(xx, xy * xy), yx.mul_add(yx, yy * yy)];
    let tolerance = EPS_METRIC_AGREEMENT * along.max(across).max(1.0);
    (tolerance.is_finite()
        && xx.mul_add(yx, xy * yy).abs() <= tolerance
        && (across - along / (ratios[0] * ratios[0])).abs() <= tolerance)
        .then(|| along.sqrt().recip())
}

/// The circles, or ellipses of two elliptical cones, in which two carriers
/// that turn about one axis meet. A point on the axis is no component.
pub(super) fn coaxial_sections(
    first: CarrierEquation,
    second: CarrierEquation,
) -> FixedCandidates<Component> {
    let rank = |carrier: &CarrierEquation| match carrier {
        CarrierEquation::Plane(_) | CarrierEquation::Sphere(_) => 0,
        CarrierEquation::Torus(_) => 1,
        CarrierEquation::Cylinder(_) => 2,
        CarrierEquation::Cone(_) => 3,
    };
    let (framing, other) = if rank(&second) > rank(&first) {
        (second, first)
    } else {
        (first, second)
    };
    framed_coaxial_sections(framing, other).unwrap_or_default()
}

/// [`coaxial_sections`] in the frame of `framing`.
fn framed_coaxial_sections(
    framing: CarrierEquation,
    other: CarrierEquation,
) -> Option<FixedCandidates<Component>> {
    let form = framing.revolved_form()?;
    let origin = form.origin.into();
    let place = match other {
        CarrierEquation::Plane(plane) => plane.origin,
        _ => other.revolved_form()?.origin.into(),
    };
    let (axis, reference) = if let CarrierEquation::Sphere(_) = framing {
        let between = sub(place, origin);
        let distance = Vector3::from(between).norm();
        if distance == 0.0 {
            return None;
        }
        let axis = between.map(|value| value / distance);
        (axis, derive_reference_direction(Vector3::from(axis)).into())
    } else {
        (form.z.into(), form.x.into())
    };
    let axial = dot(sub(place, origin), axis);
    let base = add(origin, scale(axis, axial));
    let extent = |carrier| match carrier {
        CarrierEquation::Plane(_) => 0.0,
        CarrierEquation::Cylinder(cylinder) => cylinder.radius,
        CarrierEquation::Cone(cone) => cone.radius().abs().max(axial.abs()),
        CarrierEquation::Sphere(sphere) => sphere.radius,
        CarrierEquation::Torus(torus) => torus.major_radius.max(torus.minor_radius),
    };
    let unit = length_unit(extent(framing).max(extent(other)))?;
    let (figure, ratio) = match (framing, other) {
        (_, CarrierEquation::Plane(plane)) => {
            axis_sense(normalize(plane.normal)?, axis)?;
            (
                Figure::Line([Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)]),
                1.0,
            )
        }
        (CarrierEquation::Cone(first), CarrierEquation::Cone(second)) => {
            let second_form = other.revolved_form()?;
            let ratios = [first.ratio(), second.ratio()];
            let width = similar_section_width(form, second_form, ratios)?;
            let ratio = if circular_cone(first) {
                1.0
            } else {
                first.ratio()
            };
            (
                meridian(second_form, base, axis, unit)?.widened(width),
                ratio,
            )
        }
        (CarrierEquation::Cone(cone), _) if !circular_cone(cone) => return None,
        _ => (meridian(other.revolved_form()?, base, axis, unit)?, 1.0),
    };
    let own = meridian(form, base, axis, unit)?;
    let mut met = FixedCandidates::<(Point2, bool)>::default();
    for side in [1.0, -1.0] {
        for (point, touches) in figure.meets(own.widened(side)) {
            let point = Point2::new(point.u.abs(), point.v);
            let known = met
                .iter()
                .any(|(known, _)| (point.u - known.u).hypot(point.v - known.v) <= EPS_CONTACT);
            if point.u > EPS_CONTACT && !known {
                met.push((point, touches));
            }
        }
    }
    let sections = met.into_iter().filter_map(|(point, touches)| {
        let center = add(base, scale(axis, point.v * unit));
        let radius = point.u * unit;
        if ratio == 1.0 {
            let tag = coaxial_tag(framing, other, touches)?;
            return circle_candidate(center, axis, reference, radius, tag);
        }
        let (ellipse, _) = EllipseCurve::try_from_semiaxes(
            Point3::from(center),
            Vector3::from(axis),
            Vector3::from(reference),
            [radius, radius * ratio],
        )
        .ok()?;
        Some((
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)),
            "coaxial_cones_ellipse",
        ))
    });
    Some(sections.collect())
}

fn coaxial_tag(
    framing: CarrierEquation,
    other: CarrierEquation,
    touches: bool,
) -> Option<&'static str> {
    use CarrierEquation::{Cone, Cylinder, Plane, Sphere, Torus};
    let [touching, crossing] = match (framing, other) {
        (Cone(_), Cone(_)) => ["coaxial_cones_circle"; 2],
        (Cone(_), Cylinder(_)) => ["coaxial_cone_cylinder_secant_circle"; 2],
        (Cone(_), Torus(_)) => ["coaxial_cone_torus_circle"; 2],
        (Cone(_), Sphere(_)) => [
            "coaxial_cone_sphere_tangent_circle",
            "coaxial_cone_sphere_secant_circle",
        ],
        (Cylinder(_), Torus(_)) => [
            "coaxial_cylinder_torus_tangent_circle",
            "coaxial_cylinder_torus_secant_circle",
        ],
        (Cylinder(_), Sphere(_)) => [
            "coaxial_cylinder_sphere_tangent_circle",
            "coaxial_cylinder_sphere_secant_circle",
        ],
        (Torus(_), Torus(_)) => ["coaxial_tori_tangent_circle", "coaxial_tori_secant_circle"],
        (Torus(_), Sphere(_)) => [
            "coaxial_sphere_torus_tangent_circle",
            "coaxial_sphere_torus_secant_circle",
        ],
        (Torus(_), Plane(_)) => ["plane_torus_tangent_circle", "plane_torus_secant_circle"],
        (Sphere(_), Sphere(_)) => ["sphere_intersection_circle"; 2],
        _ => return None,
    };
    Some(if touches { touching } else { crossing })
}

/// The lines along which two parallel cylinders meet.
pub(super) fn parallel_cylinder_generators(
    first: CylinderEquation,
    second: CylinderEquation,
) -> Option<FixedCandidates<Component>> {
    let axis = normalize(first.axis)?;
    axis_sense(axis, normalize(second.axis)?)?;
    let offset = sub(second.origin, first.origin);
    let transverse = sub(offset, scale(axis, dot(offset, axis)));
    let distance = Vector3::from(transverse).norm();
    let unit = length_unit(first.radius.max(second.radius).max(distance))?;
    let along = transverse.map(|value| value / distance);
    let across = cross(axis, along);
    let section = |center, radius| Figure::Circle(Point2::new(center / unit, 0.0), radius / unit);
    let lines = section(0.0, first.radius)
        .meets(section(distance, second.radius))
        .into_iter()
        .filter_map(|(point, touches)| {
            let origin = add(
                add(first.origin, scale(along, point.u * unit)),
                scale(across, point.v * unit),
            );
            let tag = if touches {
                "parallel_cylinder_tangent_line"
            } else {
                "parallel_cylinder_secant_generator"
            };
            line_candidate(origin, axis, tag)
        });
    Some(lines.collect())
}

pub(super) fn apex_plane_cone_generators(
    plane: PlaneEquation,
    cone: ConeEquation,
) -> FixedCandidates<Component> {
    let Some(normal) = normalize(plane.normal) else {
        return FixedCandidates::default();
    };
    let Some(axis) = normalize(cone.axis()) else {
        return FixedCandidates::default();
    };
    let Some(x_axis) = normalize(cone.ref_direction()) else {
        return FixedCandidates::default();
    };
    let slope = cone.half_angle().tan();
    if slope <= EPS_SLOPE_NONZERO || cone.radius() < 0.0 || dot(axis, x_axis).abs() > EPS_AXIS_ORTHO
    {
        return FixedCandidates::default();
    }
    let Some(height) = apex_height(cone.radius(), slope) else {
        return FixedCandidates::default();
    };
    let apex: [f64; 3] = std::array::from_fn(|index| cone.origin()[index] + height * axis[index]);
    let plane_offset = std::array::from_fn(|index| apex[index] - plane.origin[index]);
    let plane_distance = dot(normal, plane_offset);
    let scale = cone.radius().max(height.abs());
    let roundoff = normal
        .into_iter()
        .zip(plane_offset)
        .map(|(a, b)| EPS_APEX_PLANE_ROUNDOFF * (a * b).abs())
        .sum::<f64>();
    if !plane_distance.is_finite()
        || plane_distance.abs() > (EPS_GEOMETRY_AGREEMENT * scale).max(roundoff)
    {
        return FixedCandidates::default();
    }
    let reference = derive_reference_direction(Vector3::from(normal));
    let plane_u = [reference.x, reference.y, reference.z];
    let plane_v = cross(normal, plane_u);
    let y_axis = cross(axis, x_axis);
    let cone_coordinates = |direction: [f64; 3]| {
        [
            dot(direction, x_axis),
            dot(direction, y_axis) / cone.ratio(),
            dot(direction, axis),
        ]
    };
    let quadratic = |first: [f64; 3], second: [f64; 3]| {
        first[0].mul_add(
            second[0],
            first[1] * second[1] - slope * slope * first[2] * second[2],
        )
    };
    let u_coordinates = cone_coordinates(plane_u);
    let v_coordinates = cone_coordinates(plane_v);
    let quadratic_uu = quadratic(u_coordinates, u_coordinates);
    let quadratic_uv = quadratic(u_coordinates, v_coordinates);
    let quadratic_vv = quadratic(v_coordinates, v_coordinates);
    let coefficient_scale = quadratic_uu
        .abs()
        .max(quadratic_uv.abs())
        .max(quadratic_vv.abs())
        .max(1.0);
    let determinant = quadratic_uu.mul_add(quadratic_vv, -quadratic_uv * quadratic_uv);
    let determinant_tolerance = EPS_DETERMINANT * coefficient_scale * coefficient_scale;
    let touches = determinant.abs() <= determinant_tolerance
        || circular_cone(cone)
            && (dot(normal, axis).abs() - cone.half_angle().sin()).abs() <= EPS_AXIS_ORTHO;
    if determinant > determinant_tolerance && !touches {
        return FixedCandidates::default();
    }
    let angle = 0.5 * (2.0 * quadratic_uv).atan2(quadratic_uu - quadratic_vv);
    let (sine, cosine) = angle.sin_cos();
    let first_direction: [f64; 3] =
        std::array::from_fn(|index| cosine * plane_u[index] + sine * plane_v[index]);
    let second_direction: [f64; 3] =
        std::array::from_fn(|index| -sine * plane_u[index] + cosine * plane_v[index]);
    let first_value = quadratic_uu * cosine * cosine
        + 2.0 * quadratic_uv * cosine * sine
        + quadratic_vv * sine * sine;
    let second_value = quadratic_uu * sine * sine - 2.0 * quadratic_uv * cosine * sine
        + quadratic_vv * cosine * cosine;
    let directions: FixedCandidates<[f64; 3]> = if touches {
        if first_value.abs() <= second_value.abs() {
            std::iter::once(first_direction).collect()
        } else {
            std::iter::once(second_direction).collect()
        }
    } else {
        let (negative_value, negative_direction, positive_value, positive_direction) =
            if first_value < 0.0 {
                (first_value, first_direction, second_value, second_direction)
            } else {
                (second_value, second_direction, first_value, first_direction)
            };
        let negative_weight = positive_value.sqrt();
        let positive_weight = (-negative_value).sqrt();
        [-1.0, 1.0]
            .into_iter()
            .filter_map(|sense| {
                normalize(std::array::from_fn(|index| {
                    negative_weight * negative_direction[index]
                        + sense * positive_weight * positive_direction[index]
                }))
            })
            .collect()
    };
    let tag = if directions.len() == 1 {
        "plane_cone_tangent_line"
    } else {
        "plane_cone_secant_generator"
    };
    directions
        .into_iter()
        .filter_map(|direction| line_candidate(apex, direction, tag))
        .collect()
}

pub(super) fn axis_containing_plane_torus_circles(
    plane: PlaneEquation,
    torus: TorusEquation,
) -> FixedCandidates<Component> {
    let (Some(normal), Some(axis)) = (normalize(plane.normal), normalize(torus.axis)) else {
        return FixedCandidates::default();
    };
    let scale = torus.major_radius.max(torus.minor_radius);
    let center_offset: [f64; 3] =
        std::array::from_fn(|index| torus.center[index] - plane.origin[index]);
    if dot(normal, axis).abs() > EPS_AXIS_ORTHO
        || dot(normal, center_offset).abs() > EPS_GEOMETRY_AGREEMENT * scale
        || !torus.major_radius.is_finite()
        || !torus.minor_radius.is_finite()
        || torus.major_radius <= EPS_RADIUS_NONZERO * scale
        || torus.minor_radius <= EPS_RADIUS_NONZERO * scale
    {
        return FixedCandidates::default();
    }
    let Some(radial) = normalize(cross(normal, axis)) else {
        return FixedCandidates::default();
    };
    [-1.0, 1.0]
        .into_iter()
        .filter_map(|sense| {
            let center: [f64; 3] = std::array::from_fn(|index| {
                torus.center[index] + sense * torus.major_radius * radial[index]
            });
            circle_candidate(
                center,
                normal,
                axis,
                torus.minor_radius,
                "axis_containing_plane_torus_meridian_circle",
            )
        })
        .collect()
}

#[cfg(test)]
mod tests;
