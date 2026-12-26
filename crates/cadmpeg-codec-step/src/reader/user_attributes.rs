// SPDX-License-Identifier: Apache-2.0
//! User-defined attributes: a `PROPERTY_DEFINITION` that a `GENERAL_PROPERTY`
//! of the same name is associated with, whose representation holds the
//! attribute's value. The owner is a part, an occurrence, or the geometry that
//! a shape aspect identifies.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AttributeId, IdentityKey, ProductDefinitionId};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::ids::{self, kind};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};

use super::pmi::Aspects;
use super::product::ProductData;
use super::source_entities::SourceEntity;
use super::{
    decode_text, measures, named_parameter, representation, string_text, RecordExt, StageOutcome,
    ValueExt,
};

const SEMANTIC_TEXT: &str = "semantic text";

const PART_COUNT: &str = "part user attributes";

struct Targets<'a> {
    by_shape: &'a BTreeMap<u64, ProductDefinitionId>,
    by_definition: &'a BTreeMap<u64, ProductDefinitionId>,
}

impl<'a> Targets<'a> {
    fn of(&self, definition: u64) -> Option<&'a ProductDefinitionId> {
        self.by_definition
            .get(&definition)
            .or_else(|| self.by_shape.get(&definition))
    }
}

/// The entities that hold an attribute, and why some or all of its owner is
/// not among them.
struct Holders {
    targets: Vec<InstanceTarget<AttributeTarget>>,
    missing: Option<String>,
}

