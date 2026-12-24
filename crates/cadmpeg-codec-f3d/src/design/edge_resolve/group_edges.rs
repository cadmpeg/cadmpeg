// SPDX-License-Identifier: Apache-2.0
//! The edges that an operand group selects in the state before its feature.

use super::{
    edge_flange_edges, edge_group_assignment_candidates, edge_operand_reference_edge_sets,
    fillet_scope_groups, hem_edges, native_stream, resolved_edge_operand, surface_patch_edges,
    treatment_group, DesignConstructionOperandGroup, DesignEdgeIdentityOperand, DesignEdgeOperand,
    DesignParameterScope, EdgeAssignmentCandidates, EdgeTreatmentInputs, ScopeTreatmentGroup,
    ScopeTreatmentInputs,
};
use crate::design::treatment_sets::{self, Bevel, Law, Scalar};
use crate::history_records::states::{
    effective_scope_previous_history_state_id, histories_of_scope,
};
use crate::history_records::AsmHistory;
use crate::records::feature::scope::DesignScopePayload;
use crate::records::feature::work_geometry::DesignEdgeTreatmentVertexOperand;
use crate::records::parameters::{DesignParameter, DesignParameterOwner};
use crate::records::topology::construction::{
    DesignGroupEntity, DesignGroupSelection, DesignMemberEvidence, DesignUnresolvedMember,
    DesignUnresolvedMemberReason,
};
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::fillet::DesignFilletRadiusGroup;
use crate::records::topology::historical_context::AsmFaceBoundary;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::ids::EdgeId;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeSet, HashMap, HashSet};

const MM_PER_CM: f64 = 10.0;

/// The edges that an operand group selects.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum GroupEdges {
    /// The records show none.
    Unread,
    /// The records name edges that no state is known to hold.
    Unresolved,
    /// Edges of the current geometry.
    Current(Vec<EdgeId>),
    /// Distinct edges of a history state.
    State {
        state_id: i64,
        slots: Vec<i64>,
        /// The operand records whose edges are not among them.
        unresolved: Vec<String>,
        /// Whether the reading assumes what the records do not show.
        inferred: bool,
    },
}

impl GroupEdges {
    /// The edges `slots` of the state, where there are any and they differ.
    pub(crate) fn state(state_id: i64, slots: impl IntoIterator<Item = i64>) -> Self {
        let slots = slots.into_iter().collect::<Vec<_>>();
        let distinct = slots.iter().collect::<BTreeSet<_>>();
        if slots.is_empty() || distinct.len() != slots.len() {
            return Self::Unread;
        }
        Self::State {
            state_id,
            slots,
            unresolved: Vec::new(),
            inferred: false,
        }
    }

    /// The state and the edges of a selection that leaves no operand out.
    pub(crate) fn complete(&self) -> Option<(i64, &[i64])> {
        match self {
            Self::State {
                state_id,
                slots,
                unresolved,
                ..
            } if unresolved.is_empty() => Some((*state_id, slots)),
            _ => None,
        }
    }

    /// The same edges, read under an assumption.
    pub(crate) fn assumed(mut self) -> Self {
        if let Self::State { inferred, .. } = &mut self {
            *inferred = true;
        }
        self
    }
}

/// The edges of the groups of one fillet or chamfer.
#[derive(Clone)]
pub(crate) struct Treatment<'a> {
    pub(crate) scope: &'a DesignParameterScope,
    pub(crate) feature: FeatureId,
    pub(crate) fillet: bool,
    pub(crate) sets: Vec<TreatmentSet<'a>>,
}

/// One set of a fillet or a chamfer.
#[derive(Clone)]
pub(crate) struct TreatmentSet<'a> {
    pub(crate) group: Option<&'a DesignConstructionOperandGroup>,
    pub(crate) edges: GroupEdges,
    pub(crate) size: TreatmentSize,
}

/// The size of a set that a blend or a bevel shows, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TreatmentSize {
    Radius(f64),
    Setbacks([f64; 2]),
    /// Another form, or a size that is not read.
    Other,
}

/// The records that name the edges of operand groups.
#[derive(Clone, Copy)]
pub(crate) struct Sources<'a> {
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) radius_groups: &'a [DesignFilletRadiusGroup],
    pub(crate) operands: &'a [DesignEdgeOperand],
    pub(crate) identities: &'a [DesignEdgeIdentityOperand],
    pub(crate) vertices: &'a [DesignEdgeTreatmentVertexOperand],
    pub(crate) owners: &'a [DesignParameterOwner],
    pub(crate) parameters: &'a [DesignParameter],
    pub(crate) boundaries: &'a [AsmFaceBoundary],
}

