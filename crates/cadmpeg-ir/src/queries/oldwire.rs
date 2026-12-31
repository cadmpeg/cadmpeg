#![allow(dead_code, unused_imports, clippy::all)]
// SPDX-License-Identifier: Apache-2.0
//! Walks over a record's wire form: the ids it mentions, the states it reads,
//! and rewrites of its positions, measures, and constructions. Each walk
//! keeps its own stack.

use std::collections::{BTreeSet, HashSet};

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value as Json};

use crate::design::refs::{Member, Position};
use crate::queries::{malformed, EditError};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum StateRead {
    At(Position),
    Input,
    Current,
}

#[derive(Debug, Default)]
pub(crate) struct Reads {
    pub(super) mentions: BTreeSet<String>,
    pub(super) state_mentions: BTreeSet<String>,
    pub(crate) states: Vec<StateRead>,
}

impl Reads {
    pub(crate) fn all_mentions(&self) -> impl Iterator<Item = &String> {
        self.mentions.union(&self.state_mentions)
    }
}

fn kind(object: &Map<String, Json>) -> Option<&str> {
    object.get("kind").and_then(Json::as_str)
}

fn unit_arm(value: &Json, arm: &str) -> bool {
    value
        .as_object()
        .is_some_and(|object| object.len() == 1 && kind(object) == Some(arm))
}

fn position(object: &Map<String, Json>, is_container: &dyn Fn(&str) -> bool) -> Option<Position> {
    if object.len() != 2 {
        return None;
    }
    let value = object.get("value")?;
    let admitted = match kind(object)? {
        "after" => value.as_object().is_some_and(|member| {
            member.len() == 2
                && matches!(kind(member), Some("feature" | "container"))
                && member.get("value").is_some_and(Json::is_string)
        }),
        "start" => value.as_str().is_some_and(is_container),
        _ => false,
    };
    if !admitted {
        return None;
    }
    cadmpeg_core::serde_erase::from_json_value::<Position>(&Json::Object(object.clone())).ok()
}

fn is_neutral(object: &Map<String, Json>) -> bool {
    object.len() == 3
        && object.contains_key("text")
        && object.contains_key("refs")
        && object.contains_key("measures")
}

pub(crate) fn reads(value: &Json, is_container: &dyn Fn(&str) -> bool) -> Reads {
    let mut found = Reads::default();
    let mut stack = vec![value];
    while let Some(node) = stack.pop() {
        match node {
            Json::String(text) => {
                found.mentions.insert(text.clone());
            }
            Json::Array(items) => stack.extend(items),
            Json::Object(object) => {
                if let Some(at) = position(object, is_container) {
                    found
                        .state_mentions
                        .extend(strings(node).into_iter().map(str::to_owned));
                    found.states.push(StateRead::At(at));
                    continue;
                }
                if object.contains_key("picks") {
                    match object.get("at") {
                        Some(anchor) if unit_arm(anchor, "input") => {
                            found.states.push(StateRead::Input);
                        }
                        Some(anchor) if unit_arm(anchor, "current") => {
                            found.states.push(StateRead::Current);
                        }
                        _ => {}
                    }
                }
                if is_neutral(object) {
                    let measures = object.get("measures").and_then(Json::as_array);
                    for measure in measures.into_iter().flatten() {
                        if measure.get("of").is_some_and(|of| unit_arm(of, "model")) {
                            found.states.push(StateRead::Current);
                        }
                    }
                }
                for (key, item) in object {
                    found.mentions.insert(key.clone());
                    stack.push(item);
                }
            }
            Json::Null | Json::Bool(_) | Json::Number(_) => {}
        }
    }
    found
}

pub(crate) fn record_reads<T: Serialize>(
    record: &T,
    is_container: &dyn Fn(&str) -> bool,
) -> Result<Reads, EditError> {
    let json = crate::hash::finite_json::to_json_value(record).map_err(malformed)?;
    Ok(reads(&json, is_container))
}

