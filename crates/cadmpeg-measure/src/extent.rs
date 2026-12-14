// SPDX-License-Identifier: Apache-2.0
//! Axial range, angular sweep and cross-section radius range of cylinder
//! and cone faces.
//!
//! On a cylinder every `u`-isoline is a full line, and on a cone a ray from
//! the apex; a linear coordinate is monotone along each. So the extremes of
//! the axial coordinate over a face lie on its boundary or at a member apex,
//! and the face's projection onto the circle of directions is the union of
//! its boundary pieces' `u`-ranges. A loop that wraps the axis covers the
//! full circle.

use cadmpeg_ir::math::Point3;

use crate::bbox::curve_range;
use crate::boundary::piece::{Piece, Source};
use crate::boundary::{LoopKind, ResolvedFace};
use crate::canonical::surface::{Axis, Chart};
use crate::context::Eval;
use crate::failure::Measure;
use crate::quadrature::extrema;
use crate::region::{Membership, Region};
use crate::tolerance::INVERSION_PARAMETER_RESOLUTION;

/// The axial coordinate range of a face, in millimetres from the axis
/// origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AxialRange {
    pub(crate) min: f64,
    pub(crate) max: f64,
    pub(crate) numeric_error: f64,
}

/// The angular sweep of a face about the axis.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AngularSweep {
    pub(crate) value: f64,
    pub(crate) full: bool,
    /// Covered intervals, start in `[0, 2π)`, sorted by start.
    pub(crate) intervals: Vec<[f64; 2]>,
    pub(crate) numeric_error: f64,
}

/// The axial coordinate of `point`.
fn axial(axis: &Axis, point: Point3) -> f64 {
    point.vector_from(axis.origin).dot(axis.direction)
}

/// The axial range over every boundary piece and vertex loop, and the apex
/// when it is a member of the region.
pub(crate) fn axial_range(
    eval: &Eval<'_, '_>,
    axis: &Axis,
    resolved: &ResolvedFace<'_>,
    region: &Region,
) -> Measure<AxialRange> {
    let mut range = AxialRange {
        min: f64::INFINITY,
        max: f64::NEG_INFINITY,
        numeric_error: 0.0,
    };
    let mut include = |value: f64| {
        range.min = range.min.min(value);
        range.max = range.max.max(value);
    };
    let base = axis
        .origin
        .vector_from(Point3::new(0.0, 0.0, 0.0))
        .dot(axis.direction);
    let mut numeric_error: f64 = 0.0;
    for resolution in &resolved.loops {
        let resolved_loop = resolution.outcome.as_ref().map_err(Clone::clone)?;
        if let LoopKind::Vertex(point) = resolved_loop.kind {
            include(axial(axis, point));
        }
        for piece in &resolved_loop.pieces {
            match &piece.source {
                Source::Segment { point, .. } => include(axial(axis, *point)),
                Source::Curve(curve) => {
                    let found = curve_range(eval, curve, [piece.t0, piece.t1], axis.direction)?;
                    include(found.min - base);
                    include(found.max - base);
                    numeric_error = numeric_error.max(found.numeric_error);
                }
                Source::Pcurve { chart, .. } => {
                    let mut charge = |units| eval.charge(units);
                    let mut f = |t: f64| -> Measure<([f64; 1], [f64; 1])> {
                        let sample = piece.sample(eval, chart, t)?;
                        Ok(([axis.h * sample.uv[1]], [axis.h * sample.duv[1]]))
                    };
                    let [found] = extrema(
                        &mut charge,
                        &mut f,
                        piece.t0,
                        piece.t1,
                        &piece.breaks(),
                        [0.0],
                    )?;
                    include(found.min);
                    include(found.max);
                    numeric_error = numeric_error.max(found.error);
                }
            }
        }
    }
    if let Some(apex) = region.apex {
        include(axial(axis, apex));
    }
    range.numeric_error = numeric_error;
    Ok(range)
}