/// The edges that the records of each treatment show, and the edges of the
/// groups of flanges, hems and patches.
pub(crate) struct Resolved<'a> {
    pub(crate) treatments: Vec<Treatment<'a>>,
    groups: Vec<(&'a DesignConstructionOperandGroup, GroupEdges)>,
}

/// A scope: its stream and its record index.
type ScopeKey<'a> = (Option<&'a str>, u32);

/// The records by the scope that each names.
struct Index<'a> {
    sources: Sources<'a>,
    groups: HashMap<ScopeKey<'a>, Vec<&'a DesignConstructionOperandGroup>>,
    radius_groups: HashMap<ScopeKey<'a>, Vec<&'a DesignFilletRadiusGroup>>,
    owners: HashMap<ScopeKey<'a>, Vec<&'a DesignParameterOwner>>,
    operands: BTreeSet<(ScopeKey<'a>, u32)>,
    /// The kinds of the parameters at each record.
    kinds: HashMap<ScopeKey<'a>, Vec<&'a str>>,
}

impl<'a> Index<'a> {
    fn new(sources: Sources<'a>) -> Self {
        let mut index = Self {
            sources,
            groups: HashMap::new(),
            radius_groups: HashMap::new(),
            owners: HashMap::new(),
            operands: BTreeSet::new(),
            kinds: HashMap::new(),
        };
        for group in sources.groups {
            let key = (native_stream(&group.id), group.scope_record_index);
            index.groups.entry(key).or_default().push(group);
        }
        for group in sources.radius_groups {
            let key = (native_stream(&group.id), group.scope_record_index);
            index.radius_groups.entry(key).or_default().push(group);
        }
        for owner in sources.owners {
            let key = (native_stream(owner.id()), owner.scope_record_index());
            index.owners.entry(key).or_default().push(owner);
        }
        for operand in sources.operands {
            let key = (native_stream(&operand.id), operand.scope_record_index);
            index.operands.insert((key, operand.record_index()));
        }
        for parameter in sources.parameters {
            let key = (native_stream(&parameter.id), parameter.record_index);
            let kinds = index.kinds.entry(key).or_default();
            kinds.push(parameter.source_kind_str());
        }
        for groups in index.groups.values_mut() {
            groups.sort_by_key(|group| group.scope_reference_ordinal);
        }
        for groups in index.radius_groups.values_mut() {
            groups.sort_by_key(|group| group.group_ordinal);
        }
        for owners in index.owners.values_mut() {
            owners.sort_by_key(|owner| owner.local_ordinal());
        }
        index
    }
}

/// The records of one scope.
struct ScopeRecords<'i, 'a> {
    index: &'i Index<'a>,
    scope: &'a DesignParameterScope,
}

impl<'a> ScopeRecords<'_, 'a> {
    fn key(&self) -> ScopeKey<'a> {
        (native_stream(&self.scope.id), self.scope.record_index)
    }

    /// The groups of the scope, in reference order.
    fn all_groups(&self) -> Vec<&'a DesignConstructionOperandGroup> {
        let groups = self.index.groups.get(&self.key());
        groups.cloned().unwrap_or_default()
    }

    /// The scalar owners of the scope, in local order.
    fn owners(&self) -> &[&'a DesignParameterOwner] {
        let owners = self.index.owners.get(&self.key());
        owners.map_or(&[], Vec::as_slice)
    }

    fn millimetres(&self, scalar: Scalar<'_>) -> Option<f64> {
        match scalar {
            Scalar::Owner(record) => self
                .owners()
                .iter()
                .find(|owner| owner.record_index() == record)
                .map(|owner| owner.evaluated_value().get() * MM_PER_CM),
            Scalar::Lane { value, .. } => Some(value * MM_PER_CM),
            Scalar::Parameter(_) => None,
        }
    }
}

