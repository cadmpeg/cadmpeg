// SPDX-License-Identifier: Apache-2.0
//! Bind bounded-face nodes to complete historical face boundaries.

use super::cache::SnapshotCache;
use crate::history_records::sole_relation_members;
use crate::history_records::{AsmHistoricalRelation, AsmHistoricalTopology};
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::face::{
    prefix_operand_count, prefix_operand_ordinals, DesignFaceOperand, DesignFaceRecipeStructure,
};
use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

mod mixed_nodes;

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

/// The prefix-operand ordinals of the two faces at the boundary edge of `node`.
fn incident_pair(node: &DesignFaceRecipeStructure) -> [i32; 2] {
    [node.root, node.prelude[0]]
}

/// The prefix operand that names the face of a recipe: the one operand that
/// the incident pair of every node holds. Nodes that all hold two operands in
/// common, or none, do not tell which operand that is.
fn face_operand_ordinal(nodes: &[&DesignFaceRecipeStructure]) -> Option<usize> {
    let [root, other] = incident_pair(nodes.first()?);
    let shared = |ordinal: i32| {
        nodes
            .iter()
            .all(|node| incident_pair(node).contains(&ordinal))
    };
    let ordinal = match (shared(root), shared(other)) {
        (true, false) => root,
        (false, true) => other,
        (true, true) if root == other => root,
        _ => return None,
    };
    usize::try_from(ordinal).ok()
}

/// The faces of `topology` that carry a persistent name of the face of the
/// counted recipe of `operand`.
pub(super) fn named_faces(
    operand: &DesignFaceOperand,
    topology: &AsmHistoricalTopology,
) -> BTreeSet<i64> {
    let Some((ordinals, nodes)) = FaceRecipeIndex::counted(operand) else {
        return BTreeSet::new();
    };
    let Some(named) = face_operand_ordinal(&nodes) else {
        return BTreeSet::new();
    };
    let faces = operand
        .recipe_references
        .iter()
        .zip(&ordinals)
        .filter(|(reference, ordinal)| **ordinal == named && reference.design_reference >= 0)
        .flat_map(|(reference, _)| super::face_resolution::effective_faces(reference));
    super::selection::faces_in_topology(faces, topology)
        .iter()
        .filter_map(|face| super::body_closures::stable_ref(face.as_str()))
        .collect()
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
    boundaries: HashMap<i64, Vec<i64>>,
    loops: HashMap<i64, Vec<std::ops::Range<usize>>>,
    edge_faces: HashMap<i64, Vec<i64>>,
    endpoints: HashMap<i64, Option<[i64; 2]>>,
    corners: HashMap<i64, Vec<Corner>>,
    vertex_edges: HashMap<i64, BTreeSet<i64>>,
}

fn members_by_owner<'a>(
    relations: &'a [AsmHistoricalRelation],
) -> impl Fn(i64) -> Option<&'a [i64]> {
    let ordered = relations.is_sorted_by(|a, b| a.owner_ref < b.owner_ref);
    move |owner| {
        if !ordered {
            return sole_relation_members(relations, owner);
        }
        let index = relations
            .binary_search_by_key(&owner, |row| row.owner_ref)
            .ok()?;
        Some(&relations[index].member_refs)
    }
}

/// The vertices at which each edge of a loop meets the next edge. That is one
/// vertex, except in a loop of two edges between two vertices: its first edge
/// gives both and its second edge gives none.
///
/// Two consecutive edges that share both vertices, such as the two uses of an
/// edge that ends inside the face, meet at the end that the loop reaches by
/// the first of them.
fn loop_corner_vertices(
    edges: &[i64],
    endpoints: &HashMap<i64, Option<[i64; 2]>>,
) -> Option<Vec<Vec<i64>>> {
    let ends = edges
        .iter()
        .map(|edge| *endpoints.get(edge)?)
        .collect::<Option<Vec<_>>>()?;
    let count = ends.len();
    let mut vertices = Vec::with_capacity(count);
    for (ordinal, ends_here) in ends.iter().enumerate() {
        let next = ends[(ordinal + 1) % count];
        let shared = ends_here
            .iter()
            .copied()
            .filter(|vertex| next.contains(vertex))
            .collect::<BTreeSet<_>>();
        vertices.push(match (shared.len(), count) {
            (0, _) => return None,
            (2, 2) if ordinal == 1 => return Some(vec![shared.into_iter().collect(), Vec::new()]),
            (1, _) => shared.into_iter().collect(),
            _ => Vec::new(),
        });
    }
    let first = vertices
        .iter()
        .position(|shared: &Vec<i64>| !shared.is_empty())?;
    for ordinal in (first + 1..first + count).map(|ordinal| ordinal % count) {
        if vertices[ordinal].is_empty() {
            let reached = vertices[(ordinal + count - 1) % count][0];
            let vertex = ends[ordinal]
                .into_iter()
                .find(|vertex| *vertex != reached)?;
            vertices[ordinal].push(vertex);
        }
    }
    Some(vertices)
}