fn holders(
    exchange: &Exchange,
    owner: u64,
    part: Option<&ProductDefinitionId>,
    aspects: &mut Aspects<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Holders, CodecError> {
    if let Some(part) = part {
        return Ok(Holders {
            targets: vec![AttributeTarget::ProductDefinition(part.clone()).into()],
            missing: None,
        });
    }
    if aspects.is_aspect(owner) {
        let mut members = aspects.members(owner, ctx)?;
        let complete = members.unresolved.is_empty();
        members.unresolved.retain(|&id| id != owner);
        let owner = record_name(exchange, owner);
        return Ok(Holders {
            targets: members
                .targets
                .into_iter()
                .map(|target| InstanceTarget {
                    entity: target.entity.into(),
                    path: target.path,
                    state: target.state,
                })
                .collect(),
            missing: (!complete).then(|| {
                if members.unresolved.is_empty() {
                    return format!("its owner {owner} identifies no decoded geometric item");
                }
                let names = members
                    .unresolved
                    .iter()
                    .map(|&id| record_name(exchange, id))
                    .collect::<Vec<_>>();
                format!(
                    "its owner {owner} has parts that are no decoded geometric item: {}",
                    names.join(", ")
                )
            }),
        });
    }
    let usage = exchange
        .records()
        .get(owner)
        .and_then(|record| named_parameter(record, "PRODUCT_DEFINITION_SHAPE", 2)?.reference())
        .unwrap_or(owner);
    let occurrence = aspects.occurrence(usage);
    Ok(Holders {
        missing: occurrence.is_none().then(|| {
            format!(
                "its owner {} is not a decoded part, occurrence, or shape aspect",
                record_name(exchange, owner)
            )
        }),
        targets: occurrence
            .map(|occurrence| AttributeTarget::Occurrence(occurrence).into())
            .into_iter()
            .collect(),
    })
}

fn record_name(exchange: &Exchange, id: u64) -> String {
    match exchange.records().get(id) {
        Some(record) => format!("{} #{id}", record.partials.first().name),
        None => format!("#{id}"),
    }
}

impl From<SourceEntity> for AttributeTarget {
    fn from(entity: SourceEntity) -> Self {
        match entity {
            SourceEntity::Body(body) => Self::Body(body),
            SourceEntity::Face(face) => Self::Face(face),
            SourceEntity::Edge(edge) => Self::Edge(edge),
            SourceEntity::Vertex(vertex) => Self::Vertex(vertex),
            SourceEntity::Point(point) => Self::Point(point),
            SourceEntity::Curve(curve) => Self::Curve(curve),
            SourceEntity::Surface(surface) => Self::Surface(surface),
            SourceEntity::Mesh(mesh) => Self::Tessellation(mesh),
        }
    }
}

pub(super) fn decode(
    exchange: &Exchange,
    products: &ProductData,
    aspects: &mut Aspects<'_>,
    ir: &mut CadIr,
    ctx: &DecodeContext<'_>,
) -> Result<StageOutcome<()>, CodecError> {
    let mut claims = HashSet::new();
    let mut losses = Vec::new();
    if !exchange.has_entity("PROPERTY_DEFINITION") {
        return Ok(StageOutcome {
            value: (),
            claims: claims.into(),
            notes: Vec::new(),
            losses,
        });
    }
    let targets = Targets {
        by_shape: &products.product_definition_ids_by_shape,
        by_definition: &products.prototypes_by_definition,
    };
    let mut relations = BTreeMap::<u64, Vec<(u64, Option<u64>)>>::new();
    for (relation, record) in exchange.entities("PROPERTY_DEFINITION_REPRESENTATION") {
        let Some(partial) = record.partial("PROPERTY_DEFINITION_REPRESENTATION") else {
            continue;
        };
        if let Some(property) = partial.parameters.first().and_then(ValueExt::reference) {
            let representation = partial.parameters.get(1).and_then(ValueExt::reference);
            relations
                .entry(property)
                .or_default()
                .push((relation, representation));
        }
    }

    let mut associations = BTreeMap::<u64, Vec<(u64, u64, Option<String>)>>::new();
    for (association, record) in exchange.entities("GENERAL_PROPERTY_ASSOCIATION") {
        let Some(partial) = record.partial("GENERAL_PROPERTY_ASSOCIATION") else {
            continue;
        };
        let (Some(general), Some(property)) = (
            partial.parameters.get(2).and_then(ValueExt::reference),
            partial.parameters.get(3).and_then(ValueExt::reference),
        ) else {
            continue;
        };
        let name = exchange
            .records()
            .get(general)
            .and_then(|record| record.partial("GENERAL_PROPERTY"))
            .and_then(|partial| partial.parameters.get(1))
            .and_then(|value| {
                decode_text(
                    exchange,
                    value,
                    &mut losses,
                    general,
                    "general property name",
                    StepLossCode::MetadataStringInvalid,
                )
            });
        associations
            .entry(property)
            .or_default()
            .push((association, general, name));
    }

    let mut found = BTreeMap::<&ProductDefinitionId, usize>::new();
    let mut attributes = Vec::new();
    for (&property, linked) in &associations {
        let Some(definition) = exchange
            .records()
            .get(property)
            .and_then(|record| record.partial("PROPERTY_DEFINITION"))
        else {
            continue;
        };
        let owner = definition.parameters.get(2).and_then(ValueExt::reference);
        let part = owner.and_then(|owner| targets.of(owner));
        let name = match definition
            .parameters
            .first()
            .map(|value| string_text(exchange, value, property, "property"))
        {
            Some(Ok(Some(name))) => name,
            Some(Err(_)) => {
                if let Some(part) = part {
                    *found.entry(part).or_default() += 1;
                }
                losses.push(StepLossCode::UserAttributeUnread.note(format!(
                    "user-defined attribute of property #{property} is not read: its name is not valid text"
                )));
                continue;
            }
            _ => continue,
        };
        if name.trim().is_empty() || name.eq_ignore_ascii_case(SEMANTIC_TEXT) {
            continue;
        }
        let unread = |reason: &str| {
            StepLossCode::UserAttributeUnread.note(format!(
                "user-defined attribute '{name}' of property #{property} is not read: {reason}"
            ))
        };
        if let Some(part) = part {
            *found.entry(part).or_default() += 1;
        }
        if !linked
            .iter()
            .all(|(_, _, general)| general.as_deref() == Some(name.as_str()))
        {
            losses.push(unread(
                "a general property associated with it has another name",
            ));
            continue;
        }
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
        let Some((item, item_record)) = representation::single_item(exchange, representation)
        else {
            losses.push(unread("its representation has no single item"));
            continue;
        };
        let read = match attribute_value(exchange, item, item_record, &mut losses, ctx)? {
            Ok(read) => read,
            Err(reason) => {
                losses.push(unread(reason));
                continue;
            }
        };
        let (value, unit) = match read {
            Read::Plain(value) => (value, None),
            Read::Measure { number, unit } => {
                let unit = match unit {
                    MeasureUnit::Stated(unit) => Some(unit),
                    MeasureUnit::OfContext(measure) => {
                        context_unit(exchange, representation, measure)
                    }
                };
                let Some(unit) = unit else {
                    losses.push(unread(
                        "its measure has no unit, and its context assigns no single unit of that kind",
                    ));
                    continue;
                };
                let (scale, quantity) = match measures::canonical(exchange, unit, ctx)? {
                    Ok(scale) => scale,
                    Err(name) => {
                        losses.push(unread(&format!(
                            "its unit {name} has no known canonical unit"
                        )));
                        continue;
                    }
                };
                let Some(value) = AttributeValue::quantity(number * scale, quantity) else {
                    losses.push(unread("its number is not finite in the canonical unit"));
                    continue;
                };
                (value, Some(unit))
            }
        };
        let Some(owner) = owner else {
            losses.push(unread("it names no owner"));
            continue;
        };
        let holders = holders(exchange, owner, part, aspects, ctx)?;
        losses.extend(holders.missing.as_deref().map(unread));
        if holders.targets.is_empty() {
            continue;
        }
        let single = holders.targets.len() == 1;
        for (ordinal, target) in holders.targets.into_iter().enumerate() {
            let key = IdentityKey::from(property);
            attributes.push(SourceAttribute {
                id: AttributeId::from(ids::data(
                    kind!("user_attribute"),
                    if single { key } else { key.dash(ordinal) },
                )),
                target,
                name: name.clone(),
                values: vec![Some(value.clone())],
            });
        }
        if let Some(unit) = unit {
            measures::claim_unit(exchange, unit, &mut claims, ctx)?;
        }
        claims.extend([property, representation, item]);
        claims.extend(listed.iter().map(|(relation, _)| *relation));
        claims.extend(
            linked
                .iter()
                .flat_map(|(association, general, _)| [*association, *general]),
        );
    }

    for (definition, stated) in part_counts(exchange, &targets, &mut losses) {
        let actual = found.get(definition).copied().unwrap_or(0);
        if actual != stated {
            losses.push(StepLossCode::UserAttributeCountDiffers.note(format!(
                "product definition {definition} states {stated} {PART_COUNT} and the decode \
                 finds {actual}"
            )));
        }
    }
    let (aspect_claims, aspect_losses) = aspects.take_outcome();
    claims.extend(aspect_claims);
    losses.extend(aspect_losses);
    ir.model.attributes.extend(attributes);
    Ok(StageOutcome {
        value: (),
        claims: claims.into(),
        notes: Vec::new(),
        losses,
    })
}

enum Read<'a> {
    Plain(AttributeValue),
    Measure { number: f64, unit: MeasureUnit<'a> },
}

enum MeasureUnit<'a> {
    Stated(u64),
    /// The unit that the representation context assigns to a measure of this
    /// type.
    OfContext(&'a str),
}

fn context_unit(exchange: &Exchange, representation: u64, measure: &str) -> Option<u64> {
    let measure = ["POSITIVE_", "NON_NEGATIVE_"]
        .iter()
        .find_map(|prefix| measure.strip_prefix(prefix))
        .unwrap_or(measure);
    let kind = format!("{}_UNIT", measure.strip_suffix("_MEASURE")?);
    let record = exchange.records().get(representation)?;
    let context = representation::parameters(record)?.get(2)?.reference()?;
    let context = exchange.records().get(context)?;
    let units =
        super::geometry::assigned_units_of(context, &kind, exchange).collect::<BTreeSet<_>>();
    match units.into_iter().collect::<Vec<_>>()[..] {
        [unit] => Some(unit),
        _ => None,
    }
}

fn item_value<'a>(record: &'a RawRecord, partial: &str, literals: &[&str]) -> Option<&'a Value> {
    let own = record.partial(partial)?;
    if record.partials.len() == 1 {
        return match own.parameters.as_slice() {
            [_, value] => Some(value),
            _ => None,
        };
    }
    if let [value] = own.parameters.as_slice() {
        return Some(value);
    }
    literals.iter().find_map(
        |literal| match record.partial(literal)?.parameters.as_slice() {
            [value] => Some(value),
            _ => None,
        },
    )
}