impl<'a> treatment_sets::Records<'a> for ScopeRecords<'_, 'a> {
    fn groups(&self) -> Vec<&'a DesignConstructionOperandGroup> {
        let mut groups = self.all_groups();
        groups.retain(|group| !group.members().is_empty());
        groups
    }

    fn radius_groups(&self) -> Vec<&'a DesignFilletRadiusGroup> {
        let groups = self.index.radius_groups.get(&self.key());
        groups.cloned().unwrap_or_default()
    }

    fn owner(&self, parameter: u32) -> Option<u32> {
        self.owners()
            .iter()
            .find(|owner| owner.parameter_record_index() == parameter)
            .map(|owner| owner.record_index())
    }

    fn scalar_record(&self, scalar: Scalar<'a>) -> Option<u32> {
        match scalar {
            Scalar::Owner(record) => self
                .owners()
                .iter()
                .any(|owner| owner.record_index() == record)
                .then_some(record),
            Scalar::Lane { record, .. } => Some(record),
            Scalar::Parameter(_) => None,
        }
    }

    fn is_edge(&self, record: u32) -> bool {
        self.index.operands.contains(&(self.key(), record))
    }

    fn ordered(&self, roles: &[&str], _: Quantity) -> Vec<Scalar<'a>> {
        let stream = native_stream(&self.scope.id);
        self.owners()
            .iter()
            .filter(|owner| {
                let parameter = (stream, owner.parameter_record_index());
                let kinds = self.index.kinds.get(&parameter);
                kinds.is_some_and(|kinds| kinds.iter().any(|kind| roles.contains(kind)))
            })
            .map(|owner| Scalar::Owner(owner.record_index()))
            .collect()
    }
}

/// Read the edges of the groups of each fillet, chamfer, flange, hem and
/// patch from their records.
pub(crate) fn resolve<'a>(
    ctx: &DecodeContext<'_>,
    sources: Sources<'a>,
    (histories, scope_histories): (&[AsmHistory], &HashMap<String, String>),
    losses: &mut Vec<LossNote>,
) -> Result<Resolved<'a>, CodecError> {
    let mut resolved = Resolved {
        treatments: Vec::new(),
        groups: Vec::new(),
    };
    let index = Index::new(sources);
    for scope in sources.scopes {
        let records = ScopeRecords {
            index: &index,
            scope,
        };
        let previous = scope.previous_history_state_id();
        let edge_groups = || {
            let mut groups = records.all_groups();
            groups.retain(|group| group.role() == DesignOperandRole::BODIES_B);
            groups
        };
        match scope.payload() {
            DesignScopePayload::Fillet(_) | DesignScopePayload::Chamfer(_) => {
                let treatment = treatment(ctx, &records, histories, losses)?;
                resolved.treatments.extend(treatment);
            }
            DesignScopePayload::EdgeFlange(_) => {
                for group in edge_groups() {
                    let edges = edge_flange_edges(
                        group,
                        sources.groups,
                        sources.operands,
                        sources.identities,
                        previous,
                        ctx,
                        losses,
                    )?;
                    let edges =
                        super::mark_side_neighbor_selection(group, sources.operands, edges, losses);
                    resolved.groups.push((group, edges));
                }
            }
            DesignScopePayload::Hem(_) => {
                for group in edge_groups() {
                    let edges = hem_edges(
                        group,
                        sources.groups,
                        sources.operands,
                        sources.identities,
                        effective_scope_previous_history_state_id(
                            scope,
                            histories_of_scope(&scope.id, scope_histories, histories),
                        ),
                        ctx,
                    )?;
                    let edges =
                        super::mark_side_neighbor_selection(group, sources.operands, edges, losses);
                    resolved.groups.push((group, edges));
                }
            }
            DesignScopePayload::SurfacePatch(_) => {
                for group in records.all_groups() {
                    let edges = surface_patch_edges(
                        group,
                        sources.groups,
                        sources.operands,
                        sources.identities,
                        sources.boundaries,
                        previous,
                        ctx,
                    )?;
                    let edges =
                        super::mark_side_neighbor_selection(group, sources.operands, edges, losses);
                    resolved.groups.push((group, edges));
                }
            }
            _ => {}
        }
    }
    Ok(resolved)
}

