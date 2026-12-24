// SPDX-License-Identifier: Apache-2.0
//! Reparameterize spline pcurves onto their edge's range and join each loop's
//! pcurves within one parameter period.

use std::borrow::Cow;
use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_ir::geometry::pcurve::{
    LinePcurve, PcurveGeometry, PcurveNurbs, PcurveNurbsPoles, WeightedPole2,
};
use cadmpeg_ir::geometry::periods::LoopWalk;
use cadmpeg_ir::geometry::placement::compose_2d;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::topology::Edge;
use cadmpeg_ir::transform::Transform2;
use cadmpeg_ir::units::FinitePoint2;

use super::PcurveEnds;

/// Relative tolerance for a use range to state the edge range unchanged.
const EPS_PARAMETER_RANGE_MATCH: f64 = 1.0e-9;

/// Relative tolerance for two consecutive loop pcurves to meet.
const EPS_LOOP_JOIN: f64 = 1.0e-6;

/// Relative slack on a conic use that spans one whole period.
const EPS_CONIC_PERIOD: f64 = 1.0e-9;

pub(super) fn align_line_to_edge(
    line: &LinePcurve,
    source_range: Option<[f64; 2]>,
    edge: &Edge,
) -> Option<PcurveGeometry> {
    let (Some([source_start, source_end]), Some(target)) = (source_range, edge.param_range())
    else {
        return Some(PcurveGeometry::Line(*line));
    };
    let [target_start, target_end] = target.get();
    if [source_start, source_end] == [target_start, target_end] {
        return Some(PcurveGeometry::Line(*line));
    }
    let scale = (source_end - source_start) / (target_end - target_start);
    let offset = source_start - scale * target_start;
    let origin = line.origin().get();
    let direction = *line.direction().as_raw();
    LinePcurve::try_new(
        Point2::new(
            origin.u + offset * direction.u,
            origin.v + offset * direction.v,
        ),
        Point2::new(scale * direction.u, scale * direction.v),
    )
    .ok()
    .map(PcurveGeometry::Line)
}

pub(super) fn align_placed_line_to_edge(
    geometry: &PcurveGeometry,
    source_range: Option<[f64; 2]>,
    edge: &Edge,
) -> Option<PcurveGeometry> {
    let mut transforms = Vec::new();
    let mut basis = geometry;
    while let PcurveGeometry::Transformed(placed) = basis {
        transforms.push(*placed.transform());
        basis = placed.basis();
    }
    let PcurveGeometry::Line(line) = basis else {
        return None;
    };
    let mut aligned = align_line_to_edge(line, source_range, edge)?;
    for transform in transforms.into_iter().rev() {
        aligned = PcurveGeometry::Transformed(
            cadmpeg_ir::geometry::pcurve::PlacedPcurve::try_new(Box::new(aligned), transform)
                .ok()?,
        );
    }
    Some(aligned)
}

pub(super) fn ranges_match(source_range: Option<[f64; 2]>, edge: &Edge) -> bool {
    let (Some([source_start, source_end]), Some(target)) = (source_range, edge.param_range())
    else {
        return true;
    };
    let [target_start, target_end] = target.get();
    let tolerance = EPS_PARAMETER_RANGE_MATCH
        * (source_end - source_start)
            .abs()
            .max((target_end - target_start).abs())
            .max(1.0);
    (source_start - target_start).abs() <= tolerance && (source_end - target_end).abs() <= tolerance
}

