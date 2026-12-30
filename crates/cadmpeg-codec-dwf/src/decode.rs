// SPDX-License-Identifier: Apache-2.0
//! Bounded Autodesk `DWF` / `DWFx` container, metadata, section descriptor,
//! and embedded `W2D` / `W3D` (`;; HSF V...`) / `XPS` inventory decode.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::ArchiveSnapshot;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{CadIr, SourceFidelity, SourceMeta};

use crate::container::{self, insert_attribute, OpenedSource};
use crate::dialect::DwfDialect;
use crate::loss::DwfLossCode;
use crate::stream::{self, DwfHeaderVersion, LegacyDwfInfo, LegacyStreamEncoding};
use crate::xml::{self, DwfManifestInfo, DwfProperties, SectionRole};

// resource-cap: MAX_DESCRIPTORS_PARSED = 4
const MAX_DESCRIPTORS_PARSED: usize = 128;

// resource-cap: MAX_GEOMETRY_PROBES = 4
const MAX_GEOMETRY_PROBES: usize = 128;

// resource-cap: MAX_RECORDED_TITLES = 4
const MAX_RECORDED_TITLES: usize = 32;

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let opened = container::open(ctx, root)?;
    let mut state = DecodeState {
        losses: opened.losses,
        ..DecodeState::default()
    };

    let dialect = match &opened.source {
        OpenedSource::LegacyStream { header, view } => {
            let version = header.version_string();
            insert_attribute(
                &mut state.attributes,
                cadmpeg_core::nonblank_const!("dwf.format_version"),
                version.clone(),
            );
            state
                .declared
                .push((cadmpeg_core::nonblank_const!("version"), version));

            if !ctx.container_only() {
                if let Some(info) = stream::parse_legacy_dwf_stream(view.window()) {
                    record_legacy_attributes(&info, &mut state);
                }
                state.losses.push(DwfLossCode::W2dGeometryDecodePending.note(
                    "legacy DWF 2D Whip! vector drawing opcodes are not decoded into neutral geometry",
                ));
            }
            DwfDialect::Legacy
        }
        OpenedSource::Archive {
            dialect,
            prefix_header,
            snapshot,
            archive_view,
        } => {
            decode_archive(
                ctx,
                *dialect,
                *prefix_header,
                snapshot,
                *archive_view,
                &mut state,
            )?;
            *dialect
        }
    };

    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(
        dialect.layers(state.declared),
        state.attributes,
    ));
    ir.finalize();

    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = state.losses;

    Ok(Decoded {
        ir,
        source_fidelity: SourceFidelity::for_root(root),
        body,
    })
}

#[derive(Debug, Default)]
struct DecodeState {
    attributes: BTreeMap<NonBlankString, String>,
    declared: Vec<(NonBlankString, String)>,
    losses: Vec<LossNote>,
    properties: DwfProperties,
    declared_counts: DeclaredResourceCounts,
    units_set: BTreeSet<String>,
    section_titles: Vec<String>,
    section_role_counts: BTreeMap<&'static str, u64>,
    manifest_targets: Vec<String>,
    descriptor_targets: Vec<String>,
    core_props_target: Option<String>,
    scan_capped: bool,
}

#[derive(Debug, Default)]
struct ArchiveInventory {
    total_members: u64,
    w2d_members: Vec<String>,
    w3d_members: Vec<String>,
    xps_members: u64,
    xps_pages: u64,
    thumbnail_members: u64,
    object_data_members: u64,
    descriptor_members: Vec<String>,
}

