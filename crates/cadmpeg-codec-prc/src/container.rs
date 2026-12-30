// SPDX-License-Identifier: Apache-2.0
//! PRC and 3D PDF container detection, opening, and `cadmpeg inspect` summary.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{
    CompressionMethod, ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel,
};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect::{self, PrcDialect};
use crate::loss::PrcLossCode;
use crate::pdf::{
    self, OtherPdfStream, Pdf3dAnnotation, Pdf3dView, PdfCalloutAnnotation, PdfHeader, PrcEmbedding,
};
use crate::prc::{self, PrcHeader, SectionKind, SectionSpan};

/// One opened PRC stream with its parsed header and section spans.
pub(crate) struct OpenedPrcStream<'a> {
    pub(crate) object_id: Option<(u32, u32)>,
    pub(crate) embedding: Option<PrcEmbedding>,
    pub(crate) pdf_compressed: bool,
    pub(crate) pdf_stored_len: usize,
    pub(crate) view: View<'a>,
    pub(crate) header: PrcHeader,
    pub(crate) structure_spans: Vec<Vec<SectionSpan>>,
}

/// An opened standalone PRC stream or 3D PDF container.
pub(crate) struct OpenedDocument<'a> {
    pub(crate) dialect: PrcDialect,
    pub(crate) pdf_header: Option<PdfHeader>,
    pub(crate) streams: Vec<OpenedPrcStream<'a>>,
    pub(crate) unsupported_streams: Vec<OtherPdfStream>,
    pub(crate) annotations: Vec<Pdf3dAnnotation>,
    pub(crate) views: Vec<Pdf3dView>,
    pub(crate) callouts: Vec<PdfCalloutAnnotation>,
    pub(crate) failed_stream_count: usize,
    pub(crate) unresolved_link_count: usize,
    pub(crate) losses: Vec<LossNote>,
}

/// Prefix detection for standalone PRC streams and 3D PDFs carrying PRC.
pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    if prc::looks_like_prc_header(prefix.window()) {
        return Ok(Confidence::High);
    }
    pdf::detect_pdf(ctx, prefix)
}

