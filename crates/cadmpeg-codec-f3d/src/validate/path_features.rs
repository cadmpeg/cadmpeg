// SPDX-License-Identifier: Apache-2.0
//! Validation of path feature operand roles.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{design_stream, push_constant_finding, Ctx};
use cadmpeg_f3d_native::records;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_ir::report::check::{Check, Finding};

pub(super) fn is_path_seed_group(
    group: &records::topology::construction::DesignConstructionOperandGroup,
) -> bool {
    group.role() == DesignOperandRole::PATH_SEED
        && group.members().is_empty()
        && group.frame.auxiliary_records.len() == 2
        && group
            .frame
            .auxiliary_paths()
            .iter()
            .map(records::topology::construction::DesignConstructionOperandPath::record_index)
            .eq(group
                .frame
                .auxiliary_records
                .iter()
                .map(|record| record.value))
        && group.frame.trailing_records().len() == 1
}

pub(super) fn validate_path_feature_operand_roles(ctx: &Ctx, findings: &mut Vec<Finding>) {
    if !ctx.holds_design_intent() {
        return;
    }
    let native = ctx.native;
    for scope in native.design_parameter_scopes.iter().filter(|scope| {
        (scope.has_path_construction() || scope.sweep_profile().is_some())
            && scope.kind() != records::feature::scope::DesignFeatureKind::Pipe
    }) {
        let native_stream = design_stream(&scope.id);
        let groups = native
            .design_construction_operand_groups
            .iter()
            .filter(|group| {
                design_stream(&group.id) == native_stream
                    && group.scope_record_index == scope.record_index
            })
            .collect::<Vec<_>>();
        let role_count = |role| groups.iter().filter(|group| group.role() == role).count();
        let unclosed = scope
            .unclosed_construction_operand_groups
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let unclosed = unclosed.as_slice();
        let carrier = scope.sweep_profile().map(|profile| profile.record_index);
        // An absent PROFILE group is an unread one, which the role counts admit.
        let carrier_held = role_count(DesignOperandRole::PROFILE) == 0
            || carrier.is_none_or(|carrier| {
                groups.iter().any(|group| {
                    group.role() == DesignOperandRole::PROFILE && group.holds_only(carrier)
                })
            });
        let valid = match &scope.payload() {
            records::feature::scope::DesignScopePayload::Revolve(Some(
                cadmpeg_f3d_native::records::feature::path_features::DesignRevolveConstruction {
                    operation,
                    travel,
                    angle_record_index,
                    opposite_angle,
                    second_side,
                    ..
                },
            )) => {
                let body_count = role_count(DesignOperandRole::BODIES_A)
                    .checked_add(role_count(DesignOperandRole::BODIES_B));
                let expected_body_count = usize::from(
                    *operation != records::feature::extrude::DesignExtrudeOperation::NewBody,
                );
                let base_group_count = 2_usize.checked_add(expected_body_count);
                let target_groups = match travel {
                    records::feature::path_features::DesignRevolveTravel::Angle(_) => Vec::new(),
                    records::feature::path_features::DesignRevolveTravel::ToTargets(targets) => {
                        std::iter::once(targets.side_one)
                            .chain(targets.side_two)
                            .map(|located| located.value)
                            .collect()
                    }
                };
                let target_group = |record_index: &u32| {
                    groups.iter().any(|group| {
                        group.record_index == *record_index
                            && group.role() == DesignOperandRole::ROLE_0X5
                            && group.members().len() == 1
                    })
                };
                let expected_group_count =
                    base_group_count.and_then(|count| count.checked_add(target_groups.len()));
                let closed_groups_hold = target_groups.iter().all(target_group)
                    && Some(groups.len()) == expected_group_count
                    && role_count(DesignOperandRole::ROLE_0X21) == 1
                    && role_count(DesignOperandRole::PROFILE) == 1
                    && body_count == Some(expected_body_count);
                let closed_target_count = role_count(DesignOperandRole::ROLE_0X5);
                let free_unclosed = unclosed
                    .iter()
                    .filter(|record_index| !target_groups.contains(record_index))
                    .count();
                let unclosed_target_count = target_groups
                    .iter()
                    .filter(|record_index| {
                        !target_group(record_index) && unclosed.contains(record_index)
                    })
                    .count();
                let unclosed_groups_complete = !unclosed.is_empty()
                    && target_groups.iter().all(|record_index| {
                        target_group(record_index) || unclosed.contains(record_index)
                    })
                    && closed_target_count.checked_add(unclosed_target_count)
                        == Some(target_groups.len())
                    && groups
                        .iter()
                        .filter(|group| group.role() == DesignOperandRole::ROLE_0X5)
                        .all(|group| {
                            target_groups.contains(&group.record_index)
                                && group.members().len() == 1
                        })
                    && body_count
                        .zip(groups.len().checked_sub(closed_target_count))
                        .zip(base_group_count)
                        .is_some_and(|((body_count, closed_total), expected_total)| {
                            roles_fit_with_unclosed(
                                &[
                                    (role_count(DesignOperandRole::ROLE_0X21), 1),
                                    (role_count(DesignOperandRole::PROFILE), 1),
                                    (body_count, expected_body_count),
                                ],
                                closed_total,
                                expected_total,
                                free_unclosed,
                            )
                        });
                scope.names_record(*angle_record_index)
                    && opposite_angle.is_none_or(|located| scope.names_record(located.value))
                    && second_side.is_none_or(|side| {
                        side.angle_record_index != *angle_record_index
                            && scope.names_record(side.angle_record_index)
                    })
                    && (closed_groups_hold || unclosed_groups_complete)
            }
            records::feature::scope::DesignScopePayload::Loft(Some(construction)) => {
                (construction.section_records.is_empty()
                    || crate::design::feature_project::sweep_loft::loft_groups(
                        construction,
                        &groups,
                        unclosed,
                    )
                    .is_ok())
                    && loft_flags_hold(scope, construction)
                    && loft_merge_flag_holds(scope, construction)
                    && loft_conditions_hold(scope, construction)
            }
            records::feature::scope::DesignScopePayload::Sweep(Some(
                records::feature::scope::DesignSweepScope {
                    construction:
                        Some(records::feature::path_features::DesignSweepConstruction {
                            operation,
                            operation_offset,
                            values,
                            chain_selection,
                            solid_flag,
                            orientation,
                            profile_scaling,
                            guide_faces,
                            ..
                        }),
                    ..
                },
            )) => {
                let classified =
                    crate::design::feature_project::sweep_loft::sweep_groups(&groups, None);
                let path_count = classified.paths.len();
                let profile_count = classified.sections.len();
                let guide_surface_count = classified.guide_surfaces.len();
                // At most one section group, with a stored selection for each
                // member. It can be one of the unclosed groups.
                let guide_profile_frame = carrier.is_some_and(|carrier| {
                    let mut sections = crate::design::feature_project::sweep_loft::sweep_groups(
                        &groups,
                        Some(carrier),
                    )
                    .sections
                    .into_iter()
                    .filter(|group| !group.holds_only(carrier));
                    let section = sections.next();
                    sections.next().is_none()
                        && section.is_none_or(|group| {
                            !group.members().is_empty()
                                && group.members().iter().all(|member| {
                                    native
                                        .design_entity_selection_operands
                                        .iter()
                                        .any(|operand| {
                                            design_stream(&operand.id) == native_stream
                                                && operand.scope_record_index == scope.record_index
                                                && operand.group_record_index == group.record_index
                                                && operand.record_index() == member.value
                                        })
                                })
                        })
                });
                let body_count = classified.bodies.len();
                let expected_body_count = usize::from(
                    *operation != records::feature::extrude::DesignExtrudeOperation::NewBody,
                );
                let guide_surface_groups = guide_profile_frame
                    // A path alone, or a path and a guide rail.
                    && [1_usize, 2].into_iter().any(|paths| {
                        paths
                            .checked_add(3)
                            .and_then(|count| count.checked_add(expected_body_count))
                            .is_some_and(|expected_total| {
                                roles_fit_with_unclosed(
                                    &[
                                        (path_count, paths),
                                        (profile_count, 2),
                                        (guide_surface_count, 1),
                                        (body_count, expected_body_count),
                                    ],
                                    groups.len(),
                                    expected_total,
                                    unclosed.len(),
                                )
                            })
                    });
                let guideless_groups = SWEEP_GUIDELESS_PATH_COUNTS.iter().any(|&paths| {
                    paths
                        .checked_add(1)
                        .and_then(|count| count.checked_add(expected_body_count))
                        .is_some_and(|expected_total| {
                            roles_fit_with_unclosed(
                                &[
                                    (path_count, paths),
                                    (profile_count, 1),
                                    (guide_surface_count, 0),
                                    (body_count, expected_body_count),
                                ],
                                groups.len(),
                                expected_total,
                                unclosed.len(),
                            )
                        })
                });
                let guide_faces_hold = guide_faces.is_none_or(|record| {
                    unclosed.contains(&record)
                        || groups.iter().any(|group| {
                            group.record_index == record
                                && group.role() == DesignOperandRole::ROLE_0X5
                        })
                });
                (guide_surface_groups || guideless_groups && carrier_held)
                    && guide_faces_hold
                    && sweep_flag_holds(scope, *operation_offset, *solid_flag)
                    && chain_selection.is_none_or(|flag| {
                        flag.set().is_some()
                            && flag.offset.checked_sub(*operation_offset)
                                == u64::try_from(
                                    crate::layout::six_lane_sweep_controls::CHAIN_SELECTION_FLAG,
                                )
                                .ok()
                    })
                    && sweep_controls_hold(
                        *operation_offset,
                        values.len(),
                        *solid_flag,
                        *orientation,
                        profile_scaling.is_some(),
                    )
            }
            records::feature::scope::DesignScopePayload::Sweep(Some(_)) => carrier_held,
            _ => false,
        };
        if !valid {
            push_constant_finding(
                findings,
                Check::NativeLinks,
                "Fusion Design path-feature operand roles conflict with its construction",
                Some(scope.id.clone()),
            );
        }
    }
}

