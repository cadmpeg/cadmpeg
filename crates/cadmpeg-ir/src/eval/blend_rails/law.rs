// SPDX-License-Identifier: Apache-2.0
//! The law that a measure follows along an edge.

#[cfg(test)]
mod tests;

use super::Unproven;
use crate::design::ops::shared::Interpolation;

/// The least change of a rail's distance from its edge that tells a linear law
/// from a smooth one, in multiples of the resolution.
const LEAST_CHANGE: f64 = 100.0;

/// How far measured places lie from each law between the two ends of an edge.
#[derive(Debug)]
pub(super) struct Fit {
    /// The most that a place lies from the line through the outermost places.
    pub(super) linear: f64,
    /// The most that a place lies from the cubic `3t² - 2t³`, which is level at
    /// both ends. Infinite where a place lies outside the edge.
    pub(super) smooth: f64,
    /// The measure at the start and at the end by the linear law.
    linear_ends: [f64; 2],
    /// The outermost measures.
    outermost: [f64; 2],
}

impl Fit {
    /// The fit of `places`, each a position along an edge of `length` and the
    /// measure there.
    pub(super) fn new(
        places: &[(f64, f64)],
        length: f64,
        resolution: f64,
    ) -> Result<Self, Unproven> {
        let by_station = |one: &&(f64, f64), other: &&(f64, f64)| one.0.total_cmp(&other.0);
        let (Some(&first), Some(&last)) = (
            places.iter().min_by(by_station),
            places.iter().max_by(by_station),
        ) else {
            return Err(Unproven::NoRails);
        };
        if first.0 > resolution || last.0 < length - resolution {
            return Err(Unproven::RailsStopShort);
        }
        let change = last.1 - first.1;
        if change.abs() < LEAST_CHANGE * resolution {
            return Err(Unproven::OneRadius);
        }
        let slope = change / (last.0 - first.0);
        let line = |station: f64| first.1 + slope * (station - first.0);
        let cubic = |station: f64| {
            let fraction = (station / length).clamp(0.0, 1.0);
            first.1 + change * fraction * fraction * (3.0 - 2.0 * fraction)
        };
        let inside = first.0 >= -resolution && last.0 <= length + resolution;
        Ok(Self {
            linear: farthest(places, line),
            smooth: if inside {
                farthest(places, cubic)
            } else {
                f64::INFINITY
            },
            linear_ends: [line(0.0), line(length)],
            outermost: [first.1, last.1],
        })
    }

    /// The one law within `resolution` of every place, and the measure that it
    /// gives at each end.
    pub(super) fn law(&self, resolution: f64) -> Result<(Interpolation, [f64; 2]), Unproven> {
        if self.linear <= resolution {
            Ok((Interpolation::Linear, self.linear_ends))
        } else if self.smooth <= resolution {
            Ok((Interpolation::Smooth, self.outermost))
        } else {
            Err(Unproven::OtherLaw)
        }
    }
}

/// The most that the measure of a place differs from `law` at its position.
/// Infinite where a difference is not a number.
fn farthest(places: &[(f64, f64)], law: impl Fn(f64) -> f64) -> f64 {
    places.iter().fold(0.0, |most: f64, (station, measure)| {
        let off = (measure - law(*station)).abs();
        if off.is_nan() {
            f64::INFINITY
        } else {
            most.max(off)
        }
    })
}
