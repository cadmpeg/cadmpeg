// SPDX-License-Identifier: Apache-2.0
//! Literal facts from stored configuration-property carriers, and the
//! configuration that owns each carrier.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;

use super::saved_properties::{self, Property, Root, Selection, Statement, USER_DEFINED_FMTID};
use crate::container::{ContainerScan, Section};
use crate::history::project::neutral_configuration_id;
use crate::loss::SldprtLossCode;
use crate::records::FeatureHistory;
use crate::sole::sole;

const ATTRIBUTE_PREFIX: &str = "sldprt:metadata:configuration_property#";
const ROOT: Root = Root {
    name: "ConfigProperties",
    namespace: "http://www.solidworks.com/config-properties",
};
const CARRIER_FACT: &str = "saved_configuration_property";
const INDEX_WITHOUT_ID: u32 = 0;

pub(super) fn is_attribute(attribute: &SourceAttribute) -> bool {
    attribute.id.as_str().starts_with(ATTRIBUTE_PREFIX)
}

/// The text that stands for the index in the name of a carrier's member.
pub(crate) fn index_text(member: &str) -> Option<&str> {
    member.strip_prefix("Config-")?.strip_suffix("-Properties")
}

fn namespace_index(section: Section<'_>) -> Option<u32> {
    let name = section.name()?;
    let index = match section {
        Section::Block(_) => index_text(name.strip_prefix("docProps/")?.strip_suffix(".xml")?)?,
        Section::Compound(_) => index_text(name)?,
    };
    super::canonical_decimal(index)
}

pub(super) fn is_owner(section: Section<'_>) -> bool {
    namespace_index(section).is_some()
}

fn carriers<'a>(scan: &'a ContainerScan<'_>) -> BTreeMap<u32, Option<Section<'a>>> {
    let mut carriers = BTreeMap::new();
    for section in scan.sections() {
        if let Some(index) = namespace_index(section) {
            cadmpeg_core::decode::insert_unique(&mut carriers, index, section);
        }
    }
    carriers
}

