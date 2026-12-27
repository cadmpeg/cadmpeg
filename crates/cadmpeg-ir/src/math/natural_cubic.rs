// SPDX-License-Identifier: Apache-2.0
//! The cubic spline through points with zero second derivative at its ends.

/// The second derivatives of the natural cubic spline at `values`, where
/// `spans` holds the positive parameter length between each two neighbors.
pub(crate) fn second_derivatives<const N: usize>(
    spans: &[f64],
    values: &[[f64; N]],
) -> Vec<[f64; N]> {
    let last = spans.len();
    let mut rows = vec![(0.0, [0.0; N]); values.len()];
    for node in 1..last {
        let (before, after) = (spans[node - 1], spans[node]);
        let (factor, known) = rows[node - 1];
        let pivot = 2.0 * (before + after) - before * factor;
        let right = std::array::from_fn(|axis| {
            let slope_change = (values[node + 1][axis] - values[node][axis]) / after
                - (values[node][axis] - values[node - 1][axis]) / before;
            (6.0 * slope_change - before * known[axis]) / pivot
        });
        rows[node] = (after / pivot, right);
    }
    let mut derivatives = vec![[0.0; N]; values.len()];
    for node in (1..last).rev() {
        let (factor, known) = rows[node];
        derivatives[node] =
            std::array::from_fn(|axis| known[axis] - factor * derivatives[node + 1][axis]);
    }
    derivatives
}
