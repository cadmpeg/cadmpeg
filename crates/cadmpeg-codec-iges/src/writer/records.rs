// SPDX-License-Identifier: Apache-2.0
//! Model records by id for one semantic write.

use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::topology::{Point, Vertex};
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet};

pub(super) trait ModelRecords {
    /// The model that holds the records.
    fn ir(&self) -> &CadIr;
    /// The vertex with `id`.
    fn vertex(&self, id: &str) -> Option<&Vertex>;
    /// The point with `id`.
    fn point(&self, id: &str) -> Option<&Point>;
}

impl ModelRecords for CadIr {
    fn ir(&self) -> &CadIr {
        self
    }

    fn vertex(&self, id: &str) -> Option<&Vertex> {
        self.geometry
            .vertices
            .iter()
            .find(|vertex| vertex.id.as_str() == id)
    }

    fn point(&self, id: &str) -> Option<&Point> {
        self.geometry
            .points
            .iter()
            .find(|point| point.id.as_str() == id)
    }
}

pub(super) struct TopologyIndex<'ir> {
    pub(super) ir: &'ir CadIr,
    pub(super) model: ModelIndex<'ir>,
    pub(super) records: TopologyRecords<'ir>,
    pcurve_supports: BTreeMap<&'ir str, BTreeSet<&'ir SurfaceId>>,
}

impl<'ir> TopologyIndex<'ir> {
    pub(super) fn new(ir: &'ir CadIr) -> Self {
        let geometry = &ir.geometry;
        let records = TopologyRecords::new(geometry);
        let mut pcurve_supports = BTreeMap::<_, BTreeSet<_>>::new();
        for face in &geometry.faces {
            for loop_ in face
                .loops
                .stated()
                .filter_map(|loop_id| records.loops(loop_id.as_str()))
            {
                for coedge in loop_
                    .coedges()
                    .iter()
                    .filter_map(|coedge_id| records.coedges(coedge_id.as_str()))
                {
                    for pcurve_use in &coedge.pcurves {
                        pcurve_supports
                            .entry(pcurve_use.pcurve.as_str())
                            .or_default()
                            .insert(&face.surface);
                    }
                }
            }
        }
        Self {
            ir,
            model: ModelIndex::new_model_only(ir),
            records,
            pcurve_supports,
        }
    }

    pub(super) fn pcurve_support_surfaces(
        &self,
        pcurve: &str,
    ) -> impl Iterator<Item = &'ir SurfaceId> + '_ {
        self.pcurve_supports
            .get(pcurve)
            .into_iter()
            .flatten()
            .copied()
    }
}

impl ModelRecords for TopologyIndex<'_> {
    fn ir(&self) -> &CadIr {
        self.ir
    }

    fn vertex(&self, id: &str) -> Option<&Vertex> {
        self.records.vertices(id)
    }

    fn point(&self, id: &str) -> Option<&Point> {
        self.records.points(id)
    }
}
