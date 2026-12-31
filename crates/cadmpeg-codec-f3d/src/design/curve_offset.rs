// SPDX-License-Identifier: Apache-2.0
//! The signed distance between a sketch curve and its offset, and the one
//! distance of a list of such pairs.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::sketches::{
    SketchEntity, SketchGeometry, SketchOffsetPair, SpatialSketchGeometry, SpatialSketchProfile,
};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::sketch_measure::Shape;
use cadmpeg_ir::eval::sketch_offset::EndFrames;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::segment::sweeps_share_an_angle;
use cadmpeg_ir::scalar::{Angle, FinitePoint2, FiniteReal, Length, UnitVector2};
use std::collections::HashSet;
use std::hash::Hash;

use super::dimensions::measure::separation;
use cadmpeg_ir::scalar::scalar_close_at;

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
pub(in crate::design) const EPS_PARALLEL_LINE: f64 = 1.0e-9;
/// Sine of the widest angle by which quantized poles turn an end tangent.
const WIDEST_TANGENT_SINE: f64 = 1.0e-6;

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
    let mut offsets = Vec::new();
    let distance = one_offset_distance(pairs.into_iter().map(|[source, result]| {
        let distance = measure(&source.geometry, &result.geometry);
        offsets.push(SketchOffsetPair {
            source: source.id().clone(),
            result: result.id().clone(),
            source_reversed: distance.is_some_and(f64::is_sign_negative),
        });
        ([source.id(), result.id()], distance)
    }))?;
    Some(CurveOffset {
        pairs: offsets,
        distance: Length::new(distance)?,
    })
}

