// SPDX-License-Identifier: Apache-2.0
//! Bounded PTC Creo Elements/Direct (`CoCreate` / `OneSpace Designer`) container,
//! metadata, directory, hierarchy, and opaque-record inventory decode into
//! [`cadmpeg_ir::CadIr`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::ArchiveSnapshot;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::{CadIr, SourceFidelity, SourceMeta};

use crate::container::{self, insert_attribute, OpenedSource, TransportKind, MAX_ZIP_PROBES};
use crate::dialect::CoCreateDialect;
use crate::loss::CoCreateLossCode;
use crate::stream::{ParsedStream, StreamMetadata};

// resource-cap: MAX_RECORDED_MEMBER_NAMES = 4
const MAX_RECORDED_MEMBER_NAMES: usize = 32;

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let opened = container::open(ctx, root)?;
    let mut state = DecodeState {
        losses: opened.losses,
        ..DecodeState::default()
    };

    let mut given_up = Vec::new();
    let dialect = match &opened.source {
        OpenedSource::Stream {
            transport,
            parsed,
            raw_size,
            expanded_size,
        } => {
            decode_stream(
                ctx,
                *transport,
                parsed,
                *raw_size,
                *expanded_size,
                &mut state,
            );
            parsed.dialect
        }
        OpenedSource::Archive { dialect, snapshot } => {
            decode_archive(ctx, root, *dialect, snapshot, &mut state, &mut given_up)?;
            *dialect
        }
    };

    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(
        dialect.layers(state.declared),
        state.attributes,
    ));
    let mut source_fidelity = SourceFidelity::for_root(root);
    GivenUpPart::commit_all(
        given_up,
        ctx,
        &mut ir,
        &mut source_fidelity,
        &mut state.losses,
    )?;
    ir.finalize();

    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = state.losses;

    Ok(Decoded {
        ir,
        source_fidelity,
        body,
    })
}

#[derive(Debug, Default)]
struct DecodeState {
    attributes: BTreeMap<NonBlankString, String>,
    declared: Vec<(NonBlankString, String)>,
    losses: Vec<LossNote>,
}

fn decode_stream(
    ctx: &DecodeContext<'_>,
    transport: TransportKind,
    parsed: &ParsedStream,
    raw_size: u64,
    expanded_size: u64,
    state: &mut DecodeState,
) {
    insert_attribute(
        &mut state.attributes,
        cadmpeg_core::nonblank_const!("cocreate.transport"),
        transport.label().to_owned(),
    );
    insert_attribute(
        &mut state.attributes,
        cadmpeg_core::nonblank_const!("cocreate.container_kind"),
        parsed.dialect.label().to_owned(),
    );
    insert_attribute(
        &mut state.attributes,
        cadmpeg_core::nonblank_const!("cocreate.header_signature"),
        parsed.signature.kind.label().to_owned(),
    );
    insert_attribute(
        &mut state.attributes,
        cadmpeg_core::nonblank_const!("cocreate.raw_bytes"),
        raw_size.to_string(),
    );
    insert_attribute(
        &mut state.attributes,
        cadmpeg_core::nonblank_const!("cocreate.expanded_bytes"),
        expanded_size.to_string(),
    );
    state.declared.push((
        cadmpeg_core::nonblank_const!("transport"),
        transport.label().to_owned(),
    ));

    if ctx.container_only() {
        return;
    }

    record_metadata(&parsed.metadata, &mut state.attributes, &mut state.declared);

    if !parsed.members.is_empty() {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("cocreate.member_count"),
            parsed.members.len().to_string(),
        );
        state.declared.push((
            cadmpeg_core::nonblank_const!("member_count"),
            parsed.members.len().to_string(),
        ));
        let names: Vec<&str> = parsed
            .members
            .iter()
            .take(MAX_RECORDED_MEMBER_NAMES)
            .map(|m| m.name.as_str())
            .collect();
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("cocreate.member_names"),
            names.join(", "),
        );
    }

    let part_count = parsed.part_count();
    let assembly_count = parsed.assembly_count();
    let instance_count = parsed.instance_count();
    let referenced_instance_count = parsed.referenced_instance_count();
    let transform_count = parsed.transform_count();
    let hierarchy_depth = parsed.hierarchy_depth();
    let hierarchy_names = parsed.hierarchy_names(MAX_RECORDED_MEMBER_NAMES);
    if !hierarchy_names.is_empty() {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("cocreate.hierarchy_names"),
            hierarchy_names.join(", "),
        );
    }

    record_counts(
        &AggregateCounts {
            part_count,
            assembly_count,
            instance_count,
            referenced_instance_count,
            transform_count,
            hierarchy_depth,
            binary_payload_bytes: parsed.binary_payload_bytes,
            brep_record_count: parsed.brep_record_count,
            relation_record_count: parsed.relation_record_count,
            feature_record_count: parsed.feature_record_count,
            drawing_record_count: parsed.drawing_record_count,
            preview_record_count: parsed.preview_record_count,
        },
        &mut state.attributes,
    );

    if parsed.invalid_transform_count > 0 {
        state
            .losses
            .push(CoCreateLossCode::TransformUnreadable.note(format!(
                "{} structured transform record(s) contained malformed or non-finite values",
                parsed.invalid_transform_count
            )));
    }
    if parsed.scan_capped {
        state.losses.push(CoCreateLossCode::ScanCapped.note(
            "CoCreate stream header, directory, or hierarchy scan reached per-decode bounds",
        ));
    }
    if parsed.has_opaque_geometry() {
        state.losses.push(CoCreateLossCode::BrepDecodePending.note(
            "opaque SolidDesigner B-rep geometry and binary model records are not decoded into neutral geometry",
        ));
    }
    if parsed.has_assembly_relations() {
        state
            .losses
            .push(CoCreateLossCode::AssemblyRelationsDecodePending.note(
                "CoCreate assembly structure, placements, and positioning relations are not lowered into neutral assemblies",
            ));
    }
    if parsed.has_direct_modeling_features() {
        state
            .losses
            .push(CoCreateLossCode::FeatureDirectModelingDecodePending.note(
                "SolidDesigner direct-modeling, workplane, and feature records are not decoded into neutral design intent",
            ));
    }
    if parsed.has_drawings() {
        state
            .losses
            .push(CoCreateLossCode::DrawingDecodePending.note(
                "CoCreate 2D annotation / MI drawing records are not decoded into neutral drawings",
            ));
    }
    if parsed.has_previews() {
        state
            .losses
            .push(CoCreateLossCode::PreviewDecodePending.note(
                "CoCreate preview / thumbnail records are not extracted into neutral assets",
            ));
    }
}

