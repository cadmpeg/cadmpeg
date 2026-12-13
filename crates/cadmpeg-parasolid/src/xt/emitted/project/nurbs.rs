// SPDX-License-Identifier: Apache-2.0
//! The NURBS inverse cluster: boundary and strict isocurve candidates, the
//! domain and representation helpers they read, homogeneous knot insertion, and
//! the curve-domain clamp.

use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_ir::eval::{nurbs_curve_parameter_domain, nurbs_surface_isocurve};
use cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::units::FinitePoint3;

use super::{
    admitted_surface_poles, inverse_coordinate_tolerance, resolve_axis_candidates,
    InverseResolution, INVERSE_PARAMETER_TOLERANCE,
};

pub(crate) mod inverse;

/// Weight tolerance within which two NURBS weights count as equal.
pub(crate) const EPS_NURBS_WEIGHT: f64 = 1.0e-12;

/// Relative pole roundoff factor for representation equality.
const NURBS_POLE_ROUNDOFF_FACTOR: f64 = 256.0 * f64::EPSILON;

/// The boundary isocurve of one NURBS curve on `surface`.
///
/// The curve equals the surface's isocurve at one fixed parameter of
/// `fixed_axis` within the coordinate tolerance, and the isocurve's active knot
/// range supplies the varying parameter.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
pub(crate) fn nurbs_boundary_pcurve(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    fixed_axis: SurfaceParameterAxis,
) -> Result<InverseResolution<PcurveGeometry>, cadmpeg_core::CodecError> {
    let (fixed_degree, fixed_count, fixed_knots) = match fixed_axis {
        SurfaceParameterAxis::U => (
            index_from_u32(surface.u_degree()),
            surface.u_count(),
            surface.u_knots(),
        ),
        SurfaceParameterAxis::V => (
            index_from_u32(surface.v_degree()),
            surface.v_count(),
            surface.v_knots(),
        ),
    };
    let (Some(&fixed_min), Some(&fixed_max)) =
        (fixed_knots.get(fixed_degree), fixed_knots.get(fixed_count))
    else {
        return Ok(InverseResolution::NoMatch);
    };
    if !fixed_min.is_finite() || !fixed_max.is_finite() || fixed_min >= fixed_max {
        return Ok(InverseResolution::NoMatch);
    }
    let tolerance = inverse_coordinate_tolerance(
        admitted_surface_poles(surface)
            .chain((0..curve.pole_count()).filter_map(|index| curve.pole_rows().point_at(index)))
            .map(FinitePoint3::get),
    );
    let same_curve = |candidate: &cadmpeg_ir::geometry::nurbs::NurbsCurve| {
        candidate.degree() == curve.degree()
            && candidate.knots() == curve.knots()
            && candidate.periodic() == curve.periodic()
            && candidate.pole_count() == curve.pole_count()
            && (0..curve.pole_count()).all(|index| {
                let (Some(candidate), Some(actual)) = (
                    candidate.pole_rows().point_at(index),
                    curve.pole_rows().point_at(index),
                ) else {
                    return false;
                };
                (candidate.x - actual.x).powi(2)
                    + (candidate.y - actual.y).powi(2)
                    + (candidate.z - actual.z).powi(2)
                    <= tolerance * tolerance
            })
            && (0..curve.pole_count()).all(|index| {
                match (
                    candidate.pole_rows().weight_at(index),
                    curve.pole_rows().weight_at(index),
                ) {
                    (None, None) => true,
                    (Some(candidate), Some(actual)) => {
                        (candidate - actual).abs() <= EPS_NURBS_WEIGHT
                    }
                    _ => false,
                }
            })
    };
    let mut fixed = None;
    for parameter in [fixed_min, fixed_max]
        .into_iter()
        .filter(|parameter| parameter.is_finite())
    {
        if nurbs_surface_isocurve(ctx, surface, fixed_axis, parameter)?
            .is_some_and(|candidate| same_curve(&candidate))
        {
            if fixed.is_some() {
                return Ok(InverseResolution::Ambiguous);
            }
            fixed = Some(parameter);
        }
    }
    let Some(fixed) = fixed else {
        return Ok(InverseResolution::NoMatch);
    };
    Ok(isoparametric_line_pcurve(fixed_axis, fixed))
}

