// SPDX-License-Identifier: Apache-2.0
//! Coordinate-root assignment and incidence-constrained closure.

use super::quotient::MeshQuotient;
use super::root_domains::{enforce_edge_arc_consistency, enforce_sparse_endpoint_membership};
use super::PointAssignmentOutcome;
use crate::families::standard::topology::incidence_cycles;
use crate::solve::incidence::{compact_boundary_domain_viable, deferred_boundary_cycle_matches};
use crate::solve::matching::distinct_domain_matching_with_budget;
use crate::solve::missing_edge::{
    same_unordered_pair, MeshBoundaryEdgeCandidate, MeshFaceBoundaryAssignment,
    MeshFaceBoundaryDomain,
};
use crate::solve::union_find::UnionFind;
use cadmpeg_core::decode::WorkBudget;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cadmpeg_core::decode::work_units;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
#[derive(Clone, Copy)]
struct PartialCompactAssignmentViableInputs<'input0, 'input1, 'input2, 'input3, 'input5> {
    domain: &'input0 MeshFaceBoundaryDomain,
    local_edge_by_id: &'input1 HashMap<usize, usize>,
    edges: &'input2 [[usize; 2]],
    global_edge_count: usize,
    assigned: &'input3 [Option<usize>],
    candidate: (usize, usize),
    budget: Option<&'input5 WorkBudget>,
}

/// Find an augmenting path from `component`, trying cycles in index order.
/// Each frame holds a component and the cycle it is trying.
fn augment_cycle_matching(
    component: usize,
    compatible: &[Vec<bool>],
    seen: &mut [bool],
    matched: &mut [Option<usize>],
) -> bool {
    let mut frames = vec![(component, 0usize)];
    let mut returned = None::<bool>;
    while let Some(&(component, cycle)) = frames.last() {
        let top = frames.len() - 1;
        if let Some(available) = returned.take() {
            if available {
                matched[cycle] = Some(component);
                frames.pop();
                returned = Some(true);
            } else {
                frames[top].1 = cycle + 1;
            }
            continue;
        }
        let Some(next) =
            (cycle..matched.len()).find(|&next| compatible[component][next] && !seen[next])
        else {
            frames.pop();
            returned = Some(false);
            continue;
        };
        seen[next] = true;
        frames[top].1 = next;
        match matched[next] {
            Some(previous) => frames.push((previous, 0)),
            None => {
                matched[next] = Some(component);
                frames.pop();
                returned = Some(true);
            }
        }
    }
    returned == Some(true)
}

fn partial_compact_assignment_viable(
    ctx: &DecodeContext<'_>,
    inputs: PartialCompactAssignmentViableInputs<'_, '_, '_, '_, '_>,
) -> Result<bool, CodecError> {
    let PartialCompactAssignmentViableInputs {
        domain,
        local_edge_by_id,
        edges,
        global_edge_count,
        assigned,
        candidate,
        budget,
    } = inputs;

    let relevant = match domain {
        MeshFaceBoundaryDomain::Ordered(_) => return Ok(true),
        MeshFaceBoundaryDomain::UnorderedFullCycle(edges) => edges.clone(),
        MeshFaceBoundaryDomain::DeferredValidation(domain) => {
            let mut edges = domain.missing_edges.clone();
            for edge in domain
                .cycles
                .iter()
                .flat_map(|cycle| cycle.exact_uses.iter().map(|(use_, _)| use_.edge))
            {
                edges.push(edge);
            }
            edges.sort_unstable_by(Ord::cmp);
            edges.dedup();
            edges
        }
    };
    if budget.is_some_and(|budget| !budget.charge_by(work_units(relevant.len()))) {
        return Ok(false);
    }
    let value = |root| {
        if root == candidate.0 {
            Some(candidate.1)
        } else {
            assigned[root]
        }
    };
    let mut selected = HashMap::new();
    let mut selected_edges = Vec::new();
    let mut adjacency = HashMap::<usize, Vec<usize>>::new();
    for &edge in &relevant {
        let Some(&local) = local_edge_by_id.get(&edge) else {
            return Ok(false);
        };
        let [left, right] = edges[local];
        let [Some(left), Some(right)] = [value(left), value(right)] else {
            continue;
        };
        selected.insert(edge, [left, right]);
        selected_edges.push(edge);

        adjacency.entry(left).or_default().push(edge);

        adjacency.entry(right).or_default().push(edge);
    }
    let mut closed_components = Vec::new();
    let mut seen_edges = HashSet::new();
    for &first in &selected_edges {
        if seen_edges.contains(&first) {
            continue;
        }
        let mut stack = Vec::new();
        stack.push(first);
        let mut component = Vec::new();
        let mut vertices = HashSet::new();
        while let Some(edge) = stack.pop() {
            if seen_edges.contains(&edge) {
                continue;
            }
            seen_edges.insert(edge);
            component.push(edge);
            for point in selected[&edge] {
                vertices.insert(point);

                stack.extend(adjacency[&point].iter().copied());
            }
        }
        if vertices.iter().all(|point| adjacency[point].len() == 2) {
            closed_components.push(component);
        }
    }
    match domain {
        MeshFaceBoundaryDomain::Ordered(_) => Ok(true),
        MeshFaceBoundaryDomain::UnorderedFullCycle(_) => Ok(closed_components.is_empty()
            || (selected_edges.len() == relevant.len() && closed_components.len() == 1)),
        MeshFaceBoundaryDomain::DeferredValidation(domain) => {
            if closed_components.len() > domain.cycles.len() {
                return Ok(false);
            }
            let mut missing = HashSet::new();
            for &edge in &domain.missing_edges {
                missing.insert(edge);
            }
            let mut edge_points = ctx.alloc_filled(
                global_edge_count,
                [0; 2],
                "catia coordinate assignment edge points",
            )?;
            for (&edge, &points) in &selected {
                edge_points[edge] = points;
            }
            let mut compatible = Vec::new();
            for component in &closed_components {
                let incidence = incidence_cycles(component, &edge_points)?;
                let Some([incidence]) = incidence.as_deref() else {
                    return Ok(false);
                };
                compatible.push(
                    domain
                        .cycles
                        .iter()
                        .map(|cycle| {
                            deferred_boundary_cycle_matches(cycle, incidence.as_slice(), &missing)
                        })
                        .collect::<Vec<_>>(),
                );
            }
            let mut matched = vec![None; domain.cycles.len()];
            for component in 0..closed_components.len() {
                let mut visited = vec![false; domain.cycles.len()];
                if !augment_cycle_matching(component, &compatible, &mut visited, &mut matched) {
                    return Ok(false);
                }
            }
            Ok(true)
        }
    }
}

pub(super) struct CloseCoordinateRootsWithIncidenceInputs<
    'input0,
    'input1,
    'input2,
    'input3,
    'input5,
    'input6,
    'input7,
> {
    pub(super) quotient: &'input0 mut MeshQuotient,
    pub(super) point_count: usize,
    pub(super) edge_candidates: &'input1 [Vec<[usize; 2]>],
    pub(super) incidence: Option<(&'input2 [[usize; 2]], &'input3 [MeshFaceBoundaryDomain])>,
    pub(super) budget: Option<&'input5 WorkBudget>,
    pub(super) component_search_budget: Option<usize>,
    pub(super) ambiguous: &'input6 Cell<bool>,
    pub(super) exhausted: &'input7 Cell<bool>,
}

