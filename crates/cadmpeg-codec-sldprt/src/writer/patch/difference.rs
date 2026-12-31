// SPDX-License-Identifier: Apache-2.0
//! The check of the written part.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::serde_erase::to_json_value;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Design;
use cadmpeg_lower::edits::{identity, Comparison};
use serde_json::{Map, Value};

use super::Edit;
use crate::history::literals::dimension_display;

pub(super) fn json(design: &Design) -> Result<Value, CodecError> {
    to_json_value(design).map_err(|error| {
        CodecError::malformed(format_args!("a design record does not serialize: {error}"))
    })
}

const WRITE_ROUNDING: f64 = 1.0e-9;

const READ_BACK: Comparison = Comparison {
    tolerance: WRITE_ROUNDING,
    derived: &["members", "resolved", "resolved_in", "status"],
};

const COMPARED: [&str; 10] = [
    "configurations",
    "containers",
    "features",
    "parameters",
    "scopes",
    "sketch_constraints",
    "sketch_entities",
    "sketches",
    "spatial_sketch_entities",
    "spatial_sketches",
];

fn without_cleared_values(design: &mut Value, replayed: &Value) {
    let parameters = |design: &Value| design["parameters"].as_array().map_or(0, Vec::len);
    for place in 0..parameters(design).min(parameters(replayed)) {
        if replayed["parameters"][place].get("value").is_none() {
            if let Some(parameter) = design["parameters"][place].as_object_mut() {
                parameter.remove("value");
            }
        }
    }
}

fn resized(stored: &Value, replayed: &Value) -> Vec<String> {
    let parameters = [stored, replayed].map(|design| design["parameters"].as_array());
    let [stored, replayed] = parameters.map(|records| records.into_iter().flatten());
    let changed = stored
        .zip(replayed)
        .filter(|(stored, replayed)| stored.get("value") != replayed.get("value"));
    changed
        .filter_map(|(_, replayed)| {
            let owner = replayed.pointer("/owner/value")?.as_str()?;
            Some(owner.strip_prefix("features#")?.to_owned())
        })
        .collect()
}

fn without_offsets(design: &mut Value, features: &[String]) {
    for place in features {
        let pointer = format!("/features/{place}/definition/operation/value/element/value/inputs");
        let inputs = design.pointer_mut(&pointer).and_then(Value::as_array_mut);
        for input in inputs.into_iter().flatten() {
            if let Some(input) = input.as_object_mut() {
                input.remove("value");
            }
        }
    }
}

pub(crate) struct Expected {
    stored: Value,
    replayed: Value,
    edits: Vec<(&'static str, usize, &'static str)>,
    derived: Vec<(String, String)>,
    resized: Vec<String>,
    strict: bool,
}

impl Expected {
    pub(super) fn new(stored: &Value, replayed: &Value, edits: &[Edit], strict: bool) -> Self {
        let (mut stored, places) = canonical(stored);
        let (mut replayed, _) = canonical(replayed);
        let mut derived = rederived(edits, &places);
        derived.extend(reshaped_constraints(&stored, &replayed, edits, &places));
        let resized = resized(&stored, &replayed);
        derived.extend(
            resized
                .iter()
                .flat_map(|place| held_by_solid(&stored, place)),
        );
        without_offsets(&mut stored, &resized);
        without_offsets(&mut replayed, &resized);
        without_cleared_values(&mut stored, &replayed);
        let edits = edits
            .iter()
            .filter_map(|edit| {
                let (arena, id, field) = match edit {
                    Edit::Parameter(id) => ("parameters", id.as_str(), ""),
                    Edit::FeatureName(id) => ("features", id.as_str(), "/name"),
                    Edit::Suppressed(id) => ("features", id.as_str(), "/suppressed"),
                    Edit::ExtrudeReversed(_) => return None,
                    Edit::EntityGeometry(id) => ("sketch_entities", id.as_str(), "/definition"),
                    Edit::SpatialEntityGeometry(id) => {
                        ("spatial_sketch_entities", id.as_str(), "/definition")
                    }
                    Edit::ConfigurationName(id) => ("configurations", id.as_str(), "/name"),
                    Edit::ConfigurationValue(id, _) => {
                        ("configurations", id.as_str(), "/overrides/parameters")
                    }
                    Edit::ActiveConfiguration(id) => {
                        ("scopes", id.as_str(), "/active_configuration")
                    }
                };
                places.get(id).map(|place| (arena, *place, field))
            })
            .collect();
        Self {
            stored,
            replayed,
            edits,
            derived,
            resized,
            strict,
        }
    }