pub(super) fn append(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    out: &mut Vec<SourceAttribute>,
    annotations: &mut Annotations,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<(), CodecError> {
    for (index, carrier) in carriers(scan) {
        let Some(owner) = carrier else {
            losses.push(
                SldprtLossCode::MetadataConfigurationPropertyOwnerAmbiguous.note(format!(
                    "Configuration-property namespace {index} has multiple physical owners."
                )),
            );
            continue;
        };
        match ctx.run_part(|| saved_properties::table(ctx, owner, &ROOT))? {
            Ok(mut table) => {
                if table.utf16_damaged {
                    losses.push(crate::container::utf16_damage_note(
                        owner.source_stream().as_str(),
                    ));
                }
                for (name, selection) in table.selections() {
                    match selection {
                        Selection::Property(property) if !property.formula => {
                            out.push(saved_properties::attribute(
                                ctx,
                                owner,
                                &property,
                                carrier_fact(owner, index, &property),
                                annotations,
                            )?);
                        }
                        refused => losses.push(refusal(owner, name, &refused)),
                    }
                }
                for pid in table.unnamed_pids() {
                    losses.push(
                        SldprtLossCode::MetadataConfigurationPropertyValueUnsupported.note(
                            format!(
                                "Configuration-property {} PID {pid} has no dictionary name.",
                                owner.source_stream().as_str()
                            ),
                        ),
                    );
                }
            }
            Err(error @ CodecError::NotImplemented(_)) => losses.push(
                SldprtLossCode::MetadataConfigurationPropertyCarrierUnsupported.note(format!(
                    "Configuration-property carrier {} retains property data in a form the \
                     decoder does not read: {error}",
                    owner.source_stream().as_str()
                )),
            ),
            Err(error) => super::give_up_carrier(ctx, owner, error, given_up)?,
        }
    }
    Ok(())
}

fn carrier_fact(owner: Section<'_>, index: u32, property: &Property<'_>) -> Statement {
    let mut values = vec![
        AttributeValue::String(owner.source_stream().as_str().to_owned()),
        AttributeValue::Integer(index.into()),
        AttributeValue::String(USER_DEFINED_FMTID.to_owned()),
        AttributeValue::Integer(property.pid.into()),
        AttributeValue::String(property.name.to_owned()),
        AttributeValue::String(property.kind.to_owned()),
    ];
    values.extend(property.value.cloned());
    Statement {
        namespace: cadmpeg_ir::identity_namespace!("sldprt", "metadata", "configuration_property"),
        family: CARRIER_FACT,
        name: CARRIER_FACT.to_owned(),
        values,
    }
}

fn refusal(owner: Section<'_>, name: &str, selection: &Selection<'_>) -> LossNote {
    let carrier = owner.source_stream().as_str();
    match selection {
        Selection::Property(Property { pid, .. }) | Selection::Unusable(pid) => {
            SldprtLossCode::MetadataConfigurationPropertyValueUnsupported.note(format!(
                "Configuration-property {carrier} PID {pid} has no supported literal scalar fact."
            ))
        }
        Selection::SeveralIdentifiers => {
            SldprtLossCode::MetadataConfigurationPropertyAliasAmbiguous.note(format!(
                "Configuration-property {carrier} name {name:?} states multiple identifiers."
            ))
        }
        Selection::SeveralValues(pid) => {
            SldprtLossCode::MetadataConfigurationPropertyAliasAmbiguous.note(format!(
                "Configuration-property {carrier} name {name:?} states the repeated value \
                 identifier {pid}."
            ))
        }
    }
}

/// The configuration of `histories` that owns each carrier of `scan`, by
/// carrier index (`sldprt.md` §8.1). A carrier with no such configuration has
/// no entry.
pub(crate) fn owners(
    scan: &ContainerScan<'_>,
    histories: &[FeatureHistory],
) -> Result<BTreeMap<u32, ConfigurationId>, CodecError> {
    let configurations = || histories.iter().flat_map(|history| &history.configurations);
    let identified = configurations().any(|configuration| configuration.stated_id().is_some());
    let manifest = crate::container::has_manifest_configuration_rows(scan);
    let carriers = carriers(scan);
    let mut owners = BTreeMap::new();
    for (&index, carrier) in &carriers {
        let owner = match carrier {
            Some(_) if identified => sole(configurations().filter(|configuration| {
                configuration.stated_id().and_then(super::canonical_decimal) == Some(index)
            }))
            .filter(|configuration| {
                !manifest
                    || crate::container::manifest_configuration_name(scan, index_from_u32(index))
                        == Some(configuration.name.as_str())
            }),
            Some(Section::Compound(_)) if index == INDEX_WITHOUT_ID && carriers.len() == 1 => {
                sole(configurations())
            }
            _ => None,
        };
        if let Some(owner) = owner {
            owners.insert(index, neutral_configuration_id(&owner.id)?);
        }
    }
    Ok(owners)
}

pub(crate) fn bound(
    attribute: &SourceAttribute,
    owners: &BTreeMap<u32, ConfigurationId>,
) -> Option<SourceAttribute> {
    let [_, Some(AttributeValue::Integer(index)), _, _, Some(AttributeValue::String(name)), _, value @ ..] =
        attribute.values.as_slice()
    else {
        return None;
    };
    let owner = owners.get(&u32::try_from(*index).ok()?)?;
    Some(SourceAttribute {
        values: value.to_vec(),
        ..SourceAttribute::new(
            attribute.id.clone(),
            AttributeTarget::Configuration(owner.clone()).into(),
            name.clone(),
        )
    })
}

pub(crate) fn bind(attributes: &mut [SourceAttribute], owners: &BTreeMap<u32, ConfigurationId>) {
    for attribute in attributes {
        if is_attribute(attribute) {
            if let Some(bound) = bound(attribute, owners) {
                *attribute = bound;
            }
        }
    }
}

#[cfg(test)]
mod tests;
