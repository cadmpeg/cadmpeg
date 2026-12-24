// SPDX-License-Identifier: Apache-2.0
//! Validation of path feature operand roles.

use super::{design_stream, push_constant_finding, Ctx};
use crate::records;
use crate::records::topology::extrude_selection::DesignOperandRole;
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

/// Validate the operand-group roles of path-feature scopes. The groups are
/// design-intent records, so a document without them has nothing to check.
/// An unclosed group stands for at most one group of unknown role and
/// satisfies a list entry or target that names it. A scope with unclosed
/// groups passes when its closed groups fit its construction and the distinct
/// unclosed groups that no entry or target names cover the missing groups.
pub(super) fn validate_path_feature_operand_roles(ctx: &Ctx, findings: &mut Vec<Finding>) {
    if !ctx.holds_design_intent() {
        return;
    }
    let native = ctx.native;
    // A Pipe construction's complete group relation is admitted with the
    // native records; Intersect has no assigned role sequence.
    for scope in native.design_parameter_scopes.iter().filter(|scope| {
        scope.has_path_construction()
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
        let valid = match &scope.payload() {
            records::feature::scope::DesignScopePayload::Revolve(Some(
                crate::records::feature::path_features::DesignRevolveConstruction {
                    operation,
                    travel,
                    angle_record_index,
                    opposite_angle,
                    second_side,
                    ..
                },
            )) => {
                let body_count = role_count(DesignOperandRole::BODIES_A)
                    + role_count(DesignOperandRole::BODIES_B);
                let expected_body_count = usize::from(
                    *operation != records::feature::extrude::DesignExtrudeOperation::NewBody,
                );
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
                let expected_group_count = 2 + expected_body_count + target_groups.len();
                let closed_groups_hold = target_groups.iter().all(target_group)
                    && groups.len() == expected_group_count
                    && role_count(DesignOperandRole::ROLE_0X21) == 1
                    && role_count(DesignOperandRole::PROFILE) == 1
                    && body_count == expected_body_count;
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
                    && closed_target_count + unclosed_target_count == target_groups.len()
                    && groups
                        .iter()
                        .filter(|group| group.role() == DesignOperandRole::ROLE_0X5)
                        .all(|group| {
                            target_groups.contains(&group.record_index)
                                && group.members().len() == 1
                        })
                    && roles_fit_with_unclosed(
                        &[
                            (role_count(DesignOperandRole::ROLE_0X21), 1),
                            (role_count(DesignOperandRole::PROFILE), 1),
                            (body_count, expected_body_count),
                        ],
                        groups.len() - closed_target_count,
                        2 + expected_body_count,
                        free_unclosed,
                    );
                scope
                    .reference_members()
                    .values()
                    .any(|value| value == angle_record_index)
                    && opposite_angle.is_none_or(|located| {
                        scope
                            .reference_members()
                            .values()
                            .any(|value| value == &located.value)
                    })
                    && second_side.is_none_or(|side| {
                        side.angle_record_index != *angle_record_index
                            && scope
                                .reference_members()
                                .values()
                                .any(|value| value == &side.angle_record_index)
                    })
                    && (closed_groups_hold || unclosed_groups_complete)
            }
            records::feature::scope::DesignScopePayload::Loft(Some(construction)) => {
                (construction.section_records.is_empty()
                    || crate::design::feature_project::sweep_loft::loft_groups(
                        construction,
                        &groups,
                    )
                    .is_ok()
                    || loft_lists_fit_with_unclosed(construction, &groups, unclosed))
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
                            solid_flag,
                            orientation,
                            profile_scaling,
                            ..
                        }),
                    ..
                },
            )) => {
                let path_count = role_count(DesignOperandRole::ROLE_0X5);
                let profile_count = role_count(DesignOperandRole::PROFILE);
                let guide_surface_count = role_count(DesignOperandRole::FACES);
                let guide_profile_frame = scope.sweep_profile().is_some_and(|profile| {
                    let profile_groups = || {
                        groups
                            .iter()
                            .filter(|group| group.role() == DesignOperandRole::PROFILE)
                    };
                    profile_groups()
                        .filter(|group| {
                            group
                                .members()
                                .iter()
                                .map(|member| member.value)
                                .eq([profile.record_index])
                        })
                        .count()
                        == 1
                        && profile_groups()
                            .filter(|group| {
                                !group
                                    .members()
                                    .iter()
                                    .map(|member| member.value)
                                    .eq([profile.record_index])
                            })
                            .filter(|group| {
                                !group.members().is_empty()
                                    && group.members().iter().map(|member| &member.value).all(
                                        |member| {
                                            native.design_entity_selection_operands.iter().any(
                                                |operand| {
                                                    design_stream(&operand.id) == native_stream
                                                        && operand.scope_record_index
                                                            == scope.record_index
                                                        && operand.group_record_index
                                                            == group.record_index
                                                        && operand.record_index() == *member
                                                },
                                            )
                                        },
                                    )
                            })
                            .count()
                            == 1
                });
                let body_count = role_count(DesignOperandRole::BODIES_A)
                    + role_count(DesignOperandRole::BODIES_B);
                let common_roles =
                    (profile_count == 1 && guide_surface_count == 0 && matches!(path_count, 1 | 2))
                        || (profile_count == 2
                            && guide_surface_count == 1
                            && path_count == 1
                            && guide_profile_frame);
                let closed_groups_hold = common_roles
                    && match operation {
                        records::feature::extrude::DesignExtrudeOperation::NewBody => {
                            groups.len() == path_count + profile_count + guide_surface_count
                                && body_count == 0
                        }
                        records::feature::extrude::DesignExtrudeOperation::Join
                        | records::feature::extrude::DesignExtrudeOperation::Cut
                        | records::feature::extrude::DesignExtrudeOperation::Intersect => {
                            guide_surface_count == 0
                                && groups.len() == path_count + 2
                                && body_count == 1
                        }
                    };
                let expected_body_count = usize::from(
                    *operation != records::feature::extrude::DesignExtrudeOperation::NewBody,
                );
                let unclosed_groups_complete = SWEEP_GUIDELESS_PATH_COUNTS.iter().any(|&paths| {
                    !unclosed.is_empty()
                        && roles_fit_with_unclosed(
                            &[
                                (path_count, paths),
                                (profile_count, 1),
                                (guide_surface_count, 0),
                                (body_count, expected_body_count),
                            ],
                            groups.len(),
                            paths + 1 + expected_body_count,
                            unclosed.len(),
                        )
                });
                (closed_groups_hold || unclosed_groups_complete)
                    && sweep_flag_holds(scope, *operation_offset, *solid_flag)
                    && sweep_controls_hold(
                        *operation_offset,
                        values.len(),
                        *solid_flag,
                        *orientation,
                        profile_scaling.is_some(),
                    )
            }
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

