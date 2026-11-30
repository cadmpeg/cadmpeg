// SPDX-License-Identifier: Apache-2.0
//! A loft as its properties store it.
//!
//! [`ReadLoft::arena`] is the feature-arena copy. The design statement
//! matches this record.

use std::num::NonZeroU32;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::profiles::LoftSection;
use cadmpeg_ir::features::FeatureOperation;

use super::operand::{Links, ReadBoolean, ReadProfile};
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
    pub(super) allow_multi: Option<bool>,
    pub(super) boolean: ReadBoolean,
}

impl ReadLoft {
    /// The feature-arena copy.
    pub(super) fn arena(&self) -> FeatureOperation {
        FeatureOperation::Loft {
            sections: self
                .sections
                .iter()
                .map(ReadProfile::arena)
                .map(LoftSection::Profile)
                .collect(),
            guidance: cadmpeg_ir::features::LoftGuidance::Guides(Vec::new()),
            op: self.boolean.arena(),
            closed: self.curve.closed,
            solid: self.solid,
            ruled: self.curve.ruled,
            linearize: self.curve.linearize.unwrap_or(false),
            max_degree: self.max_degree,
            allow_multi_profile_faces: self.allow_multi,
        }
    }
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
    let allow_multi = if part_design {
        Some(required!(super::bool_selector(
            ctx,
            properties,
            "AllowMultiFace",
            false
        )?))
    } else {
        None
    };
    let boolean = ReadBoolean::of(kind, links.starts_body);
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
