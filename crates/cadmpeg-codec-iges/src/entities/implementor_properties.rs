// SPDX-License-Identifier: Apache-2.0
//! The values of implementor-defined Property Entities (Type 406 Forms 5001
//! through 9999) as attributes of the neutral records of their owners.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::ids::{AttributeId, IdentityKey};
use cadmpeg_ir::CadIr;

use super::geometry::SourceSequences;
use crate::directory::{DirectoryEntry, Subordinate};
use crate::parameter::{ParameterRecord, TokenValue};

/// States each property whose values are readable and whose owners each have a
/// neutral record, and adds its sequence to `decoded`. An independent property
/// without an owner is an attribute of the document.
pub(crate) fn state(
    ir: &mut CadIr,
    directory: &[DirectoryEntry],
    parameters: &[ParameterRecord],
    property_owners: &BTreeMap<u32, Vec<u32>>,
    sequences: &SourceSequences,
    decoded: &mut BTreeSet<u32>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let properties: Vec<_> = directory
        .iter()
        .filter(|entry| {
            entry.entity_type == 406 && crate::profile::implementor_defined_form(entry.form)
        })
        .collect();
    if properties.is_empty() {
        return Ok(());
    }
    let owners_of = |sequence: u32| {
        property_owners
            .get(&sequence)
            .into_iter()
            .flatten()
            .copied()
            .filter(move |owner| *owner != sequence)
    };
    let owners: BTreeSet<u32> = properties
        .iter()
        .flat_map(|property| owners_of(property.sequence))
        .collect();
    let targets = neutral_records(ir, &owners, sequences);
    let records = crate::parameter::by_directory(parameters);
    for property in properties {
        let Some(values) = records
            .get(&property.sequence)
            .and_then(|record| property_values(record))
        else {
            continue;
        };
        let mut owned = owners_of(property.sequence).peekable();
        let stated: Option<Vec<&AttributeTarget>> = if owned.peek().is_some() {
            owned
                .map(|owner| targets.get(&owner))
                .collect::<Option<Vec<_>>>()
                .map(|owners| owners.into_iter().flatten().collect())
        } else {
            (property.status.subordinate() == Some(Subordinate::Independent))
                .then(|| vec![&AttributeTarget::Document])
        };
        let Some(stated) = stated else {
            continue;
        };
        for (index, target) in stated.into_iter().enumerate() {
            ctx.charge_entities(1, "iges_implementor_properties")?;
            ir.model.attributes.push(SourceAttribute {
                values: values.clone(),
                ..SourceAttribute::new(
                    AttributeId::compose(
                        &cadmpeg_ir::identity_namespace!("iges", "model", "attribute"),
                        IdentityKey::encode_key_text(&format!(
                            "property.D{}.{index}",
                            property.sequence
                        )),
                    ),
                    target.clone().into(),
                    format!("property_form_{}", property.form),
                )
            });
        }
        decoded.insert(property.sequence);
    }
    Ok(())
}

/// The `NP` values of a property. `None` where the count or a value is
/// unreadable.
fn property_values(record: &ParameterRecord) -> Option<Vec<Option<AttributeValue>>> {
    let count = record.count(1)?;
    (0..count)
        .map(|index| {
            Some(match record.value(2_usize.checked_add(index)?)? {
                TokenValue::Omitted => None,
                TokenValue::Integer(value) => Some(AttributeValue::Integer(*value)),
                TokenValue::Real(value) => Some(AttributeValue::Float(*value)),
                TokenValue::String(text) => Some(AttributeValue::String(
                    String::from_utf8_lossy(text).into_owned(),
                )),
                TokenValue::Unreadable(_) => return None,
            })
        })
        .collect()
}

/// The neutral records of each source entity of `owners`, all of the first
/// kind it has: face, body, surface, curve, point, or drawing.
fn neutral_records(
    ir: &CadIr,
    owners: &BTreeSet<u32>,
    sequences: &SourceSequences,
) -> BTreeMap<u32, Vec<AttributeTarget>> {
    let mut targets: BTreeMap<u32, Vec<AttributeTarget>> = BTreeMap::new();
    let mut add = |found: Vec<(u32, AttributeTarget)>| {
        let earlier: BTreeSet<u32> = targets.keys().copied().collect();
        for (sequence, target) in found {
            if owners.contains(&sequence) && !earlier.contains(&sequence) {
                targets.entry(sequence).or_default().push(target);
            }
        }
    };
    let geometry = &ir.geometry;
    add(geometry
        .faces
        .iter()
        .filter_map(|face| {
            Some((
                sequences.face(&face.id)?,
                AttributeTarget::Face(face.id.clone()),
            ))
        })
        .collect());
    add(geometry
        .bodies
        .iter()
        .filter_map(|body| {
            Some((
                sequences.body(&body.id)?,
                AttributeTarget::Body(body.id.clone()),
            ))
        })
        .collect());
    add(geometry
        .surfaces
        .iter()
        .filter_map(|surface| {
            Some((
                sequences.surface(&surface.id)?,
                AttributeTarget::Surface(surface.id.clone()),
            ))
        })
        .collect());
    add(geometry
        .curves
        .iter()
        .filter_map(|curve| {
            Some((
                sequences.curve(&curve.id)?,
                AttributeTarget::Curve(curve.id.clone()),
            ))
        })
        .collect());
    add(geometry
        .points
        .iter()
        .filter_map(|point| {
            Some((
                sequences.point(&point.id)?,
                AttributeTarget::Point(point.id.clone()),
            ))
        })
        .collect());
    let drawings: BTreeSet<_> = ir
        .model
        .drawings
        .iter()
        .map(|drawing| &drawing.id)
        .collect();
    add(owners
        .iter()
        .map(|&owner| {
            (
                owner,
                crate::ids::drawing(&crate::ids::Stem::directory(owner)),
            )
        })
        .filter(|(_, id)| drawings.contains(id))
        .map(|(owner, id)| (owner, AttributeTarget::Drawing(id)))
        .collect());
    targets
}

#[cfg(test)]
mod tests;
