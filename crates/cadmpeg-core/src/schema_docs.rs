// SPDX-License-Identifier: Apache-2.0
//! Finds the parts of a generated JSON Schema that carry no description.
//!
//! The `JsonSchema` derive writes each doc comment as a `description`. The
//! schema tests of the crates that publish a schema run [`check_descriptions`]
//! on their root types, so an undocumented wire member fails a test.

use serde_json::{Map, Value};

/// The JSON pointer of each undocumented part of `schema`.
///
/// The root, each definition, each named property, and each union variant need
/// a `description` that is not blank. These need none:
///
/// - a `const` property, which is the tag of a variant;
/// - the `value` property beside the tag of a documented variant, which serde
///   adds for `content = "value"`;
/// - a union of `null` and one schema, which is an `Option`;
/// - the key pattern of a map.
///
/// The derive writes the undocumented unit variants of an enum as one `enum`
/// list, so each name in such a list is a variant without a description.
#[must_use]
pub fn check_descriptions(schema: &Value) -> Vec<String> {
    let mut undocumented = Vec::new();
    require_description(schema, "#", &mut undocumented);
    visit(schema, "#", &mut undocumented);
    undocumented
}

fn has_description(schema: &Value) -> bool {
    schema
        .get("description")
        .and_then(Value::as_str)
        .is_some_and(|text| !text.trim().is_empty())
}

fn require_description(schema: &Value, path: &str, undocumented: &mut Vec<String>) {
    if !has_description(schema) {
        undocumented.push(path.to_owned());
    }
}

fn child(path: &str, keyword: &str, name: &str) -> String {
    let name = name.replace('~', "~0").replace('/', "~1");
    format!("{path}/{keyword}/{name}")
}

fn visit(schema: &Value, path: &str, undocumented: &mut Vec<String>) {
    let Value::Object(schema_object) = schema else {
        return;
    };
    for (keyword, value) in schema_object {
        match (keyword.as_str(), value) {
            ("properties", Value::Object(properties)) => {
                let wraps_value = has_description(schema) && is_tag_and_value(properties);
                for (name, property) in properties {
                    let path = child(path, keyword, name);
                    if !is_tag(property) && !wraps_value {
                        require_description(property, &path, undocumented);
                    }
                    visit(property, &path, undocumented);
                }
            }
            ("$defs" | "definitions", Value::Object(definitions)) => {
                for (name, definition) in definitions {
                    let path = child(path, keyword, name);
                    require_description(definition, &path, undocumented);
                    visit(definition, &path, undocumented);
                }
            }
            ("patternProperties", Value::Object(patterns)) => {
                for (pattern, values) in patterns {
                    visit(values, &child(path, keyword, pattern), undocumented);
                }
            }
            ("oneOf" | "anyOf", Value::Array(branches)) => {
                let variants = branches.iter().filter(|branch| !is_null(branch)).count();
                let is_option = variants == 1 && branches.len() == 2;
                for (index, branch) in branches.iter().enumerate() {
                    let path = child(path, keyword, &index.to_string());
                    if !is_option && !is_null(branch) {
                        require_description(branch, &path, undocumented);
                    }
                    visit(branch, &path, undocumented);
                }
            }
            ("enum", Value::Array(names)) => {
                for (index, name) in names.iter().enumerate() {
                    if !name.is_null() {
                        undocumented.push(child(path, keyword, &index.to_string()));
                    }
                }
            }
            ("allOf" | "prefixItems" | "items", Value::Array(schemas)) => {
                for (index, schema) in schemas.iter().enumerate() {
                    visit(
                        schema,
                        &child(path, keyword, &index.to_string()),
                        undocumented,
                    );
                }
            }
            ("items" | "additionalProperties" | "not" | "if" | "then" | "else", schema) => {
                visit(schema, &format!("{path}/{keyword}"), undocumented);
            }
            _ => {}
        }
    }
}

fn is_null(schema: &Value) -> bool {
    schema.get("type").and_then(Value::as_str) == Some("null")
}

fn is_tag(property: &Value) -> bool {
    property.get("const").is_some()
}

/// Whether the properties are one tag and the `value` content key.
fn is_tag_and_value(properties: &Map<String, Value>) -> bool {
    properties.len() == 2
        && properties.get("value").is_some_and(|value| !is_tag(value))
        && properties.values().any(is_tag)
}

#[cfg(test)]
mod tests;