/// Whole-input detection for standalone PRC streams and 3D PDFs carrying PRC.
pub(crate) fn detect_whole(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<Confidence, CodecError> {
    detect(ctx, root)
}

/// Opens a standalone PRC stream or a 3D PDF container carrying embedded PRC
/// stream(s).
pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<OpenedDocument<'a>, CodecError> {
    if root.window().starts_with(prc::PRC_MAGIC) {
        let header = prc::parse_header(root).map_err(|error| match error {
            CodecError::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
            CodecError::Io(io) => CodecError::Io(io),
            other => CodecError::WrongFormat(format!("invalid PRC stream header: {other}")),
        })?;
        let mut losses = Vec::new();
        let structure_spans = collect_structure_spans(&header, root.window().len(), &mut losses);
        return Ok(OpenedDocument {
            dialect: PrcDialect::Stream,
            pdf_header: None,
            streams: vec![OpenedPrcStream {
                object_id: None,
                embedding: None,
                pdf_compressed: false,
                pdf_stored_len: root.window().len(),
                view: root,
                header,
                structure_spans,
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
        let pdf_doc = pdf::extract_prc_streams(ctx, root, &mut losses)?;
        if pdf_doc.prc_streams.is_empty() && pdf_doc.declared_prc_annotations == 0 {
            return Err(CodecError::WrongFormat(
                "PDF document contains no embedded PRC stream".into(),
            ));
        }
        let mut failed_stream_count = pdf_doc.failed_stream_ids.len();
        let mut streams = Vec::with_capacity(pdf_doc.prc_streams.len());
        for extracted in pdf_doc.prc_streams {
            match prc::parse_header(extracted.payload) {
                Ok(header) => {
                    let structure_spans = collect_structure_spans(
                        &header,
                        extracted.payload.window().len(),
                        &mut losses,
                    );
                    streams.push(OpenedPrcStream {
                        object_id: extracted.object_id,
                        embedding: Some(extracted.embedding),
                        pdf_compressed: extracted.compressed,
                        pdf_stored_len: extracted.stored_len,
                        view: extracted.payload,
                        header,
                        structure_spans,
                    });
                }
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => {
                    failed_stream_count = failed_stream_count.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("failed PDF stream count overflows")
                    })?;
                    let owner = match extracted.object_id {
                        Some((obj, gen_num)) => {
                            format!("obj {obj} {gen_num} (offset {})", extracted.stream_offset)
                        }
                        None => format!("offset {}", extracted.stream_offset),
                    };
                    losses.push(PrcLossCode::PdfStreamUnreadable.note(format!(
                        "embedded PRC stream in {owner} has unreadable header: {error}"
                    )));
                }
            }
        }
        return Ok(OpenedDocument {
            dialect: PrcDialect::Pdf3d,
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
        "input is neither an ISO 14739-1 PRC stream nor a 3D PDF with embedded PRC".into(),
    ))
}

fn collect_structure_spans(
    header: &PrcHeader,
    stream_len: usize,
    losses: &mut Vec<LossNote>,
) -> Vec<Vec<SectionSpan>> {
    let mut all = Vec::with_capacity(header.file_structures.len());
    for index in 0..header.file_structures.len() {
        match prc::structure_section_spans(header, index, stream_len) {
            Ok(spans) => all.push(spans),
            Err(error) => {
                losses.push(PrcLossCode::SectionUnreadable.note(format!(
                    "PRC file structure {index} section table could not be framed: {error}"
                )));
                all.push(Vec::new());
            }
        }
    }
    all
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
            cadmpeg_core::nonblank_const!("prc_stream_count"),
            opened.streams.len().to_string(),
        ));
        if let Some(first) = opened.streams.first() {
            if let Some(embedding) = first.embedding {
                declared.push((
                    cadmpeg_core::nonblank_const!("prc_embedding"),
                    embedding.as_str().to_owned(),
                ));
            }
        }
        notes.push(format!(
            "3D PDF {} container with {} readable PRC stream(s)",
            pdf_header.version,
            opened.streams.len()
        ));
    }

    if let Some(primary) = opened.streams.first() {
        declared.push((
            cadmpeg_core::nonblank_const!("minimal_version_for_read"),
            primary.header.minimal_version_for_read.to_string(),
        ));
        declared.push((
            cadmpeg_core::nonblank_const!("authoring_version"),
            primary.header.authoring_version.to_string(),
        ));
        declared.push((
            cadmpeg_core::nonblank_const!("file_structures"),
            primary.header.file_structures.len().to_string(),
        ));
    }

    for (stream_idx, stream) in opened.streams.iter().enumerate() {
        let prefix = if opened.dialect == PrcDialect::Pdf3d {
            let stream_name = match stream.object_id {
                Some((obj, gen_num)) => format!("prc-stream[{stream_idx}] (obj {obj} {gen_num})"),
                None => format!("prc-stream[{stream_idx}]"),
            };
            let mut attrs = BTreeMap::new();
            if let Some(embedding) = stream.embedding {
                attrs.insert("embedding".to_owned(), embedding.as_str().to_owned());
            }
            attrs.insert(
                "minimal_version_for_read".to_owned(),
                stream.header.minimal_version_for_read.to_string(),
            );
            attrs.insert(
                "authoring_version".to_owned(),
                stream.header.authoring_version.to_string(),
            );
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
            format!("prc-stream[{stream_idx}]/")
        } else {
            String::new()
        };

        let mut hdr_attrs = BTreeMap::new();
        hdr_attrs.insert(
            "minimal_version_for_read".to_owned(),
            stream.header.minimal_version_for_read.to_string(),
        );
        hdr_attrs.insert(
            "authoring_version".to_owned(),
            stream.header.authoring_version.to_string(),
        );
        hdr_attrs.insert(
            "file_structure_uuid".to_owned(),
            prc::format_uuid(stream.header.file_structure_uuid),
        );
        hdr_attrs.insert(
            "file_structures".to_owned(),
            stream.header.file_structures.len().to_string(),
        );
        entries.push(ContainerEntry {
            name: format!("{prefix}file-header"),
            role: ContainerRole::Metadata,
            storage: EntryStorage::verbatim(
                VerbatimLabel::None,
                u64_from_index(stream.header.header_end),
            ),
            attributes: hdr_attrs,
        });

        for (aux_idx, block) in stream.header.uncompressed_files.iter().enumerate() {
            entries.push(ContainerEntry {
                name: format!("{prefix}uncompressed-file[{aux_idx}]"),
                role: ContainerRole::Auxiliary,
                storage: EntryStorage::verbatim(VerbatimLabel::None, u64::from(block.size)),
                attributes: BTreeMap::new(),
            });
        }

        for (fs_idx, spans) in stream.structure_spans.iter().enumerate() {
            for span in spans {
                let role = match span.kind {
                    SectionKind::Header | SectionKind::Globals => ContainerRole::Metadata,
                    SectionKind::Tree | SectionKind::Tessellation => ContainerRole::ModelData,
                    SectionKind::Geometry | SectionKind::ExtraGeometry => ContainerRole::Brep,
                    SectionKind::Extra(_) => ContainerRole::Section,
                };
                let storage = if span.kind == SectionKind::Header {
                    EntryStorage::verbatim(VerbatimLabel::None, u64_from_index(span.len()))
                } else {
                    EntryStorage::Compressed {
                        method: CompressionMethod::Zlib,
                        stored: Some(u64_from_index(span.len())),
                        expanded: None,
                    }
                };
                entries.push(ContainerEntry {
                    name: format!("{prefix}file-structure[{fs_idx}]/{}", span.kind.label()),
                    role,
                    storage,
                    attributes: BTreeMap::new(),
                });
            }
        }

        if let Ok((mf_start, mf_end)) =
            prc::model_file_span(&stream.header, stream.view.window().len())
        {
            if let Some(mf_len) = mf_end.checked_sub(mf_start) {
                entries.push(ContainerEntry {
                    name: format!("{prefix}model-file"),
                    role: ContainerRole::ModelData,
                    storage: EntryStorage::Compressed {
                        method: CompressionMethod::Zlib,
                        stored: Some(u64_from_index(mf_len)),
                        expanded: None,
                    },
                    attributes: BTreeMap::new(),
                });
            }
        }

        notes.push(format!(
            "PRC stream[{stream_idx}]: min_read={}, authoring={}, file_structures={}, declared_size={} bytes",
            stream.header.minimal_version_for_read,
            stream.header.authoring_version,
            stream.header.file_structures.len(),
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
        PrcDialect::Stream => ContainerKind::Stream,
        PrcDialect::Pdf3d => ContainerKind::Binary,
    };

    Ok(ContainerSummary::new(
        dialect::layers(opened.dialect, declared),
        container_kind,
        entries,
        opened.losses,
        notes,
    ))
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
