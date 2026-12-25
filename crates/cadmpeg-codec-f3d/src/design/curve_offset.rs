// SPDX-License-Identifier: Apache-2.0
//! The signed distance between a sketch curve and its offset, and the one
//! distance of a list of such pairs.

use crate::design::sketches::{SketchEntity, SketchGeometry, SketchOffsetPair};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::sketch_measure::Shape;
use cadmpeg_ir::eval::sketch_offset::EndFrames;
use cadmpeg_ir::math::planar::segment::angle_in_sweep;
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::scalar::{FiniteReal, Length, PositiveLength};
use std::collections::HashSet;

use super::dimensions::measure::separation;

/// Shortest offset distance.
const EPS_OFFSET_DISTANCE: f64 = 1.0e-9;
/// Difference between the distances of the pairs of one offset, relative to
/// one plus the distance.
const EPS_ONE_DISTANCE: f64 = 1.0e-9;
/// Difference between the center coordinates of concentric curves, relative to
/// one plus the largest coordinate or radius.
const EPS_ONE_CENTER: f64 = 1.0e-9;
/// Slack in radians at the ends of two arcs that share an angle.
const EPS_SHARED_ANGLE: f64 = 1.0e-9;
const EPS_SWEEP: f64 = 1.0e-12;
const EPS_PARALLEL_LINE: f64 = 1.0e-9;
/// Sine of the widest angle by which quantized poles turn an end tangent.
const WIDEST_TANGENT_SINE: f64 = 1.0e-6;

/// The curves of an offset, and the distance that all pairs have.
pub(super) struct CurveOffset {
    pub(super) pairs: Vec<SketchOffsetPair>,
    pub(super) distance: Length,
}

/// The offset of the pairs of a source and a result curve. `None` when a curve
/// stands in two pairs, or when `measure` does not give every pair the same
/// distance. A pair whose distance is negative has its source reversed.
pub(super) fn offset_of_pairs<'a>(
    pairs: impl IntoIterator<Item = [&'a SketchEntity; 2]>,
    measure: impl Fn(&SketchGeometry, &SketchGeometry) -> Option<f64>,
) -> Option<CurveOffset> {
    let mut used: HashSet<&SketchEntityId> = HashSet::new();
    let mut offsets = Vec::new();
    let mut shared: Option<f64> = None;
    for [source, result] in pairs {
        if !used.insert(source.id()) || !used.insert(result.id()) {
            return None;
        }
        let distance = measure(&source.geometry, &result.geometry)?;
        let magnitude = distance.abs();
        let shared = *shared.get_or_insert(magnitude);
        if magnitude <= EPS_OFFSET_DISTANCE
            || (magnitude - shared).abs() > EPS_ONE_DISTANCE * (1.0 + magnitude.max(shared))
        {
            return None;
        }
        offsets.push(SketchOffsetPair {
            source: source.id().clone(),
            result: result.id().clone(),
            source_reversed: distance.is_sign_negative(),
        });
    }
    Some(CurveOffset {
        pairs: offsets,
        distance: Length::new(shared?)?,
    })
}

/// The distance from the source curve to its left at which the result curve
/// runs. A spline is measured at its ends, from a spline or from a bounded
/// ellipse.
pub(super) fn curve_offset(
    source: &SketchGeometry,
    result: &SketchGeometry,
    linear_tolerance: f64,
) -> Option<f64> {
    let SketchGeometry::Curve(PlanarCurve::Nurbs(spline)) = result else {
        return line_or_arc_offset(source, result);
    };
    end_frames(source)?
        .offset_to(
            &EndFrames::of_clamped(spline)?,
            linear_tolerance,
            WIDEST_TANGENT_SINE,
        )
        .map(FiniteReal::get)
}

