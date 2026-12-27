// SPDX-License-Identifier: Apache-2.0
//! Closed outlines of lines and arcs in a sketch plane.

use std::f64::consts::{PI, TAU};

use super::Outline;

pub(super) type P2 = [f64; 2];

/// Greatest distance between points that are one.
pub(super) const SAME: f64 = 0.004;
/// A sweep this near to a full turn is one.
const FULL_TURN_RAD: f64 = 1.0e-6;
/// A shorter segment has no length.
const LEAST_SEGMENT_MM: f64 = 1.0e-6;

/// A line, or an arc about `center` over `sweep` radians.
#[derive(Debug, Clone, Copy)]
pub(super) struct Segment {
    pub(super) from: P2,
    pub(super) to: P2,
    pub(super) arc: Option<(P2, f64)>,
}

pub(super) fn far(a: P2, b: P2) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn near(a: P2, b: P2) -> bool {
    far(a, b) <= SAME
}

impl Segment {
    pub(super) fn reversed(self) -> Self {
        Self {
            from: self.to,
            to: self.from,
            arc: self.arc.map(|(center, sweep)| (center, -sweep)),
        }
    }

    /// The point at the share `t` of the segment.
    pub(super) fn at(&self, t: f64) -> P2 {
        match self.arc {
            None => [
                self.from[0] + t * (self.to[0] - self.from[0]),
                self.from[1] + t * (self.to[1] - self.from[1]),
            ],
            Some((center, sweep)) => {
                let (sin, cos) = (t * sweep).sin_cos();
                let (x, y) = (self.from[0] - center[0], self.from[1] - center[1]);
                [center[0] + x * cos - y * sin, center[1] + x * sin + y * cos]
            }
        }
    }

    fn same(&self, other: &Self) -> bool {
        near(self.from, other.from) && near(self.to, other.to) && near(self.at(0.5), other.at(0.5))
    }

    /// This segment and the next one as one, where they are on one carrier.
    fn joined(&self, next: &Self) -> Option<Self> {
        match (self.arc, next.arc) {
            (None, None) => {
                let whole = Self {
                    from: self.from,
                    to: next.to,
                    arc: None,
                };
                let length = far(self.from, next.to);
                let t = far(self.from, self.to) / length;
                (length > SAME
                    && near(whole.at(t), self.to)
                    && (far(self.from, self.to) + far(next.from, next.to) - length).abs() < SAME)
                    .then_some(whole)
            }
            (Some((a, one)), Some((b, two))) => {
                let radii = far(a, self.from) - far(b, next.from);
                (near(a, b) && radii.abs() <= SAME && one * two > 0.0).then_some(Self {
                    from: self.from,
                    to: next.to,
                    arc: Some((a, one + two)),
                })
            }
            _ => None,
        }
    }

    /// This segment between other ends, with the arc through them.
    pub(super) fn between(self, from: P2, to: P2) -> Self {
        let arc = self.arc.map(|(center, sweep)| {
            if self.is_circle() {
                return (center, sweep);
            }
            let radius = rounded(f64::midpoint(far(center, self.from), far(center, self.to)));
            let half = far(from, to) / 2.0;
            let rise = (radius * radius - half * half).max(0.0).sqrt();
            let middle = [0, 1].map(|k| f64::midpoint(from[k], to[k]));
            let left = [
                -(to[1] - from[1]) / (2.0 * half),
                (to[0] - from[0]) / (2.0 * half),
            ];
            let side = if (sweep > 0.0) == (sweep.abs() <= PI) {
                rise
            } else {
                -rise
            };
            let center = [middle[0] + side * left[0], middle[1] + side * left[1]];
            let angle = |p: P2| (p[1] - center[1]).atan2(p[0] - center[0]);
            let turn = (angle(to) - angle(from)).rem_euclid(TAU);
            (center, if sweep > 0.0 { turn } else { turn - TAU })
        });
        Self { from, to, arc }
    }

    pub(super) fn is_circle(&self) -> bool {
        self.arc.is_some_and(|(_, sweep)| {
            (sweep.abs() - TAU).abs() < FULL_TURN_RAD && near(self.from, self.to)
        })
    }
}

