// SPDX-License-Identifier: Apache-2.0
//! Parse and match counted bounded-face recipes containing explicit edge references.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};

use super::{complete_assignment, fan_matches, ClauseDirection, FaceRecipeIndex};
use crate::design::decode::operands::recipe_structure::{edge_recipe_entries, recipe_delimiter};
use crate::design::decode::operands::{face_recipe_program_kind, FaceRecipeProgramKind};
use crate::records::topology::edge_recipe::DesignTopologyRecipeSide;
use crate::records::topology::face::{
    prefix_operand_ordinals, DesignFaceOperand, DesignFaceRecipeStructure,
};

type ParsedSide = (DesignTopologyRecipeSide, Vec<i32>);
type ParsedSideSeq<'w> = (Vec<ParsedSide>, &'w [i32]);

struct MixedLanes {
    faces: Vec<BTreeSet<i64>>,
    edges: Vec<BTreeSet<i64>>,
}

/// One boundary-edge side clause parsed with its explicit edge back-reference ordinals.
#[derive(Clone)]
struct MixedSide {
    face_ordinals: Vec<i32>,
    edge_ordinals: Vec<i32>,
}

/// One boundary-edge node inside a counted bounded-face recipe.
#[derive(Clone)]
enum MixedNode {
    /// `[-1, -1, 2, f0, -1, f1, -1, side_count, -1, sides...]`
    Pair {
        structure: DesignFaceRecipeStructure,
        side_edges: Vec<Vec<i32>>,
    },
    /// `[edge_ord, -1, 2, f0, -1, f1, -1, side_count, -1, sides...]`
    EdgePair {
        edge_ordinal: i32,
        structure: DesignFaceRecipeStructure,
        side_edges: Vec<Vec<i32>>,
    },
    /// `[edge_ord, -1, 1, f0, -1, side_count, -1, sides...]`
    EdgeFace {
        edge_ordinal: i32,
        face_ordinal: i32,
        sides: Vec<MixedSide>,
    },
    /// `[edge_ord, -1, 0, 0, -1]`
    EdgeOnly { edge_ordinal: i32 },
}

pub(super) fn has_mixed_counted_recipe(operand: &DesignFaceOperand) -> bool {
    if operand.recipe_kind != crate::records::recipes::ConstructionRecipeKind::BoundedFace {
        return false;
    }
    let Some(FaceRecipeProgramKind::Counted { header_value }) =
        face_recipe_program_kind(&operand.recipe_program)
    else {
        return false;
    };
    if header_value == 0 || header_value == operand.recipe_nodes.len() {
        return false;
    }
    if !operand.recipe_references.iter().any(|reference| {
        !reference.candidate_edges.is_empty() || !reference.alternate_selector_edges.is_empty()
    }) {
        return false;
    }
    let Some(tail) = operand.recipe_program.get(3..) else {
        return false;
    };
    matches!(
        tail,
        [edge_ord, -1, 1 | 2, ..] if *edge_ord >= 0
    ) || matches!(
        tail,
        [edge_ord, -1, 0, 0, -1, ..] if *edge_ord >= 0
    ) || matches!(tail, [-1, -1, 2, ..])
}

/// Parse a side's explicit edge back-reference prefix:
/// `[0]` or `[count, e_0, -1, 0, 0, -1, e_1, -1, 0, 0, -1, ...]`.
fn parse_side_edge_prefix(prefix: &[i32]) -> Option<Vec<i32>> {
    if prefix == [0] {
        return Some(Vec::new());
    }
    let (&count_word, mut remaining) = prefix.split_first()?;
    let count = usize::try_from(count_word)
        .ok()
        .filter(|&count| count > 0)?;
    let mut edges = Vec::with_capacity(count);
    for _ in 0..count {
        let (&edge_ord, tail) = remaining.split_first()?;
        if edge_ord < 0 {
            return None;
        }
        let tail = tail.strip_prefix(&[-1, 0, 0, -1])?;
        edges.push(edge_ord);
        remaining = tail;
    }
    remaining.is_empty().then_some(edges)
}

