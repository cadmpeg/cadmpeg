// SPDX-License-Identifier: Apache-2.0
//! NURBS surface boundaries and extrusion-plane generator curves.

use crate::lane_refusal::JoinedLaneRecords;
use crate::vecmath::normalize;
use cadmpeg_ir::geometry::{
    nurbs::{
        sameness::ParameterRelation, NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface,
        SurfaceParameterAxis,
    },
    CurveGeometry, SolvedCurveGeometry,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::units::FinitePoint3;

use crate::decode::analytic::equations::PlaneEquation;
use crate::decode::quadratic::{real_roots, Coefficient};
use crate::vecmath::dot;

const EPS_CUBIC_PARAM: f64 = 1.0e-11;
const EPS_BOUNDARY_EXTENT: f64 = 1.0e-9;
const EPS_WEIGHT_SYMMETRY: f64 = 1.0e-12;
const EPS_SPLINE_AGREEMENT: f64 = 1.0e-12;
const EPS_ENDPOINT_AGREEMENT: f64 = 1.0e-12;

fn report_cubic_generator_loss(
    surface_id: u32,
    refused: &[String],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let message = format!(
        "VisibGeom surface row {surface_id} states no cubic-extrusion plane generator \
     carrier: {}",
        JoinedLaneRecords(refused)
    );
    losses.push(crate::loss::CreoLossCode::NurbsBoundaryCarrierUnresolved.note(message));
}

struct NurbsSurfaceBoundary {
    curve: NurbsCurve,
    control_indices: Vec<usize>,
}

fn weights_positive(nurbs: &NurbsSurface) -> bool {
    match nurbs.pole_grid() {
        NurbsPoleGrid::Polynomial { .. } => true,
        NurbsPoleGrid::Rational { rows } => {
            rows.iter().flatten().all(|pole| pole.weight.get() > 0.0)
        }
    }
}

/// The borders of one NURBS surface carrier with the ordinals of their poles in
/// [`surface_poles`]. There are none where a weight is not positive, because
/// the pole net then does not bound the surface.
fn nurbs_surface_boundaries(nurbs: &NurbsSurface) -> Vec<NurbsSurfaceBoundary> {
    if !weights_positive(nurbs) {
        return Vec::new();
    }
    let (u_count, v_count) = (nurbs.u_count(), nurbs.v_count());
    let u_row = |u: usize| (0..v_count).map(|v| u * v_count + v).collect();
    let v_row = |v: usize| (0..u_count).map(|u| u * v_count + v).collect();
    [
        (SurfaceParameterAxis::U, false, u_row(0)),
        (SurfaceParameterAxis::U, true, u_row(u_count - 1)),
        (SurfaceParameterAxis::V, false, v_row(0)),
        (SurfaceParameterAxis::V, true, v_row(v_count - 1)),
    ]
    .into_iter()
    .filter_map(|(fixed, upper, control_indices)| {
        Some(NurbsSurfaceBoundary {
            curve: nurbs.clamped_border(fixed, upper)?,
            control_indices,
        })
    })
    .collect()
}

fn surface_poles(nurbs: &NurbsSurface) -> impl Iterator<Item = FinitePoint3> + '_ {
    (0..nurbs.u_count())
        .flat_map(move |u| (0..nurbs.v_count()).filter_map(move |v| nurbs.pole(u, v)))
}

fn point_tolerance(mut points: impl Iterator<Item = FinitePoint3>) -> Option<f64> {
    let anchor = points.next()?;
    let mut extent = 1.0_f64;
    let mut coordinate_scale = 1.0_f64;
    for point in std::iter::once(anchor).chain(points) {
        for component in [point.x - anchor.x, point.y - anchor.y, point.z - anchor.z] {
            extent = extent.max(component.abs());
        }
        for component in [point.x, point.y, point.z] {
            coordinate_scale = coordinate_scale.max(component.abs());
        }
    }
    Some((EPS_BOUNDARY_EXTENT * extent).max(32.0 * f64::EPSILON * coordinate_scale))
}

