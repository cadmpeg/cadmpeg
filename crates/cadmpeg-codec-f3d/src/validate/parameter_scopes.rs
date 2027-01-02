// SPDX-License-Identifier: Apache-2.0
//! Validation of parameter scopes and their feature operands.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::assembly::{
    as_built_locator_layout, as_built_operand_frame_link, combine_form_frame_holds,
    operand_list_combine_offsets_hold, rigid_alignment_scalars_hold, rigid_group_members_link,
    valid_assembly_operand_path_link, valid_axial_assembly_targets,
    valid_class_307_joint_origin_qualifier, valid_class_363_operand_path_link,
    valid_class_383_operand_path_link, valid_component_insert_role,
    valid_component_pattern_occurrences,
};
use super::work_geometry::{valid_work_plane_construction, valid_work_point_construction};
use super::{
    design_stream, Ctx, EPS_VALIDATE_VALIDATE_PARAMETER_SCOPES_E10,
    EPS_VALIDATE_VALIDATE_PARAMETER_SCOPES_E8,
};
use crate::design;
use crate::design::decode::operands::limit_places::combine_tools::operations;
use crate::design::decode::scopes::extrude::{
    frame_layouts,
    pick_normal::opposed_normal_admitted,
    place_words::extrude_target_words_admitted,
    side_controls::{extrude_side_controls_admitted, shape_target_ordinal_admitted},
};
use crate::layout::{
    assembly_operand_path_wrapper as path_wrapper, surface_ruled_controls as ruled_controls,
};
use crate::metastream::sole_row;
use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::records::entity_header::type_table;
use cadmpeg_f3d_native::records::feature::extrude::cap_profile::DesignExtrudeCapProfile;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::occurrence_transfer::copy_placements_valid;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignJointOriginTransform, DesignParameterScope,
};
use cadmpeg_f3d_native::records::feature::work_geometry::joint_origin::DirectJointOriginCarrier;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignGroupEntity,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeFaceRole, DesignOperandRole,
};
use cadmpeg_f3d_native::{ids, records};
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;
use std::collections::HashSet;

const EPS_CAP_FRAME: f64 = 1.0e-9;

/// Whether each of `rows` names one of `groups` that no earlier row names and
/// that `holds` with the row.
fn hold_one_group_each<'a, Row>(
    rows: &[Row],
    groups: &(impl Iterator<Item = &'a DesignConstructionOperandGroup> + Clone),
    group_of: fn(&Row) -> u32,
    holds: impl Fn(&DesignConstructionOperandGroup, &Row) -> bool,
) -> bool {
    let mut held = HashSet::new();
    rows.iter().all(|row| {
        let index = group_of(row);
        let mut named = groups.clone().filter(|group| group.record_index == index);
        let (Some(group), None) = (named.next(), named.next()) else {
            return false;
        };
        held.insert(index) && group.frame.auxiliary_records.len() == 2 && holds(group, row)
    })
}

fn is_sole_member(group: &DesignConstructionOperandGroup, record_index: u32) -> bool {
    matches!(group.members(), [member] if member.value == record_index)
}

pub(super) fn extrude_limit_faces_hold<'a>(
    scope: &DesignParameterScope,
    groups: &(impl Iterator<Item = &'a DesignConstructionOperandGroup> + Clone),
) -> bool {
    hold_one_group_each(
        scope.extrude_limit_faces(),
        groups,
        |limit| limit.group_record_index,
        |group, limit| {
            group.extrude_face_role().is_some()
                && is_sole_member(group, limit.record_index)
                && !limit.own.is_same_occurrence(&limit.target)
                && limit.face.entity == DesignGroupEntity::Face
        },
    )
}

pub(super) fn extrude_limit_vertices_hold<'a>(
    scope: &DesignParameterScope,
    groups: &(impl Iterator<Item = &'a DesignConstructionOperandGroup> + Clone),
) -> bool {
    hold_one_group_each(
        scope.extrude_limit_vertices(),
        groups,
        |limit| limit.group_record_index,
        |group, limit| {
            group.extrude_face_role() == Some(DesignExtrudeFaceRole::Termination)
                && is_sole_member(group, limit.record_index)
                && !limit.own.is_same_occurrence(&limit.target)
                && limit.slot >= 0
        },
    )
}

pub(super) fn extrude_outside_targets_hold<'a>(
    scope: &DesignParameterScope,
    groups: &(impl Iterator<Item = &'a DesignConstructionOperandGroup> + Clone),
) -> bool {
    hold_one_group_each(
        scope.extrude_outside_targets(),
        groups,
        |outside| outside.group_record_index,
        |group, outside| {
            group.extrude_face_role() == Some(DesignExtrudeFaceRole::Termination)
                && is_sole_member(group, outside.record_index)
                && !outside.own.is_same_occurrence(&outside.target)
                && !outside.names.is_empty()
        },
    )
}

/// Whether the shown end of `scope` names the sole member of a termination group
/// and is away from the profile plane of a one-sided Extrude to a face.
pub(super) fn extrude_shown_end_holds<'a>(
    scope: &DesignParameterScope,
    groups: &(impl Iterator<Item = &'a DesignConstructionOperandGroup> + Clone),
) -> bool {
    let Some(end) = scope.extrude_shown_end() else {
        return true;
    };
    let ends_at_a_face = scope.extrude_prologue().is_some_and(|prologue| {
        prologue.extent()
            == Some(
                cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeExtent::OneSidedToFace,
            )
    });
    let mut named = groups
        .clone()
        .filter(|group| group.record_index == end.group_record_index);
    let (Some(group), None) = (named.next(), named.next()) else {
        return false;
    };
    ends_at_a_face
        && group.extrude_face_role() == Some(DesignExtrudeFaceRole::Termination)
        && is_sole_member(group, end.record_index)
        && end.height.get() != 0.0
}

pub(super) fn extrude_profile_places_hold<'a>(
    scope: &DesignParameterScope,
    groups: &(impl Iterator<Item = &'a DesignConstructionOperandGroup> + Clone),
) -> bool {
    let selects = design::decode::operands::limit_places::selects_profile;
    places_hold(scope.extrude_profile_places(), groups, selects)
}

/// Whether the profile faces of `scope` are one face for each member of one
/// profile group, in member order and in one component.
pub(super) fn extrude_profile_faces_hold<'a>(
    scope: &DesignParameterScope,
    groups: &(impl Iterator<Item = &'a DesignConstructionOperandGroup> + Clone),
) -> bool {
    let faces = scope.extrude_profile_faces();
    let Some(first) = faces.first() else {
        return true;
    };
    let mut named = groups
        .clone()
        .filter(|group| group.record_index == first.group_record_index);
    let (Some(group), None) = (named.next(), named.next()) else {
        return false;
    };
    let mut slots = HashSet::new();
    design::decode::operands::limit_places::selects_profile(group)
        && group.frame.auxiliary_records.len() == 2
        && !first.own.is_same_occurrence(&first.target)
        && faces
            .iter()
            .map(|face| face.record_index)
            .eq(group.members().iter().map(|member| member.value))
        && faces.iter().all(|face| {
            face.group_record_index == first.group_record_index
                && (&face.own, &face.target) == (&first.own, &first.target)
                && (&face.brep_source, face.state_id) == (&first.brep_source, first.state_id)
                && face.face.entity == DesignGroupEntity::Face
                && slots.insert(face.face.slot)
        })
}

/// Whether the cap profile of `scope` has a plane frame and closed regions, and
/// takes the place of a profile that names no registered Sketch.
pub(super) fn extrude_cap_profile_holds(scope: &DesignParameterScope) -> bool {
    scope
        .extrude_cap_profile()
        .is_none_or(|profile| scope.extrude_profile().is_none() && shown_profile_holds(profile))
}

fn shown_profile_holds(profile: &DesignExtrudeCapProfile) -> bool {
    let unit =
        |vector: cadmpeg_ir::math::Vector3| (vector.dot(vector) - 1.0).abs() <= EPS_CAP_FRAME;
    unit(profile.normal)
        && unit(profile.u_axis)
        && profile.normal.dot(profile.u_axis).abs() <= EPS_CAP_FRAME
        && !profile.regions.is_empty()
        && profile
            .regions
            .iter()
            .all(|region| region.loops().all(|ring| !ring.is_empty()))
}

/// Whether the lost members of `scope` have one region for each record, and the
/// records are some of the members of one profile group.
pub(super) fn extrude_lost_members_hold<'a>(
    scope: &DesignParameterScope,
    groups: &(impl Iterator<Item = &'a DesignConstructionOperandGroup> + Clone),
) -> bool {
    scope.extrude_lost_members().is_none_or(|lost| {
        let records = lost.record_indices.iter().copied().collect::<HashSet<_>>();
        scope.extrude_cap_profile().is_none()
            && shown_profile_holds(&lost.shown)
            && lost.shown.regions.len() == lost.record_indices.len()
            && groups.clone().any(|group| {
                design::decode::operands::limit_places::selects_profile(group)
                    && group.members().len() > records.len()
                    && records.iter().all(|record| group.has_member(*record))
            })
    })
}

pub(super) fn operand_places_hold<'a>(
    scope: &DesignParameterScope,
    groups: &(impl Iterator<Item = &'a DesignConstructionOperandGroup> + Clone),
) -> bool {
    use crate::design::decode::operands::limit_places::{places_operands, selects_operand};
    (scope.operand_places.is_empty() || places_operands(scope))
        && places_hold(&scope.operand_places, groups, selects_operand)
}

/// Whether `record` is a tool of the `Combine` `scope` that stores no
/// cross-document body.
fn is_own_tool(scope: &DesignParameterScope, record: u32) -> bool {
    scope.combine_operation().is_some_and(|combine| {
        combine.tools.iter().any(|tool| {
            tool.record_index == record
                && tool.external_identity.is_none()
                && tool.legacy_external_identity.is_none()
        })
    })
}

