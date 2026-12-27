// SPDX-License-Identifier: Apache-2.0
//! Parse and match counted bounded-face recipes with a node that names its
//! edge, one face alone, or four faces.

use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};

use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};

use super::{
    fan_matches, has_distinct_edges, nodes_take_edges, sides_hold, ClauseDirection, FaceRecipeIndex,
};
use crate::design::decode::operands::recipe_structure::{
    edge_recipe_entries, is_recipe_ordinal_tag, recipe_delimiter, recipe_ordinal_tag,
};
use crate::design::decode::operands::{face_recipe_program_kind, FaceRecipeProgramKind};
use cadmpeg_f3d_native::records::topology::edge_recipe::DesignTopologyRecipeSide;
use cadmpeg_f3d_native::records::topology::face::{
    prefix_operand_ordinals, DesignFaceOperand, DesignFaceRecipeStructure,
};

/// The openers of the nodes that name one face and four faces.
const FACE_COUNT_OPENERS: [[i32; 3]; 2] = [[-1, -1, 1], [-1, -1, 4]];

type ParsedSide = (DesignTopologyRecipeSide, Vec<i32>);
type ParsedSideSeq<'w> = (Vec<ParsedSide>, &'w [i32]);

struct MixedLanes {
    faces: Vec<FastSet<i64>>,
    edges: Vec<FastSet<i64>>,
}

#[derive(Clone)]
struct MixedSide {
    face_ordinals: Vec<i32>,
    edge_ordinals: Vec<i32>,
}

#[derive(Clone)]
enum MixedNode {
    Pair {
        structure: DesignFaceRecipeStructure,
        side_edges: Vec<Vec<i32>>,
    },
    EdgePair {
        edge_ordinal: i32,
        structure: DesignFaceRecipeStructure,
        side_edges: Vec<Vec<i32>>,
    },
    EdgeFace {
        edge_ordinal: i32,
        face_ordinal: i32,
        sides: Vec<MixedSide>,
    },
    EdgeOnly {
        edge_ordinal: i32,
    },
    /// An edge with four face uses.
    FourFaces {
        face_ordinals: [i32; 4],
        sides: Vec<MixedSide>,
    },
    /// An edge that no other face uses.
    OneFace {
        face_ordinal: i32,
        sides: Vec<MixedSide>,
    },
}

impl MixedNode {
    fn edge_ordinal(&self) -> Option<i32> {
        match self {
            Self::Pair { .. } | Self::OneFace { .. } | Self::FourFaces { .. } => None,
            Self::EdgePair { edge_ordinal, .. }
            | Self::EdgeFace { edge_ordinal, .. }
            | Self::EdgeOnly { edge_ordinal } => Some(*edge_ordinal),
        }
    }
}