/// The line pcurve of the isocurve at `fixed` on `fixed_axis` whose varying
/// coordinate is the edge curve parameter.
pub(crate) fn isoparametric_line_pcurve(
    fixed_axis: SurfaceParameterAxis,
    fixed: f64,
) -> InverseResolution<PcurveGeometry> {
    let (origin, direction) = match fixed_axis {
        SurfaceParameterAxis::U => (
            cadmpeg_ir::math::Point2::new(fixed, 0.0),
            cadmpeg_ir::math::Point2::new(0.0, 1.0),
        ),
        SurfaceParameterAxis::V => (
            cadmpeg_ir::math::Point2::new(0.0, fixed),
            cadmpeg_ir::math::Point2::new(1.0, 0.0),
        ),
    };
    match cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(origin, direction) {
        Ok(payload) => InverseResolution::Unique(PcurveGeometry::Line(payload)),
        Err(_) => InverseResolution::NoMatch,
    }
}

/// The strict isocurve of one NURBS curve on `surface`.
///
/// The curve states the surface's isocurve on either axis with the surface's
/// degree, knot vector, and poles; an axis that is a linear ruled direction or
/// a boundary knot vector falls back to
/// [`nurbs_boundary_pcurve`].
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
pub(crate) fn nurbs_strict_isocurve_pcurve(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
) -> Result<InverseResolution<PcurveGeometry>, cadmpeg_core::CodecError> {
    let axis_candidate = |fixed_axis| -> Result<
        InverseResolution<PcurveGeometry>,
        cadmpeg_core::CodecError,
    > {
        let (uc, vc) = (surface.u_count(), surface.v_count());
        let (fixed_degree, fixed_count, fixed_knots, fixed_periodic) = match fixed_axis {
            SurfaceParameterAxis::U => (
                surface.u_degree(),
                uc,
                surface.u_knots(),
                surface.u_periodic(),
            ),
            SurfaceParameterAxis::V => (
                surface.v_degree(),
                vc,
                surface.v_knots(),
                surface.v_periodic(),
            ),
        };
        let (varying_degree, varying_count, varying_knots, varying_periodic) = match fixed_axis {
            SurfaceParameterAxis::U => (
                surface.v_degree(),
                vc,
                surface.v_knots(),
                surface.v_periodic(),
            ),
            SurfaceParameterAxis::V => (
                surface.u_degree(),
                uc,
                surface.u_knots(),
                surface.u_periodic(),
            ),
        };
        if curve.degree() != varying_degree
            || curve.knots() != varying_knots
            || curve.periodic() != varying_periodic
            || curve.pole_count() != varying_count
        {
            return Ok(InverseResolution::NoMatch);
        }
        let (Some(&fixed_min), Some(&fixed_max)) = (fixed_knots.get(1), fixed_knots.get(2)) else {
            return nurbs_boundary_pcurve(ctx, surface, curve, fixed_axis);
        };
        if fixed_degree != 1
            || fixed_count != 2
            || fixed_periodic
            || fixed_knots.as_slice() != [fixed_min, fixed_min, fixed_max, fixed_max]
            || fixed_min >= fixed_max
        {
            return nurbs_boundary_pcurve(ctx, surface, curve, fixed_axis);
        }
        let pole_indices = |varying: usize| match fixed_axis {
            SurfaceParameterAxis::U => (varying, vc + varying),
            SurfaceParameterAxis::V => (varying * vc, varying * vc + 1),
        };
        let weight_mismatch = (0..varying_count).any(|varying| {
            let (a, b) = pole_indices(varying);
            match (
                surface.weight(a / vc, a % vc),
                surface.weight(b / vc, b % vc),
                curve.pole_rows().weight_at(varying),
            ) {
                (None, None, None) => false,
                (Some(a), Some(b), Some(actual)) => {
                    (a.get() - b.get()).abs() > EPS_NURBS_WEIGHT
                        || (a.get() - actual).abs() > EPS_NURBS_WEIGHT
                }
                _ => true,
            }
        });
        if weight_mismatch {
            return Ok(InverseResolution::NoMatch);
        }
        let pole_at = |index: usize| surface.pole(index / vc, index % vc);
        let mut delta_squared = 0.0;
        let mut relative_dot_delta = 0.0;
        for varying in 0..varying_count {
            let (a_index, b_index) = pole_indices(varying);
            let (Some(a), Some(b), Some(point)) = (
                pole_at(a_index),
                pole_at(b_index),
                curve.pole_rows().point_at(varying),
            ) else {
                return Ok(InverseResolution::NoMatch);
            };
            let delta = [b.x - a.x, b.y - a.y, b.z - a.z];
            let relative = [point.x - a.x, point.y - a.y, point.z - a.z];
            delta_squared += delta.iter().map(|value| value * value).sum::<f64>();
            relative_dot_delta += relative
                .iter()
                .zip(delta)
                .map(|(relative, delta)| relative * delta)
                .sum::<f64>();
        }
        let tolerance = inverse_coordinate_tolerance(
            admitted_surface_poles(surface)
                .chain(
                    (0..curve.pole_count()).filter_map(|index| curve.pole_rows().point_at(index)),
                )
                .map(FinitePoint3::get),
        );
        if delta_squared <= f64::EPSILON {
            let all_equal = (0..varying_count).all(|varying| {
                let (Some(a), Some(point)) = (
                    pole_at(pole_indices(varying).0),
                    curve.pole_rows().point_at(varying),
                ) else {
                    return false;
                };
                (point.x - a.x).powi(2) + (point.y - a.y).powi(2) + (point.z - a.z).powi(2)
                    <= tolerance * tolerance
            });
            return Ok(if all_equal {
                InverseResolution::Ambiguous
            } else {
                InverseResolution::NoMatch
            });
        }
        let factor = relative_dot_delta / delta_squared;
        let residual_squared = (0..varying_count)
            .filter_map(|varying| {
                let (a_index, b_index) = pole_indices(varying);
                let a = pole_at(a_index)?;
                let b = pole_at(b_index)?;
                let point = curve.pole_rows().point_at(varying)?;
                Some(
                    (point.x - (a.x + factor * (b.x - a.x))).powi(2)
                        + (point.y - (a.y + factor * (b.y - a.y))).powi(2)
                        + (point.z - (a.z + factor * (b.z - a.z))).powi(2),
                )
            })
            .fold(0.0_f64, f64::max);
        let parameter_tolerance = INVERSE_PARAMETER_TOLERANCE;
        if !factor.is_finite()
            || factor < -parameter_tolerance
            || factor > 1.0 + parameter_tolerance
            || residual_squared > tolerance * tolerance
        {
            return Ok(InverseResolution::NoMatch);
        }
        let fixed = fixed_min + factor.clamp(0.0, 1.0) * (fixed_max - fixed_min);
        let Some(varying_degree) = usize::try_from(varying_degree).ok() else {
            return Ok(InverseResolution::NoMatch);
        };
        let (Some(&varying_min), Some(&varying_max)) = (
            varying_knots.get(varying_degree),
            varying_knots.get(varying_count),
        ) else {
            return Ok(InverseResolution::NoMatch);
        };
        if !varying_min.is_finite() || !varying_max.is_finite() || varying_min >= varying_max {
            return Ok(InverseResolution::NoMatch);
        }
        Ok(isoparametric_line_pcurve(fixed_axis, fixed))
    };
    Ok(resolve_axis_candidates([
        axis_candidate(SurfaceParameterAxis::U)?,
        axis_candidate(SurfaceParameterAxis::V)?,
    ]))
}

