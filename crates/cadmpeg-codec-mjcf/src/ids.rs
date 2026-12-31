// SPDX-License-Identifier: Apache-2.0
//! Deterministic identities for entities decoded from a `MuJoCo` MJCF model.

use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, ArticulationId, AttributeId, ColliderId, Identity,
    IdentityKey, MassPropertiesId, OccurrenceId, PhysicalMaterialId, PhysicsSceneId,
    ProductDefinitionId, RigidBodyId, SavedViewId, TessellationId,
};

fn key(text: &str) -> IdentityKey {
    IdentityKey::encode_segment(text)
}

pub(crate) fn root_definition() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("mjcf", "model", "root"),
        cadmpeg_ir::identity_key!("model"),
    )
}

pub(crate) fn body_definition(index: usize, name: &str) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("mjcf", "model", "definition"),
        key(&format!("body_{index}_{name}")),
    )
}

pub(crate) fn occurrence(index: usize, name: &str) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("mjcf", "model", "occurrence"),
        key(&format!("body_{index}_{name}")),
    )
}

pub(crate) fn tessellation(index: usize, name: &str) -> TessellationId {
    TessellationId::compose(
        &cadmpeg_ir::identity_namespace!("mjcf", "model", "tessellation"),
        key(&format!("geom_{index}_{name}")),
    )
}

pub(crate) fn collider(index: usize, name: &str) -> ColliderId {
    ColliderId::compose(
        &cadmpeg_ir::identity_namespace!("mjcf", "model", "collider"),
        key(&format!("geom_{index}_{name}")),
    )
}

pub(crate) fn mass_properties(index: usize, name: &str) -> MassPropertiesId {
    MassPropertiesId::compose(
        &cadmpeg_ir::identity_namespace!("mjcf", "model", "mass"),
        key(&format!("body_{index}_{name}")),
    )
}

pub(crate) fn rigid_body(index: usize, name: &str) -> RigidBodyId {
    RigidBodyId::compose(
        &cadmpeg_ir::identity_namespace!("mjcf", "model", "rigid_body"),
        key(&format!("body_{index}_{name}")),
    )
}

pub(crate) fn articulation(index: usize, name: &str) -> ArticulationId {
    ArticulationId::compose(
        &cadmpeg_ir::identity_namespace!("mjcf", "model", "articulation"),
        key(&format!("body_{index}_{name}")),
    )
}

pub(crate) fn physics_scene() -> PhysicsSceneId {
    PhysicsSceneId::compose(
        &cadmpeg_ir::identity_namespace!("mjcf", "model", "scene"),
        cadmpeg_ir::identity_key!("world"),
    )
}

pub(crate) fn physical_material(index: usize) -> PhysicalMaterialId {
    PhysicalMaterialId::compose(
        &cadmpeg_ir::identity_namespace!("mjcf", "model", "physical_material"),
        key(&format!("geom_{index}")),
    )
}

pub(crate) fn appearance(tag: &str) -> AppearanceId {
    AppearanceId::compose(
        &cadmpeg_ir::identity_namespace!("mjcf", "model", "appearance"),
        key(tag),
    )
}

pub(crate) fn appearance_binding(index: usize) -> AppearanceBindingId {
    AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("mjcf", "model", "appearance_binding"),
        key(&format!("binding_{index}")),
    )
}

pub(crate) fn container(tag: &str) -> ContainerId {
    ContainerId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("mjcf", "design", "container"),
        key(tag),
    ))
}

pub(crate) fn feature(tag: &str) -> FeatureId {
    FeatureId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("mjcf", "design", "feature"),
        key(tag),
    ))
}

pub(crate) fn saved_view(index: usize, name: &str) -> SavedViewId {
    SavedViewId::compose(
        &cadmpeg_ir::identity_namespace!("mjcf", "model", "saved_view"),
        key(&format!("cam_{index}_{name}")),
    )
}

pub(crate) fn attribute(tag: &str) -> AttributeId {
    AttributeId::compose(
        &cadmpeg_ir::identity_namespace!("mjcf", "model", "attribute"),
        key(tag),
    )
}
