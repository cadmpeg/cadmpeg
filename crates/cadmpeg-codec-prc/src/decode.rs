// SPDX-License-Identifier: Apache-2.0
//! Bounded L0 decoding for ISO 14739-1 PRC streams and 3D PDF containers.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_container::compression::inflate_zlib_member;
use cadmpeg_core::decode::{ArenaClass, DecodeContext, ExpandSpec, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::ids::SavedViewId;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::views::SavedView;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::container::{self, insert_attribute, OpenedPrcStream};
use crate::dialect::{self, PrcDialect};
use crate::loss::PrcLossCode;
use crate::prc::{self, SectionKind};

/// Decodes a standalone PRC stream or 3D PDF container at L0 (header,
/// file-structure framing, `ModelFileData` metadata, and pending losses).
pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let opened = container::open(ctx, root)?;
    let mut losses = opened.losses;
    let mut attributes = BTreeMap::new();
    let mut declared: Vec<(NonBlankString, String)> = Vec::new();
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));

    let container_label = match opened.dialect {
        PrcDialect::Stream => "prc-stream",
        PrcDialect::Pdf3d => "pdf-3d",
    };
    insert_attribute(
        &mut attributes,
        cadmpeg_core::nonblank_const!("prc.container"),
        container_label.to_owned(),
    );

    if let Some(pdf_header) = &opened.pdf_header {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("prc.pdf_version"),
            pdf_header.version.clone(),
        );
        declared.push((
            cadmpeg_core::nonblank_const!("pdf_version"),
            pdf_header.version.clone(),
        ));
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("prc.pdf_stream_count"),
            opened.streams.len().to_string(),
        );
        declared.push((
            cadmpeg_core::nonblank_const!("prc_stream_count"),
            opened.streams.len().to_string(),
        ));
        if let Some(first) = opened.streams.first() {
            if let Some(embedding) = first.embedding {
                insert_attribute(
                    &mut attributes,
                    cadmpeg_core::nonblank_const!("prc.pdf_embedding"),
                    embedding.as_str().to_owned(),
                );
                declared.push((
                    cadmpeg_core::nonblank_const!("prc_embedding"),
                    embedding.as_str().to_owned(),
                ));
            }
        }
        if !opened.unsupported_streams.is_empty() {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("prc.pdf_unsupported_stream_count"),
                opened.unsupported_streams.len().to_string(),
            );
        }
        if opened.failed_stream_count > 0 {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("prc.pdf_failed_stream_count"),
                opened.failed_stream_count.to_string(),
            );
        }
        if !opened.annotations.is_empty() {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("prc.pdf_annotation_count"),
                opened.annotations.len().to_string(),
            );
        }
        if !opened.views.is_empty() {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("prc.pdf_view_count"),
                opened.views.len().to_string(),
            );
        }
        if !opened.callouts.is_empty() {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("prc.pdf_callout_count"),
                opened.callouts.len().to_string(),
            );
        }
        if opened.unresolved_link_count > 0 {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("prc.pdf_unresolved_link_count"),
                opened.unresolved_link_count.to_string(),
            );
        }
    }

    let mut has_geometry_sections = false;
    let mut has_tessellation_sections = false;
    let mut has_tree_sections = false;
    let mut total_uncompressed_files = 0_usize;

    for (stream_idx, stream) in opened.streams.iter().enumerate() {
        total_uncompressed_files = total_uncompressed_files
            .checked_add(stream.header.uncompressed_files.len())
            .ok_or_else(|| CodecError::malformed("PRC uncompressed file count overflow"))?;
        if stream_idx == 0 {
            record_primary_stream_header(stream, &mut attributes, &mut declared);
        }

        for (fs_idx, spans) in stream.structure_spans.iter().enumerate() {
            for span in spans {
                match span.kind {
                    SectionKind::Header => {
                        match prc::parse_structure_header(stream.view, span.start, span.end) {
                            Ok(fs_header) => {
                                total_uncompressed_files = total_uncompressed_files
                                    .checked_add(fs_header.uncompressed_files.len())
                                    .ok_or_else(|| {
                                        CodecError::malformed(
                                            "PRC uncompressed file count overflow",
                                        )
                                    })?;
                            }
                            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                            Err(error) => {
                                losses.push(PrcLossCode::SectionUnreadable.note(format!(
                                    "PRC stream[{stream_idx}] file-structure[{fs_idx}] header unreadable: {error}"
                                )));
                            }
                        }
                    }
                    SectionKind::Geometry | SectionKind::ExtraGeometry => {
                        if span.len() > 0 {
                            has_geometry_sections = true;
                        }
                    }
                    SectionKind::Tessellation => {
                        if span.len() > 0 {
                            has_tessellation_sections = true;
                        }
                    }
                    SectionKind::Tree => {
                        if span.len() > 0 {
                            has_tree_sections = true;
                        }
                    }
                    SectionKind::Globals | SectionKind::Extra(_) => {}
                }
            }
        }

        read_model_file_section(ctx, stream, stream_idx, &mut attributes, &mut losses)?;
    }

    if total_uncompressed_files > 0 {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("prc.uncompressed_file_count"),
            total_uncompressed_files.to_string(),
        );
    }

    let holds_model = ctx.depth().scope().holds(ArenaClass::Model);
    if has_geometry_sections {
        if holds_model {
            losses.push(
                PrcLossCode::GeometryPending
                    .note("PRC exact B-rep geometry section decoding is pending"),
            );
        } else {
            body.source_holds(ArenaClass::Model);
        }
    }
    if has_tessellation_sections {
        if holds_model {
            losses.push(
                PrcLossCode::TessellationPending
                    .note("PRC display tessellation section decoding is pending"),
            );
        } else {
            body.source_holds(ArenaClass::Model);
        }
    }
    if has_tree_sections {
        if holds_model {
            losses.push(
                PrcLossCode::ProductTreePending
                    .note("PRC product structure tree decoding is pending"),
            );
        } else {
            body.source_holds(ArenaClass::Model);
        }
    }

    let mut ir = CadIr::empty();
    if holds_model {
        for view in &opened.views {
            let camera = view.to_view_camera();
            let section = view.to_view_section();
            if camera.is_none() && section.is_none() {
                losses.push(PrcLossCode::PdfViewIncomplete.note(format!(
                    "PDF /Type /3DView obj {} {} lacks complete camera or cross-section data for neutral SavedView",
                    view.object_id.0, view.object_id.1
                )));
                continue;
            }
            let view_id = SavedViewId::mint(format!(
                "prc:model:saved-view#pdf-obj-{}-{}",
                view.object_id.0, view.object_id.1
            ))
            .map_err(|error| CodecError::malformed(format_args!("prc saved view id: {error}")))?;
            ctx.charge_entities(1, "PRC PDF saved view")?;
            let mut saved = SavedView::new(view_id, view.is_default);
            saved.name = view.display_name().map(str::to_owned);
            saved.camera = camera;
            saved.section = section;
            ir.model.saved_views.push(saved);
        }
        if !opened.callouts.is_empty() {
            losses.push(PrcLossCode::PmiSemanticsUnavailable.note(format!(
                "3D PDF carries {} graphic-only callout annotation(s); no semantic PMI requirement is inferred",
                opened.callouts.len()
            )));
        }
    } else if !opened.views.is_empty() {
        body.source_holds(ArenaClass::Model);
    }
    ir.source = Some(SourceMeta::classified(
        dialect::layers(opened.dialect, declared),
        attributes,
    ));
    body.losses.extend(losses);
    Ok(Decoded {
        ir,
        body,
        source_fidelity: SourceFidelity::for_root(root),
    })
}

