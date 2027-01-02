// SPDX-License-Identifier: Apache-2.0
//! Standalone CATIA V5 Graphical Representation (`.cgr`) decode.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerEntry, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart};
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, ContainerKind, ContainerSummary, SourceFidelity};

use crate::container::{self, ParsedCgr, MAX_CONTAINER_WORK};
use crate::dialect::CgrDialect;
use crate::loss::CgrLossCode;
use crate::scene_graph::{self, SceneGraphInfo, SceneGraphKind};

fn open_with_scene_graph(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<(ParsedCgr, Option<SceneGraphInfo>, CgrDialect), CodecError> {
    let work = WorkBudget::new(MAX_CONTAINER_WORK.max(root.window().len()));
    let mut parsed = container::open(ctx, root, &work)?;
    let (scene_graph, dialect) = if !parsed.is_standalone_cgr {
        (None, CgrDialect::Unknown)
    } else if let Some(dir) = &parsed.directory {
        match ctx.run_part(|| container::scene_graph_bytes(ctx, root.window(), dir))? {
            Ok(Some(sg_bytes)) => {
                let info = scene_graph::inspect(&sg_bytes, &work, &mut parsed.losses);
                let dialect = info.dialect();
                (Some(info), dialect)
            }
            Ok(None) => {
                parsed.losses.push(CgrLossCode::DirectoryUnreadable.note(
                    "outer directory lists SceneGraph descriptors with no uniquely largest logical length",
                ));
                (None, CgrDialect::Unknown)
            }
            Err(err) => {
                if let Some(sg_desc) = dir.descriptors.iter().find(|d| d.name == "SceneGraph") {
                    let part = container::descriptor_part(root.window(), sg_desc, dir.base);
                    parsed
                        .given_up
                        .push(ctx.give_up_part(part, Cause::Unreadable, err)?);
                }
                parsed.losses.push(CgrLossCode::DirectoryUnreadable.note(
                    "outer SceneGraph logical stream could not be reconstructed within bounds",
                ));
                (None, CgrDialect::Unknown)
            }
        }
    } else {
        (None, CgrDialect::Unknown)
    };
    Ok((parsed, scene_graph, dialect))
}

/// Builds a [`ContainerSummary`] for `CgrCodec::inspect`.
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let (parsed, scene_graph, dialect) = open_with_scene_graph(ctx, root)?;
    let mut entries = Vec::new();
    let mut notes = Vec::new();

    notes.push(format!(
        "outer V5_CFV2 container: directory offset {} + length {} (file size {}); dialect: {}",
        parsed.dir_offset,
        parsed.dir_length,
        root.window().len(),
        dialect.as_str(),
    ));

    if let Some(dir) = &parsed.directory {
        notes.push(format!(
            "outer CATIA_V5 CB0001 directory with {} stream(s)",
            dir.descriptors.len()
        ));
        for desc in &dir.descriptors {
            let role = container::stream_role(&desc.name);
            let label = if desc.name.is_empty() {
                format!("unnamed@{}", desc.extents.first().map_or(0, |e| e.phys_off))
            } else {
                desc.name.clone()
            };
            let first_offset = desc
                .extents
                .first()
                .and_then(|e| u64::from(e.phys_off).checked_add(u64_from_index(dir.base)));
            let mut attributes = BTreeMap::new();
            if let Some(offset) = first_offset {
                attributes.insert("first_offset".to_owned(), offset.to_string());
            }
            attributes.insert("extent_count".to_owned(), desc.extents.len().to_string());
            let words = desc
                .extents
                .iter()
                .map(|e| format!("{:08x}", e.trailing_word))
                .collect::<Vec<_>>()
                .join(",");
            attributes.insert("extent_words".to_owned(), words);
            entries.push(ContainerEntry {
                name: label,
                role,
                storage: EntryStorage::verbatim(VerbatimLabel::None, u64::from(desc.logical_len)),
                attributes,
            });
        }
    }

    if let Some(sg) = &scene_graph {
        notes.push(sg.summary_note());
    }
    if let Some(preview) = &parsed.preview {
        notes.push(format!(
            "CATPreview JPEG: {}x{}, {} component(s), {} byte(s)",
            preview.width, preview.height, preview.components, preview.byte_len
        ));
    }
    if !parsed.finjpl_segments.is_empty() {
        notes.push(format!(
            "outer body contains {} FINJPL segment(s)",
            parsed.finjpl_segments.len()
        ));
    }

    Ok(ContainerSummary::new(
        DialectLayers::of(dialect.dialect_match()),
        ContainerKind::V5Cfv2,
        entries,
        parsed.losses,
        notes,
    ))
}

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let (mut parsed, scene_graph, dialect) = open_with_scene_graph(ctx, root)?;
    let given_up = std::mem::take(&mut parsed.given_up);
    let mut losses = parsed.losses;
    if dialect == CgrDialect::Unknown {
        losses.push(
            CgrLossCode::SourceDialectUnverified
                .note("outer directory or SceneGraph layout is not a verified CGR dialect"),
        );
    }
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();

    attributes.insert(
        cadmpeg_core::nonblank_const!("cgr.directory_offset"),
        parsed.dir_offset.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("cgr.directory_length"),
        parsed.dir_length.to_string(),
    );
    if let Some(flags) = parsed.hdr_flags {
        let hex = container::hex_lower(&flags);
        attributes.insert(cadmpeg_core::nonblank_const!("cgr.header_flags"), hex);
    }

    if let Some(dir) = &parsed.directory {
        attributes.insert(
            cadmpeg_core::nonblank_const!("cgr.stream_count"),
            dir.descriptors.len().to_string(),
        );
        let names = dir
            .descriptors
            .iter()
            .filter(|d| !d.name.is_empty())
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>();
        if !names.is_empty() {
            attributes.insert(
                cadmpeg_core::nonblank_const!("cgr.streams"),
                names.join(","),
            );
        }
    }

    if !ctx.container_only() {
        if !parsed.finjpl_segments.is_empty() {
            attributes.insert(
                cadmpeg_core::nonblank_const!("cgr.finjpl_segment_count"),
                parsed.finjpl_segments.len().to_string(),
            );
        }
        if let Some(doc_name) = &parsed.storage_props.document_name {
            attributes.insert(
                cadmpeg_core::nonblank_const!("cgr.document_name"),
                doc_name.clone(),
            );
        }
        if !parsed.storage_props.external_references.is_empty() {
            attributes.insert(
                cadmpeg_core::nonblank_const!("cgr.external_reference_count"),
                parsed.storage_props.external_references.len().to_string(),
            );
        }
        if let Some(preview) = &parsed.preview {
            attributes.insert(
                cadmpeg_core::nonblank_const!("cgr.preview.width"),
                preview.width.to_string(),
            );
            attributes.insert(
                cadmpeg_core::nonblank_const!("cgr.preview.height"),
                preview.height.to_string(),
            );
            attributes.insert(
                cadmpeg_core::nonblank_const!("cgr.preview.components"),
                preview.components.to_string(),
            );
            attributes.insert(
                cadmpeg_core::nonblank_const!("cgr.preview.bytes"),
                preview.byte_len.to_string(),
            );
        }
        if let Some(summary) = &parsed.summary_info {
            if let Some(ver) = &summary.last_save_version {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("cgr.last_save_version"),
                    ver.summary(),
                );
            }
            if let Some(ver) = &summary.first_streamed {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("cgr.first_streamed_version"),
                    ver.summary(),
                );
                if let Some(date) = ver.build_date() {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("cgr.first_streamed_build_date"),
                        date.to_owned(),
                    );
                }
            }
            if let Some(min_ver) = &summary.minimal_version_to_read {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("cgr.minimal_version_to_read"),
                    min_ver.clone(),
                );
            }
            if let Some(level) = &summary.build_level {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("cgr.build_level"),
                    level.clone(),
                );
            }
            if let Some(author) = &summary.author {
                attributes.insert(cadmpeg_core::nonblank_const!("cgr.author"), author.clone());
            }
            if let Some(ts) = summary.saved_unix_seconds {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("cgr.saved_unix_seconds"),
                    ts.to_string(),
                );
            }
            if !summary.user_properties.is_empty() {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("cgr.user_property_count"),
                    summary.user_properties.len().to_string(),
                );
            }
        }
        if let Some(sg) = &scene_graph {
            attributes.insert(
                cadmpeg_core::nonblank_const!("cgr.scene_graph.bytes"),
                sg.byte_len.to_string(),
            );
            match &sg.kind {
                SceneGraphKind::NestedV5(store) => {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("cgr.scene_graph.nested_stream_count"),
                        store.stream_names.len().to_string(),
                    );
                    if !store.stream_names.is_empty() {
                        attributes.insert(
                            cadmpeg_core::nonblank_const!("cgr.scene_graph.nested_streams"),
                            store.stream_names.join(","),
                        );
                    }
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("cgr.scene_graph.nested_logical_bytes"),
                        store.total_logical_bytes.to_string(),
                    );
                }
                SceneGraphKind::BagRep(stats) => {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("cgr.scene_graph.bagrep_nodes"),
                        stats.bagrep_nodes.to_string(),
                    );
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("cgr.scene_graph.visible_nodes"),
                        stats.visible_nodes.to_string(),
                    );
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("cgr.scene_graph.hidden_nodes"),
                        stats.hidden_nodes.to_string(),
                    );
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("cgr.scene_graph.rep3d_spans"),
                        stats.rep3d_spans.to_string(),
                    );
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("cgr.scene_graph.auxiliary_spans"),
                        stats.auxiliary_spans.to_string(),
                    );
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("cgr.scene_graph.complete"),
                        stats.complete.to_string(),
                    );
                }
                SceneGraphKind::Opaque {
                    header_hex,
                    zlib_header,
                } => {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("cgr.scene_graph.header_hex"),
                        header_hex.clone(),
                    );
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("cgr.scene_graph.zlib_header"),
                        zlib_header.to_string(),
                    );
                }
            }
            losses.push(CgrLossCode::SceneGraphPending.note(
                "SceneGraph logical stream was inventoried; full scene-graph hierarchy decode is pending",
            ));
            losses.push(
                CgrLossCode::MeshPending
                    .note("CGR visualization tessellation mesh decoding is pending"),
            );
            losses.push(
                CgrLossCode::MaterialPending
                    .note("CGR graphic attributes, colors, and material decoding is pending"),
            );
        }
    }

    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(
        DialectLayers::of(dialect.dialect_match()),
        attributes,
    ));
    let mut source_fidelity = SourceFidelity::for_root(root);
    GivenUpPart::commit_all(given_up, ctx, &mut ir, &mut source_fidelity, &mut losses)?;
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}