pub(crate) fn rewrite<T: Serialize + DeserializeOwned>(
    record: &mut T,
    edit: impl FnOnce(&mut Json) -> Result<bool, EditError>,
) -> Result<bool, EditError> {
    let mut json = crate::hash::finite_json::to_json_value(&*record).map_err(malformed)?;
    if !edit(&mut json)? {
        return Ok(false);
    }
    *record = cadmpeg_core::serde_erase::from_json_value(&json).map_err(malformed)?;
    Ok(true)
}

fn position_key(node: &Json) -> Option<(&str, &str)> {
    let object = node.as_object().filter(|o| o.len() == 2)?;
    let value = object.get("value")?;
    match kind(object)? {
        "start" => Some(("start", value.as_str()?)),
        "after" => {
            let member = value.as_object().filter(|o| o.len() == 2)?;
            let arm = kind(member)?;
            matches!(arm, "feature" | "container").then_some((arm, member.get("value")?.as_str()?))
        }
        _ => None,
    }
}

fn position_matcher(positions: &[Position]) -> impl Fn(&Json) -> bool + '_ {
    let keys: HashSet<_> = positions
        .iter()
        .map(|position| match position {
            Position::Start(container) => ("start", container.as_str()),
            Position::After(Member::Feature(feature)) => ("feature", feature.as_str()),
            Position::After(Member::Container(container)) => ("container", container.as_str()),
        })
        .collect();
    move |node| position_key(node).is_some_and(|key| keys.contains(&key))
}

pub(crate) fn retarget(value: &mut Json, from: &[Position], to: &Json) -> bool {
    replace_nodes(value, position_matcher(from), to)
}

/// Re-anchors every selection pinned to a position of `from` to `Current`
/// (§5.8), and reports whether it re-anchored one.
pub(crate) fn re_anchor(value: &mut Json, from: &[Position]) -> bool {
    let matches = position_matcher(from);
    let pinned = |node: &Json| {
        matches!(node, Json::Object(object)
            if object.len() == 2
                && kind(object) == Some("pinned")
                && object.get("value").is_some_and(&matches))
    };
    replace_nodes(value, pinned, &cadmpeg_core::json!({ "kind": "current" }))
}

fn replace_nodes(value: &mut Json, matches: impl Fn(&Json) -> bool, to: &Json) -> bool {
    let mut changed = false;
    let mut stack = vec![value];
    while let Some(node) = stack.pop() {
        if matches(node) {
            node.clone_from(to);
            changed = true;
            continue;
        }
        match node {
            Json::Array(items) => stack.extend(items.iter_mut()),
            Json::Object(object) => stack.extend(object.values_mut()),
            Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_) => {}
        }
    }
    changed
}

fn strings(value: &Json) -> Vec<&str> {
    let mut found = Vec::new();
    let mut stack = vec![value];
    while let Some(node) = stack.pop() {
        match node {
            Json::String(text) => found.push(text.as_str()),
            Json::Array(items) => stack.extend(items),
            Json::Object(object) => {
                for (key, item) in object {
                    found.push(key.as_str());
                    stack.push(item);
                }
            }
            Json::Null | Json::Bool(_) | Json::Number(_) => {}
        }
    }
    found
}

/// Clears a pick's resolved entities and alias proof, or its candidate
/// list, if the list names a deleted record (§5.8). Keep the stated reason
/// for an unresolved pick: fewer surviving candidates prove no resolution.
pub(crate) fn clear_resolved(value: &mut Json, gone: &BTreeSet<String>) -> bool {
    let stale = |list: &Json| list.is_array() && strings(list).iter().any(|id| gone.contains(*id));
    let mut changed = false;
    let mut stack = vec![value];
    while let Some(node) = stack.pop() {
        match node {
            Json::Array(items) => stack.extend(items.iter_mut()),
            Json::Object(object) => {
                if object.contains_key("target") {
                    if object.get("resolved").is_some_and(stale) {
                        object.remove("resolved");
                        if object
                            .get("resolution")
                            .is_some_and(|r| unit_arm(r, "alias"))
                        {
                            object.remove("resolution");
                        }
                        changed = true;
                    }
                    if let Some(resolution) =
                        object.get_mut("resolution").and_then(Json::as_object_mut)
                    {
                        if kind(resolution) == Some("unresolved")
                            && resolution.get("candidates").is_some_and(stale)
                        {
                            resolution.remove("candidates");
                            changed = true;
                        }
                    }
                }
                stack.extend(object.values_mut());
            }
            Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_) => {}
        }
    }
    changed
}