/// Whether each stored pair of places of a `Combine` belongs to the operation
/// record of one tool without a stored entity and names two places.
pub(super) fn combine_tool_places_hold(scope: &DesignParameterScope) -> bool {
    let mut held = HashSet::new();
    scope.combine_tool_places.iter().all(|located| {
        let places = &located.places;
        let tool = operations(scope)
            .find(|(operation, _)| *operation == places.group_record_index)
            .map(|(_, selection)| selection);
        tool.is_some_and(|tool| {
            held.insert(tool)
                && is_own_tool(scope, tool)
                && !scope
                    .combine_tool_entities
                    .iter()
                    .any(|entity| entity.record_index == tool)
        }) && places.own.keys != places.source.keys
    })
}

/// Whether each stored tool entity of `scope` belongs to one tool of a
/// `Combine` that stores no cross-document body.
pub(super) fn combine_tool_entities_hold(scope: &DesignParameterScope) -> bool {
    let mut held = HashSet::new();
    scope.combine_tool_entities.iter().all(|entity| {
        let operation = operations(scope)
            .find(|(_, selection)| *selection == entity.record_index)
            .map(|(operation, _)| operation);
        held.insert(entity.record_index)
            && is_own_tool(scope, entity.record_index)
            && entity
                .located
                .as_ref()
                .is_none_or(|located| Some(located.places.group_record_index) == operation)
    })
}

fn places_hold<'a>(
    stored: &[DesignProfilePlaces],
    groups: &(impl Iterator<Item = &'a DesignConstructionOperandGroup> + Clone),
    selects: fn(&DesignConstructionOperandGroup) -> bool,
) -> bool {
    hold_one_group_each(
        stored,
        groups,
        |places| places.group_record_index,
        |group, places| selects(group) && places.own.keys != places.source.keys,
    )
}

pub(super) fn ruled_surface_operation_valid(
    scope: &DesignParameterScope,
    operation: &records::feature::surface_ops::DesignRuledSurfaceOperation,
) -> bool {
    let members = scope
        .reference_members()
        .values()
        .copied()
        .collect::<Vec<_>>();
    let at = |field: usize| {
        operation
            .controls_offset()
            .checked_add(field)
            .and_then(|offset| scope.byte_offset().checked_add(u64_from_index(offset)))
    };
    operation.header_holds()
        && at(ruled_controls::ALTERNATE_FACE) == Some(operation.alternate_face_offset)
        && at(ruled_controls::MITERED_CORNER) == Some(operation.corner_offset)
        && at(ruled_controls::RULED_TYPE) == Some(operation.method_offset)
        && operation.distance_owner_record_index != operation.angle_owner_record_index
        && operation.references_hold(&members)
        && operation.direction.as_ref().is_none_or(|direction| {
            operation.method == records::feature::surface_ops::DesignRuledSurfaceMethod::Direction
                && operation.input_record_indices.last() == Some(&direction.carrier_record_index)
                && scope.names_record(direction.selector_record_index)
        })
}

pub(super) fn ruled_surface_inputs_hold(
    scope: &DesignParameterScope,
    operation: &records::feature::surface_ops::DesignRuledSurfaceOperation,
    groups: &[&records::topology::construction::DesignConstructionOperandGroup],
    edges: &[records::topology::edge_identity::DesignEdgeOperand],
) -> bool {
    let stream = design_stream(&scope.id);
    let group = |record: u32| {
        groups
            .iter()
            .copied()
            .find(|group| group.record_index == record)
    };
    let edge = |record: u32| {
        let mut operands = edges.iter().filter(|edge| {
            edge.record_index() == record
                && edge.scope_record_index == scope.record_index
                && design_stream(&edge.id) == stream
        });
        operands.next().filter(|_| operands.next().is_none())
    };
    operation.boundary_groups_hold(group, edge) && operation.input_deviation(group, edge).is_none()
}

/// Whether the ordinal before a shape target stands five bytes before the
/// first-side extent and names the one role-`0x05` group of `scope` in
/// `groups` at its place in the reference table.
pub(super) fn shape_target_ordinal_valid<'a>(
    scope: &DesignParameterScope,
    target: records::feature::extrude::DesignExtrudeTargetOrdinal,
    first_side_extent_offset: u64,
    groups: impl Iterator<Item = &'a records::topology::construction::DesignConstructionOperandGroup>,
) -> bool {
    let named = usize::try_from(target.scope_reference_ordinal)
        .ok()
        .and_then(|ordinal| scope.reference_members().values().nth(ordinal).copied());
    let Some(record_index) = named else {
        return false;
    };
    let mut groups = groups.filter(|group| {
        design_stream(&group.id) == design_stream(&scope.id)
            && group.scope_record_index == scope.record_index
            && group.record_index == record_index
            && group.scope_reference_ordinal == target.scope_reference_ordinal
            && group.role() == DesignOperandRole::ROLE_0X5
            && group.extrude_role().is_none()
    });
    shape_target_ordinal_admitted(target.scope_reference_ordinal)
        && target.scope_reference_ordinal_offset.checked_add(5) == Some(first_side_extent_offset)
        && groups.next().is_some()
        && groups.next().is_none()
}

