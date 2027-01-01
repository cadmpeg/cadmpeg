// SPDX-License-Identifier: Apache-2.0
//! The periods of the parameters of a surface, and loops that go over them.

use std::f64::consts::TAU;

use super::nurbs::NurbsSurface;
use super::revolved::RevolvedForm;
use super::SolvedSurfaceGeometry;
use crate::geometry::nurbs::nurbs_domain_knots;
use crate::math::period::{nearest_lift, whole_periods};
use crate::math::Point2;
use crate::scalar::is_full_turn;

impl NurbsSurface {
    /// The knot domain of each parameter that the surface states as periodic.
    #[must_use]
    pub fn periodic_domains(&self) -> [Option<[f64; 2]>; 2] {
        let domain = |degree, knots: &[f64], count| {
            nurbs_domain_knots(degree, knots, count).filter(|[low, high]| high > low)
        };
        [
            self.u_periodic()
                .then(|| domain(self.u_degree(), self.u_knots(), self.u_count()))
                .flatten(),
            self.v_periodic()
                .then(|| domain(self.v_degree(), self.v_knots(), self.v_count()))
                .flatten(),
        ]
    }

    /// The period of each parameter that the surface states as periodic.
    #[must_use]
    pub fn parameter_periods(&self) -> [Option<f64>; 2] {
        widths(self.periodic_domains())
    }
}

impl SolvedSurfaceGeometry {
    /// One period of each parameter that repeats: a turn of an angle, or the
    /// knot domain of a direction that a NURBS surface states as periodic. A
    /// placement keeps the parameters of its basis.
    #[must_use]
    pub fn periodic_domains(&self) -> [Option<[f64; 2]>; 2] {
        let turn = Some([0.0, TAU]);
        match self {
            Self::Cylinder(_) | Self::Cone(_) | Self::Sphere(_) => [turn, None],
            Self::Torus(_) => [turn, turn],
            Self::Nurbs(nurbs) => nurbs.periodic_domains(),
            Self::Transformed(placed) => placed.basis().periodic_domains(),
            Self::Plane(_) | Self::Polygonal(_) | Self::Unknown { .. } => [None, None],
        }
    }

    /// The width of each of [`Self::periodic_domains`].
    #[must_use]
    pub fn parameter_periods(&self) -> [Option<f64>; 2] {
        widths(self.periodic_domains())
    }
}

fn widths(domains: [Option<[f64; 2]>; 2]) -> [Option<f64>; 2] {
    domains.map(|domain| {
        domain
            .map(|[low, high]| high - low)
            .filter(|width| width.is_finite())
    })
}

/// How the start of a use meets the end of the use before it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Joint {
    /// The whole periods that move the start nearest to that end.
    pub shift: [f64; 2],
    /// What then still parts them, from the start to the end.
    pub gap: [f64; 2],
}

/// The [`Joint`] of a use that starts at `start` after one that ends at `end`.
#[must_use]
pub fn joint(end: [f64; 2], start: [f64; 2], periods: [Option<f64>; 2]) -> Joint {
    let apart: [f64; 2] = std::array::from_fn(|axis| end[axis] - start[axis]);
    let shift = std::array::from_fn(|axis| {
        periods[axis].map_or(0.0, |period| whole_periods(apart[axis], period))
    });
    Joint {
        shift,
        gap: std::array::from_fn(|axis| apart[axis] - shift[axis]),
    }
}

/// Moves each of `points` after the first by the whole periods that bring it
/// nearest the point before it, so that a lane that crosses a seam goes on.
pub fn unwrap_lane(periods: [Option<f64>; 2], points: &mut [Point2]) {
    for index in 1..points.len() {
        points[index] = lifted(points[index], points[index - 1], periods);
    }
}

/// `point` moved by whole periods to its place nearest `reference`.
#[must_use]
pub fn lifted(point: Point2, reference: Point2, periods: [Option<f64>; 2]) -> Point2 {
    Point2::new(
        nearest_lift(point.u, reference.u, periods[0]),
        nearest_lift(point.v, reference.v, periods[1]),
    )
}

