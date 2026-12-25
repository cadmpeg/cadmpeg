// SPDX-License-Identifier: Apache-2.0
//! Bind bounded-face nodes to complete historical face boundaries.

use super::cache::SnapshotCache;
use crate::history_records::fast_map::{FastMap, FastSet};
use crate::history_records::keyed_rows::KeyedRows;
use crate::history_records::sole_relation_members;
use crate::history_records::{AsmHistoricalRelation, AsmHistoricalTopology};
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::feature::scope_layout::sole;
use crate::records::topology::face::{
    prefix_operand_count, prefix_operand_ordinals, DesignFaceOperand, DesignFaceRecipeStructure,
};
use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use cadmpeg_core::matching;
use std::collections::BTreeSet;
use std::convert::Infallible;

mod mixed_nodes;
pub(super) mod own_name;

// resource-cap: MAX_FACE_RECIPE_MATCH_WORK = 4
pub(super) const MAX_FACE_RECIPE_MATCH_WORK: usize = 1 << 22;
const FAN_MATCH_PASSES: usize = 6;

pub(super) fn bind_operation_operand<'a>(
    operand: &mut DesignFaceOperand,
    kind: &DesignFeatureKind,
    topology: &'a AsmHistoricalTopology,
    indices: &mut SnapshotCache<'a, AsmHistoricalTopology, FaceRecipeIndex>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    if operand.recipe_kind != crate::records::recipes::ConstructionRecipeKind::BoundedFace
        || !matches!(
            kind,
            DesignFeatureKind::MoveFace | DesignFeatureKind::OffsetFaces | DesignFeatureKind::Shell
        )
    {
        return None;
    }
    if !FaceRecipeIndex::reads(operand) {
        operand.resolved_face_slots.clear();
        return None;
    }
    let index = indices.get(topology, FaceRecipeIndex::new);
    let resolved = if matches!(kind, DesignFeatureKind::Shell) {
        index.resolve_loop_program(operand, &WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK))
    } else {
        let direct = index.resolve(operand);
        if direct.is_none()
            && matches!(kind, DesignFeatureKind::OffsetFaces)
            && FaceRecipeIndex::counted(operand).is_some()
        {
            index.resolve_boundary_program(operand, &WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK))
        } else {
            Ok(direct)
        }
    };
    let face = match resolved {
        Ok(face) => face,
        Err(BudgetExhausted) => {
            operand.resolved_face_slots.clear();
            return Some(crate::loss::F3dLossCode::FaceRecipeMatchWorkExceeded.note(format!(
                    "Operand {} exhausted MAX_FACE_RECIPE_MATCH_WORK ({MAX_FACE_RECIPE_MATCH_WORK}) while assigning counted face nodes to boundary edges; its source recipe is retained.",
                    operand.id
                )));
        }
    };
    operand.resolved_face_slots = face.into_iter().collect();
    None
}

struct Corner {
    face: i64,
    /// The edge of the coedge that ends at the vertex, then the edge of the
    /// coedge that starts there.
    edges: [i64; 2],
    /// Whether the loop states that order. A loop of two edges does not, and
    /// neither does a corner at which one edge meets itself.
    ordered: bool,
}

/// The faces around one end of an edge.
struct Fan {
    faces: Vec<i64>,
    /// Whether `faces` runs against the coedges of the loops, or `None` when
    /// the loops do not state one direction.
    against_loops: Option<bool>,
}

/// The direction in which an endpoint clause lists the faces around a vertex.
#[derive(Clone, Copy)]
enum ClauseDirection {
    /// Not known.
    Either,
    /// Against the coedges of the loops of the faces.
    AgainstLoops,
}

const BOTH_DIRECTIONS: &[bool] = &[false, true];

/// Which faces of the topology one prefix operand of a recipe supplies.
#[derive(Clone, Copy, PartialEq)]
enum Lanes {
    /// The faces that any nonnegative Design reference of the operand names.
    Any,
    /// The faces that any Design reference of the operand names.
    PriorFeature,
    /// The faces that every nonnegative Design reference of the operand names.
    EveryName,
}

struct BoundaryRecipe<'a> {
    lanes: Vec<BTreeSet<i64>>,
    nodes: Vec<&'a DesignFaceRecipeStructure>,
    candidates: BTreeSet<i64>,
}

pub(super) struct FaceRecipeIndex {
    boundaries: FastMap<i64, Vec<i64>>,
    loops: FastMap<i64, Vec<std::ops::Range<usize>>>,
    edge_faces: FastMap<i64, Vec<i64>>,
    endpoints: FastMap<i64, Option<[i64; 2]>>,
    corners: FastMap<i64, Vec<Corner>>,
    vertex_edges: FastMap<i64, Vec<i64>>,
}

