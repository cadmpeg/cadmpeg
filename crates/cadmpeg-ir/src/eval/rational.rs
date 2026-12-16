// SPDX-License-Identifier: Apache-2.0
//! Homogeneous sums and quotient derivatives with an extended exponent range.
use super::admission::EvaluationRefusal;
use super::decode;
use crate::geometry::nurbs::{NurbsPoleGrid, WeightedPole3};
use crate::math::sum::{
    scaled_finite, separable_product_sum, ExactSignedSum, LaneProductSums, LaneSum, ScaledValue,
};
use crate::scalar::FiniteReal;
use crate::units::FinitePoint3;

/// Cloneable pole traversal. Admission precedes each input-dependent advance.
#[derive(Clone)]
struct SumTerms<'scratch, 'ctx, 'arena, I> {
    terms: I,
    scratch: &'scratch decode::Scratch<'ctx, 'arena>,
    input_sized: bool,
    /// The work steps this traversal has charged.
    charged: usize,
}

impl<I: Iterator> Iterator for SumTerms<'_, '_, '_, I> {
    type Item = I::Item;

    fn next(&mut self) -> Option<Self::Item> {
        if self.input_sized {
            // An exhausted traversal charges no step for its end.
            if self.terms.size_hint().1 == Some(0) {
                return None;
            }
            self.scratch.work(1)?;
            self.charged += 1;
        }
        self.terms.next()
    }
}

/// Charge a traversal of the terms that a shared traversal has already made:
/// `work` steps, the count one traversal charged.
fn charge_traversal(
    scratch: &decode::Scratch<'_, '_>,
    work: usize,
) -> Result<(), EvaluationRefusal> {
    if work > 0 {
        // A refused charge is recorded in `scratch`, which `unless_refused`
        // states.
        scratch.work(work);
    }
    scratch.unless_refused()
}

#[derive(Clone, Copy)]
pub(super) struct Homogeneous {
    values: [Option<ScaledValue>; 4],
    constant: [Option<FiniteReal>; 3],
}

impl Homogeneous {
    #[inline]
    pub(super) const fn zero() -> Self {
        Self {
            values: [None; 4],
            constant: [None; 3],
        }
    }

    #[inline]
    pub(super) const fn with_weight(weight: ScaledValue) -> Self {
        Self {
            values: [None, None, None, Some(weight)],
            constant: [None; 3],
        }
    }

    #[inline]
    pub(super) const fn has_weight(self) -> bool {
        self.values[3].is_some()
    }

    /// The exact zero sum over `work` pole steps, charged at once when
    /// `work` is `Some` and the slice can pay `5 * work`.
    pub(super) fn zero_charged(
        scratch: &decode::Scratch<'_, '_>,
        work: Option<usize>,
    ) -> Option<Self> {
        if let Some(traversal_work) = work {
            let total = traversal_work.checked_mul(5)?;
            if !scratch.can_pay(total) {
                return None;
            }
            if total > 0 {
                scratch.work(total)?;
            }
        }
        Some(Self::zero())
    }

