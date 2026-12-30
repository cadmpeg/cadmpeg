// SPDX-License-Identifier: Apache-2.0
//! `3DXML` and `3DEXPERIENCE` `.3dxc` container, metadata, payload
//! classification, and product-structure decode into [`cadmpeg_ir::CadIr`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::{ArchiveSnapshot, ZipCompression};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, ExternalDocument, SourceFidelity, SourceMeta};

use crate::container::{
    self, collect_manifest_declared, collect_model_declared, insert_attribute, OpenedSource,
    RepPayloadKind, MAX_ROOT_XML_BYTES,
};
use crate::loss::ThreeDxmlLossCode;
use crate::xml::{self, ModelInventory, RepRefRecord};

// resource-cap: MAX_PROBED_REP_MEMBERS = 4
const MAX_PROBED_REP_MEMBERS: usize = 256;

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let opened = container::open(ctx, root)?;
    let mut losses = opened.losses;
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let mut declared: Vec<(NonBlankString, String)> = Vec::new();

    let (dialect, inventory, archive_counts) = match &opened.source {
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
                read_archive_document(ctx, snapshot, info, &mut losses)?
            } else {
                None
            };
            let dialect = container::classify_archive_dialect(
                snapshot,
                manifest.as_deref(),
                inventory.as_ref(),
            );
            (dialect, inventory, Some(counts))
        }
        OpenedSource::StandaloneXml { view } => {
            let inventory = if ctx.container_only() {
                None
            } else {
                read_standalone_root_document(ctx, *view, &mut losses)?
            };
            let dialect = container::classify_standalone_dialect(inventory.as_ref());
            (dialect, inventory, None)
        }
    };

    if let Some(inventory) = &inventory {
        collect_model_declared(inventory, &mut declared);
        record_model_attributes(inventory, &mut attributes);
    }

    let mut ir = CadIr::empty();
    let mut structure_stats = ProductStructureStats::default();
    if !ctx.container_only() {
        if let Some(inventory) = &inventory {
            structure_stats = build_product_structure(ctx, inventory, &mut ir)?;
        }
        emit_losses(
            inventory.as_ref(),
            archive_counts.as_ref(),
            &structure_stats,
            &mut losses,
        );
    }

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
                increment_u64(&mut counts.representations);
                if probe_payloads && probed < MAX_PROBED_REP_MEMBERS {
                    probed = probed.checked_add(1).unwrap_or(probed);
                    match container::probe_rep_payload_kind(ctx, root, entry)? {
                        Some(RepPayloadKind::XmlTessellated) => {
                            increment_u64(&mut counts.xml_3drep);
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
    snapshot: &ArchiveSnapshot<'_>,
    manifest: &xml::ManifestInfo,
    losses: &mut Vec<LossNote>,
) -> Result<Option<ModelInventory>, CodecError> {
    if let Some(root_member) = &manifest.root_member {
        return read_archive_root_document(ctx, snapshot, root_member, losses);
    }
    if manifest.inline_model_document {
        return read_archive_root_document(ctx, snapshot, &manifest.manifest_member, losses);
    }
    if manifest.is_3dxc_package {
        if let Some(candidate) = snapshot.entries().iter().find(|entry| {
            !entry.is_folder()
                && !entry.name.eq_ignore_ascii_case(&manifest.manifest_member)
                && (container::has_extension(&entry.name, "3dxml")
                    || container::has_extension(&entry.name, "3dxc"))
        }) {
            return read_archive_root_document(ctx, snapshot, &candidate.name, losses);
        }
    }
    Ok(None)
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

fn build_product_structure(
    ctx: &DecodeContext<'_>,
    inventory: &ModelInventory,
    ir: &mut CadIr,
) -> Result<ProductStructureStats, CodecError> {
    let mut stats = ProductStructureStats::default();
    if inventory.product_refs.is_empty() {
        return Ok(stats);
    }

    // Deduplicate product references by XML id, preserving document order.
    let mut unique_refs = Vec::new();
    let mut id_to_index: BTreeMap<&str, usize> = BTreeMap::new();
    for product in &inventory.product_refs {
        if !id_to_index.contains_key(product.id.as_str()) {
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
    let rep_by_id: BTreeMap<&str, &RepRefRecord> = inventory
        .rep_refs
        .iter()
        .map(|rep| (rep.id.as_str(), rep))
        .collect();
    let mut reps_by_owner: BTreeMap<&str, Vec<&RepRefRecord>> = BTreeMap::new();
    for inst_rep in &inventory.rep_instances {
        if let (Some(owner), Some(target)) = (
            inst_rep.aggregated_by.as_deref(),
            inst_rep.instance_of.as_deref(),
        ) {
            if let Some(rep) = rep_by_id.get(target) {
                reps_by_owner.entry(owner).or_default().push(*rep);
            } else {
                increment_u64(&mut stats.dangling_links);
            }
        }
    }

    // Create ProductDefinitions with globally unique IDs.
    let mut used_def_keys: BTreeSet<String> = BTreeSet::new();
    let mut defs: Vec<ProductDefinition> = Vec::with_capacity(unique_refs.len());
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
    let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); defs.len()];
    let mut used_occ_keys: BTreeSet<String> = BTreeSet::new();
    for (ordinal, inst) in inventory.product_instances.iter().enumerate() {
        let (Some(parent_id), Some(child_id)) =
            (inst.aggregated_by.as_deref(), inst.instance_of.as_deref())
        else {
            increment_u64(&mut stats.dangling_links);
            continue;
        };
        let (Some(&parent_idx), Some(&child_idx)) =
            (id_to_index.get(parent_id), id_to_index.get(child_id))
        else {
            increment_u64(&mut stats.dangling_links);
            continue;
        };
        // CADIR forbids cycles and forbids any occurrence from placing the root definition.
        if child_idx == root_idx
            || parent_idx == child_idx
            || reaches(&adjacency, child_idx, parent_idx)
        {
            increment_u64(&mut stats.cyclic_links);
            continue;
        }

        let key = mint_unique_key(&inst.id, ordinal, &mut used_occ_keys);
        let occ_id = OccurrenceId::mint(format!("3dxml:model:occurrence#{key}"))
            .map_err(|err| CodecError::malformed(format!("invalid occurrence id: {err}")))?;
        let transform = inst.relative_matrix.and_then(matrix_to_transform);
        let prototype_id = defs[child_idx].id.clone();
        let mut occurrence = Occurrence::new(occ_id.clone(), prototype_id, transform);
        occurrence.name.clone_from(&inst.name);

        ctx.charge_entities(1, "3DXML product occurrence")?;
        defs[parent_idx].occurrences.push(occ_id);
        adjacency[parent_idx].push(child_idx);
        ir.model.occurrences.push(occurrence);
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

    Ok(stats)
}

fn reaches(adjacency: &[Vec<usize>], start: usize, goal: usize) -> bool {
    let mut visited = vec![false; adjacency.len()];
    let mut stack = vec![start];
    while let Some(node) = stack.pop() {
        if node == goal {
            return true;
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
    false
}

fn matrix_to_transform(m: [f64; 12]) -> Option<Transform> {
    // 3DXML RelativeMatrix stores 3 column vectors [Ux Uy Uz, Vx Vy Vz, Wx Wy Wz]
    // followed by translation [Tx Ty Tz] in millimeters.
    Transform::affine([
        [m[0], m[3], m[6], m[9]],
        [m[1], m[4], m[7], m[10]],
        [m[2], m[5], m[8], m[11]],
    ])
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
    let rep_decl_count = inventory.map_or(0, ModelInventory::total_rep_ref_count);
    if rep_member_count > 0 || rep_decl_count > 0 {
        losses.push(ThreeDxmlLossCode::BodyDecodePending.note(format!(
            "3DXML representation geometry ({rep_decl_count} representation declaration(s), {rep_member_count} representation archive member(s)) is not decoded into neutral geometry"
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

    let mat_ref_count = inventory.map_or(0, |inv| inv.material_ref_count);
    let rep_img_count = inventory.map_or(0, |inv| inv.rep_image_count);
    let default_view = inventory.is_some_and(ModelInventory::has_default_view);
    let aux_3dxml = archive_counts.map_or(0, |counts| counts.auxiliary_3dxml);
    let catmaterial = archive_counts.map_or(0, |counts| counts.catmaterial);
    let image_members = archive_counts.map_or(0, |counts| counts.images);
    if mat_ref_count > 0
        || rep_img_count > 0
        || default_view
        || aux_3dxml > 1
        || catmaterial > 0
        || image_members > 0
    {
        losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(
            "3DXML/3DXC material, texture, and appearance definitions are not decoded into neutral materials",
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
