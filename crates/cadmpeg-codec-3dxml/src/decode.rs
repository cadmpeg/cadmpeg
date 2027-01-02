// SPDX-License-Identifier: Apache-2.0
//! `3DXML` and `3DEXPERIENCE` `.3dxc` container, metadata, payload
//! classification, and product-structure decode into [`cadmpeg_ir::CadIr`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::{ArchiveSnapshot, ZipCompression};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::ids::{AppearanceBindingId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart};
use cadmpeg_ir::{CadIr, ExternalDocument, SourceFidelity, SourceMeta};

use crate::container::{
    self, collect_manifest_declared, collect_model_declared, insert_attribute, OpenedSource,
    RepPayloadKind, MAX_AUX_XML_BYTES, MAX_REP_XML_BYTES, MAX_ROOT_XML_BYTES,
};
use crate::loss::ThreeDxmlLossCode;
use crate::materials::{MaterialCatalog, MaterialSink, MaterialStats};
use crate::tessellation::{self, AppearanceCache, ParsedXmlRep, RepLowerSink};
use crate::views;
use crate::xml::{self, ModelInventory, RepRefRecord};

// resource-cap: MAX_PROBED_REP_MEMBERS = 4
const MAX_PROBED_REP_MEMBERS: usize = 256;

// resource-cap: MAX_DECODED_XML_REPS = 4
const MAX_DECODED_XML_REPS: usize = 4096;

// resource-cap: MAX_AUX_XML_DOCS = 4
const MAX_AUX_XML_DOCS: usize = 64;

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let opened = container::open(ctx, root)?;
    let mut losses = opened.losses;
    let mut given_up = opened.given_up;
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let mut declared: Vec<(NonBlankString, String)> = Vec::new();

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

            let inventory = if ctx.container_only() {
                None
            } else if let Some(info) = manifest.as_deref() {
                read_archive_document(ctx, root, snapshot, info, &mut losses, &mut given_up)?
            } else {
                None
            };
            let dialect = container::classify_archive_dialect(
                snapshot,
                manifest.as_deref(),
                inventory.as_ref(),
            );
            let root_member = manifest
                .as_deref()
                .and_then(|info| info.root_member.as_deref());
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
                read_standalone_root_document(ctx, *view, &mut losses)?
            };
            let dialect = container::classify_standalone_dialect(inventory.as_ref());
            (dialect, inventory, None, None)
        }
    };

    if let Some(inventory) = &inventory {
        collect_model_declared(inventory, &mut declared);
        record_model_attributes(inventory, &mut attributes);
    }

    let mut ir = CadIr::empty();
    let mut structure_stats = ProductStructureStats::default();
    let mut tess_stats = TessellationStats::default();
    let mut mat_stats = MaterialStats::default();
    if !ctx.container_only() {
        let mut appearances = AppearanceCache::default();
        if let Some(inventory) = &inventory {
            let (stats, graph) = build_product_structure(ctx, inventory, &mut ir)?;
            structure_stats = stats;

            let mut decode_sink = DecodeSink {
                ir: &mut ir,
                losses: &mut losses,
                given_up: &mut given_up,
            };
            tess_stats = lower_representations(
                ctx,
                root,
                archive_ctx.map(|(snap, _)| snap),
                inventory,
                &graph,
                &mut appearances,
                &mut decode_sink,
            )?;

            let catalog = load_material_catalog(
                ctx,
                root,
                archive_ctx,
                inventory,
                &mut mat_stats,
                &mut decode_sink,
            )?;
            let mut view_sink = ViewApplySink {
                graph: &graph,
                catalog: &catalog,
                appearances: &mut appearances,
                ir: &mut ir,
                mat_stats: &mut mat_stats,
                losses: &mut losses,
            };
            apply_default_view_properties(ctx, inventory, &mut view_sink)?;
            let root_def_id = graph
                .root_def_index
                .and_then(|idx| ir.model.product_definitions.get(idx))
                .map(|def| def.id.clone());
            views::lower_viewpoints(ctx, &inventory.viewpoints, root_def_id.as_ref(), &mut ir)?;
            // If all material domains in the catalog resolved cleanly and we had no failures,
            // keep has_opaque_material_payload accurate.
            if !catalog.opaque_domain_ids.is_empty() {
                mat_stats.has_opaque_material_payload = true;
            }
        }
        if appearances.alpha_refused {
            losses.push(
                ThreeDxmlLossCode::AppearanceAlphaRefused
                    .note("a stored colour alpha is outside 0 to 1; the colour is kept opaque"),
            );
        }
        emit_losses(
            inventory.as_ref(),
            archive_counts.as_ref(),
            &structure_stats,
            &tess_stats,
            &mat_stats,
            &mut losses,
        );
    }

    ir.source = Some(SourceMeta::classified(dialect.layers(declared), attributes));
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
        source_fidelity,
        body,
    })
}

#[derive(Debug, Default)]
struct ArchiveMemberCounts {
    total: u64,
    representations: u64,
    xml_3drep: u64,
    binary_tess_3drep: u64,
    binary_catia_3drep: u64,
    cgr: u64,
    catpart: u64,
    catshape: u64,
    catproduct: u64,
    catdrawing: u64,
    catmaterial: u64,
    authoring_streams: u64,
    auxiliary_3dxml: u64,
    auxiliary_3dxc: u64,
    images: u64,
}

