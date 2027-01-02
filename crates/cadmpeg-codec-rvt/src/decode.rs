// SPDX-License-Identifier: Apache-2.0
//! Autodesk Revit document decode entry point orchestrating all modules into
//! one neutral [`CadIr`] with zero duplicate geometry, placements, or owners.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_container::compound::ledger::StreamLedger;
use cadmpeg_container::compound::{CompoundEntry, CompoundSnapshot};
use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::ProductDefinitionKind;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::{CadIr, ExternalDocument, SourceFidelity, SourceMeta};

use crate::basic_file_info::BasicFileInfo;
use crate::building;
use crate::container::{
    self, insert_attribute, read_bounded_stream, CONTENTS, FORMATS_PREFIX, GLOBAL_PREFIX,
    PARTITIONS_PREFIX, PART_ATOM, PROJECT_INFORMATION, REVIT_PREVIEW, TRANSMISSION_DATA,
};
use crate::dialect::{self, DocumentKind};
use crate::dispatch::DispatchTable;
use crate::document::{DocumentOutputs, RevitDocument};
use crate::geometry::{ElementGeometry, GeometryStats};
use crate::ids::{self, DocKey};
use crate::looks;
use crate::looks::resolve::{resolve_face_material, FaceMaterialQuery};
use crate::loss::RvtLossCode;
use crate::metadata::{
    self, PartAtomMetadata, TransmissionMetadata, MAX_PART_ATOM_BYTES, MAX_TRANSMISSION_DATA_BYTES,
};
use crate::model::RvtModel;
use crate::params;
use crate::preview::{self, MAX_PREVIEW_BYTES};
use crate::release;
use crate::release::archive::{self, MAX_CONTENTS_BYTES};
use crate::structure::{emit_structure, StructureInputs};
use crate::views;

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
) -> Result<Decoded, CodecError> {
    let snapshot = container::open(ctx, root)?;
    let mut ledger = StreamLedger::default();
    ledger.inventory_damaged(&snapshot, "rvt", &cadmpeg_ir::stream_name!("rvt:"))?;
    let mut losses = container::deviation_losses(&snapshot, |id| ledger.failure(id).is_some())
        .collect::<Vec<_>>();
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let mut declared: Vec<(NonBlankString, String)> = Vec::new();

    let basic_info = container::read_basic_file_info(ctx, &snapshot, &mut losses)?;
    let kind = container::classify_kind(&snapshot, basic_info.as_ref());
    let release_year = basic_info.as_ref().and_then(|info| {
        info.release_year.or_else(|| {
            info.format_year
                .as_deref()
                .and_then(|y| y.parse::<u32>().ok())
        })
    });

    let has_project_info = snapshot.stream(PROJECT_INFORMATION).is_some();
    let has_part_atom = snapshot.stream(PART_ATOM).is_some();
    if let Some((declared_ext, detected_kind)) = release::extension_mismatch(
        basic_info
            .as_ref()
            .and_then(|i| i.last_save_path.as_deref()),
        has_project_info,
        has_part_atom,
    ) {
        losses.push(RvtLossCode::ExtensionMismatch.note(format!(
            "saved path extension ({declared_ext}) disagrees with detected document kind ({detected_kind})"
        )));
    }
    if basic_info
        .as_ref()
        .is_some_and(BasicFileInfo::is_foreign_writer)
    {
        losses.push(
            RvtLossCode::ContainerNoncanonical
                .note("document metadata names a writer application other than Autodesk Revit"),
        );
    }

    insert_attribute(
        &mut attributes,
        cadmpeg_core::nonblank_const!("rvt.document_kind"),
        kind.as_str().to_owned(),
    );
    if let Some(info) = &basic_info {
        record_basic_file_info(info, &mut attributes, &mut declared);
    }

    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let mut source_fidelity = SourceFidelity::for_root(root);
    let mut given_up: Vec<GivenUpPart> = Vec::new();

    if !ctx.container_only() {
        if let Err(error) = ctx.run_part(|| {
            read_part_atom_or_project_info(ctx, &snapshot, kind, &mut attributes, &mut losses)
        })? {
            let stream_name = match kind {
                DocumentKind::Project => PROJECT_INFORMATION,
                DocumentKind::Family => PART_ATOM,
            };
            let part = Part::at("rvt", "stream", 0, &[], [ArenaClass::Model])
                .named(stream_name)
                .digest_only();
            given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
            losses.push(
                RvtLossCode::PartAtomUnreadable
                    .note(format!("`{stream_name}` failed and was skipped")),
            );
        }
        let transmission = match ctx
            .run_part(|| read_transmission_data(ctx, &snapshot, &mut attributes, &mut losses))?
        {
            Ok(tx) => tx,
            Err(error) => {
                let part = Part::at("rvt", "stream", 0, &[], [ArenaClass::Model])
                    .named(TRANSMISSION_DATA)
                    .digest_only();
                given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                losses.push(
                    RvtLossCode::TransmissionDataUnreadable
                        .note("`TransmissionData` failed and was skipped"),
                );
                None
            }
        };
        if let Err(error) =
            ctx.run_part(|| read_contents_metadata(ctx, &snapshot, &mut attributes, &mut losses))?
        {
            let part = Part::at("rvt", "stream", 0, &[], [ArenaClass::Model])
                .named(CONTENTS)
                .digest_only();
            given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
            losses.push(RvtLossCode::ContentsUnreadable.note("`Contents` failed and was skipped"));
        }

        let mut decoded_model = false;
        if ctx.depth().scope().holds(ArenaClass::Model) {
            if let Err(error) = ctx
                .run_part(|| read_preview(ctx, &snapshot, &mut attributes, &mut ir, &mut losses))?
            {
                let part = Part::at("rvt", "stream", 0, &[], [ArenaClass::Model])
                    .named(REVIT_PREVIEW)
                    .digest_only();
                given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                losses.push(
                    RvtLossCode::PreviewUnreadable.note("`RevitPreview4.0` failed and was skipped"),
                );
            }
            if let Some(mut doc) = RevitDocument::open(
                ctx,
                &snapshot,
                basic_info.as_ref(),
                release_year,
                &mut losses,
                &mut given_up,
            )? {
                let root_id = ids::root_definition_id();
                if let Some(root_def) =
                    ir.state_root_definition(ctx, root_id, ExternalDocument::default())?
                {
                    root_def.kind = Some(match kind {
                        DocumentKind::Project => ProductDefinitionKind::Assembly,
                        DocumentKind::Family => ProductDefinitionKind::Part,
                    });
                }

                let dispatch = DispatchTable::default_table();
                let DocumentOutputs {
                    model,
                    placement,
                    building,
                    views: views_data,
                    families,
                    settings_omitted,
                    elem_geoms,
                    geom_stats,
                } = doc.read_all(
                    ctx,
                    &snapshot,
                    &dispatch,
                    kind == DocumentKind::Family,
                    crate::document::ReadSink {
                        ir: &mut ir,
                        losses: &mut losses,
                        given_up: &mut given_up,
                    },
                )?;
                record_release_metadata(&doc, &mut attributes);
                record_geometry_summary(&geom_stats, &mut attributes);
                record_model_summary(&model, &settings_omitted, &mut attributes, &mut losses);
                drop(settings_omitted);

                // 1. Building element defs, compound layer attrs, derived bodies
                //    (only when no saved ch-103 shape exists).
                let extra_placements = building::emit_ir(
                    &building,
                    &model,
                    &elem_geoms,
                    &mut ir,
                    &mut annotations,
                    &mut losses,
                );
                drop(building);

                // 2. Single document placement tree owning every occurrence,
                //    symbol definition, own-geom instance, group, assembly,
                //    beam system, truss, link, level layer, and workset layer.
                emit_structure(
                    ctx,
                    &StructureInputs {
                        kind,
                        model: &model,
                        placement: &placement,
                        elem_geoms: &elem_geoms,
                        extra_placements: &extra_placements,
                        transmission: transmission.as_ref(),
                    },
                    &mut ir,
                    &mut losses,
                )?;
                drop(extra_placements);

                // 3. Family design history (parameters, sketches, constraints,
                //    form features, configurations) — zero duplicate solids.
                // discarded-value: stats are written onto `attributes` inside `emit_all`.
                let _ = families.emit_all(ctx, kind, &mut ir, &mut attributes, &mut losses)?;

                // 4. Parameters, units, categories, graphic styles, keynotes,
                //    phase filters, export settings, and Extensible Storage.
                let mut arenas = params::emit::NativeArenas::default();
                params::emit::emit_params_ir(
                    ctx,
                    &model,
                    &doc.es_catalog,
                    &mut ir,
                    &mut arenas,
                    &mut losses,
                )?;

                // 5. Materials, physical property sets, appearance assets, and
                //    face/mesh material resolution bound onto emitted geometry.
                let (mats, psets, assets) =
                    looks::emit::emit_looks_ir(ctx, &model, &mut ir, &mut losses)?;
                arenas.materials = mats;
                arenas.property_sets = psets;
                arenas.appearance_assets = assets;
                bind_face_and_mesh_materials(&model, &elem_geoms, &mut ir);
                flush_native_arenas(token, arenas, &mut ir, &mut losses);

                // 6. Views, sheets, viewports, schedules, grids, annotations,
                //    imports, and embedded raster media (zero model solids).
                views::emit(
                    ctx,
                    &views::ViewEmitInputs {
                        model: &model,
                        views: &views_data,
                        placement: &placement,
                        elem_geoms: &elem_geoms,
                    },
                    &mut attributes,
                    &mut ir,
                    &mut losses,
                )?;
                drop(views_data);
                drop(placement);
                drop(elem_geoms);
                drop(model);
                drop(doc);

                sort_and_dedup_ir(&mut ir);
                source_fidelity = SourceFidelity::with_annotations(
                    annotations.build(),
                    cadmpeg_ir::hash::digest::Sha256Digest::digest(root.window()),
                );
                decoded_model = true;
            } else if !ir.model.assets.is_empty() {
                // discarded-value: stating the root definition on `ir` is the whole effect
                let _ = ir.state_root_definition(
                    ctx,
                    ids::root_definition_id(),
                    ExternalDocument::default(),
                )?;
            }
        }
        if decoded_model {
            record_stream_counts(&snapshot, &mut attributes);
        } else {
            record_pending_streams(&snapshot, &mut attributes, &mut losses)?;
        }
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(kind, declared),
        attributes,
    ));
    if ctx.replaced_text() {
        losses.push(RvtLossCode::TextReplaced.note(
            "a stored string holds a UTF-16 code unit that does not decode; U+FFFD stands for it",
        ));
    }
    let mut body = DecodeBody::new(DecodeTransfer::at(
        ctx.depth(),
        ir.has_transferred_geometry(),
    ));
    body.losses = losses;
    given_up.extend(ledger.give_ups(ctx, false)?);
    GivenUpPart::commit_all(
        given_up,
        ctx,
        &mut ir,
        &mut source_fidelity,
        &mut body.losses,
    )?;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn bind_face_and_mesh_materials(
    model: &RvtModel,
    elem_geoms: &BTreeMap<u64, ElementGeometry>,
    ir: &mut CadIr,
) {
    let emitted_appearances: std::collections::BTreeSet<_> =
        ir.model.appearances.iter().map(|a| a.id.clone()).collect();
    if emitted_appearances.is_empty() {
        return;
    }

    for (&elem_id, eg) in elem_geoms {
        let mut part = 0_u32;
        let elem = model.elements.get(&elem_id);
        for (face_id, fm) in &eg.face_materials {
            let solid_face_material = fm
                .render_style_id
                .filter(|&v| v > 0)
                .and_then(|v| u64::try_from(v).ok());
            let resolved = resolve_face_material(
                model,
                FaceMaterialQuery {
                    element_id: elem_id,
                    type_id: elem.and_then(|e| e.type_id),
                    category_id: fm.category_id.or_else(|| elem.and_then(|e| e.category_id)),
                    geom_tag: None,
                    layer_index: None,
                    painted_face_material: None,
                    solid_face_material,
                    instance_material_override: None,
                },
            );
            let Some(res) = resolved else {
                continue;
            };
            let app_id = ids::appearance_id(DocKey::Main, res.material_id);
            if !emitted_appearances.contains(&app_id) {
                continue;
            }
            let bind_id = ids::appearance_binding_id(DocKey::Main, elem_id, part);
            let Some(next_part) = part.checked_add(1) else {
                break;
            };
            part = next_part;
            ir.model.appearance_bindings.push(AppearanceBinding::new(
                bind_id,
                AppearanceTarget::Face(face_id.clone()),
                app_id,
            ));
        }

        for (tess_id, mm) in &eg.mesh_materials {
            let solid_mat = mm
                .material
                .filter(|&v| v > 0)
                .and_then(|v| u64::try_from(v).ok());
            let resolved = resolve_face_material(
                model,
                FaceMaterialQuery {
                    element_id: elem_id,
                    type_id: elem.and_then(|e| e.type_id),
                    category_id: mm.category.or_else(|| elem.and_then(|e| e.category_id)),
                    geom_tag: None,
                    layer_index: None,
                    painted_face_material: None,
                    solid_face_material: solid_mat,
                    instance_material_override: None,
                },
            );
            let Some(res) = resolved else {
                continue;
            };
            let app_id = ids::appearance_id(DocKey::Main, res.material_id);
            if !emitted_appearances.contains(&app_id) {
                continue;
            }
            let bind_id = ids::appearance_binding_id(DocKey::Main, elem_id, part);
            let Some(next_part) = part.checked_add(1) else {
                break;
            };
            part = next_part;
            ir.model.appearance_bindings.push(AppearanceBinding::new(
                bind_id,
                AppearanceTarget::Tessellation(tess_id.clone()),
                app_id,
            ));
        }
    }
}

