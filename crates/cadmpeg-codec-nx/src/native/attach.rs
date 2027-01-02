// SPDX-License-Identifier: Apache-2.0
//! IR-writing attachment of the native object model.
//! IR-writing attachment of the native object model.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::collections::insert_consistent;
use cadmpeg_parasolid::xt::grouping::group_pairs;

use crate::loss::NxLossCode;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::native::{native_record_id, NativeToken};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::Tolerances;
use cadmpeg_ir::unknown::part::{dropped_with, Cause, DecodeParts, GivenUpPart, Part};
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::ArenaClass;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::assets::{Asset, AssetId};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::ids::ArrangementId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, AttributeId, BodyId, UnknownId};
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

mod assembly_occurrences;
mod body_results;
pub(super) mod body_selection;
mod datums;
pub(super) mod expressions;
mod extrudes;
pub(super) mod feature_projection;
mod lineage;
mod model_projection;
mod part_images;
mod pattern_records;
mod saved_views;
mod sketch_frame;
mod symbolic_thread;

use body_selection::{
    atomic_disjoint_body_selections, boolean_participant_writer, boolean_target_output,
    boolean_target_writer, feature_body_selection, feature_body_selection_with_offset_blocks,
    feature_body_set_selection, FeatureBodySelection,
};

use feature_projection::{
    blind_hole_body_projection, block_placement, body_writing_definition,
    counterbore_body_projection, hole_body_projection, hole_package_projection, label_definition,
    makes_new_body, native_feature_parameters, non_modeling_history_definition,
    offset_surface_definition, primary_hole_outputs, recognition_tolerances,
    selected_hole_operations, selection_indices_native, simple_hole_chamfers,
    simple_hole_operations, sphere_body_projection, stored_brep_definition, thicken_definition,
    FeatureProjectionIndex, HoleOperationKind, HolePackageSources, HoleProjection, LabelSources,
    NewBodyEvidence, ProjectionArenas,
};

pub(in crate::native) fn index_last_by_id<'a, T>(
    items: &'a [T],
    id: impl Fn(&'a T) -> &'a str,
) -> BTreeMap<&'a str, &'a T> {
    items.iter().map(|item| (id(item), item)).collect()
}

fn push_native_unknown(
    ctx: &DecodeContext<'_>,
    unknowns: &mut Vec<UnknownRecord>,
    record: UnknownRecord,
) -> Result<(), CodecError> {
    ctx.charge_entities(1, "NX native unknown record")?;

    unknowns.push(record);
    Ok(())
}

use crate::container::EntryContent;
use crate::ids::{extended_id, native_entity_key, IdScope};
use crate::native::history::BodyWriterHistory;
use crate::native::om::display_color::RmDisplayColorAssignment;
use crate::native::om::{ARRANGEMENTS_ENTRY, ASSET_CATALOG_ENTRY, PART_ATTRIBUTES_ENTRY};
use crate::native::operation::{
    ArrangementRecord, Block, BlockSize, BodyOperand, ChamferRecord, Cylinder, Definition,
    DraftRecord, EdgeBlend, Extrude, History, MirrorFeatureRecord, Operation, ParameterUse,
    PickedEdge, PickedFace, PrimitiveMode, ResultMembers, ResultState, Revolve, ShellRecord,
    SketchConstraintKind, SketchConstraintRecord, SketchEntityContent, SketchEntityKind,
    SketchEntityRecord, SketchRecord, Sweep, TubeSection, WaveSource,
};
use crate::native::segments::BooleanOffsetStoreResolution;
use crate::scan::Scan;

use super::catalogue::NATIVE_CATALOGUE;
use super::display_jt::{display_jt_tessellations, DisplayJtTessellationInputs};
use super::toggle::has_complete_saved_toggle_stream;
use super::TypedNative;
use cadmpeg_ir::native::catalogue::NotePhase;

pub(crate) fn attach_container_layer(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    scan: &Scan,
    annotations: &mut AnnotationBuilder,
    unknowns: &mut Vec<UnknownRecord>,
    losses: &mut Vec<LossNote>,
    typed_native: TypedNative,
) -> Result<(), CodecError> {
    attach_container_payloads(ctx, ir, scan, annotations, unknowns, losses, typed_native)?;
    attach_indexed_om_unknowns(ctx, scan, annotations, unknowns)?;
    Ok(())
}

fn attach_container_payloads(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    scan: &Scan,
    annotations: &mut AnnotationBuilder,
    unknowns: &mut Vec<UnknownRecord>,
    losses: &mut Vec<LossNote>,
    typed_native: TypedNative,
) -> Result<(), CodecError> {
    let annotation_stream = StreamHandle::new(cadmpeg_ir::stream_name!("nx:container"));
    for (ordinal, entry) in scan.container.entries.iter().enumerate() {
        let content = entry.content();
        if !content.retains_opaque_payload_at(typed_native == TypedNative::ContainerOnly)
            || (typed_native == TypedNative::Available
                && content == EntryContent::SaveToggleInfo
                && has_complete_saved_toggle_stream(&scan.container))
        {
            continue;
        }
        let Some((offset, bytes)) = entry.payload_in(&scan.container.data) else {
            losses.push(NxLossCode::ContainerNoncanonical.note(format!(
                "Container stream '{}' has no readable payload.",
                entry.name
            )));
            continue;
        };
        let id: UnknownId = IdScope::native(cadmpeg_ir::identity_component!("container-entry"))
            .id(&cadmpeg_ir::identity_component!("opaque"), ordinal);
        annotations.note(&id, &annotation_stream, offset, Some(content.label()));
        annotations.exactness(&id, Exactness::ByteExact);
        let data = ctx.retained_copy(bytes, "retain NX opaque container payload")?;
        push_native_unknown(
            ctx,
            unknowns,
            UnknownRecord::retained(id, offset, data, Vec::new())
                .with_untyped([ArenaClass::Model, ArenaClass::Design]),
        )?;
    }
    attach_jpeg_preview_assets(ctx, ir, scan, annotations, unknowns, losses)?;
    part_images::attach(ctx, ir, scan, annotations, unknowns, losses)
}

fn attach_indexed_om_unknowns(
    ctx: &DecodeContext<'_>,
    scan: &Scan,
    annotations: &mut AnnotationBuilder,
    unknowns: &mut Vec<UnknownRecord>,
) -> Result<(), CodecError> {
    let annotation_stream = StreamHandle::new(cadmpeg_ir::stream_name!("nx:container"));
    let object_sections = scan.container.indexed_om_sections();
    let control_forms = scan.container.offset_store_control_forms();
    for (section_index, (entry, section)) in object_sections.iter().enumerate() {
        let entry_offset = entry.file_span().map_or(0, |(offset, _)| offset);
        let unclassified_control = section.as_offset_only().is_some()
            && control_forms
                .get(section_index)
                .is_some_and(Option::is_none);
        let retained = |id, offset, bytes: &[u8], is_control: bool| {
            let data = ctx.retained_copy(bytes, "retain NX indexed object-model record")?;
            let record = UnknownRecord::retained(id, offset, data, Vec::new());
            Ok::<_, CodecError>(
                if ctx.container_only() || (unclassified_control && is_control) {
                    record.with_untyped([ArenaClass::Model, ArenaClass::Design])
                } else {
                    record
                },
            )
        };
        match &section.store {
            crate::om::IndexedStore::Fixed { records } => {
                for (record_index, record) in records.iter().enumerate() {
                    let id: UnknownId = IdScope::native(
                        cadmpeg_ir::identity_component!("om-section-").then(section_index),
                    )
                    .id(&cadmpeg_ir::identity_component!("record"), record_index);
                    let offset = crate::om::checked_relocate(entry_offset, record.offset)
                        .ok_or_else(|| {
                            CodecError::malformed("NX OM entity record offset overflow")
                        })?;
                    annotations.note(&id, &annotation_stream, offset, Some("OM_ENTITY_RECORD"));
                    annotations.exactness(&id, Exactness::ByteExact);
                    let record = retained(id, offset, record.bytes, false)?;
                    push_native_unknown(ctx, unknowns, record)?;
                }
            }
            crate::om::IndexedStore::OffsetOnly {
                control, records, ..
            } => {
                for (record_index, record) in
                    std::iter::once(control).chain(records.iter()).enumerate()
                {
                    let id: UnknownId = IdScope::native(
                        cadmpeg_ir::identity_component!("om-section-").then(section_index),
                    )
                    .id(&cadmpeg_ir::identity_component!("block"), record_index);
                    let offset = crate::om::checked_relocate(entry_offset, record.offset)
                        .ok_or_else(|| CodecError::malformed("NX OM data block offset overflow"))?;
                    annotations.note(&id, &annotation_stream, offset, Some("OM_DATA_BLOCK"));
                    annotations.exactness(&id, Exactness::ByteExact);
                    let record = retained(id, offset, record.bytes, record_index == 0)?;
                    push_native_unknown(ctx, unknowns, record)?;
                }
            }
        }
    }
    Ok(())
}

pub(super) fn attach(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    (model, scan): (&crate::native::model::NativeModel, &Scan),
    annotations: &mut AnnotationBuilder,
    unknowns: &mut Vec<UnknownRecord>,
    losses: &mut Vec<LossNote>,
) -> Result<(History, Vec<GivenUpPart>), CodecError> {
    let snapshot = AttachSnapshot::capture(ir, annotations, unknowns, losses);
    match ctx
        .run_part(|| attach_records(ctx, token, ir, (model, scan), annotations, unknowns, losses))?
    {
        Ok(history) => {
            let mut given_up = Vec::new();
            for (entry, kind, refusal, label) in [
                (
                    ARRANGEMENTS_ENTRY,
                    "arrangements",
                    model.om.arrangements_refusal,
                    "arrangement",
                ),
                (
                    PART_ATTRIBUTES_ENTRY,
                    "part-attributes",
                    model.om.part_attributes_refusal,
                    "attributes",
                ),
                (
                    ASSET_CATALOG_ENTRY,
                    "asset-catalog",
                    model.om.material_texture_catalog_refusal,
                    "material texture catalog",
                ),
            ] {
                if let Some(why) = refusal {
                    let prefix = if entry == ARRANGEMENTS_ENTRY {
                        format!("The part states no {label}: {why}.")
                    } else {
                        format!("The part states no {label} ({entry}): {why}.")
                    };
                    for e in scan.container.entries.iter().filter(|e| e.name == entry) {
                        let Some((offset, bytes)) = e.payload_in(&scan.container.data) else {
                            losses.push(Cause::Unreadable.note(prefix.clone()));
                            continue;
                        };
                        let part = Part::at("nx", kind, offset, bytes, [ArenaClass::Design])
                            .named(e.name.clone())
                            .in_stream(cadmpeg_ir::stream_name!("nx:container"));
                        given_up.push(ctx.give_up_part(
                            crate::container::within_retained_ceiling(ctx, part, bytes.len()),
                            Cause::Unreadable,
                            CodecError::Malformed(prefix.clone()),
                        )?);
                    }
                }
            }
            Ok((history, given_up))
        }
        Err(error) => {
            let attached = snapshot.attached_records(token, ir, unknowns);
            snapshot.restore(ir, annotations, unknowns, losses);
            let bytes: &[u8] = &scan.container.data;
            let part = Part::at(
                "nx",
                "object-model",
                0,
                bytes,
                [ArenaClass::Model, ArenaClass::Design],
            )
            .in_stream(cadmpeg_ir::stream_name!("nx:container"));
            let part = ctx.give_up_part(
                crate::container::within_retained_ceiling(ctx, part, bytes.len()),
                Cause::Undecoded,
                CodecError::NotImplemented(format!(
                    "Native object-model attachment failed: {error}. Decoded geometry and \
                     topology are kept. None of the attachment's features, sketches, \
                     parameters, configurations, appearances, attributes, display \
                     tessellations, native records, or container passthrough records are \
                     kept."
                )),
            )?;
            let attachment = cadmpeg_ir::ids::Identity::from(part.id().clone());
            for record in attached {
                losses.push(dropped_with(
                    cadmpeg_ir::ids::Identity::new(record)?,
                    attachment.clone(),
                ));
            }
            Ok((History::default(), vec![part]))
        }
    }
}

