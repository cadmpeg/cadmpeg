// SPDX-License-Identifier: Apache-2.0
//! The knots and poles of a spline as a STEP record can state them.

use cadmpeg_ir::math::Point3;

/// One parameter direction of a spline as its record states it.
pub(super) struct Joined {
    pub(super) knots: Vec<f64>,
    pub(super) multiplicities: Vec<usize>,
    /// The poles that the record states, each with the factor of its weight.
    pub(super) poles: Vec<(usize, f64)>,
}

/// One parameter direction of a spline: its knots and its rows of poles.
///
/// ISO 10303-42 admits no weight that is not positive, and no interior
/// multiplicity above the degree. At an interior knot of a higher multiplicity
/// the spline has two pieces with no pole in common.
pub(super) struct Direction<'a, F> {
    pub(super) knots: &'a [f64],
    pub(super) degree: usize,
    pub(super) periodic: bool,
    /// The number of rows, which the knots go with.
    pub(super) rows: usize,
    /// The number of poles in a row.
    pub(super) across: usize,
    /// The largest gap between two pieces that meet.
    pub(super) tolerance: f64,
    /// The pole of a row at a place across, with its weight.
    pub(super) pole: F,
}

/// An interior knot with a piece of the spline on each side.
struct Break {
    knot: f64,
    /// The last row of the piece before the knot.
    last: usize,
    /// The first row of the piece after it.
    first: usize,
}

impl<F: Fn(usize, usize) -> (Point3, f64)> Direction<'_, F> {
    fn breaks(&self) -> impl Iterator<Item = Break> + '_ {
        let mut before = 0;
        let runs = self.knots.chunk_by(|left, right| left == right);
        runs.filter_map(move |run| {
            let start = before;
            before += run.len();
            let interior = start > 0 && before < self.knots.len();
            (interior && run.len() > self.degree && !self.periodic && self.degree > 0).then(|| {
                Break {
                    knot: run[0],
                    last: start - 1,
                    first: before - self.degree - 1,
                }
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
            let (last, last_weight) = (self.pole)(at.last, across);
            let (first, first_weight) = (self.pole)(at.first, across);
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
        places.map(move |(row, at)| (self.pole)(row, at))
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
    pub(super) fn pieces(&self) -> Vec<[f64; 2]> {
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
    pub(super) fn joined(&self) -> Option<Joined> {
        if self.poles().any(|(_, weight)| weight <= 0.0) {
            return None;
        }
        let mut poles = Vec::with_capacity(self.rows);
        let (mut next, mut factor) = (0, 1.0);
        for at in self.breaks() {
            if !self.meets(&at) {
                return None;
            }
            poles.extend((next..=at.last).map(|pole| (pole, factor)));
            factor *= (self.pole)(at.last, 0).1 / (self.pole)(at.first, 0).1;
            next = at.first + 1;
        }
        poles.extend((next..self.rows).map(|pole| (pole, factor)));
        let runs = || self.knots.chunk_by(|left, right| left == right);
        let mut multiplicities: Vec<usize> = runs().map(<[f64]>::len).collect();
        if let ([_, interior @ .., _], false, 1..) =
            (&mut multiplicities[..], self.periodic, self.degree)
        {
            for multiplicity in interior {
                *multiplicity = self.degree.min(*multiplicity);
            }
        }
        Some(Joined {
            knots: runs().map(|run| run[0]).collect(),
            multiplicities,
            poles,
        })
    }
}

#[cfg(test)]
mod tests;
