// SPDX-License-Identifier: Apache-2.0
//! What a dimension measures on the points and the lines of a solved sketch,
//! in the plane or in space, and the search for those that have its value.

use cadmpeg_ir::design::sketch_measure::{Shape, Straight};
use cadmpeg_ir::math::Vector3;

const EPS_EQUAL_LENGTH: f64 = 1.0e-9;
const EPS_EQUAL_ANGLE: f64 = 1.0e-9;
const EPS_PARALLEL_LINES: f64 = 1.0e-9;
const EPS_LINE_LENGTH: f64 = 1.0e-12;
const MAX_ANGLE_OF_LINEAR_TOLERANCE: f64 = 1.0e-4;

/// The largest difference of two equal lengths, where the greater is `size`.
pub(super) fn length_tolerance(size: f64, linear_tolerance: f64) -> f64 {
    linear_tolerance.max(EPS_EQUAL_LENGTH * (1.0 + size))
}

/// Whether two lengths of any sign have the same magnitude.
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

/// The distance of two points, of a point from the carrier of a line, or of
/// the carriers of two parallel lines.
pub(super) fn separation(first: Shape, second: Shape) -> Option<f64> {
    let has_direction = |shape| match shape {
        Shape::Line(line) => line.length.is_none_or(|length| length > EPS_LINE_LENGTH),
        _ => true,
    };
    if !has_direction(first) || !has_direction(second) {
        return None;
    }
    match (first, second) {
        (Shape::Line(first), Shape::Line(second)) => {
            (first.sine(second) <= EPS_PARALLEL_LINES).then(|| first.distance(second.through))
        }
        _ => first.distance(second),
    }
}

/// Whether the [`separation`] is `expected`.
pub(super) fn separated_by(
    first: Shape,
    second: Shape,
    expected: f64,
    linear_tolerance: f64,
) -> bool {
    separation(first, second)
        .is_some_and(|measured| linear_measurement_matches(measured, expected, linear_tolerance))
}

/// Whether the angle of two lines or its supplement is `expected` radians.
pub(super) fn angle_matches(
    first: Straight,
    second: Straight,
    expected: f64,
    linear_tolerance: f64,
) -> bool {
    let angle = first.angle(second);
    let supplement = std::f64::consts::PI - angle;
    let shorter = [first.length, second.length]
        .into_iter()
        .flatten()
        .fold(f64::INFINITY, f64::min);
    let of_ends = if linear_tolerance.is_finite() && shorter > EPS_LINE_LENGTH {
        (linear_tolerance / shorter).min(MAX_ANGLE_OF_LINEAR_TOLERANCE)
    } else {
        0.0
    };
    let tolerance = (EPS_EQUAL_ANGLE * (1.0 + expected.abs())).max(of_ends);
    (angle - expected).abs() <= tolerance || (supplement - expected).abs() <= tolerance
}

/// The lines of `shapes`.
pub(super) fn lines<T>(shapes: impl Iterator<Item = (T, Shape)>) -> Vec<(T, Straight)> {
    shapes
        .filter_map(|(item, shape)| match shape {
            Shape::Line(line) => Some((item, line)),
            _ => None,
        })
        .collect()
}

/// The points of `shapes`.
pub(super) fn points<T>(shapes: impl Iterator<Item = (T, Shape)>) -> Vec<(T, Vector3)> {
    shapes
        .filter_map(|(item, shape)| match shape {
            Shape::Point(point) => Some((item, point)),
            _ => None,
        })
        .collect()
}

/// The item of `items`, or `None` when there is not exactly one.
pub(super) fn only_item<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let item = items.next()?;
    items.next().is_none().then_some(item)
}

/// Each pair of `items`, in order of the first member and then the second.
pub(super) fn unordered_pairs<T: Copy>(
    items: impl Iterator<Item = T> + Clone,
) -> impl Iterator<Item = (T, T)> {
    items.clone().enumerate().flat_map(move |(ordinal, first)| {
        items
            .clone()
            .skip(ordinal + 1)
            .map(move |second| (first, second))
    })
}

/// The lines whose length `fits` accepts.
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

/// The only two lines that `fits` accepts.
pub(super) fn only_line_pair<T: Copy>(
    lines: &[(T, Straight)],
    fits: impl Fn(Straight, Straight) -> bool,
) -> Option<[T; 2]> {
    let pairs = unordered_pairs(lines.iter());
    let (first, second) = only_item(pairs.filter(|(first, second)| fits(first.1, second.1)))?;
    Some([first.0, second.0])
}

/// The only point and line whose distance `fits` accepts. Points at one place
/// are one point, that of the first of them.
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
            separation(Shape::Point(point.1), Shape::Line(line.1)).is_some_and(&fits)
        });
    let (point, line) = found.next()?;
    found
        .all(|other| other.1 .0 == line.0 && at_one_place(point.1, other.0 .1, linear_tolerance))
        .then_some([point.0, line.0])
}

fn at_one_place(first: Vector3, second: Vector3, linear_tolerance: f64) -> bool {
    let size = Shape::Point(first)
        .reach()
        .max(Shape::Point(second).reach());
    (second - first).norm() <= length_tolerance(size, linear_tolerance)
}

/// The first of the points at each place. A chain of points, each at the place
/// of the next, is at one place.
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
                    .any(|member| at_one_place(member.1, point.1, linear_tolerance))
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

/// Group `lines` into carriers of mutually collinear members, and return the
/// only two carriers, not both of one line, whose spans meet at a distance
/// that `fits` accepts. `None` also when a line joins more than one carrier.
pub(super) fn only_line_carrier_pair<T: Copy>(
    lines: &[(T, Straight)],
    linear_tolerance: f64,
    fits: impl Fn(f64) -> bool,
) -> Option<[Vec<T>; 2]> {
    let apart =
        |first: Straight, second: Straight| separation(Shape::Line(first), Shape::Line(second));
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
    let (first, second) = only_item(unordered_pairs(carriers.iter()).filter(|(first, second)| {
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
