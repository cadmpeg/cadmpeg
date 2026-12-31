// SPDX-License-Identifier: Apache-2.0
//! Bounded Autodesk `DWF` / `DWFx` container, metadata, section descriptor,
//! `W2D`, `W3D` (`;; HSF V...`), `XPS`, object-definition, and thumbnail decode.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::has_extension;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::ArchiveSnapshot;
use cadmpeg_core::decode::{DecodeContext, DecodeDepth, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{Asset, AssetId};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{CadIr, ExternalDocument, SourceFidelity, SourceMeta};

use crate::container::{self, insert_attribute, OpenedSource, MAX_STREAM_MEMBER_BYTES};
use crate::dialect::DwfDialect;
use crate::loss::DwfLossCode;
use crate::object_data::{self, ObjectDataModel, MAX_THUMBNAIL_BYTES};
use crate::planar::{self, unit_to_mm, PlanarSheet};
use crate::stream::{self, DwfHeaderVersion, LegacyDwfInfo, LegacyStreamEncoding};
use crate::w2d;
use crate::w3d;
use crate::xml::{self, DwfManifestInfo, DwfProperties, SectionRole};
use crate::xps::{self, XpsDecodeOutput};

// resource-cap: MAX_DESCRIPTORS_PARSED = 4
const MAX_DESCRIPTORS_PARSED: usize = 128;

// resource-cap: MAX_GEOMETRY_PROBES = 4
const MAX_GEOMETRY_PROBES: usize = 128;

// resource-cap: MAX_RECORDED_TITLES = 4
const MAX_RECORDED_TITLES: usize = 32;

// resource-cap: MAX_PAYLOAD_DECODES = 4
const MAX_PAYLOAD_DECODES: usize = 128;

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let opened = container::open(ctx, root)?;
    let mut state = DecodeState {
        losses: opened.losses,
        ..DecodeState::default()
    };
    let mut ir = CadIr::empty();
    let mut transferred = false;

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
                let bytes = view.window();
                if let Some(info) = stream::parse_legacy_dwf_stream(bytes) {
                    record_legacy_attributes(&info, &mut state);
                }
                let decoded_w2d = w2d::decode_w2d_stream(
                    ctx,
                    bytes,
                    state.attributes.get("dwf.title").cloned(),
                    state.attributes.get("dwf.units").map(String::as_str),
                )?;
                if decoded_w2d.saw_zlib {
                    insert_attribute(
                        &mut state.attributes,
                        cadmpeg_core::nonblank_const!("dwf.legacy_has_zlib"),
                        "true".to_owned(),
                    );
                }
                if !decoded_w2d.sheet.is_empty()
                    || decoded_w2d.sheet.layers.iter().any(|l| l.is_explicit)
                {
                    let emit_design = ctx.depth() == DecodeDepth::Design;
                    let root_def_id = ProductDefinitionId::mint("dwf:model:product#root")
                        .map_err(|e| CodecError::malformed(format!("invalid root def id: {e}")))?;
                    let sheets = vec![decoded_w2d.sheet];
                    let lowered = planar::lower_planar_sheets(
                        ctx,
                        &mut ir,
                        &sheets,
                        emit_design,
                        "dwf.w2d",
                        &root_def_id,
                    )?;
                    let mut root_def =
                        ProductDefinition::root(root_def_id.clone(), ExternalDocument::default());
                    root_def.kind = Some(ProductDefinitionKind::Part);
                    root_def.title = state.attributes.get("dwf.title").cloned();
                    root_def.bodies.clone_from(&lowered.body_ids);
                    ctx.charge_entities(1, "DWF root product definition")?;
                    ir.model.product_definitions.push(root_def);
                    if emit_design {
                        planar::attach_design_timeline(
                            ctx,
                            &mut ir,
                            &root_def_id,
                            state.attributes.get("dwf.title").cloned(),
                            lowered.timeline_members,
                            &lowered.body_ids,
                        )?;
                    }
                    transferred = true;
                }
                if decoded_w2d.has_unsupported {
                    let detail = decoded_w2d
                        .unsupported_reason
                        .unwrap_or_else(|| "unsupported W2D opcodes encountered".to_owned());
                    state
                        .losses
                        .push(DwfLossCode::W2dGeometryDecodePending.note(format!(
                            "legacy DWF 2D Whip! stream partially decoded: {detail}"
                        )));
                }
            }
            DwfDialect::Legacy
        }
        OpenedSource::Archive {
            dialect,
            prefix_header,
            snapshot,
            archive_view,
        } => {
            transferred = decode_archive(
                ctx,
                *dialect,
                *prefix_header,
                snapshot,
                *archive_view,
                &mut state,
                &mut ir,
            )?;
            *dialect
        }
    };

    ir.source = Some(SourceMeta::classified(
        dialect.layers(state.declared),
        state.attributes,
    ));
    ir.finalize();

    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), transferred));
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
    units_by_resource: BTreeMap<String, String>,
    eplot_default_units: Option<String>,
    emodel_default_units: Option<String>,
    section_titles: Vec<String>,
    section_role_counts: BTreeMap<&'static str, u64>,
    manifest_targets: Vec<String>,
    descriptor_targets: Vec<String>,
    core_props_target: Option<String>,
    fdseq_target: Option<String>,
    scan_capped: bool,
}

