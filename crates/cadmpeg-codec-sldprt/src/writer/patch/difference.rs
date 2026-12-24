// SPDX-License-Identifier: Apache-2.0
//! Differences of two designs, and the check of the written part.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::serde_erase::to_json_value;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Design;
use serde_json::{Map, Value};

use super::Edit;
use crate::history::literals::dimension_display;

/// The wire form of `design`.
pub(super) fn json(design: &Design) -> Result<Value, CodecError> {
    to_json_value(design).map_err(|error| {
        CodecError::malformed(format_args!("a design record does not serialize: {error}"))
    })
}

/// The member of a design's wire form, and how its records are told apart.
fn identity(record: &Value) -> Option<&str> {
    record
        .get("id")
        .or_else(|| record.pointer("/value/id"))
        .or_else(|| record.get("definition"))
        .and_then(Value::as_str)
}

/// The records of an arena by id; `None` where the member is no arena.
fn records(arena: &Value) -> Option<BTreeMap<&str, &Value>> {
    arena
        .as_array()?
        .iter()
        .map(|record| Some((identity(record)?, record)))
        .collect()
}

/// How two wire values are compared.
#[derive(Clone, Copy)]
pub(super) struct Comparison {
    /// The relative difference up to which two numbers are one value.
    tolerance: f64,
    /// The fields that hold what the rest of their design derives.
    derived: &'static [&'static str],
}

/// A document with its source: the edits derive the status of a state.
pub(super) const DOCUMENT: Comparison = Comparison {
    tolerance: 0.0,
    derived: &["status"],
};

/// The relative difference by which the write and the decode of a number
/// round it.
const WRITE_ROUNDING: f64 = 1.0e-9;

/// A written part with the document it is written from: a change of unit and
/// of a frame's coordinates rounds a number, and the decode derives the order
/// of a timeline's members from their dependencies.
const READ_BACK: Comparison = Comparison {
    tolerance: WRITE_ROUNDING,
    derived: &["members", "resolved", "resolved_in", "status"],
};

/// The path of each difference of `read` from `stored`, with what it is
/// where the path does not say it. A value that `replayed` holds is none.
pub(super) fn residue(
    comparison: Comparison,
    read: &Value,
    stored: &Value,
    replayed: &Value,
) -> Vec<(String, Option<String>)> {
    let mut found = Vec::new();
    let absent = Value::Null;
    let arenas = [read, stored]
        .into_iter()
        .filter_map(Value::as_object)
        .flat_map(Map::keys)
        .collect::<BTreeSet<_>>();
    for arena in arenas {
        let [read, stored, replayed] =
            [read, stored, replayed].map(|design| design.get(arena).unwrap_or(&absent));
        let path = format!("design.{arena}");
        let (Some(read_records), Some(stored_records), Some(replayed_records)) =
            (records(read), records(stored), records(replayed))
        else {
            comparison.differences(&path, [read, stored, replayed], &mut found);
            continue;
        };
        let ids = read_records
            .keys()
            .chain(stored_records.keys())
            .collect::<BTreeSet<_>>();
        for id in ids {
            let path = format!("{path}[{id}]");
            let replayed = replayed_records.get(id);
            match (read_records.get(id), stored_records.get(id)) {
                (Some(read), Some(stored)) => {
                    let replayed = replayed.unwrap_or(stored);
                    comparison.differences(&path, [read, stored, replayed], &mut found);
                }
                (Some(read), None) if !replayed.is_some_and(|made| comparison.same(read, made)) => {
                    found.push((path, Some("added".to_owned())));
                }
                (None, Some(_)) if replayed.is_some() => {
                    found.push((path, Some("removed".to_owned())));
                }
                _ => {}
            }
        }
    }
    found
}

