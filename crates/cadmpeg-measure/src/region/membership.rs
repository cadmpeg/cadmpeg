// SPDX-License-Identifier: Apache-2.0
//! Membership of parameter points in a region whose loops keep it on their
//! left.
//!
//! The region indicator is 1 at a reference point just left of a loop. A
//! path from the reference point runs along `v` to the target's `v`, then
//! along `u` to the target. Each crossing of a loop segment adds 1 when the
//! path enters the left side of the segment and subtracts 1 when it leaves
//! it. Segments are half-open in the crossing coordinate, so a path through
//! a polyline vertex counts it once. Periodic coordinates are taken modulo
//! their period: a leg crosses a segment at every lift of the leg by whole
//! periods in the segment's span, and a segment whose lifts
//! [`Lifts::periodic`] refuses gives the region no indicator.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::math::period::nearest_lift;

use super::lifts::Lifts;
use crate::failure::Outcome;

const MEMBERSHIP_LEVEL_RELATIVE: f64 = 1.0e-9;

const MEMBERSHIP_LEVEL_SCALE_FLOOR: f64 = 1.0;

const MEMBERSHIP_LEVEL_OPEN_GAP: f64 = 1.0;

#[derive(Debug, Clone)]
pub(crate) struct Oriented {
    pub(crate) points: Vec<[f64; 2]>,
    pub(crate) closed: bool,
}

impl Oriented {
    pub(crate) fn segments(&self) -> impl Iterator<Item = ([f64; 2], [f64; 2])> + '_ {
        let closing = match (self.closed, self.points.first(), self.points.last()) {
            (true, Some(first), Some(last)) if self.points.len() > 1 => Some((*last, *first)),
            _ => None,
        };
        self.points
            .windows(2)
            .map(|pair| (pair[0], pair[1]))
            .chain(closing)
    }
}

pub(super) fn lifts(x0: f64, span: [f64; 2], period: Option<f64>) -> Outcome<Lifts> {
    match period {
        Some(period) => Lifts::periodic(x0, span, period),
        None => Ok(Lifts::fixed(x0, span)),
    }
}

