// SPDX-License-Identifier: Apache-2.0
//! The linear step that brings a point to two surface conditions and a plane.

use super::spine_rolling_ball::unit;
use crate::math::{Point3, Vector3};

/// The unit gradients of two distances at one point: the normals of two
/// surfaces there, or the directions from two contacts to the centre of a ball.
#[derive(Debug, Clone, Copy)]
pub struct NormalPair {
    normals: [Vector3; 2],
    cross: Vector3,
}

impl NormalPair {
    /// The pair of two unit vectors.
    #[inline]
    #[must_use]
    pub fn new(normals: [Vector3; 2]) -> Self {
        Self {
            normals,
            cross: normals[0].cross(normals[1]),
        }
    }

    /// The directions from both `contacts` to `center`, and the two distances.
    /// `None` when `center` lies on a contact or a distance is not finite.
    #[must_use]
    pub fn from_contacts(center: Point3, contacts: [Point3; 2]) -> Option<(Self, [f64; 2])> {
        let arms = contacts.map(|contact| center.vector_from(contact));
        Some((
            Self::new([unit(arms[0])?, unit(arms[1])?]),
            arms.map(|arm| arm.norm()),
        ))
    }

    /// Both unit vectors.
    #[inline]
    #[must_use]
    pub fn normals(&self) -> [Vector3; 2] {
        self.normals
    }

    /// The cross product of the first vector with the second. Its length is the
    /// sine of the angle between them.
    #[inline]
    #[must_use]
    pub fn cross(&self) -> Vector3 {
        self.cross
    }

    /// The unit direction across both vectors, or `None` where they are parallel.
    #[inline]
    #[must_use]
    pub fn tangent(&self) -> Option<Vector3> {
        unit(self.cross)
    }

    /// The step, as a sum of scaled directions, that changes the first distance,
    /// the second distance and a third condition with the gradient `gradient` by
    /// `changes`, to first order. `None` where the determinant of the three
    /// gradients is below `least_determinant` or not finite.
    #[inline]
    #[must_use]
    pub fn step(
        &self,
        gradient: Vector3,
        changes: [f64; 3],
        least_determinant: f64,
    ) -> Option<[(f64, Vector3); 3]> {
        let [first, second] = self.normals;
        let along_first = second.cross(gradient);
        let determinant = first.dot(along_first);
        (determinant.is_finite() && determinant.abs() >= least_determinant).then(|| {
            [
                (changes[0] / determinant, along_first),
                (changes[1] / determinant, gradient.cross(first)),
                (changes[2] / determinant, self.cross),
            ]
        })
    }

    /// The shortest step that changes the two distances by `changes`, to first
    /// order. `None` where the squared sine of the angle between the vectors is
    /// below `least_squared_sine`.
    #[must_use]
    pub fn least_step(&self, changes: [f64; 2], least_squared_sine: f64) -> Option<Vector3> {
        let [first, second] = changes;
        let [along_first, along_second, _] =
            self.step(self.cross, [first, second, 0.0], least_squared_sine)?;
        Some(along_first.1.scale(along_first.0) + along_second.1.scale(along_second.0))
    }
}

/// Result of [`alternate_projection`]: converged point, final feet on both
/// surfaces, and the caller data returned at those feet.
pub type AlternateProjection<D> = (Point3, [Point3; 2], [D; 2]);

/// Moves `start` onto two surfaces by alternating foot projection with secant
/// extrapolation along the sequence of projected points.
///
/// `foot(side, point)` returns the closest point on surface `side` paired with
/// caller data `D` (such as a unit normal). Stops when successive projections
/// are within `tolerance(second)` or after `iterations` steps. When `reach` is
/// `Some(max)`, rejects points farther than `max` from `start`.
///
/// # Errors
///
/// Returns the first error produced by `foot`.
pub fn alternate_projection<D: Copy, E>(
    start: Point3,
    iterations: usize,
    reach: Option<f64>,
    tolerance: impl Fn(Point3) -> f64,
    mut foot: impl FnMut(usize, Point3) -> Result<Option<(Point3, D)>, E>,
) -> Result<Option<AlternateProjection<D>>, E> {
    let mut current = start;
    let mut previous: Option<(Point3, f64)> = None;
    for _ in 0..iterations {
        let Some((first, d0)) = foot(0, current)? else {
            return Ok(None);
        };
        let Some((second, d1)) = foot(1, first)? else {
            return Ok(None);
        };
        let gap = first.distance(second);
        if gap <= tolerance(second) {
            return Ok(reach
                .is_none_or(|max| second.distance(start) <= max)
                .then_some((second, [first, second], [d0, d1])));
        }
        if reach.is_some_and(|max| second.distance(start) > max) {
            return Ok(None);
        }
        current = previous
            .filter(|(_, wider)| gap < *wider)
            .map(|(before, wider)| {
                second.translated(second.vector_from(before), gap / (wider - gap))
            })
            .filter(|next| {
                next.x.is_finite()
                    && next.y.is_finite()
                    && next.z.is_finite()
                    && reach.is_none_or(|max| next.distance(start) <= max)
            })
            .unwrap_or(second);
        previous = Some((second, gap));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::NormalPair;
    use crate::math::{Point3, Vector3};

    #[test]
    fn a_step_changes_each_condition_by_its_own_amount() {
        let center = Point3::new(1.0, 2.0, 3.0);
        let contacts = [Point3::new(1.0, 0.0, 3.0), Point3::new(-1.0, 1.0, 2.0)];
        let (pair, distances) =
            NormalPair::from_contacts(center, contacts).expect("a centre off both contacts");
        assert_eq!(distances, [2.0, 6.0_f64.sqrt()]);

        let gradient = Vector3::new(0.25, -0.5, 1.5);
        let changes = [0.5, -2.0, 0.125];
        let step = pair
            .step(gradient, changes, 1.0e-12)
            .expect("independent gradients")
            .iter()
            .fold(Vector3::new(0.0, 0.0, 0.0), |sum, (scale, direction)| {
                sum + direction.scale(*scale)
            });
        let [first, second] = pair.normals();
        for (gradient, change) in [first, second, gradient].into_iter().zip(changes) {
            assert!((gradient.dot(step) - change).abs() <= 1.0e-15);
        }
    }

    #[test]
    fn the_least_step_changes_both_distances_and_does_not_slide_along_the_tangent() {
        let normals = [Vector3::new(0.0, 0.6, 0.8), Vector3::new(1.0, 0.0, 0.0)];
        let pair = NormalPair::new(normals);
        let step = pair.least_step([0.5, -2.0], 1.0).expect("a right angle");
        assert!((normals[0].dot(step) - 0.5).abs() <= 1.0e-15);
        assert!((normals[1].dot(step) + 2.0).abs() <= 1.0e-15);
        assert!(pair.cross().dot(step).abs() <= 1.0e-15);
        assert!(pair.least_step([0.5, -2.0], 1.1).is_none());
    }

    #[test]
    fn parallel_normals_have_no_tangent_and_no_step() {
        let up = Vector3::new(0.0, 0.0, 1.0);
        let pair = NormalPair::new([up, up.scale(-1.0)]);
        assert!(pair.tangent().is_none());
        assert!(pair
            .step(Vector3::new(1.0, 0.0, 0.0), [1.0; 3], f64::MIN_POSITIVE)
            .is_none());
        let contact = Point3::new(1.0, 2.0, 3.0);
        assert!(NormalPair::from_contacts(contact, [contact; 2]).is_none());
        assert!(pair.least_step([1.0; 2], f64::MIN_POSITIVE).is_none());
    }
}
