// SPDX-License-Identifier: Apache-2.0
//! Points held in a grid of cells, to find the earlier points near a new one.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_core::convert::truncate_f64_to_i64;

use super::portable::Portable;
use crate::disjoint_set;
use crate::identity_hash::FastBuildHasher;

const MIN_CELL: f64 = 1.0e-6;

/// Numbered points indexed into fixed-width grid cells, without a distance
/// tolerance.
///
/// Use [`PointGrid`] when querying points within a tolerance.
#[derive(Debug, Clone)]
pub struct CellGrid<P, const N: usize> {
    cell_width: f64,
    points: Vec<P>,
    cells: HashMap<[i64; N], usize, FastBuildHasher>,
    before: Vec<Option<usize>>,
}

impl<P: Copy + Into<[f64; N]>, const N: usize> CellGrid<P, N> {
    /// An empty grid whose cells have the stated edge `cell_width`.
    pub fn new(cell_width: f64) -> Self {
        Self {
            cell_width,
            points: Vec::new(),
            cells: HashMap::default(),
            before: Vec::new(),
        }
    }

    /// Adds a point and returns its number: the count of points before it.
    pub fn push(&mut self, point: P) -> usize {
        let number = self.points.len();
        self.points.push(point);
        let cell = self.cell_at(point.into(), 0.0);
        self.before.push(self.cells.insert(cell, number));
        number
    }

    /// The cell coordinates of `point` in this grid.
    pub fn cell_of(&self, point: P) -> [i64; N] {
        self.cell_at(point.into(), 0.0)
    }

    /// The numbers of the points stored in `cell`, in no order.
    pub fn in_cell(&self, cell: [i64; N]) -> impl Iterator<Item = usize> + '_ {
        let last = self.cells.get(&cell).copied();
        std::iter::successors(last, |number| self.before[*number])
    }

    fn cell_at(&self, point: [f64; N], offset: f64) -> [i64; N] {
        let width = self.cell_width;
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

/// Numbered points, each found again by a point within one tolerance of it.
///
/// The grid gives the points near a point. The caller decides what near
/// points are to each other: one point, a chain of joined points, or an
/// error.
#[derive(Debug, Clone)]
pub struct PointGrid<P, const N: usize> {
    tolerance: f64,
    grid: CellGrid<P, N>,
}

impl<P: Copy + Into<[f64; N]>, const N: usize> PointGrid<P, N> {
    /// A grid without points, where points up to `tolerance` apart are near.
    pub fn new(tolerance: f64) -> Self {
        Self {
            tolerance,
            grid: CellGrid::new((4.0 * tolerance).max(MIN_CELL)),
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
        &self.grid.points
    }

    /// The points by number, without the grid.
    pub fn into_points(self) -> Vec<P> {
        self.grid.points
    }

    /// Adds a point and returns its number: the count of points before it.
    pub fn push(&mut self, point: P) -> usize {
        self.grid.push(point)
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
        let mut parents = (0..self.grid.points.len()).collect::<Vec<_>>();
        for (number, point) in self.grid.points.iter().enumerate() {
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
            let distance = distance(self.grid.points[number].into(), at);
            (distance <= self.tolerance).then_some((number, distance))
        })
    }

    /// The numbers of the points in the cells about `point`, in no order: each
    /// point near it, and points that are farther away. A caller with a limit
    /// on its work counts these.
    pub fn around(&self, point: P) -> impl Iterator<Item = usize> + '_ {
        let reach = 1.5 * self.tolerance;
        let low = self.grid.cell_at(point.into(), -reach);
        let high = self.grid.cell_at(point.into(), reach);
        range_cells(low, high).flat_map(|cell| self.grid.in_cell(cell))
    }
}

/// Yields every cell in the inclusive box `[low, high]`.
pub fn range_cells<const N: usize>(
    low: [i64; N],
    high: [i64; N],
) -> impl Iterator<Item = [i64; N]> {
    let mut next = (0..N).all(|axis| low[axis] <= high[axis]).then_some(low);
    std::iter::from_fn(move || {
        let cell = next?;
        next = (0..N).find(|axis| cell[*axis] < high[*axis]).map(|axis| {
            let mut after = cell;
            after[..axis].copy_from_slice(&low[..axis]);
            if let Some(next_coord) = after[axis].checked_add(1_i64) {
                after[axis] = next_coord;
            }
            after
        });
        Some(cell)
    })
}

/// Yields `cell` and its immediate neighbors along each axis (up to `3^N`
/// cells, skipping coordinates outside `i64`).
pub fn neighbor_cells<const N: usize>(cell: [i64; N]) -> impl Iterator<Item = [i64; N]> {
    let low = cell.map(|c| {
        let mut out = c;
        if let Some(prev) = c.checked_sub(1_i64) {
            out = prev;
        }
        out
    });
    let high = cell.map(|c| {
        let mut out = c;
        if let Some(next) = c.checked_add(1_i64) {
            out = next;
        }
        out
    });
    range_cells(low, high)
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