impl ArchiveMemberCounts {
    fn from_snapshot(
        ctx: &DecodeContext<'_>,
        root: View<'_>,
        snapshot: &ArchiveSnapshot<'_>,
        probe_payloads: bool,
    ) -> Result<Self, CodecError> {
        let mut counts = Self::default();
        let mut probed: usize = 0;

        for entry in snapshot.entries() {
            if entry.is_folder() {
                continue;
            }
            increment_u64(&mut counts.total);
            let name = &entry.name;
            if container::has_extension(name, "3drep") {
                let mut is_xml_techrep = false;
                if probe_payloads && probed < MAX_PROBED_REP_MEMBERS {
                    probed = probed.checked_add(1).unwrap_or(probed);
                    match container::probe_rep_payload_kind(ctx, root, entry)? {
                        Some(RepPayloadKind::XmlTessellated) => {
                            increment_u64(&mut counts.xml_3drep);
                        }
                        Some(RepPayloadKind::XmlTechrep) => {
                            is_xml_techrep = true;
                        }
                        Some(RepPayloadKind::BinaryCatiaV5V6) => {
                            increment_u64(&mut counts.binary_catia_3drep);
                        }
                        Some(
                            RepPayloadKind::BinaryCgr
                            | RepPayloadKind::BinaryUvr
                            | RepPayloadKind::BinaryOpaque,
                        ) => {
                            increment_u64(&mut counts.binary_tess_3drep);
                        }
                        None => {}
                    }
                }
                if !is_xml_techrep {
                    increment_u64(&mut counts.representations);
                }
            } else if container::has_extension(name, "cgr") {
                increment_u64(&mut counts.representations);
                increment_u64(&mut counts.cgr);
            } else if container::has_extension(name, "catpart") {
                increment_u64(&mut counts.catpart);
            } else if container::has_extension(name, "catshape") {
                increment_u64(&mut counts.catshape);
            } else if container::has_extension(name, "catproduct") {
                increment_u64(&mut counts.catproduct);
            } else if container::has_extension(name, "catdrawing") {
                increment_u64(&mut counts.catdrawing);
            } else if container::has_extension(name, "catmaterial") {
                increment_u64(&mut counts.catmaterial);
            } else if container::is_authoring_stream_member(name) {
                increment_u64(&mut counts.authoring_streams);
            } else if container::has_extension(name, "3dxml") {
                increment_u64(&mut counts.auxiliary_3dxml);
            } else if container::has_extension(name, "3dxc") {
                increment_u64(&mut counts.auxiliary_3dxc);
            } else if container::is_image_member(name) {
                increment_u64(&mut counts.images);
            }
        }
        Ok(counts)
    }

    fn authored_payload_count(&self) -> u64 {
        sum_u64([
            self.catpart,
            self.catshape,
            self.catproduct,
            self.catdrawing,
            self.binary_catia_3drep,
            self.authoring_streams,
        ])
    }

    fn binary_3drep_count(&self) -> u64 {
        sum_u64([self.binary_tess_3drep, self.binary_catia_3drep])
    }

    fn opaque_tessellation_count(&self) -> u64 {
        sum_u64([self.cgr, self.binary_tess_3drep])
    }
}

#[derive(Debug, Default)]
struct ProductStructureStats {
    dangling_links: u64,
    cyclic_links: u64,
    duplicate_refs: Vec<(String, usize)>,
    missing_refs: Vec<String>,
}

#[derive(Debug, Default)]
struct ProductGraphMaps {
    def_index_by_xml_id: BTreeMap<String, usize>,
    occ_index_by_xml_id: BTreeMap<String, usize>,
    root_def_index: Option<usize>,
}

#[derive(Debug, Default)]
struct TessellationStats {
    decoded_xml_rep_decls: u64,
    decoded_xml_rep_members: BTreeSet<String>,
    missing_or_failed_xml_reps: u64,
}

struct ViewApplySink<'a> {
    graph: &'a ProductGraphMaps,
    catalog: &'a MaterialCatalog,
    appearances: &'a mut AppearanceCache,
    ir: &'a mut CadIr,
    mat_stats: &'a mut MaterialStats,
    losses: &'a mut Vec<LossNote>,
}

fn record_manifest_attributes(
    info: &xml::ManifestInfo,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    if let Some(root_member) = &info.root_member {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.root_member"),
            root_member.clone(),
        );
    }
    if let Some(date) = &info.date {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.manifest_date"),
            date.clone(),
        );
    }
    if let Some(with_authoring) = &info.with_authoring_data {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.with_authoring_data"),
            with_authoring.clone(),
        );
    }
    if let Some(package_format) = &info.package_format {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.package_format"),
            package_format.clone(),
        );
    }
    if let Some(package_version) = &info.package_version {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.package_version"),
            package_version.clone(),
        );
    }
    if let Some(platform) = &info.platform {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.platform"),
            platform.clone(),
        );
    }
    if !info.exported_files.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.manifest_exported_file_count"),
            info.exported_files.len().to_string(),
        );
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
    if counts.authoring_streams > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.authoring_stream_member_count"),
            counts.authoring_streams.to_string(),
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
        ("authoring_stream", counts.authoring_streams),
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
    if let Some(modified) = &inventory.header.modified {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.modified"),
            modified.clone(),
        );
    }
    if let Some(comment) = &inventory.header.comment {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.comment"),
            comment.clone(),
        );
    }
    if let Some(package_format) = &inventory.header.package_format {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.package_format"),
            package_format.clone(),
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
    if inventory.product_3d_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.product_3d_count"),
            inventory.product_3d_count.to_string(),
        );
    }
    if inventory.vpm_reference_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.vpm_reference_count"),
            inventory.vpm_reference_count.to_string(),
        );
    }
    if inventory.vpm_instance_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.vpm_instance_count"),
            inventory.vpm_instance_count.to_string(),
        );
    }
    if inventory.vpm_rep_reference_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.vpm_rep_reference_count"),
            inventory.vpm_rep_reference_count.to_string(),
        );
    }
    if inventory.vpm_rep_instance_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.vpm_rep_instance_count"),
            inventory.vpm_rep_instance_count.to_string(),
        );
    }
    if inventory.cat_3d_rep_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.cat_3d_rep_count"),
            inventory.cat_3d_rep_count.to_string(),
        );
    }
    if inventory.cat_part_rep_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.cat_part_rep_count"),
            inventory.cat_part_rep_count.to_string(),
        );
    }
    if inventory.authoring_stream_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("3dxml.authoring_stream_count"),
            inventory.authoring_stream_count.to_string(),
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