fn treatment<'a>(
    ctx: &DecodeContext<'_>,
    records: &ScopeRecords<'_, 'a>,
    histories: &[AsmHistory],
    losses: &mut Vec<LossNote>,
) -> Result<Option<Treatment<'a>>, CodecError> {
    let ScopeRecords { index, scope } = *records;
    let sources = index.sources;
    let feature = crate::record_ids::neutral_feature_id(scope);
    let mut notes = Vec::new();
    let (fillet, mut sets) = match scope.payload() {
        DesignScopePayload::Fillet(stored) => {
            let rounds = treatment_sets::rounds(stored, records)
                .into_iter()
                .map(|round| ScopeTreatmentGroup {
                    group: round.group,
                    radius: match round.law {
                        Law::Radius(radius) => records.millimetres(radius),
                        _ => None,
                    },
                })
                .collect::<Vec<_>>();
            let inputs = ScopeTreatmentInputs {
                groups: sources.groups,
                operands: sources.operands,
                identity_operands: sources.identities,
                vertex_operands: sources.vertices,
                histories,
                previous_state_id: scope.previous_history_state_id(),
            };
            let selections = fillet_scope_groups(&rounds, inputs, ctx)?;
            let sets = rounds
                .into_iter()
                .zip(selections)
                .map(|(round, selection)| TreatmentSet {
                    group: round.group,
                    edges: selection.map_or(GroupEdges::Unread, |selection| {
                        notes.extend(selection.losses);
                        selection.edges
                    }),
                    size: round
                        .radius
                        .map_or(TreatmentSize::Other, TreatmentSize::Radius),
                })
                .collect::<Vec<_>>();
            (true, sets)
        }
        DesignScopePayload::Chamfer(stored) => {
            let mut sets = Vec::new();
            for set in treatment_sets::bevels(stored, records) {
                let edges = match set.group {
                    Some(group) => treatment_group(
                        group,
                        EdgeTreatmentInputs {
                            groups: sources.groups,
                            operands: sources.operands,
                            identity_operands: sources.identities,
                            vertex_operands: sources.vertices,
                            histories,
                            previous_state_id: scope.previous_history_state_id(),
                            treatment_radius: None,
                        },
                        None,
                        ctx,
                        &mut notes,
                    )?,
                    None => GroupEdges::Unread,
                };
                let setbacks = match set.bevel {
                    Bevel::Distance(distance) => {
                        records.millimetres(distance).map(|distance| [distance; 2])
                    }
                    Bevel::Distances([first, second]) => records
                        .millimetres(first)
                        .zip(records.millimetres(second))
                        .map(|(first, second)| [first, second]),
                    Bevel::DistanceAngle(_) | Bevel::Unread => None,
                };
                sets.push(TreatmentSet {
                    group: set.group,
                    edges,
                    size: setbacks.map_or(TreatmentSize::Other, TreatmentSize::Setbacks),
                });
            }
            (false, sets)
        }
        _ => return Ok(None),
    };
    for set in &mut sets {
        if let Some(group) = set.group {
            set.edges = super::mark_side_neighbor_selection(
                group,
                sources.operands,
                std::mem::replace(&mut set.edges, GroupEdges::Unread),
                &mut notes,
            );
        }
    }
    for note in notes {
        if !losses.contains(&note) {
            losses.push(note);
        }
    }
    Ok(Some(Treatment {
        scope,
        feature,
        fillet,
        sets,
    }))
}

impl Resolved<'_> {
    /// The edges of each group by its id.
    pub(crate) fn into_groups(self) -> HashMap<String, GroupEdges> {
        let sets = self
            .treatments
            .into_iter()
            .flat_map(|treatment| treatment.sets)
            .filter_map(|set| Some((set.group?, set.edges)));
        self.groups
            .into_iter()
            .chain(sets)
            .map(|(group, edges)| (group.id.clone(), edges))
            .collect()
    }
}

/// Inputs required to bind resolved edges and member evidence to groups.
pub(crate) struct BindInputs<'a> {
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a HashMap<String, String>,
    pub(crate) selected: &'a HashMap<String, GroupEdges>,
    pub(crate) operands: &'a [DesignEdgeOperand],
    pub(crate) identities: &'a [DesignEdgeIdentityOperand],
    pub(crate) equal_radius_blend_groups: &'a HashSet<String>,
}

