// SPDX-License-Identifier: Apache-2.0
//! The circular section of a rolling-ball jet at one spine parameter.

use super::{
    admit_point, rolling_ball_jet_interpolate_point, rolling_ball_jet_interpolate_scalar,
    EvaluationFailure, ROLLING_BALL_JET_PINCH_ANGLE_TOLERANCE, ROLLING_BALL_JET_RADIUS_TOLERANCE,
    UNREACHED_POINT,
};
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};
use crate::scalar::{FiniteReal, SegmentPosition};
use crate::topology::IncreasingParameterInterval;
use crate::units::{FinitePoint3, FiniteVector3};

/// The section between the two rails at one spine parameter.
#[derive(Debug, Clone, Copy)]
pub enum RollingBallJetSection {
    /// The rails coincide at zero opening.
    Pinched(Point3),
    /// An arc from the first rail to the second rail.
    Open(SectionArc),
}

/// A circular arc about a spine point.
#[derive(Debug, Clone, Copy)]
pub struct SectionArc {
    center: Point3,
    radius: f64,
    /// Orthonormal section axes. The first points at the first rail.
    directions: [Vector3; 2],
    angle: f64,
}

impl RollingBallJetSection {
    /// Evaluate the section at arc fraction `s` in `0..=1`.
    pub fn point(&self, s: f64) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
        if !(0.0..=1.0).contains(&s) {
            return Err(EvaluationFailure::NoValue);
        }
        self.transverse_point(s)
    }

    /// The concentric section whose radius is larger by `growth`. A pinched
    /// section has none.
    #[must_use]
    pub fn grown(self, growth: f64) -> Option<Self> {
        match self {
            Self::Pinched(_) => None,
            Self::Open(arc) => Some(Self::Open(SectionArc {
                radius: arc.radius + growth,
                ..arc
            })),
        }
    }

    /// Evaluate the section at arc fraction `s`, which may leave `0..=1`.
    pub(super) fn transverse_point(
        &self,
        s: f64,
    ) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
        match self {
            Self::Pinched(point) => admit_point(*point),
            Self::Open(arc) => {
                let [first, second] = arc.directions;
                let radial = first.scale((s * arc.angle).portable_cos())
                    + second.scale((s * arc.angle).portable_sin());
                admit_point(arc.center.translated(radial, arc.radius))
            }
        }
    }
}

/// Interpolate the circular section of a rolling-ball jet at spine parameter
/// `t`. The section takes the radius of the first station, or its own radius
/// at the first rail when `variable_radius` is set.
///
/// A section fails as [`super::rolling_ball_jet_point`] states.
pub fn rolling_ball_jet_section(
    definition: &ProceduralSurfaceDefinition,
    t: f64,
    variable_radius: bool,
) -> Result<RollingBallJetSection, EvaluationFailure<Point3>> {
    let no_value = EvaluationFailure::NoValue;
    let unreached = EvaluationFailure::NonFinite(UNREACHED_POINT);
    let ProceduralSurfaceDefinition::RollingBallJet(jet) = definition else {
        return Err(no_value);
    };
    let degree = jet.degree();
    let stations = jet.stations();
    if degree != 5
        || stations
            .iter()
            .skip(1)
            .take(stations.len() - 2)
            .any(|station| !matches!(station.multiplicity, 3 | 6))
        || !t.is_finite()
    {
        return Err(no_value);
    }
    let radius = stations[0]
        .site
        .first_limit
        .distance(stations[0].site.center.get());
    if stations.iter().any(|station| {
        let site = &station.site;
        let first_radius = site.first_limit.distance(site.center.get());
        let second_radius = site.second_limit.distance(site.center.get());
        second_radius <= 0.0
            || (!variable_radius
                && (first_radius - radius).abs()
                    > ROLLING_BALL_JET_RADIUS_TOLERANCE
                        * first_radius.abs().max(radius.abs()).max(1.0))
    }) {
        return Err(no_value);
    }
    let span = stations
        .partition_point(|station| station.knot.get() < t)
        .max(1)
        - 1;
    if span + 1 >= stations.len() {
        return Err(no_value);
    }
    let interval =
        IncreasingParameterInterval::between(stations[span].knot, stations[span + 1].knot)
            .ok_or(no_value)?;
    let (span_factor, doubled) = interval.span_factors();
    let span_factors = [span_factor, if doubled { 2.0 } else { 1.0 }];
    let fraction = match FiniteReal::new(t)
        .ok_or(no_value)?
        .segment_position(stations[span].knot, stations[span + 1].knot)
    {
        SegmentPosition::Within(fraction) => fraction.get(),
        SegmentPosition::Outside | SegmentPosition::Degenerate => return Err(no_value),
    };
    let first = &stations[span].site;
    let second = &stations[span + 1].site;
    let first_limit = rolling_ball_jet_interpolate_point(
        [first.first_limit.get(), second.first_limit.get()],
        [
            first.first_derivative.first_limit.get(),
            second.first_derivative.first_limit.get(),
        ],
        [
            first.second_derivative.first_limit.get(),
            second.second_derivative.first_limit.get(),
        ],
        fraction,
        span_factors,
    );
    let second_limit = rolling_ball_jet_interpolate_point(
        [first.second_limit.get(), second.second_limit.get()],
        [
            first.first_derivative.second_limit.get(),
            second.first_derivative.second_limit.get(),
        ],
        [
            first.second_derivative.second_limit.get(),
            second.second_derivative.second_limit.get(),
        ],
        fraction,
        span_factors,
    );
    let center = rolling_ball_jet_interpolate_point(
        [first.center.get(), second.center.get()],
        [
            first.first_derivative.center.get(),
            second.first_derivative.center.get(),
        ],
        [
            first.second_derivative.center.get(),
            second.second_derivative.center.get(),
        ],
        fraction,
        span_factors,
    );
    let angle = rolling_ball_jet_interpolate_scalar(
        [first.angle.get(), second.angle.get()],
        [
            first.first_derivative.angle.get(),
            second.first_derivative.angle.get(),
        ],
        [
            first.second_derivative.angle.get(),
            second.second_derivative.angle.get(),
        ],
        fraction,
        span_factors,
    );
    // An interpolated channel reads NaN only where its value overflowed.
    if !angle.is_finite() {
        return Err(unreached);
    }
    let first_radius = first_limit.vector_from(center);
    let radius = if variable_radius {
        first_limit.distance(center)
    } else {
        radius
    };
    if radius <= 0.0 || !radius.is_finite() {
        return Err(no_value);
    }
    let first_direction = first_radius.scale(1.0 / radius);
    let first_direction_squared = first_direction.dot(first_direction);
    if !first_direction_squared.is_finite() {
        return Err(unreached);
    }
    if first_direction_squared <= f64::EPSILON {
        return Err(no_value);
    }
    if angle.abs() <= ROLLING_BALL_JET_PINCH_ANGLE_TOLERANCE
        && first_limit.distance(second_limit) <= ROLLING_BALL_JET_RADIUS_TOLERANCE * radius
    {
        return Ok(RollingBallJetSection::Pinched(first_limit));
    }
    let second_radius = second_limit.vector_from(center);
    let second_direction = FiniteVector3::new(
        second_radius
            - first_direction.scale(second_radius.dot(first_direction) / first_direction_squared),
    )
    .ok_or(unreached)?
    .unit_nonzero()
    .ok_or(no_value)?;
    Ok(RollingBallJetSection::Open(SectionArc {
        center,
        radius,
        directions: [first_direction, second_direction],
        angle,
    }))
}