#[derive(Debug, Default)]
struct AggregateCounts {
    part_count: u64,
    assembly_count: u64,
    instance_count: u64,
    referenced_instance_count: u64,
    transform_count: u64,
    hierarchy_depth: u64,
    binary_payload_bytes: u64,
    brep_record_count: u64,
    relation_record_count: u64,
    feature_record_count: u64,
    drawing_record_count: u64,
    preview_record_count: u64,
}

fn decode_archive(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    dialect: CoCreateDialect,
    snapshot: &ArchiveSnapshot<'_>,
    state: &mut DecodeState,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<(), CodecError> {
    let mut total_members: u64 = 0;
    let mut sdpc_members: u64 = 0;
    let mut sdac_members: u64 = 0;
    let mut pkg_members: u64 = 0;
    let mut drawing_members: u64 = 0;
    let mut preview_members: u64 = 0;
    let mut member_names: Vec<String> = Vec::new();
    let mut candidate_indices: Vec<usize> = Vec::new();

    for (idx, entry) in snapshot.entries().iter().enumerate() {
        if entry.is_folder() {
            continue;
        }
        total_members = total_members.checked_add(1).unwrap_or(total_members);
        if member_names.len() < MAX_RECORDED_MEMBER_NAMES {
            member_names.push(entry.name.clone());
        }
        if container::is_sdpc_name(&entry.name) {
            sdpc_members = sdpc_members.checked_add(1).unwrap_or(sdpc_members);
        } else if container::is_sdac_name(&entry.name) {
            sdac_members = sdac_members.checked_add(1).unwrap_or(sdac_members);
        } else if container::is_pkg_name(&entry.name) || container::is_bdl_name(&entry.name) {
            pkg_members = pkg_members.checked_add(1).unwrap_or(pkg_members);
        } else if container::is_drawing_name(&entry.name) {
            drawing_members = drawing_members.checked_add(1).unwrap_or(drawing_members);
        } else if container::is_thumbnail_name(&entry.name) {
            preview_members = preview_members.checked_add(1).unwrap_or(preview_members);
        }
        if container::is_probeable_member_name(&entry.name) {
            candidate_indices.push(idx);
        }
    }

    insert_attribute(
        &mut state.attributes,
        cadmpeg_core::nonblank_const!("cocreate.transport"),
        TransportKind::Zip.label().to_owned(),
    );
    insert_attribute(
        &mut state.attributes,
        cadmpeg_core::nonblank_const!("cocreate.container_kind"),
        dialect.label().to_owned(),
    );
    insert_attribute(
        &mut state.attributes,
        cadmpeg_core::nonblank_const!("cocreate.archive_member_count"),
        total_members.to_string(),
    );
    state.declared.push((
        cadmpeg_core::nonblank_const!("transport"),
        TransportKind::Zip.label().to_owned(),
    ));
    state.declared.push((
        cadmpeg_core::nonblank_const!("member_count"),
        total_members.to_string(),
    ));

    if ctx.container_only() {
        return Ok(());
    }

    if !member_names.is_empty() {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("cocreate.member_names"),
            member_names.join(", "),
        );
    }
    if sdpc_members > 0 {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("cocreate.sdpc_member_count"),
            sdpc_members.to_string(),
        );
    }
    if sdac_members > 0 {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("cocreate.sdac_member_count"),
            sdac_members.to_string(),
        );
    }
    if pkg_members > 0 {
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("cocreate.pkg_member_count"),
            pkg_members.to_string(),
        );
    }

    let mut merged_meta = StreamMetadata::default();
    let mut signatures: BTreeSet<&'static str> = BTreeSet::new();
    let mut inner_transports: BTreeSet<&'static str> = BTreeSet::new();
    let mut counts = AggregateCounts {
        drawing_record_count: drawing_members,
        preview_record_count: preview_members,
        ..AggregateCounts::default()
    };
    let mut has_opaque_geometry = sdpc_members > 0 || sdac_members > 0 || pkg_members > 0;
    let mut has_assembly_relations = sdac_members > 0 || dialect == CoCreateDialect::Sdac;
    let mut has_direct_modeling = false;
    let mut invalid_transforms: u64 = 0;
    let mut scan_capped = false;

    for (pos, idx) in candidate_indices.into_iter().enumerate() {
        if pos >= MAX_ZIP_PROBES {
            scan_capped = true;
            break;
        }
        let Some(entry) = snapshot.entries().get(idx) else {
            continue;
        };
        if let Some((inner_transport, parsed)) = container::read_zip_stream_member(
            ctx,
            root,
            snapshot,
            entry,
            &mut state.losses,
            given_up,
        )? {
            signatures.insert(parsed.signature.kind.label());
            inner_transports.insert(inner_transport.label());
            merged_meta.merge_missing_from(&parsed.metadata);

            counts.part_count = counts
                .part_count
                .checked_add(parsed.part_count())
                .unwrap_or(counts.part_count);
            counts.assembly_count = counts
                .assembly_count
                .checked_add(parsed.assembly_count())
                .unwrap_or(counts.assembly_count);
            counts.instance_count = counts
                .instance_count
                .checked_add(parsed.instance_count())
                .unwrap_or(counts.instance_count);
            counts.referenced_instance_count = counts
                .referenced_instance_count
                .checked_add(parsed.referenced_instance_count())
                .unwrap_or(counts.referenced_instance_count);
            counts.transform_count = counts
                .transform_count
                .checked_add(parsed.transform_count())
                .unwrap_or(counts.transform_count);
            let depth = parsed.hierarchy_depth();
            if depth > counts.hierarchy_depth {
                counts.hierarchy_depth = depth;
            }
            counts.binary_payload_bytes = counts
                .binary_payload_bytes
                .checked_add(parsed.binary_payload_bytes)
                .unwrap_or(counts.binary_payload_bytes);
            counts.brep_record_count = counts
                .brep_record_count
                .checked_add(parsed.brep_record_count)
                .unwrap_or(counts.brep_record_count);
            counts.relation_record_count = counts
                .relation_record_count
                .checked_add(parsed.relation_record_count)
                .unwrap_or(counts.relation_record_count);
            counts.feature_record_count = counts
                .feature_record_count
                .checked_add(parsed.feature_record_count)
                .unwrap_or(counts.feature_record_count);
            counts.drawing_record_count = counts
                .drawing_record_count
                .checked_add(parsed.drawing_record_count)
                .unwrap_or(counts.drawing_record_count);
            counts.preview_record_count = counts
                .preview_record_count
                .checked_add(parsed.preview_record_count)
                .unwrap_or(counts.preview_record_count);
            invalid_transforms = invalid_transforms
                .checked_add(parsed.invalid_transform_count)
                .unwrap_or(invalid_transforms);
            if parsed.scan_capped {
                scan_capped = true;
            }
            if parsed.has_opaque_geometry() {
                has_opaque_geometry = true;
            }
            if parsed.has_assembly_relations() {
                has_assembly_relations = true;
            }
            if parsed.has_direct_modeling_features() {
                has_direct_modeling = true;
            }
        }
    }

    if !signatures.is_empty() {
        let joined = signatures.into_iter().collect::<Vec<_>>().join(",");
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("cocreate.header_signature"),
            joined,
        );
    }
    if !inner_transports.is_empty() {
        let joined = inner_transports.into_iter().collect::<Vec<_>>().join(",");
        insert_attribute(
            &mut state.attributes,
            cadmpeg_core::nonblank_const!("cocreate.inner_transports"),
            joined,
        );
    }

    record_metadata(&merged_meta, &mut state.attributes, &mut state.declared);
    record_counts(&counts, &mut state.attributes);

    if invalid_transforms > 0 {
        state.losses.push(CoCreateLossCode::TransformUnreadable.note(format!(
            "{invalid_transforms} structured transform record(s) contained malformed or non-finite values"
        )));
    }
    if scan_capped {
        state.losses.push(
            CoCreateLossCode::ScanCapped
                .note("CoCreate ZIP archive member probing reached per-decode scan bounds"),
        );
    }
    if has_opaque_geometry {
        state.losses.push(CoCreateLossCode::BrepDecodePending.note(
            "opaque SolidDesigner B-rep geometry and binary model members are not decoded into neutral geometry",
        ));
    }
    if has_assembly_relations {
        state
            .losses
            .push(CoCreateLossCode::AssemblyRelationsDecodePending.note(
                "CoCreate assembly structure, placements, and positioning relations are not lowered into neutral assemblies",
            ));
    }
    if has_direct_modeling {
        state
            .losses
            .push(CoCreateLossCode::FeatureDirectModelingDecodePending.note(
                "SolidDesigner direct-modeling, workplane, and feature records are not decoded into neutral design intent",
            ));
    }
    if counts.drawing_record_count > 0 {
        state
            .losses
            .push(CoCreateLossCode::DrawingDecodePending.note(
                "CoCreate 2D annotation / MI drawing members are not decoded into neutral drawings",
            ));
    }
    if counts.preview_record_count > 0 {
        state
            .losses
            .push(CoCreateLossCode::PreviewDecodePending.note(
                "CoCreate preview / thumbnail members are not extracted into neutral assets",
            ));
    }

    Ok(())
}

