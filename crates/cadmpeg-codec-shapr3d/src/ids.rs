// SPDX-License-Identifier: Apache-2.0
//! The identities of the design records that several modules name, and the
//! scope keys of native records.

use cadmpeg_core::text::lower_hex;
use cadmpeg_ir::codec::FormatId;
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, SketchId};
use cadmpeg_ir::ids::{
    Identity, IdentityComponent, IdentityKey, IdentityNamespace, ProductDefinitionId,
};
use cadmpeg_ir::{identity_component, identity_key};

const FORMAT: FormatId = cadmpeg_ir::format_id!(crate::dialect::registry_ids::FORMAT);
const SCOPE_DESIGN: IdentityComponent = identity_component!("design");

pub(crate) fn safe_identity_key(raw: &str) -> IdentityKey {
    if let Ok(key) = IdentityKey::try_new(raw) {
        return key;
    }
    let encoded = format!("x{}", lower_hex(raw.as_bytes()));
    IdentityKey::try_new(encoded).unwrap_or_else(|_| identity_key!("item"))
}

pub(crate) fn design_namespace(kind: &IdentityComponent) -> IdentityNamespace {
    IdentityNamespace::from_components(FORMAT, &SCOPE_DESIGN, kind)
}

pub(crate) fn container_id(key: IdentityKey) -> ContainerId {
    let ns = design_namespace(&identity_component!("container"));
    ContainerId::from(Identity::compose(&ns, key))
}

pub(crate) fn sketch_id(controller_key: &str) -> SketchId {
    let ns = design_namespace(&identity_component!("sketch"));
    SketchId::compose(&ns, safe_identity_key(controller_key))
}

/// The feature of the row `key` whose table is named by `kind`.
pub(crate) fn feature_id(kind: &str, key: &str) -> FeatureId {
    let ns = design_namespace(&identity_component!("feature"));
    FeatureId::compose(&ns, safe_identity_key(&format!("{kind}-{key}")))
}

pub(crate) fn root_definition_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("shapr3d", "model", "product-definition"),
        identity_key!("root"),
    )
}

pub(crate) fn shape_key(row: &crate::sqlite::Row<'_, '_>, fallback: usize) -> String {
    if let Some(id) = row.get_i64("ShapeID") {
        return signed_scope('r', id);
    }
    if let Some(bytes) = row.get_bytes("ShapeID") {
        if !bytes.is_empty() {
            if let Ok(text) = std::str::from_utf8(bytes) {
                if !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric()) {
                    return text.to_ascii_lowercase();
                }
            }
            return lower_hex(bytes);
        }
    }
    fallback.to_string()
}

pub(crate) fn signed_scope(prefix: char, id: i64) -> String {
    if id >= 0 {
        format!("{prefix}{id}")
    } else {
        let mag = id.unsigned_abs();
        format!("{prefix}n{mag}")
    }
}
