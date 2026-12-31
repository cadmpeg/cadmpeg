// SPDX-License-Identifier: Apache-2.0
//! The record encoding (spec §19.2): a JSON record as typed properties below
//! one prefix, and its inverse.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Number, Value};

// resource-cap: MAX_DEPTH = 2
const MAX_DEPTH: usize = 128;

/// The value of one property.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Data {
    Bool(bool),
    Integer(i64),
    Unsigned(u64),
    Real(f64),
    Text(String),
    Bools(Vec<bool>),
    Integers(Vec<i64>),
    Reals(Vec<f64>),
    Texts(Vec<String>),
    /// A tuple of two or three reals.
    Vector(Vec<f64>),
    Vectors(usize, Vec<f64>),
    /// The value of a parameter and the path of the property that holds it.
    Driven(f64, String),
}

/// The `cadmpeg:` properties of one prim, and those that a reader took.
#[derive(Debug, Default)]
pub(crate) struct Held {
    values: BTreeMap<String, Data>,
    taken: RefCell<BTreeSet<String>>,
}

impl Held {
    pub(crate) fn insert(&mut self, name: &str, data: Data) {
        self.values.insert(name.to_owned(), data);
    }

    /// Reads the property `name`. A value that does not read stays untaken.
    pub(crate) fn take<'h, T>(
        &'h self,
        name: &str,
        read: impl FnOnce(&'h Data) -> Option<T>,
    ) -> Option<T> {
        let value = read(self.values.get(name)?)?;
        self.note(name);
        Some(value)
    }

    /// The value of the property `name`, which stays untaken.
    pub(crate) fn peek(&self, name: &str) -> Option<&Data> {
        self.values.get(name)
    }

    /// The text of the property `name`.
    pub(crate) fn text(&self, name: &str) -> Option<&str> {
        self.take(name, |data| match data {
            Data::Text(text) => Some(text.as_str()),
            _ => None,
        })
    }

    /// Notes that a reader took the property or relationship `name`.
    pub(crate) fn note(&self, name: &str) {
        self.taken.borrow_mut().insert(name.to_owned());
    }

    pub(crate) fn is_taken(&self, name: &str) -> bool {
        self.taken.borrow().contains(name)
    }

    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.values.keys().map(String::as_str)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Property {
    pub(crate) name: String,
    pub(crate) data: Data,
}

/// The part of a prim that a reference names, when it is not the prim.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Element {
    pub(crate) kind: String,
    pub(crate) index: Option<i64>,
}

/// A reference: the index of its prim in the relationship, and the part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Link {
    pub(crate) prim: i64,
    pub(crate) element: Option<Element>,
}

/// What an encoder asks about the texts of a record.
pub(crate) trait Targets {
    /// The reference that `text` is, when it is the identity of a record.
    fn link(&mut self, text: &str) -> Option<Link>;
    /// The value property that drives the number of parameter `id`.
    fn driver(&mut self, id: &str) -> Option<(f64, String)>;
}

/// What a decoder asks about the references of a record.
pub(crate) trait Sources {
    fn identity(&mut self, link: &Link) -> Result<String, String>;
    /// The identity of the parameter whose value property has path `path`.
    fn parameter(&mut self, path: &str) -> Result<String, String>;
}

/// The vector forms: the suffix and the fields of the structure.
const VECTORS: [(&str, &[&str]); 4] = [
    ("_xyz", &["x", "y", "z"]),
    ("_xyzw", &["x", "y", "z", "w"]),
    ("_xy", &["x", "y"]),
    ("_uv", &["u", "v"]),
];

fn camel(field: &str) -> Option<String> {
    let mut out = String::with_capacity(field.len());
    let mut upper = false;
    for (index, character) in field.chars().enumerate() {
        match character {
            'a'..='z' if upper => {
                out.push(character.to_ascii_uppercase());
                upper = false;
            }
            'a'..='z' => out.push(character),
            '0'..='9' if index > 0 && !upper => out.push(character),
            '_' if index > 0 && !upper => upper = true,
            _ => return None,
        }
    }
    (!upper && !out.is_empty()).then_some(out)
}

fn snake(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for character in name.chars() {
        if character.is_ascii_uppercase() {
            out.push('_');
            out.push(character.to_ascii_lowercase());
        } else {
            out.push(character);
        }
    }
    out
}