const SWEEP_GUIDELESS_PATH_COUNTS: [usize; 2] = [1, 2];

fn roles_fit_with_unclosed(
    counts: &[(usize, usize)],
    closed_total: usize,
    expected_total: usize,
    unclosed: usize,
) -> bool {
    counts.iter().all(|(closed, expected)| closed <= expected)
        && counts.iter().map(|(closed, _)| closed).sum::<usize>() == closed_total
        && closed_total <= expected_total
        && closed_total
            .checked_add(unclosed)
            .is_some_and(|total| total >= expected_total)
}

const LOFT_TRAILER_MIN_DISTANCE: usize = {
    use crate::layout::{
        compact_loft_operation_prefix as compact, standard_loft_operation_prefix as standard,
    };
    let compact_body = compact::ALL_ONES - compact::OPERATION;
    let standard_body = standard::MARKED_REFERENCE + 1 - standard::OPERATION;
    let body = if compact_body < standard_body {
        compact_body
    } else {
        standard_body
    };
    body + crate::layout::loft_scope_body_head::LEN + 2 + 4
};

fn loft_flags_hold(
    scope: &records::feature::scope::DesignParameterScope,
    construction: &records::feature::path_features::DesignLoftConstruction,
) -> bool {
    match (construction.closed_flag, construction.solid_flag) {
        (None, None) => true,
        (Some(closed), Some(solid)) => {
            let first = u64::try_from(LOFT_TRAILER_MIN_DISTANCE)
                .ok()
                .and_then(|distance| construction.operation_offset.checked_add(distance));
            construction.section_records.len() >= 2
                && closed.offset.checked_add(1) == Some(solid.offset)
                && first.is_some_and(|first| closed.offset >= first)
                && solid.offset < scope.reference_count_offset()
                && construction.has_four_flags(scope.byte_offset())
        }
        _ => false,
    }
}

