// SPDX-License-Identifier: Apache-2.0
//! Fields that the class-24 and class-25 parameter relations share.

use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::{FiniteReal, NonZeroReal};
use cadmpeg_ir::topology::IncreasingParameterInterval;
use serde::Serialize;

use crate::families::parameter_map::AffineMap;

/// Only target sites that have serialized words.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum TargetSites {
    Absent,
    Lower {
        parameter: FiniteReal,
    },
    Upper {
        parameter: FiniteReal,
    },
    Both {
        lower: FiniteReal,
        upper: FiniteReal,
    },
}

impl TargetSites {
    /// `form` is the low byte of the layout selector.
    pub(super) fn read(
        view: &mut View<'_>,
        form: u16,
        target: IncreasingParameterInterval,
    ) -> Option<Self> {
        let mut site = || {
            FiniteReal::new(view.f64_le()?).filter(|&parameter| contains_site(target, parameter))
        };
        Some(match form {
            0x87 => Self::Absent,
            0x86 => Self::Lower { parameter: site()? },
            0x85 => Self::Upper { parameter: site()? },
            0x84 => {
                let (lower, upper) = (site()?, site()?);
                (lower <= upper).then_some(Self::Both { lower, upper })?
            }
            _ => return None,
        })
    }
}

pub(super) fn interval(view: &mut View<'_>) -> Option<IncreasingParameterInterval> {
    IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?])
}

/// The source range, scale and offset of an affine relation to `target`.
pub(super) fn affine_source(
    view: &mut View<'_>,
    target: IncreasingParameterInterval,
) -> Option<(IncreasingParameterInterval, NonZeroReal, FiniteReal)> {
    let range = interval(view)?;
    let scale = NonZeroReal::new(view.f64_le()?)?;
    let offset = FiniteReal::new(view.f64_le()?)?;
    AffineMap { scale, offset }
        .maps_interval(range.endpoints(), target.endpoints(), endpoints_agree)
        .then_some((range, scale, offset))
}

pub(super) fn endpoints_agree(first: f64, second: f64) -> bool {
    const ABSOLUTE: f64 = 1.0e-7;
    const RELATIVE: f64 = 1.0e-12;
    first.is_finite()
        && second.is_finite()
        && (first - second).abs() <= ABSOLUTE + RELATIVE * first.abs().max(second.abs())
}

/// Whether `value` lies in `range`, with the rounding of a stored endpoint.
pub(super) fn contains_site(range: IncreasingParameterInterval, value: FiniteReal) -> bool {
    let value = value.get();
    let [lower, upper] = range.endpoints();
    (lower..=upper).contains(&value)
        || endpoints_agree(lower, value)
        || endpoints_agree(upper, value)
}