#[derive(Debug, Default)]
struct ArchiveInventory {
    total_count: u64,
    w2d_members: Vec<String>,
    w3d_members: Vec<String>,
    xps_members: u64,
    xps_fdseq_members: Vec<String>,
    xps_fdoc_members: Vec<String>,
    xps_page_members: Vec<String>,
    thumbnail_members: Vec<String>,
    object_data_members: Vec<String>,
    descriptor_members: Vec<String>,
}

impl ArchiveInventory {
    fn from_snapshot(snapshot: &ArchiveSnapshot<'_>) -> Self {
        let mut inv = Self::default();
        for entry in snapshot.entries() {
            if entry.is_folder() {
                continue;
            }
            inv.total_count = inv.total_count.checked_add(1).unwrap_or(inv.total_count);
            let name = entry.name.as_str();
            if container::is_w2d_name(name) {
                inv.w2d_members.push(entry.name.clone());
            } else if container::is_w3d_name(name) {
                inv.w3d_members.push(entry.name.clone());
            } else if container::is_xps_name(name) {
                inv.xps_members = inv.xps_members.checked_add(1).unwrap_or(inv.xps_members);
                if has_extension(name, "fdseq") {
                    inv.xps_fdseq_members.push(entry.name.clone());
                } else if has_extension(name, "fdoc") {
                    inv.xps_fdoc_members.push(entry.name.clone());
                } else if container::is_xps_page_name(name) {
                    inv.xps_page_members.push(entry.name.clone());
                }
            } else if container::is_any_descriptor_name(name) {
                inv.descriptor_members.push(entry.name.clone());
            } else if container::is_thumbnail_name(name) {
                inv.thumbnail_members.push(entry.name.clone());
            } else if container::is_object_data_name(name) {
                inv.object_data_members.push(entry.name.clone());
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

#[derive(Debug, Default)]
struct PayloadOutcome {
    w2d_pending_reason: Option<String>,
    w3d_pending_reason: Option<String>,
    xps_pending_reason: Option<String>,
    object_data_pending_reason: Option<String>,
    thumbnail_pending_reason: Option<String>,
    thumbnail_embedded_count: u64,
}

fn decode_archive(
    ctx: &DecodeContext<'_>,
    dialect: DwfDialect,
    prefix_header: Option<DwfHeaderVersion>,
    snapshot: &ArchiveSnapshot<'_>,
    archive_view: View<'_>,
    state: &mut DecodeState,
    ir: &mut CadIr,
) -> Result<bool, CodecError> {
    let inventory = ArchiveInventory::from_snapshot(snapshot);
    insert_attribute(
        &mut state.attributes,
        cadmpeg_core::nonblank_const!("dwf.archive_member_count"),
        inventory.total_count.to_string(),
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
        return Ok(false);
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

    let mut outcome = PayloadOutcome::default();
    let emit_design = ctx.depth() == DecodeDepth::Design;
    let mut planar_sheets: Vec<PlanarSheet> = Vec::new();
    let mut w3d_scenes: Vec<(w3d::W3dScene, f64)> = Vec::new();
    let mut object_model = ObjectDataModel::default();

    decode_w2d_members(
        ctx,
        snapshot,
        &inventory,
        state,
        &mut planar_sheets,
        &mut outcome,
    )?;
    decode_xps_pages(
        ctx,
        snapshot,
        &inventory,
        state,
        &mut planar_sheets,
        &mut outcome,
    )?;
    decode_object_data_members(ctx, snapshot, &inventory, &mut object_model, &mut outcome)?;
    decode_w3d_members(
        ctx,
        snapshot,
        &inventory,
        state,
        &mut w3d_scenes,
        &mut outcome,
    )?;

    let root_def_id = ProductDefinitionId::mint("dwf:model:product#root")
        .map_err(|e| CodecError::malformed(format!("invalid DWF root product id: {e}")))?;
    let mut root_def = ProductDefinition::root(root_def_id.clone(), ExternalDocument::default());
    root_def.title.clone_from(&state.properties.title);
    root_def
        .description
        .clone_from(&state.properties.description);

    let lowered_planar =
        planar::lower_planar_sheets(ctx, ir, &planar_sheets, emit_design, "dwf.2d", &root_def_id)?;
    root_def.bodies.clone_from(&lowered_planar.body_ids);

    embed_thumbnails(ctx, snapshot, &inventory, ir, &mut outcome)?;

    let need_root = !lowered_planar.body_ids.is_empty()
        || !lowered_planar.tess_nodes.is_empty()
        || !lowered_planar.timeline_members.is_empty()
        || !ir.model.presentation_layers.is_empty()
        || !object_model.is_empty()
        || w3d_scenes.iter().any(|(s, _)| !s.is_empty());

    if need_root {
        ctx.charge_entities(1, "DWF root product definition")?;
        ir.model.product_definitions.push(root_def);
        if emit_design && !lowered_planar.timeline_members.is_empty() {
            planar::attach_design_timeline(
                ctx,
                ir,
                &root_def_id,
                state.properties.title.clone(),
                lowered_planar.timeline_members,
                &lowered_planar.body_ids,
            )?;
        }
        let bindings = object_data::lower_object_data(ctx, ir, &root_def_id, &object_model)?;
        bindings.bind_w2d_geometry(
            ir,
            &root_def_id,
            &lowered_planar.body_nodes,
            &lowered_planar.tess_nodes,
        );
        for (stream_idx, (scene, scale_to_mm)) in w3d_scenes.iter().enumerate() {
            w3d::lower_w3d_scene(
                ctx,
                ir,
                &root_def_id,
                stream_idx,
                scene,
                *scale_to_mm,
                &bindings,
            )?;
        }
    }

    if outcome.thumbnail_embedded_count > 0 {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("dwf.thumbnail_embedded_count"),
            outcome.thumbnail_embedded_count.to_string(),
        );
    }

    if state.scan_capped {
        state.losses.push(DwfLossCode::SectionScanCapped.note(
            "DWF section, descriptor, or geometry stream inventory exceeded per-decode scan bounds",
        ));
    }

    finalize_archive_attributes(&inventory, &stream_probes, state);
    emit_archive_pending_losses(&inventory, &stream_probes, &outcome, state);

    let transferred = !ir.geometry.bodies.is_empty()
        || !ir.model.tessellations.is_empty()
        || !ir.model.assets.is_empty()
        || !ir.model.attributes.is_empty()
        || !ir.model.product_definitions.is_empty();

    Ok(transferred)
}

fn decode_w2d_members(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    inventory: &ArchiveInventory,
    state: &mut DecodeState,
    sheets: &mut Vec<PlanarSheet>,
    outcome: &mut PayloadOutcome,
) -> Result<(), CodecError> {
    if inventory.w2d_members.is_empty() {
        if state.declared_counts.w2d > 0 {
            outcome.w2d_pending_reason = Some(format!(
                "{} declared W2D resource(s) are missing from the archive",
                state.declared_counts.w2d
            ));
        }
        return Ok(());
    }

    for (idx, member) in inventory.w2d_members.iter().enumerate() {
        if idx >= MAX_PAYLOAD_DECODES {
            state.scan_capped = true;
            outcome.w2d_pending_reason = Some("W2D member count exceeded decode bound".to_owned());
            break;
        }
        let Some(bytes) =
            container::read_member_bytes(ctx, snapshot, member, MAX_STREAM_MEMBER_BYTES)?
        else {
            outcome.w2d_pending_reason =
                Some(format!("W2D member `{member}` could not be expanded"));
            continue;
        };
        let norm_key = container::normalize_path(member).to_ascii_lowercase();
        let fallback_units = state
            .units_by_resource
            .get(&norm_key)
            .or(state.eplot_default_units.as_ref())
            .or(state.properties.units.as_ref())
            .map(String::as_str);
        let sheet_name = Some(member.clone());
        let decoded = w2d::decode_w2d_stream(ctx, &bytes, sheet_name, fallback_units)?;
        if decoded.has_unsupported {
            outcome.w2d_pending_reason = decoded
                .unsupported_reason
                .or_else(|| Some(format!("unsupported opcodes in W2D member `{member}`")));
        }
        if !decoded.sheet.is_empty() || decoded.sheet.layers.iter().any(|l| l.is_explicit) {
            sheets.push(decoded.sheet);
        }
    }
    Ok(())
}

fn decode_xps_pages(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    inventory: &ArchiveInventory,
    state: &mut DecodeState,
    sheets: &mut Vec<PlanarSheet>,
    outcome: &mut PayloadOutcome,
) -> Result<(), CodecError> {
    if inventory.xps_members == 0 {
        return Ok(());
    }

    let ordered_pages = resolve_xps_page_order(ctx, snapshot, inventory, state)?;
    let mut xps_out = XpsDecodeOutput::default();

    for (idx, page_name) in ordered_pages.iter().enumerate() {
        if idx >= MAX_PAYLOAD_DECODES {
            state.scan_capped = true;
            xps_out.note_unsupported("XPS FixedPage count exceeded decode bound");
            break;
        }
        let Some(bytes) = container::read_member_bytes(
            ctx,
            snapshot,
            page_name,
            container::MAX_XML_MEMBER_BYTES,
        )?
        else {
            xps_out.note_unsupported(format!("XPS FixedPage `{page_name}` could not be expanded"));
            continue;
        };
        match xps::parse_fixed_page(ctx, &bytes, Some(page_name.clone()), &mut xps_out) {
            Ok(()) => {}
            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
            Err(error) => {
                xps_out.note_unsupported(format!(
                    "XPS FixedPage `{page_name}` could not be parsed: {error}"
                ));
            }
        }
    }

    sheets.extend(xps_out.sheets);
    if xps_out.has_unsupported {
        outcome.xps_pending_reason = xps_out
            .unsupported_reason
            .or_else(|| Some("unsupported XPS FixedPage elements encountered".to_owned()));
    }
    Ok(())
}

fn resolve_xps_page_order(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    inventory: &ArchiveInventory,
    state: &DecodeState,
) -> Result<Vec<String>, CodecError> {
    let mut fdoc_targets = Vec::new();
    let fdseq_candidate = state
        .fdseq_target
        .as_deref()
        .and_then(|t| container::resolve_member(snapshot, t))
        .map(|entry| entry.name.clone())
        .or_else(|| inventory.xps_fdseq_members.first().cloned());

    if let Some(fdseq_name) = fdseq_candidate {
        if let Some(bytes) = container::read_member_bytes(
            ctx,
            snapshot,
            &fdseq_name,
            container::MAX_XML_MEMBER_BYTES,
        )? {
            if let Ok(targets) = xps::parse_fixed_document_sequence(ctx, &bytes) {
                fdoc_targets = targets;
            }
        }
    }

    if fdoc_targets.is_empty() {
        fdoc_targets.clone_from(&inventory.xps_fdoc_members);
    }

    let mut page_targets = Vec::new();
    for fdoc_target in &fdoc_targets {
        let Some(entry) = container::resolve_member(snapshot, fdoc_target) else {
            continue;
        };
        let fdoc_name = entry.name.clone();
        let doc_dir = parent_dir(&fdoc_name);
        if let Some(bytes) = container::read_member_bytes(
            ctx,
            snapshot,
            &fdoc_name,
            container::MAX_XML_MEMBER_BYTES,
        )? {
            if let Ok(pages) = xps::parse_fixed_document(ctx, &bytes, doc_dir) {
                for page in pages {
                    if let Some(resolved) = container::resolve_member(snapshot, &page) {
                        push_unique(&mut page_targets, &resolved.name);
                    }
                }
            }
        }
    }

    if page_targets.is_empty() {
        page_targets.clone_from(&inventory.xps_page_members);
        page_targets.sort();
    }
    Ok(page_targets)
}

fn decode_object_data_members(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    inventory: &ArchiveInventory,
    model: &mut ObjectDataModel,
    outcome: &mut PayloadOutcome,
) -> Result<(), CodecError> {
    if inventory.object_data_members.is_empty() {
        return Ok(());
    }

    for (idx, member) in inventory.object_data_members.iter().enumerate() {
        if idx >= MAX_PAYLOAD_DECODES {
            outcome.object_data_pending_reason =
                Some("object-data member count exceeded decode bound".to_owned());
            break;
        }
        let Some(bytes) =
            container::read_member_bytes(ctx, snapshot, member, container::MAX_XML_MEMBER_BYTES)?
        else {
            outcome.object_data_pending_reason =
                Some(format!("object-data XML `{member}` could not be expanded"));
            continue;
        };
        match object_data::parse_object_data_xml(ctx, &bytes, member) {
            Ok(parsed) => model.merge(parsed),
            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
            Err(error) => {
                outcome.object_data_pending_reason = Some(format!(
                    "object-data XML `{member}` could not be parsed: {error}"
                ));
            }
        }
    }

    if model.has_unsupported && outcome.object_data_pending_reason.is_none() {
        outcome.object_data_pending_reason = model
            .unsupported_reason
            .clone()
            .or_else(|| Some("unsupported object-data XML elements encountered".to_owned()));
    }
    Ok(())
}

fn decode_w3d_members(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    inventory: &ArchiveInventory,
    state: &mut DecodeState,
    scenes: &mut Vec<(w3d::W3dScene, f64)>,
    outcome: &mut PayloadOutcome,
) -> Result<(), CodecError> {
    if inventory.w3d_members.is_empty() {
        if state.declared_counts.w3d > 0 {
            outcome.w3d_pending_reason = Some(format!(
                "{} declared W3D resource(s) are missing from the archive",
                state.declared_counts.w3d
            ));
        }
        return Ok(());
    }

    for (idx, member) in inventory.w3d_members.iter().enumerate() {
        if idx >= MAX_PAYLOAD_DECODES {
            state.scan_capped = true;
            outcome.w3d_pending_reason = Some("W3D member count exceeded decode bound".to_owned());
            break;
        }
        let Some(bytes) =
            container::read_member_bytes(ctx, snapshot, member, MAX_STREAM_MEMBER_BYTES)?
        else {
            outcome.w3d_pending_reason =
                Some(format!("W3D member `{member}` could not be expanded"));
            continue;
        };
        let scene = w3d::parse_w3d_stream(&bytes);
        if scene.has_unsupported {
            outcome.w3d_pending_reason = scene
                .unsupported_reason
                .clone()
                .or_else(|| Some(format!("unsupported HSF opcodes in `{member}`")));
        }
        let norm_key = container::normalize_path(member).to_ascii_lowercase();
        let scale_to_mm = state
            .units_by_resource
            .get(&norm_key)
            .or(state.emodel_default_units.as_ref())
            .or(state.properties.units.as_ref())
            .and_then(|u| unit_to_mm(u))
            .unwrap_or(1.0);
        if !scene.is_empty() {
            scenes.push((scene, scale_to_mm));
        }
    }
    Ok(())
}

fn embed_thumbnails(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    inventory: &ArchiveInventory,
    ir: &mut CadIr,
    outcome: &mut PayloadOutcome,
) -> Result<(), CodecError> {
    if inventory.thumbnail_members.is_empty() {
        return Ok(());
    }

    for (idx, member) in inventory.thumbnail_members.iter().enumerate() {
        if idx >= MAX_PAYLOAD_DECODES {
            outcome.thumbnail_pending_reason =
                Some("thumbnail member count exceeded decode bound".to_owned());
            break;
        }
        let Some(bytes) = container::read_member_bytes(ctx, snapshot, member, MAX_THUMBNAIL_BYTES)?
        else {
            outcome.thumbnail_pending_reason =
                Some(format!("thumbnail `{member}` could not be expanded"));
            continue;
        };
        let media_type = match object_data::validate_thumbnail(member, &bytes) {
            Ok(mt) => mt,
            Err(reason) => {
                outcome.thumbnail_pending_reason = Some(reason);
                continue;
            }
        };
        let asset_id = AssetId::mint(format!("dwf:model:asset#thumbnail-{idx}"))
            .map_err(|e| CodecError::malformed(format!("invalid thumbnail asset id: {e}")))?;
        let display_name = member.rsplit('/').next().unwrap_or(member.as_str());
        if let Some(asset) = Asset::embed(
            ctx,
            "retain DWF thumbnail",
            asset_id,
            Some(display_name),
            Some(media_type),
            &bytes,
        )? {
            ctx.charge_entities(1, "DWF thumbnail asset")?;
            ir.model.assets.push(asset);
            outcome.thumbnail_embedded_count = outcome
                .thumbnail_embedded_count
                .checked_add(1)
                .unwrap_or(outcome.thumbnail_embedded_count);
        }
    }

    Ok(())
}

fn parent_dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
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
                state.fdseq_target = Some(fdseq.clone());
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
        let desc_dir = parent_dir(&member_name);
        if let Some(units) = desc.units {
            state.units_set.insert(units.clone());
            match desc.role {
                Some(SectionRole::EPlot) if state.eplot_default_units.is_none() => {
                    state.eplot_default_units = Some(units.clone());
                }
                Some(SectionRole::EModel) if state.emodel_default_units.is_none() => {
                    state.emodel_default_units = Some(units.clone());
                }
                _ => {}
            }
            for resource in &desc.resources {
                if let Some(href) = &resource.href {
                    let norm = container::normalize_path(href).to_ascii_lowercase();
                    state.units_by_resource.insert(norm, units.clone());
                    if !desc_dir.is_empty() {
                        let rel = format!(
                            "{}/{}",
                            desc_dir.trim_end_matches('/'),
                            container::normalize_path(href)
                        )
                        .to_ascii_lowercase();
                        state.units_by_resource.insert(rel, units.clone());
                    }
                }
            }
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
    if !inventory.xps_page_members.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.xps_page_count"),
            inventory.xps_page_members.len().to_string(),
        );
    }
    if !inventory.thumbnail_members.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.thumbnail_member_count"),
            inventory.thumbnail_members.len().to_string(),
        );
    }
    if !inventory.object_data_members.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("dwf.object_data_member_count"),
            inventory.object_data_members.len().to_string(),
        );
    }
}

