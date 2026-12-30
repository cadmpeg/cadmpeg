// SPDX-License-Identifier: Apache-2.0
//! U3D and 3D PDF container detection, opening, and `cadmpeg inspect` summary.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{
    CompressionMethod, ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel,
};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect::{self, U3dDialect};
use crate::loss::U3dLossCode;
use crate::pdf::{
    self, OtherPdfStream, Pdf3dAnnotation, Pdf3dView, PdfCalloutAnnotation, PdfHeader, U3dEmbedding,
};
use crate::u3d::{self, ParsedU3dStream, U3dBlockKind, U3dFileHeader, MAX_U3D_BLOCK_WORK};

/// One opened U3D stream with its parsed header and block inventory.
pub(crate) struct OpenedU3dStream<'a> {
    pub(crate) object_id: Option<(u32, u32)>,
    pub(crate) embedding: Option<U3dEmbedding>,
    pub(crate) pdf_compressed: bool,
    pub(crate) pdf_stored_len: usize,
    pub(crate) view: View<'a>,
    pub(crate) header: U3dFileHeader,
    pub(crate) parsed: ParsedU3dStream,
}

/// An opened standalone U3D stream or 3D PDF container.
pub(crate) struct OpenedDocument<'a> {
    pub(crate) dialect: U3dDialect,
    pub(crate) pdf_header: Option<PdfHeader>,
    pub(crate) streams: Vec<OpenedU3dStream<'a>>,
    pub(crate) unsupported_streams: Vec<OtherPdfStream>,
    pub(crate) annotations: Vec<Pdf3dAnnotation>,
    pub(crate) views: Vec<Pdf3dView>,
    pub(crate) callouts: Vec<PdfCalloutAnnotation>,
    pub(crate) failed_stream_count: usize,
    pub(crate) unresolved_link_count: usize,
    pub(crate) losses: Vec<LossNote>,
}

/// Prefix detection for standalone U3D streams and 3D PDFs carrying U3D.
pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    if u3d::looks_like_u3d_header(prefix.window()) {
        return Ok(Confidence::High);
    }
    pdf::detect_pdf(ctx, prefix)
}

/// Whole-input detection for standalone U3D streams and 3D PDFs carrying U3D.
pub(crate) fn detect_whole(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<Confidence, CodecError> {
    detect(ctx, root)
}

/// Opens a standalone U3D stream or a 3D PDF container carrying embedded U3D
/// stream(s).
pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<OpenedDocument<'a>, CodecError> {
    if root.window().starts_with(u3d::U3D_MAGIC) {
        let mut losses = Vec::new();
        let header = u3d::parse_file_header(root, &mut losses).map_err(|error| match error {
            CodecError::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
            CodecError::Io(io) => CodecError::Io(io),
            other => CodecError::WrongFormat(format!("invalid U3D stream header: {other}")),
        })?;
        let budget = WorkBudget::new(MAX_U3D_BLOCK_WORK);
        let parsed = u3d::parse_stream(root, &header, &budget, &mut losses);
        return Ok(OpenedDocument {
            dialect: U3dDialect::Stream,
            pdf_header: None,
            streams: vec![OpenedU3dStream {
                object_id: None,
                embedding: None,
                pdf_compressed: false,
                pdf_stored_len: root.window().len(),
                view: root,
                header,
                parsed,
            }],
            unsupported_streams: Vec::new(),
            annotations: Vec::new(),
            views: Vec::new(),
            callouts: Vec::new(),
            failed_stream_count: 0,
            unresolved_link_count: 0,
            losses,
        });
    }

    if pdf::parse_pdf_header(root.window()).is_some() {
        let mut losses = Vec::new();
        let pdf_doc = pdf::extract_u3d_streams(ctx, root, &mut losses)?;
        if pdf_doc.u3d_streams.is_empty() && pdf_doc.declared_u3d_annotations == 0 {
            return Err(CodecError::WrongFormat(
                "PDF document contains no embedded U3D stream".into(),
            ));
        }
        let mut failed_stream_count = pdf_doc.failed_stream_ids.len();
        let mut streams = Vec::with_capacity(pdf_doc.u3d_streams.len());
        for extracted in pdf_doc.u3d_streams {
            match u3d::parse_file_header(extracted.payload, &mut losses) {
                Ok(header) => {
                    let budget = WorkBudget::new(MAX_U3D_BLOCK_WORK);
                    let parsed =
                        u3d::parse_stream(extracted.payload, &header, &budget, &mut losses);
                    streams.push(OpenedU3dStream {
                        object_id: extracted.object_id,
                        embedding: Some(extracted.embedding),
                        pdf_compressed: extracted.compressed,
                        pdf_stored_len: extracted.stored_len,
                        view: extracted.payload,
                        header,
                        parsed,
                    });
                }
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => {
                    failed_stream_count = failed_stream_count
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("u3d failed stream count overflow"))?;
                    let owner = match extracted.object_id {
                        Some((obj, gen_num)) => {
                            format!("obj {obj} {gen_num} (offset {})", extracted.stream_offset)
                        }
                        None => format!("offset {}", extracted.stream_offset),
                    };
                    losses.push(U3dLossCode::PdfStreamUnreadable.note(format!(
                        "embedded U3D stream in {owner} has unreadable header: {error}"
                    )));
                }
            }
        }
        return Ok(OpenedDocument {
            dialect: U3dDialect::Pdf3d,
            pdf_header: Some(pdf_doc.header),
            streams,
            unsupported_streams: pdf_doc.unsupported_streams,
            annotations: pdf_doc.annotations,
            views: pdf_doc.views,
            callouts: pdf_doc.callouts,
            failed_stream_count,
            unresolved_link_count: pdf_doc.unresolved_link_count,
            losses,
        });
    }

    Err(CodecError::WrongFormat(
        "input is neither an ECMA-363 U3D stream nor a 3D PDF with embedded U3D".into(),
    ))
}

