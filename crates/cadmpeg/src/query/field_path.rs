// SPDX-License-Identifier: Apache-2.0
//! Dotted field paths of a record: the values a path reaches, the values as
//! keys, and the check that a path reaches a value.

use std::collections::BTreeSet;
use std::str::FromStr;

use anyhow::{bail, Result};
use serde_json::Value;

/// Dotted object-key path (`kind`, `surface.kind`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FieldPath(String);

impl FieldPath {
    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for FieldPath {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        reject_empty_segment(text)?;
        Ok(Self(text.to_owned()))
    }
}

fn reject_empty_segment(path: &str) -> Result<(), String> {
    if path.is_empty() || path.split('.').any(str::is_empty) {
        return Err(format!(
            "field path {path:?} has an empty segment; use a dotted object-key path \
             such as kind or surface.kind"
        ));
    }
    Ok(())
}

/// The values at a dotted path.
///
/// An array on the way fans out over its elements, so `members.kind` reaches
/// the `kind` of every object in `members`. `query schema file` prints paths in
/// this spelling.
pub(super) enum Reached<'a> {
    /// The path crosses no array: the value, or `None` when a key is absent.
    One(Option<&'a Value>),
    /// The path crosses an array: every value it reaches, in record order.
    Many(Vec<&'a Value>),
}

impl<'a> Reached<'a> {
    pub(super) fn values(&self) -> &[&'a Value] {
        match self {
            Self::One(value) => value.as_slice(),
            Self::Many(values) => values,
        }
    }
}

pub(super) fn reach<'a>(value: &'a Value, path: &str) -> Reached<'a> {
    let mut nodes = vec![value];
    let mut crossed = false;
    for key in path.split('.') {
        let mut next = Vec::new();
        for node in nodes {
            step(node, key, &mut next, &mut crossed);
        }
        nodes = next;
    }
    if crossed {
        Reached::Many(nodes)
    } else {
        Reached::One(nodes.first().copied())
    }
}

fn step<'a>(node: &'a Value, key: &str, out: &mut Vec<&'a Value>, crossed: &mut bool) {
    match node {
        Value::Object(map) => out.extend(map.get(key)),
        Value::Array(items) => {
            *crossed = true;
            for item in items {
                step(item, key, out, crossed);
            }
        }
        _ => {}
    }
}

/// The integer a number states, also when it is written as a float (`1.0`, `1e2`).
fn exact_integer(number: &serde_json::Number) -> Option<i128> {
    if let Some(value) = number.as_i64() {
        return Some(i128::from(value));
    }
    if let Some(value) = number.as_u64() {
        return Some(i128::from(value));
    }
    let float = number.as_f64()?;
    if float.fract() != 0.0 {
        return None;
    }
    cadmpeg_core::convert::truncate_f64_to_i128(float)
}

/// Whether two numbers are equal, whatever their written form.
pub(super) fn numbers_equal(left: &serde_json::Number, right: &serde_json::Number) -> bool {
    match (exact_integer(left), exact_integer(right)) {
        (Some(left), Some(right)) => left == right,
        _ => match (left.as_f64(), right.as_f64()) {
            (Some(left), Some(right)) => left.is_finite() && right.is_finite() && left == right,
            _ => false,
        },
    }
}

/// A value as a key to group or join on. Numbers of one value are one key,
/// so `1` and `1.0` are equal; a text and a number never are.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum ValueKey {
    /// The path reaches no value.
    Missing,
    Null,
    Bool(bool),
    Int(i128),
    /// The bits of a number that states no integer.
    Float(u64),
    String(String),
    Array,
    Object,
}

impl ValueKey {
    pub(super) fn of(value: &Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(value) => Self::Bool(*value),
            Value::Number(number) => exact_integer(number).map_or_else(
                || Self::Float(number.as_f64().map_or(0, f64::to_bits)),
                Self::Int,
            ),
            Value::String(text) => Self::String(text.clone()),
            Value::Array(_) => Self::Array,
            Value::Object(_) => Self::Object,
        }
    }

    /// The key as a table shows it.
    pub(super) fn text(&self) -> String {
        match self {
            Self::Missing => "<missing>".to_owned(),
            Self::Null => "null".to_owned(),
            Self::Bool(value) => value.to_string(),
            Self::Int(value) => value.to_string(),
            Self::Float(bits) => Value::from(f64::from_bits(*bits)).to_string(),
            Self::String(text) => text.clone(),
            Self::Array => "<array>".to_owned(),
            Self::Object => "<object>".to_owned(),
        }
    }
}

