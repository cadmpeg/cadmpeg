// SPDX-License-Identifier: Apache-2.0
//! Points held in a grid of cells, to find the earlier points near a new one.

use std::collections::HashMap;

use cadmpeg_core::convert::truncate_f64_to_i64;

use super::portable::Portable;
use crate::index::FastBuildHasher;

/// The least width of a cell.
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
    cells: HashMap<[i64; N], Vec<usize>, FastBuildHasher>,
    /// The points without a cell number: a coordinate is not finite or too
    /// large for the cell width. Each search reads them all.
    outside: Vec<usize>,
}

impl<P: Copy + Into<[f64; N]>, const N: usize> PointGrid<P, N> {
    /// A grid without points, where points up to `tolerance` apart are near.
    pub fn new(tolerance: f64) -> Self {
        Self {
            tolerance,
            points: Vec::new(),
            cells: HashMap::default(),
            outside: Vec::new(),
        }
    }

    /// The points by number.
    pub fn points(&self) -> &[P] {
        &self.points
    }

    /// Adds a point and returns its number: the count of points before it.
    pub fn push(&mut self, point: P) -> usize {
        let number = self.points.len();
        self.points.push(point);
        match self.cell(point.into(), 0.0) {
            Some(cell) => self.cells.entry(cell).or_default().push(number),
            None => self.outside.push(number),
        }
        number
    }

    /// The lowest number of a point near `point`.
    pub fn first_near(&self, point: P) -> Option<usize> {
        let mut first = None;
        self.each_near(point, |number| {
            if first.is_none_or(|first| number < first) {
                first = Some(number);
            }
        });
        first
    }

    /// The numbers of the points near `point`, in ascending order.
    pub fn near(&self, point: P) -> Vec<usize> {
        let mut near = Vec::new();
        self.each_near(point, |number| near.push(number));
        near.sort_unstable();
        near
    }

    /// The lowest number of a point near `point`, which is added where there
    /// is none.
    pub fn weld(&mut self, point: P) -> usize {
        self.first_near(point).unwrap_or_else(|| self.push(point))
    }

    fn each_near(&self, point: P, mut visit: impl FnMut(usize)) {
        let at = point.into();
        let mut check = |numbers: &[usize]| {
            for number in numbers {
                if distance(self.points[*number].into(), at) <= self.tolerance {
                    visit(*number);
                }
            }
        };
        // The reach is half a tolerance beyond the points that are near, so
        // that no rounding of a cell number hides one of them.
        let reach = 1.5 * self.tolerance;
        let Some((low, high)) = self.cell(at, -reach).zip(self.cell(at, reach)) else {
            for number in 0..self.points.len() {
                check(&[number]);
            }
            return;
        };
        let mut cell = low;
        loop {
            if let Some(numbers) = self.cells.get(&cell) {
                check(numbers);
            }
            let Some(axis) = (0..N).find(|axis| cell[*axis] < high[*axis]) else {
                break;
            };
            cell[axis] += 1;
            cell[..axis].copy_from_slice(&low[..axis]);
        }
        check(&self.outside);
    }

    /// The cell that holds the point `offset` beyond `point` on each axis.
    fn cell(&self, point: [f64; N], offset: f64) -> Option<[i64; N]> {
        let width = (4.0 * self.tolerance).max(MIN_CELL);
        let mut cell = [0; N];
        for (number, coordinate) in cell.iter_mut().zip(point) {
            *number = truncate_f64_to_i64(((coordinate + offset) / width).floor())?;
        }
        Some(cell)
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