impl ArchiveInventory {
    fn from_snapshot(snapshot: &ArchiveSnapshot<'_>) -> Self {
        let mut inv = Self::default();
        for entry in snapshot.entries() {
            if entry.is_folder() {
                continue;
            }
            inv.total_members = inv
                .total_members
                .checked_add(1)
                .unwrap_or(inv.total_members);
            let name = entry.name.as_str();
            if container::is_w2d_name(name) {
                inv.w2d_members.push(entry.name.clone());
            } else if container::is_w3d_name(name) {
                inv.w3d_members.push(entry.name.clone());
            } else if container::is_xps_name(name) {
                inv.xps_members = inv.xps_members.checked_add(1).unwrap_or(inv.xps_members);
                if container::is_xps_page_name(name) {
                    inv.xps_pages = inv.xps_pages.checked_add(1).unwrap_or(inv.xps_pages);
                }
            } else if container::is_any_descriptor_name(name) {
                inv.descriptor_members.push(entry.name.clone());
            } else if container::is_thumbnail_name(name) {
                inv.thumbnail_members = inv
                    .thumbnail_members
                    .checked_add(1)
                    .unwrap_or(inv.thumbnail_members);
            } else if container::is_object_data_name(name) {
                inv.object_data_members = inv
                    .object_data_members
                    .checked_add(1)
                    .unwrap_or(inv.object_data_members);
            }
        }
        inv
    }
}

#[derive(Debug, Default)]
struct DeclaredResourceCounts {
    w2d: u64,
    w3d: u64,
    thumbnails: u64,
    object_data: u64,
}

#[derive(Debug, Default)]
struct StreamProbeSummary {
    w2d_versions: BTreeSet<String>,
    w3d_hsf_count: u64,
    w3d_hsf_versions: BTreeSet<String>,
    capped: bool,
}

fn decode_archive(
    ctx: &DecodeContext<'_>,
    dialect: DwfDialect,
    prefix_header: Option<DwfHeaderVersion>,
    snapshot: &ArchiveSnapshot<'_>,
    archive_view: View<'_>,
    state: &mut DecodeState,
) -> Result<(), CodecError> {
    let inventory = ArchiveInventory::from_snapshot(snapshot);
    insert_attribute(
        &mut state.attributes,
        cadmpeg_core::nonblank_const!("dwf.archive_member_count"),
        inventory.total_members.to_string(),
    );
    if let Some(header) = prefix_header {
        let ver = header.version_string();
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.header_prefix_version"),
            ver.clone(),
        );
        state
            .declared
            .push((cadmpeg_core::nonblank_const!("header_version"), ver));
    }

    if ctx.container_only() {
        return Ok(());
    }

    if dialect == DwfDialect::Dwfx {
        read_opc_metadata(ctx, snapshot, state)?;
    }

    let manifest = read_manifest(ctx, snapshot, dialect, state)?;
    if let Some(info) = &manifest {
        record_manifest_metadata(info, state);
        if info.sections_capped || info.resources_capped {
            state.scan_capped = true;
        }
    }

    for member in &inventory.descriptor_members {
        push_unique(&mut state.descriptor_targets, member);
    }

    parse_descriptors(ctx, snapshot, state)?;

    if let Some(units) = &state.properties.units {
        state.units_set.insert(units.clone());
    }

    let stream_probes = probe_geometry_streams(ctx, snapshot, archive_view, &inventory)?;
    if stream_probes.capped {
        state.scan_capped = true;
    }

    if state.scan_capped {
        state.losses.push(DwfLossCode::SectionScanCapped.note(
            "DWF section, descriptor, or geometry stream inventory exceeded per-decode scan bounds",
        ));
    }

    finalize_archive_attributes(&inventory, &stream_probes, state);
    emit_archive_pending_losses(&inventory, &stream_probes, state);

    Ok(())
}

fn finalize_archive_attributes(
    inventory: &ArchiveInventory,
    stream_probes: &StreamProbeSummary,
    state: &mut DecodeState,
) {
    record_properties_attributes(&state.properties, &mut state.attributes);

    if !state.units_set.is_empty() {
        let joined = state
            .units_set
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join(",");
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.units"),
            joined.clone(),
        );
        state
            .declared
            .push((cadmpeg_core::nonblank_const!("units"), joined));
    }
    if !state.section_titles.is_empty() {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.section_titles"),
            state.section_titles.join("; "),
        );
    }
    if !state.section_role_counts.is_empty() {
        let formatted = state
            .section_role_counts
            .iter()
            .map(|(role, count)| format!("{role}={count}"))
            .collect::<Vec<_>>()
            .join(",");
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.section_roles"),
            formatted,
        );
        if let Some(&count) = state.section_role_counts.get(SectionRole::EPlot.label()) {
            insert_attribute(
                &mut state.attributes,
                cadmpeg_core::nonblank_const!("dwf.eplot_section_count"),
                count.to_string(),
            );
        }
        if let Some(&count) = state.section_role_counts.get(SectionRole::EModel.label()) {
            insert_attribute(
                &mut state.attributes,
                cadmpeg_core::nonblank_const!("dwf.emodel_section_count"),
                count.to_string(),
            );
        }
    }

    record_resource_attributes(
        inventory,
        stream_probes,
        &mut state.attributes,
        &mut state.declared,
    );
}

