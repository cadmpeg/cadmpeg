// SPDX-License-Identifier: Apache-2.0
//! Deterministic identities for `Shapr3D` sketches, entities, constraints, and datums.

use cadmpeg_ir::codec::FormatId;
use cadmpeg_ir::design::ids::{
    ContainerId, FeatureId, SketchConstraintId, SketchEntityId, SketchId,
};
use cadmpeg_ir::ids::{
    Identity, IdentityComponent, IdentityKey, IdentityNamespace, ProductDefinitionId,
};
use cadmpeg_ir::{identity_component, identity_key};

use crate::sqlite::SqliteValue;

const FORMAT: FormatId = cadmpeg_ir::format_id!(crate::dialect::registry_ids::FORMAT);
const SCOPE_DESIGN: IdentityComponent = identity_component!("design");
const SCOPE_MODEL: IdentityComponent = identity_component!("model");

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
            Some(hex_encode(bytes.as_ref()))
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
    Some(format!("x{}", hex_encode(text.as_bytes())))
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let cap = bytes.len().checked_mul(2).unwrap_or(bytes.len());
    let mut out = String::with_capacity(cap);
    for &byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

fn safe_identity_key(raw: &str) -> IdentityKey {
    if let Ok(key) = IdentityKey::try_new(raw) {
        return key;
    }
    let encoded = format!("x{}", hex_encode(raw.as_bytes()));
    IdentityKey::try_new(encoded).unwrap_or_else(|_| identity_key!("item"))
}

pub(super) fn root_definition_id() -> ProductDefinitionId {
    let ns = IdentityNamespace::from_components(
        FORMAT,
        &SCOPE_MODEL,
        &identity_component!("product-definition"),
    );
    ProductDefinitionId::compose(&ns, identity_key!("part"))
}

pub(super) fn sketches_container_id() -> ContainerId {
    let ns = IdentityNamespace::from_components(
        FORMAT,
        &SCOPE_DESIGN,
        &identity_component!("container"),
    );
    ContainerId::from(Identity::compose(&ns, identity_key!("sketches")))
}

pub(super) fn datums_container_id() -> ContainerId {
    let ns = IdentityNamespace::from_components(
        FORMAT,
        &SCOPE_DESIGN,
        &identity_component!("container"),
    );
    ContainerId::from(Identity::compose(&ns, identity_key!("datums")))
}

pub(super) fn sketch_id(controller_key: &str) -> SketchId {
    let ns =
        IdentityNamespace::from_components(FORMAT, &SCOPE_DESIGN, &identity_component!("sketch"));
    SketchId::compose(&ns, safe_identity_key(controller_key))
}

pub(super) fn sketch_feature_id(controller_key: &str) -> FeatureId {
    let ns =
        IdentityNamespace::from_components(FORMAT, &SCOPE_DESIGN, &identity_component!("feature"));
    FeatureId::compose(&ns, safe_identity_key(&format!("sketch-{controller_key}")))
}

pub(super) fn datum_feature_id(kind: &str, geom_key: &str) -> FeatureId {
    let ns =
        IdentityNamespace::from_components(FORMAT, &SCOPE_DESIGN, &identity_component!("feature"));
    FeatureId::compose(&ns, safe_identity_key(&format!("{kind}-{geom_key}")))
}

pub(super) fn curve_entity_id(controller_key: &str, curve_key: &str) -> SketchEntityId {
    let ns = IdentityNamespace::from_components(
        FORMAT,
        &SCOPE_DESIGN,
        &identity_component!("sketch-entity"),
    );
    SketchEntityId::compose(
        &ns,
        safe_identity_key(&format!("{controller_key}-c-{curve_key}")),
    )
}

pub(super) fn point_entity_id(controller_key: &str, tag: &str, point_key: &str) -> SketchEntityId {
    let ns = IdentityNamespace::from_components(
        FORMAT,
        &SCOPE_DESIGN,
        &identity_component!("sketch-entity"),
    );
    SketchEntityId::compose(
        &ns,
        safe_identity_key(&format!("{controller_key}-{tag}-{point_key}")),
    )
}

pub(super) fn constraint_id(controller_key: &str, tag: &str, key: &str) -> SketchConstraintId {
    let ns = IdentityNamespace::from_components(
        FORMAT,
        &SCOPE_DESIGN,
        &identity_component!("sketch-constraint"),
    );
    SketchConstraintId::compose(
        &ns,
        safe_identity_key(&format!("{controller_key}-{tag}-{key}")),
    )
}
