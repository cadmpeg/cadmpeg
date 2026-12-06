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
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::ids::{self, kind};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};

use super::{decode_text, string_text, RecordExt, StageOutcome, ValueExt};

/// The name of the general property that marks PMI semantic text, which the
/// PMI reading owns.
const SEMANTIC_TEXT: &str = "semantic text";

/// The value kinds that an `attribute validation property` counts.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Kind {
    Text,
    Integer,
    Real,
    Boolean,
}

/// What an attribute validation property counts.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Counted {
    Kind(Kind),
    Part,
}

impl Counted {
    const ALL: [Self; 5] = [
        Self::Kind(Kind::Text),
        Self::Kind(Kind::Integer),
        Self::Kind(Kind::Real),
        Self::Kind(Kind::Boolean),
        Self::Part,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Kind(Kind::Text) => "text user attributes",
            Self::Kind(Kind::Integer) => "integer user attributes",
            Self::Kind(Kind::Real) => "real user attributes",
            Self::Kind(Kind::Boolean) => "boolean user attributes",
            Self::Part => "part user attributes",
        }
    }
}

/// The product definitions that a property definition's definition names:
/// a product definition shape, or a product definition through one of its
/// shapes or, without a read shape, its product's single definition.
struct Targets<'a> {
    exchange: &'a Exchange,
    by_shape: &'a BTreeMap<u64, ProductDefinitionId>,
    by_product: &'a BTreeMap<u64, Vec<ProductDefinitionId>>,
    prototypes: BTreeMap<u64, &'a ProductDefinitionId>,
}

impl<'a> Targets<'a> {
    fn new(
        exchange: &'a Exchange,
        by_shape: &'a BTreeMap<u64, ProductDefinitionId>,
        by_product: &'a BTreeMap<u64, Vec<ProductDefinitionId>>,
    ) -> Self {
        let mut prototypes = BTreeMap::new();
        for (shape, record) in exchange.entities("PRODUCT_DEFINITION_SHAPE") {
            if let (Some(definition), Some(prototype)) = (
                record
                    .partial("PRODUCT_DEFINITION_SHAPE")
                    .and_then(|partial| partial.parameters.get(2))
                    .and_then(ValueExt::reference),
                by_shape.get(&shape),
            ) {
                prototypes.insert(definition, prototype);
            }
        }
        Self {
            exchange,
            by_shape,
            by_product,
            prototypes,
        }
    }

    fn of(&self, definition: u64) -> Option<&'a ProductDefinitionId> {
        let record = self.exchange.records().get(definition)?;
        if record.partial("PRODUCT_DEFINITION_SHAPE").is_some() {
            return self.by_shape.get(&definition);
        }
        if let Some(prototype) = self.prototypes.get(&definition) {
            return Some(prototype);
        }
        let formation = record.parameter(2)?.reference()?;
        let product = self
            .exchange
            .records()
            .get(formation)?
            .parameter(2)?
            .reference()?;
        match self.by_product.get(&product).map(Vec::as_slice) {
            Some([single]) => Some(single),
            _ => None,
        }
    }
}