/// The lifted ranges of `u` and `v` along one piece.
fn piece_ranges(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    piece: &Piece<'_>,
) -> Measure<[([f64; 2], f64); 2]> {
    if piece.synthesized() {
        let start = piece.uv(eval, chart, piece.t0)?;
        let end = piece.uv(eval, chart, piece.t1)?;
        return Ok([0, 1].map(|axis| {
            (
                [start[axis].min(end[axis]), start[axis].max(end[axis])],
                0.0,
            )
        }));
    }
    let mut charge = |units| eval.charge(units);
    let mut uncertainty = [0.0_f64; 2];
    let mut f = |t: f64| -> Measure<([f64; 2], [f64; 2])> {
        let sample = piece.sample(eval, chart, t)?;
        for (bound, sampled) in uncertainty.iter_mut().zip(sample.uncertainty) {
            *bound = bound.max(sampled);
        }
        Ok((sample.uv, sample.duv))
    };
    let found = extrema(
        &mut charge,
        &mut f,
        piece.t0,
        piece.t1,
        &piece.breaks(),
        parameter_precision(chart)?,
    )?;
    let [u, v] = found;
    Ok([
        ([u.min, u.max], u.error + uncertainty[0]),
        ([v.min, v.max], v.error + uncertainty[1]),
    ])
}

/// The precision of a piece's lifted parameters: the inversion resolution
/// on a NURBS or canal chart, zero on an analytic one.
fn parameter_precision(chart: &Chart<'_>) -> Measure<[f64; 2]> {
    if let Chart::Canal(canal) = chart {
        return canal.parameter_resolution();
    }
    Ok(chart.domain().map_or([0.0; 2], |domain| {
        domain.map(|[low, high]| INVERSION_PARAMETER_RESOLUTION * (high - low))
    }))
}

/// The parameter ranges of a face on a NURBS carrier: the domain when the
/// region reaches the domain's natural edges, else the range of the
/// boundary pieces.
pub(crate) fn parameter_ranges(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    resolved: &ResolvedFace<'_>,
    region: &Region,
) -> Measure<[AxialRange; 2]> {
    if let (Some(domain), true) = (chart.domain(), region.exterior != 0.0) {
        return Ok(domain.map(|[min, max]| AxialRange {
            min,
            max,
            numeric_error: 0.0,
        }));
    }
    boundary_parameter_ranges(eval, chart, resolved)
}

/// The ranges of `u` and `v` over the boundary pieces of a face.
pub(crate) fn boundary_parameter_ranges(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    resolved: &ResolvedFace<'_>,
) -> Measure<[AxialRange; 2]> {
    let mut ranges = [0, 1].map(|_| AxialRange {
        min: f64::INFINITY,
        max: f64::NEG_INFINITY,
        numeric_error: 0.0,
    });
    for resolution in &resolved.loops {
        let resolved_loop = resolution.outcome.as_ref().map_err(Clone::clone)?;
        for piece in &resolved_loop.pieces {
            let found = piece_ranges(eval, chart, piece)?;
            for (range, ([low, high], error)) in ranges.iter_mut().zip(found) {
                range.min = range.min.min(low);
                range.max = range.max.max(high);
                range.numeric_error = range.numeric_error.max(error);
            }
        }
    }
    Ok(ranges)
}

/// The angular sweep: the measure of the union, on the circle, of every
/// piece's lifted `u`-range. `tolerance` is the angular allowance.
pub(crate) fn angular_sweep(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    resolved: &ResolvedFace<'_>,
    tolerance: f64,
) -> Measure<AngularSweep> {
    let period = std::f64::consts::TAU;
    let mut ranges = Vec::new();
    let mut numeric_error: f64 = 0.0;
    let mut wraps = false;
    for resolution in &resolved.loops {
        let resolved_loop = resolution.outcome.as_ref().map_err(Clone::clone)?;
        if resolved_loop.net_shift[0] != 0 {
            wraps = true;
        }
        for piece in &resolved_loop.pieces {
            let [(range, error), _] = piece_ranges(eval, chart, piece)?;
            ranges.push(range);
            numeric_error = numeric_error.max(error);
        }
    }
    if wraps {
        return Ok(full_sweep(period));
    }
    Ok(union_on_circle(
        &ranges,
        period,
        tolerance,
        2.0 * numeric_error,
    ))
}

