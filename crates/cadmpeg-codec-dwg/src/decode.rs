// SPDX-License-Identifier: Apache-2.0
//! Unified `AutoCAD` `.dwg` document decode across pre-R13 legacy drawings and
//! R13 through R2018+ drawings.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::up_axis::UpAxis;
use cadmpeg_ir::{CadIr, SourceFidelity, SourceMeta};

use crate::acds::{self, AcdsStorage};
use crate::container::{
    self, MAX_DIRECTORY_WORK, SECURITY_ENCRYPT_DATA, SECURITY_ENCRYPT_PROPERTIES,
};
use crate::database;
use crate::dialect::{self, ContainerGeneration, DwgVersion};
use crate::legacy;
use crate::loss::DwgLossCode;
use crate::metadata;
use crate::model::DwgDatabase;
use crate::structure::{self, DocumentProperties};

/// Maximum total work charges admitted across logical section decompression
/// and database walks inside one decode.
// resource-cap: MAX_DATABASE_WORK = 2
const MAX_DATABASE_WORK: usize = 512 * 1024 * 1024;

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
) -> Result<Decoded, CodecError> {
    let work = WorkBudget::new(MAX_DIRECTORY_WORK.max(root.window().len()));
    if let Some(version) =
        legacy::probe_version(root).and_then(legacy::LegacyVersion::to_dwg_version)
    {
        return decode_legacy(ctx, token, root, version, &work);
    }

    let opened = container::open(ctx, root, !ctx.container_only(), &work)?;
    let mut losses = opened.losses.clone();
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let declared = container::declared_entries(&opened.header);
    let mut ir = CadIr::empty();
    let mut transferred_geometry = false;

    attributes.insert(
        cadmpeg_core::nonblank_const!("dwg.version_tag"),
        opened.header.version.tag().to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("dwg.release"),
        opened.header.version.release_label().to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("dwg.container_generation"),
        opened.header.version.generation().label().to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("dwg.codepage"),
        opened.header.codepage.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("dwg.maintenance_version"),
        opened.header.maintenance_version.to_string(),
    );
    if let Some(app_ver) = opened.header.app_version {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.app_version"),
            app_ver.to_string(),
        );
    }
    if opened.header.security_flags != 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.security_flags"),
            format!("0x{:04x}", opened.header.security_flags),
        );
    }

    if !ctx.container_only() {
        let data_encrypted = (opened.header.security_flags & SECURITY_ENCRYPT_DATA) != 0;
        let props_encrypted = (opened.header.security_flags & SECURITY_ENCRYPT_PROPERTIES) != 0;
        let section_encrypted = metadata::has_encrypted_section(&opened);
        let encrypted = data_encrypted || props_encrypted || section_encrypted;
        if encrypted {
            losses.push(DwgLossCode::SectionEncrypted.note(format!(
                "DWG file declares encrypted sections (security flags 0x{:04x}); encrypted content is refused",
                opened.header.security_flags
            )));
        }

        if opened.directory_loaded {
            let named_sections: Vec<&str> = opened
                .sections
                .iter()
                .filter(|s| !s.name.is_empty())
                .map(|s| s.name.as_str())
                .collect();
            attributes.insert(
                cadmpeg_core::nonblank_const!("dwg.section_count"),
                named_sections.len().to_string(),
            );
            if !named_sections.is_empty() {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("dwg.sections"),
                    named_sections.join(","),
                );
            }
            if opened.page_count > 0 {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("dwg.page_count"),
                    opened.page_count.to_string(),
                );
            }
            if let Some(total_bytes) = metadata::total_section_bytes(&opened) {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("dwg.section_logical_bytes"),
                    total_bytes.to_string(),
                );
            }
        }

        let mut preview_image: Option<(&'static str, &'static str, Vec<u8>)> = None;
        if let Some(preview) = metadata::extract_preview(root, &opened, &mut losses) {
            if !preview.formats.is_empty() {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("dwg.preview_formats"),
                    preview.formats.join(","),
                );
            }
            attributes.insert(
                cadmpeg_core::nonblank_const!("dwg.preview_bytes"),
                preview.image_bytes.to_string(),
            );
            preview_image = preview.image;
        }

        let expand_cap = usize::try_from(ctx.per_expand_allowance()).unwrap_or(MAX_DATABASE_WORK);
        let logical_hint = metadata::total_section_bytes(&opened)
            .and_then(cadmpeg_core::decode::index_from_u64)
            .unwrap_or(0);
        let section_hint = logical_hint
            .checked_mul(3)
            .and_then(|n| n.checked_add(root.window().len()))
            .and_then(|n| n.checked_add(MAX_DIRECTORY_WORK))
            .unwrap_or(MAX_DATABASE_WORK);
        let size_hint = root
            .window()
            .len()
            .checked_mul(16)
            .unwrap_or(MAX_DATABASE_WORK);
        let db_budget = section_hint
            .max(size_hint)
            .min(MAX_DATABASE_WORK)
            .min(expand_cap)
            .max(MAX_DIRECTORY_WORK);
        let db_work = WorkBudget::new(db_budget);

        let mut doc_props = DocumentProperties::default();
        if let Some(summary) =
            metadata::extract_summary_info(ctx, root, &opened, &db_work, &mut losses)?
        {
            doc_props.title.clone_from(&summary.title);
            doc_props.subject.clone_from(&summary.subject);
            doc_props.author.clone_from(&summary.author);
            doc_props.keywords.clone_from(&summary.keywords);
            doc_props.comments.clone_from(&summary.comments);
            doc_props.last_saved_by.clone_from(&summary.last_saved_by);
            doc_props
                .revision_number
                .clone_from(&summary.revision_number);
            doc_props.hyperlink_base.clone_from(&summary.hyperlink_base);
            doc_props.custom_properties = summary.custom_properties;
            if let Some(title) = summary.title {
                attributes.insert(cadmpeg_core::nonblank_const!("dwg.summary.title"), title);
            }
            if let Some(subject) = summary.subject {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("dwg.summary.subject"),
                    subject,
                );
            }
            if let Some(author) = summary.author {
                attributes.insert(cadmpeg_core::nonblank_const!("dwg.summary.author"), author);
            }
            if let Some(keywords) = summary.keywords {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("dwg.summary.keywords"),
                    keywords,
                );
            }
            if let Some(comments) = summary.comments {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("dwg.summary.comments"),
                    comments,
                );
            }
            if let Some(last_saved_by) = summary.last_saved_by {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("dwg.summary.last_saved_by"),
                    last_saved_by,
                );
            }
            if let Some(revision) = summary.revision_number {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("dwg.summary.revision_number"),
                    revision,
                );
            }
            if let Some(hyperlink) = summary.hyperlink_base {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("dwg.summary.hyperlink_base"),
                    hyperlink,
                );
            }
            if let Some(prop_count) = summary.custom_property_count {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("dwg.summary.custom_property_count"),
                    prop_count.to_string(),
                );
            }
        }

        if let Some(app_info) =
            metadata::extract_app_info(ctx, root, &opened, &db_work, &mut losses)?
        {
            if let Some(name) = app_info.name {
                attributes.insert(cadmpeg_core::nonblank_const!("dwg.app_info.name"), name);
            }
            if let Some(version) = app_info.version {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("dwg.app_info.version"),
                    version,
                );
            }
            if let Some(product) = app_info.product {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("dwg.app_info.product"),
                    product,
                );
            }
        }

        let acds_bytes = metadata::acis_storage_size(&opened);
        if let Some(acis_bytes) = acds_bytes {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dwg.acis_storage_bytes"),
                acis_bytes.to_string(),
            );
        }

        if !data_encrypted && !section_encrypted && opened.directory_loaded {
            let acds_start_losses = losses.len();
            let acds = if acds_bytes.is_some() {
                acds::read_acds_section(ctx, root, &opened, &db_work, &mut losses)?
            } else {
                None
            };
            if acds.is_none() {
                if let Some(acis_bytes) = acds_bytes {
                    let already_malformed = losses[acds_start_losses..]
                        .iter()
                        .any(|n| n.code.local_code() == "acis-storage.malformed");
                    if !already_malformed {
                        losses.push(DwgLossCode::AcisStoragePending.note(format!(
                            "AcDb:AcDsPrototype_1b data storage section ({acis_bytes} bytes) declared without readable segment pages"
                        )));
                    }
                }
            }

            let db_read = database::read_database(ctx, root, &opened, &db_work, &mut losses)?;
            if db_read.handle_crc_mismatches > 0 {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("dwg.handle_crc_mismatches"),
                    db_read.handle_crc_mismatches.to_string(),
                );
            }
            let preview_ref = preview_image
                .as_ref()
                .map(|(name, media, bytes)| (*name, *media, bytes.as_slice()));
            transferred_geometry = map_database_to_ir(
                MapDbInput {
                    ctx,
                    token,
                    db: &db_read.db,
                    doc_props: &doc_props,
                    preview_image: preview_ref,
                    acds: acds.as_ref(),
                },
                &mut attributes,
                &mut ir,
                &mut losses,
            )?;

            if !db_read.objects_loaded && metadata::has_pending_database_sections(&opened) {
                losses.push(DwgLossCode::ObjectsPending.note(
                    "drawing database sections declared without readable object records; entity decoding is pending",
                ));
            }
        } else if let Some(acis_bytes) = acds_bytes {
            losses.push(DwgLossCode::AcisStoragePending.note(format!(
                "AcDb:AcDsPrototype_1b data storage section ({acis_bytes} bytes) skipped because drawing directory is unavailable or encrypted"
            )));
        }
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(opened.header.version, declared),
        attributes,
    ));
    ir.finalize();
    let source_fidelity = SourceFidelity::for_root(root);
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), transferred_geometry));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn decode_legacy(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
    version: DwgVersion,
    work: &WorkBudget,
) -> Result<Decoded, CodecError> {
    let doc = legacy::parse_legacy(root, work).ok_or_else(|| {
        CodecError::WrongFormat(
            "input does not start with a recognized pre-R13 AutoCAD `.dwg` header".into(),
        )
    })?;
    let mut losses = Vec::new();
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let codepage = doc.vars.codepage.unwrap_or(30);
    let declared = vec![
        (
            cadmpeg_core::nonblank_const!("version_tag"),
            version.tag().to_owned(),
        ),
        (
            cadmpeg_core::nonblank_const!("release"),
            version.release_label().to_owned(),
        ),
        (
            cadmpeg_core::nonblank_const!("codepage"),
            codepage.to_string(),
        ),
    ];
    let mut ir = CadIr::empty();
    let mut transferred_geometry = false;

    attributes.insert(
        cadmpeg_core::nonblank_const!("dwg.version_tag"),
        version.tag().to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("dwg.release"),
        version.release_label().to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("dwg.container_generation"),
        ContainerGeneration::Legacy.label().to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("dwg.codepage"),
        codepage.to_string(),
    );

    if !ctx.container_only() {
        let (db, stats) = legacy::to_model::into_database(ctx, &doc, &mut losses)?;
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.legacy.live_entities"),
            stats.live_entities.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.legacy.block_entities"),
            stats.block_entities.to_string(),
        );
        if stats.erased_entities > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dwg.legacy.erased_entities"),
                stats.erased_entities.to_string(),
            );
        }
        if stats.erased_table_records > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dwg.legacy.erased_table_records"),
                stats.erased_table_records.to_string(),
            );
        }
        if stats.eed_records > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dwg.legacy.eed_records"),
                stats.eed_records.to_string(),
            );
        }
        if stats.viewport_entities > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dwg.legacy.viewport_entities"),
                stats.viewport_entities.to_string(),
            );
        }
        for (name, count) in &stats.unmapped_entity_types {
            losses.push(DwgLossCode::ObjectTypeUnparsed.note(format!(
                "{count} pre-R13 entity record(s) of type {name} have no CADIR mapping"
            )));
        }

        let doc_props = DocumentProperties::default();
        transferred_geometry = map_database_to_ir(
            MapDbInput {
                ctx,
                token,
                db: &db,
                doc_props: &doc_props,
                preview_image: None,
                acds: None,
            },
            &mut attributes,
            &mut ir,
            &mut losses,
        )?;
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(version, declared),
        attributes,
    ));
    ir.finalize();
    let source_fidelity = SourceFidelity::for_root(root);
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), transferred_geometry));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

