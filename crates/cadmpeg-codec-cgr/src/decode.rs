// SPDX-License-Identifier: Apache-2.0
//! Standalone CATIA V5 Graphical Representation (`.cgr`) decode.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_cgr::lower::{self, Gap, Target};
use cadmpeg_cgr::scene;
use cadmpeg_core::container::{ContainerEntry, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::Appearance;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::ids::{AppearanceId, ProductDefinitionId};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, ContainerKind, ContainerSummary, ExternalDocument, SourceFidelity};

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
            Err(_) => {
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
    let (parsed, scene_graph, dialect) = open_with_scene_graph(ctx, root)?;
    let mut losses = parsed.losses;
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
        let hex = cadmpeg_core::text::lower_hex(&flags);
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
        }
    }

    let mut ir = CadIr::empty();
    let mut geometry = false;
    if parsed.is_standalone_cgr && !ctx.container_only() {
        geometry = visualization(ctx, root, parsed.directory.as_ref(), &mut ir, &mut losses)?;
    }
    ir.source = Some(SourceMeta::classified(
        DialectLayers::of(dialect.dialect_match()),
        attributes,
    ));
    let source_fidelity = SourceFidelity::for_root(root);
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), geometry));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

/// Adds the representation of the container to `ir` and reports what it does
/// not carry. Returns whether any mesh was added.
fn visualization(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    directory: Option<&cadmpeg_cgr::directory::StreamDirectory>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<bool, CodecError> {
    let data = root.window();
    let allowance = data
        .len()
        .checked_mul(16)
        .ok_or_else(|| CodecError::malformed("container size overflows the work allowance"))?;
    let work = WorkBudget::new(allowance.max(MAX_CONTAINER_WORK));
    let scene = match directory {
        Some(directory) => scene::read_in_directory(ctx, data, directory, &work)?,
        None => scene::read(ctx, data, &work)?,
    };
    let mut lowered = lower::Lowered::default();
    if !scene.meshes.is_empty() {
        let definition = ProductDefinitionId::mint("cgr:model:definition#root")
            .map_err(|error| CodecError::malformed(format!("invalid definition id: {error}")))?;
        let mut colors: BTreeMap<[u8; 4], AppearanceId> = BTreeMap::new();
        let target = Target {
            namespace: "cgr:model",
            key: "rep",
            definition: &definition,
        };
        lowered = lower::lower(ctx, ir, &scene, &target, &mut |ir, rgba| {
            appearance(ctx, ir, &mut colors, rgba)
        })?;
        if lowered.surfaces > 0 || lowered.wires > 0 {
            ctx.charge_entities(1, "CGR product definition")?;
            ir.model.product_definitions.push(ProductDefinition::root(
                definition,
                ExternalDocument::default(),
            ));
        }
    }
    for (gap, message) in lower::gaps(&scene.summary, &lowered) {
        losses.push(
            match gap {
                Gap::Mesh => CgrLossCode::MeshPending,
                Gap::Scene => CgrLossCode::SceneGraphPending,
                Gap::Color => CgrLossCode::MaterialPending,
                Gap::Normals => CgrLossCode::NormalsPending,
                Gap::Edges => CgrLossCode::EdgesPending,
                Gap::PointValues => CgrLossCode::PointValuesPending,
                Gap::ExactGeometry => CgrLossCode::ExactGeometryPending,
            }
            .note(message),
        );
    }
    if scene.summary.trees == 0 {
        losses.push(
            CgrLossCode::SceneGraphPending
                .note("the container holds no scene tree that this reader knows"),
        );
    }
    Ok(lowered.surfaces > 0 || lowered.wires > 0)
}

fn appearance(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    colors: &mut BTreeMap<[u8; 4], AppearanceId>,
    rgba: [u8; 4],
) -> Result<Option<AppearanceId>, CodecError> {
    if let Some(id) = colors.get(&rgba) {
        return Ok(Some(id.clone()));
    }
    let [r, g, b, a] = rgba.map(|channel| f64::from(channel) / 255.0);
    let Some((color, _)) = Color::with_alpha_or_opaque(r, g, b, a) else {
        return Ok(None);
    };
    let [r, g, b, a] = rgba;
    let id = AppearanceId::mint(format!(
        "cgr:model:appearance#rgba-{r:02x}{g:02x}{b:02x}{a:02x}"
    ))
    .map_err(|error| CodecError::malformed(format!("invalid appearance id: {error}")))?;
    ctx.charge_entities(1, "CGR appearance")?;
    ir.model
        .appearances
        .push(Appearance::of_color(id.clone(), "CATIA_V5", color));
    colors.insert(rgba, id.clone());
    Ok(Some(id))
}
