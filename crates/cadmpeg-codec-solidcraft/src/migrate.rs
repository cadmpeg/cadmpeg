// SPDX-License-Identifier: Apache-2.0
//! The upgrade of an earlier document to the semantics of the current format.
//!
//! `SolidCraft` reads an earlier design through one step for each format it
//! passes. Most steps change nothing that this decoder reads: a later format
//! adds a field and older designs keep its default. The steps below rewrite
//! the fields that the history decode reads: the appearance records, the joint
//! flip, the participants of a component design, the frame of the XZ origin
//! plane, the direction of a two-sided extrude, the sides of its second
//! distance, the direction of an older through-all extrude, and the feature
//! ids of pattern seeds and construction planes.
//! The upgrade works on a copy: the retained document stays as it was read.
//! The steps that only mark stored names (the legacy mark of a face name, the
//! piece order of a split) are not applied.

use std::collections::BTreeSet;

use cadmpeg_core::json;
use serde_json::{Map, Value};

use crate::dialect::CURRENT_FORMAT;

/// Defaults synthesized while upgrading an earlier document to the current
/// format semantics.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct MigratedDefaults {
    /// Body names whose format-3 look record synthesized `name` and `opacity`.
    pub(crate) looks: BTreeSet<String>,
    /// Feature ids where format-5 migration synthesized `participants: ["*"]`.
    pub(crate) participants: BTreeSet<u64>,
    /// Extrude feature ids where format-52 migration synthesized
    /// `through_all_by_direction: true`.
    pub(crate) through_all_by_direction: BTreeSet<u64>,
}

/// An upgraded copy of an earlier document together with the records that
/// received synthesized defaults.
pub(crate) struct Migrated {
    pub(crate) object: Map<String, Value>,
    pub(crate) defaults: MigratedDefaults,
}

pub(crate) fn upgrade_tracked(version: u32, object: &Map<String, Value>) -> Option<Migrated> {
    if version >= CURRENT_FORMAT {
        return None;
    }
    let mut value = Value::Object(object.clone());
    let mut defaults = MigratedDefaults::default();
    if version < 3 {
        appearances(&mut value, &mut defaults.looks);
    }
    if version < 4 {
        joint_flips(&mut value);
    }
    if version < 5 {
        participants(&mut value, &mut defaults.participants);
    }
    if version < 6 {
        xz_frame(&mut value);
    }
    if version < 28 {
        two_sided_direction(&mut value);
    }
    if version < 40 {
        feature_ids(&mut value);
    }
    if version < 51 {
        second_follows_first(&mut value);
    }
    if version < 52 {
        through_all_by_direction(&mut value, &mut defaults.through_all_by_direction);
    }
    match value {
        Value::Object(object) => Some(Migrated { object, defaults }),
        _ => None,
    }
}

fn through_all_by_direction(value: &mut Value, migrated: &mut BTreeSet<u64>) {
    let Some(features) = value.get_mut("features").and_then(Value::as_array_mut) else {
        return;
    };
    for feature in features {
        if feature.get("type").and_then(Value::as_str) != Some("extrude") {
            continue;
        }
        let feature_id = feature.get("id").and_then(Value::as_u64);
        let Some(extent) = feature.get_mut("extent").and_then(Value::as_object_mut) else {
            continue;
        };
        if extent.get("through_all").and_then(Value::as_bool) == Some(true)
            && extent.get("to").is_none_or(Value::is_null)
        {
            extent.insert("through_all_by_direction".to_owned(), Value::Bool(true));
            if let Some(id) = feature_id {
                migrated.insert(id);
            }
        }
    }
}

fn appearances(value: &mut Value, migrated: &mut BTreeSet<String>) {
    let Some(Value::Object(old)) = value.get("appearances") else {
        return;
    };
    if !old.values().all(Value::is_array) {
        return;
    }
    let bodies: Map<String, Value> = old
        .iter()
        .map(|(name, color)| {
            migrated.insert(name.clone());
            (
                name.clone(),
                json!({"name": "Custom", "color": color, "opacity": 1.0}),
            )
        })
        .collect();
    if let Some(object) = value.as_object_mut() {
        object.insert("appearances".to_owned(), json!({ "bodies": bodies }));
    }
}

