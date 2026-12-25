// SPDX-License-Identifier: Apache-2.0
//! The faces of the design's bodies and the edges they share, indexed by
//! identity for the matching of result faces with profile curves.

use std::collections::HashMap;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface};
use cadmpeg_ir::ids::{BodyId, CoedgeId, EdgeId, FaceId, SurfaceId};
use cadmpeg_ir::topology::{ChildLists, Face};

use super::super::extrude::point;

pub(in super::super) struct BodyFaces<'a> {
    children: ChildLists<'a>,
    surfaces: HashMap<&'a SurfaceId, &'a Surface>,
    /// Each edge's coedges with their faces.
    pub(in super::super) edges: HashMap<&'a EdgeId, Vec<(&'a CoedgeId, &'a FaceId)>>,
    /// The edge of each coedge of a face, in coedge order.
    face_edges: HashMap<&'a FaceId, Vec<&'a EdgeId>>,
    /// The model points of each edge's start and end vertex.
    pub(in super::super) ends: HashMap<&'a EdgeId, [[f64; 3]; 2]>,
}

impl<'a> BodyFaces<'a> {
    pub(super) fn new(target: &'a CadIr) -> Self {
        let geometry = &target.geometry;
        let surfaces = geometry
            .surfaces
            .iter()
            .map(|surface| (&surface.id, surface))
            .collect();
        let face_of_loop = geometry
            .loops
            .iter()
            .map(|face_loop| (&face_loop.id, &face_loop.face))
            .collect::<HashMap<_, _>>();
        let mut edges = HashMap::<_, Vec<_>>::new();
        let mut face_edges = HashMap::<_, Vec<_>>::new();
        for coedge in &geometry.coedges {
            if let Some(&face) = face_of_loop.get(&coedge.owner_loop) {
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
            children: geometry.child_lists(),
            surfaces,
            edges,
            face_edges,
            ends,
        }
    }

    /// The faces of `body` with their solved surfaces.
    pub(in super::super) fn of(
        &self,
        body: &BodyId,
    ) -> Vec<(&'a Face, Option<&'a SolvedSurfaceGeometry>)> {
        self.children
            .stated_body_regions(body)
            .iter()
            .flat_map(|region| region.stated_shells())
            .flat_map(|shell| self.children.stated_shell_faces(shell))
            .map(|&face| {
                let surface = self.surfaces.get(&face.surface).copied();
                (face, surface.and_then(|surface| surface.geometry.solved()))
            })
            .collect()
    }

    /// The edges of `face`, once for each of its coedges.
    pub(in super::super) fn edges_of(&self, face: &FaceId) -> &[&'a EdgeId] {
        self.face_edges.get(face).map_or(&[], Vec::as_slice)
    }
}