fn flush_native_arenas(
    token: NativeToken,
    arenas: params::emit::NativeArenas,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let entries = [
        ("categories", arenas.categories),
        ("gstyles", arenas.gstyles),
        ("param_defs", arenas.param_defs),
        ("param_bindings", arenas.param_bindings),
        ("project_units", arenas.project_units),
        ("keynotes", arenas.keynotes),
        ("phase_filters", arenas.phase_filters),
        ("export_settings", arenas.export_settings),
        ("es_schemas", arenas.es_schemas),
        ("es_entities", arenas.es_entities),
        ("materials", arenas.materials),
        ("property_sets", arenas.property_sets),
        ("appearance_assets", arenas.appearance_assets),
        ("element_params", arenas.element_params),
        ("type_materials", arenas.type_materials),
        ("fill_patterns", arenas.fill_patterns),
        ("line_patterns", arenas.line_patterns),
    ];
    for (name, records) in entries {
        if records.is_empty() {
            continue;
        }
        if let Err(err) = ir.native.own_mut(token).set_arena_records(name, records) {
            losses.push(
                RvtLossCode::ParameterUnresolved
                    .note(format!("native arena `{name}` could not be stored: {err}")),
            );
        }
    }
}

pub(crate) fn sort_and_dedup_ir(ir: &mut CadIr) {
    ir.model.assets.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.model.assets.dedup_by(|a, b| a.id == b.id);
    ir.model.drawings.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.model.drawings.dedup_by(|a, b| a.id == b.id);
    ir.model
        .saved_views
        .sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.model.saved_views.dedup_by(|a, b| a.id == b.id);
    ir.model.pmi.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.model.pmi.dedup_by(|a, b| a.id == b.id);
    ir.model
        .product_definitions
        .sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.model.product_definitions.dedup_by(|a, b| a.id == b.id);
    ir.model
        .occurrences
        .sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.model.occurrences.dedup_by(|a, b| a.id == b.id);
    ir.model
        .presentation_layers
        .sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.model.presentation_layers.dedup_by(|a, b| a.id == b.id);
    ir.model.attributes.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.model.attributes.dedup_by(|a, b| a.id == b.id);
    ir.model
        .appearances
        .sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.model.appearances.dedup_by(|a, b| a.id == b.id);
    ir.model
        .appearance_bindings
        .sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.model.appearance_bindings.dedup_by(|a, b| a.id == b.id);
    ir.model
        .physical_materials
        .sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.model.physical_materials.dedup_by(|a, b| a.id == b.id);
    ir.geometry.points.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.points.dedup_by(|a, b| a.id == b.id);
    ir.geometry
        .vertices
        .sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.vertices.dedup_by(|a, b| a.id == b.id);
    ir.geometry.curves.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.curves.dedup_by(|a, b| a.id == b.id);
    ir.geometry
        .procedural_curves
        .sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.procedural_curves.dedup_by(|a, b| a.id == b.id);
    ir.geometry.edges.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.edges.dedup_by(|a, b| a.id == b.id);
    ir.geometry
        .surfaces
        .sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.surfaces.dedup_by(|a, b| a.id == b.id);
    ir.geometry
        .procedural_surfaces
        .sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.geometry
        .procedural_surfaces
        .dedup_by(|a, b| a.id == b.id);
    ir.geometry.faces.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.faces.dedup_by(|a, b| a.id == b.id);
    ir.geometry.loops.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.loops.dedup_by(|a, b| a.id == b.id);
    ir.geometry.coedges.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.coedges.dedup_by(|a, b| a.id == b.id);
    ir.geometry.pcurves.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.pcurves.dedup_by(|a, b| a.id == b.id);
    ir.geometry.shells.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.shells.dedup_by(|a, b| a.id == b.id);
    ir.geometry.regions.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.regions.dedup_by(|a, b| a.id == b.id);
    ir.geometry.bodies.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.bodies.dedup_by(|a, b| a.id == b.id);
    ir.model
        .tessellations
        .sort_unstable_by(|a, b| a.id.cmp(&b.id));
    ir.model.tessellations.dedup_by(|a, b| a.id == b.id);
}

