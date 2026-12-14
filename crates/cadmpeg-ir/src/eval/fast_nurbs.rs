// SPDX-License-Identifier: Apache-2.0
//! Separable binary64 evaluation of NURBS surface and curve points and
//! partials.
//!
//! The basis values and derivative bases are the ones [`super::basis`] forms,
//! bit for bit. The poles, less one reference pole, are contracted one
//! parameter direction at a time in plain binary64 (`v`, then `u` for a
//! surface), so each pole is read once for the point and every partial. The
//! reference pole is
//! the one with the largest blend, so the terms scale with the size of the
//! local patch and not with its distance from the origin. Every operation is
//! a plain `+`, `-`, `*` or `/` in a fixed order, so the result is the same
//! on every target.
//!
//! The point and each first partial or tangent are accepted only where the rounding
//! bound of this pass stays below `2^-40` of the vector's largest
//! coordinate: that coordinate must be at least `n * 2^-13` times the
//! largest sum of term magnitudes, with `n` the rounding count of the pass.
//! The three second partials are accepted together, against the largest
//! coordinate of any of them, so a partial that vanishes beside the others,
//! such as the mixed partial of a ruled patch, does not refuse them. An
//! accepted vector is then within `2^-40` of that coordinate of the rational
//! evaluation over the same basis in exact arithmetic.
//! Otherwise the evaluation states no value here, and the caller takes the
//! exact path.
//!
//! The work an evaluation reports is the work the exact path charges for the
//! same evaluation, including the replays of its binary64 lane pass, so a
//! caller that pays it at once leaves every budget as the exact path does.

use super::basis::{bspline_span_counting, bspline_span_hinted};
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

/// Support through cubic degree.
const CUBIC_SUPPORT: usize = 4;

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
/// `2^-40` relative bound.
const ACCEPTANCE_UNIT: f64 = f64::from_bits((1023 - 13) << 52);

/// The point of a surface evaluation, its first partials along `u` and `v`
/// and its second partials along `uu`, `uv` and `vv`, as indices into the
/// sums of one contraction.
const POINT: usize = 0;
const DU: usize = 1;
const DV: usize = 2;
const DUU: usize = 3;
const DUV: usize = 4;
const DVV: usize = 5;
const SUMS: usize = 6;

/// The derivative levels along `u` and `v` that blend each sum.
const LEVELS: [[usize; 2]; SUMS] = [[0, 0], [1, 0], [0, 1], [2, 0], [1, 1], [0, 2]];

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

/// One parameter direction's span, basis values and derivative bases at a
/// parameter, as [`super::basis`] forms them.
#[derive(Clone, Copy)]
struct AxisBasis<const N: usize> {
    span: usize,
    degree: usize,
    /// The steps of the span search.
    steps: usize,
    /// The basis values, then its first and second derivatives through the
    /// order asked for.
    levels: [[f64; N]; 3],
}

const BASIS_MIN_BITS: u64 = BASIS_RANGE[0].to_bits();
const BASIS_MAX_BITS: u64 = BASIS_RANGE[1].to_bits();

#[inline]
fn in_basis_range_or_zero(value: f64) -> bool {
    let abs_bits = value.to_bits() & 0x7fff_ffff_ffff_ffff;
    abs_bits == 0 || (BASIS_MIN_BITS..=BASIS_MAX_BITS).contains(&abs_bits)
}

/// Fill a fresh basis at `t` with derivatives through `ORDER`, or `None`
/// without space for its support, without a span, or with a recurrence
/// term outside the normal range.
impl<const N: usize> AxisBasis<N> {
    const EMPTY: Self = Self {
        span: 0,
        degree: 0,
        steps: 0,
        levels: [[0.0; N]; 3],
    };