fn members_by_owner<'a>(
    relations: &'a crate::history_records::SharedVec<AsmHistoricalRelation>,
) -> impl Fn(i64) -> Option<&'a [i64]> {
    let ordered = relations.in_key_order()
        && relations
            .iter()
            .zip(relations.iter().skip(1))
            .all(|(a, b)| a.owner_ref < b.owner_ref);
    move |owner| {
        if !ordered {
            return sole_relation_members(relations, owner);
        }
        let index = relations
            .binary_search_by_key(&owner, |row| row.owner_ref)
            .ok()?;
        Some(relations[index].member_refs.as_slice())
    }
}

/// A compact corner vertex record: either one vertex, or two vertices for a
/// two-edge loop sharing both endpoints.
#[derive(Clone, Copy)]
struct CornerVertices {
    slots: [i64; 2],
    len: u8,
}

impl CornerVertices {
    #[inline]
    fn as_slice(&self) -> &[i64] {
        &self.slots[..usize::from(self.len)]
    }
}

/// The vertices at which each edge of a loop meets the next edge. That is one
/// vertex, except in a loop of two edges between two vertices: its first edge
/// gives both and its second edge gives none.
///
/// Two consecutive edges that share both vertices, such as the two uses of an
/// edge that ends inside the face, meet at the end that the loop reaches by
/// the first of them.
fn loop_corner_vertices_into(
    edges: &[i64],
    endpoints: &FastMap<i64, Option<[i64; 2]>>,
    ends_buf: &mut Vec<[i64; 2]>,
    vertices: &mut Vec<CornerVertices>,
) -> bool {
    ends_buf.clear();
    ends_buf.reserve(edges.len());
    for edge in edges {
        let Some(Some(end)) = endpoints.get(edge) else {
            return false;
        };
        ends_buf.push(*end);
    }
    let count = ends_buf.len();
    vertices.clear();
    vertices.reserve(count);
    for (ordinal, ends_here) in ends_buf.iter().enumerate() {
        let next = ends_buf[(ordinal + 1) % count];
        let mut shared = [0_i64; 2];
        let mut shared_len = 0_usize;
        for &vertex in ends_here {
            if next.contains(&vertex) && !shared[..shared_len].contains(&vertex) {
                shared[shared_len] = vertex;
                shared_len += 1;
            }
        }
        if shared_len == 2 && shared[0] > shared[1] {
            shared.swap(0, 1);
        }
        match (shared_len, count) {
            (0, _) => return false,
            (2, 2) if ordinal == 1 => {
                vertices.clear();
                vertices.push(CornerVertices {
                    slots: shared,
                    len: 2,
                });
                vertices.push(CornerVertices {
                    slots: [0, 0],
                    len: 0,
                });
                return true;
            }
            (1, _) => vertices.push(CornerVertices {
                slots: [shared[0], 0],
                len: 1,
            }),
            _ => vertices.push(CornerVertices {
                slots: [0, 0],
                len: 0,
            }),
        }
    }
    let Some(first) = vertices.iter().position(|shared| shared.len > 0) else {
        return false;
    };
    for ordinal in (first + 1..first + count).map(|ordinal| ordinal % count) {
        if vertices[ordinal].len == 0 {
            let reached = vertices[(ordinal + count - 1) % count].slots[0];
            let Some(vertex) = ends_buf[ordinal]
                .into_iter()
                .find(|vertex| *vertex != reached)
            else {
                return false;
            };
            vertices[ordinal] = CornerVertices {
                slots: [vertex, 0],
                len: 1,
            };
        }
    }
    true
}

#[cfg(test)]
fn loop_corner_vertices(
    edges: &[i64],
    endpoints: &FastMap<i64, Option<[i64; 2]>>,
) -> Option<Vec<Vec<i64>>> {
    let mut ends_buf = Vec::new();
    let mut vertices_buf = Vec::new();
    if !loop_corner_vertices_into(edges, endpoints, &mut ends_buf, &mut vertices_buf) {
        return None;
    }
    Some(
        vertices_buf
            .into_iter()
            .map(|cv| cv.as_slice().to_vec())
            .collect(),
    )
}

