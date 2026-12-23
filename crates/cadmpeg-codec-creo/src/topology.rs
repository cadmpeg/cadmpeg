// SPDX-License-Identifier: Apache-2.0
//! Native half-edge graph assembly from curve topology rows.
//!
//! [`build`] resolves successors only when a curve and face identify one
//! candidate. It emits a [`Loop`] only when traversal closes on its starting
//! half-edge.
#![deny(clippy::disallowed_methods)]

use cadmpeg_core::decode::id_from_index;
use cadmpeg_core::CodecError;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use crate::curve::CurveTopologyRow;

/// One of the two native curve suffix sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Side {
    /// The `F0`/`E0` suffix side.
    Zero,
    /// The `F1`/`E1` suffix side.
    One,
}

impl Side {
    /// The opposite side of this curve.
    pub(crate) const fn flip(self) -> Self {
        match self {
            Self::Zero => Self::One,
            Self::One => Self::Zero,
        }
    }

    /// Index into the two-element face and successor arrays.
    pub(crate) const fn index(self) -> usize {
        match self {
            Self::Zero => 0,
            Self::One => 1,
        }
    }
}

impl std::fmt::Display for Side {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.index().fmt(formatter)
    }
}

impl serde::Serialize for Side {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(match self {
            Self::Zero => 0,
            Self::One => 1,
        })
    }
}

/// A curve identifier paired with one of its two native sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct HalfEdgeId {
    /// The owning curve's `crv_id` in the `crv_array` namespace.
    pub(crate) curve_id: u32,
    /// The half-edge side: `0` for the `F0`/`E0` suffix fields, `1` for
    /// `F1`/`E1`.
    pub(crate) side: Side,
}

/// A native half-edge, its face, and its uniquely resolved successor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HalfEdge {
    /// This half-edge's curve and side.
    pub(crate) id: HalfEdgeId,
    /// The `srf_array` face identifier this half-edge side bounds (the
    /// corresponding `F0`/`F1` suffix field).
    pub(crate) face_id: Option<NonZeroU32>,
    /// The next half-edge on the same face, when exactly one candidate
    /// successor matched the row's `E0`/`E1` next-edge field on that face.
    /// `None` when the successor is absent or ambiguous.
    pub(crate) next: Option<HalfEdgeId>,
}

/// A closed ring of half-edges on one face.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Loop {
    /// The `srf_array` face identifier this loop bounds.
    face_id: Option<NonZeroU32>,
    /// The ring of half-edges in traversal order, starting from the first
    /// half-edge encountered for this face.
    half_edges: Vec<HalfEdgeId>,
}

impl Loop {
    /// Validates `half_edges` as one closed ring on `face_id`. `graph` must be
    /// sorted by half-edge identifier.
    pub(crate) fn new(
        face_id: Option<NonZeroU32>,
        half_edges: Vec<HalfEdgeId>,
        graph: &[HalfEdge],
    ) -> Option<Self> {
        if half_edges.is_empty() {
            return None;
        }
        let mut sorted = half_edges.clone();
        sorted.sort_unstable();
        if sorted.windows(2).any(|pair| pair[0] == pair[1]) {
            return None;
        }
        for (id, next) in half_edges.iter().zip(half_edges.iter().cycle().skip(1)) {
            let index = graph.binary_search_by_key(id, |edge| edge.id).ok()?;
            let repeated = index
                .checked_sub(1)
                .and_then(|before| graph.get(before))
                .into_iter()
                .chain(graph.get(index + 1))
                .any(|neighbour| neighbour.id == *id);
            let edge = &graph[index];
            if repeated || edge.face_id != face_id || edge.next != Some(*next) {
                return None;
            }
        }
        Some(Self {
            face_id,
            half_edges,
        })
    }

    pub(crate) fn face_id(&self) -> Option<NonZeroU32> {
        self.face_id
    }
    pub(crate) fn half_edges(&self) -> &[HalfEdgeId] {
        &self.half_edges
    }
}

/// One connected component of non-null `srf_array` face references.
///
/// The component is native topology only. It is not an emitted shell because
/// curve geometry, face carriers, and vertex bindings are independent layers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FaceComponent {
    /// Sorted nonzero face identifiers in the connected component.
    face_ids: Vec<u32>,
    /// Sorted curve identifiers whose two sides connect component faces.
    curve_ids: Vec<u32>,
}