fn retain_unreadable_asset(
    ctx: &DecodeContext<'_>,
    annotations: &mut AnnotationBuilder,
    unknowns: &mut Vec<UnknownRecord>,
    losses: &mut Vec<LossNote>,
    stream: &StreamHandle,
    (id, note, label): (UnknownId, &str, &'static str),
    (source_offset, bytes, message): (u64, &[u8], String),
) -> Result<(), CodecError> {
    annotations.note(&id, stream, source_offset, Some(note));
    annotations.exactness(&id, Exactness::ByteExact);
    ctx.retain_bytes(cadmpeg_core::decode::u64_from_index(bytes.len()), label)?;
    push_native_unknown(
        ctx,
        unknowns,
        UnknownRecord::retained(id, source_offset, bytes.to_vec(), Vec::new()),
    )?;
    losses.push(NxLossCode::ContainerNoncanonical.note(message));
    Ok(())
}

struct GeometryArenas {
    bodies: Vec<cadmpeg_ir::topology::Body>,
    regions: Vec<cadmpeg_ir::topology::Region>,
    shells: Vec<cadmpeg_ir::topology::Shell>,
    faces: Vec<cadmpeg_ir::topology::Face>,
    loops: Vec<cadmpeg_ir::topology::Loop>,
    coedges: Vec<cadmpeg_ir::topology::Coedge>,
    edges: Vec<cadmpeg_ir::topology::Edge>,
    vertices: Vec<cadmpeg_ir::topology::Vertex>,
    points: Vec<cadmpeg_ir::topology::Point>,
    surfaces: Vec<cadmpeg_ir::geometry::Surface>,
    curves: Vec<cadmpeg_ir::geometry::Curve>,
    pcurves: Vec<cadmpeg_ir::geometry::pcurve::Pcurve>,
    procedural_surfaces: Vec<cadmpeg_ir::geometry::ProceduralSurface>,
    procedural_curves: Vec<cadmpeg_ir::geometry::ProceduralCurve>,
}

impl GeometryArenas {
    fn take(geometry: &mut cadmpeg_ir::brep::Topology) -> Self {
        Self {
            bodies: std::mem::take(&mut geometry.bodies),
            regions: std::mem::take(&mut geometry.regions),
            shells: std::mem::take(&mut geometry.shells),
            faces: std::mem::take(&mut geometry.faces),
            loops: std::mem::take(&mut geometry.loops),
            coedges: std::mem::take(&mut geometry.coedges),
            edges: std::mem::take(&mut geometry.edges),
            vertices: std::mem::take(&mut geometry.vertices),
            points: std::mem::take(&mut geometry.points),
            surfaces: std::mem::take(&mut geometry.surfaces),
            curves: std::mem::take(&mut geometry.curves),
            pcurves: std::mem::take(&mut geometry.pcurves),
            procedural_surfaces: std::mem::take(&mut geometry.procedural_surfaces),
            procedural_curves: std::mem::take(&mut geometry.procedural_curves),
        }
    }

    fn put(self, geometry: &mut cadmpeg_ir::brep::Topology) {
        geometry.bodies = self.bodies;
        geometry.regions = self.regions;
        geometry.shells = self.shells;
        geometry.faces = self.faces;
        geometry.loops = self.loops;
        geometry.coedges = self.coedges;
        geometry.edges = self.edges;
        geometry.vertices = self.vertices;
        geometry.points = self.points;
        geometry.surfaces = self.surfaces;
        geometry.curves = self.curves;
        geometry.pcurves = self.pcurves;
        geometry.procedural_surfaces = self.procedural_surfaces;
        geometry.procedural_curves = self.procedural_curves;
    }
}

struct AttachSnapshot {
    document: CadIr,
    face_colors: Vec<Option<Color>>,
    annotations: AnnotationBuilder,
    unknowns: usize,
    losses: usize,
}

impl AttachSnapshot {
    fn capture(
        ir: &mut CadIr,
        annotations: &AnnotationBuilder,
        unknowns: &[UnknownRecord],
        losses: &[LossNote],
    ) -> Self {
        let geometry = GeometryArenas::take(&mut ir.geometry);
        let document = ir.clone();
        geometry.put(&mut ir.geometry);
        Self {
            document,
            face_colors: ir.geometry.faces.iter().map(|face| face.color).collect(),
            annotations: annotations.clone(),
            unknowns: unknowns.len(),
            losses: losses.len(),
        }
    }

    fn attached_records(
        &self,
        token: NativeToken,
        ir: &mut CadIr,
        unknowns: &[UnknownRecord],
    ) -> BTreeSet<String> {
        fn document_ids(ir: &CadIr) -> BTreeSet<String> {
            cadmpeg_ir::index::ModelIndex::new_model_only(ir)
                .identities(cadmpeg_ir::index::StandardIndex)
                .map(ToOwned::to_owned)
                .collect()
        }
        fn native_ids(token: NativeToken, ir: &CadIr) -> impl Iterator<Item = &str> {
            ir.native
                .own(token)
                .into_iter()
                .flat_map(|namespace| namespace.arenas().values().flatten())
                .map(cadmpeg_ir::native::NativeRecord::id)
        }
        let geometry = GeometryArenas::take(&mut ir.geometry);
        let written = document_ids(ir);
        geometry.put(&mut ir.geometry);
        let before = document_ids(&self.document);
        let (kept, added) = unknowns.split_at(self.unknowns.min(unknowns.len()));
        let held = native_ids(token, &self.document)
            .chain(kept.iter().map(|unknown| unknown.id().as_str()))
            .collect::<BTreeSet<_>>();
        let mut attached = native_ids(token, ir)
            .chain(added.iter().map(|unknown| unknown.id().as_str()))
            .filter(|id| !held.contains(id))
            .map(ToOwned::to_owned)
            .collect::<BTreeSet<_>>();
        attached.extend(written.into_iter().filter(|id| !before.contains(id)));
        attached
    }

    fn restore(
        self,
        ir: &mut CadIr,
        annotations: &mut AnnotationBuilder,
        unknowns: &mut Vec<UnknownRecord>,
        losses: &mut Vec<LossNote>,
    ) {
        let geometry = GeometryArenas::take(&mut ir.geometry);
        *ir = self.document;
        geometry.put(&mut ir.geometry);
        for (face, color) in ir.geometry.faces.iter_mut().zip(self.face_colors) {
            face.color = color;
        }
        *annotations = self.annotations;
        unknowns.truncate(self.unknowns);
        losses.truncate(self.losses);
    }
}

fn attach_records(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    (model, scan): (&crate::native::model::NativeModel, &Scan),
    annotations: &mut AnnotationBuilder,
    unknowns: &mut Vec<UnknownRecord>,
    losses: &mut Vec<LossNote>,
) -> Result<History, CodecError> {
    #[cfg(test)]
    super::attach_failure::check(super::attach_failure::Point::Entry)?;
    attach_container_payloads(
        ctx,
        ir,
        scan,
        annotations,
        unknowns,
        losses,
        TypedNative::Available,
    )?;
    assembly_occurrences::attach(ctx, ir, (model, scan), losses)?;
    for section in &model.om.object_record_identity_bounded_sections {
        losses.push(section.loss());
    }
    if model.om.data_block_control_unproved_class_references > 0 {
        losses.push(NxLossCode::OffsetStoreControlUntyped.note(format!(
            "{} offset-store control class reference(s) rest on a class list that is not proved complete.",
            model.om.data_block_control_unproved_class_references
        )));
    }
    if model.om.data_block_control_bounded_class_references > 0 {
        losses.push(NxLossCode::SourceScanBounded.note(format!(
            "{} offset-store control class reference(s) belong to a container entry that reached the indexed section scan bound; positional class names may be incomplete.",
            model.om.data_block_control_bounded_class_references
        )));
    }
    if model.features.feature_surface_conflicting_labels > 0 {
        losses.push(NxLossCode::FeatureConstructionIncomplete.note(format!(
            "{} surface operation label id(s) carried conflicting values; the first label was kept.",
            model.features.feature_surface_conflicting_labels
        )));
    }
    if model.display_jt.arithmetic_lane_work_bounded {
        losses.push(NxLossCode::DisplayJtArithmeticLaneBounded.note(format!(
            "An arithmetic-coded Display-JT lane needed more than {} decoder table lookups; \
             the lanes above that bound were left undecoded.",
            cadmpeg_jt::packets::MAX_ARITHMETIC_WORK
        )));
    }
    losses.extend(model.display_jt.unread_documents.losses());
    for broken in &model.parasolid.broken_group_chains {
        losses.push(NxLossCode::GroupMembershipUnresolved.note(format!(
            "Parasolid stream {} GROUP node {} has an ambiguous or broken membership chain.",
            broken.stream_ordinal, broken.group_node_id
        )));
    }
    if !model.om.part_attributes_assumptions.is_empty() {
        losses.push(NxLossCode::PartAttributesSchemaAssumed.note(format!(
            "{}: {}.",
            PART_ATTRIBUTES_ENTRY,
            model.om.part_attributes_assumptions.join("; ")
        )));
    }
    for message in &model.om.part_attributes_skipped {
        losses.push(Cause::Unreadable.note(message.clone()));
    }
    losses.extend(model.om.unresolved_losses.iter().cloned());
    let has_object_sections = !scan.container.indexed_om_sections().is_empty();
    let has_material_textures = scan
        .container
        .entries
        .iter()
        .any(crate::native::om::material_texture::is_material_texture_entry);
    let annotation_stream = StreamHandle::new(cadmpeg_ir::stream_name!("nx:container"));
    if model.is_empty() && !has_object_sections && !has_material_textures {
        return Ok(History::default());
    }
    attach_rm_appearances(
        ir,
        &model.om.rm_display_color_assignments,
        &model.om.part_color_definitions,
        annotations,
        losses,
    )?;
    let display_jt_tessellations = display_jt_tessellations(
        ctx,
        &DisplayJtTessellationInputs {
            meshes: &model.display_jt.polygon_meshes,
            coordinates: &model.display_jt.vertex_coordinates,
            normals: &model.display_jt.vertex_normals,
            colors: &model.display_jt.vertex_colors,
            texture_coordinates: &model.display_jt.vertex_texture_coordinates,
            vertex_flags: &model.display_jt.vertex_flags,
            vertex_headers: &model.display_jt.vertex_records_headers,
            coordinate_headers: &model.display_jt.coordinate_array_headers,
            shape_elements: model.display_jt.graph.shape_lod_elements(),
            bindings: &model.display_jt.shape_lod_bindings,
            shape_nodes: &model.display_jt.tri_strip_shape_nodes,
            base_nodes: &model.display_jt.base_node_data,
            group_nodes: &model.display_jt.group_node_data,
            instance_nodes: &model.display_jt.instance_nodes,
            transforms: &model.display_jt.geometric_transform_attributes,
            materials: &model.display_jt.material_attributes,
            compressed_elements: model.display_jt.graph.compressed_elements(),
        },
        losses,
    )?;
    for (tessellation, source_offset, material) in display_jt_tessellations {
        annotations.note(
            &tessellation.id,
            &annotation_stream,
            source_offset,
            Some("DISPLAY_JT_TESSELLATION"),
        );
        annotations.exactness(&tessellation.id, Exactness::Derived);
        if let Some(material) = material {
            attach_display_jt_color(
                ir,
                annotations,
                &annotation_stream,
                (&tessellation.id, source_offset),
                material,
            )?;
        }
        ir.model.tessellations.push(tessellation);
    }
    NATIVE_CATALOGUE.note_phase(NotePhase::GroupA, model, annotations)?;
    attach_material_texture_assets(
        ctx,
        ir,
        &model.om.material_texture_assets,
        scan,
        annotations,
        unknowns,
        losses,
    )?;
    attach_part_attributes(
        ir,
        model.om.part_attributes.iter().map(|attribute| {
            (
                attribute.id.as_str(),
                attribute.title.as_str(),
                attribute.value.as_str(),
                attribute.source_offset,
            )
        }),
        annotations,
        &annotation_stream,
    )?;
    NATIVE_CATALOGUE.note_phase(NotePhase::GroupB, model, annotations)?;
    attach_indexed_om_unknowns(ctx, scan, annotations, unknowns)?;
    let attribute_uses = first_configuration_attribute_uses(
        model
            .om
            .configuration_attribute_uses
            .iter()
            .map(|relation| (relation.configuration.as_str(), relation.id.as_str())),
    );
    let mut history = History {
        redundant_marks: model.main_lines.redundant_marks(),
        ..History::default()
    };
    attach_configurations(
        &mut history.arrangements,
        model.om.configurations.iter().map(|configuration| {
            (
                configuration.id.as_str(),
                configuration.name.as_str(),
                configuration.source_offset,
                attribute_uses.get(configuration.id.as_str()).copied(),
            )
        }),
        annotations,
        &annotation_stream,
    )?;
    expressions::note_expression_parameters(&model.om.expressions, annotations);
    attach_feature_operations(ctx, ir, &mut history, model, scan, annotations, losses)?;
    let namespace = ir.native.own_mut(token);
    NATIVE_CATALOGUE
        .emit_all(ctx, model, namespace)
        .map_err(CodecError::from)?;
    #[cfg(test)]
    super::attach_failure::check(super::attach_failure::Point::Exit)?;
    Ok(history)
}

fn attach_part_attributes<'a>(
    ir: &mut CadIr,
    attributes: impl IntoIterator<Item = (&'a str, &'a str, &'a str, u64)>,
    annotations: &mut AnnotationBuilder,
    annotation_stream: &StreamHandle,
) -> Result<(), CodecError> {
    for (attribute_id, attribute_title, attribute_value, source_offset) in attributes {
        let key = cadmpeg_ir::ids::Identity::new(attribute_id).map_err(CodecError::malformed)?;
        annotations.note(&key, annotation_stream, source_offset, Some("Attribute"));
        annotations.exactness(key, Exactness::ByteExact);
        let id: AttributeId = extended_id(attribute_id, &cadmpeg_ir::identity_key!("neutral"))
            .ok_or_else(|| {
                CodecError::malformed(format_args!("NX part attribute id is not an identity"))
            })?;
        annotations.note(&id, annotation_stream, source_offset, Some("Attribute"));
        annotations
            .derived(&id, "target")
            .map_err(cadmpeg_core::CodecError::from)?;
        annotations
            .derived(&id, "name")
            .map_err(cadmpeg_core::CodecError::from)?;
        annotations
            .derived(&id, "values")
            .map_err(cadmpeg_core::CodecError::from)?;

        ir.model.attributes.push(SourceAttribute {
            values: vec![Some(AttributeValue::String(attribute_value.to_string()))],
            ..SourceAttribute::new(
                id,
                AttributeTarget::Document.into(),
                attribute_title.to_string(),
            )
        });
    }
    Ok(())
}

fn first_configuration_attribute_uses<'a>(
    relations: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> BTreeMap<&'a str, &'a str> {
    let mut first = BTreeMap::new();
    for (configuration, relation) in relations {
        first.entry(configuration).or_insert(relation);
    }
    first
}

fn attach_configurations<'a>(
    arrangements: &mut Vec<ArrangementRecord>,
    configurations: impl IntoIterator<Item = (&'a str, &'a str, u64, Option<&'a str>)>,
    annotations: &mut AnnotationBuilder,
    annotation_stream: &StreamHandle,
) -> Result<(), CodecError> {
    for (ordinal, (configuration_id, configuration_name, source_offset, active_attribute_use)) in
        configurations.into_iter().enumerate()
    {
        let id: ArrangementId = IdScope::native(cadmpeg_ir::identity_component!("arrangements"))
            .id(&cadmpeg_ir::identity_component!("arrangement"), ordinal);
        annotations.note(&id, annotation_stream, source_offset, Some("Arrangement"));
        let native =
            cadmpeg_ir::ids::Identity::new(configuration_id).map_err(CodecError::malformed)?;
        annotations.derived(&native, "source_index")?;
        if active_attribute_use.is_some() {
            annotations.derived(&native, "active_attribute_use")?;
        }

        let arrangement = ArrangementRecord {
            id,
            name: configuration_name.to_owned(),
            native_ref: configuration_id.to_owned(),
            active_use: active_attribute_use.map(str::to_owned),
        };
        arrangements.push(arrangement);
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RmSourceColorBinding {
    source_id: String,
    color_definition: String,
    source_offset: u64,
}

pub(super) fn attach_rm_appearances(
    ir: &mut CadIr,
    assignments: &[RmDisplayColorAssignment],
    color_definitions: &[crate::native::om::PartColorDefinition],
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let (source_bindings, conflicts) = resolve_rm_source_color_bindings_with_conflicts(assignments);
    let absent_targets = assignments
        .iter()
        .filter(|assignment| assignment.target_object_id.is_none())
        .count();
    if conflicts != 0 {
        losses.push(NxLossCode::DisplayColorUnresolved.note(format!(
            "{conflicts} RMFastLoad source object(s) have conflicting display-color assignments and were withheld."
        )));
    }
    if absent_targets != 0 {
        losses.push(NxLossCode::DisplayColorUnresolved.note(format!(
            "{absent_targets} RMFastLoad display-color assignment(s) name no object identity and were withheld."
        )));
    }
    if source_bindings.is_empty() {
        return Ok(());
    }
    let annotation_stream = StreamHandle::new(cadmpeg_ir::stream_name!("nx:container"));
    let mut appearances = BTreeMap::<String, AppearanceId>::new();
    let definitions = index_last_by_id(color_definitions, |d| d.id.as_str());
    let mut missing_definitions = 0_usize;
    for binding in source_bindings {
        let Some(&definition) = definitions.get(binding.color_definition.as_str()) else {
            missing_definitions = missing_definitions.checked_add(1_usize).ok_or_else(|| {
                CodecError::malformed("NX missing display-color definition count overflow")
            })?;
            continue;
        };
        let appearance_id = ensure_rm_color_appearance(
            ir,
            annotations,
            &mut appearances,
            definition,
            &annotation_stream,
        )?;
        let binding_id: AppearanceBindingId =
            IdScope::native(cadmpeg_ir::identity_component!("appearance-binding")).id(
                &cadmpeg_ir::identity_component!("rmfastload-color"),
                native_entity_key(&binding.source_id).ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "NX RMFASTLOAD_COLOR_ASSIGNMENT source id is not identity key text"
                    ))
                })?,
            );
        annotations.note(
            &binding_id,
            &annotation_stream,
            binding.source_offset,
            Some("RMFASTLOAD_COLOR_ASSIGNMENT"),
        );
        annotations
            .derived(&binding_id, "target")
            .map_err(cadmpeg_core::CodecError::from)?;
        annotations
            .derived(&binding_id, "appearance")
            .map_err(cadmpeg_core::CodecError::from)?;
        ir.model.appearance_bindings.push(AppearanceBinding {
            source_entity_id: Some(binding.source_id),
            ..AppearanceBinding::new(binding_id, AppearanceTarget::Unresolved, appearance_id)
        });
    }
    if missing_definitions != 0 {
        losses.push(NxLossCode::DisplayColorUnresolved.note(format!(
            "{missing_definitions} RMFastLoad display-color assignment(s) reference no color definition and were withheld."
        )));
    }
    Ok(())
}

fn attach_display_jt_color(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    annotation_stream: &cadmpeg_ir::annotations::StreamHandle,
    (tessellation, source_offset): (&cadmpeg_ir::ids::TessellationId, u64),
    (color, properties): (
        Option<Color>,
        BTreeMap<cadmpeg_core::text::NonBlankString, cadmpeg_ir::scalar::FiniteReal>,
    ),
) -> Result<(), CodecError> {
    let key = tessellation
        .as_str()
        .split_once('#')
        .map(|(_, key)| key)
        .ok_or_else(|| CodecError::malformed("NX Display-JT tessellation id has no key"))?;
    let id = AppearanceId::mint(format!("nx:display-jt:appearance#{key}"))
        .map_err(|error| CodecError::malformed(format_args!("display-jt appearance: {error}")))?;
    let binding_id = AppearanceBindingId::mint(format!("nx:display-jt:appearance_binding#{key}"))
        .map_err(|error| {
        CodecError::malformed(format_args!("display-jt appearance binding: {error}"))
    })?;
    for (record, fields) in [
        (
            cadmpeg_ir::annotations::AnnotationKey::from(&id),
            &["base_color"][..],
        ),
        (
            cadmpeg_ir::annotations::AnnotationKey::from(&binding_id),
            &["target", "appearance"][..],
        ),
    ] {
        annotations.note(
            &record,
            annotation_stream,
            source_offset,
            Some("DISPLAY_JT_MATERIAL"),
        );
        for field in fields {
            annotations
                .derived(&record, field)
                .map_err(cadmpeg_core::CodecError::from)?;
        }
    }
    ir.model.appearances.push(Appearance {
        base_color: color,
        properties,
        ..Appearance::new(id.clone())
    });
    ir.model.appearance_bindings.push(AppearanceBinding::new(
        binding_id,
        AppearanceTarget::Tessellation(tessellation.clone()),
        id,
    ));
    Ok(())
}

fn ensure_rm_color_appearance(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    appearances: &mut BTreeMap<String, AppearanceId>,
    definition: &crate::native::om::PartColorDefinition,
    annotation_stream: &cadmpeg_ir::annotations::StreamHandle,
) -> Result<AppearanceId, CodecError> {
    let color = Color::new(
        f64::from(definition.components[0].0.value()),
        f64::from(definition.components[1].0.value()),
        f64::from(definition.components[2].0.value()),
        1.0,
    )
    .ok_or_else(|| CodecError::Malformed("RM color components must be in [0, 1]".into()))?;

    if let Some(id) = appearances.get(&definition.id) {
        return Ok(id.clone());
    }
    let id: AppearanceId = IdScope::native(cadmpeg_ir::identity_component!("appearance")).id(
        &cadmpeg_ir::identity_component!("rmfastload-color"),
        native_entity_key(&definition.id).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "NX RMFASTLOAD_COLOR_APPEARANCE definition id is not identity key text"
            ))
        })?,
    );
    annotations.note(
        &id,
        annotation_stream,
        definition.source_offset,
        Some("RMFASTLOAD_COLOR_APPEARANCE"),
    );
    annotations
        .derived(&id, "name")
        .map_err(cadmpeg_core::CodecError::from)?;
    annotations
        .derived(&id, "schema")
        .map_err(cadmpeg_core::CodecError::from)?;
    annotations
        .derived(&id, "base_color")
        .map_err(cadmpeg_core::CodecError::from)?;
    ir.model.appearances.push(Appearance {
        name: Some(definition.name.clone()),
        ..Appearance::of_color(id.clone(), "UGS::COLOR_table", color)
    });

    let lookup_id = id.clone();
    appearances.insert(definition.id.clone(), lookup_id);
    Ok(id)
}

enum RmColorChoice<'a> {
    Unique {
        definition: &'a str,
        source_offset: u64,
    },
    Conflicting,
}

