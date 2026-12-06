// SPDX-License-Identifier: Apache-2.0
//! Material properties of a part: the material name and the density that a
//! `PROPERTY_DEFINITION` named `material property` states for a
//! `PRODUCT_DEFINITION`.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{MassPropertiesId, PhysicalMaterialId, ProductDefinitionId};
use cadmpeg_ir::physics::{MassProperties, PhysicalMaterial, PhysicsTarget};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveReal;

use crate::ids::{self, kind};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord};

use super::super::geometry::{si_prefix, unit_scale_mm};
use super::super::{decode_text, string_text, RecordExt, ValueExt};
use super::collect_unit_records;

/// Kilograms in one gram.
const GRAM_IN_KILOGRAMS: f64 = 1.0e-3;

/// What a material property states.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Name,
    Density,
}

/// One read material property and the records it consumed.
struct Read {
    property: u64,
    value: Value,
    records: Vec<u64>,
    unit: Option<u64>,
}

#[derive(PartialEq)]
enum Value {
    Name(String),
    Density(PositiveReal),
}

/// The material properties that `exchange` states, as physical materials and
/// mass properties of their product definitions. Returns the records read and
/// the losses of the properties that stay unread.
pub(super) fn decode(
    exchange: &Exchange,
    definitions_by_shape: &BTreeMap<u64, ProductDefinitionId>,
    ir: &mut CadIr,
    ctx: &DecodeContext<'_>,
) -> Result<(HashSet<u64>, Vec<LossNote>), CodecError> {
    let mut losses = Vec::new();
    let unread = |property: u64, reason: &str| {
        StepLossCode::MaterialPropertyUnread.note(format!(
            "material property #{property} is not read: {reason}"
        ))
    };
    let mut prototypes = BTreeMap::<u64, &ProductDefinitionId>::new();
    for (shape, record) in exchange.entities("PRODUCT_DEFINITION_SHAPE") {
        if let (Some(definition), Some(prototype)) = (
            record
                .partial("PRODUCT_DEFINITION_SHAPE")
                .and_then(|partial| partial.parameters.get(2))
                .and_then(ValueExt::reference),
            definitions_by_shape.get(&shape),
        ) {
            prototypes.insert(definition, prototype);
        }
    }
    let mut properties = BTreeMap::new();
    for (id, record) in exchange.entities("PROPERTY_DEFINITION") {
        let Some(property) = record.partial("PROPERTY_DEFINITION") else {
            continue;
        };
        let text = |index: usize| {
            property
                .parameters
                .get(index)
                .and_then(|value| string_text(exchange, value, id, "property").ok().flatten())
        };
        if !text(0).is_some_and(|name| name.eq_ignore_ascii_case("material property")) {
            continue;
        }
        let kind = match text(1).as_deref() {
            Some(description) if description.eq_ignore_ascii_case("material name") => Kind::Name,
            Some(description) if description.eq_ignore_ascii_case("density of part") => {
                Kind::Density
            }
            _ => {
                losses.push(unread(
                    id,
                    "its description names no quantity that the decoder reads",
                ));
                continue;
            }
        };
        let definition = property.parameters.get(2).and_then(ValueExt::reference);
        let target = definition.and_then(|definition| {
            let record = exchange.records().get(definition)?;
            if record.partial("PRODUCT_DEFINITION_SHAPE").is_some() {
                definitions_by_shape.get(&definition)
            } else if record.partial("PRODUCT_DEFINITION").is_some() {
                prototypes.get(&definition).copied()
            } else {
                None
            }
        });
        let Some(target) = target else {
            losses.push(unread(
                id,
                "its definition is not a product definition or product definition shape that \
                 the decode reads",
            ));
            continue;
        };
        properties.insert(id, (kind, target));
    }
    if properties.is_empty() {
        return Ok((HashSet::new(), losses));
    }
    let mut relations = BTreeMap::<u64, Vec<(u64, Option<u64>)>>::new();
    for (relation_id, record) in exchange.entities("PROPERTY_DEFINITION_REPRESENTATION") {
        let Some(relation) = record.partial("PROPERTY_DEFINITION_REPRESENTATION") else {
            continue;
        };
        let Some(property) = relation.parameters.first().and_then(ValueExt::reference) else {
            continue;
        };
        if properties.contains_key(&property) {
            let representation = relation.parameters.get(1).and_then(ValueExt::reference);
            relations
                .entry(property)
                .or_default()
                .push((relation_id, representation));
        }
    }

    let mut by_target = BTreeMap::<(&ProductDefinitionId, Kind), Vec<Read>>::new();
    for (&property, &(kind, target)) in &properties {
        let listed = relations.get(&property).map_or(&[][..], Vec::as_slice);
        let representations = listed
            .iter()
            .map(|(_, representation)| *representation)
            .collect::<BTreeSet<_>>();
        let [Some(representation)] = representations.into_iter().collect::<Vec<_>>()[..] else {
            losses.push(unread(
                property,
                "it has no single property definition representation",
            ));
            continue;
        };
        let Some(item) = single_item(exchange, representation) else {
            losses.push(unread(property, "its representation has no single item"));
            continue;
        };
        let Some(record) = exchange.records().get(item) else {
            losses.push(unread(property, "its item record is absent"));
            continue;
        };
        let read = match kind {
            Kind::Name => material_name(exchange, item, record, &mut losses)
                .map(|name| (Value::Name(name), None)),
            Kind::Density => density(exchange, record, ctx)?,
        };
        let (value, unit) = match read {
            Ok(read) => read,
            Err(reason) => {
                losses.push(unread(property, reason));
                continue;
            }
        };
        let mut records = vec![property, representation, item];
        records.extend(listed.iter().map(|(relation, _)| *relation));
        by_target.entry((target, kind)).or_default().push(Read {
            property,
            value,
            records,
            unit,
        });
    }

    let mut claims = HashSet::new();
    let mut targets = BTreeMap::<&ProductDefinitionId, (Vec<Read>, Vec<Read>)>::new();
    for ((target, kind), reads) in by_target {
        if reads.iter().any(|read| read.value != reads[0].value) {
            let listed = reads
                .iter()
                .map(|read| format!("#{}", read.property))
                .collect::<Vec<_>>()
                .join(", ");
            losses.push(StepLossCode::MaterialPropertyUnread.note(format!(
                "material properties {listed} state different values of one quantity of \
                 product definition {target}; none is read"
            )));
            continue;
        }
        let slot = targets.entry(target).or_default();
        match kind {
            Kind::Name => slot.0 = reads,
            Kind::Density => slot.1 = reads,
        }
    }

    for (target, (names, densities)) in targets {
        let material = names.first().and_then(|read| match &read.value {
            Value::Name(name) => Some((read.property, name.clone())),
            Value::Density(_) => None,
        });
        let material = material.map(|(property, name)| {
            let id = PhysicalMaterialId::from(ids::data(kind!("physical_material"), property));
            ir.model.physical_materials.push(PhysicalMaterial {
                id: id.clone(),
                name: Some(name),
                density: None,
                static_friction: None,
                dynamic_friction: None,
                restitution: None,
            });
            id
        });
        let density_value = densities.first().and_then(|read| match read.value {
            Value::Density(value) => Some(value),
            Value::Name(_) => None,
        });
        let Some(key) = names
            .iter()
            .chain(&densities)
            .map(|read| read.property)
            .min()
        else {
            continue;
        };
        ir.model.mass_properties.push(MassProperties {
            id: MassPropertiesId::from(ids::data(kind!("mass_properties"), key)),
            target: InstanceTarget::new(PhysicsTarget::Definition {
                definition: target.clone(),
            }),
            mass: None,
            density: density_value,
            center_of_mass: None,
            inertia: None,
            material,
        });
        for read in names.iter().chain(&densities) {
            claims.extend(read.records.iter().copied());
            if let Some(unit) = read.unit {
                collect_unit_records(unit, exchange, &mut claims);
            }
        }
    }
    Ok((claims, losses))
}