pub(in super::super) fn nurbs_plane_boundary_curve(
    nurbs: &NurbsSurface,
    plane: PlaneEquation,
) -> Option<CurveGeometry> {
    let boundaries = nurbs_surface_boundaries(nurbs);
    let normal = normalize(plane.normal)?;
    let tolerance = point_tolerance(surface_poles(nurbs))?
        .max(32.0 * f64::EPSILON * plane.origin.into_iter().map(f64::abs).fold(1.0, f64::max));
    let signed_distance = |point: &Point3| {
        dot(
            normal,
            [
                point.x - plane.origin[0],
                point.y - plane.origin[1],
                point.z - plane.origin[2],
            ],
        )
    };
    surface_poles(nurbs)
        .all(|point| signed_distance(&point).is_finite())
        .then_some(())?;
    let v_count = nurbs.v_count();
    (v_count > 0).then_some(())?;
    let mut candidates = boundaries.into_iter().filter(|boundary| {
        boundary.control_indices.iter().all(|index| {
            nurbs
                .pole(*index / v_count, *index % v_count)
                .is_some_and(|point| signed_distance(&point).abs() <= tolerance)
        }) && {
            let outside = || {
                surface_poles(nurbs)
                    .enumerate()
                    .filter(|(index, _)| !boundary.control_indices.contains(index))
                    .map(|(_, point)| signed_distance(&point))
            };
            outside().next().is_some()
                && (outside().all(|distance| distance > tolerance)
                    || outside().all(|distance| distance < -tolerance))
        }
    });
    let boundary = candidates.next()?;
    candidates.next().is_none().then_some(())?;
    Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        boundary.curve,
    )))
}

fn scalar_near(left: f64, right: f64, tolerance: f64) -> bool {
    (left - right).abs() <= tolerance
}

fn normalized_knot_bounds(knots: &[f64]) -> Option<(f64, f64)> {
    let (&minimum, &maximum) = knots.first().zip(knots.last())?;
    let span = maximum - minimum;
    (span.is_finite() && span > 0.0).then_some((minimum, span))
}

fn curve_point(curve: &NurbsCurve, index: usize) -> Option<FinitePoint3> {
    match curve.pole_rows() {
        NurbsPoles3::Polynomial { points } => points.get(index).copied(),
        NurbsPoles3::Rational { points } => points.get(index).map(|pole| pole.point),
    }
}

fn control_net_on_side(
    surface: &NurbsSurface,
    boundary: &NurbsSurfaceBoundary,
    origin: FinitePoint3,
    normal: [f64; 3],
    tolerance: f64,
    positive: bool,
) -> bool {
    for (index, point) in surface_poles(surface).enumerate() {
        if boundary.control_indices.contains(&index) {
            continue;
        }
        let offset = [point.x - origin.x, point.y - origin.y, point.z - origin.z];
        let distance = dot(normal, offset);
        let on_side = if positive {
            distance > tolerance
        } else {
            distance < -tolerance
        };
        if !on_side {
            return false;
        }
    }
    true
}

