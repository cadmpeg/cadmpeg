// SPDX-License-Identifier: Apache-2.0
//! Points held in a grid of cells, to find the earlier points near a new one.

use std::collections::HashMap;

use cadmpeg_core::convert::truncate_f64_to_i64;

use super::portable::Portable;
use crate::disjoint_set;
use crate::identity_hash::FastBuildHasher;

const MIN_CELL: f64 = 1.0e-6;

/// Numbered points, each found again by a point within one tolerance of it.
///
/// The grid gives the points near a point. The caller decides what near
/// points are to each other: one point, a chain of joined points, or an
/// error.
#[derive(Debug, Clone)]
pub struct PointGrid<P, const N: usize> {
    tolerance: f64,
    points: Vec<P>,
    cells: HashMap<[i64; N], usize, FastBuildHasher>,
    before: Vec<Option<usize>>,
}

impl<P: Copy + Into<[f64; N]>, const N: usize> PointGrid<P, N> {
    /// A grid without points, where points up to `tolerance` apart are near.
    pub fn new(tolerance: f64) -> Self {
        Self {
            tolerance,
            points: Vec::new(),
            cells: HashMap::default(),
            before: Vec::new(),
        }
    }

    /// A grid of `points`, which are numbered in their order.
    pub fn of(tolerance: f64, points: impl IntoIterator<Item = P>) -> Self {
        let mut grid = Self::new(tolerance);
        for point in points {
            grid.push(point);
        }
        grid
    }

    /// The points by number.
    pub fn points(&self) -> &[P] {
        &self.points
    }

    /// The points by number, without the grid.
    pub fn into_points(self) -> Vec<P> {
        self.points
    }

    /// Adds a point and returns its number: the count of points before it.
    pub fn push(&mut self, point: P) -> usize {
        let number = self.points.len();
        self.points.push(point);
        let cell = self.cell(point.into(), 0.0);
        self.before.push(self.cells.insert(cell, number));
        number
    }

    /// The lowest number of a point near `point`.
    pub fn first_near(&self, point: P) -> Option<usize> {
        self.nearby(point).map(|(number, _)| number).min()
    }

    /// The numbers of the points near `point`, in ascending order.
    pub fn near(&self, point: P) -> Vec<usize> {
        let mut near = self
            .nearby(point)
            .map(|(number, _)| number)
            .collect::<Vec<_>>();
        near.sort_unstable();
        near
    }

    /// The lowest number of a point near `point`, which is added where there
    /// is none.
    pub fn weld(&mut self, point: P) -> usize {
        self.first_near(point).unwrap_or_else(|| self.push(point))
    }

    /// For each point the lowest number of a point that a chain of near points
    /// joins it to.
    pub fn joints(&self) -> Vec<usize> {
        let mut parents = (0..self.points.len()).collect::<Vec<_>>();
        for (number, point) in self.points.iter().enumerate() {
            for (other, _) in self.nearby(*point).filter(|(other, _)| *other < number) {
                disjoint_set::union_to_least(&mut parents, other, number);
            }
        }
        disjoint_set::roots(parents)
    }

    /// The number and the distance of each point near `point`, in no order.
    pub fn nearby(&self, point: P) -> impl Iterator<Item = (usize, f64)> + '_ {
        let at = point.into();
        self.around(point).filter_map(move |number| {
            let distance = distance(self.points[number].into(), at);
            (distance <= self.tolerance).then_some((number, distance))
        })
    }

    /// The numbers of the points in the cells about `point`, in no order: each
    /// point near it, and points that are farther away. A caller with a limit
    /// on its work counts these.
    pub fn around(&self, point: P) -> impl Iterator<Item = usize> + '_ {
        let reach = 1.5 * self.tolerance;
        let low = self.cell(point.into(), -reach);
        let high = self.cell(point.into(), reach);
        let mut next = Some(low);
        let cells = std::iter::from_fn(move || {
            let cell = next?;
            next = (0..N).find(|axis| cell[*axis] < high[*axis]).map(|axis| {
                let mut after = cell;
                after[..axis].copy_from_slice(&low[..axis]);
                after[axis] += 1;
                after
            });
            Some(cell)
        });
        cells.flat_map(|cell| {
            let last = self.cells.get(&cell).copied();
            std::iter::successors(last, |number| self.before[*number])
        })
    }

    fn cell(&self, point: [f64; N], offset: f64) -> [i64; N] {
        let width = (4.0 * self.tolerance).max(MIN_CELL);
        if !width.is_finite() {
            return [0; N];
        }
        point.map(|coordinate| {
            let sum = coordinate + offset;
            let step = if sum.is_finite() {
                (sum / width).floor()
            } else {
                (coordinate / width + offset / width).floor()
            };
            if let Some(cell) = truncate_f64_to_i64(step) {
                return cell;
            }
            let base = (coordinate / width).floor();
            if truncate_f64_to_i64(base).is_some() {
                if step.is_sign_negative() {
                    i64::MIN
                } else {
                    i64::MAX
                }
            } else {
                base.to_bits().cast_signed()
            }
        })
    }
}

fn distance<const N: usize>(left: [f64; N], right: [f64; N]) -> f64 {
    left.into_iter()
        .zip(right)
        .fold(0.0, |sum: f64, (left, right)| {
            sum.portable_hypot(left - right)
        })
}

#[cfg(test)]
mod tests;
