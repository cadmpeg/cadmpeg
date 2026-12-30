// SPDX-License-Identifier: Apache-2.0
//! Unique solutions of linear equations that may be too many or too few.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

const EPS_COEFFICIENT: f64 = 1.0e-12;
const EPS_RESIDUAL: f64 = 1.0e-9;

#[derive(Default)]
pub(crate) struct RowReduction {
    operations: Vec<RowOperation>,
    empty_rows: Vec<usize>,
    pub(crate) unique_columns: Vec<(usize, usize)>,
}

enum RowOperation {
    Swap(usize, usize),
    Divide(usize, f64),
    Subtract(usize, usize, f64),
}

impl RowReduction {
    fn push(&mut self, operation: RowOperation) {
        self.operations.push(operation);
    }

    /// Reduces the right sides `rhs` as the rows were; false when they contradict each other.
    pub(crate) fn apply(&self, rhs: &mut [f64]) -> bool {
        let scale = rhs.iter().map(|value| value.abs()).fold(1.0, f64::max);
        for operation in &self.operations {
            match *operation {
                RowOperation::Swap(first, second) => rhs.swap(first, second),
                RowOperation::Divide(row, divisor) => rhs[row] /= divisor,
                RowOperation::Subtract(target, pivot, factor) => {
                    rhs[target] -= factor * rhs[pivot];
                }
            }
        }
        !self
            .empty_rows
            .iter()
            .any(|&row| rhs[row].abs() > EPS_RESIDUAL * scale)
    }
}

pub(crate) struct LinearRow {
    pub(crate) coefficients: BTreeMap<usize, f64>,
    pub(crate) rhs: f64,
}

/// The value of each variable that `matrix` determines, by column, or nothing when its
/// equations contradict each other.
pub(crate) fn uniquely_solved_variables(
    matrix: &mut [LinearRow],
    variable_count: usize,
    mut reduction: Option<&mut RowReduction>,
) -> Option<Vec<(usize, f64)>> {
    let coefficient_scale = matrix
        .iter()
        .flat_map(|row| row.coefficients.values())
        .map(|value| value.abs())
        .fold(1.0, f64::max);
    let rhs_scale = matrix.iter().map(|row| row.rhs.abs()).fold(1.0, f64::max);
    let coefficient_tolerance = EPS_COEFFICIENT * coefficient_scale;
    let residual_tolerance = EPS_RESIDUAL * rhs_scale;
    for row in matrix.iter_mut() {
        row.coefficients
            .retain(|_, value| value.abs() > coefficient_tolerance);
    }
    let mut pivot_rows = BTreeMap::new();
    let mut pivot_row = 0;
    for column in 0..variable_count {
        let Some(selected) = (pivot_row..matrix.len()).max_by(|&first, &second| {
            matrix[first]
                .coefficients
                .get(&column)
                .copied()
                .unwrap_or(0.0)
                .abs()
                .total_cmp(
                    &matrix[second]
                        .coefficients
                        .get(&column)
                        .copied()
                        .unwrap_or(0.0)
                        .abs(),
                )
        }) else {
            break;
        };
        let divisor = matrix[selected]
            .coefficients
            .get(&column)
            .copied()
            .unwrap_or(0.0);
        if divisor.abs() <= coefficient_tolerance {
            continue;
        }
        if let Some(reduction) = reduction.as_deref_mut() {
            reduction.push(RowOperation::Swap(pivot_row, selected));
            reduction.push(RowOperation::Divide(pivot_row, divisor));
        }
        matrix.swap(pivot_row, selected);
        for value in matrix[pivot_row].coefficients.values_mut() {
            *value /= divisor;
        }
        matrix[pivot_row].rhs /= divisor;
        let (before, pivot_and_after) = matrix.split_at_mut(pivot_row);
        let (pivot, after) = pivot_and_after.split_first_mut()?;
        let pivot_rhs = pivot.rhs;
        for (index, target) in before.iter_mut().chain(after.iter_mut()).enumerate() {
            let factor = target.coefficients.get(&column).copied().unwrap_or(0.0);
            if factor.abs() <= coefficient_tolerance {
                continue;
            }
            if let Some(reduction) = reduction.as_deref_mut() {
                let target_row = if index < pivot_row {
                    index
                } else {
                    index.checked_add(1)?
                };
                reduction.push(RowOperation::Subtract(target_row, pivot_row, factor));
            }
            for (&index, &pivot_value) in &pivot.coefficients {
                let value = match target.coefficients.entry(index) {
                    std::collections::btree_map::Entry::Vacant(entry) => entry.insert(0.0),
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                };
                *value -= factor * pivot_value;
                if value.abs() <= coefficient_tolerance {
                    target.coefficients.remove(&index);
                }
            }
            target.rhs -= factor * pivot_rhs;
        }
        pivot_rows.insert(column, pivot_row);
        pivot_row = pivot_row.checked_add(1)?;
    }
    if let Some(reduction) = reduction.as_deref_mut() {
        for (index, row) in matrix.iter().enumerate() {
            if row.coefficients.is_empty() {
                reduction.empty_rows.push(index);
            }
        }
    }
    if matrix
        .iter()
        .any(|row| row.coefficients.is_empty() && row.rhs.abs() > residual_tolerance)
    {
        return None;
    }
    let mut free_columns = Vec::new();
    for column in 0..variable_count {
        if !pivot_rows.contains_key(&column) {
            free_columns.push(column);
        }
    }
    let mut solution = Vec::new();
    for (column, row) in pivot_rows {
        if free_columns
            .iter()
            .all(|free| !matrix[row].coefficients.contains_key(free))
        {
            solution.push((column, matrix[row].rhs));
            if let Some(reduction) = reduction.as_deref_mut() {
                reduction.unique_columns.push((column, row));
            }
        }
    }
    Some(solution)
}

/// The value of every variable of `matrix`, whose rows may have unlike scales.
pub(crate) fn unique_solution(matrix: &mut [LinearRow], variable_count: usize) -> Option<Vec<f64>> {
    for row in matrix.iter_mut() {
        let scale = row
            .coefficients
            .values()
            .map(|value| value.abs())
            .fold(0.0, f64::max);
        if scale > 0.0 {
            for coefficient in row.coefficients.values_mut() {
                *coefficient /= scale;
            }
            row.rhs /= scale;
        }
    }
    let solution = uniquely_solved_variables(matrix, variable_count, None)?;
    (variable_count != 0
        && solution.len() == variable_count
        && solution.iter().all(|(_, value)| value.is_finite()))
    .then(|| solution.into_iter().map(|(_, value)| value).collect())
}

#[cfg(test)]
mod tests {
    use super::{unique_solution, LinearRow};
    use std::collections::BTreeMap;

    #[test]
    fn affine_solver_is_invariant_under_independent_equation_scaling() {
        let mut rows = [
            LinearRow {
                coefficients: BTreeMap::from([(0, 1e-15)]),
                rhs: 6e-15,
            },
            LinearRow {
                coefficients: BTreeMap::from([(1, 1e15)]),
                rhs: 4e15,
            },
        ];

        let solution = unique_solution(&mut rows, 2).expect("independently scaled unique system");
        assert!((solution[0] - 6.0).abs() <= 1.0e-12);
        assert!((solution[1] - 4.0).abs() <= 1.0e-12);
    }
}