fn emit_archive_pending_losses(
    inventory: &ArchiveInventory,
    probes: &StreamProbeSummary,
    outcome: &PayloadOutcome,
    state: &mut DecodeState,
) {
    if let Some(reason) = &outcome.w2d_pending_reason {
        state
            .losses
            .push(DwfLossCode::W2dGeometryDecodePending.note(format!(
            "DWF 2D W2D vector geometry ({} archive member(s), {} declared resource(s)): {reason}",
            inventory.w2d_members.len(),
            state.declared_counts.w2d
        )));
    }
    if let Some(reason) = &outcome.w3d_pending_reason {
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
            "DWF 3D W3D geometry ({} archive member(s), {} declared resource(s){hsf_detail}): {reason}",
            inventory.w3d_members.len(),
            state.declared_counts.w3d
        )));
    }
    if let Some(reason) = &outcome.xps_pending_reason {
        state
            .losses
            .push(DwfLossCode::XpsGeometryDecodePending.note(format!(
                "DWFx XPS fixed-page vector geometry ({} XPS part(s), {} FixedPage(s)): {reason}",
                inventory.xps_members,
                inventory.xps_page_members.len()
            )));
    }
    if let Some(reason) = &outcome.object_data_pending_reason {
        state
            .losses
            .push(DwfLossCode::ObjectDataDecodePending.note(format!(
                "DWF object-definition and content-presentation XML: {reason}"
            )));
    } else if inventory.object_data_members.is_empty() && state.declared_counts.object_data > 0 {
        state
            .losses
            .push(DwfLossCode::ObjectDataDecodePending.note(format!(
                "{} declared object-definition resource(s) are missing from the archive",
                state.declared_counts.object_data
            )));
    }
    if let Some(reason) = &outcome.thumbnail_pending_reason {
        state.losses.push(
            DwfLossCode::ThumbnailDecodePending.note(format!("DWF thumbnail asset: {reason}")),
        );
    } else if inventory.thumbnail_members.is_empty() && state.declared_counts.thumbnails > 0 {
        state
            .losses
            .push(DwfLossCode::ThumbnailDecodePending.note(format!(
                "{} declared thumbnail resource(s) are missing from the archive",
                state.declared_counts.thumbnails
            )));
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
