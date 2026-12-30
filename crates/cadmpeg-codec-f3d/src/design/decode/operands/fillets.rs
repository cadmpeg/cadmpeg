// SPDX-License-Identifier: Apache-2.0
//! Fillet radius groups and fixed fillet assignments.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::scope_members::ScopeGroups;
use crate::design::treatment_sets::{lane_groups, law_of_roles, Law};
use crate::design::{design_feature_family, DesignFeatureFamily};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::parameters::{DesignParameter, DesignParameterOwner};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::fillet::{
    DesignFilletMidpoint, DesignFilletRadiusGroup, DesignFilletRadiusLaw,
};
use std::collections::{HashMap, HashSet};

pub(super) fn push_fillet_radius_group(
    out: &mut Vec<DesignFilletRadiusGroup>,
    stream: &str,
    group_ordinal: u32,
    group: &DesignConstructionOperandGroup,
    law: DesignFilletRadiusLaw,
    tangency_weight_parameter_record_index: Option<u32>,
) {
    const SUFFIX: &str = ":design-fillet-radius-group#";

    let edge_operand_record_indices = group
        .members()
        .iter()
        .map(|member| member.value)
        .collect::<Vec<_>>();
    let id = format!("{stream}{SUFFIX}{}", group.record_index);
    out.push(DesignFilletRadiusGroup {
        id,
        scope_record_index: group.scope_record_index,
        group_ordinal,
        group_record_index: group.record_index,
        edge_operand_record_indices,
        law,
        tangency_weight_parameter_record_index,
    });
}

pub(crate) fn fillet_edge_and_face_groups<'a>(
    scope_groups: &[&'a DesignConstructionOperandGroup],
) -> Option<[&'a DesignConstructionOperandGroup; 2]> {
    let [first, second] = scope_groups else {
        return None;
    };
    let roles = [first.role(), second.role()];
    (roles.contains(&DesignOperandRole::BODIES_B) && roles.contains(&DesignOperandRole::ROLE_0X10))
        .then_some([*first, *second])
}

pub(crate) fn fixed_fillet_assignment_is_unresolved(
    scope: &DesignParameterScope,
    groups: &ScopeGroups<'_>,
    edges: &EdgeOperandKeys<'_>,
) -> bool {
    let Some(fixed) = scope.fixed_fillet_parameters() else {
        return false;
    };
    let stream = native_stream(&scope.id);
    let mut scope_groups = groups.of_scope(scope).to_vec();
    scope_groups.retain(|group| !group.members().is_empty());
    scope_groups.sort_by_key(|group| group.scope_reference_ordinal);
    !scope_groups.is_empty()
        && lane_groups(fixed.groups.len(), &scope_groups, |record| {
            edges.contains(&(stream, scope.record_index, record))
        })
        .is_none()
}

pub(crate) type EdgeOperandKeys<'a> = HashSet<(Option<&'a str>, u32, u32)>;

pub(crate) fn edge_operand_keys(operands: &[DesignEdgeOperand]) -> EdgeOperandKeys<'_> {
    operands
        .iter()
        .map(|operand| {
            (
                native_stream(&operand.id),
                operand.scope_record_index,
                operand.record_index(),
            )
        })
        .collect()
}

/// Whether `scope` is a Fillet with operand groups and owned parameters that
/// has neither fixed lanes nor an admitted list of sets.
fn fillet_set_list_is_unread(
    scope: &DesignParameterScope,
    groups: &ScopeGroups<'_>,
    owners: &[DesignParameterOwner],
) -> bool {
    design_feature_family(&scope.kind()) == Some(DesignFeatureFamily::Fillet)
        && scope.fixed_fillet_parameters().is_none()
        && !scope
            .fillet_sets()
            .is_some_and(|list| !list.treating_sets().is_empty())
        && scope.full_rounds().is_none()
        && scope.referenced_owners(owners).next().is_some()
        && !groups.of_scope(scope).is_empty()
}

