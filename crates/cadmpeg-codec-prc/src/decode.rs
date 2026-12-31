// SPDX-License-Identifier: Apache-2.0
//! Decoding for ISO 14739-1 PRC streams and 3D PDF containers into
//! [`cadmpeg_ir::CadIr`]: container/header framing, `ModelFileData` metadata,
//! `FileStructureGlobals` (`303`), `FileStructureTree` (`304`),
//! `FileStructureTessellation` (`305`), and exact B-rep bodies in
//! `FileStructureGeometry` (`306`), with honest pending-loss reporting for
//! compressed B-rep (`142`), unsupported entities, and non-empty
//! `FileStructureExtraGeometry` (`307`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_container::compression::inflate_zlib_member;
use cadmpeg_core::decode::{ArenaClass, DecodeContext, ExpandSpec, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::ids::SavedViewId;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::views::SavedView;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::brep_lower::{self, BrepLowerInput, BrepLoweredCounts, BrepOwner};
use crate::container::{self, insert_attribute, OpenedPrcStream};
use crate::dialect::{self, PrcDialect};
use crate::geometry::{self, PrcExtraGeometryHeader, PrcGeometrySection};
use crate::globals::{self, PrcGlobals};
use crate::loss::PrcLossCode;
use crate::lower::{self, LowerInput, LoweredCounts};
use crate::prc::{self, ModelFileMetadata, SectionKind, SectionSpan};
use crate::tessellation::{self, PrcTessellationSection};
use crate::tree::{self, PrcTree};

/// Decodes a standalone PRC stream or 3D PDF container.
pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let mut opened = container::open(ctx, root)?;
    let mut attributes = BTreeMap::new();
    let mut declared: Vec<(NonBlankString, String)> = Vec::new();
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    let mut ir = CadIr::empty();
    let holds_model = ctx.depth().scope().holds(ArenaClass::Model);

    record_container_attributes(&opened, &mut attributes, &mut declared);
    let mut losses = std::mem::take(&mut opened.losses);

    let mut has_geometry_pending = false;
    let mut has_tessellation_pending = false;
    let mut has_tree_pending = false;
    let mut has_any_model_section = false;
    let mut total_uncompressed_files = 0_usize;
    let mut total_lowered = LoweredCounts::default();
    let mut total_brep = BrepLoweredCounts::default();
    let mut primary_unit_mm: Option<f64> = None;

    for (stream_idx, stream) in opened.streams.iter().enumerate() {
        total_uncompressed_files = total_uncompressed_files
            .checked_add(stream.header.uncompressed_files.len())
            .ok_or_else(|| CodecError::malformed("PRC uncompressed file count overflow"))?;
        if stream_idx == 0 {
            record_primary_stream_header(stream, &mut attributes, &mut declared);
        }

        let mf_meta =
            read_model_file_section(ctx, stream, stream_idx, &mut attributes, &mut losses)?;
        let stream_unit_mm = mf_meta.as_ref().and_then(|m| m.unit_mm);
        if primary_unit_mm.is_none() {
            primary_unit_mm = stream_unit_mm;
        }

        for (fs_idx, spans) in stream.structure_spans.iter().enumerate() {
            let mut globals_span: Option<SectionSpan> = None;
            let mut tree_span: Option<SectionSpan> = None;
            let mut tess_span: Option<SectionSpan> = None;
            let mut geom_span: Option<SectionSpan> = None;
            let mut extra_geom_span: Option<SectionSpan> = None;

            for &span in spans {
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
                    SectionKind::Globals => {
                        if span.len() > 0 {
                            globals_span = Some(span);
                        }
                    }
                    SectionKind::Tree => {
                        if span.len() > 0 {
                            tree_span = Some(span);
                            has_any_model_section = true;
                        }
                    }
                    SectionKind::Tessellation => {
                        if span.len() > 0 {
                            tess_span = Some(span);
                            has_any_model_section = true;
                        }
                    }
                    SectionKind::Geometry => {
                        if span.len() > 0 {
                            geom_span = Some(span);
                            has_any_model_section = true;
                        }
                    }
                    SectionKind::ExtraGeometry => {
                        if span.len() > 0 {
                            extra_geom_span = Some(span);
                            has_any_model_section = true;
                        }
                    }
                    SectionKind::Extra(_) => {}
                }
            }

            if !holds_model {
                continue;
            }

            let globals_opt =
                decode_section_globals(ctx, stream, stream_idx, fs_idx, globals_span, &mut losses)?;
            let tree_opt = decode_section_tree(
                ctx,
                stream,
                stream_idx,
                fs_idx,
                tree_span,
                &mut has_tree_pending,
                &mut losses,
            )?;
            let tess_opt = decode_section_tessellation(
                ctx,
                stream,
                stream_idx,
                fs_idx,
                tess_span,
                &mut has_tessellation_pending,
                &mut losses,
            )?;
            let geom_opt = decode_section_geometry(
                ctx,
                stream,
                stream_idx,
                fs_idx,
                geom_span,
                &mut has_geometry_pending,
                &mut losses,
            )?;
            let extra_geom_opt = decode_section_extra_geometry(
                ctx,
                stream,
                stream_idx,
                fs_idx,
                extra_geom_span,
                &mut has_geometry_pending,
                &mut losses,
            )?;
            if let Some(extra_geom) = &extra_geom_opt {
                if stream_idx == 0 && fs_idx == 0 && extra_geom.schema_entry_count > 0 {
                    insert_attribute(
                        &mut attributes,
                        cadmpeg_core::nonblank_const!("prc.extra_geometry_schema_entries"),
                        extra_geom.schema_entry_count.to_string(),
                    );
                }
                if !extra_geom.is_empty {
                    has_geometry_pending = true;
                }
            }

            if let Some(g) = &globals_opt {
                if primary_unit_mm.is_none() {
                    primary_unit_mm = g.unit_mm;
                }
                if stream_idx == 0 && fs_idx == 0 {
                    record_globals_attributes(g, &mut attributes);
                }
            }

            let mm_per_unit = stream_unit_mm
                .or_else(|| globals_opt.as_ref().and_then(|g| g.unit_mm))
                .unwrap_or(1.0);
            let mut brep_owners: Vec<BrepOwner> = Vec::new();
            let mut first_part_id = None;

            if let (Some(g), Some(t)) = (globals_opt.as_ref(), tree_opt.as_ref()) {
                let empty_tess = PrcTessellationSection::default();
                let tess = tess_opt.as_ref().unwrap_or(&empty_tess);
                if t.unsupported_entity_count > 0 {
                    has_tree_pending = true;
                }
                if tess.unsupported_variant_count > 0 {
                    has_tessellation_pending = true;
                }
                match lower::lower_file_structure(
                    ctx,
                    &mut ir,
                    &LowerInput {
                        stream_idx,
                        fs_idx,
                        mm_per_unit,
                        globals: g,
                        tree: t,
                        tess_section: tess,
                    },
                ) {
                    Ok(output) => {
                        total_lowered.add_assign(output.counts)?;
                        brep_owners = output.brep_owners;
                        first_part_id = output.first_part_id;
                    }
                    Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                    Err(error) => {
                        has_tree_pending = true;
                        losses.push(PrcLossCode::SectionUnreadable.note(format!(
                            "PRC stream[{stream_idx}] file-structure[{fs_idx}] lowering failed: {error}"
                        )));
                    }
                }
            } else {
                if let Some(t) = &tree_opt {
                    if t.unsupported_entity_count > 0 {
                        has_tree_pending = true;
                    }
                    if !t.part_definitions.is_empty() || !t.product_occurrences.is_empty() {
                        let empty_globals = PrcGlobals::default();
                        let empty_tess = PrcTessellationSection::default();
                        let tess = tess_opt.as_ref().unwrap_or(&empty_tess);
                        match lower::lower_file_structure(
                            ctx,
                            &mut ir,
                            &LowerInput {
                                stream_idx,
                                fs_idx,
                                mm_per_unit,
                                globals: &empty_globals,
                                tree: t,
                                tess_section: tess,
                            },
                        ) {
                            Ok(output) => {
                                total_lowered.add_assign(output.counts)?;
                                brep_owners = output.brep_owners;
                                first_part_id = output.first_part_id;
                            }
                            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                            Err(error) => {
                                has_tree_pending = true;
                                losses.push(PrcLossCode::SectionUnreadable.note(format!(
                                    "PRC stream[{stream_idx}] file-structure[{fs_idx}] lowering failed: {error}"
                                )));
                            }
                        }
                    }
                }
                if let Some(tess) = &tess_opt {
                    if tess.unsupported_variant_count > 0 {
                        has_tessellation_pending = true;
                    }
                }
            }

            if let Some(geom) = &geom_opt {
                if stream_idx == 0 && fs_idx == 0 && geom.schema_entry_count > 0 {
                    insert_attribute(
                        &mut attributes,
                        cadmpeg_core::nonblank_const!("prc.geometry_schema_entries"),
                        geom.schema_entry_count.to_string(),
                    );
                }
                if !geom.is_fully_supported() {
                    has_geometry_pending = true;
                }
                if !geom.contexts.is_empty() {
                    match brep_lower::lower_geometry_section(
                        ctx,
                        &mut ir,
                        &BrepLowerInput {
                            stream_idx,
                            fs_idx,
                            mm_per_unit,
                            geometry: geom,
                            owners: &brep_owners,
                            fallback_part_id: first_part_id.as_ref(),
                        },
                    ) {
                        Ok(counts) => total_brep.add_assign(counts)?,
                        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                        Err(error) => {
                            has_geometry_pending = true;
                            losses.push(PrcLossCode::SectionUnreadable.note(format!(
                                "PRC stream[{stream_idx}] file-structure[{fs_idx}] exact B-rep lowering failed: {error}"
                            )));
                        }
                    }
                }
            }
        }
    }

    if total_uncompressed_files > 0 {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("prc.uncompressed_file_count"),
            total_uncompressed_files.to_string(),
        );
    }
    if let Some(unit_mm) = primary_unit_mm {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("prc.unit_mm"),
            unit_mm.to_string(),
        );
    }
    record_lowered_counts(total_lowered, &mut attributes);
    record_brep_counts(total_brep, &mut attributes);

    if holds_model {
        if has_geometry_pending {
            losses.push(
                PrcLossCode::GeometryPending
                    .note("PRC exact B-rep geometry section decoding is pending"),
            );
        }
        if has_tessellation_pending {
            losses.push(PrcLossCode::TessellationPending.note(
                "PRC display tessellation section contains unsupported or unreadable records",
            ));
        }
        if has_tree_pending {
            losses.push(
                PrcLossCode::ProductTreePending
                    .note("PRC product structure tree contains unsupported or unreadable records"),
            );
        }
        lower_pdf_views(ctx, &opened, &mut ir, &mut losses)?;
    } else if has_any_model_section || !opened.views.is_empty() {
        body.source_holds(ArenaClass::Model);
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(opened.dialect, declared),
        attributes,
    ));
    body.losses.extend(losses);
    body.transfer = DecodeTransfer::at(ctx.depth(), ir.has_transferred_geometry());
    Ok(Decoded {
        ir,
        body,
        source_fidelity: SourceFidelity::for_root(root),
    })
}