#[derive(Clone, Copy)]
struct MapDbInput<'a> {
    ctx: &'a DecodeContext<'a>,
    token: NativeToken,
    db: &'a DwgDatabase,
    doc_props: &'a DocumentProperties,
    preview_image: Option<(&'a str, &'a str, &'a [u8])>,
    acds: Option<&'a AcdsStorage<'a>>,
}

/// Shared CADIR mapping pipeline used identically by pre-R13 and R13–R2018+.
fn map_database_to_ir(
    input: MapDbInput<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<bool, CodecError> {
    let MapDbInput {
        ctx,
        token,
        db,
        doc_props,
        preview_image,
        acds,
    } = input;
    let (units, unit_system, scale, unstated) = db.resolved_units();
    if db.header.parsed && unstated {
        losses.push(DwgLossCode::UnitsUnstated.note(
            "neither INSUNITS nor MEASUREMENT specifies drawing units; coordinates left unscaled",
        ));
    } else if !unstated && unit_system.is_none() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.units_no_neutral_symbol"),
            units.label().to_owned(),
        );
    }
    attributes.insert(
        cadmpeg_core::nonblank_const!("dwg.units"),
        units.label().to_owned(),
    );
    if let Some(meas) = db.header.measurement {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.measurement"),
            meas.to_string(),
        );
    }
    if let Some(lunits) = db.header.lunits {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.lunits"),
            lunits.to_string(),
        );
    }
    attributes.insert(
        cadmpeg_core::nonblank_const!("dwg.class_count"),
        db.classes.len().to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("dwg.handle_map_entries"),
        db.handle_map_entries.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("dwg.object_count"),
        db.objects.len().to_string(),
    );
    let (ctrl_cnt, dict_cnt, appid_cnt, dvar_cnt, xrec_cnt, uncons_bits) = db.summary_stats();
    if let Some(ver) = db.version {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.version_tag"),
            ver.tag().to_owned(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.codepage"),
            db.codepage.to_string(),
        );
    }
    attributes.insert(
        cadmpeg_core::nonblank_const!("dwg.control_count"),
        ctrl_cnt.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("dwg.dictionary_count"),
        dict_cnt.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("dwg.appid_count"),
        appid_cnt.to_string(),
    );
    if dvar_cnt > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.dictionaryvar_count"),
            dvar_cnt.to_string(),
        );
    }
    if xrec_cnt > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.xrecord_count"),
            xrec_cnt.to_string(),
        );
    }
    if uncons_bits > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.unconsumed_bits"),
            uncons_bits.to_string(),
        );
    }
    if db.used_second_header_fallback {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.second_header_fallback"),
            "true".to_owned(),
        );
    }
    if db.malformed_records > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.malformed_records"),
            db.malformed_records.to_string(),
        );
    }
    if db.unconsumed_records > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.unconsumed_records"),
            db.unconsumed_records.to_string(),
        );
    }
    if db.refs.dangling_handles > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.dangling_handles"),
            db.refs.dangling_handles.to_string(),
        );
    }
    if db.refs.owner_cycles > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.owner_cycles"),
            db.refs.owner_cycles.to_string(),
        );
    }
    if db.refs.duplicate_handles > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.duplicate_handles"),
            db.refs.duplicate_handles.to_string(),
        );
    }

    ir.up_axis = Some(UpAxis::Z);
    // Seed a temporary root ProductDefinition so curves/looks/proxy can append
    // geometry; `structure` replaces/organizes all definitions by owner right after.
    ir.model
        .product_definitions
        .push(cadmpeg_ir::products::ProductDefinition {
            units: unit_system,
            ..cadmpeg_ir::products::ProductDefinition::root(
                crate::ids::root_definition_id(),
                cadmpeg_ir::ExternalDocument::default(),
            )
        });

    let display_only = structure::blocks::display_only_blocks(db);
    if !display_only.is_empty() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.display_only_blocks_omitted"),
            display_only.len().to_string(),
        );
    }

    // 1. Curves, meshes, hatches, wipeouts (skipping display-only blocks).
    let curves_mapped =
        crate::entities::curves::map::map_all(db, &display_only, ir, scale, losses)?;
    if curves_mapped > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.curves_mapped"),
            curves_mapped.to_string(),
        );
    }

    // 2. ACIS solids, regions, bodies, surfaces.
    let solids_stats =
        crate::entities::solids::map_solids(ctx, ir, db, acds, &display_only, losses)?;
    if solids_stats.entities_seen > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.solid_entities"),
            solids_stats.entities_seen.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.solid_bodies"),
            solids_stats.bodies_emitted.to_string(),
        );
        if solids_stats.regions_emitted > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dwg.solid_regions"),
                solids_stats.regions_emitted.to_string(),
            );
        }
        if solids_stats.surfaces_emitted > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dwg.solid_surfaces"),
                solids_stats.surfaces_emitted.to_string(),
            );
        }
        if solids_stats.empty_entities > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dwg.solid_empty"),
                solids_stats.empty_entities.to_string(),
            );
        }
        if solids_stats.failed_entities > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dwg.solid_failed"),
                solids_stats.failed_entities.to_string(),
            );
        }
        if solids_stats.wire_bodies > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dwg.wire_bodies"),
                solids_stats.wire_bodies.to_string(),
            );
        }
    }
    if let Some(storage) = acds {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.acds_segments"),
            storage.segment_count.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.acds_schemas"),
            storage.schema_count.to_string(),
        );
        if storage.search_handle_count > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dwg.acds_search_handles"),
                storage.search_handle_count.to_string(),
            );
        }
        if storage.has_prvsav {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dwg.acds_has_prvsav"),
                "true".to_owned(),
            );
        }
        if storage.freesp_count > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dwg.acds_freesp_entries"),
                storage.freesp_count.to_string(),
            );
        }
    }
    if solids_stats.acds_asm_matched > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.acds_asm_matched"),
            solids_stats.acds_asm_matched.to_string(),
        );
    }
    if solids_stats.acds_asm_unmatched > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.acds_asm_unmatched"),
            solids_stats.acds_asm_unmatched.to_string(),
        );
    }
    if solids_stats.acds_thumbnails > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.acds_thumbnails"),
            solids_stats.acds_thumbnails.to_string(),
        );
    }
    if solids_stats.acds_blob_pages > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.acds_blob_pages"),
            solids_stats.acds_blob_pages.to_string(),
        );
    }
    if solids_stats.history_records > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.solid_history_records"),
            solids_stats.history_records.to_string(),
        );
    }
    if solids_stats.assoc_surface_records > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.assoc_surface_records"),
            solids_stats.assoc_surface_records.to_string(),
        );
    }

    // 3. Looks media wire bodies, assets, materials, and native arenas.
    crate::looks::apply_looks(ctx, token, db, preview_image, &display_only, ir, losses)?;

    // 4. Proxies and proxy-graphics wire/mesh bodies.
    crate::proxy::apply_proxies(ctx, token, db, scale, &display_only, ir, losses)?;

    // 5. Structure: clear temporary root definition before populating owned
    //    definitions (model space, paper-space layouts, reusable blocks, xrefs),
    //    occurrences, drawings, views, layers, dictionaries, and metadata.
    ir.model.product_definitions.clear();
    structure::map_database_structure(ctx, token, db, doc_props, &display_only, ir, losses)?;

    // 6. Annotations: texts, dimensions, leaders, tolerances, tables, revclouds.
    crate::entities::notes::emit_notes(db, &display_only, ir, losses);

    // 7. Bind resolved appearances/colors/visibility across all bodies,
    //    occurrences, and PMI records.
    crate::looks::bind_all_appearances(db, &display_only, ir);

    // Enforce strictly sorted, deduplicated arenas across all slices.
    ir.geometry
        .bodies
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry.bodies.dedup_by(|a, b| a.id == b.id);
    ir.model
        .assets
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model.assets.dedup_by(|a, b| a.id == b.id);
    ir.model
        .pmi
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model.pmi.dedup_by(|a, b| a.id == b.id);
    ir.model
        .tessellations
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model.tessellations.dedup_by(|a, b| a.id == b.id);
    ir.model
        .drawings
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model.drawings.dedup_by(|a, b| a.id == b.id);
    ir.model
        .saved_views
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model.saved_views.dedup_by(|a, b| a.id == b.id);

    Ok(!ir.geometry.bodies.is_empty()
        || !ir.model.tessellations.is_empty()
        || !ir.model.pmi.is_empty()
        || !ir.model.drawings.is_empty())
}
