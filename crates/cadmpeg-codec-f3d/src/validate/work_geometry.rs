// SPDX-License-Identifier: Apache-2.0
//! Validation of work point, work plane, and vertex recipe constructions.

use super::{design_stream, Ctx};
use crate::{design, records};
use cadmpeg_core::CodecError;

pub(super) fn valid_work_point_construction(
    ctx: &Ctx,
    scope: &records::feature::scope::DesignParameterScope,
    native_stream: &str,
) -> Result<bool, CodecError> {
    let Some(construction) = scope.work_point_construction() else {
        return Ok(true);
    };
    let native = ctx.native;
    if construction.point_record_byte_offset >= construction.position_offset
        || construction.position_offset >= construction.reference_type_offset
        || !scope
            .reference_members()
            .values()
            .any(|value| value == &construction.point_record_index)
        || ctx
            .records_by_index
            .get(&(native_stream, construction.point_record_index))
            .is_none_or(|header| header.byte_offset != construction.point_record_byte_offset)
    {
        return Ok(false);
    }

    construction
        .rule
        .inputs()
        .iter()
        .try_fold(true, |valid, input| {
            if !valid {
                return Ok(false);
            }
            let header = ctx
                .records_by_index
                .get(&(native_stream, input.record_index()));
            Ok(scope
                .reference_members()
                .values()
                .any(|value| value == &input.record_index())
                && input.reference_offset > construction.reference_type_offset
                && header.is_some() && match input.carrier() {
                None => true,
                Some(
                    records::feature::work_geometry::DesignWorkPointInputCarrier::EdgeRecipe {
                        operand_id,
                    },
                ) => native.design_edge_operands.iter().any(|operand| {
                    operand.id == *operand_id
                        && design_stream(&operand.id) == native_stream
                        && operand.scope_record_index == scope.record_index
                        && operand.record_index() == input.record_index()
                }),
                Some(
                    records::feature::work_geometry::DesignWorkPointInputCarrier::VertexRecipe {
                        recipe: vertex,
                    },
                ) => valid_vertex_recipe(ctx, scope, native_stream, input.record_index(), vertex),
                Some(records::feature::work_geometry::DesignWorkPointInputCarrier::WorkPlane {
                    selection,
                }) => {
                    header.is_some_and(|header| {
                        header.class_tag == selection.class_tag
                            && selection.asset_id_offset() > header.byte_offset
                    }) && u32::try_from(selection.primary_identity)
                        .ok()
                        .and_then(|identity| identity.checked_add(1))
                        == Some(selection.work_plane_scope_record_index)
                        && native.design_parameter_scopes.iter().any(|plane| {
                            design_stream(&plane.id) == native_stream
                                && plane.kind()
                                    == crate::records::feature::scope::DesignFeatureKind::WorkPlane
                                && plane.record_index == selection.work_plane_scope_record_index
                        })
                }
                Some(
                    records::feature::work_geometry::DesignWorkPointInputCarrier::OriginPlane {
                        selection,
                    },
                ) => {
                    let origin = crate::design::decode::meta::sole_origin(
                        &native.design_types,
                        native_stream,
                    );
                    let expected_plane =
                        origin
                            .get(&selection.primary_identity)
                            .and_then(|entity| match entity {
                                crate::design::decode::meta::OriginEntity::Plane(plane) => {
                                    u8::try_from(*plane).ok()
                                }
                                crate::design::decode::meta::OriginEntity::Axis(_) => None,
                            });
                    header.is_some_and(|header| {
                        header.class_tag == selection.class_tag
                            && selection.asset_id_offset() > header.byte_offset
                    }) && expected_plane == Some(selection.plane)
                }
                Some(
                    records::feature::work_geometry::DesignWorkPointInputCarrier::SketchPoint {
                        selection,
                    },
                ) => {
                    header.is_some_and(|header| {
                        header.class_tag == selection.class_tag
                            && selection.asset_id_offset() > header.byte_offset
                    }) && u32::try_from(selection.point_persistent_id).is_ok()
                        && !selection.point_native_id.trim().is_empty()
                        && native.sketch_points.iter().any(|point| {
                            point.id == selection.point_native_id
                                && design_stream(&point.id) == native_stream
                                && point.owner_reference == Some(selection.sketch_record_index)
                                && point.persistent_id() == Some(selection.point_persistent_id)
                        })
                }
            })
        })
}

