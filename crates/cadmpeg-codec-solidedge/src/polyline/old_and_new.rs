// SPDX-License-Identifier: Apache-2.0
use super::{halve, Halved, Middle, MAX_POINTS};
use cadmpeg_ir::math::Point3;

type Point = Option<Point3>;

/// The loop of `sp_curve.rs` before the move.
fn old_sampled(
    parameters: &[f64],
    points: &[Point3],
    target: f64,
    through: bool,
    point_at: impl Fn(f64) -> Point,
) -> Option<(Vec<f64>, Vec<Point3>, f64, f64)> {
    let (mut fit, mut departure) = (0.0_f64, 0.0_f64);
    let mut refined_parameters = vec![parameters[0]];
    let mut refined_points = vec![points[0]];
    for index in 1..parameters.len() {
        let reserved = parameters.len() - 1 - index;
        let mut pending = vec![(
            parameters[index - 1],
            points[index - 1],
            parameters[index],
            points[index],
            0_u32,
        )];
        while let Some((start, from, end, to, depth)) = pending.pop() {
            let middle = 0.5 * (start + end);
            let midpoint = if middle > start && middle < end {
                point_at(middle)
            } else {
                None
            };
            if through && midpoint.is_none() && middle > start && middle < end {
                return None;
            }
            let sagitta = midpoint.map(|point| {
                let chord = Point3::new(
                    0.5 * (from.x + to.x),
                    0.5 * (from.y + to.y),
                    0.5 * (from.z + to.z),
                );
                (point, point.distance(chord))
            });
            let split = match sagitta {
                Some((point, distance)) if distance > target => {
                    if depth < 12
                        && refined_points.len() + pending.len() + reserved + 2 <= MAX_POINTS
                    {
                        Some(point)
                    } else {
                        fit = fit.max(distance);
                        departure = departure.max(distance);
                        None
                    }
                }
                Some((_, distance)) => {
                    departure = departure.max(distance);
                    None
                }
                None => None,
            };
            match split {
                Some(point) => {
                    pending.push((middle, point, end, to, depth + 1));
                    pending.push((start, from, middle, point, depth + 1));
                }
                None => {
                    refined_parameters.push(end);
                    refined_points.push(to);
                }
            }
        }
    }
    Some((refined_parameters, refined_points, departure, fit))
}

/// The loop of `trace.rs` before the move.
fn old_traced(
    parameters: &[f64],
    snapped: &[Point3],
    target: f64,
    snap: impl Fn(Point3) -> Point,
) -> Option<(Vec<f64>, Vec<Point3>, f64)> {
    let mut refined_points = vec![snapped[0]];
    let mut refined_parameters = vec![parameters[0]];
    let mut departure = 0.0_f64;
    for index in 1..snapped.len() {
        let mut pending = vec![(
            parameters[index - 1],
            snapped[index - 1],
            parameters[index],
            snapped[index],
            0_u32,
        )];
        while let Some((start, from, end, to, depth)) = pending.pop() {
            let chord = Point3::new(
                0.5 * (from.x + to.x),
                0.5 * (from.y + to.y),
                0.5 * (from.z + to.z),
            );
            let middle = 0.5 * (start + end);
            let moved = snap(chord)?;
            let span = to.vector_from(from);
            let along = moved.vector_from(from).dot(span);
            let inside = along > 0.0 && along < span.dot(span) && middle > start && middle < end;
            let distance = moved.distance(chord);
            if distance <= target {
                departure = departure.max(distance);
            } else if !inside {
                return None;
            } else if depth >= 16
                || refined_points.len() + pending.len() + (snapped.len() - 1 - index) + 2
                    >= MAX_POINTS
            {
                departure = departure.max(distance);
            } else {
                pending.push((middle, moved, end, to, depth + 1));
                pending.push((start, from, middle, moved, depth + 1));
                continue;
            }
            refined_points.push(to);
            refined_parameters.push(end);
        }
    }
    Some((refined_parameters, refined_points, departure))
}

fn curve(seed: u32, at: f64) -> Point3 {
    let k = f64::from(seed % 17) + 1.0;
    Point3::new(at, (at * k).sin(), (at * at * k).cos() / k)
}

fn seeds(seed: u32) -> Vec<f64> {
    (0..=(seed % 9 + 1))
        .map(|step| f64::from(step) * 0.37)
        .collect()
}

#[test]
fn old_and_new_halving_agree() {
    let mut seen = [0_usize; 4];
    for seed in 0..400_u32 {
        let parameters = seeds(seed);
        let points: Vec<_> = parameters.iter().map(|at| curve(seed, *at)).collect();
        let target = 10.0_f64.powi(-(i32::try_from(seed % 9).unwrap()));
        let gap = seed % 5 == 0;
        let through = seed % 2 == 0;
        let point_at = |at: f64| (!gap || !(0.5..0.52).contains(&at)).then(|| curve(seed, at));
        let old = old_sampled(&parameters, &points, target, through, point_at);
        let new = halve(&parameters, &points, target, 12, |span| {
            if !span.divides() {
                return Ok(Middle::Keep);
            }
            Ok(match point_at(span.middle()) {
                Some(point) => Middle::At(point),
                None if through => Middle::Refuse,
                None => Middle::Keep,
            })
        })
        .unwrap();
        seen[usize::from(old.is_none())] += 1;
        assert_eq!(old, new.map(lanes), "sampled {seed}");

        let snap = |chord: Point3| {
            let moved = curve(seed, chord.x);
            (!gap || !(0.5..0.501).contains(&chord.x)).then_some(moved)
        };
        let old = old_traced(&parameters, &points, target, snap);
        let new = halve(&parameters, &points, target, 16, |span| {
            let chord = span.chord_middle();
            let Some(moved) = snap(chord) else {
                return Ok(Middle::Refuse);
            };
            let line = span.to.vector_from(span.from);
            let along = moved.vector_from(span.from).dot(line);
            let inside = along > 0.0 && along < line.dot(line) && span.divides();
            Ok(if inside || moved.distance(chord) <= target {
                Middle::At(moved)
            } else {
                Middle::Refuse
            })
        })
        .unwrap();
        seen[2 + usize::from(old.is_none())] += 1;
        let new = new.filter(|halved| halved.points.len() < MAX_POINTS);
        let old = old.filter(|(_, points, _)| points.len() < MAX_POINTS - 1);
        assert_eq!(
            old,
            new.map(lanes)
                .map(|(at, points, departure, _)| (at, points, departure)),
            "traced {seed}"
        );
    }
    assert!(seen.iter().all(|count| *count > 0), "{seen:?}");
}

fn lanes(halved: Halved) -> (Vec<f64>, Vec<Point3>, f64, f64) {
    (
        halved.parameters,
        halved.points,
        halved.departure,
        halved.stopped,
    )
}