impl FaceRecipeIndex {
    pub(super) fn new(topology: &AsmHistoricalTopology) -> Self {
        let endpoints = super::topology_cache::endpoint_index(topology);
        let mut boundaries = HashMap::new();
        let mut face_loops = HashMap::new();
        let mut edge_faces = HashMap::<_, Vec<_>>::new();
        let mut corners = HashMap::<_, Vec<_>>::new();
        let mut vertex_edges = HashMap::<_, BTreeSet<_>>::new();
        for row in &topology.edge_vertices {
            for vertex in [row.start_vertex, row.end_vertex] {
                vertex_edges.entry(vertex).or_default().insert(row.edge);
            }
        }
        let mut coedge_rows = HashMap::new();
        for row in &topology.coedge_topology {
            coedge_rows
                .entry(row.coedge)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(row));
        }
        let loops_of = members_by_owner(&topology.face_loops);
        let coedges_of = members_by_owner(&topology.loop_coedges);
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
                let mut edges = Vec::new();
                for &coedge in coedges {
                    let Some(Some(row)) = coedge_rows.get(&coedge) else {
                        return false;
                    };
                    if row.owner_loop != loop_ {
                        return false;
                    }
                    edges.push(row.edge);
                }
                let Some(vertices) = loop_corner_vertices(&edges, &endpoints) else {
                    return false;
                };
                for (ordinal, vertices) in vertices.into_iter().enumerate() {
                    let edge = edges[ordinal];
                    let next = edges[(ordinal + 1) % edges.len()];
                    let ordered = edge != next && vertices.len() == 1;
                    for vertex in vertices {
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
                boundary.extend(edges);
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
        let mut visited = HashSet::new();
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
        let mut visited = HashSet::new();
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
        let mut incidence = HashMap::<_, Vec<_>>::new();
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
    /// the edge match its endpoint clauses in the stored direction.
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
        let Some(Some(vertices)) = self.endpoints.get(&edge) else {
            return false;
        };
        let closed = vertices[0] == vertices[1];
        if closed != (node.sides.len() == 1) || node.sides.is_empty() {
            return false;
        }
        let ordinals = |side: usize| {
            let side = &node.sides[side];
            std::iter::once(side.header_value)
                .chain(side.scalars.iter().copied())
                .collect::<Vec<_>>()
        };
        if closed {
            return self
                .closed_edge_fan(edge, vertices[0])
                .is_some_and(|fan| fan_matches(&ordinals(0), &fan, lanes));
        }
        let fans = [
            self.fan(edge, vertices[0], left),
            self.fan(edge, vertices[1], left),
        ];
        let matches = |side: usize, endpoint: usize| {
            let ordinals = ordinals(side);
            match &fans[endpoint] {
                Some(fan) => {
                    let reversed = match (direction, fan.against_loops) {
                        (ClauseDirection::AgainstLoops, Some(true)) => &[false],
                        (ClauseDirection::AgainstLoops, Some(false)) => &[true],
                        _ => BOTH_DIRECTIONS,
                    };
                    fan_matches_in(&ordinals, &fan.faces, lanes, reversed)
                }
                None => {
                    self.branching_fan_matches(edge, vertices[endpoint], left, &ordinals, lanes)
                }
            }
        };
        matches(0, 0) && matches(1, 1) || matches(1, 0) && matches(0, 1)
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
        let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
        let mut resolved = None;
        for &face in &recipe.candidates {
            let Some(boundary) = self.boundaries.get(&face) else {
                return Ok(None);
            };
            if boundary.len() != recipe.nodes.len()
                || boundary.iter().collect::<HashSet<_>>().len() != boundary.len()
            {
                continue;
            }
            if self.program_matches(&recipe.nodes, boundary, &recipe.lanes, &work)? {
                if resolved.is_some_and(|previous| previous != face) {
                    return Ok(None);
                }
                resolved = Some(face);
            }
        }
        Ok(resolved)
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

    /// Whether the nodes of the recipe of `operand` bind the complete boundary
    /// of `face` and of no other face.
    pub(super) fn binds_face(&self, operand: &DesignFaceOperand, face: i64) -> bool {
        self.resolve(operand) == Some(face)
            || self.resolve_every_name(operand) == Some(face)
            || self
                .resolve_boundary_program(operand, &WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK))
                .is_ok_and(|bound| bound == Some(face))
    }

    /// The faces of `faces` that meet, across their boundary edges, the faces
    /// that the most nodes of the counted recipe of `operand` name.
    pub(super) fn closest_faces(
        &self,
        operand: &DesignFaceOperand,
        faces: &BTreeSet<i64>,
    ) -> Vec<i64> {
        let Some(recipe) = self.prepare(operand, Lanes::Any) else {
            return Vec::new();
        };
        let Some(named) = face_operand_ordinal(&recipe.nodes) else {
            return Vec::new();
        };
        let across: Vec<usize> = recipe
            .nodes
            .iter()
            .filter_map(|node| {
                let [root, other] =
                    incident_pair(node).map(|ordinal| usize::try_from(ordinal).ok());
                if root? == named {
                    other
                } else {
                    root
                }
            })
            .collect();
        let mut face_ordinals = HashMap::<i64, Vec<usize>>::new();
        for (ordinal, lane) in recipe.lanes.iter().enumerate() {
            for &face in lane {
                face_ordinals.entry(face).or_default().push(ordinal);
            }
        }
        let mut closest = Vec::new();
        let mut most = 0;
        for &face in faces {
            let neighbors: HashSet<usize> = self
                .boundaries
                .get(&face)
                .into_iter()
                .flatten()
                .filter_map(|edge| self.edge_faces.get(edge))
                .flatten()
                .filter(|neighbor| **neighbor != face)
                .filter_map(|neighbor| face_ordinals.get(neighbor))
                .flatten()
                .copied()
                .collect();
            let count = across
                .iter()
                .filter(|ordinal| neighbors.contains(ordinal))
                .count();
            if count > most {
                most = count;
                closest.clear();
            }
            if count == most {
                closest.push(face);
            }
        }
        closest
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

    /// The faces with a boundary, or with one loop where `single_loop`, whose
    /// edges the nodes of `recipe` bind one to one. A candidate face without a
    /// boundary vetoes every binding.
    fn bindings(&self, recipe: &BoundaryRecipe<'_>, single_loop: bool) -> Vec<i64> {
        let BoundaryRecipe {
            lanes,
            nodes,
            candidates,
        } = recipe;
        let mut resolved = Vec::new();
        for &face in candidates {
            let (Some(boundary), Some(loops)) = (self.boundaries.get(&face), self.loops.get(&face))
            else {
                return Vec::new();
            };
            let whole = 0..boundary.len();
            let ranges = if single_loop {
                loops.as_slice()
            } else {
                std::slice::from_ref(&whole)
            };
            for range in ranges {
                let boundary = &boundary[range.clone()];
                if boundary.len() != nodes.len()
                    || boundary.iter().collect::<HashSet<_>>().len() != boundary.len()
                {
                    continue;
                }
                let mut covered = HashSet::new();
                let complete = nodes.iter().all(|node| {
                    let mut matches = boundary.iter().copied().filter(|edge| {
                        self.node_matches(node, *edge, lanes, ClauseDirection::Either)
                    });
                    let Some(edge) = matches.next() else {
                        return false;
                    };
                    matches.next().is_none() && covered.insert(edge)
                });
                if complete && covered.len() == boundary.len() && !resolved.contains(&face) {
                    resolved.push(face);
                }
            }
        }
        resolved
    }

    pub(super) fn resolve_boundary_program(
        &self,
        operand: &DesignFaceOperand,
        work: &WorkBudget,
    ) -> Result<Option<i64>, BudgetExhausted> {
        if let Some(recipe) = self.prepare(operand, Lanes::Any) {
            return self.resolve_program_ranges(&recipe, false, true, work);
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
        self.resolve_program_ranges(&recipe, true, false, work)
    }

    fn resolve_program_ranges(
        &self,
        recipe: &BoundaryRecipe<'_>,
        single_loop: bool,
        veto_missing_boundary: bool,
        work: &WorkBudget,
    ) -> Result<Option<i64>, BudgetExhausted> {
        let mut resolved = None;
        for &face in &recipe.candidates {
            let (Some(boundary), Some(loops)) = (self.boundaries.get(&face), self.loops.get(&face))
            else {
                if veto_missing_boundary {
                    return Ok(None);
                }
                continue;
            };
            let whole = 0..boundary.len();
            let ranges = if single_loop {
                loops.as_slice()
            } else {
                std::slice::from_ref(&whole)
            };
            for range in ranges {
                let boundary = &boundary[range.clone()];
                if boundary.len() != recipe.nodes.len()
                    || boundary.iter().collect::<HashSet<_>>().len() != boundary.len()
                {
                    continue;
                }
                if self.program_matches(&recipe.nodes, boundary, &recipe.lanes, work)? {
                    if resolved.is_some_and(|previous| previous != face) {
                        return Ok(None);
                    }
                    resolved = Some(face);
                }
            }
        }
        Ok(resolved)
    }

    fn program_matches(
        &self,
        nodes: &[&DesignFaceRecipeStructure],
        boundary: &[i64],
        lanes: &[BTreeSet<i64>],
        work: &WorkBudget,
    ) -> Result<bool, BudgetExhausted> {
        let mut choices = Vec::new();
        for node in nodes {
            let mut edges = Vec::new();
            for &edge in boundary {
                if !work.charge() {
                    return Err(BudgetExhausted);
                }
                if !self.node_incident_matches(node, edge, lanes) {
                    continue;
                }
                let cost = self.match_work(edge).ok_or(BudgetExhausted)?;
                if !work.charge_by(cost) {
                    return Err(BudgetExhausted);
                }
                if self.node_matches(node, edge, lanes, ClauseDirection::Either) {
                    edges.push(edge);
                }
            }
            if edges.is_empty() {
                return Ok(false);
            }
            choices.push(edges);
        }
        complete_assignment(&choices, work)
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

fn complete_assignment(choices: &[Vec<i64>], work: &WorkBudget) -> Result<bool, BudgetExhausted> {
    let mut edge_nodes = HashMap::new();
    let mut node_edges = HashMap::new();
    for root in 0..choices.len() {
        let mut pending = VecDeque::from([root]);
        let mut parents = HashMap::new();
        let mut free = None;
        'search: while let Some(node) = pending.pop_front() {
            for &edge in &choices[node] {
                if !work.charge() {
                    return Err(BudgetExhausted);
                }
                if let std::collections::hash_map::Entry::Vacant(entry) = parents.entry(edge) {
                    entry.insert(node);
                } else {
                    continue;
                }
                if let Some(&owner) = edge_nodes.get(&edge) {
                    pending.push_back(owner);
                } else {
                    free = Some(edge);
                    break 'search;
                }
            }
        }
        let Some(mut edge) = free else {
            return Ok(false);
        };
        loop {
            let Some(node) = parents.remove(&edge) else {
                return Ok(false);
            };
            edge_nodes.insert(edge, node);
            let Some(previous) = node_edges.insert(node, edge) else {
                break;
            };
            edge = previous;
        }
    }
    Ok(true)
}

fn corner_walk_matches(
    edge: i64,
    first_face: i64,
    corners: &[Corner],
    incidence: &HashMap<i64, Vec<usize>>,
    pattern: &[&BTreeSet<i64>],
) -> bool {
    let mut stack = vec![(edge, 0)];
    let mut path = Vec::new();
    let mut visited = HashSet::new();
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
