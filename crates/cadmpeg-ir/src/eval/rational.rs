// SPDX-License-Identifier: Apache-2.0
//! Homogeneous sums and quotient derivatives with an extended exponent range.
use super::admission::EvaluationRefusal;
use super::decode;
use crate::geometry::nurbs::{NurbsPoleGrid, WeightedPole3};
use crate::scalar::sum::{
    scaled_finite, separable_product_sum, ExactSignedSum, LaneProductSums, LaneSum, ScaledValue,
};
use crate::scalar::FinitePoint3;
use crate::scalar::FiniteReal;

#[derive(Clone)]
struct SumTerms<'scratch, 'ctx, 'arena, I> {
    terms: I,
    scratch: &'scratch decode::Scratch<'ctx, 'arena>,
    input_sized: bool,
    charged: usize,
}

impl<I: Iterator> Iterator for SumTerms<'_, '_, '_, I> {
    type Item = I::Item;

    fn next(&mut self) -> Option<Self::Item> {
        if self.input_sized {
            if self.terms.size_hint().1 == Some(0) {
                return None;
            }
            self.scratch.work(1)?;
            self.charged += 1;
        }
        self.terms.next()
    }
}

fn charge_traversal(
    scratch: &decode::Scratch<'_, '_>,
    work: usize,
) -> Result<(), EvaluationRefusal> {
    if work > 0 {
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

    pub(super) fn zero_charged(
        scratch: &decode::Scratch<'_, '_>,
        work: Option<usize>,
    ) -> Option<Self> {
        if let Some(traversal_work) = work {
            super::pay_at_once(scratch, traversal_work.checked_mul(5)?)?;
        }
        Some(Self::zero())
    }

    pub(super) fn sum(
        scratch: &decode::Scratch<'_, '_>,
        terms: impl Iterator<Item = Option<([f64; 2], f64, FinitePoint3)>> + Clone,
    ) -> Result<Option<Self>, EvaluationRefusal> {
        Self::sum_with_separable(scratch, terms, None)
    }

    pub(super) fn curve_sum(
        scratch: &decode::Scratch<'_, '_>,
        values: &[f64],
        pole: impl Fn(usize) -> Option<FinitePoint3>,
        weight: impl Fn(usize) -> Option<f64>,
        first: usize,
    ) -> Result<Option<Self>, EvaluationRefusal> {
        let terms = values.iter().copied().enumerate().map(|(local, basis)| {
            Some((
                [basis, 1.0],
                weight(first + local).unwrap_or(1.0),
                pole(first + local)?,
            ))
        });
        Self::sum_with_separable(scratch, terms, Some(values))
    }

    fn sum_with_separable(
        scratch: &decode::Scratch<'_, '_>,
        terms: impl Iterator<Item = Option<([f64; 2], f64, FinitePoint3)>> + Clone,
        curve_values: Option<&[f64]>,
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
            if let Some(sum) =
                Self::sum_paid_at_once(scratch, terms.clone(), charged, input_sized, curve_values)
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

    fn sum_paid_at_once(
        scratch: &decode::Scratch<'_, '_>,
        terms: impl Iterator<Item = Option<([f64; 2], f64, FinitePoint3)>> + Clone,
        charged: bool,
        input_sized: bool,
        curve_values: Option<&[f64]>,
    ) -> Option<Self> {
        const UNIT_V: [f64; 1] = [1.0];
        let mut traversal = terms.clone();
        let mut traversal_work = 0_usize;
        let mut pass = LanePass::default();
        let mut all_unit_weight = curve_values.is_some();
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
            all_unit_weight &= weight == 1.0;
            pass.add(basis, weight, point);
        }
        let work = if charged { Some(traversal_work) } else { None };
        let separable = curve_values
            .filter(|_| all_unit_weight)
            .map(|values| [values, &UNIT_V[..]]);
        pass.settle(scratch, work, &terms.flatten(), separable)
    }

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
                let mut any_term = false;
                for (row, &u_value) in rows_slice.iter().zip(u_values) {
                    let row = row.get(columns.clone())?;
                    if u_value == 0.0 {
                        continue;
                    }
                    for (&point, &v_value) in row.iter().zip(v_values) {
                        if v_value == 0.0 {
                            continue;
                        }
                        any_term = true;
                        pass.add_polynomial_nonzero(u_value, v_value, point);
                    }
                }
                let work = if charged {
                    Some(u_values.len().checked_mul(v_values.len())?)
                } else {
                    None
                };
                if !any_term {
                    return Self::zero_charged(scratch, work);
                }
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
                let mut any_term = false;
                for (row, &u_value) in rows_slice.iter().zip(u_values) {
                    let row = row.get(columns.clone())?;
                    if u_value == 0.0 {
                        continue;
                    }
                    for (pole, &v_value) in row.iter().zip(v_values) {
                        if v_value == 0.0 {
                            continue;
                        }
                        any_term = true;
                        pass.add_nonzero([u_value, v_value], pole.weight.get(), pole.point);
                    }
                }
                let work = if charged {
                    Some(u_values.len().checked_mul(v_values.len())?)
                } else {
                    None
                };
                if !any_term {
                    return Self::zero_charged(scratch, work);
                }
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

    pub(super) fn project(
        self,
        base: Self,
        subtract: &[(Self, [FiniteReal; 3])],
    ) -> Option<[Result<FiniteReal, f64>; 3]> {
        let denominator = base.values[3]?;
        let mut lanes = [Ok(FiniteReal::ZERO); 3];
        for (axis, lane) in lanes.iter_mut().enumerate() {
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

#[derive(Default)]
pub(super) struct LanePass {
    lanes: LaneProductSums<4>,
    constant: [Option<FiniteReal>; 3],
    constant_mask: u8,
    started: bool,
}

impl LanePass {
    #[inline]
    pub(super) fn add(&mut self, basis: [f64; 2], weight: f64, point: FinitePoint3) {
        self.lanes.add_finite(
            [basis[0], basis[1], weight],
            [point.x, point.y, point.z, 1.0],
        );
        if basis[0] != 0.0 && basis[1] != 0.0 && weight != 0.0 {
            self.record_constant_nonzero(point);
        }
    }

    /// Add a term whose blends are already known nonzero and finite.
    #[inline]
    pub(super) fn add_nonzero(&mut self, basis: [f64; 2], weight: f64, point: FinitePoint3) {
        self.lanes.add_finite(
            [basis[0], basis[1], weight],
            [point.x, point.y, point.z, 1.0],
        );
        if weight != 0.0 {
            self.record_constant_nonzero(point);
        }
    }

    #[inline]
    pub(super) fn add_polynomial(&mut self, u_value: f64, v_value: f64, point: FinitePoint3) {
        self.lanes
            .add_finite([u_value, v_value], [point.x, point.y, point.z, 1.0]);
        if u_value != 0.0 && v_value != 0.0 {
            self.record_constant_nonzero(point);
        }
    }

    /// Add a polynomial term (`weight == 1.0`) whose blends are already known
    /// nonzero and finite.
    #[inline]
    pub(super) fn add_polynomial_nonzero(
        &mut self,
        u_value: f64,
        v_value: f64,
        point: FinitePoint3,
    ) {
        self.lanes
            .add_finite([u_value, v_value], [point.x, point.y, point.z, 1.0]);
        self.record_constant_nonzero(point);
    }

    #[inline]
    fn record_constant_nonzero(&mut self, point: FinitePoint3) {
        if !self.started {
            self.constant = point.coordinates().map(Some);
            self.constant_mask = 0b111;
            self.started = true;
            return;
        }
        if self.constant_mask == 0 {
            return;
        }
        let coords = point.coordinates();
        for (axis, coordinate) in coords.into_iter().enumerate() {
            let bit = 1_u8 << axis;
            if self.constant_mask & bit != 0 && self.constant[axis] != Some(coordinate) {
                self.constant[axis] = None;
                self.constant_mask &= !bit;
            }
        }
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
                        exact_pole_sum(rows_slice, &columns, u_values, v_values, |u, v, point| {
                            [u, v, [point.x, point.y, point.z, 1.0][axis]]
                        })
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
                    exact_pole_sum(rows_slice, &columns, u_values, v_values, |u, v, pole| {
                        let coord = [pole.point.x, pole.point.y, pole.point.z, 1.0][axis];
                        [u, v, pole.weight.get(), coord]
                    })
                }
            };
        }
        Homogeneous {
            values,
            constant: self.constant,
        }
    }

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

fn exact_pole_sum<P: Copy, const N: usize>(
    rows_slice: &[Vec<P>],
    columns: &std::ops::Range<usize>,
    u_values: &[f64],
    v_values: &[f64],
    factors: impl Fn(f64, f64, P) -> [f64; N],
) -> Option<ScaledValue> {
    let mut sum = ExactSignedSum::default();
    for (row, &u_value) in rows_slice.iter().zip(u_values) {
        if u_value == 0.0 {
            continue;
        }
        for (&pole, &v_value) in row[columns.clone()].iter().zip(v_values) {
            if v_value == 0.0 {
                continue;
            }
            sum.add_factors(factors(u_value, v_value, pole));
        }
    }
    sum.finish()
}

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
