// SPDX-License-Identifier: Apache-2.0
//! Extrude parameter and face-operand consistency.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{design_stream, push_constant_finding, Ctx};
use crate::design;
use crate::design::decode::scopes::extrude::frame_layouts::CLASS_296_TO_FACES;
use crate::design::decode::scopes::extrude::through_all;
use crate::design::extrude_travel::LimitGroups;
use cadmpeg_core::decode::id_from_index;
use cadmpeg_f3d_native::records;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::report::check::Finding;

/// True for a one-sided face target whose stored face-group roles equal
/// `expected` with its termination role removed (DR-360).
pub(super) fn one_sided_face_target_lacks_only_its_termination(
    extent: records::feature::extrude::DesignExtrudeExtent,
    expected: &[records::topology::extrude_selection::DesignExtrudeFaceRole],
    stored: impl Iterator<Item = Option<records::topology::extrude_selection::DesignExtrudeFaceRole>>,
) -> bool {
    use records::topology::extrude_selection::DesignExtrudeFaceRole::Termination;
    extent == records::feature::extrude::DesignExtrudeExtent::OneSidedToFace
        && expected.contains(&Termination)
        && stored.eq(expected
            .iter()
            .copied()
            .filter(|role| *role != Termination)
            .map(Some))
}

pub(super) fn validate_extrude_parameter_operands(ctx: &Ctx, findings: &mut Vec<Finding>) {
    let native = ctx.native;
    let parameters_by_index = &ctx.parameters_by_index;
    for scope in native.design_parameter_scopes.iter().filter(|scope| {
        matches!(
            design::design_feature_family(&scope.kind()),
            Some(design::DesignFeatureFamily::Extrude | design::DesignFeatureFamily::Sweep)
        )
    }) {
        let native_stream = design_stream(&scope.id);
        if design::design_feature_family(&scope.kind())
            == Some(design::DesignFeatureFamily::Extrude)
        {
            let mut profile_groups = native
                .design_construction_operand_groups
                .iter()
                .filter(|group| {
                    design_stream(&group.id) == native_stream
                        && group.scope_record_index == scope.record_index
                        && group.extrude_role()
                            == Some(records::topology::extrude_selection::DesignExtrudeOperandRole::Profile)
                });
            let first_profile_group = profile_groups.next();
            let second_profile_group = profile_groups.next();
            let profile_matches_operand = scope.extrude_profile().is_none_or(|profile| {
                match (first_profile_group, second_profile_group) {
                    (None, _) => {
                        usize::try_from(profile.scope_reference_ordinal)
                            .ok()
                            .and_then(|ordinal| scope.reference_members().values().nth(ordinal))
                            == Some(&profile.record_index)
                    }
                    (Some(group), None) => group.has_member(profile.record_index),
                    (Some(_), Some(_)) => false,
                }
            });
            if !profile_matches_operand {
                push_constant_finding(
                    findings,
                    Check::NativeLinks,
                    "Fusion Design Extrude profile conflicts with its profile operand group",
                    Some(scope.id.clone()),
                );
            }
            let has_body_operands = native
                .design_construction_operand_groups
                .iter()
                .any(|group| {
                    design_stream(&group.id) == native_stream
                        && group.scope_record_index == scope.record_index
                        && group.extrude_role()
                            == Some(records::topology::extrude_selection::DesignExtrudeOperandRole::Bodies)
                });
            let face_operand_group_count = native
                .design_construction_operand_groups
                .iter()
                .filter(|group| {
                    design_stream(&group.id) == native_stream
                        && group.scope_record_index == scope.record_index
                        && group.extrude_role().is_some_and(|role| {
                            matches!(role, records::topology::extrude_selection::DesignExtrudeOperandRole::Faces(_))
                        })
                })
                .count();
            let target_shape_group_count = native
                .design_construction_operand_groups
                .iter()
                .filter(|group| {
                    design_stream(&group.id) == native_stream
                        && group.scope_record_index == scope.record_index
                        && group.role() == DesignOperandRole::ROLE_0X5
                        && group.extrude_role().is_none()
                        && !group.members().is_empty()
                        && group
                            .members()
                            .iter()
                            .map(|member| &member.value)
                            .enumerate()
                            .all(|(ordinal, record_index)| {
                                id_from_index(ordinal).is_some_and(|ordinal| {
                                    native.design_body_recipe_operands.iter().any(|operand| {
                                        design_stream(&operand.id) == native_stream
                                            && operand.scope_record_index == scope.record_index
                                            && operand.owner.group()
                                                == Some((group.record_index, ordinal))
                                            && operand.record_index() == *record_index
                                    })
                                })
                            })
                })
                .count();
            let operation_matches_operands = match scope
                .extrude_prologue()
                .map(records::feature::extrude::DesignExtrudePrologue::operation)
            {
                Some(records::feature::extrude::DesignExtrudeOperation::NewBody) => {
                    !has_body_operands
                }
                Some(
                    records::feature::extrude::DesignExtrudeOperation::Join
                    | records::feature::extrude::DesignExtrudeOperation::Cut
                    | records::feature::extrude::DesignExtrudeOperation::Intersect,
                ) => {
                    has_body_operands
                        || scope.history_state_id().is_none()
                        || (first_profile_group.is_some()
                            && !scope.unclosed_construction_operand_groups.is_empty())
                }
                None => true,
            };
            if ctx.holds_design_intent() && !operation_matches_operands {
                push_constant_finding(
                    findings,
                    Check::NativeLinks,
                    "Fusion Design Extrude operation conflicts with its body operands",
                    Some(scope.id.clone()),
                );
            }
            let Some(prologue) = scope.extrude_prologue() else {
                continue;
            };
            let Some(extrude_extent) = prologue.extent() else {
                continue;
            };
            let parameter_kind_count = |source_kind: &str| {
                scope
                    .owners_among(&native.design_parameter_owners)
                    .filter_map(|owner| {
                        parameters_by_index.get(&(native_stream, owner.parameter_record_index()))
                    })
                    .filter(|parameter| parameter.source_kind() == source_kind)
                    .count()
            };
            let parameter_kind_values = |source_kind: &'static str| {
                scope
                    .owners_among(&native.design_parameter_owners)
                    .filter_map(|owner| {
                        parameters_by_index.get(&(native_stream, owner.parameter_record_index()))
                    })
                    .filter(move |parameter| parameter.source_kind() == source_kind)
                    .map(|parameter| parameter.evaluated_value().get())
            };
            let along_count = parameter_kind_count("AlongDistance");
            let against_count = parameter_kind_count("AgainstDistance");
            let fixed_lanes = scope.fixed_extrude_parameters();
            let lane_count = |source_kind: &str,
                              lane: Option<
                &records::feature::fixed_parameters::DesignFixedExtrudeScalar,
            >| {
                let lane_is_owner = lane.is_some_and(|lane| {
                    scope
                        .owners_at(lane.record_index, &native.design_parameter_owners)
                        .any(|owner| {
                            parameters_by_index
                                .get(&(native_stream, owner.parameter_record_index()))
                                .is_some_and(|parameter| parameter.source_kind() == source_kind)
                        })
                });
                parameter_kind_count(source_kind)
                    .checked_add(usize::from(lane.is_some() && !lane_is_owner))
            };
            let profile_offset_count = lane_count(
                "ProfileOffset",
                fixed_lanes.and_then(|fixed| fixed.profile_offset.as_ref()),
            );
            let side_one_offset_count = lane_count(
                "Side1Offset",
                fixed_lanes.and_then(|fixed| fixed.side_one_offset.as_ref()),
            );
            let fixed_lanes_are_to_face_lanes = fixed_lanes.is_none_or(|fixed| {
                fixed.along_distance.is_none()
                    && fixed.against_distance.is_none()
                    && fixed.side_two_taper_angle.is_none()
            });
            let omitted_zero_side_one_offset = side_one_offset_count.is_some_and(|count| {
                crate::design::face_resolve::extrude_omits_zero_side_one_offset(
                    scope, &prologue, count,
                )
            });
            let mut side_one_offsets = parameter_kind_values("Side1Offset");
            let side_one_offset_is_absent = match side_one_offsets.next() {
                None => true,
                Some(0.0) => side_one_offsets.next().is_none(),
                Some(_) => false,
            };
            let side_two_offset_count = lane_count(
                "Side2Offset",
                fixed_lanes.and_then(|fixed| fixed.side_two_offset.as_ref()),
            );
            let has_fixed_extrude_parameters = scope.fixed_extrude_parameters().is_some();
            let has_fixed_along = scope
                .fixed_extrude_parameters()
                .as_ref()
                .is_some_and(|fixed| fixed.along_distance.is_some());
            let fixed_along_uses_reversal = scope
                .fixed_extrude_parameters()
                .as_ref()
                .and_then(|fixed| fixed.along_distance.as_ref())
                .is_some_and(|distance| {
                    matches!(
                        distance,
                        records::feature::fixed_parameters::DesignFixedExtrudeDistance::DistanceConstruction(_)
                    )
                });
            let has_one_along_carrier = along_count <= 1 && (along_count == 1 || has_fixed_along);
            let has_fixed_against = scope
                .fixed_extrude_parameters()
                .as_ref()
                .is_some_and(|fixed| fixed.against_distance.is_some());
            let has_one_against_carrier =
                against_count <= 1 && (against_count == 1 || has_fixed_against);
            let class_296_two_faces_layout = CLASS_296_TO_FACES.matches_scope(scope);
            let inactive_along_distance = prologue.is_legacy_shifted_to_face()
                && parameter_kind_values("AlongDistance").eq([0.0]);
            let extent_matches_operands = match extrude_extent {
                records::feature::extrude::DesignExtrudeExtent::OneSidedDistance => {
                    has_one_along_carrier
                        && against_count == 0
                        && side_one_offset_is_absent
                        && (!prologue.direction_reversed() || fixed_along_uses_reversal)
                }
                records::feature::extrude::DesignExtrudeExtent::OneSidedToFace => {
                    (along_count == 0 || inactive_along_distance)
                        && fixed_lanes_are_to_face_lanes
                        && against_count == 0
                        && if target_shape_group_count == 1 {
                            side_one_offset_is_absent
                        } else {
                            side_one_offset_count == Some(1) || omitted_zero_side_one_offset
                        }
                }
                records::feature::extrude::DesignExtrudeExtent::TwoSidedToFaces => {
                    along_count == 0
                        && !has_fixed_along
                        && against_count == 0
                        && !has_fixed_against
                        && side_one_offset_count == Some(1)
                        && side_two_offset_count == Some(1)
                        && (!prologue.direction_reversed()
                            || class_296_two_faces_layout
                            || design::decode::operands::construction_groups::extrude_has_selected_termination(scope))
                }
                records::feature::extrude::DesignExtrudeExtent::TwoSidedDistance => {
                    has_one_along_carrier
                        && has_one_against_carrier
                        && side_one_offset_count == Some(0)
                        && !prologue.direction_reversed()
                }
                records::feature::extrude::DesignExtrudeExtent::TwoSidedDistanceThroughAll => {
                    has_one_along_carrier
                        && against_count == 0
                        && !has_fixed_against
                        && side_one_offset_count == Some(0)
                        && side_two_offset_count == Some(0)
                        && !prologue.direction_reversed()
                }
                records::feature::extrude::DesignExtrudeExtent::TwoSidedThroughAllDistance => {
                    along_count == 0
                        && !has_fixed_along
                        && has_one_against_carrier
                        && side_one_offset_count == Some(0)
                        && side_two_offset_count == Some(0)
                }
                records::feature::extrude::DesignExtrudeExtent::TwoSidedDistanceToFace
                | records::feature::extrude::DesignExtrudeExtent::TwoSidedDistanceToFaceControlOne => {
                    along_count == 1
                        && !has_fixed_extrude_parameters
                        && against_count == 0
                        && side_one_offset_count == Some(0)
                        && side_two_offset_count == Some(1)
                        && !prologue.direction_reversed()
                }
                records::feature::extrude::DesignExtrudeExtent::TwoSidedThroughAllToFace => {
                    along_count == 0
                        && !has_fixed_along
                        && against_count == 0
                        && !has_fixed_against
                        && side_one_offset_count == Some(0)
                        && side_two_offset_count == Some(1)
                }
                records::feature::extrude::DesignExtrudeExtent::TwoSidedTargetToDistanceOptionZero => {
                    ((has_one_along_carrier && against_count == 0 && !has_fixed_against)
                        || (along_count == 0 && !has_fixed_along && has_one_against_carrier))
                        && side_one_offset_count == Some(1)
                        && side_two_offset_count == Some(0)
                }
                records::feature::extrude::DesignExtrudeExtent::TwoSidedToTargetsOptionZero
                | records::feature::extrude::DesignExtrudeExtent::TwoSidedToTargetsOptionTwo => {
                    along_count == 0
                        && !has_fixed_along
                        && against_count == 0
                        && !has_fixed_against
                        && side_one_offset_count == Some(1)
                        && side_two_offset_count == Some(1)
                }
                records::feature::extrude::DesignExtrudeExtent::SymmetricDistance => {
                    has_one_along_carrier
                        && against_count == 0
                        && side_one_offset_is_absent
                        && !prologue.direction_reversed()
                }
                records::feature::extrude::DesignExtrudeExtent::TwoSidedThroughAll => {
                    along_count == 0
                        && !has_fixed_extrude_parameters
                        && against_count == 0
                        && side_one_offset_count == Some(0)
                        && side_two_offset_count == Some(0)
                        && !prologue.direction_reversed()
                        && through_all::taper_parameters_match(
                            scope,
                            scope.owners_among(&native.design_parameter_owners)
                                .filter_map(|owner| {
                                    parameters_by_index
                                        .get(&(native_stream, owner.parameter_record_index()))
                                        .copied()
                                }),
                        )
                }
                records::feature::extrude::DesignExtrudeExtent::SymmetricThroughAll => {
                    along_count == 0
                        && !has_fixed_extrude_parameters
                        && against_count == 0
                        && side_one_offset_is_absent
                        && !prologue.direction_reversed()
                }
                records::feature::extrude::DesignExtrudeExtent::OneSidedThroughNext
                | records::feature::extrude::DesignExtrudeExtent::OneSidedThroughAll => {
                    along_count == 0
                        && !has_fixed_extrude_parameters
                        && against_count == 0
                        && side_one_offset_is_absent
                }
            };
            let extrude_start = prologue.start();
            let start_matches_operands = match extrude_start {
                records::feature::extrude::DesignExtrudeStart::ProfilePlane => {
                    profile_offset_count == Some(0)
                }
                records::feature::extrude::DesignExtrudeStart::OffsetProfilePlane
                | records::feature::extrude::DesignExtrudeStart::FromFace => {
                    profile_offset_count == Some(1)
                }
            };
            let target_faces = if scope.extrude_first_target_absent() {
                1_usize
            } else {
                2_usize
            };
            let target_face_group_count = match extrude_extent {
                records::feature::extrude::DesignExtrudeExtent::TwoSidedTargetToDistanceOptionZero => {
                    1usize.checked_sub(target_shape_group_count)
                }
                records::feature::extrude::DesignExtrudeExtent::TwoSidedToTargetsOptionZero
                | records::feature::extrude::DesignExtrudeExtent::TwoSidedToTargetsOptionTwo => {
                    target_faces.checked_sub(target_shape_group_count)
                }
                _ => Some(0),
            };
            let expected_face_group_count =
                target_face_group_count.and_then(|target_face_group_count| {
                    usize::from(
                        matches!(
                            extrude_extent,
                            records::feature::extrude::DesignExtrudeExtent::OneSidedToFace
                        ) && target_shape_group_count == 0,
                    )
                    .checked_add(if matches!(
                        extrude_extent,
                        records::feature::extrude::DesignExtrudeExtent::TwoSidedToFaces
                    ) {
                        target_faces
                    } else {
                        0_usize
                    })?
                    .checked_add(usize::from(matches!(
                        extrude_extent,
                        records::feature::extrude::DesignExtrudeExtent::TwoSidedDistanceToFace
                            | records::feature::extrude::DesignExtrudeExtent::TwoSidedDistanceToFaceControlOne
                            | records::feature::extrude::DesignExtrudeExtent::TwoSidedThroughAllToFace
                    )))?
                    .checked_add(target_face_group_count)?
                    .checked_add(usize::from(matches!(
                        extrude_start,
                        records::feature::extrude::DesignExtrudeStart::FromFace
                    )))
                });
            let mut face_groups = native.design_construction_operand_groups.iter().filter(|group| {
                    design_stream(&group.id) == native_stream
                        && group.scope_record_index == scope.record_index
                        && group.extrude_role().is_some_and(|role| {
                            matches!(role, records::topology::extrude_selection::DesignExtrudeOperandRole::Faces(_))
                        })
                }).collect::<Vec<_>>();
            face_groups.sort_by(|left, right| {
                left.scope_reference_ordinal
                    .cmp(&right.scope_reference_ordinal)
            });
            let expected_face_roles = match (extrude_start, extrude_extent) {
                (start, records::feature::extrude::DesignExtrudeExtent::TwoSidedTargetToDistanceOptionZero
                    | records::feature::extrude::DesignExtrudeExtent::TwoSidedToTargetsOptionZero
                    | records::feature::extrude::DesignExtrudeExtent::TwoSidedToTargetsOptionTwo
                    | records::feature::extrude::DesignExtrudeExtent::TwoSidedThroughAllToFace) => {
                    let mut roles = Vec::new();
                    if start == records::feature::extrude::DesignExtrudeStart::FromFace {
                        roles.push(records::topology::extrude_selection::DesignExtrudeFaceRole::Start);
                    }
                    expected_face_group_count
                        .and_then(|count| count.checked_sub(roles.len()))
                        .map(|terminations| {
                            roles.extend(std::iter::repeat_n(
                                records::topology::extrude_selection::DesignExtrudeFaceRole::Termination,
                                terminations,
                            ));
                            roles
                        })
                }
                (
                    records::feature::extrude::DesignExtrudeStart::FromFace,
                    records::feature::extrude::DesignExtrudeExtent::OneSidedToFace,
                ) if target_shape_group_count == 0 => Some(vec![
                    records::topology::extrude_selection::DesignExtrudeFaceRole::Start,
                    records::topology::extrude_selection::DesignExtrudeFaceRole::Termination,
                ]),
                (start, records::feature::extrude::DesignExtrudeExtent::TwoSidedToFaces) => {
                    let mut roles = Vec::new();
                    if start == records::feature::extrude::DesignExtrudeStart::FromFace {
                        roles.push(records::topology::extrude_selection::DesignExtrudeFaceRole::Start);
                    }
                    roles.extend(std::iter::repeat_n(
                        records::topology::extrude_selection::DesignExtrudeFaceRole::Termination,
                        target_faces,
                    ));
                    Some(roles)
                }
                (records::feature::extrude::DesignExtrudeStart::FromFace, _) => {
                    Some(vec![records::topology::extrude_selection::DesignExtrudeFaceRole::Start])
                }
                (_, records::feature::extrude::DesignExtrudeExtent::OneSidedToFace)
                    if target_shape_group_count == 0 =>
                {
                    Some(vec![records::topology::extrude_selection::DesignExtrudeFaceRole::Termination])
                }
                (_, records::feature::extrude::DesignExtrudeExtent::TwoSidedDistanceToFace
                    | records::feature::extrude::DesignExtrudeExtent::TwoSidedDistanceToFaceControlOne) => {
                    Some(vec![records::topology::extrude_selection::DesignExtrudeFaceRole::Termination])
                }
                _ => Some(Vec::new()),
            };
            let invalid_face_groups_hide_extent_conflict =
                class_296_two_faces_layout && face_operand_group_count == 0;
            let scope_groups = native
                .design_construction_operand_groups
                .iter()
                .filter(|group| {
                    design_stream(&group.id) == native_stream
                        && group.scope_record_index == scope.record_index
                });
            // DR-322: a scope with one distance and no start group, or a
            // one-sided scope whose one group belongs to its first side.
            let selected_start_without_group = matches!(
                extrude_start,
                records::feature::extrude::DesignExtrudeStart::FromFace
            ) && ((matches!(
                extrude_extent,
                records::feature::extrude::DesignExtrudeExtent::OneSidedDistance
                    | records::feature::extrude::DesignExtrudeExtent::SymmetricDistance
            ) && LimitGroups::read(scope, prologue, scope_groups).start_absent)
                || (matches!(
                    extrude_extent,
                    records::feature::extrude::DesignExtrudeExtent::OneSidedThroughAll
                ) && face_groups.is_empty()
                    && target_shape_group_count == 1)
                || (matches!(
                    extrude_extent,
                    records::feature::extrude::DesignExtrudeExtent::OneSidedToFace
                        | records::feature::extrude::DesignExtrudeExtent::OneSidedThroughAll
                ) && face_groups.len() == 1
                    && face_groups.iter().all(|group| {
                        group.extrude_face_role()
                            == Some(records::topology::extrude_selection::DesignExtrudeFaceRole::Termination)
                            && (extrude_extent
                                == records::feature::extrude::DesignExtrudeExtent::OneSidedToFace
                                || group.role() == DesignOperandRole::ROLE_0X5)
                    })));
            // DR-360: a one-sided face target whose roster stores every
            // expected group except its termination group.
            let termination_missing = expected_face_roles.as_deref().is_some_and(|expected| {
                one_sided_face_target_lacks_only_its_termination(
                    extrude_extent,
                    expected,
                    face_groups.iter().map(|group| group.extrude_face_role()),
                )
            });
            if ctx.holds_design_intent()
                && !invalid_face_groups_hide_extent_conflict
                && (!extent_matches_operands
                    || !start_matches_operands
                    || (!selected_start_without_group
                        && !termination_missing
                        && (Some(face_operand_group_count) != expected_face_group_count
                            || expected_face_roles.as_deref().is_none_or(|expected| {
                                face_groups
                                    .iter()
                                    .map(|group| group.extrude_face_role())
                                    .ne(expected.iter().copied().map(Some))
                            }))))
            {
                push_constant_finding(findings, Check::NativeLinks, "Fusion Design Extrude start or extent conflicts with its parameters and face operands", Some(scope.id.clone()));
            }
        }
        if design::design_feature_family(&scope.kind()) == Some(design::DesignFeatureFamily::Sweep)
        {
            let profile_groups = native
                .design_construction_operand_groups
                .iter()
                .filter(|group| {
                    design_stream(&group.id) == native_stream
                        && group.scope_record_index == scope.record_index
                        && group.role() == DesignOperandRole::PROFILE
                })
                .collect::<Vec<_>>();
            let has_guide_surface_group =
                native
                    .design_construction_operand_groups
                    .iter()
                    .any(|group| {
                        design_stream(&group.id) == native_stream
                            && group.scope_record_index == scope.record_index
                            && group.role() == DesignOperandRole::FACES
                    });
            let expected_profile_groups = if has_guide_surface_group { 2 } else { 1 };
            let profile_matches_operand = match scope.sweep_profile() {
                None => profile_groups.len() <= expected_profile_groups,
                Some(profile) => {
                    profile_groups.len() == expected_profile_groups
                        && profile_groups
                            .iter()
                            .filter(|group| {
                                group
                                    .members()
                                    .iter()
                                    .map(|member| member.value)
                                    .eq([profile.record_index])
                            })
                            .count()
                            == 1
                }
            };
            if !profile_matches_operand {
                push_constant_finding(
                    findings,
                    Check::NativeLinks,
                    "Fusion Design Sweep profile conflicts with its profile operand group",
                    Some(scope.id.clone()),
                );
            }
        }
    }
}