fn record_metadata(
    meta: &StreamMetadata,
    attributes: &mut BTreeMap<NonBlankString, String>,
    declared: &mut Vec<(NonBlankString, String)>,
) {
    if let Some(product) = &meta.product {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.product"),
            product.clone(),
        );
    }
    if let Some(version) = &meta.version {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.version"),
            version.clone(),
        );
        declared.push((cadmpeg_core::nonblank_const!("version"), version.clone()));
    }
    if let Some(release) = &meta.release {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.release"),
            release.clone(),
        );
        declared.push((cadmpeg_core::nonblank_const!("release"), release.clone()));
    }
    if let Some(units) = &meta.units {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.units"),
            units.clone(),
        );
        declared.push((cadmpeg_core::nonblank_const!("units"), units.clone()));
    }
    if let Some(encoding) = &meta.encoding {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.encoding"),
            encoding.clone(),
        );
    }
    if let Some(author) = &meta.author {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.author"),
            author.clone(),
        );
    }
    if let Some(created) = &meta.created {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.created"),
            created.clone(),
        );
    }
    if let Some(modified) = &meta.modified {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.modified"),
            modified.clone(),
        );
    }
    if let Some(title) = &meta.title {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.title"),
            title.clone(),
        );
    }
    if let Some(model_name) = &meta.model_name {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.model_name"),
            model_name.clone(),
        );
    }
    if let Some(part_number) = &meta.part_number {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.part_number"),
            part_number.clone(),
        );
    }
    if let Some(revision) = &meta.revision {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.revision"),
            revision.clone(),
        );
    }
    if let Some(system_id) = &meta.system_id {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.system_id"),
            system_id.clone(),
        );
    }
}