fn vector(value: &Map<String, Value>) -> Option<(&'static str, Vec<f64>)> {
    let (suffix, fields) = VECTORS.into_iter().find(|(_, fields)| {
        fields.len() == value.len() && fields.iter().all(|field| value.contains_key(*field))
    })?;
    let numbers = fields
        .iter()
        .map(|field| value.get(*field).filter(|field| field.is_f64())?.as_f64())
        .collect::<Option<_>>()?;
    Some((suffix, numbers))
}

/// Appends the properties of `value` below `name`.
pub(crate) fn encode(
    value: &Value,
    name: &str,
    targets: &mut dyn Targets,
    out: &mut Vec<Property>,
) {
    let mut put = |name: String, data| out.push(Property { name, data });
    match value {
        Value::Null => put(format!("{name}:_null"), Data::Bool(true)),
        Value::Bool(value) => put(name.to_owned(), Data::Bool(*value)),
        Value::Number(number) => put(name.to_owned(), self::number(number)),
        Value::String(text) => match targets.link(text) {
            Some(link) => encode_link(&link, name, out),
            None => put(name.to_owned(), Data::Text(text.clone())),
        },
        Value::Array(items) => encode_array(items, name, targets, out),
        Value::Object(fields) => encode_object(fields, name, targets, out),
    }
}

fn number(number: &Number) -> Data {
    if let Some(value) = number.as_i64() {
        Data::Integer(value)
    } else if let Some(value) = number.as_u64() {
        Data::Unsigned(value)
    } else {
        Data::Real(number.as_f64().unwrap_or(f64::NAN))
    }
}

fn encode_link(link: &Link, name: &str, out: &mut Vec<Property>) {
    out.push(Property {
        name: format!("{name}:_ref"),
        data: Data::Integer(link.prim),
    });
    if let Some(element) = &link.element {
        out.push(Property {
            name: format!("{name}:_element"),
            data: Data::Text(element.kind.clone()),
        });
        if let Some(index) = element.index {
            out.push(Property {
                name: format!("{name}:_index"),
                data: Data::Integer(index),
            });
        }
    }
}

fn encode_array(items: &[Value], name: &str, targets: &mut dyn Targets, out: &mut Vec<Property>) {
    if !items.is_empty() {
        let packed = if items.iter().all(Value::is_boolean) {
            Some(Data::Bools(
                items.iter().filter_map(Value::as_bool).collect(),
            ))
        } else if items.iter().all(Value::is_i64) {
            Some(Data::Integers(
                items.iter().filter_map(Value::as_i64).collect(),
            ))
        } else if items.iter().all(Value::is_f64) {
            Some(Data::Reals(
                items.iter().filter_map(Value::as_f64).collect(),
            ))
        } else if items.iter().all(|item| {
            item.as_str()
                .is_some_and(|text| targets.link(text).is_none())
        }) {
            Some(Data::Texts(
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
            ))
        } else {
            None
        };
        if let Some(data) = packed {
            out.push(Property {
                name: name.to_owned(),
                data,
            });
            return;
        }
        let vectors: Option<Vec<_>> = items
            .iter()
            .map(|item| item.as_object().and_then(vector))
            .collect();
        if let Some(vectors) = vectors {
            let suffix = vectors[0].0;
            if vectors.iter().all(|(held, _)| *held == suffix) {
                let width = vectors[0].1.len();
                out.push(Property {
                    name: format!("{name}:{suffix}"),
                    data: Data::Vectors(
                        width,
                        vectors.into_iter().flat_map(|(_, values)| values).collect(),
                    ),
                });
                return;
            }
        }
    }
    out.push(Property {
        name: format!("{name}:_count"),
        data: number(&Number::from(items.len())),
    });
    for (index, item) in items.iter().enumerate() {
        encode(item, &format!("{name}:_{index}"), targets, out);
    }
}

