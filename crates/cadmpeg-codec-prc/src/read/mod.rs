// SPDX-License-Identifier: Apache-2.0
//! ISO 14739-1 section readers decoding compressed bitstreams into typed
//! [`crate::model`] values without CADIR lowering.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

pub(crate) mod common;
pub(crate) mod extra_geometry;
pub(crate) mod geom;
pub(crate) mod geomz;
pub(crate) mod globals;
pub(crate) mod model_file;
pub(crate) mod tess;
#[cfg(test)]
mod tests;
pub(crate) mod tree;

use cadmpeg_container::compression::inflate_zlib_member;
use cadmpeg_core::decode::{ArenaClass, DecodeContext, ExpandSpec, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};

use crate::bits::schema::SchemaTable;
use crate::bits::{BitError, BitReader};
use crate::model::{PrcFileStructure, PrcStreamModel, SectionReadReport};
use crate::prc::{self, PrcHeader, SectionKind, SectionSpan};

/// Decodes one PRC stream's header, `ModelFileData`, and every file
/// structure's sections into a typed
/// [`PrcStreamModel`], recording trailing non-zero bit status per section.
pub(crate) fn read_stream(
    ctx: &DecodeContext<'_>,
    stream: View<'_>,
    header: &PrcHeader,
    structure_spans: &[Vec<SectionSpan>],
    given_up: &mut Vec<GivenUpPart>,
) -> Result<PrcStreamModel, CodecError> {
    let mut model = PrcStreamModel {
        minimal_version_for_read: header.minimal_version_for_read,
        authoring_version: header.authoring_version,
        file_structure_uuid: header.file_structure_uuid,
        application_uuid: header.application_uuid,
        uncompressed_files: header
            .uncompressed_files
            .iter()
            .map(|b| (b.offset, b.size))
            .collect(),
        ..PrcStreamModel::default()
    };

    // One table for the stream, so that all its sections spend one budget.
    let mut schema = SchemaTable::empty();
    for (fs_idx, fs_info) in header.file_structures.iter().enumerate() {
        let mut fs = PrcFileStructure {
            uuid: fs_info.uuid,
            ..PrcFileStructure::default()
        };
        let spans = structure_spans.get(fs_idx).map_or(&[][..], Vec::as_slice);

        let mut globals_span = None;
        let mut tree_span = None;
        let mut tess_span = None;
        let mut extra_span = None;
        let mut geometry_span = None;

        for &span in spans {
            match span.kind {
                SectionKind::Header => {
                    match ctx
                        .run_part(|| prc::parse_structure_header(stream, span.start, span.end))?
                    {
                        Ok(local) => {
                            fs.minimal_version_for_read = local.minimal_version_for_read;
                            fs.authoring_version = local.authoring_version;
                            fs.uncompressed_files = local
                                .uncompressed_files
                                .iter()
                                .map(|b| (b.offset, b.size))
                                .collect();
                        }
                        Err(err) => {
                            let reason = err.to_string();
                            let extent = span_view(stream, span).unwrap_or(stream);
                            let part = Part::new("prc", "section", extent, [ArenaClass::Model])
                                .named(format!("file-structure[{fs_idx}]/header"))
                                .digest_only();
                            given_up.push(ctx.give_up_part(part, Cause::Unreadable, err)?);
                            model.sections.push(SectionReadReport::failed(
                                Some(fs_idx),
                                "header",
                                reason,
                            ));
                        }
                    }
                }
                SectionKind::Globals if span.len() > 0 => globals_span = Some(span),
                SectionKind::Tree if span.len() > 0 => tree_span = Some(span),
                SectionKind::Tessellation if span.len() > 0 => tess_span = Some(span),
                SectionKind::ExtraGeometry if span.len() > 0 => extra_span = Some(span),
                SectionKind::Geometry if span.len() > 0 => geometry_span = Some(span),
                _ => {}
            }
        }

        // The structure header states the version its sections were written with.
        let version = if fs.authoring_version > 0 {
            fs.authoring_version
        } else {
            header.authoring_version
        };
        // The globals section defines the schema the later sections use.
        schema.clear();
        let mut section_out = SectionOut {
            reports: &mut model.sections,
            given_up,
        };
        if let Some(span) = globals_span {
            let bytes = span_view(stream, span);
            if let Some(globals) = read_section(
                ctx,
                bytes,
                Some(fs_idx),
                "globals",
                &mut section_out,
                |reader| {
                    let mut rctx = common::ReadCtx::new(version, &mut schema, ctx);
                    Ok((globals::read_globals(reader, &mut rctx)?, None))
                },
            )? {
                fs.schema_entries = schema.len();
                fs.globals = Some(globals);
            }
        }
        if let Some(span) = tree_span {
            fs.tree = read_section(
                ctx,
                span_view(stream, span),
                Some(fs_idx),
                "tree",
                &mut section_out,
                |reader| {
                    let mut rctx = common::ReadCtx::new(version, &mut schema, ctx);
                    Ok((tree::read_tree(reader, &mut rctx)?, None))
                },
            )?;
        }
        if let Some(span) = tess_span {
            fs.tessellation = read_section(
                ctx,
                span_view(stream, span),
                Some(fs_idx),
                "tessellation",
                &mut section_out,
                |reader| {
                    let mut rctx = common::ReadCtx::new(version, &mut schema, ctx);
                    let parsed = tess::read_file_structure_tessellation(reader, &mut rctx)?;
                    let unread = parsed
                        .unread
                        .as_ref()
                        .map(|u| format!("{} entries unread: {}", u.count, u.error));
                    Ok((parsed, unread))
                },
            )?;
        }
        if let Some(span) = geometry_span {
            fs.geometry = read_section(
                ctx,
                span_view(stream, span),
                Some(fs_idx),
                "geometry",
                &mut section_out,
                |reader| {
                    let mut rctx = common::ReadCtx::new(version, &mut schema, ctx);
                    let parsed = geom::read_geometry(reader, &mut rctx)?;
                    let partial = parsed.partial_stop.clone();
                    Ok((parsed, partial))
                },
            )?;
        }
        if let Some(span) = extra_span {
            fs.extra_geometry = read_section(
                ctx,
                span_view(stream, span),
                Some(fs_idx),
                "extra-geometry",
                &mut section_out,
                |reader| {
                    let mut rctx = common::ReadCtx::new(version, &mut schema, ctx);
                    Ok((
                        extra_geometry::read_extra_geometry(reader, &mut rctx)?,
                        None,
                    ))
                },
            )?;
        }

        model.file_structures.push(fs);
    }

    schema.clear();
    let model_file = prc::model_file_span(header, stream.window().len())
        .ok()
        .and_then(|(start, end)| prc::relative_child(stream, start, end));
    let mut section_out = SectionOut {
        reports: &mut model.sections,
        given_up,
    };
    if let Some(parsed) = read_section(
        ctx,
        model_file,
        None,
        "model-file",
        &mut section_out,
        |reader| {
            let mut rctx = common::ReadCtx::new(header.authoring_version, &mut schema, ctx);
            Ok((
                model_file::read_model_file(reader, &mut rctx, header.file_structures.len())?,
                None,
            ))
        },
    )? {
        model.model_file_schema_entries = schema.len();
        model.model_file = Some(parsed);
    }

    Ok(model)
}

