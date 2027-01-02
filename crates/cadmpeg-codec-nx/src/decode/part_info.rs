// SPDX-License-Identifier: Apache-2.0
//! What a part states about itself: its description, its status, and the part
//! family that it belongs to.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AttributeId, ProductDefinitionId};
use cadmpeg_ir::products::{GeneratedFrom, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::ExternalDocument;

use crate::container::part_header::{Description, PartHeader};
use crate::container::Container;
use crate::ids::IdScope;
use crate::loss::NxLossCode;
use crate::native::part_occurrences::PartOccurrences;
use crate::om::occurrences::FamilyState;

/// The name of the attribute with the status number of the part.
const STATUS: &str = "status";
/// The name of the attribute of a part that holds a part family.
const HOLDS_FAMILY: &str = "holds_part_family";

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
        if header.holds_family() {
            attribute(ctx, ir, root, HOLDS_FAMILY, AttributeValue::Boolean(true))?;
        }
    }
    let marked = header.as_ref().is_some_and(PartHeader::made_from_family);
    let generated_from = match family_part(container, marked)? {
        Family::None => None,
        Family::Unread => {
            losses.push(NxLossCode::FamilyLinkUnread.note(
                "The part was made from a part family, and the link to the family does not read.",
            ));
            None
        }
        Family::Part(name) => {
            ctx.charge_entities(1, "NX part family definition")?;
            ctx.retain_bytes(u64_from_index(name.len()), "NX part family file name")?;
            let id: ProductDefinitionId =
                IdScope::native(cadmpeg_ir::identity_component!("part-family")).id(
                    &cadmpeg_ir::identity_component!("product-definition"),
                    cadmpeg_ir::identity_key!("family"),
                );
            losses.push(NxLossCode::FamilyRowNotTransferred.note(format!(
                "The part was made from the part family in {name}; the row of the family is not transferred."
            )));
            ir.model.product_definitions.push(ProductDefinition::new(
                id.clone(),
                Storage::External(ExternalDocument::path(&name)),
            ));
            Some(GeneratedFrom {
                definition: Some(id),
                ..GeneratedFrom::new()
            })
        }
    };
    let definitions = &mut ir.model.product_definitions;
    if let Some(root) = definitions
        .iter_mut()
        .find(|definition| definition.id == *root)
    {
        root.description = description;
        root.generated_from = generated_from;
    }
    definitions.sort_by(|a, b| a.id.cmp(&b.id));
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
                    .note("The header record of the part or its description does not read; the description is not transferred."),
            );
            None
        }
    }
}

enum Family {
    None,
    /// The file name of the family part.
    Part(String),
    Unread,
}

/// The family that the part was made from. `marked` states that the header of
/// the part has the mark for it.
fn family_part(container: &Container<'_>, marked: bool) -> Result<Family, CodecError> {
    let occurrences = PartOccurrences::read(container)?;
    let part_of = |row| occurrences.as_ref()?.part_of(container, row);
    let stated = occurrences.as_ref().map(|found| &found.stated.family);
    Ok(match stated {
        None | Some(FamilyState::None) if !marked => Family::None,
        Some(FamilyState::Member(link)) => part_of(*link).map_or(Family::Unread, Family::Part),
        None | Some(FamilyState::None | FamilyState::Unread) => Family::Unread,
    })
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