pub(super) fn side_candidates<'w>(
    budget: &WorkBudget,
    words: &'w [i32],
    min_faces: u32,
) -> Vec<(ParsedSide, &'w [i32])> {
    let Some(face_count) = words
        .first()
        .and_then(|word| u32::try_from(*word).ok())
        .filter(|&count| count >= min_faces)
    else {
        return Vec::new();
    };
    let Some(scalar_count) = usize::try_from(face_count)
        .ok()
        .and_then(|count| count.checked_sub(1))
    else {
        return Vec::new();
    };
    let Some(&header_value) = words.get(1) else {
        return Vec::new();
    };
    let Some(mut remaining) = words.get(2..).and_then(recipe_delimiter) else {
        return Vec::new();
    };
    if scalar_count > remaining.len() {
        return Vec::new();
    }
    let mut scalars = Vec::with_capacity(scalar_count);
    for _ in 0..scalar_count {
        let Some((&scalar, tail)) = remaining.split_first() else {
            return Vec::new();
        };
        scalars.push(scalar);
        let Some(tail) = recipe_delimiter(tail) else {
            return Vec::new();
        };
        remaining = tail;
    }
    let (entry_count_at, edge_ordinals) = match remaining.first().copied() {
        Some(0) => (1usize, Vec::new()),
        Some(count_word) => {
            let Ok(count) = usize::try_from(count_word) else {
                return Vec::new();
            };
            let Some(len) = count.checked_mul(5).and_then(|n| n.checked_add(1)) else {
                return Vec::new();
            };
            let Some(prefix) = remaining.get(..len) else {
                return Vec::new();
            };
            let Some(edge_ordinals) = parse_side_edge_prefix(prefix) else {
                return Vec::new();
            };
            (len, edge_ordinals)
        }
        None => return Vec::new(),
    };
    if !budget.charge_by(entry_count_at) {
        return Vec::new();
    }
    let prefix = &remaining[..entry_count_at];
    let Some(payload_entry_count) = remaining
        .get(entry_count_at)
        .and_then(|word| u32::try_from(*word).ok())
    else {
        return Vec::new();
    };
    if entry_count_at != 1 && payload_entry_count == 0 {
        return Vec::new();
    }
    let Some(payload_len) = usize::try_from(payload_entry_count)
        .ok()
        .and_then(|count| count.checked_mul(8))
    else {
        return Vec::new();
    };
    let Some(entries_at) = entry_count_at.checked_add(1) else {
        return Vec::new();
    };
    let Some(entries_end) = entries_at.checked_add(payload_len) else {
        return Vec::new();
    };
    let Some(entries_words) = remaining.get(entries_at..entries_end) else {
        return Vec::new();
    };
    let Some(tail) = remaining.get(entries_end..).and_then(recipe_delimiter) else {
        return Vec::new();
    };
    let Some(entries) = edge_recipe_entries(entries_words) else {
        return Vec::new();
    };
    let side = DesignTopologyRecipeSide {
        header_value,
        scalars,
        payload_prefix: prefix.to_vec(),
        entries,
    };
    vec![((side, edge_ordinals), tail)]
}

fn side_sequences<'w>(
    budget: &WorkBudget,
    words: &'w [i32],
    count: usize,
    min_faces: u32,
) -> Result<Vec<ParsedSideSeq<'w>>, BudgetExhausted> {
    if !budget.charge() {
        return Err(BudgetExhausted);
    }
    if count == 0 {
        return Ok(vec![(Vec::new(), words)]);
    }
    let mut out = Vec::new();
    for (side, remaining) in side_candidates(budget, words, min_faces) {
        if budget.exhausted() {
            return Err(BudgetExhausted);
        }
        for (mut rest, tail) in side_sequences(budget, remaining, count - 1, min_faces)? {
            if !budget.charge() {
                return Err(BudgetExhausted);
            }
            rest.insert(0, side.clone());
            out.push((rest, tail));
        }
    }
    Ok(out)
}

