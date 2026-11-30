// SPDX-License-Identifier: Apache-2.0
//! The native options of a feature: what its rows store and the typed
//! operation does not state (§6, Rule N case (a)).

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{BlankText, NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::PickTarget;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::scalar::FiniteReal;

use crate::decode::feature_record::{FeatureRecord, GeneratedEntity, RowClass, RowValue};
use crate::decode::operation::Operation;

use super::names::Names;
use super::operations::selections;
use super::sketches::Owners;

pub(super) fn key(name: &str) -> Result<CodecName, CodecError> {
    CodecName::new(&cadmpeg_ir::codec_id!("creo"), name)
        .ok_or_else(|| CodecError::malformed("Creo v11 name is blank"))
}

/// The features a feature builds on that are no operand of its operation,
/// those before it in the timeline and those after it.
pub(super) struct Parents<'a> {
    pub(super) before: Vec<&'a FeatureId>,
    pub(super) after: Vec<&'a FeatureId>,
}

pub(super) fn parents<'a>(
    record: &'a FeatureRecord,
    names: &Names,
    owners: &Owners<'_>,
) -> Parents<'a> {
    let operands = record.operation.producers();
    let profile = owners
        .profile(&record.id)
        .and_then(|sketch| owners.owner(sketch));
    let mut parents = Parents {
        before: Vec::new(),
        after: Vec::new(),
    };
    for parent in &record.dependencies {
        if !names.lists(parent) || operands.contains(&parent) || profile == Some(parent) {
            continue;
        }
        if names.precedes(parent, &record.id) {
            parents.before.push(parent);
        } else {
            parents.after.push(parent);
        }
    }
    parents
}

pub(super) fn options(
    record: &FeatureRecord,
    names: &Names,
    owners: &Owners<'_>,
) -> Result<NativeOptions, CodecError> {
    let mut options = NativeOptions::new();
    let parents = parents(record, names, owners)
        .before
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
        if let Some(picks) = selections::named(picks) {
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
    if let RowClass::Several(classes) = &record.class {
        rows.entry("row_classes")
            .or_default()
            .extend(classes.iter().map(|class| integer(class.code())));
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