/// The one item of representation `representation`.
fn single_item(exchange: &Exchange, representation: u64) -> Option<u64> {
    let record = exchange.records().get(representation)?;
    let items = super::super::representation::items(record)?.collect::<BTreeSet<_>>();
    let mut items = items.into_iter();
    match (items.next(), items.next()) {
        (Some(item), None) => Some(item),
        _ => None,
    }
}

/// The material name that a `DESCRIPTIVE_REPRESENTATION_ITEM` states in its
/// description.
fn material_name(
    exchange: &Exchange,
    id: u64,
    record: &RawRecord,
    losses: &mut Vec<LossNote>,
) -> Result<String, &'static str> {
    let item = record
        .partial("DESCRIPTIVE_REPRESENTATION_ITEM")
        .ok_or("its item is not a descriptive representation item")?;
    item.parameters
        .get(1)
        .and_then(|value| {
            decode_text(
                exchange,
                value,
                losses,
                id,
                "material name",
                StepLossCode::MetadataStringInvalid,
            )
        })
        .filter(|name| !name.trim().is_empty())
        .ok_or("its item states no material name in its description")
}

/// The density in kilograms per cubic millimetre that a
/// `MEASURE_REPRESENTATION_ITEM` states in its unit, with that unit's record.
fn density(
    exchange: &Exchange,
    record: &RawRecord,
    ctx: &DecodeContext<'_>,
) -> Result<Result<(Value, Option<u64>), &'static str>, CodecError> {
    let Some(item) = record.partial("MEASURE_REPRESENTATION_ITEM") else {
        return Ok(Err("its item is not a measure representation item"));
    };
    let (Some(value), Some(unit)) = (
        item.parameters.get(1).and_then(ValueExt::typed_number),
        item.parameters.get(2).and_then(ValueExt::reference),
    ) else {
        return Ok(Err("its measure states no number and unit"));
    };
    let Some(scale) = density_scale(exchange, unit, ctx)? else {
        return Ok(Err(
            "its unit is not one mass unit over the cube of one length unit",
        ));
    };
    Ok(PositiveReal::new(value * scale)
        .map(|density| (Value::Density(density), Some(unit)))
        .ok_or("its density is not a positive number"))
}