fn read_archive_document(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    manifest: &xml::ManifestInfo,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<ModelInventory>, CodecError> {
    if let Some(root_member) = &manifest.root_member {
        return read_archive_root_document(ctx, root, snapshot, root_member, losses, given_up);
    }
    if manifest.inline_model_document {
        return read_archive_root_document(
            ctx,
            root,
            snapshot,
            &manifest.manifest_member,
            losses,
            given_up,
        );
    }
    if manifest.is_3dxc_package {
        if let Some(candidate) = snapshot.entries().iter().find(|entry| {
            !entry.is_folder()
                && !entry.name.eq_ignore_ascii_case(&manifest.manifest_member)
                && (container::has_extension(&entry.name, "3dxml")
                    || container::has_extension(&entry.name, "3dxc"))
        }) {
            return read_archive_root_document(
                ctx,
                root,
                snapshot,
                &candidate.name,
                losses,
                given_up,
            );
        }
    }
    Ok(None)
}

fn read_archive_root_document(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    root_member: &str,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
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
        xml::parse_model_xml(ctx, view.window())
    })?;
    match outcome {
        Ok(inventory) => Ok(Some(inventory)),
        Err(error) => {
            let part = container::entry_part(root, snapshot, &entry_name);
            losses.push(ThreeDxmlLossCode::RootDocumentUnreadable.note(format!(
                "root document `{entry_name}` could not be read: {error}"
            )));
            given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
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

fn build_product_structure(
    ctx: &DecodeContext<'_>,
    inventory: &ModelInventory,
    ir: &mut CadIr,
) -> Result<(ProductStructureStats, ProductGraphMaps), CodecError> {
    let mut stats = ProductStructureStats::default();
    let mut graph = ProductGraphMaps::default();
    if inventory.product_refs.is_empty() {
        return Ok((stats, graph));
    }

    // Deduplicate product references by XML id, preserving document order.
    let mut unique_refs = Vec::new();
    let mut id_to_index: BTreeMap<&str, usize> = BTreeMap::new();
    for (position, product) in inventory.product_refs.iter().enumerate() {
        if id_to_index.contains_key(product.id.as_str()) {
            stats
                .duplicate_refs
                .push((format!("product reference `{}`", product.id), position));
        } else {
            let idx = unique_refs.len();
            id_to_index.insert(product.id.as_str(), idx);
            unique_refs.push(product);
        }
    }

    // Pick root reference: declared root_id > unreferenced top node > first node.
    let referenced_children: BTreeSet<&str> = inventory
        .product_instances
        .iter()
        .filter_map(|inst| inst.instance_of.as_deref())
        .collect();
    let root_idx = inventory
        .root_id
        .as_deref()
        .and_then(|id| id_to_index.get(id).copied())
        .or_else(|| {
            unique_refs
                .iter()
                .position(|node| !referenced_children.contains(node.id.as_str()))
        })
        .unwrap_or(0);

    // Map representation references attached to each product reference.
    let mut rep_by_id: BTreeMap<&str, &RepRefRecord> = BTreeMap::new();
    for (position, rep) in inventory.rep_refs.iter().enumerate() {
        if rep_by_id.contains_key(rep.id.as_str()) {
            stats
                .duplicate_refs
                .push((format!("representation reference `{}`", rep.id), position));
        } else {
            rep_by_id.insert(rep.id.as_str(), rep);
        }
    }
    let mut reps_by_owner: BTreeMap<&str, Vec<&RepRefRecord>> = BTreeMap::new();
    for (position, inst_rep) in inventory.rep_instances.iter().enumerate() {
        let (Some(owner), Some(target)) = (
            inst_rep.aggregated_by.as_deref(),
            inst_rep.instance_of.as_deref(),
        ) else {
            increment_u64(&mut stats.dangling_links);
            stats.missing_refs.push(format!(
                "representation instance `{}` at index {position} lacks IsAggregatedBy or IsInstanceOf",
                inst_rep.id
            ));
            continue;
        };
        if !id_to_index.contains_key(owner) {
            increment_u64(&mut stats.dangling_links);
            stats.missing_refs.push(format!(
                "representation instance `{}` at index {position} names missing owner `{owner}`",
                inst_rep.id
            ));
        }
        if let Some(rep) = rep_by_id.get(target) {
            reps_by_owner.entry(owner).or_default().push(*rep);
        } else {
            increment_u64(&mut stats.dangling_links);
            stats.missing_refs.push(format!(
                "representation instance `{}` at index {position} names missing representation `{target}`",
                inst_rep.id
            ));
        }
    }

    // Create ProductDefinitions with globally unique IDs.
    let mut used_def_keys: BTreeSet<String> = BTreeSet::new();
    let mut defs: Vec<ProductDefinition> = Vec::new();
    if defs.try_reserve_exact(unique_refs.len()).is_err() {
        return Err(CodecError::malformed(
            "3DXML product definition list allocation failed",
        ));
    }
    for (idx, product) in unique_refs.iter().enumerate() {
        let key = mint_unique_key(&product.id, idx, &mut used_def_keys);
        let def_id =
            ProductDefinitionId::mint(format!("3dxml:model:product#{key}")).map_err(|err| {
                CodecError::malformed(format!("invalid product definition id: {err}"))
            })?;
        let mut def = if idx == root_idx {
            let mut root_def = ProductDefinition::root(def_id, ExternalDocument::default());
            root_def.title.clone_from(&inventory.header.title);
            root_def
        } else {
            ProductDefinition::new(def_id, Storage::Embedded)
        };

        def.source_name = product.name.clone().or_else(|| product.external_id.clone());
        if let Some(v_name) = &product.v_name {
            if def.source_name.as_deref() != Some(v_name.as_str()) {
                def.label = Some(v_name.clone());
            }
        }
        def.part_number.clone_from(&product.external_id);
        def.description.clone_from(&product.description);

        insert_attribute(
            &mut def.bom_properties,
            cadmpeg_core::nonblank_const!("3dxml.node_type"),
            product.tag.clone(),
        );
        if let Some(xsi_type) = &product.xsi_type {
            insert_attribute(
                &mut def.bom_properties,
                cadmpeg_core::nonblank_const!("3dxml.xsi_type"),
                xsi_type.clone(),
            );
        }
        if let Some(version) = &product.version {
            insert_attribute(
                &mut def.bom_properties,
                cadmpeg_core::nonblank_const!("V_version"),
                version.clone(),
            );
        }
        if let Some(discipline) = &product.discipline {
            insert_attribute(
                &mut def.bom_properties,
                cadmpeg_core::nonblank_const!("V_discipline"),
                discipline.clone(),
            );
        }
        if let Some(usage) = &product.usage {
            insert_attribute(
                &mut def.bom_properties,
                cadmpeg_core::nonblank_const!("V_usage"),
                usage.clone(),
            );
        }
        if let Some(maturity) = &product.maturity {
            insert_attribute(
                &mut def.bom_properties,
                cadmpeg_core::nonblank_const!("V_maturity"),
                maturity.clone(),
            );
        }
        if let Some(nature) = &product.nature {
            insert_attribute(
                &mut def.bom_properties,
                cadmpeg_core::nonblank_const!("V_nature"),
                nature.clone(),
            );
        }
        if let Some(attached) = reps_by_owner.get(product.id.as_str()) {
            let summary = attached
                .iter()
                .map(|rep| {
                    let target = rep
                        .associated_file
                        .as_deref()
                        .or(rep.name.as_deref())
                        .unwrap_or(rep.id.as_str());
                    match rep.format.as_deref() {
                        Some(fmt) => format!("{target}({fmt})"),
                        None => target.to_owned(),
                    }
                })
                .collect::<Vec<_>>()
                .join(",");
            insert_attribute(
                &mut def.bom_properties,
                cadmpeg_core::nonblank_const!("3dxml.representations"),
                summary,
            );
        }

        defs.push(def);
    }

    // Create Occurrences while enforcing acyclicity and CADIR root invariants.
    let mut adjacency: Vec<Vec<usize>> =
        ctx.alloc_filled(defs.len(), Vec::new(), "3DXML product adjacency")?;
    let mut used_occ_keys: BTreeSet<String> = BTreeSet::new();
    for (ordinal, inst) in inventory.product_instances.iter().enumerate() {
        let (Some(parent_id), Some(child_id)) =
            (inst.aggregated_by.as_deref(), inst.instance_of.as_deref())
        else {
            increment_u64(&mut stats.dangling_links);
            stats.missing_refs.push(format!(
                "product instance `{}` at index {ordinal} lacks IsAggregatedBy or IsInstanceOf",
                inst.id
            ));
            continue;
        };
        let (Some(&parent_idx), Some(&child_idx)) =
            (id_to_index.get(parent_id), id_to_index.get(child_id))
        else {
            increment_u64(&mut stats.dangling_links);
            stats.missing_refs.push(format!(
                "product instance `{}` at index {ordinal} names unresolved parent `{parent_id}` or child `{child_id}`",
                inst.id
            ));
            continue;
        };
        // CADIR forbids cycles and forbids any occurrence from placing the root definition.
        if child_idx == root_idx
            || parent_idx == child_idx
            || reaches(ctx, &adjacency, child_idx, parent_idx)?
        {
            increment_u64(&mut stats.cyclic_links);
            continue;
        }

        let key = mint_unique_key(&inst.id, ordinal, &mut used_occ_keys);
        let occ_id = OccurrenceId::mint(format!("3dxml:model:occurrence#{key}"))
            .map_err(|err| CodecError::malformed(format!("invalid occurrence id: {err}")))?;
        let transform = inst.relative_matrix.and_then(matrix_to_transform);
        let Some(prototype_id) = defs.get(child_idx).map(|def| def.id.clone()) else {
            increment_u64(&mut stats.dangling_links);
            continue;
        };
        let mut occurrence = Occurrence::new(occ_id.clone(), prototype_id, transform);
        occurrence.name.clone_from(&inst.name);

        ctx.charge_entities(1, "3DXML product occurrence")?;
        if let Some(parent) = defs.get_mut(parent_idx) {
            parent.occurrences.push(occ_id);
        }
        if let Some(neighbors) = adjacency.get_mut(parent_idx) {
            neighbors.push(child_idx);
        }
        let occ_pos = ir.model.occurrences.len();
        ir.model.occurrences.push(occurrence);
        if graph.occ_index_by_xml_id.contains_key(inst.id.as_str()) {
            stats
                .duplicate_refs
                .push((format!("product instance `{}`", inst.id), ordinal));
        } else {
            graph.occ_index_by_xml_id.insert(inst.id.clone(), occ_pos);
        }
    }

    for def in &mut defs {
        def.kind = Some(if def.occurrences.is_empty() {
            ProductDefinitionKind::Part
        } else {
            ProductDefinitionKind::Assembly
        });
    }

    // Place the root definition first for deterministic ordering.
    ctx.charge_entities(u64_from_index(defs.len()), "3DXML product definitions")?;
    let root_def = defs.remove(root_idx);
    ir.model.product_definitions.push(root_def);
    ir.model.product_definitions.extend(defs);

    for (xml_id, orig_idx) in id_to_index {
        let final_idx = match orig_idx.cmp(&root_idx) {
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Less => orig_idx.checked_add(1).unwrap_or(orig_idx),
            std::cmp::Ordering::Greater => orig_idx,
        };
        graph
            .def_index_by_xml_id
            .insert(xml_id.to_owned(), final_idx);
    }
    graph.root_def_index = Some(0);

    Ok((stats, graph))
}

struct DecodeSink<'a> {
    ir: &'a mut CadIr,
    losses: &'a mut Vec<LossNote>,
    given_up: &'a mut Vec<GivenUpPart>,
}

fn lower_representations(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    snapshot: Option<&ArchiveSnapshot<'_>>,
    inventory: &ModelInventory,
    graph: &ProductGraphMaps,
    appearances: &mut AppearanceCache,
    sink: &mut DecodeSink<'_>,
) -> Result<TessellationStats, CodecError> {
    let mut stats = TessellationStats::default();
    let Some(root_def_idx) = graph.root_def_index else {
        // Standalone XML with inline XMLRepresentation and no ProductStructure:
        // skip attaching meshes unless a product definition owns them.
        return Ok(stats);
    };

    let mut rep_by_id: BTreeMap<&str, &RepRefRecord> = BTreeMap::new();
    for rep in &inventory.rep_refs {
        rep_by_id.entry(rep.id.as_str()).or_insert(rep);
    }

    // Group rep references by owning ProductDefinition index.
    let mut rep_assignments: Vec<(usize, &RepRefRecord)> = Vec::new();
    let mut seen_rep_ids: BTreeSet<&str> = BTreeSet::new();
    for inst_rep in &inventory.rep_instances {
        let (Some(owner_xml), Some(rep_xml)) = (
            inst_rep.aggregated_by.as_deref(),
            inst_rep.instance_of.as_deref(),
        ) else {
            continue;
        };
        let (Some(&def_idx), Some(&rep)) = (
            graph.def_index_by_xml_id.get(owner_xml),
            rep_by_id.get(rep_xml),
        ) else {
            continue;
        };
        seen_rep_ids.insert(rep.id.as_str());
        rep_assignments.push((def_idx, rep));
    }

    // Track parsed XML reps by lowercased archive member name so shared .3DRep
    // members are expanded and parsed at most once.
    let mut parsed_cache: BTreeMap<String, Option<ParsedXmlRep>> = BTreeMap::new();
    let mut decoded_count: usize = 0;

    // 1. Lower inline <XMLRepresentation> elements first.
    for (inline_idx, inline_rep) in inventory.inline_xml_reps.iter().enumerate() {
        if decoded_count >= MAX_DECODED_XML_REPS {
            sink.losses.push(
                ThreeDxmlLossCode::TessellationInvalid
                    .note("XML representation decode count cap reached"),
            );
            break;
        }
        let Some(next) = decoded_count.checked_add(1) else {
            break;
        };
        decoded_count = next;

        let owner_idx = inline_rep
            .owner_rep_id
            .as_deref()
            .and_then(|rid| {
                rep_assignments
                    .iter()
                    .find(|(_, rep)| rep.id == rid)
                    .map(|(def_idx, _)| *def_idx)
            })
            .unwrap_or(root_def_idx);
        let label = inline_rep
            .owner_rep_id
            .as_deref()
            .unwrap_or("inline_xml_rep");
        if let Some(parsed) =
            tessellation::parse_xml_rep_str(ctx, &inline_rep.xml, label, sink.losses)?
        {
            let Some(owner_id) = sink
                .ir
                .model
                .product_definitions
                .get(owner_idx)
                .map(|def| def.id.clone())
            else {
                increment_u64(&mut stats.missing_or_failed_xml_reps);
                continue;
            };
            let mut body_ids = Vec::new();
            let mut rep_sink = RepLowerSink {
                appearances,
                ir: sink.ir,
                losses: sink.losses,
            };
            tessellation::lower_parsed_rep(
                ctx,
                &parsed,
                &owner_id,
                &mut body_ids,
                &format!("inline_{inline_idx}"),
                &mut rep_sink,
            )?;
            if let Some(owner) = sink.ir.model.product_definitions.get_mut(owner_idx) {
                owner.bodies.extend(body_ids);
            }
            if inline_rep.owner_rep_id.is_some()
                && (!parsed.meshes.is_empty() || !parsed.polylines.is_empty() || !parsed.had_errors)
            {
                increment_u64(&mut stats.decoded_xml_rep_decls);
            } else if parsed.had_errors {
                increment_u64(&mut stats.missing_or_failed_xml_reps);
            }
        } else {
            increment_u64(&mut stats.missing_or_failed_xml_reps);
        }
    }

    // 2. Lower archive-referenced XML tessellated .3DRep members.
    let Some(snapshot) = snapshot else {
        return Ok(stats);
    };

    let inline_rep_ids: BTreeSet<&str> = inventory
        .inline_xml_reps
        .iter()
        .filter_map(|item| item.owner_rep_id.as_deref())
        .collect();

    for (assign_idx, (def_idx, rep)) in rep_assignments.into_iter().enumerate() {
        if inline_rep_ids.contains(rep.id.as_str()) {
            continue;
        }
        let is_declared_xml_tess = rep
            .format
            .as_deref()
            .is_some_and(xml::is_xml_tessellated_format);
        if rep
            .format
            .as_deref()
            .is_some_and(xml::is_binary_tessellation_format)
            || rep.is_authored
        {
            continue;
        }
        let Some(target) = rep.associated_file.as_deref() else {
            continue;
        };
        if !is_declared_xml_tess && !container::has_extension(target, "3drep") {
            continue;
        }
        if decoded_count >= MAX_DECODED_XML_REPS {
            sink.losses.push(
                ThreeDxmlLossCode::TessellationInvalid
                    .note("XML representation decode count cap reached"),
            );
            increment_u64(&mut stats.missing_or_failed_xml_reps);
            continue;
        }
        let Some(entry) = container::resolve_member_name(snapshot, target) else {
            if is_declared_xml_tess {
                increment_u64(&mut stats.missing_or_failed_xml_reps);
                sink.losses
                    .push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                    "referenced tessellated representation `{target}` is missing from the archive"
                )));
            }
            continue;
        };
        let cache_key = entry.name.to_ascii_lowercase();
        let entry_name = entry.name.clone();
        if !parsed_cache.contains_key(&cache_key) {
            let parsed = read_and_parse_xml_rep_member(
                ctx,
                root,
                snapshot,
                &entry_name,
                is_declared_xml_tess,
                sink.losses,
                sink.given_up,
            )?;
            parsed_cache.insert(cache_key.clone(), parsed);
        }
        if let Some(Some(parsed)) = parsed_cache.get(&cache_key) {
            let Some(next) = decoded_count.checked_add(1) else {
                break;
            };
            decoded_count = next;
            let Some(owner_id) = sink
                .ir
                .model
                .product_definitions
                .get(def_idx)
                .map(|def| def.id.clone())
            else {
                increment_u64(&mut stats.missing_or_failed_xml_reps);
                continue;
            };
            let mut body_ids = Vec::new();
            let mut rep_sink = RepLowerSink {
                appearances,
                ir: sink.ir,
                losses: sink.losses,
            };
            tessellation::lower_parsed_rep(
                ctx,
                parsed,
                &owner_id,
                &mut body_ids,
                &format!("r{assign_idx}"),
                &mut rep_sink,
            )?;
            if let Some(owner) = sink.ir.model.product_definitions.get_mut(def_idx) {
                owner.bodies.extend(body_ids);
            }
            if !parsed.meshes.is_empty() || !parsed.polylines.is_empty() || !parsed.had_errors {
                increment_u64(&mut stats.decoded_xml_rep_decls);
                stats.decoded_xml_rep_members.insert(cache_key);
            } else {
                increment_u64(&mut stats.missing_or_failed_xml_reps);
            }
        } else if is_declared_xml_tess {
            increment_u64(&mut stats.missing_or_failed_xml_reps);
        }
    }

    Ok(stats)
}

