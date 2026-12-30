// SPDX-License-Identifier: Apache-2.0
//! The order of two limit planes over the region of an open profile, which
//! reaches past the sketch curves (`docs/formats/solidedge.md` §6.2).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_ir::design::regions::chains::Link;
use cadmpeg_ir::geometry::nurbs::crossings::MAX_PAIR_EVALS;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::numeric::planar::segment::counterclockwise_sweep;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FinitePoint2};

use super::open_side::OpenProfile;
use super::{
    height_gap, limit_height, FrameValue, Length, Limit, LinearForm, PlanarCurve, PlanarSpans,
    Point2, Profile, Span, Vector3, EPS_LIMIT_DISTANCE, EPS_LIMIT_PARALLEL,
};
use crate::loss::SolidEdgeLossCode;

fn cross([a, b]: [f64; 2], [c, d]: [f64; 2]) -> f64 {
    a * d - b * c
}

fn dot([a, b]: [f64; 2], [c, d]: [f64; 2]) -> f64 {
    a * c + b * d
}

fn offset(from: Point2, to: Point2) -> [f64; 2] {
    [to.u - from.u, to.v - from.v]
}

/// The extension of a chain past one of its free ends, along a unit vector.
#[derive(Debug, Clone, Copy)]
struct Ray {
    from: Point2,
    along: [f64; 2],
}

impl Ray {
    /// The extension of `curve` past its end, or past its start. `None` for a
    /// curve that is not a line, whose extension the format does not settle.
    fn past(curve: &PlanarCurve, past_end: bool) -> Option<Self> {
        let PlanarCurve::Line { start, end } = curve else {
            return None;
        };
        let [back, from] = if past_end {
            [start.get(), end.get()]
        } else {
            [end.get(), start.get()]
        };
        let [u, v] = offset(back, from);
        let length = u.portable_hypot(v);
        (length > EPS_LIMIT_DISTANCE).then(|| Self {
            from,
            along: [u / length, v / length],
        })
    }

    /// The distance of `point` along the ray, and to the left of it.
    fn place(&self, point: Point2) -> [f64; 2] {
        let to = offset(self.from, point);
        [dot(self.along, to), cross(self.along, to)]
    }

    /// Whether the ray meets `curve` past its own start. A curve that does not
    /// settle this counts as met.
    fn meets_curve(&self, curve: &PlanarCurve) -> bool {
        let start = [self.from.u, self.from.v];
        let along = LinearForm {
            constant: -dot(self.along, start),
            slope: self.along,
        };
        let left = LinearForm::left_of(self.from, self.along);
        let (Some([_, reach]), Some([low, high])) = (along.range(curve), left.range(curve)) else {
            return true;
        };
        if reach <= EPS_LIMIT_DISTANCE || low > EPS_LIMIT_DISTANCE || high < -EPS_LIMIT_DISTANCE {
            return false;
        }
        if let PlanarCurve::Line { start, end } = curve {
            let [from, to] = [start, end].map(|end| self.place(end.get()));
            return is_ahead(from) || is_ahead(to) || crosses_ahead(from, to);
        }
        // Past `reach` no point of the curve remains; the margin keeps a
        // contact there inside the segment.
        let far = 2.0 * reach;
        let ahead = Point2::new(
            self.from.u + far * self.along[0],
            self.from.v + far * self.along[1],
        );
        let mut work = MAX_PAIR_EVALS;
        curve_spans(curve)
            .zip(PlanarSpans::of_line(self.from, ahead))
            .and_then(|(curve, ray)| {
                curve.crossings(None, &ray, None, EPS_LIMIT_DISTANCE, &mut work)
            })
            .is_none_or(|points| {
                points
                    .into_iter()
                    .any(|point| self.place(point)[0] > EPS_LIMIT_DISTANCE)
            })
    }

    fn meets(&self, other: &Self) -> bool {
        let turn = cross(self.along, other.along);
        if turn.abs() <= EPS_LIMIT_PARALLEL {
            let [along, left] = self.place(other.from);
            let [back, _] = other.place(self.from);
            return left.abs() <= EPS_LIMIT_DISTANCE && along.max(back) > EPS_LIMIT_DISTANCE;
        }
        let between = offset(self.from, other.from);
        cross(between, other.along) / turn >= 0.0 && cross(between, self.along) / turn >= 0.0
    }
}

/// Whether a [`Ray::place`] value lies on the ray past its start.
fn is_ahead([along, left]: [f64; 2]) -> bool {
    along > EPS_LIMIT_DISTANCE && left.abs() <= EPS_LIMIT_DISTANCE
}

