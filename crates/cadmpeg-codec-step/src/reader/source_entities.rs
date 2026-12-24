// SPDX-License-Identifier: Apache-2.0
//! The model entities that the reader made from one record.

use cadmpeg_ir::ids::{BodyId, CurveId, EdgeId, FaceId, PointId, SurfaceId, VertexId};
use cadmpeg_ir::tessellation::TessellationId;

use super::topology::TopologyData;
use crate::ids::{self, kind};

/// An entity made from a record. The order of the kinds is the order in which
/// the entities of a record are looked for.
pub(super) enum SourceEntity {
    Body(BodyId),
    Face(FaceId),
    Edge(EdgeId),
    Vertex(VertexId),
    Point(PointId),
    Curve(CurveId),
    Surface(SurfaceId),
    Mesh(TessellationId),
}

/// The bodies whose root is record `id`, and the faces, edges and vertices
/// made from it.
pub(super) fn topology_entities(
    id: u64,
    topology: &TopologyData,
) -> impl Iterator<Item = SourceEntity> + '_ {
    let bodies = topology.body_by_root.get(&id).into_iter().flatten();
    let faces = topology.faces_by_source.get(&id).into_iter().flatten();
    let edges = topology.edges_by_source.get(&id).into_iter().flatten();
    let vertices = topology.vertices_by_source.get(&id).into_iter().flatten();
    bodies
        .cloned()
        .map(SourceEntity::Body)
        .chain(faces.cloned().map(SourceEntity::Face))
        .chain(edges.cloned().map(SourceEntity::Edge))
        .chain(vertices.cloned().map(SourceEntity::Vertex))
}

/// Gives `take` the entities of the first kind that record `id` became, and
/// returns whether there is one. The topology that the reader indexed by
/// record goes before an entity whose identity states the number. An indexed
/// entity that the model does not hold is left out.
pub(super) fn first_entities(
    id: u64,
    topology: &TopologyData,
    in_model: impl Fn(&SourceEntity) -> bool,
    mut take: impl FnMut(SourceEntity),
) -> bool {
    let mut kind = None;
    for entity in topology_entities(id, topology) {
        let this = std::mem::discriminant(&entity);
        if *kind.get_or_insert(this) != this {
            break;
        }
        if in_model(&entity) {
            take(entity);
        }
    }
    if kind.is_some() {
        return true;
    }
    let candidates: [fn(u64) -> SourceEntity; 8] = [
        |id| SourceEntity::Body(ids::data(kind!("body"), id).into()),
        |id| SourceEntity::Face(ids::data(kind!("face"), id).into()),
        |id| SourceEntity::Edge(ids::data(kind!("edge"), id).into()),
        |id| SourceEntity::Vertex(ids::data(kind!("vertex"), id).into()),
        |id| SourceEntity::Point(ids::data(kind!("point"), id).into()),
        |id| SourceEntity::Curve(ids::data(kind!("curve"), id).into()),
        |id| SourceEntity::Surface(ids::data(kind!("surface"), id).into()),
        |id| SourceEntity::Mesh(ids::tessellation(kind!("mesh"), id).into()),
    ];
    let named = candidates
        .into_iter()
        .map(|candidate| candidate(id))
        .find(in_model);
    let found = named.is_some();
    named.into_iter().for_each(take);
    found
}