fn parse_mixed_nodes(
    program: &[i32],
    expected_count: usize,
    budget: &WorkBudget,
) -> Result<Option<Vec<MixedNode>>, BudgetExhausted> {
    let Some(start) = program.get(3..) else {
        return Ok(None);
    };
    let mut stack: Vec<(Vec<MixedNode>, &[i32])> = vec![(Vec::new(), start)];
    let mut found: Option<Vec<MixedNode>> = None;
    while let Some((nodes, rest)) = stack.pop() {
        if !budget.charge() {
            return Err(BudgetExhausted);
        }
        if rest.is_empty() {
            if nodes.len() == expected_count {
                if found.is_some() {
                    return Ok(None);
                }
                found = Some(nodes);
            }
            continue;
        }
        if nodes.len() >= expected_count {
            continue;
        }
        match rest {
            [edge_ord, -1, 0, 0, -1, tail @ ..] if *edge_ord >= 0 => {
                let mut next = nodes;
                next.push(MixedNode::EdgeOnly {
                    edge_ordinal: *edge_ord,
                });
                stack.push((next, tail));
            }
            [edge_ord, -1, 2, f0, -1, f1, -1, sc, -1, tail @ ..] if *edge_ord >= -1 => {
                let side_count = match sc {
                    1 => 1,
                    2 => 2,
                    _ => continue,
                };
                for (pairs, tail) in side_sequences(budget, tail, side_count, 2)? {
                    let (sides, side_edges): (Vec<_>, Vec<_>) = pairs.into_iter().unzip();
                    let structure = DesignFaceRecipeStructure {
                        root: *f0,
                        prelude: [*f1, *sc],
                        sides,
                        postlude_value: None,
                    };
                    let mut next = nodes.clone();
                    next.push(if *edge_ord == -1 {
                        MixedNode::Pair {
                            structure,
                            side_edges,
                        }
                    } else {
                        MixedNode::EdgePair {
                            edge_ordinal: *edge_ord,
                            structure,
                            side_edges,
                        }
                    });
                    stack.push((next, tail));
                }
            }
            [edge_ord, -1, 1, f0, -1, sc, -1, tail @ ..] if *edge_ord >= 0 => {
                let side_count = match sc {
                    1 => 1,
                    2 => 2,
                    _ => continue,
                };
                for (pairs, tail) in side_sequences(budget, tail, side_count, 1)? {
                    let sides = pairs
                        .into_iter()
                        .map(|(side, edge_ordinals)| {
                            let mut face_ordinals = Vec::with_capacity(1 + side.scalars.len());
                            face_ordinals.push(side.header_value);
                            face_ordinals.extend(side.scalars);
                            MixedSide {
                                face_ordinals,
                                edge_ordinals,
                            }
                        })
                        .collect();
                    let mut next = nodes.clone();
                    next.push(MixedNode::EdgeFace {
                        edge_ordinal: *edge_ord,
                        face_ordinal: *f0,
                        sides,
                    });
                    stack.push((next, tail));
                }
            }
            _ => {}
        }
    }
    Ok(found)
}

fn lane_contains_edge(edge_lanes: &[BTreeSet<i64>], ordinal: i32, edge: i64) -> bool {
    usize::try_from(ordinal)
        .ok()
        .and_then(|index| edge_lanes.get(index))
        .is_some_and(|lane| lane.contains(&edge))
}

fn lane_contains_face(face_lanes: &[BTreeSet<i64>], ordinal: i32, face: i64) -> bool {
    usize::try_from(ordinal)
        .ok()
        .and_then(|index| face_lanes.get(index))
        .is_some_and(|lane| lane.contains(&face))
}

fn vertex_has_distinct_edges(
    index: &FaceRecipeIndex,
    vertex: i64,
    edge_ordinals: &[i32],
    edge_lanes: &[BTreeSet<i64>],
    budget: &WorkBudget,
) -> Result<bool, BudgetExhausted> {
    if edge_ordinals.is_empty() {
        return Ok(true);
    }
    let Some(incident) = index.vertex_edges.get(&vertex) else {
        return Ok(false);
    };
    let mut choices = Vec::with_capacity(edge_ordinals.len());
    for &ord in edge_ordinals {
        let Some(lane) = usize::try_from(ord).ok().and_then(|i| edge_lanes.get(i)) else {
            return Ok(false);
        };
        let matching: Vec<i64> = incident
            .iter()
            .copied()
            .filter(|edge| lane.contains(edge))
            .collect();
        if matching.is_empty() {
            return Ok(false);
        }
        choices.push(matching);
    }
    complete_assignment(&choices, budget)
}