impl FaceComponent {
    fn new(face_ids: Vec<u32>, curve_ids: Vec<u32>) -> Option<Self> {
        if face_ids.is_empty()
            || face_ids.contains(&0)
            || face_ids.windows(2).any(|pair| pair[0] >= pair[1])
            || curve_ids.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return None;
        }
        Some(Self {
            face_ids,
            curve_ids,
        })
    }
    pub(crate) fn face_ids(&self) -> &[u32] {
        &self.face_ids
    }
    pub(crate) fn curve_ids(&self) -> &[u32] {
        &self.curve_ids
    }
    #[cfg(test)]
    pub(crate) fn new_for_test(face_ids: Vec<u32>, curve_ids: Vec<u32>) -> Option<Self> {
        Self::new(face_ids, curve_ids)
    }
}

/// One topological vertex represented by its incident half-edge orbit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TopologicalVertex {
    /// Deterministic one-based vertex identifier.
    pub(crate) id: NonZeroU32,
    /// Sorted half-edges sharing this start vertex.
    half_edges: Vec<HalfEdgeId>,
}

impl TopologicalVertex {
    fn new(id: u32, half_edges: Vec<HalfEdgeId>) -> Option<Self> {
        let id = NonZeroU32::new(id)?;
        if half_edges.is_empty() || half_edges.windows(2).any(|pair| pair[0] >= pair[1]) {
            return None;
        }
        Some(Self { id, half_edges })
    }
    pub(crate) fn half_edges(&self) -> &[HalfEdgeId] {
        &self.half_edges
    }
    #[cfg(test)]
    pub(crate) fn new_for_test(id: u32, half_edges: Vec<HalfEdgeId>) -> Option<Self> {
        Self::new(id, half_edges)
    }
}

/// Start/end vertex binding for one oriented half-edge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HalfEdgeVertexIncidence {
    /// Bound oriented half-edge.
    pub(crate) half_edge: HalfEdgeId,
    /// Vertex orbit containing this half-edge.
    pub(crate) start_vertex_id: NonZeroU32,
    /// Start vertex of the resolved successor half-edge.
    pub(crate) end_vertex_id: Option<NonZeroU32>,
}

/// Return each uniquely identified curve's two half-edge start vertices.
///
/// Start vertices come from the vertex-orbit relation and remain available
/// when one or both successor end relations are unresolved. Callers that need
/// a complete oriented edge must use [`edge_vertex_pairs`] instead.
pub(crate) fn edge_start_vertex_pairs(
    incidence: &[HalfEdgeVertexIncidence],
) -> BTreeMap<u32, [NonZeroU32; 2]> {
    let mut by_curve = BTreeMap::<u32, [SingleSide<NonZeroU32>; 2]>::new();
    for binding in incidence {
        let sides = match by_curve.entry(binding.half_edge.curve_id) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert([SingleSide::Empty, SingleSide::Empty])
            }
        };
        sides[binding.half_edge.side.index()].push(binding.start_vertex_id);
    }
    let mut pairs = BTreeMap::new();
    for (curve_id, sides) in by_curve {
        if let (Some(first), Some(second)) = (sides[0].sole(), sides[1].sole()) {
            pairs.insert(curve_id, [*first, *second]);
        }
    }
    pairs
}

#[derive(Clone)]
enum SingleSide<T> {
    Empty,
    One(T),
    Many,
}

impl<T> SingleSide<T> {
    fn push(&mut self, value: T) {
        *self = match std::mem::replace(self, Self::Empty) {
            Self::Empty => Self::One(value),
            Self::One(_) | Self::Many => Self::Many,
        };
    }

    fn sole(&self) -> Option<&T> {
        match self {
            Self::One(value) => Some(value),
            Self::Empty | Self::Many => None,
        }
    }
}