impl<'a> RmColorChoice<'a> {
    fn new(assignment: &'a RmDisplayColorAssignment) -> Self {
        Self::Unique {
            definition: &assignment.color_definition,
            source_offset: assignment.frame.offset(),
        }
    }

    fn observe(&mut self, assignment: &'a RmDisplayColorAssignment) {
        if let Self::Unique {
            definition,
            source_offset,
        } = self
        {
            if *definition == assignment.color_definition {
                *source_offset = (*source_offset).min(assignment.frame.offset());
            } else {
                *self = Self::Conflicting;
            }
        }
    }
}

#[cfg(test)]
fn resolve_rm_source_color_bindings(
    assignments: &[RmDisplayColorAssignment],
) -> Vec<RmSourceColorBinding> {
    resolve_rm_source_color_bindings_with_conflicts(assignments).0
}

fn resolve_rm_source_color_bindings_with_conflicts(
    assignments: &[RmDisplayColorAssignment],
) -> (Vec<RmSourceColorBinding>, usize) {
    let mut choices = BTreeMap::<&str, RmColorChoice<'_>>::new();
    for assignment in assignments {
        let Some(source_id) = assignment.target_object_id.as_deref() else {
            continue;
        };
        choices
            .entry(source_id)
            .and_modify(|choice| choice.observe(assignment))
            .or_insert_with(|| RmColorChoice::new(assignment));
    }
    let mut bindings = Vec::new();
    let mut conflicts = 0_usize;
    for (source_id, choice) in choices {
        let RmColorChoice::Unique {
            definition,
            source_offset,
        } = choice
        else {
            if let Some(next) = conflicts.checked_add(1_usize) {
                conflicts = next;
            }
            continue;
        };
        bindings.push(RmSourceColorBinding {
            source_id: source_id.to_owned(),
            color_definition: definition.to_owned(),
            source_offset,
        });
    }
    (bindings, conflicts)
}

#[derive(Clone, Copy)]
enum JpegFamily {
    Preview,
    ModelView,
}

impl JpegFamily {
    fn content(self) -> EntryContent {
        match self {
            Self::Preview => EntryContent::PreviewImage,
            Self::ModelView => EntryContent::ModelViewImage,
        }
    }

    fn id(self, ordinal: usize) -> UnknownId {
        match self {
            Self::Preview => {
                IdScope::container().id(&cadmpeg_ir::identity_component!("jpeg-preview"), ordinal)
            }
            Self::ModelView => IdScope::container()
                .id(&cadmpeg_ir::identity_component!("jpeg-model-view"), ordinal),
        }
    }

    fn notes(self) -> (&'static str, &'static str) {
        match self {
            Self::Preview => ("JPEG_PREVIEW_INVALID", "JPEG_PREVIEW_ASSET"),
            Self::ModelView => ("JPEG_MODEL_VIEW_INVALID", "JPEG_MODEL_VIEW_ASSET"),
        }
    }

    fn retain_labels(self) -> (&'static str, &'static str) {
        match self {
            Self::Preview => (
                "retain NX invalid JPEG preview",
                "retain NX JPEG preview asset",
            ),
            Self::ModelView => (
                "retain NX invalid JPEG model view",
                "retain NX JPEG model-view asset",
            ),
        }
    }

    fn asset_name(
        self,
        ordinal: usize,
        path: &str,
        taken: &mut BTreeSet<String>,
    ) -> Result<String, CodecError> {
        let name = match self {
            Self::Preview if ordinal == 0 => "preview.jpg".to_string(),
            Self::Preview => format!("preview-{ordinal}.jpg"),
            Self::ModelView => {
                let view = crate::container::model_view_name(path).ok_or_else(|| {
                    CodecError::malformed(format_args!("NX model-view stream {path} names no view"))
                })?;
                let name = format!("model-view-{view}.jpg");
                if taken.contains(&name) {
                    format!("model-view-{view}-{ordinal}.jpg")
                } else {
                    name
                }
            }
        };
        taken.insert(name.clone());
        Ok(name)
    }
}

fn attach_jpeg_preview_assets(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    scan: &Scan,
    annotations: &mut AnnotationBuilder,
    unknowns: &mut Vec<UnknownRecord>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if ctx.container_only() {
        return Ok(());
    }
    for family in [JpegFamily::Preview, JpegFamily::ModelView] {
        attach_jpeg_family(ctx, ir, scan, annotations, unknowns, losses, family)?;
    }
    Ok(())
}

fn attach_jpeg_family(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    scan: &Scan,
    annotations: &mut AnnotationBuilder,
    unknowns: &mut Vec<UnknownRecord>,
    losses: &mut Vec<LossNote>,
    family: JpegFamily,
) -> Result<(), CodecError> {
    let stream = StreamHandle::new(cadmpeg_ir::stream_name!("nx:container"));
    let (invalid_note, asset_note) = family.notes();
    let (invalid_label, asset_label) = family.retain_labels();
    let mut taken = BTreeSet::new();
    for (ordinal, entry) in scan
        .container
        .entries
        .iter()
        .filter(|entry| entry.content() == family.content())
        .enumerate()
    {
        let Some((source_offset, bytes)) = entry.payload_in(&scan.container.data) else {
            losses.push(NxLossCode::ContainerNoncanonical.note(format!(
                "JPEG preview/model-view image '{}' has no readable payload.",
                entry.name
            )));
            continue;
        };
        let preview = family.id(ordinal);
        if cadmpeg_core::image::JpegFrame::read(bytes).is_none() {
            retain_unreadable_asset(
                ctx, annotations, unknowns, losses, &stream,
                (preview, invalid_note, invalid_label),
                (source_offset, bytes, format!("JPEG preview/model-view image '{}' could not be decoded and was retained as an unknown record.", entry.name)),
            )?;
            continue;
        }
        let id: AssetId = extended_id(preview.as_str(), &cadmpeg_ir::identity_key!("asset"))
            .ok_or_else(|| {
                CodecError::malformed(format_args!("NX JPEG image id is not an identity"))
            })?;
        annotations.note(&id, &stream, source_offset, Some(asset_note));
        annotations.exactness(&id, Exactness::ByteExact);
        annotations
            .derived(&id, "id")
            .map_err(cadmpeg_core::CodecError::from)?;
        annotations
            .derived(&id, "name")
            .map_err(cadmpeg_core::CodecError::from)?;
        annotations
            .derived(&id, "media_type")
            .map_err(cadmpeg_core::CodecError::from)?;

        let name = family.asset_name(ordinal, &entry.name, &mut taken)?;
        ir.model.assets.push(
            Asset::embed(ctx, asset_label, id, Some(&name), Some("image/jpeg"), bytes)?
                .ok_or_else(|| CodecError::malformed("asset data must not be empty"))?,
        );
    }
    Ok(())
}

fn attach_material_texture_assets(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    textures: &[crate::native::om::material_texture::MaterialTextureAsset],
    scan: &Scan,
    annotations: &mut AnnotationBuilder,
    unknowns: &mut Vec<UnknownRecord>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let stream = StreamHandle::new(cadmpeg_ir::stream_name!("nx:container"));
    for (ordinal, entry) in scan
        .container
        .entries
        .iter()
        .filter(|entry| crate::native::om::material_texture::is_material_texture_entry(entry))
        .enumerate()
    {
        let Some((source_offset, bytes)) = entry.payload_in(&scan.container.data) else {
            losses.push(NxLossCode::ContainerNoncanonical.note(format!(
                "TIFF material texture '{}' has no readable payload.",
                entry.name
            )));
            continue;
        };
        if crate::native::om::material_texture::parse_material_texture_header(&entry.name, bytes)
            .is_some()
        {
            continue;
        }
        retain_unreadable_asset(
            ctx, annotations, unknowns, losses, &stream,
            (
                IdScope::container().id(
                    &cadmpeg_ir::identity_component!("unreadable-material-texture"),
                    ordinal,
                ),
                "INVALID_MATERIAL_TEXTURE_ASSET",
                "retain unreadable NX TIFF material texture",
            ),
            (source_offset, bytes, format!("TIFF material texture '{}' could not be decoded and was retained as an unknown record.", entry.name)),
        )?;
    }
    let mut sources = Vec::new();
    for (index, texture) in textures.iter().enumerate() {
        let Some(bytes) = usize::try_from(texture.source_offset)
            .ok()
            .zip(usize::try_from(texture.byte_len()).ok())
            .and_then(|(start, len)| start.checked_add(len).map(|end| (start, end)))
            .and_then(|(start, end)| scan.container.data.get(start..end))
        else {
            losses.push(NxLossCode::ContainerNoncanonical.note(format!(
                "TIFF material texture '{}' has an unreadable offset or length.",
                texture.source_entry()
            )));
            continue;
        };
        let digest = cadmpeg_ir::hash::digest::Sha256Digest::digest(bytes);
        if digest != texture.sha256 {
            retain_unreadable_asset(
                ctx,
                annotations,
                unknowns,
                losses,
                &stream,
                (
                    IdScope::container().id(
                        &cadmpeg_ir::identity_component!("mismatched-material-texture"),
                        index,
                    ),
                    "INVALID_MATERIAL_TEXTURE_ASSET",
                    "retain unreadable NX TIFF material texture",
                ),
                (
                    texture.source_offset,
                    bytes,
                    format!(
                        "TIFF material texture '{}' digest mismatch; raw bytes were retained as an unknown record.",
                        texture.source_entry()
                    ),
                ),
            )?;
            continue;
        }
        sources.push((texture, bytes));
    }

    let mut assets = Vec::new();
    for (texture, bytes) in sources {
        let id = extended_id::<AssetId>(texture.id.as_str(), &cadmpeg_ir::identity_key!("asset"))
            .ok_or_else(|| {
            CodecError::malformed(format_args!("NX material texture id is not an identity"))
        })?;
        let mut asset = Asset::embed(
            ctx,
            "retain NX TIFF material asset",
            id,
            Some(texture.name()),
            Some("image/tiff"),
            bytes,
        )?
        .ok_or_else(|| CodecError::malformed("asset data must not be empty"))?;
        asset.native_ref = native_record_id(texture.id.clone());
        annotations.note(
            &asset.id,
            &stream,
            texture.source_offset,
            Some("MATERIAL_TEXTURE_ASSET"),
        );
        annotations.exactness(&asset.id, Exactness::ByteExact);
        annotations
            .derived(&asset.id, "id")
            .map_err(cadmpeg_core::CodecError::from)?;
        annotations
            .derived(&asset.id, "media_type")
            .map_err(cadmpeg_core::CodecError::from)?;
        annotations
            .derived(&asset.id, "native_ref")
            .map_err(cadmpeg_core::CodecError::from)?;
        assets.push(asset);
    }

    ir.model.assets.extend(assets);
    Ok(())
}

fn recognition_floor_loss(document: &Tolerances, recognisers_run: bool) -> Option<LossNote> {
    let recognition = recognition_tolerances(document);
    (recognisers_run && recognition != *document).then(|| {
        NxLossCode::FeatureRecognitionToleranceFloor.note(format!(
            "feature recognition raises the document tolerances {} mm and {} rad to {} mm and {} rad for the evaluated geometry it compares",
            document.linear.get(),
            document.angular.get(),
            recognition.linear.get(),
            recognition.angular.get(),
        ))
    })
}

/// The operations that a history has so far.
#[derive(Clone, Copy)]
struct Earlier<'a> {
    operations: &'a [Operation],
    /// The place of each operation by its feature.
    places: &'a BTreeMap<FeatureId, usize>,
}

impl<'a> Earlier<'a> {
    fn operation(self, feature: &FeatureId) -> Option<&'a Operation> {
        self.operations.get(*self.places.get(feature)?)
    }
}

/// The edges that an operation picks, where an earlier feature of the history
/// made each face that they name.
fn picked_edges(
    edges: Vec<crate::native::features::FeatureEdgePick>,
    features: &BTreeMap<&str, FeatureId>,
    earlier: Earlier<'_>,
) -> Option<Vec<PickedEdge>> {
    let face = |(operation, label): (String, u32)| {
        picked_face(features.get(operation.as_str())?, label, earlier)
    };
    edges
        .into_iter()
        .map(|edge| {
            let [first, second] = edge.faces;
            Some(PickedEdge {
                faces: [face(first)?, face(second)?],
                number: edge.number,
            })
        })
        .collect()
}

/// The face `label` of `feature`, where that is a feature of `earlier`.
fn picked_face(feature: &FeatureId, label: u32, earlier: Earlier<'_>) -> Option<PickedFace> {
    let maker = earlier.operation(feature)?;
    Some(PickedFace {
        feature: feature.clone(),
        label,
        curve: match &maker.definition {
            Definition::Extrude(extrude) => extrude.sides.get(&label).cloned(),
            _ => None,
        },
    })
}