pub(super) fn validate_parameter_scopes(
    ctx: &Ctx,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    if !ctx.holds_design_intent() {
        return Ok(());
    }
    let native = ctx.native;
    let records_by_index = &ctx.records_by_index;
    let entities_by_suffix = &ctx.entities_by_suffix;
    let mut scope_indices = HashSet::new();
    let mut stream_types_by_stream = std::collections::HashMap::new();
    let mut stream_registrations_by_stream = std::collections::HashMap::new();
    let mut stream_offsets_by_stream = std::collections::HashMap::<&str, Vec<(u64, u32)>>::new();
    for (&(stream, index), header) in records_by_index {
        stream_offsets_by_stream
            .entry(stream)
            .or_default()
            .push((header.byte_offset, index));
    }
    for offsets in stream_offsets_by_stream.values_mut() {
        offsets.sort_unstable();
    }
    let mut scope_owners_by_key = std::collections::HashMap::new();
    for item in &native.design_parameter_owners {
        scope_owners_by_key
            .entry((design_stream(item.id()), item.scope_record_index()))
            .or_insert_with(Vec::new)
            .push(item);
    }
    let mut scope_groups_by_key = std::collections::HashMap::new();
    for item in &native.design_construction_operand_groups {
        scope_groups_by_key
            .entry((design_stream(&item.id), item.scope_record_index))
            .or_insert_with(Vec::new)
            .push(item);
    }
    for scope in &native.design_parameter_scopes {
        let native_stream = design_stream(&scope.id);
        let scope_owners = scope_owners_by_key
            .get(&(native_stream, scope.record_index))
            .into_iter()
            .flatten()
            .copied();
        let scope_groups = scope_groups_by_key
            .get(&(native_stream, scope.record_index))
            .into_iter()
            .flatten()
            .copied();
        let stream_types = stream_types_by_stream
            .entry(native_stream)
            .or_insert_with(|| {
                cadmpeg_f3d_native::ids::stream_entry_name(native_stream)
                    .map(|entry| {
                        design::decode::meta::stream_types_by_entity(&native.design_types, &entry)
                    })
                    .unwrap_or_default()
            });
        let unique_index = scope_indices.insert((native_stream, scope.record_index));
        let entity_link = scope.sketch_entity().map(|binding| {
            entities_by_suffix
                .get(&(native_stream, binding.entity_id.suffix()))
                .is_some_and(|entity| {
                    entity.entity_id == binding.entity_id
                        && binding.entity_reference_offset > scope.byte_offset()
                        && binding.entity_reference_offset < scope.paired_byte_offset()
                })
        });
        let valid_profile_frame =
            |profile: &records::topology::sketch_profile::DesignSketchProfileOperand,
             allow_absent: bool| {
                let header = records_by_index.get(&(native_stream, profile.record_index));
                let entity = entities_by_suffix.get(&(native_stream, profile.entity_id.suffix()));
                usize::try_from(profile.scope_reference_ordinal)
                    .ok()
                    .and_then(|ordinal| scope.reference_members().values().nth(ordinal))
                    == Some(&profile.record_index)
                    && header.is_some_and(|header| {
                        header.byte_offset == profile.byte_offset()
                            && header.class_tag == profile.class_tag
                    })
                    && if profile.sketch_absent {
                        allow_absent && entity.is_none()
                    } else {
                        entity.is_some_and(|entity| {
                            entity.in_sketch_module() && entity.entity_id == profile.entity_id
                        })
                    }
                    && profile.region_selection.as_ref().is_none_or(|selection| {
                        super::sketch_scope::profile_region_link(profile, selection)
                    })
            };
        let valid_sketch_profile =
            |profile: &records::topology::sketch_profile::DesignSketchProfileOperand| {
                valid_profile_frame(profile, false)
            };
        let native_profiles_link = scope.extrude_native_profiles().is_none_or(|profiles| {
            (profiles.len() > 1 || profiles.iter().any(|profile| profile.sketch_absent))
                && scope.extrude_profile().is_none()
                && profiles
                    .iter()
                    .all(|profile| valid_profile_frame(profile, true))
                && profiles
                    .iter()
                    .map(|profile| profile.record_index)
                    .collect::<HashSet<_>>()
                    .len()
                    == profiles.len()
        });
        let extrude_profile_link =
            scope.extrude_profile().is_none_or(valid_sketch_profile) && native_profiles_link;

        let sweep_profile_link = scope.sweep_profile().is_none_or(valid_sketch_profile);
        let base_flange_profile_link = scope.base_flange_profile().is_none_or(valid_sketch_profile);
        let emboss_profile_link = scope
            .emboss_operand_construction()
            .and_then(|construction| construction.sketch_profile.as_ref())
            .is_none_or(valid_sketch_profile);
        let move_link = design::decode::scopes::direct_face::move_operation_links_hold(
            scope,
            scope.move_operation().and_then(|operation| {
                records_by_index
                    .get(&(native_stream, operation.transform_record_index))
                    .copied()
            }),
        );
        let split_face_link = scope.split_face_operation().is_none_or(|operation| {
            operation.scope_offsets_valid(scope.byte_offset(), scope.reference_count_offset())
                && operation.carrier_frame.is_none_or(|frame| {
                    operation
                        .direction_reference
                        .local_record_index()
                        .is_some_and(|record_index| {
                            records_by_index
                                .get(&(native_stream, record_index))
                                .is_some_and(|header| header.byte_offset == frame.primary_offset)
                                && stream_types.version_of(
                                    record_index,
                                    records::feature::work_geometry::POINT_DIRECTION_TYPE_GUID,
                                ) == Some(frame.version)
                                && sole_row(
                                    type_table(&native.design_types, native_stream)
                                        .into_iter()
                                        .map(|row| &**row)
                                        .enumerate(),
                                    u64::from(record_index),
                                )
                                .is_some()
                                && native
                                    .design_record_headers
                                    .iter()
                                    .filter(|header| {
                                        design_stream(&header.id) == native_stream
                                            && header.byte_offset > frame.primary_offset
                                    })
                                    .map(|header| header.byte_offset)
                                    .min()
                                    .is_none_or(|next| frame.end_offset <= next)
                        })
                })
        });
        let offset_faces_link = match scope.payload() {
            records::feature::scope::DesignScopePayload::OffsetFaces(Some(operation)) => {
                design::decode::scopes::direct_face::offset_faces_distance_reference_matches(
                    scope,
                    operation.distance_record_index,
                    |record_index| {
                        scope_groups.clone().any(|group| {
                            design_stream(&group.id) == native_stream
                                && group.scope_record_index == scope.record_index
                                && group.record_index == record_index
                                && group.role() == DesignOperandRole::ROLE_0X10
                        })
                    },
                )
            }
            _ => true,
        };
        let fold_links = scope
            .contour_flange_operation()
            .is_none_or(|operation| operation.valid_for_scope(scope))
            && scope
                .bend_operation()
                .is_none_or(|operation| operation.valid_for_scope(scope))
            && scope
                .unfold_operation()
                .is_none_or(|operation| operation.valid_for_scope(scope))
            && scope
                .refold_operation()
                .is_none_or(|operation| operation.valid_for_scope(scope))
            && scope
                .rip_operation()
                .is_none_or(|operation| operation.valid_for_scope(scope))
            && scope
                .corner_closure_operation()
                .is_none_or(|operation| operation.valid_for_scope(scope));
        let base_flange_link = match scope.base_flange_operation() {
            None => true,
            Some(operation) => {
                scope.reference_members().values().copied().eq([
                    operation.profile_group_record_index,
                    operation.profile_record_index,
                    operation.thickness_record_index,
                    operation.settings_record_index,
                ]) && scope.base_flange_profile().is_some_and(|profile| {
                    profile.record_index == operation.profile_record_index
                        && profile.scope_reference_ordinal == 1
                }) && u64::try_from(crate::layout::base_flange_scope::THICKNESS_COPY)
                    .ok()
                    .and_then(|offset| scope.byte_offset().checked_add(offset))
                    .is_some_and(|expected_offset| operation.thickness_offset == expected_offset)
                    && operation.thickness_offset < scope.paired_byte_offset()
            }
        };
        let edge_flange_link = match scope.edge_flange_operation() {
            None => scope
                .edge_flange_construction()
                .is_none_or(|construction| construction.valid_for_scope(scope)),
            Some(operation) => {
                let edge_count = operation.selection.shape().edges().count();
                let claimed = operation
                    .selection
                    .shape()
                    .edges()
                    .flat_map(|edge| {
                        [
                            edge.wrapper,
                            edge.group_record_index.get(),
                            edge.operand_record_index(),
                            edge.aggregate_operand_record_index,
                        ]
                    })
                    .chain(operation.selection.shape().owner_indices().copied())
                    .chain(operation.auxiliary_reference_record_indices.iter().copied())
                    .chain([
                        operation.selection.aggregate_group_record_index(),
                        operation.height_owner_record_index,
                        operation.angle_owner_record_index,
                        operation.settings_record_index,
                    ])
                    .collect::<Vec<_>>();
                let mut claimed = claimed;
                if let records::feature::sheet_metal::DesignEdgeFlangeHeightExtent::ToObject {
                    target_group_record_index,
                    target_operand_record_index,
                    offset_owner_record_index,
                    ..
                } = operation.selection.shape().height()
                {
                    for index in [
                        target_group_record_index,
                        target_operand_record_index,
                        offset_owner_record_index,
                    ] {
                        claimed.push(index);
                    }
                }
                let unique_claimed = claimed
                    .iter()
                    .copied()
                    .collect::<std::collections::HashSet<_>>();
                let corner_layout =
                    matches!(scope.class_tag.as_str(), "361" | "362") && edge_count > 1;
                let corner_form = !corner_layout
                    || (scope.paired_class_tag.as_str() == "258"
                        && design::decode::scopes::sheet_metal::corner_flange::operation_holds(
                            operation,
                            scope.byte_offset(),
                            scope.frame_length(),
                        )
                        && scope
                            .reference_members()
                            .values()
                            .zip(scope.reference_members().values().skip(1))
                            .all(|(left, right)| left < right));
                corner_form
                    && edge_count > 0
                    && claimed.len() == scope.reference_members().len()
                    && unique_claimed.len() == claimed.len()
                    && claimed.iter().all(|index| scope.names_record(*index))
                    && operation.thickness_copy_offset > scope.byte_offset()
                    && operation.thickness_copy_offset < scope.paired_byte_offset()
            }
        };
        let hem_link = match scope.hem_operation() {
            None => true,
            Some(operation) => {
                let mut claimed = vec![
                    operation.edge_wrapper_record_index,
                    operation.edge_group_record_index.get(),
                    operation.edge_operand_record_index(),
                    operation.aggregate_group_record_index.get(),
                    operation.aggregate_operand_record_index(),
                    operation.settings_record_index,
                ];
                claimed.extend(operation.parameter_owners.slots().into_iter().flatten());
                claimed.iter().copied().collect::<HashSet<_>>().len() == claimed.len()
                    && claimed.len() == scope.reference_members().len()
                    && claimed.iter().all(|index| scope.names_record(*index))
                    && operation.thickness_copy_offset > scope.byte_offset()
                    && operation.thickness_copy_offset < scope.paired_byte_offset()
            }
        };
        let copy_paste_link = match scope.copy_paste_bodies_operation() {
            None => true,
            Some(operation) => {
                let group_header =
                    records_by_index.get(&(native_stream, operation.body_group_record_index));
                let relation_header =
                    records_by_index.get(&(native_stream, operation.relation_record_index));
                scope.reference_members().values().next()
                    == Some(&operation.body_group_record_index)
                    && scope
                        .reference_members()
                        .values()
                        .skip(1)
                        .copied()
                        .eq(operation.bodies().iter().map(|body| body.operand.value))
                    && group_header.is_some_and(|header| {
                        header.byte_offset == operation.body_group_byte_offset()
                            && header.class_tag == operation.body_group_class_tag
                    })
                    && relation_header.is_some_and(|header| {
                        header.byte_offset == operation.relation_byte_offset()
                            && header.class_tag == operation.relation_class_tag
                    })
                    && operation
                        .bodies()
                        .iter()
                        .map(|body| body.source.value)
                        .all(|suffix| {
                            native.design_body_bindings.iter().any(|binding| {
                                design_stream(binding.id()) == native_stream
                                    && binding.entity_suffix == u64::from(suffix)
                            }) || native.design_body_members.iter().any(|member| {
                                design_stream(member.id()) == native_stream
                                    && member.entity_suffix == u64::from(suffix)
                            })
                        })
                    && operation
                        .bodies()
                        .iter()
                        .map(|body| body.copied.value)
                        .all(|suffix| {
                            native.design_body_bindings.iter().any(|binding| {
                                design_stream(binding.id()) == native_stream
                                    && binding.entity_suffix == u64::from(suffix)
                                    && (binding.body.is_some() || binding.history_only)
                            }) || native.design_body_members.iter().any(|member| {
                                design_stream(member.id()) == native_stream
                                    && member.entity_suffix == u64::from(suffix)
                            })
                        })
            }
        };
        let rectangular_pattern_link = match scope.rectangular_pattern_construction() {
            None => true,
            Some(construction) => {
                let instances_link = construction.instances().is_none_or(|instances| {
                    let Some((count, extent)) = construction.single_run() else {
                        return false;
                    };
                    let Ok(count) = usize::try_from(count) else {
                        return false;
                    };
                    let Some(reference_end) = count.checked_add(5) else {
                        return false;
                    };
                    let expected_records = scope
                        .reference_members()
                        .values()
                        .next()
                        .into_iter()
                        .chain(
                            scope
                                .reference_members()
                                .values_in(6..reference_end)
                                .into_iter()
                                .flatten(),
                        )
                        .copied();
                    let Some(first) = instances
                        .frames()
                        .next()
                        .map(|frame| &frame.transform.value)
                    else {
                        return false;
                    };
                    let Some(last) = instances
                        .frames()
                        .next_back()
                        .map(|frame| &frame.transform.value)
                    else {
                        return false;
                    };
                    let delta = [
                        last[0][3] - first[0][3],
                        last[1][3] - first[1][3],
                        last[2][3] - first[2][3],
                    ];
                    let distance = cadmpeg_ir::math::Vector3::from(delta).norm();
                    let component_link =
                        valid_component_pattern_occurrences(native, native_stream, instances);
                    instances
                        .frames()
                        .map(|frame| frame.record_index)
                        .eq(expected_records)
                        && instances.instance_count() == count
                        && instances.frames().all(|frame| {
                            let transform = &frame.transform.value;
                            (0..3).all(|row| {
                                (0..3).all(|column| {
                                    (transform[row][column] - first[row][column]).abs()
                                        <= EPS_VALIDATE_VALIDATE_PARAMETER_SCOPES_E10
                                })
                            })
                        })
                        && (distance - extent.abs()).abs()
                            <= EPS_VALIDATE_VALIDATE_PARAMETER_SCOPES_E8
                        && instances.frames().enumerate().all(|(ordinal, frame)| {
                            let transform = &frame.transform.value;
                            let (Some(ordinal), Some(divisor)) = (
                                f64_from_index(ordinal),
                                count.checked_sub(1).and_then(f64_from_index),
                            ) else {
                                return false;
                            };
                            let fraction = ordinal / divisor;
                            (0..3).all(|axis| {
                                (transform[axis][3] - first[axis][3] - delta[axis] * fraction).abs()
                                    <= EPS_VALIDATE_VALIDATE_PARAMETER_SCOPES_E8
                            })
                        })
                        && instances.frames().all(|frame| {
                            records_by_index
                                .get(&(native_stream, frame.record_index))
                                .is_some_and(|header| frame.transform.offset > header.byte_offset)
                        })
                        && component_link
                });
                instances_link
                    && scope_owners.clone().count() == 4
                    && construction
                        .owner_record_indices
                        .iter()
                        .all(|record_index| {
                            scope.names_record(*record_index)
                                && records_by_index.contains_key(&(native_stream, *record_index))
                        })
                    && construction
                        .owner_record_indices
                        .iter()
                        .zip(construction.value_offsets)
                        .zip([
                            f64::from(construction.u_count()),
                            f64::from(construction.v_count()),
                            construction.u_extent(),
                            construction.v_extent(),
                        ])
                        .enumerate()
                        .all(|(ordinal, ((record_index, value_offset), value))| {
                            scope_owners.clone().any(|owner| {
                                owner.record_index() == *record_index
                                    && u32::try_from(ordinal) == Ok(owner.local_ordinal())
                                    && owner.evaluated_value().get() == value
                                    && owner.evaluated_value_offset() == value_offset
                            })
                        })
            }
        };
        let direct_joint_origin_carrier_link =
            |target: &DesignParameterScope, origin: &DesignJointOriginTransform| {
                let Some(evidence) = &origin.carrier else {
                    return false;
                };
                usize::try_from(evidence.frame_length)
                    .into_iter()
                    .flat_map(|length| DirectJointOriginCarrier::for_scope(target, length))
                    .any(|carrier| {
                        evidence.frame_length == u64_from_index(carrier.length)
                            && carrier.matches_offsets(origin)
                            && (!carrier.is_identity
                                || origin.joint_origin_transform == SketchPlacementMatrix::IDENTITY)
                            && carrier.has_registered_types(target, |id| stream_types.get(id))
                            && carrier
                                .construction_index(
                                    &evidence.prefix,
                                    &evidence.scope_backlink,
                                    target.record_index,
                                )
                                .is_some_and(|index| {
                                    origin.reference.as_ref().is_some_and(|reference| {
                                        reference.joint_origin_reference == index
                                    }) && records_by_index.contains_key(&(native_stream, index))
                                })
                            && records_by_index
                                .get(&(native_stream, carrier.record_index))
                                .is_some_and(|header| header.byte_offset == carrier.start)
                    })
            };
        let assembly_alignment_link = match scope.assembly_alignment() {
            None => true,
            Some(alignment)
                if design::decode::scopes::assembly_v3::registered(scope, stream_types)
                    && alignment.frame_sense.is_some() =>
            {
                design::decode::scopes::assembly_v3::valid_alignment(
                    scope,
                    alignment,
                    stream_types,
                    &native.design_parameter_owners,
                )
            }
            Some(alignment) => {
                let values = if alignment.owners.len() == 2 {
                    vec![alignment.angle(), alignment.offset()[2]]
                } else if design::assembly::placement_ordered_as_built_scope(scope) {
                    vec![
                        alignment.offset()[0],
                        alignment.offset()[1],
                        alignment.offset()[2],
                        alignment.angle(),
                    ]
                } else {
                    vec![
                        alignment.angle(),
                        alignment.offset()[0],
                        alignment.offset()[1],
                        alignment.offset()[2],
                    ]
                };
                let generation = design::assembly::AssemblyScopeGeneration::for_scope(scope);
                let operand_frame_variant = generation.operand_frame_variant();
                let compact_as_built = design::assembly::compact_placement_as_built_scope(scope);
                let variable_reference = operand_frame_variant
                    == Some(design::assembly::AssemblyOperandFrameVariant::VariableReference);
                let axial_frames = operand_frame_variant
                    == Some(design::assembly::AssemblyOperandFrameVariant::Axial);
                let wide_family = operand_frame_variant
                    .is_some_and(design::assembly::AssemblyOperandFrameVariant::is_wide_family);
                let wide_as_built = design::assembly::wide_as_built_scope(scope);
                let rigid_as_built = design::assembly::rigid_as_built_scope(scope);
                let as_built_frames = scope.kind()
                    == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::AsBuilt
                    && (scope.frame_length() == 399 || wide_as_built || compact_as_built);
                let as_built_421_generation =
                    design::assembly::LegacyAsBuilt421Generation::for_scope(scope);
                let as_built_421 = as_built_421_generation.is_some();
                let operand_paths = alignment.operand_path_refs();
                let assembly_owner_count = scope_owners.clone().count();
                let alignment_lane_bounds = generation.alignment_lane_bounds(assembly_owner_count);
                let operand_frames_link =
                    if let Some(records::feature::assembly::DesignAssemblyAlignmentForm::Solved {
                        carriers: Some(carriers),
                        ..
                    }) = &alignment.form
                    {
                        carriers.operands.references().into_iter().enumerate().all(
                            |(ordinal, reference)| {
                                let Some(reference_ordinal) = ordinal.checked_mul(2) else {
                                    return false;
                                };
                                scope
                                    .reference_members()
                                    .values()
                                    .nth(reference_ordinal)
                                    .copied()
                                    == Some(reference.value)
                                    && scope
                                        .reference_members()
                                        .offsets()
                                        .nth(reference_ordinal)
                                        .copied()
                                        == Some(reference.offset)
                                    && records_by_index
                                        .contains_key(&(native_stream, reference.value))
                            },
                        )
                    } else {
                        alignment.operand_frames().is_none_or(|frames| {
                            frames[0].reference_record_index != frames[1].reference_record_index
                                && frames.iter().enumerate().all(|(ordinal, frame)| {
                                    let offsets_match = if as_built_frames {
                                        operand_paths.as_ref().is_some_and(|paths| {
                                            as_built_operand_frame_link(
                                                scope,
                                                paths[ordinal],
                                                frame,
                                                stream_types,
                                            )
                                        })
                                    } else {
                                        operand_frame_variant.is_some_and(|variant| {
                                            let offsets = variant.frame_offsets();
                                            let Some(base_index) = ordinal.checked_mul(2) else {
                                                return false;
                                            };
                                            let Some(second_index) = base_index.checked_add(1)
                                            else {
                                                return false;
                                            };
                                            let (Some(reference_at), Some(transform_at)) = (
                                                offsets
                                                    .get(base_index)
                                                    .and_then(|offset| offset.checked_add(1))
                                                    .map(u64_from_index),
                                                offsets
                                                    .get(second_index)
                                                    .copied()
                                                    .map(u64_from_index),
                                            ) else {
                                                return false;
                                            };
                                            frame.reference_offset.checked_sub(scope.byte_offset())
                                                == Some(reference_at)
                                                && frame
                                                    .transform_offset
                                                    .checked_sub(scope.byte_offset())
                                                    == Some(transform_at)
                                        })
                                    };
                                    let reference_exists = if as_built_frames {
                                        frame.reference_record_index != 0
                                    } else {
                                        records_by_index.contains_key(&(
                                            native_stream,
                                            frame.reference_record_index,
                                        ))
                                    };
                                    offsets_match && reference_exists
                                })
                        })
                    };
                let solved_frame_link = alignment.solved_frame().is_none_or(|frame| {
                    let Some(generation) = as_built_421_generation else {
                        return false;
                    };
                    let Some(header) =
                        records_by_index.get(&(native_stream, frame.reference_record_index))
                    else {
                        return false;
                    };
                    as_built_421
                        && scope.reference_members().values().nth(8).copied()
                            == Some(frame.reference_record_index)
                        && scope.reference_members().offsets().nth(8).copied()
                            == Some(frame.reference_offset)
                        && header.class_tag.as_str() == generation.frame_class_tag()
                        && frame.class_tag == header.class_tag
                        && frame.record_byte_offset == header.byte_offset
                        && Some(frame.transform_offset)
                            == frame
                                .record_byte_offset
                                .checked_add(u64_from_index(generation.matrix_offset()))
                });
                let operand_qualifiers_link = match alignment.form.as_ref() {
                    Some(records::feature::assembly::DesignAssemblyAlignmentForm::Qualified(
                        operands,
                    )) => {
                        let frames = operands.each_ref().map(|operand| operand.frame.clone());
                        match (&operands[0].qualifier, &operands[1].qualifier) {
                            (records::feature::assembly::DesignAssemblyOperandQualifier::OccurrencePath { path: first },
                             records::feature::assembly::DesignAssemblyOperandQualifier::OccurrencePath { path: second }) => {
                                let paths = [first, second];

                            let class_363_carriers = !rigid_as_built
                                && paths
                                    .iter()
                                    .all(|path| path.link().locator_class_tag.as_str() == "363");
                            let class_383_carriers = operand_frame_variant
                                == Some(design::assembly::AssemblyOperandFrameVariant::LegacyClass383)
                                && paths
                                    .iter()
                                    .all(|path| path.link().locator_class_tag.as_str() == "378");
                            if class_363_carriers {
                                !axial_frames
                                    && paths[0].link().locator_record_index
                                        != paths[1].link().locator_record_index
                                    && paths.iter().zip(&frames).all(|(path, frame)| {
                                        valid_class_363_operand_path_link(scope, frame, path)
                                    })
                            } else if class_383_carriers {
                                !axial_frames
                                    && paths[0].link().locator_record_index
                                        != paths[1].link().locator_record_index
                                    && paths.iter().zip(&frames).all(|(path, frame)| {
                                        valid_class_383_operand_path_link(scope, frame, path)
                                    })
                            } else {
                                let locator_offsets =
                                    generation.operand_path_locator_offsets();
                                let first_start = paths[0].link().locator_byte_offset;
                                let second_start = paths[1].link().locator_byte_offset;
                                let counted_wrapper = variable_reference || wide_as_built || compact_as_built
                                    || wide_family;
                                let envelope_ends = paths.each_ref().map(|path| {
                                    let link = path.link();
                                    let skipped_index = design::assembly::path_has_wrapper_gap(
                                        scope,
                                        path,
                                        stream_types,
                                    );
                                    let continuation_count = if counted_wrapper && !skipped_index {
                                        link.wrapper_record_index
                                            .checked_sub(link.locator_record_index)?
                                            .checked_sub(2)?
                                    } else {
                                        0
                                    };
                                    let stride = if rigid_as_built || compact_as_built {
                                        as_built_locator_layout(scope, path, stream_types)?.reference_stride()
                                    } else { 11 };
                                    path_wrapper::PATH_REFERENCE
                                        .checked_add(stride)
                                        .and_then(|base| u64::try_from(base).ok())?
                                        .checked_add(u64::from(continuation_count).checked_mul(u64_from_index(stride))?)
                                        .and_then(|length| {
                                            path.link().wrapper_byte_offset.checked_add(length)
                                        })
                                });
                                !axial_frames
                                    && locator_offsets.is_some_and(|offsets| {
                                        paths.iter().zip(offsets).all(|(path, offset)| {
                                            valid_assembly_operand_path_link(scope, path, offset, stream_types)
                                        })
                                    })
                                    && paths[0].link().locator_record_index
                                        != paths[1].link().locator_record_index
                                    && matches!(envelope_ends, [Some(first_end), Some(second_end)]
                                if !(first_start < second_end && second_start < first_end))
                                    && paths.iter().all(|path| {
                                        (path.admitted_by_type()
                                            || matches!(path.class_tag().as_str(), "294" | "299" | "307" | "329" | "330" | "386" | "390"))
                                            && (rigid_as_built
                                                || !matches!(path.link().locator_class_tag.as_str(), "363" | "378"))
                                            && (path.admitted_by_type()
                                                || matches!(
                                                path.class_tag().as_str(),
                                                "294" | "299" | "307" | "330" | "386"
                                            ) || path.occurrence_guids().first().is_some_and(
                                                |guid| {
                                                    native
                                                        .design_component_occurrences
                                                        .iter()
                                                        .filter(|occurrence| {
                                                            design_stream(&occurrence.id)
                                                                == native_stream
                                                                && occurrence
                                                                    .occurrence_guid.as_str()
                                                                    .eq_ignore_ascii_case(guid.value.as_str())
                                                        })
                                                        .count()
                                                        == 1
                                                },
                                            ))
                                    })
                            }

                            }
                            (records::feature::assembly::DesignAssemblyOperandQualifier::AxialTarget { target: first },
                             records::feature::assembly::DesignAssemblyOperandQualifier::AxialTarget { target: second }) => {
                                axial_frames && valid_axial_assembly_targets(native, records_by_index, native_stream, scope, &frames, &[first, second])
                            }
                            _ if variable_reference && operands.iter().any(|operand| matches!(operand.qualifier, records::feature::assembly::DesignAssemblyOperandQualifier::JointOrigin { .. })) => {
                                frames[0].reference_record_index != frames[1].reference_record_index
                                    && operands.iter().all(|operand| match &operand.qualifier {
                                        records::feature::assembly::DesignAssemblyOperandQualifier::OccurrencePath { path } => valid_class_363_operand_path_link(scope, &operand.frame, path),
                                        qualifier @ records::feature::assembly::DesignAssemblyOperandQualifier::JointOrigin { .. } => valid_class_307_joint_origin_qualifier(native, records_by_index, native_stream, &operand.frame, qualifier),
                                        records::feature::assembly::DesignAssemblyOperandQualifier::AxialTarget { .. } => false,
                                    })
                            }
                            _ => false,
                        }
                    }
                    Some(records::feature::assembly::DesignAssemblyAlignmentForm::Frames {
                        ..
                    }) => axial_frames,
                    Some(records::feature::assembly::DesignAssemblyAlignmentForm::LimitsOnly {
                        ..
                    }) => as_built_421,
                    None
                    | Some(
                        records::feature::assembly::DesignAssemblyAlignmentForm::DatumEnvelope {
                            ..
                        }
                        | records::feature::assembly::DesignAssemblyAlignmentForm::Solved { .. },
                    ) => true,
                };
                let joint_origin_envelope_link = alignment
                    .joint_origin_scope_record_index()
                    .is_none_or(|record_index| {
                        scope.class_tag.as_str() == "276"
                            && scope.paired_class_tag.as_str() == "258"
                            && scope.frame_length() == 604
                            && native.design_parameter_scopes.iter().any(|target| {
                                design_stream(&target.id) == native_stream
                                    && target.kind()
                                        == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::JointOrigin
                                    && target.record_index == record_index
                                    && target.joint_origin_frame().is_some_and(|origin| {
                                        if origin.carrier.is_some() {
                                            direct_joint_origin_carrier_link(target, origin)
                                        } else {
                                            scope.byte_offset().checked_add(36)
                                                == Some(origin.joint_origin_transform_offset)
                                        }
                                    })
                            })
                    });
                let alignment_scalars_link = if let Some(generation) = as_built_421_generation {
                    match (alignment.limits(), alignment.owners.as_slice()) {
                        (Some(limits), [angle, offset_x, offset_y, offset_z]) => {
                            let alignment_lanes = [
                                (
                                    offset_x.value,
                                    offset_x.offset,
                                    alignment.offset()[0],
                                    0_u32,
                                ),
                                (
                                    offset_y.value,
                                    offset_y.offset,
                                    alignment.offset()[1],
                                    1_u32,
                                ),
                                (
                                    offset_z.value,
                                    offset_z.offset,
                                    alignment.offset()[2],
                                    2_u32,
                                ),
                                (angle.value, angle.offset, alignment.angle(), 3_u32),
                            ];
                            let limit_order = if generation.reverse_limit_order() {
                                [1, 0]
                            } else {
                                [0, 1]
                            };
                            let limit_lanes = limit_order.into_iter().zip([4_u32, 5]).map(
                                |(index, local_ordinal)| {
                                    (
                                        limits.owner_record_indices[index],
                                        limits.value_offsets[index],
                                        [limits.minimum(), limits.maximum()][index],
                                        local_ordinal,
                                    )
                                },
                            );
                            limits.kind == generation.limit_kind()
                                && alignment_lanes.into_iter().chain(limit_lanes).all(
                                    |(record_index, value_offset, value, local_ordinal)| {
                                        scope_owners.clone().any(|owner| {
                                            owner.record_index() == record_index
                                                && owner.local_ordinal() == local_ordinal
                                                && owner.evaluated_value().get() == value
                                                && owner.evaluated_value_offset() == value_offset
                                        })
                                    },
                                )
                        }
                        _ => false,
                    }
                } else {
                    rigid_alignment_scalars_hold(alignment, rigid_as_built)
                        && alignment_lane_bounds.is_some_and(|(alignment_start, alignment_end)| {
                            alignment_end.checked_sub(alignment_start).is_some_and(
                                |expected_offset| alignment.owners.len() == expected_offset,
                            ) && alignment.owners.iter().zip(&values).enumerate().all(
                                |(ordinal, (lane, value))| {
                                    scope_owners.clone().any(|owner| {
                                        owner.record_index() == lane.value
                                            && alignment_start
                                                .checked_add(ordinal)
                                                .and_then(|expected| u32::try_from(expected).ok())
                                                == Some(owner.local_ordinal())
                                            && owner.evaluated_value().get() == *value
                                            && owner.evaluated_value_offset() == lane.offset
                                    })
                                },
                            )
                        })
                };
                let alignment_reference_link = if let Some(generation) = as_built_421_generation {
                    alignment.limits().is_some_and(|limits| {
                        let limit_reference_indices = if generation.reverse_limit_order() {
                            [
                                limits.owner_record_indices[1],
                                limits.owner_record_indices[0],
                            ]
                        } else {
                            limits.owner_record_indices
                        };
                        alignment.owners.len() == 4
                            && scope
                                .reference_members()
                                .values()
                                .skip(4)
                                .take(4)
                                .copied()
                                .eq([
                                    alignment.owners[1].value,
                                    alignment.owners[2].value,
                                    alignment.owners[3].value,
                                    alignment.owners[0].value,
                                ])
                            && scope
                                .reference_members()
                                .values()
                                .skip(9)
                                .take(2)
                                .eq(limit_reference_indices.iter())
                    })
                } else if let Some(start) = match operand_frame_variant {
                    Some(variant) if variant.is_wide_family() => Some(0),
                    Some(design::assembly::AssemblyOperandFrameVariant::LegacyClass388) => Some(4),
                    Some(design::assembly::AssemblyOperandFrameVariant::LegacyClass383) => Some(8),
                    _ => None,
                } {
                    scope
                        .reference_members()
                        .values()
                        .skip(start)
                        .take(alignment.owners.len())
                        .eq(alignment.owners.iter().map(|owner| &owner.value))
                } else if variable_reference {
                    (0..scope.reference_members().len())
                        .filter(|&start| {
                            start
                                .checked_add(alignment.owners.len())
                                .and_then(|end| scope.reference_members().values_in(start..end))
                                .is_some_and(|values| {
                                    values.eq(alignment.owners.iter().map(|owner| &owner.value))
                                })
                        })
                        .count()
                        == 1
                } else if let Some(count) = design::assembly::ownerless_as_built_owner_count(scope)
                {
                    alignment
                        .additional_owner_run
                        .as_ref()
                        .map_or(count == 0, |run| {
                            use crate::layout::assembly_as_built_scope_owner_run as layout;
                            usize::try_from(run.count.value).ok() == Some(count)
                                && scope
                                    .byte_offset()
                                    .checked_add(u64_from_index(layout::ADDITIONAL_OWNER_COUNT))
                                    == Some(run.count.offset)
                                && run.references.len() == count
                                && run
                                    .references
                                    .iter()
                                    .enumerate()
                                    .all(|(ordinal, reference)| {
                                        ordinal
                                            .checked_mul(11)
                                            .and_then(|delta| {
                                                layout::ADDITIONAL_OWNER_REFERENCES
                                                    .checked_add(delta)
                                            })
                                            .and_then(|offset| {
                                                scope
                                                    .byte_offset()
                                                    .checked_add(u64_from_index(offset))
                                            })
                                            == Some(reference.offset)
                                            && scope
                                                .reference_members()
                                                .values()
                                                .filter(|index| **index == reference.value)
                                                .count()
                                                == 1
                                            && scope_owners.clone().any(|owner| {
                                                usize::try_from(owner.local_ordinal()).ok()
                                                    == Some(ordinal)
                                                    && owner.record_index() == reference.value
                                            })
                                    })
                        })
                } else if design::assembly::placement_ordered_as_built_scope(scope) {
                    let mut owners = scope_owners
                        .clone()
                        .map(|owner| (owner.local_ordinal(), owner.record_index()))
                        .collect::<Vec<_>>();
                    owners.sort_unstable();
                    design::assembly::placement_ordered_references_hold(scope, alignment, &owners)
                } else {
                    scope
                        .reference_members()
                        .values()
                        .rev()
                        .take(alignment.owners.len())
                        .eq(alignment.owners.iter().map(|owner| &owner.value).rev())
                };
                let additional_members_link =
                    rigid_group_members_link(scope, alignment, rigid_as_built, stream_types);
                operand_frames_link
                    && alignment.additional_tail_reference.is_none()
                    && alignment.joint_reference.is_none()
                    && !alignment.paths_place_occurrences
                    && (alignment.additional_owner_run.is_none()
                        || design::assembly::placement_ordered_as_built_scope(scope)
                        || design::assembly::ownerless_as_built_scope(scope))
                    && solved_frame_link
                    && operand_qualifiers_link
                    && additional_members_link
                    && joint_origin_envelope_link
                    && alignment_reference_link
                    && alignment_scalars_link
            }
        };
        let component_insert_link = match scope.component_insert_construction() {
            None => scope.component_insert_placement().is_none_or(|placement| {
                let relation = scope.reference_members().values().next().copied();
                scope.reference_members().len() == 1
                    && (placement.occurrence_key.is_none()
                        || placement.carrier_record_index.is_some())
                    && placement.carrier_record_index.is_none_or(|carrier| {
                        relation.is_some_and(|relation| {
                            carrier != relation
                                && records_by_index
                                    .get(&(native_stream, relation))
                                    .is_some_and(|header| header.byte_offset < scope.byte_offset())
                        })
                    })
                    && cadmpeg_f3d_native::records::feature::assembly_features::component_insert_prologue_places(
                        scope,
                        placement.matrix.as_ref().map(|matrix| matrix.offset),
                    )
            }),
            Some(construction) => {
                let relation =
                    records_by_index.get(&(native_stream, construction.relation_record_index));
                let frame_matches_transform = match (
                    scope.canonical_name_frame_length().unwrap_or_default(),
                    scope.paired_class_tag.as_str(),
                    construction.placement.as_ref(),
                ) {
                    (271 | 272 | 275 | 276, _, None) => true,
                    (261, "263", None) if scope.class_tag.as_str() == "296" => true,
                    (261, "261", None) if scope.class_tag.as_str() == "410" => true,
                    (261, "258", None) if scope.class_tag.as_str() == "426" => true,
                    (261, "266", None) if scope.class_tag.as_str() == "434" => true,
                    (257 | 261 | 267, "264", None) if scope.class_tag.as_str() == "414" => true,
                    (257, "262", None) if scope.class_tag.as_str() == "283" => true,
                    (261, _, None)
                        if cadmpeg_f3d_native::records::feature::assembly_features::legacy_identity_insert_class(
                            scope.class_tag.as_str(),
                        ) =>
                    {
                        true
                    }
                    (385, "262", Some(matrix)) if scope.class_tag.as_str() == "283" => {
                        scope
                            .byte_offset()
                            .checked_add(46)
                            .is_some_and(|expected_offset| matrix.scope.offset == expected_offset)
                            && matrix.carrier_offset.is_none()
                    }
                    (frame_length @ (400 | 404), _, Some(matrix)) => {
                        scope
                            .byte_offset()
                            .checked_add(if frame_length == 400 { 50 } else { 54 })
                            .is_some_and(|expected_offset| matrix.scope.offset == expected_offset)
                            && (matrix
                                .carrier_offset
                                .is_some_and(|offset| offset < construction.neutron_role_offset)
                                || construction.carrier_moved)
                    }
                    (393, _, Some(matrix)) => {
                        scope.byte_offset().checked_add(54).is_some_and(|expected_offset| {
                            matrix.scope.offset == expected_offset
                        }) && matrix
                            .carrier_offset
                            .is_some_and(|offset| offset < construction.neutron_role_offset)
                    }
                    (399, _, Some(matrix))
                        if matrix
                            .carrier_offset
                            .is_some_and(|offset| offset < construction.neutron_role_offset) =>
                    {
                        scope.byte_offset().checked_add(50).is_some_and(|expected_offset| {
                            matrix.scope.offset == expected_offset
                        })
                    }
                    (
                        cadmpeg_f3d_native::records::feature::assembly_features::TYPED_COMPONENT_INSERT_FRAME_LENGTH,
                        _,
                        Some(matrix),
                    ) if matrix.carrier_offset.is_none() => {
                        scope.byte_offset().checked_add(u64_from_index(
                            crate::layout::component_insert_typed_matrix_scope_584_prefix::TRANSFORM,
                        )) == Some(matrix.scope.offset)
                    }
                    (frame_length, paired, Some(matrix)) => {
                        let scope_delta = match (frame_length, paired) {
                            (399, _) => Some(50),
                            (381, _) => Some(49),
                            (395, _) => Some(46),
                            (389, "264") if scope.class_tag.as_str() == "414" => Some(50),
                            (
                                cadmpeg_f3d_native::records::feature::assembly_features::TYPED_COMPONENT_INSERT_FRAME_LENGTH,
                                _,
                            ) => Some(u64_from_index(
                                crate::layout::component_insert_typed_matrix_scope_584_prefix::TRANSFORM,
                            )),
                            _ => None,
                        };
                        scope_delta.is_some_and(|delta| {
                            scope
                                .byte_offset()
                                .checked_add(delta)
                                .is_some_and(|expected_offset| {
                                    matrix.scope.offset == expected_offset
                                })
                        }) && matrix
                            .carrier_offset
                            .is_some_and(|offset| construction.neutron_role_offset < offset)
                    }
                    _ => false,
                };
                let frame_matches_transform =
                    match cadmpeg_f3d_native::records::feature::assembly_features::component_insert_tail_form(
                        scope,
                    ) {
                        Some(form) => form.admits(scope, construction),
                        None => frame_matches_transform,
                    };
                let role_valid = valid_component_insert_role(&construction.neutron_role);
                scope
                    .reference_members()
                    .values()
                    .copied()
                    .eq([construction.relation_record_index])
                    && construction.carrier_record_index != construction.relation_record_index
                    && role_valid
                    && frame_matches_transform
                    && relation.is_some_and(|relation| {
                        construction
                            .carrier_transform_offset()
                            .is_none_or(|offset| offset < relation.byte_offset)
                    })
                    && (native.xref_references.is_empty()
                        || crate::xref::component_insert_reference(
                            &native.xref_references,
                            native_stream,
                            construction,
                        )
                        .unique()
                        .is_some())
            }
        };
        let copy_paste_component_link = match scope.copy_paste_component_operation() {
            None => true,
            Some(operation) => {
                let source = native
                    .design_component_occurrences
                    .iter()
                    .find(|occurrence| {
                        design_stream(&occurrence.id) == native_stream
                            && occurrence.record_index == operation.source_occurrence_record_index
                    });
                let copied = native
                    .design_component_occurrences
                    .iter()
                    .find(|occurrence| {
                        design_stream(&occurrence.id) == native_stream
                            && occurrence.record_index == operation.copied_occurrence_record_index
                    });
                copy_placements_valid(
                    scope,
                    (
                        operation.source_transform_offset,
                        &operation.source_transform,
                    ),
                    (
                        operation.copied_transform_offset,
                        &operation.copied_transform,
                    ),
                ) && scope
                    .reference_members()
                    .values()
                    .copied()
                    .eq([operation.relation_record_index])
                    && operation.source_occurrence_record_index
                        != operation.copied_occurrence_record_index
                    && source.is_some_and(|source| {
                        source
                            .component_guid
                            .as_str()
                            .eq_ignore_ascii_case(operation.component_guid.as_str())
                            && source
                                .occurrence_guid
                                .as_str()
                                .eq_ignore_ascii_case(operation.source_occurrence_guid.as_str())
                            && (source.transform().is_none()
                                || source.stands_at(operation.source_transform))
                    })
                    && copied.is_some_and(|copied| {
                        copied
                            .component_guid
                            .as_str()
                            .eq_ignore_ascii_case(operation.component_guid.as_str())
                            && copied
                                .occurrence_guid
                                .as_str()
                                .eq_ignore_ascii_case(operation.copied_occurrence_guid.as_str())
                            && copied.stands_at(operation.copied_transform)
                    })
            }
        };
        let draft_link = match scope.draft_operation() {
            None => true,
            Some(operation) => {
                scope.reference_members().len() >= 6
                    && scope.names_record(operation.angle_record_index)
                    && scope.names_record(operation.opposite_angle_record_index)
                    && operation.angle_record_index != operation.opposite_angle_record_index
                    && operation.angle_offset > scope.paired_byte_offset()
                    && operation.opposite_angle_offset > operation.angle_offset
                    && records_by_index.contains_key(&(native_stream, operation.angle_record_index))
                    && records_by_index
                        .contains_key(&(native_stream, operation.opposite_angle_record_index))
                    && operation
                        .flags
                        .and_then(|flags| flags.parting)
                        .is_none_or(|parting| {
                            [
                                Some(parting.pull),
                                Some(parting.tool),
                                Some(parting.faces),
                                parting.fixed_edges,
                            ]
                            .into_iter()
                            .flatten()
                            .all(|reference| {
                                reference.value != 0
                                    && reference.offset >= scope.byte_offset()
                                    && reference
                                        .offset
                                        .checked_add(11)
                                        .is_some_and(|end| end <= scope.reference_count_offset())
                                    && scope.names_record(reference.value)
                                    && records_by_index
                                        .contains_key(&(native_stream, reference.value))
                            })
                        })
            }
        };
        let combine_link = match scope.combine_operation() {
            None => true,
            Some(operation) => {
                let expected_selections = scope
                    .reference_members()
                    .values()
                    .skip(1)
                    .step_by(2)
                    .copied()
                    .collect::<HashSet<_>>();
                let selections = std::iter::once(operation.target_record_index)
                    .chain(operation.tools.iter().map(|tool| tool.record_index))
                    .collect::<Vec<_>>();
                let actual_selections = selections.iter().copied().collect::<HashSet<_>>();
                let valid_external =
                    |selection: &records::feature::combine::DesignCombineBodySelection| {
                        let selector_asset_id_offset = match (
                            &selection.external_identity,
                            &selection.legacy_external_identity,
                        ) {
                            (None, None) => return true,
                            (Some(identity), None) => identity.selector().selector_asset_id_offset,
                            (None, Some(identity)) => identity.selector_asset_id_offset,
                            (Some(_), Some(_)) => return false,
                        };
                        records_by_index
                            .get(&(native_stream, selection.record_index))
                            .is_some_and(|header| {
                                header.byte_offset.checked_add(44) == Some(selector_asset_id_offset)
                            })
                    };
                scope.reference_members().len() >= 4
                    && scope.reference_members().len().is_multiple_of(2)
                    && Some(selections.len()) == scope.reference_members().len().checked_div(2)
                    && actual_selections.len() == selections.len()
                    && actual_selections == expected_selections
                    && operation.tools.iter().all(valid_external)
                    && combine_form_frame_holds(scope, operation.form)
                    && match operation.form {
                        records::feature::combine::DesignCombineForm::Standard => {
                            scope
                                .byte_offset()
                                .checked_add(20)
                                .is_some_and(|expected_offset| {
                                    operation.operation_offset == expected_offset
                                })
                                && scope.byte_offset().checked_add(25).is_some_and(
                                    |expected_offset| {
                                        operation.keep_tools_offset == expected_offset
                                    },
                                )
                        }
                        records::feature::combine::DesignCombineForm::Compact => {
                            scope
                                .byte_offset()
                                .checked_add(21)
                                .is_some_and(|expected_offset| {
                                    operation.operation_offset == expected_offset
                                })
                                && scope.byte_offset().checked_add(25).is_some_and(
                                    |expected_offset| {
                                        operation.keep_tools_offset == expected_offset
                                    },
                                )
                        }
                        records::feature::combine::DesignCombineForm::OperandLists => {
                            operand_list_combine_offsets_hold(scope.byte_offset(), operation)
                        }
                        records::feature::combine::DesignCombineForm::ExtendedReference => {
                            scope
                                .byte_offset()
                                .checked_add(31)
                                .is_some_and(|expected_offset| {
                                    operation.operation_offset == expected_offset
                                })
                                && scope.byte_offset().checked_add(30).is_some_and(
                                    |expected_offset| {
                                        operation.keep_tools_offset == expected_offset
                                    },
                                )
                        }
                    }
            }
        };
        let thread_link = match scope.thread_construction() {
            None => true,
            Some(construction) => {
                construction
                    .form
                    .owners_hold(
                        scope,
                        &native.design_parameter_owners,
                        construction.full_length,
                    )
                    && construction
                        .form
                        .reference_count_holds(scope.reference_members().len())
                    && construction.form.face_groups_hold(
                        &construction.face_group_record_indices,
                        scope,
                        &native.design_parameter_owners,
                    )
                    && construction.form.designation_offset_holds(
                        construction.designation_offset,
                        scope.byte_offset(),
                        construction.class.as_str(),
                    )
                    && match construction.form {
                        records::feature::thread::DesignThreadForm::Compact(Some(reference))
                        | records::feature::thread::DesignThreadForm::CompactExtended(reference) => {
                            reference.offset > construction.designation_offset
                                && reference.offset < scope.paired_byte_offset()
                                && records_by_index
                                    .contains_key(&(native_stream, reference.value.get()))
                        }
                        records::feature::thread::DesignThreadForm::Compact(None)
                        | records::feature::thread::DesignThreadForm::Standard
                        | records::feature::thread::DesignThreadForm::StandardLegacy
                        | records::feature::thread::DesignThreadForm::StandardExtended
                        | records::feature::thread::DesignThreadForm::StandardOwnersLeading
                        | records::feature::thread::DesignThreadForm::StandardOwnersTrailing
                        | records::feature::thread::DesignThreadForm::StandardCompact
                        | records::feature::thread::DesignThreadForm::CompactLegacy
                        | records::feature::thread::DesignThreadForm::CompactOwnersLeading
                        | records::feature::thread::DesignThreadForm::CompactOwnersTrailing => true,
                    }
                    && construction
                        .face_group_record_indices
                        .iter()
                        .enumerate()
                        .all(|(group_ordinal, record_index)| {
                            let several_counted = construction.face_group_record_indices.len() > 1
                                && matches!(
                                    construction.form,
                                    records::feature::thread::DesignThreadForm::StandardLegacy
                                        | records::feature::thread::DesignThreadForm::StandardCompact
                                );
                            let paired_member = if several_counted || matches!(
                                construction.form,
                                records::feature::thread::DesignThreadForm::Compact(_)
                                    | records::feature::thread::DesignThreadForm::CompactExtended(
                                        _
                                    )
                                    | records::feature::thread::DesignThreadForm::CompactLegacy
                                    | records::feature::thread::DesignThreadForm::CompactOwnersLeading
                                    | records::feature::thread::DesignThreadForm::CompactOwnersTrailing
                                    | records::feature::thread::DesignThreadForm::StandardOwnersLeading
                                    | records::feature::thread::DesignThreadForm::StandardOwnersTrailing
                            ) {
                                let Some(reference_ordinal) =
                                    group_ordinal.checked_mul(2).and_then(|ordinal| {
                                        ordinal
                                            .checked_add(construction.form.face_reference_start())
                                    })
                                else {
                                    return false;
                                };
                                let Some(member_ordinal) = reference_ordinal.checked_add(1) else {
                                    return false;
                                };
                                let Some(member_record_index) =
                                    scope.reference_members().values().nth(member_ordinal)
                                else {
                                    return false;
                                };
                                let Ok(scope_reference_ordinal) = u32::try_from(reference_ordinal)
                                else {
                                    return false;
                                };
                                Some((scope_reference_ordinal, *member_record_index))
                            } else {
                                None
                            };
                            let mut groups = scope_groups.clone()
                                .filter(|group| {
                                    design_stream(&group.id) == native_stream
                                        && group.scope_record_index == scope.record_index
                                        && group.record_index == *record_index
                                        && group.role() == DesignOperandRole::ROLE_0X10
                                        && paired_member.is_none_or(
                                            |(scope_reference_ordinal, member_record_index)| {
                                                group.scope_reference_ordinal
                                                    == scope_reference_ordinal
                                                    && group
                                                        .members()
                                                        .iter()
                                                        .map(|member| member.value)
                                                        .eq([member_record_index])
                                            },
                                        )
                                });
                            groups.next().is_some() && groups.next().is_none()
                        })
            }
        };
        let joint_origin_link = scope.joint_origin_frame().is_none_or(|origin| {
            if origin.carrier.is_some() {
                return direct_joint_origin_carrier_link(scope, origin);
            }
            let transform = origin.joint_origin_transform;
            let transform_offset = origin.joint_origin_transform_offset;
            let member_frame = |matrix: usize, reference_at: Option<usize>| {
                scope.reference_members().values().any(|member| {
                    records_by_index
                        .get(&(native_stream, *member))
                        .is_some_and(|header| {
                            let at = |offset: usize| {
                                header.byte_offset.checked_add(u64_from_index(offset))
                            };
                            at(matrix) == Some(transform_offset)
                                && match (reference_at, &origin.reference) {
                                    (None, None) => true,
                                    (Some(offset), Some(reference)) => {
                                        at(offset) == Some(reference.joint_origin_reference_offset)
                                            && member.checked_add(1)
                                                == Some(reference.joint_origin_reference)
                                    }
                                    _ => false,
                                }
                        })
                })
            };
            let inline = member_frame(49, None) || member_frame(60, Some(46));
            let assembly_operand = origin.reference.is_none()
                && native.design_parameter_scopes.iter().any(|assembly| {
                    design_stream(&assembly.id) == native_stream
                        && assembly.kind()
                            == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Assemble
                        && assembly.assembly_alignment().is_some_and(|alignment| {
                            alignment.operand_frames().is_some_and(|frames| {
                                frames.iter().any(|frame| {
                                    frame.reference_record_index == scope.record_index
                                        && frame.transform == transform
                                        && frame.transform_offset == transform_offset
                                })
                            })
                        })
                });
            let single_operand_assembly = origin.reference.as_ref().is_some_and(|reference| {
                native.design_parameter_scopes.iter().any(|assembly| {
                    design_stream(&assembly.id) == native_stream
                        && assembly.kind()
                            == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Assemble
                        && assembly.class_tag.as_str() == "276"
                        && assembly.paired_class_tag.as_str() == "258"
                        && assembly.frame_length() == 604
                        && Some(transform_offset) == assembly.byte_offset().checked_add(36)
                        && assembly
                            .names_record(reference.joint_origin_reference)
                        && Some(reference.joint_origin_reference_offset)
                            == assembly.byte_offset().checked_add(25)
                })
            });
            let placement = design::decode::placement_construction::joint_origins::solved_frame(
                scope,
                &native.design_placement_constructions,
            );
            inline
                || assembly_operand
                || single_operand_assembly
                || placement.is_some_and(|(placement, _)| placement == *origin)
        });
        let work_point_link = valid_work_point_construction(ctx, scope, native_stream)?;
        let registrations = stream_registrations_by_stream
            .entry(native_stream)
            .or_insert_with(|| {
                cadmpeg_f3d_native::ids::stream_entry_name(native_stream).map(|entry| {
                    design::decode::operands::work_constructions::stream_registrations(
                        &native.design_types,
                        &entry,
                    )
                })
            });
        let stream_offsets = stream_offsets_by_stream
            .get(native_stream)
            .map_or(&[][..], Vec::as_slice);
        let work_plane_link = valid_work_plane_construction(
            ctx,
            scope,
            native_stream,
            registrations.as_ref(),
            stream_offsets,
        );
        let record_offset = |index| {
            records_by_index
                .get(&(native_stream, index))
                .map(|header| header.byte_offset)
        };
        let before_scope =
            |index| record_offset(index).is_some_and(|offset| offset < scope.byte_offset());
        let before = |left, right| {
            record_offset(left)
                .zip(record_offset(right))
                .is_some_and(|(left, right)| left < right)
        };
        let has_type = |index, guid: &str| {
            let rows = native.design_types.iter().filter(|kind| {
                ids::design_segment(kind.id()) == ids::design_segment(&scope.id)
                    && kind.is_type(guid)
            });
            sole_row(rows.map(|kind| &**kind).enumerate(), u64::from(index)).is_some()
        };
        let mut failed = Vec::new();
        let mut check = |name: &'static str, ok: bool| {
            if !ok {
                failed.push(name);
            }
        };
        check(
            "extrude_prologue",
            scope.extrude_prologue().is_none_or(|prologue| {
                frame_layouts::frame_stores(scope, prologue)
                    && match prologue {
                        records::feature::extrude::DesignExtrudePrologue::ReferenceAware {
                            common,
                            first_side_target_ordinal: Some(target),
                            ..
                        } => shape_target_ordinal_valid(
                            scope,
                            target,
                            common.side_extent_discriminator_offsets[0],
                            scope_groups.clone(),
                        ),
                        _ => true,
                    }
            }),
        );
        check(
            "surface_stitch",
            match &scope.payload() {
                records::feature::scope::DesignScopePayload::SurfaceStitch(Some(operation)) => {
                    operation.gap_tolerance_offset > scope.paired_byte_offset()
                        && scope.reference_members().len() >= 4
                        && scope.reference_members().len().is_multiple_of(2)
                        && scope.reference_members().values().rev().nth(1)
                            == Some(&operation.tolerance_record_index)
                        && scope.reference_members().values().next_back()
                            == Some(&operation.settings_record_index)
                }
                _ => true,
            },
        );
        check(
            "surface_ruled",
            match &scope.payload() {
                records::feature::scope::DesignScopePayload::SurfaceRuled(Some(operation)) => {
                    ruled_surface_operation_valid(scope, operation)
                        && operation.direction.as_ref().is_none_or(|direction| {
                            stream_types
                                .get(u64::from(direction.carrier_record_index))
                                .is_some_and(|(guid, version)| {
                                    records::feature::surface_ops::DesignRuledSurfaceDirection::carrier_type_holds(guid, version)
                                })
                        })
                }
                _ => true,
            },
        );
        check(
            "deleted_members",
            deleted_members_hold(scope, records_by_index, native_stream),
        );
        check(
            "reference_members",
            scope.reference_members().values().all(|record_index| {
                records_by_index.contains_key(&(native_stream, *record_index))
                    || scope.deleted_members.as_ref().is_some_and(|deleted| {
                        deleted.members.iter().any(|member| member == record_index)
                    })
            }),
        );
        check(
            "scope_header",
            records_by_index.contains_key(&(native_stream, scope.record_index)),
        );
        check("entity_link", entity_link.unwrap_or(true));
        check("extrude_profile_link", extrude_profile_link);
        check("sweep_profile_link", sweep_profile_link);
        check("base_flange_profile_link", base_flange_profile_link);
        check("emboss_profile_link", emboss_profile_link);
        check("move_link", move_link);
        check("offset_faces_link", offset_faces_link);
        check("split_face_link", split_face_link);
        check("base_flange_link", base_flange_link);
        check("fold_links", fold_links);
        check("edge_flange_link", edge_flange_link);
        check("hem_link", hem_link);
        check("copy_paste_link", copy_paste_link);
        check("rectangular_pattern_link", rectangular_pattern_link);
        check("assembly_alignment_link", assembly_alignment_link);
        check(
            "align_envelope",
            scope.align_envelope().is_none_or(|envelope| {
                design::decode::scopes::align::align_envelope_links_hold(scope, envelope)
                    && envelope.construction.as_ref().is_none_or(|construction| {
                        records_by_index
                            .get(&(native_stream, construction.record_index))
                            .is_some_and(|header| {
                                header.byte_offset == construction.byte_offset
                                    && header.class_tag == construction.class_tag
                            })
                    })
            }),
        );
        check("component_insert_link", component_insert_link);
        check("copy_paste_component_link", copy_paste_component_link);
        check(
            "occurrence_transfer",
            scope.occurrence_transfer.as_ref().is_none_or(|operation| {
                operation.links_valid(scope, record_offset, |index, guid| has_type(index, guid))
            }),
        );
        check(
            "occurrence_transfer_intent",
            scope
                .occurrence_transfer_intent
                .as_ref()
                .is_none_or(|intent| {
                    intent.links_valid(scope, before_scope, before, |index, guid| {
                        has_type(index, guid)
                    })
                }),
        );
        check("draft_link", draft_link);
        check("combine_link", combine_link);
        check("thread_link", thread_link);
        check("joint_origin_link", joint_origin_link);
        check("joint_code", design::assembly::joint_code_holds(scope));
        check("work_point_link", work_point_link);
        check("work_plane_link", work_plane_link);
        check(
            "sketch_placement_link",
            super::sketch_scope::placement_link(ctx, scope),
        );
        check(
            "extrude_side_controls",
            scope.extrude_side_controls().is_none_or(|controls| {
                scope.extrude_prologue().is_some_and(|prologue| {
                    extrude_side_controls_admitted(
                        controls,
                        prologue,
                        scope.reference_members().len(),
                    )
                })
            }),
        );
        check(
            "extrude_target_words",
            scope.extrude_target_words().is_none_or(|words| {
                scope.extrude_prologue().is_some_and(|prologue| {
                    extrude_target_words_admitted(words, prologue, scope.has_typed_references())
                })
            }),
        );
        check(
            "extrude_limit_faces",
            extrude_limit_faces_hold(scope, &scope_groups),
        );
        check(
            "extrude_limit_vertices",
            extrude_limit_vertices_hold(scope, &scope_groups),
        );
        check(
            "extrude_outside_targets",
            extrude_outside_targets_hold(scope, &scope_groups),
        );
        check(
            "extrude_shown_end",
            extrude_shown_end_holds(scope, &scope_groups),
        );
        check(
            "extrude_opposed_normal",
            scope.extrude_opposed_normal().is_none_or(|opposed| {
                scope
                    .extrude_prologue()
                    .is_some_and(|prologue| opposed_normal_admitted(opposed, prologue))
            }),
        );
        check(
            "extrude_profile_places",
            extrude_profile_places_hold(scope, &scope_groups),
        );
        check(
            "extrude_profile_faces",
            extrude_profile_faces_hold(scope, &scope_groups),
        );
        check("extrude_cap_profile", extrude_cap_profile_holds(scope));
        check(
            "extrude_lost_members",
            extrude_lost_members_hold(scope, &scope_groups),
        );
        check("operand_places", operand_places_hold(scope, &scope_groups));
        check("combine_tool_entities", combine_tool_entities_hold(scope));
        check("combine_tool_places", combine_tool_places_hold(scope));
        check("unique_index", unique_index);
        if !failed.is_empty() {
            findings.push(Finding {
                entity: Some(scope.id.clone()),
                ..Finding::new(
                    Check::NativeLinks,
                    super::NATIVE_CONSTANT_RULE,
                    Severity::Error,
                    format!(
                        "Fusion Design parameter scope has an invalid paired frame: {}",
                        failed.join(", ")
                    ),
                )
            });
        }
        if scope.ruled_surface_operation().is_some_and(|operation| {
            !ruled_surface_inputs_hold(
                scope,
                operation,
                &scope_groups.clone().collect::<Vec<_>>(),
                &native.design_edge_operands,
            )
        }) {
            findings.push(Finding { entity: Some(scope.id.clone()), ..Finding::new(Check::NativeLinks, cadmpeg_ir::rule_name!(
                    "f3d/parameter_scopes.fusion-ruled-surface-inputs-assumed"
                ), Severity::Warning, "Fusion SurfaceRuled boundary groups are not all edge groups, or its selection inputs do not start with the first ruled edge or hold an input of unknown meaning"
                        .into()) });
        }
        if split_face_link
            && scope.split_face_operation().is_some_and(
                cadmpeg_f3d_native::records::feature::split_face::DesignSplitFaceOperation::carrier_type_assumed,
            )
        {
            findings.push(Finding { entity: Some(scope.id.clone()), ..Finding::new(Check::NativeLinks, cadmpeg_ir::rule_name!(
                    "f3d/parameter_scopes.fusion-splitface-carrier-registration-conflicts-inline"
                ), Severity::Warning, "Fusion SplitFace carrier registration conflicts with its inline type qualifier"
                        .into()) });
        }
    }
    Ok(())
}

