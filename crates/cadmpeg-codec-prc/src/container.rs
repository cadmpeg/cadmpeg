// SPDX-License-Identifier: Apache-2.0
//! PRC and 3D PDF container detection, opening, and `cadmpeg inspect` summary.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{
    CompressionMethod, ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel,
};
use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::{ContainerKind, ContainerSummary};
use cadmpeg_pdf::{Pdf3dView, PdfExtraction, PdfHeader, StreamEmbedding, Target3dFormat};

use crate::dialect::{self, PrcDialect};
use crate::loss::PrcLossCode;
use crate::prc::{self, PrcHeader, SectionKind, SectionSpan};

/// One opened PRC stream with its parsed header and section spans.
pub(crate) struct OpenedPrcStream<'a> {
    pub(crate) object_id: Option<(u32, u32)>,
    pub(crate) embedding: Option<StreamEmbedding>,
    pub(crate) pdf_compressed: bool,
    pub(crate) pdf_stored_len: usize,
    pub(crate) page_label: Option<String>,
    pub(crate) page_title: Option<String>,
    pub(crate) view: View<'a>,
    pub(crate) header: PrcHeader,
    pub(crate) structure_spans: Vec<Vec<SectionSpan>>,
}

/// An opened standalone PRC stream or 3D PDF container.
pub(crate) struct OpenedDocument<'a> {
    pub(crate) dialect: PrcDialect,
    /// The PDF document around the streams, without the extracted streams.
    pub(crate) pdf: Option<PdfExtraction<'a>>,
    pub(crate) streams: Vec<OpenedPrcStream<'a>>,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) given_up: Vec<GivenUpPart>,
}

impl OpenedDocument<'_> {
    pub(crate) fn pdf_header(&self) -> Option<&PdfHeader> {
        self.pdf.as_ref().map(|pdf| &pdf.header)
    }

    pub(crate) fn views(&self) -> &[Pdf3dView] {
        self.pdf.as_ref().map_or(&[], |pdf| &pdf.views)
    }
}

/// Prefix detection for standalone PRC streams and 3D PDFs carrying PRC.
pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    if prc::looks_like_prc_header(prefix.window()) {
        return Ok(Confidence::High);
    }
    cadmpeg_pdf::detect_pdf(ctx, prefix, Target3dFormat::Prc, prc::looks_like_prc_header)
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
            pdf: None,
            streams: vec![OpenedPrcStream {
                object_id: None,
                embedding: None,
                pdf_compressed: false,
                pdf_stored_len: root.window().len(),
                page_label: None,
                page_title: None,
                view: root,
                header,
                structure_spans,
            }],
            losses,
            given_up: Vec::new(),
        });
    }

    if cadmpeg_pdf::parse_pdf_header(root.window()).is_some() {
        let mut pdf = cadmpeg_pdf::extract_3d_document(
            ctx,
            root,
            Target3dFormat::Prc,
            prc::looks_like_prc_header,
            |bytes| bytes.starts_with(b"U3D"),
        )?;
        let mut losses: Vec<LossNote> = pdf
            .diagnostics
            .iter()
            .map(|diagnostic| {
                PrcLossCode::for_pdf(&diagnostic.kind).note(diagnostic.message.clone())
            })
            .collect();
        if pdf.streams.is_empty() && pdf.declared_target_annotations == 0 {
            return Err(CodecError::WrongFormat(
                "PDF document contains no embedded PRC stream".into(),
            ));
        }
        let mut streams = Vec::new();
        let mut given_up = Vec::new();
        for mut extracted in std::mem::take(&mut pdf.streams) {
            let payload_extent = extracted.payload;
            extracted.payload = trim_to_declared_size(extracted.payload);
            let owner = match extracted.object_id {
                Some((obj, gen_num)) => {
                    format!("obj {obj} {gen_num} (offset {})", extracted.stream_offset)
                }
                None => format!("offset {}", extracted.stream_offset),
            };
            match ctx.run_part(|| prc::parse_header(extracted.payload))? {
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
                        page_label: extracted.page_label,
                        page_title: extracted.page_title,
                        view: extracted.payload,
                        header,
                        structure_spans,
                    });
                }
                Err(error) => {
                    let reason = error.to_string();
                    let part = Part::new("prc", "pdf-stream", payload_extent, [ArenaClass::Model])
                        .named(owner.clone())
                        .digest_only();
                    given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                    losses.push(PrcLossCode::PdfStreamUnreadable.note(format!(
                        "embedded PRC stream in {owner} has unreadable header: {reason}"
                    )));
                }
            }
        }
        return Ok(OpenedDocument {
            dialect: PrcDialect::Pdf3d,
            pdf: Some(pdf),
            streams,
            losses,
            given_up,
        });
    }

    Err(CodecError::WrongFormat(
        "input is neither an ISO 14739-1 PRC stream nor a 3D PDF with embedded PRC".into(),
    ))
}

