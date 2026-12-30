// SPDX-License-Identifier: Apache-2.0
//! The current faces, edges, and planes that the stored selections of a part
//! name (`catia.md` §7.7).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::index::records::TopologyRecords;
use std::collections::{BTreeSet, HashMap};

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::ids::{EdgeId, FaceId, VertexId};
use cadmpeg_ir::pmi::PmiTarget;

use super::stored::CurrentFaces;
use super::{limited, Names, FACES, FACE_LABEL};
use crate::classes;
use crate::design_v11::Selections;
use crate::native::display::record_key;
use crate::native::named_records::NamedRecord;
use crate::operation::Operation;

const EDGE_LABEL: &str = "BrpIRedge";
/// The class of the selections that shape aspects aggregate.
const ASPECT_SELECTION: &str = "BRepFtrWithContract";
/// The limits of a face label. The other fields of `LIMITS` bound an edge.
const PIECE_LIMITS: &str = "_Limits";

/// The faces and the edges of the current geometry that meet.
struct Meeting<'g> {
    faces: HashMap<&'g EdgeId, BTreeSet<&'g FaceId>>,
    edges: HashMap<&'g FaceId, BTreeSet<&'g EdgeId>>,
    ends: HashMap<&'g EdgeId, [&'g VertexId; 2]>,
}

impl<'g> Meeting<'g> {
    fn new(geometry: &'g Topology) -> Self {
        let records = TopologyRecords::new(geometry);
        let mut faces = HashMap::<_, BTreeSet<_>>::new();
        let mut edges = HashMap::<_, BTreeSet<_>>::new();
        for coedge in &geometry.coedges {
            if let Some(face) = records.loops(coedge.owner_loop.as_str()).map(|it| &it.face) {
                faces.entry(&coedge.edge).or_default().insert(face);
                edges.entry(face).or_default().insert(&coedge.edge);
            }
        }
        let ends = geometry
            .edges
            .iter()
            .filter_map(|edge| Some((&edge.id, [edge.start()?, edge.end()?])))
            .collect();
        Self { faces, edges, ends }
    }

    fn beside(&self, face: &FaceId) -> impl Iterator<Item = (&'g EdgeId, &'g FaceId)> + '_ {
        let edges = self.edges.get(face).into_iter().flatten().copied();
        edges.flat_map(|edge| self.faces[edge].iter().map(move |other| (edge, *other)))
    }

    /// The one group of adjacent `faces` that meets a face of each of `limits`.
    fn piece<'m>(&'m self, faces: &'m [FaceId], limits: &[&[FaceId]]) -> Option<Vec<FaceId>> {
        let groups = connected(faces, |face| {
            self.beside(face).map(|(_, other)| other).collect()
        });
        let mut held = groups.into_iter().filter(|group| {
            limits.iter().all(|limit| {
                let mut beside = group.iter().flat_map(|face| self.beside(face));
                beside.any(|(_, other)| limit.contains(other) && !group.contains(&other))
            })
        });
        let piece = held.next().filter(|_| held.next().is_none())?;
        Some(piece.into_iter().cloned().collect())
    }

    /// The edges of the one chain between the faces of `first` and of `second`.
    fn chain(&self, first: &[FaceId], second: &[FaceId]) -> Option<Vec<EdgeId>> {
        let between = first
            .iter()
            .flat_map(|face| self.beside(face).filter(move |(_, other)| *other != face))
            .filter(|(_, other)| second.contains(other))
            .map(|(edge, _)| edge.clone())
            .collect::<BTreeSet<_>>();
        let between = between.into_iter().collect::<Vec<_>>();
        let mut at = HashMap::<_, Vec<_>>::new();
        for edge in &between {
            for end in self.ends.get(edge).into_iter().flatten() {
                at.entry(*end).or_default().push(edge);
            }
        }
        let groups = connected(&between, |edge| {
            let ends = self.ends.get(edge).into_iter().flatten();
            ends.flat_map(|end| at[*end].iter().copied()).collect()
        });
        (groups.len() == 1).then_some(between)
    }
}

/// The groups of `members` that `beside` connects.
fn connected<'m, T: Ord>(
    members: &'m [T],
    beside: impl Fn(&'m T) -> Vec<&'m T>,
) -> Vec<Vec<&'m T>> {
    let mut left = members.iter().collect::<BTreeSet<_>>();
    let mut groups = Vec::new();
    while let Some(first) = left.pop_first() {
        let mut group = vec![first];
        let mut at = 0_usize;
        while let Some(member) = group.get(at).copied() {
            group.extend(beside(member).into_iter().filter_map(|it| left.take(&it)));
            let Some(next) = at.checked_add(1) else {
                break;
            };
            at = next;
        }
        groups.push(group);
    }
    groups
}