    /// The four lanes are summed as `product_sum` sums each, and a constant
    /// coordinate is one every term with a nonzero blend shares.
    ///
    /// One traversal forms the f64 pass of every lane and the constant
    /// coordinates; a lane that `product_sum` would replay is replayed through
    /// the exact accumulator. Work is charged as for one traversal per lane,
    /// one per replay and one for the constant coordinates, in that order, so
    /// the budget and the point of any refusal do not depend on how the
    /// traversals are shared.
    ///
    /// An admission without a work slice charges nothing, and no step of the
    /// sum records a refusal or changes the session's, so the refusal it
    /// holds on entry is the one every check would find. It is checked once,
    /// before the terms are read.
    pub(super) fn sum(
        scratch: &decode::Scratch<'_, '_>,
        terms: impl Iterator<Item = Option<([f64; 2], f64, FinitePoint3)>> + Clone,
    ) -> Result<Option<Self>, EvaluationRefusal> {
        let charged = scratch.admission.work_slice().is_some();
        let check = || {
            if charged {
                scratch.unless_refused()
            } else {
                Ok(())
            }
        };
        if !charged {
            scratch.unless_refused()?;
        }
        let input_sized = charged && terms.size_hint().1.is_none_or(|count| count > 2);
        if !super::charges_each_step() {
            if let Some(sum) = Self::sum_paid_at_once(scratch, terms.clone(), charged, input_sized)
            {
                return Ok(Some(sum));
            }
        }
        let terms = SumTerms {
            terms,
            scratch,
            input_sized,
            charged: 0,
        };
        let mut traversal = terms.clone();
        let mut lanes = LaneProductSums::<4>::default();
        let mut constant = [None; 3];
        let mut first = true;
        for term in traversal.by_ref() {
            // A missing pole or a factor that is not finite leaves the first
            // lane undefined, and `product_sum` stops there.
            let Some((basis, weight, point)) = term else {
                check()?;
                return Ok(None);
            };
            let shared = [basis[0], basis[1], weight];
            if lanes
                .add(shared, [point.x, point.y, point.z, 1.0])
                .is_none()
            {
                check()?;
                return Ok(None);
            }
            if basis.contains(&0.0) || weight == 0.0 {
                continue;
            }
            for (axis, coordinate) in point.coordinates().into_iter().enumerate() {
                if first {
                    constant[axis] = Some(coordinate);
                } else if constant[axis] != Some(coordinate) {
                    constant[axis] = None;
                }
            }
            first = false;
        }
        check()?;
        let traversal_work = traversal.charged;
        let mut values = [None; 4];
        for (axis, (value, lane)) in values.iter_mut().zip(lanes.finish()).enumerate() {
            if axis > 0 && charged {
                charge_traversal(scratch, traversal_work)?;
            }
            // `values` carries the same exact zero that `ExactSignedSum::finish`
            // and `add_scaled_product` state as `None`.
            *value = match lane {
                LaneSum::Settled(value) => value,
                LaneSum::Replay => {
                    let mut sum = ExactSignedSum::default();
                    for term in terms.clone() {
                        let Some((basis, weight, point)) = term else {
                            check()?;
                            return Ok(None);
                        };
                        sum.add_factors([
                            basis[0],
                            basis[1],
                            weight,
                            [point.x, point.y, point.z, 1.0][axis],
                        ]);
                    }
                    check()?;
                    sum.finish()
                }
            };
        }
        if charged {
            charge_traversal(scratch, traversal_work)?;
        }
        Ok(Some(Self { values, constant }))
    }

    /// [`Self::sum`] with its work paid in one charge: the sum when every
    /// term is present and finite and the slice can pay all the steps that
    /// the traversals of [`Self::sum`] charge. Every one of those charges then
    /// succeeds, so one charge of their total leaves the slice and its
    /// ancestors with the same remainders. Otherwise nothing is charged and
    /// `None` leaves the sum to [`Self::sum`].
    fn sum_paid_at_once(
        scratch: &decode::Scratch<'_, '_>,
        terms: impl Iterator<Item = Option<([f64; 2], f64, FinitePoint3)>> + Clone,
        charged: bool,
        input_sized: bool,
    ) -> Option<Self> {
        let mut traversal = terms.clone();
        let mut traversal_work = 0_usize;
        let mut pass = LanePass::default();
        loop {
            if input_sized {
                if traversal.size_hint().1 == Some(0) {
                    break;
                }
                traversal_work += 1;
            }
            let Some(term) = traversal.next() else {
                break;
            };
            let (basis, weight, point) = term?;
            if !basis[0].is_finite() || !basis[1].is_finite() || !weight.is_finite() {
                return None;
            }
            pass.add(basis, weight, point);
        }
        let work = if charged { Some(traversal_work) } else { None };
        pass.settle(scratch, work, &terms.flatten(), None)
    }