fn record_geometry_summary(
    stats: &GeometryStats,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.solid_body_count"),
        stats.solid_bodies.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.sheet_body_count"),
        stats.sheet_bodies.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.wire_body_count"),
        stats.wire_bodies.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.mesh_count"),
        stats.meshes.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.face_count"),
        stats.faces.to_string(),
    );
}

fn record_model_summary(
    model: &RvtModel,
    settings_omitted: &BTreeMap<String, usize>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    losses: &mut Vec<LossNote>,
) {
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.schema_class_count"),
        model.schema_class_count.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.element_count"),
        model.elem_table_count.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.record_ok_count"),
        model.stats.complete_records.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.record_short_count"),
        model.stats.short_records.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.record_err_count"),
        model.stats.error_records.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.family_doc_count"),
        model.embedded_families.len().to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.level_count"),
        model.levels.len().to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.material_count"),
        model.materials.len().to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.family_count"),
        model.families.len().to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.type_count"),
        model.types.len().to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.dangling_ref_count"),
        model.refs.total_dangling().to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.unread_class_count"),
        model.stats.unread_classes.len().to_string(),
    );

    if model.stats.short_records > 0 {
        for (class_name, count) in &model.stats.short_by_class {
            losses.push(RvtLossCode::RecordUnconsumedBytes.note(format!(
                "{count} `{class_name}` record(s) left trailing bytes unread"
            )));
        }
    }
    if model.stats.error_records > 0 {
        for (class_name, count) in &model.stats.error_by_class {
            if *count > 1 {
                losses.push(RvtLossCode::RecordMalformed.note(format!(
                    "{count} `{class_name}` record(s) failed object graph decode"
                )));
            }
        }
    }
    if !settings_omitted.is_empty() {
        let total: usize = settings_omitted.values().sum();
        losses.push(RvtLossCode::SettingsRecordsOmitted.note(format!(
            "{total} settings/internal record(s) across {} class(es) omitted",
            settings_omitted.len()
        )));
    }
    for (class_name, count) in &model.stats.unread_classes {
        losses.push(RvtLossCode::ClassUnread.note(format!(
            "{count} `{class_name}` record(s) have no registered handler"
        )));
    }
    let dangling = model.refs.total_dangling();
    if dangling > 0 {
        losses.push(RvtLossCode::DanglingElementRef.note(format!(
            "{dangling} element cross-reference(s) did not resolve in the document table"
        )));
    }
}

