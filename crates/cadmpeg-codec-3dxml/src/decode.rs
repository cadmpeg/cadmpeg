// SPDX-License-Identifier: Apache-2.0
//! Decode of a `3DXML` input into [`cadmpeg_ir::CadIr`]: the container, the
//! documents and product structure, then one stage per kind of content.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_container::{ArchiveSnapshot, ZipCompression};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{CadIr, SourceFidelity, SourceMeta};

use crate::appearance::AppearanceCache;
use crate::container::{
    self, collect_manifest_declared, collect_model_declared, insert_attribute, OpenedSource,
    MAX_ROOT_XML_BYTES,
};
use crate::loss::ThreeDxmlLossCode;
use crate::package::{ArchiveMemberCounts, Package, ProductGraphMaps, Sink};
use crate::xml::{self, ModelInventory};
use crate::{binary, documents, exact, mesh, structure, view_stage};

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    parts: Option<exact::PartDecoder>,
) -> Result<Decoded, CodecError> {
    let opened = container::open(ctx, root)?;
    let mut losses = opened.losses;
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let mut declared: Vec<(NonBlankString, String)> = Vec::new();

    let mut inline_bytes_used = 0_usize;
    let (dialect, inventory, archive_counts, archive_ctx) = match &opened.source {
        OpenedSource::Archive {
            snapshot,
            manifest_member,
            manifest,
        } => {
            let counts =
                ArchiveMemberCounts::from_snapshot(ctx, root, snapshot, !ctx.container_only())?;
            record_archive_attributes(&counts, &mut attributes);
            if !container::is_manifest_name(manifest_member) {
                insert_attribute(
                    &mut attributes,
                    cadmpeg_core::nonblank_const!("3dxml.manifest_member"),
                    manifest_member.clone(),
                );
            }
            if let Some(info) = manifest.as_deref() {
                collect_manifest_declared(info, &mut declared);
                record_manifest_attributes(info, &mut attributes);
            }

            let root_member = manifest.as_deref().map(|info| info.root_member.as_str());
            let inventory = match root_member {
                Some(member) if !ctx.container_only() => read_archive_root_document(
                    ctx,
                    snapshot,
                    member,
                    &mut inline_bytes_used,
                    &mut losses,
                )?,
                _ => None,
            };
            let dialect = container::classify_archive_dialect(
                snapshot,
                manifest.as_deref(),
                inventory.as_ref(),
            );
            (
                dialect,
                inventory,
                Some(counts),
                Some((snapshot, root_member)),
            )
        }
        OpenedSource::StandaloneXml { view } => {
            let inventory = if ctx.container_only() {
                None
            } else {
                read_standalone_root_document(ctx, *view, &mut inline_bytes_used, &mut losses)?
            };
            let dialect = container::classify_standalone_dialect(inventory.as_ref());
            (dialect, inventory, None, None)
        }
    };

    let member_index = archive_ctx.map(|(snapshot, _)| container::MemberIndex::build(snapshot));
    let mut inventory = inventory;
    if let Some(inventory) = &mut inventory {
        documents::resolve(
            ctx,
            archive_ctx.map(|(snapshot, _)| snapshot),
            member_index.as_ref(),
            archive_ctx.and_then(|(_, root_member)| root_member),
            inventory,
            &mut inline_bytes_used,
            &mut losses,
        )?;
    }
    if let Some(inventory) = &inventory {
        collect_model_declared(inventory, &mut declared);
        record_model_attributes(inventory, &mut attributes);
    }

    let mut ir = CadIr::empty();
    let mut source_fidelity = SourceFidelity::for_root(root);
    let mut part_reports = Vec::new();
    if !ctx.container_only() {
        let empty = ModelInventory::default();
        let graph = match &inventory {
            Some(inventory) => structure::build(ctx, inventory, &mut ir, &mut losses)?,
            None => ProductGraphMaps::default(),
        };
        let package = Package {
            snapshot: archive_ctx.map(|(snapshot, _)| snapshot),
            member_index: member_index.as_ref(),
            root_member: archive_ctx.and_then(|(_, root_member)| root_member),
            inventory: inventory.as_ref().unwrap_or(&empty),
            graph: &graph,
            counts: archive_counts.as_ref(),
        };
        let mut appearances = AppearanceCache::default();
        let mut sink = Sink {
            ir: &mut ir,
            appearances: &mut appearances,
            losses: &mut losses,
        };
        let mut meshes = mesh::lower(ctx, &package, &mut inline_bytes_used, &mut sink)?;
        view_stage::lower(ctx, &package, &mut sink, &mut meshes)?;
        mesh::finish(ctx, &package, &mut sink, &mut meshes)?;
        binary::lower(ctx, &package, &mut sink, &mut meshes)?;
        part_reports = exact::lower(ctx, &package, &mut sink, &mut source_fidelity, parts)?;
        if appearances.alpha_refused {
            losses.push(
                ThreeDxmlLossCode::AppearanceAlphaRefused
                    .note("a stored colour alpha is outside 0 to 1; the colour is kept opaque"),
            );
        }
        mesh::report(&package, &meshes, &mut losses);
    }

    ir.source = Some(SourceMeta::classified(dialect.layers(declared), attributes));
    ir.finalize();

    let mut body = DecodeBody::new(DecodeTransfer::at(
        ctx.depth(),
        ir.has_transferred_geometry(),
    ));
    body.losses = losses;
    for (name, part) in part_reports {
        append_part_report(&mut body, &name, part);
    }

    Ok(Decoded {
        ir,
        source_fidelity,
        body,
    })
}