fn record_primary_stream_header(
    stream: &OpenedPrcStream<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    declared: &mut Vec<(NonBlankString, String)>,
) {
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("prc.minimal_version_for_read"),
        stream.header.minimal_version_for_read.to_string(),
    );
    declared.push((
        cadmpeg_core::nonblank_const!("minimal_version_for_read"),
        stream.header.minimal_version_for_read.to_string(),
    ));
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("prc.authoring_version"),
        stream.header.authoring_version.to_string(),
    );
    declared.push((
        cadmpeg_core::nonblank_const!("authoring_version"),
        stream.header.authoring_version.to_string(),
    ));
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("prc.file_structure_count"),
        stream.header.file_structures.len().to_string(),
    );
    declared.push((
        cadmpeg_core::nonblank_const!("file_structures"),
        stream.header.file_structures.len().to_string(),
    ));
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("prc.file_size"),
        stream.header.file_size.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("prc.file_structure_uuid"),
        prc::format_uuid(stream.header.file_structure_uuid),
    );
}

fn read_model_file_section(
    ctx: &DecodeContext<'_>,
    stream: &OpenedPrcStream<'_>,
    stream_idx: usize,
    attributes: &mut BTreeMap<NonBlankString, String>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let (mf_start, mf_end) = match prc::model_file_span(&stream.header, stream.view.window().len())
    {
        Ok(span) => span,
        Err(error) => {
            losses.push(PrcLossCode::SectionUnreadable.note(format!(
                "PRC stream[{stream_idx}] ModelFileData span invalid: {error}"
            )));
            return Ok(());
        }
    };
    let Some(mf_slice) = prc::relative_child(stream.view, mf_start, mf_end) else {
        losses.push(PrcLossCode::SectionUnreadable.note(format!(
            "PRC stream[{stream_idx}] ModelFileData slice lies outside stream"
        )));
        return Ok(());
    };
    let expanded = match inflate_zlib_member(ctx, mf_slice, ExpandSpec::Unknown) {
        Ok((view, _)) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(PrcLossCode::SectionUnreadable.note(format!(
                "PRC stream[{stream_idx}] ModelFileData failed zlib decompression: {error}"
            )));
            return Ok(());
        }
    };
    match prc::read_model_file_metadata(expanded.window()) {
        Ok(meta) => {
            if stream_idx == 0 {
                if let Some(version) = meta.internal_version {
                    insert_attribute(
                        attributes,
                        cadmpeg_core::nonblank_const!("prc.internal_version"),
                        version.to_string(),
                    );
                }
                if let Some(name) = meta.model_name {
                    insert_attribute(
                        attributes,
                        cadmpeg_core::nonblank_const!("prc.model_name"),
                        name,
                    );
                }
            }
        }
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(PrcLossCode::ModelFileMetadataUnreadable.note(format!(
                "PRC stream[{stream_idx}] ModelFileData metadata unreadable: {error}"
            )));
        }
    }
    Ok(())
}
