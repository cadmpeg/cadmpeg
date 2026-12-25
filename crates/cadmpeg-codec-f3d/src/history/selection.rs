// SPDX-License-Identifier: Apache-2.0
//! Historical feature selection and persistent identity resolution.

use super::body_closures::stable_ref;
use super::edge_operand_history::{design_axis, historical_edge_axis};
use super::treatment_candidates::treatment_edge_candidates;
use super::{
    projection_was_finalized, EPS_HISTORY_BIND_MIRROR_SELECTION_PLANES_E9,
    EPS_HISTORY_HISTORICAL_LOOP_PLANE_E9, MIRROR_PLANE_DISTANCE, MIRROR_PLANE_NORMAL_SINE,
};
use crate::history_records::{
    fast_map::{FastMap, FastSet},
    same_axis_line,
    states::{
        effective_scope_previous_history_state_id, histories_of_scope, history_state_reaches,
        scope_state_pair,
    },
    AsmHistoricalCoedge, AsmHistoricalPlane, AsmHistoricalTopology, AsmHistory, AsmTopologyScope,
    FamilySlots,
};
use crate::records::{
    bodies::DesignBodyBinding,
    recipes::DesignComponentNamingSpace,
    topology::{
        body_recipe::AsmHistoricalEntityKind, edge_identity::DesignEdgeIdentityOperand,
        extrude_selection::DesignExtrudeSelectionMember, extrude_selection::DesignOperandRole,
    },
};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_ir::geometry::parallel;
use cadmpeg_ir::units::UnitVector3;
use std::collections::{BTreeSet, HashMap, HashSet};

pub(super) fn boundary_edges_in_changes(boundary_edges: &[i64], changes: &[i64]) -> Vec<i64> {
    boundary_edges
        .iter()
        .copied()
        .filter(|edge| changes.contains(edge))
        .collect::<Vec<_>>()
}

pub(super) fn recipe_selector_candidates(
    structure: Option<&crate::records::topology::edge_recipe::DesignEdgeRecipeStructure>,
    contexts: &[crate::records::topology::historical_context::DesignHistoricalEdgeContext],
) -> Vec<crate::records::topology::edge_recipe::DesignEdgeRecipeSelectorContext> {
    let Some(structure) = structure else {
        return Vec::new();
    };
    let mut selectors = BTreeSet::new();
    for selector in structure
        .sides
        .iter()
        .flat_map(|side| side.entries.iter().map(|entry| entry.selector))
    {
        selectors.insert(selector);
    }
    let mut selected = Vec::new();
    for selector in selectors {
        let mut clauses = Vec::new();
        for side in &structure.sides {
            let clause = if let Some(entry) =
                side.entries.iter().find(|entry| entry.selector == selector)
            {
                let [first, second] = entry.topology_triplets.each_ref().map(|triplet| {
                    contexts
                        .iter()
                        .filter(|context| {
                            context.incident_loops.iter().any(|incident| {
                                incident.boundary_edge_count == entry.boundary_edge_count.get()
                                    && triplet
                                        .incident
                                        .map(|incident| incident.ordinal)
                                        .is_some_and(|ordinal| incident.coedge_ordinal == ordinal)
                            })
                        })
                        .map(|context| context.edge_slot)
                        .collect::<Vec<_>>()
                });
                Some(
                    crate::records::topology::edge_recipe::DesignEdgeRecipeSelectorClause {
                        entry: *entry,
                        triplet_edge_slots: [first, second],
                    },
                )
            } else {
                None
            };

            clauses.push(clause);
        }
        let required = clauses
            .iter()
            .map(|entry| {
                entry
                    .as_ref()
                    .map(|entry| i64::from(entry.entry.boundary_edge_count.get()))
            })
            .collect::<Vec<_>>();
        let mut boundary_count_matching_edge_slots = Vec::new();
        for context in contexts {
            let counts = context
                .incident_loops
                .iter()
                .map(|incident| i64::from(incident.boundary_edge_count))
                .collect::<Vec<_>>();
            if incident_loop_counts_satisfy_sides(&counts, &required) {
                boundary_count_matching_edge_slots.push(context.edge_slot);
            }
        }
        let incidence_matching_edge_slots = contexts
            .iter()
            .filter(|context| {
                clauses.iter().flatten().all(|clause| {
                    let entry = &clause.entry;
                    entry.topology_triplets.iter().all(|triplet| {
                        context.incident_loops.iter().any(|incident| {
                            incident.boundary_edge_count == entry.boundary_edge_count.get()
                                && triplet
                                    .incident
                                    .map(|incident| incident.ordinal)
                                    .is_some_and(|ordinal| incident.coedge_ordinal == ordinal)
                        })
                    })
                })
            })
            .map(|context| context.edge_slot)
            .collect::<Vec<_>>();

        selected.push(
            crate::records::topology::edge_recipe::DesignEdgeRecipeSelectorContext {
                selector,
                clauses,
                incidence_matching_edge_slots,
                boundary_count_matching_edge_slots,
            },
        );
    }
    selected
}

pub(super) fn historical_edge_context(
    edge: i64,
    topology: &AsmHistoricalTopology,
) -> crate::records::topology::historical_context::DesignHistoricalEdgeContext {
    edge_context(edge, topology)
}

/// The rows an edge context reads. Each lookup returns the row a forward
/// scan of the topology finds first.
trait EdgeContextRows {
    fn incident_coedges(&self, edge: i64) -> impl Iterator<Item = &AsmHistoricalCoedge>;
    fn loop_members(&self, loop_slot: i64) -> Option<&[i64]>;
    fn coedge_edge(&self, coedge: i64) -> Option<i64>;
    fn loop_face(&self, loop_slot: i64) -> Option<i64>;
}

impl EdgeContextRows for AsmHistoricalTopology {
    fn incident_coedges(&self, edge: i64) -> impl Iterator<Item = &AsmHistoricalCoedge> {
        self.coedge_topology
            .iter()
            .filter(move |coedge| coedge.edge == edge)
    }

    fn loop_members(&self, loop_slot: i64) -> Option<&[i64]> {
        self.loop_coedges
            .iter()
            .find(|relation| relation.owner_ref == loop_slot)
            .map(|relation| relation.member_refs.as_slice())
    }

    fn coedge_edge(&self, coedge: i64) -> Option<i64> {
        self.coedge_topology
            .iter()
            .find(|candidate| candidate.coedge == coedge)
            .map(|candidate| candidate.edge)
    }

    fn loop_face(&self, loop_slot: i64) -> Option<i64> {
        self.face_loops
            .iter()
            .find(|relation| relation.member_refs.contains(&loop_slot))
            .map(|relation| relation.owner_ref)
    }
}

/// Edge contexts of one topology, indexed for passes that query many edges.
pub(super) struct EdgeContextIndex<'a> {
    incident: FastMap<i64, Vec<&'a AsmHistoricalCoedge>>,
    loops: FastMap<i64, &'a [i64]>,
    edges: FastMap<i64, i64>,
    faces: FastMap<i64, i64>,
}

impl<'a> EdgeContextIndex<'a> {
    pub(super) fn new(topology: &'a AsmHistoricalTopology) -> Self {
        let mut incident = FastMap::<_, Vec<_>>::default();
        let mut edges = FastMap::default();
        for coedge in &topology.coedge_topology {
            incident.entry(coedge.edge).or_default().push(coedge);
            edges.entry(coedge.coedge).or_insert(coedge.edge);
        }
        let mut loops = FastMap::default();
        for relation in &topology.loop_coedges {
            loops
                .entry(relation.owner_ref)
                .or_insert(relation.member_refs.as_slice());
        }
        let mut faces = FastMap::default();
        for relation in &topology.face_loops {
            for &loop_slot in &relation.member_refs {
                faces.entry(loop_slot).or_insert(relation.owner_ref);
            }
        }
        Self {
            incident,
            loops,
            edges,
            faces,
        }
    }

    pub(super) fn context(
        &self,
        edge: i64,
    ) -> crate::records::topology::historical_context::DesignHistoricalEdgeContext {
        edge_context(edge, self)
    }
}

impl EdgeContextRows for EdgeContextIndex<'_> {
    fn incident_coedges(&self, edge: i64) -> impl Iterator<Item = &AsmHistoricalCoedge> {
        self.incident.get(&edge).into_iter().flatten().copied()
    }

    fn loop_members(&self, loop_slot: i64) -> Option<&[i64]> {
        self.loops.get(&loop_slot).copied()
    }

    fn coedge_edge(&self, coedge: i64) -> Option<i64> {
        self.edges.get(&coedge).copied()
    }

    fn loop_face(&self, loop_slot: i64) -> Option<i64> {
        self.faces.get(&loop_slot).copied()
    }
}

fn edge_context(
    edge: i64,
    rows: &impl EdgeContextRows,
) -> crate::records::topology::historical_context::DesignHistoricalEdgeContext {
    let mut incident_loops = rows
        .incident_coedges(edge)
        .filter_map(|coedge| {
            let members = rows.loop_members(coedge.owner_loop)?;
            let ordinal = members
                .iter()
                .position(|candidate| *candidate == coedge.coedge)?;
            let boundary_edge_count = u32::try_from(members.len()).ok()?;
            let coedge_ordinal = u32::try_from(ordinal).ok()?;
            let previous_coedge = members.get((ordinal + members.len() - 1) % members.len())?;
            let next_coedge = members.get((ordinal + 1) % members.len())?;
            let face_slot = rows.loop_face(coedge.owner_loop)?;
            Some(
                crate::records::topology::historical_context::DesignHistoricalEdgeLoopContext {
                    coedge_slot: coedge.coedge,
                    loop_slot: coedge.owner_loop,
                    face_slot,
                    boundary_edge_count,
                    coedge_ordinal,
                    previous_edge_slot: rows.coedge_edge(*previous_coedge)?,
                    next_edge_slot: rows.coedge_edge(*next_coedge)?,
                },
            )
        })
        .collect::<Vec<_>>();
    incident_loops.sort_by_key(|left| left.coedge_slot);
    crate::records::topology::historical_context::DesignHistoricalEdgeContext {
        edge_slot: edge,
        incident_loops,
    }
}

pub(super) fn incident_loop_counts_satisfy_sides(counts: &[i64], required: &[Option<i64>]) -> bool {
    required.iter().enumerate().all(|(ordinal, value)| {
        let Some(value) = value else {
            return true;
        };
        let available = counts.iter().filter(|count| *count == value).count();
        let needed = required[..=ordinal]
            .iter()
            .filter(|candidate| *candidate == &Some(*value))
            .count();
        available >= needed
    })
}

pub(super) fn bind_face_selection(
    selection: &mut crate::design::face_resolve::FaceSelection,
    scope: &crate::records::feature::scope::DesignParameterScope,
    groups: &[crate::records::topology::construction::DesignConstructionOperandGroup],
    operands: &[crate::records::topology::face::DesignFaceOperand],
    updated_face_slots: &[i64],
) {
    let crate::design::face_resolve::FaceSelection::Native(native) = selection else {
        return;
    };
    if native == &scope.id {
        let split_target = if scope.kind()
            == crate::records::feature::scope::DesignFeatureKind::SplitFace
        {
            let Some(stream) = crate::ids::native_stream(&scope.id) else {
                return;
            };
            let scoped = groups.iter().filter(|group| {
                crate::ids::native_stream(&group.id) == Some(stream)
                    && group.scope_record_index == scope.record_index
            });
            let mut targets = scoped.filter(|group| group.role() == DesignOperandRole::ROLE_0X10);
            let Some(target) = targets.next() else {
                return;
            };
            if targets.next().is_some()
                || target.scope_reference_ordinal == 0
                || usize::try_from(target.scope_reference_ordinal)
                    .ok()
                    .and_then(|ordinal| scope.reference_members().values().nth(ordinal))
                    != Some(&target.record_index)
                || groups
                    .iter()
                    .filter(|group| {
                        crate::ids::native_stream(&group.id) == Some(stream)
                            && group.scope_record_index == scope.record_index
                            && group.record_index == target.record_index
                    })
                    .count()
                    != 1
            {
                return;
            }
            if target.members().is_empty()
                || target
                    .members()
                    .iter()
                    .enumerate()
                    .any(|(ordinal, member)| {
                        let Ok(ordinal) = u32::try_from(ordinal) else {
                            return true;
                        };
                        operands
                            .iter()
                            .filter(|operand| {
                                crate::ids::native_stream(&operand.id) == Some(stream)
                                    && operand.scope_record_index == scope.record_index
                                    && operand.scope_reference_ordinal
                                        == target.scope_reference_ordinal
                                    && operand.group_record_index() == Some(target.record_index)
                                    && operand.group_member_ordinal() == Some(ordinal)
                                    && operand.record_index() == member.value
                            })
                            .count()
                            != 1
                    })
            {
                return;
            }
            Some(target)
        } else {
            None
        };
        let selected =
            |operand: &&crate::records::topology::face::DesignFaceOperand| match scope.payload() {
                crate::records::feature::scope::DesignScopePayload::Thicken(Some(operation)) => {
                    operation.group_record_indices.is_empty()
                        || operand
                            .group_record_index()
                            .is_none_or(|index| operation.group_record_indices.contains(&index))
                }
                _ if split_target.is_some() => split_target.is_some_and(|target| {
                    operand.group_record_index() == Some(target.record_index)
                        && operand.scope_reference_ordinal == target.scope_reference_ordinal
                        && operand
                            .group_member_ordinal()
                            .and_then(|ordinal| {
                                usize::try_from(ordinal)
                                    .ok()
                                    .and_then(|ordinal| target.members().get(ordinal))
                            })
                            .is_some_and(|member| member.value == operand.record_index())
                }),
                _ => true,
            };
        if let Some(resolved) = crate::design::face_resolve::direct_face_selection(
            scope,
            operands.iter().filter(selected),
        ) {
            if !matches!(
                resolved,
                crate::design::face_resolve::FaceSelection::Native(_)
            ) {
                *selection = resolved;
            }
        }
        return;
    }
    let mut matching_groups = groups.iter().filter(|group| group.id == *native);
    let Some(group) = matching_groups.next() else {
        return;
    };
    if matching_groups.next().is_some()
        || group.scope_record_index != scope.record_index
        || crate::ids::native_stream(&group.id) != crate::ids::native_stream(&scope.id)
    {
        return;
    }
    if scope.kind() == crate::records::feature::scope::DesignFeatureKind::DeleteFace {
        if let Some(resolved) = crate::design::face_resolve::resolved_historical_face_group(
            scope,
            scope.previous_history_state_id(),
            group,
            operands,
        ) {
            *selection = resolved;
        }
        return;
    }
    if let Some(resolved) =
        crate::design::face_resolve::resolved_historical_split_face_target_group_with_updated_faces(
            scope,
            scope.previous_history_state_id(),
            group,
            operands,
            updated_face_slots,
        )
    {
        *selection = resolved;
        return;
    }
    let Some(stream) = crate::ids::native_stream(&scope.id) else {
        return;
    };
    let mut faces = Vec::new();
    for record_index in group.members().iter().map(|member| &member.value) {
        let mut matches = operands.iter().filter(|operand| {
            crate::ids::native_stream(&operand.id) == Some(stream)
                && operand.scope_record_index == scope.record_index
                && operand.record_index() == *record_index
        });
        let Some(operand) = matches.next() else {
            return;
        };
        if matches.next().is_some() {
            return;
        }
        let termination = group.extrude_face_role()
            == Some(
                crate::records::topology::extrude_selection::DesignExtrudeFaceRole::Termination,
            );
        if termination && !operand.resolved_face_slots.is_empty() {
            for slot in &operand.resolved_face_slots {
                let candidate = crate::ids::brep_face_id(*slot);
                if !faces.contains(&candidate) {
                    faces.push(candidate);
                }
            }
            continue;
        }
        let previous_candidates = &operand.preceding_candidate_faces;
        let candidate = match (
            previous_candidates.as_slice(),
            operand.changed_candidate_faces.as_slice(),
        ) {
            ([face], _) | (_, [face]) => face,
            _ if !operand.resolved_face_slots.is_empty() => {
                for slot in &operand.resolved_face_slots {
                    let resolved = crate::ids::brep_face_id(*slot);
                    if !faces.contains(&resolved) {
                        faces.push(resolved);
                    }
                }
                continue;
            }
            _ => return,
        };
        if termination {
            let referenced: HashSet<_> = operand
                .recipe_references
                .iter()
                .flat_map(|reference| {
                    reference
                        .candidate_faces
                        .iter()
                        .chain(&reference.alternate_selector_faces)
                })
                .collect();
            if !referenced.is_empty() && !referenced.contains(candidate) {
                return;
            }
        }
        if faces.contains(candidate) {
            continue;
        }
        if !operand.candidate_faces.contains(candidate) {
            return;
        }

        faces.push(candidate.clone());
    }
    if !faces.is_empty() {
        *selection = crate::design::face_resolve::FaceSelection::Resolved {
            faces,
            native: native.to_owned(),
        };
    }
}