impl FaceRecipeIndex {
    pub(super) fn new(topology: &AsmHistoricalTopology) -> Self {
        let endpoints = super::topology_cache::endpoint_index(topology);
        let mut boundaries = FastMap::with_capacity_and_hasher(
            topology.faces.len(),
            std::hash::BuildHasherDefault::default(),
        );
        let mut face_loops = FastMap::with_capacity_and_hasher(
            topology.faces.len(),
            std::hash::BuildHasherDefault::default(),
        );
        let mut edge_faces = FastMap::<_, Vec<_>>::with_capacity_and_hasher(
            topology.edges.len(),
            std::hash::BuildHasherDefault::default(),
        );
        let mut corners = FastMap::<_, Vec<_>>::with_capacity_and_hasher(
            topology.vertices.len(),
            std::hash::BuildHasherDefault::default(),
        );
        let mut vertex_edges = FastMap::<_, Vec<_>>::with_capacity_and_hasher(
            topology.vertices.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for row in &topology.edge_vertices {
            for vertex in [row.start_vertex, row.end_vertex] {
                let edges = vertex_edges.entry(vertex).or_default();
                if !edges.contains(&row.edge) {
                    edges.push(row.edge);
                }
            }
        }
        let coedge_rows = KeyedRows::indexed(&topology.coedge_topology);
        let loops_of = members_by_owner(&topology.face_loops);
        let coedges_of = members_by_owner(&topology.loop_coedges);
        let mut edges_buf = Vec::new();
        let mut ends_buf = Vec::new();
        let mut vertices_buf = Vec::new();
        for &face in &topology.faces {
            let Some(loops) = loops_of(face) else {
                continue;
            };
            let mut boundary = Vec::new();
            let mut loop_boundaries = Vec::new();
            let mut face_corners = Vec::new();
            let complete = loops.iter().all(|&loop_| {
                let Some(coedges) = coedges_of(loop_) else {
                    return false;
                };
                if coedges.is_empty() {
                    return false;
                }
                edges_buf.clear();
                edges_buf.reserve(coedges.len());
                for &coedge in coedges {
                    let Some(row) = coedge_rows.sole(coedge) else {
                        return false;
                    };
                    if row.owner_loop != loop_ {
                        return false;
                    }
                    edges_buf.push(row.edge);
                }
                if !loop_corner_vertices_into(
                    &edges_buf,
                    &endpoints,
                    &mut ends_buf,
                    &mut vertices_buf,
                ) {
                    return false;
                }
                for (ordinal, shared) in vertices_buf.iter().enumerate() {
                    let edge = edges_buf[ordinal];
                    let next = edges_buf[(ordinal + 1) % edges_buf.len()];
                    let ordered = edge != next && shared.len == 1;
                    for &vertex in shared.as_slice() {
                        face_corners.push((
                            vertex,
                            Corner {
                                face,
                                edges: [edge, next],
                                ordered,
                            },
                        ));
                    }
                }
                let start = boundary.len();
                boundary.extend_from_slice(&edges_buf);
                loop_boundaries.push(start..boundary.len());
                true
            });
            if complete && !boundary.is_empty() {
                for &edge in &boundary {
                    edge_faces.entry(edge).or_default().push(face);
                }
                for (vertex, corner) in face_corners {
                    corners.entry(vertex).or_default().push(corner);
                }
                boundaries.insert(face, boundary);
                face_loops.insert(face, loop_boundaries);
            }
        }
        Self {
            boundaries,
            loops: face_loops,
            edge_faces,
            endpoints,
            corners,
            vertex_edges,
        }
    }

    /// Whether every edge of the topology that meets `vertex`, including
    /// the edges of faces without a complete boundary, bounds a corner there.
    fn corners_cover_vertex_edges(&self, vertex: i64, corners: &[Corner]) -> bool {
        self.vertex_edges.get(&vertex).is_some_and(|edges| {
            edges
                .iter()
                .all(|edge| corners.iter().any(|corner| corner.edges.contains(edge)))
        })
    }

    fn fan(&self, edge: i64, vertex: i64, first_face: i64) -> Option<Fan> {
        let corners = self.corners.get(&vertex)?;
        let mut current_edge = edge;
        let mut previous = None;
        let mut visited = FastSet::default();
        let mut faces = Vec::new();
        let mut directions = BTreeSet::new();
        loop {
            let mut matches = corners.iter().enumerate().filter(|(index, corner)| {
                Some(*index) != previous
                    && corner.edges.contains(&current_edge)
                    && (!faces.is_empty() || corner.face == first_face)
            });
            let (index, corner) = matches.next()?;
            if matches.next().is_some() || !visited.insert(index) {
                return None;
            }
            faces.push(corner.face);
            if corner.ordered {
                directions.insert(corner.edges[1] == current_edge);
            }
            current_edge = if corner.edges[0] == current_edge {
                corner.edges[1]
            } else {
                corner.edges[0]
            };
            if current_edge == edge {
                return (visited.len() == corners.len()).then(|| Fan {
                    faces,
                    against_loops: directions
                        .first()
                        .copied()
                        .filter(|_| directions.len() == 1),
                });
            }
            previous = Some(index);
        }
    }

    /// The faces around the one vertex of the closed `edge`: the corners of
    /// one side of the edge, then those of the other side, each against the
    /// coedges of the loops. A seam edge of a face that meets the vertex gives
    /// that face two corners.
    fn closed_edge_fan(&self, edge: i64, vertex: i64) -> Option<Vec<i64>> {
        let corners = self.corners.get(&vertex)?;
        if !self.corners_cover_vertex_edges(vertex, corners)
            || corners
                .iter()
                .any(|corner| !corner.ordered && corner.edges[0] != corner.edges[1])
        {
            return None;
        }
        let leaving_by = |edge: i64| {
            corners
                .iter()
                .enumerate()
                .filter(move |(_, corner)| corner.edges[1] == edge)
                .map(|(index, _)| index)
        };
        let mut faces = Vec::new();
        let mut visited = FastSet::default();
        for start in leaving_by(edge) {
            let mut index = start;
            loop {
                if !visited.insert(index) {
                    return None;
                }
                faces.push(corners[index].face);
                let arriving = corners[index].edges[0];
                if arriving == edge {
                    break;
                }
                let mut following = leaving_by(arriving);
                index = following.next()?;
                if following.next().is_some() {
                    return None;
                }
            }
        }
        (leaving_by(edge).count() == 2 && visited.len() == corners.len()).then_some(faces)
    }

    fn branching_fan_matches(
        &self,
        edge: i64,
        vertex: i64,
        first_face: i64,
        ordinals: &[i32],
        lanes: &[BTreeSet<i64>],
    ) -> bool {
        let Some(corners) = self.corners.get(&vertex) else {
            return false;
        };
        if ordinals.len() != corners.len()
            || !self.corners_cover_vertex_edges(vertex, corners)
            || corners
                .iter()
                .any(|corner| corner.edges[0] == corner.edges[1])
        {
            return false;
        }
        let mut incidence = FastMap::<_, Vec<_>>::default();
        for (index, corner) in corners.iter().enumerate() {
            for &incident in &corner.edges {
                incidence.entry(incident).or_default().push(index);
            }
        }
        if incidence.get(&edge).is_none_or(|uses| uses.len() != 2)
            || incidence.values().filter(|uses| uses.len() == 4).count() != 1
            || incidence.values().any(|uses| !matches!(uses.len(), 2 | 4))
        {
            return false;
        }
        let Some(ordinal_lanes) = ordinals
            .iter()
            .map(|&ordinal| usize::try_from(ordinal).ok().and_then(|i| lanes.get(i)))
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        (0..corners.len()).any(|start| {
            [false, true].into_iter().any(|reverse| {
                let pattern = (0..corners.len())
                    .map(|offset| {
                        let index = if reverse {
                            (start + corners.len() - offset) % corners.len()
                        } else {
                            (start + offset) % corners.len()
                        };
                        ordinal_lanes[index]
                    })
                    .collect::<Vec<_>>();
                corner_walk_matches(edge, first_face, corners, &incidence, &pattern)
            })
        })
    }

    fn node_incident_matches(
        &self,
        node: &DesignFaceRecipeStructure,
        edge: i64,
        lanes: &[BTreeSet<i64>],
    ) -> bool {
        let Some(faces) = self.edge_faces.get(&edge) else {
            return false;
        };
        let [left, right] = faces.as_slice() else {
            return false;
        };
        let Some(root) = usize::try_from(node.root).ok().and_then(|i| lanes.get(i)) else {
            return false;
        };
        let Some(other) = usize::try_from(node.prelude[0])
            .ok()
            .and_then(|i| lanes.get(i))
        else {
            return false;
        };
        root.contains(left) && other.contains(right) || root.contains(right) && other.contains(left)
    }

    /// The edges of `edges` that `node` binds: the faces of `lanes` that its
    /// incident pair names bound the edge, and the faces around the ends of
    /// the edge match its endpoint clauses in the stored direction. A node
    /// without endpoint clauses binds every closed edge between its faces.
    pub(super) fn node_edges(
        &self,
        node: &DesignFaceRecipeStructure,
        lanes: &[BTreeSet<i64>],
        edges: &[i64],
    ) -> Vec<i64> {
        edges
            .iter()
            .copied()
            .filter(|&edge| self.node_matches(node, edge, lanes, ClauseDirection::AgainstLoops))
            .collect()
    }

    fn node_matches(
        &self,
        node: &DesignFaceRecipeStructure,
        edge: i64,
        lanes: &[BTreeSet<i64>],
        direction: ClauseDirection,
    ) -> bool {
        if !self.node_incident_matches(node, edge, lanes) {
            return false;
        }
        let faces = &self.edge_faces[&edge];
        let left = faces[0];
        let Some(&Some(vertices)) = self.endpoints.get(&edge) else {
            return false;
        };
        let closed = vertices[0] == vertices[1];
        if node.sides.is_empty() {
            return closed;
        }
        let ordinals = |side: usize| node.sides[side].values().collect::<Vec<_>>();
        let fans = (!closed && node.sides.len() > 1)
            .then(|| vertices.map(|vertex| self.fan(edge, vertex, left)));
        let Ok(holds) = sides_hold(node.sides.len(), vertices, |side, end| {
            let ordinals = ordinals(side);
            Ok::<_, Infallible>(match fans.as_ref().map(|fans| &fans[end]) {
                None => self
                    .closed_edge_fan(edge, vertices[end])
                    .is_some_and(|fan| fan_matches(&ordinals, &fan, lanes)),
                Some(Some(fan)) => {
                    let reversed = match (direction, fan.against_loops) {
                        (ClauseDirection::AgainstLoops, Some(true)) => &[false],
                        (ClauseDirection::AgainstLoops, Some(false)) => &[true],
                        _ => BOTH_DIRECTIONS,
                    };
                    fan_matches_in(&ordinals, &fan.faces, lanes, reversed)
                }
                Some(None) => {
                    self.branching_fan_matches(edge, vertices[end], left, &ordinals, lanes)
                }
            })
        });
        holds
    }

    pub(super) fn resolve(&self, operand: &DesignFaceOperand) -> Option<i64> {
        self.resolve_boundary(operand, false)
    }

    pub(super) fn resolve_prior_feature(&self, operand: &DesignFaceOperand) -> Option<i64> {
        let reference = operand.recipe_references.first()?.design_reference;
        if reference >= 0
            || operand
                .recipe_references
                .iter()
                .any(|held| held.design_reference != reference)
        {
            return None;
        }
        self.resolve_prepared_boundary(&self.prepare(operand, Lanes::PriorFeature)?, false)
    }

    /// The one face whose complete boundary the nodes of `operand` bind when
    /// each prefix operand also supplies the faces that its negative Design
    /// references name. `None` for an operand without a negative reference.
    pub(super) fn resolve_earlier_features(
        &self,
        operand: &DesignFaceOperand,
        work: &WorkBudget,
    ) -> Result<Option<i64>, BudgetExhausted> {
        if operand
            .recipe_references
            .iter()
            .all(|reference| reference.design_reference >= 0)
        {
            return Ok(None);
        }
        let Some(recipe) = self.prepare(operand, Lanes::PriorFeature) else {
            return Ok(None);
        };
        self.resolve_program(&recipe, false, work)
    }

    /// Resolves a counted bounded-face recipe some of whose prefix operands
    /// bind no tagged face under their token: each such lane holds every
    /// preceding face that `feature_faces` gives for the operand's first
    /// Design reference. Several lanes can then hold the same faces, so a node
    /// can match several boundary edges; the nodes need one node-to-edge
    /// bijection over a complete boundary, and exactly one face may admit it.
    pub(super) fn resolve_feature_side_lanes(
        &self,
        operand: &DesignFaceOperand,
        feature_faces: &dyn Fn(i64) -> Vec<i64>,
    ) -> Result<Option<i64>, BudgetExhausted> {
        let Some(recipe) = self.prepare_lanes(operand, Lanes::Any, Some(feature_faces)) else {
            return Ok(None);
        };
        self.resolve_program(&recipe, false, &WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK))
    }

