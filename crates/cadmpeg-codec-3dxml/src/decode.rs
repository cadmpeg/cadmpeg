// SPDX-License-Identifier: Apache-2.0
//! `3DXML` container and header/inventory decode.

use std::collections::BTreeMap;

use cadmpeg_container::{ArchiveSnapshot, ZipCompression};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::provenance::SourceMeta;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::container::{
    self, collect_model_declared, insert_attribute, OpenedSource, MAX_ROOT_XML_BYTES,
};
use crate::dialect::ThreeDxmlDialect;
use crate::loss::ThreeDxmlLossCode;
use crate::xml::{self, ModelInventory};

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let opened = container::open(ctx, root)?;
    let mut losses = opened.losses;
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let mut declared: Vec<(NonBlankString, String)> = Vec::new();

    let (dialect, inventory, archive_counts) = match &opened.source {
        OpenedSource::Archive { snapshot, manifest } => {
            let counts = ArchiveMemberCounts::from_snapshot(snapshot);
            record_archive_attributes(&counts, &mut attributes);
            if let Some(info) = manifest {
                insert_attribute(
                    &mut attributes,
                    cadmpeg_core::nonblank_const!("3dxml.root_member"),
                    info.root_member.clone(),
                );
                declared.push((
                    cadmpeg_core::nonblank_const!("root_member"),
                    info.root_member.clone(),
                ));
                if let Some(date) = &info.date {
                    insert_attribute(
                        &mut attributes,
                        cadmpeg_core::nonblank_const!("3dxml.manifest_date"),
                        date.clone(),
                    );
                    declared.push((cadmpeg_core::nonblank_const!("manifest_date"), date.clone()));
                }
                if let Some(with_authoring) = &info.with_authoring_data {
                    insert_attribute(
                        &mut attributes,
                        cadmpeg_core::nonblank_const!("3dxml.with_authoring_data"),
                        with_authoring.clone(),
                    );
                    declared.push((
                        cadmpeg_core::nonblank_const!("with_authoring_data"),
                        with_authoring.clone(),
                    ));
                }
            }

            let inventory = if ctx.container_only() {
                None
            } else if let Some(info) = manifest {
                read_archive_root_document(ctx, snapshot, &info.root_member, &mut losses)?
            } else {
                None
            };
            (ThreeDxmlDialect::Archive, inventory, Some(counts))
        }
        OpenedSource::StandaloneXml { view } => {
            let inventory = if ctx.container_only() {
                None
            } else {
                read_standalone_root_document(ctx, *view, &mut losses)?
            };
            (ThreeDxmlDialect::Xml, inventory, None)
        }
    };

    if let Some(inventory) = &inventory {
        collect_model_declared(inventory, &mut declared);
        record_model_attributes(inventory, &mut attributes);
    }

    if !ctx.container_only() {
        emit_pending_losses(inventory.as_ref(), archive_counts.as_ref(), &mut losses);
    }

    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(dialect.layers(declared), attributes));
    ir.finalize();

    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = losses;

    Ok(Decoded {
        ir,
        source_fidelity: SourceFidelity::for_root(root),
        body,
    })
}

#[derive(Debug, Default)]
struct ArchiveMemberCounts {
    total: u64,
    representations: u64,
    auxiliary_3dxml: u64,
    images: u64,
}

impl ArchiveMemberCounts {
    fn from_snapshot(snapshot: &ArchiveSnapshot<'_>) -> Self {
        let mut counts = Self::default();
        for entry in snapshot.entries() {
            if entry.is_folder() {
                continue;
            }
            counts.total = counts.total.checked_add(1).unwrap_or(counts.total);
            if container::is_rep_member(&entry.name) {
                counts.representations = counts
                    .representations
                    .checked_add(1)
                    .unwrap_or(counts.representations);
            } else if container::has_extension(&entry.name, "3dxml") {
                counts.auxiliary_3dxml = counts
                    .auxiliary_3dxml
                    .checked_add(1)
                    .unwrap_or(counts.auxiliary_3dxml);
            } else if container::is_image_member(&entry.name) {
                counts.images = counts.images.checked_add(1).unwrap_or(counts.images);
            }
        }
        counts
    }
}

fn record_archive_attributes(
    counts: &ArchiveMemberCounts,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("3dxml.archive_member_count"),
        counts.total.to_string(),
    );
    if counts.representations > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.rep_member_count"),
            counts.representations.to_string(),
        );
    }
}

