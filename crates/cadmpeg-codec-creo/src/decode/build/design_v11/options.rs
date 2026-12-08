// SPDX-License-Identifier: Apache-2.0
//! The native options of a feature: what its rows store and the typed
//! operation does not state (§6, Rule N case (a)).

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{BlankText, NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Anchor, PickTarget};
use cadmpeg_ir::scalar::FiniteReal;

use crate::decode::feature_record::{FeatureRecord, GeneratedEntity, RowValue};
use crate::decode::operation::Operation;

use super::names::Names;
use super::operations::selections;
use super::sketches::Owners;

pub(super) fn key(name: &str) -> Result<CodecName, CodecError> {
    CodecName::new(&cadmpeg_ir::codec_id!("creo"), name)
        .ok_or_else(|| CodecError::malformed("Creo v11 name is blank"))
}

pub(super) fn options(
    record: &FeatureRecord,
    names: &Names,
    owners: &Owners<'_>,
) -> Result<NativeOptions, CodecError> {
    let mut options = NativeOptions::new();
    let operands = record.operation.producers();
    let profile = owners
        .profile(&record.id)
        .and_then(|sketch| owners.owner(sketch));
    let parents = record
        .dependencies
        .iter()
        .filter(|parent| {
            names.lists(parent)
                && (record.recipe_parent.as_ref() == Some(*parent)
                    || (!operands.contains(parent) && profile != Some(*parent)))
        })
        .collect::<Vec<_>>();
    let has_later_parent = parents
        .iter()
        .any(|parent| !names.precedes(parent, &record.id));
    let parents = parents
        .into_iter()
        .map(|parent| selections::picked(PickTarget::Feature(parent.clone())))
        .collect::<Vec<_>>();
    let section = owners
        .held(&record.id)
        .into_iter()
        .map(|sketch| selections::picked(PickTarget::Sketch(sketch.clone())))
        .collect::<Vec<_>>();
    for (name, picks) in [("parents", parents), ("section", section)] {
        if picks.is_empty() {
            continue;
        }
        if let Some(mut picks) = selections::named(picks) {
            if name == "parents" && has_later_parent {
                picks.at = Anchor::Current;
            }
            options.insert(key(name)?, NativeOption::OrderedSelection(picks));
        }
    }
    let mut rows = BTreeMap::<&str, Vec<NativeOption>>::new();
    for parameter in &record.parameters {
        if !is_typed(&parameter.value, &record.operation) {
            rows.entry(&parameter.name)
                .or_default()
                .extend(value(&parameter.value));
        }
    }
    if let Some(class) = record.class {
        rows.entry("schema_class")
            .or_default()
            .push(integer(class.code()));
    }
    if !record.row_classes.is_empty() {
        rows.entry("row_classes")
            .or_default()
            .extend(record.row_classes.iter().map(|class| integer(class.code())));
    }
    for (name, mut values) in rows {
        let value = if values.len() == 1 {
            values.remove(0)
        } else {
            NativeOption::List(values)
        };
        options.insert(key(name)?, value);
    }
    Ok(options)
}

/// The stored recipe name, an encoding of the operation rather than a new operand.
pub(super) fn source_settings(record: &FeatureRecord) -> Result<NativeOptions, CodecError> {
    let mut settings = NativeOptions::new();
    if let Some(recipe) = record.recipe {
        if let Some(value) = text(recipe.name()) {
            settings.insert(key("recipe")?, value);
        }
    }
    Ok(settings)
}

fn is_typed(value: &RowValue, operation: &Operation) -> bool {
    matches!(
        (value, operation),
        (RowValue::FullTurn, Operation::Revolve(revolve)) if revolve.angle.is_some()
    )
}

fn integer(value: u32) -> NativeOption {
    NativeOption::Integer(Dimension::Literal(i64::from(value)))
}

fn text(value: &str) -> Option<NativeOption> {
    NonBlankString::new(value.to_owned())
        .map(|text| NativeOption::Text(Dimension::Literal(text)))
        .or_else(|| BlankText::new(value.to_owned()).map(NativeOption::Blank))
}

fn list(values: Vec<Option<NativeOption>>) -> Option<NativeOption> {
    Some(NativeOption::List(
        values.into_iter().collect::<Option<_>>()?,
    ))
}

fn value(value: &RowValue) -> Option<NativeOption> {
    match value {
        RowValue::Blank => text(""),
        RowValue::Integer(value) => Some(integer(*value)),
        RowValue::Integers(values) => list(values.iter().map(|id| Some(integer(*id))).collect()),
        RowValue::Reals(values) => list(
            values
                .iter()
                .map(|value| match FiniteReal::new(*value) {
                    Some(value) => Some(NativeOption::Real(Dimension::Literal(value))),
                    None => text(&value.to_string()),
                })
                .collect(),
        ),
        RowValue::Entity { id, .. } => Some(integer(*id)),
        RowValue::Text(value) => text(value),
        RowValue::FullTurn => text("full_turn"),
        RowValue::Generated(entities) => list(
            entities
                .iter()
                .map(|entity| Some(generated(entity)))
                .collect(),
        ),
    }
}

fn generated(generated: &GeneratedEntity) -> NativeOption {
    NativeOption::List(
        [generated.entity, generated.source, generated.class]
            .map(integer)
            .to_vec(),
    )
}