/// The active parameter domain of one knot vector: its `degree`-th to
/// `count`-th knot, when the vector states a nonempty interval.
#[must_use]
pub(crate) fn nurbs_active_domain(knots: &[f64], degree: u32, count: usize) -> Option<[f64; 2]> {
    let degree = usize::try_from(degree).ok()?;
    if count <= degree || knots.len() != count.checked_add(degree)?.checked_add(1)? {
        return None;
    }
    let domain = [*knots.get(degree)?, *knots.get(count)?];
    (domain[0] < domain[1]).then_some(domain)
}

fn nurbs_roundoff_equal(left: f64, right: f64, scale: f64) -> bool {
    left.is_finite()
        && right.is_finite()
        && (left - right).abs()
            <= NURBS_POLE_ROUNDOFF_FACTOR
                * 1.0_f64.max(scale.abs()).max(left.abs()).max(right.abs())
}

/// Whether two NURBS curves state the same representation within the pole
/// roundoff factor.
#[must_use]
pub(crate) fn nurbs_representation_matches(
    expected: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    actual: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
) -> bool {
    if expected.degree() != actual.degree()
        || expected.periodic() != actual.periodic()
        || expected.knots().len() != actual.knots().len()
        || expected.pole_count() != actual.pole_count()
    {
        return false;
    }
    let mut scale = 1.0_f64;
    for index in 0..expected.pole_count() {
        let (Some(expected_point), Some(actual_point)) = (
            expected.pole_rows().point_at(index),
            actual.pole_rows().point_at(index),
        ) else {
            return false;
        };
        for value in [
            expected_point.x,
            expected_point.y,
            expected_point.z,
            actual_point.x,
            actual_point.y,
            actual_point.z,
        ] {
            scale = scale.max(value.abs());
        }
        if let Some(weight) = expected.pole_rows().weight_at(index) {
            scale = scale.max(weight.abs());
        }
        if let Some(weight) = actual.pole_rows().weight_at(index) {
            scale = scale.max(weight.abs());
        }
    }
    expected
        .knots()
        .iter()
        .zip(actual.knots().iter())
        .all(|(left, right)| nurbs_roundoff_equal(*left, *right, scale))
        && (0..expected.pole_count()).all(|index| {
            let (Some(left), Some(right)) = (
                expected.pole_rows().point_at(index),
                actual.pole_rows().point_at(index),
            ) else {
                return false;
            };
            nurbs_roundoff_equal(left.x, right.x, scale)
                && nurbs_roundoff_equal(left.y, right.y, scale)
                && nurbs_roundoff_equal(left.z, right.z, scale)
                && match (
                    expected.pole_rows().weight_at(index),
                    actual.pole_rows().weight_at(index),
                ) {
                    (None, None) => true,
                    (Some(left), Some(right)) => nurbs_roundoff_equal(left, right, scale),
                    _ => false,
                }
        })
}

