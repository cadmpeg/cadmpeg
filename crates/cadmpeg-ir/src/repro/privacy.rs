// SPDX-License-Identifier: Apache-2.0
//! Privacy projection of fragment records.
use super::{record, rows};
use crate::native::privacy::{code_units, payload_bytes, NativeFields, RecordFields};
use crate::string_values::string_values;
use cadmpeg_core::text::is_guid_hyphenated;
use cadmpeg_core::CodecError;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Tokens {
    strings: BTreeSet<String>,
    fields: BTreeSet<String>,
    codec_names: BTreeSet<String>,
}

pub(super) fn strip(
    mut value: Value,
    roots: Vec<String>,
    native_fields: &NativeFields,
    lexical: &BTreeMap<String, String>,
    source_codec: Option<&str>,
) -> Result<(Value, Vec<String>), CodecError> {
    let tokens = tokens(&value)?;
    let mut replacements = lexical.clone();
    let mut scopes = BTreeMap::new();
    let mut row_ids: Vec<String> = rows(&value)
        .iter()
        .filter_map(|row| record(&value, row)["id"].as_str().map(str::to_owned))
        .chain(roots.iter().cloned())
        .collect();
    let mut named = Vec::new();
    string_values(&value, &mut |text| {
        if crate::ids::is_valid_identity(text) {
            named.push(text.to_owned());
        }
    })?;
    row_ids.extend(named.into_iter().rev());
    for (index, id) in row_ids.iter().enumerate() {
        {
            let parts: Vec<&str> = id.splitn(3, ':').collect();
            if let [codec, scope, tail] = parts.as_slice() {
                let scope_index = scopes.len();
                let new_scope = scopes.entry((*scope).to_owned()).or_insert_with(|| {
                    lexical
                        .get(*scope)
                        .cloned()
                        .unwrap_or_else(|| format!("repro{scope_index}"))
                });
                let (_, key) = tail
                    .split_once('#')
                    .ok_or_else(|| CodecError::InvalidInput("root identity has no key".into()))?;
                let key = if key
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || matches!(byte, b':' | b'-' | b'_' | b'+'))
                {
                    key.to_owned()
                } else {
                    format!("record{index}")
                };
                let kind = super::signature::entity_kind(id);
                let codec = if codec
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                {
                    *codec
                } else {
                    "cadir"
                };
                replacements.insert(id.to_owned(), format!("{codec}:{new_scope}:{kind}#{key}"));
            }
        }
    }
    let roots = roots
        .into_iter()
        .map(|id| {
            replacements
                .get(&id)
                .cloned()
                .ok_or_else(|| CodecError::InvalidInput("related root does not resolve".into()))
        })
        .collect::<Result<_, _>>()?;
    replacements.extend(scopes);
    if let (Some(source), Some(codec)) = (value.get_mut("source"), source_codec) {
        *source = cadmpeg_core::json!({"identity": {"kind": "unclassified", "format": codec}, "attributes": {}});
    }
    let empty = RecordFields::default();
    if let Some(native) = value.get_mut("native").and_then(Value::as_object_mut) {
        for namespace in native.values_mut().filter_map(Value::as_object_mut) {
            for records in namespace.values_mut().filter_map(Value::as_array_mut) {
                for record in records {
                    let original = record["id"].as_str().unwrap_or_default();
                    let fields = native_fields.get(original).unwrap_or(&empty);
                    sanitize_native(record, "", "", false, fields, &mut replacements);
                }
            }
        }
    }
    let native = value
        .as_object_mut()
        .and_then(|object| object.remove("native"));
    sanitize(&mut value, "", "", false, &tokens, &mut replacements);
    if let (Some(native), Some(object)) = (native, value.as_object_mut()) {
        object.insert("native".into(), native);
    }
    Ok((value, roots))
}