/// The exact Bezier pieces of an arc, an elliptical arc or a spline.
fn curve_spans(curve: &PlanarCurve) -> Option<PlanarSpans> {
    let (center, [start, end]) = match curve {
        PlanarCurve::Nurbs(spline) => return PlanarSpans::build(spline),
        PlanarCurve::Arc {
            center, start, end, ..
        } => (center, [*start, *end]),
        PlanarCurve::Ellipse {
            center,
            range: Some(range),
            ..
        } => (center, *range),
        _ => return None,
    };
    let [start, end] = [start, end].map(Angle::get);
    let turn = [start, start + counterclockwise_sweep(start, end)];
    PlanarSpans::of_ellipse(center.get(), turn, |angle| {
        curve
            .conic_point(angle)
            .map_or(Point2::new(f64::NAN, f64::NAN), FinitePoint2::get)
    })
}

/// Whether a chord between two [`Ray::place`] values crosses the ray.
fn crosses_ahead([along, left]: [f64; 2], [next_along, next_left]: [f64; 2]) -> bool {
    left * next_left < 0.0
        && along + (next_along - along) * left / (left - next_left) > EPS_LIMIT_DISTANCE
}

/// One open chain with its extensions.
#[derive(Debug, Clone)]
pub(super) struct OpenChain {
    pub(super) frame: Option<FrameValue>,
    /// The extensions past the start and the end of the walk. `None` where one
    /// is not settled, or where one meets the chain or the other extension.
    rays: Option<[Ray; 2]>,
}

impl OpenChain {
    /// The chain of `links`, whose walk goes `against` their order.
    pub(super) fn new(links: &[Link], against: bool, curves: &[PlanarCurve]) -> Self {
        let rays = || {
            let (first, last) = (links.first()?, links.last()?);
            let start = Ray::past(&curves[first.curve], first.reversed)?;
            let end = Ray::past(&curves[last.curve], !last.reversed)?;
            let meets = end.meets(&start)
                || links.iter().any(|link| {
                    let curve = &curves[link.curve];
                    start.meets_curve(curve) || end.meets_curve(curve)
                });
            let rays = if against { [end, start] } else { [start, end] };
            (!meets).then_some(rays)
        };
        Self {
            frame: None,
            rays: rays(),
        }
    }

    /// Whether `gap`, which is not negative on the chain, is negative at no
    /// point of the `right` or the left side of the extended chain.
    ///
    /// The points of negative `gap` form a half-plane. Where neither extension
    /// enters it, it lies on one side of the chain, the side that holds the
    /// direction `down` far from the chain.
    fn keeps_sign(&self, gap: LinearForm, right: bool) -> bool {
        let rate = steepness(gap);
        if rate <= EPS_LIMIT_PARALLEL {
            return true;
        }
        let Some([start, end]) = self.rays else {
            return false;
        };
        let down = gap.slope.map(|slope| -slope / rate);
        if [start, end]
            .iter()
            .any(|ray| dot(ray.along, down) > EPS_LIMIT_PARALLEL)
        {
            return false;
        }
        let turn_to = |direction| {
            cross(end.along, direction)
                .portable_atan2(dot(end.along, direction))
                .rem_euclid(TAU)
        };
        let same_way = cross(end.along, start.along).abs() <= EPS_LIMIT_PARALLEL
            && dot(end.along, start.along) > 0.0;
        let on_left = if same_way {
            let [_, start_left] = end.place(start.from);
            start_left < 0.0
        } else {
            turn_to(down) < turn_to(start.along)
        };
        on_left == right
    }
}

fn steepness(gap: LinearForm) -> f64 {
    gap.slope[0].portable_hypot(gap.slope[1])
}

/// The loss of an extent between two planes whose order holds on the curves of
/// an open profile and can change in its region. `profile` is the reading of
/// the open profile, which is an error where its side does not read.
pub(super) fn assumed_over_region(
    object: u32,
    span: Option<&Span<Length>>,
    profile: Result<&OpenProfile, &String>,
    geometry: &[Profile],
) -> Option<LossNote> {
    let Some(Span::Between { start, end }) = span else {
        return None;
    };
    let (Limit::ToPlane(start), Limit::ToPlane(end)) = (start.as_ref(), end.as_ref()) else {
        return None;
    };
    let travel = Vector3::from(geometry.first()?.frame.z_axis);
    let gap = |frame: &FrameValue| {
        let end = limit_height(frame, travel, end).ok()?;
        Some(height_gap(end, limit_height(frame, travel, start).ok()?))
    };
    if geometry
        .iter()
        .all(|profile| gap(&profile.frame).is_some_and(|gap| steepness(gap) <= EPS_LIMIT_PARALLEL))
    {
        return None;
    }
    let holds = profile.is_ok_and(|profile| {
        profile.chains.iter().all(|chain| {
            chain
                .frame
                .as_ref()
                .and_then(gap)
                .zip(profile.right)
                .is_some_and(|(gap, right)| chain.keeps_sign(gap, right))
        })
    });
    (!holds).then(|| {
        SolidEdgeLossCode::FeatureLimitOrderAssumed.note(format!(
            "feature object {object:#x}: the profile is open and its region reaches past the sketch curves, where the limiting planes can cross; the order of the planes on the curves is assumed for the whole region"
        ))
    })
}

#[cfg(test)]
mod tests;