fn read_and_parse_xml_rep_member(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    member_name: &str,
    required_xml: bool,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<ParsedXmlRep>, CodecError> {
    let Some(entry) = snapshot.entry(member_name) else {
        return Ok(None);
    };
    if entry.encrypted
        || entry.uncompressed_size > MAX_REP_XML_BYTES
        || !matches!(
            entry.compression,
            ZipCompression::Stored | ZipCompression::Deflate | ZipCompression::Zstd
        )
    {
        if required_xml {
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{member_name}` exceeds admission bounds or uses an unsupported compression method"
            )));
        }
        return Ok(None);
    }
    let mut part_losses = Vec::new();
    let outcome = ctx.run_part(|| {
        let view = snapshot.open(ctx, member_name)?;
        let bytes = view.window();
        if !xml::looks_like_xml_rep_prefix(bytes) && !xml::looks_like_xml_doctype_prefix(bytes) {
            if required_xml {
                part_losses.push(ThreeDxmlLossCode::AuthoredTessellationOpaque.note(format!(
                    "`{member_name}` is not an XML `<XMLRepresentation>` payload"
                )));
            }
            return Ok(None);
        }
        tessellation::parse_xml_rep_bytes(ctx, bytes, member_name, &mut part_losses)
    })?;
    losses.extend(part_losses);
    match outcome {
        Ok(parsed) => Ok(parsed),
        Err(error) => {
            if required_xml {
                losses.push(
                    ThreeDxmlLossCode::TessellationInvalid
                        .note(format!("`{member_name}` could not be read: {error}")),
                );
            }
            let part = container::entry_part(root, snapshot, member_name);
            given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
            Ok(None)
        }
    }
}

fn load_material_catalog(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    archive_ctx: Option<(&ArchiveSnapshot<'_>, Option<&str>)>,
    inventory: &ModelInventory,
    mat_stats: &mut MaterialStats,
    sink: &mut DecodeSink<'_>,
) -> Result<MaterialCatalog, CodecError> {
    let mut catalog = MaterialCatalog::default();
    let archive_snapshot = archive_ctx.map(|(snap, _)| snap);
    let mut mat_sink = MaterialSink {
        stats: mat_stats,
        losses: sink.losses,
        given_up: sink.given_up,
    };
    catalog.ingest_inventory(ctx, root, archive_snapshot, "", inventory, &mut mat_sink)?;

    let Some((snapshot, root_member)) = archive_ctx else {
        return Ok(catalog);
    };

    let mut aux_targets: Vec<String> = Vec::new();
    for prop in &inventory.default_view_properties {
        if let Some(mat_ref) = &prop.material_ref {
            if let Some(doc) = &mat_ref.document {
                if !aux_targets.iter().any(|t| t.eq_ignore_ascii_case(doc)) {
                    aux_targets.push(doc.clone());
                }
            }
        }
    }
    for dom in &inventory.material_domains {
        for link in &dom.texture_links {
            if let Some(doc) = &link.target.document {
                if container::has_extension(doc, "3dxml")
                    && !aux_targets.iter().any(|t| t.eq_ignore_ascii_case(doc))
                {
                    aux_targets.push(doc.clone());
                }
            }
        }
    }
    for default_name in ["CATMaterialRef.3dxml", "CATRepImage.3dxml"] {
        if container::resolve_member_name(snapshot, default_name).is_some()
            && !aux_targets
                .iter()
                .any(|t| t.eq_ignore_ascii_case(default_name))
        {
            aux_targets.push(default_name.to_owned());
        }
    }

    let mut loaded: usize = 0;
    let mut cursor: usize = 0;
    while let Some(target) = aux_targets.get(cursor).cloned() {
        let Some(next_cursor) = cursor.checked_add(1) else {
            break;
        };
        cursor = next_cursor;
        if loaded >= MAX_AUX_XML_DOCS {
            break;
        }
        if root_member.is_some_and(|root| root.eq_ignore_ascii_case(&target)) {
            continue;
        }
        let Some(entry) = container::resolve_member_name(snapshot, &target) else {
            continue;
        };
        if entry.encrypted
            || entry.uncompressed_size > MAX_AUX_XML_BYTES
            || !matches!(
                entry.compression,
                ZipCompression::Stored | ZipCompression::Deflate | ZipCompression::Zstd
            )
        {
            mat_sink.stats.has_opaque_material_payload = true;
            continue;
        }
        let entry_name = entry.name.clone();
        let outcome = ctx.run_part(|| {
            let view = snapshot.open(ctx, &entry_name)?;
            xml::parse_model_xml(ctx, view.window())
        })?;
        match outcome {
            Ok(aux_inv) => {
                let Some(next) = loaded.checked_add(1) else {
                    break;
                };
                loaded = next;
                let doc_key = entry_name.to_ascii_lowercase();
                for dom in &aux_inv.material_domains {
                    for link in &dom.texture_links {
                        if let Some(doc) = &link.target.document {
                            if container::has_extension(doc, "3dxml")
                                && !aux_targets.iter().any(|t| t.eq_ignore_ascii_case(doc))
                            {
                                aux_targets.push(doc.clone());
                            }
                        }
                    }
                }
                catalog.ingest_inventory(
                    ctx,
                    root,
                    Some(snapshot),
                    &doc_key,
                    &aux_inv,
                    &mut mat_sink,
                )?;
            }
            Err(error) => {
                mat_sink
                    .losses
                    .push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                    "auxiliary material/image document `{entry_name}` could not be read: {error}"
                )));
                mat_sink.stats.has_opaque_material_payload = true;
                let part = container::entry_part(root, snapshot, &entry_name);
                mat_sink
                    .given_up
                    .push(ctx.give_up_part(part, Cause::Unreadable, error)?);
            }
        }
    }

    catalog.extract_all_rep_images(ctx, root, Some(snapshot), sink.ir, &mut mat_sink)?;
    Ok(catalog)
}

fn apply_default_view_properties(
    ctx: &DecodeContext<'_>,
    inventory: &ModelInventory,
    sink: &mut ViewApplySink<'_>,
) -> Result<(), CodecError> {
    if inventory.default_view_properties.is_empty() {
        return Ok(());
    }
    let graph = sink.graph;
    let catalog = sink.catalog;
    let appearances = &mut *sink.appearances;
    let ir = &mut *sink.ir;
    let mat_stats = &mut *sink.mat_stats;
    let losses = &mut *sink.losses;

    // Track last resolved appearance per occurrence so duplicate bindings are never emitted.
    let mut occ_appearance: BTreeMap<usize, cadmpeg_ir::ids::AppearanceId> = BTreeMap::new();

    for prop in &inventory.default_view_properties {
        if prop.invalid_color {
            losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(
                "`<DefaultViewProperty>` contains an invalid `<SurfaceAttributes>` RGBA color",
            ));
        }

        let Some(leaf_xml_id) = prop.occurrence_path.last() else {
            continue;
        };
        let Some(&occ_idx) = graph.occ_index_by_xml_id.get(leaf_xml_id) else {
            continue;
        };

        if let Some(vis) = prop.visible {
            if let Some(occ) = ir.model.occurrences.get_mut(occ_idx) {
                occ.visible = Some(vis);
            }
        }

        let app_id = if let Some(mat_ref) = &prop.material_ref {
            let doc_key = mat_ref
                .document
                .as_deref()
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            let (mat_name, mut spec) =
                catalog.resolve_material(&doc_key, &mat_ref.fragment, mat_stats);
            // GraphicProperties RGBA color overrides material domain color.
            if let Some(override_color) = prop.color {
                spec.color = Some(override_color);
            }
            let mat_key = if doc_key.is_empty() {
                mat_ref.fragment.clone()
            } else {
                format!("{doc_key}#{}", mat_ref.fragment)
            };
            Some(appearances.ensure_material(
                ir,
                ctx,
                "3DXMLMaterialRef",
                &mat_key,
                mat_name.as_deref(),
                &spec,
            )?)
        } else if let Some(color) = prop.color {
            appearances.ensure_color(ir, ctx, "3DXMLRGBAColorType", color, None)?
        } else {
            None
        };

        if let Some(app_id) = app_id {
            occ_appearance.insert(occ_idx, app_id);
        }
    }

    for (occ_idx, app_id) in occ_appearance {
        let Some(occ_id) = ir.model.occurrences.get(occ_idx).map(|occ| occ.id.clone()) else {
            continue;
        };
        let bind_id =
            AppearanceBindingId::mint(format!("3dxml:model:appearance_binding#dv{occ_idx}"))
                .map_err(|err| {
                    CodecError::malformed(format!("invalid appearance binding id: {err}"))
                })?;
        let mut binding =
            AppearanceBinding::new(bind_id, AppearanceTarget::Occurrence(occ_id), app_id);
        binding.precedence = Some(AppearancePrecedence::Outer);
        ctx.charge_entities(1, "3DXML DefaultView appearance binding")?;
        ir.model.appearance_bindings.push(binding);
    }

    Ok(())
}

fn reaches(
    ctx: &DecodeContext<'_>,
    adjacency: &[Vec<usize>],
    start: usize,
    goal: usize,
) -> Result<bool, CodecError> {
    let mut visited = ctx.alloc_filled(adjacency.len(), false, "3DXML product cycle check")?;
    let mut stack = vec![start];
    while let Some(node) = stack.pop() {
        if node == goal {
            return Ok(true);
        }
        if let Some(slot) = visited.get_mut(node) {
            if *slot {
                continue;
            }
            *slot = true;
        }
        if let Some(neighbors) = adjacency.get(node) {
            stack.extend(neighbors.iter().copied());
        }
    }
    Ok(false)
}

fn matrix_to_transform(m: [f64; 12]) -> Option<Transform> {
    // 3DXML RelativeMatrix stores 3 column vectors [Ux Uy Uz, Vx Vy Vz, Wx Wy Wz]
    // followed by translation [Tx Ty Tz] in millimeters.
    let [ux, uy, uz, vx, vy, vz, wx, wy, wz, tx, ty, tz] = m;
    Transform::affine([[ux, vx, wx, tx], [uy, vy, wy, ty], [uz, vz, wz, tz]])
}

fn mint_unique_key(raw: &str, ordinal: usize, used: &mut BTreeSet<String>) -> String {
    let sanitized: String = raw
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
        .take(64)
        .collect();
    let base = if sanitized.is_empty() {
        format!("n{ordinal}")
    } else {
        sanitized
    };
    if used.insert(base.clone()) {
        return base;
    }
    let fallback = format!("{base}_{ordinal}");
    used.insert(fallback.clone());
    fallback
}

fn emit_losses(
    inventory: Option<&ModelInventory>,
    archive_counts: Option<&ArchiveMemberCounts>,
    structure_stats: &ProductStructureStats,
    tess_stats: &TessellationStats,
    mat_stats: &MaterialStats,
    losses: &mut Vec<LossNote>,
) {
    let authored_member_count =
        archive_counts.map_or(0, ArchiveMemberCounts::authored_payload_count);
    let authored_rep_decl_count = inventory.map_or(0, |inv| {
        u64_from_index(inv.rep_refs.iter().filter(|rep| rep.is_authored).count())
    });
    let authoring_stream_decl = inventory.map_or(0, |inv| inv.authoring_stream_count);
    if authored_member_count > 0 || authored_rep_decl_count > 0 || authoring_stream_decl > 0 {
        losses.push(ThreeDxmlLossCode::AuthoredBrepOpaque.note(format!(
            "authored CATIA V5/V6 / 3DEXPERIENCE B-rep, feature, and authoring streams ({authored_rep_decl_count} authored representation declaration(s), {authoring_stream_decl} authoring stream declaration(s), {authored_member_count} authored archive payload member(s)) are opaque and not decoded into neutral geometry"
        )));
    }

    let opaque_tess_members =
        archive_counts.map_or(0, ArchiveMemberCounts::opaque_tessellation_count);
    let binary_tess_decl_count = inventory.map_or(0, |inv| {
        inv.rep_formats
            .iter()
            .filter(|(fmt, _)| xml::is_binary_tessellation_format(fmt))
            .map(|(_, count)| *count)
            .fold(0_u64, |acc, count| acc.checked_add(count).unwrap_or(acc))
    });
    if opaque_tess_members > 0 || binary_tess_decl_count > 0 {
        losses.push(ThreeDxmlLossCode::AuthoredTessellationOpaque.note(format!(
            "opaque binary visualization/tessellation streams ({binary_tess_decl_count} UVR/CGR declaration(s), {opaque_tess_members} binary .3DRep/.cgr member(s)) are not decoded into neutral meshes"
        )));
    }

    let rep_member_count = archive_counts.map_or(0, |counts| counts.representations);
    let decoded_xml_members = u64_from_index(tess_stats.decoded_xml_rep_members.len());
    let undecoded_rep_members = rep_member_count.checked_sub(decoded_xml_members);
    let rep_decl_count = inventory.map_or(0, ModelInventory::total_rep_ref_count);
    let undecoded_rep_decls = rep_decl_count.checked_sub(tess_stats.decoded_xml_rep_decls);
    let has_undecoded_members = undecoded_rep_members.is_some_and(|n| n > 0);
    let has_undecoded_decls = undecoded_rep_decls.is_some_and(|n| n > 0);
    if has_undecoded_members || has_undecoded_decls || tess_stats.missing_or_failed_xml_reps > 0 {
        losses.push(ThreeDxmlLossCode::BodyDecodePending.note(format!(
            "3DXML representation geometry ({} undecoded representation declaration(s), {} undecoded representation archive member(s)) is not decoded into neutral geometry",
            undecoded_rep_decls.unwrap_or(0),
            undecoded_rep_members.unwrap_or(0)
        )));
    }

    let ref_count = inventory.map_or(0, ModelInventory::total_product_ref_count);
    let inst_count = inventory.map_or(0, ModelInventory::total_product_instance_count);
    let inst_rep_count = inventory.map_or(0, ModelInventory::total_rep_instance_count);
    if ref_count > 0 || inst_count > 0 || inst_rep_count > 0 {
        losses.push(ThreeDxmlLossCode::AssemblyDecodePending.note(format!(
            "3DXML/3DXC representation-instance bindings and authored assembly semantics ({ref_count} product reference(s), {inst_count} product instance(s), {inst_rep_count} representation instance(s)) are only partially transferred as CADIR product structure"
        )));
    }

    let malformed_matrices = inventory.map_or(0, |inv| inv.malformed_matrix_count);
    let structure_capped = inventory.is_some_and(ModelInventory::is_structure_capped);
    if structure_stats.dangling_links > 0
        || structure_stats.cyclic_links > 0
        || malformed_matrices > 0
        || structure_capped
    {
        losses.push(ThreeDxmlLossCode::ProductStructureIncomplete.note(format!(
            "product structure graph required recovery or capping ({} dangling link(s), {} cyclic/root-targeting link(s), {malformed_matrices} malformed RelativeMatrix value(s), capped={structure_capped})",
            structure_stats.dangling_links, structure_stats.cyclic_links
        )));
    }
    if !structure_stats.duplicate_refs.is_empty() {
        let details = structure_stats
            .duplicate_refs
            .iter()
            .map(|(what, position)| format!("{what} at index {position}"))
            .collect::<Vec<_>>()
            .join(", ");
        losses.push(ThreeDxmlLossCode::ProductStructureIncomplete.note(format!(
            "kept the first declaration and omitted duplicate product structure record(s): {details}"
        )));
    }
    if !structure_stats.missing_refs.is_empty() {
        losses.push(ThreeDxmlLossCode::ProductStructureIncomplete.note(format!(
            "unresolved product structure reference(s): {}",
            structure_stats.missing_refs.join(", ")
        )));
    }

    let mat_ref_count = inventory.map_or(0, |inv| inv.material_ref_count);
    let catmaterial = archive_counts.map_or(0, |counts| counts.catmaterial);
    let image_members = archive_counts.map_or(0, |counts| counts.images);
    let resolved_images = u64_from_index(mat_stats.resolved_image_members.len());
    let unresolved_images = image_members > resolved_images;
    if mat_stats.has_opaque_material_payload
        || catmaterial > 0
        || unresolved_images
        || (mat_ref_count > 0 && inventory.is_some_and(|inv| inv.material_domains.is_empty()))
    {
        losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(
            "3DXML/3DXC opaque material domains, texture images, or unresolved material definitions are not fully decoded into neutral materials",
        ));
    }
}

fn increment_u64(counter: &mut u64) {
    *counter = counter.checked_add(1).unwrap_or(*counter);
}

fn sum_u64<const N: usize>(values: [u64; N]) -> u64 {
    values
        .into_iter()
        .fold(0_u64, |acc, value| acc.checked_add(value).unwrap_or(acc))
}
