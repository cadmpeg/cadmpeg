// SPDX-License-Identifier: Apache-2.0
//! The model entities that the reader made from one record.

use std::collections::BTreeMap;

use cadmpeg_ir::ids::{BodyId, CurveId, EdgeId, FaceId, PointId, SurfaceId, VertexId};
use cadmpeg_ir::tessellation::TessellationId;

use super::topology::TopologyData;
use crate::ids::{self, kind};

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

pub(super) fn source_entities<'a, C, T>(
    map: &'a BTreeMap<u64, C>,
    id: u64,
    wrap: fn(T) -> SourceEntity,
) -> impl Iterator<Item = SourceEntity> + 'a
where
    &'a C: IntoIterator<Item = &'a T>,
    T: Clone + 'a,
{
    map.get(&id).into_iter().flatten().cloned().map(wrap)
}

pub(super) fn topology_entities(
    id: u64,
    topology: &TopologyData,
) -> impl Iterator<Item = SourceEntity> + '_ {
    source_entities(&topology.body_by_root, id, SourceEntity::Body)
        .chain(source_entities(
            &topology.faces_by_source,
            id,
            SourceEntity::Face,
        ))
        .chain(source_entities(
            &topology.edges_by_source,
            id,
            SourceEntity::Edge,
        ))
        .chain(source_entities(
            &topology.vertices_by_source,
            id,
            SourceEntity::Vertex,
        ))
}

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
