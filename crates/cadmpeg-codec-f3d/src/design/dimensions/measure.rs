// SPDX-License-Identifier: Apache-2.0
//! What a dimension measures on the points and the lines of a solved sketch,
//! in the plane or in space, and the search for those that have its value.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::solved_relation::shapes_meet;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_ir::design::sketch_measure::{Shape, Straight};
use cadmpeg_ir::math::Vector3;

const EPS_EQUAL_LENGTH: f64 = 1.0e-9;
const EPS_EQUAL_ANGLE: f64 = 1.0e-9;
const EPS_PARALLEL_LINES: f64 = 1.0e-9;
const EPS_LINE_LENGTH: f64 = 1.0e-12;
const EPS_ANGLE_OF_ENDS: f64 = 1.0e-4;

pub(in crate::design) fn length_tolerance(size: f64, linear_tolerance: f64) -> f64 {
    linear_tolerance.max(EPS_EQUAL_LENGTH * (1.0 + size))
}

pub(super) fn linear_measurement_matches(
    measured: f64,
    expected: f64,
    linear_tolerance: f64,
) -> bool {
    if !measured.is_finite()
        || !expected.is_finite()
        || !linear_tolerance.is_finite()
        || linear_tolerance < 0.0
    {
        return false;
    }
    let (measured, expected) = (measured.abs(), expected.abs());
    (measured - expected).abs() <= length_tolerance(measured.max(expected), linear_tolerance)
}

pub(super) fn parallel(first: Straight, second: Straight) -> bool {
    first.sine(second) <= EPS_PARALLEL_LINES
}

/// The distance between two operands. Two lines have one where they are
/// parallel and each end of each is that far from the other.
pub(in crate::design) fn separation(
    first: Shape,
    second: Shape,
    linear_tolerance: f64,
) -> Option<f64> {
    let has_direction = |shape| match shape {
        Shape::Line(line) => line.length.is_none_or(|length| length > EPS_LINE_LENGTH),
        _ => true,
    };
    if !has_direction(first) || !has_direction(second) {
        return None;
    }
    match (first, second) {
        (Shape::Line(first), Shape::Line(second)) => {
            let distance = first.distance(second.through);
            let within = length_tolerance(distance, linear_tolerance);
            (parallel(first, second) && first.stays_apart(second, distance, within))
                .then_some(distance)
        }
        _ => first.distance(second),
    }
}

pub(super) fn separated_by(
    first: Shape,
    second: Shape,
    expected: f64,
    linear_tolerance: f64,
) -> bool {
    let Some(measured) = separation(first, second, linear_tolerance) else {
        return false;
    };
    linear_measurement_matches(measured, expected, linear_tolerance)
        && match (first, second) {
            (Shape::Line(first), Shape::Line(second)) => {
                let within = length_tolerance(measured.max(expected.abs()), linear_tolerance);
                first.stays_apart(second, expected.abs(), within)
            }
            _ => true,
        }
}

pub(super) fn angle_matches(
    first: Straight,
    second: Straight,
    expected: f64,
    linear_tolerance: f64,
) -> bool {
    struct AngleLimit(f64);
    impl cadmpeg_ir::design::sketch_measure::Tolerance for AngleLimit {
        fn length(&self, _: f64) -> f64 {
            0.0
        }

        fn angle(&self, _: f64) -> f64 {
            self.0
        }
    }
    let tolerance = angle_tolerance(first, second, expected, linear_tolerance);
    first
        .at_angle(second, expected, &AngleLimit(tolerance))
        .holds()
}

/// The largest difference of the angle of two solved lines from `expected`
/// radians.
pub(super) fn angle_tolerance(
    first: Straight,
    second: Straight,
    expected: f64,
    linear_tolerance: f64,
) -> f64 {
    let shorter = [first.length, second.length]
        .into_iter()
        .flatten()
        .fold(f64::INFINITY, f64::min);
    let of_ends = if linear_tolerance.is_finite() && shorter > EPS_LINE_LENGTH {
        (linear_tolerance / shorter).min(EPS_ANGLE_OF_ENDS)
    } else {
        0.0
    };
    (EPS_EQUAL_ANGLE * (1.0 + expected.abs())).max(of_ends)
}

pub(super) struct SketchShapes<T> {
    pub(super) points: Vec<(T, Vector3)>,
    pub(super) lines: Vec<(T, Straight)>,
}

impl<T: Copy> SketchShapes<T> {
    pub(super) fn lines_of_length(&self, expected: f64, linear_tolerance: f64) -> Vec<T> {
        lines_of_length(&self.lines, |measured| {
            linear_measurement_matches(measured, expected, linear_tolerance)
        })
    }

    pub(super) fn only_parallel_lines(
        &self,
        expected: f64,
        linear_tolerance: f64,
    ) -> Option<[T; 2]> {
        only_line_pair(&self.lines, |first, second| {
            separated_by(
                Shape::Line(first),
                Shape::Line(second),
                expected,
                linear_tolerance,
            )
        })
    }