fn attach_feature_operations(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    history: &mut History,
    model: &crate::native::model::NativeModel,
    scan: &Scan,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let length_unit =
        assembly_occurrences::part_length_unit(model.om.expressions.iter().map(|exp| &exp.unit));
    let length_scale = match length_unit {
        assembly_occurrences::PartLengthUnit::Inch => {
            cadmpeg_ir::design::units::UnitSymbol::In.canonical().0
        }
        _ => 1.0,
    };
    let model_projection =
        model_projection::ModelProjection::build(&scan.container, &ir.tolerances, length_scale);
    saved_views::attach(
        ctx,
        ir,
        &model_projection.views,
        length_unit,
        length_scale,
        annotations,
        losses,
    )?;
    let operation_states = crate::native::features::feature_operation_states(&scan.container)?;
    let mut edge_picks = crate::native::features::feature_operation_edge_picks(&scan.container)?;
    let feature_bodies = crate::native::features::feature_operation_bodies(&scan.container)?;
    let mut body_results = body_results::BodyResults::default();
    let sketch_frames = crate::native::features::feature_sketch_frames(&scan.container)?;
    let features = &model.features;
    let mut sketch_ids_by_offset = BTreeMap::<u64, SketchId>::new();
    for label in &features.feature_operation_labels {
        if label.value == "SKETCH" {
            if let Ok(id) = sketch_id(label) {
                sketch_ids_by_offset.insert(label.source_offset, id);
            }
        }
    }
    let mut symbolic_threads =
        symbolic_thread::threads(ctx, ir, &features.feature_symbolic_threads)?;
    let parasolid_group_members = cadmpeg_core::decode::unique_index(
        model
            .parasolid
            .group_members
            .iter()
            .map(|member| (member.id.as_str(), member)),
    );
    let data_blocks = model.om.data_blocks.as_slice();
    let expressions_by_id = index_last_by_id(&model.om.expressions, |e| e.id.as_str());
    let body_bindings = model.segments.body_bindings.as_slice();
    let labels = features.feature_operation_labels.as_slice();
    let booleans = features.feature_boolean_operations.as_slice();
    let body_references = features.feature_body_references.as_slice();
    let body_segment_uses = features.feature_body_segment_uses.as_slice();
    let body_data_block_uses = features.feature_body_data_block_uses.as_slice();
    let body_reference_occurrences = features.feature_body_reference_occurrences.as_slice();
    let input_blocks = features.feature_input_blocks.as_slice();
    let sketch_point_uses = features.feature_sketch_point_uses.as_slice();
    let sketch_point_groups = features.feature_sketch_point_groups.as_slice();
    let extrude_construction_profiles = features.feature_extrude_construction_profiles.as_slice();
    let operation_body_operands = features.feature_operation_body_operands.as_slice();
    let sketch_coordinate_pairs = features.feature_sketch_payload_coordinate_pairs.as_slice();
    let sketch_payload_scalars = features.feature_sketch_payload_scalars.as_slice();
    let sketch_fixed_points = features.feature_sketch_fixed_points.as_slice();
    let sketch_points = features.feature_sketch_points.as_slice();
    let block_constructions = features.feature_block_constructions.as_slice();
    let block_construction_payloads = features.feature_block_construction_payloads.as_slice();
    let block_dimensions = features.feature_block_dimensions.as_slice();
    let block_payload_points = features.feature_block_payload_points.as_slice();
    let block_payload_point_groups = features.feature_block_payload_point_groups.as_slice();
    let extrude_32_constructions = features.feature_extrude_32_constructions.as_slice();
    let operation_body_scalar_triples = features.feature_operation_body_scalar_triples.as_slice();
    let parameter_uses = features.feature_parameter_uses.as_slice();
    let operation_records = features.feature_operation_records.as_slice();
    let operation_body_writes = features.feature_operation_body_writes.as_slice();
    let operation_body_identity_segment_uses = features
        .feature_operation_body_identity_segment_uses
        .as_slice();
    let operation_body_partition_uses = features.feature_operation_body_partition_uses.as_slice();
    let body_write_group_partition_uses =
        features.feature_body_write_group_partition_uses.as_slice();
    let operation_terminal_frames = features.feature_operation_terminal_frames.as_slice();
    let payload_strings = features.feature_payload_strings.as_slice();
    let simple_hole_templates = features.feature_simple_hole_templates.as_slice();
    let simple_hole_construction_groups =
        features.feature_simple_hole_construction_groups.as_slice();
    let hole_package_construction_group_uses = features
        .feature_hole_package_construction_group_uses
        .as_slice();
    let admitted_body_references = native_primary_body_references(
        body_references,
        body_data_block_uses,
        body_segment_uses,
        input_blocks,
        data_blocks,
    );
    let stream = StreamHandle::new(cadmpeg_ir::stream_name!("nx:container"));
    let related_operations = related_operations(features);
    let booleans = index_last_by_id(booleans, |operation| operation.operation_label.as_str());
    let body_references_by_id =
        index_last_by_id(body_references, |reference| reference.id.as_str());
    let offset_store_bodies_by_operation =
        group_pairs(body_data_block_uses.iter().filter_map(|body_use| {
            let reference = body_references_by_id.get(body_use.feature_body_reference.as_str())?;
            Some((
                reference.operation_label.as_str(),
                (reference.body.value(), body_use.data_block.clone()),
            ))
        }));
    let body_references = admitted_body_references;
    let body_reference_occurrences_by_operation = group_pairs(
        body_reference_occurrences
            .iter()
            .map(|reference| (reference.operation_label.as_str(), reference)),
    );
    let mut body_writer_history = BodyWriterHistory::default();
    let body_alias_roots = crate::native::segments::body_alias_roots(body_bindings);
    let canonical_body =
        |identity: u32| body_alias_roots.get(&identity).copied().unwrap_or(identity);
    let chronological_labels =
        crate::native::features::feature_operation_chronological_labels(labels);
    let operation_positions = chronological_labels
        .iter()
        .enumerate()
        .map(|(position, label)| (label.id.as_str(), position))
        .collect::<BTreeMap<_, _>>();
    let sketch_point_uses_by_operation = group_pairs(
        sketch_point_uses
            .iter()
            .map(|point_use| (point_use.operation_label.as_str(), point_use)),
    );
    let extrude_construction_profiles_by_operation =
        index_last_by_id(extrude_construction_profiles, |profile| {
            profile.operation_label.as_str()
        });
    let operation_body_operands_by_operation = group_pairs(
        operation_body_operands
            .iter()
            .map(|operand| (operand.operation_label.as_str(), operand)),
    );
    let sketch_coordinate_pairs_by_operation = group_pairs(
        sketch_coordinate_pairs
            .iter()
            .map(|pair| (pair.operation_label.as_str(), pair)),
    );
    let sketch_fixed_points_by_operation = group_pairs(
        sketch_fixed_points
            .iter()
            .map(|point| (point.operation_label.as_str(), point)),
    );
    let block_constructions_by_operation = index_last_by_id(block_constructions, |construction| {
        construction.operation_label.as_str()
    });
    let block_construction_payloads_by_operation = group_pairs(
        block_construction_payloads
            .iter()
            .map(|payload| (payload.operation_label.as_str(), payload)),
    );
    let block_dimensions_by_operation = index_last_by_id(block_dimensions, |dimensions| {
        dimensions.operation_label.as_str()
    });
    let mut block_payload_points_by_operation =
        BTreeMap::<&str, Vec<&crate::native::features::FeatureBlockPayloadPoint>>::new();
    for point in block_payload_points {
        block_payload_points_by_operation
            .entry(point.operation_label.as_str())
            .or_default()
            .push(point);
    }
    let mut block_payload_point_groups_by_operation =
        BTreeMap::<&str, Vec<&crate::native::features::FeatureBlockPayloadPointGroup>>::new();
    for group in block_payload_point_groups {
        block_payload_point_groups_by_operation
            .entry(group.operation_label.as_str())
            .or_default()
            .push(group);
    }
    let extrude_32_constructions_by_operation =
        index_last_by_id(extrude_32_constructions, |construction| {
            construction.operation_label.as_str()
        });
    let mut operation_body_scalar_triples_by_operation = group_pairs(
        operation_body_scalar_triples
            .iter()
            .map(|triple| (triple.operation_label.as_str(), triple)),
    );
    for triples in operation_body_scalar_triples_by_operation.values_mut() {
        triples.sort_by(|left, right| {
            left.body_reference_ordinal
                .cmp(&right.body_reference_ordinal)
        });
    }
    let SegmentBindingBodyIndexes {
        by_object: bodies_by_object_index,
        by_binding: bodies_by_segment_binding,
    } = segment_binding_body_indexes(ir, body_bindings)?;
    let mut body_outputs_by_write = BTreeMap::new();
    merge_operation_body_outputs(
        &mut body_outputs_by_write,
        operation_body_identity_outputs(
            operation_body_identity_segment_uses,
            &bodies_by_segment_binding,
        ),
    );
    let mut body_id_labels = BTreeMap::new();
    for label in labels {
        cadmpeg_core::decode::insert_unique(&mut body_id_labels, label.id.as_str(), label);
    }
    let mut body_id_candidates = BTreeMap::new();

    let unique_records = cadmpeg_core::decode::unique_keys(
        operation_records.iter().map(|record| record.id.as_str()),
    );
    let mut writes = HashMap::new();
    for write in operation_body_writes {
        writes
            .entry(write.operation_record.as_str())
            .or_insert_with(Vec::new)
            .push(write);
    }
    let body_ids = super::parasolid::body_id::BodyIdIndex::new(
        &model.parasolid.attribute_definitions,
        &model.parasolid.entity_51_records,
        &model.parasolid.entity_52_integer_records,
    );
    let bodies_by_stream_xmt =
        cadmpeg_core::decode::unique_index(ir.geometry.bodies.iter().filter_map(|body| {
            let stream = u32::try_from(crate::parasolid::body_stream_index(&body.id)?).ok()?;
            let xmt = body
                .id
                .as_str()
                .rsplit_once(":body#")?
                .1
                .parse::<u32>()
                .ok()?;
            Some(((stream, xmt), &body.id))
        }));
    for record in operation_records {
        let Some(encoding) = super::parasolid::body_id::encoding(record, &body_id_labels) else {
            continue;
        };
        if !unique_records.contains(record.id.as_str()) {
            continue;
        }
        for write in writes.get(record.id.as_str()).into_iter().flatten() {
            let Some(matched) = body_ids.resolve(write.frame.body_identity(), encoding) else {
                continue;
            };
            if let Some(Some(body_id)) =
                bodies_by_stream_xmt.get(&(matched.stream, matched.body_xmt))
            {
                body_id_candidates.insert(write.id.as_str(), (*body_id).clone());
            }
        }
    }
    merge_operation_body_outputs(&mut body_outputs_by_write, body_id_candidates);
    let partition_candidates = operation_body_group_partition_outputs_by_write(
        operation_body_writes,
        body_write_group_partition_uses,
        &ir.geometry.bodies,
    )?;
    merge_operation_body_outputs(&mut body_outputs_by_write, partition_candidates);
    // A write that two witnesses give two bodies has no output.
    let body_outputs_by_write: BTreeMap<_, _> = body_outputs_by_write
        .into_iter()
        .filter_map(|(write, body)| Some((write, body?)))
        .collect();
    let explicit_hole_outputs = primary_hole_outputs(
        simple_hole_templates,
        &body_references,
        body_bindings,
        &bodies_by_object_index,
    );
    let simple_hole_operations = simple_hole_operations(
        simple_hole_templates,
        simple_hole_construction_groups,
        &operation_positions,
    )
    .unwrap_or_default();
    let mut holes = feature_projection::HoleBodyProjection {
        outputs: explicit_hole_outputs,
        ..Default::default()
    };
    let recognition = recognition_tolerances(&ir.tolerances);
    let recognisers_run = !simple_hole_templates.is_empty()
        || labels.iter().any(|label| {
            label.value == "BLOCK" && block_dimensions_by_operation.contains_key(label.id.as_str())
        });
    losses.extend(recognition_floor_loss(&ir.tolerances, recognisers_run));
    let hole_geometry = feature_projection::HoleGeometry::new(ir);
    holes.extend(hole_body_projection(
        &hole_geometry,
        &simple_hole_operations,
        &holes.outputs,
    ));
    let counterbore_operations = selected_hole_operations(
        simple_hole_templates,
        &operation_positions,
        HoleOperationKind::PlainThroughCounterbore,
    )
    .unwrap_or_default();
    if let Some(projection) =
        counterbore_body_projection(ctx, &hole_geometry, &counterbore_operations, &holes.outputs)?
    {
        holes.extend(projection);
    }
    let blind_hole_operations = selected_hole_operations(
        simple_hole_templates,
        &operation_positions,
        HoleOperationKind::SimpleBlind,
    )
    .unwrap_or_default();
    if let Some(projection) =
        blind_hole_body_projection(&hole_geometry, &blind_hole_operations, &holes.outputs)
    {
        holes.extend(projection);
    }
    let simple_hole_chamfers =
        simple_hole_chamfers(ctx, &hole_geometry, simple_hole_templates, &holes.outputs)?;
    let hole_packages = hole_package_projection(
        &hole_geometry,
        simple_hole_templates,
        simple_hole_construction_groups,
        hole_package_construction_group_uses,
        HolePackageSources {
            outputs: &holes.outputs,
            diameters: &holes.diameters,
            chamfers: &simple_hole_chamfers,
        },
    );
    drop(hole_geometry);
    let mut feature_ids_by_operation = BTreeMap::new();
    for label in labels {
        const PREFIX: &str = "nx:feature-history:feature#";

        if !projects_neutral_feature(&label.value)
            || features.feature_delete_stand_ins.contains(&label.id)
            || hole_packages.internal_operations.contains_key(&label.id)
        {
            continue;
        }
        let key = label
            .id
            .strip_prefix("nx:feature-history:operation-label#")
            .unwrap_or(label.id.as_str());
        if key.is_empty() || key.contains('#') || key.chars().any(char::is_whitespace) {
            continue;
        }
        let Ok(id) = FeatureId::mint(format!("{PREFIX}{key}")) else {
            continue;
        };
        feature_ids_by_operation.insert(label.id.as_str(), id);
    }
    let mut pattern_records = pattern_records::pattern_records(
        &crate::native::features::feature_pattern_members(&scan.container)?,
        &chronological_labels,
        |label| model_projection.patterns.get(&label.source_offset),
        &mut feature_ids_by_operation,
    );
    let parameter_uses_by_operation = group_pairs(
        parameter_uses
            .iter()
            .map(|parameter_use| (parameter_use.operation_label.as_str(), parameter_use)),
    );
    let operation_labels_by_record = operation_records
        .iter()
        .map(|record| (record.id.as_str(), record.operation_label.as_str()))
        .collect::<BTreeMap<_, _>>();
    let body_writes_by_operation = group_pairs(
        operation_body_writes
            .iter()
            .filter_map(|write| write.operation_label.as_deref().map(|label| (label, write))),
    );
    let payload_strings_by_operation = group_pairs(payload_strings.iter().filter_map(|value| {
        operation_labels_by_record
            .get(value.operation_record.as_str())
            .map(|operation| (*operation, value))
    }));
    let projection_index = FeatureProjectionIndex::new(ProjectionArenas {
        bodies: &ir.geometry.bodies,
        regions: &ir.geometry.regions,
        shells: &ir.geometry.shells,
        faces: &ir.geometry.faces,
        surfaces: &ir.geometry.surfaces,
        procedural_surfaces: &ir.geometry.procedural_surfaces,
    });
    let mut dependency_sources = BTreeMap::<&str, Vec<&str>>::new();
    for relation in &features.feature_datum_plane_block_uses {
        dependency_sources
            .entry(&relation.input_operation_label)
            .or_default()
            .push(&relation.construction_operation_label);
    }
    for relation in &features.feature_datum_csys_block_uses {
        dependency_sources
            .entry(&relation.input_operation_label)
            .or_default()
            .push(&relation.construction_operation_label);
    }
    for relation in &features.feature_datum_plane_csys_identity_uses {
        dependency_sources
            .entry(&relation.datum_plane_operation_label)
            .or_default()
            .push(&relation.datum_csys_operation_label);
        dependency_sources
            .entry(&relation.datum_csys_operation_label)
            .or_default()
            .push(&relation.datum_plane_operation_label);
    }
    for relation in &features.feature_sketch_datum_csys_dependencies {
        dependency_sources
            .entry(&relation.datum_csys_operation_label)
            .or_default()
            .push(&relation.sketch_operation_label);
    }
    let features_by_offset = labels
        .iter()
        .filter_map(|label| {
            let feature = feature_ids_by_operation.get(label.id.as_str())?;
            Some((label.source_offset, feature.clone()))
        })
        .collect::<BTreeMap<_, _>>();
    let mut extrude_losses = extrudes::ExtrudeLosses::default();
    let mut datum_gaps = datums::DatumGaps::default();
    let mut body_identity_writers = BTreeMap::<u8, FeatureId>::new();
    let mut sketch_curves = BTreeMap::<u32, Option<SketchEntityId>>::new();
    let unique_terminals = cadmpeg_core::decode::unique_keys(
        operation_terminal_frames
            .iter()
            .map(|frame| frame.operation_record.as_str()),
    );
    let offset_columns = crate::native::segments::offset_store_columns(data_blocks);
    let mut absorbed_writes_by_owner =
        BTreeMap::<&str, Vec<&crate::native::features::FeatureOperationBodyWrite>>::new();
    for (internal_op, owner_op) in &hole_packages.internal_operations {
        if let Some(writes) = body_writes_by_operation.get(internal_op.as_str()) {
            absorbed_writes_by_owner
                .entry(owner_op.as_str())
                .or_default()
                .extend(writes.iter().copied());
        }
    }
    let mut places = BTreeMap::new();
    for label in chronological_labels.iter().copied() {
        let source_id = feature_ids_by_operation
            .get(label.id.as_str())
            .filter(|_| projects_neutral_feature(&label.value))
            .filter(|_| !hole_packages.internal_operations.contains_key(&label.id));
        let combined = feature_bodies
            .get(&label.id)
            .filter(|_| label.chain_place.is_some())
            .map(|bodies| body_results.advance(bodies, source_id))
            .unwrap_or_default();
        let Some(source_id) = source_id else {
            continue;
        };
        let id = source_id.clone();
        let earlier = Earlier {
            operations: &history.operations,
            places: &places,
        };
        let picked_edges = edge_picks
            .remove(label.id.as_str())
            .and_then(|edges| picked_edges(edges, &feature_ids_by_operation, earlier));
        let boolean_offset_store_resolution = booleans.get(label.id.as_str()).map(|operation| {
            crate::native::segments::boolean_offset_store_resolution(operation, &offset_columns)
        });
        let boolean_definition = booleans
            .get(label.id.as_str())
            .zip(boolean_offset_store_resolution.as_ref())
            .map(|(operation, resolution)| {
                boolean_operation_definition(
                    operation,
                    &body_alias_roots,
                    resolution,
                    &bodies_by_object_index,
                )
            });
        let retained_operation_body_writes = body_writes_by_operation
            .get(label.id.as_str())
            .map_or([].as_slice(), Vec::as_slice);
        let operation_body_writes = if body_writes_match_boolean_target(
            retained_operation_body_writes,
            booleans.get(label.id.as_str()).copied(),
        ) {
            retained_operation_body_writes
        } else {
            &[]
        };
        let mut parents = Vec::new();
        for write in operation_body_writes {
            if let Some(writer) = body_identity_writers.get(&write.frame.body_identity()) {
                if !parents.contains(writer) {
                    parents.push(writer.clone());
                }
            }
        }
        if let Some(position) = operation_positions.get(label.id.as_str()) {
            for related in dependency_sources
                .get(label.id.as_str())
                .into_iter()
                .flatten()
            {
                if operation_positions
                    .get(related)
                    .is_some_and(|other| other < position)
                {
                    if let Some(parent) = feature_ids_by_operation.get(related) {
                        if !parents.contains(parent) {
                            parents.push(parent.clone());
                        }
                    }
                }
            }
        }
        if let (
            Some(operation),
            Some(resolution),
            Some(Definition::Combine { target, tools, .. }),
        ) = (
            booleans.get(label.id.as_str()),
            boolean_offset_store_resolution.as_ref(),
            boolean_definition.as_ref(),
        ) {
            if !matches!(resolution, BooleanOffsetStoreResolution::Unresolved) {
                let blocks = match resolution {
                    BooleanOffsetStoreResolution::Complete(blocks) => Some(blocks),
                    _ => None,
                };
                for (operand, index) in std::iter::once((target, operation.target.token.value()))
                    .chain(
                        operation
                            .tools
                            .iter()
                            .map(|body| (tools, body.token.value())),
                    )
                {
                    if let Some(writer) = boolean_participant_writer(
                        operand,
                        index,
                        blocks,
                        &body_alias_roots,
                        &body_writer_history,
                    ) {
                        if !parents.contains(writer) {
                            parents.push(writer.clone());
                        }
                    }
                }
            }
        }
        let deletes_body = label.value == "DELETE";
        let mut outputs = if deletes_body {
            Vec::new()
        } else {
            match body_references.get(label.id.as_str()) {
                Some(body) => feature_body_outputs(*body, body_bindings, &bodies_by_object_index),
                None => Vec::new(),
            }
        };
        if !deletes_body && outputs.is_empty() && !operation_body_writes.is_empty() {
            outputs = complete_operation_body_image_outputs(
                operation_body_writes,
                &body_outputs_by_write,
            );
        }
        if outputs.is_empty() {
            if let Some(bodies) = holes
                .outputs
                .get(label.id.as_str())
                .or_else(|| hole_packages.outputs.get(label.id.as_str()))
            {
                outputs = Vec::new();
                for body in bodies {
                    outputs.push(body.clone());
                }
            }
        }
        if outputs.is_empty() {
            if let Some(body) = boolean_target_output(boolean_definition.as_ref()) {
                outputs = Vec::new();
                outputs.push(body.clone());
            }
        }
        let native_primary_body = body_references
            .get(label.id.as_str())
            .copied()
            .map(canonical_body);
        let offset_store_primary_body = offset_store_bodies_by_operation
            .get(label.id.as_str())
            .and_then(|uses| match uses.as_slice() {
                [(_, data_block)] => Some(data_block.as_str()),
                _ => None,
            });
        let record = operation_record(label.id.as_str(), operation_records);
        let operation_payload_string_records = payload_strings_by_operation
            .get(label.id.as_str())
            .map_or([].as_slice(), Vec::as_slice);

        let operation_payload_strings = operation_payload_string_records
            .iter()
            .map(|value| value.value.as_str())
            .collect::<Vec<_>>();
        let block_dimension_values =
            block_dimensions_by_operation
                .get(label.id.as_str())
                .map(|dimensions| {
                    dimensions
                        .dimensions
                        .each_ref()
                        .map(|dimension| dimension.value.get())
                });
        let block_projection = if label.value == "BLOCK" {
            match block_dimension_values {
                Some(dimensions) => {
                    block_placement(&projection_index, &recognition, dimensions, &outputs)
                }
                None => None,
            }
        } else {
            None
        };
        if outputs.is_empty() {
            if let Some((body, _)) = &block_projection {
                outputs.push(body.clone());
            }
        }
        let sphere_projection = if label.value == "SPHERE" {
            sphere_body_projection(&projection_index, &outputs)
        } else {
            None
        };
        let sphere_outputs = if outputs.is_empty() {
            sphere_projection
                .as_ref()
                .map_or([].as_slice(), |(body, _)| std::slice::from_ref(body))
        } else {
            outputs.as_slice()
        };
        let body_reference_count = body_reference_occurrences_by_operation
            .get(label.id.as_str())
            .map_or(0, Vec::len);
        let block_new_body = makes_new_body(&NewBodyEvidence {
            has_complete_projection: block_projection.is_some(),
            has_complete_primitive_construction: block_constructions_by_operation
                .get(label.id.as_str())
                .is_some_and(|construction| {
                    block_construction_payloads_by_operation
                        .get(label.id.as_str())
                        .is_some_and(|payloads| {
                            matches!(payloads.as_slice(), [payload]
                                if matches!(&payload.owner,
                                    crate::native::features::FeatureConstructionOwner::Block {
                                        construction: owner,
                                    } if owner == &construction.id))
                        })
                }),
            outputs: &outputs,
            body_reference_count,
            native_primary_body,
            offset_store_primary_body,
            history: &body_writer_history,
        });
        let sphere_new_body = sphere_projection.is_some()
            && makes_new_body(&NewBodyEvidence {
                has_complete_projection: true,
                has_complete_primitive_construction: true,
                outputs: sphere_outputs,
                body_reference_count,
                native_primary_body,
                offset_store_primary_body,
                history: &body_writer_history,
            });
        if sphere_new_body && outputs.is_empty() {
            if let Some((body, _)) = &sphere_projection {
                outputs.push(body.clone());
            }
        }
        for writer in body_writer_history.primary_writers(
            native_primary_body,
            offset_store_primary_body,
            &outputs,
        ) {
            if !parents.contains(writer) {
                parents.push(writer.clone());
            }
        }
        for operand in operation_body_operands_by_operation
            .get(label.id.as_str())
            .into_iter()
            .flatten()
        {
            if !operand.segment_body_bindings.is_empty() {
                if let Some(writer) =
                    body_writer_history.native_writer(canonical_body(operand.operand.atom.value()))
                {
                    if !parents.contains(writer) {
                        parents.push(writer.clone());
                    }
                }
            }
            if let Some(writer) = operand
                .operand_data_block
                .as_deref()
                .and_then(|body| body_writer_history.offset_store_writer(body))
            {
                if !parents.contains(writer) {
                    parents.push(writer.clone());
                }
            }
        }
        let resolved_block = model_projection.blocks.get(&label.source_offset);
        let block = Block {
            size: block_dimensions_by_operation
                .get(label.id.as_str())
                .and_then(|dimensions| block_size(dimensions)),
            placement: block_projection.map(|(_, placement)| placement),
            new_body: block_new_body,
            resolved_expressions: resolved_block.map(|b| b.size_expressions.clone()),
            resolved_frame: resolved_block.map(|b| b.frame.clone()),
        };
        let mode = record
            .and_then(|record| record.core.as_ref())
            .and_then(crate::om::operation_core::OperationCore::boolean_property)
            .and_then(|(_, mode)| PrimitiveMode::named(mode));
        let sphere_definition = sphere_projection
            .filter(|_| sphere_new_body)
            .map(|(_, sphere)| Definition::Sphere(sphere))
            .or_else(|| {
                (label.value == "SPHERE")
                    .then(|| model_projection.spheres.get(&label.source_offset))
                    .flatten()
                    .map(|s| Definition::ResolvedSphere {
                        center: s.center,
                        diameter_expression: s.diameter_expression.clone(),
                        mode,
                    })
            });
        let sew_projection = if label.value == "SEW" {
            sew_body_definition(
                body_references.get(label.id.as_str()).copied(),
                offset_store_bodies_by_operation
                    .get(label.id.as_str())
                    .map_or([].as_slice(), Vec::as_slice),
                operation_body_operands_by_operation
                    .get(label.id.as_str())
                    .map_or([].as_slice(), Vec::as_slice),
                &body_alias_roots,
                &bodies_by_object_index,
            )
        } else {
            None
        };
        let trim_body_projection = if label.value == "TRIM BODY" {
            if let Some(primary) = body_references.get(label.id.as_str()) {
                Some(trim_body_definition(
                    *primary,
                    operation_body_operands_by_operation
                        .get(label.id.as_str())
                        .map_or([].as_slice(), Vec::as_slice),
                    &body_alias_roots,
                    &bodies_by_object_index,
                ))
            } else {
                offset_store_trim_body_definition(
                    offset_store_bodies_by_operation
                        .get(label.id.as_str())
                        .map_or([].as_slice(), Vec::as_slice),
                    operation_body_operands_by_operation
                        .get(label.id.as_str())
                        .map_or([].as_slice(), Vec::as_slice),
                )
            }
        } else {
            None
        };
        let offset_projection = if label.value == "OFFSET" {
            offset_surface_definition(&projection_index, &outputs)
        } else {
            None
        };
        let thicken_projection = if label.value == "THICKEN_SHEET" {
            thicken_definition(&projection_index, &outputs)
        } else {
            None
        };
        let extrude_projection = if label.value == "EXTRUDE" {
            let mut output_kinds = Vec::new();
            for output in &outputs {
                let Some(body) = ir.geometry.bodies.iter().find(|body| body.id == *output) else {
                    output_kinds.clear();
                    break;
                };
                output_kinds.push(body.kind);
            }
            let new_body = extrude_makes_new_body(
                &body_writer_history,
                native_primary_body,
                offset_store_primary_body,
                &outputs,
                &output_kinds,
            );
            let construction_profile = extrude_construction_profiles_by_operation
                .get(label.id.as_str())
                .map(|profile| profile.id.as_str());
            let structured_construction = extrude_32_constructions_by_operation
                .get(label.id.as_str())
                .map(|construction| construction.id.as_str());
            let resolved_extrude = model_projection.extrudes.get(&label.source_offset);
            let mut extrude = extrude_definition(
                construction_profile,
                structured_construction,
                new_body,
                &output_kinds,
                resolved_extrude,
                &ProfileSketches {
                    ids: &sketch_ids_by_offset,
                    curves: &sketch_curves,
                    resolved: &model_projection.sketches,
                },
            );
            let source = model_projection.extrude_operands.get(&label.source_offset);
            extrudes::add_operands(
                &mut extrude,
                source,
                &datums::EarlierNames {
                    features: &features_by_offset,
                    operations: source.map_or(&[], |source| &source.operations),
                    earlier,
                },
                &sketch_ids_by_offset,
                &model_projection.sketches,
                &mut extrude_losses,
            );
            Some(Definition::Extrude(Box::new(extrude)))
        } else {
            None
        };
        let delete_projection = if deletes_body {
            let field = body_references
                .get(label.id.as_str())
                .copied()
                .map(DeleteBodyField::Native)
                .or_else(|| {
                    offset_store_bodies_by_operation
                        .get(label.id.as_str())
                        .and_then(|uses| match uses.as_slice() {
                            [(object_index, data_block)] => Some(DeleteBodyField::OffsetStore {
                                object_index: *object_index,
                                data_block,
                            }),
                            _ => None,
                        })
                });
            field.map(|field| {
                delete_body_definition(field, &body_alias_roots, &bodies_by_object_index)
            })
        } else {
            None
        };
        let extract_body_projection = if label.value == "EXTRACT_BODY" {
            Some(extract_body_definition(
                body_references.get(label.id.as_str()).copied(),
                offset_store_bodies_by_operation
                    .get(label.id.as_str())
                    .map_or([].as_slice(), Vec::as_slice),
                &body_alias_roots,
                &bodies_by_object_index,
            ))
        } else {
            None
        };
        let operation_parameter_uses = parameter_uses_by_operation
            .get(label.id.as_str())
            .map_or([].as_slice(), Vec::as_slice);
        let native_parameters =
            native_feature_parameters(operation_parameter_uses, &expressions_by_id);
        let sketch = if label.value == "SKETCH" {
            let id = sketch_id(label)?;
            let resolved_model = model_projection.sketches.get(&label.source_offset);
            let mut local_entity_ids = BTreeMap::<u32, SketchEntityId>::new();
            let model_entities = resolved_model.and_then(|resolved| {
                if resolved.entities.is_empty() {
                    return None;
                }
                let sketch_key = label
                    .id
                    .strip_prefix("nx:feature-history:operation-label#")
                    .unwrap_or(label.id.as_str());
                let mut entities = Vec::with_capacity(resolved.entities.len());
                for entity in &resolved.entities {
                    let entity_id = sketch_entity_identity(
                        "model-",
                        &format!("{sketch_key}-oid-{}", entity.object_id),
                    )?;
                    local_entity_ids.insert(entity.object_id, entity_id.clone());
                    cadmpeg_core::decode::insert_unique(
                        &mut sketch_curves,
                        entity.object_id,
                        entity_id.clone(),
                    );
                    entities.push(SketchEntityRecord {
                        id: entity_id,
                        content: SketchEntityContent::Solved(entity.curve.clone()),
                        roles: Vec::new(),
                        native_ref: None,
                        source_offset: entity.source_offset,
                    });
                }
                Some(note_sketch(
                    label,
                    id.clone(),
                    resolved.name.clone(),
                    Some(resolved.plane.clone()),
                    entities,
                    annotations,
                    &stream,
                ))
            });
            let decoded = model_entities.or_else(|| {
                attach_sketch_graph(
                    &id,
                    label,
                    (
                        resolved_model.and_then(|resolved| resolved.name.clone()),
                        resolved_model.map(|resolved| resolved.plane.clone()),
                    ),
                    &SketchSources {
                        point_uses: sketch_point_uses_by_operation
                            .get(label.id.as_str())
                            .map_or([].as_slice(), Vec::as_slice),
                        point_groups: sketch_point_groups,
                        points: sketch_points,
                        payload_scalars: sketch_payload_scalars,
                        fixed_points: sketch_fixed_points_by_operation
                            .get(label.id.as_str())
                            .map_or([].as_slice(), Vec::as_slice),
                        coordinate_pairs: sketch_coordinate_pairs_by_operation
                            .get(label.id.as_str())
                            .map_or([].as_slice(), Vec::as_slice),
                    },
                    annotations,
                    &stream,
                    losses,
                )
            });
            let mut record = decoded.unwrap_or_else(|| SketchRecord {
                id,
                name: resolved_model.and_then(|resolved| resolved.name.clone()),
                plane: resolved_model.map(|resolved| resolved.plane.clone()),
                native_ref: label.id.clone(),
                entities: Vec::new(),
                entities_unprojected: !resolved_model.is_some_and(|resolved| {
                    resolved.geom_list_decoded && resolved.unprojected_entity_count == 0
                }),
                constraints: Vec::new(),
                constraint_list_decoded: false,
                unread_constraint_count: 0,
                frame: None,
            });
            record.entities_unprojected |= resolved_model.is_some_and(|resolved| {
                !resolved.geom_list_decoded || resolved.unprojected_entity_count != 0
            });
            if let Some(resolved) = resolved_model {
                let sketch_key = label
                    .id
                    .strip_prefix("nx:feature-history:operation-label#")
                    .unwrap_or(label.id.as_str());
                let mut local_vertex_ids = BTreeMap::<u32, SketchEntityId>::new();
                let mut pending_vertices = BTreeMap::<u32, SketchEntityRecord>::new();
                for vertex in &resolved.vertices {
                    let Some(owner_id) = local_entity_ids.get(&vertex.owner_object_id) else {
                        continue;
                    };
                    let Some(entity_id) = sketch_entity_identity(
                        "model-vtx-",
                        &format!("{sketch_key}-oid-{}", vertex.object_id),
                    ) else {
                        continue;
                    };
                    local_vertex_ids.insert(vertex.object_id, entity_id.clone());
                    pending_vertices.insert(
                        vertex.object_id,
                        SketchEntityRecord {
                            id: entity_id,
                            content: SketchEntityContent::Solved(
                                cadmpeg_ir::design::ops::sketch::PlanarCurve::Point(vertex.point),
                            ),
                            roles: vec![(owner_id.clone(), vertex.role)],
                            native_ref: None,
                            source_offset: vertex.source_offset,
                        },
                    );
                }
                let mut constraints = Vec::with_capacity(resolved.constraints.len());
                let mut used_vertex_ids = BTreeSet::<SketchEntityId>::new();
                let mut unread = resolved.unread_constraint_count;
                for constraint in &resolved.constraints {
                    let Some(kind) = SketchConstraintKind::resolve(
                        &constraint.kind,
                        &local_entity_ids,
                        &local_vertex_ids,
                    ) else {
                        if let Some(next) = unread.checked_add(1) {
                            unread = next;
                        }
                        continue;
                    };
                    let constraint_key = match constraint.sub_index {
                        Some(sub) => format!("{sketch_key}-oid-{}-{sub}", constraint.object_id),
                        None => format!("{sketch_key}-oid-{}", constraint.object_id),
                    };
                    let Some(constraint_id) = sketch_constraint_identity(&constraint_key) else {
                        if let Some(next) = unread.checked_add(1) {
                            unread = next;
                        }
                        continue;
                    };
                    match &kind {
                        SketchConstraintKind::Coincident(a, b)
                        | SketchConstraintKind::Distance { a, b, .. }
                        | SketchConstraintKind::Angle { a, b, .. } => {
                            for op in [a, b] {
                                if let crate::native::operation::SketchConstraintOperand::Entity(
                                    id,
                                ) = op
                                {
                                    used_vertex_ids.insert(id.clone());
                                }
                            }
                        }
                        SketchConstraintKind::Symmetric { a, b, about } => {
                            for op in [a, b, about] {
                                if let crate::native::operation::SketchConstraintOperand::Entity(
                                    id,
                                ) = op
                                {
                                    used_vertex_ids.insert(id.clone());
                                }
                            }
                        }
                        SketchConstraintKind::EqualDistance { first, second } => {
                            for op in first.iter().chain(second.iter()) {
                                if let crate::native::operation::SketchConstraintOperand::Entity(
                                    id,
                                ) = op
                                {
                                    used_vertex_ids.insert(id.clone());
                                }
                            }
                        }
                        SketchConstraintKind::Fixed(id) => {
                            used_vertex_ids.insert(id.clone());
                        }
                        SketchConstraintKind::Pattern {
                            seeds,
                            layout,
                            instances,
                        } => {
                            for id in seeds {
                                used_vertex_ids.insert(id.clone());
                            }
                            if let crate::native::operation::SketchPatternLayoutRecord::Circular {
                                center:
                                    crate::native::operation::SketchConstraintOperand::Entity(id),
                                ..
                            } = layout
                            {
                                used_vertex_ids.insert(id.clone());
                            }
                            for inst in instances {
                                for id in &inst.entities {
                                    used_vertex_ids.insert(id.clone());
                                }
                            }
                        }
                        _ => {}
                    }
                    annotations.note(
                        &constraint_id,
                        &stream,
                        constraint.source_offset,
                        Some("SKETCH_CONSTRAINT"),
                    );
                    annotations.exactness(&constraint_id, Exactness::Derived);
                    constraints.push(SketchConstraintRecord {
                        id: constraint_id,
                        kind,
                        source_offset: constraint.source_offset,
                    });
                }
                for (_, vertex_entity) in pending_vertices {
                    if used_vertex_ids.contains(&vertex_entity.id) {
                        annotations.note(
                            &vertex_entity.id,
                            &stream,
                            vertex_entity.source_offset,
                            Some("SKETCH_MODEL_CURVE"),
                        );
                        annotations.exactness(&vertex_entity.id, Exactness::Derived);
                        record.entities.push(vertex_entity);
                    }
                }
                record.constraints = constraints;
                record.constraint_list_decoded = resolved.constraint_list_decoded;
                record.unread_constraint_count = unread;
            }
            record.frame = sketch_frame::placing_frame(
                sketch_frames
                    .get(&label.id)
                    .and_then(|datum| feature_ids_by_operation.get(datum.as_str())),
                record.plane.as_ref(),
                &history.operations,
                &ir.tolerances,
            );
            Some(record)
        } else {
            None
        };
        let primary_definition = boolean_definition
            .or(trim_body_projection)
            .or(delete_projection)
            .or(extract_body_projection)
            .or(sew_projection)
            .or(extrude_projection)
            .or_else(|| thicken_projection.map(|(definition, _)| definition))
            .or_else(|| offset_projection.map(|(definition, _)| definition))
            .or(sphere_definition)
            .or_else(|| {
                symbolic_threads
                    .remove(label.id.as_str())
                    .map(Definition::SymbolicThread)
            });
        let brep_projection = if primary_definition.is_none() && label.value == "BREP" {
            stored_brep_definition(&outputs)
        } else {
            None
        };
        let definition = if let Some(definition) = primary_definition.or(brep_projection) {
            definition
        } else if let Some(sketch) = sketch {
            Definition::Sketch(sketch)
        } else {
            let history_definition = non_modeling_history_definition(
                &label.value,
                &label.objects.values(),
                &outputs,
                body_reference_occurrences_by_operation
                    .get(label.id.as_str())
                    .map_or(0, Vec::len),
                operation_body_operands_by_operation
                    .get(label.id.as_str())
                    .map_or(0, Vec::len),
                operation_payload_string_records.len(),
                record.is_some_and(|record| unique_terminals.contains(record.id.as_str()))
                    && !related_operations.contains(label.id.as_str()),
            );
            let resolved_blend = EdgeBlend {
                radius_expression: model_projection
                    .blends
                    .get(&label.source_offset)
                    .map(|b| b.radius_expression.clone()),
                edges: picked_edges.clone(),
            };
            let fallback_definition = match history_definition {
                Some(definition) => Some(definition),
                None => body_writing_definition(
                    &label.value,
                    retained_operation_body_writes,
                    mode,
                    resolved_blend.clone(),
                ),
            };
            if let Some(definition) = fallback_definition {
                definition
            } else {
                let own_position = holes.placements.get(label.id.as_str());
                let packaged = hole_packages.placements.get(label.id.as_str());
                let positions = own_position
                    .into_iter()
                    .chain(packaged.into_iter().flatten())
                    .copied()
                    .collect();
                let resolved_revolve = model_projection
                    .revolves
                    .get(&label.source_offset)
                    .map(|r| Revolve {
                        sketch: r
                            .sketch_label_offset
                            .and_then(|off| sketch_ids_by_offset.get(&off).cloned()),
                        axis: r.axis.clone(),
                        start_angle_expression: r.start_angle_expression.clone(),
                        end_angle_expression: r.end_angle_expression.clone(),
                        boolean: r.boolean,
                    })
                    .unwrap_or_default();
                let resolved_sweep = model_projection
                    .tubes
                    .get(&label.source_offset)
                    .map(|t| Sweep {
                        tube: Some(TubeSection {
                            outer_diameter_expression: t.outer_diameter_expression.clone(),
                            inner_diameter_expression: t.inner_diameter_expression.clone(),
                        }),
                        boolean: t.boolean,
                    })
                    .unwrap_or_default();
                let resolved_chamfer = ChamferRecord {
                    size: model_projection.chamfers.get(&label.source_offset).cloned(),
                    edges: picked_edges,
                };
                let resolved_shell = ShellRecord {
                    thickness_expression: model_projection
                        .shells
                        .get(&label.source_offset)
                        .map(|s| s.thickness_expression.clone()),
                };
                let resolved_draft = model_projection
                    .drafts
                    .get(&label.source_offset)
                    .map(|d| DraftRecord {
                        angle_expression: d.angle_expression.clone(),
                        pull: d.pull,
                        neutral: d.neutral.clone(),
                    })
                    .unwrap_or_default();
                let pattern_record = pattern_records.remove(label.id.as_str());
                let (pattern_record, mirror_repeats) = if label.value == "Mirror Feature" {
                    (None, pattern_record)
                } else {
                    (pattern_record, None)
                };
                let resolved_mirror = MirrorFeatureRecord {
                    plane: model_projection
                        .mirrors
                        .get(&label.source_offset)
                        .map(|m| m.plane.clone()),
                    repeats: mirror_repeats,
                };
                let resolved_cylinder = model_projection
                    .cylinders
                    .get(&label.source_offset)
                    .map(|c| Cylinder {
                        mode,
                        origin: Some(c.origin),
                        axis: Some(c.axis),
                        diameter_expression: Some(c.diameter_expression.clone()),
                        height_expression: Some(c.height_expression.clone()),
                    })
                    .unwrap_or_default();
                label_definition(
                    &label.value,
                    LabelSources {
                        payload_strings: &operation_payload_strings,
                        block,
                        hole: HoleProjection {
                            positions,
                            diameter: holes
                                .diameters
                                .get(label.id.as_str())
                                .or_else(|| hole_packages.diameters.get(label.id.as_str()))
                                .copied(),
                            blind_depth: holes.blind_depths.get(label.id.as_str()).copied(),
                            counterbore: holes.counterbores.get(label.id.as_str()).copied(),
                            chamfer: simple_hole_chamfers
                                .get(label.id.as_str())
                                .or_else(|| hole_packages.chamfers.get(label.id.as_str()))
                                .copied(),
                            grouped_simple_through: hole_packages
                                .outputs
                                .contains_key(label.id.as_str()),
                            resolved: model_projection.holes.get(&label.source_offset).cloned(),
                        },
                        datum: model_projection.datum_for(label.source_offset),
                        mode,
                        wave_source: record.and_then(wave_source),
                        native_parameters: cadmpeg_core::text::named_entries(
                            &label.id,
                            native_parameters,
                        )?,
                        skin_class: features
                            .feature_skin_parameter_classes
                            .get(label.id.as_str())
                            .map(String::as_str),
                        sweep_class: features
                            .feature_swp104_parameter_classes
                            .get(label.id.as_str())
                            .map(String::as_str),
                        revolve: resolved_revolve,
                        sweep: resolved_sweep,
                        blend: resolved_blend,
                        chamfer: resolved_chamfer,
                        shell: resolved_shell,
                        draft: resolved_draft,
                        mirror: resolved_mirror,
                        cylinder: resolved_cylinder,
                        pattern: model_projection.patterns.get(&label.source_offset).cloned(),
                        pattern_record,
                        thicken: model_projection.thickens.get(&label.source_offset).cloned(),
                    },
                )
            }
        };
        let definition = datums::constructed(
            definition,
            &label.value,
            model_projection.datum_definitions.get(&label.source_offset),
            &features_by_offset,
            earlier,
            &mut datum_gaps,
        );
        annotations.note(&id, &stream, label.source_offset, Some("FEATURE_OPERATION"));
        annotations.exactness(&id, Exactness::Derived);
        let native_output = (!deletes_body).then_some(native_primary_body).flatten();
        let offset_store_output = (!deletes_body)
            .then_some(offset_store_primary_body)
            .flatten();
        body_writer_history.record_writer(native_output, offset_store_output, &outputs, &id);
        if let Some(operation) = (!deletes_body)
            .then(|| booleans.get(label.id.as_str()))
            .flatten()
        {
            if !matches!(
                boolean_offset_store_resolution.as_ref(),
                Some(BooleanOffsetStoreResolution::Unresolved)
            ) {
                let (native_target, offset_store_target) = boolean_target_writer(
                    &definition,
                    canonical_body(operation.target.token.value()),
                );
                body_writer_history.record_writer(native_target, offset_store_target, &[], &id);
            }
        }
        for write in operation_body_writes {
            body_identity_writers.insert(write.frame.body_identity(), id.clone());
        }
        let operation = Operation {
            id: id.clone(),
            label: label.value.clone(),
            native_ref: label.id.clone(),
            definition,
            state: operation_states.get(label.id.as_str()).copied(),
            outputs,
            parents,
            uses: operation_parameter_uses
                .iter()
                .map(|parameter_use| ParameterUse {
                    id: parameter_use.id.clone(),
                    expression: parameter_use.expression.clone(),
                })
                .collect(),
            combined,
        };
        places
            .entry(operation.id.clone())
            .or_insert(history.operations.len());
        history.operations.push(operation);
        let absorbed_writes = absorbed_writes_by_owner
            .get(label.id.as_str())
            .map_or([].as_slice(), Vec::as_slice);
        if !deletes_body && (!operation_body_writes.is_empty() || !absorbed_writes.is_empty()) {
            let writes = operation_body_writes
                .iter()
                .copied()
                .chain(absorbed_writes.iter().copied())
                .map(|write| write.id.as_str());
            if let Some(result) = collect_feature_result_state(
                ctx,
                (&id, label.id.as_str()),
                writes,
                (
                    operation_body_partition_uses,
                    body_write_group_partition_uses,
                    &parasolid_group_members,
                ),
                losses,
            )? {
                history.results.push(result);
            }
        }
    }
    extrude_losses.charge(losses);
    datum_gaps.charge(losses);
    let writers_by_operation = build_writers_by_operation(
        &history.operations,
        &hole_packages.internal_operations,
        &feature_ids_by_operation,
    );
    let writers = features
        .feature_operation_body_writes
        .iter()
        .filter_map(|write| {
            let writer = writers_by_operation.get(write.operation_label.as_deref()?)?;
            Some((write.id.as_str(), writer.clone()))
        })
        .collect();
    history.lineages = lineage::lineages(
        body_write_group_partition_uses,
        &writers,
        &parasolid_group_members,
        &model.main_lines,
    );
    Ok(())
}

