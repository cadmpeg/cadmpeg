// SPDX-License-Identifier: Apache-2.0
//! A8 sampled parameter correspondences between source-local curve representations.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};
use serde::{Deserialize, Serialize};

use crate::families::parameter_map::{paired_sites, within};
use crate::wire::tokens::object_ref;

const ROUNDING_ULPS: f64 = 64.0;

/// Complete two-representation map; sample block order is the correspondence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct SampledParameterMap {
    pub(crate) reference: u32,
    pub(crate) co_curve: u32,
    pub(crate) reference_domain: IncreasingParameterInterval,
    pub(crate) co_domain: IncreasingParameterInterval,
    pub(crate) fit_tolerance: NonNegativeReal,
    pub(crate) reference_parameters: Vec<FiniteReal>,
    pub(crate) co_parameters: Vec<FiniteReal>,
    pub(crate) active_reference_range: IncreasingParameterInterval,
}

pub(crate) fn parse(payload: &[u8]) -> Option<SampledParameterMap> {
    let (reference, co_curve, leading, count, arrays_start) = layout(payload)?;
    let reference_domain = IncreasingParameterInterval::between(leading[0], leading[1])?;
    let co_domain = IncreasingParameterInterval::between(leading[3], leading[4])?;
    let fit_tolerance = NonNegativeReal::new(leading[2].get())?;
    let tail = arrays_start.checked_add(count.checked_mul(16)?)?;
    let active = crate::wire::bytes::read_f64_array::<3>(payload, tail)?;
    let active_reference_range = IncreasingParameterInterval::between(active[0], active[1])?;
    if active[2].get().to_bits() != fit_tolerance.get().to_bits()
        || active_reference_range.lower() < reference_domain.lower()
        || active_reference_range.upper() > reference_domain.upper()
    {
        return None;
    }
    let mut view = View::over_retained(payload.get(arrays_start..tail)?);
    let mut reference_parameters = Vec::new();
    let mut co_parameters = Vec::new();
    for parameters in [&mut reference_parameters, &mut co_parameters] {
        for _ in 0..count {
            let value = view.f64_le().and_then(FiniteReal::new)?;
            parameters.push(value);
        }
    }
    if !paired_sites(&reference_parameters, &co_parameters)
        || reference_parameters[0] > reference_parameters[1]
    {
        return None;
    }
    let scale = leading
        .iter()
        .chain(&active)
        .chain(&reference_parameters)
        .chain(&co_parameters)
        .fold(1.0_f64, |scale, value| scale.max(value.get().abs()));
    let bound = fit_tolerance
        .get()
        .max(ROUNDING_ULPS * f64::EPSILON * scale);
    (within(&reference_parameters, reference_domain.endpoints(), bound)
        && within(&co_parameters, co_domain.endpoints(), bound))
    .then_some(())?;
    Some(SampledParameterMap {
        reference,
        co_curve,
        reference_domain,
        co_domain,
        fit_tolerance,
        reference_parameters,
        co_parameters,
        active_reference_range,
    })
}

fn layout(payload: &[u8]) -> Option<(u32, u32, [FiniteReal; 5], usize, usize)> {
    if payload.first() != Some(&0x82) {
        return None;
    }
    let mut position = 1;
    let reference = object_ref(payload, &mut position)?;
    let co_curve = object_ref(payload, &mut position)?;
    let tag_end = position.checked_add(2)?;
    if payload.get(position..tag_end) != Some(&[0x81, 0x15]) {
        return None;
    }
    position = tag_end;
    let leading = crate::wire::bytes::read_f64_array::<5>(payload, position)?;
    position = position.checked_add(40)?;
    let count = usize::try_from(object_ref(payload, &mut position)?).ok()?;
    if count < 2 {
        return None;
    }
    let end = position
        .checked_add(count.checked_mul(16)?)?
        .checked_add(25)?;
    (end == payload.len() && payload.last() == Some(&0x01))
        .then_some((reference, co_curve, leading, count, position))
}