/// Ordered face fan around an open vertex whose incident corners form a single
/// simple path from one boundary edge (incidence 1) to another (incidence 1),
/// with every other incident edge shared by exactly 2 corners.
fn open_fan(index: &FaceRecipeIndex, vertex: i64) -> Option<Vec<i64>> {
    let corners = index.corners.get(&vertex)?;
    if corners.is_empty() || !index.corners_cover_vertex_edges(vertex, corners) {
        return None;
    }
    let mut incidence = HashMap::<i64, Vec<usize>>::new();
    for (idx, corner) in corners.iter().enumerate() {
        if corner.edges[0] == corner.edges[1] {
            return None;
        }
        for &edge in &corner.edges {
            incidence.entry(edge).or_default().push(idx);
        }
    }
    let mut boundary_edges = incidence
        .iter()
        .filter(|(_, uses)| uses.len() == 1)
        .map(|(&edge, _)| edge);
    let start_edge = boundary_edges.next()?;
    let end_edge = boundary_edges.next()?;
    if boundary_edges.next().is_some()
        || incidence.values().any(|uses| !matches!(uses.len(), 1 | 2))
    {
        return None;
    }
    let mut current_edge = start_edge;
    let mut previous = None;
    let mut visited = HashSet::new();
    let mut fan = Vec::with_capacity(corners.len());
    loop {
        let mut matches = corners
            .iter()
            .enumerate()
            .filter(|(idx, corner)| Some(*idx) != previous && corner.edges.contains(&current_edge));
        let (idx, corner) = matches.next()?;
        if matches.next().is_some() || !visited.insert(idx) {
            return None;
        }
        fan.push(corner.face);
        current_edge = if corner.edges[0] == current_edge {
            corner.edges[1]
        } else {
            corner.edges[0]
        };
        if current_edge == end_edge {
            return (visited.len() == corners.len()).then_some(fan);
        }
        previous = Some(idx);
    }
}

fn open_fan_matches(ordinals: &[i32], fan: &[i64], lanes: &[BTreeSet<i64>]) -> bool {
    if ordinals.len() != fan.len() {
        return false;
    }
    let matches_dir = |reverse: bool| {
        ordinals.iter().enumerate().all(|(offset, &ord)| {
            let idx = if reverse {
                fan.len() - 1 - offset
            } else {
                offset
            };
            lane_contains_face(lanes, ord, fan[idx])
        })
    };
    matches_dir(false) || matches_dir(true)
}

fn vertex_matches_mixed_side(
    index: &FaceRecipeIndex,
    edge: i64,
    vertex: i64,
    first_face: i64,
    side: &MixedSide,
    lanes: &MixedLanes,
    budget: &WorkBudget,
) -> Result<bool, BudgetExhausted> {
    if !vertex_has_distinct_edges(index, vertex, &side.edge_ordinals, &lanes.edges, budget)? {
        return Ok(false);
    }
    if side.face_ordinals.len() == 1 {
        let Some(corners) = index.corners.get(&vertex) else {
            return Ok(false);
        };
        let ord = side.face_ordinals[0];
        return Ok(corners.iter().any(|corner| {
            corner.face == first_face
                && corner.edges.contains(&edge)
                && lane_contains_face(&lanes.faces, ord, corner.face)
        }));
    }
    if let Some(fan) = index.fan(edge, vertex, first_face) {
        return Ok(fan_matches(&side.face_ordinals, &fan.faces, &lanes.faces));
    }
    if let Some(fan) = open_fan(index, vertex) {
        return Ok(open_fan_matches(&side.face_ordinals, &fan, &lanes.faces));
    }
    let Some(corners) = index.corners.get(&vertex) else {
        return Ok(false);
    };
    if !index.corners_cover_vertex_edges(vertex, corners) {
        return Ok(false);
    }
    Ok(index.branching_fan_matches(edge, vertex, first_face, &side.face_ordinals, &lanes.faces))
}

