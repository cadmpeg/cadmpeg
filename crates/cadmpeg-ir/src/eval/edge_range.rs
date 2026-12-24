// SPDX-License-Identifier: Apache-2.0
//! The parameter range of an edge on its curve.
//!
//! An edge runs from its start vertex to its end vertex toward increasing
//! parameter. A curve with a [period](SolvedCurveGeometry::period) passes the
//! same points in each period: a range on it starts within the period and can
//! end past it.

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;

use super::admission::EvaluationAdmission;
use super::{decode, finite_or_refusal, model_curve_parameter_near_point_in_index_with_tolerance};
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::{Curve, SolvedCurveGeometry};
use crate::ids::CurveId;
use crate::index::{ModelIndex, StandardIndex};
use crate::math::portable::Portable;
use crate::math::{wrap_parameter, Point3, Vector3};
use crate::scalar::FiniteReal;
use crate::topology::IncreasingParameterInterval;
use crate::units::FinitePoint3;

const TAU: f64 = std::f64::consts::TAU;

/// Difference in radians within which a sweep is one full turn.
const EPS_EDGE_RANGE_FULL_TURN: f64 = 1.0e-9;

/// Whether an angular sweep, of either sign, is one full turn.
#[must_use]
pub fn is_full_turn(sweep: f64) -> bool {
    (sweep.abs() - TAU).abs() < EPS_EDGE_RANGE_FULL_TURN
}

/// `parameter` moved by whole periods into `period`. A parameter within
/// `seam` below the upper end is the lower end.
#[must_use]
pub fn within_period(
    parameter: f64,
    period: IncreasingParameterInterval,
    seam: f64,
) -> Option<f64> {
    let [lower, upper] = period.endpoints();
    let wrapped = wrap_parameter(parameter, lower, upper)?.get();
    Some(if upper - wrapped <= seam {
        lower
    } else {
        wrapped
    })
}

/// A range moved by whole periods so that it starts within `period`, with the
/// `seam` of [`within_period`]. The sweep is unchanged.
#[must_use]
pub fn canonical_periodic_range(
    [start, end]: [f64; 2],
    period: IncreasingParameterInterval,
    seam: f64,
) -> Option<[f64; 2]> {
    let sweep = end - start;
    let start = within_period(start, period, seam)?;
    let end = start + sweep;
    end.is_finite().then_some([start, end])
}

/// The stored range of a circle or an ellipse in the form that validation
/// admits: a full turn keeps its phase, and another range takes the form of
/// [`canonical_periodic_range`].
#[must_use]
pub fn canonical_conic_range(range: [f64; 2], seam: f64) -> Option<[f64; 2]> {
    if is_full_turn(range[1] - range[0]) {
        return Some(range);
    }
    canonical_periodic_range(range, IncreasingParameterInterval::TURN, seam)
}

/// The range that runs forward from the parameter of a start vertex to the
/// parameter of an end vertex on a curve with `period`, with the `seam` of
/// [`within_period`] at the start. One parameter for both vertices gives one
/// whole period.
#[must_use]
pub fn forward_range(
    [start, end]: [f64; 2],
    period: IncreasingParameterInterval,
    seam: f64,
) -> Option<[f64; 2]> {
    let [lower, upper] = period.endpoints();
    let start = within_period(start, period, seam)?;
    let end = wrap_parameter(end, lower, upper)?.get();
    let end = if end <= start {
        upper + (end - lower)
    } else {
        end
    };
    end.is_finite().then_some([start, end])
}

/// `parameter`, or the end of `domain` that it passes by no more than the
/// allowance at that end.
#[must_use]
pub fn snap_to_domain(
    parameter: f64,
    domain: IncreasingParameterInterval,
    [below, above]: [f64; 2],
) -> f64 {
    let [lower, upper] = domain.endpoints();
    if parameter < lower && lower - parameter <= below {
        lower
    } else if parameter > upper && parameter - upper <= above {
        upper
    } else {
        parameter
    }
}