fn on_leg(value: f64, from: f64, to: f64, period: Option<f64>) -> bool {
    let along = match period {
        Some(period) if to >= from => from + f64::rem_euclid(value - from, period),
        Some(period) => from - f64::rem_euclid(from - value, period),
        None => value,
    };
    if to >= from {
        along > from && along < to
    } else {
        along < from && along > to
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Indicator {
    pub(crate) loops: Vec<Oriented>,
    pub(crate) periods: [Option<f64>; 2],
    pub(crate) reference: [f64; 2],
}

impl Indicator {
    fn crossings(&self, held: usize, at: f64, from: f64, to: f64) -> Outcome<i64> {
        let run = match held {
            0 => 1_usize,
            1 => 0_usize,
            _ => return Ok(0),
        };
        let direction: i64 = if to >= from { 1 } else { -1 };
        let sense: i64 = if held == 0 { 1 } else { -1 };
        let neg_sense: i64 = if held == 0 { -1 } else { 1 };
        let mut count = 0_i64;
        for polyline in &self.loops {
            for (a, b) in polyline.segments() {
                if a[held] == b[held] {
                    continue;
                }
                let side = if b[held] > a[held] { sense } else { neg_sense };
                let range = [a[held].min(b[held]), a[held].max(b[held])];
                for lift in lifts(at, range, self.periods[held])? {
                    let crossing =
                        a[run] + (lift - a[held]) / (b[held] - a[held]) * (b[run] - a[run]);
                    if on_leg(crossing, from, to, self.periods[run]) {
                        let delta = if side == direction { 1_i64 } else { -1_i64 };
                        count =
                            count
                                .checked_add(delta)
                                .ok_or_else(|| crate::failure::Missing {
                                    reason:
                                        crate::reason::UnavailableReason::EvaluationWorkExhausted,
                                    entity: None,
                                    message: "region crossing count overflow".to_owned(),
                                })?;
                    }
                }
            }
        }
        Ok(count)
    }

    fn nearest(&self, axis: usize, from: f64, value: f64) -> f64 {
        nearest_lift(value, from, self.periods[axis])
    }

    pub(crate) fn at(&self, target: [f64; 2]) -> Outcome<i64> {
        let [u, v] = self.reference;
        let v_target = self.nearest(1, v, target[1]);
        let u_target = self.nearest(0, u, target[0]);
        let level = self.clear_level(v_target);
        let overflow = || crate::failure::Missing {
            reason: crate::reason::UnavailableReason::EvaluationWorkExhausted,
            entity: None,
            message: "region crossing count overflow".to_owned(),
        };
        1_i64
            .checked_add(self.crossings(0, u, v, level)?)
            .and_then(|total| total.checked_add(self.crossings(1, level, u, u_target).ok()?))
            .and_then(|total| total.checked_add(self.crossings(0, u_target, level, v_target).ok()?))
            .ok_or_else(overflow)
    }

    fn clear_level(&self, v: f64) -> f64 {
        let scale = self
            .loops
            .iter()
            .flat_map(|polyline| polyline.points.iter())
            .fold(v.abs(), |scale, point| scale.max(point[1].abs()))
            .max(MEMBERSHIP_LEVEL_SCALE_FLOOR);
        let level_tolerance = MEMBERSHIP_LEVEL_RELATIVE * scale;
        let offsets = self.loops.iter().flat_map(|polyline| {
            polyline.points.iter().map(move |point| {
                let offset = point[1] - v;
                match self.periods[1] {
                    Some(period) => f64::rem_euclid(offset, period),
                    None => offset,
                }
            })
        });
        let mut touches = false;
        let mut next = f64::INFINITY;
        for offset in offsets {
            let wrapped = self.periods[1].map_or(offset, |period| {
                if period - offset <= level_tolerance {
                    offset - period
                } else {
                    offset
                }
            });
            if wrapped.abs() <= level_tolerance {
                touches = true;
            } else if wrapped > 0.0 {
                next = next.min(wrapped);
            }
        }
        if !touches {
            return v;
        }
        let gap = if next.is_finite() {
            next
        } else {
            self.periods[1].unwrap_or(MEMBERSHIP_LEVEL_OPEN_GAP)
        };
        v + gap / 2.0
    }

    pub(crate) fn beyond(&self, toward: f64) -> Outcome<i64> {
        let [u, v] = self.reference;
        self.crossings(0, u, v, toward * f64::INFINITY)?
            .checked_add(1_i64)
            .ok_or_else(|| crate::failure::Missing {
                reason: crate::reason::UnavailableReason::EvaluationWorkExhausted,
                entity: None,
                message: "region crossing count overflow".to_owned(),
            })
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;
    use std::time::{Duration, Instant};

    use super::{lifts, Indicator, Oriented};
    use crate::reason::UnavailableReason;

    const PROMPT: Duration = Duration::from_secs(1);

    fn square() -> Indicator {
        Indicator {
            loops: vec![Oriented {
                points: vec![[1.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 2.0]],
                closed: true,
            }],
            periods: [Some(TAU), None],
            reference: [1.5, 1.0 + 1.0e-6],
        }
    }

    #[test]
    fn points_inside_and_outside_a_square_read_one_and_zero() {
        let square = square();
        assert_eq!(square.at([1.5, 1.5]), Ok(1));
        assert_eq!(square.at([1.5 + TAU, 1.5]), Ok(1));
        assert_eq!(square.at([3.0, 1.5]), Ok(0));
        assert_eq!(square.at([1.5, 3.0]), Ok(0));
        assert_eq!(square.beyond(1.0), Ok(0));
        assert_eq!(square.beyond(-1.0), Ok(0));
    }

    #[test]
    fn a_target_level_with_a_loop_vertex_reads_its_side() {
        let square = square();
        for target in [[3.0, 1.0], [3.0, 2.0], [0.5, 2.0], [0.5, 1.0]] {
            assert_eq!(square.at(target), Ok(0), "{target:?}");
        }
        assert_eq!(square.at([1.5, 2.0 - 1.0e-3]), Ok(1));
    }

    #[test]
    fn a_wrapping_loop_bounds_the_part_above_it() {
        let cap = Indicator {
            loops: vec![Oriented {
                points: vec![[0.0, 0.5], [TAU / 2.0, 0.5], [TAU, 0.5]],
                closed: false,
            }],
            periods: [Some(TAU), None],
            reference: [1.0, 0.5 + 1.0e-6],
        };
        assert_eq!(cap.beyond(1.0), Ok(1));
        assert_eq!(cap.beyond(-1.0), Ok(0));
        assert_eq!(cap.at([4.0, 1.0]), Ok(1));
        assert_eq!(cap.at([4.0, 0.0]), Ok(0));
    }

    #[test]
    fn a_doubly_periodic_band_reads_through_the_period() {
        let band = Indicator {
            loops: vec![
                Oriented {
                    points: vec![[0.0, -1.0], [TAU, -1.0]],
                    closed: false,
                },
                Oriented {
                    points: vec![[TAU, 1.0], [0.0, 1.0]],
                    closed: false,
                },
            ],
            periods: [Some(TAU), Some(TAU)],
            reference: [1.0, -1.0 + 1.0e-6],
        };
        assert_eq!(band.at([2.0, 0.0]), Ok(1));
        assert_eq!(band.at([2.0, 0.0 + TAU]), Ok(1));
        assert_eq!(band.at([2.0, 2.0]), Ok(0));
        assert_eq!(band.at([2.0, -2.0]), Ok(0));
        assert_eq!(band.at([2.0, 3.0]), Ok(0));
    }

    fn strip(low: f64, span: f64) -> Indicator {
        Indicator {
            loops: vec![Oriented {
                points: vec![
                    [low, -0.5],
                    [low + span, -0.5],
                    [low + span, 0.5],
                    [low, 0.5],
                ],
                closed: true,
            }],
            periods: [Some(TAU), Some(TAU)],
            reference: [low + 1.0, -0.5 + 1.0e-3],
        }
    }

    fn refusal<T: std::fmt::Debug>(result: crate::failure::Outcome<T>) -> UnavailableReason {
        match result {
            Ok(value) => panic!("expected a refusal, got {value:?}"),
            Err(missing) => missing.reason,
        }
    }

    #[test]
    fn a_segment_of_a_trillion_periods_is_refused_promptly() {
        let started = Instant::now();
        assert_eq!(
            refusal(lifts(1.0, [0.0, 1.0e12], Some(TAU))),
            UnavailableReason::EvaluationWorkExhausted
        );
        let strip = strip(0.0, 1.0e12);
        assert_eq!(
            refusal(strip.at([2.0, 0.0])),
            UnavailableReason::EvaluationWorkExhausted
        );
        assert_eq!(
            refusal(strip.beyond(1.0)),
            UnavailableReason::EvaluationWorkExhausted
        );
        assert!(started.elapsed() < PROMPT);
    }

    #[test]
    fn a_segment_where_one_period_is_lost_is_refused_promptly() {
        let low = 2.0_f64.powi(57);
        assert_eq!(low + TAU, low);
        let started = Instant::now();
        assert_eq!(
            refusal(lifts(low + 32.0, [low, low + 1024.0], Some(TAU))),
            UnavailableReason::BoundaryPeriodUnresolved
        );
        assert_eq!(
            refusal(strip(low, 1024.0).at([low + 64.0, 0.0])),
            UnavailableReason::BoundaryPeriodUnresolved
        );
        assert!(started.elapsed() < PROMPT);
    }
}