fn append_distinct_result_members(
    _ctx: &DecodeContext<'_>,
    target: &mut Vec<cadmpeg_core::text::NonBlankString>,
    incoming: Vec<cadmpeg_core::text::NonBlankString>,
) -> bool {
    let mut seen = BTreeSet::new();
    let distinct = incoming.iter().all(|member| seen.insert(member));
    if !distinct {
        return false;
    }
    for member in incoming {
        if !target.contains(&member) {
            target.push(member);
        }
    }
    true
}

fn collect_feature_result_state<'a>(
    ctx: &DecodeContext<'_>,
    (id, operation_label): (&FeatureId, &str),
    writes: impl IntoIterator<Item = &'a str>,
    (image_partition_uses, group_partition_uses, group_members): (
        &[crate::native::features::FeatureOperationBodyPartitionUse],
        &[crate::native::features::FeatureBodyWriteGroupPartitionUse],
        &HashMap<&str, Option<&crate::native::parasolid::ParasolidGroupMember>>,
    ),
    losses: &mut Vec<LossNote>,
) -> Result<Option<ResultState>, CodecError> {
    let mut members = ResultMembers::default();
    let mut members_valid = true;
    for write in writes {
        let result_members = operation_body_write_result_group_members(
            write,
            image_partition_uses,
            group_partition_uses,
            group_members,
        )?;
        for (target, incoming) in [
            (&mut members.faces, result_members.faces),
            (&mut members.edges, result_members.edges),
            (&mut members.vertices, result_members.vertices),
        ] {
            members_valid &= append_distinct_result_members(ctx, target, incoming);
        }
    }
    if members_valid {
        Ok(Some(ResultState {
            feature: id.clone(),
            members,
        }))
    } else {
        losses.push(NxLossCode::FeatureOutputLineageIncomplete.note(format!(
            "The result of feature {id} has repeated GROUP member claims; native operation {operation_label} is retained"
        )));
        Ok(None)
    }
}

