// SPDX-License-Identifier: Apache-2.0
//! The unfolds that no object stores: one after each wall whose object stores
//! its unfolded shape.
//!
//! The wall keeps the feature of its object. The unfold has the shape that the
//! object stores, so each other record that names the object names the unfold.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::evaluation::CurrentState;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
use cadmpeg_ir::design::refs::{Member, Position};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use super::sketches::Projected;

pub(crate) fn derived(features: &[Feature]) -> HashMap<&str, &FeatureId> {
    features
        .iter()
        .filter(|feature| {
            matches!(
                &feature.definition.operation,
                FeatureOperation::SheetMetal(sheet)
                    if matches!(sheet.kind, SheetMetalKind::Unfold { .. })
            )
        })
        .filter_map(|feature| Some((feature.native_ref.as_ref()?.as_str(), &feature.id)))
        .collect()
}

pub(super) fn after(wall: &Feature, operation: FeatureOperation) -> Result<Feature, CodecError> {
    Ok(Feature {
        id: FeatureId::mint(format!("{}:unfold", wall.id)).map_err(CodecError::malformed)?,
        name: None,
        definition: FeatureDefinition::new(operation),
        placement: None,
        ..wall.clone()
    })
}

pub(super) fn insert(
    ctx: &DecodeContext<'_>,
    unfolds: BTreeMap<FeatureId, Feature>,
    features: &mut Vec<Feature>,
    sketches: &mut Projected,
    containers: &mut [Container],
    current: &mut [CurrentState],
) -> Result<(), CodecError> {
    if unfolds.is_empty() {
        return Ok(());
    }
    for container in containers {
        let Container::Ordered { members, .. } = container else {
            continue;
        };
        *members = std::mem::take(members)
            .into_iter()
            .flat_map(|member| {
                let unfold = match &member {
                    Member::Feature(feature) => unfolds
                        .get(feature)
                        .map(|unfold| Member::Feature(unfold.id.clone())),
                    Member::Container(_) => None,
                };
                std::iter::once(member).chain(unfold)
            })
            .collect();
    }
    for state in current {
        if let Position::After(Member::Feature(feature)) = &mut state.at {
            if let Some(unfold) = unfolds.get(feature) {
                *feature = unfold.id.clone();
            }
        }
    }
    let names = unfolds
        .iter()
        .map(|(wall, unfold)| (wall.to_string(), unfold.id.to_string()))
        .collect::<HashMap<_, _>>();
    features.extend(unfolds.into_values());
    for feature in features.iter_mut() {
        let own = feature.id.to_string();
        rename(ctx, feature, &names, Some(&own))?;
    }
    for sketch in &mut sketches.sketches {
        rename(ctx, sketch, &names, None)?;
    }
    for entity in &mut sketches.entities {
        rename(ctx, entity, &names, None)?;
    }
    for constraint in &mut sketches.constraints {
        rename(ctx, constraint, &names, None)?;
    }
    features.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}

fn rename<T: Serialize + DeserializeOwned>(
    ctx: &DecodeContext<'_>,
    record: &mut T,
    names: &HashMap<String, String>,
    own: Option<&str>,
) -> Result<(), CodecError> {
    let mut value = cadmpeg_ir::schema::structural::project(
        ctx,
        &*record,
        "name the unfold of a sheet metal wall",
    )?;
    if rename_value(&mut value, names, own) {
        *record =
            cadmpeg_core::serde_erase::json::from_value(value).map_err(CodecError::malformed)?;
    }
    Ok(())
}

/// The members that hold a text of the source. An identity is never one of them.
const FREE_TEXT: [&str; 8] = [
    "name",
    "source_name",
    "label",
    "title",
    "text",
    "content",
    "comment",
    "description",
];

fn rename_value(value: &mut Value, names: &HashMap<String, String>, own: Option<&str>) -> bool {
    let renamed = |text: &str| names.get(text).filter(|_| own != Some(text)).cloned();
    match value {
        Value::String(text) => renamed(text).is_some_and(|name| {
            *text = name;
            true
        }),
        Value::Array(items) => {
            let mut changed = false;
            for item in items {
                changed |= rename_value(item, names, own);
            }
            changed
        }
        Value::Object(members) => {
            let mut changed = false;
            let holds_text =
                matches!(members.get("kind"), Some(Value::String(kind)) if kind == "text");
            for (key, mut member) in std::mem::take(members) {
                let stored_text = member.is_string()
                    && (FREE_TEXT.contains(&key.as_str()) || holds_text && key == "value");
                if !stored_text {
                    changed |= rename_value(&mut member, names, own);
                }
                let name = renamed(&key);
                changed |= name.is_some();
                members.insert(name.unwrap_or(key), member);
            }
            changed
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::design::ids::FeatureId;

    use super::super::sketches::Projected;
    use super::{after, insert};

    #[test]
    fn insert_keeps_feature_name_equal_to_wall_id() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let wall_id = FeatureId::mint("fcstd:design:feature#Wall").unwrap();
        let other_id = FeatureId::mint("fcstd:design:feature#Other").unwrap();
        let op = || FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("fcstd:test"),
            marker: None,
            geometry: None,
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
        };
        let wall = Feature::new(wall_id.clone(), FeatureDefinition::new(op()));
        let mut other = Feature::new(other_id.clone(), FeatureDefinition::new(op()));
        other.name = Some(wall_id.to_string());
        let unfold = after(&wall, op()).unwrap();
        let mut features = vec![wall, other];
        let mut sketches = Projected::default();
        insert(
            &ctx,
            BTreeMap::from([(wall_id.clone(), unfold)]),
            &mut features,
            &mut sketches,
            &mut [],
            &mut [],
        )
        .unwrap();
        let found = features.iter().find(|f| f.id == other_id).unwrap();
        assert_eq!(found.name.as_deref(), Some(wall_id.as_str()));
    }

    #[test]
    fn a_text_keeps_its_words_and_a_reference_takes_the_new_name() {
        let names = std::collections::HashMap::from([("a#1".to_owned(), "a#2".to_owned())]);
        let mut value = cadmpeg_core::json!([
            {"kind": "text", "value": "a#1"},
            {"kind": "parameter", "value": "a#1"},
        ]);
        assert!(super::rename_value(&mut value, &names, None));
        assert_eq!(
            value,
            cadmpeg_core::json!([
                {"kind": "text", "value": "a#1"},
                {"kind": "parameter", "value": "a#2"},
            ])
        );
    }
}
