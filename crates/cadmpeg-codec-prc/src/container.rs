// SPDX-License-Identifier: Apache-2.0
//! PRC and 3D PDF container detection, opening, and `cadmpeg inspect` summary.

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
use crate::pdf::{self, PdfHeader, PrcEmbedding};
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
                    losses.push(PrcLossCode::PdfStreamUnreadable.note(format!(
                        "embedded PRC stream at PDF offset {} has unreadable header: {error}",
                        extracted.stream_offset
                    )));
                }
            }
        }
        return Ok(OpenedDocument {
            dialect: PrcDialect::Pdf3d,
            pdf_header: Some(pdf_doc.header),
            streams,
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
            entries.push(ContainerEntry {
                name: format!("{prefix}model-file"),
                role: ContainerRole::ModelData,
                storage: EntryStorage::Compressed {
                    method: CompressionMethod::Zlib,
                    stored: Some(u64_from_index(mf_end - mf_start)),
                    expanded: None,
                },
                attributes: BTreeMap::new(),
            });
        }

        notes.push(format!(
            "PRC stream[{stream_idx}]: min_read={}, authoring={}, file_structures={}, declared_size={} bytes",
            stream.header.minimal_version_for_read,
            stream.header.authoring_version,
            stream.header.file_structures.len(),
            stream.header.file_size
        ));
    }

    let container_kind = match opened.dialect {
        PrcDialect::Stream => ContainerKind::Stream,
        PrcDialect::Pdf3d => ContainerKind::Binary,
    };

    Ok(ContainerSummary::classified(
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