impl Comparison {
    /// Whether two wire values are one value.
    fn same(self, left: &Value, right: &Value) -> bool {
        match (left, right) {
            (Value::Number(left), Value::Number(right)) => match (left.as_f64(), right.as_f64()) {
                (Some(left), Some(right)) => {
                    let scale = left.abs().max(right.abs()).max(1.0);
                    (left - right).abs() <= self.tolerance * scale
                }
                _ => left == right,
            },
            (Value::Array(left), Value::Array(right)) => {
                left.len() == right.len()
                    && left
                        .iter()
                        .zip(right)
                        .all(|(left, right)| self.same(left, right))
            }
            (Value::Object(left), Value::Object(right)) => {
                let counts = |key: &str| !self.derived.contains(&key);
                left.iter()
                    .filter(|(key, _)| counts(key))
                    .all(|(key, left)| right.get(key).is_some_and(|right| self.same(left, right)))
                    && right
                        .keys()
                        .filter(|key| counts(key))
                        .all(|key| left.contains_key(key))
            }
            (left, right) => left == right,
        }
    }

    /// The path of each field where the first of `values` is neither of the
    /// others.
    fn differences(
        self,
        path: &str,
        values: [&Value; 3],
        found: &mut Vec<(String, Option<String>)>,
    ) {
        let [read, stored, replayed] = values;
        if self.same(read, stored) || self.same(read, replayed) {
            return;
        }
        let (Value::Object(read), Value::Object(stored)) = (read, stored) else {
            found.push((path.to_owned(), None));
            return;
        };
        let absent = Value::Null;
        for key in read.keys().chain(stored.keys()).collect::<BTreeSet<_>>() {
            if self.derived.contains(&key.as_str()) {
                continue;
            }
            let values = [
                read.get(key).unwrap_or(&absent),
                stored.get(key).unwrap_or(&absent),
                replayed.get(key).unwrap_or(&absent),
            ];
            self.differences(&format!("{path}.{key}"), values, found);
        }
    }
}

/// The arenas a written part is compared in.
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

/// Removes from `design` the value of each parameter that `replayed` states
/// none of: the edit cleared the cache, and the decode computes it.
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

/// The features that own a parameter whose value differs between `stored` and
/// `replayed`, by their place.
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

/// Removes from `design` the distance of each offset plane of `features`: a
/// plane states its dimension's length with the sign of its side.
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

/// What a written part reads back as.
pub(crate) struct Expected {
    stored: Value,
    replayed: Value,
    /// The arena, record and field of each written edit, by the record's
    /// place in its arena.
    edits: Vec<(&'static str, usize, &'static str)>,
    /// What the decode derives again from the edits: the start of each such
    /// path, and the field it holds.
    derived: Vec<(String, String)>,
    /// The features that own a parameter whose value the edits change.
    resized: Vec<String>,
    /// Whether an edit changes a suppression. The stored bodies can then name
    /// a suppressed feature, which states no rollback position.
    suppressed: bool,
    /// Whether nothing but the written edits differs.
    strict: bool,
}

impl Expected {
    /// `stored` with `edits` written, which make it `replayed`.
    pub(super) fn new(stored: &Value, replayed: &Value, edits: &[Edit], strict: bool) -> Self {
        let (mut stored, places) = canonical(stored);
        let (mut replayed, _) = canonical(replayed);
        let mut derived = rederived(edits, &places);
        let resized = resized(&stored, &replayed);
        derived.extend(
            resized
                .iter()
                .flat_map(|place| held_by_solid(&stored, place)),
        );
        without_offsets(&mut stored, &resized);
        without_offsets(&mut replayed, &resized);
        without_cleared_values(&mut stored, &replayed);
        let suppressed = edits.iter().any(|edit| matches!(edit, Edit::Suppressed(_)));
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
            suppressed,
            strict,
        }
    }

    /// Why `design`, the design of the written part, is not the expected one.
    pub(crate) fn unmet(&self, design: &Design) -> Result<Vec<String>, CodecError> {
        let (mut read, _) = canonical(&json(design)?);
        without_offsets(&mut read, &self.resized);
        without_cleared_values(&mut read, &self.replayed);
        if self.suppressed {
            with_unread_rollbacks(&mut read, &self.replayed);
        }
        let mut found = if self.strict {
            residue(READ_BACK, &read, &self.stored, &self.replayed)
        } else {
            Vec::new()
        };
        let absent = Value::Null;
        for (arena, place, field) in &self.edits {
            let pointer = format!("/{arena}/{place}{field}");
            let [read, replayed] =
                [&read, &self.replayed].map(|design| design.pointer(&pointer).unwrap_or(&absent));
            let path = format!("design.{arena}[{arena}#{place}]{}", field.replace('/', "."));
            READ_BACK.differences(&path, [read, replayed, replayed], &mut found);
        }
        found.sort();
        found.dedup();
        found.retain(|(path, _)| {
            !self.derived.iter().any(|(start, field)| {
                path.strip_prefix(start.as_str())
                    .is_some_and(|rest| rest.contains(field))
            })
        });
        Ok(found
            .into_iter()
            .map(|(path, why)| match why {
                Some(why) => format!("{path} ({why})"),
                None => path,
            })
            .collect())
    }
}