fn record_legacy_attributes(info: &LegacyDwfInfo, state: &mut DecodeState) {
    if let Some(title) = &info.title {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.title"),
            title.clone(),
        );
    }
    if let Some(author) = &info.author {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.author"),
            author.clone(),
        );
    }
    if let Some(subject) = &info.subject {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.subject"),
            subject.clone(),
        );
    }
    if let Some(description) = &info.description {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.description"),
            description.clone(),
        );
    }
    if let Some(creator) = &info.creator {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.creator"),
            creator.clone(),
        );
    }
    if let Some(created) = &info.created {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.created"),
            created.clone(),
        );
    }
    if let Some(modified) = &info.modified {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.modified"),
            modified.clone(),
        );
    }
    if let Some(source_filename) = &info.source_filename {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.source_filename"),
            source_filename.clone(),
        );
    }
    if let Some(units) = &info.units {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.units"),
            units.clone(),
        );
        state
            .declared
            .push((cadmpeg_core::nonblank_const!("units"), units.clone()));
    }
    insert_attribute(
        &mut state.attributes,
        cadmpeg_core::nonblank_const!("dwf.legacy_opcode_count"),
        info.opcode_count.to_string(),
    );
    match info.encoding {
        LegacyStreamEncoding::Ascii => {}
        LegacyStreamEncoding::Binary => {
            insert_attribute(
                &mut state.attributes,
                cadmpeg_core::nonblank_const!("dwf.legacy_has_binary"),
                "true".to_owned(),
            );
        }
        LegacyStreamEncoding::Zlib => {
            insert_attribute(
                &mut state.attributes,
                cadmpeg_core::nonblank_const!("dwf.legacy_has_zlib"),
                "true".to_owned(),
            );
        }
    }
    if info.has_end_of_dwf {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.legacy_end_of_dwf"),
            "true".to_owned(),
        );
    }
}

fn read_opc_metadata(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    state: &mut DecodeState,
) -> Result<(), CodecError> {
    if let Some(entry) = container::resolve_member(snapshot, container::CONTENT_TYPES_MEMBER) {
        let name = entry.name.clone();
        if let Some(ct) = container::read_xml_member(
            ctx,
            snapshot,
            &name,
            xml::parse_content_types,
            DwfLossCode::MetadataUnreadable,
            &mut state.losses,
        )? {
            for target in ct.manifest_overrides {
                push_unique(&mut state.manifest_targets, &target);
            }
            for target in ct.descriptor_overrides {
                push_unique(&mut state.descriptor_targets, &target);
            }
        }
    }

    if let Some(entry) = container::resolve_member(snapshot, container::ROOT_RELS_MEMBER) {
        let name = entry.name.clone();
        if let Some(rels) = container::read_xml_member(
            ctx,
            snapshot,
            &name,
            xml::parse_opc_rels,
            DwfLossCode::MetadataUnreadable,
            &mut state.losses,
        )? {
            if let Some(ds) = rels.document_sequence_target {
                insert_attribute(
                    &mut state.attributes,
                    cadmpeg_core::nonblank_const!("dwf.dwfx_document_sequence"),
                    ds,
                );
            }
            if let Some(fdseq) = rels.fixed_document_sequence_target {
                insert_attribute(
                    &mut state.attributes,
                    cadmpeg_core::nonblank_const!("dwf.xps_fixed_document_sequence"),
                    fdseq,
                );
            }
            for target in rels.manifest_targets {
                push_unique(&mut state.manifest_targets, &target);
            }
            state.core_props_target = rels.core_properties_target;
        }
    }

    let core_candidate = state
        .core_props_target
        .as_deref()
        .unwrap_or(container::CORE_PROPERTIES_MEMBER);
    if let Some(entry) = container::resolve_member(snapshot, core_candidate) {
        let name = entry.name.clone();
        if let Some(core_props) = container::read_xml_member(
            ctx,
            snapshot,
            &name,
            xml::parse_core_properties,
            DwfLossCode::MetadataUnreadable,
            &mut state.losses,
        )? {
            state.properties.merge_missing_from(&core_props);
        }
    }

    Ok(())
}

