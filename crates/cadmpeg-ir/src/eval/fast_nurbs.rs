// SPDX-License-Identifier: Apache-2.0
//! Separable binary64 evaluation of NURBS points and first derivatives.
//!
//! The basis values and derivative bases are the ones [`super::basis`] forms,
//! bit for bit. The poles are contracted one parameter direction at a time in
//! plain binary64 (`v`, then `u`), so each pole is read once for the point and
//! both first derivatives. Every operation is a plain `+`, `-`, `*` or `/` in
//! a fixed order, so the result is the same on every target.
//!
//! A point or partial is accepted only where the rounding bounds of this pass
//! and of the exact path's binary64 pass together stay below `2^-40` of its
//! largest coordinate: that coordinate must be at least `n * 2^-13` times the
//! sum of the term magnitudes of every coordinate, with `n` the sum of both
//! passes' rounding counts. A coordinate that every local pole shares is that
//! coordinate, with zero derivatives. Otherwise the evaluation states no value
//! here, and the caller takes the exact path.
//!
//! The work an evaluation reports is the work the exact path charges for the
//! same evaluation, including the replays of its binary64 lane pass, so a
//! caller that pays it at once leaves every budget as the exact path does.

use super::basis::bspline_span_counting;
use super::decode::INLINE_SUPPORT;
use crate::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, WeightedPole3};
use crate::scalar::FiniteReal;
use crate::units::FinitePoint3;
use cadmpeg_core::convert::f64_from_index;

/// Whether evaluations may take this path; a test can hold every
/// evaluation to the exact path.
#[cfg(test)]
pub(super) fn enabled() -> bool {
    !tests::EXACT_ONLY.get()
}

#[cfg(not(test))]
pub(super) const fn enabled() -> bool {
    true
}

/// The highest degree with inline support.
const MAX_DEGREE: usize = INLINE_SUPPORT - 1;

/// The magnitudes a nonzero basis value, a weight and a nonzero coordinate
/// may take. Every product of one of each, and every partial product the
/// exact path forms from them, is then normal, and a sum of at most
/// `INLINE_SUPPORT^2` of them is finite.
const BASIS_RANGE: [f64; 2] = [
    f64::from_bits((1023 - 250) << 52),
    f64::from_bits((1023 + 100) << 52),
];
const WEIGHT_RANGE: [f64; 2] = [
    f64::from_bits((1023 - 200) << 52),
    f64::from_bits((1023 + 200) << 52),
];
const COORDINATE_RANGE: [f64; 2] = [
    f64::from_bits((1023 - 200) << 52),
    f64::from_bits((1023 + 400) << 52),
];

/// A lane whose sum is at least this fraction of the sum of its term
/// magnitudes cancels too little for the exact path's binary64 pass to
/// replay it.
const SETTLED: f64 = f64::from_bits((1023 - 20) << 52);

/// The unit of the acceptance ratio: one rounding count's share of a
/// `2^-40` relative difference.
const ACCEPTANCE_UNIT: f64 = f64::from_bits((1023 - 13) << 52);

/// A pole of either grid form, read as a homogeneous point.
trait GridPole: Copy {
    fn point(self) -> FinitePoint3;
    fn weight(self) -> f64;
}

impl GridPole for FinitePoint3 {
    #[inline]
    fn point(self) -> FinitePoint3 {
        self
    }

    #[inline]
    fn weight(self) -> f64 {
        1.0
    }
}

impl GridPole for WeightedPole3<FinitePoint3> {
    #[inline]
    fn point(self) -> FinitePoint3 {
        self.point
    }

    #[inline]
    fn weight(self) -> f64 {
        self.weight.get()
    }
}

/// One parameter direction's span, basis values and derivative basis at a
/// parameter, as [`super::basis`] forms them.
#[derive(Clone, Copy)]
pub(super) struct AxisBasis {
    pub(super) span: usize,
    degree: usize,
    /// The steps of the span search.
    steps: usize,
    values: [f64; INLINE_SUPPORT],
    slopes: [f64; INLINE_SUPPORT],
}