fn build_writers_by_operation<'a>(
    operations: &'a [Operation],
    internal_operations: &'a BTreeMap<String, String>,
    feature_ids_by_operation: &BTreeMap<&str, FeatureId>,
) -> BTreeMap<&'a str, lineage::Writer> {
    let mut writers_by_operation: BTreeMap<&'a str, lineage::Writer> = operations
        .iter()
        .map(|operation| {
            let writer = lineage::Writer {
                feature: operation.id.clone(),
                family: lineage::WriterFamily::of_label(&operation.label),
            };
            (operation.native_ref.as_str(), writer)
        })
        .collect();
    for (internal_op, owner_op) in internal_operations {
        if let Some(owner_id) = feature_ids_by_operation.get(owner_op.as_str()) {
            writers_by_operation.insert(
                internal_op.as_str(),
                lineage::Writer {
                    feature: owner_id.clone(),
                    family: lineage::WriterFamily::Hole,
                },
            );
        }
    }
    writers_by_operation
}

fn operation_body_write_result_group_members(
    body_write: &str,
    image_partition_uses: &[crate::native::features::FeatureOperationBodyPartitionUse],
    group_partition_uses: &[crate::native::features::FeatureBodyWriteGroupPartitionUse],
    members: &HashMap<&str, Option<&crate::native::parasolid::ParasolidGroupMember>>,
) -> Result<ResultMembers, CodecError> {
    let mut matching_image_uses = image_partition_uses
        .iter()
        .filter(|use_| use_.operation_body_write == body_write);
    let image_use = matching_image_uses.next();
    if matching_image_uses.next().is_some() {
        return Ok(ResultMembers::default());
    }
    let image_members = image_use
        .map(|use_| {
            feature_result_group_members(
                use_.partition_stream_ordinal,
                &use_.parasolid_group_members,
                members,
            )
        })
        .transpose()?;
    let mut matching_group_uses = group_partition_uses
        .iter()
        .filter(|use_| use_.body_write == body_write);
    let group_use = matching_group_uses.next();
    if matching_group_uses.next().is_some() {
        return Ok(ResultMembers::default());
    }
    let group_members = group_use
        .map(|use_| {
            feature_result_group_members(
                use_.partition_stream_ordinal,
                &use_.parasolid_group_members,
                members,
            )
        })
        .transpose()?;
    Ok(match (image_members, group_members) {
        (Some(image), Some(group)) if image == group => image,
        (Some(_), Some(_)) => ResultMembers::default(),
        (Some(image), None) => image,
        (None, Some(group)) => group,
        (None, None) => ResultMembers::default(),
    })
}

fn feature_result_group_members(
    partition_stream_ordinal: u32,
    member_ids: &[String],
    members: &HashMap<&str, Option<&crate::native::parasolid::ParasolidGroupMember>>,
) -> Result<ResultMembers, CodecError> {
    use crate::native::parasolid::group_member::GroupNodeFamily;
    let mut result = ResultMembers::default();
    for member_id in member_ids {
        let Some(Some(member)) = members.get(member_id.as_str()).copied() else {
            continue;
        };
        if member.primary_stream_ordinal != partition_stream_ordinal {
            continue;
        }
        let Some(identity) = result_member_identity(member) else {
            continue;
        };
        let output = match member.target.family {
            GroupNodeFamily::Face => &mut result.faces,
            GroupNodeFamily::Edge => &mut result.edges,
            GroupNodeFamily::Vertex => &mut result.vertices,
            _ => continue,
        };
        let identity = cadmpeg_core::text::NonBlankString::new(identity)
            .ok_or_else(|| CodecError::malformed("NX result member identity is blank"))?;
        output.push(identity);
    }
    Ok(result)
}

fn result_member_identity(
    member: &crate::native::parasolid::ParasolidGroupMember,
) -> Option<String> {
    use crate::native::parasolid::group_member::GroupNodeFamily;
    let kind = match member.target.family {
        GroupNodeFamily::Face => "face",
        GroupNodeFamily::Edge => "edge",
        GroupNodeFamily::Vertex => "vertex",
        _ => return None,
    };
    let xmt = member.target.current_xmt?;
    Some(format!(
        "nx:s{}:{kind}#{xmt}",
        member.primary_stream_ordinal
    ))
}

fn native_primary_body_references<'a>(
    references: &'a [crate::native::features::FeatureBodyReference],
    data_block_uses: &[crate::native::features::FeatureBodyDataBlockUse],
    segment_uses: &[crate::native::features::FeatureBodySegmentUse],
    inputs: &[crate::native::features::FeatureInputBlock],
    data_blocks: &[crate::native::om::DataBlock],
) -> BTreeMap<&'a str, u32> {
    crate::native::features::segment_body_references(
        references,
        data_block_uses,
        segment_uses,
        inputs,
        data_blocks,
    )
    .into_iter()
    .map(|(operation, reference)| (operation, reference.body.value()))
    .collect()
}

fn sketch_id(
    label: &crate::native::features::FeatureOperationLabel,
) -> Result<SketchId, CodecError> {
    let key = label
        .id
        .strip_prefix("nx:feature-history:operation-label#")
        .unwrap_or(label.id.as_str());
    IdScope::native(cadmpeg_ir::identity_component!("feature-history"))
        .try_id(&cadmpeg_ir::identity_component!("sketch"), key.to_owned())
        .ok_or_else(|| CodecError::malformed("NX operation label key is not identity key text"))
}