pub(super) fn deleted_members_hold(
    scope: &records::feature::scope::DesignParameterScope,
    records_by_index: &FastMap<(&str, u32), &records::decal::DesignRecordHeader>,
    native_stream: &str,
) -> bool {
    scope.deleted_members.as_ref().is_none_or(|deleted| {
        deleted.frame_holds(scope.record_index)
            && design::decode::deleted_members::table_evidence(
                &deleted.table_bytes,
                deleted.table_byte_offset,
            )
            .is_some_and(|table| {
                table.record_index == deleted.table_record_index
                    && table.class_tag == deleted.table_class_tag
                    && table.entries == deleted.entries
                    && table.owner == deleted.owner
            })
            && records_by_index
                .get(&(native_stream, deleted.table_record_index))
                .is_some_and(|header| {
                    header.byte_offset == deleted.table_byte_offset
                        && header.class_tag == deleted.table_class_tag
                })
            && deleted.members.iter().all(|member| {
                !records_by_index.contains_key(&(native_stream, *member))
                    && scope.names_record(*member)
            })
    })
}

pub(super) const STANDARD_ROOT_COMPONENT_ENTITY: u32 = 3;

pub(super) fn act_link_is_document_root(
    native: &cadmpeg_f3d_native::native::F3dNative,
    stream: &str,
    tracked: u32,
) -> bool {
    if tracked == STANDARD_ROOT_COMPONENT_ENTITY {
        return true;
    }
    let folder = stream.rsplitn(3, '/').nth(2);
    let component_entities = |entity: u32| {
        let rows = native.design_types.iter().filter(|kind| {
            ids::native_stream(kind.id()).and_then(|design| design.rsplitn(3, '/').nth(2)) == folder
        });
        crate::metastream::registered_as(
            rows.map(|kind| &**kind),
            u64::from(entity),
            records::body_ownership::COMPONENT_GUID,
        )
    };
    !component_entities(STANDARD_ROOT_COMPONENT_ENTITY) && component_entities(tracked)
}
