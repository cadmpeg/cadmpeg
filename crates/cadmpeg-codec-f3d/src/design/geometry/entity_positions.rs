// SPDX-License-Identifier: Apache-2.0
//! The positions of the topology entities of one historical state.

use std::cell::OnceCell;

use cadmpeg_f3d_native::history_records::body_index::CompleteBodyIndex;
use cadmpeg_f3d_native::history_records::face_points::{FacePoints, VertexPositions};
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::keyed_rows::KeyedRows;
use cadmpeg_f3d_native::history_records::{AsmHistoricalCoedge, AsmHistoricalTopology};
use cadmpeg_f3d_native::records::sketch_relations::SketchRelationOperand;
use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeSelectionMember;
use cadmpeg_ir::math::Point3;

type Members = OnceCell<FastMap<i64, Vec<i64>>>;

/// The members that `rows` give for `owner`, in row order.
fn members(index: &Members, rows: impl Iterator<Item = (i64, i64)>, owner: i64) -> &[i64] {
    index
        .get_or_init(|| {
            let mut index = FastMap::<i64, Vec<i64>>::default();
            for (owner, member) in rows {
                index.entry(owner).or_default().push(member);
            }
            index
        })
        .get(&owner)
        .map_or(&[], Vec::as_slice)
}

/// Each table is indexed once, at its first lookup.
pub(in crate::design) struct EntityPositions<'a> {
    topology: &'a AsmHistoricalTopology,
    vertices: VertexPositions,
    faces: OnceCell<FacePoints<'a>>,
    bodies: OnceCell<CompleteBodyIndex<'a>>,
    coedges: OnceCell<KeyedRows<'a, AsmHistoricalCoedge>>,
    loop_edges: Members,
    curve_edges: Members,
    pcurve_coedges: Members,
    surface_faces: Members,
}

impl<'a> EntityPositions<'a> {
    pub(in crate::design) fn new(topology: &'a AsmHistoricalTopology) -> Self {
        Self {
            topology,
            vertices: VertexPositions::new(topology),
            faces: OnceCell::new(),
            bodies: OnceCell::new(),
            coedges: OnceCell::new(),
            loop_edges: OnceCell::new(),
            curve_edges: OnceCell::new(),
            pcurve_coedges: OnceCell::new(),
            surface_faces: OnceCell::new(),
        }
    }

    pub(in crate::design) fn of_member(
        &self,
        member: &DesignExtrudeSelectionMember,
    ) -> Option<Vec<Point3>> {
        if let Some(binding) = &member.historical {
            return self.of(binding.kind, binding.entity_ref);
        }
        let kind = match member.resolved_geometry.as_ref()? {
            SketchRelationOperand::Point { .. } => AsmHistoricalEntityKind::Point,
            SketchRelationOperand::Curve { .. } => AsmHistoricalEntityKind::Curve,
            SketchRelationOperand::Surface { .. } | SketchRelationOperand::Record { .. } => {
                return None;
            }
        };
        self.of(kind, i64::try_from(member.local_id).ok()?)
    }

    pub(super) fn of(&self, kind: AsmHistoricalEntityKind, id: i64) -> Option<Vec<Point3>> {
        let topology = self.topology;
        let positions = match kind {
            AsmHistoricalEntityKind::Coedge => self.of_edges(self.edges_of_coedge(id))?,
            AsmHistoricalEntityKind::Edge => self.of_edges(&[id])?,
            AsmHistoricalEntityKind::Curve => self.of_edges(members(
                &self.curve_edges,
                topology
                    .edge_curves
                    .iter()
                    .filter_map(|binding| Some((binding.carrier?, binding.entity))),
                id,
            ))?,
            AsmHistoricalEntityKind::Loop => self.of_edges(members(
                &self.loop_edges,
                topology
                    .coedge_topology
                    .iter()
                    .map(|coedge| (coedge.owner_loop, coedge.edge)),
                id,
            ))?,
            AsmHistoricalEntityKind::Pcurve => {
                let coedges = members(
                    &self.pcurve_coedges,
                    topology
                        .coedge_pcurves
                        .iter()
                        .filter_map(|binding| Some((binding.carrier?, binding.entity))),
                    id,
                );
                self.of_edges(
                    coedges
                        .iter()
                        .filter_map(|&coedge| self.edges_of_coedge(coedge).next()),
                )?
            }
            AsmHistoricalEntityKind::Vertex => vec![self.vertices.position(id)?],
            AsmHistoricalEntityKind::Point => vec![self.vertices.positions.sole(id)?.position],
            AsmHistoricalEntityKind::Face => self.of_faces(&[id])?,
            AsmHistoricalEntityKind::Surface => self.of_faces(members(
                &self.surface_faces,
                topology
                    .face_surfaces
                    .iter()
                    .map(|binding| (binding.carrier, binding.entity)),
                id,
            ))?,
            AsmHistoricalEntityKind::Body
            | AsmHistoricalEntityKind::Region
            | AsmHistoricalEntityKind::Shell => self.of_faces(
                &self
                    .bodies
                    .get_or_init(|| CompleteBodyIndex::new(topology))
                    .relation_faces(kind, id)?,
            )?,
        };
        (!positions.is_empty()).then_some(positions)
    }

    fn edges_of_coedge(&self, coedge: i64) -> impl Iterator<Item = &'a i64> + '_ {
        self.coedges
            .get_or_init(|| KeyedRows::new(&self.topology.coedge_topology))
            .each(coedge)
            .map(|coedge| &coedge.edge)
    }

    fn of_edges<'e>(&self, edges: impl IntoIterator<Item = &'e i64>) -> Option<Vec<Point3>> {
        let ends = edges.into_iter().map(|&edge| self.vertices.edge_ends(edge));
        Some(ends.collect::<Option<Vec<_>>>()?.concat())
    }

    fn of_faces(&self, faces: &[i64]) -> Option<Vec<Point3>> {
        let points = self.faces.get_or_init(|| FacePoints::new(self.topology));
        let faces = faces.iter().map(|&face| points.complete(face));
        Some(faces.collect::<Option<Vec<_>>>()?.concat())
    }
}

#[cfg(test)]
mod tests;