fn loft_merge_flag_holds(
    scope: &records::feature::scope::DesignParameterScope,
    construction: &records::feature::path_features::DesignLoftConstruction,
) -> bool {
    construction.merge_flag.is_none_or(|merge| {
        construction.has_four_flags(scope.byte_offset())
            && merge.offset.checked_add(1) == Some(construction.operation_offset)
    })
}

fn loft_conditions_hold(
    scope: &records::feature::scope::DesignParameterScope,
    construction: &records::feature::path_features::DesignLoftConstruction,
) -> bool {
    let conditions = [construction.last_condition, construction.first_condition];
    conditions
        .iter()
        .flatten()
        .is_sorted_by(|last, first| last.offset < first.offset)
        && conditions.into_iter().flatten().all(|condition| {
            condition.offset > construction.operation_offset
                && condition.offset < scope.reference_count_offset()
                && [condition.angle_owner, condition.weight_owner]
                    .into_iter()
                    .flatten()
                    .all(|owner| scope.names_record(owner))
        })
}

fn sweep_flag_holds(
    scope: &records::feature::scope::DesignParameterScope,
    operation_offset: u64,
    solid_flag: Option<records::feature::path_features::DesignStoredFlag>,
) -> bool {
    use crate::layout::{compact_sweep_prologue as compact, standard_sweep_prologue as standard};
    solid_flag.is_none_or(|flag| {
        operation_offset
            .checked_sub(scope.byte_offset())
            .and_then(|offset| usize::try_from(offset).ok())
            .is_some_and(|offset| offset == compact::OPERATION || offset == standard::OPERATION)
            && flag.offset < scope.reference_count_offset()
    })
}

fn sweep_controls_hold(
    operation_offset: u64,
    lanes: usize,
    solid_flag: Option<records::feature::path_features::DesignStoredFlag>,
    orientation: Option<records::feature::path_features::DesignSweepOrientation>,
    is_scaled: bool,
) -> bool {
    use records::feature::path_features::{
        DesignSweepBodyForm, DesignSweepOrientation, DesignSweepOrientationKind,
    };
    let stands = |delta: Option<usize>, offset: u64| {
        delta.and_then(|delta| operation_offset.checked_add(u64::try_from(delta).ok()?))
            == Some(offset)
    };
    let kind = orientation.and_then(DesignSweepOrientation::kind);
    let placed = (solid_flag.is_none() && orientation.is_none())
        || DesignSweepBodyForm::of_lanes(lanes).iter().any(|form| {
            solid_flag.is_none_or(|flag| stands(form.solid_flag(), flag.offset))
                && orientation.is_none_or(|orientation| {
                    stands(
                        kind.and_then(|kind| form.orientation(kind)),
                        orientation.offset,
                    )
                })
        });
    let follows_rail = kind.is_none_or(DesignSweepOrientationKind::follows_rail);
    placed && (!is_scaled || (lanes == 6 && follows_rail))
}
