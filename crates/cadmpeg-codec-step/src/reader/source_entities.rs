// SPDX-License-Identifier: Apache-2.0
//! The model entities that the reader made from one record.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::TessellationId;
use cadmpeg_ir::ids::{BodyId, CurveId, EdgeId, FaceId, PointId, SurfaceId, VertexId};

use super::source_numeric_id;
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

#[derive(Default)]
pub(super) struct Carriers {
    points: BTreeMap<u64, Vec<PointId>>,
    pub(super) curves: BTreeMap<u64, Vec<CurveId>>,
    surfaces: BTreeMap<u64, Vec<SurfaceId>>,
    meshes: BTreeSet<TessellationId>,
}

impl Carriers {
    pub(super) fn of(ir: &CadIr) -> Self {
        let mut carriers = Self::default();
        for point in &ir.geometry.points {
            if let Some(source) = source_numeric_id(point.id.as_str(), "point") {
                carriers
                    .points
                    .entry(source)
                    .or_default()
                    .push(point.id.clone());
            }
        }
        for curve in &ir.geometry.curves {
            if let Some(source) = source_numeric_id(curve.id.as_str(), "curve") {
                carriers
                    .curves
                    .entry(source)
                    .or_default()
                    .push(curve.id.clone());
            }
        }
        for surface in &ir.geometry.surfaces {
            if let Some(source) = source_numeric_id(surface.id.as_str(), "surface") {
                carriers
                    .surfaces
                    .entry(source)
                    .or_default()
                    .push(surface.id.clone());
            }
        }
        carriers.meshes = ir
            .model
            .tessellations
            .iter()
            .map(|mesh| mesh.id.clone())
            .collect();
        carriers
    }

    pub(super) fn of_record(&self, id: u64) -> impl Iterator<Item = SourceEntity> + '_ {
        let mesh = TessellationId::from(ids::tessellation(kind!("mesh"), id));
        source_entities(&self.points, id, SourceEntity::Point)
            .chain(source_entities(&self.curves, id, SourceEntity::Curve))
            .chain(source_entities(&self.surfaces, id, SourceEntity::Surface))
            .chain(
                self.meshes
                    .contains(&mesh)
                    .then_some(SourceEntity::Mesh(mesh)),
            )
    }
}

pub(super) fn all_entities<'a>(
    id: u64,
    topology: &'a TopologyData,
    carriers: &'a Carriers,
) -> impl Iterator<Item = SourceEntity> + 'a {
    topology_entities(id, topology).chain(carriers.of_record(id))
}

macro_rules! impl_from_source_entity {
    (named $target:ty) => {
        impl From<$crate::reader::source_entities::SourceEntity> for $target {
            fn from(entity: $crate::reader::source_entities::SourceEntity) -> Self {
                use $crate::reader::source_entities::SourceEntity;
                match entity {
                    SourceEntity::Body(body) => Self::Body { body },
                    SourceEntity::Face(face) => Self::Face { face },
                    SourceEntity::Edge(edge) => Self::Edge { edge },
                    SourceEntity::Vertex(vertex) => Self::Vertex { vertex },
                    SourceEntity::Point(point) => Self::Point { point },
                    SourceEntity::Curve(curve) => Self::Curve { curve },
                    SourceEntity::Surface(surface) => Self::Surface { surface },
                    SourceEntity::Mesh(tessellation) => Self::Tessellation { tessellation },
                }
            }
        }
    };
    (tuple $target:ty) => {
        impl From<$crate::reader::source_entities::SourceEntity> for $target {
            fn from(entity: $crate::reader::source_entities::SourceEntity) -> Self {
                use $crate::reader::source_entities::SourceEntity;
                match entity {
                    SourceEntity::Body(body) => Self::Body(body),
                    SourceEntity::Face(face) => Self::Face(face),
                    SourceEntity::Edge(edge) => Self::Edge(edge),
                    SourceEntity::Vertex(vertex) => Self::Vertex(vertex),
                    SourceEntity::Point(point) => Self::Point(point),
                    SourceEntity::Curve(curve) => Self::Curve(curve),
                    SourceEntity::Surface(surface) => Self::Surface(surface),
                    SourceEntity::Mesh(mesh) => Self::Tessellation(mesh),
                }
            }
        }
    };
}

pub(super) use impl_from_source_entity;

/// Gives `take` the entities of one kind that the reader made from record `id`:
/// the first kind in the topology maps, the identity of the record itself, or
/// the carriers of the record. Reports whether there is such a kind.
/// `in_model` answers for bodies, faces, edges and vertices.
pub(super) fn first_entities(
    id: u64,
    topology: &TopologyData,
    carriers: &Carriers,
    in_model: impl Fn(&SourceEntity) -> bool,
    mut take: impl FnMut(SourceEntity),
) -> bool {
    let mut mapped = topology_entities(id, topology).peekable();
    if let Some(kind) = mapped.peek().map(std::mem::discriminant) {
        mapped
            .take_while(|entity| std::mem::discriminant(entity) == kind)
            .filter(|entity| in_model(entity))
            .for_each(take);
        return true;
    }
    let candidates: [fn(u64) -> SourceEntity; 4] = [
        |id| SourceEntity::Body(ids::data(kind!("body"), id).into()),
        |id| SourceEntity::Face(ids::data(kind!("face"), id).into()),
        |id| SourceEntity::Edge(ids::data(kind!("edge"), id).into()),
        |id| SourceEntity::Vertex(ids::data(kind!("vertex"), id).into()),
    ];
    if let Some(named) = candidates
        .into_iter()
        .map(|candidate| candidate(id))
        .find(|entity| in_model(entity))
    {
        take(named);
        return true;
    }
    let mut carried = carriers.of_record(id).peekable();
    let Some(kind) = carried.peek().map(std::mem::discriminant) else {
        return false;
    };
    carried
        .take_while(|entity| std::mem::discriminant(entity) == kind)
        .for_each(take);
    true
}
