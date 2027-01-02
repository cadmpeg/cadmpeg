// SPDX-License-Identifier: Apache-2.0
//! Decoding for ISO 14739-1 PRC streams and 3D PDF containers into
//! [`cadmpeg_ir::CadIr`] through the typed bitstream readers in [`crate::read`].
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::{CadIr, SourceFidelity, SourceMeta};

use crate::bodies::BodySlot;
use crate::container::{self, insert_attribute, OpenedPrcStream};
use crate::dialect::{self, PrcDialect};
use crate::looks::{self, ExactBody, StreamSource};
use crate::loss::PrcLossCode;
use crate::meshes;
use crate::model::common::{AttributeTitle, AttributeValue};
use crate::model::PrcStreamModel;
use crate::notes;
use crate::prc::{self, SectionKind};
use crate::product::{self, Lowered, ProductTree, ViewNode};
use crate::read;
use crate::views::{self, ExternalPdfView, ViewSource};

const INTERNAL_VERSION_ATTR: &str = "__PRC_RESERVED_ATTRIBUTE_PRCInternalVersion";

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
    let mut given_up = std::mem::take(&mut opened.given_up);

    let mut has_any_model_section = false;
    let mut totals = Totals::default();
    let mut picture_bytes = 0usize;
    let mut trees: Vec<(Option<(u32, u32)>, ProductTree)> = Vec::new();
    // Each PDF view with the object of the stream that it shows.
    let mut pdf_views: Vec<(Option<(u32, u32)>, ExternalPdfView)> = opened
        .views()
        .iter()
        .map(|view| {
            let external = ExternalPdfView {
                object_id: view.object_id,
                name: view.display_name().map(str::to_owned),
                is_default: view.is_default,
                camera: view.to_view_camera(),
                section: view.to_view_section(),
                node_override_count: view.nodes.len(),
            };
            (view.stream_object_id, external)
        })
        .collect();

    for (stream_idx, stream) in opened.streams.iter().enumerate() {
        add(
            &mut totals.uncompressed_files,
            stream.header.uncompressed_files.len(),
        )?;
        if stream_idx == 0 {
            record_primary_stream_header(stream, &mut attributes, &mut declared);
        }
        has_any_model_section |= stream.structure_spans.iter().flatten().any(|span| {
            span.len() > 0
                && matches!(
                    span.kind,
                    SectionKind::Tree | SectionKind::Tessellation | SectionKind::Geometry
                )
        });

        if !holds_model {
            continue;
        }

        let model = match ctx.run_part(|| {
            read::read_stream(
                ctx,
                stream.view,
                &stream.header,
                &stream.structure_spans,
                &mut given_up,
            )
        })? {
            Ok(model) => model,
            Err(error) => {
                let reason = error.to_string();
                let part = Part::new("prc", "stream", stream.view, [ArenaClass::Model])
                    .named(format!("prc-stream[{stream_idx}]"))
                    .digest_only();
                given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                losses.push(PrcLossCode::SectionUnreadable.note(format!(
                    "PRC stream[{stream_idx}] failed to decode: {reason}"
                )));
                continue;
            }
        };
        record_sections(&model, stream_idx, &mut totals, &mut losses)?;
        record_first_globals(&model, stream_idx, &mut attributes);

        // One length unit holds for every coordinate of the stream.
        let unit_mm = product::stream_unit_mm(&model, stream_idx, &mut losses);
        let exact = lower_exact_bodies(ctx, &mut ir, stream_idx, &model, unit_mm, &mut losses)?;
        add(&mut totals.exact_bodies, exact.bodies.len())?;
        let meshes =
            meshes::lower_stream_meshes(ctx, &mut ir, stream_idx, &model, unit_mm, &mut losses)?;
        let tessellations: BTreeSet<_> = meshes.meshes.keys().cloned().collect();
        let tree = product::lower_stream_tree(
            ctx,
            &mut ir,
            stream_idx,
            &model,
            unit_mm,
            Lowered {
                bodies: &exact.bodies,
                tessellations: &tessellations,
                wires: &meshes.wires,
            },
            &mut losses,
        )?;
        let unshown = product::attach_meshes(ctx, &mut ir, &tree, meshes.meshes)?;
        ir.model.tessellations.extend(unshown);
        looks::apply(
            ctx,
            &mut ir,
            &StreamSource {
                stream: stream_idx,
                view: stream.view,
                spans: &stream.structure_spans,
                model: &model,
            },
            &tree,
            &exact.faces,
            &mut picture_bytes,
            &mut losses,
        )?;
        product::add_layers(ctx, &mut ir, stream_idx, &tree)?;
        // Views come first: each markup records the views that show it. A PDF
        // view takes the unit of the stream it shows. A view that names no
        // stream shows the first one.
        let (shown, others): (Vec<_>, Vec<_>) = std::mem::take(&mut pdf_views)
            .into_iter()
            .partition(|(shows, _)| {
                shows.map_or(stream_idx == 0, |id| stream.object_id == Some(id))
            });
        pdf_views = others;
        views::lower_views(
            ctx,
            &ViewSource {
                stream: stream_idx,
                model: &model,
                mm_per_unit: unit_mm,
                occurrence_definitions: &tree.occurrence_definitions,
                pdf_views: &shown.into_iter().map(|(_, view)| view).collect::<Vec<_>>(),
            },
            &mut ir,
            &mut losses,
        )?;
        notes::lower_notes(ctx, stream_idx, &model, &tree, &mut ir, &mut losses)?;

        if stream_idx == 0 {
            for (key, value) in &tree.producer {
                insert_attribute(&mut attributes, key.clone(), value.clone());
            }
            if let Some(mf) = &model.model_file {
                record_model_file_attributes(mf, model.model_file_schema_entries, &mut attributes);
            }
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("prc.unit_mm"),
                unit_mm.to_string(),
            );
        }
        trees.push((stream.object_id, tree));
    }

    totals.record(&mut attributes);

    if holds_model {
        product::join_stream_roots(&mut ir, trees.len())?;
        // Views of a stream that was not read keep the lengths as written.
        if !pdf_views.is_empty() {
            let no_model = PrcStreamModel::default();
            views::lower_views(
                ctx,
                &ViewSource {
                    stream: 0,
                    model: &no_model,
                    mm_per_unit: 1.0,
                    occurrence_definitions: &BTreeMap::new(),
                    pdf_views: &pdf_views
                        .into_iter()
                        .map(|(_, view)| view)
                        .collect::<Vec<_>>(),
                },
                &mut ir,
                &mut losses,
            )?;
        }
        product::complete_root(&mut ir, &mut losses)?;
        show_default_view(&opened, &mut ir, &mut trees, &mut losses);
        if let Some(note) = opened
            .pdf
            .as_ref()
            .and_then(cadmpeg_pdf::PdfExtraction::graphic_annotation_note)
        {
            losses.push(PrcLossCode::PmiSemanticsUnavailable.note(note));
        }
        losses.extend(
            opened
                .pdf
                .iter()
                .flat_map(cadmpeg_pdf::PdfExtraction::attachment_notes)
                .map(|note| PrcLossCode::PdfAttachmentNotDecoded.note(note)),
        );
    } else if has_any_model_section || !opened.views().is_empty() {
        body.source_holds(ArenaClass::Model);
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(opened.dialect, declared),
        attributes,
    ));
    let mut source_fidelity = SourceFidelity::for_root(root);
    GivenUpPart::commit_all(given_up, ctx, &mut ir, &mut source_fidelity, &mut losses)?;
    body.losses.extend(losses);
    body.transfer = DecodeTransfer::at(ctx.depth(), ir.has_transferred_geometry());
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn record_model_file_attributes(
    mf: &crate::model::tree::ModelFileData,
    schema_len: usize,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    if schema_len > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.model_file_schema_entries"),
            schema_len.to_string(),
        );
    }
    if !mf.base.name.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.model_name"),
            mf.base.name.clone(),
        );
    }
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("prc.unit_from_cad_file"),
        mf.units_from_cad_file.to_string(),
    );
    if !mf.root_product_occurrences.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.root_occurrence_count"),
            mf.root_product_occurrences.len().to_string(),
        );
    }
    for attr in &mf.base.attributes {
        if matches!(&attr.title, AttributeTitle::Text(s) if s == INTERNAL_VERSION_ATTR) {
            if let Some(pair) = attr.pairs.first() {
                if let AttributeValue::Int(ver) = pair.value {
                    insert_attribute(
                        attributes,
                        cadmpeg_core::nonblank_const!("prc.internal_version"),
                        ver.to_string(),
                    );
                }
            }
        }
    }
}