/// State the edges that each group selects.
pub(crate) fn bind(
    groups: &mut [DesignConstructionOperandGroup],
    inputs: &BindInputs<'_>,
    losses: &mut Vec<LossNote>,
) {
    let BindInputs {
        scopes,
        histories,
        scope_histories,
        selected,
        operands,
        identities,
        equal_radius_blend_groups,
    } = *inputs;
    if groups.is_empty() {
        return;
    }
    let mut by_scope = HashMap::new();
    for scope in scopes {
        by_scope
            .entry((native_stream(&scope.id), scope.record_index))
            .or_insert(scope);
    }
    let mut operand_index = HashMap::new();
    for operand in operands {
        operand_index
            .entry((
                native_stream(&operand.id),
                operand.scope_record_index,
                operand.record_index(),
            ))
            .or_insert(operand);
    }
    let mut identity_index = HashMap::new();
    for identity in identities {
        identity_index
            .entry((
                native_stream(&identity.id),
                identity.scope_record_index,
                identity.group_record_index,
                identity.record_index(),
            ))
            .or_insert(identity);
    }
    let operands = &operand_index;
    let identities = &identity_index;
    for group in groups {
        let stream = native_stream(&group.id);
        let scope = by_scope.get(&(stream, group.scope_record_index)).copied();
        let is_treatment = scope.is_some_and(|scope| {
            matches!(
                scope.payload(),
                DesignScopePayload::Fillet(_) | DesignScopePayload::Chamfer(_)
            )
        });
        match selected.get(&group.id) {
            Some(GroupEdges::State {
                state_id,
                slots,
                unresolved,
                inferred,
            }) => {
                let members = members(group, operands, identities);
                let whole = unresolved.is_empty();
                let has_member_conflict = group.members().iter().any(|member| {
                    matches!(
                        (
                            find_group_operand(group, member.value, operands)
                                .and_then(super::resolved_edge_operand),
                            find_group_identity(group, member.value, identities)
                                .and_then(|identity| identity.resolved_edge_slot),
                        ),
                        (Some(recipe), Some(identity)) if recipe != identity
                    )
                });
                let peeled = if !has_member_conflict && members.iter().any(Option::is_none) {
                    let group_operands = group
                        .members()
                        .iter()
                        .map(|member| find_group_operand(group, member.value, operands))
                        .collect::<Option<Vec<_>>>();
                    group_operands
                        .and_then(|matched| super::primary_side_peeled_edges(&matched))
                        .filter(|peeled| {
                            peeled.iter().flatten().all(|slot| slots.contains(slot))
                                && members
                                    .iter()
                                    .zip(peeled)
                                    .all(|(own, found)| own.is_none_or(|slot| *found == Some(slot)))
                        })
                } else {
                    None
                };
                let (bound, assumed) = if peeled.is_none()
                    && whole
                    && equal_radius_blend_groups.contains(&group.id)
                {
                    let clause_edges = group
                        .members()
                        .iter()
                        .map(|member| {
                            find_group_operand(group, member.value, operands)
                                .map_or(&[][..], |operand| operand.clause_edge_slots.as_slice())
                        })
                        .collect::<Vec<_>>();
                    match clause_member_slots(&members, &clause_edges, slots) {
                        Some(bound) => (Some(bound), None),
                        None => (
                            None,
                            blend_member_slots(&members, &clause_edges, slots).or_else(|| {
                                blend_member_slots(&members, &vec![&[][..]; members.len()], slots)
                            }),
                        ),
                    }
                } else {
                    (None, None)
                };
                if assumed.is_some() {
                    losses.push(crate::loss::F3dLossCode::FeatureFilletMemberEdgeOrderAssumed.note(
                        format!(
                            "Group {} takes its edges from the output state's blends at one constant radius; unresolved members take the remaining edges in increasing stable-slot order, and the endpoint clauses of their recipes allow several orders or none. The member order is assumed.",
                            group.id
                        ),
                    ));
                }
                let member_order_assumed = assumed.is_some();
                let assigned = if whole || has_member_conflict || is_treatment {
                    None
                } else {
                    assigned_member_slots(group, &members, slots, unresolved, operands)
                };
                let member_slots = peeled
                    .or(bound)
                    .or(assumed)
                    .or(assigned)
                    .unwrap_or_else(|| member_slots(&members, slots, whole));
                let member_evidence =
                    member_evidence(group, *state_id, &member_slots, whole, operands, identities);
                group.selected = Some(DesignGroupSelection {
                    entity: DesignGroupEntity::Edge,
                    state_id: *state_id,
                    member_slots,
                    slots: if whole { slots.clone() } else { Vec::new() },
                    inferred: *inferred || member_order_assumed,
                    member_evidence,
                });
            }
            None | Some(GroupEdges::Unread | GroupEdges::Unresolved)
                if is_treatment
                    && !group.members().is_empty()
                    && group.role() != DesignOperandRole::ROLE_0X10
                    && has_edge_evidence_members(group, operands, identities) =>
            {
                let Some(scope) = scope else {
                    continue;
                };
                let Some(state_id) = scope
                    .previous_history_state_id()
                    .or_else(|| fallback_recipe_state_id(group, operands))
                else {
                    continue;
                };
                let bound_history = scope_histories.get(&scope.id).map(String::as_str);
                let matching_histories = histories
                    .iter()
                    .filter(|history| {
                        bound_history.is_none_or(|id| history.id == id)
                            && history
                                .states()
                                .iter()
                                .any(|state| state.state_id == state_id)
                    })
                    .take(2)
                    .count();
                if matching_histories != 1 {
                    continue;
                }
                let member_slots = group.members().iter().map(|_| None).collect::<Vec<_>>();
                let member_evidence =
                    member_evidence(group, state_id, &member_slots, false, operands, identities);
                if member_evidence.iter().any(Option::is_some) {
                    group.selected = Some(DesignGroupSelection {
                        entity: DesignGroupEntity::Edge,
                        state_id,
                        member_slots,
                        slots: Vec::new(),
                        inferred: false,
                        member_evidence,
                    });
                }
            }
            _ => {
                if let Some(selection) = two_clause_selection(group, operands, identities) {
                    group.selected = Some(selection);
                }
            }
        }
    }
}

