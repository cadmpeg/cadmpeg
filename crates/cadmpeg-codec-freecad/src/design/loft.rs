// SPDX-License-Identifier: Apache-2.0
//! A loft as its properties store it.

use std::num::NonZeroU32;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::operand::{allow_multi, Links, ReadBoolean, ReadMultiFace, ReadProfile};
use super::PropertyRecord;

/// Closed, ruled, and linearized, as the loft properties store them.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct LoftCurve {
    pub(super) closed: bool,
    pub(super) ruled: bool,
    /// `None` where `Linearize` is not stored.
    pub(super) linearize: Option<bool>,
}

/// One loft. Fewer than two sections is not a loft.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadLoft {
    pub(super) sections: Vec<ReadProfile>,
    pub(super) curve: LoftCurve,
    pub(super) solid: bool,
    pub(super) max_degree: Option<NonZeroU32>,
    pub(super) allow_multi: ReadMultiFace,
    pub(super) boolean: ReadBoolean,
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    owner: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadLoft>, CodecError> {
    let sections = links.sections(owner, properties);
    if sections.len() < 2 {
        return Ok(None);
    }
    let max_degree = if super::property(properties, "MaxDegree").is_some() {
        Some(required!(super::integer_property(
            ctx,
            properties,
            "MaxDegree"
        )?
        .and_then(|value| u32::try_from(value).ok())
        .and_then(NonZeroU32::new)))
    } else {
        None
    };
    let part_design = kind.starts_with("PartDesign::");
    let closed = required!(super::bool_selector(ctx, properties, "Closed", false)?);
    let solid = if part_design {
        true
    } else {
        required!(super::bool_selector(ctx, properties, "Solid", true)?)
    };
    let ruled = required!(super::bool_selector(ctx, properties, "Ruled", false)?);
    let linearize = if super::property(properties, "Linearize").is_some() && !part_design {
        Some(required!(super::bool_selector(
            ctx,
            properties,
            "Linearize",
            false
        )?))
    } else {
        None
    };
    let allow_multi = required!(allow_multi(ctx, kind, properties)?);
    let boolean = ReadBoolean::of(kind, links.starts());
    Ok(Some(ReadLoft {
        sections,
        curve: LoftCurve {
            closed,
            ruled,
            linearize,
        },
        solid,
        max_degree,
        allow_multi,
        boolean,
    }))
}
