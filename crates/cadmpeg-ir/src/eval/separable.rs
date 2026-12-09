// SPDX-License-Identifier: Apache-2.0
//! A tensor-product NURBS surface's point and first partials, formed one
//! parameter direction at a time.
//!
//! The homogeneous sums blend each pole by the product of its two basis
//! values. Here each pole row is first blended along `v`, and the row sums
//! are then blended along `u`. The quotients are those of
//! [`super::rational::Homogeneous::project`]. Both forms compute the same
//! real numbers from the same basis values, and differ only in rounding.
//!
//! Every lane carries a bound on the rounding error of both forms. A lane is
//! taken only when twice that bound is within [`RELATIVE_DIFFERENCE`] of its
//! value, and when the bound shows that the homogeneous sums replay no lane
//! that this form does not account for, so that the work charged is theirs.
//! Otherwise the evaluation leaves the value to the homogeneous sums.

use crate::geometry::nurbs::{NurbsPoleGrid, WeightedPole3};
use crate::scalar::FiniteReal;
use crate::units::FinitePoint3;

/// The largest difference from the homogeneous sums that a lane may take,
/// relative to its value.
const RELATIVE_DIFFERENCE: f64 = 0.99e-12;

/// The nonzero magnitudes that every basis value, weight and coordinate in
/// the window must lie between. A product of four such factors, and a sum of
/// up to 256 of them, stays normal and finite.
const SMALLEST_FACTOR: f64 = f64::from_bits(773_u64 << 52);
const LARGEST_FACTOR: f64 = 1.0 / SMALLEST_FACTOR;

/// The unit roundoff of binary64.
const UNIT_ROUNDOFF: f64 = f64::EPSILON / 2.0;

/// The pole rows of a window: polynomial positions or weighted poles.
#[derive(Clone, Copy)]
enum Rows<'a> {
    Polynomial(&'a [Vec<FinitePoint3>]),
    Rational(&'a [Vec<WeightedPole3<FinitePoint3>>]),
}

/// The poles of a surface local to a span: `counts[0]` rows from
/// `first[0]` and `counts[1]` columns from `first[1]`.
#[derive(Clone, Copy)]
pub(super) struct Window<'a> {
    rows: Rows<'a>,
    first: usize,
    counts: [usize; 2],
}

impl<'a> Window<'a> {
    /// The window, when the grid holds every pole of it and each weight and
    /// coordinate is zero or of a magnitude between the factor bounds.
    pub(super) fn new(
        grid: &'a NurbsPoleGrid<FinitePoint3>,
        first: [usize; 2],
        counts: [usize; 2],
    ) -> Option<Self> {
        if counts[0] == 0 || counts[1] == 0 || counts[0] > 16 || counts[1] > 16 {
            return None;
        }
        let rows = first[0]..first[0].checked_add(counts[0])?;
        let columns = first[1]..first[1].checked_add(counts[1])?;
        let rows = match grid {
            NurbsPoleGrid::Polynomial { rows: grid } => {
                let rows = grid.get(rows)?;
                for row in rows {
                    for pole in row.get(columns.clone())? {
                        if !pole
                            .coordinates()
                            .into_iter()
                            .all(|value| factor(value.get()))
                        {
                            return None;
                        }
                    }
                }
                Rows::Polynomial(rows)
            }
            NurbsPoleGrid::Rational { rows: grid } => {
                let rows = grid.get(rows)?;
                for row in rows {
                    for pole in row.get(columns.clone())? {
                        if !factor(pole.weight.get())
                            || !pole
                                .point
                                .coordinates()
                                .into_iter()
                                .all(|value| factor(value.get()))
                        {
                            return None;
                        }
                    }
                }
                Rows::Rational(rows)
            }
        };
        Some(Self {
            rows,
            first: first[1],
            counts,
        })
    }

    /// The homogeneous pole `(w x, w y, w z, w)` and its weight at row `i`
    /// and column `j` of the window.
    #[inline]
    fn pole(&self, i: usize, j: usize) -> ([f64; 4], f64) {
        match self.rows {
            Rows::Polynomial(rows) => {
                let point = rows[i][self.first + j];
                ([point.x, point.y, point.z, 1.0], 1.0)
            }
            Rows::Rational(rows) => {
                let pole = rows[i][self.first + j];
                let weight = pole.weight.get();
                (
                    [
                        weight * pole.point.x,
                        weight * pole.point.y,
                        weight * pole.point.z,
                        weight,
                    ],
                    weight,
                )
            }
        }
    }

    /// The number of terms of a sum over the window.
    pub(super) fn terms(&self) -> usize {
        self.counts[0] * self.counts[1]
    }

    /// The bound factor for a sum over the window: a unit roundoff for each
    /// rounding of the longer of the two forms, with margin.
    fn rounding(&self) -> f64 {
        let operations = self.terms() + self.counts[0] + self.counts[1] + 8;
        1.01 * UNIT_ROUNDOFF * f64::from(u32::try_from(operations).unwrap_or(u32::MAX))
    }