fn read_manifest(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    dialect: DwfDialect,
    state: &mut DecodeState,
) -> Result<Option<DwfManifestInfo>, CodecError> {
    let mut candidate_name = None;
    for target in &state.manifest_targets {
        if let Some(entry) = container::resolve_member(snapshot, target) {
            candidate_name = Some(entry.name.clone());
            break;
        }
    }
    if candidate_name.is_none() {
        candidate_name =
            container::find_primary_manifest(snapshot, dialect).map(|entry| entry.name.clone());
    }

    let Some(name) = candidate_name else {
        if dialect == DwfDialect::V6 {
            state.losses.push(
                DwfLossCode::ManifestUnreadable
                    .note("DWF v6 archive does not contain a `manifest.xml` member"),
            );
        }
        return Ok(None);
    };

    container::read_xml_member(
        ctx,
        snapshot,
        &name,
        xml::parse_dwf_manifest,
        DwfLossCode::ManifestUnreadable,
        &mut state.losses,
    )
}

fn record_manifest_metadata(info: &DwfManifestInfo, state: &mut DecodeState) {
    state.properties.merge_missing_from(&info.properties);

    if let Some(version) = &info.version {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.manifest_version"),
            version.clone(),
        );
        state.declared.push((
            cadmpeg_core::nonblank_const!("manifest_version"),
            version.clone(),
        ));
    }
    if let Some(object_id) = &info.object_id {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.manifest_object_id"),
            object_id.clone(),
        );
    }
    if !info.interfaces.is_empty() {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.interfaces"),
            info.interfaces.join(","),
        );
    }
    if !info.sections.is_empty() {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.section_count"),
            info.sections.len().to_string(),
        );
        state.declared.push((
            cadmpeg_core::nonblank_const!("section_count"),
            info.sections.len().to_string(),
        ));
    }
    if info.dependency_count > 0 {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.dependency_count"),
            info.dependency_count.to_string(),
        );
    }

    for (role, count) in info.section_role_counts() {
        let entry = state.section_role_counts.entry(role).or_insert(0_u64);
        *entry = entry.checked_add(count).unwrap_or(*entry);
    }

    for section in &info.sections {
        if let Some(title) = &section.title {
            if state.section_titles.len() < MAX_RECORDED_TITLES {
                push_unique(&mut state.section_titles, title);
            }
        }
        if let Some(href) = &section.descriptor_href {
            push_unique(&mut state.descriptor_targets, href);
        } else if let Some(sec_name) = &section.name {
            let candidate = format!("{sec_name}/descriptor.xml");
            push_unique(&mut state.descriptor_targets, &candidate);
        }
        for resource in &section.resources {
            tally_resource(resource, &mut state.declared_counts);
        }
    }
}