fn record_model_attributes(
    inventory: &ModelInventory,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    if let Some(version) = &inventory.header.schema_version {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.schema_version"),
            version.clone(),
        );
    }
    if let Some(title) = &inventory.header.title {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.title"),
            title.clone(),
        );
    }
    if let Some(author) = &inventory.header.author {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.author"),
            author.clone(),
        );
    }
    if let Some(generator) = &inventory.header.generator {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.generator"),
            generator.clone(),
        );
    }
    if let Some(created) = &inventory.header.created {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.created"),
            created.clone(),
        );
    }
    if let Some(root_id) = &inventory.root_id {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.root_id"),
            root_id.clone(),
        );
    }
    if inventory.reference_3d_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.reference_3d_count"),
            inventory.reference_3d_count.to_string(),
        );
    }
    if inventory.instance_3d_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.instance_3d_count"),
            inventory.instance_3d_count.to_string(),
        );
    }
    if inventory.reference_rep_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.reference_rep_count"),
            inventory.reference_rep_count.to_string(),
        );
    }
    if inventory.instance_rep_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.instance_rep_count"),
            inventory.instance_rep_count.to_string(),
        );
    }
    if !inventory.rep_formats.is_empty() {
        let formats = inventory
            .rep_formats
            .iter()
            .map(|(format, count)| format!("{format}={count}"))
            .collect::<Vec<_>>()
            .join(",");
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.rep_formats"),
            formats,
        );
    }
    if inventory.material_ref_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.material_ref_count"),
            inventory.material_ref_count.to_string(),
        );
    }
    if inventory.rep_image_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.rep_image_count"),
            inventory.rep_image_count.to_string(),
        );
    }
}

fn read_archive_root_document(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    root_member: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Option<ModelInventory>, CodecError> {
    let Some(entry) = container::resolve_member_name(snapshot, root_member) else {
        losses.push(ThreeDxmlLossCode::RootDocumentMissing.note(format!(
            "manifest `<Root>` member `{root_member}` is absent from the archive"
        )));
        return Ok(None);
    };
    if entry.encrypted
        || entry.uncompressed_size > MAX_ROOT_XML_BYTES
        || !matches!(
            entry.compression,
            ZipCompression::Stored | ZipCompression::Deflate | ZipCompression::Zstd
        )
    {
        losses.push(ThreeDxmlLossCode::RootDocumentUnreadable.note(format!(
            "root document `{}` exceeds admission bounds or uses an unsupported method",
            entry.name
        )));
        return Ok(None);
    }
    let view = match snapshot.open(ctx, &entry.name) {
        Ok(view) => view,
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
        Err(error) => {
            losses.push(ThreeDxmlLossCode::RootDocumentUnreadable.note(format!(
                "root document `{}` could not be expanded: {error}",
                entry.name
            )));
            return Ok(None);
        }
    };
    match xml::parse_model_xml(ctx, view.window()) {
        Ok(inventory) => Ok(Some(inventory)),
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => Err(error),
        Err(error) => {
            losses.push(ThreeDxmlLossCode::RootDocumentUnreadable.note(format!(
                "root document `{}` could not be parsed: {error}",
                entry.name
            )));
            Ok(None)
        }
    }
}

fn read_standalone_root_document(
    ctx: &DecodeContext<'_>,
    view: View<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<ModelInventory>, CodecError> {
    if u64_from_index(view.window().len()) > MAX_ROOT_XML_BYTES {
        losses.push(
            ThreeDxmlLossCode::RootDocumentUnreadable
                .note("standalone `Model_3dxml` document exceeds admission size bound"),
        );
        return Ok(None);
    }
    match xml::parse_model_xml(ctx, view.window()) {
        Ok(inventory) => Ok(Some(inventory)),
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => Err(error),
        Err(error) => {
            losses.push(ThreeDxmlLossCode::RootDocumentUnreadable.note(format!(
                "standalone `Model_3dxml` document could not be parsed: {error}"
            )));
            Ok(None)
        }
    }
}

fn emit_pending_losses(
    inventory: Option<&ModelInventory>,
    archive_counts: Option<&ArchiveMemberCounts>,
    losses: &mut Vec<LossNote>,
) {
    let rep_member_count = archive_counts.map_or(0, |counts| counts.representations);
    let rep_decl_count = inventory.map_or(0, |inv| inv.reference_rep_count);
    if rep_member_count > 0 || rep_decl_count > 0 {
        losses.push(ThreeDxmlLossCode::BodyDecodePending.note(format!(
            "3DXML representation geometry ({rep_decl_count} ReferenceRep declaration(s), {rep_member_count} representation archive member(s)) is not decoded into neutral geometry"
        )));
    }

    let ref_3d_count = inventory.map_or(0, |inv| inv.reference_3d_count);
    let inst_3d_count = inventory.map_or(0, |inv| inv.instance_3d_count);
    let inst_rep_count = inventory.map_or(0, |inv| inv.instance_rep_count);
    if ref_3d_count > 0 || inst_3d_count > 0 || inst_rep_count > 0 {
        losses.push(ThreeDxmlLossCode::AssemblyDecodePending.note(format!(
            "3DXML product structure ({ref_3d_count} Reference3D, {inst_3d_count} Instance3D, {inst_rep_count} InstanceRep) is not decoded into neutral occurrences"
        )));
    }

    let mat_ref_count = inventory.map_or(0, |inv| inv.material_ref_count);
    let rep_img_count = inventory.map_or(0, |inv| inv.rep_image_count);
    let default_view = inventory.is_some_and(|inv| inv.default_view_present);
    let aux_3dxml = archive_counts.map_or(0, |counts| counts.auxiliary_3dxml);
    let image_members = archive_counts.map_or(0, |counts| counts.images);
    if mat_ref_count > 0 || rep_img_count > 0 || default_view || aux_3dxml > 1 || image_members > 0
    {
        losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(
            "3DXML material, texture, and appearance definitions are not decoded into neutral materials",
        ));
    }
}