    pub(crate) fn unmet(&self, design: &Design) -> Result<Vec<String>, CodecError> {
        let (mut read, _) = canonical(&json(design)?);
        without_offsets(&mut read, &self.resized);
        without_cleared_values(&mut read, &self.replayed);
        let mut found = if self.strict {
            READ_BACK.residue(&read, &self.stored, &self.replayed)
        } else {
            Vec::new()
        };
        let absent = Value::Null;
        for (arena, place, field) in &self.edits {
            let pointer = format!("/{arena}/{place}{field}");
            let [read, replayed] =
                [&read, &self.replayed].map(|design| design.pointer(&pointer).unwrap_or(&absent));
            READ_BACK.differences(
                arena,
                Some(&format!("{arena}#{place}")),
                &field.replace('/', "."),
                [read, replayed, replayed],
                &mut found,
            );
        }
        found.sort();
        found.dedup();
        found.retain(|edit| {
            let path = edit.path();
            !self.derived.iter().any(|(start, field)| {
                path.strip_prefix(start.as_str())
                    .is_some_and(|rest| rest.contains(field))
            })
        });
        Ok(found.iter().map(ToString::to_string).collect())
    }
}

fn rederived(edits: &[Edit], places: &HashMap<String, usize>) -> Vec<(String, String)> {
    const OPERATION: [&str; 2] = [".definition.operation", ".unstated"];
    let configurations = || "design.configurations[".to_owned();
    let mut derived = Vec::new();
    for edit in edits {
        match edit {
            Edit::ExtrudeReversed(id) => {
                if let Some(place) = places.get(id.as_str()) {
                    let feature = format!("design.features[features#{place}]");
                    derived.extend(OPERATION.map(|field| (feature.clone(), field.to_owned())));
                    derived.push((
                        configurations(),
                        format!("{}.", overridden(&place.to_string())),
                    ));
                }
            }
            Edit::Suppressed(_) => {
                let boolean = || ".output.boolean".to_owned();
                derived.extend([
                    ("design.features[".to_owned(), boolean()),
                    (configurations(), boolean()),
                ]);
            }
            Edit::Parameter(_)
            | Edit::ConfigurationValue(..)
            | Edit::EntityGeometry(_)
            | Edit::SpatialEntityGeometry(_) => {
                derived.push(("design.parameters[".to_owned(), ".display".to_owned()));
            }
            Edit::FeatureName(_) | Edit::ConfigurationName(_) | Edit::ActiveConfiguration(_) => {}
        }
    }
    derived
}

/// The constraints of each sketch that an edit moves: the sketch of an edited
/// entity, and each sketch with a constraint that names a changed parameter.
fn reshaped_constraints(
    stored: &Value,
    replayed: &Value,
    edits: &[Edit],
    places: &HashMap<String, usize>,
) -> Vec<(String, String)> {
    let records = |arena: &str| stored[arena].as_array().into_iter().flatten().enumerate();
    let mut changed = records("parameters")
        .filter(|(at, before)| replayed["parameters"][*at].get("value") != before.get("value"))
        .map(|(at, _)| format!("parameters#{at}"))
        .collect::<HashSet<_>>();
    let mut sketches = HashSet::new();
    for edit in edits {
        let (arena, id) = match edit {
            Edit::Parameter(id) | Edit::ConfigurationValue(_, id) => ("parameters", id.as_str()),
            Edit::EntityGeometry(id) => ("sketch_entities", id.as_str()),
            Edit::SpatialEntityGeometry(id) => ("spatial_sketch_entities", id.as_str()),
            _ => continue,
        };
        let Some(&at) = places.get(id) else { continue };
        if arena == "parameters" {
            changed.insert(format!("parameters#{at}"));
        } else if let Some(sketch) = stored[arena][at]["sketch"].as_str() {
            sketches.insert(sketch);
        }
    }
    let named = records("sketch_constraints").filter(|(_, record)| names_one(record, &changed));
    sketches.extend(named.filter_map(|(_, record)| record["sketch"].as_str()));
    records("sketch_constraints")
        .filter(|(_, record)| (record["sketch"].as_str()).is_some_and(|id| sketches.contains(id)))
        .map(|(at, _)| {
            let record = format!("design.sketch_constraints[sketch_constraints#{at}]");
            (record, String::new())
        })
        .collect()
}

