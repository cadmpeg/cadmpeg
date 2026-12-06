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

/// The item of an attribute validation property that counts the attributes of
/// the part.
const PART_COUNT: &str = "part user attributes";

const UNIT_NOT_CARRIED: &str =
    "its value is a measure with a unit, which an attribute value does not carry";

/// The product definitions that a property definition's definition names:
/// a product definition shape, or a product definition through one of its
/// shapes or, without a read shape, its product's single definition.
struct Targets<'a> {
    exchange: &'a Exchange,
    by_shape: &'a BTreeMap<u64, ProductDefinitionId>,
    by_product: &'a BTreeMap<u64, Vec<ProductDefinitionId>>,
    prototypes: BTreeMap<u64, &'a ProductDefinitionId>,
}

/// Where a property definition's definition leads.
enum Target<'a> {
    Definition(&'a ProductDefinitionId),
    /// A product definition or shape that no single product definition
    /// stands for.
    Unresolved,
    /// Another kind of definition, such as a shape aspect.
    Other,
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

    fn of(&self, definition: u64) -> Target<'a> {
        let Some(record) = self.exchange.records().get(definition) else {
            return Target::Other;
        };
        if record.partial("PRODUCT_DEFINITION_SHAPE").is_some() {
            return self
                .by_shape
                .get(&definition)
                .map_or(Target::Unresolved, Target::Definition);
        }
        let is_definition = record.partials.iter().any(|partial| {
            partial.name.starts_with("PRODUCT_DEFINITION")
                && partial.name != "PRODUCT_DEFINITION_SHAPE"
        });
        if !is_definition {
            return Target::Other;
        }
        if let Some(prototype) = self.prototypes.get(&definition) {
            return Target::Definition(prototype);
        }
        let single = (|| {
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
        })();
        single.map_or(Target::Unresolved, Target::Definition)
    }

    fn definition(&self, definition: u64) -> Option<&'a ProductDefinitionId> {
        match self.of(definition) {
            Target::Definition(target) => Some(target),
            Target::Unresolved | Target::Other => None,
        }
    }
}

/// The user-defined attributes of the parts that `exchange` states, as
/// source attributes of their product definitions.
pub(super) fn decode(
    exchange: &Exchange,
    by_shape: &BTreeMap<u64, ProductDefinitionId>,
    by_product: &BTreeMap<u64, Vec<ProductDefinitionId>>,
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
    let targets = Targets::new(exchange, by_shape, by_product);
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
        let unread = |reason: &str| {
            StepLossCode::UserAttributeUnread.note(format!(
                "user-defined attribute '{name}' of property #{property} is not read: {reason}"
            ))
        };
        let target = match definition
            .parameters
            .get(2)
            .and_then(ValueExt::reference)
            .map(|definition| targets.of(definition))
        {
            Some(Target::Definition(target)) => target,
            Some(Target::Unresolved) => {
                losses.push(unread(
                    "its product definition does not resolve to one product definition",
                ));
                continue;
            }
            Some(Target::Other) | None => continue,
        };
        *found.entry(target).or_default() += 1;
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
        let Some((item, item_record)) = single_item(exchange, representation) else {
            losses.push(unread("its representation has no single item"));
            continue;
        };
        let value = match attribute_value(exchange, item, item_record, &mut losses, ctx)? {
            Ok(value) => value,
            Err(reason) => {
                losses.push(unread(reason));
                continue;
            }
        };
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

    for (definition, stated) in part_counts(exchange, &targets, &mut losses) {
        let actual = found.get(definition).copied().unwrap_or(0);
        if actual != stated {
            losses.push(StepLossCode::UserAttributeCountDiffers.note(format!(
                "product definition {definition} states {stated} {PART_COUNT} and the decode \
                 finds {actual}"
            )));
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

/// The value of the item `partial` in `record`: the parameter after the name
/// of a simple instance of two parameters; in a complex instance, the item
/// partial's one parameter, or the first parameter of the `literals` partial
/// that holds the inherited literal.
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

/// The `REPRESENTATION_ITEM.name` of an item: the first parameter of its
/// `REPRESENTATION_ITEM` partial in a complex instance, else of its own.
fn item_name<'a>(record: &'a RawRecord, partial: &str) -> Option<&'a Value> {
    record
        .partial("REPRESENTATION_ITEM")
        .or_else(|| record.partial(partial))?
        .parameters
        .first()
}

const INTEGER_LITERALS: [&str; 2] = ["INT_LITERAL", "LITERAL_NUMBER"];
const REAL_LITERALS: [&str; 2] = ["REAL_LITERAL", "LITERAL_NUMBER"];
const BOOLEAN_LITERALS: [&str; 1] = ["BOOLEAN_LITERAL"];

/// The value of an attribute item, or why it is not read.
fn attribute_value(
    exchange: &Exchange,
    id: u64,
    record: &RawRecord,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<Result<AttributeValue, &'static str>, CodecError> {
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
    Ok(if has("DESCRIPTIVE_REPRESENTATION_ITEM") {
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
            Some(Value::Typed(_, _)) => Err(UNIT_NOT_CARRIED),
            _ => Err("its value is not a typed value"),
        }
    } else if has("MEASURE_REPRESENTATION_ITEM") {
        Err(UNIT_NOT_CARRIED)
    } else {
        Err("its item is of a kind that the decoder does not read")
    })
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

/// The number of user-defined attributes of each product definition that its
/// `attribute validation property` states in a `part user attributes` item.
/// A count that does not read, or two counts that differ, is reported and not
/// compared.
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
            .and_then(|definition| targets.definition(definition))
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
        for item_id in super::representation::items(representation)
            .into_iter()
            .flatten()
        {
            let Some(item) = exchange.records().get(item_id) else {
                continue;
            };
            let named_part = [
                "INTEGER_REPRESENTATION_ITEM",
                "VALUE_REPRESENTATION_ITEM",
                "REPRESENTATION_ITEM",
            ]
            .into_iter()
            .find_map(|partial| item_name(item, partial))
            .and_then(|value| string_text(exchange, value, item_id, "item").ok().flatten())
            .is_some_and(|name| name.eq_ignore_ascii_case(PART_COUNT));
            if !named_part {
                continue;
            }
            let value = item_value(item, "INTEGER_REPRESENTATION_ITEM", &INTEGER_LITERALS)
                .or_else(|| item_value(item, "VALUE_REPRESENTATION_ITEM", &[]));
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
