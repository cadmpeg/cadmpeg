// SPDX-License-Identifier: Apache-2.0
//! Deterministic CADIR identities for entities decoded from QIF XML.

use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, CoedgeId, CurveId, EdgeId, FaceId, Identity,
    IdentityKey, LoopId, OccurrenceId, PcurveId, PmiId, PointCloudId, PointId, ProductDefinitionId,
    RegionId, SavedViewId, ShellId, SurfaceId, TessellationId, VertexId,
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

pub(crate) fn body(qif_id: u64) -> BodyId {
    BodyId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "brep", "body"),
        qif_id,
    )
}

pub(crate) fn region(qif_body_id: u64) -> RegionId {
    RegionId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "brep", "region"),
        qif_body_id,
    )
}

pub(crate) fn shell(qif_id: u64) -> ShellId {
    ShellId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "brep", "shell"),
        qif_id,
    )
}

pub(crate) fn synthetic_shell(qif_body_id: u64) -> ShellId {
    ShellId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "brep", "body-shell"),
        qif_body_id,
    )
}

pub(crate) fn face(qif_id: u64) -> FaceId {
    FaceId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "brep", "face"),
        qif_id,
    )
}

pub(crate) fn loop_id(qif_id: u64) -> LoopId {
    LoopId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "brep", "loop"),
        qif_id,
    )
}

pub(crate) fn coedge(qif_loop_id: u64, index: u64) -> CoedgeId {
    CoedgeId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "brep", "coedge"),
        IdentityKey::encode_segment("l")
            .colon(qif_loop_id)
            .colon(index),
    )
}

pub(crate) fn edge(qif_id: u64) -> EdgeId {
    EdgeId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "brep", "edge"),
        qif_id,
    )
}

pub(crate) fn vertex(qif_id: u64) -> VertexId {
    VertexId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "brep", "vertex"),
        qif_id,
    )
}

pub(crate) fn point(qif_id: u64) -> PointId {
    PointId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "brep", "point"),
        qif_id,
    )
}

pub(crate) fn surface(qif_id: u64) -> SurfaceId {
    SurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "brep", "surface"),
        qif_id,
    )
}

pub(crate) fn curve(qif_id: u64) -> CurveId {
    CurveId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "brep", "curve"),
        qif_id,
    )
}

pub(crate) fn pcurve(qif_id: u64) -> PcurveId {
    PcurveId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "brep", "pcurve"),
        qif_id,
    )
}

pub(crate) fn pmi_datum(qif_id: u64) -> PmiId {
    PmiId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "pmi", "datum"),
        qif_id,
    )
}

pub(crate) fn pmi_drf(qif_id: u64) -> PmiId {
    PmiId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "pmi", "drf"),
        qif_id,
    )
}

pub(crate) fn pmi_characteristic(qif_id: u64) -> PmiId {
    PmiId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "pmi", "characteristic"),
        qif_id,
    )
}

pub(crate) fn pmi_composite_segment(parent_qif_id: u64, segment_index: u64) -> PmiId {
    PmiId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "pmi", "composite"),
        IdentityKey::encode_segment("p")
            .colon(parent_qif_id)
            .colon(segment_index),
    )
}

pub(crate) fn appearance(index: u64) -> AppearanceId {
    AppearanceId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "appearance", "color"),
        index,
    )
}

pub(crate) fn appearance_binding(index: u64) -> AppearanceBindingId {
    AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "appearance", "binding"),
        index,
    )
}

pub(crate) fn saved_view(qif_id: u64) -> SavedViewId {
    SavedViewId::compose(
        &cadmpeg_ir::identity_namespace!("qif", "view", "saved"),
        qif_id,
    )
}
