// SPDX-License-Identifier: Apache-2.0
//! The edges that an operand group selects in the state before its feature.

use super::{
    edge_flange_edges, fillet_scope_groups, hem_edges, native_stream, resolved_edge_operand,
    surface_patch_edges, treatment_group, DesignConstructionOperandGroup,
    DesignEdgeIdentityOperand, DesignEdgeOperand, DesignParameterScope, EdgeTreatmentInputs,
    ScopeTreatmentGroup, ScopeTreatmentInputs,
};
use crate::design::treatment_sets::{self, Bevel, Law, Scalar};
use crate::history_records::AsmHistory;
use crate::records::feature::scope::DesignScopePayload;
use crate::records::feature::work_geometry::DesignEdgeTreatmentVertexOperand;
use crate::records::parameters::{DesignParameter, DesignParameterOwner};
use crate::records::topology::construction::{DesignGroupEntity, DesignGroupSelection};
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::fillet::DesignFilletRadiusGroup;
use crate::records::topology::historical_context::AsmFaceBoundary;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::ids::EdgeId;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeSet, HashMap};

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

/// The records of one scope.
struct ScopeRecords<'a> {
    sources: Sources<'a>,
    scope: &'a DesignParameterScope,
    owners: Vec<&'a DesignParameterOwner>,
}

impl<'a> ScopeRecords<'a> {
    fn new(sources: Sources<'a>, scope: &'a DesignParameterScope) -> Self {
        let stream = native_stream(&scope.id);
        let mut owners = sources
            .owners
            .iter()
            .filter(|owner| {
                native_stream(owner.id()) == stream
                    && owner.scope_record_index() == scope.record_index
            })
            .collect::<Vec<_>>();
        owners.sort_by_key(|owner| owner.local_ordinal());
        Self {
            sources,
            scope,
            owners,
        }
    }

    /// The groups of the scope, in reference order.
    fn all_groups(&self) -> Vec<&'a DesignConstructionOperandGroup> {
        let mut groups = self
            .sources
            .groups
            .iter()
            .filter(|group| {
                native_stream(&group.id) == native_stream(&self.scope.id)
                    && group.scope_record_index == self.scope.record_index
            })
            .collect::<Vec<_>>();
        groups.sort_by_key(|group| group.scope_reference_ordinal);
        groups
    }

    fn millimetres(&self, scalar: Scalar<'_>) -> Option<f64> {
        match scalar {
            Scalar::Owner(record) => self
                .owners
                .iter()
                .find(|owner| owner.record_index() == record)
                .map(|owner| owner.evaluated_value().get() * MM_PER_CM),
            Scalar::Lane { value, .. } => Some(value * MM_PER_CM),
            Scalar::Parameter(_) => None,
        }
    }
}