/// Removes the `resolved` of every `Transformation` one of whose steps names
/// a parameter of `bound` (§6.5), and reports whether it removed one.
pub(crate) fn clear_transformations(value: &mut Json, bound: &BTreeSet<String>) -> bool {
    let mut changed = false;
    let mut stack = vec![value];
    while let Some(node) = stack.pop() {
        match node {
            Json::Array(items) => stack.extend(items.iter_mut()),
            Json::Object(object) => {
                let transformation = object.get("steps").is_some_and(Json::is_array)
                    && object.contains_key("resolved")
                    && object.keys().all(|key| key == "steps" || key == "resolved");
                if transformation
                    && object
                        .get("steps")
                        .is_some_and(|steps| strings(steps).iter().any(|id| bound.contains(*id)))
                {
                    object.remove("resolved");
                    changed = true;
                }
                stack.extend(object.values_mut());
            }
            Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_) => {}
        }
    }
    changed
}

/// One target of a model-class record (§8): the ids of the entities it
/// names, and the state it names them in, `None` for the current geometry.
#[derive(Debug)]
pub(crate) struct Target {
    pub(crate) ids: Vec<String>,
    pub(crate) state: Option<Json>,
}

impl Target {
    pub(crate) fn deleted(&self, lost: &BTreeSet<String>, states: &HashSet<Json>) -> bool {
        match &self.state {
            Some(state) => states.contains(state),
            None => !self.ids.is_empty() && self.ids.iter().all(|id| lost.contains(id)),
        }
    }
}

/// The entity ids a wire value holds: its strings of the id grammar
/// `<format>:<scope>:<kind>#<key>` (§2.2), not its tags and field names.
pub(crate) fn entity_ids(value: &Json) -> Vec<String> {
    strings(value)
        .into_iter()
        .filter(|text| {
            text.split_once('#')
                .is_some_and(|(space, key)| !key.is_empty() && space.matches(':').count() == 2)
        })
        .map(str::to_owned)
        .collect()
}

pub(crate) fn target(object: &Map<String, Json>) -> Option<Target> {
    let instance = object.contains_key("entity")
        && object
            .keys()
            .all(|key| matches!(key.as_str(), "entity" | "path" | "state"));
    if instance {
        return Some(Target {
            ids: entity_ids(object.get("entity")?),
            state: object.get("state").cloned(),
        });
    }
    match kind(object)? {
        "bodies" if object.len() == 2 => Some(Target {
            ids: entity_ids(object.get("bodies")?),
            state: None,
        }),
        "state"
            if object.contains_key("of")
                && object
                    .keys()
                    .all(|key| matches!(key.as_str(), "kind" | "configuration" | "of")) =>
        {
            let mut state = object.clone();
            state.remove("kind");
            Some(Target {
                ids: Vec::new(),
                state: Some(Json::Object(state)),
            })
        }
        _ => None,
    }
}

pub(crate) fn targets(record: &Json) -> Vec<Target> {
    let mut found = Vec::new();
    let mut stack = vec![record];
    while let Some(node) = stack.pop() {
        match node {
            Json::Array(items) => stack.extend(items),
            Json::Object(object) => match target(object) {
                Some(target) => found.push(target),
                None => stack.extend(object.values()),
            },
            Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_) => {}
        }
    }
    found
}

