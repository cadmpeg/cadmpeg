// SPDX-License-Identifier: Apache-2.0
//! The faces of the design's bodies and the edges they share, indexed by
//! identity for the matching of result faces with profile curves.

use cadmpeg_ir::index::records::TopologyRecords;
use std::collections::HashMap;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::{BodyId, CoedgeId, EdgeId, FaceId};
use cadmpeg_ir::topology::Face;

use super::super::extrude::point;

pub(in super::super) struct BodyFaces<'a> {
    records: TopologyRecords<'a>,
    pub(in super::super) edges: HashMap<&'a EdgeId, Vec<(&'a CoedgeId, &'a FaceId)>>,
    face_edges: HashMap<&'a FaceId, Vec<&'a EdgeId>>,
    pub(in super::super) ends: HashMap<&'a EdgeId, [[f64; 3]; 2]>,
}

impl<'a> BodyFaces<'a> {
    pub(super) fn new(target: &'a CadIr) -> Self {
        let geometry = &target.geometry;
        let records = TopologyRecords::new(geometry);
        let mut edges = HashMap::<_, Vec<_>>::new();
        let mut face_edges = HashMap::<_, Vec<_>>::new();
        for coedge in &geometry.coedges {
            if let Some(face) = records
                .loops(coedge.owner_loop.as_str())
                .map(|face_loop| &face_loop.face)
            {
                edges
                    .entry(&coedge.edge)
                    .or_default()
                    .push((&coedge.id, face));
                face_edges.entry(face).or_default().push(&coedge.edge);
            }
        }
        let points = geometry
            .points
            .iter()
            .map(|at| (&at.id, point(at.position().get())))
            .collect::<HashMap<_, _>>();
        let vertices = geometry
            .vertices
            .iter()
            .filter_map(|vertex| Some((&vertex.id, *points.get(&vertex.point)?)))
            .collect::<HashMap<_, _>>();
        let ends = geometry
            .edges
            .iter()
            .filter_map(|edge| {
                let ends = edge.ends.as_ref()?;
                Some((
                    &edge.id,
                    [*vertices.get(&ends.start)?, *vertices.get(&ends.end)?],
                ))
            })
            .collect();
        Self {
            records,
            edges,
            face_edges,
            ends,
        }
    }

    pub(in super::super) fn of(
        &self,
        body: &BodyId,
    ) -> Vec<(&'a Face, Option<&'a SolvedSurfaceGeometry>)> {
        self.records
            .children()
            .stated_body_regions(body)
            .iter()
            .flat_map(|region| region.stated_shells())
            .flat_map(|shell| self.records.children().stated_shell_faces(shell))
            .map(|&face| {
                let surface = self.records.surfaces(face.surface.as_str());
                (face, surface.and_then(|surface| surface.geometry.solved()))
            })
            .collect()
    }

    pub(in super::super) fn edges_of(&self, face: &FaceId) -> &[&'a EdgeId] {
        self.face_edges.get(face).map_or(&[], Vec::as_slice)
    }
}