/// Counts over all streams that the source metadata states.
#[derive(Default)]
struct Totals {
    uncompressed_files: usize,
    parts: usize,
    occurrences: usize,
    exact_bodies: usize,
    sections: usize,
    clean_sections: usize,
    unread_sections: usize,
}

impl Totals {
    fn record(&self, attributes: &mut BTreeMap<NonBlankString, String>) {
        for (key, value) in [
            (
                cadmpeg_core::nonblank_const!("prc.uncompressed_file_count"),
                self.uncompressed_files,
            ),
            (cadmpeg_core::nonblank_const!("prc.part_count"), self.parts),
            (
                cadmpeg_core::nonblank_const!("prc.occurrence_count"),
                self.occurrences,
            ),
            (
                cadmpeg_core::nonblank_const!("prc.exact_body_count"),
                self.exact_bodies,
            ),
            (
                cadmpeg_core::nonblank_const!("prc.section_total_count"),
                self.sections,
            ),
            (
                cadmpeg_core::nonblank_const!("prc.section_clean_eof_count"),
                self.clean_sections,
            ),
        ] {
            if value > 0 {
                insert_attribute(attributes, key, value.to_string());
            }
        }
        if self.sections > 0 {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("prc.section_unread_count"),
                self.unread_sections.to_string(),
            );
        }
    }
}