/// The keys of the plain values at `path`, each item of a list a value of its
/// own. A missing field, a null and an object have none.
pub(super) fn keys_at(record: &Value, path: &str) -> BTreeSet<ValueKey> {
    let mut keys = BTreeSet::new();
    let mut open = reach(record, path).values().to_vec();
    while let Some(value) = open.pop() {
        match value {
            Value::Array(items) => open.extend(items),
            Value::Null | Value::Object(_) => {}
            Value::Bool(_) | Value::Number(_) | Value::String(_) => {
                keys.insert(ValueKey::of(value));
            }
        }
    }
    keys
}

/// Whether each field path reaches a value in at least one record of an arena.
pub(super) struct PathCheck<'p> {
    paths: Vec<&'p str>,
    seen: Vec<bool>,
    parent_keys: Vec<BTreeSet<String>>,
    records: u64,
}

impl<'p> PathCheck<'p> {
    pub(super) fn new(paths: impl IntoIterator<Item = &'p str>) -> Self {
        let paths: Vec<&str> = paths.into_iter().collect();
        Self {
            seen: vec![false; paths.len()],
            parent_keys: vec![BTreeSet::new(); paths.len()],
            paths,
            records: 0,
        }
    }

    pub(super) fn observe(&mut self, record: &Value) {
        self.records += 1;
        for ((path, seen), keys) in self
            .paths
            .iter()
            .zip(&mut self.seen)
            .zip(&mut self.parent_keys)
        {
            if *seen {
                continue;
            }
            if reach(record, path).values().is_empty() {
                let parents = match path.rsplit_once('.') {
                    Some((parent, _)) => reach(record, parent).values().to_vec(),
                    None => vec![record],
                };
                for map in parents.iter().filter_map(|node| node.as_object()) {
                    keys.extend(map.keys().cloned());
                }
            } else {
                *seen = true;
            }
        }
    }

    /// Refuses a path that reaches no value in any record. An empty arena
    /// refuses nothing.
    pub(super) fn finish(&self, arena: &str) -> Result<()> {
        if self.records == 0 {
            return Ok(());
        }
        let mut parts = Vec::new();
        for ((path, seen), keys) in self.paths.iter().zip(&self.seen).zip(&self.parent_keys) {
            if *seen {
                continue;
            }
            let observed = if keys.is_empty() {
                "; its parent path reaches no object".to_owned()
            } else {
                format!(
                    "; observed fields: {}",
                    keys.iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            parts.push(format!(
                "field path {path:?} reaches no value in any of the {} records of {arena}{observed}",
                self.records
            ));
        }
        if parts.is_empty() {
            return Ok(());
        }
        parts.push(LIST_FIELDS_HINT.to_owned());
        bail!("{}", parts.join("\n"))
    }
}

pub(super) const LIST_FIELDS_HINT: &str =
    "list fields with `cadmpeg query schema file FILE ARENA` \
     (native records) or `cadmpeg query schema types <home>.<arena>` (IR types)";

#[cfg(test)]
mod tests {
    use cadmpeg_core::json;

    use super::{keys_at, ValueKey};

    #[test]
    fn numbers_of_one_value_are_one_key_and_other_kinds_are_apart() {
        let one = ValueKey::of(&json!(1));
        assert_eq!(ValueKey::of(&json!(1.0)), one);
        for other in [json!(1.5), json!("1"), json!(true)] {
            assert_ne!(ValueKey::of(&other), one, "{other}");
        }
    }

    #[test]
    fn a_path_gives_the_plain_values_of_every_list_it_meets() {
        let record = json!({"uses": [{"ids": ["b", ["a"]]}, {"ids": "c"}, {"ids": null}, {}]});
        let keys = keys_at(&record, "uses.ids");
        assert_eq!(
            keys.iter().map(ValueKey::text).collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        assert!(keys_at(&record, "uses").is_empty());
    }
}
