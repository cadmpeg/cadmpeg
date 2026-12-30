// SPDX-License-Identifier: Apache-2.0
//! Autodesk Revit L0 document decode.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_container::compound::{CompoundEntry, CompoundSnapshot};
use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::basic_file_info::BasicFileInfo;
use crate::container::{
    self, insert_attribute, CONTENTS, FORMATS_PREFIX, GLOBAL_PREFIX, PARTITIONS_PREFIX, PART_ATOM,
    PROJECT_INFORMATION, REVIT_PREVIEW, TRANSMISSION_DATA,
};
use crate::dialect::{self, DocumentKind};
use crate::loss::RvtLossCode;
use crate::metadata::{self, PartAtomMetadata, MAX_PART_ATOM_BYTES, MAX_TRANSMISSION_DATA_BYTES};
use crate::preview::{self, MAX_PREVIEW_BYTES};

fn root_definition_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let snapshot = container::open(ctx, root)?;
    let mut losses = container::deviation_losses(&snapshot).collect::<Vec<_>>();
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let mut declared: Vec<(NonBlankString, String)> = Vec::new();

    let basic_info = container::read_basic_file_info(ctx, &snapshot, &mut losses)?;
    let kind = container::classify_kind(&snapshot, basic_info.as_ref());

    insert_attribute(
        &mut attributes,
        cadmpeg_core::nonblank_const!("rvt.document_kind"),
        kind.as_str().to_owned(),
    );
    if let Some(info) = &basic_info {
        record_basic_file_info(info, &mut attributes, &mut declared);
    }

    let mut ir = CadIr::empty();
    let source_fidelity = SourceFidelity::for_root(root);

    if !ctx.container_only() {
        read_part_atom_or_project_info(ctx, &snapshot, kind, &mut attributes, &mut losses)?;
        read_transmission_data(ctx, &snapshot, &mut attributes, &mut losses)?;
        if ctx.depth().scope().holds(ArenaClass::Model) {
            read_preview(ctx, &snapshot, &mut attributes, &mut ir, &mut losses)?;
            if !ir.model.assets.is_empty() {
                // discarded-value: stating the root definition on `ir` is the whole effect
                let _ = ir.state_root_definition(
                    ctx,
                    root_definition_id(),
                    ExternalDocument::default(),
                )?;
            }
        }
        record_pending_streams(&snapshot, &mut attributes, &mut losses)?;
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(kind, declared),
        attributes,
    ));
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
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
            cadmpeg_core::nonblank_const!("rvt.client_app"),
            client_app.clone(),
        );
    }
}

fn read_part_atom_or_project_info(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    kind: DocumentKind,
    attributes: &mut BTreeMap<NonBlankString, String>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let stream_name = match kind {
        DocumentKind::Family => PART_ATOM,
        DocumentKind::Project => PROJECT_INFORMATION,
    };
    let Some(entry) = snapshot.stream(stream_name) else {
        return Ok(());
    };
    let view = match container::read_bounded_stream(ctx, snapshot, entry, MAX_PART_ATOM_BYTES)? {
        Ok(view) => view,
        Err(reason) => {
            losses.push(RvtLossCode::PartAtomUnreadable.note(reason));
            return Ok(());
        }
    };
    let parsed = match kind {
        DocumentKind::Family => metadata::parse_part_atom_xml(ctx, view)?,
        DocumentKind::Project => metadata::parse_project_information(ctx, view)?,
    };
    match parsed {
        Ok(meta) => record_part_atom(&meta, attributes),
        Err(reason) => losses.push(RvtLossCode::PartAtomUnreadable.note(reason)),
    }
    Ok(())
}

fn record_part_atom(meta: &PartAtomMetadata, attributes: &mut BTreeMap<NonBlankString, String>) {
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
    if let Some(product_version) = &meta.product_version {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.product_version"),
            product_version.clone(),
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
    if let Some(organization_name) = &meta.organization_name {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.organization_name"),
            organization_name.clone(),
        );
    }
}

fn read_transmission_data(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let Some(entry) = snapshot.stream(TRANSMISSION_DATA) else {
        return Ok(());
    };
    let view =
        match container::read_bounded_stream(ctx, snapshot, entry, MAX_TRANSMISSION_DATA_BYTES)? {
            Ok(view) => view,
            Err(reason) => {
                losses.push(RvtLossCode::TransmissionDataUnreadable.note(reason));
                return Ok(());
            }
        };
    match metadata::parse_transmission_data(ctx, view)? {
        Ok(meta) => {
            if let Some(version) = meta.version {
                insert_attribute(
                    attributes,
                    cadmpeg_core::nonblank_const!("rvt.transmission_version"),
                    version,
                );
            }
            if let Some(is_transmitted) = meta.is_transmitted {
                insert_attribute(
                    attributes,
                    cadmpeg_core::nonblank_const!("rvt.is_transmitted"),
                    is_transmitted,
                );
            }
            let ref_count = meta.references.len();
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("rvt.external_reference_count"),
                ref_count.to_string(),
            );
            if meta.encoding_replaced {
                losses.push(RvtLossCode::TransmissionDataUnreadable.note(
                    "`TransmissionData` contains malformed UTF-16LE text replaced with U+FFFD",
                ));
            }
            if ref_count > 0 {
                losses.push(RvtLossCode::ExternalReferencesPending.note(format!(
                    "`TransmissionData` lists {ref_count} external file reference(s); external links are not decoded"
                )));
            }
        }
        Err(reason) => {
            losses.push(RvtLossCode::TransmissionDataUnreadable.note(reason));
        }
    }
    Ok(())
}

fn read_preview(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    ir: &mut CadIr,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let Some(entry) = snapshot.stream(REVIT_PREVIEW) else {
        return Ok(());
    };
    let view = match container::read_bounded_stream(ctx, snapshot, entry, MAX_PREVIEW_BYTES)? {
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
    if let Err(reason) = preview::attach_asset(ctx, &image, ir)? {
        losses.push(RvtLossCode::PreviewUnreadable.note(reason));
    }
    Ok(())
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
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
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