    /// [`Self::sum`] over the poles of `grid` local to a span: rows from
    /// `first[0]` blended by `values[0]` and columns from `first[1]` blended
    /// by `values[1]`, in `u`-major order. A pole outside the grid and a
    /// blend that is not finite leave `None`, with nothing charged, and so
    /// does a slice that cannot pay the work of [`Self::sum`] at once.
    pub(super) fn grid_sum(
        scratch: &decode::Scratch<'_, '_>,
        grid: &NurbsPoleGrid<FinitePoint3>,
        first: [usize; 2],
        values: [&[f64]; 2],
    ) -> Option<Self> {
        let [u_values, v_values] = values;
        let charged = scratch.admission.work_slice().is_some();
        if super::charges_each_step()
            || (!charged && scratch.refused().is_some())
            || u_values.is_empty()
            || v_values.is_empty()
            || !u_values
                .iter()
                .chain(v_values)
                .all(|value| value.is_finite())
        {
            return None;
        }
        let rows = first[0]..first[0].checked_add(u_values.len())?;
        let columns = first[1]..first[1].checked_add(v_values.len())?;
        let mut pass = LanePass::default();
        match grid {
            NurbsPoleGrid::Polynomial { rows: grid } => {
                let rows_slice = grid.get(rows)?;
                if u_values.iter().all(|&x| x == 0.0) || v_values.iter().all(|&x| x == 0.0) {
                    if rows_slice
                        .iter()
                        .any(|row| row.get(columns.clone()).is_none())
                    {
                        return None;
                    }
                    let work = if charged {
                        Some(u_values.len().checked_mul(v_values.len())?)
                    } else {
                        None
                    };
                    return Self::zero_charged(scratch, work);
                }
                for (row, &u_value) in rows_slice.iter().zip(u_values) {
                    let row = row.get(columns.clone())?;
                    if u_value == 0.0 {
                        continue;
                    }
                    for (&point, &v_value) in row.iter().zip(v_values) {
                        if v_value == 0.0 {
                            continue;
                        }
                        pass.add_polynomial(u_value, v_value, point);
                    }
                }
                let work = if charged {
                    Some(u_values.len().checked_mul(v_values.len())?)
                } else {
                    None
                };
                let (lanes, replays) = pass.finish_lanes();
                if let Some(traversal_work) = work {
                    let total = traversal_work.checked_mul(5 + replays)?;
                    if !scratch.can_pay(total) {
                        return None;
                    }
                    if total > 0 {
                        scratch.work(total)?;
                    }
                }
                Some(pass.settle_polynomial(lanes, rows_slice, columns, u_values, v_values))
            }
            NurbsPoleGrid::Rational { rows: grid } => {
                let rows_slice = grid.get(rows)?;
                if u_values.iter().all(|&x| x == 0.0) || v_values.iter().all(|&x| x == 0.0) {
                    if rows_slice
                        .iter()
                        .any(|row| row.get(columns.clone()).is_none())
                    {
                        return None;
                    }
                    let work = if charged {
                        Some(u_values.len().checked_mul(v_values.len())?)
                    } else {
                        None
                    };
                    return Self::zero_charged(scratch, work);
                }
                for (row, &u_value) in rows_slice.iter().zip(u_values) {
                    let row = row.get(columns.clone())?;
                    if u_value == 0.0 {
                        continue;
                    }
                    for (pole, &v_value) in row.iter().zip(v_values) {
                        if v_value == 0.0 {
                            continue;
                        }
                        pass.add([u_value, v_value], pole.weight.get(), pole.point);
                    }
                }
                let work = if charged {
                    Some(u_values.len().checked_mul(v_values.len())?)
                } else {
                    None
                };
                let (lanes, replays) = pass.finish_lanes();
                if let Some(traversal_work) = work {
                    let total = traversal_work.checked_mul(5 + replays)?;
                    if !scratch.can_pay(total) {
                        return None;
                    }
                    if total > 0 {
                        scratch.work(total)?;
                    }
                }
                Some(pass.settle_rational(lanes, rows_slice, columns, u_values, v_values))
            }
        }
    }