/// The edges of the members whose reading assumes the two-clause tail of a
/// recipe. The members whose words match the tail alone set the history state,
/// and with two such states there is no selection. A member of another state
/// and a member without such an edge keep the edges of their operands.
fn two_clause_selection(
    group: &DesignConstructionOperandGroup,
    operands: &OperandIndex<'_>,
    identities: &IdentityIndex<'_>,
) -> Option<DesignGroupSelection> {
    let tail = |member: u32| {
        let operand = find_group_operand(group, member, operands)?;
        Some((
            operand.recipe_state_id?,
            operand.two_clause_edge_slot.0?,
            resolved_edge_operand(operand).is_none(),
        ))
    };
    let members = group
        .members()
        .iter()
        .map(|member| tail(member.value))
        .collect::<Vec<_>>();
    let mut states = members
        .iter()
        .flatten()
        .filter_map(|(state, _, tail_alone)| tail_alone.then_some(*state));
    let state_id = match states.next() {
        Some(state_id) => state_id,
        None => members.iter().flatten().next()?.0,
    };
    if states.any(|state| state != state_id) {
        return None;
    }
    let member_slots = members
        .iter()
        .map(|member| member.and_then(|(state, slot, _)| (state == state_id).then_some(slot)))
        .collect::<Vec<_>>();
    let mut slots = Vec::new();
    if member_slots.iter().all(Option::is_some) {
        let mut seen = HashSet::new();
        slots.extend(
            member_slots
                .iter()
                .flatten()
                .filter(|slot| seen.insert(**slot)),
        );
    }
    let member_evidence =
        member_evidence(group, state_id, &member_slots, true, operands, identities);
    Some(DesignGroupSelection {
        entity: DesignGroupEntity::Edge,
        state_id,
        member_slots,
        slots,
        inferred: true,
        member_evidence,
    })
}

type OperandIndex<'a> = HashMap<(Option<&'a str>, u32, u32), &'a DesignEdgeOperand>;
type IdentityIndex<'a> = HashMap<(Option<&'a str>, u32, u32, u32), &'a DesignEdgeIdentityOperand>;
fn find_group_operand<'a>(
    group: &DesignConstructionOperandGroup,
    member_value: u32,
    operands: &OperandIndex<'a>,
) -> Option<&'a DesignEdgeOperand> {
    let stream = native_stream(&group.id);
    operands
        .get(&(stream, group.scope_record_index, member_value))
        .copied()
}

fn find_group_identity<'a>(
    group: &DesignConstructionOperandGroup,
    member_value: u32,
    identities: &IdentityIndex<'a>,
) -> Option<&'a DesignEdgeIdentityOperand> {
    let stream = native_stream(&group.id);
    identities
        .get(&(
            stream,
            group.scope_record_index,
            group.record_index,
            member_value,
        ))
        .copied()
}

fn has_edge_evidence_members(
    group: &DesignConstructionOperandGroup,
    operands: &OperandIndex<'_>,
    identities: &IdentityIndex<'_>,
) -> bool {
    !group.lost_edge_references.is_empty()
        || group.members().iter().any(|member| {
            find_group_operand(group, member.value, operands).is_some()
                || find_group_identity(group, member.value, identities).is_some()
        })
}

fn fallback_recipe_state_id(
    group: &DesignConstructionOperandGroup,
    operands: &OperandIndex<'_>,
) -> Option<i64> {
    let mut states = group
        .members()
        .iter()
        .filter_map(|member| find_group_operand(group, member.value, operands))
        .filter_map(|operand| operand.recipe_state_id);
    let state = states.next()?;
    states.all(|other| other == state).then_some(state)
}