/// The latitude range and angular sweep of a sphere face.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SphereExtent {
    pub(crate) latitude: AxialRange,
    pub(crate) sweep: AngularSweep,
}

impl SphereExtent {
    /// The extent of a sphere with a negative radius in the frame of its
    /// stored axis and reference direction. Its chart point is
    /// `c + R(cos v(cos u·e1 + sin u·e2) + sin v·a)` with `R < 0`, which is
    /// the point at latitude `−v` and longitude `u + π` of the sphere of
    /// radius `|R|` in the same frame.
    pub(crate) fn mirrored(self) -> Self {
        let period = std::f64::consts::TAU;
        let half = std::f64::consts::PI;
        let latitude = AxialRange {
            min: -self.latitude.max,
            max: -self.latitude.min,
            numeric_error: self.latitude.numeric_error,
        };
        if self.sweep.full {
            return Self {
                latitude,
                sweep: self.sweep,
            };
        }
        let mut intervals: Vec<[f64; 2]> = self
            .sweep
            .intervals
            .iter()
            .map(|[start, end]| {
                let turned = start + half;
                let back = if turned >= period { period } else { 0.0 };
                [turned - back, end + half - back]
            })
            .collect();
        intervals.sort_by(|left, right| left[0].total_cmp(&right[0]));
        Self {
            latitude,
            sweep: AngularSweep {
                intervals,
                ..self.sweep
            },
        }
    }
}

/// The latitude range and angular sweep of a sphere face under its region,
/// or under the complement region when `complement` is set. A latitude
/// circle or meridian that misses the boundary lies wholly in the region or
/// wholly out of it, so one membership test decides each gap between the
/// boundary's ranges. Pole pieces carry no direction and do not enter the
/// sweep.
pub(crate) fn sphere_extent(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    resolved: &ResolvedFace<'_>,
    membership: &Membership,
    complement: bool,
    tolerance: f64,
) -> Measure<SphereExtent> {
    let half = std::f64::consts::FRAC_PI_2;
    let member = |uv: [f64; 2]| -> Measure<bool> { Ok(membership.member(uv)? != complement) };
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    let mut latitude_error: f64 = 0.0;
    let mut ranges = Vec::new();
    let mut sweep_error: f64 = 0.0;
    let mut wraps = false;
    for resolution in &resolved.loops {
        let resolved_loop = resolution.outcome.as_ref().map_err(Clone::clone)?;
        if resolved_loop.net_shift[0] != 0 {
            wraps = true;
        }
        if let LoopKind::Vertex(point) = resolved_loop.kind {
            if let Some([_, v]) = chart.invert(eval, point, None, 0.0)? {
                low = low.min(v);
                high = high.max(v);
            }
        }
        for piece in &resolved_loop.pieces {
            let [(range, error), ([start, end], latitude)] = piece_ranges(eval, chart, piece)?;
            low = low.min(start);
            high = high.max(end);
            latitude_error = latitude_error.max(latitude);
            if !piece.synthesized() {
                ranges.push(range);
                sweep_error = sweep_error.max(error);
            }
        }
    }
    let latitude = if low > high {
        if !member([0.0, 0.0])? {
            return Err(crate::failure::MeasureFailure::unavailable(
                crate::reason::UnavailableReason::BoundaryUnboundedFace,
                None,
                "the region has no point",
            ));
        }
        AxialRange {
            min: -half,
            max: half,
            numeric_error: 0.0,
        }
    } else {
        AxialRange {
            min: if low > -half && member([0.0, low.midpoint(-half)])? {
                -half
            } else {
                low
            },
            max: if high < half && member([0.0, high.midpoint(half)])? {
                half
            } else {
                high
            },
            numeric_error: latitude_error,
        }
    };
    let sweep = sweep_about_axis(ranges, wraps, sweep_error, &member, tolerance)?;
    Ok(SphereExtent { latitude, sweep })
}