fn decode_section_globals(
    ctx: &DecodeContext<'_>,
    stream: &OpenedPrcStream<'_>,
    stream_idx: usize,
    fs_idx: usize,
    span: Option<SectionSpan>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<PrcGlobals>, CodecError> {
    let Some(span) = span else {
        return Ok(None);
    };
    let Some(slice) = prc::relative_child(stream.view, span.start, span.end) else {
        losses.push(PrcLossCode::SectionUnreadable.note(format!(
            "PRC stream[{stream_idx}] file-structure[{fs_idx}] globals span lies outside stream"
        )));
        return Ok(None);
    };
    let expanded = match inflate_zlib_member(ctx, slice, ExpandSpec::Unknown) {
        Ok((view, _)) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(PrcLossCode::SectionUnreadable.note(format!(
                "PRC stream[{stream_idx}] file-structure[{fs_idx}] globals failed zlib decompression: {error}"
            )));
            return Ok(None);
        }
    };
    match globals::parse_globals(expanded.window()) {
        Ok(parsed) => Ok(Some(parsed)),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(error) => {
            losses.push(PrcLossCode::SectionUnreadable.note(format!(
                "PRC stream[{stream_idx}] file-structure[{fs_idx}] globals unreadable: {error}"
            )));
            Ok(None)
        }
    }
}