pub(crate) fn names_deleted(
    value: &Json,
    gone: &BTreeSet<String>,
    lost: &BTreeSet<String>,
) -> bool {
    let mut stack = vec![(value, false)];
    while let Some((node, elsewhere)) = stack.pop() {
        match node {
            Json::String(text) => {
                if gone.contains(text) || (!elsewhere && lost.contains(text)) {
                    return true;
                }
            }
            Json::Array(items) => stack.extend(items.iter().map(|item| (item, elsewhere))),
            Json::Object(object) => {
                let elsewhere =
                    elsewhere || object.get("state").is_some_and(|state| !state.is_null());
                for (key, item) in object {
                    if gone.contains(key) || (!elsewhere && lost.contains(key)) {
                        return true;
                    }
                    let named = key == "target"
                        && item
                            .as_object()
                            .is_some_and(|target| kind(target) == Some("entity"));
                    if named || key == "witness" {
                        continue;
                    }
                    stack.push((item, elsewhere));
                }
            }
            Json::Null | Json::Bool(_) | Json::Number(_) => {}
        }
    }
    false
}

pub(crate) fn clear_measures(value: &mut Json, stale: &mut dyn FnMut(&Json) -> bool) -> bool {
    let mut changed = false;
    let mut stack = vec![value];
    while let Some(node) = stack.pop() {
        match node {
            Json::Array(items) => stack.extend(items.iter_mut()),
            Json::Object(object) => {
                if is_neutral(object) {
                    let measures = object.get_mut("measures").and_then(Json::as_array_mut);
                    for measure in measures.into_iter().flatten() {
                        if measure.get("cached").is_some() && stale(measure) {
                            if let Some(fields) = measure.as_object_mut() {
                                fields.remove("cached");
                                changed = true;
                            }
                        }
                    }
                    continue;
                }
                stack.extend(object.values_mut());
            }
            Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_) => {}
        }
    }
    changed
}

fn is_construction(object: &Map<String, Json>) -> bool {
    object.get("inputs").is_some_and(Json::is_array)
        && object.get("after").is_some_and(Json::is_array)
        && object.get("resolved_in").is_some_and(Json::is_object)
}

/// For every construction whose `resolved` is a cache (one with inputs or
/// steps), moves `resolved` into `resolved_in` under `outgoing`, and takes
/// `incoming`'s entry as `resolved`, or no `resolved` where it has none
/// (§5.9). Reports whether it changed one.
pub(crate) fn exchange_constructions(value: &mut Json, outgoing: &str, incoming: &str) -> bool {
    let mut changed = false;
    let mut stack = vec![value];
    while let Some(node) = stack.pop() {
        match node {
            Json::Array(items) => stack.extend(items.iter_mut()),
            Json::Object(object) => {
                let cached = is_construction(object)
                    && ["inputs", "after"].iter().any(|key| {
                        object
                            .get(*key)
                            .and_then(Json::as_array)
                            .is_some_and(|items| !items.is_empty())
                    });
                if cached {
                    let previous = object.remove("resolved");
                    if let Some(Json::Object(by_configuration)) = object.get_mut("resolved_in") {
                        let next = by_configuration.remove(incoming);
                        match previous {
                            Some(value) => {
                                by_configuration.insert(outgoing.to_owned(), value);
                            }
                            None => {
                                by_configuration.remove(outgoing);
                            }
                        }
                        if let Some(value) = next {
                            object.insert("resolved".to_owned(), value);
                        }
                    }
                    changed = true;
                }
                stack.extend(object.values_mut());
            }
            Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_) => {}
        }
    }
    changed
}
fn selects(object: &serde_json::Map<String, serde_json::Value>, dirty: &BTreeSet<String>) -> bool {
    let only_choice_keys = object
        .keys()
        .all(|key| key == "value" || key == "parameters");
    only_choice_keys
        && object
            .get("parameters")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|items| {
                items
                    .iter()
                    .any(|item| item.as_str().is_some_and(|id| dirty.contains(id)))
            })
}

pub(crate) fn clear_choice_values(value: &mut serde_json::Value, dirty: &BTreeSet<String>) -> bool {
    let mut changed = false;
    let mut stack = vec![value];
    while let Some(node) = stack.pop() {
        match node {
            serde_json::Value::Array(items) => stack.extend(items.iter_mut()),
            serde_json::Value::Object(object) => {
                if selects(object, dirty) && object.remove("value").is_some() {
                    changed = true;
                }
                stack.extend(object.values_mut());
            }
            _ => {}
        }
    }
    changed
}

