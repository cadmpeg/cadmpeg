// SPDX-License-Identifier: Apache-2.0
//! Deterministic identities for entities decoded from a ROS URDF model.

use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, ArticulationId, ColliderId, Identity, IdentityKey,
    MassPropertiesId, OccurrenceId, ProductDefinitionId, RigidBodyId, TessellationId,
};

fn key(text: &str) -> IdentityKey {
    IdentityKey::encode_segment(text)
}

pub(crate) fn root_definition() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("urdf", "model", "root"),
        cadmpeg_ir::identity_key!("model"),
    )
}

pub(crate) fn link_definition(index: usize, name: &str) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("urdf", "model", "definition"),
        key(&format!("link_{index}_{name}")),
    )
}

pub(crate) fn occurrence(index: usize, name: &str) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("urdf", "model", "occurrence"),
        key(&format!("link_{index}_{name}")),
    )
}

pub(crate) fn tessellation(index: usize, name: &str) -> TessellationId {
    TessellationId::compose(
        &cadmpeg_ir::identity_namespace!("urdf", "model", "tessellation"),
        key(&format!("geom_{index}_{name}")),
    )
}

pub(crate) fn collider(index: usize, name: &str) -> ColliderId {
    ColliderId::compose(
        &cadmpeg_ir::identity_namespace!("urdf", "model", "collider"),
        key(&format!("geom_{index}_{name}")),
    )
}

pub(crate) fn mass_properties(index: usize, name: &str) -> MassPropertiesId {
    MassPropertiesId::compose(
        &cadmpeg_ir::identity_namespace!("urdf", "model", "mass"),
        key(&format!("link_{index}_{name}")),
    )
}

pub(crate) fn rigid_body(index: usize, name: &str) -> RigidBodyId {
    RigidBodyId::compose(
        &cadmpeg_ir::identity_namespace!("urdf", "model", "rigid_body"),
        key(&format!("link_{index}_{name}")),
    )
}

pub(crate) fn articulation(index: usize, name: &str) -> ArticulationId {
    ArticulationId::compose(
        &cadmpeg_ir::identity_namespace!("urdf", "model", "articulation"),
        key(&format!("link_{index}_{name}")),
    )
}

pub(crate) fn appearance(tag: &str) -> AppearanceId {
    AppearanceId::compose(
        &cadmpeg_ir::identity_namespace!("urdf", "model", "appearance"),
        key(tag),
    )
}

pub(crate) fn appearance_binding(index: usize) -> AppearanceBindingId {
    AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("urdf", "model", "appearance_binding"),
        key(&format!("binding_{index}")),
    )
}

pub(crate) fn container(tag: &str) -> ContainerId {
    ContainerId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("urdf", "design", "container"),
        key(tag),
    ))
}

pub(crate) fn feature(tag: &str) -> FeatureId {
    FeatureId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("urdf", "design", "feature"),
        key(tag),
    ))
}