/// The sweep about the axis of a region whose `u` is the angle about it:
/// the union of the boundary pieces' `u`-ranges and the gaps the region
/// holds, or the full circle when a loop wraps.
fn sweep_about_axis(
    ranges: Vec<[f64; 2]>,
    wraps: bool,
    sweep_error: f64,
    member: &impl Fn([f64; 2]) -> Measure<bool>,
    tolerance: f64,
) -> Measure<AngularSweep> {
    let period = std::f64::consts::TAU;
    Ok(if wraps {
        full_sweep(period)
    } else {
        let boundary = union_on_circle(&ranges, period, tolerance, 2.0 * sweep_error);
        if boundary.full {
            boundary
        } else if boundary.intervals.is_empty() {
            if member([0.0, 0.0])? {
                full_sweep(period)
            } else {
                boundary
            }
        } else {
            let mut covered = ranges;
            let count = boundary.intervals.len();
            for (index, interval) in boundary.intervals.iter().enumerate() {
                let next = if index + 1 == count {
                    boundary.intervals[0][0] + period
                } else {
                    boundary.intervals[index + 1][0]
                };
                if next > interval[1] && member([interval[1].midpoint(next), 0.0])? {
                    covered.push([interval[1], next]);
                }
            }
            union_on_circle(&covered, period, tolerance, 2.0 * sweep_error)
        }
    })
}

/// The angular sweep of a face on a ring torus, under its region or under
/// its complement when `complement` is set.
pub(crate) fn torus_sweep(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    resolved: &ResolvedFace<'_>,
    membership: &Membership,
    complement: bool,
    tolerance: f64,
) -> Measure<AngularSweep> {
    let member = |uv: [f64; 2]| -> Measure<bool> { Ok(membership.member(uv)? != complement) };
    let mut ranges = Vec::new();
    let mut sweep_error: f64 = 0.0;
    let mut wraps = false;
    for resolution in &resolved.loops {
        let resolved_loop = resolution.outcome.as_ref().map_err(Clone::clone)?;
        if resolved_loop.net_shift[0] != 0 {
            wraps = true;
        }
        for piece in &resolved_loop.pieces {
            if !piece.synthesized() {
                let [(range, error), _] = piece_ranges(eval, chart, piece)?;
                ranges.push(range);
                sweep_error = sweep_error.max(error);
            }
        }
    }
    sweep_about_axis(ranges, wraps, sweep_error, &member, tolerance)
}

fn full_sweep(period: f64) -> AngularSweep {
    AngularSweep {
        value: period,
        full: true,
        intervals: vec![[0.0, period]],
        numeric_error: 0.0,
    }
}

/// The union on a circle of `period` of real intervals, merged across gaps
/// up to `tolerance`.
fn union_on_circle(
    ranges: &[[f64; 2]],
    period: f64,
    tolerance: f64,
    numeric_error: f64,
) -> AngularSweep {
    let mut pieces: Vec<[f64; 2]> = Vec::new();
    for &[low, high] in ranges {
        let width = high - low;
        if width >= period - tolerance {
            return full_sweep(period);
        }
        let mut start = low.rem_euclid(period);
        if start > period - tolerance {
            start = 0.0;
        }
        let end = start + width;
        if end > period {
            pieces.push([start, period]);
            pieces.push([0.0, end - period]);
        } else {
            pieces.push([start, end]);
        }
    }
    pieces.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut merged: Vec<[f64; 2]> = Vec::new();
    for piece in pieces {
        match merged.last_mut() {
            Some(last) if piece[0] <= last[1] + tolerance => last[1] = last[1].max(piece[1]),
            _ => merged.push(piece),
        }
    }
    let (Some(first), Some(last)) = (merged.first().copied(), merged.last().copied()) else {
        return AngularSweep {
            value: 0.0,
            full: false,
            intervals: Vec::new(),
            numeric_error,
        };
    };
    let wrap_gap = period - last[1] + first[0];
    if merged.len() == 1 && wrap_gap <= tolerance {
        return full_sweep(period);
    }
    if merged.len() > 1 && wrap_gap <= tolerance {
        merged.remove(0);
        if let Some(last) = merged.last_mut() {
            last[1] = period + first[1];
        }
    }
    let value = merged.iter().map(|[start, end]| end - start).sum();
    AngularSweep {
        value,
        full: false,
        intervals: merged,
        numeric_error,
    }
}