    /// Keep source weights when they remain normal. Otherwise choose one
    /// binary scale for the complete output net, preserving relative weights.
    pub(super) fn weights(
        scratch: &decode::Scratch<'_, '_>,
        values: &[Self],
    ) -> Result<Option<Vec<f64>>, EvaluationRefusal> {
        let result = (|| {
            scratch.work(0)?;
            for value in values {
                scratch.work(1)?;
                value.values[3]?;
            }
            let mut output = Vec::new();
            for value in values {
                scratch.work(1)?;
                let Some(weight) = value.values[3].and_then(|weight| weight.finite().ok()) else {
                    break;
                };
                scratch.work(std::mem::size_of::<f64>())?;
                output.push(weight.get());
            }
            if output.len() == values.len() {
                let mut normal = true;
                for value in &output {
                    scratch.work(1)?;
                    if !value.is_normal() {
                        normal = false;
                        break;
                    }
                }
                if normal {
                    return Some(output);
                }
            }
            let mut bounds: Option<(i32, i32)> = None;
            for value in values {
                scratch.work(1)?;
                let exponent = value.values[3]?.exponent();
                bounds = Some(match bounds {
                    Some((minimum, maximum)) => (minimum.min(exponent), maximum.max(exponent)),
                    None => (exponent, exponent),
                });
            }
            let (minimum, maximum) = bounds?;
            let normal_range = (maximum - 1023, minimum + 1021);
            let full_range = (maximum - 1024, minimum + 1073);
            let (lower, upper) = if normal_range.0 <= normal_range.1 {
                normal_range
            } else {
                full_range
            };
            if lower > upper {
                return None;
            }
            // Select the nearest exponent to zero that preserves the complete net.
            let exponent = if 0 < lower {
                lower
            } else if 0 > upper {
                upper
            } else {
                0
            };
            output.clear();
            for value in values {
                scratch.work(1)?;
                let weight = value.values[3]
                    .and_then(|weight| weight.rescale(exponent))
                    .map(FiniteReal::get)
                    .filter(|weight| *weight != 0.0)?;
                scratch.work(std::mem::size_of::<f64>())?;
                output.push(weight);
            }
            Some(output)
        })();
        scratch.unless_refused()?;
        Ok(result)
    }

    /// Subtract the specified weight derivatives, then divide by the base
    /// weight. Repeated corrections express second derivatives without first
    /// multiplying a possibly large first derivative by two.
    ///
    /// A zero base weight, and a correction outside the accumulator's range,
    /// leave no value. Each lane is its coordinate, or the signed infinity of
    /// a quotient that overflows.
    pub(super) fn project(
        self,
        base: Self,
        subtract: &[(Self, [FiniteReal; 3])],
    ) -> Option<[Result<FiniteReal, f64>; 3]> {
        let denominator = base.values[3]?;
        let mut lanes = [Ok(FiniteReal::ZERO); 3];
        for (axis, lane) in lanes.iter_mut().enumerate() {
            // A constant coordinate divides out exactly, including at f64::MAX.
            if subtract.is_empty() {
                if let Some(value) = self.constant[axis] {
                    *lane = Ok(value);
                    continue;
                }
            }
            let numerator = if subtract.is_empty() {
                self.values[axis]
            } else {
                match fast_project_numerator(self.values[axis], subtract, axis) {
                    LaneSum::Settled(fast) => fast,
                    LaneSum::Replay => {
                        let mut sum = ExactSignedSum::default();
                        sum.add_scaled_product(self.values[axis], FiniteReal::ONE)?;
                        for (weight, factor) in subtract {
                            sum.add_scaled_product(weight.values[3], factor[axis].negated())?;
                        }
                        sum.finish()
                    }
                }
            };
            *lane = numerator.map_or(Ok(FiniteReal::ZERO), |value| value.quotient(denominator));
        }
        Some(lanes)
    }
}

/// The traversal that [`Homogeneous::sum`] makes before its replays: the
/// f64 pass of every lane and the constant coordinates.
#[derive(Default)]
pub(super) struct LanePass {
    lanes: LaneProductSums<4>,
    constant: [Option<FiniteReal>; 3],
    started: bool,
}

impl LanePass {
    /// Add a term whose blends and weight are finite.
    #[inline]
    pub(super) fn add(&mut self, basis: [f64; 2], weight: f64, point: FinitePoint3) {
        self.lanes.add_finite(
            [basis[0], basis[1], weight],
            [point.x, point.y, point.z, 1.0],
        );
        self.record_constant(basis, weight, point);
    }

    /// Add a polynomial term (`weight == 1.0`) whose blends are finite.
    #[inline]
    pub(super) fn add_polynomial(&mut self, u_value: f64, v_value: f64, point: FinitePoint3) {
        self.lanes
            .add_finite([u_value, v_value], [point.x, point.y, point.z, 1.0]);
        self.record_constant([u_value, v_value], 1.0, point);
    }

