// SPDX-License-Identifier: Apache-2.0
//! Validation of edge identity, body recipe, and operand group carriers.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::assembly::body_recipe_reference_table_is_admitted;
use super::{design_stream, push_constant_finding, push_unread_operand_finding, Ctx};
use crate::design::scope_histories::HistoryDraft;
use crate::{design, history};
use cadmpeg_core::decode::{id_from_index, u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records;
use cadmpeg_ir::report::check::{Check, Finding};
use std::collections::HashSet;

pub(super) fn validate_edge_identity_operands<'a>(
    ctx: &Ctx<'a, '_>,
    findings: &mut Vec<Finding>,
    expected_face_operands: &[records::topology::face::DesignFaceOperand],
    scope_histories: &HistoryDraft,
) -> Result<HashSet<(&'a str, u32)>, CodecError> {
    let native = ctx.native;
    let records_by_index = &ctx.records_by_index;
    let scopes_by_index = &ctx.scopes_by_index;
    let operand_groups_by_index = &ctx.operand_groups_by_index;
    let mut expected_edge_identity_operands = ctx.documents.bind(
        match ctx.ir.native.own(ctx.token) {
            Some(namespace) => {
                cadmpeg_f3d_native::native::load_edge_identity_operands_for_validate(
                    ctx.decode,
                    namespace,
                    ctx.ir.fragment,
                )?
            }
            None => Vec::new(),
        },
        |operand| &operand.id,
        |operands, histories| {
            history::selection::bind_edge_identity_history(
                operands,
                &native.design_construction_operand_identities,
                &native.design_parameter_scopes,
                histories,
                scope_histories,
                &HashSet::new(),
            );
            Ok::<_, CodecError>(())
        },
    )?;
    history::selection::bind_edge_identity_bounded_face_rules(
        &mut expected_edge_identity_operands,
        expected_face_operands,
    );
    let expected_edge_identity_operands = expected_edge_identity_operands
        .iter()
        .map(|operand| (operand.id.as_str(), operand))
        .collect::<std::collections::HashMap<_, _>>();
    let mut edge_identity_slots = HashSet::new();
    let mut edge_identity_records = HashSet::new();
    for operand in &native.design_edge_identity_operands {
        let native_stream = design_stream(&operand.id);
        let scope = scopes_by_index.get(&(native_stream, operand.scope_record_index));
        let group = operand_groups_by_index.get(&(native_stream, operand.group_record_index));
        let header = records_by_index.get(&(native_stream, operand.record_index()));
        let valid = scope.is_some_and(|scope| {
            matches!(
                design::design_feature_family(&scope.kind()),
                Some(design::DesignFeatureFamily::Fillet | design::DesignFeatureFamily::Chamfer)
            )
        }) && group.is_some_and(|group| {
            group.scope_record_index == operand.scope_record_index
                && usize::try_from(operand.group_member_ordinal)
                    .ok()
                    .and_then(|ordinal| group.members().get(ordinal).map(|member| &member.value))
                    == Some(&operand.record_index())
        }) && header.is_some_and(|header| {
            header.byte_offset == operand.byte_offset() && header.class_tag == operand.class_tag
        }) && expected_edge_identity_operands.get(operand.id.as_str())
            == Some(&operand)
            && edge_identity_slots.insert((
                native_stream,
                operand.group_record_index,
                operand.group_member_ordinal,
            ))
            && edge_identity_records.insert((native_stream, operand.record_index()));
        if !valid {
            push_constant_finding(
                findings,
                Check::NativeLinks,
                "Fusion Design edge identity operand has an invalid fixed frame",
                Some(operand.id.clone()),
            );
        }
    }
    Ok(edge_identity_records)
}