fn end_frames(geometry: &SketchGeometry) -> Option<EndFrames> {
    match geometry.curve()? {
        PlanarCurve::Nurbs(spline) => EndFrames::of_clamped(spline),
        PlanarCurve::Ellipse {
            center,
            major,
            radii,
            range: Some(range),
        } => {
            let center = center.get();
            let [mu, mv] = major.get();
            let [a, b] = radii.map(PositiveLength::get);
            EndFrames::new(range.map(|angle| {
                let (sin, cos) = angle.get().sin_cos();
                [
                    Point2::new(
                        center.u + a * cos * mu - b * sin * mv,
                        center.v + a * cos * mv + b * sin * mu,
                    ),
                    Point2::new(-a * sin * mu - b * cos * mv, -a * sin * mv + b * cos * mu),
                ]
            }))
        }
        _ => None,
    }
}

/// A circle, or an arc of it between two angles.
#[derive(Clone, Copy)]
pub(super) struct Round {
    pub(super) center: Point2,
    pub(super) radius: f64,
    ends: Option<[f64; 2]>,
}

impl Round {
    pub(super) fn of(geometry: &SketchGeometry) -> Option<Self> {
        match geometry.curve()? {
            PlanarCurve::Circle { center, radius } => Some(Self {
                center: center.get(),
                radius: radius.get(),
                ends: None,
            }),
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            } => Some(Self {
                center: center.get(),
                radius: radius.get(),
                ends: Some([start.get(), end.get()]),
            }),
            _ => None,
        }
    }

    /// Whether the two curves have a common angle.
    pub(super) fn shares_an_angle(self, other: Self) -> bool {
        let has_sweep = |ends: Option<[f64; 2]>| {
            ends.is_none_or(|[start, end]| (end - start).abs() > EPS_SWEEP)
        };
        let has_end_of = |ends: Option<[f64; 2]>, other: Option<[f64; 2]>| match (ends, other) {
            (Some([start, end]), Some(other)) => other
                .into_iter()
                .any(|angle| angle_in_sweep(angle, start, end, EPS_SHARED_ANGLE)),
            _ => true,
        };
        has_sweep(self.ends)
            && has_sweep(other.ends)
            && (has_end_of(self.ends, other.ends) || has_end_of(other.ends, self.ends))
    }

    /// `-1` for an arc that runs clockwise, else `1`.
    fn turn(self) -> f64 {
        self.ends.map_or(1.0, |[start, end]| (end - start).signum())
    }

    fn offset_to(self, result: Self) -> Option<f64> {
        let (source, center) = (self.center, result.center);
        let scale = 1.0
            + [source.u, source.v, center.u, center.v]
                .into_iter()
                .fold(self.radius.max(result.radius), |size, value| {
                    size.max(value.abs())
                });
        let one_direction =
            self.ends.is_none() || result.ends.is_none() || self.turn() == result.turn();
        (one_direction
            && self.shares_an_angle(result)
            && (source.u - center.u).abs() <= EPS_ONE_CENTER * scale
            && (source.v - center.v).abs() <= EPS_ONE_CENTER * scale)
            .then(|| self.turn() * (self.radius - result.radius))
    }
}

/// The distance from the source line, circle or arc to its left at which the
/// result line, circle or arc runs.
pub(super) fn line_or_arc_offset(source: &SketchGeometry, result: &SketchGeometry) -> Option<f64> {
    match (Round::of(source), Round::of(result)) {
        (Some(source), Some(result)) => source.offset_to(result),
        _ => parallel_line_offset(source, result),
    }
}

/// The distance from the source line to the left of it, at which the result
/// line is parallel to it.
pub(super) fn parallel_line_offset(
    source: &SketchGeometry,
    result: &SketchGeometry,
) -> Option<f64> {
    let (source, result) = (source.straight()?, result.straight()?);
    separation(Shape::Line(source), Shape::Line(result))?;
    let offset = |point: Vector3| source.direction.cross(point - source.through).z;
    let (start, end) = (offset(result.through), offset(result.end()?));
    let scale = 1.0 + start.abs().max(end.abs());
    ((start - end).abs() <= scale * EPS_PARALLEL_LINE).then_some(start)
}

#[cfg(test)]
mod tests;