    #[inline]
    fn record_constant(&mut self, basis: [f64; 2], weight: f64, point: FinitePoint3) {
        if self.started && self.constant.iter().all(Option::is_none) {
            return;
        }
        if basis.contains(&0.0) || weight == 0.0 {
            return;
        }
        for (axis, coordinate) in point.coordinates().into_iter().enumerate() {
            if !self.started {
                self.constant[axis] = Some(coordinate);
            } else if self.constant[axis] != Some(coordinate) {
                self.constant[axis] = None;
            }
        }
        self.started = true;
    }

    pub(super) fn finish_lanes(&self) -> ([LaneSum; 4], usize) {
        let lanes = self.lanes.finish();
        let replays = lanes
            .iter()
            .filter(|lane| matches!(lane, LaneSum::Replay))
            .count();
        (lanes, replays)
    }

    pub(super) fn settle_polynomial(
        &self,
        lanes: [LaneSum; 4],
        rows_slice: &[Vec<FinitePoint3>],
        columns: std::ops::Range<usize>,
        u_values: &[f64],
        v_values: &[f64],
    ) -> Homogeneous {
        let mut values = [None; 4];
        for (axis, (value, lane)) in values.iter_mut().zip(lanes).enumerate() {
            *value = match lane {
                LaneSum::Settled(value) => value,
                LaneSum::Replay => {
                    let shared = if axis == 3 {
                        Some(1.0)
                    } else {
                        self.constant[axis].map(FiniteReal::get)
                    };
                    let separated = shared.map_or(LaneSum::Replay, |s| {
                        separable_product_sum(u_values, v_values, s)
                    });
                    if let LaneSum::Settled(value) = separated {
                        value
                    } else {
                        let mut sum = ExactSignedSum::default();
                        for (row, &u_value) in rows_slice.iter().zip(u_values) {
                            if u_value == 0.0 {
                                continue;
                            }
                            for (&point, &v_value) in row[columns.clone()].iter().zip(v_values) {
                                if v_value == 0.0 {
                                    continue;
                                }
                                let coord = [point.x, point.y, point.z, 1.0][axis];
                                sum.add_factors([u_value, v_value, coord]);
                            }
                        }
                        sum.finish()
                    }
                }
            };
        }
        Homogeneous {
            values,
            constant: self.constant,
        }
    }

    pub(super) fn settle_rational(
        &self,
        lanes: [LaneSum; 4],
        rows_slice: &[Vec<WeightedPole3<FinitePoint3>>],
        columns: std::ops::Range<usize>,
        u_values: &[f64],
        v_values: &[f64],
    ) -> Homogeneous {
        let mut values = [None; 4];
        for (axis, (value, lane)) in values.iter_mut().zip(lanes).enumerate() {
            *value = match lane {
                LaneSum::Settled(value) => value,
                LaneSum::Replay => {
                    let mut sum = ExactSignedSum::default();
                    for (row, &u_value) in rows_slice.iter().zip(u_values) {
                        if u_value == 0.0 {
                            continue;
                        }
                        for (pole, &v_value) in row[columns.clone()].iter().zip(v_values) {
                            if v_value == 0.0 {
                                continue;
                            }
                            let coord = [pole.point.x, pole.point.y, pole.point.z, 1.0][axis];
                            sum.add_factors([u_value, v_value, pole.weight.get(), coord]);
                        }
                    }
                    sum.finish()
                }
            };
        }
        Homogeneous {
            values,
            constant: self.constant,
        }
    }

    /// The sum, when the slice can pay at once the steps [`Homogeneous::sum`]
    /// charges: one traversal of `traversal_work` steps for each lane, one
    /// for each replay and one for the constant coordinates. `None` for
    /// `traversal_work` states an admission that charges nothing. `terms`
    /// are the terms again, for the replays.
    fn settle(
        self,
        scratch: &decode::Scratch<'_, '_>,
        traversal_work: Option<usize>,
        terms: &(impl Iterator<Item = ([f64; 2], f64, FinitePoint3)> + Clone),
        separable: Option<[&[f64]; 2]>,
    ) -> Option<Homogeneous> {
        let lanes = self.lanes.finish();
        if let Some(traversal_work) = traversal_work {
            let replays = lanes
                .iter()
                .filter(|lane| matches!(lane, LaneSum::Replay))
                .count();
            let work = traversal_work.checked_mul(5 + replays)?;
            if !scratch.can_pay(work) {
                return None;
            }
            if work > 0 {
                scratch.work(work)?;
            }
        }
        let mut values = [None; 4];
        for (axis, (value, lane)) in values.iter_mut().zip(lanes).enumerate() {
            *value = match lane {
                LaneSum::Settled(value) => value,
                LaneSum::Replay => {
                    let shared = if axis == 3 {
                        Some(1.0)
                    } else {
                        self.constant[axis].map(FiniteReal::get)
                    };
                    let separated = separable
                        .zip(shared)
                        .map_or(LaneSum::Replay, |([u, v], shared)| {
                            separable_product_sum(u, v, shared)
                        });
                    if let LaneSum::Settled(value) = separated {
                        value
                    } else {
                        let mut sum = ExactSignedSum::default();
                        for (basis, weight, point) in terms.clone() {
                            sum.add_factors([
                                basis[0],
                                basis[1],
                                weight,
                                [point.x, point.y, point.z, 1.0][axis],
                            ]);
                        }
                        sum.finish()
                    }
                }
            };
        }
        Some(Homogeneous {
            values,
            constant: self.constant,
        })
    }
}