fn encode_object(
    fields: &Map<String, Value>,
    name: &str,
    targets: &mut dyn Targets,
    out: &mut Vec<Property>,
) {
    if fields.is_empty() {
        out.push(Property {
            name: format!("{name}:_empty"),
            data: Data::Bool(true),
        });
        return;
    }
    if let (2, Some("parameter"), Some(id)) = (
        fields.len(),
        fields.get("kind").and_then(Value::as_str),
        fields.get("value").and_then(Value::as_str),
    ) {
        if let Some((value, path)) = targets.driver(id) {
            out.push(Property {
                name: name.to_owned(),
                data: Data::Driven(value, path),
            });
            return;
        }
    }
    if let Some((suffix, numbers)) = vector(fields) {
        out.push(Property {
            name: format!("{name}:{suffix}"),
            data: Data::Vector(numbers),
        });
        return;
    }
    let names: Option<Vec<String>> = fields
        .keys()
        .map(|field| camel(field).filter(|name| snake(name) == **field))
        .collect();
    if let Some(names) = names.filter(|_| fields.keys().all(|key| targets.link(key).is_none())) {
        for (field, value) in names.iter().zip(fields.values()) {
            encode(value, &format!("{name}:{field}"), targets, out);
        }
        return;
    }
    let links: Option<Vec<Link>> = fields.keys().map(|key| targets.link(key)).collect();
    match links {
        Some(links) => {
            out.push(Property {
                name: format!("{name}:_keyRefs"),
                data: Data::Integers(links.iter().map(|link| link.prim).collect()),
            });
            if links.iter().any(|link| link.element.is_some()) {
                out.push(Property {
                    name: format!("{name}:_keyElements"),
                    data: Data::Texts(
                        links
                            .iter()
                            .map(|link| {
                                link.element
                                    .as_ref()
                                    .map(|element| element.kind.clone())
                                    .unwrap_or_default()
                            })
                            .collect(),
                    ),
                });
                out.push(Property {
                    name: format!("{name}:_keyIndices"),
                    data: Data::Integers(
                        links
                            .iter()
                            .map(|link| {
                                link.element
                                    .as_ref()
                                    .and_then(|element| element.index)
                                    .unwrap_or(-1)
                            })
                            .collect(),
                    ),
                });
            }
        }
        None => out.push(Property {
            name: format!("{name}:_keys"),
            data: Data::Texts(fields.keys().cloned().collect()),
        }),
    }
    for (index, value) in fields.values().enumerate() {
        encode(value, &format!("{name}:_{index}"), targets, out);
    }
}

#[derive(Debug, Default)]
struct Node {
    data: Option<Data>,
    fields: BTreeMap<String, Node>,
}

/// The record that `properties` hold, each named by its path below the
/// prefix. No property is an empty record.
pub(crate) fn decode(
    properties: impl IntoIterator<Item = Property>,
    sources: &mut dyn Sources,
) -> Result<Value, String> {
    let mut root = Node::default();
    for Property { name, data } in properties {
        let mut node = &mut root;
        for (depth, part) in name.split(':').enumerate() {
            if depth >= MAX_DEPTH {
                return Err(format!("{name} is nested past {MAX_DEPTH} levels"));
            }
            node = node.fields.entry(part.to_owned()).or_default();
        }
        node.data = Some(data);
    }
    if root.fields.is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    value(&root, "", sources)
}

fn real(value: f64) -> Result<Value, String> {
    Number::from_f64(value)
        .map(Value::Number)
        .ok_or_else(|| "a number is not finite".to_owned())
}

fn scalar(data: &Data, sources: &mut dyn Sources) -> Result<Value, String> {
    Ok(match data {
        Data::Bool(value) => Value::Bool(*value),
        Data::Integer(value) => Value::from(*value),
        Data::Unsigned(value) => Value::from(*value),
        Data::Real(value) => real(*value)?,
        Data::Text(text) => Value::String(text.clone()),
        Data::Bools(values) => values.iter().copied().map(Value::Bool).collect(),
        Data::Integers(values) => values.iter().copied().map(Value::from).collect(),
        Data::Reals(values) => Value::Array(
            values
                .iter()
                .map(|value| real(*value))
                .collect::<Result<_, _>>()?,
        ),
        Data::Texts(values) => values.iter().cloned().map(Value::String).collect(),
        Data::Vector(_) | Data::Vectors(..) => {
            return Err("a tuple has no field names".to_owned());
        }
        Data::Driven(_, path) => {
            let mut fields = Map::new();
            fields.insert("kind".to_owned(), Value::from("parameter"));
            fields.insert("value".to_owned(), Value::from(sources.parameter(path)?));
            Value::Object(fields)
        }
    })
}

fn structure(fields: &[&str], values: &[f64]) -> Result<Value, String> {
    if fields.len() != values.len() {
        return Err("a tuple has the wrong width".to_owned());
    }
    fields
        .iter()
        .zip(values)
        .map(|(field, value)| Ok(((*field).to_owned(), real(*value)?)))
        .collect::<Result<Map<_, _>, String>>()
        .map(Value::Object)
}