pub(super) fn validate_body_recipe_operands<'a>(
    decode: &DecodeContext<'_>,
    ctx: &Ctx<'a, '_>,
    findings: &mut Vec<Finding>,
    scope_histories: &HistoryDraft,
) -> Result<HashSet<(&'a str, u32)>, CodecError> {
    let native = ctx.native;
    let records_by_index = &ctx.records_by_index;
    let scopes_by_index = &ctx.scopes_by_index;
    let operand_groups_by_index = &ctx.operand_groups_by_index;
    let recipes_by_id = &ctx.recipes_by_id;
    let mut expected_operands = match ctx.ir.native.own(ctx.token) {
        Some(namespace) => cadmpeg_f3d_native::native::load_body_recipe_operands_for_validate(
            decode,
            namespace,
            ctx.ir.fragment,
        )?,
        None => Vec::new(),
    };
    design::decode::operands::body_recipes::bind_body_recipe_operand_candidates(
        &mut expected_operands,
        &native.construction_recipes,
        &native.persistent_subentity_tags,
        &native.design_parameter_scopes,
    );
    let mut losses = history::body_recipe_operands::bind_body_recipe_operand_history_candidates(
        &mut expected_operands,
        &native.construction_recipes,
        &native.design_parameter_scopes,
        &native.design_component_naming_spaces,
        &native.asm_histories,
    );
    history::combine_tools::bind_combine_tools(
        &mut expected_operands,
        &native.construction_recipes,
        &native.design_parameter_scopes,
        history::combine_tools::ComponentSources {
            naming_spaces: &native.design_component_naming_spaces,
            bindings: &native.design_body_bindings,
        },
        &native.asm_histories,
        &mut losses,
    );
    history::body_recipe_sources::bind(
        &mut expected_operands,
        &native.construction_recipes,
        &native.design_parameter_scopes,
        &native.design_component_naming_spaces,
        &native.asm_histories,
        scope_histories,
    );
    let expected_operands = expected_operands
        .iter()
        .map(|operand| (operand.id.as_str(), operand))
        .collect::<std::collections::HashMap<_, _>>();
    let mut member_slots = HashSet::new();
    let mut operand_records = HashSet::new();
    for operand in &native.design_body_recipe_operands {
        let native_stream = design_stream(&operand.id);
        let scope = scopes_by_index.get(&(native_stream, operand.scope_record_index));
        let header = records_by_index.get(&(native_stream, operand.record_index()));
        let recipe = recipes_by_id.get(operand.recipe_id.as_str());
        let valid_owner = scope.is_some_and(|scope| match operand.owner {
            records::topology::body_recipe::DesignOperandOwner::Group {
                group_record_index,
                group_member_ordinal,
            } => operand_groups_by_index
                .get(&(native_stream, group_record_index))
                .is_some_and(|group| {
                    group.scope_record_index == operand.scope_record_index
                        && usize::try_from(group_member_ordinal)
                            .ok()
                            .and_then(|ordinal| {
                                group.members().get(ordinal).map(|member| &member.value)
                            })
                            == Some(&operand.record_index())
                }),
            records::topology::body_recipe::DesignOperandOwner::ScopeReference {
                scope_reference_ordinal,
            } => {
                (scope.kind()
                    == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Hole
                    || (!scope_reference_ordinal.is_multiple_of(2)
                        && scope.combine_operation().is_some_and(|operation| {
                            operation.target_record_index == operand.record_index()
                                || operation
                                    .tools
                                    .iter()
                                    .any(|tool| tool.record_index == operand.record_index())
                        })))
                    && usize::try_from(scope_reference_ordinal)
                        .ok()
                        .and_then(|ordinal| scope.reference_members().values().nth(ordinal))
                        == Some(&operand.record_index())
            }
        });
        let valid = valid_owner
            && header.is_some_and(|header| {
                header.byte_offset == operand.byte_offset() && header.class_tag == operand.class_tag
            })
            && body_recipe_reference_table_is_admitted(
                scope.copied(),
                operand.owner.group().and_then(|(group_record_index, _)| {
                    operand_groups_by_index
                        .get(&(native_stream, group_record_index))
                        .copied()
                }),
                operand,
            )
            && recipe.is_some_and(|recipe| {
                design_stream(&recipe.id) == native_stream
                    && recipe.kind == records::recipes::ConstructionRecipeKind::Body
                    && recipe.byte_offset > operand.context_id_offset()
                    && recipe.byte_offset < operand.next_byte_offset()
                    && body_recipe_design_is_framed(recipe, operand.next_record_index())
            })
            && expected_operands.get(operand.id.as_str()) == Some(&operand)
            && member_slots.insert((native_stream, operand.scope_record_index, operand.owner))
            && operand_records.insert((native_stream, operand.record_index()));
        if !valid {
            push_constant_finding(
                findings,
                Check::NativeLinks,
                "Fusion Design body recipe operand has an invalid nested frame",
                Some(operand.id.clone()),
            );
        }
    }
    Ok(operand_records)
}

