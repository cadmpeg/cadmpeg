// SPDX-License-Identifier: Apache-2.0
//! Saved scalars from the document default-property namespace.

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::attributes::SourceAttribute;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;

use super::saved_properties::{self, Root, Selection, Statement, Table};
use crate::container::{ContainerScan, Section};
use crate::loss::SldprtLossCode;

pub(crate) const ATTRIBUTE_PREFIX: &str = "sldprt:metadata:default_property#";
const ROOT: Root = Root {
    name: "Properties",
    namespace:
        "http://schemas.openxmlformats.org/officeDocument/2006/SolidworksInformation-properties",
};

/// The carrier's name as a block and as a compound stream.
pub(crate) const BLOCK_NAME: &str = "docProps/ISolidWorksInformation.xml";
pub(crate) const STREAM_NAME: &str = "ISolidWorksInformation";

pub(crate) fn is_attribute(attribute: &SourceAttribute) -> bool {
    attribute.id.as_str().starts_with(ATTRIBUTE_PREFIX)
}

pub(crate) fn is_owner(section: Section<'_>) -> bool {
    matches!(
        (section, section.name()),
        (Section::Block(_), Some(BLOCK_NAME)) | (Section::Compound(_), Some(STREAM_NAME))
    )
}

pub(super) fn append(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    out: &mut Vec<SourceAttribute>,
    annotations: &mut Annotations,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<(), CodecError> {
    let mut owners = scan.sections().filter(|section| is_owner(*section));
    let Some(owner) = owners.next() else {
        return Ok(());
    };
    if owners.next().is_some() {
        losses.push(
            SldprtLossCode::MetadataDefaultOwnerAmbiguous.note(
                "The document default-property namespace has multiple physical source owners.",
            ),
        );
        return Ok(());
    }
    match ctx.run_part(|| saved_properties::table(ctx, owner, &ROOT))? {
        Ok(table) => project(ctx, owner, table, out, annotations, losses),
        Err(error @ CodecError::NotImplemented(_)) => {
            losses.push(
                SldprtLossCode::MetadataDefaultCarrierUnsupported.note(format!(
                    "Default-property carrier {} retains property data in a form the decoder does \
                 not read: {error}",
                    owner.source_stream().as_str()
                )),
            );
            Ok(())
        }
        Err(error) => super::give_up_carrier(ctx, owner, error, given_up),
    }
}

fn project(
    ctx: &DecodeContext<'_>,
    owner: Section<'_>,
    mut table: Table,
    out: &mut Vec<SourceAttribute>,
    annotations: &mut Annotations,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if table.utf16_damaged {
        losses.push(crate::container::utf16_damage_note(
            owner.source_stream().as_str(),
        ));
    }
    let mut unusable = BTreeSet::new();
    for (name, selection) in table.selections() {
        match selection {
            Selection::Property(property) => out.push(saved_properties::attribute(
                ctx,
                owner,
                &property,
                Statement {
                    namespace: cadmpeg_ir::identity_namespace!(
                        "sldprt",
                        "metadata",
                        "default_property"
                    ),
                    family: "saved_default_property",
                    name: name.to_owned(),
                    values: property.value.cloned().into_iter().collect(),
                },
                annotations,
            )?),
            Selection::Unusable(pid) => {
                unusable.insert(pid);
            }
            Selection::SeveralIdentifiers => {
                losses.push(SldprtLossCode::MetadataDefaultAliasAmbiguous.note(format!(
                    "Default-property alias {name:?} names multiple saved property identifiers."
                )));
            }
            Selection::SeveralValues(pid) => {
                losses.push(SldprtLossCode::MetadataDefaultAliasAmbiguous.note(format!(
                    "Default-property alias {name:?} names a repeated saved value identifier {pid}."
                )));
            }
        }
    }
    for pid in table.unnamed_pids() {
        unusable.insert(pid);
    }
    for pid in unusable {
        losses.push(
            SldprtLossCode::MetadataDefaultValueUnsupported.note(format!(
                "Saved default property {pid} in {} has no represented usable scalar value.",
                owner.source_stream().as_str()
            )),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests;