fn member_evidence(
    group: &DesignConstructionOperandGroup,
    state_id: i64,
    member_slots: &[Option<i64>],
    whole: bool,
    operands: &OperandIndex<'_>,
    identities: &IdentityIndex<'_>,
) -> Vec<Option<DesignMemberEvidence>> {
    let mut seen_slots = HashSet::new();
    let mut out = Vec::with_capacity(group.members().len());
    for (member, resolved_slot) in group.members().iter().zip(member_slots) {
        if let Some(slot) = *resolved_slot {
            if seen_slots.insert(slot) {
                out.push(None);
            } else {
                out.push(Some(DesignMemberEvidence::Alias));
            }
            continue;
        }
        if whole {
            out.push(None);
            continue;
        }
        let operand = find_group_operand(group, member.value, operands);
        let identity = find_group_identity(group, member.value, identities);
        let recipe = operand.and_then(resolved_edge_operand);
        let identity_slot = identity.and_then(|identity| {
            identity.resolved_edge_slot.or_else(|| {
                (identity.resolved_edge_slots.len() == 1).then(|| identity.resolved_edge_slots[0])
            })
        });
        let unresolved = match (recipe, identity_slot) {
            (Some(recipe), Some(identity)) if recipe != identity => {
                let mut candidate_slots = vec![recipe, identity];
                candidate_slots.sort_unstable();
                candidate_slots.dedup();
                DesignUnresolvedMember {
                    reason: DesignUnresolvedMemberReason::ConflictingIdentities,
                    candidate_slots,
                }
            }
            _ => {
                let different_eval_identity = identity.is_some_and(|identity| {
                    identity.resolved_edge_slot.is_none()
                        && identity.resolved_edge_slots.is_empty()
                        && identity
                            .historical
                            .as_ref()
                            .is_some_and(|binding| !binding.state_ids.contains(&state_id))
                });
                let different_eval_recipe = operand.is_some_and(|operand| {
                    recipe.is_none()
                        && operand
                            .recipe_state_id
                            .is_some_and(|operand_state| operand_state != state_id)
                });
                if different_eval_identity || different_eval_recipe {
                    DesignUnresolvedMember {
                        reason: DesignUnresolvedMemberReason::DifferentEvaluation,
                        candidate_slots: Vec::new(),
                    }
                } else {
                    let identity_candidates = identity
                        .filter(|identity| {
                            identity.resolved_edge_slot.is_none()
                                && identity.resolved_edge_slots.len() > 1
                        })
                        .map(|identity| identity.resolved_edge_slots.clone());
                    let recipe_candidates = operand.and_then(|operand| {
                        match edge_group_assignment_candidates(
                            &operand.recipe_selectors,
                            edge_operand_reference_edge_sets(operand),
                        ) {
                            Some(EdgeAssignmentCandidates::Edges(cands)) if cands.len() > 1 => {
                                Some(cands)
                            }
                            _ => None,
                        }
                    });
                    if let Some(mut candidate_slots) = identity_candidates.or(recipe_candidates) {
                        candidate_slots.sort_unstable();
                        candidate_slots.dedup();
                        DesignUnresolvedMember {
                            reason: DesignUnresolvedMemberReason::MultipleCandidates,
                            candidate_slots,
                        }
                    } else {
                        DesignUnresolvedMember {
                            reason: DesignUnresolvedMemberReason::NotFound,
                            candidate_slots: Vec::new(),
                        }
                    }
                }
            }
        };
        out.push(Some(DesignMemberEvidence::Unresolved(unresolved)));
    }
    if out.iter().any(Option::is_some) {
        out
    } else {
        Vec::new()
    }
}

/// The edge that the operand records of each member state alone.
fn members(
    group: &DesignConstructionOperandGroup,
    operands: &OperandIndex<'_>,
    identities: &IdentityIndex<'_>,
) -> Vec<Option<i64>> {
    group
        .members()
        .iter()
        .map(|member| {
            let operand = find_group_operand(group, member.value, operands);
            let identity = find_group_identity(group, member.value, identities);
            let stated = [
                operand.and_then(resolved_edge_operand),
                identity.and_then(|identity| identity.resolved_edge_slot),
            ];
            match stated {
                [Some(recipe), Some(identity)] if recipe != identity => None,
                [recipe, identity] => recipe.or(identity),
            }
        })
        .collect()
}