/// The weight lane sum of a polynomial surface patch (`weight == 1.0`).
pub(super) fn polynomial_weight_only(u_values: &[f64], v_values: &[f64]) -> Option<ScaledValue> {
    let mut lanes = LaneProductSums::<1>::default();
    for &u_value in u_values {
        if u_value == 0.0 {
            continue;
        }
        for &v_value in v_values {
            if v_value == 0.0 {
                continue;
            }
            lanes.add_finite([u_value, v_value], [1.0]);
        }
    }
    match lanes.finish()[0] {
        LaneSum::Settled(value) => value,
        LaneSum::Replay => {
            if let LaneSum::Settled(value) = separable_product_sum(u_values, v_values, 1.0) {
                return value;
            }
            let mut sum = ExactSignedSum::default();
            for &u_value in u_values {
                if u_value == 0.0 {
                    continue;
                }
                for &v_value in v_values {
                    if v_value == 0.0 {
                        continue;
                    }
                    sum.add_factors([u_value, v_value]);
                }
            }
            sum.finish()
        }
    }
}

/// Binary64 fast path for [`Homogeneous::project`] when every term is normal
/// and does not cancel significantly; returns [`LaneSum::Replay`] to fall back
/// to [`ExactSignedSum`].
fn fast_project_numerator(
    base: Option<ScaledValue>,
    subtract: &[(Homogeneous, [FiniteReal; 3])],
    axis: usize,
) -> LaneSum {
    let mut sum = match base {
        None => 0.0_f64,
        Some(value) => {
            let Ok(finite) = value.finite() else {
                return LaneSum::Replay;
            };
            let finite = finite.get();
            if !finite.is_normal() {
                return LaneSum::Replay;
            }
            finite
        }
    };
    let mut largest = sum.abs();
    for (weight, factor) in subtract {
        let Some(weight) = weight.values[3] else {
            continue;
        };
        let factor = factor[axis].get();
        if factor == 0.0 {
            continue;
        }
        let Ok(weight) = weight.finite() else {
            return LaneSum::Replay;
        };
        let weight = weight.get();
        if !weight.is_normal() {
            return LaneSum::Replay;
        }
        let product = weight * (-factor);
        if !product.is_normal() {
            return LaneSum::Replay;
        }
        sum += product;
        if !sum.is_finite() {
            return LaneSum::Replay;
        }
        largest = largest.max(product.abs());
    }
    if largest != 0.0 && sum.abs() < 0.125 * largest {
        return LaneSum::Replay;
    }
    LaneSum::Settled(scaled_finite(sum))
}

/// The coordinates when every lane is finite. Otherwise the value of every
/// lane: the coordinate, or the signed infinity of a lane that overflows.
pub(super) fn finite_lanes<const N: usize>(
    lanes: [Result<FiniteReal, f64>; N],
) -> Result<[FiniteReal; N], [f64; N]> {
    let mut coordinates = [FiniteReal::ZERO; N];
    for (coordinate, lane) in coordinates.iter_mut().zip(lanes) {
        let Ok(value) = lane else {
            return Err(lanes.map(|lane| lane.map_or_else(|raw| raw, FiniteReal::get)));
        };
        *coordinate = value;
    }
    Ok(coordinates)
}

#[cfg(test)]
mod tests;