pub(super) fn has_mixed_counted_recipe(operand: &DesignFaceOperand) -> bool {
    if operand.recipe_kind
        != cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::BoundedFace
    {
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
    let names_edge = operand.recipe_references.iter().any(|reference| {
        !reference.candidate_edges.is_empty() || !reference.alternate_selector_edges.is_empty()
    });
    if !names_edge
        && !operand
            .recipe_program
            .windows(3)
            .any(|words| FACE_COUNT_OPENERS.iter().any(|opener| words == opener))
    {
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
    ) || matches!(tail, [-1, -1, 1 | 2 | 4, ..])
}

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
    let Some(mut remaining) = words.get(2..).and_then(recipe_ordinal_tag) else {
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
        let Some(tail) = recipe_ordinal_tag(tail) else {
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

impl MixedSide {
    fn new((side, edge_ordinals): ParsedSide) -> Self {
        let mut face_ordinals = vec![side.header_value];
        face_ordinals.extend(side.scalars);
        Self {
            face_ordinals,
            edge_ordinals,
        }
    }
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
            [edge_ord, -1, 2, f0, t0, f1, t1, sc, -1 | 0, tail @ ..]
                if *edge_ord >= -1 && is_recipe_ordinal_tag(*t0) && is_recipe_ordinal_tag(*t1) =>
            {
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
            [edge_ord, -1, 1, f0, t0, sc, -1 | 0, tail @ ..]
                if *edge_ord >= -1 && is_recipe_ordinal_tag(*t0) =>
            {
                let side_count = match sc {
                    1 => 1,
                    2 => 2,
                    _ => continue,
                };
                for (pairs, tail) in side_sequences(budget, tail, side_count, 1)? {
                    let sides = pairs.into_iter().map(MixedSide::new).collect();
                    let mut next = nodes.clone();
                    next.push(if *edge_ord >= 0 {
                        MixedNode::EdgeFace {
                            edge_ordinal: *edge_ord,
                            face_ordinal: *f0,
                            sides,
                        }
                    } else {
                        MixedNode::OneFace {
                            face_ordinal: *f0,
                            sides,
                        }
                    });
                    stack.push((next, tail));
                }
            }
            [-1, -1, 4, f0, t0, f1, t1, f2, t2, f3, t3, 2, -1 | 0, tail @ ..]
                if [t0, t1, t2, t3]
                    .into_iter()
                    .all(|tag| is_recipe_ordinal_tag(*tag)) =>
            {
                for (pairs, tail) in side_sequences(budget, tail, 2, 4)? {
                    let mut next = nodes.clone();
                    next.push(MixedNode::FourFaces {
                        face_ordinals: [*f0, *f1, *f2, *f3],
                        sides: pairs.into_iter().map(MixedSide::new).collect(),
                    });
                    stack.push((next, tail));
                }
            }
            _ => {}
        }
    }
    Ok(found)
}

fn lane_contains(lanes: &[FastSet<i64>], ordinal: i32, slot: i64) -> bool {
    usize::try_from(ordinal)
        .ok()
        .and_then(|index| lanes.get(index))
        .is_some_and(|lane| lane.contains(&slot))
}

fn vertex_has_distinct_edges(
    index: &FaceRecipeIndex,
    vertex: i64,
    edge_ordinals: &[i32],
    edge_lanes: &[FastSet<i64>],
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
    has_distinct_edges(&choices, budget)
}

fn open_fan(index: &FaceRecipeIndex, vertex: i64) -> Option<Vec<i64>> {
    let corners = index.corners.get(&vertex)?;
    if corners.is_empty() || !index.corners_cover_vertex_edges(vertex, corners) {
        return None;
    }
    let mut incidence = FastMap::<i64, Vec<usize>>::default();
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
    let first_edge = boundary_edges.next()?;
    let second_edge = boundary_edges.next()?;
    if boundary_edges.next().is_some()
        || incidence.values().any(|uses| !matches!(uses.len(), 1 | 2))
    {
        return None;
    }
    let (start_edge, end_edge) = if first_edge <= second_edge {
        (first_edge, second_edge)
    } else {
        (second_edge, first_edge)
    };
    let mut current_edge = start_edge;
    let mut previous = None;
    let mut visited = FastSet::default();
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

fn open_fan_matches(ordinals: &[i32], fan: &[i64], lanes: &[FastSet<i64>]) -> bool {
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
            lane_contains(lanes, ord, fan[idx])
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
                && lane_contains(&lanes.faces, ord, corner.face)
        }));
    }
    Ok(end_faces_match(
        index,
        edge,
        vertex,
        first_face,
        &side.face_ordinals,
        &lanes.faces,
    ))
}

fn end_faces_match(
    index: &FaceRecipeIndex,
    edge: i64,
    vertex: i64,
    first_face: i64,
    ordinals: &[i32],
    lanes: &[FastSet<i64>],
) -> bool {
    if let Some(fan) = index.fan(edge, vertex, first_face) {
        return fan_matches(ordinals, &fan.faces, lanes);
    }
    match open_fan(index, vertex) {
        Some(fan) => open_fan_matches(ordinals, &fan, lanes),
        None => index.branching_fan_matches((edge, 2), vertex, first_face, ordinals, lanes),
    }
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
    let (Some(faces), Some(vertices)) = (index.edge_faces.slice(edge), index.endpoints.get(edge))
    else {
        return Ok(false);
    };
    let closed = vertices[0] == vertices[1];
    sides_hold(structure.sides.len(), vertices, |side, end| {
        let vertex = vertices[end];
        if !vertex_has_distinct_edges(index, vertex, &side_edges[side], &lanes.edges, budget)? {
            return Ok(false);
        }
        let ordinals = structure.sides[side].values().collect::<Vec<_>>();
        Ok(if closed {
            index
                .oriented_fan(edge, vertex, 2)
                .is_some_and(|fan| fan_matches(&ordinals, &fan, &lanes.faces))
        } else {
            end_faces_match(index, edge, vertex, faces[0], &ordinals, &lanes.faces)
        })
    })
}

