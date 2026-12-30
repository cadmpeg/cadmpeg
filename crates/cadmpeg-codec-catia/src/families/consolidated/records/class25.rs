// SPDX-License-Identifier: Apache-2.0
//! Class-25 parameter maps between source-local curve representations.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal, NonZeroReal};
use serde::{Deserialize, Serialize};

use crate::families::parameter_map::paired_sites;
use crate::wire::bytes::{allocation_reference, AllocationReference};
use crate::wire::records::{ConsolidatedFamily, ConsolidatedRecord};

use super::parameter_relation::{affine_source, contains_site, interval, TargetSites};

/// Whether `record` frames a class-25 parameter map.
pub(crate) fn is_class25_record(record: &ConsolidatedRecord) -> bool {
    matches!(
        (record.family(), record.class()),
        (ConsolidatedFamily::A | ConsolidatedFamily::B, 0x23 | 0x25)
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub(crate) struct Class25Selector(u16);

impl TryFrom<u16> for Class25Selector {
    type Error = &'static str;

    fn try_from(value: u16) -> Result<Self, Self::Error> {
        match value {
            0x0001 | 0x0003 | 0x0005 | 0x0d87 | 0x0d86 | 0x0d85 | 0x0d84 | 0x0585 | 0x1587
            | 0x1586 | 0x1585 | 0x1584 => Ok(Self(value)),
            _ => Err("unobserved class-25 selector"),
        }
    }
}

impl From<Class25Selector> for u16 {
    fn from(value: Class25Selector) -> Self {
        value.0
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "closure", rename_all = "snake_case")]
pub(crate) enum Class25Accuracy {
    Fitted {
        signed: FiniteReal,
        fit_tolerance: NonNegativeReal,
    },
    Elided {
        negative_zero: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "SamplePairsWire")]
pub(crate) struct Class25SamplePairs {
    target: Vec<FiniteReal>,
    source: Vec<FiniteReal>,
}

#[derive(Deserialize)]
struct SamplePairsWire {
    target: Vec<FiniteReal>,
    source: Vec<FiniteReal>,
}

impl Class25SamplePairs {
    fn new(target: Vec<FiniteReal>, source: Vec<FiniteReal>) -> Option<Self> {
        (paired_sites(&target, &source) && target[0] < target[1]).then_some(Self { target, source })
    }

    pub(in crate::families) fn pairs(&self) -> impl Iterator<Item = [f64; 2]> + Clone + '_ {
        self.target
            .iter()
            .zip(&self.source)
            .map(|(target, source)| [target.get(), source.get()])
    }
}

impl TryFrom<SamplePairsWire> for Class25SamplePairs {
    type Error = &'static str;

    fn try_from(wire: SamplePairsWire) -> Result<Self, Self::Error> {
        Self::new(wire.target, wire.source)
            .ok_or("class-25 samples must be paired and strictly monotone")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Class25SourceRelation {
    Absent,
    Affine {
        range: IncreasingParameterInterval,
        scale: NonZeroReal,
        offset: FiniteReal,
    },
    Sampled {
        range: IncreasingParameterInterval,
        samples: Box<Class25SamplePairs>,
    },
}

impl Class25SourceRelation {
    pub(crate) fn range(&self) -> Option<IncreasingParameterInterval> {
        match self {
            Self::Absent => None,
            Self::Affine { range, .. } | Self::Sampled { range, .. } => Some(*range),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Class25ParameterMap {
    pub(crate) target_operand: AllocationReference,
    pub(crate) source_operand: AllocationReference,
    pub(crate) selector: Class25Selector,
    pub(crate) target_range: IncreasingParameterInterval,
    pub(crate) accuracy: Class25Accuracy,
    pub(crate) source: Class25SourceRelation,
    pub(crate) sites: TargetSites,
}

pub(crate) fn parse(payload: &[u8]) -> Option<Class25ParameterMap> {
    if payload.first() != Some(&0x82) {
        return None;
    }
    let mut at = 1_usize;
    let target_operand = allocation_reference(payload, &mut at)?;
    let source_operand = allocation_reference(payload, &mut at)?;
    let lead = *payload.get(at)?;
    if !matches!(lead, 0x0a | 0x0b) {
        return None;
    }
    let selector_at = at.checked_add(1)?;
    let body_at = at.checked_add(3)?;
    let selector = Class25Selector::try_from(View::u16_le_at(payload, selector_at)?).ok()?;
    let mut view = View::over_retained(payload.get(body_at..)?);
    let target_range = interval(&mut view)?;
    let signed = FiniteReal::new(view.f64_le()?)?;
    let source_kind = match selector.0 {
        0x0001 => 5,
        0x0003 => 13,
        0x0005 => 21,
        other => other >> 8,
    };
    let source = match source_kind {
        5 => Class25SourceRelation::Absent,
        13 => {
            let (range, scale, offset) = affine_source(&mut view, target_range)?;
            Class25SourceRelation::Affine {
                range,
                scale,
                offset,
            }
        }
        21 if lead == 0x0a => {
            let range = interval(&mut view)?;
            let count = u64::from(view.u8()?.checked_sub(0x80)?);
            let count = view.counted(count, 16)?.get();
            let mut lane = |limits| {
                (0..count)
                    .map(|_| {
                        FiniteReal::new(view.f64_le()?)
                            .filter(|&value| contains_site(limits, value))
                    })
                    .collect::<Option<Vec<_>>>()
            };
            let samples = Class25SamplePairs::new(lane(target_range)?, lane(range)?)?;
            Class25SourceRelation::Sampled {
                range,
                samples: Box::new(samples),
            }
        }
        _ => return None,
    };
    let sites_form = match selector.0 {
        0x0001 | 0x0003 | 0x0005 => 0x84,
        other => other & 0xff,
    };
    let sites = TargetSites::read(&mut view, sites_form, target_range)?;
    let accuracy = if lead == 0x0a {
        const FIT_TOLERANCE_RELATIVE_ROUNDING: f64 = 1.0e-12;
        let fit_tolerance = NonNegativeReal::new(view.f64_le()?)?;
        let source_mag = source
            .range()
            .map_or(0.0, |range| range.lower().abs().max(range.upper().abs()));
        let rounding = FIT_TOLERANCE_RELATIVE_ROUNDING
            * target_range
                .lower()
                .abs()
                .max(target_range.upper().abs())
                .max(source_mag);
        if fit_tolerance.get() + rounding < signed.get().abs() {
            return None;
        }
        Class25Accuracy::Fitted {
            signed,
            fit_tolerance,
        }
    } else {
        if signed.get() != 0.0 {
            return None;
        }
        Class25Accuracy::Elided {
            negative_zero: signed.get().is_sign_negative(),
        }
    };
    view.is_empty().then_some(Class25ParameterMap {
        target_operand,
        source_operand,
        selector,
        target_range,
        accuracy,
        source,
        sites,
    })
}

#[cfg(test)]
mod tests;