    #[inline]
    fn fill<const ORDER: usize>(
        &mut self,
        knots: &[f64],
        degree: usize,
        count: usize,
        t: f64,
        span_hint: Option<usize>,
        charged: bool,
    ) -> Option<()> {
        if degree >= N {
            return None;
        }
        let mut steps = 0;
        let span = if charged {
            bspline_span_counting(knots, degree, count, t, &mut steps)?
        } else {
            bspline_span_hinted(knots, degree, count, t, span_hint)?
        };
        let window = knots.get(span.checked_sub(degree)?..=span.checked_add(degree + 1)?)?;
        let [values, slopes, curvatures] = &mut self.levels;
        match degree {
            0 => {
                values[0] = 1.0;
                if ORDER >= 1 {
                    slopes[0] = 0.0;
                }
                if ORDER >= 2 {
                    curvatures[0] = 0.0;
                }
                self.span = span;
                self.degree = 0;
                self.steps = steps;
                return Some(());
            }
            1 => {
                let right0 = window[2] - t;
                let left0 = t - window[1];
                let denom = right0 + left0;
                if !right0.is_finite() || !left0.is_finite() || !denom.is_finite() {
                    return None;
                }
                if ORDER >= 1 {
                    slopes[0] = 1.0;
                }
                if ORDER >= 2 {
                    curvatures[0] = 0.0;
                    curvatures[1] = 0.0;
                }
                let [right_term, left_term] = if denom == 0.0 {
                    [0.0; 2]
                } else {
                    let ratio = 1.0 / denom;
                    if !ratio.is_finite() || ratio.abs() <= f64::MIN_POSITIVE {
                        return None;
                    }
                    [
                        normal_product(ratio, right0)?,
                        normal_product(ratio, left0)?,
                    ]
                };
                values[0] = right_term;
                values[1] = left_term;
                if ORDER >= 1 {
                    differentiate_window_const::<1>(window, slopes)?;
                }
            }
            2 => {
                let right_d = [window[3] - t, window[4] - t];
                let left_d = [t - window[2], t - window[1]];
                if !right_d[0].is_finite()
                    || !right_d[1].is_finite()
                    || !left_d[0].is_finite()
                    || !left_d[1].is_finite()
                {
                    return None;
                }
                values[0] = 1.0;
                if ORDER >= 2 {
                    curvatures[0] = 1.0;
                }
                cox_de_boor_step(values, &right_d, &left_d, 1)?;
                if ORDER >= 1 {
                    slopes[0] = values[0];
                    slopes[1] = values[1];
                }
                cox_de_boor_step(values, &right_d, &left_d, 2)?;
                if ORDER >= 1 {
                    differentiate_window_const::<2>(window, slopes)?;
                }
                if ORDER >= 2 {
                    differentiate_window_const::<1>(&window[1..], curvatures)?;
                    differentiate_window_const::<2>(window, curvatures)?;
                }
            }
            3 => {
                let right_d = [window[4] - t, window[5] - t, window[6] - t];
                let left_d = [t - window[3], t - window[2], t - window[1]];
                if !right_d[0].is_finite()
                    || !right_d[1].is_finite()
                    || !right_d[2].is_finite()
                    || !left_d[0].is_finite()
                    || !left_d[1].is_finite()
                    || !left_d[2].is_finite()
                {
                    return None;
                }
                values[0] = 1.0;
                cox_de_boor_step(values, &right_d, &left_d, 1)?;
                if ORDER >= 2 {
                    curvatures[0] = values[0];
                    curvatures[1] = values[1];
                }
                cox_de_boor_step(values, &right_d, &left_d, 2)?;
                if ORDER >= 1 {
                    slopes[0] = values[0];
                    slopes[1] = values[1];
                    slopes[2] = values[2];
                }
                cox_de_boor_step(values, &right_d, &left_d, 3)?;
                if ORDER >= 1 {
                    differentiate_window_const::<3>(window, slopes)?;
                }
                if ORDER >= 2 {
                    differentiate_window_const::<2>(&window[1..], curvatures)?;
                    differentiate_window_const::<3>(window, curvatures)?;
                }
            }
            _ => {
                let mut right_d = [0.0; N];
                let mut left_d = [0.0; N];
                for r in 0..degree {
                    let right = window[degree + 1 + r] - t;
                    let left = t - window[degree - r];
                    if !right.is_finite() || !left.is_finite() {
                        return None;
                    }
                    right_d[r] = right;
                    left_d[r] = left;
                }
                values[0] = 1.0;
                for j in 1..=degree {
                    if ORDER >= 1 && j == degree {
                        *slopes = *values;
                    }
                    if ORDER >= 2 && j + 1 == degree {
                        *curvatures = *values;
                    }
                    cox_de_boor_step(values, &right_d, &left_d, j)?;
                }
                if ORDER >= 1 {
                    differentiate_window(window, degree, slopes)?;
                }
                if ORDER >= 2 {
                    differentiate_window(&window[1..], degree - 1, curvatures)?;
                    differentiate_window(window, degree, curvatures)?;
                }
            }
        }
        self.span = span;
        self.degree = degree;
        self.steps = steps;
        let max_level = if ORDER >= 2 { 2 } else { ORDER };
        for level in &self.levels[..=max_level] {
            for &value in &level[..=degree] {
                if !in_basis_range_or_zero(value) {
                    return None;
                }
            }
        }
        Some(())
    }