impl AxisBasis {
    /// The basis at `t`, or `None` where the exact path decides another case:
    /// a degree above [`MAX_DEGREE`], no span, or a recurrence term outside
    /// the normal range.
    fn at(knots: &[f64], degree: usize, count: usize, t: f64) -> Option<Self> {
        if degree > MAX_DEGREE {
            return None;
        }
        let mut steps = 0;
        let span = bspline_span_counting(knots, degree, count, t, &mut steps)?;
        let mut values = [0.0; INLINE_SUPPORT];
        let mut lower = [0.0; INLINE_SUPPORT];
        values[0] = 1.0;
        for j in 1..=degree {
            if j == degree {
                lower = values;
            }
            let mut saved = 0.0;
            for r in 0..j {
                let value = values[r];
                let right = knots[span + r + 1] - t;
                let left = t - knots[span + 1 - j + r];
                let denominator = right + left;
                if !right.is_finite() || !left.is_finite() || !denominator.is_finite() {
                    return None;
                }
                let [right_term, left_term] = if value == 0.0 || denominator == 0.0 {
                    [0.0; 2]
                } else {
                    let ratio = value / denominator;
                    if !ratio.is_finite() || ratio.abs() <= f64::MIN_POSITIVE {
                        return None;
                    }
                    [normal_product(ratio, right)?, normal_product(ratio, left)?]
                };
                values[r] = saved + right_term;
                saved = left_term;
            }
            values[j] = saved;
        }
        let mut slopes = [0.0; INLINE_SUPPORT];
        if degree > 0 {
            let degree_real = f64_from_index(degree)?;
            for (local, slope) in slopes[..=degree].iter_mut().enumerate() {
                let index = span - degree + local;
                let left_denominator = knots[index + degree] - knots[index];
                let right_denominator = knots[index + degree + 1] - knots[index + 1];
                if !left_denominator.is_finite() || !right_denominator.is_finite() {
                    return None;
                }
                let left = if left_denominator == 0.0 || local == 0 {
                    0.0
                } else {
                    degree_real * lower[local - 1] / left_denominator
                };
                let right = if right_denominator == 0.0 || local == degree {
                    0.0
                } else {
                    degree_real * lower[local] / right_denominator
                };
                *slope = left - right;
            }
        }
        let basis = Self {
            span,
            degree,
            steps,
            values,
            slopes,
        };
        basis
            .values()
            .iter()
            .chain(basis.slopes())
            .all(|value| *value == 0.0 || in_range(*value, BASIS_RANGE))
            .then_some(basis)
    }

    pub(super) fn values(&self) -> &[f64] {
        &self.values[..=self.degree]
    }

    fn slopes(&self) -> &[f64] {
        &self.slopes[..=self.degree]
    }

    /// The first pole this basis blends.
    fn first(&self) -> usize {
        self.span - self.degree
    }

    /// The work of the exact path's span search, basis and finite check.
    fn value_work(&self) -> usize {
        let support = self.degree + 1;
        self.steps + basis_work(self.degree) + if support > 2 { support } else { 0 }
    }

    /// The work of the exact path's derivative basis.
    fn slope_work(&self) -> usize {
        match self.degree {
            0 => 1,
            degree => basis_work(degree - 1) + degree + 1,
        }
    }
}

/// The work of the exact path's basis of `degree`: its inline storage and
/// its recurrence.
fn basis_work(degree: usize) -> usize {
    let support = degree + 1;
    let storage = if support > 4 { support } else { 0 };
    let recurrence = if degree > 1 {
        degree * (degree + 3) / 2 + 1
    } else {
        0
    };
    storage + recurrence
}

/// `ratio * factor` where it is zero or normal.
#[inline]
fn normal_product(ratio: f64, factor: f64) -> Option<f64> {
    if factor == 0.0 {
        return Some(0.0);
    }
    let product = ratio * factor;
    product.is_normal().then_some(product)
}

#[inline]
fn in_range(value: f64, [low, high]: [f64; 2]) -> bool {
    let magnitude = value.abs();
    low <= magnitude && magnitude <= high
}

/// A surface point with its first partials when they were asked for and
/// accepted, and the work the exact path charges for each.
pub(super) struct SurfaceLanes {
    pub(super) bases: [AxisBasis; 2],
    pub(super) point: [FiniteReal; 3],
    pub(super) point_work: usize,
    /// The partials along `u` and `v`, with their work.
    pub(super) first: Option<([[FiniteReal; 3]; 2], usize)>,
}

/// The four homogeneous lanes of a contraction and the sums of their term
/// magnitudes.
#[derive(Clone, Copy, Default)]
struct Lanes {
    sum: [f64; 4],
    magnitude: [f64; 4],
}

impl Lanes {
    #[inline]
    fn add(&mut self, blend: f64, lanes: &Self) {
        let magnitude = blend.abs();
        for lane in 0..4 {
            self.sum[lane] += blend * lanes.sum[lane];
            self.magnitude[lane] += magnitude * lanes.magnitude[lane];
        }
    }
}

