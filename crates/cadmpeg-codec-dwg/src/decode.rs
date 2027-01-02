// SPDX-License-Identifier: Apache-2.0
//! Unified `AutoCAD` `.dwg` document decode across pre-R13 legacy drawings and
//! R13 through R2018+ drawings.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{ArenaClass, DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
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

fn compute_db_budget(logical_hint: usize, input_len: usize, expand_cap: usize) -> usize {
    let section_hint = logical_hint
        .checked_mul(3)
        .and_then(|n| n.checked_add(input_len))
        .and_then(|n| n.checked_add(MAX_DIRECTORY_WORK))
        .unwrap_or(MAX_DATABASE_WORK);
    let size_hint = input_len.checked_mul(16).unwrap_or(MAX_DATABASE_WORK);
    section_hint
        .max(size_hint)
        .clamp(MAX_DIRECTORY_WORK, MAX_DATABASE_WORK)
        .min(expand_cap)
}

/// Detects whether `prefix` begins with a supported pre-R13 or R13-R2018+ DWG header.
pub(crate) fn detect(prefix: View<'_>) -> cadmpeg_ir::codec::Confidence {
    if legacy::probe_version(prefix)
        .and_then(legacy::LegacyVersion::to_dwg_version)
        .is_some()
    {
        return cadmpeg_ir::codec::Confidence::High;
    }
    container::detect(prefix)
}

