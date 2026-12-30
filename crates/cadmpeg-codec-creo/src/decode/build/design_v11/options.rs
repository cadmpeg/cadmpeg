// SPDX-License-Identifier: Apache-2.0
//! The native options of a feature: what its rows store and the typed
//! operation does not state (§6, Rule N case (a)).

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{state_option, NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked};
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
        .map(|parent| Picked::new(PickTarget::Feature(parent.clone())))
        .collect::<Vec<_>>();
    let section = owners
        .held(&record.id)
        .into_iter()
        .map(|sketch| Picked::new(PickTarget::Sketch(sketch.clone())))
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
                .push(value(&parameter.value));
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
    for (name, values) in rows {
        let Some(value) = NativeOption::of_values(values) else {
            continue;
        };
        let key = key(name)?;
        if !state_option(&mut options, key.clone(), value.clone()) {
            if let Some(existing) = options.remove(&key) {
                let mut combined = match existing {
                    NativeOption::List(items) => items,
                    other => vec![other],
                };
                match value {
                    NativeOption::List(items) => combined.extend(items),
                    other => combined.push(other),
                }
                if let Some(list) = NativeOption::of_values(combined) {
                    options.insert(key, list);
                }
            }
        }
    }
    Ok(options)
}

pub(super) fn source_settings(record: &FeatureRecord) -> Result<NativeOptions, CodecError> {
    let mut settings = NativeOptions::new();
    if let Some(recipe) = record.recipe {
        settings.insert(key("recipe")?, NativeOption::text(recipe.name()));
    }
    Ok(settings)
}

fn is_typed(value: &RowValue, operation: &Operation) -> bool {
    matches!(
        (value, operation),
        (RowValue::FullTurn, Operation::Revolve(revolve)) if revolve.angle.is_some()
    )
}

pub(super) fn integer(value: u32) -> NativeOption {
    NativeOption::Integer(Dimension::Literal(i64::from(value)))
}

fn value(value: &RowValue) -> NativeOption {
    match value {
        RowValue::Blank => NativeOption::text(""),
        RowValue::Integer(value) => integer(*value),
        RowValue::Integers(values) => {
            NativeOption::List(values.iter().map(|id| integer(*id)).collect())
        }
        RowValue::Reals(values) => NativeOption::List(
            values
                .iter()
                .map(|value| match FiniteReal::new(*value) {
                    Some(value) => NativeOption::Real(Dimension::Literal(value)),
                    None => NativeOption::text(value.to_string()),
                })
                .collect(),
        ),
        RowValue::Entity { id, .. } => integer(*id),
        RowValue::Text(value) => NativeOption::text(value.as_str()),
        RowValue::FullTurn => NativeOption::text("full_turn"),
        RowValue::Generated(entities) => {
            NativeOption::List(entities.iter().map(generated).collect())
        }
    }
}

fn generated(generated: &GeneratedEntity) -> NativeOption {
    NativeOption::List(
        [generated.entity, generated.source, generated.class]
            .map(integer)
            .to_vec(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::feature_record::RowParameter;
    use cadmpeg_ir::design::ids::FeatureId;

    #[test]
    fn parameter_colliding_with_parents_merges_into_a_list_without_error() {
        let scan = crate::test_support::empty_container_scan();
        let parent = FeatureId::mint("creo:model:feature#1").unwrap();
        let child = FeatureId::mint("creo:model:feature#2").unwrap();
        let order = [parent.clone(), child.clone()];
        let names = Names::new(&scan, &order);
        let owners = Owners::new(&scan, &[], &[]).unwrap();
        let mut record = FeatureRecord::new(child, Operation::StoredGeometry);
        record.dependencies.push(parent);
        record.parameters.push(RowParameter {
            name: "parents".to_owned(),
            value: RowValue::Integer(7),
        });
        let options = options(&record, &names, &owners).expect("collision must not fail decode");
        let parents = options
            .get(&key("parents").unwrap())
            .expect("parents option");
        let NativeOption::List(items) = parents else {
            panic!("expected combined List, got {parents:?}");
        };
        assert_eq!(items.len(), 2);
        assert!(matches!(items[0], NativeOption::OrderedSelection(_)));
        assert!(matches!(
            items[1],
            NativeOption::Integer(Dimension::Literal(7))
        ));
    }
}