pub(super) fn faces_in_topology<'a>(
    candidates: impl IntoIterator<Item = &'a cadmpeg_ir::ids::FaceId>,
    topology: &AsmHistoricalTopology,
) -> Vec<cadmpeg_ir::ids::FaceId> {
    let faces = FamilySlots::new(&topology.faces);
    candidates
        .into_iter()
        .filter(|face| stable_ref(face.as_str()).is_some_and(|slot| faces.contains(slot)))
        .cloned()
        .collect()
}

/// Topology families and states containing one requested stable ASM slot.
#[derive(Default)]
struct HistoricalIdentityMembership {
    kinds: FastSet<AsmHistoricalEntityKind>,
    states: Vec<i64>,
}

#[derive(Default)]
struct HistoricalRevisionMembership {
    entity_refs: FastSet<i64>,
    states: Vec<i64>,
}

/// Ambiguity-aware ASM identity data restricted to the Design identities a
/// binding pass requests.
#[derive(Default)]
pub(super) struct HistoricalIdentityIndex {
    state_positions: FastMap<i64, usize>,
    identities: FastMap<i64, HistoricalIdentityMembership>,
    revisions: FastMap<i64, HistoricalRevisionMembership>,
}

fn revision_entities(history: &AsmHistory) -> impl Iterator<Item = (i64, i64)> + '_ {
    use cadmpeg_asm::history::EntityChange;
    let compact = history
        .changes
        .iter()
        .flat_map(|state| &state.changes)
        .copied();
    let explicit = history
        .states()
        .iter()
        .flat_map(|state| &state.bulletin_boards)
        .flat_map(|board| &board.changes)
        .map(|change| super::entity_change(change.kind));
    compact.chain(explicit).filter_map(|change| match change {
        EntityChange::Insert { .. } => None,
        EntityChange::Delete { old } => Some((old, old)),
        EntityChange::Update { old, new } => Some((old, new)),
    })
}

impl HistoricalIdentityIndex {
    pub(super) fn build<'a>(
        histories: impl IntoIterator<Item = &'a AsmHistory>,
        local_ids: impl IntoIterator<Item = u64>,
    ) -> Self {
        let histories = histories.into_iter().collect::<Vec<_>>();
        let refs = local_ids
            .into_iter()
            .filter_map(|id| i64::try_from(id).ok())
            .collect();
        let queries = Self::query(&histories, &refs);
        Self::from_queries(&histories, &refs, &queries)
    }

    fn query(
        histories: &[&AsmHistory],
        record_refs: &HashSet<i64>,
    ) -> Vec<crate::history_records::chain::AsmIdentityMemberships> {
        if record_refs.is_empty() {
            return Vec::new();
        }
        let mut queried_entities = record_refs.clone();
        for state in histories.iter().flat_map(|history| history.states()) {
            if let Some(transition) = &state.transition {
                queried_entities.extend(
                    transition
                        .record_revisions
                        .iter()
                        .filter(|version| record_refs.contains(&version.record_ref))
                        .map(|version| version.entity_ref),
                );
            }
        }
        for history in histories {
            queried_entities.extend(
                revision_entities(history)
                    .filter_map(|(old, entity)| record_refs.contains(&old).then_some(entity)),
            );
        }
        Schedule::at_once(cadmpeg_core::parallelism()).map(histories.len(), |i| {
            histories[i].identity_memberships(record_refs, &queried_entities)
        })
    }

    fn from_queries(
        histories: &[&AsmHistory],
        record_refs: &HashSet<i64>,
        memberships: &[crate::history_records::chain::AsmIdentityMemberships],
    ) -> Self {
        if record_refs.is_empty()
            || histories
                .iter()
                .any(|history| history.binding_budget_exceeded)
        {
            return Self::default();
        }
        let ambiguous_states = ambiguous_history_state_ids(histories);
        let mut identities = FastMap::<i64, HistoricalIdentityMembership>::default();
        let mut revisions = FastMap::<i64, HistoricalRevisionMembership>::default();
        for (history, query) in histories.iter().zip(memberships) {
            for (index, version) in &query.revisions {
                let state = &history.states()[*index];
                if ambiguous_states.contains(&state.state_id) {
                    continue;
                }
                let membership = revisions.entry(version.record_ref).or_default();
                membership.entity_refs.insert(version.entity_ref);
                if !membership.states.contains(&state.state_id) {
                    membership.states.push(state.state_id);
                }
            }
        }
        let mut versioned_revisions = FastSet::default();
        for revision in revisions.keys() {
            versioned_revisions.insert(*revision);
        }
        let mut reconstructed_revisions = FastSet::default();
        // Finalized histories retain the entity-slot membership and the
        // bulletin-board chain after their geometry caches are compacted.
        for (history, _) in histories
            .iter()
            .zip(memberships)
            .filter(|(history, query)| {
                let states = history.states();
                !states.is_empty()
                    && states.iter().all(|state| state.transition.is_some())
                    && match history.topology_scope {
                        AsmTopologyScope::Complete => true,
                        AsmTopologyScope::Retained => query.all_states_available,
                    }
            })
        {
            for (record_ref, entity_ref) in revision_entities(history) {
                if !record_refs.contains(&record_ref) {
                    continue;
                }
                let revision = revisions.entry(record_ref).or_default();
                revision.entity_refs.insert(entity_ref);
                if !versioned_revisions.contains(&record_ref) {
                    reconstructed_revisions.insert(record_ref);
                }
            }
        }
        let mut entity_refs = FastSet::default();
        for entity_ref in record_refs.iter().copied().chain(
            revisions
                .values()
                .flat_map(|revision| revision.entity_refs.iter().copied()),
        ) {
            entity_refs.insert(entity_ref);
        }
        for (history, query) in histories.iter().zip(memberships) {
            for &(index, entity_ref, kind) in &query.entities {
                let state = &history.states()[index];
                if ambiguous_states.contains(&state.state_id) || !entity_refs.contains(&entity_ref)
                {
                    continue;
                }
                let membership = identities.entry(entity_ref).or_default();
                membership.kinds.insert(kind);
                if !membership.states.contains(&state.state_id) {
                    membership.states.push(state.state_id);
                }
            }
        }
        for record_ref in reconstructed_revisions {
            let Some(revision) = revisions.get_mut(&record_ref) else {
                continue;
            };
            revision.states = revision
                .entity_refs
                .iter()
                .filter_map(|entity_ref| identities.get(entity_ref))
                .flat_map(|membership| membership.states.iter().copied())
                .collect::<Vec<_>>();
            revision.states.sort_unstable_by(Ord::cmp);
            revision.states.dedup();
        }
        let mut state_positions = FastMap::default();
        if let [history] = histories {
            for (index, state) in history.states().iter().enumerate() {
                if !ambiguous_states.contains(&state.state_id) {
                    state_positions.insert(state.state_id, index);
                }
            }
        }
        Self {
            state_positions,
            identities,
            revisions,
        }
    }

    fn identity_kind(&self, local_id: u64) -> Option<(AsmHistoricalEntityKind, Vec<i64>)> {
        let entity_ref = i64::try_from(local_id).ok()?;
        let membership = self.identities.get(&entity_ref)?;
        let mut kinds = membership.kinds.iter();
        let kind = kinds.next().copied()?;
        if kinds.next().is_some() {
            return None;
        }
        let states = membership.states.clone();
        Some((kind, states))
    }

    fn selection_identity_kind(
        &self,
        local_id: u64,
    ) -> Option<(AsmHistoricalEntityKind, i64, Vec<i64>)> {
        let record_ref = i64::try_from(local_id).ok()?;
        let revision = self.revisions.get(&record_ref);
        if let Some((kind, states)) = self.identity_kind(local_id) {
            return revision
                .is_none_or(|revision| {
                    revision.entity_refs.is_empty()
                        || (revision.entity_refs.len() == 1
                            && revision.entity_refs.contains(&record_ref))
                })
                .then_some((kind, record_ref, states));
        }
        let revision = revision?;
        let mut entity_refs = revision.entity_refs.iter();
        let entity_ref = entity_refs.next().copied()?;
        if entity_refs.next().is_some() {
            return None;
        }
        let entity_id = u64::try_from(entity_ref).ok()?;
        let (kind, _) = self.identity_kind(entity_id)?;
        let states = revision.states.clone();
        Some((kind, entity_ref, states))
    }
}

#[cfg(test)]
pub(super) fn historical_identity_kind(
    histories: &[AsmHistory],
    local_id: u64,
) -> Option<(AsmHistoricalEntityKind, Vec<i64>)> {
    HistoricalIdentityIndex::build(histories, [local_id]).identity_kind(local_id)
}

#[cfg(test)]
pub(super) fn historical_selection_identity_kind(
    histories: &[AsmHistory],
    local_id: u64,
) -> Option<(AsmHistoricalEntityKind, i64, Vec<i64>)> {
    HistoricalIdentityIndex::build(histories, [local_id]).selection_identity_kind(local_id)
}

fn ambiguous_history_state_ids(histories: &[&AsmHistory]) -> HashSet<i64> {
    let mut unique = HashSet::new();
    let mut ambiguous = HashSet::new();
    for state in histories.iter().flat_map(|history| history.states()) {
        if !unique.insert(state.state_id) {
            ambiguous.insert(state.state_id);
        }
    }
    ambiguous
}

/// Whether the BREP stream with the basename `blob` stores `history`.
pub(super) fn history_of_blob(history: &AsmHistory, blob: &str) -> bool {
    crate::ids::native_stream(&history.id)
        .and_then(|stream| stream.strip_prefix(crate::ids::SCHEME_PREFIX))
        .and_then(|entry| entry.rsplit('/').next())
        .is_some_and(|basename| crate::ids::encoded_identity_key_component_matches(basename, blob))
}

/// Select the complete BREP-history set owned by one component context.
/// `None` means the stream predates component naming-space registrations and
/// retains the aggregate compatibility path. `Some(empty)` is a known
/// component with no history-bearing BREP.
fn component_histories<'a>(
    context_id: &str,
    naming_spaces: &[DesignComponentNamingSpace],
    body_bindings: &[DesignBodyBinding],
    histories: &'a [AsmHistory],
) -> Option<Vec<&'a AsmHistory>> {
    if naming_spaces.is_empty() {
        return None;
    }
    let mut matching_spaces = naming_spaces
        .iter()
        .filter(|space| space.context_uuid.as_str().eq_ignore_ascii_case(context_id));
    let Some(space) = matching_spaces.next() else {
        return Some(Vec::new());
    };
    if matching_spaces.next().is_some() {
        return Some(Vec::new());
    }
    let Some(stream) = crate::ids::native_stream(&space.id) else {
        return Some(Vec::new());
    };
    let cluster_end = naming_spaces
        .iter()
        .filter(|candidate| {
            crate::ids::native_stream(&candidate.id) == Some(stream)
                && candidate.component_record_index > space.component_record_index
        })
        .map(|candidate| candidate.component_record_index)
        .min();
    let mut blobs = HashSet::new();
    for blob in body_bindings
        .iter()
        .filter(|binding| {
            crate::ids::native_stream(binding.id()) == Some(stream)
                && binding.entity_suffix >= space.component_record_index
                && cluster_end.is_none_or(|end| binding.entity_suffix < end)
        })
        .map(crate::records::bodies::DesignBodyBinding::blob_name)
    {
        blobs.insert(blob);
    }
    let mut selected = Vec::new();
    for history in histories {
        if blobs.iter().any(|blob| history_of_blob(history, blob)) {
            selected.push(history);
        }
    }
    selected.sort_by(|left, right| left.id.cmp(&right.id));
    selected.dedup_by(|left, right| left.id == right.id);
    Some(selected)
}