fn decode_section_tree(
    ctx: &DecodeContext<'_>,
    stream: &OpenedPrcStream<'_>,
    stream_idx: usize,
    fs_idx: usize,
    span: Option<SectionSpan>,
    has_tree_pending: &mut bool,
    losses: &mut Vec<LossNote>,
) -> Result<Option<PrcTree>, CodecError> {
    let Some(span) = span else {
        return Ok(None);
    };
    let Some(slice) = prc::relative_child(stream.view, span.start, span.end) else {
        *has_tree_pending = true;
        losses.push(PrcLossCode::SectionUnreadable.note(format!(
            "PRC stream[{stream_idx}] file-structure[{fs_idx}] tree span lies outside stream"
        )));
        return Ok(None);
    };
    let expanded = match inflate_zlib_member(ctx, slice, ExpandSpec::Unknown) {
        Ok((view, _)) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            *has_tree_pending = true;
            losses.push(PrcLossCode::SectionUnreadable.note(format!(
                "PRC stream[{stream_idx}] file-structure[{fs_idx}] tree failed zlib decompression: {error}"
            )));
            return Ok(None);
        }
    };
    match tree::parse_tree(expanded.window()) {
        Ok(parsed) => Ok(Some(parsed)),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(error) => {
            *has_tree_pending = true;
            losses.push(PrcLossCode::SectionUnreadable.note(format!(
                "PRC stream[{stream_idx}] file-structure[{fs_idx}] tree unreadable: {error}"
            )));
            Ok(None)
        }
    }
}

