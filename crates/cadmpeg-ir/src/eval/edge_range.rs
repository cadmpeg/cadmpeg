// SPDX-License-Identifier: Apache-2.0
//! The parameter range of an edge on its curve.
//!
//! An edge runs from its start vertex to its end vertex toward increasing
//! parameter. A curve with a [period](SolvedCurveGeometry::period) passes the
//! same points in each period: a range on it starts within the period and can
//! end past it.

use std::collections::HashSet;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;

use super::admission::EvaluationAdmission;
use super::{decode, finite_or_refusal, model_curve_parameter_near_point_in_index_with_tolerance};
use crate::geometry::nurbs::nurbs_curve_parameter_domain;
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::surface_curves::SurfaceCurveFamily;
use crate::geometry::{Curve, ProceduralCurve, SolvedCurveGeometry};
use crate::ids::CurveId;
use crate::index::{ModelIndex, StandardIndex};
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};
use crate::scalar::wrap_parameter;
use crate::scalar::FinitePoint3;
use crate::scalar::FiniteReal;
use crate::scalar::IncreasingParameterInterval;
use crate::topology::Sense;

const TAU: f64 = std::f64::consts::TAU;

const EPS_EDGE_RANGE_FULL_TURN: f64 = 1.0e-9;

const EPS_EDGE_RANGE_SEAM: f64 = 1.0e-9;

/// The allowance below the upper end of `period` within which an edge starts
/// at the lower end: [`EPS_EDGE_RANGE_SEAM`] of a turn, and the same part of
/// another period. The parameter of a vertex at the seam rounds to either side
/// of it, and without an allowance the range starts at one end of the period or
/// at the other by the last digit.
#[must_use]
pub fn seam_allowance(period: IncreasingParameterInterval) -> f64 {
    let [lower, upper] = period.endpoints();
    // Half the bounds first: the difference of two finite bounds can overflow.
    EPS_EDGE_RANGE_SEAM * ((0.5 * upper - 0.5 * lower) / std::f64::consts::PI)
}

/// Whether an angular sweep, of either sign, is one full turn.
#[must_use]
pub fn is_full_turn(sweep: f64) -> bool {
    crate::scalar::is_full_turn(sweep, EPS_EDGE_RANGE_FULL_TURN)
}