/// Whether each sketch point of a `WorkAxis` belongs to an input of the axis
/// and to its Design stream.
pub(super) fn valid_work_axis_sketch_points(
    ctx: &Ctx,
    scope: &records::feature::scope::DesignParameterScope,
    native_stream: &str,
) -> bool {
    scope.work_axis_construction().is_none_or(|axis| {
        let inputs = axis.input_records();
        axis.sketch_points.iter().all(|named| {
            inputs.contains(&named.record_index)
                && design_stream(&named.point_native_id) == native_stream
                && ctx
                    .native
                    .sketch_points
                    .iter()
                    .any(|point| point.id == named.point_native_id)
        })
    })
}

/// Whether the inputs of a `WorkPlane` frame are members of its reference
/// table in table order and of the one form that its placement `refType`
/// reads: for `refType` 2 and 3 entity selections, each registered as an input
/// selection, with its identity after its record header and, where the record
/// headers of its identity record and of the next record are stored, between
/// them and ending at the next; for `refType` 11 recipe selections, each
/// registered as a recipe selection, whose face or vertex recipe follows its
/// record header with no stored header of a record outside its recipe
/// envelope between.
fn valid_input_selections(
    ctx: &Ctx,
    scope: &records::feature::scope::DesignParameterScope,
    native_stream: &str,
    (ref_type, selections): (u32, &[records::feature::scope::DesignWorkPlaneInput]),
) -> bool {
    use crate::design::decode::operands::work_constructions as constructions;
    use crate::design::decode::placement_construction::work_planes::{
        ANGLE_REF_TYPE, TANGENT_REF_TYPE,
    };
    use records::feature::scope::DesignWorkPlaneInput;
    use records::recipes::ConstructionRecipeKind;
    let Some(bulk_entry_name) = native_stream
        .strip_prefix("f3d:")
        .and_then(crate::ids::decode_identity_key_component)
    else {
        return false;
    };
    let registrations =
        constructions::stream_registrations(&ctx.native.design_types, &bulk_entry_name);
    let header = |record: u32| ctx.records_by_index.get(&(native_stream, record));
    let mut members = scope.reference_members().values();
    !selections.is_empty()
        && selections.iter().all(|selection| {
            let record = selection.record_index();
            if !members.any(|member| *member == record) {
                return false;
            }
            let Some(start) = header(record).map(|header| header.byte_offset) else {
                return false;
            };
            match (ref_type, selection) {
                (ANGLE_REF_TYPE, DesignWorkPlaneInput::Entity(entity)) => {
                    let offset = entity.primary_identity_offset;
                    constructions::registered_input_selection(&registrations, record)
                        && start < offset
                        && record
                            .checked_add(3)
                            .and_then(header)
                            .is_none_or(|identity| identity.byte_offset < offset)
                        && record
                            .checked_add(4)
                            .and_then(header)
                            .is_none_or(|next| offset.checked_add(8) == Some(next.byte_offset))
                }
                (
                    crate::design::decode::placement_construction::work_planes::OFFSET_REF_TYPE,
                    DesignWorkPlaneInput::Entity(entity),
                ) => {
                    let offset = entity.primary_identity_offset;
                    constructions::registered_input_selection(&registrations, record)
                        && start < offset
                        && record
                            .checked_add(3)
                            .and_then(header)
                            .is_none_or(|identity| identity.byte_offset < offset)
                        && record
                            .checked_add(4)
                            .and_then(header)
                            .is_none_or(|next| offset.checked_add(8) == Some(next.byte_offset))
                }
                (
                    crate::design::decode::placement_construction::work_planes::OFFSET_REF_TYPE,
                    DesignWorkPlaneInput::SketchProfile(profile),
                ) => {
                    let offset = profile.sketch_record_offset;
                    constructions::registered_sketch_profile(&registrations, record)
                        && profile.sketch_record_index != 0
                        && start < offset
                        && record
                            .checked_add(1)
                            .and_then(header)
                            .is_none_or(|nested| nested.byte_offset < offset)
                }
                (
                    ANGLE_REF_TYPE
                    | crate::design::decode::placement_construction::work_planes::PATH_REF_TYPE,
                    DesignWorkPlaneInput::SketchCurve(curve),
                ) => {
                    let offset = curve.sketch_placement_offset;
                    constructions::registered_path_curve_selection(&registrations, record)
                        && curve.sketch_placement_record != 0
                        && curve.curve_identity != 0
                        && start < offset
                        && record
                            .checked_add(3)
                            .and_then(header)
                            .is_none_or(|identity| identity.byte_offset < offset)
                        && record
                            .checked_add(4)
                            .and_then(header)
                            .is_none_or(|next| offset.checked_add(16) == Some(next.byte_offset))
                }
                (TANGENT_REF_TYPE, DesignWorkPlaneInput::Recipe(input)) => {
                    let envelope =
                        |index: u32| (0..=3).any(|delta| record.checked_add(delta) == Some(index));
                    let mut named = ctx
                        .native
                        .construction_recipes
                        .iter()
                        .filter(|recipe| design_stream(&recipe.id) == native_stream)
                        .filter(|recipe| recipe.id == input.recipe_id);
                    constructions::registered_recipe_selection(&registrations, record)
                        && matches!(
                            input.recipe_kind,
                            ConstructionRecipeKind::Face | ConstructionRecipeKind::Vertex
                        )
                        && matches!(
                            (named.next(), named.next()),
                            (Some(recipe), None)
                                if recipe.kind == input.recipe_kind
                                    && start < recipe.byte_offset
                                    && !ctx.records_by_index.iter().any(|((stream, index), other)| {
                                        *stream == native_stream
                                            && !envelope(*index)
                                            && start < other.byte_offset
                                            && other.byte_offset < recipe.byte_offset
                                    })
                        )
                }
                _ => false,
            }
        })
}