    /// The faces whose complete boundaries the counted recipe of `operand`
    /// binds, or `None` where the index cannot read the recipe.
    pub(super) fn complete_boundaries(&self, operand: &DesignFaceOperand) -> Option<Vec<i64>> {
        Some(self.bindings(&self.prepare(operand, Lanes::Any)?, false))
    }

    /// The one face of several complete bindings of `operand` that also binds
    /// when each prefix operand supplies only the faces that carry all of its
    /// nonnegative Design references.
    pub(super) fn resolve_every_name(&self, operand: &DesignFaceOperand) -> Option<i64> {
        let any = self.bindings(&self.prepare(operand, Lanes::Any)?, false);
        if any.len() < 2 {
            return None;
        }
        let named = self.bindings(&self.prepare(operand, Lanes::EveryName)?, false);
        let mut kept = named.into_iter().filter(|face| any.contains(face));
        let face = kept.next()?;
        kept.next().is_none().then_some(face)
    }

    /// Whether the nodes of the recipe of `operand` bind the complete boundary,
    /// or one complete loop, of `face` and of no other face.
    pub(super) fn binds_face(&self, operand: &DesignFaceOperand, face: i64) -> bool {
        self.resolve(operand) == Some(face)
            || self.resolve_every_name(operand) == Some(face)
            || self.resolve_loop(operand) == Some(face)
            || self
                .resolve_boundary_program(operand, &WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK))
                .is_ok_and(|bound| bound == Some(face))
    }

    pub(super) fn resolve_loop(&self, operand: &DesignFaceOperand) -> Option<i64> {
        if operand
            .recipe_nodes
            .iter()
            .any(|node| !node.has_two_side_clauses())
        {
            return None;
        }
        self.resolve_boundary(operand, true)
    }

    /// Whether an index can resolve `operand`: a bounded-face recipe whose
    /// counted program states one structure per node, each over reference
    /// ordinals the recipe holds. The index answers no other operand, so a
    /// caller builds it only for one that passes.
    pub(super) fn reads(operand: &DesignFaceOperand) -> bool {
        Self::counted(operand).is_some() || mixed_nodes::has_mixed_counted_recipe(operand)
    }

    /// The reference ordinals and node structures of a counted bounded-face
    /// recipe.
    fn counted(
        operand: &DesignFaceOperand,
    ) -> Option<(Vec<usize>, Vec<&DesignFaceRecipeStructure>)> {
        use crate::design::decode::operands::{face_recipe_program_kind, FaceRecipeProgramKind};
        if operand.recipe_kind != crate::records::recipes::ConstructionRecipeKind::BoundedFace {
            return None;
        }
        let FaceRecipeProgramKind::Counted { header_value } =
            face_recipe_program_kind(&operand.recipe_program)?
        else {
            return None;
        };
        if header_value != operand.recipe_nodes.len() || header_value == 0 {
            return None;
        }
        let ordinals = prefix_operand_ordinals(&operand.recipe_references)?;
        let nodes = operand
            .recipe_nodes
            .iter()
            .map(|node| node.recipe_structure.as_ref())
            .collect::<Option<Vec<_>>>()?;
        let operand_count = prefix_operand_count(&ordinals);
        if nodes
            .iter()
            .any(|node| !node.has_boundary_edge_ordinals_below(operand_count))
        {
            return None;
        }
        Some((ordinals, nodes))
    }

    fn prepare<'a>(
        &self,
        operand: &'a DesignFaceOperand,
        reading: Lanes,
    ) -> Option<BoundaryRecipe<'a>> {
        self.prepare_lanes(operand, reading, None)
    }

    /// Prepares the recipe of `operand`; with `feature_faces`, each prefix
    /// operand whose references all name positive Design references and bind
    /// no tagged face or edge takes the faces that `feature_faces` gives for
    /// its first Design reference.
    fn prepare_lanes<'a>(
        &self,
        operand: &'a DesignFaceOperand,
        reading: Lanes,
        feature_faces: Option<&dyn Fn(i64) -> Vec<i64>>,
    ) -> Option<BoundaryRecipe<'a>> {
        let (ordinals, nodes) = Self::counted(operand)?;
        let mut lanes = Vec::<BTreeSet<i64>>::new();
        let mut named = Vec::<bool>::new();
        for (reference, &ordinal) in operand.recipe_references.iter().zip(&ordinals) {
            if ordinal == lanes.len() {
                lanes.push(BTreeSet::new());
                named.push(false);
            }
            let lane = lanes.get_mut(ordinal)?;
            if reference.design_reference < 0 && reading != Lanes::PriorFeature {
                continue;
            }
            let faces = super::face_resolution::effective_faces(reference)
                .iter()
                .filter_map(|face| super::body_closures::stable_ref(face.as_str()))
                .filter(|slot| self.boundaries.contains_key(slot));
            if reading == Lanes::EveryName && named[ordinal] {
                let faces = faces.collect::<BTreeSet<_>>();
                lane.retain(|slot| faces.contains(slot));
            } else {
                lane.extend(faces);
            }
            named[ordinal] = true;
        }
        if let Some(feature_faces) = feature_faces {
            if lanes.iter().all(BTreeSet::is_empty) {
                return None;
            }
            let mut filled = false;
            for (ordinal, lane) in lanes.iter_mut().enumerate() {
                let mut held = operand
                    .recipe_references
                    .iter()
                    .zip(&ordinals)
                    .filter(|(_, held)| **held == ordinal)
                    .map(|(reference, _)| reference)
                    .peekable();
                let Some(first) = held.peek().map(|reference| reference.design_reference) else {
                    continue;
                };
                if !lane.is_empty()
                    || held.any(|reference| {
                        reference.design_reference < 0
                            || !reference.candidate_faces.is_empty()
                            || !reference.candidate_edges.is_empty()
                            || !reference.alternate_selector_faces.is_empty()
                    })
                {
                    continue;
                }
                lane.extend(
                    feature_faces(first)
                        .into_iter()
                        .filter(|slot| self.boundaries.contains_key(slot)),
                );
                filled |= !lane.is_empty();
            }
            if !filled {
                return None;
            }
        }
        let mut candidates = None::<BTreeSet<i64>>;
        for node in &nodes {
            let mut incident = lanes[usize::try_from(node.root).ok()?].clone();
            incident.extend(&lanes[usize::try_from(node.prelude[0]).ok()?]);
            candidates = Some(match candidates {
                Some(previous) => previous.intersection(&incident).copied().collect(),
                None => incident,
            });
        }
        Some(BoundaryRecipe {
            lanes,
            nodes,
            candidates: candidates?,
        })
    }

    fn resolve_boundary(&self, operand: &DesignFaceOperand, single_loop: bool) -> Option<i64> {
        self.resolve_prepared_boundary(&self.prepare(operand, Lanes::Any)?, single_loop)
    }

    fn resolve_prepared_boundary(
        &self,
        recipe: &BoundaryRecipe<'_>,
        single_loop: bool,
    ) -> Option<i64> {
        match self.bindings(recipe, single_loop)[..] {
            [face] => Some(face),
            _ => None,
        }
    }

    /// The faces with a ring whose edges the nodes of `recipe` bind one to
    /// one, each node to its only choice. A candidate face without a boundary
    /// vetoes every binding.
    fn bindings(&self, recipe: &BoundaryRecipe<'_>, single_loop: bool) -> Vec<i64> {
        let BoundaryRecipe {
            lanes,
            nodes,
            candidates,
        } = recipe;
        let mut resolved = Vec::new();
        for &face in candidates {
            let Some(mut rings) = self.rings(face, single_loop, nodes.len()) else {
                return Vec::new();
            };
            let bound = rings.any(|ring| {
                let mut covered = FastSet::default();
                nodes.iter().all(|node| {
                    sole(ring.iter().copied().filter(|edge| {
                        self.node_matches(node, *edge, lanes, ClauseDirection::Either)
                    }))
                    .is_some_and(|edge| covered.insert(edge))
                })
            });
            if bound {
                resolved.push(face);
            }
        }
        resolved
    }

    /// The edge rings of `face` that `count` nodes can bind one to one: its
    /// whole boundary, or each of its loops where `single_loop`. `None` for a
    /// face without a complete boundary.
    fn rings(
        &self,
        face: i64,
        single_loop: bool,
        count: usize,
    ) -> Option<impl Iterator<Item = &[i64]>> {
        let boundary = self.boundaries.get(&face)?;
        let loops = self.loops.get(&face)?;
        let whole = (!single_loop).then_some(0..boundary.len());
        let loops = single_loop.then_some(loops).into_iter().flatten().cloned();
        Some(
            whole
                .into_iter()
                .chain(loops)
                .map(|range| &boundary[range])
                .filter(move |ring| {
                    ring.len() == count && ring.iter().collect::<FastSet<_>>().len() == count
                }),
        )
    }

    /// The one face whose complete boundary the nodes of `operand` bind by
    /// their incident faces, else by the program of the recipe.
    pub(super) fn resolve_complete(
        &self,
        operand: &DesignFaceOperand,
        work: &WorkBudget,
    ) -> Result<Option<i64>, BudgetExhausted> {
        match self.resolve(operand) {
            None => self.resolve_boundary_program(operand, work),
            face => Ok(face),
        }
    }

    pub(super) fn resolve_boundary_program(
        &self,
        operand: &DesignFaceOperand,
        work: &WorkBudget,
    ) -> Result<Option<i64>, BudgetExhausted> {
        if let Some(recipe) = self.prepare(operand, Lanes::Any) {
            return self.resolve_program(&recipe, false, work);
        }
        mixed_nodes::resolve_mixed_boundary_program(self, operand, work)
    }

    pub(super) fn resolve_loop_program(
        &self,
        operand: &DesignFaceOperand,
        work: &WorkBudget,
    ) -> Result<Option<i64>, BudgetExhausted> {
        let Some(recipe) = self.prepare(operand, Lanes::Any) else {
            return Ok(None);
        };
        self.resolve_program(&recipe, true, work)
    }

    fn resolve_program(
        &self,
        recipe: &BoundaryRecipe<'_>,
        single_loop: bool,
        work: &WorkBudget,
    ) -> Result<Option<i64>, BudgetExhausted> {
        let BoundaryRecipe {
            lanes,
            nodes,
            candidates,
        } = recipe;
        self.resolve_nodes(candidates, nodes, single_loop, work, |_, node, edge| {
            if !self.node_incident_matches(node, edge, lanes) {
                return Ok(false);
            }
            self.charge_match(edge, work)?;
            Ok(self.node_matches(node, edge, lanes, ClauseDirection::Either))
        })
    }

    /// The one face of `candidates` with a ring in which each of `nodes` can
    /// take an edge of its own. `binds` states whether a node can bind an edge
    /// of a face. A candidate face without a boundary vetoes every binding.
    fn resolve_nodes<N>(
        &self,
        candidates: &BTreeSet<i64>,
        nodes: &[N],
        single_loop: bool,
        work: &WorkBudget,
        binds: impl Fn(i64, &N, i64) -> Result<bool, BudgetExhausted>,
    ) -> Result<Option<i64>, BudgetExhausted> {
        let mut resolved = None;
        for &face in candidates {
            let Some(rings) = self.rings(face, single_loop, nodes.len()) else {
                return Ok(None);
            };
            for ring in rings {
                if !nodes_take_edges(nodes, ring, work, |node, edge| binds(face, node, edge))? {
                    continue;
                }
                if resolved.is_some_and(|previous| previous != face) {
                    return Ok(None);
                }
                resolved = Some(face);
            }
        }
        Ok(resolved)
    }

    /// Charges the comparison of the faces around the ends of `edge`.
    fn charge_match(&self, edge: i64, work: &WorkBudget) -> Result<(), BudgetExhausted> {
        let cost = self.match_work(edge).ok_or(BudgetExhausted)?;
        work.charge_by(cost).then_some(()).ok_or(BudgetExhausted)
    }

    fn match_work(&self, edge: i64) -> Option<usize> {
        let Some(Some(vertices)) = self.endpoints.get(&edge) else {
            return Some(1);
        };
        vertices.iter().try_fold(1usize, |total, vertex| {
            let corners = self.corners.get(vertex).map_or(0, Vec::len);
            total.checked_add(
                corners
                    .checked_mul(corners)?
                    .checked_mul(FAN_MATCH_PASSES)?,
            )
        })
    }
}