pub(crate) fn extrude_selection_identity_kinds(
    members: &[DesignExtrudeSelectionMember],
    naming_spaces: &[DesignComponentNamingSpace],
    body_bindings: &[DesignBodyBinding],
    histories: &[AsmHistory],
) -> Vec<Option<(AsmHistoricalEntityKind, i64, Vec<i64>)>> {
    if members.is_empty() {
        return Vec::new();
    }
    let mut resolved = vec![None; members.len()];
    if naming_spaces.is_empty() {
        let index =
            HistoricalIdentityIndex::build(histories, members.iter().map(|member| member.local_id));
        for (slot, member) in resolved.iter_mut().zip(members) {
            *slot = index.selection_identity_kind(member.local_id);
        }
        return resolved;
    }
    let mut by_context: HashMap<String, Vec<usize>> = HashMap::new();
    let mut grouped_members: HashMap<Vec<usize>, Vec<usize>> = HashMap::new();
    for (ordinal, member) in members.iter().enumerate() {
        let context_key = member.context_id.as_str().to_ascii_lowercase();
        let selected_indices = by_context.entry(context_key).or_insert_with(|| {
            match component_histories(
                member.context_id.as_str(),
                naming_spaces,
                body_bindings,
                histories,
            ) {
                Some(selected) => selected
                    .into_iter()
                    .filter_map(|history| {
                        histories
                            .iter()
                            .position(|candidate| std::ptr::eq(candidate, history))
                    })
                    .collect(),
                None => (0..histories.len()).collect(),
            }
        });
        if selected_indices.is_empty() {
            continue;
        }
        grouped_members
            .entry(selected_indices.clone())
            .or_default()
            .push(ordinal);
    }
    let workers = cadmpeg_core::parallelism();
    let groups: Vec<_> = grouped_members.into_iter().collect();
    if workers > 1 && groups.len() > 1 {
        let batches = Schedule::at_once(workers).map(groups.len(), |i| {
            let (history_indices, member_ordinals) = &groups[i];
            let index = HistoricalIdentityIndex::build(
                history_indices.iter().map(|&idx| &histories[idx]),
                member_ordinals
                    .iter()
                    .map(|&ordinal| members[ordinal].local_id),
            );
            member_ordinals
                .iter()
                .map(|&ordinal| {
                    (
                        ordinal,
                        index.selection_identity_kind(members[ordinal].local_id),
                    )
                })
                .collect::<Vec<_>>()
        });
        for batch in batches {
            for (ordinal, kind) in batch {
                resolved[ordinal] = kind;
            }
        }
    } else {
        for (history_indices, member_ordinals) in groups {
            let index = HistoricalIdentityIndex::build(
                history_indices.iter().map(|&idx| &histories[idx]),
                member_ordinals
                    .iter()
                    .map(|&ordinal| members[ordinal].local_id),
            );
            for ordinal in member_ordinals {
                resolved[ordinal] = index.selection_identity_kind(members[ordinal].local_id);
            }
        }
    }
    resolved
}

pub(crate) fn bind_extrude_selection_history(
    members: &mut [DesignExtrudeSelectionMember],
    naming_spaces: &[DesignComponentNamingSpace],
    body_bindings: &[DesignBodyBinding],
    histories: &[AsmHistory],
) {
    let resolved =
        extrude_selection_identity_kinds(members, naming_spaces, body_bindings, histories);
    for (member, resolved_kind) in members.iter_mut().zip(resolved) {
        member.historical = resolved_kind.map(|(kind, entity_ref, states)| {
            crate::records::topology::fillet::HistoricalBinding {
                kind,
                entity_ref,
                state_ids: states,
            }
        });
    }
}

/// Resolve both identities of each nested entity-selection operand, other than
/// a compact sketch-point identity, against the owning feature's exact input
/// topology.
struct OperandTarget {
    primary: u64,
    secondary: Option<u64>,
    prev: Option<(usize, usize, i64)>,
}

pub(crate) fn bind_selection_history(
    operands: &mut [crate::records::topology::entity_selection::DesignEntitySelectionOperand],
    scopes: &mut [crate::records::feature::scope::DesignParameterScope],
    histories: &[AsmHistory],
) {
    let mut primaries = scopes
        .iter()
        .filter_map(|scope| scope.hole_construction()?.face_selection.as_ref())
        .map(|selection| selection.primary_identity)
        .collect::<Vec<_>>();
    let mut ids = Vec::new();
    for (primary, secondary) in operands
        .iter()
        .filter_map(crate::records::topology::entity_selection::DesignEntitySelectionOperand::topology_identities)
    {
        primaries.push(primary);
        ids.extend(secondary);
    }
    if primaries.is_empty() {
        return;
    }
    let refs = ids
        .into_iter()
        .chain(primaries.iter().copied())
        .filter_map(|id| i64::try_from(id).ok())
        .collect();
    let histories_ref = histories.iter().collect::<Vec<_>>();
    let queries = HistoricalIdentityIndex::query(&histories_ref, &refs);
    let identities = HistoricalIdentityIndex::from_queries(&histories_ref, &refs, &queries);
    let local = if histories.len() > 1 {
        Schedule::at_once(cadmpeg_core::parallelism()).map(histories.len(), |i| {
            HistoricalIdentityIndex::from_queries(&histories_ref[i..=i], &refs, &queries[i..=i])
        })
    } else {
        Vec::new()
    };
    drop(queries);
    let identities_by_history = histories
        .iter()
        .enumerate()
        .map(|(i, history)| (history, local.get(i).unwrap_or(&identities)))
        .collect::<Vec<_>>();
    let faces = StateFaces::new(&identities_by_history, primaries);
    let scope_index = super::binding_histories::scope_index(scopes);
    let mut states = FastMap::default();
    for (history_index, history) in histories.iter().enumerate() {
        for (state_index, state) in history.states().iter().enumerate() {
            states
                .entry(state.state_id)
                .and_modify(|value| *value = None)
                .or_insert(Some((history_index, state_index)));
        }
    }
    let operand_targets = operands
        .iter()
        .map(|operand| {
            let (primary, secondary) = operand.topology_identities()?;
            let stream = crate::ids::native_stream(&operand.id);
            let prev = scope_index
                .get(&(stream, operand.scope_record_index))
                .and_then(|entry| *entry)
                .and_then(
                    crate::records::feature::scope::DesignParameterScope::previous_history_state_id,
                )
                .and_then(|prev_id| {
                    states
                        .get(&prev_id)
                        .and_then(|entry| *entry)
                        .map(|(h, s)| (h, s, prev_id))
                });
            Some(OperandTarget {
                primary,
                secondary,
                prev,
            })
        })
        .collect::<Vec<_>>();
    let workers = cadmpeg_core::parallelism().max(1);
    let resolve_faces = |target: &Option<OperandTarget>| {
        let Some(OperandTarget { primary, .. }) = target else {
            return Vec::new();
        };
        entity_selection_face_candidates_from_refs(
            *primary,
            &identities_by_history,
            |ordinal, _, index, identity| faces.face(ordinal, index, identity),
        )
    };
    let chunk = (operands.len() / workers).clamp(4, 32);
    let face_results = Schedule::at_once(workers)
        .when(operands.len() >= 16)
        .map_chunks(&operand_targets, chunk, resolve_faces);
    let mut edge_jobs = Vec::new();
    for (position, (operand, (target, face_candidates))) in operands
        .iter_mut()
        .zip(operand_targets.iter().zip(face_results))
        .enumerate()
    {
        operand.historical_face_candidates = face_candidates;
        operand.historical_edge_candidates.clear();
        operand.resolved_edge_slot = None;
        if let Some(OperandTarget {
            primary,
            secondary,
            prev: Some((h, s, previous_state_id)),
        }) = target
        {
            edge_jobs.push((*h, *s, (position, *primary, *secondary, *previous_state_id)));
        }
    }
    let edge_batches = super::binding_histories::visit_histories_with_topology(
        super::binding_histories::BindingHistories::Shared(histories),
        edge_jobs,
        true,
        |histories,
         h,
         s,
         topology,
         group,
         updates: &mut Vec<(
            usize,
            Vec<crate::records::topology::entity_selection::DesignEntitySelectionEdgeCandidate>,
            Option<i64>,
        )>| {
            let Some(history) = histories.get(h) else {
                return;
            };
            let Some(_state) = history.states().get(s) else {
                return;
            };
            for (position, primary, secondary, previous_state_id) in group {
                let selections =
                    std::iter::once((0, primary)).chain(secondary.map(|secondary| (1, secondary)));
                let edge_candidates = entity_selection_edge_candidates(
                    selections,
                    previous_state_id,
                    &identities,
                    topology,
                );
                let resolved_edge = unique_entity_selection_edge(&edge_candidates);
                updates.push((position, edge_candidates, resolved_edge));
            }
        },
    );
    for batch in edge_batches {
        for (position, edge_candidates, resolved_edge) in batch {
            if let Some(operand) = operands.get_mut(position) {
                operand.historical_edge_candidates = edge_candidates;
                operand.resolved_edge_slot = resolved_edge;
            }
        }
    }
    let hole_targets = scopes
        .iter()
        .enumerate()
        .filter_map(|(idx, scope)| {
            scope
                .hole_construction()
                .and_then(|construction| construction.face_selection.as_ref())
                .map(|selection| (idx, selection.primary_identity))
        })
        .collect::<Vec<_>>();
    let schedule = Schedule::at_once(workers).when(hole_targets.len() >= 8);
    let hole_results = schedule.map(hole_targets.len(), |i| {
        entity_selection_face_candidates_from_refs(
            hole_targets[i].1,
            &identities_by_history,
            |ordinal, _, index, identity| faces.face(ordinal, index, identity),
        )
    });
    for ((idx, _), candidates) in hole_targets.into_iter().zip(hole_results) {
        if let Some(selection) = scopes[idx]
            .hole_construction_mut()
            .and_then(|construction| construction.face_selection.as_mut())
        {
            selection.historical_face_candidates = candidates;
        }
    }
}

/// Resolve persistent circular-pattern axis identities in the feature input topology.
pub(crate) fn bind_circular_pattern_axes(
    scopes: &mut [crate::records::feature::scope::DesignParameterScope],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) {
    use crate::records::feature::patterns::DesignCircularPatternAxis;
    for scope in scopes {
        let mut matching_histories = histories.iter().filter(|history| {
            scope_histories
                .get(&scope.id)
                .is_some_and(|id| history.id == *id)
                || (scope_histories.get(&scope.id).is_none() && histories.len() == 1)
        });
        let Some(history) = matching_histories.next() else {
            continue;
        };
        if matching_histories.next().is_some() {
            continue;
        }
        let input_state_id =
            effective_scope_previous_history_state_id(scope, std::slice::from_ref(history));
        let Some(construction) = scope.circular_pattern_construction_mut() else {
            continue;
        };
        let DesignCircularPatternAxis::HistoricalEdge {
            persistent_identity,
            resolved,
            ..
        } = &mut construction.axis
        else {
            continue;
        };
        *resolved = None;
        let identities =
            HistoricalIdentityIndex::build(std::slice::from_ref(history), [*persistent_identity]);
        let mut axes = historical_pattern_identity_axes(
            *persistent_identity,
            &identities,
            history,
            input_state_id,
        )
        .into_iter();
        let Some(axis) = axes.next() else {
            continue;
        };
        let axis_line = (axis.origin.get(), axis.direction);
        if axes.any(|candidate| {
            !same_axis_line(axis_line, (candidate.origin.get(), candidate.direction))
        }) {
            continue;
        }
        *resolved = Some(axis);
    }
}

pub(super) fn historical_pattern_identity_axes(
    identity: u64,
    identities: &HistoricalIdentityIndex,
    history: &AsmHistory,
    input_state_id: Option<i64>,
) -> Vec<crate::records::recipes::DesignAxis> {
    if let Some((kind, entity_ref, state_ids)) = identities.selection_identity_kind(identity) {
        let state_ids = if let Some(input_state_id) = input_state_id {
            if !state_ids.contains(&input_state_id) {
                return Vec::new();
            }
            vec![input_state_id]
        } else {
            state_ids
        };
        return historical_pattern_identity_axes_for_selection(
            Some((kind, entity_ref, &state_ids)),
            history,
        );
    }
    let Some(revision) = snapshot_edge_identity_revision(identity, history) else {
        return Vec::new();
    };
    let archived = HistoricalIdentityIndex::build(std::slice::from_ref(history), [revision]);
    let Some((kind, entity_ref, state_ids)) = archived.selection_identity_kind(revision) else {
        return Vec::new();
    };
    let state_ids = if let Some(input_state_id) = input_state_id {
        if !state_ids.contains(&input_state_id) {
            return Vec::new();
        }
        vec![input_state_id]
    } else {
        state_ids
    };
    historical_pattern_identity_axes_for_selection(Some((kind, entity_ref, &state_ids)), history)
}

pub(super) fn snapshot_edge_identity_revision(identity: u64, history: &AsmHistory) -> Option<u64> {
    let mut matches = history
        .snapshot_records()
        .filter(|(index, _)| *index == identity);
    let (_, revision) = matches.next()?;
    (revision > 0 && matches.next().is_none()).then_some(revision)
}

pub(super) fn historical_pattern_identity_axes_for_selection(
    selected: Option<(AsmHistoricalEntityKind, i64, &[i64])>,
    history: &AsmHistory,
) -> Vec<crate::records::recipes::DesignAxis> {
    let Some((kind, entity_ref, state_ids)) = selected else {
        return Vec::new();
    };
    if state_ids.is_empty() {
        return Vec::new();
    }
    let mut axes = Vec::new();
    let mut matched_state_ids = HashSet::new();
    for state in history
        .states()
        .iter()
        .filter(|state| state_ids.contains(&state.state_id))
    {
        matched_state_ids.insert(state.state_id);
        let Some(topology) = history.topology(state) else {
            return Vec::new();
        };
        let state_axes =
            historical_pattern_identity_axis_candidates(Some((kind, entity_ref)), &topology)
                .into_iter()
                .filter_map(|(origin, direction)| design_axis(origin, direction))
                .collect::<Vec<_>>();
        if state_axes.is_empty() {
            return Vec::new();
        }
        for axis in state_axes {
            axes.push(axis);
        }
    }
    if matched_state_ids.len() != state_ids.len() || axes.is_empty() {
        return Vec::new();
    }
    axes
}