fn add(total: &mut usize, count: usize) -> Result<(), CodecError> {
    *total = total
        .checked_add(count)
        .ok_or_else(|| CodecError::malformed("PRC count overflow"))?;
    Ok(())
}

/// Counts the sections and records of one stream and reports each section that
/// was not read to its last bit.
fn record_sections(
    model: &PrcStreamModel,
    stream_idx: usize,
    totals: &mut Totals,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    for report in &model.sections {
        add(&mut totals.sections, 1)?;
        if report.is_clean_eof() {
            add(&mut totals.clean_sections, 1)?;
            continue;
        }
        add(&mut totals.unread_sections, 1)?;
        let owner = report.file_structure.map_or_else(
            || "model-file".to_owned(),
            |i| format!("file-structure[{i}]"),
        );
        let detail = report.error.as_deref().map_or_else(
            || {
                format!(
                    "{} trailing non-zero bits ({}/{})",
                    report.trailing_nonzero_bits, report.consumed_bits, report.total_bits
                )
            },
            ToOwned::to_owned,
        );
        losses.push(PrcLossCode::SectionUnreadable.note(format!(
            "PRC stream[{stream_idx}] {owner}/{} incomplete: {detail}",
            report.section
        )));
    }
    for structure in &model.file_structures {
        add(
            &mut totals.uncompressed_files,
            structure.uncompressed_files.len(),
        )?;
        if let Some(tree) = &structure.tree {
            add(&mut totals.parts, tree.parts.len())?;
            add(&mut totals.occurrences, tree.products.len())?;
        }
    }
    Ok(())
}

/// The bodies of the geometry sections of one stream.
struct ExactBodies {
    bodies: BTreeSet<BodyId>,
    /// Face count of every body, by file structure, context, and body.
    faces: BTreeMap<(usize, usize, usize), ExactBody>,
}

fn lower_exact_bodies(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    stream_idx: usize,
    model: &PrcStreamModel,
    unit_mm: f64,
    losses: &mut Vec<LossNote>,
) -> Result<ExactBodies, CodecError> {
    let mut exact = ExactBodies {
        bodies: BTreeSet::new(),
        faces: BTreeMap::new(),
    };
    for (fs_idx, fs) in model.file_structures.iter().enumerate() {
        let Some(geometry) = &fs.geometry else {
            continue;
        };
        for (context, topo) in geometry.contexts.iter().enumerate() {
            for body in 0..topo.bodies.len() {
                let (id, faces) = crate::bodies::lower_context_body(
                    ctx,
                    BodySlot {
                        stream: stream_idx,
                        file_structure: fs_idx,
                        context,
                        body,
                    },
                    unit_mm,
                    topo,
                    &mut ir.geometry,
                    losses,
                )?;
                exact.bodies.extend(id);
                exact
                    .faces
                    .insert((fs_idx, context, body), ExactBody { faces });
            }
        }
    }
    Ok(exact)
}

fn record_first_globals(
    model: &PrcStreamModel,
    stream_idx: usize,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    let Some(fs) = model.file_structures.first().filter(|_| stream_idx == 0) else {
        return;
    };
    if fs.schema_entries != 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.globals_schema_entries"),
            fs.schema_entries.to_string(),
        );
    }
    if let Some(g) = &fs.globals {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.globals_ref_count"),
            g.referenced_file_structures.len().to_string(),
        );
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.tessellation_chord_height_ratio"),
            g.tessellation_chord_height_ratio.to_string(),
        );
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("prc.tessellation_angle_degree"),
            g.tessellation_angle_degree.to_string(),
        );
    }
}

/// Applies the node visibility of each stream's default PDF view to its tree.
fn show_default_view(
    opened: &container::OpenedDocument<'_>,
    ir: &mut CadIr,
    trees: &mut [(Option<(u32, u32)>, ProductTree)],
    losses: &mut Vec<LossNote>,
) {
    let Some(pdf) = &opened.pdf else {
        return;
    };
    let single = trees.len() == 1;
    for (stream, tree) in trees {
        let default = pdf
            .annotations
            .iter()
            .filter(|annotation| annotation.stream_ref == *stream)
            .find_map(|annotation| annotation.default_view_ref);
        let view = pdf.views.iter().find(|view| match default {
            Some(object) => view.object_id == object,
            None => single && view.is_default,
        });
        let Some(view) = view else {
            continue;
        };
        let nodes: Vec<ViewNode<'_>> = view
            .nodes
            .iter()
            .filter_map(|node| {
                Some(ViewNode {
                    name: node.node_name.as_deref()?,
                    visible: node.visible?,
                })
            })
            .collect();
        product::apply_view_nodes(ir, tree, nodes, losses);
    }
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
    if let Some(pdf_header) = opened.pdf_header() {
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

#[cfg(test)]
mod tests;