fn attach_sketch_graph(
    sketch_id: &SketchId,
    label: &crate::native::features::FeatureOperationLabel,
    (name, plane): (
        Option<String>,
        Option<cadmpeg_ir::design::construction::FrameValue>,
    ),
    sources: &SketchSources<'_>,
    annotations: &mut AnnotationBuilder,
    stream: &cadmpeg_ir::annotations::StreamHandle,
    losses: &mut Vec<LossNote>,
) -> Option<SketchRecord> {
    let mut operation_groups = Vec::new();
    for group in sources
        .point_groups
        .iter()
        .filter(|group| group.operation_label == label.id)
    {
        operation_groups.push(group);
    }
    let mut operation_fixed_points = Vec::new();
    for &point in sources
        .fixed_points
        .iter()
        .filter(|point| point.operation_label == label.id)
    {
        operation_fixed_points.push(point);
    }
    if operation_groups.is_empty() {
        let mut coordinate_pairs = Vec::new();
        for &pair in sources
            .coordinate_pairs
            .iter()
            .filter(|pair| pair.operation_label == label.id)
        {
            coordinate_pairs.push(pair);
        }
        if coordinate_pairs.is_empty() && operation_fixed_points.is_empty() {
            return None;
        }
        let mut entities = Vec::new();
        let mut contradictions = 0_usize;
        let mut pair_ids = BTreeSet::new();
        let mut pair_entity_keys = BTreeSet::new();
        let mut pair_ordinals = BTreeSet::new();
        for pair in coordinate_pairs {
            if !pair_ids.insert(pair.id.as_str())
                || !pair_ordinals.insert((pair.payload.id(), pair.ordinal))
            {
                contradictions = contradictions.checked_add(1_usize)?;
                continue;
            }
            let pair_key = pair
                .id
                .rsplit_once('#')
                .map_or(pair.id.as_str(), |(_, key)| key);
            if pair_key.is_empty()
                || pair_key.chars().any(char::is_whitespace)
                || !pair_entity_keys.insert(pair_key)
            {
                contradictions = contradictions.checked_add(1_usize)?;
                continue;
            }
            let Some(entity_id) = sketch_entity_identity("coordinate-pair-", pair_key) else {
                contradictions = contradictions.checked_add(1_usize)?;
                continue;
            };
            entities.push(SketchEntityRecord {
                id: entity_id,
                content: SketchEntityContent::Native(SketchEntityKind::CoordinatePair),
                roles: Vec::new(),
                native_ref: Some(pair.id.clone()),
                source_offset: pair.source_offset,
            });
        }
        let (fixed, fixed_contradictions) = fixed_point_entities(label, &operation_fixed_points)?;
        contradictions = contradictions.checked_add(fixed_contradictions)?;
        entities.extend(fixed);
        if contradictions != 0 {
            losses.push(NxLossCode::SketchDesignUnprojected.note(format!(
                "Sketch '{}' omitted {contradictions} contradictory or duplicate point-graph record(s).",
                label.id
            )));
        }
        if entities.is_empty() {
            return None;
        }
        return Some(note_sketch(
            label,
            sketch_id.clone(),
            name,
            plane,
            entities,
            annotations,
            stream,
        ));
    }
    let mut groups_by_id =
        BTreeMap::<&str, Option<&crate::native::features::FeatureSketchPointGroup>>::new();
    for &group in &operation_groups {
        cadmpeg_core::decode::insert_unique(&mut groups_by_id, group.id.as_str(), group);
    }
    let mut point_uses_by_group =
        BTreeMap::<&str, Option<&crate::native::features::FeatureSketchPointUse>>::new();
    let mut contradictions = 0_usize;
    for &point_use in sources.point_uses {
        if point_use.operation_label != label.id {
            contradictions = contradictions.checked_add(1_usize)?;
            continue;
        }
        cadmpeg_core::decode::insert_unique(
            &mut point_uses_by_group,
            point_use.sketch_point_group.as_str(),
            point_use,
        );
    }
    let orphan_uses = point_uses_by_group
        .keys()
        .filter(|group| !groups_by_id.contains_key(*group))
        .count();
    contradictions = contradictions.checked_add(orphan_uses)?;
    let mut points_by_id =
        BTreeMap::<&str, Option<&crate::native::features::FeatureSketchPoint>>::new();
    for point in sources.points {
        cadmpeg_core::decode::insert_unique(&mut points_by_id, point.id.as_str(), point);
    }
    let mut scalars_by_id =
        BTreeMap::<&str, Option<&crate::native::features::FeaturePayloadScalar>>::new();
    for scalar in sources.payload_scalars {
        cadmpeg_core::decode::insert_unique(&mut scalars_by_id, scalar.id.as_str(), scalar);
    }
    let mut entities = Vec::new();
    for group in operation_groups {
        if groups_by_id
            .get(group.id.as_str())
            .copied()
            .flatten()
            .is_none()
        {
            contradictions = contradictions.checked_add(1_usize)?;
            continue;
        }
        let point_use = match point_uses_by_group.get(group.id.as_str()) {
            Some(Some(point_use)) => Some(*point_use),
            Some(None) => {
                contradictions = contradictions.checked_add(1_usize)?;
                continue;
            }
            None => None,
        };
        let Some(source_offset) =
            sketch_group_source_offset(label, group, point_use, &points_by_id, &scalars_by_id)
        else {
            contradictions = contradictions.checked_add(1_usize)?;
            continue;
        };
        let native_ref_source =
            point_use.map_or(group.id.as_str(), |point_use| point_use.id.as_str());
        let entity_key = point_use
            .map_or(group.id.as_str(), |point_use| point_use.id.as_str())
            .strip_prefix("nx:feature-history:sketch-point-use#")
            .or_else(|| {
                group
                    .id
                    .strip_prefix("nx:feature-history:sketch-point-group#")
            })
            .unwrap_or(group.id.as_str());
        let Some(entity_id) = sketch_entity_identity("point-", entity_key) else {
            contradictions = contradictions.checked_add(1_usize)?;
            continue;
        };
        entities.push(SketchEntityRecord {
            id: entity_id,
            content: SketchEntityContent::Native(SketchEntityKind::PointGroup),
            roles: Vec::new(),
            native_ref: Some(native_ref_source.to_owned()),
            source_offset,
        });
    }
    let (fixed, fixed_contradictions) = fixed_point_entities(label, &operation_fixed_points)?;
    contradictions = contradictions.checked_add(fixed_contradictions)?;
    entities.extend(fixed);
    if contradictions != 0 {
        losses.push(NxLossCode::SketchDesignUnprojected.note(format!(
            "Sketch '{}' omitted {contradictions} contradictory or duplicate point-graph record(s).",
            label.id
        )));
    }
    if entities.is_empty() {
        return None;
    }
    Some(note_sketch(
        label,
        sketch_id.clone(),
        name,
        plane,
        entities,
        annotations,
        stream,
    ))
}

fn note_sketch(
    label: &crate::native::features::FeatureOperationLabel,
    id: SketchId,
    name: Option<String>,
    plane: Option<cadmpeg_ir::design::construction::FrameValue>,
    mut entities: Vec<SketchEntityRecord>,
    annotations: &mut AnnotationBuilder,
    stream: &cadmpeg_ir::annotations::StreamHandle,
) -> SketchRecord {
    entities.sort_by(|first, second| {
        (first.source_offset, &first.id).cmp(&(second.source_offset, &second.id))
    });
    for entity in &entities {
        let (tag, exactness) = match &entity.content {
            SketchEntityContent::Native(SketchEntityKind::PointGroup) => {
                ("SKETCH_NATIVE_POINT_GROUP", Exactness::Derived)
            }
            SketchEntityContent::Native(SketchEntityKind::CoordinatePair) => {
                ("SKETCH_NATIVE_COORDINATE_PAIR", Exactness::ByteExact)
            }
            SketchEntityContent::Native(SketchEntityKind::FixedPoint) => {
                ("SKETCH_NATIVE_FIXED_POINT", Exactness::ByteExact)
            }
            SketchEntityContent::Solved(_) => ("SKETCH_MODEL_CURVE", Exactness::Derived),
        };
        annotations.note(&entity.id, stream, entity.source_offset, Some(tag));
        annotations.exactness(&entity.id, exactness);
    }
    annotations.note(&id, stream, label.source_offset, Some("SKETCH"));
    annotations.exactness(&id, Exactness::Derived);
    SketchRecord {
        id,
        name,
        plane,
        native_ref: label.id.clone(),
        entities,
        entities_unprojected: false,
        constraints: Vec::new(),
        constraint_list_decoded: false,
        unread_constraint_count: 0,
        frame: None,
    }
}

struct SketchSources<'a> {
    point_uses: &'a [&'a crate::native::features::FeatureSketchPointUse],
    point_groups: &'a [crate::native::features::FeatureSketchPointGroup],
    points: &'a [crate::native::features::FeatureSketchPoint],
    payload_scalars: &'a [crate::native::features::FeaturePayloadScalar],
    fixed_points: &'a [&'a crate::native::features::FeatureSketchFixedPoint],
    coordinate_pairs: &'a [&'a crate::native::features::FeaturePayloadScalarPair],
}

fn sketch_group_source_offset(
    label: &crate::native::features::FeatureOperationLabel,
    group: &crate::native::features::FeatureSketchPointGroup,
    point_use: Option<&crate::native::features::FeatureSketchPointUse>,
    points_by_id: &BTreeMap<&str, Option<&crate::native::features::FeatureSketchPoint>>,
    scalars_by_id: &BTreeMap<&str, Option<&crate::native::features::FeaturePayloadScalar>>,
) -> Option<u64> {
    if let Some(point_use) = point_use {
        return point_use
            .references
            .iter()
            .map(|reference| reference.source_offset)
            .min();
    }
    let mut minimum = None::<u64>;
    for point_id in &group.points {
        let point = points_by_id.get(point_id.as_str()).copied().flatten()?;
        if point.operation_label != label.id
            || point.name != group.name
            || point
                .coordinates
                .iter()
                .zip(group.coordinates)
                .any(|(first, second)| first.to_bits() != second.to_bits())
        {
            return None;
        }
        let [first, second] = point.scalar_fields.as_slice() else {
            return None;
        };
        for (scalar_id, coordinate) in [first, second].into_iter().zip(group.coordinates) {
            let scalar = scalars_by_id.get(scalar_id.as_str()).copied().flatten()?;
            if scalar.operation_label != label.id
                || scalar.scalar.value().get().to_bits() != coordinate.to_bits()
            {
                return None;
            }
            minimum = Some(minimum.map_or(scalar.source_offset, |current| {
                current.min(scalar.source_offset)
            }));
        }
    }
    minimum
}

fn sketch_entity_identity(prefix: &str, key: &str) -> Option<SketchEntityId> {
    IdScope::native(cadmpeg_ir::identity_component!("feature-history")).try_id(
        &cadmpeg_ir::identity_component!("sketch-entity"),
        format!("{prefix}{key}"),
    )
}

fn sketch_constraint_identity(key: &str) -> Option<SketchConstraintId> {
    IdScope::native(cadmpeg_ir::identity_component!("feature-history")).try_id(
        &cadmpeg_ir::identity_component!("sketch-constraint"),
        format!("model-{key}"),
    )
}

fn fixed_point_entities(
    label: &crate::native::features::FeatureOperationLabel,
    points: &[&crate::native::features::FeatureSketchFixedPoint],
) -> Option<(Vec<SketchEntityRecord>, usize)> {
    let mut point_ids = BTreeSet::new();
    let mut entity_keys = BTreeSet::new();
    let mut entities = Vec::new();
    let mut contradictions = 0_usize;
    for point in points {
        if point.operation_label != label.id || !point_ids.insert(point.id.as_str()) {
            contradictions = contradictions.checked_add(1_usize)?;
            continue;
        }
        let point_key = point
            .id
            .rsplit_once('#')
            .map_or(point.id.as_str(), |(_, key)| key);
        if point_key.is_empty()
            || point_key.chars().any(char::is_whitespace)
            || !entity_keys.insert(point_key)
        {
            contradictions = contradictions.checked_add(1_usize)?;
            continue;
        }
        let Some(entity_id) = sketch_entity_identity("fixed-point-", point_key) else {
            contradictions = contradictions.checked_add(1_usize)?;
            continue;
        };
        entities.push(SketchEntityRecord {
            id: entity_id,
            content: SketchEntityContent::Native(SketchEntityKind::FixedPoint),
            roles: Vec::new(),
            native_ref: Some(point.id.clone()),
            source_offset: point.source_offset,
        });
    }
    Some((entities, contradictions))
}

struct SegmentBindingBodyIndexes<'a> {
    by_object: BTreeMap<u32, Vec<BodyId>>,
    by_binding: BTreeMap<&'a str, Vec<BodyId>>,
}

fn segment_binding_body_indexes<'a>(
    ir: &CadIr,
    bindings: &'a [crate::native::segments::SegmentBodyBinding],
) -> Result<SegmentBindingBodyIndexes<'a>, CodecError> {
    let mut by_object = BTreeMap::<u32, Vec<BodyId>>::new();
    let mut by_binding = BTreeMap::<&str, Vec<BodyId>>::new();
    for binding in bindings {
        let (prefix, prefix_len) = stream_prefix(binding.stream_ordinal, false)?;
        let mut stream_bodies = Vec::new();

        for body in ir.geometry.bodies.iter().filter(|body| {
            body.id
                .as_str()
                .as_bytes()
                .starts_with(&prefix[..prefix_len])
        }) {
            if stream_bodies.contains(&body.id) {
                continue;
            }

            stream_bodies.push(body.id.clone());
        }
        for identity in [binding.body_object_index, binding.body_alias_object_index] {
            for body in &stream_bodies {
                if by_object
                    .get(&identity)
                    .is_some_and(|bodies| bodies.contains(body))
                {
                    continue;
                }
                let body = body.clone();
                by_object.entry(identity).or_default().push(body);
            }
        }

        by_binding.insert(binding.id.as_str(), stream_bodies);
    }
    Ok(SegmentBindingBodyIndexes {
        by_object,
        by_binding,
    })
}

fn stream_prefix(ordinal: u32, body_marker: bool) -> Result<([u8; 20], usize), CodecError> {
    let mut decimal = [0u8; 10];
    let mut digit_count: usize = 0;
    let mut ordinal: u32 = ordinal;
    loop {
        let rem = ordinal
            .checked_rem(10_u32)
            .ok_or_else(|| CodecError::malformed("NX stream ordinal decimal digit overflow"))?;
        let digit =
            b'0'.checked_add(u8::try_from(rem).map_err(|_| {
                CodecError::malformed("NX stream ordinal decimal digit exceeds u8")
            })?)
            .ok_or_else(|| CodecError::malformed("NX stream ordinal decimal digit overflow"))?;
        let slot = decimal
            .get_mut(digit_count)
            .ok_or_else(|| CodecError::malformed("NX stream ordinal exceeds 10 decimal digits"))?;
        *slot = digit;
        digit_count = digit_count
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("NX stream ordinal digit count overflow"))?;
        ordinal = ordinal
            .checked_div(10_u32)
            .ok_or_else(|| CodecError::malformed("NX stream ordinal division overflow"))?;
        if ordinal == 0 {
            break;
        }
    }
    let mut prefix = [0u8; 20];
    let header = prefix
        .get_mut(..4)
        .ok_or_else(|| CodecError::malformed("NX stream prefix buffer too short"))?;
    header.copy_from_slice(b"nx:s");
    let digits = decimal
        .get(..digit_count)
        .ok_or_else(|| CodecError::malformed("NX stream ordinal digit slice out of bounds"))?;
    for (index, digit) in digits.iter().rev().enumerate() {
        let target = 4_usize
            .checked_add(index)
            .and_then(|at| prefix.get_mut(at))
            .ok_or_else(|| CodecError::malformed("NX stream prefix index out of bounds"))?;
        *target = *digit;
    }
    let suffix = if body_marker {
        b":body#".as_slice()
    } else {
        b":".as_slice()
    };
    let suffix_start = 4_usize
        .checked_add(digit_count)
        .ok_or_else(|| CodecError::malformed("NX stream prefix suffix start overflow"))?;
    let prefix_len = suffix_start
        .checked_add(suffix.len())
        .ok_or_else(|| CodecError::malformed("NX stream prefix length overflow"))?;
    cadmpeg_core::bytes::overwrite(&mut prefix, suffix_start, suffix).map_err(
        |error| match error {
            cadmpeg_core::bytes::RangeError::Truncated => {
                CodecError::malformed("NX stream prefix suffix out of bounds")
            }
            _ => CodecError::malformed("NX stream prefix length overflow"),
        },
    )?;
    Ok((prefix, prefix_len))
}

fn operation_record<'a>(
    operation_label: &str,
    records: &'a [crate::native::features::operation_record::FeatureOperationRecord],
) -> Option<&'a crate::native::features::operation_record::FeatureOperationRecord> {
    crate::om::unique_candidate(
        records
            .iter()
            .filter(|record| record.operation_label == operation_label),
    )
}

fn linked_face_tables(
    record: &crate::native::features::operation_record::FeatureOperationRecord,
) -> Option<crate::om::linked_face::CacheTables<'_>> {
    record
        .linked_face_payload
        .as_ref()
        .and_then(crate::om::linked_face::LinkedFacePayload::tables)
        .filter(|[body, face, _]| body[1] == "Body" && face[1] == "Face")
}

fn wave_source(
    record: &crate::native::features::operation_record::FeatureOperationRecord,
) -> Option<WaveSource> {
    let [_, face, _] = linked_face_tables(record)?;
    Some(WaveSource {
        face: face[5].to_owned(),
    })
}

fn block_size(dimensions: &crate::native::features::FeatureBlockDimensions) -> Option<BlockSize> {
    let [length, width, height] = dimensions
        .dimensions
        .each_ref()
        .map(|dimension| cadmpeg_ir::scalar::PositiveLength::new(dimension.value.get()));
    Some(BlockSize {
        values: [length?, width?, height?],
        expressions: dimensions
            .dimensions
            .each_ref()
            .map(|dimension| dimension.expression.clone()),
    })
}

fn is_inert_common_frame<O>(frame: &crate::om::common_frame::CommonFrame<O>) -> bool {
    frame.legacy_inactive_modules() == Some(false)
        && frame.modifies_parasolid_data() == Some(false)
        && frame.split_tracking_data() == [0, 0]
        && frame.group_count() == 0
}

