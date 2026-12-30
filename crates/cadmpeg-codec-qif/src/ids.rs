// SPDX-License-Identifier: Apache-2.0
//! Deterministic CADIR identities for entities decoded from QIF XML.

use cadmpeg_ir::ids::{
    Identity, IdentityKey, OccurrenceId, PointCloudId, ProductDefinitionId, TessellationId,
};

pub(crate) fn document() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "model", "document"),
        0,
    )
}

pub(crate) fn native_record(kind: &str, key: u64) -> Identity {
    Identity::compose(
        &cadmpeg_ir::identity_namespace!("qif", "exchange", "record"),
        IdentityKey::encode_segment(kind).colon(key),
    )
}

pub(crate) fn part(qif_id: u64) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "model", "part"),
        qif_id,
    )
}

pub(crate) fn assembly(qif_id: u64) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "model", "assembly"),
        qif_id,
    )
}

pub(crate) fn component_occurrence(qif_id: u64) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "model", "component"),
        qif_id,
    )
}

pub(crate) fn root_occurrence(kind: &str, qif_id: u64) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "model", "root-occurrence"),
        IdentityKey::encode_segment(kind).colon(qif_id),
    )
}

pub(crate) fn surface_mesh(qif_id: u64) -> TessellationId {
    TessellationId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "model", "surface-mesh"),
        qif_id,
    )
}

pub(crate) fn face_mesh(qif_id: u64) -> TessellationId {
    TessellationId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "model", "face-mesh"),
        qif_id,
    )
}

pub(crate) fn point_cloud(scope: &str, key: u64) -> PointCloudId {
    PointCloudId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "model", "point-cloud"),
        IdentityKey::encode_segment(scope).colon(key),
    )
}
