// SPDX-License-Identifier: Apache-2.0
//! User-defined attributes of parts: a `PROPERTY_DEFINITION` that a
//! `GENERAL_PROPERTY` of the same name is associated with, whose
//! representation holds the attribute's value.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AttributeId, IdentityKey, ProductDefinitionId};
use cadmpeg_ir::scalar::FiniteReal;

use crate::ids::{self, kind};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};

use super::{string_text, RecordExt, StageOutcome, ValueExt};

/// The value kinds that an `attribute validation property` counts.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Kind {
    Text,
    Integer,
    Real,
}

impl Kind {
    fn counted_name(self) -> &'static str {
        match self {
            Self::Text => "text user attributes",
            Self::Integer => "integer user attributes",
            Self::Real => "real user attributes",
        }
    }
}

/// The user-defined attributes of the parts that `exchange` states, as
/// source attributes of their product definitions.
pub(super) fn decode(
    exchange: &Exchange,
    definitions_by_shape: &BTreeMap<u64, ProductDefinitionId>,
    ir: &mut CadIr,
    ctx: &DecodeContext<'_>,
) -> Result<StageOutcome<()>, CodecError> {
    let mut claims = HashSet::new();
    let mut losses = Vec::new();
    if !exchange.has_entity("GENERAL_PROPERTY_ASSOCIATION") {
        return Ok(StageOutcome {
            value: (),
            claims,
            notes: Vec::new(),
            losses,
        });
    }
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
    let target_of = |definition: u64| -> Option<&ProductDefinitionId> {
        let record = exchange.records().get(definition)?;
        if record.partial("PRODUCT_DEFINITION_SHAPE").is_some() {
            definitions_by_shape.get(&definition)
        } else {
            prototypes.get(&definition).copied()
        }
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

    let mut read = BTreeMap::<&ProductDefinitionId, BTreeMap<Kind, usize>>::new();
    let mut attributes = Vec::new();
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
        let Some(general_name) = exchange
            .records()
            .get(general)
            .and_then(|record| record.partial("GENERAL_PROPERTY"))
            .and_then(|partial| partial.parameters.get(1))
            .and_then(|value| {
                string_text(exchange, value, general, "property")
                    .ok()
                    .flatten()
            })
        else {
            continue;
        };
        let Some(definition) = exchange
            .records()
            .get(property)
            .and_then(|record| record.partial("PROPERTY_DEFINITION"))
        else {
            continue;
        };
        let Some(name) = definition
            .parameters
            .first()
            .and_then(|value| {
                string_text(exchange, value, property, "property")
                    .ok()
                    .flatten()
            })
            .filter(|name| *name == general_name && !name.trim().is_empty())
        else {
            continue;
        };
        let Some(target) = definition
            .parameters
            .get(2)
            .and_then(ValueExt::reference)
            .and_then(target_of)
        else {
            continue;
        };
        let unread = |reason: &str| {
            StepLossCode::UserAttributeUnread.note(format!(
                "user-defined attribute '{name}' of property #{property} is not read: {reason}"
            ))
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
        let Some((item, item_record)) = single_item(exchange, representation) else {
            losses.push(unread("its representation has no single item"));
            continue;
        };
        let (kind, value) = match attribute_value(exchange, item, item_record, ctx)? {
            Ok(read) => read,
            Err(reason) => {
                losses.push(unread(reason));
                continue;
            }
        };
        *read.entry(target).or_default().entry(kind).or_default() += 1;
        attributes.push(SourceAttribute {
            id: AttributeId::from(ids::data(
                kind!("user_attribute"),
                IdentityKey::from(property),
            )),
            target: AttributeTarget::ProductDefinition(target.clone()).into(),
            name,
            values: vec![Some(value)],
        });
        claims.extend([association, general, property, representation, item]);
        claims.extend(listed.iter().map(|(relation, _)| *relation));
    }

    for (definition, counted) in validation_counts(exchange, &target_of) {
        let found = read.get(definition);
        for (kind, stated) in counted {
            let actual = found
                .and_then(|found| found.get(&kind))
                .copied()
                .unwrap_or(0);
            if actual != stated {
                losses.push(StepLossCode::UserAttributeCountDiffers.note(format!(
                    "product definition {definition} states {stated} {} and the decode reads \
                     {actual}",
                    kind.counted_name()
                )));
            }
        }
    }
    ir.model.attributes.extend(attributes);
    Ok(StageOutcome {
        value: (),
        claims,
        notes: Vec::new(),
        losses,
    })
}

/// The one item of representation `representation` and its record: every
/// member of its item set references that record.
fn single_item(exchange: &Exchange, representation: u64) -> Option<(u64, &RawRecord)> {
    let record = exchange.records().get(representation)?;
    let values = super::representation::item_values(record)?;
    let items = values
        .iter()
        .map(ValueExt::reference)
        .collect::<Option<BTreeSet<_>>>()?;
    let [item] = items.into_iter().collect::<Vec<_>>()[..] else {
        return None;
    };
    Some((item, exchange.records().get(item)?))
}

/// The value of an attribute item, or why it is not read.
fn attribute_value(
    exchange: &Exchange,
    id: u64,
    record: &RawRecord,
    ctx: &DecodeContext<'_>,
) -> Result<Result<(Kind, AttributeValue), &'static str>, CodecError> {
    let _depth = ctx.enter_nested("step_user_attribute_value")?;
    let text = |value: &Value| {
        string_text(exchange, value, id, "user attribute")
            .ok()
            .flatten()
    };
    let real = |value: &Value| value.typed_number().and_then(FiniteReal::new);
    Ok(
        if let Some(item) = record.partial("DESCRIPTIVE_REPRESENTATION_ITEM") {
            item.parameters
                .get(1)
                .and_then(text)
                .map(|text| (Kind::Text, AttributeValue::String(text)))
                .ok_or("its descriptive item states no text")
        } else if let Some(item) = record.partial("INTEGER_REPRESENTATION_ITEM") {
            item.parameters
                .get(1)
                .and_then(integral)
                .map(|value| (Kind::Integer, AttributeValue::Integer(value)))
                .ok_or("its integer item states no integer")
        } else if let Some(item) = record.partial("REAL_REPRESENTATION_ITEM") {
            item.parameters
                .get(1)
                .and_then(real)
                .map(|value| (Kind::Real, AttributeValue::Float(value)))
                .ok_or("its real item states no finite number")
        } else if let Some(item) = record.partial("VALUE_REPRESENTATION_ITEM") {
            match item.parameters.get(1) {
                Some(Value::Typed(kind, value)) if kind == "COUNT_MEASURE" => integral(value)
                    .map(|value| (Kind::Integer, AttributeValue::Integer(value)))
                    .ok_or("its count states no integer"),
                Some(Value::Typed(kind, value))
                    if matches!(kind.as_str(), "DESCRIPTIVE_MEASURE" | "LABEL" | "TEXT") =>
                {
                    text(value)
                        .map(|text| (Kind::Text, AttributeValue::String(text)))
                        .ok_or("its text value states no text")
                }
                Some(value @ Value::Typed(_, _)) => real(value)
                    .map(|value| (Kind::Real, AttributeValue::Float(value)))
                    .ok_or("its value is not a number or a text"),
                _ => Err("its value is not a typed value"),
            }
        } else if record.partial("MEASURE_REPRESENTATION_ITEM").is_some() {
            Err("its value is a measure with a unit, which an attribute value does not carry")
        } else {
            Err("its item is of a kind that the decoder does not read")
        },
    )
}