fn record_basic_file_info(
    info: &BasicFileInfo,
    attributes: &mut BTreeMap<NonBlankString, String>,
    declared: &mut Vec<(NonBlankString, String)>,
) {
    let version = info.record_version.to_string();
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.basic_file_info_version"),
        version.clone(),
    );
    declared.push((
        cadmpeg_core::nonblank_const!("basic_file_info_version"),
        version,
    ));

    if let Some(year) = &info.format_year {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.format_version"),
            year.clone(),
        );
        declared.push((
            cadmpeg_core::nonblank_const!("format_version"),
            year.clone(),
        ));
    }
    if let Some(build) = &info.build {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.build"),
            build.clone(),
        );
    }
    if let Some(worksharing) = &info.worksharing {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.worksharing"),
            worksharing.clone(),
        );
    }
    if let Some(locale) = &info.locale {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.locale"),
            locale.clone(),
        );
    }
    if let Some(guid) = &info.unique_document_guid {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.document_guid"),
            guid.clone(),
        );
    }
    if let Some(increments) = &info.unique_document_increments {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.document_increments"),
            increments.clone(),
        );
    }
    if let Some(author) = &info.author {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.author"),
            author.clone(),
        );
    }
    if let Some(client_app) = &info.client_app_name {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.client_app_name"),
            client_app.clone(),
        );
    }
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.worksharing_role"),
        info.worksharing_role().as_str().to_owned(),
    );
    if let Some(owd) = info.open_workset_default {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.open_workset_default"),
            owd.to_string(),
        );
    }
    if let Some(spark) = info.revit_lt_or_spark {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.revit_lt_or_spark"),
            spark.to_string(),
        );
    }
    if let Some(saved) = info.all_local_changes_saved {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.all_local_changes_saved"),
            saved.to_string(),
        );
    }
    if let Some(rver) = info.central_reload_version {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.central_reload_version"),
            rver.to_string(),
        );
    }
    if let Some(model_id) = &info.model_identity {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.model_identity"),
            model_id.clone(),
        );
    }
    if let Some(cloud) = info.is_single_user_cloud_model {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.is_single_user_cloud_model"),
            cloud.to_string(),
        );
    }
    if release::is_template_path(info.last_save_path.as_deref()) {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.is_template"),
            "true".to_owned(),
        );
    }
}