fn generator_separates_control_nets(
    first: &NurbsSurface,
    first_boundary: &NurbsSurfaceBoundary,
    second: &NurbsSurface,
    second_boundary: &NurbsSurfaceBoundary,
) -> bool {
    let (Some(origin), Some(end)) = (
        curve_point(&first_boundary.curve, 0),
        curve_point(&first_boundary.curve, 1),
    ) else {
        return false;
    };
    let generator = [end.x - origin.x, end.y - origin.y, end.z - origin.z];
    let Some(generator) = normalize(generator) else {
        return false;
    };
    let seed = if generator[0].abs() < 0.8 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let Some(first_axis) = normalize(<[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(generator).cross(cadmpeg_ir::math::Vector3::from(seed)),
    )) else {
        return false;
    };
    let second_axis = <[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(generator)
            .cross(cadmpeg_ir::math::Vector3::from(first_axis)),
    );
    let first_poles = || surface_poles(first);
    let second_poles = || surface_poles(second);
    let first_outside = || {
        first_poles()
            .enumerate()
            .filter(|(index, _)| !first_boundary.control_indices.contains(index))
            .map(|(_, point)| point)
    };
    let second_outside = || {
        second_poles()
            .enumerate()
            .filter(|(index, _)| !second_boundary.control_indices.contains(index))
            .map(|(_, point)| point)
    };
    if first_outside().next().is_none() || second_outside().next().is_none() {
        return false;
    }
    let offset = |point: &Point3| [point.x - origin.x, point.y - origin.y, point.z - origin.z];
    let mut boundary_angles = Vec::new();
    for angle in first_outside().chain(second_outside()).flat_map(|point| {
        let offset = offset(&point);
        let angle = dot(second_axis, offset).atan2(dot(first_axis, offset));
        [
            (angle + std::f64::consts::FRAC_PI_2).rem_euclid(std::f64::consts::TAU),
            (angle - std::f64::consts::FRAC_PI_2).rem_euclid(std::f64::consts::TAU),
        ]
    }) {
        boundary_angles.push(angle);
    }
    boundary_angles.as_mut_slice().sort_by(f64::total_cmp);
    let tolerance = point_tolerance(first_poles().chain(second_poles())).unwrap_or(f64::INFINITY);
    for index in 0..boundary_angles.len() {
        let start = boundary_angles[index];
        let end = if index + 1 == boundary_angles.len() {
            boundary_angles[0] + std::f64::consts::TAU
        } else {
            boundary_angles[index + 1]
        };
        let angle = f64::midpoint(start, end);
        let normal = [
            angle.cos() * first_axis[0] + angle.sin() * second_axis[0],
            angle.cos() * first_axis[1] + angle.sin() * second_axis[1],
            angle.cos() * first_axis[2] + angle.sin() * second_axis[2],
        ];
        if (control_net_on_side(first, first_boundary, origin, normal, tolerance, true)
            && control_net_on_side(second, second_boundary, origin, normal, tolerance, false))
            || (control_net_on_side(first, first_boundary, origin, normal, tolerance, false)
                && control_net_on_side(second, second_boundary, origin, normal, tolerance, true))
        {
            return true;
        }
    }
    false
}

pub(in super::super) fn shared_extrusion_generator_curve(
    first: &NurbsSurface,
    second: &NurbsSurface,
) -> Option<CurveGeometry> {
    let first_boundaries = nurbs_surface_boundaries(first);
    let second_boundaries = nurbs_surface_boundaries(second);
    let tolerance = point_tolerance(surface_poles(first).chain(surface_poles(second)))?;
    let mut selected_index = None;
    for (index, first_boundary) in first_boundaries.iter().enumerate() {
        for second_boundary in &second_boundaries {
            if first_boundary.curve.degree() == 1
                && !first_boundary.curve.periodic()
                && first_boundary.curve.pole_count() == 2
                && [Sense::Forward, Sense::Reversed].into_iter().any(|sense| {
                    first_boundary.curve.is_same_curve(
                        &second_boundary.curve,
                        sense,
                        ParameterRelation::Affine,
                        EPS_SPLINE_AGREEMENT,
                        |first, second| first.distance(second) <= tolerance,
                    )
                })
                && generator_separates_control_nets(first, first_boundary, second, second_boundary)
            {
                if selected_index.is_some() {
                    return None;
                }
                selected_index = Some(index);
            }
        }
    }
    let boundary = first_boundaries.into_iter().nth(selected_index?)?;
    Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        boundary.curve,
    )))
}

/// The power-basis coefficients `[cubic, quadratic, linear, constant]` of the
/// weighted plane distance along a cubic Bezier control polygon.
///
/// The third and second differences are the sums that state the degree: they
/// cancel to zero where the plane distance along the polygon is exactly
/// quadratic or exactly affine, which a degenerate span or a degree-elevated
/// quadratic polygon reaches, so both carry the magnitudes of their terms. The
/// first difference is one subtraction of two terms, which is exactly zero
/// whenever the exact difference is zero, and the constant is one distance, so
/// each is a single value.
fn plane_distance_coefficients(signed: [f64; 4]) -> [Coefficient; 4] {
    let [first, second, third, fourth] = signed;
    [
        Coefficient::summed(
            -first + 3.0 * second - 3.0 * third + fourth,
            first.abs() + 3.0 * second.abs() + 3.0 * third.abs() + fourth.abs(),
        ),
        Coefficient::summed(
            3.0 * first - 6.0 * second + 3.0 * third,
            3.0 * first.abs() + 6.0 * second.abs() + 3.0 * third.abs(),
        ),
        Coefficient::single(-3.0 * first + 3.0 * second),
        Coefficient::single(first),
    ]
}