fn decode_section_tessellation(
    ctx: &DecodeContext<'_>,
    stream: &OpenedPrcStream<'_>,
    stream_idx: usize,
    fs_idx: usize,
    span: Option<SectionSpan>,
    has_tessellation_pending: &mut bool,
    losses: &mut Vec<LossNote>,
) -> Result<Option<PrcTessellationSection>, CodecError> {
    let Some(span) = span else {
        return Ok(None);
    };
    let Some(slice) = prc::relative_child(stream.view, span.start, span.end) else {
        *has_tessellation_pending = true;
        losses.push(PrcLossCode::SectionUnreadable.note(format!(
            "PRC stream[{stream_idx}] file-structure[{fs_idx}] tessellation span lies outside stream"
        )));
        return Ok(None);
    };
    let expanded = match inflate_zlib_member(ctx, slice, ExpandSpec::Unknown) {
        Ok((view, _)) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            *has_tessellation_pending = true;
            losses.push(PrcLossCode::SectionUnreadable.note(format!(
                "PRC stream[{stream_idx}] file-structure[{fs_idx}] tessellation failed zlib decompression: {error}"
            )));
            return Ok(None);
        }
    };
    match tessellation::parse_tessellation_section(expanded.window()) {
        Ok(parsed) => Ok(Some(parsed)),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(error) => {
            *has_tessellation_pending = true;
            losses.push(PrcLossCode::SectionUnreadable.note(format!(
                "PRC stream[{stream_idx}] file-structure[{fs_idx}] tessellation unreadable: {error}"
            )));
            Ok(None)
        }
    }
}

fn decode_section_geometry(
    ctx: &DecodeContext<'_>,
    stream: &OpenedPrcStream<'_>,
    stream_idx: usize,
    fs_idx: usize,
    span: Option<SectionSpan>,
    has_geometry_pending: &mut bool,
    losses: &mut Vec<LossNote>,
) -> Result<Option<PrcGeometrySection>, CodecError> {
    let Some(span) = span else {
        return Ok(None);
    };
    let Some(slice) = prc::relative_child(stream.view, span.start, span.end) else {
        *has_geometry_pending = true;
        losses.push(PrcLossCode::SectionUnreadable.note(format!(
            "PRC stream[{stream_idx}] file-structure[{fs_idx}] geometry span lies outside stream"
        )));
        return Ok(None);
    };
    let expanded = match inflate_zlib_member(ctx, slice, ExpandSpec::Unknown) {
        Ok((view, _)) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            *has_geometry_pending = true;
            losses.push(PrcLossCode::SectionUnreadable.note(format!(
                "PRC stream[{stream_idx}] file-structure[{fs_idx}] geometry failed zlib decompression: {error}"
            )));
            return Ok(None);
        }
    };
    match geometry::parse_geometry_section(expanded.window()) {
        Ok(parsed) => Ok(Some(parsed)),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(error) => {
            *has_geometry_pending = true;
            losses.push(PrcLossCode::SectionUnreadable.note(format!(
                "PRC stream[{stream_idx}] file-structure[{fs_idx}] geometry unreadable: {error}"
            )));
            Ok(None)
        }
    }
}