fn read_contents_metadata(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(entry) = snapshot.stream(CONTENTS) else {
        return Ok(());
    };
    let view = match read_bounded_stream(ctx, snapshot, entry, MAX_CONTENTS_BYTES)? {
        Ok(view) => view,
        Err(reason) => {
            losses.push(RvtLossCode::ContentsUnreadable.note(reason));
            return Ok(());
        }
    };
    match archive::parse_contents(Some(ctx), view.window())? {
        Ok(meta) => {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("rvt.contents_archive_version"),
                meta.archive_version.to_string(),
            );
            if let Some(sw) = &meta.software_version {
                insert_attribute(
                    attributes,
                    cadmpeg_core::nonblank_const!("rvt.contents_software_version"),
                    sw.clone(),
                );
            }
            if !meta.crc_ok || !meta.isize_ok {
                losses.push(RvtLossCode::MemberChecksumMismatch.note(format!(
                    "`Contents` gzip trailer mismatch (crc_ok={}, isize_ok={})",
                    meta.crc_ok, meta.isize_ok
                )));
            }
            if meta.bad_utf16 {
                losses.push(
                    RvtLossCode::ContentsUnreadable
                        .note("`Contents` contains malformed UTF-16; each bad unit is replaced"),
                );
            }
        }
        Err(reason) => {
            losses.push(RvtLossCode::ContentsUnreadable.note(reason));
        }
    }
    Ok(())
}