const INTEGER_LITERALS: [&str; 2] = ["INT_LITERAL", "LITERAL_NUMBER"];
const REAL_LITERALS: [&str; 2] = ["REAL_LITERAL", "LITERAL_NUMBER"];
const BOOLEAN_LITERALS: [&str; 1] = ["BOOLEAN_LITERAL"];

fn attribute_value<'a>(
    exchange: &Exchange,
    id: u64,
    record: &'a RawRecord,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<Result<Read<'a>, &'static str>, CodecError> {
    let _depth = ctx.enter_nested("step_user_attribute_value")?;
    let mut text = |value: &Value| {
        decode_text(
            exchange,
            value,
            losses,
            id,
            "user attribute text",
            StepLossCode::MetadataStringInvalid,
        )
    };
    let real = |value: &Value| value.typed_number().and_then(FiniteReal::new);
    let number = |value: &Value| match integral(value) {
        Some(integer) => Some(AttributeValue::Integer(integer)),
        None => real(value).map(AttributeValue::Float),
    };
    let has = |partial: &str| record.partial(partial).is_some();
    let plain = if has("DESCRIPTIVE_REPRESENTATION_ITEM") {
        item_value(record, "DESCRIPTIVE_REPRESENTATION_ITEM", &[])
            .and_then(&mut text)
            .map(AttributeValue::String)
            .ok_or("its descriptive item states no text")
    } else if has("INTEGER_REPRESENTATION_ITEM") {
        item_value(record, "INTEGER_REPRESENTATION_ITEM", &INTEGER_LITERALS)
            .and_then(integral)
            .map(AttributeValue::Integer)
            .ok_or("its integer item states no integer")
    } else if has("REAL_REPRESENTATION_ITEM") {
        item_value(record, "REAL_REPRESENTATION_ITEM", &REAL_LITERALS)
            .and_then(real)
            .map(AttributeValue::Float)
            .ok_or("its real item states no finite number")
    } else if has("BOOLEAN_REPRESENTATION_ITEM") {
        item_value(record, "BOOLEAN_REPRESENTATION_ITEM", &BOOLEAN_LITERALS)
            .and_then(ValueExt::logical)
            .map(AttributeValue::Boolean)
            .ok_or("its boolean item states no true or false")
    } else if has("VALUE_REPRESENTATION_ITEM") {
        match item_value(record, "VALUE_REPRESENTATION_ITEM", &[]) {
            Some(Value::Typed(kind, inner)) if kind == "COUNT_MEASURE" => {
                number(inner).ok_or("its count states no finite number")
            }
            Some(Value::Typed(kind, inner))
                if matches!(
                    kind.as_str(),
                    "NUMERIC_MEASURE" | "RATIO_MEASURE" | "POSITIVE_RATIO_MEASURE"
                ) =>
            {
                real(inner)
                    .map(AttributeValue::Float)
                    .ok_or("its number is not finite")
            }
            Some(Value::Typed(kind, inner))
                if matches!(kind.as_str(), "DESCRIPTIVE_MEASURE" | "LABEL" | "TEXT") =>
            {
                text(inner)
                    .map(AttributeValue::String)
                    .ok_or("its text value states no text")
            }
            Some(Value::Typed(kind, inner)) => {
                return Ok(inner
                    .typed_number()
                    .map(|number| Read::Measure {
                        number,
                        unit: MeasureUnit::OfContext(kind.as_str()),
                    })
                    .ok_or("its measure states no number"));
            }
            _ => Err("its value is not a typed value"),
        }
    } else if has("MEASURE_REPRESENTATION_ITEM") {
        return Ok(measures::value_and_unit(record)
            .map(|(number, unit)| Read::Measure {
                number,
                unit: MeasureUnit::Stated(unit),
            })
            .ok_or("its measure states no number and unit"));
    } else {
        Err("its item is of a kind that the decoder does not read")
    };
    Ok(plain.map(Read::Plain))
}