/// Whether the plane entity of the frame of `scope` is absent, or the
/// constructed plane entity directly before the scope.
fn valid_plane_entity(
    ctx: &Ctx,
    scope: &records::feature::scope::DesignParameterScope,
    native_stream: &str,
) -> bool {
    use crate::design::decode::{
        operands::work_constructions::stream_registrations,
        placement_construction::work_planes::is_entity_before_scope,
    };
    let Some(entity) = scope
        .work_plane_frame()
        .and_then(|frame| frame.work_plane_entity)
    else {
        return true;
    };
    native_stream
        .strip_prefix("f3d:")
        .and_then(crate::ids::decode_identity_key_component)
        .is_some_and(|entry| {
            is_entity_before_scope(
                &stream_registrations(&ctx.native.design_types, &entry),
                entity,
                scope.record_index,
            )
        })
}

pub(super) fn valid_work_plane_construction(
    ctx: &Ctx,
    scope: &records::feature::scope::DesignParameterScope,
    native_stream: &str,
) -> bool {
    let Some(frame) = scope.work_plane_frame() else {
        return true;
    };
    if !valid_plane_entity(ctx, scope, native_stream) {
        return false;
    }
    let placements = &ctx.native.design_placement_constructions;
    let typed_operand =
        crate::design::decode::placement_construction::work_planes::has_operand(scope, placements);
    if typed_operand {
        let solved = records::feature::scope::DesignWorkPlaneTransform {
            input_selections: None,
            work_plane_construction: None,
            work_plane_entity: None,
            ..frame.clone()
        };
        return crate::design::decode::placement_construction::work_planes::solved_frame(
            scope, placements,
        )
        .as_ref()
            == Some(&solved)
            && frame.input_selections.as_ref().is_none_or(|selections| {
                crate::design::decode::placement_construction::work_planes::unique_placement(
                    scope, placements,
                )
                .is_some_and(|placement| {
                    valid_input_selections(
                        ctx,
                        scope,
                        native_stream,
                        (placement.fields.ref_type.value, selections),
                    )
                })
            })
            && frame
                .work_plane_construction
                .as_ref()
                .is_none_or(|construction| {
                    construction
                        .inputs()
                        .iter()
                        .all(|input| input.resolution.is_some())
                        && valid_three_point_plane(
                        ctx,
                        scope,
                        native_stream,
                        construction,
                        crate::design::decode::operands::work_constructions::placement_reference(
                            scope, placements,
                        ),
                    )
                });
    }
    if frame.input_selections.is_some() {
        return false;
    }
    let Some(construction) = &frame.work_plane_construction else {
        return true;
    };
    valid_three_point_plane(
        ctx,
        scope,
        native_stream,
        construction,
        scope.work_plane_reference(),
    )
}