impl<'a> Names<'_, 'a> {
    /// The current faces of each `FeatureFSUR` and `FeatureRSUR` record, and
    /// the geometry that a component of a shape aspect can name.
    pub(in crate::design_v11) fn selections(
        &self,
        geometry: &Topology,
    ) -> Result<Selections, CodecError> {
        let Selections {
            mut faces,
            mut targets,
        } = Selections::default();
        let current = self.current_faces()?;
        let meeting = Meeting::new(geometry);
        let graphs = self.named.graphs().iter();
        for graph in graphs.filter(|graph| graph.id == self.graph) {
            for record in self.named.records(graph) {
                let class = record.class();
                let selects_face = FACES.contains(&class);
                let key = || record_key(graph.byte_offset, record.entity.entity_id);
                if !selects_face && class != ASPECT_SELECTION {
                    continue;
                }
                let Some(label) = self.named.target(record, "Label") else {
                    continue;
                };
                let found = self.targets(label, &current, &meeting)?;
                self.ctx.charge_entities(
                    u64_from_index(found.len()),
                    "resolve a CATIA selection of a face or an edge",
                )?;
                if found.is_empty() {
                    continue;
                }
                if selects_face {
                    let found = found.iter().filter_map(|target| match target {
                        PmiTarget::Face { face } => Some(face.clone()),
                        _ => None,
                    });
                    let found = found.collect::<Vec<_>>();
                    if !found.is_empty() {
                        faces.insert(key(), found);
                    }
                }
                targets.insert(key(), found);
            }
        }
        Ok(Selections { faces, targets })
    }

    fn targets(
        &self,
        label: &NamedRecord<'a>,
        current: &CurrentFaces,
        meeting: &Meeting<'_>,
    ) -> Result<Vec<PmiTarget>, CodecError> {
        if label.class() == EDGE_LABEL {
            let edges = self.labelled_edges(label, current, meeting)?;
            let edges = edges.unwrap_or_default().into_iter();
            return Ok(edges.map(|edge| PmiTarget::Edge { edge }).collect());
        }
        if let Some(plane) = self.labelled_plane(label) {
            return Ok(vec![plane]);
        }
        let faces = self.labelled_faces(label, current, meeting)?;
        let faces = faces.unwrap_or_default().into_iter();
        Ok(faces.map(|face| PmiTarget::Face { face }).collect())
    }

    /// The current faces of `label`. The limits of a label are the faces that
    /// bound its piece of a divided face.
    fn labelled_faces(
        &self,
        label: &NamedRecord<'a>,
        current: &CurrentFaces,
        meeting: &Meeting<'_>,
    ) -> Result<Option<Vec<FaceId>>, CodecError> {
        if label.class() != FACE_LABEL {
            return Ok(None);
        }
        let Some(location) = self.named.target(label, "_Support") else {
            return Ok(None);
        };
        let Some(faces) = self.faces_at(location, current)? else {
            return Ok(None);
        };
        if !limited(label) {
            return Ok(Some(faces.to_vec()));
        }
        let mut limits = Vec::new();
        for limit in label.fields().entities(PIECE_LIMITS) {
            let Some(location) = self.named.record(self.graph, *limit) else {
                return Ok(None);
            };
            let Some(limit) = self.faces_at(location, current)? else {
                return Ok(None);
            };
            limits.push(limit);
        }
        Ok((!limits.is_empty())
            .then(|| meeting.piece(faces, &limits))
            .flatten())
    }

    fn labelled_edges(
        &self,
        label: &NamedRecord<'a>,
        current: &CurrentFaces,
        meeting: &Meeting<'_>,
    ) -> Result<Option<Vec<EdgeId>>, CodecError> {
        if limited(label) {
            return Ok(None);
        }
        let sides = ["_Supports", "_LeftSupport", "_RightSupport"]
            .iter()
            .flat_map(|name| label.fields().entities(name))
            .map(|side| self.named.record(self.graph, *side))
            .collect::<Option<Vec<_>>>();
        let Some([first, second]) = sides.as_deref() else {
            return Ok(None);
        };
        let first = self.labelled_faces(first, current, meeting)?;
        let second = self.labelled_faces(second, current, meeting)?;
        Ok(first
            .zip(second)
            .and_then(|(first, second)| meeting.chain(&first, &second)))
    }

    /// The plane feature that a face label names without a face of a body.
    fn labelled_plane(&self, label: &NamedRecord<'a>) -> Option<PmiTarget> {
        let location = self.named.target(label, "_Support")?;
        let (nodes, entities) = self.nodes(location)?;
        let ([node], [Some(entity)]) = (nodes.as_slice(), entities.as_slice()) else {
            return None;
        };
        let class = self.named.record(self.graph, *entity)?.class();
        (node.key.is_empty() && matches!(classes::operation(class), Operation::Plane))
            .then_some(())?;
        let feature = self.stated.features.get(entity)?.clone();
        Some(PmiTarget::Feature { feature })
    }
}
