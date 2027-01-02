// SPDX-License-Identifier: Apache-2.0
//! U3D and 3D PDF container detection, opening, and `cadmpeg inspect` summary.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{
    CompressionMethod, ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel,
};
use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::{ContainerKind, ContainerSummary};
use cadmpeg_pdf::{
    OtherPdfStream, Pdf3dAnnotation, Pdf3dView, PdfCalloutAnnotation, PdfExtraction, PdfHeader,
    StreamEmbedding, Target3dFormat,
};

use crate::dialect::{self, U3dDialect};
use crate::loss::U3dLossCode;
use crate::u3d::{self, ParsedU3dStream, U3dBlockKind, U3dFileHeader, MAX_U3D_BLOCK_WORK};

/// One opened U3D stream with its parsed header and block inventory.
pub(crate) struct OpenedU3dStream<'a> {
    pub(crate) object_id: Option<(u32, u32)>,
    pub(crate) embedding: Option<StreamEmbedding>,
    pub(crate) pdf_compressed: bool,
    pub(crate) pdf_stored_len: usize,
    pub(crate) page_label: Option<String>,
    pub(crate) page_title: Option<String>,
    pub(crate) view: View<'a>,
    pub(crate) header: U3dFileHeader,
    pub(crate) parsed: ParsedU3dStream,
}

/// An opened standalone U3D stream or 3D PDF container.
pub(crate) struct OpenedDocument<'a> {
    pub(crate) dialect: U3dDialect,
    /// The PDF document around the streams, without the extracted streams.
    pub(crate) pdf: Option<PdfExtraction<'a>>,
    pub(crate) streams: Vec<OpenedU3dStream<'a>>,
    pub(crate) failed_stream_count: usize,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) given_up: Vec<GivenUpPart>,
}

impl OpenedDocument<'_> {
    pub(crate) fn pdf_header(&self) -> Option<&PdfHeader> {
        self.pdf.as_ref().map(|pdf| &pdf.header)
    }

    pub(crate) fn unsupported_streams(&self) -> &[OtherPdfStream] {
        self.pdf
            .as_ref()
            .map_or(&[], |pdf| &pdf.unsupported_streams)
    }

    pub(crate) fn annotations(&self) -> &[Pdf3dAnnotation] {
        self.pdf.as_ref().map_or(&[], |pdf| &pdf.annotations)
    }

    pub(crate) fn views(&self) -> &[Pdf3dView] {
        self.pdf.as_ref().map_or(&[], |pdf| &pdf.views)
    }

    pub(crate) fn callouts(&self) -> &[PdfCalloutAnnotation] {
        self.pdf.as_ref().map_or(&[], |pdf| &pdf.callouts)
    }

    pub(crate) fn unresolved_link_count(&self) -> usize {
        self.pdf.as_ref().map_or(0, |pdf| pdf.unresolved_link_count)
    }
}

/// Prefix detection for standalone U3D streams and 3D PDFs carrying U3D.
pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    if u3d::looks_like_u3d_header(prefix.window()) {
        return Ok(Confidence::High);
    }
    cadmpeg_pdf::detect_pdf(ctx, prefix, Target3dFormat::U3d, u3d::looks_like_u3d_header)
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
        let mut given_up = Vec::new();
        let header = u3d::parse_file_header(root, &mut losses).map_err(|error| match error {
            CodecError::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
            CodecError::Io(io) => CodecError::Io(io),
            other => CodecError::WrongFormat(format!("invalid U3D stream header: {other}")),
        })?;
        let budget = WorkBudget::new(MAX_U3D_BLOCK_WORK);
        let parsed = u3d::parse_stream(ctx, root, &header, &budget, &mut losses, &mut given_up)?;
        return Ok(OpenedDocument {
            dialect: U3dDialect::Stream,
            pdf: None,
            streams: vec![OpenedU3dStream {
                object_id: None,
                embedding: None,
                pdf_compressed: false,
                pdf_stored_len: root.window().len(),
                page_label: None,
                page_title: None,
                view: root,
                header,
                parsed,
            }],
            failed_stream_count: 0,
            losses,
            given_up,
        });
    }

    if cadmpeg_pdf::parse_pdf_header(root.window()).is_some() {
        let mut pdf = cadmpeg_pdf::extract_3d_document(
            ctx,
            root,
            Target3dFormat::U3d,
            u3d::looks_like_u3d_header,
            |bytes| bytes.starts_with(b"PRC"),
        )?;
        let mut losses: Vec<LossNote> = pdf
            .diagnostics
            .iter()
            .map(|diagnostic| {
                U3dLossCode::for_pdf(&diagnostic.kind).note(diagnostic.message.clone())
            })
            .collect();
        if pdf.streams.is_empty() && pdf.declared_target_annotations == 0 {
            return Err(CodecError::WrongFormat(
                "PDF document contains no embedded U3D stream".into(),
            ));
        }
        let mut failed_stream_count = pdf.failed_stream_ids.len();
        let mut streams = Vec::new();
        let mut given_up = Vec::new();
        for mut extracted in std::mem::take(&mut pdf.streams) {
            extracted.payload = u3d::trim_to_declared_size(extracted.payload);
            let owner = match extracted.object_id {
                Some((obj, gen_num)) => {
                    format!("obj {obj} {gen_num} (offset {})", extracted.stream_offset)
                }
                None => format!("offset {}", extracted.stream_offset),
            };
            let stream_result = ctx.run_part(|| {
                let header = u3d::parse_file_header(extracted.payload, &mut losses)?;
                let budget = WorkBudget::new(MAX_U3D_BLOCK_WORK);
                let parsed = u3d::parse_stream(
                    ctx,
                    extracted.payload,
                    &header,
                    &budget,
                    &mut losses,
                    &mut given_up,
                )?;
                Ok((header, parsed))
            })?;
            match stream_result {
                Ok((header, parsed)) => {
                    streams.push(OpenedU3dStream {
                        object_id: extracted.object_id,
                        embedding: Some(extracted.embedding),
                        pdf_compressed: extracted.compressed,
                        pdf_stored_len: extracted.stored_len,
                        page_label: extracted.page_label,
                        page_title: extracted.page_title,
                        view: extracted.payload,
                        header,
                        parsed,
                    });
                }
                Err(error) => {
                    failed_stream_count = failed_stream_count
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("u3d failed stream count overflow"))?;
                    let part =
                        Part::new("u3d", "pdf-stream", extracted.payload, [ArenaClass::Model])
                            .named(&owner)
                            .digest_only();
                    let note =
                        format!("embedded U3D stream in {owner} has unreadable header: {error}");
                    given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                    losses.push(U3dLossCode::PdfStreamUnreadable.note(note));
                }
            }
        }
        return Ok(OpenedDocument {
            dialect: U3dDialect::Pdf3d,
            pdf: Some(pdf),
            streams,
            failed_stream_count,
            losses,
            given_up,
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

    if let Some(pdf) = &opened.pdf {
        declared.push((
            cadmpeg_core::nonblank_const!("pdf_version"),
            pdf.header.version.clone(),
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
            pdf.header.version,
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
            if let Some(label) = &stream.page_label {
                attrs.insert("page_label".to_owned(), label.clone());
            }
            if let Some(title) = &stream.page_title {
                attrs.insert("page_title".to_owned(), title.clone());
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

    if let Some(pdf) = &opened.pdf {
        entries.extend(pdf.container_entries());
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