fn pair_node_matches(
    index: &FaceRecipeIndex,
    structure: &DesignFaceRecipeStructure,
    side_edges: &[Vec<i32>],
    edge: i64,
    lanes: &MixedLanes,
    budget: &WorkBudget,
) -> Result<bool, BudgetExhausted> {
    if side_edges.iter().all(Vec::is_empty) {
        return Ok(index.node_matches(structure, edge, &lanes.faces, ClauseDirection::Either));
    }
    let Some(faces) = index.edge_faces.get(&edge) else {
        return Ok(false);
    };
    let [left, right] = faces.as_slice() else {
        return Ok(false);
    };
    let Some(Some(vertices)) = index.endpoints.get(&edge) else {
        return Ok(false);
    };
    let closed = vertices[0] == vertices[1];
    if closed != (structure.sides.len() == 1) || structure.sides.is_empty() {
        return Ok(false);
    }
    let (Some(root), Some(other)) = (
        usize::try_from(structure.root)
            .ok()
            .and_then(|i| lanes.faces.get(i)),
        usize::try_from(structure.prelude[0])
            .ok()
            .and_then(|i| lanes.faces.get(i)),
    ) else {
        return Ok(false);
    };
    if !(root.contains(left) && other.contains(right)
        || root.contains(right) && other.contains(left))
    {
        return Ok(false);
    }
    let ordinals = |side: usize| {
        let side = &structure.sides[side];
        std::iter::once(side.header_value)
            .chain(side.scalars.iter().copied())
            .collect::<Vec<_>>()
    };
    if closed {
        return Ok(vertex_has_distinct_edges(
            index,
            vertices[0],
            &side_edges[0],
            &lanes.edges,
            budget,
        )? && index
            .closed_edge_fan(edge, vertices[0])
            .is_some_and(|fan| fan_matches(&ordinals(0), &fan, &lanes.faces)));
    }
    let fans = [
        index.fan(edge, vertices[0], *left),
        index.fan(edge, vertices[1], *left),
    ];
    let open_fans = [
        if fans[0].is_none() {
            open_fan(index, vertices[0])
        } else {
            None
        },
        if fans[1].is_none() {
            open_fan(index, vertices[1])
        } else {
            None
        },
    ];
    let matches_endpoint = |side: usize, endpoint: usize| -> Result<bool, BudgetExhausted> {
        if !vertex_has_distinct_edges(
            index,
            vertices[endpoint],
            &side_edges[side],
            &lanes.edges,
            budget,
        )? {
            return Ok(false);
        }
        let ordinals = ordinals(side);
        Ok(match (&fans[endpoint], &open_fans[endpoint]) {
            (Some(fan), _) => fan_matches(&ordinals, &fan.faces, &lanes.faces),
            (None, Some(fan)) => open_fan_matches(&ordinals, fan, &lanes.faces),
            (None, None) => index.branching_fan_matches(
                edge,
                vertices[endpoint],
                *left,
                &ordinals,
                &lanes.faces,
            ),
        })
    };
    Ok(matches_endpoint(0, 0)? && matches_endpoint(1, 1)?
        || matches_endpoint(1, 0)? && matches_endpoint(0, 1)?)
}

fn mixed_node_incident_matches(
    index: &FaceRecipeIndex,
    face: i64,
    node: &MixedNode,
    edge: i64,
    lanes: &MixedLanes,
) -> bool {
    match node {
        MixedNode::EdgeOnly { edge_ordinal } => {
            lane_contains_edge(&lanes.edges, *edge_ordinal, edge)
        }
        MixedNode::Pair { structure, .. } => {
            index.node_incident_matches(structure, edge, &lanes.faces)
        }
        MixedNode::EdgePair {
            edge_ordinal,
            structure,
            ..
        } => {
            lane_contains_edge(&lanes.edges, *edge_ordinal, edge)
                && index.node_incident_matches(structure, edge, &lanes.faces)
        }
        MixedNode::EdgeFace {
            edge_ordinal,
            face_ordinal,
            ..
        } => {
            lane_contains_edge(&lanes.edges, *edge_ordinal, edge)
                && lane_contains_face(&lanes.faces, *face_ordinal, face)
                && index
                    .edge_faces
                    .get(&edge)
                    .is_some_and(|faces| faces.contains(&face))
        }
    }
}