fn record_release_metadata(doc: &RevitDocument, attributes: &mut BTreeMap<NonBlankString, String>) {
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.release_era"),
        doc.release_profile.era.as_str().to_owned(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.elem_table_stride"),
        doc.elem_table.stride.to_string(),
    );
    if let Some(hist) = &doc.history_meta {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.history_episode_count"),
            hist.header_episode_count.to_string(),
        );
        if let Some(pg) = &hist.project_guid {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("rvt.project_guid"),
                pg.clone(),
            );
        }
    }
    if let Some(pt) = &doc.partition_table_meta {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.partition_table_count"),
            pt.declared_count.to_string(),
        );
    }
    if let Some(cd) = &doc.content_docs_meta {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.content_doc_key_count"),
            cd.markers.len().to_string(),
        );
    }
}

fn read_part_atom_or_project_info(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    kind: DocumentKind,
    attributes: &mut BTreeMap<NonBlankString, String>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let parsed = match kind {
        DocumentKind::Project => {
            let Some(entry) = snapshot.stream(PROJECT_INFORMATION) else {
                return Ok(());
            };
            match read_bounded_stream(ctx, snapshot, entry, MAX_PART_ATOM_BYTES)? {
                Ok(view) => metadata::parse_project_information(ctx, view)?,
                Err(reason) => Err(reason),
            }
        }
        DocumentKind::Family => {
            let Some(entry) = snapshot.stream(PART_ATOM) else {
                return Ok(());
            };
            match read_bounded_stream(ctx, snapshot, entry, MAX_PART_ATOM_BYTES)? {
                Ok(view) => metadata::parse_part_atom_xml(ctx, view)?,
                Err(reason) => Err(reason),
            }
        }
    };
    match parsed {
        Ok(meta) => record_part_atom_metadata(&meta, attributes),
        Err(reason) => losses.push(RvtLossCode::PartAtomUnreadable.note(reason)),
    }
    Ok(())
}