/// Return every non-null face incident to a vertex orbit.
///
/// Each orbit member identifies an edge endpoint. Both half-edge sides of that
/// edge contribute face carriers at the endpoint, even when only one side is a
/// member of the outgoing orbit.
pub(crate) fn vertex_incident_faces(
    vertices: &[TopologicalVertex],
    edges: &[HalfEdge],
) -> BTreeMap<NonZeroU32, BTreeSet<u32>> {
    let mut by_id = BTreeMap::new();
    for edge in edges {
        by_id.insert(edge.id, edge.face_id);
    }
    let mut by_vertex = BTreeMap::new();
    for vertex in vertices {
        let mut faces = BTreeSet::new();
        for half_edge in &vertex.half_edges {
            for side in [
                *half_edge,
                HalfEdgeId {
                    curve_id: half_edge.curve_id,
                    side: half_edge.side.flip(),
                },
            ] {
                if let Some(face) = by_id.get(&side).copied().flatten().map(NonZeroU32::get) {
                    faces.insert(face);
                }
            }
        }
        by_vertex.insert(vertex.id, faces);
    }
    by_vertex
}

/// Resolve a curve's side-0 start and side-1 start as its oriented endpoint
/// pair when at least one face loop supplies the corresponding end relation.
/// Any supplied relation must agree with the opposite side's start vertex.
pub(crate) fn edge_vertex_pairs(
    incidence: &[HalfEdgeVertexIncidence],
) -> BTreeMap<u32, [NonZeroU32; 2]> {
    let mut by_curve = BTreeMap::<u32, [SingleSide<&HalfEdgeVertexIncidence>; 2]>::new();
    for binding in incidence {
        let sides = match by_curve.entry(binding.half_edge.curve_id) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert([SingleSide::Empty, SingleSide::Empty])
            }
        };
        sides[binding.half_edge.side.index()].push(binding);
    }
    let mut pairs = BTreeMap::new();
    for (curve_id, sides) in by_curve {
        let (Some(forward), Some(reverse)) = (sides[0].sole(), sides[1].sole()) else {
            continue;
        };
        if forward
            .end_vertex_id
            .is_some_and(|end| end != reverse.start_vertex_id)
            || reverse
                .end_vertex_id
                .is_some_and(|end| end != forward.start_vertex_id)
            || (forward.end_vertex_id.is_none() && reverse.end_vertex_id.is_none())
        {
            continue;
        }
        pairs.insert(curve_id, [forward.start_vertex_id, reverse.start_vertex_id]);
    }
    pairs
}

/// What one half-edge set states about its topological vertices.
#[derive(Debug)]
pub(crate) struct VertexOrbits {
    /// Topological vertex identities, one per admitted half-edge orbit.
    pub(crate) vertices: Vec<TopologicalVertex>,
    /// Start and end vertex binding of every half-edge an admitted orbit holds.
    pub(crate) incidence: Vec<HalfEdgeVertexIncidence>,
    /// The seed half-edge of every orbit past the one-based `u32` vertex
    /// identifier space, in traversal order. Each names an orbit this scan
    /// states no vertex for; its half-edges carry no incidence, and the decode
    /// report names the lane and the first instance.
    pub(crate) unstatable_orbits: Vec<HalfEdgeId>,
}

