// SPDX-License-Identifier: Apache-2.0
//! Exact NURBS surfaces of a profile curve that turns about an axis or moves
//! along a straight path or another curve, and those between two curves.
//!
//! The profile keeps its parameter, and that parameter is `u`. A caller whose
//! chart states the profile second transposes the surface.

use super::arc::{ArcPole, RationalArc};
use super::{
    admit_weight, NurbsCurve, NurbsError, NurbsPoleGrid, NurbsPoles3, NurbsSurface,
    NurbsSurfaceAxis, WeightedPole3,
};
use crate::math::{Point3, Vector3};
use crate::scalar::NonZeroReal;
use crate::scalar::{FinitePoint3, UnitVector3};

const AXIS_POLE_DISTANCE_SQUARED: f64 = 1.0e-24;

impl NurbsCurve {
    /// The distances along `direction` over which this curve sweeps past each
    /// of `points`, wherever on the curve the point lies. `None` for no points,
    /// and for weights of both signs, whose curve can leave the hull of its
    /// poles.
    #[must_use]
    pub fn sweep_window(&self, direction: UnitVector3, points: &[Point3]) -> Option<[f64; 2]> {
        let origin = Point3::new(0.0, 0.0, 0.0);
        let height = |point: Point3| point.vector_from(origin).dot(*direction.as_raw());
        let hull = |heights: &mut dyn Iterator<Item = f64>| {
            heights
                .map(|height| [height; 2])
                .reduce(|[low, high], [height, _]| [low.min(height), high.max(height)])
        };
        let poles = match self.pole_rows() {
            NurbsPoles3::Polynomial { points } => {
                hull(&mut points.iter().map(|pole| height(pole.get())))
            }
            NurbsPoles3::Rational { points } => {
                let one_sign = points
                    .windows(2)
                    .all(|pair| (pair[0].weight.get() < 0.0) == (pair[1].weight.get() < 0.0));
                hull(&mut points.iter().map(|pole| height(pole.point.get()))).filter(|_| one_sign)
            }
        }?;
        let points = hull(&mut points.iter().map(|point| height(*point)))?;
        Some([points[0] - poles[1], points[1] - poles[0]])
    }
}

impl NurbsSurface {
    /// The surface that `profile` sweeps about the line through `origin`
    /// along `axis`. `u` is the profile parameter, and `v` is the spline
    /// parameter of `turn`: a parameter-space curve that states the angle
    /// goes through an [`ArcChart`](crate::eval::arc_chart::ArcChart).
    ///
    /// The surface keeps the periodic flag of the profile, and `turn_periodic`
    /// states the flag of `v`. A pole on the axis stays one point for the whole
    /// turn.
    ///
    /// # Errors
    ///
    /// Refuses a pole that is not finite and a product of weights that
    /// underflows.
    pub fn revolved(
        profile: &NurbsCurve,
        origin: Point3,
        axis: UnitVector3,
        turn: RationalArc,
        turn_periodic: bool,
    ) -> Result<Self, NurbsError> {
        let axis = *axis.as_raw();
        let arc: Vec<ArcPole> = turn.poles().collect();
        let row = |pole: FinitePoint3, weight: NonZeroReal| {
            let pole = pole.get();
            let center = origin.translated(axis, pole.vector_from(origin).dot(axis));
            let radial = pole.vector_from(center);
            let radial = if radial.dot(radial) <= AXIS_POLE_DISTANCE_SQUARED {
                Vector3::new(0.0, 0.0, 0.0)
            } else {
                radial
            };
            let center = [center.x, center.y, center.z];
            let [x, y] = [radial, axis.cross(radial)].map(<[f64; 3]>::from);
            arc.iter()
                .enumerate()
                .map(|(index, turned)| {
                    Ok(WeightedPole3 {
                        point: Point3::from(turned.on(center, x, y)),
                        weight: admit_weight("poles", index, weight.get() * turned.weight.get())?,
                    })
                })
                .collect::<Result<Vec<_>, NurbsError>>()
        };
        let rows = match profile.pole_rows() {
            NurbsPoles3::Polynomial { points } => points
                .iter()
                .map(|point| row(*point, NonZeroReal::ONE))
                .collect::<Result<_, _>>()?,
            NurbsPoles3::Rational { points } => points
                .iter()
                .map(|pole| row(pole.point, pole.weight))
                .collect::<Result<_, _>>()?,
        };
        Self::new(
            NurbsSurfaceAxis::new(
                profile.degree(),
                profile.knots().clone(),
                profile.periodic(),
            ),
            NurbsSurfaceAxis::new(2, turn.knots(), turn_periodic),
            NurbsPoleGrid::Rational { rows },
            false,
        )
    }

