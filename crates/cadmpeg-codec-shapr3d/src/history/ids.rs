// SPDX-License-Identifier: Apache-2.0
//! Identities of the history container and of the features and parameters of its nodes.

use cadmpeg_ir::design::ids::{ContainerId, FeatureId, ParameterId};
use cadmpeg_ir::ids::IdentityKey;
use cadmpeg_ir::{identity_component, identity_key};

use crate::ids::{container_id, design_namespace, feature_id};

pub(crate) fn timeline_container_id() -> ContainerId {
    container_id(identity_key!("history"))
}

pub(crate) fn step_feature_id(node_id: i64) -> FeatureId {
    feature_id("step", &node_id.to_string())
}

pub(crate) fn parameter_id(node_id: i64) -> ParameterId {
    let ns = design_namespace(&identity_component!("parameter"));
    ParameterId::compose(&ns, IdentityKey::encode_key_text(&format!("var-{node_id}")))
}