/// A range moved by whole periods so that it starts within `period`. A start
/// within `seam` below the upper end is the lower end. The sweep is unchanged.
#[must_use]
pub fn canonical_periodic_range(
    [start, end]: [f64; 2],
    period: IncreasingParameterInterval,
    seam: f64,
) -> Option<[f64; 2]> {
    let [lower, upper] = period.endpoints();
    let wrapped = wrap_parameter(start, lower, upper)?.get();
    let first = if upper - wrapped <= seam {
        lower
    } else {
        wrapped
    };
    let last = first + (end - start);
    last.is_finite().then_some([first, last])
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
/// parameter of an end vertex on a curve with `period`. One parameter for both
/// vertices gives one whole period. A start within `seam` below the upper end
/// of the period is the lower end, unless the whole range lies there.
#[must_use]
pub fn forward_range(
    [start, end]: [f64; 2],
    period: IncreasingParameterInterval,
    seam: f64,
) -> Option<[f64; 2]> {
    let [lower, upper] = period.endpoints();
    let first = wrap_parameter(start, lower, upper)?.get();
    let last = wrap_parameter(end, lower, upper)?.get();
    let at_seam = upper - first <= seam;
    let range = if first == last {
        let first = if at_seam { lower } else { first };
        [first, upper + (first - lower)]
    } else if first < last {
        [first, last]
    } else if at_seam && lower < last {
        [lower, last]
    } else {
        [first, upper + (last - lower)]
    };
    range[1].is_finite().then_some(range)
}

/// The range of an edge between the parameters of its start and its end, and
/// the sense in which the edge runs through it. On a curve with `period` the
/// edge runs forward over the [`forward_range`], with the [`seam_allowance`].
/// On another curve a decreasing pair gives the reversed sense. `None` where
/// both ends have one parameter on a curve that does not repeat.
#[must_use]
pub fn directed_range(
    [start, end]: [f64; 2],
    period: Option<IncreasingParameterInterval>,
) -> Option<([f64; 2], Sense)> {
    if let Some(period) = period {
        return Some((
            forward_range([start, end], period, seam_allowance(period))?,
            Sense::Forward,
        ));
    }
    if start < end {
        Some(([start, end], Sense::Forward))
    } else if end < start {
        Some(([end, start], Sense::Reversed))
    } else {
        None
    }
}

/// The [`forward_range`] between two angles on a circle or an ellipse, with
/// the [`seam_allowance`] of a turn.
#[must_use]
pub fn forward_arc(ends: [f64; 2]) -> Option<[f64; 2]> {
    let turn = IncreasingParameterInterval::TURN;
    forward_range(ends, turn, seam_allowance(turn))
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

/// `parameter` in `domain`, moved onto the end that it passes by no more than
/// `allowance`. `None` where it passes an end by more.
#[must_use]
pub fn within_domain(
    parameter: f64,
    domain: IncreasingParameterInterval,
    allowance: f64,
) -> Option<f64> {
    let parameter = snap_to_domain(parameter, domain, [allowance; 2]);
    let [lower, upper] = domain.endpoints();
    (lower..=upper).contains(&parameter).then_some(parameter)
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

/// Whether the arc from the angle `ends[0]` to the angle `ends[1]` that the
/// ordered `samples` follow runs toward increasing angles. Equal ends bound a
/// whole turn. A step from an end or a sample to the next runs back by at most
/// `slack` and forward by at most `largest_step` and `slack`. `None` where the
/// samples follow neither arc or both.
#[must_use]
pub fn sampled_arc_runs_forward(
    ends: [f64; 2],
    samples: &[f64],
    largest_step: f64,
    slack: f64,
) -> Option<bool> {
    let follow = |direction: f64| {
        let offset = |angle: f64| (direction * (angle - ends[0])).rem_euclid(TAU);
        let sweep = if ends[0] == ends[1] {
            TAU
        } else {
            offset(ends[1])
        };
        let mut previous = 0.0;
        for &sample in samples {
            let mut current = offset(sample);
            if previous <= slack && TAU - current <= slack {
                current = 0.0;
            } else if current <= slack && previous - current > slack && sweep + slack >= TAU {
                current = TAU;
            }
            if !(-slack..=largest_step + slack).contains(&(current - previous))
                || current > sweep + slack
            {
                return false;
            }
            previous = current.min(sweep);
        }
        sweep - previous <= largest_step + slack
    };
    match [follow(1.0), follow(-1.0)] {
        [true, false] => Some(true),
        [false, true] => Some(false),
        _ => None,
    }
}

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
        wrap_parameter(sine.portable_atan2(cosine), 0.0, TAU).map(FiniteReal::get)
    } else {
        None
    }
}

fn curve_parameter_interval(
    index: Option<&ModelIndex<'_>>,
    curve: &Curve,
    allow_periodic: bool,
) -> Option<IncreasingParameterInterval> {
    index
        .and_then(|index| trim_interval(index, &curve.id))
        .or_else(|| {
            let construction = index.and_then(|index| construction_of(index, curve));
            stated_interval(curve, construction, allow_periodic)
        })
}

/// The interval that `curve` or its parameterization states, else the closed
/// traversal of its [parameter geometry](Curve::parameter_geometry).
pub(super) fn stated_interval(
    curve: &Curve,
    construction: Option<&ProceduralCurve>,
    allow_periodic: bool,
) -> Option<IncreasingParameterInterval> {
    curve
        .parameter_range
        .or_else(|| {
            let parameterization = construction?.definition().intersection_parameterization()?;
            Some(parameterization.parameter_range())
        })
        .or_else(|| {
            let solved = curve.parameter_geometry(construction)?;
            (allow_periodic || solved.period().is_none())
                .then(|| solved.closed_traversal_range())?
        })
}

/// The construction that owns `curve` in the model.
pub(super) fn construction_of<'a>(
    index: &ModelIndex<'a>,
    curve: &Curve,
) -> Option<&'a ProceduralCurve> {
    let construction = curve.geometry.procedural_construction()?;
    index.procedural_curves(construction.as_str(), StandardIndex)
}