fn decode_section_extra_geometry(
    ctx: &DecodeContext<'_>,
    stream: &OpenedPrcStream<'_>,
    stream_idx: usize,
    fs_idx: usize,
    span: Option<SectionSpan>,
    has_geometry_pending: &mut bool,
    losses: &mut Vec<LossNote>,
) -> Result<Option<PrcExtraGeometryHeader>, CodecError> {
    let Some(span) = span else {
        return Ok(None);
    };
    let Some(slice) = prc::relative_child(stream.view, span.start, span.end) else {
        *has_geometry_pending = true;
        losses.push(PrcLossCode::SectionUnreadable.note(format!(
            "PRC stream[{stream_idx}] file-structure[{fs_idx}] extra-geometry span lies outside stream"
        )));
        return Ok(None);
    };
    let expanded = match inflate_zlib_member(ctx, slice, ExpandSpec::Unknown) {
        Ok((view, _)) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            *has_geometry_pending = true;
            losses.push(PrcLossCode::SectionUnreadable.note(format!(
                "PRC stream[{stream_idx}] file-structure[{fs_idx}] extra-geometry failed zlib decompression: {error}"
            )));
            return Ok(None);
        }
    };
    match geometry::parse_extra_geometry_section(expanded.window()) {
        Ok(parsed) => Ok(Some(parsed)),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(error) => {
            *has_geometry_pending = true;
            losses.push(PrcLossCode::SectionUnreadable.note(format!(
                "PRC stream[{stream_idx}] file-structure[{fs_idx}] extra-geometry unreadable: {error}"
            )));
            Ok(None)
        }
    }
}

fn record_brep_counts(
    counts: BrepLoweredCounts,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    if counts.bodies > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.brep_body_count"),
            counts.bodies.to_string(),
        );
    }
    if counts.faces > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.brep_face_count"),
            counts.faces.to_string(),
        );
    }
    if counts.edges > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.brep_edge_count"),
            counts.edges.to_string(),
        );
    }
}

fn lower_pdf_views(
    ctx: &DecodeContext<'_>,
    opened: &container::OpenedDocument<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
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
    Ok(())
}

fn record_container_attributes(
    opened: &container::OpenedDocument<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    declared: &mut Vec<(NonBlankString, String)>,
) {
    let container_label = match opened.dialect {
        PrcDialect::Stream => "prc-stream",
        PrcDialect::Pdf3d => "pdf-3d",
    };
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("prc.container"),
        container_label.to_owned(),
    );
    if let Some(pdf_header) = &opened.pdf_header {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.pdf_version"),
            pdf_header.version.clone(),
        );
        declared.push((
            cadmpeg_core::nonblank_const!("pdf_version"),
            pdf_header.version.clone(),
        ));
        insert_attribute(
            attributes,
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
                    attributes,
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
                attributes,
                cadmpeg_core::nonblank_const!("prc.pdf_unsupported_stream_count"),
                opened.unsupported_streams.len().to_string(),
            );
        }
        if opened.failed_stream_count > 0 {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("prc.pdf_failed_stream_count"),
                opened.failed_stream_count.to_string(),
            );
        }
        if !opened.annotations.is_empty() {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("prc.pdf_annotation_count"),
                opened.annotations.len().to_string(),
            );
        }
        if !opened.views.is_empty() {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("prc.pdf_view_count"),
                opened.views.len().to_string(),
            );
        }
        if !opened.callouts.is_empty() {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("prc.pdf_callout_count"),
                opened.callouts.len().to_string(),
            );
        }
        if opened.unresolved_link_count > 0 {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("prc.pdf_unresolved_link_count"),
                opened.unresolved_link_count.to_string(),
            );
        }
    }
}

fn record_globals_attributes(
    globals: &PrcGlobals,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    if globals.schema_entry_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.globals_schema_entries"),
            globals.schema_entry_count.to_string(),
        );
    }
    if !globals.referenced_file_structures.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.globals_ref_count"),
            globals.referenced_file_structures.len().to_string(),
        );
    }
    if let Some(ratio) = globals.tessellation_chord_height_ratio {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.tessellation_chord_height_ratio"),
            ratio.to_string(),
        );
    }
    if let Some(angle) = globals.tessellation_angle_degree {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.tessellation_angle_degree"),
            angle.to_string(),
        );
    }
    if let Some(from_cad) = globals.unit_from_cad_file {
        attributes
            .entry(cadmpeg_core::nonblank_const!("prc.unit_from_cad_file"))
            .or_insert_with(|| from_cad.to_string());
    }
}