    /// The row sums along `v` blended by `v_values`, with their magnitudes,
    /// and the column sums along `u` blended by `u_values` when asked for.
    fn passes(&self, u_values: &[f64], v_values: &[f64], columns: bool) -> Passes {
        let mut passes = Passes::default();
        for (i, &u_value) in u_values.iter().enumerate().take(self.counts[0]) {
            for (j, &v_value) in v_values.iter().enumerate().take(self.counts[1]) {
                let (pole, _) = self.pole(i, j);
                for (lane, &pole) in pole.iter().enumerate() {
                    passes.rows[i][lane] += v_value * pole;
                    passes.row_magnitudes[i][lane] += v_value.abs() * pole.abs();
                    if columns {
                        passes.columns[j][lane] += u_value * pole;
                        passes.column_magnitudes[j][lane] += u_value.abs() * pole.abs();
                    }
                }
            }
        }
        passes
    }

    /// The lane sums along `u` of the row sums blended by `u_values`.
    fn blend(values: &[f64], sums: &[[f64; 4]], magnitudes: &[[f64; 4]]) -> Lanes {
        let mut lanes = Lanes::default();
        for ((&value, sum), magnitude) in values.iter().zip(sums).zip(magnitudes) {
            for lane in 0..4 {
                lanes.sums[lane] += value * sum[lane];
                lanes.magnitudes[lane] += value.abs() * magnitude[lane];
            }
        }
        lanes
    }

    /// The f64 pass of the homogeneous weight lane blended by `u_values` and
    /// `v_values`, in its order: whether it is replayed.
    fn weight_lane_replays(&self, u_values: &[f64], v_values: &[f64]) -> bool {
        let mut sum = 0.0_f64;
        let mut largest = 0.0_f64;
        for (i, &u_value) in u_values.iter().enumerate().take(self.counts[0]) {
            if u_value == 0.0 {
                continue;
            }
            for (j, &v_value) in v_values.iter().enumerate().take(self.counts[1]) {
                if v_value == 0.0 {
                    continue;
                }
                let (_, weight) = self.pole(i, j);
                let product = u_value * v_value * weight;
                sum += product;
                largest = largest.max(product.abs());
            }
        }
        largest != 0.0 && sum.abs() / largest < f64::EPSILON
    }

    /// The coordinate lanes of the point blended by `u_values` and
    /// `v_values` that every pole with a nonzero blend shares.
    fn constant(&self, u_values: &[f64], v_values: &[f64]) -> [Option<f64>; 3] {
        let mut constant = [None; 3];
        let mut started = false;
        for (i, &u_value) in u_values.iter().enumerate().take(self.counts[0]) {
            for (j, &v_value) in v_values.iter().enumerate().take(self.counts[1]) {
                if u_value == 0.0 || v_value == 0.0 {
                    continue;
                }
                let point = match self.rows {
                    Rows::Polynomial(rows) => rows[i][self.first + j],
                    Rows::Rational(rows) => rows[i][self.first + j].point,
                };
                for (axis, coordinate) in point.coordinates().into_iter().enumerate() {
                    let coordinate = coordinate.get();
                    if !started {
                        constant[axis] = Some(coordinate);
                    } else if constant[axis] != Some(coordinate) {
                        constant[axis] = None;
                    }
                }
                started = true;
            }
        }
        constant
    }
}

/// Whether `value` is zero or of a magnitude between the factor bounds.
fn factor(value: f64) -> bool {
    value == 0.0 || (SMALLEST_FACTOR..=LARGEST_FACTOR).contains(&value.abs())
}

/// Whether every value of a basis window is a factor.
pub(super) fn factors(values: &[f64]) -> bool {
    values.len() <= 16 && values.iter().all(|value| factor(*value))
}

/// Row sums along `v` and column sums along `u`, with the sums of their
/// term magnitudes.
struct Passes {
    rows: [[f64; 4]; 16],
    row_magnitudes: [[f64; 4]; 16],
    columns: [[f64; 4]; 16],
    column_magnitudes: [[f64; 4]; 16],
}

impl Default for Passes {
    fn default() -> Self {
        Self {
            rows: [[0.0; 4]; 16],
            row_magnitudes: [[0.0; 4]; 16],
            columns: [[0.0; 4]; 16],
            column_magnitudes: [[0.0; 4]; 16],
        }
    }
}

/// The four homogeneous lane sums of a blend, with the sums of their term
/// magnitudes.
#[derive(Default)]
struct Lanes {
    sums: [f64; 4],
    magnitudes: [f64; 4],
}

impl Lanes {
    /// Whether the f64 pass of each lane of the homogeneous sums is settled
    /// without a replay: each lane has no nonzero term, or its sum stays
    /// above the replay threshold of its largest term by more than twice the
    /// rounding bound.
    fn settled(&self, rounding: f64, lanes: std::ops::Range<usize>) -> bool {
        lanes.into_iter().all(|lane| {
            let magnitude = self.magnitudes[lane];
            magnitude == 0.0
                || self.sums[lane].abs() >= (2.0 * rounding + 1.01 * f64::EPSILON) * magnitude
        })
    }
}