/// The [parameter geometry](Curve::parameter_geometry) of the curve `curve` of
/// the model.
pub(super) fn parameter_geometry<'a>(
    index: &ModelIndex<'a>,
    curve: &CurveId,
) -> Option<&'a SolvedCurveGeometry> {
    let curve = index.curves(curve.as_str(), StandardIndex)?;
    curve.parameter_geometry(construction_of(index, curve))
}

pub fn bounded_domain(curve: &Curve) -> Option<[f64; 2]> {
    curve_parameter_interval(None, curve, false).map(IncreasingParameterInterval::endpoints)
}

fn trim_interval(index: &ModelIndex<'_>, curve: &CurveId) -> Option<IncreasingParameterInterval> {
    let construction = index
        .procedural_curves_for_curve(curve.as_str(), StandardIndex)?
        .first()?;
    let ProceduralCurveDefinition::Subset(subset) = construction.definition() else {
        return None;
    };
    let [start, end] = subset.parameter_range().endpoints();
    IncreasingParameterInterval::new([0.0, end - start])
}

/// The [period](SolvedCurveGeometry::period) with which the curve `curve` of
/// the model repeats. `None` for a trimmed curve: an edge on it stays within
/// the trim.
#[must_use]
pub fn model_curve_period(
    index: &ModelIndex<'_>,
    curve: &CurveId,
) -> Option<IncreasingParameterInterval> {
    if trim_interval(index, curve).is_some() {
        return None;
    }
    parameter_geometry(index, curve)?.period()
}

/// The parameters of one turn of a `curve` that closes: its
/// [period](SolvedCurveGeometry::period), or the knot domain of a B-spline
/// whose ends meet and that states no period.
///
/// # Errors
///
/// Returns the resource limit that an evaluation reaches.
pub fn closed_turn<'ctx, 'arena: 'ctx>(
    admission: impl Into<EvaluationAdmission<'ctx, 'arena>>,
    curve: &SolvedCurveGeometry,
) -> Result<Option<[f64; 2]>, ResourceLimit> {
    if let Some(period) = curve.period() {
        return Ok(Some(period.endpoints()));
    }
    let SolvedCurveGeometry::Nurbs(nurbs) = curve else {
        return Ok(None);
    };
    let Some(domain) = nurbs_curve_parameter_domain(nurbs) else {
        return Ok(None);
    };
    let domain = domain.endpoints();
    let gap = closure(admission, curve, domain)?;
    Ok(gap
        .is_some_and(|(start, gap)| closes_within_rounding(start.get(), gap))
        .then_some(domain))
}

/// The parameter in the knot domain of the B-spline `curve` that has the same
/// place as `parameter` on the [closed turn](closed_turn). It is `parameter`
/// itself within the domain, on an open curve and on another curve.
///
/// # Errors
///
/// Returns the resource limit that an evaluation reaches.
pub fn parameter_in_closed_turn<'ctx, 'arena: 'ctx>(
    admission: impl Into<EvaluationAdmission<'ctx, 'arena>>,
    curve: &SolvedCurveGeometry,
    parameter: f64,
) -> Result<f64, ResourceLimit> {
    let SolvedCurveGeometry::Nurbs(nurbs) = curve else {
        return Ok(parameter);
    };
    if nurbs_curve_parameter_domain(nurbs).is_none_or(|domain| {
        let [low, high] = domain.endpoints();
        (low..=high).contains(&parameter)
    }) {
        return Ok(parameter);
    }
    Ok(
        closed_turn(admission, curve)?.map_or(parameter, |[first, last]| {
            first + (parameter - first).rem_euclid(last - first)
        }),
    )
}