/// Whether the set list of `scope` is unread and no radius group stands for it.
pub(crate) fn fillet_set_list_is_unadmitted(
    scope: &DesignParameterScope,
    groups: &ScopeGroups<'_>,
    radius_groups: &[DesignFilletRadiusGroup],
    owners: &[DesignParameterOwner],
) -> bool {
    let stream = native_stream(&scope.id);
    fillet_set_list_is_unread(scope, groups, owners)
        && radius_groups.iter().all(|group| {
            native_stream(&group.id) != stream || group.scope_record_index != scope.record_index
        })
}

pub(crate) fn fillet_set_list_losses(
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
    radius_groups: &[DesignFilletRadiusGroup],
    owners: &[DesignParameterOwner],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let groups = ScopeGroups::of(groups);
    scopes
        .iter()
        .filter(|scope| {
            // A list that is read in part is charged by its reader where a
            // radius group stands for it.
            (scope.fillet_sets().is_none() && fillet_set_list_is_unread(scope, &groups, owners))
                || fillet_set_list_is_unadmitted(scope, &groups, radius_groups, owners)
        })
        .map(|scope| {
            crate::loss::F3dLossCode::FeatureFilletSetListNative.note(format!(
                "scope {} has a fillet set list that is not an admitted form; its corner style, tangent chain and curvature continuity are not stated",
                scope.id
            ))
        })
        .collect()
}

pub(crate) fn fixed_fillet_assignment_losses(
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
    edge_operands: &[DesignEdgeOperand],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    if scopes
        .iter()
        .all(|scope| scope.fixed_fillet_parameters().is_none())
    {
        return Vec::new();
    }
    let edges = edge_operand_keys(edge_operands);
    let groups = ScopeGroups::of(groups);
    scopes
        .iter()
        .filter(|scope| fixed_fillet_assignment_is_unresolved(scope, &groups, &edges))
        .map(|scope| crate::loss::F3dLossCode::FeatureFixedFilletAssignmentNative.note(format!(
            "scope {} retains its fixed Fillet scalar lanes and operand groups because their radius assignment is unresolved", scope.id
        )))
        .collect()
}