/// States in `read` the rollback of each container of `replayed` where `read`
/// states none. A rollback that `read` states stays as read.
fn with_unread_rollbacks(read: &mut Value, replayed: &Value) {
    let containers = read.get_mut("containers").and_then(Value::as_array_mut);
    for (place, container) in containers.into_iter().flatten().enumerate() {
        let Some(rollback) = replayed.pointer(&format!("/containers/{place}/value/rollback"))
        else {
            continue;
        };
        if let Some(value) = container.get_mut("value").and_then(Value::as_object_mut) {
            if value.get("rollback").is_none_or(Value::is_null) {
                value.insert("rollback".to_owned(), rollback.clone());
            }
        }
    }
}

/// What the decode derives again from `edits`: the start of each such path,
/// and the field it holds. The write keeps the stored solid and curves, which
/// an edited value can contradict.
fn rederived(edits: &[Edit], places: &HashMap<String, usize>) -> Vec<(String, String)> {
    /// What a feature states of its operation.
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
            // Whether a body is there to join.
            Edit::Suppressed(_) => {
                let boolean = || ".output.boolean".to_owned();
                derived.extend([
                    ("design.features[".to_owned(), boolean()),
                    (configurations(), boolean()),
                ]);
            }
            // What a dimension of the stored curves measures.
            Edit::Parameter(_)
            | Edit::ConfigurationValue(..)
            | Edit::EntityGeometry(_)
            | Edit::SpatialEntityGeometry(_) => derived.extend([
                ("design.parameters[".to_owned(), ".display".to_owned()),
                ("design.sketch_constraints[".to_owned(), String::new()),
            ]),
            Edit::FeatureName(_) | Edit::ConfigurationName(_) | Edit::ActiveConfiguration(_) => {}
        }
    }
    derived
}

/// The start of each path to what the stored solid settles of the resized
/// feature at `place` of `stored`: its direction or axis, the span of a
/// revolve, and whether an operand of it stays unread.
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

/// The field of a configuration that holds the operation it states of the
/// feature at `place`.
fn overridden(place: &str) -> String {
    format!(".overrides.features.features#{place}.definition.operation")
}

/// `design` in the arenas a written part is compared in, with the place each
/// record has in its arena. An id holds the offset of its record's block, so
/// each id is replaced by the place of its record, and each other name of a
/// native record is removed.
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
                places.insert(id.to_owned(), place);
                names.insert(id.to_owned(), format!("{arena}#{place}"));
            }
        }
        arenas.insert(arena.to_owned(), Value::Array(records));
    }
    let mut canonical = Value::Object(arenas);
    rename(&mut canonical, &names);
    (canonical, places)
}

/// The runs of `id`, its numbers by value.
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

/// Whether the wire form of an expression is a literal's: neutral text with
/// no reference, or the text of a dimension with its display sign.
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
            // A literal's text states a value the parameter holds, in a unit
            // and with a display sign the stored text need not keep.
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
mod tests;