impl<'a> treatment_sets::Records<'a> for ScopeRecords<'a> {
    fn groups(&self) -> Vec<&'a DesignConstructionOperandGroup> {
        let mut groups = self.all_groups();
        groups.retain(|group| !group.members().is_empty());
        groups
    }

    fn radius_groups(&self) -> Vec<&'a DesignFilletRadiusGroup> {
        let mut groups = self
            .sources
            .radius_groups
            .iter()
            .filter(|group| {
                native_stream(&group.id) == native_stream(&self.scope.id)
                    && group.scope_record_index == self.scope.record_index
            })
            .collect::<Vec<_>>();
        groups.sort_by_key(|group| group.group_ordinal);
        groups
    }

    fn owner(&self, parameter: u32) -> Option<u32> {
        self.owners
            .iter()
            .find(|owner| owner.parameter_record_index() == parameter)
            .map(|owner| owner.record_index())
    }

    fn is_edge(&self, record: u32) -> bool {
        self.sources.operands.iter().any(|operand| {
            native_stream(&operand.id) == native_stream(&self.scope.id)
                && operand.scope_record_index == self.scope.record_index
                && operand.record_index() == record
        })
    }

    fn ordered(&self, roles: &[&str], _: Quantity) -> Vec<Scalar<'a>> {
        let stream = native_stream(&self.scope.id);
        self.owners
            .iter()
            .filter(|owner| {
                self.sources.parameters.iter().any(|parameter| {
                    parameter.record_index == owner.parameter_record_index()
                        && native_stream(&parameter.id) == stream
                        && roles.contains(&parameter.source_kind_str())
                })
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
    histories: &[AsmHistory],
    losses: &mut Vec<LossNote>,
) -> Result<Resolved<'a>, CodecError> {
    let mut resolved = Resolved {
        treatments: Vec::new(),
        groups: Vec::new(),
    };
    for scope in sources.scopes {
        let records = ScopeRecords::new(sources, scope);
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
                    )?;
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
                        crate::history::history_states::effective_scope_previous_history_state_id(
                            scope, histories,
                        ),
                        ctx,
                    )?;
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
    records: &ScopeRecords<'a>,
    histories: &[AsmHistory],
    losses: &mut Vec<LossNote>,
) -> Result<Option<Treatment<'a>>, CodecError> {
    let ScopeRecords { sources, scope, .. } = *records;
    let feature = crate::ids::neutral_feature_id(scope);
    let mut notes = Vec::new();
    let (fillet, sets) = match scope.payload() {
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
                feature_id: &feature,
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
                            feature_id: &feature,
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
    // The feature arena charges the same notes for the groups that it reads.
    notes.retain(|note| !losses.contains(note));
    losses.append(&mut notes);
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

/// State the edges that each group selects.
pub(crate) fn bind(
    groups: &mut [DesignConstructionOperandGroup],
    selected: &HashMap<String, GroupEdges>,
    operands: &[DesignEdgeOperand],
    identities: &[DesignEdgeIdentityOperand],
) {
    for group in groups {
        if let Some(GroupEdges::State {
            state_id,
            slots,
            unresolved,
            inferred,
        }) = selected.get(&group.id)
        {
            let members = members(group, operands, identities);
            group.selected = Some(DesignGroupSelection {
                entity: DesignGroupEntity::Edge,
                state_id: *state_id,
                member_slots: member_slots(&members, slots, unresolved),
                slots: if unresolved.is_empty() {
                    slots.clone()
                } else {
                    Vec::new()
                },
                inferred: *inferred,
            });
        }
    }
}

/// The operand records of one member: the edge that they state alone, and
/// their ids.
struct Member<'a> {
    own: Option<i64>,
    ids: Vec<&'a str>,
}

fn members<'a>(
    group: &DesignConstructionOperandGroup,
    operands: &'a [DesignEdgeOperand],
    identities: &'a [DesignEdgeIdentityOperand],
) -> Vec<Member<'a>> {
    let stream = native_stream(&group.id);
    group
        .members()
        .iter()
        .map(|member| {
            let operand = operands.iter().find(|operand| {
                native_stream(&operand.id) == stream
                    && operand.scope_record_index == group.scope_record_index
                    && operand.record_index() == member.value
            });
            let identity = identities.iter().find(|identity| {
                native_stream(&identity.id) == stream
                    && identity.scope_record_index == group.scope_record_index
                    && identity.group_record_index == group.record_index
                    && identity.record_index() == member.value
            });
            let stated = [
                operand.and_then(resolved_edge_operand),
                identity.and_then(|identity| identity.resolved_edge_slot),
            ];
            Member {
                own: match stated {
                    [Some(recipe), Some(identity)] if recipe != identity => None,
                    [recipe, identity] => recipe.or(identity),
                },
                ids: operand
                    .map(|operand| operand.id.as_str())
                    .into_iter()
                    .chain(identity.map(|identity| identity.id.as_str()))
                    .collect(),
            }
        })
        .collect()
}

/// The edge of each member. An edge that no member states alone belongs to the
/// member that is left, in member order, where a selection names the members
/// that it leaves out.
fn member_slots<T: AsRef<str>>(
    members: &[Member<'_>],
    slots: &[i64],
    unresolved: &[T],
) -> Vec<Option<i64>> {
    let mut held = members
        .iter()
        .map(|member| member.own.filter(|slot| slots.contains(slot)))
        .collect::<Vec<_>>();
    let taken = held.iter().copied().flatten().collect::<BTreeSet<_>>();
    let free = slots
        .iter()
        .copied()
        .filter(|slot| !taken.contains(slot))
        .collect::<Vec<_>>();
    let open = members
        .iter()
        .enumerate()
        .filter(|(index, member)| {
            held[*index].is_none()
                && !unresolved
                    .iter()
                    .any(|id| member.ids.contains(&id.as_ref()))
        })
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let ordered = !unresolved.is_empty() || members.len() == 1;
    if ordered && open.len() == free.len() {
        for (index, slot) in open.into_iter().zip(free) {
            held[index] = Some(slot);
        }
    }
    held
}

#[cfg(test)]
mod tests;
