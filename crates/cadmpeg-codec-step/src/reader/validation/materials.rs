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

/// Two densities that differ by at most this fraction of the larger state
/// the same density.
const DENSITY_AGREEMENT_RELATIVE_TOLERANCE: f64 = 1.0e-12;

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

enum Value {
    Name(String),
    Density(PositiveReal),
}

impl Value {
    /// Whether two statements of one quantity state the same value: the same
    /// name, or densities within [`DENSITY_AGREEMENT_RELATIVE_TOLERANCE`].
    fn agrees(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Name(left), Self::Name(right)) => left == right,
            (Self::Density(left), Self::Density(right)) => {
                (left.get() - right.get()).abs()
                    <= DENSITY_AGREEMENT_RELATIVE_TOLERANCE * left.get().max(right.get())
            }
            _ => false,
        }
    }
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
            } else {
                prototypes.get(&definition).copied()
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
    let mut unread_of = BTreeMap::<(&ProductDefinitionId, Kind), Vec<u64>>::new();
    for (&property, &(kind, target)) in &properties {
        let mut unread = |reason: &str| {
            unread_of.entry((target, kind)).or_default().push(property);
            unread(property, reason)
        };
        let listed = relations.get(&property).map_or(&[][..], Vec::as_slice);
        let representations = listed
            .iter()
            .map(|(_, representation)| *representation)
            .collect::<BTreeSet<_>>();
        let [Some(representation)] = representations.into_iter().collect::<Vec<_>>()[..] else {
            losses.push(unread(
                "it has no single property definition representation",
            ));
            continue;
        };
        let Some((item, record)) = single_item(exchange, representation) else {
            losses.push(unread("its representation has no single item"));
            continue;
        };
        let read = match kind {
            Kind::Name => material_name(exchange, item, record, &mut losses)
                .map(|name| (Value::Name(name), None, Vec::new())),
            Kind::Density => density(exchange, record, ctx)?,
        };
        let (value, unit, mut records) = match read {
            Ok(read) => read,
            Err(reason) => {
                losses.push(unread(reason));
                continue;
            }
        };
        records.extend([property, representation, item]);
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
        if !reads
            .iter()
            .all(|read| reads.iter().all(|other| read.value.agrees(&other.value)))
        {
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
        if let Some(passed) = unread_of.get(&(target, kind)) {
            let read = reads
                .iter()
                .map(|read| format!("#{}", read.property))
                .collect::<Vec<_>>()
                .join(", ");
            let passed = passed
                .iter()
                .map(|property| format!("#{property}"))
                .collect::<Vec<_>>()
                .join(", ");
            losses.push(StepLossCode::MaterialPropertyUnread.note(format!(
                "material properties {read} of product definition {target} are read beside the unread properties {passed} of the same quantity"
            )));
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

/// The one item of representation `representation` and its record: every
/// member of its item set references that record.
fn single_item(exchange: &Exchange, representation: u64) -> Option<(u64, &RawRecord)> {
    let record = exchange.records().get(representation)?;
    let values = super::super::representation::item_values(record)?;
    let items = values
        .iter()
        .map(ValueExt::reference)
        .collect::<Option<BTreeSet<_>>>()?;
    let [item] = items.into_iter().collect::<Vec<_>>()[..] else {
        return None;
    };
    Some((item, exchange.records().get(item)?))
}

/// The material name that a `DESCRIPTIVE_REPRESENTATION_ITEM` states in its
/// description, the last attribute of its descriptive partial in the simple
/// form and in a complex instance alike.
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
        .last()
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

/// A density with its unit record and the records of the conversion-based
/// units under it, or why the item states none.
type DensityRead = Result<(Value, Option<u64>, Vec<u64>), &'static str>;

/// The density in kilograms per cubic millimetre that a
/// `MEASURE_REPRESENTATION_ITEM` states in its unit, with that unit's record
/// and the records of the conversion-based units under it. The value and unit
/// follow the item name in the measure partial; where that partial holds
/// none, as in a complex instance, they are those of its `MEASURE_WITH_UNIT`
/// partial.
fn density(
    exchange: &Exchange,
    record: &RawRecord,
    ctx: &DecodeContext<'_>,
) -> Result<DensityRead, CodecError> {
    let Some(item) = record.partial("MEASURE_REPRESENTATION_ITEM") else {
        return Ok(Err("its item is not a measure representation item"));
    };
    let stated = |partial: &crate::parse::PartialRecord, first: usize| {
        Some((
            partial.parameters.get(first)?.typed_number()?,
            partial.parameters.get(first + 1)?.reference()?,
        ))
    };
    let Some((value, unit)) = stated(item, 1).or_else(|| {
        record
            .partial("MEASURE_WITH_UNIT")
            .and_then(|measure| stated(measure, 0))
    }) else {
        return Ok(Err("its measure states no number and unit"));
    };
    let mut records = Vec::new();
    let Some(scale) = density_scale(exchange, unit, &mut records, ctx)? else {
        return Ok(Err(
            "its unit is not one mass unit over the cube of one length unit",
        ));
    };
    Ok(PositiveReal::new(value * scale)
        .map(|density| (Value::Density(density), Some(unit), records))
        .ok_or("its density is not a positive number"))
}

/// Kilograms per cubic millimetre in one unit of the `DERIVED_UNIT` `unit`:
/// one mass unit at exponent one and one length unit at exponent minus
/// three. Adds the records of the conversion-based units to `records`.
fn density_scale(
    exchange: &Exchange,
    unit: u64,
    records: &mut Vec<u64>,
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
        if let Some(kilograms) = mass_scale_kg(exchange, base, &mut BTreeSet::new(), ctx)? {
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
        conversion_records(exchange, base, records, ctx)?;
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
fn mass_scale_kg(
    exchange: &Exchange,
    unit: u64,
    active: &mut BTreeSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<f64>, CodecError> {
    let _depth = ctx.enter_nested("step_mass_unit_scale_walk")?;
    if !active.insert(unit) {
        return Ok(None);
    }
    let Some(record) = exchange.records().get(unit) else {
        return Ok(None);
    };
    let scale = if let Some(unit) = record.partial("SI_UNIT") {
        if unit.parameters.get(1).and_then(ValueExt::enumeration) != Some("GRAM") {
            return Ok(None);
        }
        let prefix = match unit.parameters.first() {
            Some(crate::parse::Value::Omitted) => Some(1.0),
            Some(crate::parse::Value::Enumeration(prefix)) => si_prefix(prefix),
            _ => None,
        };
        prefix.map(|prefix| prefix * GRAM_IN_KILOGRAMS)
    } else {
        if record.partial("MASS_UNIT").is_none() {
            return Ok(None);
        }
        let Some((value, base)) = conversion_factor(exchange, record) else {
            return Ok(None);
        };
        mass_scale_kg(exchange, base, active, ctx)?.map(|base| value * base)
    };
    Ok(scale.filter(|scale| scale.is_finite() && *scale > 0.0))
}

/// The value and the base unit of the factor of a `CONVERSION_BASED_UNIT`.
fn conversion_factor(exchange: &Exchange, record: &RawRecord) -> Option<(f64, u64)> {
    let factor = exchange.records().get(
        record
            .partial("CONVERSION_BASED_UNIT")?
            .parameters
            .get(1)?
            .reference()?,
    )?;
    let parameters = || {
        factor
            .partials
            .iter()
            .flat_map(|partial| &partial.parameters)
    };
    Some((
        parameters().find_map(ValueExt::typed_number)?,
        parameters().find_map(ValueExt::reference)?,
    ))
}

/// Adds to `records` the factor records, base units and dimensional
/// exponents of the conversion-based units from `unit` down.
fn conversion_records(
    exchange: &Exchange,
    unit: u64,
    records: &mut Vec<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let _depth = ctx.enter_nested("step_conversion_unit_record_walk")?;
    let Some(record) = exchange.records().get(unit) else {
        return Ok(());
    };
    let Some(conversion) = record.partial("CONVERSION_BASED_UNIT") else {
        return Ok(());
    };
    let Some(factor) = conversion.parameters.get(1).and_then(ValueExt::reference) else {
        return Ok(());
    };
    if records.contains(&factor) {
        return Ok(());
    }
    records.push(factor);
    records.extend(
        record
            .partial("NAMED_UNIT")
            .and_then(|partial| partial.parameters.first())
            .and_then(ValueExt::reference),
    );
    if let Some((_, base)) = conversion_factor(exchange, record) {
        records.push(base);
        conversion_records(exchange, base, records, ctx)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
