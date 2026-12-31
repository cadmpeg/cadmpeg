// SPDX-License-Identifier: Apache-2.0
//! The knots and poles of a spline as a record can state them that admits no
//! interior multiplicity above the degree.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::index_from_u32;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface};
use cadmpeg_ir::math::Point3;

/// One parameter direction of a spline as its record states it.
pub struct Joined {
    /// The distinct knots.
    pub knots: Vec<f64>,
    /// The multiplicity of each of them.
    pub multiplicities: Vec<usize>,
    /// The poles that the record states, each with the factor of its weight.
    pub poles: Vec<(usize, f64)>,
}

/// One parameter direction of a spline: its knots and its rows of poles.
///
/// ISO 10303-42 and the OCCT B-rep admit no weight that is not positive, and no
/// interior multiplicity above the degree. At an interior knot of a higher
/// multiplicity the spline has two pieces with no pole in common. The further
/// poles of a multiplicity above the degree plus one belong to no span.
pub struct Direction<'a, F> {
    /// The knots, each as often as its multiplicity.
    pub knots: &'a [f64],
    /// The degree.
    pub degree: usize,
    /// Whether the spline repeats outside its domain.
    pub periodic: bool,
    /// The number of rows, which the knots go with.
    pub rows: usize,
    /// The number of poles in a row.
    pub across: usize,
    /// The largest gap between two pieces that meet.
    pub tolerance: f64,
    /// The pole of a row at a place across, with its weight.
    pub pole: F,
}

/// An interior knot with a piece of the spline on each side.
struct Break {
    knot: f64,
    /// The last row of the piece before the knot.
    last: usize,
    /// The first row of the piece after it.
    first: usize,
}

/// The distinct values of `knots` and the number of times that each stands.
pub fn knot_runs(knots: &[f64]) -> (Vec<f64>, Vec<usize>) {
    let runs = knots.chunk_by(|left, right| left == right);
    runs.map(|run| (run[0], run.len())).unzip()
}

/// The direction of `n`.
pub fn curve_direction(
    n: &NurbsCurve,
    tolerance: f64,
) -> Direction<'_, impl Fn(usize, usize) -> Option<(Point3, f64)> + '_> {
    Direction {
        knots: n.knots(),
        degree: index_from_u32(n.degree()),
        periodic: n.periodic(),
        rows: n.pole_count(),
        across: 1,
        tolerance,
        pole: |row: usize, _: usize| {
            let poles = n.pole_rows();
            let weight = poles.weight_at(row).unwrap_or(1.0);
            poles.point_at(row).map(|point| (point.get(), weight))
        },
    }
}

/// The `u` direction of `n`, or its `v` direction.
pub fn surface_direction(
    n: &NurbsSurface,
    along_u: bool,
    tolerance: f64,
) -> Direction<'_, impl Fn(usize, usize) -> Option<(Point3, f64)> + '_> {
    let (knots, degree, periodic, rows, across) = if along_u {
        let (rows, across) = (n.u_count(), n.v_count());
        (n.u_knots(), n.u_degree(), n.u_periodic(), rows, across)
    } else {
        let (rows, across) = (n.v_count(), n.u_count());
        (n.v_knots(), n.v_degree(), n.v_periodic(), rows, across)
    };
    Direction {
        knots,
        degree: index_from_u32(degree),
        periodic,
        rows,
        across,
        tolerance,
        pole: move |row: usize, across: usize| {
            Some(if along_u {
                weighted_pole(n, row, across)
            } else {
                weighted_pole(n, across, row)
            })
        },
    }
}

/// The pole of `n` at a row and a column, with its weight.
pub fn weighted_pole(n: &NurbsSurface, u: usize, v: usize) -> (Point3, f64) {
    match n.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => (rows[u][v].get(), 1.0),
        NurbsPoleGrid::Rational { rows } => (rows[u][v].point.get(), rows[u][v].weight.get()),
    }
}