/// The point at the basis values `u_values` and `v_values`, when each lane is
/// taken. The homogeneous sums then replay no lane.
pub(super) fn point(
    window: &Window<'_>,
    u_values: &[f64],
    v_values: &[f64],
) -> Option<[FiniteReal; 3]> {
    let passes = window.passes(u_values, v_values, false);
    let rounding = window.rounding();
    let lanes = Window::blend(
        u_values,
        &passes.rows[..window.counts[0]],
        &passes.row_magnitudes[..window.counts[0]],
    );
    if !lanes.settled(rounding, 0..4) {
        return None;
    }
    let point = Point::of(&lanes, window.constant(u_values, v_values), rounding)?;
    Some(point.values)
}

/// A projected point with the bound on its rounding error.
struct Point {
    values: [FiniteReal; 3],
    errors: [f64; 3],
    weight: f64,
    weight_error: f64,
}

impl Point {
    fn of(lanes: &Lanes, constant: [Option<f64>; 3], rounding: f64) -> Option<Self> {
        let weight = lanes.sums[3];
        if weight == 0.0 {
            return None;
        }
        let weight_error = rounding * lanes.magnitudes[3];
        let mut values = [FiniteReal::ZERO; 3];
        let mut errors = [0.0; 3];
        for axis in 0..3 {
            if let Some(constant) = constant[axis] {
                values[axis] = FiniteReal::new(constant)?;
                continue;
            }
            let value = lanes.sums[axis] / weight;
            let error = 1.01
                * ((rounding * lanes.magnitudes[axis] + value.abs() * weight_error) / weight.abs()
                    + 2.0 * UNIT_ROUNDOFF * value.abs());
            values[axis] = taken(value, error)?;
            errors[axis] = error;
        }
        Some(Self {
            values,
            errors,
            weight,
            weight_error,
        })
    }
}

/// `value` as a lane, when it is an exact zero, or when it is normal and
/// twice `error` is within the relative difference of it.
fn taken(value: f64, error: f64) -> Option<FiniteReal> {
    let exact_zero = value == 0.0 && error == 0.0;
    let within = 2.0 * error <= RELATIVE_DIFFERENCE * value.abs();
    if !exact_zero && (!value.is_normal() || !within) {
        return None;
    }
    FiniteReal::new(value)
}

/// The first partials at the basis values `values` with the derivative basis
/// values `derivatives`, and whether the homogeneous sums replay the weight
/// lane of the `u` and the `v` partial, when each lane is taken. The
/// homogeneous sums then replay no coordinate lane.
pub(super) fn first(
    window: &Window<'_>,
    values: [&[f64]; 2],
    derivatives: [&[f64]; 2],
) -> Option<([[FiniteReal; 3]; 2], [bool; 2])> {
    let [u_values, v_values] = values;
    let [u_derivatives, v_derivatives] = derivatives;
    let passes = window.passes(u_values, v_values, true);
    let rounding = window.rounding();
    let [rows, columns] = window.counts;
    let base = Window::blend(
        u_values,
        &passes.rows[..rows],
        &passes.row_magnitudes[..rows],
    );
    if !base.settled(rounding, 0..4) {
        return None;
    }
    let point = Point::of(&base, window.constant(u_values, v_values), rounding)?;
    let u = Window::blend(
        u_derivatives,
        &passes.rows[..rows],
        &passes.row_magnitudes[..rows],
    );
    let v = Window::blend(
        v_derivatives,
        &passes.columns[..columns],
        &passes.column_magnitudes[..columns],
    );
    if !u.settled(rounding, 0..3) || !v.settled(rounding, 0..3) {
        return None;
    }
    let lanes = [
        partial(&point, &u, rounding)?,
        partial(&point, &v, rounding)?,
    ];
    let replays = [
        window.weight_lane_replays(u_derivatives, v_values),
        window.weight_lane_replays(u_values, v_derivatives),
    ];
    Some((lanes, replays))
}

/// The partial `(sum - weight sum · point) / weight` of a derivative blend,
/// lane by lane, when each lane is taken.
fn partial(point: &Point, derivative: &Lanes, rounding: f64) -> Option<[FiniteReal; 3]> {
    let derivative_weight = derivative.sums[3];
    let derivative_weight_error = rounding * derivative.magnitudes[3];
    let mut lanes = [FiniteReal::ZERO; 3];
    for (axis, lane) in lanes.iter_mut().enumerate() {
        let coordinate = point.values[axis].get();
        let correction = derivative_weight * coordinate;
        let numerator = derivative.sums[axis] - correction;
        let value = numerator / point.weight;
        let numerator_error = rounding * derivative.magnitudes[axis]
            + coordinate.abs() * derivative_weight_error
            + (derivative_weight.abs() + derivative_weight_error) * point.errors[axis]
            + 3.0 * UNIT_ROUNDOFF * (derivative.sums[axis].abs() + correction.abs());
        let error = 1.01
            * (numerator_error / point.weight.abs()
                + value.abs() * (point.weight_error / point.weight.abs() + 2.0 * UNIT_ROUNDOFF));
        *lane = taken(value, error)?;
    }
    Some(lanes)
}