/// Whether the arc that runs from the angle `start` to the angle `end` through
/// the angle `witness` runs toward increasing angles. `None` where `witness`
/// lies within `slack` of an end, and so on neither arc.
#[must_use]
pub fn arc_runs_forward(start: f64, end: f64, witness: f64, slack: f64) -> Option<bool> {
    let sweep = (end - start).rem_euclid(TAU);
    let passed = (witness - start).rem_euclid(TAU);
    if passed > slack && passed < sweep - slack {
        Some(true)
    } else if passed > sweep + slack && passed < TAU - slack {
        Some(false)
    } else {
        None
    }
}

/// A circle or an ellipse as `center + cos t * axes[0] * radii[0] + sin t *
/// axes[1] * radii[1]`.
struct Conic {
    center: Point3,
    axes: [Vector3; 2],
    radii: [f64; 2],
}

impl Conic {
    fn of(curve: &SolvedCurveGeometry) -> Option<Self> {
        let (center, frame, radii) = match curve {
            SolvedCurveGeometry::Circle(circle) => {
                (circle.center(), circle.frame(), [circle.radius().get(); 2])
            }
            SolvedCurveGeometry::Ellipse(ellipse) => (
                ellipse.center(),
                ellipse.frame(),
                [ellipse.major_radius().get(), ellipse.minor_radius().get()],
            ),
            _ => return None,
        };
        let reference = *frame.reference().as_raw();
        Some(Self {
            center: center.get(),
            axes: [reference, frame.axis().as_raw().cross(reference)],
            radii,
        })
    }

    /// The offsets of `point` from the center along the axes, each over the
    /// radius along that axis.
    fn offsets(&self, point: Point3) -> [f64; 2] {
        let offset = point.vector_from(self.center);
        [
            offset.dot(self.axes[0]) / self.radii[0],
            offset.dot(self.axes[1]) / self.radii[1],
        ]
    }
}

/// The offsets of `point` from the center of a circle or an ellipse along the
/// two axes of its frame, each over the radius along that axis. The curve
/// point at the angle `t` has the offsets `[cos t, sin t]`. `None` for
/// another curve.
#[must_use]
pub fn conic_offsets(curve: &SolvedCurveGeometry, point: Point3) -> Option<[f64; 2]> {
    Some(Conic::of(curve)?.offsets(point))
}

/// The parameter, in `(-π, π]`, of `point` on a circle or an ellipse: the
/// angle of its [`conic_offsets`]. A point on the axis has the angle 0.
#[must_use]
pub fn conic_angle(curve: &SolvedCurveGeometry, point: Point3) -> Option<f64> {
    let [cosine, sine] = conic_offsets(curve, point)?;
    Some(sine.portable_atan2(cosine))
}

/// The [`conic_angle`] of `point` in `[0, 2π)`, where the curve point at that
/// angle lies within `allowance` of `point`. `None` for a point on the axis.
#[must_use]
pub fn conic_angle_within(
    curve: &SolvedCurveGeometry,
    point: Point3,
    allowance: f64,
) -> Option<f64> {
    let conic = Conic::of(curve)?;
    let [cosine, sine] = conic.offsets(point);
    let length = cosine.portable_hypot(sine);
    if length.is_nan() || length <= 0.0 {
        return None;
    }
    let at_angle = conic
        .center
        .translated(conic.axes[0], conic.radii[0] * cosine / length)
        .translated(conic.axes[1], conic.radii[1] * sine / length);
    if point.distance(at_angle) <= allowance {
        within_period(
            sine.portable_atan2(cosine),
            IncreasingParameterInterval::TURN,
            0.0,
        )
    } else {
        None
    }
}