fn historical_pattern_identity_axis_candidates(
    selected: Option<(AsmHistoricalEntityKind, i64)>,
    topology: &AsmHistoricalTopology,
) -> Vec<(cadmpeg_ir::math::Point3, cadmpeg_ir::math::Vector3)> {
    let Some((kind, entity_ref)) = selected else {
        return Vec::new();
    };
    match kind {
        AsmHistoricalEntityKind::Face => historical_face_surface_axis(entity_ref, topology)
            .into_iter()
            .collect::<Vec<_>>(),
        AsmHistoricalEntityKind::Surface => historical_surface_axis(entity_ref, topology)
            .into_iter()
            .collect::<Vec<_>>(),
        _ => {
            let mut axes = Vec::new();
            for edge in historical_identity_edges(kind, entity_ref, topology) {
                let Some(axis) = historical_edge_axis(edge, topology) else {
                    continue;
                };

                axes.push(axis);
            }
            axes
        }
    }
}

fn historical_face_surface_axis(
    face: i64,
    topology: &AsmHistoricalTopology,
) -> Option<(cadmpeg_ir::math::Point3, cadmpeg_ir::math::Vector3)> {
    let mut bindings = topology
        .face_surfaces
        .iter()
        .filter(|binding| binding.entity == face);
    let binding = bindings.next()?;
    bindings
        .next()
        .is_none()
        .then(|| historical_surface_axis(binding.carrier, topology))?
}

fn historical_surface_axis(
    surface: i64,
    topology: &AsmHistoricalTopology,
) -> Option<(cadmpeg_ir::math::Point3, cadmpeg_ir::math::Vector3)> {
    let mut candidates = topology
        .surface_axes
        .iter()
        .filter(|axis| axis.surface == surface)
        .map(|axis| (axis.origin, axis.direction))
        .chain(
            topology
                .surface_planes
                .iter()
                .filter(|plane| plane.surface == surface)
                .map(|plane| (plane.origin, plane.normal)),
        );
    let candidate = candidates.next()?;
    candidates.next().is_none().then_some(candidate)
}

pub(super) struct MirrorFacePlaneJob {
    scope_index: usize,
    slots: Vec<i64>,
}

pub(super) struct MirrorFacePlaneOutcome {
    scope_index: usize,
    plane: Option<HistoricalMirrorPlane>,
}

struct MirrorEntityItem {
    scope_index: usize,
    previous_state_id: i64,
    operand_index: usize,
    identity_index: Option<usize>,
    plane_scope_record_index_is_none: bool,
}

pub(super) struct MirrorPlanePlan {
    ready_planes: Vec<(usize, HistoricalMirrorPlane)>,
    entity_items: Vec<MirrorEntityItem>,
}

fn mirror_face_operand_slots(
    operand: &crate::records::topology::face::DesignFaceOperand,
) -> Vec<i64> {
    if !operand.resolved_face_slots.is_empty() {
        return operand.resolved_face_slots.clone();
    }
    if !operand.preceding_candidate_faces.is_empty() {
        return operand
            .preceding_candidate_faces
            .iter()
            .filter_map(|face| stable_ref(face.as_str()))
            .collect();
    }
    let referenced = || {
        operand.recipe_references.iter().flat_map(|reference| {
            reference
                .candidate_faces
                .iter()
                .chain(&reference.alternate_selector_faces)
        })
    };
    if operand.recipe_kind == crate::records::recipes::ConstructionRecipeKind::Face
        && referenced().next().is_some()
    {
        return referenced()
            .filter_map(|face| stable_ref(face.as_str()))
            .collect();
    }
    crate::design::face_resolve::face_operand_candidates(operand)
        .iter()
        .filter_map(|face| stable_ref(face.as_str()))
        .collect()
}

fn coincident_mirror_plane_in_topology(
    slots: &[i64],
    topology: &AsmHistoricalTopology,
) -> Option<HistoricalMirrorPlane> {
    let first_slot = *slots.iter().min()?;
    let first = historical_mirror_plane_for_face_slot_in_topology(first_slot, topology)?;
    for &slot in slots {
        let candidate = historical_mirror_plane_for_face_slot_in_topology(slot, topology)?;
        if !mirror_planes_coincident(&first, &candidate) {
            return None;
        }
    }
    Some(first)
}

fn apply_mirror_plane(
    scope: &mut crate::records::feature::scope::DesignParameterScope,
    plane: &HistoricalMirrorPlane,
) {
    let norm = (plane.normal.x * plane.normal.x
        + plane.normal.y * plane.normal.y
        + plane.normal.z * plane.normal.z)
        .sqrt();
    if !norm.is_finite() || (norm - 1.0).abs() > EPS_HISTORY_BIND_MIRROR_SELECTION_PLANES_E9 {
        return;
    }
    let (Some(origin), Some(normal)) = (
        cadmpeg_ir::units::FinitePoint3::new(plane.origin),
        cadmpeg_ir::units::FiniteVector3::new(plane.normal),
    ) else {
        return;
    };
    if let Some(construction) = scope.mirror_construction_mut() {
        construction.plane =
            crate::records::feature::patterns::DesignPlane::from_parts(origin, normal);
    }
}

pub(super) fn prepare_mirror_selection_planes(
    scopes: &mut [crate::records::feature::scope::DesignParameterScope],
    groups: &[crate::records::topology::construction::DesignConstructionOperandGroup],
    operands: &[crate::records::topology::entity_selection::DesignEntitySelectionOperand],
    face_operands: &[crate::records::topology::face::DesignFaceOperand],
    identities: &[crate::records::topology::construction::DesignConstructionOperandIdentity],
    (histories, scope_histories): (&[AsmHistory], &HashMap<String, String>),
    design_types: &[crate::records::entity_header::SegmentType],
) -> (MirrorPlanePlan, Vec<(usize, usize, MirrorFacePlaneJob)>) {
    let mut ready_planes = Vec::new();
    let mut entity_items = Vec::new();
    let mut face_jobs = Vec::new();
    let history_ptr_indices: FastMap<*const AsmHistory, usize> = histories
        .iter()
        .enumerate()
        .map(|(idx, history)| (std::ptr::from_ref(history), idx))
        .collect();

    for (scope_index, scope) in scopes.iter_mut().enumerate() {
        let stream = crate::ids::native_stream(&scope.id).map(str::to_owned);
        let record_index = scope.record_index;
        let held_histories = histories_of_scope(&scope.id, scope_histories, histories);
        let history_context = scope
            .mirror_construction()
            .and_then(|_| scope_state_pair(scope, held_histories))
            .map(|(history, _, previous)| (history, previous));
        let Some(construction) = scope.mirror_construction_mut() else {
            continue;
        };
        construction.plane = None;
        construction.assumed_plane_scope = None;
        construction.construction_plane_scope = None;
        let Some(selection_record_index) = construction.plane_selection_record_index else {
            continue;
        };
        let mut matching_groups = groups.iter().filter(|group| {
            crate::ids::native_stream(&group.id) == stream.as_deref()
                && group.scope_record_index == record_index
                && group.record_index == construction.plane_group_record_index
                && group.role() == DesignOperandRole::ROLE_0X5
                && group
                    .members()
                    .iter()
                    .map(|member| member.value)
                    .eq([selection_record_index])
        });
        let Some(group) = matching_groups.next() else {
            continue;
        };
        if matching_groups.next().is_some() {
            continue;
        }
        let mut matching_operands = operands.iter().enumerate().filter(|(_, operand)| {
            crate::ids::native_stream(&operand.id) == stream.as_deref()
                && operand.scope_record_index == record_index
                && operand.group_record_index == group.record_index
                && operand.group_member_ordinal == 0
                && operand.record_index() == selection_record_index
        });
        let matching_operand = matching_operands.next();
        if matching_operands.next().is_some() {
            continue;
        }
        let mut matching_face_operands = face_operands.iter().filter(|operand| {
            crate::ids::native_stream(&operand.id) == stream.as_deref()
                && operand.scope_record_index == record_index
                && operand.group_record_index() == Some(group.record_index)
                && operand.group_member_ordinal() == Some(0)
                && operand.record_index() == selection_record_index
        });
        let matching_face_operand = matching_face_operands.next();
        if matching_face_operands.next().is_some() {
            continue;
        }
        // A face-recipe member keeps its recipe before the indexed header that closes an
        // entity-selection reading of the same record, so a later recipe is not this member's.
        let matching_face_operand = matching_face_operand.filter(|face| {
            matching_operand
                .is_none_or(|(_, operand)| face.recipe_program_offset < operand.next_byte_offset())
        });
        if let Some((operand_index, operand)) = matching_operand {
            if matching_face_operand.is_some() {
                continue;
            }
            let mut matching_identities = identities.iter().enumerate().filter(|(_, identity)| {
                crate::ids::native_stream(&identity.id) == stream.as_deref()
                    && identity.group_record_index == group.record_index
            });
            let identity = matching_identities.next();
            if matching_identities.next().is_some() {
                continue;
            }
            let Some(stream) = stream.as_deref() else {
                continue;
            };
            let construction_plane_identity = operand.secondary().is_none()
                && crate::design::decode::meta::is_construction_plane_entity(
                    design_types,
                    stream,
                    operand.primary_identity,
                );
            match crate::design::decode::meta::classify_origin_entity(
                design_types,
                stream,
                operand.primary_identity,
            ) {
                crate::design::decode::meta::OriginClassification::Origin(
                    crate::design::decode::meta::OriginEntity::Plane(ordinal),
                ) => {
                    if let Some(plane) = design_geometry_origin_plane(ordinal) {
                        ready_planes.push((scope_index, plane));
                    }
                }
                crate::design::decode::meta::OriginClassification::Origin(
                    crate::design::decode::meta::OriginEntity::Axis(_),
                )
                | crate::design::decode::meta::OriginClassification::Unknown => {}
                crate::design::decode::meta::OriginClassification::NotOrigin
                    if construction_plane_identity =>
                {
                    if history_context.is_none() {
                        continue;
                    }
                    let Some(scope_record_index) = u32::try_from(operand.primary_identity)
                        .ok()
                        .and_then(|identity| identity.checked_add(1))
                        .filter(|next_record| {
                            construction
                                .plane_scope_record_index
                                .is_none_or(|scope| scope.value == *next_record)
                        })
                    else {
                        continue;
                    };
                    construction.construction_plane_scope = Some(
                        crate::records::feature::mirror::DesignMirrorConstructionPlaneScope {
                            scope_record_index,
                            identity_offset: operand.primary_identity_offset(),
                        },
                    );
                }
                crate::design::decode::meta::OriginClassification::NotOrigin => {
                    let Some((_, previous)) = history_context else {
                        continue;
                    };
                    entity_items.push(MirrorEntityItem {
                        scope_index,
                        previous_state_id: previous.state_id,
                        operand_index,
                        identity_index: identity.map(|(idx, _)| idx),
                        plane_scope_record_index_is_none: construction
                            .plane_scope_record_index
                            .is_none(),
                    });
                }
            }
        } else if let Some(operand) = matching_face_operand {
            let Some((history, previous)) = history_context else {
                continue;
            };
            let Some(&history_index) = history_ptr_indices.get(&std::ptr::from_ref(history)) else {
                continue;
            };
            let Some(previous_index) = history
                .states()
                .iter()
                .position(|state| std::ptr::eq(state, previous))
            else {
                continue;
            };
            if history
                .states()
                .iter()
                .filter(|state| state.state_id == previous.state_id)
                .count()
                != 1
            {
                continue;
            }
            let slots = mirror_face_operand_slots(operand);
            if slots.is_empty() {
                continue;
            }
            face_jobs.push((
                history_index,
                previous_index,
                MirrorFacePlaneJob { scope_index, slots },
            ));
        }
    }

    (
        MirrorPlanePlan {
            ready_planes,
            entity_items,
        },
        face_jobs,
    )
}

pub(super) fn visit_mirror_face_plane_job(
    topology: &AsmHistoricalTopology,
    job: &MirrorFacePlaneJob,
) -> MirrorFacePlaneOutcome {
    MirrorFacePlaneOutcome {
        scope_index: job.scope_index,
        plane: coincident_mirror_plane_in_topology(&job.slots, topology),
    }
}

pub(super) fn finish_mirror_selection_planes(
    plan: MirrorPlanePlan,
    face_outcomes: impl IntoIterator<Item = MirrorFacePlaneOutcome>,
    scopes: &mut [crate::records::feature::scope::DesignParameterScope],
    operands: &[crate::records::topology::entity_selection::DesignEntitySelectionOperand],
    identities: &[crate::records::topology::construction::DesignConstructionOperandIdentity],
    (histories, scope_histories): (&[AsmHistory], &HashMap<String, String>),
) {
    for (scope_index, plane) in plan.ready_planes {
        apply_mirror_plane(&mut scopes[scope_index], &plane);
    }
    for outcome in face_outcomes {
        if let Some(plane) = outcome.plane {
            apply_mirror_plane(&mut scopes[outcome.scope_index], &plane);
        }
    }
    for item in plan.entity_items {
        let scope = &mut scopes[item.scope_index];
        let operand = &operands[item.operand_index];
        let identity = item.identity_index.map(|idx| &identities[idx]);
        let held_histories = histories_of_scope(&scope.id, scope_histories, histories);
        let mut local_ids = vec![operand.primary_identity];
        local_ids.extend(
            identity
                .and_then(crate::records::topology::construction::DesignConstructionOperandIdentity::persistent_identity)
                .map(|identity| identity.local_id),
        );
        let identities_by_history = per_history_identities(held_histories, &local_ids);
        let persistent_candidates = if let Some(identity) = identity
            .and_then(crate::records::topology::construction::DesignConstructionOperandIdentity::persistent_identity) {
            entity_selection_face_candidates(identity.local_id, &identities_by_history)
        } else {
            Vec::new()
        };
        let primary_candidates =
            entity_selection_face_candidates(operand.primary_identity, &identities_by_history);
        let mut faces = Vec::new();
        for candidate in primary_candidates.iter().chain(&persistent_candidates) {
            if !faces.contains(candidate) {
                faces.push(candidate.clone());
            }
        }
        let plane = unique_mirror_plane_candidate(primary_candidates, persistent_candidates)
            .and_then(|candidate| {
                historical_mirror_plane(&candidate, item.previous_state_id, held_histories)
            });
        if plane.is_none() && item.plane_scope_record_index_is_none {
            let assumed = assumed_mirror_plane_scope(
                operand,
                &local_ids,
                &faces,
                item.previous_state_id,
                held_histories,
            );
            if let Some(construction) = scope.mirror_construction_mut() {
                construction.assumed_plane_scope = assumed;
            }
        }
        if let Some(plane) = plane {
            apply_mirror_plane(scope, &plane);
        }
    }
}

