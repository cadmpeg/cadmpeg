// SPDX-License-Identifier: Apache-2.0
//! Exact curves for the edges of curved faces.

use cadmpeg_ir::math::array::{add, cross, distance, dot, norm, scale, segment_distance, sub};

use super::curved::{turn_between, FIT_TOLERANCE_MM};
use super::geom::V3;
use super::shape::{about, unit, Shape};

/// The curve of an edge from its first to its last vertex.
#[derive(Debug, Clone)]
pub(super) enum EdgeCurve {
    Line,
    /// An arc from `start`, a unit vector from the center, over `sweep`
    /// radians about `axis`.
    Arc {
        center: V3,
        axis: V3,
        start: V3,
        radius: f64,
        sweep: f64,
    },
    /// A cubic B-spline with double inner knots.
    Spline {
        knots: Vec<f64>,
        poles: Vec<V3>,
    },
}

const ARC_SAMPLES: u32 = 16;

/// Points this near to each other or to a surface are on it.
const ON_CURVE_MM: f64 = 1.0e-9;

/// Farthest distance of an edge from its faces.
const EDGE_TOLERANCE_MM: f64 = 0.01;

/// Greatest angle of an arc between two vertices of the mesh.
const ARC_STEP_ANGLE: f64 = 0.8;

/// Greatest distance of a curve from the edge between two vertices of the
/// mesh, as a share of its length: the height of an arc of `ARC_STEP_ANGLE`.
const RISE_SHARE: f64 = 0.1;

fn on(shapes: [&Shape; 2], point: V3) -> bool {
    shapes
        .iter()
        .all(|shape| shape.distance(point).abs() <= FIT_TOLERANCE_MM)
}

fn line(chain: &[V3], shapes: [&Shape; 2]) -> Option<EdgeCurve> {
    let (&from, &to) = chain.first().zip(chain.last())?;
    let straight = chain
        .iter()
        .all(|&p| segment_distance(p, from, to) <= FIT_TOLERANCE_MM);
    (straight
        && [0.25, 0.5, 0.75]
            .iter()
            .all(|&t| on(shapes, add(from, scale(sub(to, from), t)))))
    .then_some(EdgeCurve::Line)
}

fn arc(chain: &[V3], origin: V3, axis: V3, shapes: [&Shape; 2]) -> Option<EdgeCurve> {
    let (&from, &to) = chain.first().zip(chain.last())?;
    let (height, first) = about(from, origin, axis);
    let (last_height, last) = about(to, origin, axis);
    let radius = f64::midpoint(norm(first), norm(last));
    let center = add(origin, scale(axis, f64::midpoint(height, last_height)));
    let start = unit(first)?;
    let side = cross(axis, start);
    let mut sweep = 0.0;
    let mut before = 0.0;
    for &p in chain {
        let (height, offset) = about(p, center, axis);
        if height.abs() > FIT_TOLERANCE_MM || (norm(offset) - radius).abs() > FIT_TOLERANCE_MM {
            return None;
        }
        let angle = dot(offset, side).atan2(dot(offset, start));
        let turn = turn_between(before, angle);
        if turn.abs() > ARC_STEP_ANGLE {
            return None;
        }
        sweep += turn;
        before = angle;
    }
    if sweep == 0.0 {
        return None;
    }
    let (axis, side, sweep) = if sweep < 0.0 {
        (scale(axis, -1.0), scale(side, -1.0), -sweep)
    } else {
        (axis, side, sweep)
    };
    let follows = (0..=ARC_SAMPLES).all(|step| {
        let (sin, cos) = (sweep * f64::from(step) / f64::from(ARC_SAMPLES)).sin_cos();
        let radial = add(scale(start, cos), scale(side, sin));
        on(shapes, add(center, scale(radial, radius)))
    });
    follows.then_some(EdgeCurve::Arc {
        center,
        axis,
        start,
        radius,
        sweep,
    })
}

/// The axis of the circle through three points.
fn axis_of(first: V3, second: V3, third: V3) -> Option<(V3, V3)> {
    let (one, two) = (sub(second, first), sub(third, first));
    let normal = cross(one, two);
    let square = dot(normal, normal);
    if square < 1.0e-18 {
        return None;
    }
    let toward = add(
        scale(cross(two, normal), dot(one, one)),
        scale(cross(normal, one), dot(two, two)),
    );
    Some((add(first, scale(toward, 0.5 / square)), unit(normal)?))
}

/// The point near `point` that lies on both surfaces.
fn onto(shapes: [&Shape; 2], mut point: V3) -> Option<V3> {
    for _ in 0..INTERSECTION_STEPS {
        let [a, b] = shapes;
        let (da, db) = (a.distance(point), b.distance(point));
        if da.abs().max(db.abs()) < ON_CURVE_MM {
            return Some(point);
        }
        let (na, nb) = (a.normal(point)?, b.normal(point)?);
        let mixed = dot(na, nb);
        let share = 1.0 - mixed * mixed;
        if share < MIN_CROSSING {
            return None;
        }
        let x = (da - mixed * db) / share;
        let y = (db - mixed * da) / share;
        point = sub(point, add(scale(na, x), scale(nb, y)));
    }
    on(shapes, point).then_some(point)
}

fn tangent(shapes: [&Shape; 2], point: V3, along: V3) -> Option<V3> {
    let direction = unit(cross(shapes[0].normal(point)?, shapes[1].normal(point)?))?;
    Some(if dot(direction, along) < 0.0 {
        scale(direction, -1.0)
    } else {
        direction
    })
}

const INTERSECTION_STEPS: usize = 20;
/// Least squared sine of the angle between two surfaces at an edge.
const MIN_CROSSING: f64 = 1.0e-3;

