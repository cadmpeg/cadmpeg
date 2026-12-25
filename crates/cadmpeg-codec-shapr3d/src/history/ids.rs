// SPDX-License-Identifier: Apache-2.0
//! Deterministic identities for `Shapr3D` history containers, features,
//! parameters, and linked sketches.

use cadmpeg_ir::codec::FormatId;
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, ParameterId, SketchId};
use cadmpeg_ir::ids::{
    Identity, IdentityComponent, IdentityKey, IdentityNamespace, ProductDefinitionId,
};
use cadmpeg_ir::{identity_component, identity_key};

const FORMAT: FormatId = cadmpeg_ir::format_id!(crate::dialect::registry_ids::FORMAT);
const SCOPE_DESIGN: IdentityComponent = identity_component!("design");
const SCOPE_MODEL: IdentityComponent = identity_component!("model");

fn safe_key(raw: &str) -> IdentityKey {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    if let Ok(key) = IdentityKey::try_new(raw) {
        return key;
    }
    let cap = raw
        .len()
        .checked_mul(2)
        .and_then(|n| n.checked_add(1))
        .unwrap_or(0);
    let mut encoded = String::with_capacity(cap);
    encoded.push('x');
    for byte in raw.as_bytes() {
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    IdentityKey::try_new(encoded).unwrap_or_else(|_| identity_key!("item"))
}

pub(crate) fn root_definition_id() -> ProductDefinitionId {
    let ns = IdentityNamespace::from_components(
        FORMAT,
        &SCOPE_MODEL,
        &identity_component!("product-definition"),
    );
    ProductDefinitionId::compose(&ns, identity_key!("part"))
}

pub(crate) fn timeline_container_id() -> ContainerId {
    let ns = IdentityNamespace::from_components(
        FORMAT,
        &SCOPE_DESIGN,
        &identity_component!("container"),
    );
    ContainerId::from(Identity::compose(&ns, identity_key!("history")))
}

pub(crate) fn step_feature_id(node_id: i64) -> FeatureId {
    let ns =
        IdentityNamespace::from_components(FORMAT, &SCOPE_DESIGN, &identity_component!("feature"));
    FeatureId::compose(&ns, safe_key(&format!("step-{node_id}")))
}

#[allow(dead_code)]
pub(crate) fn step_native_ref(node_id: i64) -> Identity {
    let ns = IdentityNamespace::from_components(
        FORMAT,
        &SCOPE_DESIGN,
        &identity_component!("history-node"),
    );
    Identity::compose(&ns, safe_key(&node_id.to_string()))
}

#[allow(dead_code)]
pub(crate) fn parameter_id(node_id: i64) -> ParameterId {
    let ns = IdentityNamespace::from_components(
        FORMAT,
        &SCOPE_DESIGN,
        &identity_component!("parameter"),
    );
    ParameterId::compose(&ns, safe_key(&format!("var-{node_id}")))
}

#[allow(dead_code)]
pub(crate) fn parameter_native_ref(node_id: i64) -> Identity {
    let ns = IdentityNamespace::from_components(
        FORMAT,
        &SCOPE_DESIGN,
        &identity_component!("history-var"),
    );
    Identity::compose(&ns, safe_key(&node_id.to_string()))
}

/// Sketch identity matching the `sketches` slice (`sketch_id(controller_key)`).
#[allow(dead_code)]
pub(crate) fn sketch_id_for_controller(controller_id: u64) -> SketchId {
    let ns =
        IdentityNamespace::from_components(FORMAT, &SCOPE_DESIGN, &identity_component!("sketch"));
    SketchId::compose(&ns, safe_key(&controller_id.to_string()))
}

/// Feature identity for a sketch step matching the `sketches` slice.
#[allow(dead_code)]
pub(crate) fn sketch_feature_id(controller_id: u64) -> FeatureId {
    let ns =
        IdentityNamespace::from_components(FORMAT, &SCOPE_DESIGN, &identity_component!("feature"));
    FeatureId::compose(&ns, safe_key(&format!("sketch-{controller_id}")))
}

/// Native reference for a sketch controller matching the `sketches` slice.
#[allow(dead_code)]
pub(crate) fn sketch_controller_native_ref(controller_id: u64) -> Identity {
    let ns = IdentityNamespace::from_components(
        FORMAT,
        &SCOPE_DESIGN,
        &identity_component!("sketch-controller"),
    );
    Identity::compose(&ns, safe_key(&controller_id.to_string()))
}