fn names_one(value: &Value, names: &HashSet<String>) -> bool {
    match value {
        Value::String(text) => names.contains(text),
        Value::Array(values) => values.iter().any(|value| names_one(value, names)),
        Value::Object(fields) => fields.values().any(|value| names_one(value, names)),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

fn held_by_solid(stored: &Value, place: &str) -> Vec<(String, String)> {
    let feature = format!("design.features[features#{place}]");
    let operation = format!("{feature}.definition.operation.value");
    let kind = stored.pointer(&format!("/features/{place}/definition/operation/kind"));
    let span = kind.and_then(Value::as_str) == Some("revolve");
    let mut held = vec![(format!("{feature}.unstated"), String::new())];
    let overridden = overridden(place);
    let fields = [".direction", ".axis"].into_iter();
    for field in fields.chain(span.then_some(".span")) {
        held.push((format!("{operation}{field}"), String::new()));
        held.push((
            "design.configurations[".to_owned(),
            format!("{overridden}.value{field}"),
        ));
    }
    held
}

fn overridden(place: &str) -> String {
    format!(".overrides.features.features#{place}.definition.operation")
}

fn canonical(design: &Value) -> (Value, HashMap<String, usize>) {
    let mut places = HashMap::new();
    let mut names = HashMap::new();
    let mut arenas = Map::new();
    for arena in COMPARED {
        let mut records = design
            .get(arena)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        records.sort_by_cached_key(|record| ordered(identity(record).unwrap_or_default()));
        for (place, record) in records.iter().enumerate() {
            if let Some(id) = identity(record) {
                // The first record of a repeated identity wins, as in the diff.
                places.entry(id.to_owned()).or_insert(place);
                names
                    .entry(id.to_owned())
                    .or_insert_with(|| format!("{arena}#{place}"));
            }
        }
        arenas.insert(arena.to_owned(), Value::Array(records));
    }
    let mut canonical = Value::Object(arenas);
    rename(&mut canonical, &names);
    (canonical, places)
}

fn ordered(id: &str) -> Vec<(u64, String)> {
    let mut runs = Vec::new();
    let mut rest = id;
    while let Some(first) = rest.chars().next() {
        let digits = first.is_ascii_digit();
        let end = rest
            .find(|character: char| character.is_ascii_digit() != digits)
            .unwrap_or(rest.len());
        let (run, tail) = rest.split_at(end);
        runs.push(match run.parse() {
            Ok(number) => (number, String::new()),
            Err(_) => (0, run.to_owned()),
        });
        rest = tail;
    }
    runs
}

fn literal(expression: &Value) -> bool {
    let Some(stated) = expression.get("value") else {
        return false;
    };
    if let Some(refs) = stated.get("refs").and_then(Value::as_array) {
        return refs.is_empty();
    }
    match stated
        .get("tokens")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        Some([token]) => token
            .get("value")
            .and_then(Value::as_str)
            .is_some_and(|text| dimension_display(text.trim()).is_some()),
        _ => false,
    }
}

fn rename(value: &mut Value, names: &HashMap<String, String>) {
    let named = |text: &str| {
        names.get(text).cloned().or_else(|| {
            text.starts_with("sldprt:")
                .then(|| "sldprt:record".to_owned())
        })
    };
    match value {
        Value::String(text) => {
            if let Some(name) = named(text) {
                *text = name;
            }
        }
        Value::Array(values) => values.iter_mut().for_each(|value| rename(value, names)),
        Value::Object(fields) => {
            if fields.contains_key("value") {
                fields.retain(|field, stated| match field.as_str() {
                    "definition" => !stated.get("value").is_some_and(literal),
                    "expression" => !literal(stated),
                    _ => true,
                });
            }
            for name in ["native_ref", "native", "current", "unproduced"] {
                fields.remove(name);
            }
            *fields = std::mem::take(fields)
                .into_iter()
                .map(|(key, mut value)| {
                    rename(&mut value, names);
                    (named(&key).unwrap_or(key), value)
                })
                .collect();
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_repeated_identity_takes_the_place_of_its_first_record() {
        let design = cadmpeg_core::json!({"features": [{"id": "boss"}, {"id": "boss"}]});
        let (_, places) = super::canonical(&design);
        assert_eq!(places.get("boss"), Some(&0));
    }
}