/// Bind persistent Mirror plane selections to exact planes in the selected
/// historical topology.
#[cfg(test)]
pub(crate) fn bind_mirror_selection_planes(
    scopes: &mut [crate::records::feature::scope::DesignParameterScope],
    groups: &[crate::records::topology::construction::DesignConstructionOperandGroup],
    operands: &[crate::records::topology::entity_selection::DesignEntitySelectionOperand],
    face_operands: &[crate::records::topology::face::DesignFaceOperand],
    identities: &[crate::records::topology::construction::DesignConstructionOperandIdentity],
    (histories, scope_histories): (&[AsmHistory], &HashMap<String, String>),
    design_types: &[crate::records::entity_header::SegmentType],
) {
    let (plan, jobs) = prepare_mirror_selection_planes(
        scopes,
        groups,
        operands,
        face_operands,
        identities,
        (histories, scope_histories),
        design_types,
    );
    let batches = super::binding_histories::visit_histories_with_topology(
        super::binding_histories::BindingHistories::Shared(histories),
        jobs,
        true,
        |_all, _h, _s, topology, group, out: &mut Vec<MirrorFacePlaneOutcome>| {
            for job in group {
                out.push(visit_mirror_face_plane_job(topology, &job));
            }
        },
    );
    finish_mirror_selection_planes(
        plan,
        batches.into_iter().flatten(),
        scopes,
        operands,
        identities,
        (histories, scope_histories),
    );
}

/// The `WorkPlane` scope after a compact plane-selection identity, when every
/// face candidate of the selection is readable and gives no plane.
pub(super) fn assumed_mirror_plane_scope(
    operand: &crate::records::topology::entity_selection::DesignEntitySelectionOperand,
    local_ids: &[u64],
    faces: &[crate::records::topology::entity_selection::DesignEntitySelectionFaceCandidate],
    previous_state_id: i64,
    histories: &[AsmHistory],
) -> Option<crate::records::feature::mirror::DesignMirrorAssumedPlaneScope> {
    use crate::records::feature::mirror::{
        DesignMirrorAssumedPlaneScope, DesignMirrorPlaneFaceDefect, DesignMirrorUnusablePlaneFace,
    };

    let scope_record_index = u32::try_from(operand.compact_identity()?)
        .ok()?
        .checked_add(1)?;
    for history in histories {
        let identities = HistoricalIdentityIndex::build(
            std::slice::from_ref(history),
            local_ids.iter().copied(),
        );
        if local_ids
            .iter()
            .any(|local_id| identities.selection_identity_kind(*local_id).is_some())
            && !faces.iter().any(|face| face.history_id == history.id)
        {
            return None;
        }
    }
    let mut unusable_faces = Vec::with_capacity(faces.len());
    for face in faces {
        if historical_mirror_plane(face, previous_state_id, histories).is_some() {
            return None;
        }
        let defect = if !face.historical.state_ids.contains(&previous_state_id) {
            DesignMirrorPlaneFaceDefect::AbsentFromPrecedingState
        } else if historical_face_is_not_planar(face, previous_state_id, histories)? {
            DesignMirrorPlaneFaceDefect::NotPlanar
        } else {
            return None;
        };
        unusable_faces.push(DesignMirrorUnusablePlaneFace {
            history_id: face.history_id.clone(),
            face_slot: face.face_slot,
            defect,
        });
    }
    Some(DesignMirrorAssumedPlaneScope {
        scope_record_index,
        identity_offset: operand.primary_identity_offset(),
        unusable_faces,
    })
}

/// Whether the candidate face lies on one surface that has an analytic
/// non-plane definition in the state, or `None` when the state is unreadable.
fn historical_face_is_not_planar(
    candidate: &crate::records::topology::entity_selection::DesignEntitySelectionFaceCandidate,
    state_id: i64,
    histories: &[AsmHistory],
) -> Option<bool> {
    if matches!(
        candidate.historical.kind,
        AsmHistoricalEntityKind::Coedge | AsmHistoricalEntityKind::Loop
    ) {
        return None;
    }
    let mut matching_histories = histories
        .iter()
        .filter(|history| history.id == candidate.history_id);
    let history = matching_histories.next()?;
    if matching_histories.next().is_some() {
        return None;
    }
    let mut matching_states = history
        .states()
        .iter()
        .filter(|state| state.state_id == state_id);
    let state = matching_states.next()?;
    if matching_states.next().is_some() {
        return None;
    }
    let topology = history.topology(state)?;
    let mut bindings = topology
        .face_surfaces
        .iter()
        .filter(|binding| binding.entity == candidate.face_slot);
    let surface = bindings.next()?.carrier;
    if bindings.next().is_some() {
        return None;
    }
    Some(
        !topology
            .surface_planes
            .iter()
            .any(|plane| plane.surface == surface)
            && (topology
                .surface_cylinders
                .iter()
                .any(|cylinder| cylinder.surface == surface)
                || topology
                    .surface_radii
                    .iter()
                    .any(|radius| radius.surface == surface)
                || topology
                    .surface_axes
                    .iter()
                    .any(|axis| axis.surface == surface)),
    )
}

#[cfg(test)]
pub(super) fn historical_mirror_face_operand_plane(
    operand: &crate::records::topology::face::DesignFaceOperand,
    history: &AsmHistory,
    previous_state_id: i64,
) -> Option<HistoricalMirrorPlane> {
    if !operand.resolved_face_slots.is_empty() {
        return coincident_mirror_plane(
            operand.resolved_face_slots.iter().copied(),
            previous_state_id,
            history,
        );
    }
    if !operand.preceding_candidate_faces.is_empty() {
        return coincident_mirror_plane(
            operand
                .preceding_candidate_faces
                .iter()
                .filter_map(|face| stable_ref(face.as_str())),
            previous_state_id,
            history,
        );
    }
    let referenced = || {
        operand.recipe_references.iter().flat_map(|reference| {
            reference
                .candidate_faces
                .iter()
                .chain(&reference.alternate_selector_faces)
        })
    };
    if operand.recipe_kind == crate::records::recipes::ConstructionRecipeKind::Face
        && referenced().next().is_some()
    {
        return coincident_mirror_plane(
            referenced().filter_map(|face| stable_ref(face.as_str())),
            previous_state_id,
            history,
        );
    }
    coincident_mirror_plane(
        crate::design::face_resolve::face_operand_candidates(operand)
            .iter()
            .filter_map(|face| stable_ref(face.as_str())),
        previous_state_id,
        history,
    )
}

#[cfg(test)]
fn coincident_mirror_plane(
    slots: impl Iterator<Item = i64> + Clone,
    previous_state_id: i64,
    history: &AsmHistory,
) -> Option<HistoricalMirrorPlane> {
    let first_slot = slots.clone().min()?;
    let first = historical_mirror_plane_for_face_slot(first_slot, previous_state_id, history)?;
    for slot in slots {
        let candidate = historical_mirror_plane_for_face_slot(slot, previous_state_id, history)?;
        if !mirror_planes_coincident(&first, &candidate) {
            return None;
        }
    }
    Some(first)
}

pub(super) fn unique_mirror_plane_candidate(
    mut primary: Vec<
        crate::records::topology::entity_selection::DesignEntitySelectionFaceCandidate,
    >,
    mut persistent: Vec<
        crate::records::topology::entity_selection::DesignEntitySelectionFaceCandidate,
    >,
) -> Option<crate::records::topology::entity_selection::DesignEntitySelectionFaceCandidate> {
    primary.sort_by(|left, right| left.history_id.cmp(&right.history_id));
    primary.dedup();
    persistent.retain(|candidate| {
        primary
            .iter()
            .any(|context| context.history_id == candidate.history_id)
    });
    persistent.sort_by(|left, right| left.history_id.cmp(&right.history_id));
    persistent.dedup();
    match persistent.len() {
        1 => persistent.pop(),
        0 if primary.len() == 1 => primary.pop(),
        _ => None,
    }
}

#[derive(Clone)]
pub(crate) struct HistoricalMirrorPlane {
    pub(super) origin: cadmpeg_ir::math::Point3,
    pub(crate) normal: cadmpeg_ir::math::Vector3,
}

/// The Design Geometry origin plane at one ordinal of its origin: XY, XZ, or YZ.
///
/// A body face selected as a plane is a face-recipe operand, so an ASM entity
/// that carries the same identity value is a different entity.
pub(crate) fn design_geometry_origin_plane(ordinal: usize) -> Option<HistoricalMirrorPlane> {
    let normal = match ordinal {
        0 => cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
        1 => cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
        2 => cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
        _ => return None,
    };
    Some(HistoricalMirrorPlane {
        origin: cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
        normal,
    })
}

pub(super) fn historical_mirror_plane(
    candidate: &crate::records::topology::entity_selection::DesignEntitySelectionFaceCandidate,
    preferred_state_id: i64,
    histories: &[AsmHistory],
) -> Option<HistoricalMirrorPlane> {
    if candidate.historical.state_ids.contains(&preferred_state_id) {
        return historical_mirror_plane_in_state(candidate, preferred_state_id, histories);
    }
    let mut resolved = None;
    for state_id in &candidate.historical.state_ids {
        let plane = historical_mirror_plane_in_state(candidate, *state_id, histories)?;
        if resolved
            .as_ref()
            .is_some_and(|exact: &HistoricalMirrorPlane| !mirror_planes_coincident(exact, &plane))
        {
            return None;
        }
        resolved = Some(plane);
    }
    resolved
}

fn mirror_planes_coincident(left: &HistoricalMirrorPlane, right: &HistoricalMirrorPlane) -> bool {
    let plane = |plane: &HistoricalMirrorPlane| {
        Some((plane.origin, UnitVector3::normalized(plane.normal)?))
    };
    plane(left)
        .zip(plane(right))
        .and_then(|(left, right)| parallel::planes(left, right, MIRROR_PLANE_NORMAL_SINE))
        .is_some_and(|(_, distance)| distance.abs() <= MIRROR_PLANE_DISTANCE)
}

fn historical_mirror_plane_in_state(
    candidate: &crate::records::topology::entity_selection::DesignEntitySelectionFaceCandidate,
    state_id: i64,
    histories: &[AsmHistory],
) -> Option<HistoricalMirrorPlane> {
    let mut matching_histories = histories
        .iter()
        .filter(|history| history.id == candidate.history_id);
    let history = matching_histories.next()?;
    if matching_histories.next().is_some() {
        return None;
    }
    let mut matching_states = history
        .states()
        .iter()
        .filter(|state| state.state_id == state_id);
    let state = matching_states.next()?;
    if matching_states.next().is_some() {
        return None;
    }
    let topology = history.topology(state)?;
    match candidate.historical.kind {
        AsmHistoricalEntityKind::Coedge => {
            historical_mirror_coedge_plane(candidate.historical.entity_ref, &topology)
        }
        AsmHistoricalEntityKind::Loop => {
            historical_loop_plane(candidate.historical.entity_ref, &topology)
        }
        _ => historical_mirror_plane_for_face_slot_in_topology(candidate.face_slot, &topology),
    }
}

#[cfg(test)]
fn historical_mirror_plane_for_face_slot(
    face_slot: i64,
    state_id: i64,
    history: &AsmHistory,
) -> Option<HistoricalMirrorPlane> {
    let mut matching_states = history
        .states()
        .iter()
        .filter(|state| state.state_id == state_id);
    let state = matching_states.next()?;
    if matching_states.next().is_some() {
        return None;
    }
    let topology = history.topology(state)?;
    historical_mirror_plane_for_face_slot_in_topology(face_slot, &topology)
}

/// The plane of the one surface that the face at `face_slot` is bound to.
pub(super) fn unique_face_plane(
    topology: &AsmHistoricalTopology,
    face_slot: i64,
) -> Option<&AsmHistoricalPlane> {
    let mut bindings = topology
        .face_surfaces
        .iter()
        .filter(|binding| binding.entity == face_slot);
    let binding = bindings.next()?;
    if bindings.next().is_some() {
        return None;
    }
    let mut planes = topology
        .surface_planes
        .iter()
        .filter(|plane| plane.surface == binding.carrier);
    let plane = planes.next()?;
    planes.next().is_none().then_some(plane)
}

fn historical_mirror_plane_for_face_slot_in_topology(
    face_slot: i64,
    topology: &AsmHistoricalTopology,
) -> Option<HistoricalMirrorPlane> {
    let plane = unique_face_plane(topology, face_slot)?;
    Some(HistoricalMirrorPlane {
        origin: plane.origin,
        normal: plane.normal,
    })
}

pub(super) fn historical_loop_plane(
    loop_ref: i64,
    topology: &AsmHistoricalTopology,
) -> Option<HistoricalMirrorPlane> {
    let mut loop_relations = topology
        .loop_coedges
        .iter()
        .filter(|relation| relation.owner_ref == loop_ref);
    let relation = loop_relations.next()?;
    if loop_relations.next().is_some() || relation.member_refs.is_empty() {
        return None;
    }
    let mut planes = Vec::new();
    for coedge_ref in &relation.member_refs {
        let mut coedges = topology
            .coedge_topology
            .iter()
            .filter(|coedge| coedge.coedge == *coedge_ref && coedge.owner_loop == loop_ref);
        let coedge = coedges.next()?;
        if coedges.next().is_some() {
            return None;
        }
        let mut bindings = topology
            .edge_curves
            .iter()
            .filter(|binding| binding.entity == coedge.edge);
        let binding = bindings.next()?;
        if bindings.next().is_some() {
            return None;
        }
        let curve = binding.carrier?;
        let mut axes = topology
            .curve_axes
            .iter()
            .filter(|axis| axis.curve == curve);
        let axis = axes.next()?;
        if axes.next().is_some() {
            return None;
        }
        let norm = (axis.direction.x * axis.direction.x
            + axis.direction.y * axis.direction.y
            + axis.direction.z * axis.direction.z)
            .sqrt();
        if !norm.is_finite() || (norm - 1.0).abs() > EPS_HISTORY_HISTORICAL_LOOP_PLANE_E9 {
            return None;
        }

        planes.push(HistoricalMirrorPlane {
            origin: axis.origin,
            normal: axis.direction,
        });
    }
    let [first, remaining @ ..] = planes.as_slice() else {
        return None;
    };
    remaining
        .iter()
        .all(|candidate| mirror_planes_coincident(first, candidate))
        .then_some(first.clone())
}