/// Whether `construction` is the three-point construction of `scope` whose
/// construction reference is `reference`.
fn valid_three_point_plane(
    ctx: &Ctx,
    scope: &records::feature::scope::DesignParameterScope,
    native_stream: &str,
    construction: &records::feature::work_geometry::DesignWorkPlaneConstruction,
    reference: Option<u32>,
) -> bool {
    let Some(frame) = scope.work_plane_frame() else {
        return false;
    };
    let placement_record_index = &construction.placement_record_index;
    let inputs = construction.inputs();
    let Some([placement, first, second, third, extra_offset]) =
        scope.reference_members().values_array()
    else {
        return false;
    };
    let Some(placement_header) = ctx
        .records_by_index
        .get(&(native_stream, *placement_record_index))
    else {
        return false;
    };
    let transform_offset = frame.work_plane_transform_offset;
    let Some(owner) = ctx.native.design_parameter_owners.iter().find(|owner| {
        design_stream(owner.id()) == native_stream
            && owner.record_index() == *extra_offset
            && owner.scope_record_index() == scope.record_index
            && owner.evaluated_value().get() == 0.0
    }) else {
        return false;
    };

    placement == placement_record_index
        && [
            inputs[0].record_index(),
            inputs[1].record_index(),
            inputs[2].record_index(),
        ] == [*first, *second, *third]
        && reference == Some(*extra_offset)
        && transform_offset > placement_header.byte_offset
        && inputs.iter().all(|input| {
            valid_vertex_recipe(ctx, scope, native_stream, input.record_index(), input)
        })
        && ctx.native.design_parameters.iter().any(|parameter| {
            design_stream(&parameter.id) == native_stream
                && parameter.record_index == owner.parameter_record_index()
                && parameter.owner_record_index() == Some(owner.record_index())
                && parameter.source_kind() == "ExtraOffset"
                && parameter.evaluated_value().get() == 0.0
        })
}

pub(super) fn valid_vertex_recipe(
    ctx: &Ctx,
    scope: &records::feature::scope::DesignParameterScope,
    native_stream: &str,
    record_index: u32,
    vertex: &records::feature::work_geometry::DesignVertexRecipe,
) -> bool {
    let header = ctx.records_by_index.get(&(native_stream, record_index));
    let recipe = ctx.recipes_by_id.get(vertex.recipe_id.as_str());
    let mut expected_references = design::decode::dimension_frames::decode_recipe_references(
        &vertex.recipe_prefix_bytes,
        vertex.recipe_prefix_offset(),
    );
    for reference in &mut expected_references {
        ctx.recipe_tags.bind(reference, &scope.id);
    }
    let prefix_length = u64::try_from(vertex.recipe_prefix_bytes.len()).ok();
    let family_name_length = u64::try_from(design::construction_recipe_family_name_len(
        records::recipes::ConstructionRecipeKind::Vertex,
    ))
    .ok();
    let program_byte_length = u64::try_from(vertex.recipe_program.len())
        .ok()
        .and_then(|length| length.checked_mul(4));
    let resolution_is_valid = match vertex.resolution {
        None => true,
        Some(resolution) => {
            let state_id = resolution.state_id;
            let vertex_slot = resolution.vertex_slot();
            let histories = ctx.documents.of(&scope.id);
            let mut states = histories
                .iter()
                .flat_map(|history| history.states().iter().map(move |state| (history, state)))
                .filter(|(_, state)| state.state_id == state_id);
            states.next().is_some_and(|(history, state)| {
                states.next().is_none()
                    && history.topology(state).map_or_else(
                        || ctx.documents.is_finalized(&scope.id),
                        |topology| topology.vertices.contains(&vertex_slot),
                    )
            })
        }
    };
    vertex.record_index() == record_index
        && header.is_some_and(|header| {
            header.byte_offset == vertex.byte_offset() && header.class_tag == vertex.class_tag
        })
        && prefix_length.is_some_and(|prefix_length| {
            vertex
                .recipe_prefix_offset()
                .checked_add(prefix_length)
                .zip(recipe.and_then(|recipe| recipe.byte_offset.checked_sub(4)))
                .is_some_and(|(prefix_end, recipe_prefix_end)| prefix_end == recipe_prefix_end)
        })
        && vertex.recipe_references == expected_references
        && resolution_is_valid
        && recipe.is_some_and(|recipe| {
            design_stream(&recipe.id) == native_stream
                && recipe.kind == records::recipes::ConstructionRecipeKind::Vertex
                && recipe.byte_offset > vertex.recipe_record_byte_offset()
                && recipe.byte_offset < vertex.next_byte_offset()
                && family_name_length.is_some_and(|family_name_length| {
                    recipe
                        .byte_offset
                        .checked_add(family_name_length)
                        .is_some_and(|expected_offset| {
                            vertex.recipe_program_offset == expected_offset
                        })
                })
        })
        && program_byte_length.is_some_and(|program_byte_length| {
            program_byte_length != 0
                && vertex
                    .recipe_program_offset
                    .checked_add(program_byte_length)
                    .is_some_and(|expected_offset| expected_offset == vertex.next_byte_offset())
        })
}