/// The contractions of one pole pass: the point lanes and, when asked for,
/// the `u` and `v` derivative lanes.
struct Contraction {
    point: Lanes,
    du: Lanes,
    dv: Lanes,
    /// Whether every local pole has the first pole's coordinate on an axis.
    constant: [bool; 3],
    first_pole: FinitePoint3,
}

/// Contract the poles local to `bases`, or `None` for a pole outside the
/// grid or a weight or coordinate outside the accepted ranges.
fn contract<P: GridPole, const FIRST: bool>(
    rows: &[Vec<P>],
    bases: &[AxisBasis; 2],
) -> Option<Contraction> {
    let [u_basis, v_basis] = bases;
    let columns = v_basis.first()..v_basis.first() + v_basis.degree + 1;
    let rows = rows.get(u_basis.first()..u_basis.first() + u_basis.degree + 1)?;
    let first_pole = rows.first()?.get(columns.start)?.point();
    let mut contraction = Contraction {
        point: Lanes::default(),
        du: Lanes::default(),
        dv: Lanes::default(),
        constant: [true; 3],
        first_pole,
    };
    let corner = [first_pole.x, first_pole.y, first_pole.z];
    let mut admitted = true;
    for ((row, &u_value), &u_slope) in rows.iter().zip(u_basis.values()).zip(u_basis.slopes()) {
        let mut along = Lanes::default();
        let mut along_slope = Lanes::default();
        let row = row.get(columns.clone())?;
        for ((pole, &v_value), &v_slope) in row.iter().zip(v_basis.values()).zip(v_basis.slopes()) {
            let point = pole.point();
            let weight = pole.weight();
            admitted &= weight > 0.0 && in_range(weight, WEIGHT_RANGE);
            let coordinates = [point.x, point.y, point.z];
            let mut pole_lanes = Lanes::default();
            for axis in 0..3 {
                let coordinate = coordinates[axis];
                admitted &= coordinate == 0.0 || in_range(coordinate, COORDINATE_RANGE);
                contraction.constant[axis] &= coordinate == corner[axis];
                pole_lanes.sum[axis] = coordinate * weight;
                pole_lanes.magnitude[axis] = pole_lanes.sum[axis].abs();
            }
            pole_lanes.sum[3] = weight;
            pole_lanes.magnitude[3] = weight;
            along.add(v_value, &pole_lanes);
            if FIRST {
                along_slope.add(v_slope, &pole_lanes);
            }
        }
        contraction.point.add(u_value, &along);
        if FIRST {
            contraction.du.add(u_slope, &along);
            contraction.dv.add(u_value, &along_slope);
        }
    }
    admitted.then_some(contraction)
}

/// Whether the exact path's binary64 pass replays lane `lane` of the sum of
/// the poles local to `first`, blended by `u` along `u` and `v` along `v`:
/// that pass, term by term in `u`-major order.
fn exact_pass_replays<P: GridPole>(
    rows: &[Vec<P>],
    first: [usize; 2],
    [u, v]: [&[f64]; 2],
    lane: usize,
) -> bool {
    let mut sum = 0.0_f64;
    let mut largest = 0.0_f64;
    for (row, &u_value) in rows[first[0]..].iter().zip(u) {
        for (pole, &v_value) in row[first[1]..].iter().zip(v) {
            let weight = pole.weight();
            if u_value == 0.0 || v_value == 0.0 {
                continue;
            }
            let point = pole.point();
            let factor = [point.x, point.y, point.z, 1.0][lane];
            let term = u_value * v_value * weight * factor;
            sum += term;
            if term.abs() > largest {
                largest = term.abs();
            }
        }
    }
    largest != 0.0 && sum.abs() / largest < f64::EPSILON
}

/// The replays the exact path's binary64 pass makes over the four lanes of
/// `lanes`. A lane whose sum settles by [`SETTLED`] is not replayed; any
/// other lane is decided by that pass.
fn replays<P: GridPole>(
    rows: &[Vec<P>],
    first: [usize; 2],
    blends: [&[f64]; 2],
    lanes: &Lanes,
) -> usize {
    (0..4)
        .filter(|&lane| {
            let (sum, magnitude) = (lanes.sum[lane], lanes.magnitude[lane]);
            magnitude != 0.0
                && sum.abs() < SETTLED * magnitude
                && exact_pass_replays(rows, first, blends, lane)
        })
        .count()
}