struct SectionOut<'a> {
    reports: &'a mut Vec<SectionReadReport>,
    given_up: &'a mut Vec<GivenUpPart>,
}

fn span_view(stream: View<'_>, span: SectionSpan) -> Option<View<'_>> {
    prc::relative_child(stream, span.start, span.end)
}

/// Inflates one compressed section, runs `parse` over its bits and records how
/// far the reader got.
///
/// `parse` returns the section value together with a note when it left a known
/// part of the section unread. Both inflation and parsing run inside
/// [`DecodeContext::run_part`] so a Part-scoped refusal or damaged section
/// never fuses or aborts the whole file; Session-scoped limits and I/O errors
/// propagate.
fn read_section<T>(
    ctx: &DecodeContext<'_>,
    compressed: Option<View<'_>>,
    file_structure: Option<usize>,
    section: &'static str,
    out: &mut SectionOut<'_>,
    parse: impl FnOnce(&mut BitReader<'_>) -> Result<(T, Option<String>), BitError>,
) -> Result<Option<T>, CodecError> {
    let section_label = file_structure.map_or_else(
        || section.to_owned(),
        |idx| format!("file-structure[{idx}]/{section}"),
    );
    let Some(compressed) = compressed else {
        out.reports.push(SectionReadReport::failed(
            file_structure,
            section,
            "section span lies outside the stream".to_owned(),
        ));
        return Ok(None);
    };
    let expanded =
        match ctx.run_part(|| inflate_zlib_member(ctx, compressed, ExpandSpec::Unknown))? {
            Ok((expanded, _)) => expanded,
            Err(err) => {
                let reason = err.to_string();
                let part = Part::new("prc", "section", compressed, [ArenaClass::Model])
                    .named(section_label)
                    .digest_only();
                out.given_up
                    .push(ctx.give_up_part(part, Cause::Unreadable, err)?);
                out.reports.push(SectionReadReport::failed(
                    file_structure,
                    section,
                    format!("zlib: {reason}"),
                ));
                return Ok(None);
            }
        };
    let mut reader = BitReader::new(expanded.window());
    let parsed = ctx.run_part(|| match parse(&mut reader) {
        Ok(ok) => Ok(Ok(ok)),
        Err(BitError::Limit(limit)) => Err(limit),
        Err(err) => Ok(Err(err)),
    })?;
    let (value, error) = match parsed {
        Ok(Ok((value, note))) => (Some(value), note),
        Ok(Err(err)) => (None, Some(err.to_string())),
        Err(err) => {
            let reason = err.to_string();
            let part = Part::new("prc", "section", compressed, [ArenaClass::Model])
                .named(section_label)
                .digest_only();
            out.given_up
                .push(ctx.give_up_part(part, Cause::Unreadable, err)?);
            (None, Some(reason))
        }
    };
    out.reports.push(SectionReadReport {
        file_structure,
        section,
        total_bits: reader.total_bits(),
        consumed_bits: reader.bit_pos(),
        trailing_nonzero_bits: reader.trailing_nonzero_bits(),
        error,
    });
    Ok(value)
}