fn joint_flips(value: &mut Value) {
    let Some(Value::Array(joints)) = value
        .get_mut("assembly")
        .and_then(|assembly| assembly.get_mut("joints"))
    else {
        return;
    };
    for joint in joints {
        if let Some(object) = joint.as_object_mut() {
            let flip = object.get("flip").and_then(Value::as_bool).unwrap_or(false);
            object.insert("flip".to_owned(), Value::Bool(!flip));
        }
    }
}

fn participants(value: &mut Value, migrated: &mut BTreeSet<u64>) {
    let has_components = value
        .get("components")
        .and_then(Value::as_array)
        .is_some_and(|components| !components.is_empty());
    if !has_components {
        return;
    }
    let Some(Value::Array(features)) = value.get_mut("features") else {
        return;
    };
    for feature in features {
        if let Some(object) = feature.as_object_mut() {
            if object.get("type").and_then(Value::as_str) != Some("sketch")
                && object.get("participants").is_none()
            {
                object.insert("participants".to_owned(), json!(["*"]));
                if let Some(id) = object.get("id").and_then(Value::as_u64) {
                    migrated.insert(id);
                }
            }
        }
    }
}

fn xz_frame(value: &mut Value) {
    match value {
        Value::Object(object) => {
            let old = object.get("type").and_then(Value::as_str) == Some("origin")
                && object
                    .get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|name| {
                        name.eq_ignore_ascii_case("XZ") || name.eq_ignore_ascii_case("FRONT")
                    });
            if old {
                *value = json!({"type": "custom", "migrated": "XZ", "plane": {
                    "origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}});
            } else {
                object.values_mut().for_each(xz_frame);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(xz_frame),
        _ => {}
    }
}

fn features(value: &mut Value) -> impl Iterator<Item = &mut Value> {
    value
        .get_mut("features")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
}

fn extrude_extents(value: &mut Value) -> impl Iterator<Item = &mut Map<String, Value>> {
    features(value).filter_map(|feature| {
        if !matches!(
            feature.get("type").and_then(Value::as_str),
            Some("extrude" | "surface_extrude")
        ) {
            return None;
        }
        feature.get_mut("extent").and_then(Value::as_object_mut)
    })
}

fn two_sided_direction(value: &mut Value) {
    for extent in extrude_extents(value) {
        if extent.get("distance2").is_some_and(|d| !d.is_null())
            && extent.get("direction").and_then(Value::as_str) == Some("negative")
        {
            extent.insert("direction".to_owned(), Value::from("positive"));
        }
    }
}

fn second_follows_first(value: &mut Value) {
    for extent in extrude_extents(value) {
        let plain = extent.get("distance2").is_some_and(|d| !d.is_null())
            && extent.get("to").is_none_or(Value::is_null)
            && extent.get("through_all").and_then(Value::as_bool) != Some(true)
            && extent.get("direction").and_then(Value::as_str) != Some("symmetric");
        if plain {
            extent.insert("second_follows_first".to_owned(), Value::Bool(true));
        }
    }
}

#[derive(Default)]
struct FeatureIndex {
    ids: std::collections::BTreeSet<u64>,
    seeds: std::collections::BTreeMap<String, u64>,
    names: std::collections::BTreeMap<String, u64>,
}
fn find_feature(features: &FeatureIndex, name: &str) -> Option<u64> {
    name.parse::<u64>()
        .ok()
        .filter(|id| features.ids.contains(id))
        .or_else(|| features.names.get(&name.to_ascii_lowercase()).copied())
}

fn resolve_seed(features: &FeatureIndex, name: &str) -> u64 {
    features
        .seeds
        .get(name)
        .copied()
        .or_else(|| find_feature(features, name))
        .unwrap_or(0)
}

fn rewrite_planes(value: &mut Value, features: &FeatureIndex, skip_axis: bool) {
    match value {
        Value::Object(object) => {
            if object.get("type").and_then(Value::as_str) == Some("construction") {
                if let Some(Value::String(name)) = object.get("name") {
                    let id = find_feature(features, name).unwrap_or(0);
                    object.remove("name");
                    object.insert("feature".to_owned(), Value::from(id));
                }
                return;
            }
            for (key, item) in object.iter_mut() {
                if !(skip_axis && key == "axis") {
                    rewrite_planes(item, features, false);
                }
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| rewrite_planes(item, features, false)),
        _ => {}
    }
}

fn feature_ids(value: &mut Value) {
    let mut known = FeatureIndex::default();
    for (id, name, kind) in value
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|feature| {
            Some((
                feature.get("id")?.as_u64()?,
                feature.get("name")?.as_str()?.to_owned(),
                feature.get("type")?.as_str()?,
            ))
        })
    {
        known.ids.insert(id);
        known.names.entry(name.to_ascii_lowercase()).or_insert(id);
        if !matches!(kind, "sketch" | "construction_plane") {
            known.seeds.entry(name).or_insert(id);
        }
    }
    for feature in features(value) {
        let kind = feature
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if matches!(kind.as_str(), "pattern" | "mirror") {
            if let Some(Value::Array(seeds)) = feature.get_mut("features") {
                for seed in seeds {
                    if let Value::String(name) = seed {
                        *seed = Value::from(resolve_seed(&known, name));
                    }
                }
            }
        }
        rewrite_planes(
            feature,
            &known,
            matches!(kind.as_str(), "revolve" | "surface_revolve"),
        );
    }
    if let Some(object) = value.as_object_mut() {
        for (key, item) in object.iter_mut() {
            if key != "features" {
                rewrite_planes(item, &known, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upgraded(version: u32, value: &Value) -> (Value, MigratedDefaults) {
        let Value::Object(object) = value else {
            panic!("an object");
        };
        let migrated = upgrade_tracked(version, object).unwrap();
        (Value::Object(migrated.object), migrated.defaults)
    }

    #[test]
    fn each_step_applies_below_the_format_that_introduced_it() {
        let design = json!({
            "appearances": {"Body1": [1, 2, 3]},
            "assembly": {"joints": [{"flip": false}, {}]},
            "components": [{"id": 1}],
            "features": [
                {"id": 1, "name": "Boss", "type": "sketch",
                 "plane": {"type": "origin", "name": "XZ"}},
                {"id": 2, "name": "Boss", "type": "extrude",
                 "extent": {"distance": "10", "direction": "negative", "distance2": "5"}},
                {"id": 3, "name": "Mid", "type": "construction_plane"},
                {"id": 4, "name": "On", "type": "sketch",
                 "plane": {"type": "construction", "name": "MID"}},
                {"id": 5, "name": "Copies", "type": "pattern", "features": ["Boss", "gone"]},
                {"id": 6, "name": "Thru", "type": "extrude",
                 "extent": {"through_all": true, "direction": "positive"}}
            ]
        });
        let (old, old_defaults) = upgraded(1, &design);
        assert_eq!(
            old["appearances"]["bodies"]["Body1"]["color"],
            json!([1, 2, 3])
        );
        assert!(old_defaults.looks.contains("Body1"));
        assert_eq!(old_defaults.participants, BTreeSet::from([2, 3, 5, 6]));
        assert_eq!(old_defaults.through_all_by_direction, BTreeSet::from([6]));
        assert_eq!(
            old["assembly"]["joints"],
            json!([{"flip": true}, {"flip": true}])
        );
        assert_eq!(old["features"][1]["participants"], json!(["*"]));
        assert_eq!(old["features"][0]["plane"]["type"], "custom");
        let extent = &old["features"][1]["extent"];
        assert_eq!(extent["direction"], "positive");
        assert_eq!(extent["second_follows_first"], true);
        assert_eq!(
            old["features"][3]["plane"],
            json!({"type": "construction", "feature": 3})
        );
        assert_eq!(old["features"][4]["features"], json!([2, 0]));
        assert_eq!(
            old["features"][5]["extent"]["through_all_by_direction"],
            true
        );
        let (later, later_defaults) = upgraded(45, &design);
        assert!(later_defaults.looks.is_empty());
        assert!(later_defaults.participants.is_empty());
        assert_eq!(later_defaults.through_all_by_direction, BTreeSet::from([6]));
        assert_eq!(later["features"][0]["plane"]["type"], "origin");
        assert_eq!(later["features"][1]["extent"]["direction"], "negative");
        assert_eq!(later["features"][1]["extent"]["second_follows_first"], true);
        assert_eq!(later["features"][4]["features"], json!(["Boss", "gone"]));
    }
}