/// A circle or ellipse pcurve under a placement the conic writer cannot bake,
/// such as the reflection that makes a circle run clockwise, has no plain STEP
/// conic. It is written as the exact rational quadratic B-spline of the same
/// arc over the use's parameter range, at most a quarter turn per span, with
/// the placement applied to its poles (an affine map keeps a rational spline
/// exact). Each knot is the conic's own parameter at that pole, so the spline
/// meets the conic at every knot and runs in the same direction; the result
/// then takes the same edge-range mapping and loop joins as any spline pcurve.
/// Any other pcurve is left unchanged.
pub(super) fn lower_placed_conic(
    geometry: &PcurveGeometry,
    source_range: Option<DirectedParameterRange>,
) -> Cow<'_, PcurveGeometry> {
    let lowered = (|| {
        let mut transform = Transform2::identity();
        let mut basis = geometry;
        while let PcurveGeometry::Transformed(placed) = basis {
            transform = compose_2d(transform, *placed.transform())?;
            basis = placed.basis();
        }
        let scaled = |axis: Point2, radius: f64| Point2::new(axis.u * radius, axis.v * radius);
        let (center, x, y) = match basis {
            PcurveGeometry::Circle(circle) => (
                circle.center().get(),
                scaled(circle.x_axis().get(), circle.radius().get()),
                scaled(circle.y_axis().get(), circle.radius().get()),
            ),
            PcurveGeometry::Ellipse(ellipse) => (
                ellipse.center().get(),
                scaled(ellipse.x_axis().get(), ellipse.major_radius().get()),
                scaled(ellipse.y_axis().get(), ellipse.minor_radius().get()),
            ),
            _ => return None,
        };
        if crate::geometry::pcurve_placement_bakes(geometry) {
            return None;
        }
        let [start, end] = source_range.map_or([0.0, TAU], |range| {
            let [a, b] = range.endpoints();
            [a.min(b), a.max(b)]
        });
        let span = end - start;
        if !span.is_finite() || span <= 0.0 || span > TAU * (1.0 + EPS_CONIC_PERIOD) {
            return None;
        }
        let spans = (1_u32..=4)
            .find(|spans| span <= FRAC_PI_2 * f64::from(*spans) * (1.0 + EPS_CONIC_PERIOD))?;
        let step = span / f64::from(spans);
        let weight = (step / 2.0).cos();
        let at = |angle: f64, reach: f64| {
            transform.apply_point(Point2::new(
                center.u + reach * (angle.cos() * x.u + angle.sin() * y.u),
                center.v + reach * (angle.cos() * x.v + angle.sin() * y.v),
            ))
        };
        let mut points = vec![at(start, 1.0)];
        let mut weights = vec![1.0];
        let mut knots = vec![start, start, start];
        let mut angle = start;
        for index in 1..=spans {
            let last = index == spans;
            let next = if last {
                end
            } else {
                start + step * f64::from(index)
            };
            points.push(at(angle + step / 2.0, 1.0 / weight));
            points.push(at(next, 1.0));
            weights.extend([weight, 1.0]);
            knots.extend(std::iter::repeat_n(next, if last { 3 } else { 2 }));
            angle = next;
        }
        let poles = PcurveNurbsPoles::from_lanes(points, Some(weights)).ok()?;
        let nurbs = PcurveNurbs::new(2, knots, poles, false).ok()?;
        Some(PcurveGeometry::Nurbs { nurbs })
    })();
    lowered.map_or_else(|| Cow::Borrowed(geometry), Cow::Owned)
}

/// `SURFACE_CURVE` inherits the 3D curve's parameterization, so a spline
/// pcurve must run on its edge's range. `source_range` is the use interval on
/// the pcurve's own parameter, directed from the edge's start to its end; a
/// decreasing interval runs against the pcurve. The affine map from the edge
/// range onto that interval moves the knots, and a decreasing interval also
/// reverses the knot and pole order. The parameter-space locus is unchanged.
/// The mapping is per use: a shared pcurve can serve different edge ranges.
pub(super) fn align_spline_to_edge<'a>(
    geometry: &'a PcurveGeometry,
    source_range: Option<[f64; 2]>,
    edge: &Edge,
) -> Cow<'a, PcurveGeometry> {
    let aligned = (|| {
        let PcurveGeometry::Nurbs { nurbs } = geometry else {
            return None;
        };
        let [source_start, source_end] = source_range?;
        let [target_start, target_end] = edge.param_range()?.get();
        let source_span = source_end - source_start;
        let target_span = target_end - target_start;
        if !source_span.is_finite()
            || !target_span.is_finite()
            || source_span == 0.0
            || target_span <= 0.0
        {
            return None;
        }
        let tolerance = EPS_PARAMETER_RANGE_MATCH * source_span.abs().max(target_span).max(1.0);
        if (source_start - target_start).abs() <= tolerance
            && (source_end - target_end).abs() <= tolerance
        {
            return None;
        }
        let scale = target_span / source_span;
        let to_edge = |knot: &f64| target_start + (knot - source_start) * scale;
        let reversed = source_span < 0.0;
        let knots = if reversed {
            nurbs.knots().iter().rev().map(to_edge).collect::<Vec<_>>()
        } else {
            nurbs.knots().iter().map(to_edge).collect::<Vec<_>>()
        };
        if knots.iter().any(|knot| !knot.is_finite()) {
            return None;
        }
        let poles = if reversed {
            match nurbs.pole_rows() {
                PcurveNurbsPoles::Polynomial { points } => PcurveNurbsPoles::Polynomial {
                    points: points.iter().rev().copied().collect(),
                },
                PcurveNurbsPoles::Rational { points } => PcurveNurbsPoles::Rational {
                    points: points.iter().rev().copied().collect(),
                },
            }
        } else {
            nurbs.pole_rows().clone()
        };
        let nurbs = PcurveNurbs::new(nurbs.degree(), knots, poles, nurbs.periodic()).ok()?;
        Some(PcurveGeometry::Nurbs { nurbs })
    })();
    aligned.map_or_else(|| Cow::Borrowed(geometry), Cow::Owned)
}