/// `value` without the noise of single precision.
pub(super) fn rounded(value: f64) -> f64 {
    let coarse = (value * 1.0e3).round() / 1.0e3;
    let shift = 2.0e-5_f64.max(4.0 * f64::from(f32::EPSILON) * value.abs());
    if (coarse - value).abs() <= shift {
        // Adding zero turns a negative zero into zero.
        coarse + 0.0
    } else {
        (value * 1.0e5).round() / 1.0e5 + 0.0
    }
}

/// The outline with one segment for each carrier and with round numbers.
pub(super) fn tidied(outline: &[Segment]) -> Option<Outline> {
    let mut merged: Outline = Vec::new();
    for segment in outline {
        match merged.last().and_then(|last| last.joined(segment)) {
            Some(joined) => {
                merged.pop();
                merged.push(joined);
            }
            None => merged.push(*segment),
        }
    }
    while merged.len() > 1 {
        let Some(joined) = merged[merged.len() - 1].joined(&merged[0]) else {
            break;
        };
        merged.pop();
        merged[0] = joined;
    }
    if let [only] = &mut merged[..] {
        let (center, sweep) = only.arc?;
        let radius = rounded(far(center, only.from));
        let center = center.map(rounded);
        let from = [center[0] + radius, center[1]];
        *only = Segment {
            from,
            to: from,
            arc: Some((center, TAU.copysign(sweep))),
        };
        return Some(merged);
    }
    let ends: Vec<P2> = merged.iter().map(|s| s.from.map(rounded)).collect();
    let count = merged.len();
    for (index, segment) in merged.iter_mut().enumerate() {
        let (from, to) = (ends[index], ends[(index + 1) % count]);
        if far(from, to) < LEAST_SEGMENT_MM {
            return None;
        }
        *segment = segment.between(from, to);
    }
    Some(merged)
}

pub(super) fn same(a: &[Segment], b: &[Segment]) -> bool {
    a.len() == b.len()
        && if let ([a], [b]) = (a, b) {
            match (a.arc, b.arc) {
                (Some((ca, sa)), Some((cb, sb))) => {
                    near(ca, cb)
                        && (far(ca, a.from) - far(cb, b.from)).abs() <= SAME
                        && sa * sb > 0.0
                }
                _ => false,
            }
        } else {
            (0..b.len()).any(|shift| {
                a.iter()
                    .enumerate()
                    .all(|(at, segment)| segment.same(&b[(at + shift) % b.len()]))
            })
        }
}

/// Points along an outline.
pub(super) fn samples(outline: &[Segment]) -> Vec<P2> {
    outline
        .iter()
        .flat_map(|segment| {
            let count = if segment.arc.is_some() { 32 } else { 4 };
            (0..count).map(move |k| segment.at(f64::from(k) / f64::from(count)))
        })
        .collect()
}

/// The area inside an outline, negative where it runs clockwise.
pub(super) fn area(outline: &[Segment]) -> f64 {
    outline
        .iter()
        .map(|s| {
            let chord = (s.from[0] * s.to[1] - s.to[0] * s.from[1]) / 2.0;
            let bulge = s.arc.map_or(0.0, |(center, sweep)| {
                far(center, s.from).powi(2) * (sweep - sweep.sin()) / 2.0
            });
            chord + bulge
        })
        .sum()
}

/// Whether `point` is inside the outline or on it.
pub(super) fn holds(outline: &[Segment], point: P2) -> bool {
    let polygon = samples(outline);
    let mut inside = false;
    for (index, &a) in polygon.iter().enumerate() {
        let b = polygon[(index + 1) % polygon.len()];
        if cadmpeg_ir::math::array::segment_distance(point, a, b) <= sagitta(outline) {
            return true;
        }
        if (a[1] > point[1]) != (b[1] > point[1])
            && point[0] < a[0] + (point[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1])
        {
            inside = !inside;
        }
    }
    inside
}

/// The greatest distance between an outline and the line through its samples.
fn sagitta(outline: &[Segment]) -> f64 {
    outline
        .iter()
        .filter_map(|s| {
            s.arc
                .map(|(center, sweep)| far(center, s.from) * (1.0 - (sweep / 64.0).cos()))
        })
        .fold(SAME, f64::max)
}
