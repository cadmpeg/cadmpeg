// SPDX-License-Identifier: Apache-2.0
//! Borrowed native wire fields of a parameter scope.

use super::{DesignParameterScope, DesignScopePayload};
use crate::records::identity::MaybeRecordedValue;
use crate::records::serde_column::{RunOffsets, RunValues};
use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};

fn maybe_value<T>(field: &MaybeRecordedValue<T>) -> &T {
    match field {
        MaybeRecordedValue::Located(located) => &located.value,
        MaybeRecordedValue::Unlocated(value) => value,
    }
}

fn maybe_offset<T>(field: &MaybeRecordedValue<T>) -> Option<u64> {
    match field {
        MaybeRecordedValue::Located(located) => Some(located.offset),
        MaybeRecordedValue::Unlocated(_) => None,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case", tag = "primitive")]
enum SolidPrimitiveRef<'a> {
    Box(&'a super::DesignBoxPrimitive),
    Cylinder(&'a super::DesignCylinderPrimitive),
    Sphere(&'a super::DesignSpherePrimitive),
    Torus(&'a super::DesignTorusPrimitive),
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case", tag = "operation")]
enum DirectFaceRef<'a> {
    OffsetFaces(&'a super::DesignOffsetFacesOperation),
    Shell(&'a super::DesignShellOperation),
    Thicken(&'a super::DesignThickenOperation),
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum PathConstructionRef<'a> {
    Revolve(&'a super::DesignRevolveConstruction),
    Loft(&'a super::DesignLoftConstruction),
    Sweep(&'a super::DesignSweepConstruction),
    Pipe(&'a super::DesignPipeConstruction),
}

impl Serialize for DesignParameterScope {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        macro_rules! emit {
            ($key:literal, $value:expr) => {
                map.serialize_entry($key, &$value)?
            };
        }
        macro_rules! emit_opt {
            ($key:literal, $value:expr) => {
                if let Some(value) = $value {
                    map.serialize_entry($key, &value)?;
                }
            };
        }

        emit_opt!("captured_positions", self.captured_positions.as_ref());
        emit_opt!("occurrence_transfer", self.occurrence_transfer.as_ref());
        emit_opt!(
            "occurrence_transfer_intent",
            self.occurrence_transfer_intent.as_ref()
        );
        emit_opt!("placed_occurrences", self.placed_occurrences.as_ref());
        emit_opt!("component_pattern", self.component_pattern.as_ref());
        emit_opt!("swept_selection", self.swept_selection.as_ref());
        emit_opt!("mesh_tessellation", self.mesh_tessellation.as_ref());
        emit_opt!("mesh_operation", self.mesh_operation.as_ref());
        emit_opt!("form_evidence", self.form_evidence.as_ref());
        emit_opt!("decal_prefix", self.decal_prefix.as_ref());
        emit_opt!("product_owner", self.product_owner.as_ref());
        macro_rules! emit_some {
            ($key:literal, $values:expr) => {
                if !$values.is_empty() {
                    emit!($key, &$values);
                }
            };
        }
        emit_some!("mesh_sources", self.mesh_sources);
        emit_some!("form_cages", self.form_cages);
        emit_some!("input_states", self.input_states);
        emit_some!("datum_inputs", self.datum_inputs);
        emit_some!("output_bodies", self.output_bodies);
        emit_some!("unbound_outputs", self.unbound_outputs);
        if self.history_inferred {
            emit!("history_inferred", self.history_inferred);
        }
        emit_opt!("inserted_body_kind", self.inserted_body_kind);
        emit_opt!("configured_suppression", self.configured_suppression);
        emit_some!("linked_scopes", self.linked_scopes);
        emit_some!("result_sketches", self.result_sketches);
        emit_opt!("identity_history", self.identity_history.as_ref());
        emit_some!("profile_regions", self.profile_regions);
        emit_some!("group_profiles", self.group_profiles);
        emit_some!("operand_places", self.operand_places);
        emit_some!("combine_tool_entities", self.combine_tool_entities);
        emit_some!("combine_tool_places", self.combine_tool_places);
        emit!("id", &self.id);
        emit!("byte_offset", self.byte_offset);
        emit!("class_tag", self.class_tag.as_str());
        emit!("record_index", self.record_index);
        emit!("frame_length", self.frame_length);
        emit!("kind", self.kind_name());
        emit_opt!("source_kind", self.source_kind.as_ref());
        emit!("kind_offset", self.kind_offset);

        if let Some(extrude) = self.extrude() {
            emit_opt!("extrude_prologue", extrude.extrude_prologue.as_ref());
            emit_opt!(
                "extrude_side_controls",
                extrude.extrude_side_controls.as_ref()
            );
            emit_opt!(
                "extrude_target_words",
                extrude.extrude_target_words.as_ref()
            );
            if extrude.extrude_first_target_absent {
                emit!(
                    "extrude_first_target_absent",
                    extrude.extrude_first_target_absent
                );
            }
            emit_opt!("extrude_walls", extrude.extrude_walls.as_ref());
            emit_opt!(
                "fixed_extrude_parameters",
                extrude.fixed_extrude_parameters.as_ref()
            );
            emit_opt!("extrude_profile", extrude.extrude_profile.as_ref());
            emit_opt!(
                "extrude_native_profiles",
                extrude.extrude_native_profiles.as_ref()
            );
            emit_opt!(
                "join_consumed_bodies",
                extrude.join_consumed_bodies.as_ref()
            );
            emit_some!("extrude_limit_faces", extrude.extrude_limit_faces);
            emit_some!("extrude_limit_vertices", extrude.extrude_limit_vertices);
            emit_some!("extrude_outside_targets", extrude.extrude_outside_targets);
            emit_opt!("extrude_shown_end", extrude.extrude_shown_end.as_ref());
            emit_opt!(
                "extrude_opposed_normal",
                extrude.extrude_opposed_normal.as_ref()
            );
            emit_some!("extrude_profile_places", extrude.extrude_profile_places);
            emit_some!("extrude_profile_faces", extrude.extrude_profile_faces);
            emit_opt!("extrude_cap_profile", extrude.extrude_cap_profile.as_ref());
            emit_opt!(
                "extrude_lost_members",
                extrude.extrude_lost_members.as_ref()
            );
        }
        if let Some(coil) = self.coil() {
            if let Some(value) = coil.operation.as_ref() {
                emit!("coil_operation", &value.value);
                emit!("coil_operation_offset", value.offset);
            }
            if let Some(value) = coil.extent.as_ref() {
                emit!("coil_extent", maybe_value(value));
                emit_opt!("coil_extent_offset", maybe_offset(value));
            }
            if let Some(value) = coil.section.as_ref() {
                emit!("coil_section", maybe_value(value));
                emit_opt!("coil_section_offset", maybe_offset(value));
            }
            if let Some(value) = coil.section_placement.as_ref() {
                emit!("coil_section_placement", maybe_value(value));
                emit_opt!("coil_section_placement_offset", maybe_offset(value));
            }
            if let Some(value) = coil.clockwise.as_ref() {
                emit!("coil_clockwise", maybe_value(value));
                emit_opt!("coil_clockwise_offset", maybe_offset(value));
            }
            emit_opt!("coil_placement", coil.placement.as_ref());
            emit_opt!("coil_transform", coil.transform.as_ref());
        }

        emit!("feature_ordinal", self.feature_ordinal.get());
        emit!("feature_ordinal_offset", self.feature_ordinal_offset);
        emit_opt!("label", self.label.as_ref());
        emit_opt!("display_name", self.display_name.as_deref());
        emit_opt!("item_name", self.item_name.as_ref());
        emit_opt!("tail_flags", self.tail_flags.as_ref());
        emit_opt!("companion_suppressed", self.companion_suppressed.as_ref());
        emit_opt!("flange_side", self.flange_side.as_ref());
        emit_opt!("history_state_id", self.history_state_id);
        emit!("history_state_id_offset", self.history_state_id_offset());
        emit_opt!("previous_history_state_id", self.previous_history_state_id);
        emit!(
            "previous_history_state_id_offset",
            self.previous_history_state_id_offset.unwrap_or(0)
        );
        emit!("reference_count_offset", self.reference_count_offset);
        emit!("reference_members", RunValues(&self.reference_members));
        emit!(
            "reference_member_offsets",
            RunOffsets(&self.reference_members)
        );

        match &self.payload {
            DesignScopePayload::SpherePrimitive(Some(value)) => {
                emit!("solid_primitive", SolidPrimitiveRef::Sphere(value));
            }
            DesignScopePayload::TorusPrimitive(Some(value)) => {
                emit!("solid_primitive", SolidPrimitiveRef::Torus(value));
            }
            DesignScopePayload::BoxPrimitive(Some(value)) => {
                emit!("solid_primitive", SolidPrimitiveRef::Box(value));
            }
            DesignScopePayload::CylinderPrimitive(Some(value)) => {
                emit!("solid_primitive", SolidPrimitiveRef::Cylinder(value));
            }
            DesignScopePayload::OffsetFaces(Some(value)) => {
                emit!("direct_face_operation", DirectFaceRef::OffsetFaces(value));
            }
            DesignScopePayload::Shell(Some(value)) => {
                emit!("direct_face_operation", DirectFaceRef::Shell(value));
            }
            DesignScopePayload::Thicken(Some(value)) => {
                emit!("direct_face_operation", DirectFaceRef::Thicken(value));
            }
            DesignScopePayload::MotionLink(Some(value)) => {
                emit!("linked_motions", value);
            }
            DesignScopePayload::GeometricRelationship(Some(value)) => {
                emit!("geometric_relationship", value);
            }
            DesignScopePayload::SilhouetteSplit(Some(value)) => {
                emit!("silhouette_split_operation", value);
            }
            DesignScopePayload::Rib(Some(value)) | DesignScopePayload::Web(Some(value)) => {
                emit!("rib_operation", value);
            }
            DesignScopePayload::Move(Some(value)) | DesignScopePayload::MoveFace(Some(value)) => {
                emit!("move_operation", value);
            }
            _ => {}
        }

        emit_opt!("align_envelope", self.align_envelope());
        emit_opt!("modify_operation", self.modify_operation());
        emit_opt!("scale_operation", self.scale_operation());
        emit_opt!("reverse_normal_operation", self.reverse_normal_operation());
        emit_opt!("path_pattern_settings", self.path_pattern_settings());
        emit_opt!("mesh_face_groups", self.mesh_face_groups());
        emit_opt!("unstitch_operation", self.unstitch_operation());
        if let DesignScopePayload::Split(split) = &self.payload {
            emit_opt!("split_tool_extension", split.extend_tool.as_ref());
        }
        emit_opt!("surface_stitch_operation", self.surface_stitch_operation());
        emit_opt!("surface_extend_operation", self.surface_extend_operation());
        emit_opt!("surface_untrim_operation", self.surface_untrim_operation());
        emit_opt!("replace_face_operation", self.replace_face_operation());
        emit_opt!("surface_offset_operation", self.surface_offset_operation());
        emit_opt!("ruled_surface_operation", self.ruled_surface_operation());
        if let Some(base_flange) = self.base_flange() {
            emit_opt!(
                "base_flange_operation",
                base_flange.base_flange_operation.as_ref()
            );
            emit_opt!(
                "base_flange_profile",
                base_flange.base_flange_profile.as_ref()
            );
        }
        if let DesignScopePayload::SurfacePatch(patch) = &self.payload {
            if !patch.boundaries.is_empty() {
                emit!("surface_patch_boundaries", &patch.boundaries);
            }
            emit_opt!("surface_patch_normal", patch.normal.as_ref());
            emit_opt!("surface_patch_selection", patch.selection.as_ref());
        }
        emit_opt!("edge_flange_operation", self.edge_flange_operation());
        emit_opt!("edge_flange_construction", self.edge_flange_construction());
        emit_opt!("hem_operation", self.hem_operation());
        emit_opt!("contour_flange_operation", self.contour_flange_operation());
        emit_opt!("bend_operation", self.bend_operation());
        emit_opt!("convert_operation", self.convert_operation());
        emit_opt!("rip_operation", self.rip_operation());
        emit_opt!("corner_closure_operation", self.corner_closure_operation());
        emit_opt!("unfold_operation", self.unfold_operation());
        emit_opt!("refold_operation", self.refold_operation());
        emit_opt!("fixed_fillet_parameters", self.fixed_fillet_parameters());
        emit_opt!("fillet_sets", self.fillet_sets());
        emit_opt!("fillet_full_rounds", self.full_rounds());
        emit_opt!("fixed_chamfer_parameters", self.fixed_chamfer_parameters());
        emit_opt!("chamfer_sets", self.chamfer_sets());
        emit_opt!("chamfer_specification", self.chamfer_specification());

        match &self.payload {
            DesignScopePayload::Revolve(Some(value)) => {
                emit!(
                    "path_feature_construction",
                    PathConstructionRef::Revolve(value)
                );
            }
            DesignScopePayload::Loft(Some(value)) => {
                emit!(
                    "path_feature_construction",
                    PathConstructionRef::Loft(value)
                );
            }
            DesignScopePayload::Pipe(Some(value)) => {
                emit!(
                    "path_feature_construction",
                    PathConstructionRef::Pipe(value)
                );
            }
            DesignScopePayload::Sweep(Some(value)) => {
                emit_opt!(
                    "path_feature_construction",
                    value.construction.as_ref().map(PathConstructionRef::Sweep)
                );
                emit_opt!("sweep_profile", value.sweep_profile.as_ref());
            }
            _ => {}
        }

        emit_opt!("combine_operation", self.combine_operation());
        emit_opt!("combine_named_tail", self.combine_named_tail());
        emit_opt!("split_face_operation", self.split_face_operation());
        if let Some(fill) = self.boundary_fill() {
            emit_opt!("boundary_fill", fill.prefix.as_ref());
            emit_opt!("boundary_fill_named_tail", fill.named_tail.as_ref());
        }
        emit_opt!("thread_construction", self.thread_construction());
        emit_opt!("emboss_construction", self.emboss_construction());
        emit_opt!("draft_operation", self.draft_operation());
        match &self.payload {
            DesignScopePayload::CPattern(value) | DesignScopePayload::CircularPattern(value) => {
                emit_opt!("circular_pattern_construction", value.as_ref());
            }
            DesignScopePayload::RPattern(value) | DesignScopePayload::RectangularPattern(value) => {
                emit_opt!("rectangular_pattern_construction", value.as_ref());
            }
            _ => {}
        }
        emit_opt!("assembly_alignment", self.assembly_alignment());
        match &self.payload {
            DesignScopePayload::ComponentInsert(value) => {
                emit_opt!("component_insert_construction", value.construction.as_ref());
                emit_opt!(
                    "component_insert_placement",
                    value.unresolved_placement.as_ref()
                );
            }
            DesignScopePayload::DerivedInstance(value) => {
                emit_opt!("derived_instance_construction", value.as_ref());
            }
            DesignScopePayload::CopyPaste(value) => {
                emit_opt!("copy_paste_component_operation", value.as_ref());
            }
            _ => {}
        }
        emit_opt!("mirror_construction", self.mirror_construction());
        emit_opt!(
            "copy_paste_bodies_operation",
            self.copy_paste_bodies_operation()
        );
        emit_opt!(
            "base_feature_construction",
            self.base_feature_construction()
        );
        if let Some(frame) = self.work_plane_frame() {
            emit!("work_plane_transform", &frame.work_plane_transform);
            emit!(
                "work_plane_transform_offset",
                frame.work_plane_transform_offset
            );
            if let Some(reference) = frame.reference.as_ref() {
                emit!("work_plane_reference", reference.work_plane_reference);
                emit!(
                    "work_plane_reference_offset",
                    reference.work_plane_reference_offset
                );
            }
            emit_opt!(
                "work_plane_construction",
                frame.work_plane_construction.as_ref()
            );
            emit_opt!(
                "work_plane_input_selections",
                frame.input_selections.as_ref()
            );
            emit_opt!("work_plane_entity", frame.work_plane_entity);
            emit_opt!(
                "work_plane_component_transform",
                frame.work_plane_component_transform.as_ref()
            );
        }
        emit_opt!("work_axis_construction", self.work_axis_construction());
        if let Some(frame) = self.joint_origin_frame() {
            emit_opt!("joint_origin_carrier", frame.carrier.as_ref());
            emit!("joint_origin_transform", &frame.joint_origin_transform);
            emit!(
                "joint_origin_transform_offset",
                frame.joint_origin_transform_offset
            );
            if let Some(reference) = frame.reference.as_ref() {
                emit!("joint_origin_reference", reference.joint_origin_reference);
                emit!(
                    "joint_origin_reference_offset",
                    reference.joint_origin_reference_offset
                );
            }
        }
        emit_opt!("work_point_construction", self.work_point_construction());
        if !self.unclosed_construction_operand_groups.is_empty() {
            emit!(
                "unclosed_construction_operand_groups",
                &self.unclosed_construction_operand_groups
            );
        }
        if let Some(deleted_members) = &self.deleted_members {
            emit!("deleted_members", deleted_members);
        }
        if let Some(derived_base_owner) = &self.derived_base_owner {
            emit!("derived_base_owner", derived_base_owner);
        }
        emit_opt!("derived_base_source", self.derived_base_source.as_ref());
        emit_opt!("derived_base_run", self.derived_base_run.as_ref());
        if self.derived_base_without_bodies {
            emit!(
                "derived_base_without_bodies",
                self.derived_base_without_bodies
            );
        }
        emit_opt!("component_item", self.component_item.as_ref());
        if self.component_unread {
            emit!("component_unread", self.component_unread);
        }
        emit_opt!("hole_construction", self.hole_construction());
        emit_opt!("hole_extent", self.hole_extent());
        if let Some(sketch) = self.sketch_entity() {
            emit!("entity_id", sketch.entity_id.as_str());
            emit!("entity_suffix", sketch.entity_id.suffix());
            emit!("entity_reference_offset", sketch.entity_reference_offset);
        }
        emit!("paired_class_tag", self.paired_class_tag.as_str());
        emit!("paired_byte_offset", self.paired_byte_offset);
        map.end()
    }
}