/// The unit-interval parameter a root of the cubic states, or `None` where the
/// root lies outside `[0, 1]` by more than `EPS_CUBIC_PARAM`.
///
/// `EPS_CUBIC_PARAM` is the excess this problem admits, which is the parameter
/// rounding of the root solve. A root inside the excess differs from the
/// endpoint by that rounding alone, so the endpoint is the parameter it states.
/// A root outside the excess is not a parameter of this problem and states
/// nothing, so no value outside `[0, 1]` reaches the caller as a parameter.
fn unit_interval_parameter(root: f64) -> Option<f64> {
    if !(-EPS_CUBIC_PARAM..=1.0 + EPS_CUBIC_PARAM).contains(&root) {
        return None;
    }
    if root < 0.0 {
        return Some(0.0);
    }
    if root > 1.0 {
        return Some(1.0);
    }
    Some(root)
}

/// At most four stationary parameters and three interval roots of a cubic.
#[derive(Debug)]
pub(in super::super) struct CubicRoots {
    values: [f64; 7],
    len: usize,
}

impl CubicRoots {
    fn new() -> Self {
        Self {
            values: [0.0; 7],
            len: 0,
        }
    }

    fn push(&mut self, value: f64) {
        if let Some(slot) = self.values.get_mut(self.len) {
            *slot = value;
            self.len += 1;
        }
    }

    fn sort_and_dedup(&mut self) {
        self.values[..self.len].sort_by(f64::total_cmp);
        let mut unique = 0;
        for index in 0..self.len {
            if unique == 0
                || !matches!(
                    ((self.values[index] - self.values[unique - 1]).abs())
                        .partial_cmp(&(EPS_CUBIC_PARAM)),
                    Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
                )
            {
                self.values[unique] = self.values[index];
                unique += 1;
            }
        }
        self.len = unique;
    }

    pub(in super::super) fn as_slice(&self) -> &[f64] {
        &self.values[..self.len]
    }

    #[cfg(test)]
    pub(in super::super) fn len(&self) -> usize {
        self.len
    }
}

impl std::ops::Index<usize> for CubicRoots {
    type Output = f64;

    fn index(&self, index: usize) -> &Self::Output {
        &self.as_slice()[index]
    }
}