/// Whether the endpoint clauses of a node hold at the ends of an edge between
/// `vertices`: its one clause at the one vertex of a closed edge, or its two
/// clauses at the two ends in either order. `holds` tests a clause at an end.
fn sides_hold<E>(
    clauses: usize,
    vertices: [i64; 2],
    holds: impl Fn(usize, usize) -> Result<bool, E>,
) -> Result<bool, E> {
    let closed = vertices[0] == vertices[1];
    if clauses == 0 || closed != (clauses == 1) {
        return Ok(false);
    }
    if closed {
        return holds(0, 0);
    }
    Ok(holds(0, 0)? && holds(1, 1)? || holds(0, 1)? && holds(1, 0)?)
}

/// Whether each of `nodes` can take an edge of its own from `ring`, where
/// `binds` states whether a node can bind an edge.
fn nodes_take_edges<N>(
    nodes: &[N],
    ring: &[i64],
    work: &WorkBudget,
    binds: impl Fn(&N, i64) -> Result<bool, BudgetExhausted>,
) -> Result<bool, BudgetExhausted> {
    let mut choices = Vec::with_capacity(nodes.len());
    for node in nodes {
        let mut edges = Vec::new();
        for &edge in ring {
            if !work.charge() {
                return Err(BudgetExhausted);
            }
            if binds(node, edge)? {
                edges.push(edge);
            }
        }
        if edges.is_empty() {
            return Ok(false);
        }
        choices.push(edges);
    }
    has_distinct_edges(&choices, work)
}