fn related_operations(features: &crate::native::model::FeatureRecords) -> BTreeSet<&str> {
    let mut related = BTreeSet::new();
    features.visit_operation_records(|label, _, _| {
        related.insert(label);
    });
    related.extend(
        features
            .feature_operation_body_writes
            .iter()
            .filter_map(|write| write.operation_label.as_deref()),
    );
    for uses in [
        features
            .feature_datum_csys_block_uses
            .iter()
            .map(|block_use| block_use.input_operation_label.as_str())
            .collect::<Vec<_>>(),
        features
            .feature_datum_plane_block_uses
            .iter()
            .map(|block_use| block_use.input_operation_label.as_str())
            .collect(),
        features
            .feature_sketch_datum_csys_dependencies
            .iter()
            .map(|dependency| dependency.datum_csys_operation_label.as_str())
            .collect(),
        features
            .feature_datum_plane_csys_identity_uses
            .iter()
            .flat_map(|identity_use| {
                [
                    identity_use.datum_plane_operation_label.as_str(),
                    identity_use.datum_csys_operation_label.as_str(),
                ]
            })
            .collect(),
        features
            .feature_simple_hole_construction_groups
            .iter()
            .flat_map(|group| group.members.iter())
            .map(|member| member.operation_label.as_str())
            .collect(),
        features
            .feature_operation_labels
            .iter()
            .filter(|label| label.stable_identity.is_some())
            .map(|label| label.id.as_str())
            .collect(),
    ] {
        related.extend(uses);
    }
    let framed = features
        .feature_operation_common_frames
        .iter()
        .filter(|frame| !is_inert_common_frame(&frame.frame))
        .map(|frame| frame.operation_record.as_str())
        .collect::<BTreeSet<_>>();
    related.extend(
        features
            .feature_operation_records
            .iter()
            .filter(|record| {
                framed.contains(record.id.as_str())
                    || linked_face_tables(record).is_some()
                    || record
                        .core
                        .as_ref()
                        .and_then(crate::om::operation_core::OperationCore::boolean_property)
                        .is_some()
            })
            .map(|record| record.operation_label.as_str()),
    );
    related
}

fn projects_neutral_feature(label: &str) -> bool {
    label != "Container"
}

/// The sketches that a profile can lie on.
struct ProfileSketches<'a> {
    /// The id of each sketch, by the offset of its label.
    ids: &'a BTreeMap<u64, SketchId>,
    /// The id of each sketch curve, by its object id. `None` where two have one.
    curves: &'a BTreeMap<u32, Option<SketchEntityId>>,
    /// What each sketch holds, by the offset of its label.
    resolved: &'a BTreeMap<u64, crate::om::model_objects::ResolvedSketch>,
}

fn extrude_definition(
    construction_profile: Option<&str>,
    structured_construction: Option<&str>,
    new_body: bool,
    output_kinds: &[cadmpeg_ir::topology::BodyKind],
    resolved: Option<&crate::om::feature_constructions::ResolvedExtrude>,
    sketches: &ProfileSketches<'_>,
) -> Extrude {
    let profile = match (construction_profile, structured_construction) {
        (Some(construction), None) | (None, Some(construction)) => Some(construction.to_owned()),
        _ => None,
    };
    let form = cadmpeg_ir::design::options::BodyForm::of_kinds(output_kinds.iter().copied());
    let sketch_offset = resolved.and_then(|r| r.sketch_label_offset);
    let sketch = sketch_offset.and_then(|off| sketches.ids.get(&off).cloned());
    let sketch_len = sketch_offset
        .and_then(|off| sketches.resolved.get(&off))
        .map(|sketch| sketch.entities.len());
    let curve = |object: &u32| sketches.curves.get(object).cloned().flatten();
    let curves = resolved
        .and_then(|r| r.curves.iter().map(curve).collect::<Option<Vec<_>>>())
        .map(distinct)
        .filter(|curves| sketch_len.is_none_or(|len| curves.len() < len))
        .unwrap_or_default();
    let sides = resolved
        .into_iter()
        .flat_map(|r| &r.sides)
        .filter_map(|(label, object)| Some((*label, curve(object)?)))
        .collect();
    Extrude {
        profile,
        sketch,
        direction: resolved.and_then(|r| r.direction),
        limits: resolved.and_then(|r| r.limits.clone()),
        boolean: resolved.and_then(|r| r.boolean),
        new_body,
        form,
        curves,
        sides,
        ..Extrude::default()
    }
}

/// The first of each group of equal values, in order.
fn distinct(values: Vec<SketchEntityId>) -> Vec<SketchEntityId> {
    let mut seen = BTreeSet::new();
    values
        .into_iter()
        .filter(|value| seen.insert(value.clone()))
        .collect()
}

fn extrude_makes_new_body(
    history: &BodyWriterHistory,
    native_primary_body: Option<u32>,
    offset_store_primary_body: Option<&str>,
    outputs: &[BodyId],
    output_kinds: &[cadmpeg_ir::topology::BodyKind],
) -> bool {
    (native_primary_body.is_some() || offset_store_primary_body.is_some())
        && history.makes_new(native_primary_body, offset_store_primary_body, outputs)
        && matches!(
            output_kinds,
            [cadmpeg_ir::topology::BodyKind::Solid | cadmpeg_ir::topology::BodyKind::Sheet]
        )
}

pub(super) fn boolean_operation_definition(
    operation: &crate::native::features::FeatureBooleanOperation,
    body_alias_roots: &BTreeMap<u32, u32>,
    offset_store_resolution: &BooleanOffsetStoreResolution,
    bodies_by_object_index: &BTreeMap<u32, Vec<BodyId>>,
) -> Definition {
    let empty_offset_store_body_blocks = BTreeMap::new();
    let native_target = format!("nx:om-object-index#{}", operation.target.token.value());
    let native_tools =
        selection_indices_native(operation.tools.iter().map(|token| token.token.value()));
    let offset_store_body_blocks = match offset_store_resolution {
        BooleanOffsetStoreResolution::Unresolved => None,
        BooleanOffsetStoreResolution::None => Some(&empty_offset_store_body_blocks),
        BooleanOffsetStoreResolution::Complete(blocks) => Some(blocks),
    };
    let (target, tools) = match offset_store_body_blocks {
        None => (
            BodyOperand::Native(native_target),
            BodyOperand::Native(native_tools),
        ),
        Some(offset_store_body_blocks) => {
            let mut tool_indices = Vec::new();
            for tool in &operation.tools {
                tool_indices.push(tool.token.value());
            }
            atomic_disjoint_body_selections(
                feature_body_selection_with_offset_blocks(
                    &[operation.target.token.value()],
                    body_alias_roots,
                    offset_store_body_blocks,
                    bodies_by_object_index,
                    native_target,
                ),
                feature_body_selection_with_offset_blocks(
                    &tool_indices,
                    body_alias_roots,
                    offset_store_body_blocks,
                    bodies_by_object_index,
                    native_tools,
                ),
            )
        }
    };
    Definition::Combine {
        kind: operation.kind,
        target,
        tools,
    }
}

#[derive(Clone, Copy)]
enum DeleteBodyField<'a> {
    Native(u32),
    OffsetStore {
        object_index: u32,
        data_block: &'a str,
    },
}

fn delete_body_definition(
    field: DeleteBodyField<'_>,
    body_alias_roots: &BTreeMap<u32, u32>,
    bodies_by_object_index: &BTreeMap<u32, Vec<BodyId>>,
) -> Definition {
    let bodies = match field {
        DeleteBodyField::Native(body) => match feature_body_selection(
            &[body],
            body_alias_roots,
            bodies_by_object_index,
            format!("nx:om-object-index#{body}"),
        ) {
            FeatureBodySelection::Native(native) => {
                BodyOperand::local(vec![format!("nx:om-body-object#{body}")], native)
            }
            selection => selection.into_operand(),
        },
        DeleteBodyField::OffsetStore {
            object_index,
            data_block,
        } => BodyOperand::local(
            vec![data_block.to_owned()],
            format!("nx:om-object-index#{object_index}"),
        ),
    };
    Definition::DeleteBody { bodies }
}

fn extract_body_definition(
    body_object_index: Option<u32>,
    offset_store_bodies: &[(u32, String)],
    body_alias_roots: &BTreeMap<u32, u32>,
    bodies_by_object_index: &BTreeMap<u32, Vec<BodyId>>,
) -> Definition {
    let source = if let Some(body) = body_object_index {
        feature_body_selection(
            &[body],
            body_alias_roots,
            bodies_by_object_index,
            format!("nx:om-object-index#{body}"),
        )
        .into_operand()
    } else if let [(object_index, data_block)] = offset_store_bodies {
        BodyOperand::local(
            vec![data_block.clone()],
            format!("nx:om-object-index#{object_index}"),
        )
    } else {
        BodyOperand::Unread
    };
    Definition::ExtractBody { source }
}

fn all_distinct<T: Ord>(items: impl IntoIterator<Item = T>) -> bool {
    let mut seen = BTreeSet::new();
    items.into_iter().all(|item| seen.insert(item))
}

fn operand_blocks_in_store<'a>(
    main_object_index: u32,
    main_block: &str,
    operands: &[&'a crate::native::features::FeatureOperationBodyOperand],
) -> Option<Vec<&'a str>> {
    let store = crate::container::OffsetBlockId::store(main_block)?;
    let blocks: Vec<&str> = operands
        .iter()
        .map(|operand| {
            let block = operand.operand_data_block.as_deref()?;
            (operand.body_object_index == main_object_index
                && crate::container::OffsetBlockId::store(block) == Some(store))
            .then_some(block)
        })
        .collect::<Option<_>>()?;
    all_distinct(std::iter::once(main_block).chain(blocks.iter().copied())).then_some(blocks)
}

fn offset_store_trim_body_definition(
    offset_store_bodies: &[(u32, String)],
    operands: &[&crate::native::features::FeatureOperationBodyOperand],
) -> Option<Definition> {
    let [(object_index, data_block)] = offset_store_bodies else {
        return None;
    };
    let indices = operands.iter().map(|operand| operand.operand.atom.value());
    let tools = if operands.is_empty() {
        BodyOperand::Unread
    } else {
        let native = selection_indices_native(indices.clone());
        match operand_blocks_in_store(*object_index, data_block, operands)
            .filter(|_| all_distinct(std::iter::once(*object_index).chain(indices)))
        {
            Some(blocks) => {
                BodyOperand::local(blocks.into_iter().map(str::to_owned).collect(), native)
            }
            None => BodyOperand::Native(native),
        }
    };
    Some(Definition::TrimBody {
        target: BodyOperand::local(
            vec![data_block.clone()],
            format!("nx:om-object-index#{object_index}"),
        ),
        tools,
    })
}

fn sew_body_definition(
    primary_segment_body_object_index: Option<u32>,
    offset_store_bodies: &[(u32, String)],
    operands: &[&crate::native::features::FeatureOperationBodyOperand],
    body_alias_roots: &BTreeMap<u32, u32>,
    bodies_by_object_index: &BTreeMap<u32, Vec<BodyId>>,
) -> Option<Definition> {
    if operands.is_empty() {
        return None;
    }
    let primary_offset_store_body = match offset_store_bodies {
        [(object_index, data_block)] => Some((*object_index, data_block.as_str())),
        _ => None,
    };
    let primary_body_object_index = primary_segment_body_object_index
        .or_else(|| primary_offset_store_body.map(|(object_index, _)| object_index))?;
    let indices = std::iter::once(primary_body_object_index)
        .chain(operands.iter().map(|operand| operand.operand.atom.value()));
    let native = selection_indices_native(indices.clone());
    let mut object_indices = Vec::new();
    for index in indices {
        object_indices.push(index);
    }
    let bodies = if primary_segment_body_object_index.is_some() {
        if operands
            .iter()
            .all(|operand| !operand.segment_body_bindings.is_empty())
        {
            feature_body_set_selection(
                &object_indices,
                body_alias_roots,
                bodies_by_object_index,
                native,
            )
        } else {
            BodyOperand::Native(native)
        }
    } else if let Some((primary_object_index, primary_data_block)) = primary_offset_store_body {
        match operand_blocks_in_store(primary_object_index, primary_data_block, operands) {
            Some(blocks) => BodyOperand::local(
                std::iter::once(primary_data_block)
                    .chain(blocks)
                    .map(str::to_owned)
                    .collect(),
                native,
            ),
            None => BodyOperand::Native(native),
        }
    } else {
        BodyOperand::Native(native)
    };
    bodies
        .known()
        .is_none_or(|count| count >= 2)
        .then_some(Definition::Sew { bodies })
}

fn trim_body_definition(
    target_object_index: u32,
    operands: &[&crate::native::features::FeatureOperationBodyOperand],
    body_alias_roots: &BTreeMap<u32, u32>,
    bodies_by_object_index: &BTreeMap<u32, Vec<BodyId>>,
) -> Definition {
    let native_target = format!("nx:om-object-index#{target_object_index}");
    if operands.is_empty() {
        return Definition::TrimBody {
            target: feature_body_selection(
                &[target_object_index],
                body_alias_roots,
                bodies_by_object_index,
                native_target,
            )
            .into_operand(),
            tools: BodyOperand::Unread,
        };
    }
    let native_tools =
        selection_indices_native(operands.iter().map(|operand| operand.operand.atom.value()));
    let mut tool_object_indices = Vec::new();
    for operand in operands {
        tool_object_indices.push(operand.operand.atom.value());
    }
    if operands.iter().any(|operand| {
        operand.operand_data_block.is_some() || operand.segment_body_bindings.is_empty()
    }) {
        return Definition::TrimBody {
            target: BodyOperand::Native(native_target),
            tools: BodyOperand::Native(native_tools),
        };
    }
    let (target, tools) = atomic_disjoint_body_selections(
        feature_body_selection(
            &[target_object_index],
            body_alias_roots,
            bodies_by_object_index,
            native_target,
        ),
        feature_body_selection(
            &tool_object_indices,
            body_alias_roots,
            bodies_by_object_index,
            native_tools,
        ),
    );
    Definition::TrimBody { target, tools }
}

fn feature_body_outputs(
    object_index: u32,
    segment_bindings: &[crate::native::segments::SegmentBodyBinding],
    bodies_by_object_index: &BTreeMap<u32, Vec<BodyId>>,
) -> Vec<BodyId> {
    if crate::native::segments::unique_segment_body_binding(object_index, segment_bindings)
        .is_none()
    {
        return Vec::new();
    }
    let Some([body]) = bodies_by_object_index.get(&object_index).map(Vec::as_slice) else {
        return Vec::new();
    };

    vec![body.clone()]
}

fn merge_operation_body_outputs<'a>(
    outputs: &mut BTreeMap<&'a str, Option<BodyId>>,
    candidates: impl IntoIterator<Item = (&'a str, BodyId)>,
) {
    for (write, body) in candidates {
        insert_consistent(outputs, write, body);
    }
}

fn operation_body_identity_outputs<'a>(
    uses: &'a [crate::native::features::FeatureOperationBodyIdentitySegmentUse],
    bodies_by_segment_binding: &'a BTreeMap<&str, Vec<BodyId>>,
) -> impl Iterator<Item = (&'a str, BodyId)> {
    uses.iter().filter_map(|use_| {
        let bodies = bodies_by_segment_binding.get(use_.segment_body_binding.as_str())?;
        let [body] = bodies.as_slice() else {
            return None;
        };
        Some((use_.operation_body_write.as_str(), body.clone()))
    })
}

fn operation_body_group_partition_outputs_by_write<'a>(
    writes: &'a [crate::native::features::FeatureOperationBodyWrite],
    uses: &[crate::native::features::FeatureBodyWriteGroupPartitionUse],
    bodies: &[cadmpeg_ir::topology::Body],
) -> Result<BTreeMap<&'a str, BodyId>, CodecError> {
    let mut partitions_by_identity = BTreeMap::<u8, Option<u32>>::new();
    for use_ in uses {
        insert_consistent(
            &mut partitions_by_identity,
            use_.body_identity,
            use_.partition_stream_ordinal,
        );
    }
    let mut unique_bodies = BTreeMap::new();
    for (identity, partition) in partitions_by_identity {
        let Some(partition) = partition else {
            continue;
        };
        let (prefix, prefix_len) = stream_prefix(partition, true)?;

        let Some(body) = crate::om::unique_candidate(bodies.iter().filter(|body| {
            body.id
                .as_str()
                .as_bytes()
                .starts_with(&prefix[..prefix_len])
        })) else {
            continue;
        };

        unique_bodies.insert(identity, body.id.clone());
    }
    let mut outputs = BTreeMap::new();
    for write in writes {
        if let Some(body) = unique_bodies.get(&write.frame.body_identity()) {
            outputs.insert(write.id.as_str(), body.clone());
        }
    }
    Ok(outputs)
}

fn complete_operation_body_image_outputs(
    writes: &[&crate::native::features::FeatureOperationBodyWrite],
    outputs_by_write: &BTreeMap<&str, BodyId>,
) -> Vec<BodyId> {
    let mut outputs = Vec::new();
    for write in writes {
        let Some(body) = outputs_by_write.get(write.id.as_str()) else {
            return Vec::new();
        };

        if outputs.contains(body) {
            return Vec::new();
        }

        outputs.push(body.clone());
    }
    outputs
}

fn body_writes_match_boolean_target(
    writes: &[&crate::native::features::FeatureOperationBodyWrite],
    boolean: Option<&crate::native::features::FeatureBooleanOperation>,
) -> bool {
    let Some(boolean) = boolean else {
        return true;
    };
    if writes.is_empty() {
        return true;
    }
    let [write] = writes else {
        return false;
    };
    write.frame.body_image().value() == boolean.target.token.value()
        && !boolean
            .tools
            .iter()
            .any(|token| token.token.value() == write.frame.body_image().value())
}

#[cfg(test)]
mod tests;
