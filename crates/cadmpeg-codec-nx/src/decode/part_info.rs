// SPDX-License-Identifier: Apache-2.0
//! What a part states about itself: its description and its status.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AttributeId, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;

use crate::container::part_header::{Description, PartHeader};
use crate::container::Container;
use crate::ids::IdScope;
use crate::loss::NxLossCode;

/// The name of the attribute with the status number of the part.
const STATUS: &str = "status";

/// States the facts on `root`, the definition of the part.
pub(super) fn attach(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    root: &ProductDefinitionId,
    container: &Container<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let header = container.part_header();
    let description = header
        .as_ref()
        .and_then(|header| description(header, losses));
    if let Some(text) = &description {
        ctx.retain_bytes(u64_from_index(text.len()), "NX part description")?;
    }
    if let Some(header) = &header {
        if header.status != 0 {
            let status = AttributeValue::Integer(i64::from(header.status));
            attribute(ctx, ir, root, STATUS, status)?;
        }
    }
    let definitions = &mut ir.model.product_definitions;
    if let Some(root) = definitions
        .iter_mut()
        .find(|definition| definition.id == *root)
    {
        root.description = description;
    }
    Ok(())
}

fn description(header: &PartHeader, losses: &mut Vec<LossNote>) -> Option<String> {
    match &header.description {
        Description::None => None,
        Description::Ascii(text) => Some(text.clone()),
        Description::Windows1252(text) => {
            losses.push(NxLossCode::DescriptionEncodingAssumed.note(
                "The description of the part has letters behind ASCII; it is read as Windows-1252 by assumption.",
            ));
            Some(text.clone())
        }
        Description::Unread => {
            losses.push(
                NxLossCode::DescriptionUnread
                    .note("The description of the part does not read and is not transferred."),
            );
            None
        }
    }
}

fn attribute(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    root: &ProductDefinitionId,
    name: &'static str,
    value: AttributeValue,
) -> Result<(), CodecError> {
    ctx.charge_entities(1, "NX part header attribute")?;
    let id: AttributeId = IdScope::container()
        .try_id(&cadmpeg_ir::identity_component!("part-header"), name)
        .ok_or_else(|| CodecError::malformed("NX part header attribute name is no key"))?;
    ir.model.attributes.push(SourceAttribute {
        values: vec![Some(value)],
        ..SourceAttribute::new(
            id,
            AttributeTarget::ProductDefinition(root.clone()).into(),
            name.to_owned(),
        )
    });
    Ok(())
}

#[cfg(test)]
mod tests;