fn record_part_atom_metadata(
    meta: &PartAtomMetadata,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    if let Some(title) = &meta.title {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.title"),
            title.clone(),
        );
    }
    if let Some(updated) = &meta.updated {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.updated"),
            updated.clone(),
        );
    }
    if let Some(category) = &meta.category {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.category"),
            category.clone(),
        );
    }
    if let Some(product) = &meta.product {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.product"),
            product.clone(),
        );
    }
    if let Some(version) = &meta.product_version {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.product_version"),
            version.clone(),
        );
    }
    if let Some(count) = meta.family_variation_count {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.family_variation_count"),
            count.to_string(),
        );
    }
    if let Some(project_name) = &meta.project_name {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.project_name"),
            project_name.clone(),
        );
    }
    if let Some(project_number) = &meta.project_number {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.project_number"),
            project_number.clone(),
        );
    }
    if let Some(building_name) = &meta.building_name {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.building_name"),
            building_name.clone(),
        );
    }
    if let Some(org_name) = &meta.organization_name {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.organization_name"),
            org_name.clone(),
        );
    }
}

fn read_transmission_data(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<TransmissionMetadata>, CodecError> {
    let Some(entry) = snapshot.stream(TRANSMISSION_DATA) else {
        return Ok(None);
    };
    let view = match read_bounded_stream(ctx, snapshot, entry, MAX_TRANSMISSION_DATA_BYTES)? {
        Ok(view) => view,
        Err(reason) => {
            losses.push(RvtLossCode::TransmissionDataUnreadable.note(reason));
            return Ok(None);
        }
    };
    match metadata::parse_transmission_data(ctx, view)? {
        Ok(meta) => {
            if let Some(version) = &meta.version {
                insert_attribute(
                    attributes,
                    cadmpeg_core::nonblank_const!("rvt.transmission_data_version"),
                    version.clone(),
                );
            }
            if let Some(is_tx) = &meta.is_transmitted {
                insert_attribute(
                    attributes,
                    cadmpeg_core::nonblank_const!("rvt.is_transmitted"),
                    is_tx.clone(),
                );
            }
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("rvt.external_reference_count"),
                meta.references.len().to_string(),
            );
            if meta.encoding_replaced {
                losses.push(RvtLossCode::TransmissionDataUnreadable.note(
                    "`TransmissionData` contains malformed UTF-16LE text replaced with U+FFFD",
                ));
            }
            if !meta.references.is_empty() {
                losses.push(RvtLossCode::ExternalReferencesPending.note(format!(
                    "{} Revit external file reference(s) recorded in `TransmissionData` are not resolved",
                    meta.references.len()
                )));
            }
            Ok(Some(meta))
        }
        Err(reason) => {
            losses.push(RvtLossCode::TransmissionDataUnreadable.note(reason));
            Ok(None)
        }
    }
}

fn read_preview(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(entry) = snapshot.stream(REVIT_PREVIEW) else {
        return Ok(());
    };
    let view = match read_bounded_stream(ctx, snapshot, entry, MAX_PREVIEW_BYTES)? {
        Ok(view) => view,
        Err(reason) => {
            losses.push(RvtLossCode::PreviewUnreadable.note(reason));
            return Ok(());
        }
    };
    let image = match preview::extract(view) {
        Ok(image) => image,
        Err(error) => {
            losses.push(RvtLossCode::PreviewUnreadable.note(format!(
                "`RevitPreview4.0` PNG preview could not be extracted: {error:?}"
            )));
            return Ok(());
        }
    };
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.preview_width"),
        image.width.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.preview_height"),
        image.height.to_string(),
    );
    if let Some(png_start) = view
        .window()
        .windows(cadmpeg_ir::assets::PNG_MAGIC.len())
        .position(|w| w == cadmpeg_ir::assets::PNG_MAGIC)
    {
        if let Some(png_end) = png_start.checked_add(image.png_bytes.len()) {
            if let Some(pmeta) = archive::parse_preview_metadata(view.window(), png_end) {
                if let Some(dx) = pmeta.dpi_x {
                    insert_attribute(
                        attributes,
                        cadmpeg_core::nonblank_const!("rvt.preview_dpi_x"),
                        format!("{dx:.2}"),
                    );
                }
                if let Some(dy) = pmeta.dpi_y {
                    insert_attribute(
                        attributes,
                        cadmpeg_core::nonblank_const!("rvt.preview_dpi_y"),
                        format!("{dy:.2}"),
                    );
                }
            }
        }
    }
    if let Err(reason) = preview::attach_asset(ctx, &image, ir)? {
        losses.push(RvtLossCode::PreviewUnreadable.note(reason));
    }
    Ok(())
}