fn mixed_node_incident_matches(
    index: &FaceRecipeIndex,
    face: i64,
    node: &MixedNode,
    edge: i64,
    lanes: &MixedLanes,
) -> bool {
    node.edge_ordinal()
        .is_none_or(|ordinal| lane_contains(&lanes.edges, ordinal, edge))
        && match node {
            MixedNode::Pair { structure, .. } | MixedNode::EdgePair { structure, .. } => {
                index.node_incident_matches(structure, edge, &lanes.faces)
            }
            MixedNode::OneFace { .. } => index
                .edge_faces
                .slice(edge)
                .is_some_and(|faces| faces.iter().all(|used| *used == face)),
            MixedNode::EdgeFace { face_ordinal, .. } => {
                lane_contains(&lanes.faces, *face_ordinal, face)
                    && index
                        .edge_faces
                        .slice(edge)
                        .is_some_and(|faces| faces.contains(&face))
            }
            MixedNode::FourFaces { .. } => index
                .edge_faces
                .slice(edge)
                .is_some_and(|faces| faces.len() == 4 && faces.contains(&face)),
            MixedNode::EdgeOnly { .. } => true,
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
        MixedNode::EdgeOnly { .. } => Ok(true),
        MixedNode::Pair {
            structure,
            side_edges,
        }
        | MixedNode::EdgePair {
            structure,
            side_edges,
            ..
        } => pair_node_matches(index, structure, side_edges, edge, lanes, budget),
        MixedNode::EdgeFace { sides, .. } => {
            let Some(vertices) = index.endpoints.get(edge) else {
                return Ok(false);
            };
            sides_hold(sides.len(), vertices, |side, end| {
                let (vertex, side) = (vertices[end], &sides[side]);
                vertex_matches_mixed_side(index, edge, vertex, face, side, lanes, budget)
            })
        }
        MixedNode::FourFaces {
            face_ordinals,
            sides,
        } => four_face_node_matches(index, face_ordinals, sides, edge, lanes, budget),
        MixedNode::OneFace { sides, .. } => {
            one_face_node_matches(index, sides, edge, lanes, budget)
        }
    }
}

/// Whether each of the four names of a node has a face use of `edge` of its
/// own, and the sides of the node hold the ends of the edge.
fn four_face_node_matches(
    index: &FaceRecipeIndex,
    face_ordinals: &[i32; 4],
    sides: &[MixedSide],
    edge: i64,
    lanes: &MixedLanes,
    budget: &WorkBudget,
) -> Result<bool, BudgetExhausted> {
    let (Some(faces), Some(vertices)) = (index.edge_faces.slice(edge), index.endpoints.get(edge))
    else {
        return Ok(false);
    };
    let uses = face_ordinals.map(|ordinal| {
        (0..)
            .zip(faces)
            .filter(|(_, face)| lane_contains(&lanes.faces, ordinal, **face))
            .map(|(position, _)| position)
            .collect::<Vec<i64>>()
    });
    if !has_distinct_edges(&uses, budget)? {
        return Ok(false);
    }
    sides_hold(sides.len(), vertices, |side, end| {
        let (side, vertex) = (&sides[side], vertices[end]);
        Ok(
            vertex_has_distinct_edges(index, vertex, &side.edge_ordinals, &lanes.edges, budget)?
                && index.branching_fan_matches(
                    (edge, 4),
                    vertex,
                    faces[0],
                    &side.face_ordinals,
                    &lanes.faces,
                ),
        )
    })
}