/// The role counts of one Sweep construction form, before its body group.
/// The path-group counts of a Sweep with one profile group and no closed
/// guide-surface group.
const SWEEP_GUIDELESS_PATH_COUNTS: [usize; 2] = [1, 2];

/// Whether closed groups, given as `(closed, expected)` counts per role, can
/// complete to `expected_total` groups with `unclosed` free members that each
/// stand for at most one group: no role exceeds its expected count, every
/// closed group has a counted role, and the free members cover the shortfall.
fn roles_fit_with_unclosed(
    counts: &[(usize, usize)],
    closed_total: usize,
    expected_total: usize,
    unclosed: usize,
) -> bool {
    counts.iter().all(|(closed, expected)| closed <= expected)
        && counts.iter().map(|(closed, _)| closed).sum::<usize>() == closed_total
        && closed_total <= expected_total
        && closed_total + unclosed >= expected_total
}

/// Whether a Loft's section and rail lists can name their groups when some
/// of its groups are unclosed: each entry names an unclosed member or one
/// closed group of a role its list admits, no two entries name one record,
/// and the closed groups that no entry names, with the unclosed members that
/// no entry names, can form the existing-body group of the operation.
fn loft_lists_fit_with_unclosed(
    construction: &records::feature::path_features::DesignLoftConstruction,
    groups: &[&records::topology::construction::DesignConstructionOperandGroup],
    unclosed: &[u32],
) -> bool {
    use crate::design::feature_project::sweep_loft::{LOFT_RAIL_ROLES, LOFT_SECTION_ROLES};
    let Ok(centerline) = construction.reference_target.map(u32::try_from).transpose() else {
        return false;
    };
    let names = |record_index: u32, roles: &[DesignOperandRole]| {
        let mut matches = groups
            .iter()
            .filter(|group| group.record_index == record_index);
        unclosed.contains(&record_index)
            || (matches
                .next()
                .is_some_and(|group| roles.contains(&group.role()))
                && matches.next().is_none())
    };
    let sections = construction
        .section_records
        .iter()
        .map(|record| record.checked_add(1))
        .collect::<Option<Vec<_>>>();
    let Some(sections) = sections else {
        return false;
    };
    let guides = construction
        .rail_groups
        .iter()
        .copied()
        .chain(centerline)
        .collect::<Vec<_>>();
    let named = sections
        .iter()
        .chain(&guides)
        .copied()
        .collect::<std::collections::HashSet<_>>();
    let expected_body_count = usize::from(
        construction.operation != records::feature::extrude::DesignExtrudeOperation::NewBody,
    );
    let bodies = groups
        .iter()
        .filter(|group| !named.contains(&group.record_index))
        .collect::<Vec<_>>();
    let free_unclosed = unclosed
        .iter()
        .filter(|record_index| !named.contains(record_index))
        .count();
    !unclosed.is_empty()
        && sections.len() >= 2
        && named.len() == sections.len() + guides.len()
        && sections
            .iter()
            .all(|record| names(*record, &LOFT_SECTION_ROLES))
        && guides.iter().all(|record| names(*record, &LOFT_RAIL_ROLES))
        && bodies.len() <= expected_body_count
        && bodies.len() + free_unclosed >= expected_body_count
        && bodies.iter().all(|group| {
            matches!(
                group.role(),
                DesignOperandRole::BODIES_A | DesignOperandRole::BODIES_B
            )
        })
}