/// A walk along the uses of a loop in the parameters of its surface. Each use
/// may state its image on any period, so a use moves by the whole periods that
/// start it where the use before it ends.
///
/// The angle has no value at a pole, so the use that comes to a pole and the
/// use that leaves it state two angles that need not agree. The second one
/// keeps its place there. A use that runs along a pole joins them.
#[derive(Debug, Clone)]
pub struct LoopWalk {
    periods: [Option<f64>; 2],
    form: Option<RevolvedForm>,
    start: Option<[f64; 2]>,
    last: Option<[[f64; 2]; 2]>,
    broken: bool,
}

impl LoopWalk {
    /// A walk before its first use, on a surface with `periods` and no pole.
    #[must_use]
    pub const fn new(periods: [Option<f64>; 2]) -> Self {
        Self {
            periods,
            form: None,
            start: None,
            last: None,
            broken: false,
        }
    }

    /// A walk before its first use, on `surface`.
    #[must_use]
    pub fn on(surface: &SolvedSurfaceGeometry) -> Self {
        let basis = surface.unplaced();
        Self {
            form: RevolvedForm::of(basis),
            ..Self::new(basis.parameter_periods())
        }
    }

    /// The joint of a use from `start` to `end`: no shift and no gap for the
    /// first use and after a break.
    #[must_use]
    pub fn joint(&self, [start, end]: [[f64; 2]; 2]) -> Joint {
        let Some([_, before]) = self.last.filter(|_| !self.broken) else {
            return Joint::default();
        };
        let mut joint = joint(before, start, self.periods);
        if self.through_pole([start, end]) {
            joint.shift[0] = 0.0;
            joint.gap[0] = 0.0;
        }
        joint
    }

    /// The periods of the two parameters.
    #[must_use]
    pub const fn periods(&self) -> [Option<f64>; 2] {
        self.periods
    }

    /// Whether the loop goes through a pole from the last use to a use from
    /// `start` to `end`.
    #[must_use]
    pub fn through_pole(&self, ends: [[f64; 2]; 2]) -> bool {
        let (Some(form), Some(last)) = (self.form, self.last) else {
            return false;
        };
        let along = |[from, to]: [[f64; 2]; 2]| form.is_pole(from[1].midpoint(to[1]));
        form.is_pole(last[1][1]) && form.is_pole(ends[0][1]) && !along(last) && !along(ends)
    }

    /// Goes along the use from `start` to `end`, moved by `shift`.
    pub fn advance(&mut self, ends: [[f64; 2]; 2], shift: [f64; 2]) {
        let moved = ends.map(|point| std::array::from_fn(|axis| point[axis] + shift[axis]));
        self.start.get_or_insert(moved[0]);
        self.last = Some(moved);
        self.broken = false;
    }

    /// Goes along the use from `start` to `end`, moved to its joint, which it
    /// returns.
    pub fn step(&mut self, ends: [[f64; 2]; 2]) -> Joint {
        let joint = self.joint(ends);
        self.advance(ends, joint.shift);
        joint
    }

    /// Leaves the next use in its stated place, as after a use whose image is
    /// not known.
    pub fn break_off(&mut self) {
        self.broken = true;
    }

    /// How the first use meets the last one. The shift is the whole periods
    /// that the loop goes around. `None` before the first use.
    #[must_use]
    pub fn closing(&self) -> Option<Joint> {
        Some(joint(self.last?[1], self.start?, self.periods))
    }
}