fn record_stream_counts(
    snapshot: &CompoundSnapshot<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    let mut global_count = 0_usize;
    let mut partition_count = 0_usize;
    for entry in snapshot.entries() {
        let CompoundEntry::Stream(stream) = entry else {
            continue;
        };
        let path = stream.path();
        if path.starts_with(GLOBAL_PREFIX)
            || path.starts_with(FORMATS_PREFIX)
            || path.eq_ignore_ascii_case(CONTENTS)
        {
            global_count = global_count.checked_add(1).unwrap_or(global_count);
        } else if path.starts_with(PARTITIONS_PREFIX) {
            partition_count = partition_count.checked_add(1).unwrap_or(partition_count);
        }
    }
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.partition_count"),
        partition_count.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.global_stream_count"),
        global_count.to_string(),
    );
}

fn add_stream_totals(
    count: &mut usize,
    bytes: &mut u64,
    size: u64,
    kind: &str,
) -> Result<(), CodecError> {
    *count = count
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed(format!("Revit {kind} stream count overflow")))?;
    *bytes = bytes
        .checked_add(size)
        .ok_or_else(|| CodecError::Malformed(format!("Revit {kind} stream byte count overflow")))?;
    Ok(())
}

fn record_pending_streams(
    snapshot: &CompoundSnapshot<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut global_count = 0_usize;
    let mut global_bytes = 0_u64;
    let mut partition_count = 0_usize;
    let mut partition_bytes = 0_u64;

    for entry in snapshot.entries() {
        let CompoundEntry::Stream(stream) = entry else {
            continue;
        };
        let path = stream.path();
        let size = stream.logical_size();
        if path.starts_with(GLOBAL_PREFIX)
            || path.starts_with(FORMATS_PREFIX)
            || path.eq_ignore_ascii_case(CONTENTS)
        {
            add_stream_totals(&mut global_count, &mut global_bytes, size, "global")?;
        } else if path.starts_with(PARTITIONS_PREFIX) {
            add_stream_totals(
                &mut partition_count,
                &mut partition_bytes,
                size,
                "partition",
            )?;
        }
    }

    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.partition_count"),
        partition_count.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.global_stream_count"),
        global_count.to_string(),
    );

    if global_count > 0 {
        losses.push(RvtLossCode::GlobalTablesPending.note(format!(
            "{global_count} Revit global/format/contents stream(s) ({global_bytes} bytes) are not decoded"
        )));
    }
    if partition_count > 0 {
        losses.push(RvtLossCode::PartitionsPending.note(format!(
            "{partition_count} Revit model partition stream(s) ({partition_bytes} bytes) are not decoded"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::add_stream_totals;
    use cadmpeg_core::CodecError;

    #[test]
    fn add_stream_totals_rejects_count_and_byte_overflow() {
        let mut count = 1_usize;
        let mut bytes = 10_u64;
        add_stream_totals(&mut count, &mut bytes, 32, "global").expect("valid add");
        assert_eq!((count, bytes), (2, 42));

        let mut max_count = usize::MAX;
        let mut ok_bytes = 0_u64;
        assert!(matches!(
            add_stream_totals(&mut max_count, &mut ok_bytes, 1, "partition"),
            Err(CodecError::Malformed(_))
        ));

        let mut ok_count = 0_usize;
        let mut max_bytes = u64::MAX;
        assert!(matches!(
            add_stream_totals(&mut ok_count, &mut max_bytes, 1, "global"),
            Err(CodecError::Malformed(_))
        ));
    }
}