/// Inspects container metadata for supported pre-R13 and R13-R2018+ DWG files.
pub(crate) fn inspect(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<cadmpeg_ir::ContainerSummary, CodecError> {
    if let Some(legacy_ver) = legacy::probe_version(root) {
        let Some(version) = legacy_ver.to_dwg_version() else {
            return Err(legacy_ver.unsupported_error());
        };
        let work = WorkBudget::new(MAX_DIRECTORY_WORK.max(root.window().len()));
        return legacy_summary(root, legacy_ver, version, &work);
    }
    container::summary(ctx, root)
}

fn legacy_summary(
    root: View<'_>,
    legacy_ver: legacy::LegacyVersion,
    version: DwgVersion,
    work: &WorkBudget,
) -> Result<cadmpeg_ir::ContainerSummary, CodecError> {
    use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
    use cadmpeg_core::decode::u64_from_index;

    let doc = legacy::parse_legacy(root, work).ok_or_else(|| {
        CodecError::WrongFormat(
            "input does not start with a recognized pre-R13 AutoCAD `.dwg` header".into(),
        )
    })?;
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

    let mut header_attrs = BTreeMap::new();
    header_attrs.insert("version_tag".to_owned(), version.tag().to_owned());
    header_attrs.insert("release".to_owned(), version.release_label().to_owned());
    header_attrs.insert(
        "container_generation".to_owned(),
        ContainerGeneration::Legacy.label().to_owned(),
    );
    header_attrs.insert("codepage".to_owned(), codepage.to_string());
    let header_len = u64_from_index(if legacy_ver.has_table_directory() {
        legacy::header::LEGACY_HEADER_VARS_OFFSET
    } else {
        legacy::header::LEGACY_EARLY_VARS_OFFSET
    });
    let mut entries = vec![ContainerEntry {
        name: "file-header".to_owned(),
        role: ContainerRole::Metadata,
        storage: EntryStorage::verbatim(VerbatimLabel::Stored, header_len),
        attributes: header_attrs,
    }];

    if let Some(ent_span) = doc
        .header
        .entities_end
        .checked_sub(doc.header.entities_start)
        .filter(|&len| len > 0)
    {
        let mut attrs = BTreeMap::new();
        attrs.insert("records".to_owned(), doc.entities.len().to_string());
        entries.push(ContainerEntry {
            name: "entities".to_owned(),
            role: ContainerRole::ModelData,
            storage: EntryStorage::verbatim(VerbatimLabel::Stored, u64::from(ent_span)),
            attributes: attrs,
        });
    }
    if doc.header.blocks_size > 0 {
        let mut attrs = BTreeMap::new();
        attrs.insert("records".to_owned(), doc.block_entities.len().to_string());
        entries.push(ContainerEntry {
            name: "blocks".to_owned(),
            role: ContainerRole::ModelData,
            storage: EntryStorage::verbatim(
                VerbatimLabel::Stored,
                u64::from(doc.header.blocks_size),
            ),
            attributes: attrs,
        });
    }
    if doc.header.extras_size > 0 {
        let mut attrs = BTreeMap::new();
        attrs.insert("records".to_owned(), doc.extra_entities.len().to_string());
        entries.push(ContainerEntry {
            name: "extras".to_owned(),
            role: ContainerRole::ModelData,
            storage: EntryStorage::verbatim(
                VerbatimLabel::Stored,
                u64::from(doc.header.extras_size),
            ),
            attributes: attrs,
        });
    }

    let mut losses = Vec::new();
    if doc.header_crc_ok == Some(false) {
        losses.push(
            DwgLossCode::ContainerNoncanonical
                .note("pre-R13 file header CRC-16 does not match computed header checksum"),
        );
    }
    if doc.entities_sentinel_ok == Some(false) {
        losses.push(
            DwgLossCode::ContainerNoncanonical
                .note("pre-R13 ENTITIES section sentinel is missing or invalid"),
        );
    }

    let notes = vec![format!(
        "AutoCAD DWG {} ({}, {}, {} entity record(s))",
        version.tag(),
        version.release_label(),
        ContainerGeneration::Legacy.label(),
        doc.entities.len(),
    )];

    Ok(cadmpeg_ir::ContainerSummary::new(
        dialect::layers(version, declared),
        cadmpeg_ir::ContainerKind::Binary,
        entries,
        losses,
        notes,
    ))
}

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
) -> Result<Decoded, CodecError> {
    let work = WorkBudget::new(MAX_DIRECTORY_WORK.max(root.window().len()));
    if let Some(legacy_ver) = legacy::probe_version(root) {
        let Some(version) = legacy_ver.to_dwg_version() else {
            return Err(legacy_ver.unsupported_error());
        };
        return decode_legacy(ctx, token, root, version, &work);
    }

    let mut opened = container::open(ctx, root, !ctx.container_only(), &work)?;
    let mut losses = opened.losses.clone();
    let mut given_up = std::mem::take(&mut opened.given_up);
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let declared = container::declared_entries(&opened.header);
    let mut ir = CadIr::empty();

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

        let expand_cap = usize::try_from(ctx.per_expand_allowance()).unwrap_or(MAX_DATABASE_WORK);
        let logical_hint = metadata::total_section_bytes(&opened)
            .and_then(cadmpeg_core::decode::index_from_u64)
            .unwrap_or(0);
        let db_budget = compute_db_budget(logical_hint, root.window().len(), expand_cap);
        let db_work = WorkBudget::new(db_budget);

        let mut preview_image: Option<(&'static str, &'static str, Vec<u8>)> = None;
        let preview_part = ctx.run_part(|| {
            metadata::extract_preview(ctx, root, &opened, &db_work, &mut losses, &mut given_up)
        })?;
        let preview_opt = match preview_part {
            Ok(val) => val,
            Err(error) => {
                let part = Part::new("dwg", "metadata-section", root, [ArenaClass::Model])
                    .named("AcDb:Preview")
                    .digest_only();
                given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                losses.push(
                    DwgLossCode::MetadataUnreadable
                        .note("AcDb:Preview extraction failed and was skipped"),
                );
                None
            }
        };
        if let Some(preview) = preview_opt {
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

        let mut doc_props = DocumentProperties::default();
        let summary_part = ctx.run_part(|| {
            metadata::extract_summary_info(ctx, root, &opened, &db_work, &mut losses, &mut given_up)
        })?;
        let summary_opt = match summary_part {
            Ok(val) => val,
            Err(error) => {
                let part = Part::new("dwg", "metadata-section", root, [ArenaClass::Model])
                    .named("AcDb:SummaryInfo")
                    .digest_only();
                given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                losses.push(
                    DwgLossCode::MetadataUnreadable
                        .note("AcDb:SummaryInfo extraction failed and was skipped"),
                );
                None
            }
        };
        if let Some(summary) = summary_opt {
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

        let app_info_part = ctx.run_part(|| {
            metadata::extract_app_info(ctx, root, &opened, &db_work, &mut losses, &mut given_up)
        })?;
        let app_info_opt = match app_info_part {
            Ok(val) => val,
            Err(error) => {
                let part = Part::new("dwg", "metadata-section", root, [ArenaClass::Model])
                    .named("AcDb:AppInfo")
                    .digest_only();
                given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                losses.push(
                    DwgLossCode::MetadataUnreadable
                        .note("AcDb:AppInfo extraction failed and was skipped"),
                );
                None
            }
        };
        if let Some(app_info) = app_info_opt {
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
                match ctx.run_part(|| {
                    acds::read_acds_section(
                        ctx,
                        root,
                        &opened,
                        &db_work,
                        &mut losses,
                        &mut given_up,
                    )
                })? {
                    Ok(storage) => storage,
                    Err(error) => {
                        let part = Part::new("dwg", "acds-section", root, [ArenaClass::Model])
                            .named("AcDb:AcDsPrototype_1b")
                            .digest_only();
                        given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                        losses.push(DwgLossCode::AcisStorageMalformed.note(
                            "AcDb:AcDsPrototype_1b section failed to decode and was skipped",
                        ));
                        None
                    }
                }
            } else {
                None
            };
            if acds.is_none() {
                if let Some(acis_bytes) = acds_bytes {
                    let already_malformed = losses
                        .get(acds_start_losses..)
                        .unwrap_or(&[])
                        .iter()
                        .any(|n| n.code.local_code() == "acis-storage.malformed");
                    if !already_malformed {
                        losses.push(DwgLossCode::AcisStoragePending.note(format!(
                            "AcDb:AcDsPrototype_1b data storage section ({acis_bytes} bytes) declared without readable segment pages"
                        )));
                    }
                }
            }

            let mut db_read =
                database::read_database(ctx, root, &opened, &db_work, &mut losses, &mut given_up)?;
            structure::blocks::resolve_entmode3_owners(&mut db_read.db, &mut losses);
            if db_read.handle_crc_mismatches > 0 {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("dwg.handle_crc_mismatches"),
                    db_read.handle_crc_mismatches.to_string(),
                );
            }
            let preview_ref = preview_image
                .as_ref()
                .map(|(name, media, bytes)| (*name, *media, bytes.as_slice()));
            map_database_to_ir(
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
                &mut given_up,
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

    if ctx.replaced_text() {
        losses.push(DwgLossCode::TextReplaced.note(
            "file metadata or a section name holds UTF-16 text with an unpaired surrogate, stated as U+FFFD",
        ));
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(opened.header.version, declared),
        attributes,
    ));
    let mut source_fidelity = SourceFidelity::for_root(root);
    GivenUpPart::commit_all(given_up, ctx, &mut ir, &mut source_fidelity, &mut losses)?;
    ir.finalize();
    let mut body = DecodeBody::new(DecodeTransfer::at(
        ctx.depth(),
        ir.has_transferred_geometry(),
    ));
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
        let mut given_up = Vec::new();
        map_database_to_ir(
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
            &mut given_up,
        )?;
        ir.source = Some(SourceMeta::classified(
            dialect::layers(version, declared),
            attributes,
        ));
        let mut source_fidelity = SourceFidelity::for_root(root);
        GivenUpPart::commit_all(given_up, ctx, &mut ir, &mut source_fidelity, &mut losses)?;
        ir.finalize();
        let mut body = DecodeBody::new(DecodeTransfer::at(
            ctx.depth(),
            ir.has_transferred_geometry(),
        ));
        body.losses = losses;
        return Ok(Decoded {
            ir,
            body,
            source_fidelity,
        });
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(version, declared),
        attributes,
    ));
    ir.finalize();
    let source_fidelity = SourceFidelity::for_root(root);
    let mut body = DecodeBody::new(DecodeTransfer::at(
        ctx.depth(),
        ir.has_transferred_geometry(),
    ));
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
    given_up: &mut Vec<GivenUpPart>,
) -> Result<(), CodecError> {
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
    let display_only = structure::blocks::display_only_blocks(db);
    if !display_only.is_empty() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dwg.display_only_blocks_omitted"),
            display_only.len().to_string(),
        );
    }

    // Create all owned ProductDefinitions (root model space, paper-space
    // layouts, reusable blocks, and xrefs) once before mapping any entity so
    // every body, tessellation, solid, media wire, proxy, and annotation
    // receives its owning definition at birth.
    structure::blocks::seed_product_definitions(db, doc_props, &display_only, ir);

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
        crate::entities::solids::map_solids(ctx, ir, db, acds, &display_only, losses, given_up)?;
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

    // 5. Structure: attach metadata, occurrences, drawings, views, layers,
    //    dictionaries, and attributes onto the seeded definitions.
    structure::map_database_structure(ctx, token, db, doc_props, &display_only, ir, losses)?;

    // 6. Annotations: texts, dimensions, leaders, tolerances, tables, revclouds.
    crate::entities::notes::emit_notes(db, &display_only, ir, losses);

    // 6b. Bind EED and DICTIONARYVAR attributes after annotations exist so
    //     dimensions and other PMI entities receive their metadata directly.
    structure::metadata_objs::bind_eed_and_dictvars(ctx, token, db, ir, losses)?;

    // 7. Bind resolved appearances/colors/visibility across all bodies,
    //    occurrences, and PMI records.
    crate::looks::bind_all_appearances(db, &display_only, ir, losses);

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

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_budget_never_exceeds_per_expand_allowance() {
        assert_eq!(compute_db_budget(1024, 512, 4_096), 4_096);
        assert_eq!(compute_db_budget(0, 0, 1024), 1024);
        assert_eq!(
            compute_db_budget(0, 0, MAX_DATABASE_WORK),
            MAX_DIRECTORY_WORK
        );
    }
}