pub(super) fn close_coordinate_roots_with_incidence(
    ctx: &DecodeContext<'_>,
    inputs: CloseCoordinateRootsWithIncidenceInputs<'_, '_, '_, '_, '_, '_, '_>,
) -> Result<Option<HashMap<usize, usize>>, CodecError> {
    // resource-cap: MAX_COORDINATE_CLOSURE_STATES = 4
    const MAX_COORDINATE_CLOSURE_STATES: usize = 256;
    struct LocalIncidence<'a> {
        edge_faces: Vec<[usize; 2]>,
        face_edges: Vec<Vec<usize>>,
        closed_faces: Vec<bool>,
        boundary_domains: &'a [MeshFaceBoundaryDomain],
    }
    fn pair_supported(candidates: &[[usize; 2]], left: usize, right: usize) -> bool {
        candidates.is_empty()
            || candidates
                .iter()
                .any(|pair| same_unordered_pair(*pair, [left, right]))
    }

    fn partial_ordered_assignment_viable(
        assignment: &MeshFaceBoundaryAssignment,
        local_edge_by_id: &HashMap<usize, usize>,
        edges: &[[usize; 2]],
        domains: &[Vec<usize>],
        assigned: &[Option<usize>],
        candidate: Option<(usize, usize)>,
        budget: Option<&WorkBudget>,
    ) -> bool {
        let directions = |use_: MeshBoundaryEdgeCandidate| match use_.reversed {
            Some(reversed) => [Some(reversed), None],
            None => [Some(false), Some(true)],
        };
        let port_root = |use_: MeshBoundaryEdgeCandidate, reversed: bool, end: bool| {
            let local = *local_edge_by_id.get(&use_.edge)?;
            Some(edges[local][usize::from(if end { !reversed } else { reversed })])
        };
        let compatible = |left: usize, right: usize, charge: bool| {
            if charge && budget.is_some_and(|budget| !budget.charge()) {
                return false;
            }
            let value = |root| {
                candidate
                    .filter(|(candidate_root, _)| *candidate_root == root)
                    .map(|(_, point)| point)
                    .or_else(|| assigned.get(root).copied().flatten())
            };
            match (value(left), value(right)) {
                (Some(left), Some(right)) => left == right,
                (Some(point), None) => domains[right].contains(&point),
                (None, Some(point)) => domains[left].contains(&point),
                (None, None) => !domains[left]
                    .iter()
                    .all(|point| !domains[right].contains(point)),
            }
        };

        assignment.boundaries.iter().all(|boundary| {
            let Some((first, tail)) = boundary.split_first() else {
                return false;
            };
            let last = tail.last().copied().unwrap_or(*first);
            directions(*first)
                .into_iter()
                .flatten()
                .any(|first_direction| {
                    let mut previous = [Some(first_direction), None];
                    for index in 1..boundary.len() {
                        let mut next = [None; 2];
                        let mut next_count = 0;
                        for direction in directions(boundary[index]).into_iter().flatten() {
                            if previous
                                .iter()
                                .copied()
                                .flatten()
                                .any(|previous_direction| {
                                    let Some(left) =
                                        port_root(boundary[index - 1], previous_direction, true)
                                    else {
                                        return false;
                                    };
                                    let Some(right) = port_root(boundary[index], direction, false)
                                    else {
                                        return false;
                                    };
                                    compatible(left, right, true)
                                })
                            {
                                next[next_count] = Some(direction);
                                next_count += 1;
                            }
                        }
                        if next_count == 0 {
                            return false;
                        }
                        previous = next;
                    }
                    previous.into_iter().flatten().any(|previous_direction| {
                        let Some(left) = port_root(last, previous_direction, true) else {
                            return false;
                        };
                        let Some(right) = port_root(*first, first_direction, false) else {
                            return false;
                        };
                        compatible(left, right, false)
                    })
                })
        })
    }
    fn complete_ordered_assignment_viable(
        assignment: &MeshFaceBoundaryAssignment,
        edge_points: &[Option<[usize; 2]>],
        budget: Option<&WorkBudget>,
    ) -> bool {
        let directions = |use_: MeshBoundaryEdgeCandidate| match use_.reversed {
            Some(reversed) => [Some(reversed), None],
            None => [Some(false), Some(true)],
        };
        assignment.boundaries.iter().all(|boundary| {
            let Some(first) = boundary.first().copied() else {
                return false;
            };
            directions(first)
                .into_iter()
                .flatten()
                .any(|first_reversed| {
                    let Some(first_points) = edge_points.get(first.edge).copied().flatten() else {
                        return false;
                    };
                    let first_start = first_points[usize::from(first_reversed)];
                    let mut ends = [Some(first_points[usize::from(!first_reversed)]), None];
                    for use_ in &boundary[1..] {
                        let Some(points) = edge_points.get(use_.edge).copied().flatten() else {
                            return false;
                        };
                        let mut next = [None; 2];
                        for current in ends.into_iter().flatten() {
                            for reversed in directions(*use_).into_iter().flatten() {
                                if budget.is_some_and(|budget| !budget.charge()) {
                                    return false;
                                }
                                if points[usize::from(reversed)] == current {
                                    let endpoint = points[usize::from(!reversed)];
                                    if !next.contains(&Some(endpoint)) {
                                        if next[0].is_none() {
                                            next[0] = Some(endpoint);
                                        } else {
                                            next[1] = Some(endpoint);
                                        }
                                    }
                                }
                            }
                        }
                        if next[0].is_none() {
                            return false;
                        }
                        ends = next;
                    }
                    ends.contains(&Some(first_start))
                })
        })
    }
    struct CoordinateClosureSearch<
        'input0,
        'input1,
        'input2,
        'input3,
        'input4,
        'input5,
        'input6,
        'input7,
        'input8,
        'input9,
        'input10,
        'input11,
        'input12,
        'input13,
        'input14,
        'input16,
    > {
        domains: &'input0 [Vec<usize>],
        edges: &'input1 [[usize; 2]],
        edge_ids: &'input2 [usize],
        local_edge_by_id: &'input3 HashMap<usize, usize>,
        root_edges: &'input4 [Vec<usize>],
        edge_candidates: &'input5 [Vec<[usize; 2]>],
        incidence: Option<&'input7 LocalIncidence<'input6>>,
        component_points: &'input8 HashSet<usize>,
        assigned: &'input9 mut [Option<usize>],
        point_uses: &'input10 mut [usize],
        solutions: &'input11 mut Vec<Vec<usize>>,
        states: &'input12 mut usize,
        state_limit: usize,
        exhausted: &'input13 mut bool,
        base_degrees: &'input14 mut HashMap<(usize, usize), usize>,
        budget: Option<&'input16 WorkBudget>,
        depth: usize,
    }
    fn walk(
        ctx: &DecodeContext<'_>,
        inputs: CoordinateClosureSearch<
            '_,
            '_,
            '_,
            '_,
            '_,
            '_,
            '_,
            '_,
            '_,
            '_,
            '_,
            '_,
            '_,
            '_,
            '_,
            '_,
        >,
    ) -> Result<(), CodecError> {
        enum CoordinateBranch {
            Search { root: usize, values: Vec<usize> },
            Complete(Vec<usize>),
        }
        struct DegreeUndo {
            entries: Vec<((usize, usize), Option<usize>)>,
        }
        fn adjust_assignment_degrees(
            root: usize,
            assigned: &[Option<usize>],
            edges: &[[usize; 2]],
            root_edges: &[Vec<usize>],
            incidence: Option<&LocalIncidence<'_>>,
            degrees: &mut HashMap<(usize, usize), usize>,
        ) -> Result<DegreeUndo, CodecError> {
            let mut undo = DegreeUndo {
                entries: Vec::new(),
            };
            let Some(incidence) = incidence else {
                return Ok(undo);
            };
            let edge_faces = &incidence.edge_faces;
            for &edge in &root_edges[root] {
                let [left, right] = edges[edge];
                let [Some(left), Some(right)] = [assigned[left], assigned[right]] else {
                    continue;
                };
                let faces = edge_faces[edge];
                for (rank, face) in faces.into_iter().enumerate() {
                    if rank > 0 && face == faces[0] {
                        continue;
                    }
                    for point in [left, right] {
                        let key = (face, point);
                        let previous = degrees.get(&key).copied();

                        let degree = degrees.entry(key).or_default();
                        *degree = degree.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("CATIA coordinate closure degree exceeds usize")
                        })?;
                        undo.entries.push((key, previous));
                    }
                }
            }
            Ok(undo)
        }
        fn restore_assignment_degrees(
            degrees: &mut HashMap<(usize, usize), usize>,
            undo: DegreeUndo,
        ) {
            for (key, previous) in undo.entries.into_iter().rev() {
                match previous {
                    Some(degree) => {
                        degrees.insert(key, degree);
                    }
                    None => {
                        degrees.remove(&key);
                    }
                }
            }
        }
        struct CoordinateAssignment<'input0, 'input1, 'input2, 'input3, 'input4, 'input5, 'input7> {
            root: usize,
            point: usize,
            assigned: &'input0 mut [Option<usize>],
            edges: &'input1 [[usize; 2]],
            root_edges: &'input2 [Vec<usize>],
            incidence: Option<&'input4 LocalIncidence<'input3>>,
            degrees: &'input5 mut HashMap<(usize, usize), usize>,
            budget: Option<&'input7 WorkBudget>,
        }
        fn assign(
            inputs: CoordinateAssignment<'_, '_, '_, '_, '_, '_, '_>,
        ) -> Result<Option<DegreeUndo>, CodecError> {
            let CoordinateAssignment {
                root,
                point,
                assigned,
                edges,
                root_edges,
                incidence,
                degrees,
                budget,
            } = inputs;

            if budget.is_some_and(|budget| !budget.charge_by(root_edges[root].len())) {
                return Ok(None);
            }
            assigned[root] = Some(point);
            Ok(Some(adjust_assignment_degrees(
                root, assigned, edges, root_edges, incidence, degrees,
            )?))
        }
        fn unassign(
            root: usize,
            assigned: &mut [Option<usize>],
            degrees: &mut HashMap<(usize, usize), usize>,
            undo: DegreeUndo,
        ) {
            restore_assignment_degrees(degrees, undo);
            assigned[root] = None;
        }
        fn rollback(
            assigned: &mut [Option<usize>],
            point_uses: &mut [usize],
            propagated: Vec<(usize, usize, DegreeUndo)>,
            degrees: &mut HashMap<(usize, usize), usize>,
        ) {
            for (root, point, undo) in propagated.into_iter().rev() {
                point_uses[point] -= 1;
                unassign(root, assigned, degrees, undo);
            }
        }
        fn affected_roots(
            root: usize,
            root_edges: &[Vec<usize>],
            edges: &[[usize; 2]],
            incidence: Option<&LocalIncidence<'_>>,
        ) -> HashSet<usize> {
            let mut affected = HashSet::new();
            for &edge in &root_edges[root] {
                for point in edges[edge] {
                    affected.insert(point);
                }
                let Some(incidence) = incidence else {
                    continue;
                };
                let faces = incidence.edge_faces[edge];
                for (rank, face) in faces.into_iter().enumerate() {
                    if rank > 0 && face == faces[0] {
                        continue;
                    }
                    for &face_edge in &incidence.face_edges[face] {
                        for point in edges[face_edge] {
                            affected.insert(point);
                        }
                    }
                }
            }
            affected.remove(&root);
            affected
        }

        let CoordinateClosureSearch {
            domains,
            edges,
            edge_ids,
            local_edge_by_id,
            root_edges,
            edge_candidates,
            incidence,
            component_points,
            assigned,
            point_uses,
            solutions,
            states,
            state_limit,
            exhausted,
            base_degrees,
            budget,
            depth,
        } = inputs;

        if solutions.len() > 1 || *exhausted {
            return Ok(());
        }
        if depth >= WorkBudget::RECURSION_DEPTH {
            if let Some(budget) = budget {
                budget.exhaust();
            }
            *exhausted = true;
            return Ok(());
        }
        if budget.is_some_and(|budget| !budget.charge()) {
            *exhausted = true;
            return Ok(());
        }
        let viable_values = |root: usize,
                             assigned: &[Option<usize>],
                             base_degrees: &HashMap<(usize, usize), usize>,
                             work_budget: Option<&WorkBudget>|
         -> Result<Vec<usize>, CodecError> {
            domains[root]
                .iter()
                .try_fold(Vec::new(), |mut values, point| {
                    let viable = (|| -> Result<bool, CodecError> {
                        let pair_viable = root_edges[root].iter().all(|edge| {
                            let [left, right] = edges[*edge];
                            let other = if left == root { right } else { left };
                            assigned[other].is_none_or(|other_point| {
                                pair_supported(
                                    &edge_candidates[edge_ids[*edge]],
                                    *point,
                                    other_point,
                                )
                            })
                        });
                        if !pair_viable {
                            return Ok(false);
                        }
                        let Some(incidence) = incidence else {
                            return Ok(true);
                        };
                        let edge_faces = &incidence.edge_faces;
                        if work_budget.is_some_and(|budget| {
                            !budget.charge_by(work_units(root_edges[root].len()))
                        }) {
                            return Ok(false);
                        }
                        let value = |endpoint| {
                            if endpoint == root {
                                Some(*point)
                            } else {
                                assigned[endpoint]
                            }
                        };
                        let mut delta_degrees = HashMap::<(usize, usize), usize>::new();
                        let mut affected_faces = Vec::new();
                        for &edge in &root_edges[root] {
                            let [left, right] = edges[edge];
                            let (Some(left), Some(right)) = (value(left), value(right)) else {
                                continue;
                            };
                            let faces = edge_faces[edge];
                            for (rank, face) in faces.into_iter().enumerate() {
                                if rank > 0 && face == faces[0] {
                                    continue;
                                }
                                affected_faces.push(face);
                                for endpoint in [left, right] {
                                    let key = (face, endpoint);
                                    let base = base_degrees.get(&key).copied().unwrap_or(0);
                                    let delta = delta_degrees.entry(key).or_default();
                                    let Some(next_delta) = delta.checked_add(1) else {
                                        return Ok(false);
                                    };
                                    *delta = next_delta;
                                    let Some(total) = base.checked_add(next_delta) else {
                                        return Ok(false);
                                    };
                                    if total > 2 {
                                        return Ok(false);
                                    }
                                }
                            }
                        }
                        affected_faces.sort_unstable();
                        affected_faces.dedup();
                        for &face in &affected_faces {
                            let mut face_points = Vec::new();
                            for &edge in &incidence.face_edges[face] {
                                let [left, right] = edges[edge];
                                if let (Some(left), Some(right)) = (value(left), value(right)) {
                                    face_points.push(left);
                                    face_points.push(right);
                                }
                            }
                            face_points.sort_unstable();
                            face_points.dedup();
                            for point in face_points {
                                let key = (face, point);
                                let degree = base_degrees.get(&key).copied().unwrap_or(0)
                                    + delta_degrees.get(&key).copied().unwrap_or(0);
                                if degree != 1 {
                                    continue;
                                }
                                if work_budget.is_some_and(|budget| {
                                    !budget.charge_by(work_units(incidence.face_edges[face].len()))
                                }) {
                                    return Ok(false);
                                }
                                let supported =
                                    incidence.face_edges[face].iter().copied().any(|edge| {
                                        let [left, right] = edges[edge];
                                        if value(left).is_some() && value(right).is_some() {
                                            return false;
                                        }
                                        let supports = |endpoint| {
                                            value(endpoint).is_some_and(|value| value == point)
                                                || (value(endpoint).is_none()
                                                    && domains[endpoint].contains(&point))
                                        };
                                        supports(left) || supports(right)
                                    });
                                if !supported {
                                    return Ok(false);
                                }
                            }
                        }
                        let boundaries_viable =
                            affected_faces
                                .iter()
                                .copied()
                                .try_fold(true, |viable, face| {
                                    if !viable {
                                        return Ok(false);
                                    }
                                    if !incidence.closed_faces[face] {
                                        return Ok(true);
                                    }
                                    let domain = &incidence.boundary_domains[face];
                                    match domain {
                                        MeshFaceBoundaryDomain::Ordered(assignments) => {
                                            Ok(assignments.iter().any(|assignment| {
                                                partial_ordered_assignment_viable(
                                                    assignment,
                                                    local_edge_by_id,
                                                    edges,
                                                    domains,
                                                    assigned,
                                                    Some((root, *point)),
                                                    work_budget,
                                                )
                                            }))
                                        }
                                        _ => partial_compact_assignment_viable(
                                            ctx,
                                            PartialCompactAssignmentViableInputs {
                                                domain,
                                                local_edge_by_id,
                                                edges,
                                                global_edge_count: edge_candidates.len(),
                                                assigned,
                                                candidate: (root, *point),
                                                budget: work_budget,
                                            },
                                        ),
                                    }
                                })?;
                        if !boundaries_viable {
                            return Ok(false);
                        }
                        Ok(true)
                    })()?;
                    if viable {
                        values.push(*point);
                    }
                    Ok(values)
                })
        };

        let mut propagated = Vec::new();
        let mut pending_roots = None::<HashSet<usize>>;
        let branch: Option<CoordinateBranch> = loop {
            let mut scanned_roots = Vec::new();
            if let Some(roots) = pending_roots.take() {
                for root in roots {
                    scanned_roots.push(root);
                }
            } else {
                for root in 0..domains.len() {
                    scanned_roots.push(root);
                }
            }
            scanned_roots.sort_unstable_by(|left, right| {
                (domains[*left].len(), *left).cmp(&(domains[*right].len(), *right))
            });
            let partial_scan = scanned_roots.len() < domains.len();
            let bounded_scan = !partial_scan
                && budget.is_some_and(|budget| {
                    assigned
                        .iter()
                        .enumerate()
                        .filter(|(_, point)| point.is_none())
                        .try_fold(0usize, |work, (root, _)| {
                            work.checked_add(domains[root].len().checked_add(1)?)
                        })
                        .is_none_or(|work| work > budget.remaining())
                });
            let remaining = assigned.iter().filter(|point| point.is_none()).count();
            let unused = component_points
                .iter()
                .filter(|point| point_uses[**point] == 0)
                .count();
            if remaining < unused {
                break None;
            }
            let mut viable_domains = Vec::new();
            let mut dead = false;
            let mut progress = false;
            let mut next_pending = HashSet::new();
            let mut scan_truncated = false;
            let mut scan_deferred = false;
            let mut supported_unused = HashSet::new();
            let mut unused_point_roots = HashMap::<usize, Vec<usize>>::new();
            for root in scanned_roots {
                if assigned[root].is_some() {
                    continue;
                }
                let work_budget = budget.map(|budget| budget.charging_slice(budget.remaining()));
                let Some(scan_work) = domains[root].len().checked_add(1) else {
                    scan_deferred = true;
                    continue;
                };
                if work_budget
                    .as_ref()
                    .is_some_and(|budget| !budget.charge_by(scan_work))
                {
                    scan_deferred = true;
                    continue;
                }
                let values = viable_values(root, assigned, base_degrees, work_budget.as_ref())?;
                if work_budget.as_ref().is_some_and(WorkBudget::exhausted) {
                    scan_deferred = true;
                    continue;
                }
                if values.is_empty() {
                    dead = true;
                    break;
                }
                for &point in values.iter().filter(|point| point_uses[**point] == 0) {
                    supported_unused.insert(point);
                }
                for &point in values.iter().filter(|point| point_uses[**point] == 0) {
                    unused_point_roots.entry(point).or_default().push(root);
                }
                if let [point] = values.as_slice() {
                    let Some(undo) = assign(CoordinateAssignment {
                        root,
                        point: *point,
                        assigned,
                        edges,
                        root_edges,
                        incidence,
                        degrees: base_degrees,
                        budget,
                    })?
                    else {
                        *exhausted = true;
                        break;
                    };
                    point_uses[*point] += 1;
                    propagated.push((root, *point, undo));
                    progress = true;
                    if incidence.is_some() || bounded_scan {
                        next_pending.extend(affected_roots(root, root_edges, edges, incidence));
                        if bounded_scan {
                            break;
                        }
                    }
                } else {
                    viable_domains.push((root, values));
                    if bounded_scan {
                        scan_truncated = true;
                        break;
                    }
                }
            }
            if *exhausted {
                break None;
            }
            if dead {
                break None;
            }
            if progress {
                if !next_pending.is_empty() {
                    pending_roots = Some(next_pending);
                }
                continue;
            }
            if scan_truncated || scan_deferred {
                let best = viable_domains
                    .into_iter()
                    .min_by_key(|(_, values)| values.len());
                if let Some((root, values)) = best {
                    break Some(CoordinateBranch::Search { root, values });
                }
                if partial_scan {
                    pending_roots = None;
                    continue;
                }
                if let Some(budget) = budget {
                    budget.exhaust();
                }
                *exhausted = true;
                break None;
            }
            if partial_scan {
                pending_roots = None;
                continue;
            }
            if component_points
                .iter()
                .any(|point| point_uses[*point] == 0 && !supported_unused.contains(point))
            {
                break None;
            }
            let mut point_supports = Vec::new();
            for support in unused_point_roots {
                point_supports.push(support);
            }
            point_supports.sort_unstable_by_key(|left| left.0);
            let mut uniquely_required = Vec::new();
            for (point, roots) in &point_supports {
                if let Ok(&[root]) = <&[usize; 1]>::try_from(roots.as_slice()) {
                    uniquely_required.push((*point, root));
                }
            }
            if let Some(&(point, root)) = uniquely_required.first() {
                if uniquely_required
                    .iter()
                    .any(|&(other_point, other_root)| other_root == root && other_point != point)
                {
                    break None;
                }
                let Some(undo) = assign(CoordinateAssignment {
                    root,
                    point,
                    assigned,
                    edges,
                    root_edges,
                    incidence,
                    degrees: base_degrees,
                    budget,
                })?
                else {
                    *exhausted = true;
                    break None;
                };
                point_uses[point] += 1;
                propagated.push((root, point, undo));
                pending_roots = Some(affected_roots(root, root_edges, edges, incidence));
                continue;
            }
            let matching_budget = budget.map(|budget| budget.charging_slice(budget.remaining()));
            let mut support_domains = Vec::new();
            for (_, roots) in &point_supports {
                support_domains.push(roots.as_slice());
            }
            let coverage_matching = distinct_domain_matching_with_budget(
                ctx,
                support_domains.iter().copied(),
                assigned.len(),
                matching_budget.as_ref(),
                None,
            )?;
            let mut matching_forced = None;
            let mut unsupported_matches = HashSet::new();
            if let Some(matching) = &coverage_matching {
                if !point_supports.is_empty() {
                    let total_edges: usize =
                        point_supports.iter().map(|(_, roots)| roots.len()).sum();
                    let filter_work = point_supports
                        .len()
                        .checked_add(assigned.len())
                        .and_then(|sum| sum.checked_add(total_edges));
                    let budget_ok = filter_work.is_some_and(|work| {
                        matching_budget
                            .as_ref()
                            .is_none_or(|budget| budget.charge_by(work_units(work)))
                    });
                    if budget_ok {
                        // Exact Régin (1994) O(V + E) AllDifferent filtering on the
                        // contracted residual graph of `matching`.
                        let mut right_match = vec![None::<usize>; assigned.len()];
                        for (support, &root) in matching.iter().enumerate() {
                            right_match[root] = Some(support);
                        }
                        let mut adj = vec![Vec::<usize>::new(); point_supports.len()];
                        let mut rev_adj = vec![Vec::<usize>::new(); point_supports.len()];
                        let mut reaches_free = vec![false; point_supports.len()];
                        let mut bfs_queue = Vec::<usize>::new();
                        for (support, (_, roots)) in point_supports.iter().enumerate() {
                            let matched_root = matching[support];
                            for &root in roots {
                                if root == matched_root {
                                    continue;
                                }
                                if let Some(other) = right_match[root] {
                                    adj[support].push(other);
                                    rev_adj[other].push(support);
                                } else if !reaches_free[support] {
                                    reaches_free[support] = true;
                                    bfs_queue.push(support);
                                }
                            }
                        }
                        let mut bfs_head = 0usize;
                        while bfs_head < bfs_queue.len() {
                            let node = bfs_queue[bfs_head];
                            bfs_head += 1;
                            for &prev in &rev_adj[node] {
                                if !reaches_free[prev] {
                                    reaches_free[prev] = true;
                                    bfs_queue.push(prev);
                                }
                            }
                        }
                        // Iterative Tarjan SCC on `adj`.
                        let mut index_counter = 0usize;
                        let mut indices = vec![None::<usize>; point_supports.len()];
                        let mut lowlink = vec![0usize; point_supports.len()];
                        let mut on_stack = vec![false; point_supports.len()];
                        let mut tarjan_stack = Vec::<usize>::new();
                        let mut scc_id = vec![0usize; point_supports.len()];
                        let mut scc_sizes = Vec::<usize>::new();
                        let mut dfs_stack = Vec::<(usize, usize)>::new();
                        for start in 0..point_supports.len() {
                            if indices[start].is_some() {
                                continue;
                            }
                            indices[start] = Some(index_counter);
                            lowlink[start] = index_counter;
                            index_counter += 1;
                            on_stack[start] = true;
                            tarjan_stack.push(start);
                            dfs_stack.push((start, 0));
                            while let Some((node, edge_idx)) = dfs_stack.last_mut() {
                                let node = *node;
                                if *edge_idx < adj[node].len() {
                                    let next = adj[node][*edge_idx];
                                    *edge_idx += 1;
                                    if indices[next].is_none() {
                                        indices[next] = Some(index_counter);
                                        lowlink[next] = index_counter;
                                        index_counter += 1;
                                        on_stack[next] = true;
                                        tarjan_stack.push(next);
                                        dfs_stack.push((next, 0));
                                    } else if on_stack[next] {
                                        if let Some(next_index) = indices[next] {
                                            if next_index < lowlink[node] {
                                                lowlink[node] = next_index;
                                            }
                                        }
                                    }
                                } else {
                                    dfs_stack.pop();
                                    if let Some(&(parent, _)) = dfs_stack.last() {
                                        if lowlink[node] < lowlink[parent] {
                                            lowlink[parent] = lowlink[node];
                                        }
                                    }
                                    if indices[node] == Some(lowlink[node]) {
                                        let comp = scc_sizes.len();
                                        let mut size = 0usize;
                                        while let Some(member) = tarjan_stack.pop() {
                                            on_stack[member] = false;
                                            scc_id[member] = comp;
                                            size += 1;
                                            if member == node {
                                                break;
                                            }
                                        }
                                        scc_sizes.push(size);
                                    }
                                }
                            }
                        }
                        for (support, &root) in matching.iter().enumerate() {
                            if !reaches_free[support] && scc_sizes[scc_id[support]] == 1 {
                                matching_forced = Some((point_supports[support].0, root));
                                break;
                            }
                        }
                        if matching_forced.is_none() {
                            for (support, (_, roots)) in point_supports.iter().enumerate() {
                                let matched_root = matching[support];
                                for &root in roots {
                                    if root == matched_root {
                                        continue;
                                    }
                                    if let Some(other) = right_match[root] {
                                        if scc_id[support] != scc_id[other] && !reaches_free[other]
                                        {
                                            unsupported_matches
                                                .insert((root, point_supports[support].0));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if matching_budget
                .as_ref()
                .is_none_or(|budget| !budget.exhausted())
            {
                if budget.is_some_and(WorkBudget::exhausted) {
                    *exhausted = true;
                    break None;
                }
                if coverage_matching.is_none() {
                    break None;
                }
                if let Some((point, root)) = matching_forced {
                    let Some(undo) = assign(CoordinateAssignment {
                        root,
                        point,
                        assigned,
                        edges,
                        root_edges,
                        incidence,
                        degrees: base_degrees,
                        budget,
                    })?
                    else {
                        *exhausted = true;
                        break None;
                    };
                    point_uses[point] += 1;
                    propagated.push((root, point, undo));
                    pending_roots = Some(affected_roots(root, root_edges, edges, incidence));
                    continue;
                }
                for (root, values) in &mut viable_domains {
                    values.retain(|point| !unsupported_matches.contains(&(*root, *point)));
                    if values.is_empty() {
                        break;
                    }
                }
                if viable_domains.iter().any(|(_, values)| values.is_empty()) {
                    break None;
                }
                if let Some(&(root, ref values)) =
                    viable_domains.iter().find(|(_, values)| values.len() == 1)
                {
                    let point = values[0];
                    let Some(undo) = assign(CoordinateAssignment {
                        root,
                        point,
                        assigned,
                        edges,
                        root_edges,
                        incidence,
                        degrees: base_degrees,
                        budget,
                    })?
                    else {
                        *exhausted = true;
                        break None;
                    };
                    point_uses[point] += 1;
                    propagated.push((root, point, undo));
                    pending_roots = Some(affected_roots(root, root_edges, edges, incidence));
                    continue;
                }
            }
            let best = viable_domains
                .into_iter()
                .min_by_key(|(_, values)| values.len());
            if let Some((root, values)) = best {
                break Some(CoordinateBranch::Search { root, values });
            }
            if assigned.iter().any(Option::is_none) {
                break None;
            }
            let mut complete = Vec::new();
            for &point in assigned.iter().flatten() {
                complete.push(point);
            }
            break Some(CoordinateBranch::Complete(complete));
        };
        let Some(branch) = branch else {
            rollback(assigned, point_uses, propagated, base_degrees);
            return Ok(());
        };
        let (root, values) = match branch {
            CoordinateBranch::Complete(solution) => {
                let incidence_closed = (|| -> Result<bool, CodecError> {
                    let Some(incidence) = incidence else {
                        return Ok(true);
                    };
                    if budget.is_some_and(|budget| !budget.charge_by(edges.len())) {
                        return Ok(false);
                    }
                    let mut degrees = HashMap::<(usize, usize), usize>::new();
                    for (edge, [left, right]) in edges.iter().copied().enumerate() {
                        let [left, right] = [solution[left], solution[right]];
                        let faces = incidence.edge_faces[edge];
                        for (rank, face) in faces.into_iter().enumerate() {
                            if rank > 0 && face == faces[0] {
                                continue;
                            }
                            for point in [left, right] {
                                let degree = degrees.entry((face, point)).or_default();
                                let Some(next_degree) = degree.checked_add(1) else {
                                    return Ok(false);
                                };
                                *degree = next_degree;
                            }
                        }
                    }
                    Ok(degrees
                        .into_iter()
                        .all(|((face, _), degree)| !incidence.closed_faces[face] || degree == 2))
                })()?;
                let boundaries_close =
                    incidence.map_or(Ok(true), |incidence| -> Result<bool, CodecError> {
                        let closed_face_count = incidence
                            .closed_faces
                            .iter()
                            .filter(|closed| **closed)
                            .count();
                        let Some(work) = edge_ids.len().checked_add(closed_face_count) else {
                            return Ok(false);
                        };
                        if budget.is_some_and(|budget| !budget.charge_by(work)) {
                            return Ok(false);
                        }
                        let mut selected = vec![None; edge_candidates.len()];
                        for (local_edge, &edge) in edge_ids.iter().enumerate() {
                            let [left, right] = edges[local_edge].map(|root| solution[root]);
                            selected[edge] = Some([left, right]);
                        }
                        for (face, _) in incidence
                            .closed_faces
                            .iter()
                            .enumerate()
                            .filter(|(_, closed)| **closed)
                        {
                            let viable = match &incidence.boundary_domains[face] {
                                MeshFaceBoundaryDomain::Ordered(assignments) => {
                                    assignments.iter().any(|assignment| {
                                        complete_ordered_assignment_viable(
                                            assignment, &selected, budget,
                                        )
                                    })
                                }
                                domain => compact_boundary_domain_viable(domain, &selected, None)?,
                            };
                            if !viable {
                                return Ok(false);
                            }
                        }
                        Ok(true)
                    })?;
                if budget.is_some_and(WorkBudget::exhausted) {
                    *exhausted = true;
                }
                if !*exhausted
                    && incidence_closed
                    && boundaries_close
                    && component_points.iter().all(|point| point_uses[*point] > 0)
                {
                    solutions.push(solution);
                }
                rollback(assigned, point_uses, propagated, base_degrees);
                return Ok(());
            }
            CoordinateBranch::Search { root, values } => (root, values),
        };
        if *states >= state_limit {
            if let Some(budget) = budget {
                budget.exhaust();
            }
            *exhausted = true;
            rollback(assigned, point_uses, propagated, base_degrees);
            return Ok(());
        }
        *states += 1;
        for point in values {
            let Some(undo) = assign(CoordinateAssignment {
                root,
                point,
                assigned,
                edges,
                root_edges,
                incidence,
                degrees: base_degrees,
                budget,
            })?
            else {
                *exhausted = true;
                break;
            };
            point_uses[point] += 1;
            walk(
                ctx,
                CoordinateClosureSearch {
                    domains,
                    edges,
                    edge_ids,
                    local_edge_by_id,
                    root_edges,
                    edge_candidates,
                    incidence,
                    component_points,
                    assigned,
                    point_uses,
                    solutions,
                    states,
                    state_limit,
                    exhausted,
                    base_degrees,
                    budget,
                    depth: depth + 1,
                },
            )?;
            point_uses[point] -= 1;
            unassign(root, assigned, base_degrees, undo);
            if solutions.len() > 1 || *exhausted {
                break;
            }
        }
        rollback(assigned, point_uses, propagated, base_degrees);
        Ok(())
    }

    let CloseCoordinateRootsWithIncidenceInputs {
        quotient,
        point_count,
        edge_candidates,
        incidence,
        budget,
        component_search_budget,
        ambiguous,
        exhausted,
    } = inputs;

    let mut roots = Vec::new();
    for node in 0..quotient.union.len() {
        if quotient.union.find(node)? == node {
            roots.push(node);
        }
    }
    if roots.len() < point_count {
        return Ok(None);
    }
    if roots.len() == point_count && incidence.is_none() {
        return Ok(
            match quotient.point_assignments_with_budget(
                ctx,
                point_count,
                edge_candidates,
                2,
                budget,
            )? {
                PointAssignmentOutcome::Complete(mut assignments) => match assignments.len() {
                    1 => Some(assignments.remove(0)),
                    length if length > 1 => {
                        ambiguous.set(true);
                        None
                    }
                    _ => None,
                },
                PointAssignmentOutcome::Exhausted => None,
            },
        );
    }
    let mut root_indices = HashMap::new();
    for (index, root) in roots.iter().copied().enumerate() {
        root_indices.insert(root, index);
    }
    let mut edges = Vec::new();
    for edge in 0..edge_candidates.len() {
        let Some(&left) = root_indices.get(&quotient.union.find(edge * 2)?) else {
            return Ok(None);
        };
        let Some(&right) = root_indices.get(&quotient.union.find(edge * 2 + 1)?) else {
            return Ok(None);
        };
        edges.push([left, right]);
    }
    let mut domains = Vec::new();
    for root in roots.iter().copied() {
        let mut domain = Vec::new();
        for point in quotient.domains[root]
            .iter()
            .copied()
            .filter(|point| *point < point_count)
        {
            domain.push(point);
        }
        domain.sort_unstable_by(Ord::cmp);
        domains.push(domain);
    }
    if domains.iter().any(Vec::is_empty) {
        return Ok(None);
    }
    let mut covered_points = HashSet::new();
    for point in domains.iter().flatten().copied() {
        covered_points.insert(point);
    }
    if covered_points.len() != point_count {
        return Ok(None);
    }
    // Prune domains globally before component decomposition whenever at least
    // one root is non-singleton so unrelated roots do not get merged via
    // unpruned domains or points already covered by singletons.
    let global_prepruned = !edges.is_empty() && domains.iter().any(|domain| domain.len() > 1);
    if global_prepruned {
        let all_edge_ids: Vec<usize> = (0..edges.len()).collect();
        let mut global_root_edges = vec![Vec::new(); roots.len()];
        for (edge, [left, right]) in edges.iter().copied().enumerate() {
            global_root_edges[left].push(edge);
            if right != left {
                global_root_edges[right].push(edge);
            }
        }
        if !enforce_sparse_endpoint_membership(
            &mut domains,
            &edges,
            &all_edge_ids,
            edge_candidates,
            budget,
        ) {
            if budget.is_some_and(WorkBudget::exhausted) {
                exhausted.set(true);
            }
            return Ok(None);
        }
        let global_arc_budget = budget.map(|budget| budget.charging_slice(budget.remaining()));
        if !enforce_edge_arc_consistency(
            &mut domains,
            &edges,
            &all_edge_ids,
            &global_root_edges,
            edge_candidates,
            global_arc_budget.as_ref(),
        ) {
            if global_arc_budget
                .as_ref()
                .is_some_and(WorkBudget::exhausted)
            {
                if let Some(budget) = budget {
                    budget.exhaust();
                }
                exhausted.set(true);
            }
            return Ok(None);
        }
        if budget.is_some_and(WorkBudget::exhausted) {
            exhausted.set(true);
            return Ok(None);
        }
    }
    covered_points.clear();
    let mut singleton_covered_points = HashSet::new();
    for domain in &domains {
        if global_prepruned && incidence.is_none() {
            if let &[point] = domain.as_slice() {
                singleton_covered_points.insert(point);
            }
        }
        for &point in domain {
            covered_points.insert(point);
        }
    }
    if covered_points.len() != point_count {
        return Ok(None);
    }
    let mut dependency = UnionFind::new(roots.len());
    for [left, right] in &edges {
        dependency.union(*left, *right)?;
    }
    let mut root_by_point = HashMap::new();
    for (root, domain) in domains.iter().enumerate() {
        for point in domain {
            if singleton_covered_points.contains(point) {
                continue;
            }
            if let Some(previous) = root_by_point.insert(*point, root) {
                dependency.union(previous, root)?;
            }
        }
    }
    if global_prepruned {
        if let Some((_, boundary_domains)) = incidence {
            for domain in boundary_domains {
                let MeshFaceBoundaryDomain::UnorderedFullCycle(cycle_edges) = domain else {
                    continue;
                };
                if cycle_edges.len() < 2 {
                    continue;
                }
                let mut cycle_point_owner = HashMap::<usize, usize>::new();
                for &edge in cycle_edges {
                    let Some(&[left, right]) = edges.get(edge) else {
                        continue;
                    };
                    for root in [left, right] {
                        for &point in &domains[root] {
                            if let Some(previous) = cycle_point_owner.insert(point, root) {
                                dependency.union(previous, root)?;
                            }
                        }
                    }
                }
                let mut first_component = None;
                for &edge in cycle_edges {
                    let Some(&[left, _]) = edges.get(edge) else {
                        continue;
                    };
                    let component = dependency.find(left)?;
                    if let Some(first) = first_component {
                        if component != first {
                            return Ok(None);
                        }
                    } else {
                        first_component = Some(component);
                    }
                }
            }
        }
    }
    let mut components = HashMap::<usize, Vec<usize>>::new();
    for root in 0..roots.len() {
        let component = dependency.find(root)?;
        components.entry(component).or_default().push(root);
    }
    let mut ordered_components = Vec::new();
    for component in components.into_values() {
        ordered_components.push(component);
    }
    let mut components = ordered_components;
    components.sort_by(|left, right| left[0].cmp(&right[0]));
    let incidence = if let Some((edge_faces, boundary_domains)) = incidence {
        if budget.is_some_and(|budget| !budget.charge_by(edge_faces.len())) {
            exhausted.set(true);
            return Ok(None);
        }
        let mut counts = vec![0usize; boundary_domains.len()];
        for faces in edge_faces {
            for (rank, face) in faces.iter().copied().enumerate() {
                if rank == 0 || face != faces[0] {
                    counts[face] += 1;
                }
            }
        }
        Some((edge_faces, boundary_domains, counts))
    } else {
        None
    };
    let mut assignment = vec![None; roots.len()];
    let shared_budget = budget;
    for component in components {
        let Some(support_count) = component
            .iter()
            .map(|root| domains[*root].len())
            .try_fold(0usize, usize::checked_add)
        else {
            return Ok(None);
        };
        let mut component_set = HashSet::new();
        let mut local_index = HashMap::new();
        for (local, &global) in component.iter().enumerate() {
            component_set.insert(global);
            local_index.insert(global, local);
        }
        let mut edge_ids = Vec::new();
        for (edge, [left, _]) in edges.iter().enumerate() {
            if component_set.contains(left) {
                edge_ids.push(edge);
            }
        }
        let mut component_points = HashSet::new();
        for &point in component.iter().flat_map(|root| domains[*root].iter()) {
            if !singleton_covered_points.contains(&point) {
                component_points.insert(point);
            }
        }
        let Some(explicit_pair_supports) = edge_ids
            .iter()
            .map(|edge| edge_candidates[*edge].len())
            .try_fold(0usize, usize::checked_add)
        else {
            return Ok(None);
        };
        let Some(traversal_bound) = component
            .len()
            .checked_add(component_points.len())
            .and_then(|size| size.isqrt().checked_add(9))
        else {
            return Ok(None);
        };
        // A component may require one branch state for every explicit
        // root-point support before propagation distinguishes a solution.
        let state_limit = MAX_COORDINATE_CLOSURE_STATES.max(support_count);
        let component_limit = component_search_budget.map(|base| {
            // Reserve the same graph-traversal allowance used by coordinate
            // preparation plus face-incidence scans for every permitted
            // branch state.
            let incidence_work = if incidence.is_some() {
                support_count.checked_mul(edge_ids.len())?
            } else {
                0
            };
            support_count
                .checked_add(explicit_pair_supports)?
                .checked_mul(traversal_bound)?
                .checked_add(incidence_work)?
                .checked_mul(state_limit)?
                .checked_add(base)
        });
        let component_budget = match component_limit {
            Some(Some(limit)) => Some(shared_budget.map_or_else(
                || WorkBudget::new(limit),
                |shared| shared.charging_slice(limit),
            )),
            Some(None) => return Ok(None),
            None => None,
        };
        let budget = component_budget.as_ref().or(shared_budget);
        let mut local_edges = Vec::new();
        let mut local_edge_by_id = HashMap::new();
        for (local, &edge) in edge_ids.iter().enumerate() {
            let [left, right] = edges[edge];
            let (Some(&left), Some(&right)) = (local_index.get(&left), local_index.get(&right))
            else {
                return Ok(None);
            };
            local_edges.push([left, right]);
            local_edge_by_id.insert(edge, local);
        }
        let local_incidence = match incidence.as_ref() {
            Some((edge_faces, boundary_domains, counts)) => {
                if budget.is_some_and(|budget| !budget.charge_by(work_units(edge_ids.len()))) {
                    exhausted.set(true);
                    return Ok(None);
                }
                let mut local_edge_faces = Vec::new();
                for &edge in &edge_ids {
                    local_edge_faces.push(edge_faces[edge]);
                }
                let mut face_edges = vec![Vec::new(); boundary_domains.len()];
                for (edge, faces) in local_edge_faces.iter().copied().enumerate() {
                    for (rank, face) in faces.into_iter().enumerate() {
                        if rank == 0 || face != faces[0] {
                            face_edges[face].push(edge);
                        }
                    }
                }
                let mut closed_faces = Vec::new();
                for (local, total) in face_edges.iter().zip(counts.iter()) {
                    closed_faces.push(local.len() == *total);
                }
                Some(LocalIncidence {
                    edge_faces: local_edge_faces,
                    face_edges,
                    closed_faces,
                    boundary_domains,
                })
            }
            None => None,
        };
        let mut local_domains = Vec::new();
        for &root in &component {
            let domain = domains[root].clone();
            local_domains.push(domain);
        }
        let mut root_edges = vec![Vec::new(); component.len()];
        for (edge, [left, right]) in local_edges.iter().copied().enumerate() {
            root_edges[left].push(edge);
            if right != left {
                root_edges[right].push(edge);
            }
        }
        if !global_prepruned {
            if !enforce_sparse_endpoint_membership(
                &mut local_domains,
                &local_edges,
                &edge_ids,
                edge_candidates,
                budget,
            ) {
                if budget.is_some_and(WorkBudget::exhausted) {
                    if let Some(shared_budget) = shared_budget {
                        shared_budget.exhaust();
                    }
                    exhausted.set(true);
                }
                return Ok(None);
            }
            let mut arc_domains = Vec::new();
            for domain in &local_domains {
                arc_domains.push(domain.clone());
            }
            let arc_budget = budget.map(|budget| budget.charging_slice(budget.remaining()));
            let arc_consistent = enforce_edge_arc_consistency(
                &mut arc_domains,
                &local_edges,
                &edge_ids,
                &root_edges,
                edge_candidates,
                arc_budget.as_ref(),
            );
            if arc_consistent {
                if budget.is_some_and(WorkBudget::exhausted) {
                    if let Some(shared_budget) = shared_budget {
                        shared_budget.exhaust();
                    }
                    exhausted.set(true);
                    return Ok(None);
                }
                local_domains = arc_domains;
            } else {
                if arc_budget.as_ref().is_some_and(WorkBudget::exhausted) {
                    if let Some(shared_budget) = shared_budget {
                        shared_budget.exhaust();
                    }
                    exhausted.set(true);
                }
                return Ok(None);
            }
        }
        let mut solutions = Vec::new();
        let mut states = 0;
        let mut exhausted = false;
        let mut base_degrees = HashMap::new();
        let mut local_assignment = vec![None; component.len()];
        let mut point_degrees =
            ctx.alloc_filled(point_count, 0, "catia coordinate point degrees")?;
        walk(
            ctx,
            CoordinateClosureSearch {
                domains: &local_domains,
                edges: &local_edges,
                edge_ids: &edge_ids,
                local_edge_by_id: &local_edge_by_id,
                root_edges: &root_edges,
                edge_candidates,
                incidence: local_incidence.as_ref(),
                component_points: &component_points,
                assigned: &mut local_assignment,
                point_uses: &mut point_degrees,
                solutions: &mut solutions,
                states: &mut states,
                state_limit,
                exhausted: &mut exhausted,
                base_degrees: &mut base_degrees,
                budget,
                depth: 0,
            },
        )?;
        if exhausted {
            if component_budget.as_ref().is_some_and(WorkBudget::exhausted) {
                if let Some(shared_budget) = shared_budget {
                    shared_budget.exhaust();
                }
            }
            return Ok(None);
        }
        let [local_assignment] = solutions.as_slice() else {
            if solutions.len() > 1 {
                ambiguous.set(true);
            }
            return Ok(None);
        };
        for (&root, &point) in component.iter().zip(local_assignment) {
            assignment[root] = Some(point);
        }
    }
    let mut completed_assignment = Vec::new();
    for point in assignment {
        let Some(point) = point else {
            return Ok(None);
        };
        completed_assignment.push(point);
    }
    let assignment = completed_assignment;
    for (&root, &point) in roots.iter().zip(&assignment) {
        let mut fixed_domain = HashSet::new();
        fixed_domain.insert(point);
        quotient.domains[root] = Arc::new(fixed_domain);
    }
    let mut root_by_point = HashMap::new();
    for (&root, &point) in roots.iter().zip(&assignment) {
        if let Some(previous) = root_by_point.insert(point, root) {
            let Some(merged) = quotient.merge(previous, root)? else {
                return Ok(None);
            };
            root_by_point.insert(point, merged);
        }
    }
    if !quotient.edge_domains_viable(edge_candidates)? {
        return Ok(None);
    }
    quotient.point_assignment(ctx, point_count, edge_candidates, None)
}

#[cfg(test)]
mod tests {
    use super::{
        partial_compact_assignment_viable, MeshFaceBoundaryDomain,
        PartialCompactAssignmentViableInputs,
    };
    use crate::solve::missing_edge::{
        MeshBoundaryEdgeCandidate, MeshDeferredBoundaryCycle, MeshDeferredFaceBoundary,
    };
    use std::collections::HashMap;

    #[test]
    fn cycle_matching_follows_an_augmenting_path_through_every_component() {
        let components = 2_000;
        let mut compatible = vec![vec![false; components + 1]; components + 1];
        for (component, row) in compatible.iter_mut().enumerate().take(components) {
            row[component] = true;
            row[component + 1] = true;
        }
        compatible[components][0] = true;
        let mut matched = vec![None; components + 1];
        for component in 0..=components {
            let mut seen = vec![false; components + 1];
            assert!(super::augment_cycle_matching(
                component,
                &compatible,
                &mut seen,
                &mut matched
            ));
        }
        assert_eq!(matched[0], Some(components));
        assert!((1..=components).all(|cycle| matched[cycle] == Some(cycle - 1)));

        let mut seen = vec![false; 2];
        let mut matched = vec![Some(0), None];
        assert!(!super::augment_cycle_matching(
            1,
            &[vec![true, false], vec![true, false]],
            &mut seen,
            &mut matched
        ));
        assert_eq!(matched, [Some(0), None]);
    }

    #[test]
    fn deferred_coordinate_boundary_admits_a_consistent_partial_assignment() {
        let domain = MeshFaceBoundaryDomain::DeferredValidation(MeshDeferredFaceBoundary {
            cycles: vec![MeshDeferredBoundaryCycle {
                length: 2,
                exact_uses: vec![(
                    MeshBoundaryEdgeCandidate {
                        edge: 0,
                        start: 0,
                        end: 1,
                        reversed: Some(false),
                    },
                    1,
                )],
            }],
            missing_edges: vec![1],
        });
        let edge_by_id = HashMap::from([(0, 0), (1, 1)]);
        let edges = [[0, 1], [2, 3]];
        let assigned = [None, Some(1), Some(1), Some(0)];
        let viable = crate::test_support::with_service_context(|ctx| {
            partial_compact_assignment_viable(
                ctx,
                PartialCompactAssignmentViableInputs {
                    domain: &domain,
                    local_edge_by_id: &edge_by_id,
                    edges: &edges,
                    global_edge_count: 2,
                    assigned: &assigned,
                    candidate: (0, 0),
                    budget: None,
                },
            )
        })
        .expect("check partial compact assignment viable");
        assert!(viable);
    }

    #[test]
    fn deferred_coordinate_boundary_admits_a_closed_three_edge_cycle() {
        let domain = MeshFaceBoundaryDomain::DeferredValidation(MeshDeferredFaceBoundary {
            cycles: vec![MeshDeferredBoundaryCycle {
                length: 3,
                exact_uses: Vec::new(),
            }],
            missing_edges: vec![0, 1, 2],
        });
        let edge_by_id = HashMap::from([(0, 0), (1, 1), (2, 2)]);
        let edges = [[0, 1], [2, 3], [4, 5]];
        let assigned = [Some(0), Some(1), Some(1), Some(2), Some(2), Some(0)];
        let viable = crate::test_support::with_service_context(|ctx| {
            partial_compact_assignment_viable(
                ctx,
                PartialCompactAssignmentViableInputs {
                    domain: &domain,
                    local_edge_by_id: &edge_by_id,
                    edges: &edges,
                    global_edge_count: 3,
                    assigned: &assigned,
                    candidate: (0, 0),
                    budget: None,
                },
            )
        })
        .expect("check partial compact assignment viable");
        assert!(viable);
    }

    #[test]
    fn deferred_coordinate_boundary_admits_a_cycle_with_a_missing_edge() {
        use cadmpeg_core::decode::DecodeArena;
        use cadmpeg_core::decode::DecodeContext;
        use cadmpeg_core::decode::DecodePolicy;
        let domain = MeshFaceBoundaryDomain::DeferredValidation(MeshDeferredFaceBoundary {
            cycles: vec![MeshDeferredBoundaryCycle {
                length: 2,
                exact_uses: vec![(
                    MeshBoundaryEdgeCandidate {
                        edge: 0,
                        start: 0,
                        end: 1,
                        reversed: Some(false),
                    },
                    1,
                )],
            }],
            missing_edges: vec![1],
        });
        let edge_by_id = HashMap::from([(0, 0), (1, 1)]);
        let edges = [[0, 1], [2, 3]];
        let assigned = [None, Some(1), Some(1), Some(0)];
        let arena = DecodeArena::new();
        let service = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &service)
            .expect("build the decode context");
        assert!(partial_compact_assignment_viable(
            &ctx,
            PartialCompactAssignmentViableInputs {
                domain: &domain,
                local_edge_by_id: &edge_by_id,
                edges: &edges,
                global_edge_count: 2,
                assigned: &assigned,
                candidate: (0, 0),
                budget: None
            }
        )
        .expect("check partial compact assignment viable"));
    }

    #[test]
    fn coordinate_closure_decomposes_independent_components_after_global_arc_consistency() {
        use super::{
            close_coordinate_roots_with_incidence, CloseCoordinateRootsWithIncidenceInputs,
        };
        use crate::solve::mesh_quotient::quotient::MeshQuotient;
        use cadmpeg_core::decode::WorkBudget;
        use std::cell::Cell;
        use std::collections::HashSet;
        use std::sync::Arc;

        // 40 independent 2-root edges sharing a broad unpruned initial domain,
        // plus one forced singleton point that also appears in every initial domain.
        // Global sparse-membership + arc consistency decomposes the graph into
        // small independent components and closes within a tight budget.
        let pairs = 40usize;
        let point_count = pairs * 2 + 1;
        let edge_count = pairs + 1;
        let broad: Arc<HashSet<usize>> = Arc::new((0..point_count).collect());
        let mut domains = vec![Arc::clone(&broad); edge_count * 2];
        let mut edge_candidates = Vec::new();
        for pair in 0..pairs {
            let a = pair * 2;
            let b = pair * 2 + 1;
            // Pin one endpoint of each edge via a singleton domain on the first port.
            domains[pair * 2] = Arc::new(HashSet::from([a]));
            edge_candidates.push(vec![[a, b]]);
        }
        // Final edge pins the last point on both endpoints.
        domains[pairs * 2] = Arc::new(HashSet::from([pairs * 2]));
        domains[pairs * 2 + 1] = Arc::new(HashSet::from([pairs * 2]));
        edge_candidates.push(vec![[pairs * 2, pairs * 2]]);
        let mut quotient = MeshQuotient::new(domains);

        let budget = WorkBudget::new(20_000);
        let ambiguous = Cell::new(false);
        let exhausted = Cell::new(false);
        let assignment = crate::test_support::with_service_context(|ctx| {
            close_coordinate_roots_with_incidence(
                ctx,
                CloseCoordinateRootsWithIncidenceInputs {
                    quotient: &mut quotient,
                    point_count,
                    edge_candidates: &edge_candidates,
                    incidence: None,
                    budget: Some(&budget),
                    component_search_budget: Some(5_000),
                    ambiguous: &ambiguous,
                    exhausted: &exhausted,
                },
            )
        })
        .expect("coordinate closure succeeds")
        .expect("unique coordinate assignment");
        assert!(!ambiguous.get());
        assert!(!exhausted.get());
        assert_eq!(assignment.len(), point_count);
        assert!(budget.consumed() < 10_000);
    }

    #[test]
    fn coordinate_closure_merges_single_point_roots_when_ordered_incidence_is_present() {
        use super::{
            close_coordinate_roots_with_incidence, CloseCoordinateRootsWithIncidenceInputs,
        };
        use crate::solve::mesh_quotient::quotient::MeshQuotient;
        use crate::solve::missing_edge::MeshFaceBoundaryAssignment;
        use std::cell::Cell;
        use std::collections::HashSet;
        use std::sync::Arc;

        // One Ordered triangle face (0, 1, 2) with 6 ports:
        // e0: port0 {0}, port1 {1} -> [[0, 1]]
        // e1: port2 {0, 1}, port3 {2, 0} -> [[1, 2], [0, 2], [1, 0]]
        // e2: port4 {2}, port5 {0} -> [[2, 0]]
        let mut quotient = MeshQuotient::new(vec![
            Arc::new(HashSet::from([0])),
            Arc::new(HashSet::from([1])),
            Arc::new(HashSet::from([0, 1])),
            Arc::new(HashSet::from([2, 0])),
            Arc::new(HashSet::from([2])),
            Arc::new(HashSet::from([0])),
        ]);
        let edge_candidates = vec![vec![[0, 1]], vec![[1, 2], [0, 2], [1, 0]], vec![[2, 0]]];
        let edge_faces = vec![[0, 0], [0, 0], [0, 0]];
        let boundary_domains = vec![MeshFaceBoundaryDomain::Ordered(vec![
            MeshFaceBoundaryAssignment {
                boundaries: vec![vec![
                    MeshBoundaryEdgeCandidate {
                        edge: 0,
                        start: 0,
                        end: 1,
                        reversed: Some(false),
                    },
                    MeshBoundaryEdgeCandidate {
                        edge: 1,
                        start: 1,
                        end: 2,
                        reversed: Some(false),
                    },
                    MeshBoundaryEdgeCandidate {
                        edge: 2,
                        start: 2,
                        end: 3,
                        reversed: Some(false),
                    },
                ]],
            },
        ])];
        let ambiguous = Cell::new(false);
        let exhausted = Cell::new(false);
        let assignment = crate::test_support::with_service_context(|ctx| {
            close_coordinate_roots_with_incidence(
                ctx,
                CloseCoordinateRootsWithIncidenceInputs {
                    quotient: &mut quotient,
                    point_count: 3,
                    edge_candidates: &edge_candidates,
                    incidence: Some((&edge_faces, &boundary_domains)),
                    budget: None,
                    component_search_budget: None,
                    ambiguous: &ambiguous,
                    exhausted: &exhausted,
                },
            )
        })
        .expect("ordered triangle closure succeeds")
        .expect("unique ordered triangle assignment");
        assert!(!ambiguous.get());
        assert!(!exhausted.get());
        let resolved: Vec<usize> = (0..6)
            .map(|port| {
                let root = quotient.union.find(port).expect("find port root");
                assignment[&root]
            })
            .collect();
        assert_eq!(resolved, vec![0, 1, 1, 2, 2, 0]);
    }
}