/// Builds a classified [`ContainerSummary`] for `cadmpeg inspect`.
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let opened = open(ctx, root)?;
    let mut declared = Vec::new();
    let mut entries = Vec::new();
    let mut notes = Vec::new();

    if let Some(pdf_header) = &opened.pdf_header {
        declared.push((
            cadmpeg_core::nonblank_const!("pdf_version"),
            pdf_header.version.clone(),
        ));
        declared.push((
            cadmpeg_core::nonblank_const!("u3d_stream_count"),
            opened.streams.len().to_string(),
        ));
        if let Some(first) = opened.streams.first() {
            if let Some(embedding) = first.embedding {
                declared.push((
                    cadmpeg_core::nonblank_const!("u3d_embedding"),
                    embedding.as_str().to_owned(),
                ));
            }
        }
        notes.push(format!(
            "3D PDF {} container with {} readable U3D stream(s)",
            pdf_header.version,
            opened.streams.len()
        ));
    }

    if let Some(primary) = opened.streams.first() {
        declared.push((
            cadmpeg_core::nonblank_const!("version"),
            format!(
                "{}.{}",
                primary.header.major_version, primary.header.minor_version
            ),
        ));
        declared.push((
            cadmpeg_core::nonblank_const!("profile"),
            primary.header.profile_flags_label(),
        ));
        declared.push((
            cadmpeg_core::nonblank_const!("blocks"),
            primary.parsed.total_block_count.to_string(),
        ));
    }

    for (stream_idx, stream) in opened.streams.iter().enumerate() {
        let prefix = if opened.dialect == U3dDialect::Pdf3d {
            let stream_name = match stream.object_id {
                Some((obj, gen_num)) => format!("u3d-stream[{stream_idx}] (obj {obj} {gen_num})"),
                None => format!("u3d-stream[{stream_idx}]"),
            };
            let mut attrs = BTreeMap::new();
            if let Some(embedding) = stream.embedding {
                attrs.insert("embedding".to_owned(), embedding.as_str().to_owned());
            }
            attrs.insert(
                "version".to_owned(),
                format!(
                    "{}.{}",
                    stream.header.major_version, stream.header.minor_version
                ),
            );
            attrs.insert("profile".to_owned(), stream.header.profile_flags_label());
            let storage = if stream.pdf_compressed {
                EntryStorage::Compressed {
                    method: CompressionMethod::Zlib,
                    stored: Some(u64_from_index(stream.pdf_stored_len)),
                    expanded: Some(u64_from_index(stream.view.window().len())),
                }
            } else {
                EntryStorage::verbatim(
                    VerbatimLabel::None,
                    u64_from_index(stream.view.window().len()),
                )
            };
            entries.push(ContainerEntry {
                name: stream_name,
                role: ContainerRole::ModelData,
                storage,
                attributes: attrs,
            });
            format!("u3d-stream[{stream_idx}]/")
        } else {
            String::new()
        };

        let mut hdr_attrs = BTreeMap::new();
        hdr_attrs.insert(
            "version".to_owned(),
            format!(
                "{}.{}",
                stream.header.major_version, stream.header.minor_version
            ),
        );
        hdr_attrs.insert("profile".to_owned(), stream.header.profile_flags_label());
        hdr_attrs.insert(
            "character_encoding".to_owned(),
            stream.header.character_encoding.to_string(),
        );
        hdr_attrs.insert(
            "declaration_size".to_owned(),
            stream.header.declaration_size.to_string(),
        );
        hdr_attrs.insert("file_size".to_owned(), stream.header.file_size.to_string());
        if let Some(units) = stream.header.units_scaling_factor {
            hdr_attrs.insert("units_scaling_factor".to_owned(), format!("{units}"));
        }
        entries.push(ContainerEntry {
            name: format!("{prefix}file-header"),
            role: ContainerRole::Metadata,
            storage: EntryStorage::verbatim(
                VerbatimLabel::None,
                u64_from_index(stream.header.first_body_offset),
            ),
            attributes: hdr_attrs,
        });

        for (block_idx, block) in stream.parsed.blocks.iter().enumerate() {
            let role = block_role(block.kind);
            let mut attrs = BTreeMap::new();
            attrs.insert("block_type".to_owned(), format!("0x{:08x}", block.raw_type));
            if let Some(chain) = &block.in_modifier_chain {
                attrs.insert("modifier_chain".to_owned(), chain.clone());
            }
            if let Some(obj_name) = &block.object_name {
                if !obj_name.is_empty() {
                    attrs.insert("name".to_owned(), obj_name.clone());
                }
            }
            if block.meta_size > 0 {
                attrs.insert("meta_size".to_owned(), block.meta_size.to_string());
            }
            entries.push(ContainerEntry {
                name: format!("{prefix}block[{block_idx}]/{}", block.kind.label()),
                role,
                storage: EntryStorage::verbatim(VerbatimLabel::None, u64::from(block.data_size)),
                attributes: attrs,
            });
        }

        notes.push(format!(
            "U3D stream[{stream_idx}]: version={}.{}, profile={}, blocks={}, nodes={}, meshes={}, declared_size={} bytes",
            stream.header.major_version,
            stream.header.minor_version,
            stream.header.profile_flags_label(),
            stream.parsed.total_block_count,
            stream.parsed.nodes.len(),
            stream.parsed.mesh_declarations.len(),
            stream.header.file_size
        ));
    }

    for (idx, other) in opened.unsupported_streams.iter().enumerate() {
        let name = match other.object_id {
            Some((obj, gen_num)) => format!("pdf-unsupported-stream[{idx}] (obj {obj} {gen_num})"),
            None => format!("pdf-unsupported-stream[{idx}]"),
        };
        let mut attrs = BTreeMap::new();
        attrs.insert("subtype".to_owned(), other.subtype.clone());
        attrs.insert("filter".to_owned(), other.filter.clone());
        entries.push(ContainerEntry {
            name,
            role: ContainerRole::Auxiliary,
            storage: EntryStorage::verbatim(VerbatimLabel::None, u64_from_index(other.stored_len)),
            attributes: attrs,
        });
    }

    for (idx, annot) in opened.annotations.iter().enumerate() {
        let mut attrs = BTreeMap::new();
        if let Some(label) = &annot.name {
            attrs.insert("name".to_owned(), label.clone());
        }
        if let Some((obj, gen_num)) = annot.stream_ref {
            attrs.insert("stream_ref".to_owned(), format!("{obj} {gen_num} R"));
        }
        attrs.insert(
            "stream_status".to_owned(),
            annot.stream_status.label().to_owned(),
        );
        if let Some((obj, gen_num)) = annot.default_view_ref {
            attrs.insert("default_view_ref".to_owned(), format!("{obj} {gen_num} R"));
            attrs.insert(
                "default_view_resolved".to_owned(),
                annot.default_view_resolved.to_string(),
            );
        }
        attrs.insert(
            "view_array_count".to_owned(),
            annot.view_array_refs.len().to_string(),
        );
        if !annot.unresolved_view_refs.is_empty() {
            attrs.insert(
                "unresolved_view_count".to_owned(),
                annot.unresolved_view_refs.len().to_string(),
            );
        }
        if let Some(act) = &annot.activation {
            if let Some(trigger) = &act.trigger {
                attrs.insert("activation".to_owned(), trigger.clone());
            }
            if let Some(deactivate) = &act.deactivate {
                attrs.insert("deactivation".to_owned(), deactivate.clone());
            }
            if let Some(tb) = act.toolbar {
                attrs.insert("toolbar".to_owned(), tb.to_string());
            }
            if let Some(np) = act.navigation_panel {
                attrs.insert("navigation_panel".to_owned(), np.to_string());
            }
        }
        entries.push(ContainerEntry {
            name: format!(
                "pdf-3d-annotation[{idx}] (obj {} {})",
                annot.object_id.0, annot.object_id.1
            ),
            role: ContainerRole::Metadata,
            storage: EntryStorage::verbatim(VerbatimLabel::None, 0),
            attributes: attrs,
        });
    }

    for (idx, view) in opened.views.iter().enumerate() {
        let mut attrs = BTreeMap::new();
        if let Some(label) = view.display_name() {
            attrs.insert("name".to_owned(), label.to_owned());
        }
        if let Some(path) = &view.u3d_path {
            attrs.insert("u3d_path".to_owned(), path.clone());
        }
        attrs.insert("default".to_owned(), view.is_default.to_string());
        attrs.insert("node_count".to_owned(), view.nodes.len().to_string());
        if view.nodes.iter().any(|n| n.object_id.is_some()) {
            let ids = view
                .nodes
                .iter()
                .filter_map(|n| n.object_id.map(|(o, g)| format!("{o} {g}")))
                .collect::<Vec<_>>()
                .join(",");
            attrs.insert("node_objects".to_owned(), ids);
        }
        if view.nodes.iter().any(|n| n.opacity.is_some()) {
            attrs.insert("has_node_opacity".to_owned(), "true".to_owned());
        }
        if view.nodes.iter().any(|n| n.matrix.is_some()) {
            attrs.insert("has_node_matrix".to_owned(), "true".to_owned());
        }
        attrs.insert(
            "cross_section_count".to_owned(),
            view.cross_sections.len().to_string(),
        );
        if view.cross_sections.iter().any(|s| s.object_id.is_some()) {
            let ids = view
                .cross_sections
                .iter()
                .filter_map(|s| s.object_id.map(|(o, g)| format!("{o} {g}")))
                .collect::<Vec<_>>()
                .join(",");
            attrs.insert("cross_section_objects".to_owned(), ids);
        }
        if view
            .cross_sections
            .iter()
            .any(|s| s.plane_opacity.is_some())
        {
            attrs.insert("has_section_opacity".to_owned(), "true".to_owned());
        }
        if view
            .cross_sections
            .iter()
            .any(|s| s.intersection_visible.is_some())
        {
            attrs.insert("has_intersection_visible".to_owned(), "true".to_owned());
        }
        if !view.unresolved_node_refs.is_empty() {
            attrs.insert(
                "unresolved_node_count".to_owned(),
                view.unresolved_node_refs.len().to_string(),
            );
        }
        if !view.unresolved_section_refs.is_empty() {
            attrs.insert(
                "unresolved_section_count".to_owned(),
                view.unresolved_section_refs.len().to_string(),
            );
        }
        entries.push(ContainerEntry {
            name: format!(
                "pdf-3d-view[{idx}] (obj {} {})",
                view.object_id.0, view.object_id.1
            ),
            role: ContainerRole::Metadata,
            storage: EntryStorage::verbatim(VerbatimLabel::None, 0),
            attributes: attrs,
        });
    }

    for (idx, callout) in opened.callouts.iter().enumerate() {
        let mut attrs = BTreeMap::new();
        attrs.insert("subtype".to_owned(), callout.subtype.clone());
        attrs.insert("kind".to_owned(), "graphic-only".to_owned());
        if let Some(label) = &callout.name {
            attrs.insert("name".to_owned(), label.clone());
        }
        if let Some((obj, gen_num)) = callout.view_ref {
            attrs.insert("view_ref".to_owned(), format!("{obj} {gen_num} R"));
            attrs.insert(
                "view_resolved".to_owned(),
                callout.view_resolved.to_string(),
            );
        }
        if let Some((obj, gen_num)) = callout.node_ref {
            attrs.insert("node_ref".to_owned(), format!("{obj} {gen_num} R"));
            attrs.insert(
                "node_resolved".to_owned(),
                callout.node_resolved.to_string(),
            );
        }
        if let Some(node_name) = &callout.node_name {
            attrs.insert("node_name".to_owned(), node_name.clone());
        }
        entries.push(ContainerEntry {
            name: format!(
                "pdf-callout[{idx}] (obj {} {})",
                callout.object_id.0, callout.object_id.1
            ),
            role: ContainerRole::Metadata,
            storage: EntryStorage::verbatim(VerbatimLabel::None, 0),
            attributes: attrs,
        });
    }

    let container_kind = match opened.dialect {
        U3dDialect::Stream => ContainerKind::Stream,
        U3dDialect::Pdf3d => ContainerKind::Binary,
    };

    Ok(ContainerSummary::new(
        dialect::layers(opened.dialect, declared),
        container_kind,
        entries,
        opened.losses,
        notes,
    ))
}