/// Whether the sides of a node hold the ends of `edge`, which one face alone
/// uses. Each side of a closed edge holds its one vertex.
fn one_face_node_matches(
    index: &FaceRecipeIndex,
    sides: &[MixedSide],
    edge: i64,
    lanes: &MixedLanes,
    budget: &WorkBudget,
) -> Result<bool, BudgetExhausted> {
    let Some(vertices) = index.endpoints.get(edge) else {
        return Ok(false);
    };
    let holds = |side: usize, end: usize| -> Result<bool, BudgetExhausted> {
        let (side, vertex) = (&sides[side], vertices[end]);
        if !vertex_has_distinct_edges(index, vertex, &side.edge_ordinals, &lanes.edges, budget)? {
            return Ok(false);
        }
        Ok(index
            .oriented_fan(edge, vertex, 1)
            .is_some_and(|fan| fan_matches(&side.face_ordinals, &fan, &lanes.faces)))
    };
    if vertices[0] != vertices[1] {
        return sides_hold(sides.len(), vertices, holds);
    }
    for side in 0..sides.len() {
        if !holds(side, 0)? {
            return Ok(false);
        }
    }
    Ok(true)
}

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
    let mut face_lanes = Vec::<FastSet<i64>>::new();
    let mut edge_lanes = Vec::<FastSet<i64>>::new();
    for (reference, &ordinal) in operand.recipe_references.iter().zip(&ordinals) {
        if ordinal == face_lanes.len() {
            face_lanes.push(FastSet::default());
            edge_lanes.push(FastSet::default());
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
    let mut candidates = None::<FastSet<i64>>;
    for node in &nodes {
        if node.edge_ordinal().is_some_and(|edge| !valid_edge(edge)) {
            return Ok(None);
        }
        let incident = match node {
            MixedNode::Pair {
                structure,
                side_edges,
            }
            | MixedNode::EdgePair {
                structure,
                side_edges,
                ..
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
                root_lane.union(other_lane).copied().collect()
            }
            MixedNode::EdgeFace {
                face_ordinal,
                sides,
                ..
            }
            | MixedNode::OneFace {
                face_ordinal,
                sides,
            } => {
                let Some(owner_lane) = face_lane(*face_ordinal) else {
                    return Ok(None);
                };
                if !sides.iter().all(|side| {
                    side.face_ordinals.iter().copied().all(valid_face)
                        && side.edge_ordinals.iter().copied().all(valid_edge)
                }) {
                    return Ok(None);
                }
                owner_lane.clone()
            }
            MixedNode::FourFaces {
                face_ordinals,
                sides,
            } => {
                if !sides.iter().all(|side| {
                    side.face_ordinals.iter().copied().all(valid_face)
                        && side.edge_ordinals.iter().copied().all(valid_edge)
                }) {
                    return Ok(None);
                }
                let mut named = FastSet::default();
                for ordinal in face_ordinals {
                    let Some(lane) = face_lane(*ordinal) else {
                        return Ok(None);
                    };
                    named.extend(lane);
                }
                named
            }
            MixedNode::EdgeOnly { .. } => continue,
        };
        candidates = Some(match candidates {
            Some(previous) => previous.intersection(&incident).copied().collect(),
            None => incident,
        });
    }
    let Some(candidates) = candidates else {
        return Ok(None);
    };
    let mut candidates: Vec<i64> = candidates.into_iter().collect();
    candidates.sort_unstable();
    let mut resolved = None;
    for face in candidates {
        let Some(edges) = index.distinct_edges(face) else {
            return Ok(None);
        };
        if edges.len() != nodes.len() {
            continue;
        }
        let bound = nodes_take_edges(&nodes, &edges, budget, |node, edge| {
            if !mixed_node_incident_matches(index, face, node, edge, &lanes) {
                return Ok(false);
            }
            if !matches!(node, MixedNode::EdgeOnly { .. }) {
                index.charge_match(edge, budget)?;
            }
            mixed_node_matches(index, face, node, edge, &lanes, budget)
        })?;
        if bound && resolved.replace(face).is_some() {
            return Ok(None);
        }
    }
    Ok(resolved)
}