/// The intersection curve of the two surfaces along `chain`.
fn spline(chain: &[V3], shapes: [&Shape; 2]) -> Option<EdgeCurve> {
    'finer: for pieces in [1_u32, 2, 4, 8, 16] {
        let mut points = vec![*chain.first()?];
        for pair in chain.windows(2) {
            for piece in 1..=pieces {
                let t = f64::from(piece) / f64::from(pieces);
                let chord = add(pair[0], scale(sub(pair[1], pair[0]), t));
                let point = onto(shapes, chord)?;
                if distance(point, chord)
                    > RISE_SHARE * distance(pair[0], pair[1]) + FIT_TOLERANCE_MM
                {
                    return None;
                }
                points.push(point);
            }
        }
        *points.last_mut()? = *chain.last()?;
        let mut poles = vec![points[0]];
        let mut knots = vec![0.0; 4];
        let mut at = 0.0;
        for (index, pair) in points.windows(2).enumerate() {
            let chord = sub(pair[1], pair[0]);
            let length = norm(chord);
            if length < ON_CURVE_MM {
                return None;
            }
            let (from, to) = (
                tangent(shapes, pair[0], chord)?,
                tangent(shapes, pair[1], chord)?,
            );
            let one = add(pair[0], scale(from, length / 3.0));
            let two = sub(pair[1], scale(to, length / 3.0));
            for t in [0.25_f64, 0.5, 0.75] {
                let p = cubic([pair[0], one, two, pair[1]], t);
                if !on(shapes, p) {
                    continue 'finer;
                }
            }
            poles.extend([one, two]);
            at += length;
            let copies = if index.saturating_add(2) == points.len() {
                4
            } else {
                2
            };
            knots.extend(std::iter::repeat_n(at, copies));
        }
        poles.push(*points.last()?);
        return Some(EdgeCurve::Spline { knots, poles });
    }
    None
}

/// A curve near both `shapes` through the vertices of an edge, with its
/// greatest distance from them, where no curve lies on both.
pub(super) fn near(chain: &[V3], shapes: [&Shape; 2]) -> Option<(EdgeCurve, f64)> {
    if !chain.iter().all(|&p| on(shapes, p)) {
        return None;
    }
    let off = |point: V3| {
        shapes
            .iter()
            .map(|shape| shape.distance(point).abs())
            .fold(0.0, f64::max)
    };
    let mut farthest = 0.0_f64;
    if let &[from, to] = chain {
        for step in 1..8 {
            let t = f64::from(step) / 8.0;
            farthest = farthest.max(off(add(from, scale(sub(to, from), t))));
        }
        return (farthest <= EDGE_TOLERANCE_MM).then_some((EdgeCurve::Line, farthest));
    }
    let count = chain.len();
    let toward = |at: usize| {
        let before = chain[at.saturating_sub(1)];
        let after = chain[at.saturating_add(1).min(count.saturating_sub(1))];
        unit(sub(after, before))
    };
    let mut poles = vec![*chain.first()?];
    let mut knots = vec![0.0; 4];
    let mut at = 0.0;
    for (index, pair) in chain.windows(2).enumerate() {
        let length = distance(pair[0], pair[1]);
        if length < ON_CURVE_MM {
            return None;
        }
        let one = add(pair[0], scale(toward(index)?, length / 3.0));
        let two = sub(
            pair[1],
            scale(toward(index.saturating_add(1))?, length / 3.0),
        );
        for t in [0.2, 0.4, 0.5, 0.6, 0.8] {
            farthest = farthest.max(off(cubic([pair[0], one, two, pair[1]], t)));
        }
        poles.extend([one, two]);
        at += length;
        let copies = if index.saturating_add(2) == count {
            4
        } else {
            2
        };
        knots.extend(std::iter::repeat_n(at, copies));
    }
    poles.push(*chain.last()?);
    (farthest <= EDGE_TOLERANCE_MM).then_some((EdgeCurve::Spline { knots, poles }, farthest))
}

pub(super) fn cubic(poles: [V3; 4], t: f64) -> V3 {
    let s = 1.0 - t;
    let weights = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
    poles
        .into_iter()
        .zip(weights)
        .map(|(pole, weight)| scale(pole, weight))
        .fold([0.0; 3], add)
}

/// The curve on both `shapes` along the vertices of an edge.
pub(super) fn fit(chain: &[V3], shapes: [&Shape; 2]) -> Option<EdgeCurve> {
    if !chain.iter().all(|&p| on(shapes, p)) {
        return None;
    }
    if let Some(found) = line(chain, shapes) {
        return Some(found);
    }
    let mut axes: Vec<(V3, V3)> = Vec::new();
    for (shape, other) in [(shapes[0], shapes[1]), (shapes[1], shapes[0])] {
        axes.extend(shape.axis());
        if let Shape::Sphere { center, .. } = *shape {
            match *other {
                Shape::Plane { normal, .. } => axes.push((center, normal)),
                _ => axes.extend(other.axis().map(|(_, axis)| (center, axis))),
            }
        }
        if let Shape::Torus {
            center,
            axis,
            major,
            ..
        } = *shape
        {
            let first = chain.first().and_then(|&p| unit(about(p, center, axis).1));
            axes.extend(first.map(|r| (add(center, scale(r, major)), cross(axis, r))));
        }
    }
    let middle = chain.get(chain.len() / 2);
    if let (Some(&a), Some(&b), Some(&c)) = (chain.first(), middle, chain.last()) {
        if chain.len() > 2 && distance(a, c) > FIT_TOLERANCE_MM {
            axes.extend(axis_of(a, b, c));
        }
    }
    axes.into_iter()
        .find_map(|(origin, axis)| arc(chain, origin, axis, shapes))
        .or_else(|| spline(chain, shapes))
}

#[cfg(test)]
mod tests;