/// Whether each node can take an edge of its own out of its choices.
fn has_distinct_edges(choices: &[Vec<i64>], work: &WorkBudget) -> Result<bool, BudgetExhausted> {
    let edges = matching::complete_within(
        choices.len(),
        |node| choices[node].iter().copied(),
        || work.charge().then_some(()).ok_or(BudgetExhausted),
    )?;
    Ok(edges.is_some())
}

fn corner_walk_matches(
    edge: i64,
    first_face: i64,
    corners: &[Corner],
    incidence: &FastMap<i64, Vec<usize>>,
    pattern: &[&BTreeSet<i64>],
) -> bool {
    let mut stack = vec![(edge, 0)];
    let mut path = Vec::new();
    let mut visited = FastSet::default();
    while let Some((current, next)) = stack.last_mut() {
        if path.len() == corners.len() && *current == edge {
            return true;
        }
        let Some(&index) = incidence
            .get(current)
            .and_then(|choices| choices.get(*next))
        else {
            stack.pop();
            if let Some(previous) = path.pop() {
                visited.remove(&previous);
            }
            continue;
        };
        *next += 1;
        let corner = &corners[index];
        if visited.contains(&index)
            || path.is_empty() && corner.face != first_face
            || !pattern[path.len()].contains(&corner.face)
        {
            continue;
        }
        let following = if corner.edges[0] == *current {
            corner.edges[1]
        } else {
            corner.edges[0]
        };
        if (following == edge) != (path.len() + 1 == corners.len()) {
            continue;
        }
        visited.insert(index);
        path.push(index);
        stack.push((following, 0));
    }
    false
}

/// Whether `ordinals` names the faces of `fan` from any start, in either
/// direction.
fn fan_matches(ordinals: &[i32], fan: &[i64], lanes: &[BTreeSet<i64>]) -> bool {
    fan_matches_in(ordinals, fan, lanes, BOTH_DIRECTIONS)
}

/// [`fan_matches`] in the directions of `reversed` alone.
fn fan_matches_in(
    ordinals: &[i32],
    fan: &[i64],
    lanes: &[BTreeSet<i64>],
    reversed: &[bool],
) -> bool {
    ordinals.len() == fan.len()
        && (0..fan.len()).any(|start| {
            reversed.iter().any(|&reverse| {
                ordinals.iter().enumerate().all(|(offset, ordinal)| {
                    let index = if reverse {
                        (start + fan.len() - offset) % fan.len()
                    } else {
                        (start + offset) % fan.len()
                    };
                    usize::try_from(*ordinal)
                        .ok()
                        .and_then(|ordinal| lanes.get(ordinal))
                        .is_some_and(|lane| lane.contains(&fan[index]))
                })
            })
        })
}

#[cfg(test)]
mod tests;