fn record_counts(counts: &AggregateCounts, attributes: &mut BTreeMap<NonBlankString, String>) {
    if counts.part_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.part_count"),
            counts.part_count.to_string(),
        );
    }
    if counts.assembly_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.assembly_count"),
            counts.assembly_count.to_string(),
        );
    }
    if counts.instance_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.instance_count"),
            counts.instance_count.to_string(),
        );
    }
    if counts.referenced_instance_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.referenced_instance_count"),
            counts.referenced_instance_count.to_string(),
        );
    }
    if counts.transform_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.transform_count"),
            counts.transform_count.to_string(),
        );
    }
    if counts.hierarchy_depth > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.hierarchy_depth"),
            counts.hierarchy_depth.to_string(),
        );
    }
    if counts.binary_payload_bytes > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.binary_payload_bytes"),
            counts.binary_payload_bytes.to_string(),
        );
    }
    if counts.brep_record_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.brep_record_count"),
            counts.brep_record_count.to_string(),
        );
    }
    if counts.relation_record_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.relation_record_count"),
            counts.relation_record_count.to_string(),
        );
    }
    if counts.feature_record_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.feature_record_count"),
            counts.feature_record_count.to_string(),
        );
    }
    if counts.drawing_record_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.drawing_record_count"),
            counts.drawing_record_count.to_string(),
        );
    }
    if counts.preview_record_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("cocreate.preview_record_count"),
            counts.preview_record_count.to_string(),
        );
    }
}
