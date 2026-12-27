// SPDX-License-Identifier: Apache-2.0
//! Keys of `Shapr3D` sketch rows and identities of sketch entities and constraints.

use cadmpeg_core::text::lower_hex;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId};
use cadmpeg_ir::identity_component;
use cadmpeg_ir::ids::IdentityKey;

use crate::ids::{design_namespace, safe_identity_key};
use crate::sqlite::SqliteValue;

pub(super) fn raw_value_key(value: &SqliteValue<'_>) -> Option<String> {
    match value {
        SqliteValue::Int(number) => Some(number.to_string()),
        SqliteValue::Text(text) => non_empty_key(text.as_ref()),
        SqliteValue::Blob(bytes) => {
            if bytes.is_empty() {
                return None;
            }
            if let Ok(text) = std::str::from_utf8(bytes.as_ref()) {
                if let Some(key) = non_empty_key(text) {
                    return Some(key);
                }
            }
            Some(lower_hex(bytes.as_ref()))
        }
        SqliteValue::Float(_) | SqliteValue::Null => None,
    }
}

pub(super) fn json_id_key(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Number(number) => number
            .as_i64()
            .map(|n| n.to_string())
            .or_else(|| number.as_u64().map(|n| n.to_string())),
        serde_json::Value::String(text) => non_empty_key(text),
        _ => None,
    }
}

/// The id that the field `field` of a JSON object holds.
pub(super) fn field_id_key(
    obj: &serde_json::Map<String, serde_json::Value>,
    field: &str,
) -> Option<String> {
    obj.get(field).and_then(json_id_key)
}

fn non_empty_key(text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    if text
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Some(text.to_owned());
    }
    Some(format!("x{}", lower_hex(text.as_bytes())))
}

fn tagged_key(controller_key: &str, tag: &str, key: &str) -> IdentityKey {
    safe_identity_key(&format!("{controller_key}-{tag}-{key}"))
}

pub(super) fn entity_id(controller_key: &str, tag: &str, key: &str) -> SketchEntityId {
    let ns = design_namespace(&identity_component!("sketch-entity"));
    SketchEntityId::compose(&ns, tagged_key(controller_key, tag, key))
}

pub(super) fn constraint_id(controller_key: &str, tag: &str, key: &str) -> SketchConstraintId {
    let ns = design_namespace(&identity_component!("sketch-constraint"));
    SketchConstraintId::compose(&ns, tagged_key(controller_key, tag, key))
}