fn parse_descriptors(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    state: &mut DecodeState,
) -> Result<(), CodecError> {
    let mut parsed_members: BTreeSet<String> = BTreeSet::new();
    let had_manifest_roles = !state.section_role_counts.is_empty();
    let targets = state.descriptor_targets.clone();

    for target in &targets {
        if parsed_members.len() >= MAX_DESCRIPTORS_PARSED {
            state.scan_capped = true;
            break;
        }
        let Some(entry) = container::resolve_member(snapshot, target) else {
            continue;
        };
        let member_name = entry.name.clone();
        if !parsed_members.insert(member_name.clone()) {
            continue;
        }
        let Some(desc) = container::read_xml_member(
            ctx,
            snapshot,
            &member_name,
            xml::parse_section_descriptor,
            DwfLossCode::DescriptorUnreadable,
            &mut state.losses,
        )?
        else {
            continue;
        };

        state.properties.merge_missing_from(&desc.properties);
        if let Some(units) = desc.units {
            state.units_set.insert(units);
        }
        if let Some(title) = &desc.title {
            if state.section_titles.len() < MAX_RECORDED_TITLES {
                push_unique(&mut state.section_titles, title);
            }
        }
        if !had_manifest_roles {
            if let Some(role) = desc.role {
                let count = state
                    .section_role_counts
                    .entry(role.label())
                    .or_insert(0_u64);
                *count = count.checked_add(1).unwrap_or(*count);
            }
        }
        if desc.resources_capped {
            state.scan_capped = true;
        }
        for resource in &desc.resources {
            tally_resource(resource, &mut state.declared_counts);
        }
    }

    Ok(())
}

fn probe_geometry_streams(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    archive_view: View<'_>,
    inventory: &ArchiveInventory,
) -> Result<StreamProbeSummary, CodecError> {
    let mut summary = StreamProbeSummary::default();
    let mut probed: usize = 0;

    for member in &inventory.w3d_members {
        if probed >= MAX_GEOMETRY_PROBES {
            summary.capped = true;
            break;
        }
        let Some(next_probed) = probed.checked_add(1) else {
            summary.capped = true;
            break;
        };
        probed = next_probed;
        let Some(entry) = snapshot.entry(member) else {
            continue;
        };
        if let Some(head) = container::probe_member_head(ctx, archive_view, entry)? {
            if let Some(hsf) = stream::parse_w3d_hsf_header(&head) {
                summary.w3d_hsf_count = summary
                    .w3d_hsf_count
                    .checked_add(1)
                    .unwrap_or(summary.w3d_hsf_count);
                summary.w3d_hsf_versions.insert(hsf.version);
            }
        }
    }

    for member in &inventory.w2d_members {
        if probed >= MAX_GEOMETRY_PROBES {
            summary.capped = true;
            break;
        }
        let Some(next_probed) = probed.checked_add(1) else {
            summary.capped = true;
            break;
        };
        probed = next_probed;
        let Some(entry) = snapshot.entry(member) else {
            continue;
        };
        if let Some(head) = container::probe_member_head(ctx, archive_view, entry)? {
            if let Some(w2d) = stream::parse_w2d_header(&head) {
                summary.w2d_versions.insert(w2d.label());
            }
        }
    }

    Ok(summary)
}

fn record_properties_attributes(
    props: &DwfProperties,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    if let Some(title) = &props.title {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.title"),
            title.clone(),
        );
    }
    if let Some(author) = &props.author {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.author"),
            author.clone(),
        );
    }
    if let Some(subject) = &props.subject {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.subject"),
            subject.clone(),
        );
    }
    if let Some(description) = &props.description {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.description"),
            description.clone(),
        );
    }
    if let Some(creator) = &props.creator {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.creator"),
            creator.clone(),
        );
    }
    if let Some(created) = &props.created {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.created"),
            created.clone(),
        );
    }
    if let Some(modified) = &props.modified {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.modified"),
            modified.clone(),
        );
    }
    if let Some(source_product) = &props.source_product {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.source_product"),
            source_product.clone(),
        );
    }
    if let Some(source_product_version) = &props.source_product_version {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.source_product_version"),
            source_product_version.clone(),
        );
    }
    if let Some(source_filename) = &props.source_filename {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.source_filename"),
            source_filename.clone(),
        );
    }
    if let Some(keywords) = &props.keywords {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.keywords"),
            keywords.clone(),
        );
    }
}