fn mixed_node_matches(
    index: &FaceRecipeIndex,
    face: i64,
    node: &MixedNode,
    edge: i64,
    lanes: &MixedLanes,
    budget: &WorkBudget,
) -> Result<bool, BudgetExhausted> {
    match node {
        MixedNode::EdgeOnly { edge_ordinal } => {
            Ok(lane_contains_edge(&lanes.edges, *edge_ordinal, edge))
        }
        MixedNode::Pair {
            structure,
            side_edges,
        } => pair_node_matches(index, structure, side_edges, edge, lanes, budget),
        MixedNode::EdgePair {
            edge_ordinal,
            structure,
            side_edges,
        } => {
            if !lane_contains_edge(&lanes.edges, *edge_ordinal, edge) {
                return Ok(false);
            }
            pair_node_matches(index, structure, side_edges, edge, lanes, budget)
        }
        MixedNode::EdgeFace {
            edge_ordinal,
            face_ordinal,
            sides,
        } => {
            if !lane_contains_edge(&lanes.edges, *edge_ordinal, edge)
                || !lane_contains_face(&lanes.faces, *face_ordinal, face)
            {
                return Ok(false);
            }
            let Some(faces) = index.edge_faces.get(&edge) else {
                return Ok(false);
            };
            if !faces.contains(&face) {
                return Ok(false);
            }
            let Some(Some(vertices)) = index.endpoints.get(&edge) else {
                return Ok(false);
            };
            let closed = vertices[0] == vertices[1];
            if closed != (sides.len() == 1) || sides.is_empty() {
                return Ok(false);
            }
            if closed {
                return vertex_matches_mixed_side(
                    index,
                    edge,
                    vertices[0],
                    face,
                    &sides[0],
                    lanes,
                    budget,
                );
            }
            let direct = vertex_matches_mixed_side(
                index,
                edge,
                vertices[0],
                face,
                &sides[0],
                lanes,
                budget,
            )? && vertex_matches_mixed_side(
                index,
                edge,
                vertices[1],
                face,
                &sides[1],
                lanes,
                budget,
            )?;
            if direct {
                return Ok(true);
            }
            Ok(
                vertex_matches_mixed_side(
                    index,
                    edge,
                    vertices[1],
                    face,
                    &sides[0],
                    lanes,
                    budget,
                )? && vertex_matches_mixed_side(
                    index,
                    edge,
                    vertices[0],
                    face,
                    &sides[1],
                    lanes,
                    budget,
                )?,
            )
        }
    }
}