/// The user-defined attributes of the parts that `exchange` states, as
/// source attributes of their product definitions.
pub(super) fn decode(
    exchange: &Exchange,
    by_shape: &BTreeMap<u64, ProductDefinitionId>,
    by_source: &BTreeMap<u64, Vec<ProductDefinitionId>>,
    ir: &mut CadIr,
    ctx: &DecodeContext<'_>,
) -> Result<StageOutcome<()>, CodecError> {
    let mut claims = HashSet::new();
    let mut losses = Vec::new();
    if !exchange.has_entity("PROPERTY_DEFINITION") {
        return Ok(StageOutcome {
            value: (),
            claims,
            notes: Vec::new(),
            losses,
        });
    }
    let targets = Targets::new(exchange, by_shape, by_source);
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

    let mut read = BTreeMap::<&ProductDefinitionId, BTreeMap<Kind, usize>>::new();
    let mut attributes = Vec::new();
    for (&property, linked) in &associations {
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
            .filter(|name| !name.trim().is_empty() && !name.eq_ignore_ascii_case(SEMANTIC_TEXT))
        else {
            continue;
        };
        if !linked
            .iter()
            .all(|(_, _, general)| general.as_deref() == Some(name.as_str()))
        {
            continue;
        }
        let Some(target) = definition
            .parameters
            .get(2)
            .and_then(ValueExt::reference)
            .and_then(|definition| targets.of(definition))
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
        let (kind, value) = match attribute_value(exchange, item, item_record, &mut losses, ctx)? {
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
        claims.extend([property, representation, item]);
        claims.extend(listed.iter().map(|(relation, _)| *relation));
        claims.extend(
            linked
                .iter()
                .flat_map(|(association, general, _)| [*association, *general]),
        );
    }

    for (definition, counted) in validation_counts(exchange, &targets, &mut losses) {
        let found = read.get(definition);
        for (what, stated) in counted {
            let actual = match what {
                Counted::Kind(kind) => found
                    .and_then(|found| found.get(&kind))
                    .copied()
                    .unwrap_or(0),
                Counted::Part => found.map_or(0, |found| found.values().sum()),
            };
            if actual != stated {
                losses.push(StepLossCode::UserAttributeCountDiffers.note(format!(
                    "product definition {definition} states {stated} {} and the decode reads \
                     {actual}",
                    what.name()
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

/// The own attribute of the `partial` item of `record` that follows the
/// inherited `REPRESENTATION_ITEM.name`: its last parameter in a simple
/// instance and in the item's partial of a complex one.
fn own_value<'a>(record: &'a RawRecord, partial: &str) -> Option<&'a Value> {
    record.partial(partial)?.parameters.last()
}

/// The `REPRESENTATION_ITEM.name` of an item: the first parameter of its
/// `REPRESENTATION_ITEM` partial in a complex instance, else of its own.
fn item_name<'a>(record: &'a RawRecord, partial: &str) -> Option<&'a Value> {
    record
        .partial("REPRESENTATION_ITEM")
        .or_else(|| record.partial(partial))?
        .parameters
        .first()
}

/// The value of an attribute item, or why it is not read.
fn attribute_value(
    exchange: &Exchange,
    id: u64,
    record: &RawRecord,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<Result<(Kind, AttributeValue), &'static str>, CodecError> {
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
        Some(integer) => Some((Kind::Integer, AttributeValue::Integer(integer))),
        None => real(value).map(|real| (Kind::Real, AttributeValue::Float(real))),
    };
    Ok(
        if let Some(value) = own_value(record, "DESCRIPTIVE_REPRESENTATION_ITEM") {
            text(value)
                .map(|text| (Kind::Text, AttributeValue::String(text)))
                .ok_or("its descriptive item states no text")
        } else if let Some(value) = own_value(record, "INTEGER_REPRESENTATION_ITEM") {
            integral(value)
                .map(|value| (Kind::Integer, AttributeValue::Integer(value)))
                .ok_or("its integer item states no integer")
        } else if let Some(value) = own_value(record, "REAL_REPRESENTATION_ITEM") {
            real(value)
                .map(|value| (Kind::Real, AttributeValue::Float(value)))
                .ok_or("its real item states no finite number")
        } else if let Some(value) = own_value(record, "BOOLEAN_REPRESENTATION_ITEM") {
            value
                .logical()
                .map(|value| (Kind::Boolean, AttributeValue::Boolean(value)))
                .ok_or("its boolean item states no true or false")
        } else if let Some(value) = own_value(record, "VALUE_REPRESENTATION_ITEM") {
            match value {
                Value::Typed(kind, inner) if kind == "COUNT_MEASURE" => {
                    number(inner).ok_or("its count states no finite number")
                }
                Value::Typed(kind, inner)
                    if matches!(
                        kind.as_str(),
                        "NUMERIC_MEASURE" | "RATIO_MEASURE" | "POSITIVE_RATIO_MEASURE"
                    ) =>
                {
                    real(inner)
                        .map(|real| (Kind::Real, AttributeValue::Float(real)))
                        .ok_or("its number is not finite")
                }
                Value::Typed(kind, inner)
                    if matches!(kind.as_str(), "DESCRIPTIVE_MEASURE" | "LABEL" | "TEXT") =>
                {
                    text(inner)
                        .map(|text| (Kind::Text, AttributeValue::String(text)))
                        .ok_or("its text value states no text")
                }
                Value::Typed(_, _) => Err(UNIT_NOT_CARRIED),
                _ => Err("its value is not a typed value"),
            }
        } else if record.partial("MEASURE_REPRESENTATION_ITEM").is_some() {
            Err(UNIT_NOT_CARRIED)
        } else {
            Err("its item is of a kind that the decoder does not read")
        },
    )
}

const UNIT_NOT_CARRIED: &str =
    "its value is a measure with a unit, which an attribute value does not carry";

/// The integer that `value` states, also as a real with no fraction.
fn integral(value: &Value) -> Option<i64> {
    value.integer().or_else(|| {
        let number = value.typed_number()?;
        (number.fract() == 0.0)
            .then(|| cadmpeg_core::convert::truncate_f64_to_i64(number))
            .flatten()
    })
}

/// The counts that each product definition's `attribute validation
/// property` states, as `INTEGER_REPRESENTATION_ITEM`s or
/// `VALUE_REPRESENTATION_ITEM`s. A count that does not read, or two counts of
/// one kind that differ, is reported and not compared.
fn validation_counts<'a>(
    exchange: &Exchange,
    targets: &Targets<'a>,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<&'a ProductDefinitionId, BTreeMap<Counted, usize>> {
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
    let mut stated = BTreeMap::<&ProductDefinitionId, BTreeMap<Counted, Vec<usize>>>::new();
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
        for item_id in super::representation::items(representation)
            .into_iter()
            .flatten()
        {
            let Some(item) = exchange.records().get(item_id) else {
                continue;
            };
            let (partial, value) = match (
                own_value(item, "INTEGER_REPRESENTATION_ITEM"),
                own_value(item, "VALUE_REPRESENTATION_ITEM"),
            ) {
                (Some(value), _) => ("INTEGER_REPRESENTATION_ITEM", value),
                (None, Some(value)) => ("VALUE_REPRESENTATION_ITEM", value),
                (None, None) => continue,
            };
            let name = item_name(item, partial)
                .and_then(|value| string_text(exchange, value, item_id, "item").ok().flatten());
            let Some(counted) = Counted::ALL.into_iter().find(|counted| {
                name.as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case(counted.name()))
            }) else {
                continue;
            };
            match integral(value).and_then(|count| usize::try_from(count).ok()) {
                Some(count) => stated
                    .entry(target)
                    .or_default()
                    .entry(counted)
                    .or_default()
                    .push(count),
                None => {
                    unreadable.insert((target, counted));
                    losses.push(StepLossCode::UserAttributeCountDiffers.note(format!(
                        "attribute validation property #{property} states no count of {} in \
                         item #{item_id}; the count is not compared",
                        counted.name()
                    )));
                }
            }
        }
    }
    let mut counts = BTreeMap::<&ProductDefinitionId, BTreeMap<Counted, usize>>::new();
    for (target, by_counted) in stated {
        for (counted, values) in by_counted {
            if unreadable.contains(&(target, counted)) {
                continue;
            }
            let distinct = values.iter().collect::<BTreeSet<_>>();
            if let [&count] = distinct.into_iter().collect::<Vec<_>>()[..] {
                counts.entry(target).or_default().insert(counted, count);
            } else {
                losses.push(StepLossCode::UserAttributeCountDiffers.note(format!(
                    "the attribute validation properties of product definition {target} state \
                     different counts of {}; the count is not compared",
                    counted.name()
                )));
            }
        }
    }
    counts
}

#[cfg(test)]
mod tests;