/// The integer that `value` states, also as a real with no fraction.
fn integral(value: &Value) -> Option<i64> {
    value.integer().or_else(|| {
        let number = value.typed_number()?;
        (number.fract() == 0.0)
            .then(|| cadmpeg_core::convert::truncate_f64_to_i64(number))
            .flatten()
    })
}

/// The attribute counts that each product definition's `attribute validation
/// property` states.
fn validation_counts<'a>(
    exchange: &Exchange,
    target_of: &impl Fn(u64) -> Option<&'a ProductDefinitionId>,
) -> BTreeMap<&'a ProductDefinitionId, BTreeMap<Kind, usize>> {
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
            .and_then(target_of)
        {
            properties.insert(id, target);
        }
    }
    let mut counts = BTreeMap::<&ProductDefinitionId, BTreeMap<Kind, usize>>::new();
    for (_, record) in exchange.entities("PROPERTY_DEFINITION_REPRESENTATION") {
        let Some(partial) = record.partial("PROPERTY_DEFINITION_REPRESENTATION") else {
            continue;
        };
        let (Some(target), Some(representation)) = (
            partial
                .parameters
                .first()
                .and_then(ValueExt::reference)
                .and_then(|property| properties.get(&property)),
            partial
                .parameters
                .get(1)
                .and_then(ValueExt::reference)
                .and_then(|representation| exchange.records().get(representation)),
        ) else {
            continue;
        };
        for item in super::representation::items(representation)
            .into_iter()
            .flatten()
        {
            let Some(item) = exchange
                .records()
                .get(item)
                .and_then(|record| record.partial("INTEGER_REPRESENTATION_ITEM"))
            else {
                continue;
            };
            let name = item
                .parameters
                .first()
                .and_then(|value| string_text(exchange, value, 0, "item").ok().flatten());
            let kind = [Kind::Text, Kind::Integer, Kind::Real]
                .into_iter()
                .find(|kind| {
                    name.as_deref()
                        .is_some_and(|name| name.eq_ignore_ascii_case(kind.counted_name()))
                });
            let (Some(kind), Some(count)) = (
                kind,
                item.parameters
                    .get(1)
                    .and_then(integral)
                    .and_then(|count| usize::try_from(count).ok()),
            ) else {
                continue;
            };
            counts.entry(*target).or_default().insert(kind, count);
        }
    }
    counts
}

#[cfg(test)]
mod tests;