/// The fewest bytes from a Loft result operation to its rail-list trailer:
/// the operation to the scope body, the body head, two null references, and
/// the rail count.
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

/// Whether the closed and solid flags of a Loft construction are both absent,
/// or both present as adjacent bytes of the scope body after the body head
/// of a listed standard or compact Loft.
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

/// Whether the tangent-edge merge flag of a Loft construction is absent, or the
/// last of the four flag bytes before the result operation.
fn loft_merge_flag_holds(
    scope: &records::feature::scope::DesignParameterScope,
    construction: &records::feature::path_features::DesignLoftConstruction,
) -> bool {
    construction.merge_flag.is_none_or(|merge| {
        construction.has_four_flags(scope.byte_offset())
            && merge.offset.checked_add(1) == Some(construction.operation_offset)
    })
}

/// Whether the condition words of the Loft ends lie between the result
/// operation and the reference table, the last section's before the first
/// section's, and the scope lists their owners.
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
                    .all(|owner| {
                        scope
                            .reference_members()
                            .values()
                            .any(|member| *member == owner)
                    })
        })
}

/// Whether the solid flag of a Sweep construction is absent, or a byte of the
/// body of a compact or standard scope.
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

/// Whether one body form of a Sweep scope with `lanes` scalar lanes stores both
/// the solid flag and the orientation of the construction at their offsets, and
/// a profile scaling belongs to a six-lane Sweep with a guide rail.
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