#[cfg(test)]
mod tests {
    use super::union_on_circle;

    const PI: f64 = std::f64::consts::PI;
    const TAU: f64 = std::f64::consts::TAU;

    #[test]
    fn a_quarter_patch_sweeps_its_interval() {
        let sweep = union_on_circle(&[[0.0, PI / 2.0], [PI / 2.0, PI / 2.0]], TAU, 1.0e-9, 0.0);
        assert!(!sweep.full);
        assert_eq!(sweep.intervals, [[0.0, PI / 2.0]]);
        assert_eq!(sweep.value, PI / 2.0);
    }

    #[test]
    fn intervals_across_zero_merge_into_one() {
        let sweep = union_on_circle(&[[-PI / 4.0, PI / 4.0]], TAU, 1.0e-9, 0.0);
        assert!(!sweep.full);
        assert_eq!(sweep.intervals.len(), 1);
        let [start, end] = sweep.intervals[0];
        assert!((start - 7.0 * PI / 4.0).abs() < 1.0e-12);
        assert!((end - 9.0 * PI / 4.0).abs() < 1.0e-12);
        assert!((sweep.value - PI / 2.0).abs() < 1.0e-12);
    }

    #[test]
    fn covering_pieces_give_a_full_sweep() {
        let sweep = union_on_circle(&[[0.0, PI], [PI, TAU]], TAU, 1.0e-9, 0.0);
        assert!(sweep.full);
        assert_eq!(sweep.value, TAU);
        let sweep = union_on_circle(&[[0.0, PI], [-PI, 0.0]], TAU, 1.0e-9, 0.0);
        assert!(sweep.full);
    }

    #[test]
    fn a_negative_radius_extent_turns_into_the_stored_frame() {
        use super::{AngularSweep, AxialRange, SphereExtent};
        use std::f64::consts::FRAC_PI_2;
        let extent = SphereExtent {
            latitude: AxialRange {
                min: -FRAC_PI_2,
                max: -0.5,
                numeric_error: 0.0,
            },
            sweep: AngularSweep {
                value: 2.0,
                full: false,
                intervals: vec![[0.0, 1.0], [5.0, 6.0]],
                numeric_error: 0.0,
            },
        }
        .mirrored();
        assert_eq!(extent.latitude.min, 0.5);
        assert_eq!(extent.latitude.max, FRAC_PI_2);
        let expected = [[5.0 + PI - TAU, 6.0 + PI - TAU], [PI, 1.0 + PI]];
        for (found, wanted) in extent.sweep.intervals.iter().zip(expected) {
            assert!((found[0] - wanted[0]).abs() <= 1.0e-15, "{found:?}");
            assert!((found[1] - wanted[1]).abs() <= 1.0e-15, "{found:?}");
        }
        assert_eq!(extent.sweep.value, 2.0);
    }

    #[test]
    fn separate_lunes_sum() {
        let sweep = union_on_circle(&[[0.0, 1.0], [2.0, 3.0]], TAU, 1.0e-9, 0.0);
        assert!(!sweep.full);
        assert_eq!(sweep.intervals, [[0.0, 1.0], [2.0, 3.0]]);
        assert_eq!(sweep.value, 2.0);
    }
}