pub(in super::super) fn cubic_unit_interval_roots(
    cubic: Coefficient,
    quadratic: Coefficient,
    linear: Coefficient,
    constant: Coefficient,
    value_tolerance: f64,
) -> CubicRoots {
    let [cubic_value, quadratic_value, linear_value, constant_value] =
        [cubic, quadratic, linear, constant].map(Coefficient::stated);
    let scale = cubic_value
        .abs()
        .max(quadratic_value.abs())
        .max(linear_value.abs())
        .max(constant_value.abs());
    if scale <= value_tolerance {
        return CubicRoots::new();
    }
    let evaluate = |parameter: f64| {
        ((cubic_value * parameter + quadratic_value) * parameter + linear_value) * parameter
            + constant_value
    };
    // The cubic coefficient states the degree: it is zero where the third
    // difference of the plane distances cancels inside the error of its own
    // terms, and the problem is then the quadratic the remaining coefficients
    // state.
    if cubic_value == 0.0 {
        let mut roots = CubicRoots::new();
        for root in real_roots(quadratic, linear, constant) {
            if let Some(parameter) = unit_interval_parameter(root) {
                if evaluate(root).abs() <= value_tolerance {
                    roots.push(parameter);
                }
            }
        }
        roots.sort_and_dedup();
        return roots;
    }
    let mut stations = CubicRoots::new();
    stations.push(0.0);
    stations.push(1.0);
    for root in real_roots(
        Coefficient::summed(3.0 * cubic_value, 3.0 * cubic.terms()),
        Coefficient::summed(2.0 * quadratic_value, 2.0 * quadratic.terms()),
        linear,
    ) {
        if root > EPS_CUBIC_PARAM && root < 1.0 - EPS_CUBIC_PARAM {
            stations.push(root);
        }
    }
    stations.sort_and_dedup();
    let mut roots = CubicRoots::new();
    for &station in stations.as_slice() {
        if evaluate(station).abs() <= value_tolerance {
            roots.push(station);
        }
    }
    for interval in stations.as_slice().windows(2) {
        let [mut left, mut right] = *interval else {
            continue;
        };
        let mut left_value = evaluate(left);
        let right_value = evaluate(right);
        if left_value.abs() <= value_tolerance
            || right_value.abs() <= value_tolerance
            || left_value.is_sign_positive() == right_value.is_sign_positive()
        {
            continue;
        }
        for _ in 0..64 {
            let middle = f64::midpoint(left, right);
            let middle_value = evaluate(middle);
            if middle_value == 0.0 {
                left = middle;
                right = middle;
                break;
            }
            if left_value.is_sign_positive() == middle_value.is_sign_positive() {
                left = middle;
                left_value = middle_value;
            } else {
                right = middle;
            }
        }
        roots.push(f64::midpoint(left, right));
    }
    roots.sort_and_dedup();
    roots
}