/// The domain that an edge with no range runs over on a curve that does not
/// repeat: the interval that the curve states, or the knot domain of a clamped
/// NURBS curve at any placement. Validation checks the vertices of such an
/// edge at the two ends.
pub(crate) fn bounded_domain(curve: &Curve) -> Option<[f64; 2]> {
    curve
        .parameter_range
        .or_else(|| {
            let solved = curve.geometry.solved()?;
            match solved.period() {
                Some(_) => None,
                None => solved.closed_traversal_range(),
            }
        })
        .map(IncreasingParameterInterval::endpoints)
}

/// The interval over which the curve `curve` of the model runs, and whether
/// the curve repeats with it: `[0, span]` for a trimmed curve, and for a curve
/// with no construction the
/// [closed traversal](SolvedCurveGeometry::closed_traversal_range) of its
/// solved form. `None` for a curve of another construction.
#[must_use]
pub fn model_curve_interval(
    index: &ModelIndex<'_>,
    curve: &CurveId,
) -> Option<(IncreasingParameterInterval, bool)> {
    if let Some(construction) = index
        .procedural_curves_for_curve(curve.as_str(), StandardIndex)
        .and_then(|constructions| constructions.first().copied())
    {
        let ProceduralCurveDefinition::Subset(subset) = construction.definition() else {
            return None;
        };
        let [start, end] = subset.parameter_range().endpoints();
        return Some((IncreasingParameterInterval::new([0.0, end - start])?, false));
    }
    let solved = index
        .curves(curve.as_str(), StandardIndex)?
        .geometry
        .solved()?;
    Some((solved.closed_traversal_range()?, solved.period().is_some()))
}

/// The parameters of the two ends of an edge on its curve: for each end, the
/// parameter of a curve point within the stated distance of the position of
/// its vertex. `None` where an end has no such parameter.
///
/// Where the curve states an interval or is a clamped NURBS curve, the start
/// inverts from the start of that domain and the end from its end, so that
/// the one vertex of a closed curve gives both ends. On another curve the
/// start inverts from 0 and the end from the parameter of the start.
///
/// # Errors
///
/// Returns a resource-limit error where the inversion exhausts a ceiling of
/// the session `ctx`.
pub fn vertex_parameters(
    ctx: &DecodeContext<'_>,
    index: &ModelIndex<'_>,
    curve: &CurveId,
    [(start, start_allowance), (end, end_allowance)]: [(Point3, f64); 2],
) -> Result<Option<[f64; 2]>, CodecError> {
    let Some(carrier) = index.curves(curve.as_str(), StandardIndex) else {
        return Ok(None);
    };
    let domain = bounded_domain(carrier);
    let invert = |point, seed, allowance| {
        model_curve_parameter_near_point_in_index_with_tolerance(
            ctx, index, curve, point, seed, allowance,
        )
        .map(|parameter| parameter.map(FiniteReal::get))
    };
    let Some(first) = invert(start, domain.map_or(0.0, |[low, _]| low), start_allowance)? else {
        return Ok(None);
    };
    let last = invert(end, domain.map_or(first, |[_, high]| high), end_allowance)?;
    Ok(last.map(|last| [first, last]))
}

/// The point where `curve` starts over `range`, and the distance from it to
/// the point where the curve ends. The curve closes over `range` where that
/// distance is within the tolerance of the edge.
///
/// # Errors
///
/// Returns the resource limit that an evaluation reaches.
pub fn closure<'ctx, 'arena: 'ctx>(
    admission: impl Into<EvaluationAdmission<'ctx, 'arena>>,
    curve: &SolvedCurveGeometry,
    [start, end]: [f64; 2],
) -> Result<Option<(FinitePoint3, f64)>, ResourceLimit> {
    let admission = admission.into();
    let point =
        |parameter| finite_or_refusal(decode::curve_point_solved(admission, curve, parameter));
    let (Some(first), Some(last)) = (point(start)?, point(end)?) else {
        return Ok(None);
    };
    let gap = first.get().distance(last.get());
    Ok(gap.is_finite().then_some((first, gap)))
}

#[cfg(test)]
mod tests;