fn integer(node: &Node, field: &str) -> Option<i64> {
    match node.fields.get(field)?.data {
        Some(Data::Integer(value)) => Some(value),
        _ => None,
    }
}

fn item<'n>(node: &'n Node, name: &str, index: usize) -> Result<&'n Node, String> {
    node.fields
        .get(&format!("_{index}"))
        .ok_or_else(|| format!("{name} has no element {index}"))
}

fn value(node: &Node, name: &str, sources: &mut dyn Sources) -> Result<Value, String> {
    let fields = &node.fields;
    if let Some(data) = &node.data {
        if !fields.is_empty() {
            return Err(format!("{name} is both a value and a structure"));
        }
        return scalar(data, sources).map_err(|reason| format!("{name}: {reason}"));
    }
    if fields.contains_key("_null") {
        return Ok(Value::Null);
    }
    if fields.contains_key("_empty") {
        return Ok(Value::Object(Map::new()));
    }
    if fields.contains_key("_ref") {
        let prim = integer(node, "_ref").ok_or_else(|| format!("{name}:_ref is no integer"))?;
        let element = match fields.get("_element").map(|node| &node.data) {
            Some(Some(Data::Text(kind))) => Some(Element {
                kind: kind.clone(),
                index: integer(node, "_index"),
            }),
            _ => None,
        };
        return sources
            .identity(&Link { prim, element })
            .map(Value::String)
            .map_err(|reason| format!("{name}: {reason}"));
    }
    for (suffix, names) in VECTORS {
        match fields.get(suffix).and_then(|node| node.data.as_ref()) {
            Some(Data::Vector(values)) => return structure(names, values),
            Some(Data::Vectors(width, values)) if *width == names.len() => {
                return values
                    .chunks_exact(*width)
                    .map(|values| structure(names, values))
                    .collect::<Result<_, _>>()
                    .map(Value::Array);
            }
            Some(_) => return Err(format!("{name}:{suffix} has the wrong type")),
            None => {}
        }
    }
    if fields.contains_key("_count") {
        let count = integer(node, "_count")
            .and_then(|count| usize::try_from(count).ok())
            .filter(|count| Some(*count) == fields.len().checked_sub(1))
            .ok_or_else(|| format!("{name}:_count is not the number of its elements"))?;
        return (0..count)
            .map(|index| {
                value(
                    item(node, name, index)?,
                    &format!("{name}:_{index}"),
                    sources,
                )
            })
            .collect::<Result<_, _>>()
            .map(Value::Array);
    }
    if let Some(keys) = keys(node, name, sources)? {
        return keys
            .into_iter()
            .enumerate()
            .map(|(index, key)| {
                let value = value(
                    item(node, name, index)?,
                    &format!("{name}:_{index}"),
                    sources,
                )?;
                Ok((key, value))
            })
            .collect::<Result<Map<_, _>, String>>()
            .map(Value::Object);
    }
    fields
        .iter()
        .map(|(field, held)| {
            Ok((
                snake(field),
                value(held, &format!("{name}:{field}"), sources)?,
            ))
        })
        .collect::<Result<Map<_, _>, String>>()
        .map(Value::Object)
}

fn keys(node: &Node, name: &str, sources: &mut dyn Sources) -> Result<Option<Vec<String>>, String> {
    let data = |field: &str| node.fields.get(field).and_then(|node| node.data.as_ref());
    if let Some(Data::Texts(keys)) = data("_keys") {
        return Ok(Some(keys.clone()));
    }
    let Some(Data::Integers(prims)) = data("_keyRefs") else {
        return Ok(None);
    };
    let kinds = match data("_keyElements") {
        Some(Data::Texts(kinds)) => kinds.as_slice(),
        _ => &[],
    };
    let indices = match data("_keyIndices") {
        Some(Data::Integers(indices)) => indices.as_slice(),
        _ => &[],
    };
    prims
        .iter()
        .enumerate()
        .map(|(at, prim)| {
            let element = kinds
                .get(at)
                .filter(|kind| !kind.is_empty())
                .map(|kind| Element {
                    kind: kind.clone(),
                    index: indices.get(at).copied().filter(|index| *index >= 0),
                });
            sources
                .identity(&Link {
                    prim: *prim,
                    element,
                })
                .map_err(|reason| format!("{name}: {reason}"))
        })
        .collect::<Result<_, _>>()
        .map(Some)
}

#[cfg(test)]
mod tests;