fn record_lowered_counts(counts: LoweredCounts, attributes: &mut BTreeMap<NonBlankString, String>) {
    if counts.parts > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.part_count"),
            counts.parts.to_string(),
        );
    }
    if counts.occurrences > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.occurrence_count"),
            counts.occurrences.to_string(),
        );
    }
    if counts.tessellations > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.tessellation_count"),
            counts.tessellations.to_string(),
        );
    }
    if counts.point_clouds > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.point_cloud_count"),
            counts.point_clouds.to_string(),
        );
    }
    if counts.wire_curves > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.wire_curve_count"),
            counts.wire_curves.to_string(),
        );
    }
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
    losses: &mut Vec<LossNote>,
) -> Result<Option<ModelFileMetadata>, CodecError> {
    let (mf_start, mf_end) = match prc::model_file_span(&stream.header, stream.view.window().len())
    {
        Ok(span) => span,
        Err(error) => {
            losses.push(PrcLossCode::SectionUnreadable.note(format!(
                "PRC stream[{stream_idx}] ModelFileData span invalid: {error}"
            )));
            return Ok(None);
        }
    };
    let Some(mf_slice) = prc::relative_child(stream.view, mf_start, mf_end) else {
        losses.push(PrcLossCode::SectionUnreadable.note(format!(
            "PRC stream[{stream_idx}] ModelFileData slice lies outside stream"
        )));
        return Ok(None);
    };
    let expanded = match inflate_zlib_member(ctx, mf_slice, ExpandSpec::Unknown) {
        Ok((view, _)) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(PrcLossCode::SectionUnreadable.note(format!(
                "PRC stream[{stream_idx}] ModelFileData failed zlib decompression: {error}"
            )));
            return Ok(None);
        }
    };
    match prc::read_model_file_metadata(expanded.window()) {
        Ok(meta) => {
            if stream_idx == 0 {
                if meta.schema_entry_count > 0 {
                    insert_attribute(
                        attributes,
                        cadmpeg_core::nonblank_const!("prc.model_file_schema_entries"),
                        meta.schema_entry_count.to_string(),
                    );
                }
                if let Some(version) = meta.internal_version {
                    insert_attribute(
                        attributes,
                        cadmpeg_core::nonblank_const!("prc.internal_version"),
                        version.to_string(),
                    );
                }
                if let Some(name) = &meta.model_name {
                    insert_attribute(
                        attributes,
                        cadmpeg_core::nonblank_const!("prc.model_name"),
                        name.clone(),
                    );
                }
                if !meta.real_attributes.is_empty() {
                    insert_attribute(
                        attributes,
                        cadmpeg_core::nonblank_const!("prc.model_file_real_attr_count"),
                        meta.real_attributes.len().to_string(),
                    );
                    if let Some(first_real) = meta.real_attributes.first() {
                        let label = first_real
                            .attr_title
                            .as_deref()
                            .or(first_real.pair_title.as_deref())
                            .unwrap_or("value");
                        insert_attribute(
                            attributes,
                            cadmpeg_core::nonblank_const!("prc.model_file_first_real_attr"),
                            format!("{label}={}", first_real.value),
                        );
                    }
                }
                if let Some(from_cad) = meta.unit_from_cad_file {
                    insert_attribute(
                        attributes,
                        cadmpeg_core::nonblank_const!("prc.unit_from_cad_file"),
                        from_cad.to_string(),
                    );
                }
                if !meta.root_occurrences.is_empty() {
                    insert_attribute(
                        attributes,
                        cadmpeg_core::nonblank_const!("prc.root_occurrence_count"),
                        meta.root_occurrences.len().to_string(),
                    );
                    if let Some(first_root) = meta.root_occurrences.first() {
                        insert_attribute(
                            attributes,
                            cadmpeg_core::nonblank_const!("prc.root_occurrence_fs_uuid"),
                            prc::format_uuid(first_root.file_structure_uuid),
                        );
                        insert_attribute(
                            attributes,
                            cadmpeg_core::nonblank_const!("prc.root_occurrence_index"),
                            first_root.occurrence_index.to_string(),
                        );
                    }
                }
            }
            Ok(Some(meta))
        }
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(error) => {
            losses.push(PrcLossCode::ModelFileMetadataUnreadable.note(format!(
                "PRC stream[{stream_idx}] ModelFileData metadata unreadable: {error}"
            )));
            Ok(None)
        }
    }
}