/// The point, and the first partials when `FIRST`, of `surface` at the
/// parameters `at`, which the caller has mapped into a periodic domain.
/// `charged` states an admission that counts work steps.
/// `None` states a case the exact path decides.
pub(super) fn surface_lanes<const FIRST: bool>(
    surface: &NurbsSurface,
    at: [f64; 2],
    charged: bool,
) -> Option<SurfaceLanes> {
    let degrees = [
        usize::try_from(surface.u_degree()).ok()?,
        usize::try_from(surface.v_degree()).ok()?,
    ];
    let bases = [
        AxisBasis::at(surface.u_knots(), degrees[0], surface.u_count(), at[0])?,
        AxisBasis::at(surface.v_knots(), degrees[1], surface.v_count(), at[1])?,
    ];
    match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => grid_lanes::<_, FIRST>(rows, &bases, charged),
        NurbsPoleGrid::Rational { rows } => grid_lanes::<_, FIRST>(rows, &bases, charged),
    }
}

fn grid_lanes<P: GridPole, const FIRST: bool>(
    rows: &[Vec<P>],
    bases: &[AxisBasis; 2],
    charged: bool,
) -> Option<SurfaceLanes> {
    let contraction = contract::<P, FIRST>(rows, bases)?;
    let [u_basis, v_basis] = bases;
    let terms = (u_basis.degree + 1) * (v_basis.degree + 1);
    let rounding_count = 2 * (u_basis.degree + v_basis.degree) + 2 * terms + 30;
    let acceptance = f64_from_index(rounding_count)? * ACCEPTANCE_UNIT;
    let first = [u_basis.first(), v_basis.first()];
    let lane_work = |lanes: &Lanes, blends: [&[f64]; 2]| {
        if charged {
            terms * (5 + replays(rows, first, blends, lanes))
        } else {
            0
        }
    };
    let Contraction {
        point: lanes,
        du,
        dv,
        constant,
        first_pole,
    } = contraction;
    let weight = lanes.sum[3];
    if !weight.is_normal() {
        return None;
    }
    let corner = [first_pole.x, first_pole.y, first_pole.z];
    // Each vector is accepted as a whole: the rounding bound of every
    // coordinate that varies stays below `2^-40` of the largest coordinate.
    let accepted = |values: [f64; 3], scales: [f64; 3]| {
        let largest = values
            .iter()
            .fold(0.0_f64, |largest, value| largest.max(value.abs()));
        let scale = scales
            .iter()
            .fold(0.0_f64, |scale, value| scale.max(*value));
        largest >= acceptance * scale
    };
    let mut point = [0.0; 3];
    let mut point_scales = [0.0; 3];
    for axis in 0..3 {
        if constant[axis] {
            point[axis] = corner[axis];
        } else {
            point[axis] = lanes.sum[axis] / weight;
            point_scales[axis] = lanes.magnitude[axis] / weight;
        }
    }
    if !accepted(point, point_scales) {
        return None;
    }
    let point = FiniteReal::array(point)?;
    let point_work = u_basis.value_work()
        + v_basis.value_work()
        + lane_work(&lanes, [u_basis.values(), v_basis.values()]);
    let first_order = if FIRST {
        let partial = |derivative: &Lanes| -> Option<[FiniteReal; 3]> {
            let mut partial = [0.0; 3];
            let mut scales = [0.0; 3];
            for axis in 0..3 {
                if constant[axis] {
                    continue;
                }
                let numerator = derivative.sum[axis] - point[axis].get() * derivative.sum[3];
                partial[axis] = numerator / weight;
                scales[axis] = (derivative.magnitude[axis]
                    + point_scales[axis] * derivative.magnitude[3])
                    / weight;
            }
            accepted(partial, scales).then_some(())?;
            FiniteReal::array(partial)
        };
        match (partial(&du), partial(&dv)) {
            (Some(du_lanes), Some(dv_lanes)) => {
                let work = u_basis.slope_work()
                    + v_basis.slope_work()
                    + lane_work(&du, [u_basis.slopes(), v_basis.values()])
                    + lane_work(&dv, [u_basis.values(), v_basis.slopes()]);
                Some(([du_lanes, dv_lanes], work))
            }
            _ => None,
        }
    } else {
        None
    };
    Some(SurfaceLanes {
        bases: *bases,
        point,
        point_work,
        first: first_order,
    })
}

#[cfg(test)]
mod tests;