/// The range of an edge that covers the whole of `curve`: the parameters of a
/// trimmed curve, the interval that the curve states, or the
/// [closed traversal](SolvedCurveGeometry::closed_traversal_range) of its
/// solved form.
#[must_use]
pub fn whole_range(index: &ModelIndex<'_>, curve: &Curve) -> Option<[f64; 2]> {
    curve_parameter_interval(Some(index), curve, true).map(IncreasingParameterInterval::endpoints)
}

pub fn seed_domain(index: &ModelIndex<'_>, curve: &Curve) -> Option<[f64; 2]> {
    let mut curve = curve;
    let mut visited = HashSet::new();
    while visited.insert(curve.id.as_str()) {
        if let Some(stated) = curve_parameter_interval(Some(index), curve, false) {
            return Some(stated.endpoints());
        }
        let construction = index
            .procedural_curves_for_curve(curve.id.as_str(), StandardIndex)
            .and_then(<[_]>::first);
        let source = match construction.map(|construction| construction.definition()) {
            Some(ProceduralCurveDefinition::Replica { source, .. }) => source,
            Some(ProceduralCurveDefinition::SpatialOffset(offset)) => offset.source(),
            Some(ProceduralCurveDefinition::Helix(helix)) => {
                return Some(helix.angle_range().get())
            }
            Some(ProceduralCurveDefinition::SurfaceCurve {
                family: SurfaceCurveFamily::Parametric { context, .. },
                ..
            }) => return Some(context.parameter_range().endpoints()),
            _ => {
                let SolvedCurveGeometry::Polyline(polyline) = curve.geometry.solved()?.unplaced()
                else {
                    return None;
                };
                let last = polyline.point_count().checked_sub(1)?;
                return Some([
                    polyline.parameter_at(0)?.get(),
                    polyline.parameter_at(last)?.get(),
                ]);
            }
        };
        curve = index.curves(source.as_str(), StandardIndex)?;
    }
    None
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
    if index
        .procedural_curves_for_curve(curve.as_str(), StandardIndex)
        .is_some_and(|constructions| !constructions.is_empty())
    {
        return Some((trim_interval(index, curve)?, false));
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
/// Where the curve has a [`seed_domain`], the start inverts from the start of
/// that domain and the end from its end, so that the one vertex of a closed
/// curve gives both ends. On another curve the start inverts from 0 and the end
/// from the parameter of the start.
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
    let domain = seed_domain(index, carrier);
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

/// The largest finite distance from each vertex in `points` to `curve` at its
/// corresponding parameter in `params`. Returns `0.0` where neither evaluation
/// yields a finite point.
///
/// # Errors
///
/// Returns a resource-limit error where curve evaluation exhausts a ceiling of
/// the session `ctx`.
pub fn worst_endpoint_offset(
    ctx: &DecodeContext<'_>,
    index: &ModelIndex<'_>,
    curve: &CurveId,
    points: [Point3; 2],
    params: [f64; 2],
) -> Result<f64, CodecError> {
    let mut worst = 0.0f64;
    for (point, parameter) in points.into_iter().zip(params) {
        if let Some(foot) = finite_or_refusal(super::model_curve_point_by_id(
            EvaluationAdmission::Decode(ctx),
            index,
            curve,
            parameter,
        ))? {
            worst = worst.max(foot.get().distance(point));
        }
    }
    Ok(worst)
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
    let point = |parameter| finite_or_refusal(decode::curve_point(admission, curve, parameter));
    let (Some(first), Some(last)) = (point(start)?, point(end)?) else {
        return Ok(None);
    };
    let gap = first.get().distance(last.get());
    Ok(gap.is_finite().then_some((first, gap)))
}

/// Whether a curve that starts at `start` and ends at the distance `gap` from
/// it is closed. The gap can be the rounding of the coordinates, not more.
#[must_use]
pub fn closes_within_rounding(start: Point3, gap: f64) -> bool {
    let scale = start.distance(Point3::new(0.0, 0.0, 0.0)).max(1.0);
    gap <= scale * (f64::EPSILON * 1024.0)
}

/// Whether `geometry` (bare or under `Transformed`) is one of the five
/// analytic curve kinds: line, circle, ellipse, parabola, or hyperbola.
#[must_use]
pub fn is_analytic_curve(geometry: &SolvedCurveGeometry) -> bool {
    matches!(
        geometry.unplaced(),
        SolvedCurveGeometry::Line(_)
            | SolvedCurveGeometry::Circle(_)
            | SolvedCurveGeometry::Ellipse(_)
            | SolvedCurveGeometry::Parabola(_)
            | SolvedCurveGeometry::Hyperbola(_)
    )
}

/// World-space projection of `point` onto the frame of a `Circle` or `Ellipse`
/// (bare or under `Transformed`): `(world_in_plane_distance, circle_offset)`.
/// `circle_offset` is `Some((in_plane - radius).hypot(along_axis))` only for an
/// unplaced `Circle`. Returns `None` for non-conic curves or singular transforms.
#[must_use]
pub fn conic_frame_projection(
    geometry: &SolvedCurveGeometry,
    point: Point3,
) -> Option<(f64, Option<f64>)> {
    let (current, transforms) = geometry.unplaced_with_placements();
    let mut local = point;
    for transform in &transforms {
        let inverse = transform.try_inverse_affine().ok()?;
        local = inverse.apply_point(local)?.get();
    }
    let (center, frame, circle_radius) = match current {
        SolvedCurveGeometry::Circle(circle) => (
            circle.center().get(),
            circle.frame(),
            Some(circle.radius().get()),
        ),
        SolvedCurveGeometry::Ellipse(ellipse) => (ellipse.center().get(), ellipse.frame(), None),
        _ => return None,
    };
    let axis = *frame.axis().as_raw();
    let reference = *frame.reference().as_raw();
    let transverse = axis.cross(reference);
    let delta = local.vector_from(center);
    let local_in_plane = delta.dot(reference).portable_hypot(delta.dot(transverse));
    let along_axis = delta.dot(axis);
    if !local_in_plane.is_finite() || !along_axis.is_finite() {
        return None;
    }
    if transforms.is_empty() {
        let offset = circle_radius
            .map(|radius| (local_in_plane - radius).portable_hypot(along_axis))
            .filter(|offset| offset.is_finite());
        return Some((local_in_plane, offset));
    }
    let mut axis_foot = center.translated(axis, along_axis);
    for transform in transforms.into_iter().rev() {
        axis_foot = transform.apply_point(axis_foot)?.get();
    }
    let world_in_plane = point.distance(axis_foot);
    world_in_plane.is_finite().then_some((world_in_plane, None))
}

/// Whether unconstrained foot inversion is admissible for `point` on
/// `geometry`: true for all five analytic curve kinds, except a point within
/// world-space `tolerance` of a circle/ellipse axis (or under a singular
/// transform).
#[must_use]
pub fn analytic_fallback_allowed(
    geometry: &SolvedCurveGeometry,
    point: Point3,
    tolerance: f64,
) -> bool {
    match geometry.unplaced() {
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => {
            conic_frame_projection(geometry, point)
                .is_some_and(|(in_plane, _)| in_plane > tolerance)
        }
        SolvedCurveGeometry::Line(_)
        | SolvedCurveGeometry::Parabola(_)
        | SolvedCurveGeometry::Hyperbola(_) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