/// Cuts a stream payload at the size its file header declares, so that bytes a
/// container appends after the model file section are not read as part of it.
fn trim_to_declared_size(view: View<'_>) -> View<'_> {
    prc::parse_header(view)
        .ok()
        .and_then(|header| usize::try_from(header.file_size).ok())
        .filter(|&declared| declared <= view.window().len())
        .and_then(|declared| prc::relative_child(view, 0, declared))
        .unwrap_or(view)
}

fn collect_structure_spans(
    header: &PrcHeader,
    stream_len: usize,
    losses: &mut Vec<LossNote>,
) -> Vec<Vec<SectionSpan>> {
    let mut all = Vec::new();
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

    if let Some(pdf) = &opened.pdf {
        declared.push((
            cadmpeg_core::nonblank_const!("pdf_version"),
            pdf.header.version.clone(),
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
            pdf.header.version,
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
            if let Some(label) = &stream.page_label {
                attrs.insert("page_label".to_owned(), label.clone());
            }
            if let Some(title) = &stream.page_title {
                attrs.insert("page_title".to_owned(), title.clone());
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

    if let Some(pdf) = &opened.pdf {
        entries.extend(pdf.container_entries());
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

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::codec::Confidence;

    use super::{detect, open, summary};
    use crate::loss::PrcLossCode;
    use crate::test_writer::{
        build_2d_pdf, build_3d_pdf_annotation, build_3d_pdf_u3d_only, build_minimal_prc,
    };

    #[test]
    fn opens_prc_streams_of_a_pdf_and_rejects_pdfs_without_them() {
        let prc = build_minimal_prc(8137, 8137, "Bracket");
        let pdf = build_3d_pdf_annotation(&prc, true);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
        assert_eq!(detect(&ctx, root).unwrap(), Confidence::High);
        let opened = open(&ctx, root).unwrap();
        assert_eq!(opened.streams.len(), 1);
        assert_eq!(opened.streams[0].view.window(), prc.as_slice());
        assert!(summary(&ctx, root)
            .unwrap()
            .entries
            .iter()
            .any(|entry| entry.name.starts_with("prc-stream[0]")));
        ctx.finish_session().unwrap();

        for pdf in [build_2d_pdf(), build_3d_pdf_u3d_only()] {
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
            assert_eq!(detect(&ctx, root).unwrap(), Confidence::No);
            assert!(matches!(open(&ctx, root), Err(CodecError::WrongFormat(_))));
            ctx.finish_session().unwrap();
        }
    }

    #[test]
    fn reports_an_unsupported_stream_filter_under_the_prc_code() {
        let pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /3D /Subtype /PRC /Filter /JBIG2Decode /Length 4 >>\nstream\nPRC!\nendstream\nendobj\n%%EOF\n";
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(pdf, &arena, &DecodePolicy::default()).unwrap();
        let opened = open(&ctx, root).unwrap();
        assert!(opened.streams.is_empty());
        assert!(opened
            .losses
            .iter()
            .any(|note| PrcLossCode::PdfStreamFilterUnsupported.matches(note)));
        ctx.finish_session().unwrap();
    }

    #[test]
    fn names_what_a_damaged_pdf_left_unfollowed() {
        let prc = build_minimal_prc(8137, 8137, "Bracket");
        let mut pdf = build_3d_pdf_annotation(&prc[..51], false);
        pdf.extend_from_slice(
            b"4 0 obj\n<< /Type /Annot /Subtype /3D /3DD 3 0 R /3DV 77 0 R >>\nendobj\n%%EOF\n",
        );
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
        let opened = open(&ctx, root).unwrap();
        for code in [
            PrcLossCode::PdfXrefRebuilt,
            PrcLossCode::PdfStreamUnreadable,
            PrcLossCode::PdfLinkUnresolved,
        ] {
            assert!(
                opened.losses.iter().any(|note| code.matches(note)),
                "{code:?}"
            );
        }
        ctx.finish_session().unwrap();
    }
}
