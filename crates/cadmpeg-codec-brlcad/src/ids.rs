// SPDX-License-Identifier: Apache-2.0
//! Deterministic CADIR identities for entities decoded from BRL-CAD databases.

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, IdentityKey, LoopId, OccurrenceId, PcurveId,
    PointCloudId, PointId, ProductDefinitionId, RegionId, ShellId, SurfaceId, TessellationId,
    VertexId,
};

pub(crate) fn document() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "document"),
        0,
    )
}

pub(crate) fn object(index: usize) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "object"),
        u64_from_index(index),
    )
}

pub(crate) fn occurrence(parent_index: usize, member_index: usize) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "occurrence"),
        IdentityKey::from(u64_from_index(parent_index)).colon(u64_from_index(member_index)),
    )
}

pub(crate) fn root_occurrence(child_index: usize) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "root-occurrence"),
        u64_from_index(child_index),
    )
}

pub(crate) fn bot_tessellation(object_index: usize) -> TessellationId {
    TessellationId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "bot"),
        u64_from_index(object_index),
    )
}

pub(crate) fn csg_tessellation(object_index: usize) -> TessellationId {
    TessellationId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "csg-tess"),
        u64_from_index(object_index),
    )
}

pub(crate) fn point_cloud(object_index: usize) -> PointCloudId {
    PointCloudId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "pnts"),
        u64_from_index(object_index),
    )
}

pub(crate) fn brep_body(object_index: usize) -> BodyId {
    BodyId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "body"),
        u64_from_index(object_index),
    )
}

pub(crate) fn brep_region(object_index: usize) -> RegionId {
    RegionId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "region"),
        u64_from_index(object_index),
    )
}

pub(crate) fn brep_shell(object_index: usize) -> ShellId {
    ShellId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "shell"),
        u64_from_index(object_index),
    )
}

pub(crate) fn brep_point(object_index: usize, item_index: usize) -> PointId {
    PointId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "point"),
        IdentityKey::from(u64_from_index(object_index)).colon(u64_from_index(item_index)),
    )
}

pub(crate) fn brep_vertex(object_index: usize, item_index: usize) -> VertexId {
    VertexId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "vertex"),
        IdentityKey::from(u64_from_index(object_index)).colon(u64_from_index(item_index)),
    )
}

pub(crate) fn brep_surface(object_index: usize, item_index: usize) -> SurfaceId {
    SurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "surface"),
        IdentityKey::from(u64_from_index(object_index)).colon(u64_from_index(item_index)),
    )
}

pub(crate) fn brep_curve(object_index: usize, item_index: usize) -> CurveId {
    CurveId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "curve"),
        IdentityKey::from(u64_from_index(object_index)).colon(u64_from_index(item_index)),
    )
}

pub(crate) fn brep_pcurve(object_index: usize, item_index: usize) -> PcurveId {
    PcurveId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "pcurve"),
        IdentityKey::from(u64_from_index(object_index)).colon(u64_from_index(item_index)),
    )
}

pub(crate) fn brep_edge(object_index: usize, item_index: usize) -> EdgeId {
    EdgeId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "edge"),
        IdentityKey::from(u64_from_index(object_index)).colon(u64_from_index(item_index)),
    )
}

pub(crate) fn brep_face(object_index: usize, item_index: usize) -> FaceId {
    FaceId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "face"),
        IdentityKey::from(u64_from_index(object_index)).colon(u64_from_index(item_index)),
    )
}

pub(crate) fn brep_loop(object_index: usize, item_index: usize) -> LoopId {
    LoopId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "loop"),
        IdentityKey::from(u64_from_index(object_index)).colon(u64_from_index(item_index)),
    )
}

pub(crate) fn brep_coedge(object_index: usize, item_index: usize) -> CoedgeId {
    CoedgeId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "coedge"),
        IdentityKey::from(u64_from_index(object_index)).colon(u64_from_index(item_index)),
    )
}