/// Whether the Design id and the selector of a body recipe stand in its last
/// entry, or in the indexed header `next_record_index` that closes a recipe
/// without entries.
fn body_recipe_design_is_framed(
    recipe: &records::recipes::ConstructionRecipe,
    next_record_index: u32,
) -> bool {
    let Some((id, selector)) = recipe
        .design
        .as_ref()
        .and_then(|design| Some((&design.id, design.selector?)))
    else {
        return false;
    };
    let selector_follows_id = u64::try_from(id.value.len())
        .ok()
        .and_then(|length| id.offset.checked_add(length))
        == Some(selector.byte_offset);
    // The key, eight zero bytes, the count of further items and the length of
    // the family name.
    let entry_frame = selector
        .byte_offset
        .checked_add(20)
        .is_some_and(|name_at| name_at <= recipe.byte_offset);
    let header_frame = recipe
        .byte_offset
        .checked_add(u64_from_index(b"body_recipe_data".len()))
        .and_then(|offset| offset.checked_add(12))
        == Some(id.offset)
        && selector.value == next_record_index;
    selector_follows_id && selector.value != 0 && (entry_frame || header_frame)
}

pub(super) fn validate_operand_group_carriers<'a>(
    ctx: &Ctx<'a, '_>,
    findings: &mut Vec<Finding>,
    operand_identity_groups: &HashSet<(&'a str, u32)>,
    edge_identity_records: &HashSet<(&'a str, u32)>,
    body_recipe_operand_records: &HashSet<(&'a str, u32)>,
    edge_operand_records: &HashSet<(&'a str, u32)>,
    edge_treatment_vertex_records: &HashSet<(&'a str, u32)>,
) {
    let native = ctx.native;
    let mut identities = std::collections::HashMap::new();
    for op in &native.design_edge_identity_operands {
        identities
            .entry((
                design_stream(&op.id),
                op.scope_record_index,
                op.group_record_index,
            ))
            .or_insert_with(Vec::new)
            .push(op);
    }
    for members in identities.values_mut() {
        members.sort_by_key(|op| op.group_member_ordinal);
    }
    let selections = native
        .design_entity_selection_operands
        .iter()
        .map(|op| {
            (
                (
                    design_stream(&op.id),
                    op.scope_record_index,
                    op.group_record_index,
                ),
                op.group_member_ordinal,
                op.record_index(),
            )
        })
        .collect::<HashSet<_>>();
    let faces = native
        .design_face_operands
        .iter()
        .filter_map(|op| {
            Some((
                (
                    design_stream(&op.id),
                    op.scope_record_index,
                    op.group_record_index()?,
                ),
                op.group_member_ordinal()?,
                op.record_index(),
            ))
        })
        .collect::<HashSet<_>>();
    let bodies = native
        .design_body_recipe_operands
        .iter()
        .filter_map(|op| {
            let (group, ordinal) = op.owner.group()?;
            Some((
                (design_stream(&op.id), op.scope_record_index, group),
                ordinal,
                op.record_index(),
            ))
        })
        .collect::<HashSet<_>>();
    let mut last_ordinal = std::collections::HashMap::new();
    for group in &native.design_construction_operand_groups {
        let ordinal = last_ordinal
            .entry((
                design_stream(&group.id),
                group.scope_record_index,
                group.record_index,
            ))
            .or_insert(group.scope_reference_ordinal);
        *ordinal = (*ordinal).max(group.scope_reference_ordinal);
    }
    for group in &native.design_construction_operand_groups {
        let native_stream = design_stream(&group.id);
        let key = (native_stream, group.scope_record_index, group.record_index);
        let identity_members = identities.get(&key).map(Vec::as_slice).unwrap_or_default();
        let has_exact_identity_members = !group.members().is_empty()
            && identity_members.len() == group.members().len()
            && identity_members
                .iter()
                .enumerate()
                .all(|(ordinal, operand)| {
                    usize::try_from(operand.group_member_ordinal) == Ok(ordinal)
                        && group.members().get(ordinal).map(|member| &member.value)
                            == Some(&operand.record_index())
                        && edge_identity_records.contains(&(native_stream, operand.record_index()))
                });
        let has_exact_entity_selection_members = !group.members().is_empty()
            && group
                .members()
                .iter()
                .map(|member| &member.value)
                .enumerate()
                .all(|(ordinal, record_index)| {
                    id_from_index(ordinal)
                        .is_some_and(|ordinal| selections.contains(&(key, ordinal, *record_index)))
                });
        let has_exact_face_members = !group.members().is_empty()
            && group
                .members()
                .iter()
                .map(|member| &member.value)
                .enumerate()
                .all(|(ordinal, record_index)| {
                    id_from_index(ordinal)
                        .is_some_and(|ordinal| faces.contains(&(key, ordinal, *record_index)))
                });
        let has_exact_body_recipe_members = !group.members().is_empty()
            && group
                .members()
                .iter()
                .map(|member| &member.value)
                .enumerate()
                .all(|(ordinal, record_index)| {
                    id_from_index(ordinal).is_some_and(|ordinal| {
                        bodies.contains(&(key, ordinal, *record_index))
                            && body_recipe_operand_records.contains(&(native_stream, *record_index))
                    })
                });
        let has_exact_topology_recipe_members = !group.members().is_empty()
            && group
                .members()
                .iter()
                .map(|member| &member.value)
                .all(|record_index| {
                    edge_operand_records.contains(&(native_stream, *record_index))
                        || edge_treatment_vertex_records.contains(&(native_stream, *record_index))
                });
        let has_exact_sketch_profile_member = group.members().len() == 1
            && ctx
                .scopes_by_index
                .get(&(native_stream, group.scope_record_index))
                .is_some_and(|scope| {
                    scope
                        .extrude_profile()
                        .or(scope.sweep_profile())
                        .or(scope.base_flange_profile())
                        .is_some_and(|profile| {
                            group
                                .members()
                                .iter()
                                .map(|member| member.value)
                                .eq([profile.record_index])
                        })
                });
        let has_exact_native_profile_members = group.extrude_role()
            == Some(records::topology::extrude_selection::DesignExtrudeOperandRole::Profile)
            && ctx
                .scopes_by_index
                .get(&(native_stream, group.scope_record_index))
                .and_then(|scope| scope.extrude_native_profiles())
                .is_some_and(|profiles| {
                    group
                        .members()
                        .iter()
                        .map(|member| member.value)
                        .eq(profiles.iter().map(|profile| profile.record_index))
                });
        let has_exact_group_members = !group.members().is_empty()
            && group
                .members()
                .iter()
                .map(|member| &member.value)
                .all(|record_index| {
                    last_ordinal
                        .get(&(native_stream, group.scope_record_index, *record_index))
                        .is_some_and(|ordinal| *ordinal > group.scope_reference_ordinal)
                });
        let has_exact_full_round_member = ctx
            .scopes_by_index
            .get(&(native_stream, group.scope_record_index))
            .and_then(|scope| scope.full_rounds())
            .is_some_and(|list| {
                list.round(group.record_index).is_none_or(|round| {
                    group
                        .members()
                        .iter()
                        .map(|member| member.value)
                        .eq([round.selection.record_index])
                })
            });
        let has_exact_trailing_carrier = group.frame.trailing_records().is_empty()
            || operand_identity_groups.contains(&(native_stream, group.record_index))
            || (group
                .frame
                .trailing_transforms()
                .len()
                .checked_add(group.frame.trailing_dual_transforms().len())
                .and_then(|count| count.checked_add(group.frame.trailing_flags().len()))
                == Some(group.frame.trailing_records().len())
                && group
                    .frame
                    .trailing_records()
                    .iter()
                    .map(|record| &record.value)
                    .all(|record_index| {
                        group
                            .frame
                            .trailing_transforms()
                            .iter()
                            .any(|transform| transform.record_index() == *record_index)
                            || group
                                .frame
                                .trailing_dual_transforms()
                                .iter()
                                .any(|transform| transform.record_index == *record_index)
                            || group
                                .frame
                                .trailing_flags()
                                .iter()
                                .any(|flag| flag.record_index == *record_index)
                    }));
        let has_exact_member_carrier = operand_identity_groups
            .contains(&(native_stream, group.record_index))
            || has_exact_identity_members
            || has_exact_entity_selection_members
            || has_exact_face_members
            || has_exact_body_recipe_members
            || has_exact_topology_recipe_members
            || has_exact_sketch_profile_member
            || has_exact_native_profile_members
            || has_exact_full_round_member
            || has_exact_group_members;
        if !has_exact_member_carrier {
            push_unread_operand_finding(
                findings,
                Check::NativeLinks,
                "Fusion Design construction operand group has no exact typed member",
                Some(group.id.clone()),
            );
        }
        if !has_exact_trailing_carrier {
            push_constant_finding(
                findings,
                Check::NativeLinks,
                "Fusion Design construction operand group has no exact trailing carrier",
                Some(group.id.clone()),
            );
        }
    }
}

pub(super) fn recipe_program_operand_length(
    kind: records::recipes::ConstructionRecipeKind,
) -> Option<u64> {
    match kind {
        records::recipes::ConstructionRecipeKind::Face => Some(16),
        records::recipes::ConstructionRecipeKind::BoundedFace => Some(24),
        records::recipes::ConstructionRecipeKind::Body
        | records::recipes::ConstructionRecipeKind::Edge
        | records::recipes::ConstructionRecipeKind::Vertex => None,
    }
}

pub(super) fn recipe_reference_frames_match(
    actual: &[records::dimensions::DesignRecipeReference],
    expected: &[records::dimensions::DesignRecipeReference],
    ignore_derived_candidates: bool,
) -> bool {
    if !ignore_derived_candidates {
        return actual == expected;
    }
    actual.len() == expected.len()
        && actual.iter().zip(expected).all(|(actual, expected)| {
            actual.selector == expected.selector
                && actual.selector_offset == expected.selector_offset
                && actual.token == expected.token
                && actual.token_integer == expected.token_integer
                && actual.discriminator == expected.discriminator
                && actual.token_offset == expected.token_offset
                && actual.design_reference == expected.design_reference
                && actual.design_reference_offset == expected.design_reference_offset
        })
}

#[cfg(test)]
mod tests {
    use super::body_recipe_design_is_framed;
    use cadmpeg_f3d_native::records::identity::RecordedValue;
    use cadmpeg_f3d_native::records::recipes::{
        ConstructionRecipe, ConstructionRecipeDesign, ConstructionRecipeKind,
        ConstructionRecipeSelector,
    };

    const NAME_AT: u64 = 1000;

    fn recipe(id_at: u64, selector_at: u64, selector: u32) -> ConstructionRecipe {
        ConstructionRecipe {
            id: "f3d:Design/BulkStream.dat:construction-recipe#1000".into(),
            byte_offset: NAME_AT,
            kind: ConstructionRecipeKind::Body,
            design: Some(ConstructionRecipeDesign {
                id: RecordedValue {
                    value: "111".into(),
                    offset: id_at,
                },
                selector: Some(ConstructionRecipeSelector {
                    value: selector,
                    byte_offset: selector_at,
                }),
            }),
            recipe_index: 0,
            record_index: None,
        }
    }

    #[test]
    fn a_body_recipe_stores_its_design_before_the_family_name_or_in_the_closing_header() {
        for (selector_at, selector, framed) in [
            // The last entry, without and with a further item.
            (NAME_AT - 20, 5, true),
            (NAME_AT - 44, 5, true),
            (NAME_AT - 44, 0, false),
            (NAME_AT - 19, 5, false),
            (NAME_AT + 31, 104, true),
            (NAME_AT + 31, 5, false),
        ] {
            assert_eq!(
                body_recipe_design_is_framed(&recipe(selector_at - 3, selector_at, selector), 104),
                framed,
                "{selector_at} {selector}"
            );
        }
        assert!(!body_recipe_design_is_framed(
            &recipe(NAME_AT - 48, NAME_AT - 44, 5),
            104
        ));
    }
}