    fn values(&self) -> &[f64] {
        self.level(0)
    }

    fn level(&self, level: usize) -> &[f64] {
        &self.levels[level][..=self.degree]
    }

    /// The first pole this basis blends.
    fn first(&self) -> usize {
        self.span - self.degree
    }

    /// The local pole with the largest basis value.
    fn largest(&self) -> usize {
        let values = self.values();
        (1..values.len()).fold(0, |largest, local| {
            if values[local].abs() > values[largest].abs() {
                local
            } else {
                largest
            }
        })
    }

    /// The work of the exact path's span search, basis and finite check.
    fn value_work(&self) -> usize {
        let support = self.degree + 1;
        self.steps + basis_work(self.degree) + if support > 2 { support } else { 0 }
    }

    /// The work of the exact path's first derivative basis.
    fn slope_work(&self) -> usize {
        slope_work(self.degree)
    }

    /// The work of the exact path's second derivative basis.
    fn curvature_work(&self) -> usize {
        match self.degree {
            0 | 1 => 0,
            degree => slope_work(degree - 1) + degree + 1,
        }
    }
}

#[inline]
fn cox_de_boor_step(values: &mut [f64], right_d: &[f64], left_d: &[f64], j: usize) -> Option<()> {
    let mut saved = 0.0;
    for r in 0..j {
        let value = values[r];
        let right = right_d[r];
        let left = left_d[j - 1 - r];
        let denominator = right + left;
        if !denominator.is_finite() {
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
    Some(())
}

/// Replace the basis one degree below `DEGREE` with the derivative
/// basis over the sliced knot window `[span - DEGREE ..= span + DEGREE + 1]`.
#[inline]
fn differentiate_window_const<const DEGREE: usize>(
    window: &[f64],
    level: &mut [f64],
) -> Option<()> {
    let degree_real = f64_from_index(DEGREE)?;
    if !(window[DEGREE] - window[0]).is_finite()
        || !(window[2 * DEGREE + 1] - window[DEGREE + 1]).is_finite()
    {
        return None;
    }
    let mut left = 0.0;
    for local in 0..DEGREE {
        let denominator = window[DEGREE + 1 + local] - window[local + 1];
        if !denominator.is_finite() {
            return None;
        }
        let right = if denominator == 0.0 {
            0.0
        } else {
            degree_real * level[local] / denominator
        };
        level[local] = left - right;
        left = right;
    }
    level[DEGREE] = left;
    Some(())
}

/// Replace the basis one degree below `degree` with the derivative
/// basis over the sliced knot window `[span - degree ..= span + degree + 1]`.
fn differentiate_window(window: &[f64], degree: usize, level: &mut [f64]) -> Option<()> {
    let degree_real = f64_from_index(degree)?;
    if !(window[degree] - window[0]).is_finite()
        || !(window[2 * degree + 1] - window[degree + 1]).is_finite()
    {
        return None;
    }
    let mut left = 0.0;
    for local in 0..degree {
        let denominator = window[degree + 1 + local] - window[local + 1];
        if !denominator.is_finite() {
            return None;
        }
        let right = if denominator == 0.0 {
            0.0
        } else {
            degree_real * level[local] / denominator
        };
        level[local] = left - right;
        left = right;
    }
    level[degree] = left;
    Some(())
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

/// The work of the exact path's first derivative basis of `degree`.
fn slope_work(degree: usize) -> usize {
    match degree {
        0 => 1,
        degree => basis_work(degree - 1) + degree + 1,
    }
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
    let magnitude = value.abs().to_bits();
    (low.to_bits()..=high.to_bits()).contains(&magnitude)
}

/// A surface point with the partials of each order asked for that was
/// accepted with every order below it, and the work the exact path charges
/// for each.
pub(super) struct SurfaceLanes {
    pub(super) spans: [usize; 2],
    pub(super) point: [FiniteReal; 3],
    pub(super) point_work: usize,
    /// The partials along `u` and `v`.
    pub(super) first: Option<([[FiniteReal; 3]; 2], usize)>,
    /// The partials along `uu`, `uv` and `vv`.
    pub(super) second: Option<([[FiniteReal; 3]; 3], usize)>,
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
    fn add<const RATIONAL: bool>(&mut self, blend: f64, lanes: &Self) {
        let magnitude = blend.abs();
        for lane in 0..if RATIONAL { 4 } else { 3 } {
            self.sum[lane] += blend * lanes.sum[lane];
            self.magnitude[lane] += magnitude * lanes.magnitude[lane];
        }
    }

    /// These lanes, whose coordinates were taken less `reference`, with the
    /// reference added back: the lanes the exact path sums, with their
    /// magnitudes bounded from above.
    fn untranslated(&self, reference: [f64; 3]) -> Self {
        let mut lanes = *self;
        for (axis, reference) in reference.into_iter().enumerate() {
            lanes.sum[axis] += reference * self.sum[3];
            lanes.magnitude[axis] += reference.abs() * self.magnitude[3];
        }
        lanes
    }
}

/// Contract the poles local to `bases`, less the reference pole, through
/// the partials of `ORDER`, with that pole's coordinates. `None` states a
/// pole outside the grid or a weight or coordinate outside the accepted
/// ranges.
fn contract<P: GridPole, const RATIONAL: bool, const S: usize, const N: usize>(
    rows: &[Vec<P>],
    bases: &[AxisBasis<N>; 2],
) -> Option<([Lanes; S], [f64; 3])> {
    let [u_basis, v_basis] = bases;
    let columns = v_basis.first()..v_basis.first() + v_basis.degree + 1;
    let rows = rows.get(u_basis.first()..u_basis.first() + u_basis.degree + 1)?;
    let reference = rows
        .get(u_basis.largest())?
        .get(columns.start + v_basis.largest())?
        .point();
    let reference = [reference.x, reference.y, reference.z];
    let levels = if S == 1 {
        1
    } else if S == 3 {
        2
    } else {
        3
    };
    let mut sums = [Lanes::default(); S];
    // Unit weights still have rounded basis sums and derivative sums.
    // Form them once for the common row, in the same order as weighted poles.
    let mut unit = [Lanes::default(); 3];
    if !RATIONAL {
        for (level, lane) in unit.iter_mut().enumerate().take(levels) {
            for &value in v_basis.level(level) {
                lane.sum[3] += value;
                lane.magnitude[3] += value.abs();
            }
        }
    }
    let mut admitted = true;
    for (a, row) in rows.iter().enumerate() {
        let mut along = unit;
        for (b, pole) in row.get(columns.clone())?.iter().enumerate() {
            let point = pole.point();
            let weight = pole.weight();
            admitted &= weight > 0.0 && in_range(weight, WEIGHT_RANGE);
            let mut pole_lanes = Lanes::default();
            for (axis, coordinate) in [point.x, point.y, point.z].into_iter().enumerate() {
                admitted &= coordinate == 0.0 || in_range(coordinate, COORDINATE_RANGE);
                pole_lanes.sum[axis] = (coordinate - reference[axis]) * weight;
                pole_lanes.magnitude[axis] = pole_lanes.sum[axis].abs();
            }
            pole_lanes.sum[3] = weight;
            pole_lanes.magnitude[3] = weight;
            for (level, along) in along.iter_mut().enumerate().take(levels) {
                along.add::<RATIONAL>(v_basis.levels[level][b], &pole_lanes);
            }
        }
        for (sum, [u_level, v_level]) in sums.iter_mut().zip(LEVELS) {
            sum.add::<true>(u_basis.levels[u_level][a], &along[v_level]);
        }
    }
    admitted.then_some((sums, reference))
}

/// The replays the exact path's binary64 pass makes over the four lanes of
/// `lanes`, the sum of `terms`, each a pair of blends, a weight and a pole.
/// A lane whose sum settles by [`SETTLED`] is not replayed; any other lane
/// is decided by that pass, term by term, in one traversal of `terms`.
fn replays(
    terms: &(impl Iterator<Item = ([f64; 2], f64, [f64; 3])> + Clone),
    lanes: &Lanes,
) -> usize {
    let open = [0, 1, 2, 3].map(|lane| {
        let (sum, magnitude) = (lanes.sum[lane], lanes.magnitude[lane]);
        magnitude != 0.0 && sum.abs() < SETTLED * magnitude
    });
    if !open.contains(&true) {
        return 0;
    }
    let mut sums = [0.0_f64; 4];
    let mut largest = [0.0_f64; 4];
    for ([u_value, v_value], weight, point) in terms.clone() {
        if u_value == 0.0 || v_value == 0.0 {
            continue;
        }
        let blend = u_value * v_value * weight;
        for (lane, factor) in [point[0], point[1], point[2], 1.0].into_iter().enumerate() {
            if open[lane] {
                let term = blend * factor;
                sums[lane] += term;
                largest[lane] = largest[lane].max(term.abs());
            }
        }
    }
    (0..4)
        .filter(|&lane| {
            open[lane] && largest[lane] != 0.0 && sums[lane].abs() / largest[lane] < f64::EPSILON
        })
        .count()
}

/// The point of `surface`, with its partials through `ORDER`, at the
/// parameters `at`, which the caller has mapped into a periodic domain.
/// `charged` states an admission that counts work steps. `None` states a
/// point that the exact path decides.
#[inline]
pub(super) fn surface_lanes<const ORDER: usize>(
    surface: &NurbsSurface,
    at: [f64; 2],
    charged: bool,
) -> Option<SurfaceLanes> {
    surface_lanes_hinted::<ORDER>(surface, at, None, charged)
}

pub(super) fn surface_lanes_hinted<const ORDER: usize>(
    surface: &NurbsSurface,
    at: [f64; 2],
    span_hints: Option<[usize; 2]>,
    charged: bool,
) -> Option<SurfaceLanes> {
    if surface.u_degree() <= 3 && surface.v_degree() <= 3 {
        surface_with_support::<ORDER, CUBIC_SUPPORT>(surface, at, span_hints, charged)
    } else {
        surface_with_support::<ORDER, INLINE_SUPPORT>(surface, at, span_hints, charged)
    }
}

#[inline]
fn surface_bases<const ORDER: usize, const N: usize>(
    surface: &NurbsSurface,
    at: [f64; 2],
    bases: &mut [AxisBasis<N>; 2],
    span_hints: Option<[usize; 2]>,
    charged: bool,
) -> Option<()> {
    bases[0].fill::<ORDER>(
        surface.u_knots(),
        usize::try_from(surface.u_degree()).ok()?,
        surface.u_count(),
        at[0],
        span_hints.map(|h| h[0]),
        charged,
    )?;
    bases[1].fill::<ORDER>(
        surface.v_knots(),
        usize::try_from(surface.v_degree()).ok()?,
        surface.v_count(),
        at[1],
        span_hints.map(|h| h[1]),
        charged,
    )
}

fn surface_with_support<const ORDER: usize, const N: usize>(
    surface: &NurbsSurface,
    at: [f64; 2],
    span_hints: Option<[usize; 2]>,
    charged: bool,
) -> Option<SurfaceLanes> {
    let mut bases = [AxisBasis::<N>::EMPTY; 2];
    surface_bases::<ORDER, N>(surface, at, &mut bases, span_hints, charged)?;
    match ORDER {
        0 => grid::<1, N>(surface, &bases, charged),
        1 => grid::<3, N>(surface, &bases, charged),
        _ => grid::<6, N>(surface, &bases, charged),
    }
}

#[inline]
fn grid<const S: usize, const N: usize>(
    surface: &NurbsSurface,
    bases: &[AxisBasis<N>; 2],
    charged: bool,
) -> Option<SurfaceLanes> {
    match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => grid_lanes::<_, false, S, N>(rows, bases, charged),
        NurbsPoleGrid::Rational { rows } => grid_lanes::<_, true, S, N>(rows, bases, charged),
    }
}

/// The partials of a contraction and the sums of their term magnitudes over
/// the weight, by sum.
struct Partials<const S: usize> {
    values: [[f64; 3]; S],
    scales: [[f64; 3]; S],
}

impl<const S: usize> Partials<S> {
    /// The point less the reference and the partials of `sums`. Each partial
    /// subtracts the weight derivatives times the lower orders, in the order
    /// [`super::rational::Homogeneous::project`] subtracts them.
    fn of<const RATIONAL: bool>(sums: &[Lanes; S], order: usize) -> Self {
        let weight = sums[POINT].sum[3];
        let weights = sums.map(|lanes| lanes.sum[3]);
        let weight_scales = sums.map(|lanes| lanes.magnitude[3]);
        let unit = !RATIONAL && weight == 1.0 && weights[1..].iter().all(|&w| w == 0.0);
        let mut values = [[0.0; 3]; S];
        let mut scales = [[0.0; 3]; S];
        // A partial is its numerator over the weight; its bound adds the
        // weight's bound times the partial.
        let mut quotient = |sum: usize, axis: usize, numerator: f64, scale: f64| {
            let value = if unit { numerator } else { numerator / weight };
            values[sum][axis] = value;
            let bound = scale + value.abs() * weight_scales[POINT];
            scales[sum][axis] = if unit { bound } else { bound / weight.abs() };
            (value, scales[sum][axis])
        };
        for axis in 0..3 {
            let lanes = sums.map(|lanes| lanes.sum[axis]);
            let magnitudes = sums.map(|lanes| lanes.magnitude[axis]);
            let point = quotient(POINT, axis, lanes[POINT], magnitudes[POINT]);
            if order == 0 {
                continue;
            }
            let mut first = [point; S];
            for sum in [DU, DV] {
                first[sum] = quotient(
                    sum,
                    axis,
                    lanes[sum] - weights[sum] * point.0,
                    magnitudes[sum] + weight_scales[sum] * point.1,
                );
            }
            if order == 1 {
                continue;
            }
            for (sum, corrections) in [
                (DUU, [[DU, DU], [DU, DU]]),
                (DUV, [[DU, DV], [DV, DU]]),
                (DVV, [[DV, DV], [DV, DV]]),
            ] {
                let [[left_weight, left], [right_weight, right]] = corrections;
                quotient(
                    sum,
                    axis,
                    lanes[sum]
                        - weights[sum] * point.0
                        - weights[left_weight] * first[left].0
                        - weights[right_weight] * first[right].0,
                    magnitudes[sum]
                        + weight_scales[sum] * point.1
                        + weight_scales[left_weight] * first[left].1
                        + weight_scales[right_weight] * first[right].1,
                );
            }
        }
        Self { values, scales }
    }

    /// The vectors of `sums` where they are accepted together.
    fn accepted<const N: usize>(
        &self,
        sums: [usize; N],
        acceptance: f64,
    ) -> Option<[[FiniteReal; 3]; N]> {
        let values = sums.map(|sum| self.values[sum]);
        if !accepted(&values, &sums.map(|sum| self.scales[sum]), acceptance) {
            return None;
        }
        let mut vectors = [[FiniteReal::ZERO; 3]; N];
        for (vector, values) in vectors.iter_mut().zip(values) {
            *vector = FiniteReal::array(values)?;
        }
        Some(vectors)
    }
}

/// Whether the rounding bounds of `vectors`, `scales` before the acceptance
/// ratio, stay below `2^-40` of the largest coordinate of any of them.
fn accepted(vectors: &[[f64; 3]], scales: &[[f64; 3]], acceptance: f64) -> bool {
    let largest = vectors
        .iter()
        .flatten()
        .fold(0.0_f64, |largest, value| largest.max(value.abs()));
    let scale = scales
        .iter()
        .flatten()
        .fold(0.0_f64, |scale, value| scale.max(*value));
    largest >= acceptance * scale
}

/// The point, `reference` plus the offset of `partials`, where it is
/// accepted.
fn accepted_point<const S: usize>(
    reference: [f64; 3],
    partials: &Partials<S>,
    acceptance: f64,
) -> Option<[FiniteReal; 3]> {
    let offset = partials.values[POINT];
    let point = [0, 1, 2].map(|axis| reference[axis] + offset[axis]);
    accepted(&[point], &[partials.scales[POINT]], acceptance).then_some(())?;
    FiniteReal::array(point)
}

fn grid_lanes<P: GridPole, const RATIONAL: bool, const S: usize, const N: usize>(
    rows: &[Vec<P>],
    bases: &[AxisBasis<N>; 2],
    charged: bool,
) -> Option<SurfaceLanes> {
    let (sums, reference) = contract::<P, RATIONAL, S, N>(rows, bases)?;
    if !sums[POINT].sum[3].is_normal() {
        return None;
    }
    let [u_basis, v_basis] = bases;
    let terms = (u_basis.degree + 1) * (v_basis.degree + 1);
    let acceptance = f64_from_index(2 * (u_basis.degree + v_basis.degree) + 30)? * ACCEPTANCE_UNIT;
    let first_pole = [u_basis.first(), v_basis.first()];
    let sum_work = |sum: usize| {
        if !charged {
            return 0;
        }
        let [u_level, v_level] = LEVELS[sum];
        let [u_values, v_values] = [u_basis.level(u_level), v_basis.level(v_level)];
        let grid = rows[first_pole[0]..]
            .iter()
            .zip(u_values)
            .flat_map(|(row, &u_value)| {
                row[first_pole[1]..]
                    .iter()
                    .zip(v_values)
                    .map(move |(pole, &v_value)| {
                        let point = pole.point();
                        (
                            [u_value, v_value],
                            pole.weight(),
                            [point.x, point.y, point.z],
                        )
                    })
            });
        terms * (5 + replays(&grid, &sums[sum].untranslated(reference)))
    };
    let partials = Partials::of::<RATIONAL>(
        &sums,
        if S == 1 {
            0
        } else if S == 3 {
            1
        } else {
            2
        },
    );
    let point = accepted_point(reference, &partials, acceptance)?;
    let point_work = u_basis.value_work() + v_basis.value_work() + sum_work(POINT);
    let first = if S >= 3 {
        partials
            .accepted([DU], acceptance)
            .zip(partials.accepted([DV], acceptance))
            .map(|([du], [dv])| {
                let work =
                    u_basis.slope_work() + v_basis.slope_work() + sum_work(DU) + sum_work(DV);
                ([du, dv], work)
            })
    } else {
        None
    };
    let second = match (S == 6, &first) {
        (true, Some(_)) => partials.accepted([DUU, DUV, DVV], acceptance).map(|lanes| {
            let work = u_basis.curvature_work()
                + v_basis.curvature_work()
                + sum_work(DUU)
                + sum_work(DUV)
                + sum_work(DVV);
            (lanes, work)
        }),
        _ => None,
    };
    Some(SurfaceLanes {
        spans: [u_basis.span, v_basis.span],
        point,
        point_work,
        first,
        second,
    })
}

/// A curve point with its tangent where asked for and accepted, and the
/// work the exact path charges for each evaluation.
pub(super) struct CurveLanes {
    pub(super) point: [FiniteReal; 3],
    pub(super) point_work: usize,
    /// The tangent, with the work of the exact path's tangent evaluation,
    /// which forms the point again.
    pub(super) tangent: Option<([FiniteReal; 3], usize)>,
}

/// The point of a possibly-rational B-spline of `degree` over `count`
/// poles that `pole` and `weight` hand out, with its tangent through
/// `ORDER`, at `t`. `charged` states an admission that counts work steps.
/// `None` states a point that the exact path decides.
#[inline]
pub(super) fn curve_lanes<const ORDER: usize>(
    degree: usize,
    knots: &[f64],
    count: usize,
    pole: impl Fn(usize) -> Option<FinitePoint3>,
    weight: impl Fn(usize) -> Option<f64>,
    t: f64,
    charged: bool,
) -> Option<CurveLanes> {
    if degree < CUBIC_SUPPORT {
        curve_with_support::<ORDER, CUBIC_SUPPORT>(degree, knots, count, pole, weight, t, charged)
    } else {
        curve_with_support::<ORDER, INLINE_SUPPORT>(degree, knots, count, pole, weight, t, charged)
    }
}

fn curve_with_support<const ORDER: usize, const N: usize>(
    degree: usize,
    knots: &[f64],
    count: usize,
    pole: impl Fn(usize) -> Option<FinitePoint3>,
    weight: impl Fn(usize) -> Option<f64>,
    t: f64,
    charged: bool,
) -> Option<CurveLanes> {
    let mut basis = AxisBasis::<N>::EMPTY;
    basis.fill::<ORDER>(knots, degree, count, t, None, charged)?;
    let support = degree + 1;
    let mut points = [[0.0; 3]; N];
    let mut weights = [0.0; N];
    let mut admitted = true;
    for local in 0..support {
        let point = pole(basis.first() + local)?;
        let weight = weight(basis.first() + local).unwrap_or(1.0);
        admitted &= weight > 0.0 && in_range(weight, WEIGHT_RANGE);
        points[local] = [point.x, point.y, point.z];
        for coordinate in points[local] {
            admitted &= coordinate == 0.0 || in_range(coordinate, COORDINATE_RANGE);
        }
        weights[local] = weight;
    }
    if !admitted {
        return None;
    }
    let reference = points[basis.largest()];
    let mut sums = [Lanes::default(); SUMS];
    for local in 0..support {
        let mut pole_lanes = Lanes::default();
        for axis in 0..3 {
            pole_lanes.sum[axis] = (points[local][axis] - reference[axis]) * weights[local];
            pole_lanes.magnitude[axis] = pole_lanes.sum[axis].abs();
        }
        pole_lanes.sum[3] = weights[local];
        pole_lanes.magnitude[3] = weights[local];
        sums[POINT].add::<true>(basis.levels[0][local], &pole_lanes);
        if ORDER >= 1 {
            sums[DU].add::<true>(basis.levels[1][local], &pole_lanes);
        }
    }
    if !sums[POINT].sum[3].is_normal() {
        return None;
    }
    let acceptance = f64_from_index(2 * degree + 30)? * ACCEPTANCE_UNIT;
    // The exact path sizes a sum by its terms when there are more than two.
    let sized = if support > 2 { support } else { 0 };
    let sum_work = |sum: usize, level: usize| {
        if !charged || sized == 0 {
            return 0;
        }
        let terms = (0..support).map(|local| {
            (
                [basis.levels[level][local], 1.0],
                weights[local],
                points[local],
            )
        });
        sized * (5 + replays(&terms, &sums[sum].untranslated(reference)))
    };
    let partials = Partials::of::<true>(&sums, ORDER.min(1));
    let point = accepted_point(reference, &partials, acceptance)?;
    let point_work = basis.value_work() + sum_work(POINT, 0);
    let tangent = if ORDER >= 1 {
        partials.accepted([DU], acceptance).map(|[tangent]| {
            let work = point_work + basis.slope_work() + sized + sum_work(DU, 1);
            (tangent, work)
        })
    } else {
        None
    };
    Some(CurveLanes {
        point,
        point_work,
        tangent,
    })
}

#[cfg(test)]
mod tests;