/// Kilograms per cubic millimetre in one unit of the `DERIVED_UNIT`
/// `unit`: one SI mass unit at exponent one and one length unit at exponent
/// minus three.
fn density_scale(
    exchange: &Exchange,
    unit: u64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<f64>, CodecError> {
    let Some(elements) = exchange
        .records()
        .get(unit)
        .and_then(|record| record.partial("DERIVED_UNIT"))
        .and_then(|partial| partial.parameters.first())
        .and_then(ValueExt::list)
    else {
        return Ok(None);
    };
    let mut mass = None;
    let mut length = None;
    for element in elements {
        let Some((base, exponent)) = element.reference().and_then(|element| {
            let element = exchange.records().get(element)?;
            let element = element.partial("DERIVED_UNIT_ELEMENT")?;
            Some((
                element.parameters.first()?.reference()?,
                element.parameters.get(1)?.number()?,
            ))
        }) else {
            return Ok(None);
        };
        if let Some(kilograms) = mass_scale_kg(exchange, base, &mut BTreeSet::new()) {
            if exponent != 1.0 || mass.replace(kilograms).is_some() {
                return Ok(None);
            }
        } else if let Some(millimetres) = unit_scale_mm(base, exchange, &mut BTreeSet::new(), ctx)?
        {
            if exponent != -3.0 || length.replace(millimetres.get()).is_some() {
                return Ok(None);
            }
        } else {
            return Ok(None);
        }
    }
    Ok(match (mass, length) {
        (Some(kilograms), Some(millimetres)) => {
            Some(kilograms / millimetres.powi(3)).filter(|scale| scale.is_finite() && *scale > 0.0)
        }
        _ => None,
    })
}

/// Kilograms in one mass unit `unit`: an `SI_UNIT` gram with its prefix, or
/// a `CONVERSION_BASED_UNIT` of one.
fn mass_scale_kg(exchange: &Exchange, unit: u64, active: &mut BTreeSet<u64>) -> Option<f64> {
    if !active.insert(unit) {
        return None;
    }
    let record = exchange.records().get(unit)?;
    let scale = if let Some(unit) = record.partial("SI_UNIT") {
        if unit.parameters.get(1)?.enumeration()? != "GRAM" {
            return None;
        }
        let prefix = match unit.parameters.first()? {
            crate::parse::Value::Omitted => 1.0,
            crate::parse::Value::Enumeration(prefix) => si_prefix(prefix)?,
            _ => return None,
        };
        prefix * GRAM_IN_KILOGRAMS
    } else {
        let unit = record.partial("CONVERSION_BASED_UNIT")?;
        let factor = exchange
            .records()
            .get(unit.parameters.get(1)?.reference()?)?;
        let value = factor
            .partials
            .iter()
            .flat_map(|partial| &partial.parameters)
            .find_map(ValueExt::typed_number)?;
        let base = factor
            .partials
            .iter()
            .flat_map(|partial| &partial.parameters)
            .find_map(ValueExt::reference)?;
        value * mass_scale_kg(exchange, base, active)?
    };
    Some(scale).filter(|scale| scale.is_finite() && *scale > 0.0)
}

#[cfg(test)]
mod tests;