/// The way a loop goes along a pole from the angle `arrival` to the angle
/// `departure`: the sign of the angle and an amount in `[0, 2π)`. The surface
/// ends at the pole, so the loop has the face on its left only toward `−u` at
/// the `upper` pole and toward `+u` at the lower one, and the other way round
/// on a face with its normal `reversed`. Two equal angles are nothing or a
/// whole turn, which the caller must tell apart.
#[must_use]
pub fn pole_travel(arrival: f64, departure: f64, upper: bool, reversed: bool) -> (f64, f64) {
    let direction = if upper == reversed { 1.0 } else { -1.0 };
    let amount = (direction * (departure - arrival)).rem_euclid(TAU);
    (direction, amount)
}

/// Which band of a periodic surface two loops bound that each go once around
/// it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RingBand {
    /// The band above the loop at position `lower`, up to the other loop moved
    /// by `turns` whole periods.
    Above {
        /// Position of the lower loop.
        lower: usize,
        /// Whole periods that the other loop moves by.
        turns: f64,
    },
    /// Both loops have the band on the same side, so they bound none.
    SameSide,
    /// The side of neither loop is known, and the loops are at two heights.
    Undecided,
}

/// Whether a face lies above a loop of it that turns around parameter `axis`,
/// `forward` where the parameter rises. The face is on the left of its loop
/// about the normal of its surface, or on the right where the face is
/// `reversed` against that normal.
#[must_use]
pub const fn band_above(axis: usize, forward: bool, reversed: bool) -> bool {
    (forward == (axis == 0)) != reversed
}

/// Shared relative slack for deciding whether two loops around a periodic
/// surface lie at the same parameter height (or span one full period).
pub const RING_BAND_RATIO: f64 = 1.0e-9;

/// Shared slack for a `TAU`-periodic parameter in [`ring_band`] and
/// [`sphere_pole_cap`]. Callers with looser source or join tolerances (such as
/// USD's `1e-5 * TAU` turn-closure allowance in `usd.md §17.2`) pass them
/// explicitly.
pub const RING_BAND_SLACK: f64 = RING_BAND_RATIO * TAU;

/// The latitude interval `[min_v, max_v]` of a sphere face bounded by one loop
/// that travels `travel` (`[du, dv]`) and spans `v_span` in latitude without a
/// pole trim. Returns `None` unless the loop makes one whole turn in longitude
/// and zero turns in latitude within `slack`.
#[must_use]
pub fn sphere_pole_cap(
    travel: [f64; 2],
    v_span: [f64; 2],
    same_sense: bool,
    slack: f64,
) -> Option<[f64; 2]> {
    let [u, v] = travel;
    if !is_full_turn(u, slack) || v.abs() > slack {
        return None;
    }
    let pole = if band_above(0, u > 0.0, !same_sense) {
        std::f64::consts::FRAC_PI_2
    } else {
        -std::f64::consts::FRAC_PI_2
    };
    Some([v_span[0].min(pole), v_span[1].max(pole)])
}

/// The band between two loops at `heights` along an axis with `period`, where
/// `above` tells for each loop whether the band lies above it. One known side
/// gives the other. The upper loop comes above the lower one by more than
/// `slack` and at most by a period and `slack`, so two loops at one height
/// bound the whole period, whatever their sides.
#[must_use]
pub fn ring_band(heights: [f64; 2], above: [Option<bool>; 2], period: f64, slack: f64) -> RingBand {
    if !heights[0].is_finite() || !heights[1].is_finite() || !period.is_finite() || period <= 0.0 {
        return RingBand::Undecided;
    }
    let lower = match above {
        [Some(first), Some(second)] if first == second => return RingBand::SameSide,
        [Some(first), _] => usize::from(!first),
        [None, Some(second)] => usize::from(second),
        [None, None] => {
            let gap = (heights[1] - heights[0]).rem_euclid(period);
            if gap > slack && gap < period - slack {
                return RingBand::Undecided;
            }
            0
        }
    };
    let rise = heights[1 - lower] - heights[lower];
    let mut turns = (1.0 - rise / period).floor();
    if rise + turns * period <= slack {
        turns += 1.0;
    }
    RingBand::Above { lower, turns }
}

#[cfg(test)]
mod tests;