/// Generator curve where a cubic extrusion surface meets a plane.
///
/// A refused boundary lane states no generator curve. The model carries the
/// surface and the plane without it, so the refusal is a loss note naming the
/// `VisibGeom` surface row and the decode continues with `Ok(None)`.
pub(in super::super) fn cubic_extrusion_plane_generator_curve(
    nurbs: &NurbsSurface,
    surface_id: u32,
    plane: PlaneEquation,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<CurveGeometry> {
    fn recognize(
        nurbs: &NurbsSurface,
        surface_id: u32,
        plane: PlaneEquation,
        refusal: &mut crate::lane_refusal::LaneRefusals,
    ) -> Option<CurveGeometry> {
        (nurbs.u_degree() == 3
            && nurbs.v_degree() == 1
            && nurbs.u_count() == 4
            && nurbs.v_count() == 2
            && !nurbs.u_periodic()
            && !nurbs.v_periodic()
            && weights_positive(nurbs))
        .then_some(())?;
        let (u_minimum, u_span) = normalized_knot_bounds(nurbs.u_knots())?;
        let (v_minimum, v_span) = normalized_knot_bounds(nurbs.v_knots())?;
        (nurbs.u_knots().len() == 8
            && nurbs
                .u_knots()
                .iter()
                .zip([0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0])
                .all(|(actual, expected)| {
                    scalar_near(
                        (*actual - u_minimum) / u_span,
                        expected,
                        EPS_ENDPOINT_AGREEMENT,
                    )
                })
            && nurbs.v_knots().len() == 4
            && nurbs
                .v_knots()
                .iter()
                .zip([0.0, 0.0, 1.0, 1.0])
                .all(|(actual, expected)| {
                    scalar_near(
                        (*actual - v_minimum) / v_span,
                        expected,
                        EPS_ENDPOINT_AGREEMENT,
                    )
                }))
        .then_some(())?;
        let first_pole = nurbs.pole(0, 0)?;
        let mut poles = [first_pole; 8];
        let mut weights = [1.0; 8];
        for (index, pole) in poles.iter_mut().enumerate() {
            let (u, v) = (index / 2, index % 2);
            *pole = nurbs.pole(u, v)?;
            if matches!(nurbs.pole_grid(), NurbsPoleGrid::Rational { .. }) {
                weights[index] = nurbs.weight(u, v)?.get();
            }
        }
        (0..4)
            .all(|u| {
                scalar_near(
                    weights[2 * u],
                    weights[2 * u + 1],
                    EPS_WEIGHT_SYMMETRY * weights[2 * u],
                )
            })
            .then_some(())?;
        let generator = [
            poles[1].x - poles[0].x,
            poles[1].y - poles[0].y,
            poles[1].z - poles[0].z,
        ];
        normalize(generator)?;
        let normal = normalize(plane.normal)?;
        let tolerance = point_tolerance(poles.iter().copied())?
            .max(32.0 * f64::EPSILON * plane.origin.into_iter().map(f64::abs).fold(1.0, f64::max));
        let structural_tolerance = 64.0
            * f64::EPSILON
            * poles
                .iter()
                .flat_map(|point| [point.x, point.y, point.z])
                .chain(plane.origin)
                .map(f64::abs)
                .fold(1.0, f64::max);
        (generator.iter().copied().all(f64::is_finite)
            && dot(normal, generator).abs() <= structural_tolerance
            && (0..4).all(|u| {
                let current = [
                    poles[2 * u + 1].x - poles[2 * u].x,
                    poles[2 * u + 1].y - poles[2 * u].y,
                    poles[2 * u + 1].z - poles[2 * u].z,
                ];
                dot(
                    [
                        current[0] - generator[0],
                        current[1] - generator[1],
                        current[2] - generator[2],
                    ],
                    [
                        current[0] - generator[0],
                        current[1] - generator[1],
                        current[2] - generator[2],
                    ],
                )
                .sqrt()
                    <= structural_tolerance
            }))
        .then_some(())?;
        let signed: [f64; 4] = std::array::from_fn(|u| {
            let point = poles[2 * u];
            weights[2 * u]
                * dot(
                    normal,
                    [
                        point.x - plane.origin[0],
                        point.y - plane.origin[1],
                        point.z - plane.origin[2],
                    ],
                )
        });
        let [cubic, quadratic, linear, constant] = plane_distance_coefficients(signed);
        let weight_scale = weights.iter().copied().fold(1.0, f64::max);
        let roots =
            cubic_unit_interval_roots(cubic, quadratic, linear, constant, tolerance * weight_scale);
        let [parameter] = roots.as_slice() else {
            return None;
        };
        let parameter = *parameter;
        let bernstein = [
            (1.0 - parameter).powi(3),
            3.0 * parameter * (1.0 - parameter).powi(2),
            3.0 * parameter.powi(2) * (1.0 - parameter),
            parameter.powi(3),
        ];
        let evaluated = |v: usize| {
            let weight = (0..4)
                .map(|u| bernstein[u] * weights[2 * u + v])
                .sum::<f64>();
            let coordinate = |coordinate: fn(&Point3) -> f64| {
                (0..4)
                    .map(|u| {
                        bernstein[u] * weights[2 * u + v] * coordinate(poles[2 * u + v].as_raw())
                    })
                    .sum::<f64>()
                    / weight
            };
            (
                Point3::new(
                    coordinate(|point| point.x),
                    coordinate(|point| point.y),
                    coordinate(|point| point.z),
                ),
                weight,
            )
        };
        let first = evaluated(0);
        let second = evaluated(1);
        let weights = matches!(nurbs.pole_grid(), NurbsPoleGrid::Rational { .. })
            .then(|| vec![first.1, second.1]);
        let curve = match NurbsCurve::from_lanes(
            nurbs.v_degree(),
            nurbs.v_knots().as_slice().to_vec(),
            vec![first.0, second.0],
            weights,
            false,
        ) {
            Ok(curve) => curve,
            Err(error) => {
                refusal.note(
                    format_args!(
                        "creo VisibGeom surface row {surface_id} cubic-extrusion plane generator \
                     curve"
                    ),
                    &error,
                );
                return None;
            }
        };
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)))
    }
    let mut refusal = crate::lane_refusal::LaneRefusals::new();
    let recognized = recognize(nurbs, surface_id, plane, &mut refusal);
    let refused = refusal.take_records();
    if refused.is_empty() {
        return recognized;
    }
    report_cubic_generator_loss(surface_id, &refused, losses);
    None
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::math::Point3;

    const EPS_TEST_VALUE: f64 = 1.0e-11;
    const EPS_TEST_ROOT: f64 = 1.0e-12;

    #[test]
    fn cubic_generator_loss_message_joins_refused_lanes() {
        let refused = ["first lane".to_owned(), "second lane".to_owned()];
        let mut losses = Vec::new();
        super::report_cubic_generator_loss(7, &refused, &mut losses);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].message,
            "VisibGeom surface row 7 states no cubic-extrusion plane generator carrier: first lane; second lane"
        );
    }

    #[test]
    fn rational_nurbs_surface_states_four_boundaries() {
        let surface = NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                    vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                ],
                Some(vec![vec![1.0, 2.0], vec![3.0, 4.0]]),
            ),
            false,
        )
        .expect("valid rational boundary surface");
        let boundaries = super::nurbs_surface_boundaries(&surface);
        assert_eq!(boundaries.len(), 4);
        for boundary in boundaries {
            let poles = surface.poles();
            assert_eq!(
                boundary.curve.control_points(),
                boundary
                    .control_indices
                    .iter()
                    .map(|index| poles[*index])
                    .collect::<Vec<_>>()
            );
        }
    }

    fn shared_generator_surfaces() -> (NurbsSurface, NurbsSurface) {
        let first = NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(-1.0, 0.0, 0.0), Point3::new(-1.0, 0.0, 1.0)],
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 1.0)],
                ],
                Some(vec![vec![2.0, 2.0], vec![3.0, 4.0]]),
            ),
            false,
        )
        .expect("valid first extrusion surface");
        let second = NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![4.0, 4.0, 8.0, 8.0], false),
            NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 1.0)],
                    vec![Point3::new(0.0, 1.0, 0.0), Point3::new(0.0, 1.0, 1.0)],
                ],
                Some(vec![vec![6.0, 8.0], vec![8.0, 8.0]]),
            ),
            false,
        )
        .expect("valid second extrusion surface");
        (first, second)
    }

    #[test]
    fn shared_extrusion_generator_curve_joins_adjacent_surfaces() {
        let (first, second) = shared_generator_surfaces();
        assert!(super::shared_extrusion_generator_curve(&first, &second).is_some());
    }

    #[test]
    fn numerical_followup_degenerate_bezier_plane_distances_state_a_zero_difference() {
        // Plane distances in arithmetic progression. The exact second and third
        // differences of -8.9, -2.0, 4.9, 11.8 are zero, and the second
        // difference computes as -1.7763568394002505e-15.
        let [cubic, quadratic, linear, constant] =
            super::plane_distance_coefficients([-8.9, -2.0, 4.9, 11.8]);
        assert_eq!([cubic.stated(), quadratic.stated()], [0.0, 0.0]);
        assert_eq!(
            [linear.stated(), constant.stated()],
            [20.700_000_000_000_003, -8.9]
        );
        let roots = {
            super::cubic_unit_interval_roots(cubic, quadratic, linear, constant, EPS_TEST_VALUE)
        };
        assert_eq!(roots.as_slice(), [-constant.stated() / linear.stated()]);

        // Plane distances that are exactly quadratic in the polygon index. The
        // exact third difference of -0.1, -0.1, 0.0, 0.2 is zero and it computes
        // as -2.7755575615628914e-17; the second difference stays.
        let [cubic, quadratic, linear, constant] =
            super::plane_distance_coefficients([-0.1, -0.1, 0.0, 0.2]);
        assert_eq!(cubic.stated(), 0.0);
        assert_eq!(
            [quadratic.stated(), linear.stated(), constant.stated()],
            [0.300_000_000_000_000_04, 0.0, -0.1]
        );
        let roots = {
            super::cubic_unit_interval_roots(cubic, quadratic, linear, constant, EPS_TEST_VALUE)
        };
        assert_eq!(roots.len(), 1);
        assert!((roots[0] - (1.0f64 / 3.0).sqrt()).abs() <= EPS_TEST_ROOT);
    }
}