/// Resolve a counted bounded-face recipe that mixes face-pair nodes with
/// explicit edge-reference boundary nodes.
pub(super) fn resolve_mixed_boundary_program(
    index: &FaceRecipeIndex,
    operand: &DesignFaceOperand,
    budget: &WorkBudget,
) -> Result<Option<i64>, BudgetExhausted> {
    if !has_mixed_counted_recipe(operand) {
        return Ok(None);
    }
    let Some(FaceRecipeProgramKind::Counted { header_value }) =
        face_recipe_program_kind(&operand.recipe_program)
    else {
        return Ok(None);
    };
    let Some(ordinals) = prefix_operand_ordinals(&operand.recipe_references) else {
        return Ok(None);
    };
    let Some(nodes) = parse_mixed_nodes(&operand.recipe_program, header_value, budget)? else {
        return Ok(None);
    };
    if nodes
        .iter()
        .all(|node| matches!(node, MixedNode::Pair { .. }))
    {
        return Ok(None);
    }
    let mut face_lanes = Vec::<BTreeSet<i64>>::new();
    let mut edge_lanes = Vec::<BTreeSet<i64>>::new();
    for (reference, &ordinal) in operand.recipe_references.iter().zip(&ordinals) {
        if ordinal == face_lanes.len() {
            face_lanes.push(BTreeSet::new());
            edge_lanes.push(BTreeSet::new());
        }
        if reference.design_reference < 0 {
            continue;
        }
        let Some(face_lane) = face_lanes.get_mut(ordinal) else {
            return Ok(None);
        };
        let Some(edge_lane) = edge_lanes.get_mut(ordinal) else {
            return Ok(None);
        };
        for face in super::super::face_resolution::effective_faces(reference) {
            if let Some(slot) = super::super::body_closures::stable_ref(face.as_str()) {
                if index.boundaries.contains_key(&slot) {
                    face_lane.insert(slot);
                }
            }
        }
        let edges = if reference.candidate_edges.is_empty() {
            &reference.alternate_selector_edges
        } else {
            &reference.candidate_edges
        };
        for edge in edges {
            if let Some(slot) = super::super::body_closures::stable_ref(edge.as_str()) {
                edge_lane.insert(slot);
            }
        }
    }
    let lanes = MixedLanes {
        faces: face_lanes,
        edges: edge_lanes,
    };
    let face_lane = |ord: i32| {
        usize::try_from(ord)
            .ok()
            .and_then(|i| lanes.faces.get(i))
            .filter(|lane| !lane.is_empty())
    };
    let valid_face = |ord: i32| face_lane(ord).is_some();
    let valid_edge = |ord: i32| {
        usize::try_from(ord)
            .ok()
            .and_then(|i| lanes.edges.get(i))
            .is_some_and(|lane| !lane.is_empty())
    };
    let mut candidates = None::<BTreeSet<i64>>;
    for node in &nodes {
        match node {
            MixedNode::Pair {
                structure,
                side_edges,
            } => {
                let (Some(root_lane), Some(other_lane)) =
                    (face_lane(structure.root), face_lane(structure.prelude[0]))
                else {
                    return Ok(None);
                };
                if !structure.sides.iter().all(|side| {
                    valid_face(side.header_value) && side.scalars.iter().copied().all(valid_face)
                }) || !side_edges.iter().flatten().copied().all(valid_edge)
                {
                    return Ok(None);
                }
                let mut incident = root_lane.clone();
                incident.extend(other_lane);
                candidates = Some(match candidates {
                    Some(previous) => previous.intersection(&incident).copied().collect(),
                    None => incident,
                });
            }
            MixedNode::EdgePair {
                edge_ordinal,
                structure,
                side_edges,
            } => {
                let (Some(root_lane), Some(other_lane)) =
                    (face_lane(structure.root), face_lane(structure.prelude[0]))
                else {
                    return Ok(None);
                };
                if !valid_edge(*edge_ordinal)
                    || !structure.sides.iter().all(|side| {
                        valid_face(side.header_value)
                            && side.scalars.iter().copied().all(valid_face)
                    })
                    || !side_edges.iter().flatten().copied().all(valid_edge)
                {
                    return Ok(None);
                }
                let mut incident = root_lane.clone();
                incident.extend(other_lane);
                candidates = Some(match candidates {
                    Some(previous) => previous.intersection(&incident).copied().collect(),
                    None => incident,
                });
            }
            MixedNode::EdgeFace {
                edge_ordinal,
                face_ordinal,
                sides,
            } => {
                let Some(owner_lane) = face_lane(*face_ordinal) else {
                    return Ok(None);
                };
                if !valid_edge(*edge_ordinal)
                    || !sides.iter().all(|side| {
                        side.face_ordinals.iter().copied().all(valid_face)
                            && side.edge_ordinals.iter().copied().all(valid_edge)
                    })
                {
                    return Ok(None);
                }
                let incident = owner_lane.clone();
                candidates = Some(match candidates {
                    Some(previous) => previous.intersection(&incident).copied().collect(),
                    None => incident,
                });
            }
            MixedNode::EdgeOnly { edge_ordinal } => {
                if !valid_edge(*edge_ordinal) {
                    return Ok(None);
                }
            }
        }
    }
    let Some(candidates) = candidates else {
        return Ok(None);
    };
    let mut resolved = None;
    for face in candidates {
        let Some(boundary) = index.boundaries.get(&face) else {
            return Ok(None);
        };
        if boundary.len() != nodes.len()
            || boundary.iter().collect::<HashSet<_>>().len() != boundary.len()
        {
            continue;
        }
        let mut choices = Vec::with_capacity(nodes.len());
        let mut ok = true;
        for node in &nodes {
            let mut edges = Vec::new();
            for &edge in boundary {
                if !budget.charge() {
                    return Err(BudgetExhausted);
                }
                if !mixed_node_incident_matches(index, face, node, edge, &lanes) {
                    continue;
                }
                if !matches!(node, MixedNode::EdgeOnly { .. }) {
                    let cost = index.match_work(edge).ok_or(BudgetExhausted)?;
                    if !budget.charge_by(cost) {
                        return Err(BudgetExhausted);
                    }
                }
                if mixed_node_matches(index, face, node, edge, &lanes, budget)? {
                    edges.push(edge);
                }
            }
            if edges.is_empty() {
                ok = false;
                break;
            }
            choices.push(edges);
        }
        if !ok || !complete_assignment(&choices, budget)? {
            continue;
        }
        if resolved.is_some_and(|previous| previous != face) {
            return Ok(None);
        }
        resolved = Some(face);
    }
    Ok(resolved)
}