fn nurbs_homogeneous_controls(
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
) -> Option<Vec<[f64; 4]>> {
    let mut controls = Vec::new();
    for index in 0..curve.pole_count() {
        let point = curve.pole_rows().point_at(index)?;
        let weight = curve.pole_rows().weight_at(index).unwrap_or(1.0);
        if weight <= 0.0 {
            return None;
        }
        controls.push([point.x * weight, point.y * weight, point.z * weight, weight]);
    }
    Some(controls)
}

struct HomogeneousCurveLanes {
    knots: Vec<f64>,
    controls: Vec<[f64; 4]>,
}

fn insert_nurbs_homogeneous_knot(
    degree: usize,
    knots: &[f64],
    controls: &[[f64; 4]],
    value: f64,
) -> Option<HomogeneousCurveLanes> {
    let expected_knots = controls
        .len()
        .checked_add(degree)
        .and_then(|count| count.checked_add(1))?;
    if degree == 0
        || controls.is_empty()
        || knots.len() != expected_knots
        || !value.is_finite()
        || knots.iter().any(|knot| !knot.is_finite())
        || !knots.is_sorted()
    {
        return None;
    }
    let n = controls.len() - 1;
    let (Some(&start), Some(&end)) = (knots.get(degree), knots.get(n + 1)) else {
        return None;
    };
    let domain = [start, end];
    if value < domain[0] || value > domain[1] {
        return None;
    }
    let span = if value == domain[1] {
        n
    } else {
        (degree..=n).find(|index| knots[*index] <= value && value < knots[*index + 1])?
    };
    let multiplicity = knots.iter().filter(|knot| **knot == value).count();
    if multiplicity > degree {
        return None;
    }
    let mut inserted_knots = Vec::new();
    inserted_knots.extend_from_slice(&knots[..=span]);
    inserted_knots.push(value);
    inserted_knots.extend_from_slice(&knots[span + 1..]);

    let control_count = controls.len().checked_add(1)?;
    let mut inserted_controls = Vec::new();
    inserted_controls.resize(control_count, [0.0; 4]);
    let prefix_end = span - degree + 1;
    inserted_controls[..prefix_end].copy_from_slice(&controls[..prefix_end]);
    // The knot span never precedes the multiplicity of the inserted value: a
    // refused subtraction states that, where a saturating one would alias an
    // impossible span with span 0 and copy the wrong control run.
    let middle_end = span.checked_sub(multiplicity)?;
    let suffix_start = middle_end;
    inserted_controls[(suffix_start + 1)..].copy_from_slice(&controls[suffix_start..]);
    let middle_start = prefix_end;
    if middle_start <= middle_end {
        for index in middle_start..=middle_end {
            let denominator = knots[index + degree] - knots[index];
            if !denominator.is_finite() || denominator <= 0.0 {
                return None;
            }
            let alpha = (value - knots[index]) / denominator;
            inserted_controls[index] = std::array::from_fn(|axis| {
                alpha * controls[index][axis] + (1.0 - alpha) * controls[index - 1][axis]
            });
        }
    }
    Some(HomogeneousCurveLanes {
        knots: inserted_knots,
        controls: inserted_controls,
    })
}