fn integral(value: &Value) -> Option<i64> {
    value.integer().or_else(|| {
        let number = value.typed_number()?;
        (number.fract() == 0.0)
            .then(|| cadmpeg_core::convert::truncate_f64_to_i64(number))
            .flatten()
    })
}

fn part_counts<'a>(
    exchange: &Exchange,
    targets: &Targets<'a>,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<&'a ProductDefinitionId, usize> {
    let mut properties = BTreeMap::new();
    for (id, record) in exchange.entities("PROPERTY_DEFINITION") {
        let Some(partial) = record.partial("PROPERTY_DEFINITION") else {
            continue;
        };
        let named = partial
            .parameters
            .first()
            .and_then(|value| string_text(exchange, value, id, "property").ok().flatten())
            .is_some_and(|name| name.eq_ignore_ascii_case("attribute validation property"));
        if let Some(target) = named
            .then(|| partial.parameters.get(2).and_then(ValueExt::reference))
            .flatten()
            .and_then(|definition| targets.of(definition))
        {
            properties.insert(id, target);
        }
    }
    let mut stated = BTreeMap::<&ProductDefinitionId, BTreeSet<usize>>::new();
    let mut unreadable = BTreeSet::new();
    for (_, record) in exchange.entities("PROPERTY_DEFINITION_REPRESENTATION") {
        let Some(partial) = record.partial("PROPERTY_DEFINITION_REPRESENTATION") else {
            continue;
        };
        let (Some((property, target)), Some(representation)) = (
            partial
                .parameters
                .first()
                .and_then(ValueExt::reference)
                .and_then(|property| properties.get(&property).map(|target| (property, *target))),
            partial
                .parameters
                .get(1)
                .and_then(ValueExt::reference)
                .and_then(|representation| exchange.records().get(representation)),
        ) else {
            continue;
        };
        for item_id in representation::items(representation).into_iter().flatten() {
            let Some(item) = exchange.records().get(item_id) else {
                continue;
            };
            let name = item
                .partial("REPRESENTATION_ITEM")
                .or_else(|| item.partials.iter().next())
                .and_then(|partial| partial.parameters.first())
                .and_then(|value| string_text(exchange, value, item_id, "item").ok().flatten());
            if !name.is_some_and(|name| name.eq_ignore_ascii_case(PART_COUNT)) {
                continue;
            }
            let value = item_value(item, "INTEGER_REPRESENTATION_ITEM", &INTEGER_LITERALS)
                .or_else(|| item_value(item, "VALUE_REPRESENTATION_ITEM", &[]))
                .or_else(|| item_value(item, "REAL_REPRESENTATION_ITEM", &REAL_LITERALS));
            match value
                .and_then(integral)
                .and_then(|count| usize::try_from(count).ok())
            {
                Some(count) => {
                    stated.entry(target).or_default().insert(count);
                }
                None => {
                    unreadable.insert(target);
                    losses.push(StepLossCode::UserAttributeCountUnread.note(format!(
                        "attribute validation property #{property} states no readable count of \
                         {PART_COUNT} in item #{item_id}; the count is not compared"
                    )));
                }
            }
        }
    }
    let mut counts = BTreeMap::new();
    for (target, values) in stated {
        if unreadable.contains(target) {
            continue;
        }
        match values.into_iter().collect::<Vec<_>>()[..] {
            [count] => {
                counts.insert(target, count);
            }
            _ => losses.push(StepLossCode::UserAttributeCountUnread.note(format!(
                "the attribute validation properties of product definition {target} state \
                 different counts of {PART_COUNT}; the count is not compared"
            ))),
        }
    }
    counts
}

#[cfg(test)]
mod tests;
