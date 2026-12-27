// SPDX-License-Identifier: Apache-2.0
//! Surfaces that a face can have, and their fit to points.

use cadmpeg_ir::math::array::{add, cross, distance, dot, norm, scale, sub};

use super::geom::V3;

/// The carrier of a face. The natural normal points away from the axis or the
/// center.
#[derive(Debug, Clone, Copy)]
pub(super) enum Shape {
    Plane {
        origin: V3,
        normal: V3,
    },
    Cylinder {
        origin: V3,
        axis: V3,
        radius: f64,
    },
    /// `half_angle` is between the axis and the rulings, which run from the
    /// apex along the axis.
    Cone {
        apex: V3,
        axis: V3,
        half_angle: f64,
    },
    Sphere {
        center: V3,
        radius: f64,
    },
    Torus {
        center: V3,
        axis: V3,
        major: f64,
        minor: f64,
    },
}

pub(super) fn unit(v: V3) -> Option<V3> {
    let length = norm(v);
    (length > LEAST_LENGTH && length.is_finite()).then(|| scale(v, 1.0 / length))
}

/// A unit vector perpendicular to `axis`.
pub(crate) fn perpendicular(axis: V3) -> V3 {
    let least = if axis[0].abs() <= axis[1].abs() && axis[0].abs() <= axis[2].abs() {
        [1.0, 0.0, 0.0]
    } else if axis[1].abs() <= axis[2].abs() {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    unit(sub(least, scale(axis, dot(least, axis)))).unwrap_or(least)
}

/// The height of `point` along an axis, and its offset from the axis.
pub(super) fn about(point: V3, origin: V3, axis: V3) -> (f64, V3) {
    let from = sub(point, origin);
    let height = dot(from, axis);
    (height, sub(from, scale(axis, height)))
}

impl Shape {
    /// The signed distance of `point`, positive on the side of the normal.
    pub(super) fn distance(&self, point: V3) -> f64 {
        match *self {
            Self::Plane { origin, normal } => dot(sub(point, origin), normal),
            Self::Cylinder {
                origin,
                axis,
                radius,
            } => norm(about(point, origin, axis).1) - radius,
            Self::Cone {
                apex,
                axis,
                half_angle,
            } => {
                let (height, offset) = about(point, apex, axis);
                let (sin, cos) = half_angle.sin_cos();
                norm(offset) * cos - height * sin
            }
            Self::Sphere { center, radius } => distance(point, center) - radius,
            Self::Torus {
                center,
                axis,
                major,
                minor,
            } => {
                let (height, offset) = about(point, center, axis);
                (norm(offset) - major).hypot(height) - minor
            }
        }
    }

    /// The natural normal at the foot of `point`.
    pub(super) fn normal(&self, point: V3) -> Option<V3> {
        match *self {
            Self::Plane { normal, .. } => Some(normal),
            Self::Cylinder { origin, axis, .. } => unit(about(point, origin, axis).1),
            Self::Cone {
                apex,
                axis,
                half_angle,
            } => {
                let radial = unit(about(point, apex, axis).1)?;
                let (sin, cos) = half_angle.sin_cos();
                Some(sub(scale(radial, cos), scale(axis, sin)))
            }
            Self::Sphere { center, .. } => unit(sub(point, center)),
            Self::Torus {
                center,
                axis,
                major,
                ..
            } => {
                let (height, offset) = about(point, center, axis);
                let radial = unit(offset)?;
                unit(add(
                    scale(radial, norm(offset) - major),
                    scale(axis, height),
                ))
            }
        }
    }

    /// A point on the axis of revolution, and its direction.
    pub(super) const fn axis(&self) -> Option<(V3, V3)> {
        match *self {
            Self::Plane { .. } | Self::Sphere { .. } => None,
            Self::Cylinder { origin, axis, .. } => Some((origin, axis)),
            Self::Cone { apex, axis, .. } => Some((apex, axis)),
            Self::Torus { center, axis, .. } => Some((center, axis)),
        }
    }

    pub(super) fn worst(&self, points: &[V3]) -> f64 {
        points
            .iter()
            .map(|&point| self.distance(point).abs())
            .fold(0.0, f64::max)
    }

    fn parameters(&self) -> Vec<f64> {
        match *self {
            Self::Plane { origin, normal } => [origin, normal].concat(),
            Self::Cylinder {
                origin,
                axis,
                radius,
            } => [&origin[..], &axis, &[radius]].concat(),
            Self::Cone {
                apex,
                axis,
                half_angle,
            } => [&apex[..], &axis, &[half_angle]].concat(),
            Self::Sphere { center, radius } => [&center[..], &[radius]].concat(),
            Self::Torus {
                center,
                axis,
                major,
                minor,
            } => [&center[..], &axis, &[major, minor]].concat(),
        }
    }

    /// The shape of this kind with other parameters.
    fn with(&self, p: &[f64]) -> Option<Self> {
        let at = |first: usize| -> Option<V3> { p.get(first..first + 3)?.try_into().ok() };
        let positive = |index: usize| p.get(index).copied().filter(|v| *v > 0.0);
        Some(match self {
            Self::Plane { .. } => Self::Plane {
                origin: at(0)?,
                normal: unit(at(3)?)?,
            },
            Self::Cylinder { .. } => Self::Cylinder {
                origin: at(0)?,
                axis: unit(at(3)?)?,
                radius: positive(6)?,
            },
            Self::Cone { .. } => Self::Cone {
                apex: at(0)?,
                axis: unit(at(3)?)?,
                half_angle: positive(6).filter(|v| *v < std::f64::consts::FRAC_PI_2)?,
            },
            Self::Sphere { .. } => Self::Sphere {
                center: at(0)?,
                radius: positive(3)?,
            },
            Self::Torus { .. } => Self::Torus {
                center: at(0)?,
                axis: unit(at(3)?)?,
                major: positive(6)?,
                minor: positive(7)?,
            },
        })
    }

    /// The signed distance of `point`, and its slope for each value of
    /// [`Self::parameters`].
    fn slopes(&self, point: V3) -> (f64, [f64; MOST_VALUES]) {
        let mut slopes = [0.0; MOST_VALUES];
        let distance = self.distance(point);
        let (first, second, rest) = match *self {
            Self::Plane { origin, normal } => {
                let along = sub(sub(point, origin), scale(normal, distance));
                (scale(normal, -1.0), along, [0.0; 2])
            }
            Self::Cylinder { origin, axis, .. } => {
                let (height, offset) = about(point, origin, axis);
                let radial = unit(offset).unwrap_or_default();
                (scale(radial, -1.0), scale(radial, -height), [-1.0, 0.0])
            }
            Self::Cone {
                apex,
                axis,
                half_angle,
            } => {
                let (height, offset) = about(point, apex, axis);
                let radial = unit(offset).unwrap_or_default();
                let (sin, cos) = half_angle.sin_cos();
                (
                    sub(scale(axis, sin), scale(radial, cos)),
                    scale(add(scale(radial, height * cos), scale(offset, sin)), -1.0),
                    [-norm(offset) * sin - height * cos, 0.0],
                )
            }
            Self::Sphere { center, .. } => {
                let outward = unit(sub(point, center)).unwrap_or_default();
                (scale(outward, -1.0), [-1.0, 0.0, 0.0], [0.0; 2])
            }
            Self::Torus {
                center,
                axis,
                major,
                minor,
            } => {
                let (height, offset) = about(point, center, axis);
                let radial = unit(offset).unwrap_or_default();
                let from_ring = distance + minor;
                if from_ring <= 0.0 {
                    return (distance, slopes);
                }
                let (out, up) = ((norm(offset) - major) / from_ring, height / from_ring);
                (
                    scale(add(scale(radial, out), scale(axis, up)), -1.0),
                    sub(scale(offset, up), scale(radial, out * height)),
                    [-out, -1.0],
                )
            }
        };
        slopes[..3].copy_from_slice(&first);
        slopes[3..6].copy_from_slice(&second);
        slopes[6..].copy_from_slice(&rest);
        (distance, slopes)
    }

    /// The shape of this kind nearest to `points`, from this one as the first
    /// guess (Levenberg-Marquardt on the distances).
    pub(super) fn refined(self, points: &[V3]) -> Self {
        let cost =
            |shape: &Self| -> f64 { points.iter().map(|&p| shape.distance(p).powi(2)).sum() };
        let mut best = self;
        let mut best_cost = cost(&best);
        let mut damping = 1.0e-4;
        let hopeless: f64 = points.iter().map(|_| HOPELESS_MM * HOPELESS_MM).sum();
        let converged: f64 = points.iter().map(|_| 1.0e-18).sum();
        for step in 0..REFINE_STEPS {
            let p = best.parameters();
            let count = p.len();
            let mut normal = [[0.0; MOST_VALUES + 1]; MOST_VALUES];
            for &point in points {
                let (distance, slopes) = best.slopes(point);
                for (row, slope) in normal.iter_mut().zip(slopes).take(count) {
                    for (sum, other) in row.iter_mut().zip(slopes).take(count) {
                        *sum += slope * other;
                    }
                    row[count] -= slope * distance;
                }
            }
            let before = best_cost;
            let mut improved = false;
            for _ in 0..REFINE_TRIES {
                let mut damped = normal;
                for (index, row) in damped.iter_mut().enumerate().take(count) {
                    row[index] += damping * (row[index].abs() + LEAST_DAMPING);
                }
                let next = solve(&mut damped[..count]).and_then(|delta| {
                    let moved: Vec<f64> = p.iter().zip(&delta).map(|(a, b)| a + b).collect();
                    best.with(&moved)
                });
                if let Some(next) = next {
                    let next_cost = cost(&next);
                    if next_cost < best_cost {
                        improved = next_cost < best_cost * (1.0 - 1.0e-3) && next_cost > converged;
                        best = next;
                        best_cost = next_cost;
                        damping *= 0.1;
                        break;
                    }
                }
                damping *= 10.0;
            }
            // Near a shape that fits, each step gains much.
            let slow = step >= SURE_STEPS && best_cost > hopeless && best_cost > before / 4.0;
            if !improved || slow {
                break;
            }
        }
        best
    }

    /// This shape with an axis along a coordinate axis and with round
    /// numbers, where the points then stay within `allowed`.
    pub(super) fn rounded(self, points: &[V3], allowed: f64) -> Self {
        let allowed = allowed.max(1.5 * self.worst(points));
        let keeps = |shape: &Self| shape.worst(points) <= allowed;
        let mut best = self;
        if let Some((origin, axis)) = best.axis() {
            let along = (0..3).find(|&k| axis[k].abs() > AXIS_SNAP_COS);
            if let Some(k) = along {
                let mut snapped = [0.0; 3];
                snapped[k] = axis[k].signum();
                if let Some(shape) = revolved(origin, snapped, points, allowed) {
                    if std::mem::discriminant(&shape) == std::mem::discriminant(&best)
                        && keeps(&shape)
                    {
                        best = shape;
                    }
                }
            }
        }
        for digits in [1.0e2, 1.0e3, 1.0e4] {
            let mut p = best.parameters();
            let angle = matches!(best, Self::Cone { .. }).then_some(6);
            let axis = best.axis().map_or(3..3, |_| 3..6);
            for (index, value) in p.iter_mut().enumerate() {
                if Some(index) == angle {
                    *value = (value.to_degrees() * digits).round() / digits;
                    *value = value.to_radians();
                } else if !axis.contains(&index) {
                    *value = (*value * digits).round() / digits;
                }
            }
            if let Some(shape) = best.with(&p).filter(keeps) {
                return shape;
            }
        }
        best
    }
}

/// The count of values of a torus, which has most.
const MOST_VALUES: usize = 8;
/// A shorter vector has no direction.
const LEAST_LENGTH: f64 = 1.0e-12;
/// Keeps a value without influence in the damped system.
const LEAST_DAMPING: f64 = 1.0e-9;
/// Points this far from a shape after the first steps do not fit it.
const HOPELESS_MM: f64 = 0.02;
const SURE_STEPS: usize = 2;
const REFINE_STEPS: usize = 12;
const REFINE_TRIES: usize = 8;
const AXIS_SNAP_COS: f64 = 0.999_999_5;

/// The solution of a linear system with its right side in the last column.
fn solve<R: AsRef<[f64]> + AsMut<[f64]> + Clone>(rows: &mut [R]) -> Option<Vec<f64>> {
    let count = rows.len();
    let at = |row: &R, column: usize| row.as_ref()[column];
    for column in 0..count {
        let pivot = (column..count).max_by(|&a, &b| {
            at(&rows[a], column)
                .abs()
                .total_cmp(&at(&rows[b], column).abs())
        })?;
        if at(&rows[pivot], column).abs() < 1.0e-14 {
            return None;
        }
        rows.swap(column, pivot);
        let lead = rows[column].clone();
        for (index, row) in rows.iter_mut().enumerate() {
            if index != column {
                let factor = at(row, column) / at(&lead, column);
                for (value, from) in row.as_mut().iter_mut().zip(lead.as_ref()) {
                    *value -= factor * from;
                }
            }
        }
    }
    let found: Vec<f64> = (0..count)
        .map(|k| at(&rows[k], count) / at(&rows[k], k))
        .collect();
    found.iter().all(|v| v.is_finite()).then_some(found)
}

/// The center and radius of the circle nearest to points of a plane.
fn circle(points: &[[f64; 2]]) -> Option<([f64; 2], f64)> {
    let count = f64::from(u32::try_from(points.len()).ok()?);
    let mean = [0, 1].map(|k| points.iter().map(|p| p[k]).sum::<f64>() / count);
    let mut rows = vec![vec![0.0; 4]; 3];
    for p in points {
        let (x, y) = (p[0] - mean[0], p[1] - mean[1]);
        let basis = [x, y, 1.0];
        let right = x * x + y * y;
        for (row, a) in rows.iter_mut().zip(basis) {
            for (value, b) in row.iter_mut().zip([x, y, 1.0, right]) {
                *value += a * b;
            }
        }
    }
    let found = solve(&mut rows)?;
    let center = [found[0] / 2.0, found[1] / 2.0];
    let square = found[2] + center[0].powi(2) + center[1].powi(2);
    (square > 0.0).then(|| ([center[0] + mean[0], center[1] + mean[1]], square.sqrt()))
}

/// The cylinder along `axis` nearest to `points`.
pub(super) fn cylinder(axis: V3, points: &[V3]) -> Option<Shape> {
    let first = *points.first()?;
    let x = perpendicular(axis);
    let y = cross(axis, x);
    let flat: Vec<[f64; 2]> = points
        .iter()
        .map(|&p| {
            let from = sub(p, first);
            [dot(from, x), dot(from, y)]
        })
        .collect();
    let (center, radius) = circle(&flat)?;
    let low = points
        .iter()
        .map(|&p| dot(sub(p, first), axis))
        .fold(f64::INFINITY, f64::min);
    Some(Shape::Cylinder {
        origin: add(
            add(first, scale(axis, low)),
            add(scale(x, center[0]), scale(y, center[1])),
        ),
        axis,
        radius,
    })
}

/// The sphere nearest to `points`.
pub(super) fn sphere(points: &[V3]) -> Option<Shape> {
    let first = *points.first()?;
    let mut rows = vec![vec![0.0; 5]; 4];
    for &p in points {
        let q = sub(p, first);
        for (row, a) in rows.iter_mut().zip([q[0], q[1], q[2], 1.0]) {
            for (value, b) in row.iter_mut().zip([q[0], q[1], q[2], 1.0, dot(q, q)]) {
                *value += a * b;
            }
        }
    }
    let found = solve(&mut rows)?;
    let center = [found[0] / 2.0, found[1] / 2.0, found[2] / 2.0];
    let square = found[3] + dot(center, center);
    (square > 0.0).then(|| Shape::Sphere {
        center: add(center, first),
        radius: square.sqrt(),
    })
}

/// The cone whose tangent or chord planes are the three `planes`, each a
/// point and a normal.
pub(super) fn cone(planes: [(V3, V3); 3], points: &[V3]) -> Option<Shape> {
    let [a, b, c] = planes.map(|(_, normal)| normal);
    let mut axis = unit(cross(sub(a, b), sub(b, c)))?;
    let mut rows: Vec<Vec<f64>> = planes
        .iter()
        .map(|(origin, n)| vec![n[0], n[1], n[2], dot(*n, *origin)])
        .collect();
    let apex: V3 = solve(&mut rows)?.try_into().ok()?;
    let count = f64::from(u32::try_from(points.len()).ok()?);
    let heights: f64 = points.iter().map(|&p| dot(sub(p, apex), axis)).sum();
    if heights < 0.0 {
        axis = scale(axis, -1.0);
    }
    let half_angle = points
        .iter()
        .map(|&p| {
            let (height, offset) = about(p, apex, axis);
            norm(offset).atan2(height)
        })
        .sum::<f64>()
        / count;
    (half_angle > MIN_HALF_ANGLE && half_angle < std::f64::consts::FRAC_PI_2 - MIN_HALF_ANGLE)
        .then_some(Shape::Cone {
            apex,
            axis,
            half_angle,
        })
}

const MIN_HALF_ANGLE: f64 = 1.0e-3;

/// The surface of revolution about a known axis on which `points` lie within
/// `allowed`: a cylinder, cone, sphere or torus.
fn three_points(section: &[[f64; 2]], allowed: f64) -> bool {
    let mut distinct: Vec<[f64; 2]> = Vec::new();
    for p in section {
        if !distinct
            .iter()
            .any(|q| (p[0] - q[0]).hypot(p[1] - q[1]) <= 2.0 * allowed)
        {
            distinct.push(*p);
        }
        if distinct.len() > 3 {
            return false;
        }
    }
    true
}

pub(super) fn revolved(origin: V3, axis: V3, points: &[V3], allowed: f64) -> Option<Shape> {
    let section: Vec<[f64; 2]> = points
        .iter()
        .map(|&p| {
            let (height, offset) = about(p, origin, axis);
            [norm(offset), height]
        })
        .collect();
    let span = |k: usize| {
        section
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), p| {
                (low.min(p[k]), high.max(p[k]))
            })
    };
    let (near, far) = span(0);
    let (low, high) = span(1);
    if far - near <= 2.0 * allowed {
        return Some(Shape::Cylinder {
            origin: add(origin, scale(axis, low)),
            axis,
            radius: f64::midpoint(near, far),
        });
    }
    if high - low <= 2.0 * allowed {
        return None;
    }
    let ends = |k: usize| {
        let by = |a: &&[f64; 2], b: &&[f64; 2]| a[k].total_cmp(&b[k]);
        Some((*section.iter().min_by(by)?, *section.iter().max_by(by)?))
    };
    let (from, to) = if high - low > far - near {
        ends(1)?
    } else {
        ends(0)?
    };
    let slope = (to[0] - from[0]) / (to[1] - from[1]);
    if slope.is_finite() && slope.abs() > MIN_HALF_ANGLE {
        let axis = if slope > 0.0 { axis } else { scale(axis, -1.0) };
        let start = if slope > 0.0 { 1.0 } else { -1.0 };
        let shape = Shape::Cone {
            apex: add(origin, scale(axis, start * (from[1] - from[0] / slope))),
            axis,
            half_angle: slope.abs().atan(),
        };
        if shape.worst(points) <= allowed {
            return Some(shape);
        }
    }
    let (center, radius) = circle(&section)?;
    let at = add(origin, scale(axis, center[1]));
    let shape = if center[0].abs() <= allowed {
        Shape::Sphere { center: at, radius }
    } else if center[0] > radius && !three_points(&section, allowed) {
        Shape::Torus {
            center: at,
            axis,
            major: center[0],
            minor: radius,
        }
    } else {
        return None;
    };
    (shape.worst(points) <= allowed).then_some(shape)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slopes_are_the_change_of_the_distance() {
        let axis = unit([0.3, -0.5, 0.8]).unwrap();
        let shapes = [
            Shape::Plane {
                origin: [1.0, 2.0, 3.0],
                normal: axis,
            },
            Shape::Cylinder {
                origin: [1.0, 2.0, 3.0],
                axis,
                radius: 4.0,
            },
            Shape::Cone {
                apex: [1.0, 2.0, 3.0],
                axis,
                half_angle: 0.4,
            },
            Shape::Sphere {
                center: [1.0, 2.0, 3.0],
                radius: 4.0,
            },
            Shape::Torus {
                center: [1.0, 2.0, 3.0],
                axis,
                major: 5.0,
                minor: 1.5,
            },
        ];
        for shape in shapes {
            let p = shape.parameters();
            for point in [[6.0, 1.0, 2.0], [-3.0, 5.0, 7.5], [2.0, -4.0, -1.0]] {
                let (distance, slopes) = shape.slopes(point);
                assert!((distance - shape.distance(point)).abs() < 1.0e-12);
                for index in 0..p.len() {
                    let moved = |step: f64| {
                        let mut p = p.clone();
                        p[index] += step;
                        shape.with(&p).unwrap().distance(point)
                    };
                    let measured = (moved(1.0e-6) - moved(-1.0e-6)) / 2.0e-6;
                    assert!(
                        (measured - slopes[index]).abs() < 1.0e-6,
                        "{shape:?} value {index}: {measured} and {}",
                        slopes[index]
                    );
                }
            }
        }
    }
}