/// The knots, control points and weights of one clamped NURBS segment, before
/// the carrier mints them.
type ClampedCurveLanes = (Vec<f64>, Vec<cadmpeg_ir::math::Point3>, Option<Vec<f64>>);

/// The clamped segment lanes of `curve` over `domain`. `None` when the curve
/// does not clamp to the domain at all; the lanes themselves are minted by the
/// caller.
fn clamp_nurbs_curve_to_domain_lanes(
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    domain: [f64; 2],
) -> Option<ClampedCurveLanes> {
    if curve.periodic()
        || !domain[0].is_finite()
        || !domain[1].is_finite()
        || domain[0] >= domain[1]
    {
        return None;
    }
    let Ok(degree) = usize::try_from(curve.degree()) else {
        return None;
    };
    let original_domain = nurbs_curve_parameter_domain(curve)?;
    let original_domain = original_domain.endpoints();
    if domain[0] < original_domain[0] || domain[1] > original_domain[1] {
        return None;
    }
    let mut knots = Vec::new();
    knots.extend_from_slice(curve.knots());
    let mut controls = nurbs_homogeneous_controls(curve)?;
    let full_multiplicity = degree.checked_add(1)?;
    for value in domain {
        let multiplicity = knots.iter().filter(|knot| **knot == value).count();
        if multiplicity > full_multiplicity {
            return None;
        }
        for _ in multiplicity..full_multiplicity {
            let inserted = insert_nurbs_homogeneous_knot(degree, &knots, &controls, value)?;
            knots = inserted.knots;
            controls = inserted.controls;
        }
    }
    let (Some(start), Some(end), Some(end_last)) = (
        knots.iter().position(|knot| *knot == domain[0]),
        knots.iter().position(|knot| *knot == domain[1]),
        knots.iter().rposition(|knot| *knot == domain[1]),
    ) else {
        return None;
    };
    if end <= start || end_last < end || end - start == 0 {
        return None;
    }
    let (Some(control_slice), Some(knot_slice)) =
        (controls.get(start..end), knots.get(start..=end_last))
    else {
        return None;
    };
    let expected_knots = control_slice
        .len()
        .checked_add(degree)
        .and_then(|count| count.checked_add(1))?;
    if knot_slice.len() != expected_knots {
        return None;
    }
    let mut segment_knots = Vec::new();
    segment_knots.extend_from_slice(knot_slice);
    let rational = matches!(
        curve.pole_rows(),
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { .. }
    );
    let mut control_points = Vec::new();
    let mut weights = rational.then(Vec::new);
    for &[x, y, z, weight] in control_slice {
        if !weight.is_finite() || weight <= 0.0 {
            return None;
        }
        control_points.push(cadmpeg_ir::math::Point3::new(
            x / weight,
            y / weight,
            z / weight,
        ));
        if let Some(weights) = &mut weights {
            weights.push(weight);
        }
    }
    Some((segment_knots, control_points, weights))
}

/// The clamped segment of `curve` over `domain`, or `None` when the curve
/// does not clamp to it.
///
/// # Errors
///
/// Returns [`cadmpeg_ir::geometry::nurbs::NurbsError`] when the clamped lanes
/// do not admit.
pub fn clamp_nurbs_curve_to_domain(
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    domain: [f64; 2],
) -> Result<Option<cadmpeg_ir::geometry::nurbs::NurbsCurve>, cadmpeg_ir::geometry::nurbs::NurbsError>
{
    let Some((segment_knots, control_points, weights)) =
        clamp_nurbs_curve_to_domain_lanes(curve, domain)
    else {
        return Ok(None);
    };
    Ok(Some(cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        curve.degree(),
        segment_knots,
        control_points,
        weights,
        false,
    )?))
}