/// Adds the report of the embedded part `name`, whose records are already in
/// the model. Its losses, notes and ledger sources name the part.
fn append_part_report(body: &mut DecodeBody, name: &str, part: DecodeBody) {
    body.losses.extend(part.losses.into_iter().map(|mut loss| {
        loss.message = format!("part `{name}`: {}", loss.message);
        loss
    }));
    body.notes.extend(
        part.notes
            .into_iter()
            .map(|note| format!("part `{name}`: {note}")),
    );
    for entry in part.transfer_ledger.entries {
        body.transfer_ledger
            .record(format!("{name}: {}", entry.source), entry.outcome);
    }
}

fn record_manifest_attributes(
    info: &xml::ManifestInfo,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("3dxml.root_member"),
        info.root_member.clone(),
    );
    if let Some(with_authoring) = info.with_authoring_data {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.with_authoring_data"),
            with_authoring.to_string(),
        );
    }
    for (name, value) in &info.fields {
        if let Some(key) = NonBlankString::new(format!("3dxml.manifest.{name}")) {
            insert_attribute(attributes, key, value.clone());
        }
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
    if counts.xml_3drep > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.xml_3drep_count"),
            counts.xml_3drep.to_string(),
        );
    }
    let binary_3drep = counts.binary_3drep_count();
    if binary_3drep > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.binary_3drep_count"),
            binary_3drep.to_string(),
        );
    }
    if counts.unprobed_3drep > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.unprobed_3drep_count"),
            counts.unprobed_3drep.to_string(),
        );
    }
    if counts.cgr > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.cgr_member_count"),
            counts.cgr.to_string(),
        );
    }
    if counts.catpart > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.catpart_member_count"),
            counts.catpart.to_string(),
        );
    }
    if counts.catshape > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.catshape_member_count"),
            counts.catshape.to_string(),
        );
    }
    if counts.catproduct > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.catproduct_member_count"),
            counts.catproduct.to_string(),
        );
    }

    let mut classes = Vec::new();
    for (label, count) in [
        ("xml_3drep", counts.xml_3drep),
        ("binary_3drep", binary_3drep),
        ("cgr", counts.cgr),
        ("catpart", counts.catpart),
        ("catshape", counts.catshape),
        ("catproduct", counts.catproduct),
        ("catdrawing", counts.catdrawing),
        ("catmaterial", counts.catmaterial),
    ] {
        if count > 0 {
            classes.push(format!("{label}={count}"));
        }
    }
    if !classes.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.payload_classes"),
            classes.join(","),
        );
    }
}

fn record_model_attributes(
    inventory: &ModelInventory,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    let header = &inventory.header;
    for (key, value) in [
        (
            cadmpeg_core::nonblank_const!("3dxml.schema_version"),
            &header.schema_version,
        ),
        (cadmpeg_core::nonblank_const!("3dxml.title"), &header.title),
        (
            cadmpeg_core::nonblank_const!("3dxml.author"),
            &header.author,
        ),
        (
            cadmpeg_core::nonblank_const!("3dxml.generator"),
            &header.generator,
        ),
        (
            cadmpeg_core::nonblank_const!("3dxml.created"),
            &header.created,
        ),
        (
            cadmpeg_core::nonblank_const!("3dxml.root_id"),
            &inventory.root_id,
        ),
    ] {
        if let Some(value) = value {
            insert_attribute(attributes, key, value.clone());
        }
    }
    for (key, count) in [
        (
            cadmpeg_core::nonblank_const!("3dxml.reference_3d_count"),
            inventory.reference_3d_count,
        ),
        (
            cadmpeg_core::nonblank_const!("3dxml.instance_3d_count"),
            inventory.instance_3d_count,
        ),
        (
            cadmpeg_core::nonblank_const!("3dxml.reference_rep_count"),
            inventory.reference_rep_count,
        ),
        (
            cadmpeg_core::nonblank_const!("3dxml.instance_rep_count"),
            inventory.instance_rep_count,
        ),
        (
            cadmpeg_core::nonblank_const!("3dxml.material_ref_count"),
            inventory.material_ref_count,
        ),
        (
            cadmpeg_core::nonblank_const!("3dxml.rep_image_count"),
            inventory.rep_image_count,
        ),
    ] {
        if count > 0 {
            insert_attribute(attributes, key, count.to_string());
        }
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
}

fn read_archive_root_document<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &ArchiveSnapshot<'a>,
    root_member: &str,
    inline_bytes_used: &mut usize,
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
    let entry_name = entry.name.clone();
    let outcome = ctx.run_part(|| {
        let view = snapshot.open(ctx, &entry_name)?;
        if u64_from_index(view.window().len()) > MAX_ROOT_XML_BYTES {
            return Ok(None);
        }
        xml::parse_model_xml(ctx, view.window(), inline_bytes_used).map(Some)
    })?;
    match outcome {
        Ok(Some(inventory)) => Ok(Some(inventory)),
        Ok(None) => {
            losses.push(ThreeDxmlLossCode::RootDocumentUnreadable.note(format!(
                "root document `{entry_name}` exceeds admission bounds"
            )));
            Ok(None)
        }
        Err(error) => {
            losses.push(ThreeDxmlLossCode::RootDocumentUnreadable.note(format!(
                "root document `{entry_name}` could not be read: {error}"
            )));
            Ok(None)
        }
    }
}

fn read_standalone_root_document(
    ctx: &DecodeContext<'_>,
    view: View<'_>,
    inline_bytes_used: &mut usize,
    losses: &mut Vec<LossNote>,
) -> Result<Option<ModelInventory>, CodecError> {
    if u64_from_index(view.window().len()) > MAX_ROOT_XML_BYTES {
        losses.push(
            ThreeDxmlLossCode::RootDocumentUnreadable
                .note("standalone `Model_3dxml` document exceeds admission size bound"),
        );
        return Ok(None);
    }
    match xml::parse_model_xml(ctx, view.window(), inline_bytes_used) {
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