/// Build topological vertex orbits under `twin(previous(h))` and bind each
/// half-edge's start and end vertex.
/// Groups half-edges into start-vertex orbits.
///
/// An orbit past the one-based `u32` vertex identifier space states no vertex:
/// two orbits would otherwise carry one identifier and the incidence map would
/// bind the wrong half-edges. That orbit is named in
/// [`VertexOrbits::unstatable_orbits`] by its seed half-edge and refused at its
/// own lane. The rest of
/// the file's topology is unaffected, so it is not a whole-file refusal.
pub(crate) fn vertex_orbits(edges: &[HalfEdge]) -> Result<VertexOrbits, CodecError> {
    let mut by_id = BTreeMap::new();
    for (position, edge) in edges.iter().enumerate() {
        by_id.insert(edge.id, position);
    }
    let mut predecessors: Vec<_> = edges.iter().map(|_| SingleSide::Empty).collect();
    for edge in edges {
        if let Some(position) = edge.next.and_then(|next| by_id.get(&next)) {
            predecessors[*position].push(edge.id);
        }
    }
    let mut parents = Vec::new();
    parents.extend(0..edges.len());
    let mut sizes: Vec<_> = edges.iter().map(|_| 1usize).collect();
    for &position in by_id.values() {
        let Some(previous) = predecessors[position].sole() else {
            continue;
        };
        let twin_previous = HalfEdgeId {
            curve_id: previous.curve_id,
            side: previous.side.flip(),
        };
        let Some(&other) = by_id.get(&twin_previous) else {
            continue;
        };
        let mut left = vertex_component_root(&mut parents, position);
        let mut right = vertex_component_root(&mut parents, other);
        if left != right {
            if sizes[left] < sizes[right] {
                std::mem::swap(&mut left, &mut right);
            }
            // Disjoint component sizes sum to at most the admitted edge count.
            parents[right] = left;
            sizes[left] += sizes[right];
        }
    }
    let mut group_by_root: Vec<Option<usize>> = edges.iter().map(|_| None).collect();
    let mut groups: Vec<Vec<HalfEdgeId>> = Vec::new();
    for (&half_edge, &position) in &by_id {
        let root = vertex_component_root(&mut parents, position);
        let group = match group_by_root[root] {
            Some(group) => group,
            None => {
                let group = groups.len();
                groups.push(Vec::new());
                group_by_root[root] = Some(group);
                group
            }
        };
        groups[group].push(half_edge);
    }
    let mut vertices = Vec::new();
    let mut unstatable_orbits = Vec::new();
    for (position, half_edges) in groups.into_iter().enumerate() {
        let Some(id) = id_from_index(position).and_then(|position| position.checked_add(1)) else {
            unstatable_orbits.push(half_edges[0]);
            continue;
        };
        let vertex = TopologicalVertex::new(id, half_edges)
            .ok_or_else(|| CodecError::malformed("invalid derived Creo vertex orbit"))?;
        vertices.push(vertex);
    }
    let mut start_vertex: Vec<Option<NonZeroU32>> = edges.iter().map(|_| None).collect();
    for &position in by_id.values() {
        let root = vertex_component_root(&mut parents, position);
        start_vertex[position] = group_by_root[root]
            .and_then(id_from_index)
            .and_then(|group| group.checked_add(1))
            .and_then(NonZeroU32::new);
    }
    let mut incidence = Vec::new();
    for edge in edges {
        if let Some(start_vertex_id) = by_id.get(&edge.id).and_then(|&slot| start_vertex[slot]) {
            incidence.push(HalfEdgeVertexIncidence {
                half_edge: edge.id,
                start_vertex_id,
                end_vertex_id: edge
                    .next
                    .and_then(|next| by_id.get(&next))
                    .and_then(|&slot| start_vertex[slot]),
            });
        }
    }
    Ok(VertexOrbits {
        vertices,
        incidence,
        unstatable_orbits,
    })
}

fn vertex_component_root(parents: &mut [usize], mut position: usize) -> usize {
    while parents[position] != position {
        let parent = parents[position];
        parents[position] = parents[parent];
        position = parent;
    }
    position
}