/// Preserve an active spline interval when a vertex can lie off its edge.
pub(super) fn bounded_spline_use(geometry: &PcurveGeometry, edge: &Edge) -> Option<[f64; 2]> {
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return None;
    };
    let range = edge.param_range()?.get();
    let domain = cadmpeg_ir::eval::nurbs_pcurve_parameter_domain(
        nurbs.degree(),
        nurbs.knots(),
        nurbs.control_points().len(),
    )?
    .endpoints();
    (!nurbs.periodic()
        && range != domain
        && domain[0] <= range[0]
        && range[0] < range[1]
        && range[1] <= domain[1])
        .then_some(range)
}

/// The whole-period shift of each pcurve in a loop, given each pcurve's
/// parameter-space start and end in loop order and the `walk` of the loop
/// before its first use. A pcurve that no whole-period shift joins to its
/// predecessor keeps its place.
pub(super) fn loop_period_shifts(ends: &[PcurveEnds], mut walk: LoopWalk) -> Vec<[f64; 2]> {
    let periods = walk.periods();
    ends.iter()
        .map(|&(start, end)| {
            let ends = [start, end];
            let joint = walk.joint(ends);
            let joined = (0..2).all(|axis| {
                let tolerance = EPS_LOOP_JOIN * periods[axis].unwrap_or(1.0).max(1.0);
                joint.gap[axis].abs() <= tolerance
            });
            let shift = if joined { joint.shift } else { [0.0; 2] };
            walk.advance(ends, shift);
            shift
        })
        .collect()
}

/// `geometry` moved by `shift` in parameter space. Only spline pcurves move.
pub(super) fn shifted(geometry: &PcurveGeometry, shift: [f64; 2]) -> Option<PcurveGeometry> {
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return None;
    };
    let moved = |point: FinitePoint2| {
        let point = point.get();
        FinitePoint2::new(Point2::new(point.u + shift[0], point.v + shift[1]))
    };
    let poles = match nurbs.pole_rows() {
        PcurveNurbsPoles::Polynomial { points } => PcurveNurbsPoles::Polynomial {
            points: points
                .iter()
                .copied()
                .map(moved)
                .collect::<Option<Vec<_>>>()?,
        },
        PcurveNurbsPoles::Rational { points } => PcurveNurbsPoles::Rational {
            points: points
                .iter()
                .map(|pole| {
                    Some(WeightedPole2 {
                        point: moved(pole.point)?,
                        weight: pole.weight,
                    })
                })
                .collect::<Option<Vec<_>>>()?,
        },
    };
    let nurbs = PcurveNurbs::new(
        nurbs.degree(),
        nurbs.knots().as_slice().to_vec(),
        poles,
        nurbs.periodic(),
    )
    .ok()?;
    Some(PcurveGeometry::Nurbs { nurbs })
}

#[cfg(test)]
mod tests;