impl<F: Fn(usize, usize) -> Option<(Point3, f64)>> Direction<'_, F> {
    fn breaks(&self) -> impl Iterator<Item = Break> + '_ {
        let mut before = 0_usize;
        let runs = self.knots.chunk_by(|left, right| left == right);
        runs.filter_map(move |run| {
            let start = before;
            before = before.checked_add(run.len())?;
            let interior = start > 0 && before < self.knots.len();
            if !(interior && run.len() > self.degree && !self.periodic && self.degree > 0) {
                return None;
            }
            Some(Break {
                knot: run[0],
                last: start.checked_sub(1)?,
                first: before.checked_sub(self.degree)?.checked_sub(1)?,
            })
        })
    }

    /// Whether the last row before `at` is the first row after it, within the
    /// tolerance. A weight that departs from the ratio of the rows by a share
    /// moves a point of the spline by no more than that share of twice the
    /// extent of the poles.
    fn meets(&self, at: &Break) -> bool {
        let (mut ratio, mut gap, mut share) = (None, 0.0_f64, 0.0_f64);
        for across in 0..self.across {
            let (Some((last, last_weight)), Some((first, first_weight))) =
                ((self.pole)(at.last, across), (self.pole)(at.first, across))
            else {
                return false;
            };
            let ratio = *ratio.get_or_insert(last_weight / first_weight);
            let departure = (first_weight * ratio / last_weight - 1.0).abs();
            if !departure.is_finite() {
                return false;
            }
            share = share.max(departure);
            gap = gap.max(last.distance(first));
        }
        if share > 0.0 {
            gap += 2.0 * share * self.extent();
        }
        gap <= self.tolerance
    }

    fn poles(&self) -> impl Iterator<Item = (Point3, f64)> + '_ {
        let places = (0..self.rows).flat_map(move |row| (0..self.across).map(move |at| (row, at)));
        places.filter_map(move |(row, at)| (self.pole)(row, at))
    }

    /// The diagonal of the box around the poles.
    fn extent(&self) -> f64 {
        let mut poles = self.poles().map(|(pole, _)| pole);
        let Some(head) = poles.next() else {
            return 0.0;
        };
        let (low, high) = poles.fold((head, head), |(low, high), pole| {
            (
                Point3::new(low.x.min(pole.x), low.y.min(pole.y), low.z.min(pole.z)),
                Point3::new(high.x.max(pole.x), high.y.max(pole.y), high.z.max(pole.z)),
            )
        });
        low.distance(high)
    }

    /// The parameter ranges of the parts that do not meet each other. One range
    /// for a spline without a gap.
    pub fn pieces(&self) -> Vec<[f64; 2]> {
        let Some((&start, &end)) = (self.knots.get(self.degree)).zip(self.knots.get(self.rows))
        else {
            return Vec::new();
        };
        let mut pieces = Vec::new();
        let mut from = start;
        for at in self.breaks().filter(|at| !self.meets(at)) {
            pieces.push([from, at.knot]);
            from = at.knot;
        }
        pieces.push([from, end]);
        pieces
    }

    /// The direction as a record states it. Where two pieces meet, the record
    /// states the row that they share once, and the weights of the second piece
    /// take the ratio of the first. `None` for a spline that no record states.
    pub fn joined(&self) -> Option<Joined> {
        let (knots, mut multiplicities) = knot_runs(self.knots);
        let (mut next, mut end) = (0, self.rows);
        if let (false, 1.., [first, interior @ .., last]) =
            (self.periodic, self.degree, &mut multiplicities[..])
        {
            let full = self.degree.checked_add(1)?;
            next = (*first).checked_sub(full.min(*first))?;
            end = end.checked_sub((*last).checked_sub(full.min(*last))?)?;
            for multiplicity in [first, last] {
                *multiplicity = full.min(*multiplicity);
            }
            for multiplicity in interior {
                *multiplicity = self.degree.min(*multiplicity);
            }
        }
        let mut poles = Vec::with_capacity(self.rows);
        let mut factor = 1.0;
        for at in self.breaks() {
            if !self.meets(&at) {
                return None;
            }
            poles.extend((next..=at.last).map(|pole| (pole, factor)));
            factor *= (self.pole)(at.last, 0)?.1 / (self.pole)(at.first, 0)?.1;
            next = at.first.checked_add(1)?;
        }
        poles.extend((next..end).map(|pole| (pole, factor)));
        let stated = poles
            .iter()
            .flat_map(|(row, _)| (0..self.across).map(move |at| (*row, at)));
        let positive = stated
            .into_iter()
            .all(|(row, at)| (self.pole)(row, at).is_some_and(|(_, weight)| weight > 0.0));
        positive.then_some(Joined {
            knots,
            multiplicities,
            poles,
        })
    }
}

#[cfg(test)]
mod tests;