/// Group bounded face references connected by uniquely identified curve
/// topology rows.
///
/// A curve contributes to a component when either of its sides names a face.
pub(crate) fn face_components(rows: &[CurveTopologyRow]) -> Result<Vec<FaceComponent>, CodecError> {
    let rows = crate::identity::uniquely_identified_rows(rows, |row| row.id);
    let mut adjacency = BTreeMap::<u32, BTreeSet<u32>>::new();
    let mut face_curves = BTreeMap::<u32, BTreeSet<u32>>::new();
    for row in &rows {
        let [left, right] = row.faces;
        for face in [left, right].into_iter().flatten().map(NonZeroU32::get) {
            face_set(&mut adjacency, face);
            let curves = face_set(&mut face_curves, face);
            curves.insert(row.id);
        }
        if let (Some(left), Some(right)) = (left, right) {
            if left != right {
                let neighbors = face_set(&mut adjacency, left.get());
                neighbors.insert(right.get());
                let neighbors = face_set(&mut adjacency, right.get());
                neighbors.insert(left.get());
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut components = Vec::new();
    for start in adjacency.keys().copied() {
        if seen.contains(&start) {
            continue;
        }
        seen.insert(start);
        let mut pending = Vec::new();
        pending.push(start);
        let mut faces = BTreeSet::new();
        let mut curves = BTreeSet::new();
        while let Some(face) = pending.pop() {
            faces.insert(face);
            for curve in face_curves.get(&face).into_iter().flatten().copied() {
                curves.insert(curve);
            }
            for neighbour in adjacency.get(&face).into_iter().flatten().copied() {
                if !seen.contains(&neighbour) {
                    seen.insert(neighbour);
                    pending.push(neighbour);
                }
            }
        }
        let mut face_ids = Vec::new();
        face_ids.extend(faces);
        let mut curve_ids = Vec::new();
        curve_ids.extend(curves);
        let component = FaceComponent::new(face_ids, curve_ids)
            .ok_or_else(|| CodecError::malformed("invalid derived Creo face component"))?;
        components.push(component);
    }
    Ok(components)
}

fn face_set(groups: &mut BTreeMap<u32, BTreeSet<u32>>, id: u32) -> &mut BTreeSet<u32> {
    match groups.entry(id) {
        std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::btree_map::Entry::Vacant(entry) => entry.insert(BTreeSet::new()),
    }
}

/// Select the model body count using the settled metadata precedence.
pub(crate) fn selected_body_count(
    declared_body_count: Option<u32>,
    first_quilt_ptr: Option<u32>,
    face_component_count: usize,
) -> Option<usize> {
    if let Some(count) = declared_body_count.filter(|count| *count > 0) {
        return usize::try_from(count).ok();
    }
    if first_quilt_ptr == Some(0) {
        return Some(1);
    }
    if face_component_count <= 1 {
        return Some(face_component_count);
    }
    (declared_body_count.is_none() && first_quilt_ptr.is_none()).then_some(face_component_count)
}

/// Return the non-visible curve rows that close same-face cycles for faces
/// already referenced by visible curve rows.
///
/// A non-visible row joins only when a same-face successor walk from a
/// visible row side reaches a closed cycle that uses it. When the walk ends
/// at a non-visible row with no stored successor, the stored parameter
/// endpoints in that face's chart may name the unique next row incident to
/// the exit endpoint. Other non-visible rows stay out of the model topology.
pub(crate) fn scoped_nonvisible_successors(
    visible: &[CurveTopologyRow],
    nonvisible: &[CurveTopologyRow],
    visible_parameters: &[crate::curve::CurveParameterRecord],
    nonvisible_parameters: &[crate::curve::CurveParameterRecord],
) -> Vec<CurveTopologyRow> {
    let visible_by_id: BTreeMap<u32, &CurveTopologyRow> =
        crate::identity::uniquely_identified_rows(visible, |row| row.id)
            .into_iter()
            .map(|row| (row.id, row))
            .collect();
    let nonvisible_by_id: BTreeMap<u32, &CurveTopologyRow> =
        crate::identity::uniquely_identified_rows(nonvisible, |row| row.id)
            .into_iter()
            .filter(|row| !visible_by_id.contains_key(&row.id))
            .map(|row| (row.id, row))
            .collect();
    let mut endpoints = BTreeMap::<(u32, usize), [[f64; 2]; 2]>::new();
    for record in visible_parameters.iter().chain(nonvisible_parameters) {
        for side in [0usize, 1] {
            if let Some(pair) = parameter_face_endpoints(record, side) {
                endpoints.insert((record.curve_id, side), pair);
            }
        }
    }
    let side_on_face = |row: &CurveTopologyRow, face: u32| -> Option<usize> {
        match (
            row.faces[0].map(NonZeroU32::get) == Some(face),
            row.faces[1].map(NonZeroU32::get) == Some(face),
        ) {
            (true, false) => Some(0),
            (false, true) => Some(1),
            _ => None,
        }
    };
    let row_by_id = |id: u32| -> Option<(&CurveTopologyRow, bool)> {
        if let Some(row) = visible_by_id.get(&id) {
            Some((*row, false))
        } else {
            nonvisible_by_id.get(&id).map(|row| (*row, true))
        }
    };
    let oriented = |row: &CurveTopologyRow, side: usize, face: u32| -> Option<[[f64; 2]; 2]> {
        let pair = endpoints.get(&(row.id, side)).copied()?;
        let next_id = row.next_edges[side];
        if next_id == 0 {
            return None;
        }
        let (next_row, _) = row_by_id(next_id)?;
        let next_side = side_on_face(next_row, face)?;
        let next_pair = endpoints.get(&(next_id, next_side)).copied()?;
        let shared = [
            points_match(pair[0], next_pair[0]) || points_match(pair[0], next_pair[1]),
            points_match(pair[1], next_pair[0]) || points_match(pair[1], next_pair[1]),
        ];
        match shared {
            [true, false] => Some([pair[1], pair[0]]),
            [false, true] => Some(pair),
            _ => None,
        }
    };
    let stored_rows: Vec<CurveTopologyRow> = visible_by_id
        .values()
        .map(|row| (*row).clone())
        .chain(nonvisible_by_id.values().map(|row| (*row).clone()))
        .collect();
    let faces_with_stored_loop: BTreeSet<u32> = build(&stored_rows)
        .map(|(_, loops)| {
            loops
                .iter()
                .filter_map(|lp| lp.face_id().map(NonZeroU32::get))
                .collect()
        })
        .unwrap_or_default();
    let mut selected = BTreeSet::new();
    let mut overrides = BTreeMap::<(u32, usize), u32>::new();
    for start in visible_by_id.values() {
        for start_side in [Side::Zero.index(), Side::One.index()] {
            let Some(face) = start.faces[start_side].map(NonZeroU32::get) else {
                continue;
            };
            let start_oriented = oriented(start, start_side, face);
            let mut visited = BTreeMap::<(u32, usize), usize>::new();
            let mut path = Vec::<(u32, usize, bool)>::new();
            let mut path_overrides = Vec::<Option<u32>>::new();
            let mut current = (start.id, start_side, false);
            let mut incoming = start_oriented.map(|pair| pair[0]);
            loop {
                if let Some(&index) = visited.get(&(current.0, current.1)) {
                    let cycle = &path[index..];
                    if cycle.iter().any(|(_, _, nonvisible)| *nonvisible) {
                        for (position, (id, side, nonvisible)) in
                            path.iter().enumerate().skip(index)
                        {
                            if *nonvisible {
                                selected.insert(*id);
                                if let Some(next) = path_overrides[position] {
                                    overrides.insert((*id, *side), next);
                                }
                            }
                        }
                    }
                    break;
                }
                visited.insert((current.0, current.1), path.len());
                path.push(current);
                let row = if current.2 {
                    nonvisible_by_id.get(&current.0).copied()
                } else {
                    visible_by_id.get(&current.0).copied()
                };
                let Some(row) = row else {
                    path_overrides.push(None);
                    break;
                };
                let next_id = row.next_edges[current.1];
                let stored = if next_id != 0 {
                    row_by_id(next_id).and_then(|(next_row, is_nonvisible)| {
                        let side = side_on_face(next_row, face)?;
                        Some((next_id, side, is_nonvisible))
                    })
                } else {
                    None
                };
                let pair = endpoints.get(&(current.0, current.1)).copied();
                let exit = incoming.and_then(|incoming| match pair {
                    Some(pair) if points_match(pair[0], incoming) => Some(pair[1]),
                    Some(pair) if points_match(pair[1], incoming) => Some(pair[0]),
                    _ => None,
                });
                if let Some((next_id, next_side, next_nonvisible)) = stored {
                    let matches_incoming = incoming.is_none()
                        || exit.is_some_and(|exit| {
                            endpoints
                                .get(&(next_id, next_side))
                                .is_some_and(|next_pair| {
                                    points_match(next_pair[0], exit)
                                        || points_match(next_pair[1], exit)
                                })
                        });
                    if !matches_incoming {
                        path_overrides.push(None);
                        break;
                    }
                    path_overrides.push(None);
                    current = (next_id, next_side, next_nonvisible);
                    incoming = exit;
                    continue;
                }
                let Some(exit) = exit else {
                    path_overrides.push(None);
                    break;
                };
                if !current.2 || faces_with_stored_loop.contains(&face) {
                    path_overrides.push(None);
                    break;
                }
                let mut closing_start = Vec::<(u32, usize, bool)>::new();
                let mut returns_to_path = Vec::<(u32, usize, bool)>::new();
                let mut open_ended = Vec::<(u32, usize, bool)>::new();
                let mut leading = Vec::<(u32, usize, bool)>::new();
                for (candidate, nonvisible) in visible_by_id
                    .values()
                    .map(|row| (*row, false))
                    .chain(nonvisible_by_id.values().map(|row| (*row, true)))
                {
                    if candidate.id == current.0 {
                        continue;
                    }
                    let Some(side) = side_on_face(candidate, face) else {
                        continue;
                    };
                    let Some(candidate_pair) = endpoints.get(&(candidate.id, side)).copied() else {
                        continue;
                    };
                    let next = candidate.next_edges[side];
                    let starts_at_exit = if next == 0 {
                        points_match(candidate_pair[0], exit)
                            ^ points_match(candidate_pair[1], exit)
                    } else {
                        oriented(candidate, side, face)
                            .is_some_and(|pair| points_match(pair[0], exit))
                    };
                    if !starts_at_exit {
                        continue;
                    }
                    let is_start = candidate.id == start.id && side == start_side;
                    if !is_start && visited.contains_key(&(candidate.id, side)) {
                        continue;
                    }
                    let entry = (candidate.id, side, nonvisible);
                    if is_start {
                        closing_start.push(entry);
                    } else if next == 0 {
                        open_ended.push(entry);
                    } else if row_by_id(next).is_some_and(|(next_row, _)| {
                        side_on_face(next_row, face)
                            .is_some_and(|next_side| visited.contains_key(&(next, next_side)))
                    }) {
                        returns_to_path.push(entry);
                    } else {
                        leading.push(entry);
                    }
                }
                let chosen = if closing_start.len() == 1 {
                    Some(closing_start[0])
                } else if returns_to_path.len() == 1 {
                    Some(returns_to_path[0])
                } else if open_ended.len() == 1 {
                    Some(open_ended[0])
                } else if leading.len() == 1
                    && (closing_start.len() + returns_to_path.len() + open_ended.len()) == 0
                {
                    Some(leading[0])
                } else {
                    None
                };
                let Some((next_id, next_side, next_nonvisible)) = chosen else {
                    path_overrides.push(None);
                    break;
                };
                path_overrides.push(Some(next_id));
                current = (next_id, next_side, next_nonvisible);
                incoming = Some(exit);
            }
        }
    }
    selected
        .into_iter()
        .filter_map(|id| {
            let mut row = nonvisible_by_id.get(&id).copied()?.clone();
            for side in [0usize, 1] {
                if let Some(next) = overrides.get(&(id, side)) {
                    row.next_edges[side] = *next;
                }
            }
            Some(row)
        })
        .collect()
}

fn parameter_face_endpoints(
    record: &crate::curve::CurveParameterRecord,
    side: usize,
) -> Option<[[f64; 2]; 2]> {
    let tokens = &record.scalar_tokens;
    if tokens.len() < 8 || !tokens.len().is_multiple_of(4) {
        return None;
    }
    let last = (tokens.len() / 4 - 1) * 4;
    Some([
        [tokens[2 * side].value, tokens[2 * side + 1].value],
        [
            tokens[last + 2 * side].value,
            tokens[last + 2 * side + 1].value,
        ],
    ])
}

fn points_match(left: [f64; 2], right: [f64; 2]) -> bool {
    const ENDPOINT_TOLERANCE: f64 = 1.0e-5;
    (left[0] - right[0]).abs() <= ENDPOINT_TOLERANCE
        && (left[1] - right[1]).abs() <= ENDPOINT_TOLERANCE
}

/// Add the joined successor curve identifiers to each visible component.
pub(crate) fn extend_component_curves(
    components: &mut [FaceComponent],
    joined_rows: &[CurveTopologyRow],
) {
    let rows = crate::identity::uniquely_identified_rows(joined_rows, |row| row.id);
    for component in components {
        let faces: BTreeSet<u32> = component.face_ids.iter().copied().collect();
        let mut curves: BTreeSet<u32> = component.curve_ids.iter().copied().collect();
        for row in &rows {
            if row
                .faces
                .iter()
                .flatten()
                .any(|face| faces.contains(&face.get()))
            {
                curves.insert(row.id);
            }
        }
        component.curve_ids = curves.into_iter().collect();
    }
}

/// Build half-edges and closed loops from uniquely identified curve topology
/// rows. Repeated curve identifiers define no derived topology because a
/// half-edge identity cannot distinguish their sides.
///
/// Ambiguous or missing successors remain `None` and cannot form loops.
pub(crate) fn build(rows: &[CurveTopologyRow]) -> Result<(Vec<HalfEdge>, Vec<Loop>), CodecError> {
    let mut rows = crate::identity::uniquely_identified_rows(rows, |row| row.id);
    rows.sort_unstable_by_key(|row| row.id);
    // Identifiers are unique and sorted, so the half-edge at `2 * row + side`
    // is also at that position in half-edge identifier order.
    let half_edge_id = |index: usize| HalfEdgeId {
        curve_id: rows[index / 2].id,
        side: if index.is_multiple_of(2) {
            Side::Zero
        } else {
            Side::One
        },
    };
    let mut edges = Vec::new();
    let mut successors = Vec::new();
    for row in &rows {
        for side in [Side::Zero, Side::One] {
            let face_id = row.faces[side.index()];
            let next_row = rows
                .binary_search_by_key(&row.next_edges[side.index()], |row| row.id)
                .ok();
            let next = next_row.and_then(|next_row| {
                let target = rows[next_row];
                match (
                    target.faces[Side::Zero.index()] == face_id,
                    target.faces[Side::One.index()] == face_id,
                ) {
                    (true, false) => Some(next_row * 2 + Side::Zero.index()),
                    (false, true) => Some(next_row * 2 + Side::One.index()),
                    _ => None,
                }
            });
            successors.push(next);
            edges.push(HalfEdge {
                id: HalfEdgeId {
                    curve_id: row.id,
                    side,
                },
                face_id,
                next: next.map(half_edge_id),
            });
        }
    }
    let mut consumed: Vec<_> = edges.iter().map(|_| false).collect();
    let mut open: Vec<_> = edges.iter().map(|_| false).collect();
    // A walk that reaches a `cyclic` member, a `consumed` member, or a `tail`
    // member from outside that cycle ends in a cycle without its start, so it
    // forms no loop and marks nothing open.
    let mut cyclic: Vec<_> = edges.iter().map(|_| false).collect();
    let mut tail: Vec<_> = edges.iter().map(|_| false).collect();
    // The start of the walk that last visited each half-edge.
    let mut visited_by: Vec<_> = edges.iter().map(|_| usize::MAX).collect();
    let mut loops = Vec::new();
    for (start, edge) in edges.iter().enumerate() {
        if consumed[start] || open[start] || tail[start] {
            continue;
        }
        let start_on_cycle = cyclic[start];
        let mut ring = Vec::new();
        let mut current = start;
        let mut open_ended = false;
        loop {
            if open[current] {
                open_ended = true;
                break;
            }
            if !start_on_cycle && (tail[current] || consumed[current] || cyclic[current]) {
                for index in ring.drain(..) {
                    tail[index] = true;
                }
                break;
            }
            if visited_by[current] == start {
                if current == start {
                    for &index in &ring {
                        consumed[index] = true;
                    }
                    let half_edges = ring.drain(..).map(half_edge_id).collect();
                    let closed = Loop::new(edge.face_id, half_edges, &edges)
                        .ok_or_else(|| CodecError::malformed("invalid derived Creo closed ring"))?;
                    loops.push(closed);
                } else if let Some(entry) = ring.iter().position(|index| *index == current) {
                    for &index in &ring[..entry] {
                        tail[index] = true;
                    }
                    for &index in &ring[entry..] {
                        cyclic[index] = true;
                    }
                }
                break;
            }
            visited_by[current] = start;
            ring.push(current);
            let Some(next) = successors[current] else {
                open_ended = true;
                break;
            };
            if edges[next].face_id != edge.face_id {
                open_ended = true;
                break;
            }
            current = next;
        }
        if open_ended {
            for index in ring {
                open[index] = true;
            }
        }
    }
    Ok((edges, loops))
}

#[cfg(test)]
mod tests;
