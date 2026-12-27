// SPDX-License-Identifier: Apache-2.0
//! `AutoCAD` `.dwg` document decode.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::provenance::SourceMeta;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::container::{
    self, MAX_DIRECTORY_WORK, SECURITY_ENCRYPT_DATA, SECURITY_ENCRYPT_PROPERTIES,
};
use crate::dialect;
use crate::loss::DwgLossCode;
use crate::metadata;

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let work = WorkBudget::new(MAX_DIRECTORY_WORK.max(root.window().len()));
    let opened = container::open(ctx, root, !ctx.container_only(), &work)?;
    let mut losses = opened.losses.clone();
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let declared = container::declared_entries(&opened.header);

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
        if data_encrypted || props_encrypted || metadata::has_encrypted_section(&opened) {
            losses.push(DwgLossCode::SectionEncrypted.note(format!(
                "DWG file declares encrypted sections (security flags 0x{:04x}); encrypted content is not decoded",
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
        }

        if let Some(summary) = metadata::extract_summary_info(ctx, root, &opened, &mut losses)? {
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

        if let Some(app_info) = metadata::extract_app_info(ctx, root, &opened)? {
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

        if let Some(acis_bytes) = metadata::acis_storage_size(&opened) {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dwg.acis_storage_bytes"),
                acis_bytes.to_string(),
            );
            losses.push(DwgLossCode::AcisStoragePending.note(format!(
                "AcDb:AcDsPrototype_1b data storage section ({acis_bytes} bytes) found; ACIS/ASM body extraction is pending"
            )));
        }

        if metadata::has_pending_database_sections(&opened) {
            let has_objects = metadata::has_nonempty_section(&opened, "AcDb:AcDbObjects");
            let detail = if has_objects {
                "AcDb:AcDbObjects and drawing database sections found; entity and object decoding is pending"
            } else {
                "drawing header, class, or handle database sections found; entity and object decoding is pending"
            };
            losses.push(DwgLossCode::ObjectsPending.note(detail));
        }
    }

    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(
        dialect::layers(opened.header.version, declared),
        attributes,
    ));
    let source_fidelity = SourceFidelity::for_root(root);
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}