/// Resolve a Mirror plane from a selected coedge's complete radial cycle.
///
/// A coedge selects a boundary occurrence, not a face. Its owning face can be
/// non-planar while another face incident to the same topological edge is the
/// selected plane. The cycle and relation checks keep that inference exact:
/// every coedge for the edge must participate in one closed radial cycle, each
/// cycle member must belong to one loop and one face, and the incident faces
/// must expose one coincident set of exact plane carriers.
pub(super) fn historical_mirror_coedge_plane(
    coedge_ref: i64,
    topology: &AsmHistoricalTopology,
) -> Option<HistoricalMirrorPlane> {
    let mut coedges = HashMap::new();
    for coedge in &topology.coedge_topology {
        if coedges.insert(coedge.coedge, coedge).is_some() {
            return None;
        }
    }
    let selected = coedges.get(&coedge_ref)?;
    let edge = selected.edge;
    let mut same_edge = HashSet::new();
    for coedge in coedges.values().filter(|coedge| coedge.edge == edge) {
        same_edge.insert(coedge.coedge);
    }
    let mut radial_cycle = Vec::new();
    let mut current = coedge_ref;
    loop {
        if current == coedge_ref && !radial_cycle.is_empty() {
            break;
        }
        if radial_cycle.contains(&current) {
            return None;
        }
        let coedge = coedges.get(&current)?;
        if coedge.edge != edge {
            return None;
        }

        radial_cycle.push(current);
        current = coedge.radial_next;
    }
    let mut radial_refs = HashSet::new();
    for coedge in &radial_cycle {
        radial_refs.insert(*coedge);
    }
    if radial_refs != same_edge {
        return None;
    }

    let mut faces = BTreeSet::new();
    for coedge_ref in radial_cycle {
        let coedge = coedges.get(&coedge_ref)?;
        let mut loop_relations = topology.loop_coedges.iter().filter(|relation| {
            relation.owner_ref == coedge.owner_loop && relation.member_refs.contains(&coedge_ref)
        });
        let loop_relation = loop_relations.next()?;
        if loop_relations.next().is_some()
            || loop_relation
                .member_refs
                .iter()
                .filter(|member| **member == coedge_ref)
                .count()
                != 1
        {
            return None;
        }
        let mut face_relations = topology
            .face_loops
            .iter()
            .filter(|relation| relation.member_refs.contains(&coedge.owner_loop));
        let face_relation = face_relations.next()?;
        if face_relations.next().is_some()
            || face_relation
                .member_refs
                .iter()
                .filter(|member| **member == coedge.owner_loop)
                .count()
                != 1
        {
            return None;
        }
        faces.insert(face_relation.owner_ref);
    }

    let mut planes = Vec::new();
    for face in faces {
        let mut surface_bindings = topology
            .face_surfaces
            .iter()
            .filter(|binding| binding.entity == face);
        let surface = surface_bindings.next()?;
        if surface_bindings.next().is_some() {
            return None;
        }
        let mut surface_planes = topology
            .surface_planes
            .iter()
            .filter(|plane| plane.surface == surface.carrier);
        if let Some(plane) = surface_planes.next() {
            if surface_planes.next().is_some() {
                return None;
            }

            planes.push(HistoricalMirrorPlane {
                origin: plane.origin,
                normal: plane.normal,
            });
        }
    }
    let [first, remaining @ ..] = planes.as_slice() else {
        return None;
    };
    remaining
        .iter()
        .all(|candidate| mirror_planes_coincident(first, candidate))
        .then_some(first.clone())
}

/// Each history paired with its own identity index over `local_ids`.
pub(super) fn per_history_identities<'a>(
    histories: &'a [AsmHistory],
    local_ids: &[u64],
) -> Vec<(&'a AsmHistory, HistoricalIdentityIndex)> {
    Schedule::at_once(cadmpeg_core::parallelism()).map(histories.len(), |i| {
        let history = &histories[i];
        (
            history,
            HistoricalIdentityIndex::build([history], local_ids.iter().copied()),
        )
    })
}

pub(super) fn entity_selection_face_candidates(
    local_id: u64,
    histories: &[(&AsmHistory, HistoricalIdentityIndex)],
) -> Vec<crate::records::topology::entity_selection::DesignEntitySelectionFaceCandidate> {
    let refs = histories
        .iter()
        .map(|(history, index)| (*history, index))
        .collect::<Vec<_>>();
    entity_selection_face_candidates_from_refs(local_id, &refs, |_, history, index, identity| {
        let topology = history.topology(history.states().get(index)?)?;
        unique_identity_face(identity, &topology)
    })
}

/// The kind, entity, and state ids that `local_id` names in `identities`, and
/// the index of the one member state of `history` with each state id.
fn identity_states(
    identities: &HistoricalIdentityIndex,
    local_id: u64,
) -> Option<(AsmHistoricalEntityKind, i64, Vec<i64>, Vec<usize>)> {
    let (kind, entity_ref, state_ids) = identities.selection_identity_kind(local_id)?;
    let indexes = state_ids
        .iter()
        .map(|id| identities.state_positions.get(id).copied())
        .collect::<Option<Vec<_>>>()?;
    Some((kind, entity_ref, state_ids, indexes))
}

/// The face that the historical entity `identity` names in `topology`, when
/// it names exactly one.
fn unique_identity_face(
    (kind, entity_ref): (AsmHistoricalEntityKind, i64),
    topology: &AsmHistoricalTopology,
) -> Option<i64> {
    if kind == AsmHistoricalEntityKind::Face {
        return Some(entity_ref);
    }
    let mut faces = historical_identity_faces(kind, entity_ref, topology).into_iter();
    let face = faces.next()?;
    faces.next().is_none().then_some(face)
}

#[cfg(test)]
fn identity_faces(
    topology: &AsmHistoricalTopology,
    queries: &FastSet<(AsmHistoricalEntityKind, i64)>,
    mut emit: impl FnMut(AsmHistoricalEntityKind, i64, i64),
) {
    use AsmHistoricalEntityKind::{Coedge, Face, Loop, Pcurve, Surface};
    fn link(index: &mut FastMap<i64, Option<i64>>, key: i64, face: Option<i64>) {
        index
            .entry(key)
            .and_modify(|previous| {
                if *previous != face {
                    *previous = None;
                }
            })
            .or_insert(face);
    }
    let scans = queries
        .iter()
        .filter(|(kind, _)| matches!(kind, Loop | Coedge | Surface | Pcurve))
        .count();
    if scans < 8 {
        for &key in queries {
            if let Some(face) = unique_identity_face(key, topology) {
                emit(key.0, key.1, face);
            }
        }
        return;
    }
    let mut loops = FastMap::default();
    let mut coedges = FastMap::default();
    let mut pcurves = FastMap::default();
    let mut surfaces = FastMap::default();
    let needs = |kind| queries.iter().any(|&(k, _)| k == kind);
    if needs(Surface) {
        for row in &topology.face_surfaces {
            link(&mut surfaces, row.carrier, Some(row.entity));
        }
    }
    if needs(Loop) || needs(Coedge) || needs(Pcurve) {
        for row in &topology.face_loops {
            for &member in &row.member_refs {
                link(&mut loops, member, Some(row.owner_ref));
            }
        }
    }
    if needs(Coedge) || needs(Pcurve) {
        for row in &topology.loop_coedges {
            if let Some(&face) = loops.get(&row.owner_ref) {
                for &member in &row.member_refs {
                    link(&mut coedges, member, face);
                }
            }
        }
    }
    if needs(Pcurve) {
        for row in &topology.coedge_pcurves {
            if let (Some(key), Some(&face)) = (row.carrier, coedges.get(&row.entity)) {
                link(&mut pcurves, key, face);
            }
        }
    }
    for &(kind, key) in queries {
        let face = match kind {
            Face => Some(key),
            Surface => surfaces.get(&key).copied().flatten(),
            Loop => loops.get(&key).copied().flatten(),
            Coedge => coedges.get(&key).copied().flatten(),
            Pcurve => pcurves.get(&key).copied().flatten(),
            _ => None,
        };
        if let Some(face) = face {
            emit(kind, key, face);
        }
    }
}

/// The faces that historical entities name in member states, read for a set
/// of identities in one pass over the states of each history.
type FaceLookup = FastMap<(usize, AsmHistoricalEntityKind, i64), i64>;
struct StateFaces(Vec<FaceLookup>);

impl StateFaces {
    fn new(
        histories: &[(&AsmHistory, &HistoricalIdentityIndex)],
        local_ids: impl IntoIterator<Item = u64>,
    ) -> Self {
        let local_ids = local_ids.into_iter().collect::<BTreeSet<_>>();
        let schedule = Schedule::at_once(cadmpeg_core::parallelism());
        Self(schedule.map(histories.len(), |ordinal| {
            let (history, identities) = histories[ordinal];
            let mut queries = FastMap::<usize, FastSet<(AsmHistoricalEntityKind, i64)>>::default();
            for &local_id in &local_ids {
                if let Some((kind, entity_ref, _, indexes)) = identity_states(identities, local_id)
                {
                    for index in indexes {
                        queries.entry(index).or_default().insert((kind, entity_ref));
                    }
                }
            }
            Self::collect_history_faces(history, &queries)
        }))
    }

    fn collect_history_faces(
        history: &AsmHistory,
        queries: &FastMap<usize, FastSet<(AsmHistoricalEntityKind, i64)>>,
    ) -> FaceLookup {
        let mut faces = FaceLookup::default();
        if queries.is_empty() {
            return faces;
        }
        let wanted = queries.keys().copied().collect::<BTreeSet<_>>();
        history.visit_face_carriers(&wanted, |index, carriers| {
            if let Some(carriers) = carriers {
                for &(kind, entity) in &queries[&index] {
                    if let Some(face) = carriers.face_of(kind, entity) {
                        faces.insert((index, kind, entity), face);
                    }
                }
            }
        });
        faces
    }

    #[cfg(test)]
    fn collect_history_faces_serial(
        history: &AsmHistory,
        queries: &FastMap<usize, FastSet<(AsmHistoricalEntityKind, i64)>>,
    ) -> FaceLookup {
        let mut faces = FaceLookup::default();
        let wanted = queries.keys().copied().collect::<BTreeSet<_>>();
        history.visit_topologies(&wanted, |index, topology| {
            if let Some(topology) = topology {
                identity_faces(topology, &queries[&index], |kind, entity, face| {
                    faces.insert((index, kind, entity), face);
                });
            }
        });
        faces
    }

    fn face(
        &self,
        ordinal: usize,
        index: usize,
        (kind, entity_ref): (AsmHistoricalEntityKind, i64),
    ) -> Option<i64> {
        self.0
            .get(ordinal)?
            .get(&(index, kind, entity_ref))
            .copied()
    }
}

/// The face candidates of `local_id` in each history, where `state_face`
/// gives the face that a historical entity names in the member state at an
/// index of the history at an ordinal of `histories`.
fn entity_selection_face_candidates_from_refs(
    local_id: u64,
    histories: &[(&AsmHistory, &HistoricalIdentityIndex)],
    mut state_face: impl FnMut(usize, &AsmHistory, usize, (AsmHistoricalEntityKind, i64)) -> Option<i64>,
) -> Vec<crate::records::topology::entity_selection::DesignEntitySelectionFaceCandidate> {
    use crate::records::topology::entity_selection::DesignEntitySelectionFaceCandidate;

    let mut candidates = Vec::new();
    'histories: for (ordinal, (history, identities)) in histories.iter().enumerate() {
        let Some((kind, entity_ref, state_ids, indexes)) = identity_states(identities, local_id)
        else {
            continue;
        };
        let mut face_slot = None;
        for index in indexes {
            let Some(state_face) = state_face(ordinal, history, index, (kind, entity_ref)) else {
                continue 'histories;
            };
            if face_slot.is_some_and(|face| face != state_face) {
                continue 'histories;
            }
            face_slot = Some(state_face);
        }
        let Some(face_slot) = face_slot else {
            continue;
        };
        let history_id = history.id.clone();

        candidates.push(DesignEntitySelectionFaceCandidate {
            history_id,
            historical: crate::records::topology::fillet::HistoricalBinding {
                kind,
                entity_ref,
                state_ids,
            },
            face_slot,
        });
    }
    candidates
}

pub(super) fn entity_selection_edge_candidates(
    identities: impl IntoIterator<Item = (u32, u64)>,
    previous_state_id: i64,
    history_identities: &HistoricalIdentityIndex,
    topology: &AsmHistoricalTopology,
) -> Vec<crate::records::topology::entity_selection::DesignEntitySelectionEdgeCandidate> {
    use crate::records::topology::entity_selection::DesignEntitySelectionEdgeCandidate;

    let mut candidates = Vec::new();
    for (identity_ordinal, local_id) in identities {
        let Some((kind, entity_ref, states)) = history_identities.selection_identity_kind(local_id)
        else {
            continue;
        };
        if !states.contains(&previous_state_id) {
            continue;
        }
        let edge_slots = historical_identity_edges(kind, entity_ref, topology)
            .into_iter()
            .collect::<Vec<_>>();
        if edge_slots.is_empty() {
            continue;
        }

        candidates.push(DesignEntitySelectionEdgeCandidate {
            identity_ordinal,
            local_id,
            historical_entity_kind: kind,
            historical_entity_ref: entity_ref,
            edge_slots,
        });
    }
    candidates
}

pub(super) fn unique_entity_selection_edge(
    candidates: &[crate::records::topology::entity_selection::DesignEntitySelectionEdgeCandidate],
) -> Option<i64> {
    let first = candidates.first()?;
    let mut unique = None;
    for edge in &first.edge_slots {
        if candidates[1..]
            .iter()
            .all(|candidate| candidate.edge_slots.contains(edge))
        {
            if unique.is_some_and(|prior| prior != *edge) {
                return None;
            }
            unique = Some(*edge);
        }
    }
    unique
}