/// The one size of the offsets of `pairs`, each the curves of a source and a
/// result with the measured offset between them. `None` when a curve stands in
/// two pairs, or when the pairs do not all have one distance.
pub(super) fn one_offset_distance<'a, I: Eq + Hash + 'a>(
    pairs: impl IntoIterator<Item = ([&'a I; 2], Option<f64>)>,
) -> Option<f64> {
    let mut used = HashSet::new();
    let mut shared: Option<f64> = None;
    for ([source, result], distance) in pairs {
        if !used.insert(source) || !used.insert(result) {
            return None;
        }
        let magnitude = distance?.abs();
        let shared = *shared.get_or_insert(magnitude);
        if magnitude <= EPS_OFFSET_DISTANCE || !scalar_close_at(magnitude, shared, EPS_ONE_DISTANCE)
        {
            return None;
        }
    }
    shared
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
    source
        .curve()?
        .end_frames()?
        .offset_to(
            &EndFrames::of_clamped(spline)?,
            linear_tolerance,
            WIDEST_TANGENT_SINE,
        )
        .map(FiniteReal::get)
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
        sweeps_share_an_angle(self.ends, other.ends, EPS_SHARED_ANGLE)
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
        let nonzero_sweep = |round: Self| round.ends.is_none_or(|[start, end]| start != end);
        let one_direction =
            self.ends.is_none() || result.ends.is_none() || self.turn() == result.turn();
        (nonzero_sweep(self)
            && nonzero_sweep(result)
            && one_direction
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
    let offset = |point: Vector3| {
        let delta = Vector3::new(
            point.x - source.through.x,
            point.y - source.through.y,
            point.z - source.through.z,
        );
        source.direction.cross(delta).z
    };
    let (start, end) = (offset(result.through), offset(result.end()?));
    scalar_close_at(start, end, EPS_PARALLEL_LINE).then_some(start)
}

/// The positive offset magnitude between two 3D sketch curves that lie in the
/// plane of `profile`, reusing the planar [`curve_offset`] rule so both paths
/// share one set of tolerances, sweep checks, and NURBS end-frame matching.
pub(super) fn spatial_curve_offset(
    source: &SpatialSketchGeometry,
    result: &SpatialSketchGeometry,
    profile: &SpatialSketchProfile,
    linear_tolerance: f64,
) -> Option<f64> {
    let source = spatial_to_planar(source, profile, linear_tolerance)?;
    let result = spatial_to_planar(result, profile, linear_tolerance)?;
    curve_offset(&source, &result, linear_tolerance).map(f64::abs)
}

fn spatial_to_planar(
    geometry: &SpatialSketchGeometry,
    profile: &SpatialSketchProfile,
    linear_tolerance: f64,
) -> Option<SketchGeometry> {
    let origin = profile.origin.get();
    let p_normal = *profile.normal.as_raw();
    let u_axis = *profile.u_axis.as_raw();
    let v_axis = p_normal.cross(u_axis);
    let project = |point: Point3| {
        let offset = point.vector_from(origin);
        (offset.dot(p_normal).abs() <= linear_tolerance)
            .then(|| Point2::new(offset.dot(u_axis), offset.dot(v_axis)))
    };
    let shift_of = |normal: Vector3, reference: Vector3| {
        (normal.cross(p_normal).norm() <= EPS_PARALLEL_LINE).then(|| {
            (
                reference.dot(v_axis).atan2(reference.dot(u_axis)),
                normal.dot(p_normal) < 0.0,
            )
        })
    };
    match geometry {
        SpatialSketchGeometry::Line { start, end } => {
            SketchGeometry::line(project(start.get())?, project(end.get())?)
        }
        SpatialSketchGeometry::Circle {
            center,
            normal,
            reference_direction,
            radius,
        } => {
            shift_of(*normal.as_raw(), *reference_direction.as_raw())?;
            SketchGeometry::circle(project(center.get())?, radius.get().try_into().ok()?)
        }
        SpatialSketchGeometry::Arc {
            center,
            normal,
            reference_direction,
            radius,
            start_angle,
            end_angle,
        } => {
            let (shift, flipped) = shift_of(*normal.as_raw(), *reference_direction.as_raw())?;
            let (start, end) = if flipped {
                (shift - start_angle.get(), shift - end_angle.get())
            } else {
                (shift + start_angle.get(), shift + end_angle.get())
            };
            SketchGeometry::arc(
                project(center.get())?,
                radius.get().try_into().ok()?,
                Angle::new(start)?,
                Angle::new(end)?,
            )
        }
        SpatialSketchGeometry::Ellipse {
            center,
            normal,
            reference_direction,
            radii,
            range,
        } => {
            let reference = *reference_direction.as_raw();
            let (_, flipped) = shift_of(*normal.as_raw(), reference)?;
            let major = UnitVector2::new([reference.dot(u_axis), reference.dot(v_axis)])?;
            let range = match range {
                Some([start, end]) if flipped => {
                    Some([Angle::new(-end.get())?, Angle::new(-start.get())?])
                }
                other => *other,
            };
            Some(SketchGeometry::Curve(PlanarCurve::Ellipse {
                center: FinitePoint2::new(project(center.get())?)?,
                major,
                radii: [radii.major(), radii.minor()],
                range,
            }))
        }
        SpatialSketchGeometry::Nurbs { curve } => {
            let poles = curve
                .control_points()
                .into_iter()
                .map(|pole| FinitePoint2::new(project(pole.get())?))
                .collect::<Option<Vec<_>>>()?;
            let knots = curve
                .knots()
                .as_slice()
                .iter()
                .copied()
                .map(FiniteReal::new)
                .collect::<Option<Vec<_>>>()?;
            let weights = match curve.weights() {
                Some(list) => Some(
                    list.into_iter()
                        .map(|weight| FiniteReal::new(weight.get()))
                        .collect::<Option<Vec<_>>>()?,
                ),
                None => None,
            };
            Some(SketchGeometry::Curve(PlanarCurve::Nurbs(
                PcurveNurbs::from_finite_lanes(
                    curve.degree(),
                    knots,
                    poles,
                    weights,
                    curve.periodic(),
                )
                .ok()?,
            )))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