const fn block_role(kind: U3dBlockKind) -> ContainerRole {
    match kind {
        U3dBlockKind::FileHeader
        | U3dBlockKind::FileReference
        | U3dBlockKind::PriorityUpdate
        | U3dBlockKind::NewObjectType => ContainerRole::Metadata,
        U3dBlockKind::ModifierChain
        | U3dBlockKind::GroupNode
        | U3dBlockKind::ModelNode
        | U3dBlockKind::LightNode
        | U3dBlockKind::ViewNode
        | U3dBlockKind::ClodMeshDeclaration
        | U3dBlockKind::PointSetDeclaration
        | U3dBlockKind::LineSetDeclaration
        | U3dBlockKind::ClodBaseMeshContinuation
        | U3dBlockKind::ClodProgressiveMeshContinuation
        | U3dBlockKind::PointSetContinuation
        | U3dBlockKind::LineSetContinuation => ContainerRole::ModelData,
        U3dBlockKind::LightResource
        | U3dBlockKind::ViewResource
        | U3dBlockKind::LitTextureShader
        | U3dBlockKind::MaterialResource
        | U3dBlockKind::TextureDeclaration
        | U3dBlockKind::MotionResource
        | U3dBlockKind::TextureContinuation => ContainerRole::Auxiliary,
        U3dBlockKind::Glyph2dModifier
        | U3dBlockKind::SubdivisionModifier
        | U3dBlockKind::AnimationModifier
        | U3dBlockKind::BoneWeightModifier
        | U3dBlockKind::ShadingModifier
        | U3dBlockKind::ClodModifier
        | U3dBlockKind::Extension(_)
        | U3dBlockKind::Unknown(_) => ContainerRole::Section,
    }
}

/// Inserts a non-empty string into a [`SourceMeta`] attribute map.
pub(crate) fn insert_attribute(
    attributes: &mut BTreeMap<NonBlankString, String>,
    key: NonBlankString,
    value: String,
) {
    if !value.is_empty() {
        attributes.insert(key, value);
    }
}