/// The selected edge of each member. The sole member of a `whole` set takes its
/// sole edge. Other edges that no member states alone belong to the set.
fn member_slots(members: &[Option<i64>], slots: &[i64], whole: bool) -> Vec<Option<i64>> {
    if let ([None], [slot], true) = (members, slots, whole) {
        return vec![Some(*slot)];
    }
    members
        .iter()
        .map(|own| own.filter(|slot| slots.contains(slot)))
        .collect()
}

/// The selected edge of each member of a set that leaves the `unresolved`
/// operands out. The members that state no edge alone and are not left out take
/// the edges that no member states, in member order, when there are as many.
fn assigned_member_slots(
    group: &DesignConstructionOperandGroup,
    members: &[Option<i64>],
    slots: &[i64],
    unresolved: &[String],
    operands: &OperandIndex<'_>,
) -> Option<Vec<Option<i64>>> {
    let open = group
        .members()
        .iter()
        .zip(members)
        .map(|(member, own)| {
            own.is_none()
                && find_group_operand(group, member.value, operands)
                    .is_none_or(|operand| !unresolved.contains(&operand.id))
        })
        .collect::<Vec<_>>();
    let unstated = slots
        .iter()
        .copied()
        .filter(|slot| !members.contains(&Some(*slot)))
        .collect::<Vec<_>>();
    if unstated.is_empty() || unstated.len() != open.iter().filter(|open| **open).count() {
        return None;
    }
    let mut unstated = unstated.into_iter();
    let assigned = members.iter().zip(open).map(|(own, open)| {
        if open {
            unstated.next()
        } else {
            own.filter(|slot| slots.contains(slot))
        }
    });
    Some(assigned.collect())
}

/// The edges that no member states, when they are as many as the members that
/// state no edge.
fn unstated_edges(members: &[Option<i64>], slots: &[i64]) -> Option<BTreeSet<i64>> {
    let stated = members.iter().flatten().copied().collect::<BTreeSet<_>>();
    let selected = slots.iter().copied().collect::<BTreeSet<_>>();
    let unresolved = members.iter().filter(|member| member.is_none()).count();
    if unresolved == 0
        || stated.len() + unresolved != members.len()
        || selected.len() != slots.len()
        || !stated.is_subset(&selected)
    {
        return None;
    }
    let remaining = selected
        .difference(&stated)
        .copied()
        .collect::<BTreeSet<_>>();
    (remaining.len() == unresolved).then_some(remaining)
}

/// Whether a member whose endpoint clauses bind `clause` can take `edge`. A
/// member whose clauses bind no edge can take any edge.
fn clause_allows(clause: &[i64], edge: i64) -> bool {
    clause.is_empty() || clause.contains(&edge)
}

/// The one assignment of the unstated edges that the endpoint clauses of the
/// member recipes allow. `None` when they allow no assignment or several.
fn clause_member_slots(
    members: &[Option<i64>],
    clause_edges: &[&[i64]],
    slots: &[i64],
) -> Option<Vec<Option<i64>>> {
    let mut remaining = unstated_edges(members, slots)?;
    let mut assigned = members.to_vec();
    // A unique assignment always leaves a member with one free edge.
    while !remaining.is_empty() {
        let (position, edge) = assigned
            .iter()
            .zip(clause_edges)
            .enumerate()
            .filter(|(_, (own, _))| own.is_none())
            .find_map(|(position, (_, clause))| {
                let mut free = remaining
                    .iter()
                    .copied()
                    .filter(|edge| clause_allows(clause, *edge));
                let edge = free.next()?;
                free.next().is_none().then_some((position, edge))
            })?;
        assigned[position] = Some(edge);
        remaining.remove(&edge);
    }
    Some(assigned)
}

/// The members with the unstated edges in increasing slot order. Each member
/// takes the first free edge that its endpoint clauses allow.
fn blend_member_slots(
    members: &[Option<i64>],
    clause_edges: &[&[i64]],
    slots: &[i64],
) -> Option<Vec<Option<i64>>> {
    let mut remaining = unstated_edges(members, slots)?;
    members
        .iter()
        .zip(clause_edges)
        .map(|(own, clause)| {
            if own.is_some() {
                return Some(*own);
            }
            let edge = remaining
                .iter()
                .copied()
                .find(|edge| clause_allows(clause, *edge))?;
            remaining.remove(&edge);
            Some(Some(edge))
        })
        .collect()
}

#[cfg(test)]
mod tests;
