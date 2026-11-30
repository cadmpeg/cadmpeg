// SPDX-License-Identifier: Apache-2.0
//! A loft as its properties store it.
//!
//! [`ReadLoft::arena`] is the feature-arena copy. The design statement
//! matches this record.

use std::num::NonZeroU32;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::operation_settings::BooleanOp;
use cadmpeg_ir::features::profiles::LoftSection;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

use super::extrude::{ReadBoolean, ReadProfile};
use super::PropertyRecord;

macro_rules! required {
    ($value:expr) => {
        match $value {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

/// Closed, ruled, and linearized, as the loft properties store them.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct LoftCurve {
    pub(super) closed: bool,
    pub(super) ruled: bool,
    pub(super) linearize: bool,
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
    pub(super) fn arena(&self) -> FeatureDefinition {
        FeatureDefinition::Operation(FeatureOperation::Loft {
            sections: self
                .sections
                .iter()
                .map(super::extrude::as_profile_ref)
                .map(LoftSection::Profile)
                .collect(),
            guidance: cadmpeg_ir::features::LoftGuidance::Guides(Vec::new()),
            op: match self.boolean {
                ReadBoolean::NewBody => BooleanOp::NewBody,
                ReadBoolean::Join => BooleanOp::Join,
                ReadBoolean::Cut => BooleanOp::Cut,
            },
            closed: self.curve.closed,
            solid: self.solid,
            ruled: self.curve.ruled,
            linearize: self.curve.linearize,
            max_degree: self.max_degree,
            allow_multi_profile_faces: self.allow_multi,
        })
    }
}

/// Whether `definition` still carries the loft. A cycle or a malformed refine
/// replaces it, and the design then has no loft record.
pub(super) fn holds_loft(definition: &FeatureDefinition) -> bool {
    matches!(
        definition,
        FeatureDefinition::Operation(FeatureOperation::Loft { .. })
            | FeatureDefinition::PostProcess {
                operation: FeatureOperation::Loft { .. },
                ..
            }
    )
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    owner: &str,
    properties: &[&PropertyRecord],
    links: &super::extrude::Links<'_>,
) -> Result<Option<ReadLoft>, CodecError> {
    let sections =
        super::extrude::read_sections(owner, properties, links.sketch_ids, links.dependencies);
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
    let linearize = if part_design {
        false
    } else {
        required!(super::bool_selector(ctx, properties, "Linearize", false)?)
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
    let boolean = super::recorded_boolean(kind, links.starts_body);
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