pub(super) struct EdgeTreatmentTransitionCandidates {
    radii: Vec<crate::records::topology::edge_identity::DesignEdgeTreatmentRadiusCandidate>,
    treatment_edges: Vec<i64>,
    deleted_edges: Vec<i64>,
}

pub(super) struct EdgeIdentityUpdate {
    position: usize,
    treatment_radius_candidates:
        Vec<crate::records::topology::edge_identity::DesignEdgeTreatmentRadiusCandidate>,
    transition_edge_candidates: Vec<i64>,
    resolved_edge_slot: Option<i64>,
    resolution_identity_id: Option<String>,
}

pub(super) struct EdgeIdentityJob<'a> {
    position: usize,
    scope: &'a crate::records::feature::scope::DesignParameterScope,
    pub(super) current_state_id: Option<i64>,
}

pub(super) struct EdgeIdentityPlan<'a> {
    snapshot: &'a [DesignEdgeIdentityOperand],
    lineage_scopes: &'a HashSet<String>,
    compact_group_counts: FastMap<(&'a str, u32, u32), Option<usize>>,
}

pub(super) type PreparedEdgeIdentityHistory<'a> = (
    EdgeIdentityPlan<'a>,
    Vec<(usize, usize, EdgeIdentityJob<'a>)>,
);

pub(super) fn prepare_edge_identity_history<'a>(
    operands: &'a mut [DesignEdgeIdentityOperand],
    scopes: &'a [crate::records::feature::scope::DesignParameterScope],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
    lineage_scopes: &'a HashSet<String>,
) -> Option<PreparedEdgeIdentityHistory<'a>> {
    if projection_was_finalized(histories) || operands.is_empty() {
        return None;
    }
    let scopes_by_key = super::binding_histories::scope_index(scopes);
    let local_ids = operands
        .iter()
        .map(|operand| operand.local_id)
        .collect::<Vec<_>>();
    let history_identities = HistoricalIdentityIndex::build(histories, local_ids.iter().copied());
    let multi_history = histories.len() > 1;
    let mut history_indices = FastMap::default();
    for (index, history) in histories.iter().enumerate() {
        history_indices
            .entry(history.id.as_str())
            .and_modify(|slot| *slot = None)
            .or_insert(Some(index));
    }
    let mut pre_entries = Vec::with_capacity(operands.len());
    let mut distinct_histories = FastSet::default();
    for (position, operand) in operands.iter_mut().enumerate() {
        operand.historical = None;
        operand.treatment_radius_candidates.clear();
        operand.transition_edge_candidates.clear();
        operand.resolved_edge_slots.clear();
        operand.resolved_edge_slot = None;
        operand.resolution_identity_id = None;
        let Some(stream) = crate::ids::native_stream(&operand.id) else {
            continue;
        };
        let Some(scope) = scopes_by_key
            .get(&(Some(stream), operand.scope_record_index))
            .copied()
            .flatten()
        else {
            continue;
        };
        let Some(previous_state_id) = scope.previous_history_state_id() else {
            continue;
        };
        let current_state_id = scope.history_state_id();
        let bound_history = scope_histories
            .get(&scope.id)
            .and_then(|id| history_indices.get(id.as_str()))
            .copied()
            .flatten();
        if multi_history {
            if let Some(history_index) = bound_history {
                distinct_histories.insert(history_index);
            }
        }
        pre_entries.push((
            position,
            operand.local_id,
            scope,
            previous_state_id,
            current_state_id,
            bound_history,
        ));
    }
    let identities_by_history: FastMap<usize, HistoricalIdentityIndex> =
        if multi_history && !distinct_histories.is_empty() {
            let mut indices: Vec<usize> = distinct_histories.into_iter().collect();
            indices.sort_unstable();
            Schedule::at_once(cadmpeg_core::parallelism())
                .map(indices.len(), |i| {
                    let history_index = indices[i];
                    (
                        history_index,
                        HistoricalIdentityIndex::build(
                            std::slice::from_ref(&histories[history_index]),
                            local_ids.iter().copied(),
                        ),
                    )
                })
                .into_iter()
                .collect()
        } else {
            FastMap::default()
        };
    let mut jobs = Vec::new();
    for (position, local_id, scope, previous_state_id, current_state_id, bound_history) in
        pre_entries
    {
        let scoped_identities = bound_history
            .filter(|_| multi_history)
            .and_then(|history_index| identities_by_history.get(&history_index))
            .unwrap_or(&history_identities);
        // The nested recipe record follows the tail marker, or takes its index
        // when the marker is a separate record.
        let nested_recipe_index = local_id
            .checked_sub(u64::from(operands[position].record_index()))
            .is_some_and(|delta| matches!(delta, 2 | 3));
        if !nested_recipe_index && !lineage_scopes.contains(&scope.id) {
            if let Some((kind, entity_ref, states)) =
                scoped_identities.selection_identity_kind(local_id)
            {
                operands[position].historical =
                    Some(crate::records::topology::fillet::HistoricalBinding {
                        kind,
                        entity_ref,
                        state_ids: states,
                    });
            }
        }
        let Some((history_index, history)) = bound_history
            .and_then(|history_index| Some((history_index, histories.get(history_index)?)))
        else {
            continue;
        };
        let mut previous_states = history
            .states()
            .iter()
            .enumerate()
            .filter(|(_, state)| state.state_id == previous_state_id);
        let Some((previous_index, _)) = previous_states.next() else {
            continue;
        };
        if previous_states.next().is_some() {
            continue;
        }
        jobs.push((
            history_index,
            previous_index,
            EdgeIdentityJob {
                position,
                scope,
                current_state_id,
            },
        ));
    }
    let snapshot: &[DesignEdgeIdentityOperand] = operands;
    let mut compact_group_counts = FastMap::<(&str, u32, u32), Option<usize>>::default();
    for operand in snapshot {
        let Some(stream) = crate::ids::native_stream(&operand.id) else {
            continue;
        };
        let key = (
            stream,
            operand.scope_record_index,
            operand.group_record_index,
        );
        compact_group_counts
            .entry(key)
            .and_modify(|count| {
                *count = count.and_then(|count| operand.layout().is_compact().then_some(count + 1));
            })
            .or_insert(operand.layout().is_compact().then_some(1));
    }
    Some((
        EdgeIdentityPlan {
            snapshot,
            lineage_scopes,
            compact_group_counts,
        },
        jobs,
    ))
}

impl EdgeIdentityPlan<'_> {
    pub(super) fn visit<'a>(
        &self,
        histories: &'a [AsmHistory],
        (history_index, previous_index): (usize, usize),
        topology: &'a AsmHistoricalTopology,
        group: Vec<EdgeIdentityJob<'_>>,
        (stepped_by_state, held, treatment_cache): (
            &'a FastMap<usize, Option<Box<AsmHistoricalTopology>>>,
            &'a crate::history_records::HeldTopologies<'a>,
            &mut super::treatment_index::TreatmentCache<'a>,
        ),
        updates: &mut Vec<EdgeIdentityUpdate>,
    ) {
        let Some(history) = histories.get(history_index) else {
            return;
        };
        let Some(previous_state) = history.states().get(previous_index) else {
            return;
        };
        let previous_state_id = previous_state.state_id;
        let mut treatment_candidates_by_current =
            FastMap::<i64, Option<EdgeTreatmentTransitionCandidates>>::default();
        for EdgeIdentityJob {
            position,
            scope,
            current_state_id,
        } in group
        {
            let Some(operand) = self.snapshot.get(position) else {
                continue;
            };
            let Some(stream) = crate::ids::native_stream(&operand.id) else {
                continue;
            };
            let mut treatment_radius_candidates = Vec::new();
            let mut transition_edge_candidates = Vec::new();
            if let Some(current_state_id) = current_state_id {
                let cached = treatment_candidates_by_current
                    .entry(current_state_id)
                    .or_insert_with(|| {
                        let mut current_states = history
                            .states()
                            .iter()
                            .enumerate()
                            .filter(|(_, state)| state.state_id == current_state_id);
                        let (current_index, current_state) = current_states.next()?;
                        if current_states.next().is_some()
                            || !history_state_reaches(history, current_state, previous_state_id)
                        {
                            return None;
                        }
                        let direct_transition = current_state
                            .transition
                            .as_ref()
                            .filter(|t| t.previous_state_id == Some(previous_state_id));
                        let stepped_ref = stepped_by_state
                            .get(&current_index)
                            .and_then(Option::as_deref);
                        let result = if let Some(next) = stepped_ref {
                            next
                        } else {
                            held.topology(history, current_state)?
                        };
                        let (inserted_faces, deleted_edges) =
                            match (stepped_ref.is_some(), direct_transition) {
                                (true, Some(transition)) => (
                                    transition.topology.faces.inserted.clone(),
                                    transition.topology.edges.deleted.clone(),
                                ),
                                _ => {
                                    let mut preceding_faces = FastSet::default();
                                    for face in &topology.faces {
                                        preceding_faces.insert(*face);
                                    }
                                    let inserted_faces = result
                                        .faces
                                        .iter()
                                        .copied()
                                        .filter(|face| !preceding_faces.contains(face))
                                        .collect::<Vec<_>>();
                                    let mut result_edges = FastSet::default();
                                    for edge in &result.edges {
                                        result_edges.insert(*edge);
                                    }
                                    let deleted_edges = topology
                                        .edges
                                        .iter()
                                        .copied()
                                        .filter(|edge| !result_edges.contains(edge))
                                        .collect::<Vec<_>>();
                                    (inserted_faces, deleted_edges)
                                }
                            };
                        let (radii, treatment_edges) = treatment_edge_candidates(
                            None,
                            &inserted_faces,
                            result,
                            topology,
                            &deleted_edges,
                            treatment_cache,
                        );
                        Some(EdgeTreatmentTransitionCandidates {
                            radii,
                            treatment_edges,
                            deleted_edges,
                        })
                    });
                if let Some(candidates) = cached.as_ref() {
                    treatment_radius_candidates.clone_from(&candidates.radii);
                    let mut treatment_edges = candidates.treatment_edges.clone();
                    // The geometric chain is transition-scoped. The deleted-
                    // set fallback is group-scoped because its proof depends
                    // on this operand group's compact member count.
                    if self.lineage_scopes.contains(&scope.id) {
                        if treatment_edges.len() != 1 {
                            treatment_edges.clear();
                            treatment_radius_candidates.clear();
                        }
                    } else if treatment_edges.is_empty() {
                        let is_edge_treatment = matches!(
                            crate::design::design_feature_family(&scope.kind()),
                            Some(
                                crate::design::DesignFeatureFamily::Fillet
                                    | crate::design::DesignFeatureFamily::Chamfer
                            )
                        );
                        let compact_member_count = self
                            .compact_group_counts
                            .get(&(
                                stream,
                                operand.scope_record_index,
                                operand.group_record_index,
                            ))
                            .copied()
                            .flatten();
                        treatment_edges = complete_compact_edge_treatment_deletions(
                            is_edge_treatment,
                            compact_member_count,
                            &candidates.deleted_edges,
                        );
                    }
                    transition_edge_candidates = treatment_edges;
                }
            }
            let mut resolved_edge_slot = None;
            let mut resolution_identity_id = None;
            if !self.lineage_scopes.contains(&scope.id) {
                let deleted_in_transition = current_state_id.and_then(|current_state_id| {
                    treatment_candidates_by_current
                        .get(&current_state_id)
                        .and_then(Option::as_ref)
                        .map(|candidates| candidates.deleted_edges.as_slice())
                });
                let direct = operand
                    .historical
                    .as_ref()
                    .filter(|binding| binding.state_ids.contains(&previous_state_id))
                    .and_then(|binding| {
                        historical_identity_edge(binding.kind, binding.entity_ref, topology)
                    })
                    .filter(|edge| {
                        deleted_in_transition.is_none_or(|deleted| deleted.contains(edge))
                    });
                if let Some(edge) = direct {
                    resolved_edge_slot = Some(edge);
                    resolution_identity_id = Some(operand.id.clone());
                }
            }
            updates.push(EdgeIdentityUpdate {
                position,
                treatment_radius_candidates,
                transition_edge_candidates,
                resolved_edge_slot,
                resolution_identity_id,
            });
        }
    }
}

pub(super) fn apply_edge_identity_updates(
    operands: &mut [DesignEdgeIdentityOperand],
    batches: Vec<Vec<EdgeIdentityUpdate>>,
) {
    for batch in batches {
        for update in batch {
            if let Some(operand) = operands.get_mut(update.position) {
                operand.treatment_radius_candidates = update.treatment_radius_candidates;
                operand.transition_edge_candidates = update.transition_edge_candidates;
                operand.resolved_edge_slot = update.resolved_edge_slot;
                operand.resolution_identity_id = update.resolution_identity_id;
            }
        }
    }
}