fn record_resource_attributes(
    inventory: &ArchiveInventory,
    probes: &StreamProbeSummary,
    attributes: &mut BTreeMap<NonBlankString, String>,
    declared: &mut Vec<(NonBlankString, String)>,
) {
    if !inventory.w2d_members.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.w2d_member_count"),
            inventory.w2d_members.len().to_string(),
        );
    }
    if !probes.w2d_versions.is_empty() {
        let versions = probes
            .w2d_versions
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join(",");
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.w2d_versions"),
            versions,
        );
    }
    if !inventory.w3d_members.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.w3d_member_count"),
            inventory.w3d_members.len().to_string(),
        );
    }
    if probes.w3d_hsf_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.w3d_hsf_stream_count"),
            probes.w3d_hsf_count.to_string(),
        );
    }
    if !probes.w3d_hsf_versions.is_empty() {
        let versions = probes
            .w3d_hsf_versions
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join(",");
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.w3d_hsf_versions"),
            versions.clone(),
        );
        declared.push((cadmpeg_core::nonblank_const!("hsf_versions"), versions));
    }
    if inventory.xps_members > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.xps_member_count"),
            inventory.xps_members.to_string(),
        );
    }
    if inventory.xps_pages > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.xps_page_count"),
            inventory.xps_pages.to_string(),
        );
    }
    if inventory.thumbnail_members > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.thumbnail_member_count"),
            inventory.thumbnail_members.to_string(),
        );
    }
    if inventory.object_data_members > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.object_data_member_count"),
            inventory.object_data_members.to_string(),
        );
    }
}

fn emit_archive_pending_losses(
    inventory: &ArchiveInventory,
    probes: &StreamProbeSummary,
    state: &mut DecodeState,
) {
    if !inventory.w2d_members.is_empty() || state.declared_counts.w2d > 0 {
        state.losses.push(DwfLossCode::W2dGeometryDecodePending.note(format!(
            "DWF 2D W2D vector geometry ({} archive member(s), {} declared resource(s)) is not decoded into neutral geometry",
            inventory.w2d_members.len(),
            state.declared_counts.w2d
        )));
    }
    if !inventory.w3d_members.is_empty() || state.declared_counts.w3d > 0 {
        let hsf_detail = if probes.w3d_hsf_versions.is_empty() {
            String::new()
        } else {
            let versions = probes
                .w3d_hsf_versions
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            format!("; detected HOOPS Stream Format version(s): {versions}")
        };
        state.losses.push(DwfLossCode::W3dGeometryDecodePending.note(format!(
            "DWF 3D W3D geometry ({} archive member(s), {} declared resource(s){hsf_detail}) is not decoded into neutral geometry",
            inventory.w3d_members.len(),
            state.declared_counts.w3d
        )));
    }
    if inventory.xps_members > 0 {
        state.losses.push(DwfLossCode::XpsGeometryDecodePending.note(format!(
            "DWFx XPS fixed-page vector geometry ({} XPS part(s), {} FixedPage(s)) is not decoded into neutral geometry",
            inventory.xps_members, inventory.xps_pages
        )));
    }
    if inventory.object_data_members > 0 || state.declared_counts.object_data > 0 {
        state.losses.push(DwfLossCode::ObjectDataDecodePending.note(
            "DWF object-definition and content-presentation XML payloads are not decoded into neutral attributes",
        ));
    }
    if inventory.thumbnail_members > 0 || state.declared_counts.thumbnails > 0 {
        state.losses.push(
            DwfLossCode::ThumbnailDecodePending
                .note("DWF thumbnail and preview image assets are not transferred"),
        );
    }
}

fn tally_resource(resource: &xml::DwfResource, counts: &mut DeclaredResourceCounts) {
    if resource.is_w2d() {
        counts.w2d = counts.w2d.checked_add(1).unwrap_or(counts.w2d);
    } else if resource.is_w3d() {
        counts.w3d = counts.w3d.checked_add(1).unwrap_or(counts.w3d);
    } else if resource.is_thumbnail() {
        counts.thumbnails = counts
            .thumbnails
            .checked_add(1)
            .unwrap_or(counts.thumbnails);
    } else if resource.is_object_data() {
        counts.object_data = counts
            .object_data
            .checked_add(1)
            .unwrap_or(counts.object_data);
    }
}

fn push_unique(list: &mut Vec<String>, item: &str) {
    let normalized = container::normalize_path(item);
    if !normalized.is_empty()
        && !list
            .iter()
            .any(|existing| container::normalize_path(existing).eq_ignore_ascii_case(&normalized))
    {
        list.push(item.to_owned());
    }
}