fn tokens(value: &Value) -> Result<Tokens, CodecError> {
    static SCHEMA: std::sync::OnceLock<Result<Value, String>> = std::sync::OnceLock::new();
    let schema = SCHEMA
        .get_or_init(|| {
            serde_json::from_str(crate::CADIR_JSON_SCHEMA).map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(CodecError::malformed)?;
    let mut tokens = Tokens::default();
    collect_tokens(schema, schema, value, "", &mut BTreeSet::new(), &mut tokens);
    Ok(tokens)
}

fn applies(schema: &Value, value: &Value) -> bool {
    if let Some(constant) = schema.get("const") {
        return constant == value;
    }
    if let Some(required) = schema["required"].as_array() {
        if required
            .iter()
            .filter_map(Value::as_str)
            .any(|key| value.get(key).is_none())
        {
            return false;
        }
    }
    if let (Some(properties), Some(object)) = (schema["properties"].as_object(), value.as_object())
    {
        for (key, child) in properties {
            if let (Some(constant), Some(actual)) = (child.get("const"), object.get(key)) {
                if constant != actual {
                    return false;
                }
            }
        }
    }
    true
}

fn collect_tokens(
    root: &Value,
    schema: &Value,
    value: &Value,
    path: &str,
    seen: &mut BTreeSet<(String, String)>,
    tokens: &mut Tokens,
) {
    if !applies(schema, value) {
        return;
    }
    if let Some(reference) = schema["$ref"].as_str() {
        if reference.ends_with("/CodecName") && value.is_string() {
            tokens.codec_names.insert(path.into());
        }
        if seen.insert((path.into(), reference.into())) {
            if let Some(target) = reference
                .strip_prefix('#')
                .and_then(|pointer| root.pointer(pointer))
            {
                collect_tokens(root, target, value, path, seen, tokens);
            }
        }
    }
    for union in ["oneOf", "anyOf", "allOf"] {
        if let Some(branches) = schema[union].as_array() {
            for branch in branches {
                collect_tokens(root, branch, value, path, seen, tokens);
            }
        }
    }
    if value.is_string()
        && (schema.get("const") == Some(value)
            || schema["enum"]
                .as_array()
                .is_some_and(|values| values.contains(value)))
    {
        tokens.strings.insert(path.into());
    }
    if let Some(object) = value.as_object() {
        for (key, value) in object {
            if schema["properties"].get(key).is_some() {
                let key = key.replace('~', "~0").replace('/', "~1");
                tokens.fields.insert(format!("{path}/{key}"));
            }
            let child = schema["properties"]
                .get(key)
                .or_else(|| schema.get("additionalProperties"));
            if let Some(child) = child {
                let key = key.replace('~', "~0").replace('/', "~1");
                collect_tokens(root, child, value, &format!("{path}/{key}"), seen, tokens);
            }
        }
    }
    if let Some(array) = value.as_array() {
        for (index, value) in array.iter().enumerate() {
            let child = schema["prefixItems"]
                .get(index)
                .or_else(|| schema.get("items"));
            if let Some(child) = child {
                collect_tokens(root, child, value, &format!("{path}/{index}"), seen, tokens);
            }
        }
    }
}

fn private_field(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    key.contains("name")
        || key.ends_with("_properties")
        || key.ends_with("_content")
        || key.contains("path")
        || key.contains("text")
        || key.contains("label")
        || key.contains("description")
        || key.contains("comment")
        || key.contains("title")
        || key.contains("author")
        || key.contains("uri")
        || matches!(
            key.as_str(),
            "metadata"
                | "attributes"
                | "properties"
                | "expression"
                | "formula"
                | "content"
                | "contents"
                | "member"
                | "font_family"
        )
}

fn sanitize(
    value: &mut Value,
    path: &str,
    key: &str,
    private: bool,
    tokens: &Tokens,
    replacements: &mut BTreeMap<String, String>,
) {
    let private = private || private_field(key);
    match value {
        Value::String(text) => {
            if text.is_empty()
                || tokens.strings.contains(path)
                || (key == "ir_version" && text == crate::document::IR_VERSION)
                || (key == "format" && crate::design::names::CodecId::new(text.as_str()).is_some())
            {
                return;
            }
            let codec = tokens
                .codec_names
                .contains(path)
                .then(|| text.split_once(':').map(|(codec, _)| codec.to_owned()))
                .flatten();
            let replacement = stand_in(text, "redacted", replacements);
            *text = match codec {
                Some(codec) if !replacement.starts_with(&format!("{codec}:")) => {
                    format!("{codec}:{replacement}")
                }
                _ => replacement,
            };
        }
        Value::Array(values) => {
            if private {
                clear_spelled_text(values);
            }
            for (index, value) in values.iter_mut().enumerate() {
                sanitize(
                    value,
                    &format!("{path}/{index}"),
                    key,
                    private,
                    tokens,
                    replacements,
                );
            }
        }
        Value::Object(values) => {
            if private {
                let old = std::mem::take(values);
                for (field, mut value) in old {
                    let pointer = field.replace('~', "~0").replace('/', "~1");
                    let field_path = format!("{path}/{pointer}");
                    sanitize(&mut value, &field_path, &field, true, tokens, replacements);
                    let replacement = if tokens.fields.contains(&field_path) {
                        field
                    } else {
                        stand_in(&field, "key", replacements)
                    };
                    values.insert(replacement, value);
                }
            } else {
                for (field, value) in values.iter_mut() {
                    let pointer = field.replace('~', "~0").replace('/', "~1");
                    sanitize(
                        value,
                        &format!("{path}/{pointer}"),
                        field,
                        false,
                        tokens,
                        replacements,
                    );
                }
            }
        }
        _ => {}
    }
}

fn sanitize_native(
    value: &mut Value,
    path: &str,
    key: &str,
    private: bool,
    fields: &RecordFields,
    replacements: &mut BTreeMap<String, String>,
) {
    let private = private || private_field(key);
    match value {
        Value::String(text) if fields.payloads.contains(path) => {
            if private || holds_text(payload_bytes(text)) {
                *text = "0".repeat(text.len());
            }
        }
        Value::Array(values) if fields.payloads.contains(path) => {
            if private {
                values.fill(0.into());
            } else {
                clear_spelled_text(values);
            }
        }
        Value::String(text) => {
            if crate::ids::is_valid_identity(text)
                || matches!(
                    key,
                    "stream" | "source_namespace" | "blob_name" | "source_brep"
                )
            {
                if let Some(replacement) = replacements.get(text) {
                    *text = replacement.clone();
                    return;
                }
            }
            if text.is_empty()
                || (!private
                    && (fields.tokens.contains(path)
                        || text.bytes().all(|byte| byte.is_ascii_digit())
                        || is_guid_hyphenated(text)))
            {
                return;
            }
            if is_guid_hyphenated(text) {
                let ordinal = replacements.len();
                replacements
                    .entry(text.clone())
                    .or_insert_with(|| format!("00000000-0000-0000-0000-{ordinal:012x}"));
            }
            *text = stand_in(text, "redacted", replacements);
        }
        Value::Array(values) => {
            for (index, value) in values.iter_mut().enumerate() {
                sanitize_native(
                    value,
                    &format!("{path}/{index}"),
                    key,
                    private,
                    fields,
                    replacements,
                );
            }
        }
        Value::Object(values) => {
            if matches!(key, "metadata" | "attributes" | "properties")
                || key.ends_with("_properties")
            {
                let old = std::mem::take(values);
                for (field, mut value) in old {
                    let pointer = field.replace('~', "~0").replace('/', "~1");
                    sanitize_native(
                        &mut value,
                        &format!("{path}/{pointer}"),
                        &field,
                        true,
                        fields,
                        replacements,
                    );
                    values.insert(stand_in(&field, "key", replacements), value);
                }
                return;
            }
            let spelled = spelled_members(values);
            for (field, value) in values.iter_mut() {
                let pointer = field.replace('~', "~0").replace('/', "~1");
                sanitize_native(
                    value,
                    &format!("{path}/{pointer}"),
                    field,
                    private,
                    fields,
                    replacements,
                );
            }
            for (lane, text) in spelled {
                let units = values[&text].as_str().unwrap_or_default().encode_utf16();
                values[&lane] = units.map(Value::from).collect();
            }
        }
        _ => {}
    }
}

/// The replacement of the private `text`, one per text and different for each.
fn stand_in(text: &str, prefix: &str, replacements: &mut BTreeMap<String, String>) -> String {
    let ordinal = replacements.len();
    replacements
        .entry(text.to_owned())
        .or_insert_with(|| format!("{prefix}{ordinal}"))
        .clone()
}

/// The members of a record that are the code units of another member, with the
/// name of that member.
fn spelled_members(record: &serde_json::Map<String, Value>) -> Vec<(String, String)> {
    record
        .iter()
        .filter_map(|(lane, value)| {
            let spelled = String::from_utf16(&code_units(value.as_array()?)?).ok()?;
            let (text, _) = record
                .iter()
                .find(|(_, value)| value.as_str() == Some(&spelled))?;
            Some((lane.clone(), text.clone()))
        })
        .collect()
}

/// Sets the numbers of `values` to zero when they spell text as bytes or as
/// UTF-16 code units.
fn clear_spelled_text(values: &mut [Value]) {
    let units: Vec<u16> = values
        .iter_mut()
        .map(|value| {
            integer(value)
                .and_then(|unit| u16::try_from(unit.as_u64()?).ok())
                .unwrap_or_default()
        })
        .collect();
    let narrow: Option<Vec<u8>> = units.iter().map(|&unit| u8::try_from(unit).ok()).collect();
    let text = narrow.unwrap_or_else(|| units.iter().flat_map(|unit| unit.to_le_bytes()).collect());
    if holds_text(text) {
        for number in values.iter_mut().filter_map(integer) {
            *number = 0.into();
        }
    }
}

/// The number of an array element, stored plainly or as an integer attribute.
fn integer(value: &mut Value) -> Option<&mut Value> {
    if value["kind"] == "integer" {
        value.get_mut("value")
    } else {
        Some(value).filter(|value| value.is_number())
    }
}

/// Whether `bytes` can hold text other than GUIDs: three adjacent letters or
/// digits, one of them a letter, in ASCII, UTF-8, an old code page or UTF-16LE.
fn holds_text(mut bytes: Vec<u8>) -> bool {
    clear_guids(&mut bytes);
    let (mut run, mut letter, mut lead) = (0, false, false);
    for &byte in &bytes {
        let high = !byte.is_ascii();
        if high || byte.is_ascii_alphanumeric() || (lead && matches!(byte, 0x40..=0x7e)) {
            run += 1;
            letter |= !byte.is_ascii_digit();
        } else {
            (run, letter) = (0, false);
        }
        if run >= 3 && letter {
            return true;
        }
        lead = high;
    }
    [0, 1].into_iter().any(|from| {
        let units = bytes
            .get(from..)
            .unwrap_or_default()
            .chunks_exact(2)
            // endian-exception: reconstructed-scalar
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]));
        char::decode_utf16(units)
            .map(|unit| unit.unwrap_or('\0'))
            .collect::<String>()
            .split(|unit: char| !unit.is_alphanumeric())
            .any(|word| word.chars().nth(2).is_some() && word.chars().any(char::is_alphabetic))
    })
}

/// Clears each hyphenated GUID that `bytes` holds as ASCII or as UTF-16LE.
fn clear_guids(bytes: &mut [u8]) {
    const LENGTH: usize = 36;
    for width in [1, 2] {
        let mut at = 0;
        while let Some(window) = bytes.get_mut(at..at + width * LENGTH) {
            let guid = window[8 * width] == b'-' && {
                let text: String = window
                    .chunks_exact(width)
                    .map(|unit| match unit {
                        [byte] | [byte, 0] => char::from(*byte),
                        _ => '\0',
                    })
                    .collect();
                is_guid_hyphenated(&text)
            };
            if guid {
                window.fill(0);
                at += width * LENGTH;
            } else {
                at += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests;