pub(crate) fn bind_edge_identity_history(
    operands: &mut [DesignEdgeIdentityOperand],
    _identities: &[crate::records::topology::construction::DesignConstructionOperandIdentity],
    scopes: &[crate::records::feature::scope::DesignParameterScope],
    histories: super::binding_histories::BindingHistories<'_>,
    scope_histories: &HashMap<String, String>,
    lineage_scopes: &HashSet<String>,
) {
    let Some((plan, jobs)) = prepare_edge_identity_history(
        operands,
        scopes,
        histories.get(),
        scope_histories,
        lineage_scopes,
    ) else {
        return;
    };
    let batches = super::binding_histories::visit_histories_with_topology(
        histories,
        jobs,
        true,
        |histories, history_index, previous_index, topology, group, updates| {
            let held = crate::history_records::HeldTopologies::new(histories);
            let mut stepped_by_state = FastMap::default();
            if let Some(history) = histories.get(history_index) {
                if let Some(previous_state) = history.states().get(previous_index) {
                    let previous_state_id = previous_state.state_id;
                    for job in &group {
                        if let Some(current_state_id) = job.current_state_id {
                            let mut matches = history
                                .states()
                                .iter()
                                .enumerate()
                                .filter(|(_, s)| s.state_id == current_state_id);
                            if let Some((idx, state)) = matches.next() {
                                if matches.next().is_none() && !stepped_by_state.contains_key(&idx)
                                {
                                    if let Some(transition) = state
                                        .transition
                                        .as_ref()
                                        .filter(|t| t.previous_state_id == Some(previous_state_id))
                                    {
                                        let mut next = topology.clone();
                                        let ok = transition
                                            .apply_topology_without_envelopes(&mut next)
                                            .is_ok()
                                            && (history.topology_scope
                                                != crate::history_records::AsmTopologyScope::Retained
                                                || next.has_retained_rows());
                                        stepped_by_state.insert(idx, ok.then(|| Box::new(next)));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            let mut treatment_cache = super::treatment_index::TreatmentCache::default();
            plan.visit(
                histories,
                (history_index, previous_index),
                topology,
                group,
                (&stepped_by_state, &held, &mut treatment_cache),
                updates,
            );
        },
    );
    apply_edge_identity_updates(operands, batches);
}

pub(super) fn complete_compact_edge_treatment_deletions(
    is_edge_treatment: bool,
    compact_member_count: Option<usize>,
    deleted_edges: &[i64],
) -> Vec<i64> {
    if is_edge_treatment
        && !deleted_edges.is_empty()
        && compact_member_count == Some(deleted_edges.len())
    {
        deleted_edges.to_vec()
    } else {
        Vec::new()
    }
}

/// Resolve a class-297 edge-treatment member whose persistent local identity
/// names the member's embedded bounded-face recipe. The rule selects every
/// coedge edge of every loop of the preceding face that the recipe's first
/// reference names, in the treatment transition edge set. When the first
/// reference names no unique preceding face, the rule selects the transition
/// edges on the recipe's exact preceding support face. A Chamfer member drops
/// each edge whose two adjacent faces meet with tangent continuity, and keeps
/// each edge whose continuity is undetermined with a loss.
pub(crate) fn bind_edge_identity_bounded_face_rules(
    operands: &mut [DesignEdgeIdentityOperand],
    face_operands: &[crate::records::topology::face::DesignFaceOperand],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    use crate::records::recipes::ConstructionRecipeKind;

    let mut losses = Vec::new();
    let mut bounded = std::collections::HashMap::new();
    for face in face_operands
        .iter()
        .filter(|face| face.recipe_kind == ConstructionRecipeKind::BoundedFace)
    {
        let key = (
            crate::ids::native_stream(&face.id),
            face.scope_record_index,
            face.group_record_index(),
            face.group_member_ordinal(),
            face.record_index(),
            face.class_tag.as_str(),
            u64::from(face.recipe_record_index()),
        );
        bounded
            .entry(key)
            .and_modify(|value| *value = None)
            .or_insert(Some(face));
    }
    for operand in operands {
        operand.resolved_edge_slots.clear();
        if operand.resolved_edge_slot.is_some() {
            continue;
        }
        let key = (
            crate::ids::native_stream(&operand.id),
            operand.scope_record_index,
            Some(operand.group_record_index),
            Some(operand.group_member_ordinal),
            operand.record_index(),
            operand.class_tag.as_str(),
            operand.local_id,
        );
        let Some(&Some(face)) = bounded.get(&key) else {
            continue;
        };
        let mut transition = HashSet::new();
        for edge in &operand.transition_edge_candidates {
            transition.insert(*edge);
        }
        if transition.is_empty() {
            continue;
        }
        let mut changed_face = None;
        let boundaries =
            match named_preceding_face_boundaries(&face.first_reference_support_contexts) {
                NamedFace::Unique(boundaries) => boundaries,
                NamedFace::Changed { boundaries, named } => {
                    changed_face = Some(named);
                    boundaries
                }
                NamedFace::Invalid => continue,
                NamedFace::NotUnique => {
                    let Some(boundaries) =
                        support_face_boundaries(&face.historical_support_contexts)
                    else {
                        continue;
                    };
                    boundaries
                }
            };
        let mut seen = HashSet::new();
        let mut resolved = Vec::new();
        for edge in boundaries
            .iter()
            .flat_map(|boundary| &boundary.loops)
            .flat_map(|loop_| loop_.boundary.coedges().map(|row| row.edge_slot))
        {
            if transition.contains(&edge)
                && !face.tangent_boundary_edge_slots.contains(&edge)
                && seen.insert(edge)
            {
                resolved.push(edge);
            }
        }
        let undetermined = resolved
            .iter()
            .filter(|edge| face.undetermined_continuity_edge_slots.contains(edge))
            .count();
        if undetermined != 0 {
            losses.push(
                crate::loss::F3dLossCode::HistoricalEdgeContinuityAssumedSharp.note(format!(
                    "Chamfer face member {} keeps {undetermined} loop edge(s) of its face with the assumption that the edge is sharp, because the preceding topology does not give the continuity of the two faces at the edge.",
                    operand.id
                )),
            );
        }
        if let (Some(named), Some(boundary)) = (changed_face, boundaries.first()) {
            if !resolved.is_empty() {
                losses.push(
                    crate::loss::F3dLossCode::HistoricalEdgeFaceMemberChangedFaceAssumed.note(format!(
                        "Face member {} selects the loop edges of preceding face {}, with the assumption that the member names the one face that the transition changes among the {named} faces that its first recipe reference names.",
                        operand.id, boundary.face_slot
                    )),
                );
            }
        }
        operand.resolved_edge_slots = resolved;
        if !operand.resolved_edge_slots.is_empty() {
            operand.resolution_identity_id = Some(face.id.clone());
        }
    }
    losses
}

/// The preceding face that the first recipe reference of a bounded-face
/// edge-treatment member names.
enum NamedFace<'a> {
    /// The reference names one preceding face, and these are its boundaries.
    Unique(&'a [crate::records::topology::historical_context::DesignHistoricalFaceBoundaryContext]),
    /// The reference names `named` preceding faces, the transition changes
    /// exactly one of them, and these are its boundaries.
    Changed {
        boundaries:
            &'a [crate::records::topology::historical_context::DesignHistoricalFaceBoundaryContext],
        named: usize,
    },
    /// The reference names one preceding face without a complete boundary.
    Invalid,
    /// The reference names zero or several preceding faces.
    NotUnique,
}

fn named_preceding_face_boundaries(
    contexts: &[crate::records::topology::historical_context::DesignHistoricalFaceSupportContext],
) -> NamedFace<'_> {
    let faces = contexts
        .iter()
        .flat_map(|context| &context.preceding_face_slots)
        .copied()
        .collect::<BTreeSet<_>>();
    let face_slot = match faces.iter().copied().collect::<Vec<_>>().as_slice() {
        [] => return NamedFace::NotUnique,
        [face_slot] => *face_slot,
        _ => {
            let changed = contexts
                .iter()
                .flat_map(|context| &context.changed_preceding_face_slots)
                .copied()
                .filter(|face| faces.contains(face))
                .collect::<BTreeSet<_>>();
            let mut changed = changed.into_iter();
            let (Some(face_slot), None) = (changed.next(), changed.next()) else {
                return NamedFace::NotUnique;
            };
            return match complete_face_boundary(contexts, face_slot) {
                Some(boundary) => NamedFace::Changed {
                    boundaries: std::slice::from_ref(boundary),
                    named: faces.len(),
                },
                None => NamedFace::NotUnique,
            };
        }
    };
    match complete_face_boundary(contexts, face_slot) {
        Some(boundary) => NamedFace::Unique(std::slice::from_ref(boundary)),
        None => NamedFace::Invalid,
    }
}

/// The boundary of `face_slot` that `contexts` store, when every loop of it
/// has a coedge.
fn complete_face_boundary(
    contexts: &[crate::records::topology::historical_context::DesignHistoricalFaceSupportContext],
    face_slot: i64,
) -> Option<&crate::records::topology::historical_context::DesignHistoricalFaceBoundaryContext> {
    let boundary = contexts
        .iter()
        .flat_map(|context| &context.preceding_face_boundaries)
        .find(|boundary| boundary.face_slot == face_slot)?;
    (!boundary.loops.is_empty()
        && boundary
            .loops
            .iter()
            .all(|loop_| loop_.boundary.coedges().next().is_some()))
    .then_some(boundary)
}

fn support_face_boundaries(
    contexts: &[crate::records::topology::historical_context::DesignHistoricalFaceSupportContext],
) -> Option<&[crate::records::topology::historical_context::DesignHistoricalFaceBoundaryContext]> {
    let [support] = contexts else {
        return None;
    };
    let mut unique_faces = HashSet::new();
    for face in &support.preceding_face_slots {
        unique_faces.insert(*face);
    }
    if support.preceding_face_slots.is_empty()
        || support.changed_preceding_face_slots != support.preceding_face_slots
        || support.preceding_face_boundaries.len() != support.preceding_face_slots.len()
        || unique_faces.len() != support.preceding_face_slots.len()
        || support.preceding_face_boundaries.iter().any(|boundary| {
            support
                .preceding_face_boundaries
                .iter()
                .filter(|candidate| candidate.face_slot == boundary.face_slot)
                .count()
                != 1
                || !support.preceding_face_slots.contains(&boundary.face_slot)
                || boundary
                    .loops
                    .iter()
                    .any(|loop_| loop_.boundary.coedges().next().is_none())
        })
    {
        return None;
    }
    Some(&support.preceding_face_boundaries)
}

pub(super) fn historical_identity_edge(
    kind: AsmHistoricalEntityKind,
    entity_ref: i64,
    topology: &AsmHistoricalTopology,
) -> Option<i64> {
    let candidates = historical_identity_edges(kind, entity_ref, topology);
    let mut candidates = candidates.into_iter();
    let edge = candidates.next()?;
    candidates.next().is_none().then_some(edge)
}

fn historical_identity_edges(
    kind: AsmHistoricalEntityKind,
    entity_ref: i64,
    topology: &AsmHistoricalTopology,
) -> BTreeSet<i64> {
    let mut candidates = BTreeSet::new();
    match kind {
        AsmHistoricalEntityKind::Edge => {
            if topology.edges.contains(&entity_ref) {
                candidates.insert(entity_ref);
            }
        }
        AsmHistoricalEntityKind::Coedge => {
            for edge in topology
                .coedge_topology
                .iter()
                .filter(|coedge| coedge.coedge == entity_ref)
                .map(|coedge| coedge.edge)
            {
                candidates.insert(edge);
            }
        }
        AsmHistoricalEntityKind::Pcurve => {
            let mut coedges = HashSet::new();
            for coedge in topology
                .coedge_pcurves
                .iter()
                .filter(|binding| binding.carrier == Some(entity_ref))
                .map(|binding| binding.entity)
            {
                coedges.insert(coedge);
            }
            for edge in topology
                .coedge_topology
                .iter()
                .filter(|coedge| coedges.contains(&coedge.coedge))
                .map(|coedge| coedge.edge)
            {
                candidates.insert(edge);
            }
        }
        AsmHistoricalEntityKind::Curve => {
            for edge in topology
                .edge_curves
                .iter()
                .filter(|binding| binding.carrier == Some(entity_ref))
                .map(|binding| binding.entity)
            {
                candidates.insert(edge);
            }
        }
        AsmHistoricalEntityKind::Vertex | AsmHistoricalEntityKind::Point => {
            let mut vertices = HashSet::new();
            if kind == AsmHistoricalEntityKind::Vertex {
                vertices.insert(entity_ref);
            } else {
                for vertex in topology
                    .vertex_points
                    .iter()
                    .filter(|binding| binding.carrier == entity_ref)
                    .map(|binding| binding.entity)
                {
                    vertices.insert(vertex);
                }
            }
            for edge in topology
                .edge_vertices
                .iter()
                .filter(|edge| {
                    vertices.contains(&edge.start_vertex) || vertices.contains(&edge.end_vertex)
                })
                .map(|edge| edge.edge)
            {
                candidates.insert(edge);
            }
        }
        AsmHistoricalEntityKind::Body
        | AsmHistoricalEntityKind::Region
        | AsmHistoricalEntityKind::Shell
        | AsmHistoricalEntityKind::Face
        | AsmHistoricalEntityKind::Loop
        | AsmHistoricalEntityKind::Surface => {}
    }
    candidates
}

/// Refs of historical entities, in a set with the fast deterministic hasher.
type HistoricalRefs = HashSet<i64, cadmpeg_ir::index::FastBuildHasher>;

fn historical_identity_faces(
    kind: AsmHistoricalEntityKind,
    entity_ref: i64,
    topology: &AsmHistoricalTopology,
) -> HistoricalRefs {
    let mut carriers = HistoricalRefs::default();
    match kind {
        AsmHistoricalEntityKind::Face => {
            carriers.insert(entity_ref);
            return carriers;
        }
        AsmHistoricalEntityKind::Loop => {
            carriers.insert(entity_ref);
        }
        AsmHistoricalEntityKind::Coedge => {
            for loop_slot in topology
                .loop_coedges
                .iter()
                .filter(|relation| relation.member_refs.contains(&entity_ref))
                .map(|relation| relation.owner_ref)
            {
                carriers.insert(loop_slot);
            }
        }
        AsmHistoricalEntityKind::Pcurve => {
            let mut coedges = HistoricalRefs::default();
            for coedge in topology
                .coedge_pcurves
                .iter()
                .filter(|binding| binding.carrier == Some(entity_ref))
                .map(|binding| binding.entity)
            {
                coedges.insert(coedge);
            }
            for loop_slot in topology
                .loop_coedges
                .iter()
                .filter(|relation| {
                    relation
                        .member_refs
                        .iter()
                        .any(|coedge| coedges.contains(coedge))
                })
                .map(|relation| relation.owner_ref)
            {
                carriers.insert(loop_slot);
            }
        }
        AsmHistoricalEntityKind::Surface => {
            for face in topology
                .face_surfaces
                .iter()
                .filter(|binding| binding.carrier == entity_ref)
                .map(|binding| binding.entity)
            {
                carriers.insert(face);
            }
            return carriers;
        }
        AsmHistoricalEntityKind::Body
        | AsmHistoricalEntityKind::Region
        | AsmHistoricalEntityKind::Shell
        | AsmHistoricalEntityKind::Edge
        | AsmHistoricalEntityKind::Vertex
        | AsmHistoricalEntityKind::Point
        | AsmHistoricalEntityKind::Curve => return HistoricalRefs::default(),
    }
    let mut faces = HistoricalRefs::default();
    for face in topology
        .face_loops
        .iter()
        .filter(|relation| {
            relation
                .member_refs
                .iter()
                .any(|loop_slot| carriers.contains(loop_slot))
        })
        .map(|relation| relation.owner_ref)
    {
        faces.insert(face);
    }
    faces
}

#[cfg(test)]
mod tests;