pub(crate) fn decode_fillet_radius_groups(
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
    owners: &[DesignParameterOwner],
    parameters: &[DesignParameter],
) -> Vec<DesignFilletRadiusGroup> {
    let groups = ScopeGroups::of(groups);
    let mut parameter_index = HashMap::new();
    for parameter in parameters {
        let Some(stream) = native_stream(&parameter.id) else {
            continue;
        };
        let key = (stream, parameter.record_index);
        parameter_index.insert(key, parameter);
    }
    let mut out = Vec::new();
    for scope in scopes
        .iter()
        .filter(|scope| design_feature_family(&scope.kind()) == Some(DesignFeatureFamily::Fillet))
    {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let mut scope_groups = groups.of_scope(scope).to_vec();
        if scope.fillet_sets().is_some_and(|sets| {
            sets.projects_short_sets(
                scope_groups
                    .iter()
                    .filter(|group| !group.members().is_empty())
                    .map(|group| group.record_index),
            )
        }) {
            continue;
        }
        scope_groups.sort_by_key(|group| group.scope_reference_ordinal);
        let scope_owners = scope.referenced_owners(owners).collect::<Vec<_>>();
        let named_owners = scope_owners
            .iter()
            .filter_map(|owner| {
                Some((
                    *owner,
                    *parameter_index.get(&(stream, owner.parameter_record_index()))?,
                ))
            })
            .collect::<Vec<_>>();
        if named_owners.len() == scope_owners.len() {
            if let Some(sets) = reference_order_sets(scope, &scope_groups, &named_owners) {
                for (ordinal, (group, radius, weight)) in sets.into_iter().enumerate() {
                    let Ok(group_ordinal) = u32::try_from(ordinal) else {
                        continue;
                    };
                    push_fillet_radius_group(
                        &mut out,
                        stream,
                        group_ordinal,
                        group,
                        DesignFilletRadiusLaw::Constant {
                            radius_parameter_record_index: radius.record_index,
                        },
                        weight.map(|parameter| parameter.record_index),
                    );
                }
                continue;
            }
        }
        let mut owned_parameters = named_owners
            .iter()
            .map(|(owner, parameter)| (owner.local_ordinal(), *parameter))
            .collect::<Vec<_>>();
        owned_parameters.sort_by_key(|(ordinal, _)| *ordinal);
        let radii = owned_parameters
            .iter()
            .filter_map(|(_, parameter)| parameter.is_fillet_radius().then_some(*parameter))
            .collect::<Vec<_>>();
        let weights = owned_parameters
            .iter()
            .filter_map(|(_, parameter)| {
                (parameter.source_kind() == "TangencyWeight").then_some(*parameter)
            })
            .collect::<Vec<_>>();
        if Some(owned_parameters.len()) == radii.len().checked_add(weights.len())
            && scope_groups.len() == radii.len()
            && (weights.is_empty() || weights.len() == scope_groups.len())
        {
            for (ordinal, (group, radius)) in scope_groups.into_iter().zip(radii).enumerate() {
                let Ok(group_ordinal) = u32::try_from(ordinal) else {
                    continue;
                };
                push_fillet_radius_group(
                    &mut out,
                    stream,
                    group_ordinal,
                    group,
                    DesignFilletRadiusLaw::Constant {
                        radius_parameter_record_index: radius.record_index,
                    },
                    weights.get(ordinal).map(|parameter| parameter.record_index),
                );
            }
            continue;
        }
        let edge_groups = scope_groups
            .iter()
            .copied()
            .filter(|group| group.role() == DesignOperandRole::BODIES_B)
            .collect::<Vec<_>>();
        let face_group_count = scope_groups
            .iter()
            .filter(|group| group.role() == DesignOperandRole::ROLE_0X10)
            .count();
        if edge_groups.len() > 1
            && face_group_count > 0
            && edge_groups.len().checked_add(face_group_count) == Some(scope_groups.len())
            && Some(owned_parameters.len()) == radii.len().checked_add(weights.len())
            && edge_groups.len() == radii.len()
            && (weights.is_empty() || weights.len() == edge_groups.len())
        {
            for (ordinal, (group, radius)) in edge_groups.into_iter().zip(radii).enumerate() {
                let Ok(group_ordinal) = u32::try_from(ordinal) else {
                    continue;
                };
                push_fillet_radius_group(
                    &mut out,
                    stream,
                    group_ordinal,
                    group,
                    DesignFilletRadiusLaw::Constant {
                        radius_parameter_record_index: radius.record_index,
                    },
                    weights.get(ordinal).map(|parameter| parameter.record_index),
                );
            }
            continue;
        }
        if let (Some(pair), [radius]) =
            (fillet_edge_and_face_groups(&scope_groups), radii.as_slice())
        {
            if Some(owned_parameters.len()) == 1_usize.checked_add(weights.len())
                && weights.len() <= 1
            {
                for (ordinal, group) in (0_u32..).zip(pair) {
                    push_fillet_radius_group(
                        &mut out,
                        stream,
                        ordinal,
                        group,
                        DesignFilletRadiusLaw::Constant {
                            radius_parameter_record_index: radius.record_index,
                        },
                        weights.first().map(|parameter| parameter.record_index),
                    );
                }
                continue;
            }
        }
        if scope_groups.len() > 1 {
            if let Some(assignments) =
                super::fillet_variable_groups::assign(stream, &scope_groups, &owned_parameters)
            {
                out.extend(assignments);
            }
            continue;
        }
        let [group] = scope_groups.as_slice() else {
            continue;
        };
        let law = law_of_roles(|roles, _| {
            owned_parameters
                .iter()
                .filter(|(_, parameter)| roles.contains(&parameter.source_kind_str()))
                .map(|(_, parameter)| parameter.record_index)
                .collect()
        });
        let (scalars, law) = match law {
            Law::Radius(radius) => (
                1,
                DesignFilletRadiusLaw::Constant {
                    radius_parameter_record_index: radius,
                },
            ),
            Law::Chord(chord) => (
                1,
                DesignFilletRadiusLaw::Chordal {
                    chord_length_parameter_record_index: chord,
                },
            ),
            Law::Offsets {
                stored: [one, two], ..
            } => (
                2,
                DesignFilletRadiusLaw::Asymmetric {
                    offset_one_parameter_record_index: one,
                    offset_two_parameter_record_index: two,
                },
            ),
            Law::Variable {
                ends: [start, end],
                middle,
            } => {
                let Some(scalars) = middle
                    .len()
                    .checked_mul(2_usize)
                    .and_then(|count| count.checked_add(2_usize))
                else {
                    continue;
                };
                (
                    scalars,
                    DesignFilletRadiusLaw::Variable {
                        start_radius_parameter_record_index: start,
                        end_radius_parameter_record_index: end,
                        middle: middle
                            .into_iter()
                            .map(|[radius, position]| DesignFilletMidpoint {
                                radius_parameter_record_index: radius,
                                parameter_record_index: position,
                            })
                            .collect(),
                    },
                )
            }
            Law::Unread => continue,
        };
        if weights.len() > 1 || scalars.checked_add(weights.len()) != Some(owned_parameters.len()) {
            continue;
        }
        push_fillet_radius_group(
            &mut out,
            stream,
            0,
            group,
            law,
            weights.first().map(|parameter| parameter.record_index),
        );
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

fn reference_order_sets<'a>(
    scope: &DesignParameterScope,
    scope_groups: &[&'a DesignConstructionOperandGroup],
    named_owners: &[(&DesignParameterOwner, &'a DesignParameter)],
) -> Option<
    Vec<(
        &'a DesignConstructionOperandGroup,
        &'a DesignParameter,
        Option<&'a DesignParameter>,
    )>,
> {
    enum Entry<'a> {
        Group(&'a DesignConstructionOperandGroup),
        Parameter(&'a DesignParameter),
    }
    let position = |record_index: u32| {
        scope
            .reference_members()
            .values()
            .position(|value| *value == record_index)
    };
    let mut entries = scope_groups
        .iter()
        .map(|group| Some((position(group.record_index)?, Entry::Group(group))))
        .chain(named_owners.iter().map(|(owner, parameter)| {
            Some((position(owner.record_index())?, Entry::Parameter(parameter)))
        }))
        .collect::<Option<Vec<_>>>()?;
    entries.sort_by_key(|(position, _)| *position);
    if entries.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return None;
    }
    let is_set = |groups: &[&DesignConstructionOperandGroup]| {
        matches!(
            groups
                .iter()
                .map(|group| group.role())
                .collect::<Vec<_>>()
                .as_slice(),
            [DesignOperandRole::BODIES_B | DesignOperandRole::ROLE_0X10]
                | [DesignOperandRole::BODIES_B, DesignOperandRole::ROLE_0X10]
        )
    };
    let mut sets = Vec::new();
    let mut pending = Vec::new();
    let mut weight = None;
    for (_, entry) in entries {
        match entry {
            Entry::Group(group) if weight.is_none() => pending.push(group),
            Entry::Parameter(parameter)
                if parameter.source_kind() == "TangencyWeight"
                    && !pending.is_empty()
                    && weight.is_none() =>
            {
                weight = Some(parameter);
            }
            Entry::Parameter(parameter) if parameter.is_fillet_radius() && is_set(&pending) => {
                sets.extend(pending.drain(..).map(|group| (group, parameter, weight)));
                weight = None;
            }
            _ => return None,
        }
    }
    (pending.is_empty() && weight.is_none()).then_some(sets)
}

pub(crate) fn disambiguate_fixed_fillet_parameters(
    scopes: &mut [DesignParameterScope],
    owners: &[DesignParameterOwner],
) {
    for scope in scopes {
        if native_stream(&scope.id).is_some() && scope.referenced_owners(owners).next().is_some() {
            if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::Fillet(
                slot,
            ) = scope.payload_mut()
            {
                slot.fixed = None;
            }
        }
    }
}