    pub(super) fn only_line_carrier_pair(
        &self,
        expected: f64,
        linear_tolerance: f64,
    ) -> Option<[Vec<T>; 2]> {
        only_line_carrier_pair(&self.lines, linear_tolerance, |measured| {
            linear_measurement_matches(measured, expected, linear_tolerance)
        })
    }

    pub(super) fn only_point_and_line(&self, expected: f64, linear_tolerance: f64) -> Option<[T; 2]>
    where
        T: PartialEq,
    {
        only_point_and_line(&self.points, &self.lines, linear_tolerance, |measured| {
            linear_measurement_matches(measured, expected, linear_tolerance)
        })
    }
}

pub(super) fn unordered_pairs<T: Copy>(
    mut items: impl Iterator<Item = T> + Clone,
) -> impl Iterator<Item = (T, T)> {
    std::iter::from_fn(move || {
        let first = items.next()?;
        Some(items.clone().map(move |second| (first, second)))
    })
    .flatten()
}

pub(super) fn lines_of_length<T: Copy>(
    lines: &[(T, Straight)],
    fits: impl Fn(f64) -> bool,
) -> Vec<T> {
    lines
        .iter()
        .filter(|(_, line)| line.length.is_some_and(&fits))
        .map(|(item, _)| *item)
        .collect()
}

pub(super) fn only_line_pair<T: Copy>(
    lines: &[(T, Straight)],
    fits: impl Fn(Straight, Straight) -> bool,
) -> Option<[T; 2]> {
    let pairs = unordered_pairs(lines.iter());
    let (first, second) = sole(pairs.filter(|(first, second)| fits(first.1, second.1)))?;
    Some([first.0, second.0])
}

pub(super) fn only_point_and_line<T: Copy + PartialEq>(
    points: &[(T, Vector3)],
    lines: &[(T, Straight)],
    linear_tolerance: f64,
    fits: impl Fn(f64) -> bool,
) -> Option<[T; 2]> {
    let mut found = points
        .iter()
        .flat_map(|point| lines.iter().map(move |line| (point, line)))
        .filter(|(point, line)| {
            separation(Shape::Point(point.1), Shape::Line(line.1), linear_tolerance)
                .is_some_and(&fits)
        });
    let (point, line) = found.next()?;
    found
        .all(|other| {
            other.1 .0 == line.0
                && shapes_meet(
                    Shape::Point(point.1),
                    Shape::Point(other.0 .1),
                    linear_tolerance,
                )
        })
        .then_some([point.0, line.0])
}

pub(super) fn places<T: Copy>(
    points: Vec<(T, Vector3)>,
    linear_tolerance: f64,
) -> Vec<(T, Vector3)> {
    let mut places = Vec::<Vec<(T, Vector3)>>::new();
    for point in points {
        let near = places
            .iter()
            .enumerate()
            .filter_map(|(index, place)| {
                place
                    .iter()
                    .any(|member| {
                        shapes_meet(
                            Shape::Point(member.1),
                            Shape::Point(point.1),
                            linear_tolerance,
                        )
                    })
                    .then_some(index)
            })
            .collect::<Vec<_>>();
        let Some((&first, rest)) = near.split_first() else {
            places.push(vec![point]);
            continue;
        };
        places[first].push(point);
        for &index in rest.iter().rev() {
            let merged = places.remove(index);
            places[first].extend(merged);
        }
    }
    places.into_iter().map(|place| place[0]).collect()
}

pub(super) fn only_line_carrier_pair<T: Copy>(
    lines: &[(T, Straight)],
    linear_tolerance: f64,
    fits: impl Fn(f64) -> bool,
) -> Option<[Vec<T>; 2]> {
    let apart = |first: Straight, second: Straight| {
        separation(Shape::Line(first), Shape::Line(second), linear_tolerance)
    };
    let mut carriers = Vec::<Vec<(T, Straight)>>::new();
    for &line in lines {
        let matches = carriers
            .iter()
            .enumerate()
            .filter_map(|(index, carrier)| {
                carrier
                    .iter()
                    .all(|member| {
                        apart(member.1, line.1).is_some_and(|distance| distance <= linear_tolerance)
                    })
                    .then_some(index)
            })
            .collect::<Vec<_>>();
        match matches.as_slice() {
            [] => carriers.push(vec![line]),
            [index] => carriers[*index].push(line),
            _ => return None,
        }
    }
    let spans = |first: Straight, second: Straight| {
        first
            .spans_meet(second, linear_tolerance)
            .then(|| apart(first, second))
            .flatten()
    };
    let (first, second) = sole(unordered_pairs(carriers.iter()).filter(|(first, second)| {
        (first.len() > 1 || second.len() > 1)
            && first
                .iter()
                .find_map(|first| second.iter().find_map(|second| spans(first.1, second.1)))
                .is_some_and(&fits)
    }))?;
    Some([first, second].map(|carrier| carrier.iter().map(|(item, _)| *item).collect()))
}

#[cfg(test)]
mod tests;