    /// The surface `profile(u) + v·direction`, with `v` in `range`. The surface
    /// keeps the periodic flag of the profile.
    ///
    /// # Errors
    ///
    /// Refuses a pole that is not finite and a range that does not increase.
    pub fn extruded(
        profile: &NurbsCurve,
        direction: Vector3,
        range: [f64; 2],
    ) -> Result<Self, NurbsError> {
        let [start, end] = range;
        if start.partial_cmp(&end) != Some(std::cmp::Ordering::Less) {
            return Err(NurbsError::Structure(format!(
                "the path from {start} to {end} does not increase"
            )));
        }
        let moved = |pole: FinitePoint3| range.map(|v| pole.get().translated(direction, v));
        let poles = match profile.pole_rows() {
            NurbsPoles3::Polynomial { points } => NurbsPoleGrid::Polynomial {
                rows: points.iter().map(|pole| moved(*pole).to_vec()).collect(),
            },
            NurbsPoles3::Rational { points } => NurbsPoleGrid::Rational {
                rows: points
                    .iter()
                    .map(|&WeightedPole3 { point, weight }| {
                        moved(point)
                            .map(|point| WeightedPole3 { point, weight })
                            .to_vec()
                    })
                    .collect(),
            },
        };
        Self::new(
            NurbsSurfaceAxis::new(
                profile.degree(),
                profile.knots().clone(),
                profile.periodic(),
            ),
            NurbsSurfaceAxis::new(1, vec![start, start, end, end], false),
            poles,
            false,
        )
    }

    /// The surface `first(u) + second(v) − base`, the form of a neutral sum
    /// construction. Each parameter keeps the periodic flag of its curve.
    ///
    /// # Errors
    ///
    /// Refuses a pole that is not finite and a product of weights that is not
    /// finite or underflows.
    pub fn sum(first: &NurbsCurve, second: &NurbsCurve, base: Vector3) -> Result<Self, NurbsError> {
        let across: Vec<_> = second
            .weighted_poles()
            .map(|(point, weight)| (Vector3::new(point.x, point.y, point.z) - base, weight))
            .collect();
        let axis = |curve: &NurbsCurve| {
            NurbsSurfaceAxis::new(curve.degree(), curve.knots().clone(), curve.periodic())
        };
        let polynomial =
            |curve: &NurbsCurve| matches!(curve.pole_rows(), NurbsPoles3::Polynomial { .. });
        let poles = if polynomial(first) && polynomial(second) {
            NurbsPoleGrid::Polynomial {
                rows: first
                    .weighted_poles()
                    .map(|(point, _)| across.iter().map(|(offset, _)| point + *offset).collect())
                    .collect(),
            }
        } else {
            NurbsPoleGrid::Rational {
                rows: first
                    .weighted_poles()
                    .map(|(point, weight)| {
                        across
                            .iter()
                            .enumerate()
                            .map(|(index, (offset, other))| {
                                Ok(WeightedPole3 {
                                    point: point + *offset,
                                    weight: admit_weight("poles", index, weight * other)?,
                                })
                            })
                            .collect::<Result<Vec<_>, NurbsError>>()
                    })
                    .collect::<Result<_, _>>()?,
            }
        };
        Self::new(axis(first), axis(second), poles, false)
    }

    /// The surface that is linear in `v` from `first(u)` at the start of
    /// `range` to `second(u)` at its end.
    ///
    /// # Errors
    ///
    /// Refuses two curves that do not share their degree, knots, weights and
    /// periodic flag, and a range that does not increase.
    pub fn ruled(
        first: &NurbsCurve,
        second: &NurbsCurve,
        range: [f64; 2],
    ) -> Result<Self, NurbsError> {
        fn rows<P: Copy>(first: &[P], second: &[P]) -> Vec<Vec<P>> {
            let pairs = first.iter().zip(second);
            pairs.map(|(first, second)| vec![*first, *second]).collect()
        }
        let [start, end] = range;
        if start.partial_cmp(&end) != Some(std::cmp::Ordering::Less) {
            return Err(NurbsError::Structure(format!(
                "the rulings from {start} to {end} do not increase"
            )));
        }
        // Equal degrees and knots state equal pole counts.
        let one_basis = first.degree() == second.degree()
            && first.knots() == second.knots()
            && first.periodic() == second.periodic();
        let poles = match (first.pole_rows(), second.pole_rows()) {
            (
                NurbsPoles3::Polynomial { points: first },
                NurbsPoles3::Polynomial { points: second },
            ) if one_basis => NurbsPoleGrid::Polynomial {
                rows: rows(first, second),
            },
            (NurbsPoles3::Rational { points: first }, NurbsPoles3::Rational { points: second })
                if one_basis
                    && first
                        .iter()
                        .zip(second)
                        .all(|(first, second)| first.weight == second.weight) =>
            {
                NurbsPoleGrid::Rational {
                    rows: rows(first, second),
                }
            }
            _ => {
                return Err(NurbsError::Structure(
                    "the two curves of a ruled surface do not share one basis".to_owned(),
                ))
            }
        };
        Self::new(
            NurbsSurfaceAxis::new(first.degree(), first.knots().clone(), first.periodic()),
            NurbsSurfaceAxis::new(1, vec![start, start, end, end], false),
            poles,
            false,
        )
    }
}

#[cfg(test)]
mod tests;
