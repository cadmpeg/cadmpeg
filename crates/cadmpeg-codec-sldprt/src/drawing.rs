// SPDX-License-Identifier: Apache-2.0
//! Decoding of `SolidWorks` `.slddrw` drawing documents.
//!
//! A `.slddrw` drawing uses the same outer container (native raw-DEFLATE block
//! envelope or OLE2 compound file) as `.sldprt` and `.sldasm`. It carries no
//! part B-rep Parasolid stream; instead it stores `DWG/DWG_HEADER`,
//! `SheetPreviews/SheetNames`, `Images/Sheet_<n>` PNG sheet previews, and
//! `Contents/Definition` containing `moDrawing_c`, `moDrSheet`,
//! `moDrTemplate`, view records, and referenced model paths.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, DecodeDepth, View};
use cadmpeg_core::error::readable;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::drawings::{
    Drawing, DrawingDefinition, DrawingSet, SetSheet, Sheet, SheetSize, Template,
};
use cadmpeg_ir::ids::DrawingId;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::SourceMeta;

use crate::container::{normalized_section_name, ContainerScan, Section};
use crate::design_read::DesignRead;
use crate::dialect::LayerClassification;
use crate::framed_string;
use crate::loss::{named, SldprtLossCode};
use crate::metadata::saved_properties::xml::property_children;
use cadmpeg_core::mfc_string;
use cadmpeg_ir::assets::{Asset, AssetContent, AssetData, AssetId};
use cadmpeg_ir::codec::DecodeBody;

const SHEET_NAMES_SECTION: &str = "sheetpreviews/sheetnames";
const DEFINITION_SECTION: &str = "contents/definition";
const HEADER2_SECTION: &str = "header2";
const CUSTOM_XML_SECTION: &str = "docprops/custom.xml";
const CORE_XML_SECTION: &str = "docprops/core.xml";
const APP_XML_SECTION: &str = "docprops/app.xml";
const SHEET_IMAGE_PREFIX: &str = "images/sheet_";

const SHEET_SIZE_TRAILER: &[u8] = &[0x00, 0x00, 0x00, 0x00, 0x00];
use cadmpeg_ir::assets::PNG_MAGIC;
const METRES_TO_MILLIMETRES: f64 = 1000.0;
const MIN_SHEET_METRES: f64 = 0.001;
// resource-cap: MAX_SHEET_METRES = N
const MAX_SHEET_METRES: f64 = 100.0;
// resource-cap: MAX_SHEET_NAMES = 2
const MAX_SHEET_NAMES: u16 = 4096;

const VIEW_CLASS_NAMES: &[&str] = &[
    "moAbsoluteView",
    "moUnfoldedView",
    "moDetailView",
    "moSectionView",
    "moProjectedView",
    "moRelativeView",
    "moBreakView",
];

pub(crate) fn container_notes(scan: &ContainerScan<'_>) -> Vec<String> {
    let mut notes = Vec::new();
    let version = scan
        .version
        .map_or_else(|| "none".to_owned(), |word| format!("0x{word:08x}"));
    notes.push(format!(
        "outer version word: {version}; {} CRC-validated block(s), {} tail-directory \
         entry/entries, {} cache-cell(s), {} compound stream(s)",
        scan.blocks.len(),
        scan.directory.len(),
        scan.cache_cells.len(),
        scan.compound_streams.len()
    ));
    let sheet_count = find_section(scan, SHEET_NAMES_SECTION)
        .and_then(|s| parse_sheet_names_bytes(s.payload()))
        .map_or(0, |names| names.names.len());
    notes.push(format!(
        "SolidWorks drawing document (.slddrw): {sheet_count} named sheet(s)"
    ));
    notes.push(
        "drawing sheets, sheet previews, document metadata, and external model references are \
         decoded; 2D view geometry and annotations remain untransferred"
            .to_owned(),
    );
    notes
}

fn find_section<'a>(scan: &'a ContainerScan<'_>, target: &str) -> Option<Section<'a>> {
    scan.sections().find(|section| {
        section
            .name()
            .is_some_and(|name| normalized_section_name(name) == target)
    })
}

#[derive(Debug, Default, PartialEq, Eq)]
struct SheetNames {
    names: Vec<String>,
    active_index: Option<u32>,
}

fn parse_sheet_names_bytes(bytes: &[u8]) -> Option<SheetNames> {
    let mut view = View::over_retained(bytes);
    let count = view.u16_le()?;
    if count > MAX_SHEET_NAMES {
        return None;
    }
    let mut names = Vec::with_capacity(usize::from(count).min(64));
    for _ in 0..count {
        let (text, next) = framed_string::text_at(bytes, view.position())?;
        view.seek(next)?;
        names.push(text);
    }
    let active_index = view.u32_le().filter(|&idx| idx < u32::from(count));
    Some(SheetNames {
        names,
        active_index,
    })
}

#[derive(Debug, Clone, PartialEq)]
struct SheetSizeRecord {
    width_mm: f64,
    height_mm: f64,
    label: String,
}

#[derive(Debug, Default, PartialEq)]
struct DefinitionSummary {
    sheet_sizes: Vec<(f64, f64)>,
    templates: Vec<SheetSizeRecord>,
    view_count: usize,
}

fn positive_sheet_size(width_mm: f64, height_mm: f64) -> Option<SheetSize> {
    let width = PositiveLength::new(width_mm)?;
    let height = PositiveLength::new(height_mm)?;
    Some(SheetSize { width, height })
}

fn scan_definition_summary(bytes: &[u8]) -> DefinitionSummary {
    let mut summary = DefinitionSummary::default();
    let mut seen_templates = BTreeSet::new();

    for offset in memchr::memmem::find_iter(bytes, mfc_string::MARKER.as_slice()) {
        // Expect `01 <u16> 00 00 00 00 00` immediately before the framed string,
        // preceded by `height_m: f64 LE`, `width_m: f64 LE`.
        let Some(record_head) = offset.checked_sub(8) else {
            continue;
        };
        let Some(size_start) = record_head.checked_sub(16) else {
            continue;
        };
        let Some(head) = bytes.get(record_head..offset) else {
            continue;
        };
        if head.first() != Some(&0x01) || head.get(3..8) != Some(SHEET_SIZE_TRAILER) {
            continue;
        }
        let Some((label, _)) = framed_string::text_at(bytes, offset) else {
            continue;
        };
        let lower = label.to_ascii_lowercase();
        let is_sheet_marker = lower == "*.drt";
        let is_template_path = lower.ends_with(".slddrt");
        if !is_sheet_marker && !is_template_path {
            continue;
        }
        let (Some(height_m), Some(width_m)) = (
            View::f64_le_at(bytes, size_start),
            size_start
                .checked_add(8)
                .and_then(|at| View::f64_le_at(bytes, at)),
        ) else {
            continue;
        };
        if !height_m.is_finite()
            || !width_m.is_finite()
            || !(MIN_SHEET_METRES..=MAX_SHEET_METRES).contains(&height_m)
            || !(MIN_SHEET_METRES..=MAX_SHEET_METRES).contains(&width_m)
        {
            continue;
        }
        let width_mm = width_m * METRES_TO_MILLIMETRES;
        let height_mm = height_m * METRES_TO_MILLIMETRES;
        if is_sheet_marker {
            summary.sheet_sizes.push((width_mm, height_mm));
        } else if seen_templates.insert(lower) {
            summary.templates.push(SheetSizeRecord {
                width_mm,
                height_mm,
                label,
            });
        }
    }

    summary.view_count = count_view_declarations(bytes);
    summary
}

fn count_view_declarations(bytes: &[u8]) -> usize {
    let mut count = 0_usize;
    for pos in memchr::memmem::find_iter(bytes, &[0xff, 0xff]) {
        let Some(len) = pos.checked_add(4).and_then(|at| View::u16_le_at(bytes, at)) else {
            continue;
        };
        let Some(start) = pos.checked_add(6) else {
            continue;
        };
        let Some(end) = start.checked_add(usize::from(len)) else {
            continue;
        };
        let Some(raw) = bytes.get(start..end) else {
            continue;
        };
        if let Ok(name) = std::str::from_utf8(raw) {
            if VIEW_CLASS_NAMES.contains(&name) {
                if let Some(next) = count.checked_add(1) {
                    count = next;
                }
            }
        }
    }
    count
}

fn parse_format_size_mm(text: &str) -> Option<(f64, f64)> {
    let (left, right) = text.trim().split_once('*')?;
    let a = left.trim().strip_suffix("mm")?.trim().parse::<f64>().ok()?;
    let b = right
        .trim()
        .strip_suffix("mm")?
        .trim()
        .parse::<f64>()
        .ok()?;
    if !a.is_finite() || !b.is_finite() || a <= 0.0 || b <= 0.0 {
        return None;
    }
    Some((a, b))
}

fn extract_format_size_from_custom_xml(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<(f64, f64)>, CodecError> {
    let Some(section) = find_section(scan, CUSTOM_XML_SECTION) else {
        return Ok(None);
    };
    let Some(decoded) = crate::container::xml_text_checked(section.payload()) else {
        return Ok(None);
    };
    if decoded.utf16_damaged {
        losses.push(crate::container::utf16_damage_note(
            section.source_stream().as_str(),
        ));
    }
    let Some(doc) = readable(ctx.parse_xml(decoded.text.as_ref(), "SLDDRW custom.xml"))? else {
        return Ok(None);
    };
    for node in doc.descendants().filter(roxmltree::Node::is_element) {
        if node.tag_name().name() == "property" && node.attribute("name") == Some("SWFormatSize") {
            let (typed, _) = property_children(node);
            let value = typed.unwrap_or(node).text();
            if let Some(size) = value.and_then(parse_format_size_mm) {
                return Ok(Some(size));
            }
        }
    }
    Ok(None)
}

fn add_doc_props_xml(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    section_name: &str,
    fields: &[(&str, NonBlankString)],
    attributes: &mut BTreeMap<NonBlankString, String>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(section) = find_section(scan, section_name) else {
        return Ok(());
    };
    let Some(decoded) = crate::container::xml_text_checked(section.payload()) else {
        return Ok(());
    };
    if decoded.utf16_damaged {
        losses.push(crate::container::utf16_damage_note(
            section.source_stream().as_str(),
        ));
    }
    let Some(doc) = readable(ctx.parse_xml(decoded.text.as_ref(), "SLDDRW docProps XML"))? else {
        return Ok(());
    };
    for node in doc.descendants().filter(roxmltree::Node::is_element) {
        let local = node.tag_name().name();
        let Some((_, key)) = fields.iter().find(|(tag, _)| *tag == local) else {
            continue;
        };
        let Some(value) = node.text().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if cadmpeg_core::text::insert_attribute_text(attributes, key.clone(), value) {
            losses.push(SldprtLossCode::HeaderControlsOmitted.note(format!(
                "Source attribute {key} contained control characters that were omitted."
            )));
        }
    }
    Ok(())
}

fn referenced_model_paths(scan: &ContainerScan<'_>) -> Vec<String> {
    let from_section = |target: &str| {
        find_section(scan, target)
            .map(|section| collect_model_paths(section.payload()))
            .unwrap_or_default()
    };
    let paths = from_section(HEADER2_SECTION);
    if paths.is_empty() {
        from_section(DEFINITION_SECTION)
    } else {
        paths
    }
}

fn collect_model_paths(bytes: &[u8]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for pos in memchr::memmem::find_iter(bytes, mfc_string::MARKER.as_slice()) {
        let Some((text, _)) = framed_string::text_at(bytes, pos) else {
            continue;
        };
        let trimmed = text.trim();
        let lower = trimmed.to_ascii_lowercase();
        if !(lower.ends_with(".sldprt") || lower.ends_with(".sldasm")) {
            continue;
        }
        if seen.insert(lower) {
            out.push(trimmed.to_owned());
        }
    }
    out
}

fn path_basename(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn collect_sheet_images<'a>(
    scan: &'a ContainerScan<'_>,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<usize, &'a [u8]> {
    let mut images = BTreeMap::new();
    for section in scan.sections() {
        let Some(name) = section.name() else {
            continue;
        };
        let normalized = normalized_section_name(name);
        let Some(rest) = normalized.strip_prefix(SHEET_IMAGE_PREFIX) else {
            continue;
        };
        let Ok(index) = rest.parse::<usize>() else {
            continue;
        };
        let payload = section.payload();
        if payload.starts_with(&PNG_MAGIC) {
            images.insert(index, payload);
        } else {
            losses.push(SldprtLossCode::DrawingSheetImageUnreadable.note(format!(
                "the preview image section {name} holds no PNG; the sheet has no preview"
            )));
        }
    }
    images
}

fn drawing_id(kind: &str, key: usize) -> DrawingId {
    let namespace = match kind {
        "set" => cadmpeg_ir::identity_namespace!("sldprt", "drawing", "set"),
        "sheet" => cadmpeg_ir::identity_namespace!("sldprt", "drawing", "sheet"),
        _ => cadmpeg_ir::identity_namespace!("sldprt", "drawing", "template"),
    };
    DrawingId::compose(&namespace, key)
}

fn asset_id(index: usize) -> AssetId {
    AssetId::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "drawing", "sheet-preview"),
        index,
    )
}

fn model_definition_id(index: usize) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "drawing", "model"),
        index,
    )
}

pub(crate) struct DrawingOutput {
    pub(crate) ir: CadIr,
    pub(crate) body: DecodeBody,
    pub(crate) given_up: Vec<GivenUpPart>,
    pub(crate) read: DesignRead,
}

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    classification: &LayerClassification,
    mut source: SourceMeta,
    root_id: ProductDefinitionId,
    mut losses: Vec<LossNote>,
) -> Result<DrawingOutput, CodecError> {
    let container_entities = scan
        .blocks
        .len()
        .checked_add(scan.compound_streams.len())
        .map(u64_from_index)
        .ok_or_else(|| CodecError::malformed("SLDDRW container entity count overflows"))?;
    ctx.charge_entities(container_entities, "admit SLDDRW container entities")?;

    let mut ir = CadIr::empty();
    ir.tolerances = cadmpeg_parasolid::precision::part_tolerances([]);

    source.attributes.insert(
        cadmpeg_core::nonblank_literal!("sw_document_kind"),
        "drawing".to_owned(),
    );
    add_doc_props_xml(
        ctx,
        scan,
        CORE_XML_SECTION,
        &[
            (
                "lastModifiedBy",
                cadmpeg_core::nonblank_literal!("sw_last_modified_by"),
            ),
            (
                "created",
                cadmpeg_core::nonblank_literal!("sw_created_date"),
            ),
            (
                "modified",
                cadmpeg_core::nonblank_literal!("sw_modified_date"),
            ),
        ],
        &mut source.attributes,
        &mut losses,
    )?;
    add_doc_props_xml(
        ctx,
        scan,
        APP_XML_SECTION,
        &[
            (
                "Application",
                cadmpeg_core::nonblank_literal!("sw_application"),
            ),
            (
                "AppVersion",
                cadmpeg_core::nonblank_literal!("sw_app_version"),
            ),
            ("Company", cadmpeg_core::nonblank_literal!("sw_company")),
        ],
        &mut source.attributes,
        &mut losses,
    )?;

    let given_up: Vec<GivenUpPart> = scan.given_up.clone();
    for deviation in &scan.noncanonical {
        losses.push(SldprtLossCode::ContainerNoncanonical.note(deviation.clone()));
    }
    for section in &scan.solidworks.utf16_damaged {
        losses.push(crate::container::utf16_damage_note(section));
    }
    classification.append_losses(&mut losses);

    if ctx.container_only() {
        ir.source = Some(source);
        let mut body = DecodeBody::new(DecodeTransfer::ContainerOnly {});
        body.coverage = crate::archive::coverage(scan, ctx)?;
        body.losses = losses;
        body.notes = container_notes(scan);
        return Ok(DrawingOutput {
            ir,
            body,
            given_up,
            read: DesignRead::default(),
        });
    }

    let sheet_names = find_section(scan, SHEET_NAMES_SECTION)
        .and_then(|section| parse_sheet_names_bytes(section.payload()))
        .unwrap_or_default();
    let definition = find_section(scan, DEFINITION_SECTION)
        .map(|section| scan_definition_summary(section.payload()))
        .unwrap_or_default();
    let fallback_size = extract_format_size_from_custom_xml(ctx, scan, &mut losses)?;
    let sheet_images = collect_sheet_images(scan, &mut losses);
    let model_paths = referenced_model_paths(scan);

    let sheet_count = sheet_names
        .names
        .len()
        .max(definition.sheet_sizes.len())
        .max(sheet_images.len());

    source.attributes.insert(
        cadmpeg_core::nonblank_literal!("sw_sheet_count"),
        sheet_count.to_string(),
    );
    if let Some(active) = sheet_names.active_index {
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("sw_active_sheet_index"),
            active.to_string(),
        );
    }
    source.attributes.insert(
        cadmpeg_core::nonblank_literal!("sw_drawing_view_count"),
        definition.view_count.to_string(),
    );
    ir.source = Some(source);

    let mut template_ids = Vec::new();
    for (idx, template_rec) in definition.templates.iter().enumerate() {
        ctx.charge_entities(1, "admit SLDDRW template")?;
        let id = drawing_id("template", idx);
        let mut drawing = Drawing::new(
            id.clone(),
            DrawingDefinition::Template(Template {
                size: positive_sheet_size(template_rec.width_mm, template_rec.height_mm),
                ..Template::new()
            }),
        );
        drawing.name = Some(path_basename(&template_rec.label).to_owned());
        let sized = matches!(
            &drawing.definition,
            DrawingDefinition::Template(template) if template.size.is_some()
        );
        template_ids.push((id, sized));
        ir.model.drawings.push(drawing);
    }

    let mut sheet_refs = Vec::with_capacity(sheet_count);
    let mut unsized_sheets = Vec::new();
    for idx in 0..sheet_count {
        ctx.charge_entities(1, "admit SLDDRW sheet")?;
        let one_based = idx
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("SLDDRW sheet index overflows"))?;
        let name = sheet_names
            .names
            .get(idx)
            .cloned()
            .unwrap_or_else(|| format!("Sheet{one_based}"));
        let measured_size = definition
            .sheet_sizes
            .get(idx)
            .copied()
            .or(fallback_size)
            .and_then(|(w, h)| positive_sheet_size(w, h));

        let linked_template = if template_ids.len() == 1 {
            template_ids.first().cloned()
        } else {
            None
        };
        // Per `drawings.size-of-sheet-and-template`, a sheet referencing a
        // template that already states a size must leave its own `size` empty.
        let (template, size) = match linked_template {
            Some((template_id, true)) => (Some(template_id), None),
            Some((template_id, false)) => (Some(template_id), measured_size),
            None => (None, measured_size),
        };
        if template.is_none() && size.is_none() {
            unsized_sheets.push(name.clone());
        }

        let mut assets = Vec::new();
        if let Some(png) = sheet_images.get(&idx) {
            ctx.retain_bytes(u64_from_index(png.len()), "retain SLDDRW sheet preview")?;
            if let Some(data) = AssetData::new((*png).to_vec()) {
                let id = asset_id(idx);
                ir.model.assets.push(Asset {
                    name: NonBlankString::new(format!("Sheet_{idx}.png")),
                    media_type: Some(cadmpeg_core::nonblank_literal!("image/png")),
                    ..Asset::new(id.clone(), AssetContent::Embedded { data })
                });
                assets.push(id);
            }
        }

        let id = drawing_id("sheet", idx);
        let mut drawing = Drawing::new(
            id.clone(),
            DrawingDefinition::Sheet(Sheet {
                size,
                template,
                ..Sheet::new()
            }),
        );
        drawing.name = Some(name);
        drawing.assets = assets;
        drawing.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        ir.model.drawings.push(drawing);
        sheet_refs.push(SetSheet {
            number: NonBlankString::new(one_based.to_string()),
            ..SetSheet::new(id)
        });
    }

    if !sheet_refs.is_empty() {
        ctx.charge_entities(1, "admit SLDDRW drawing set")?;
        let set_id = drawing_id("set", 0);
        ir.model.drawings.push(Drawing::new(
            set_id,
            DrawingDefinition::Set(DrawingSet {
                drawing_type: Some(cadmpeg_core::nonblank_literal!("drawing")),
                sheets: sheet_refs,
                ..DrawingSet::new()
            }),
        ));
    }

    for (idx, path) in model_paths.iter().enumerate() {
        ctx.charge_entities(1, "admit SLDDRW referenced model")?;
        let mut definition = ProductDefinition::new(
            model_definition_id(idx),
            Storage::External(ExternalDocument::path(path)),
        );
        definition.source_name = Some(path_basename(path).to_owned());
        definition.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        ir.model.product_definitions.push(definition);
    }
    // Every non-container CADIR document with model records states a root
    // definition (`products.document-states-no-root-definition`).
    // discarded-value: only ensuring the root product definition exists in ir.model.product_definitions
    let _ = ir.state_root_definition(ctx, root_id, ExternalDocument::default())?;

    if !unsized_sheets.is_empty() {
        losses.push(SldprtLossCode::DrawingSheetSizeUnread.note(format!(
            "{} drawing sheet(s) state no readable size: {}.",
            unsized_sheets.len(),
            named(&unsized_sheets)
        )));
    }
    losses.push(SldprtLossCode::DrawingViewsNotTransferred.note(format!(
        "SolidWorks drawing document contains {} detected view declaration(s); 2D view geometry, \
         projections, dimensions, annotations, and tables are not transferred.",
        definition.view_count
    )));
    if !model_paths.is_empty() {
        losses.push(SldprtLossCode::DrawingModelsExternal.note(format!(
            "{} referenced model file(s) are external and not decoded: {}.",
            model_paths.len(),
            named(&model_paths)
        )));
    }

    ir.finalize();

    let mut body = DecodeBody::new(DecodeTransfer::at(DecodeDepth::Design, false));
    body.coverage = crate::archive::coverage(scan, ctx)?;
    body.losses = losses;
    body.notes = container_notes(scan);
    Ok(DrawingOutput {
        ir,
        body,
        given_up,
        read: DesignRead::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::container::{make_block, outer_header};
    use cadmpeg_check::validate::validate_neutral;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use std::io::Cursor;

    fn framed(text: &str) -> Vec<u8> {
        let mut out = vec![0xff, 0xfe, 0xff];
        let units: Vec<u16> = text.encode_utf16().collect();
        if units.len() < 0xff {
            out.push(u8::try_from(units.len()).expect("short string"));
        } else {
            out.push(0xff);
            out.extend_from_slice(&u16::try_from(units.len()).expect("u16 len").to_le_bytes());
        }
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out
    }

    fn sheet_names_payload(names: &[&str], active: Option<u32>) -> Vec<u8> {
        let mut out = u16::try_from(names.len())
            .expect("sheet count")
            .to_le_bytes()
            .to_vec();
        for name in names {
            out.extend(framed(name));
        }
        if let Some(active) = active {
            out.extend_from_slice(&active.to_le_bytes());
        }
        out
    }

    fn size_record(width_m: f64, height_m: f64, label: &str) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&height_m.to_le_bytes());
        out.extend_from_slice(&width_m.to_le_bytes());
        out.extend_from_slice(&[0x01, 0x20, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]);
        out.extend(framed(label));
        out
    }

    fn minimal_png() -> Vec<u8> {
        let mut out = PNG_MAGIC.to_vec();
        out.extend_from_slice(&13_u32.to_be_bytes());
        out.extend_from_slice(b"IHDR");
        out.extend_from_slice(&16_u32.to_be_bytes());
        out.extend_from_slice(&12_u32.to_be_bytes());
        out.extend_from_slice(&[8, 6, 0, 0, 0]);
        out.extend_from_slice(&0_u32.to_be_bytes());
        out
    }

    fn synthetic_slddrw() -> Vec<u8> {
        let mut bytes = outer_header();
        bytes.extend(make_block(0x01, "DWG/DWG_HEADER", &[0, 0, 2, 0]));
        bytes.extend(make_block(
            0x01,
            "SheetPreviews/SheetNames",
            &sheet_names_payload(&["Sheet1", "Sheet2"], Some(1)),
        ));
        let mut header2 = Vec::new();
        header2.extend(framed(r"C:\work\part.SLDPRT"));
        header2.extend(framed(r"C:\work\sub.SLDASM"));
        header2.extend(framed(r"C:\work\drawing.SLDDRW"));
        bytes.extend(make_block(0x01, "Header2", &header2));

        let mut defn = Vec::new();
        defn.extend_from_slice(b"\xff\xff\x01\x00\x0b\x00moDrawing_c");
        defn.extend(size_record(0.297, 0.210, "*.drt"));
        defn.extend(size_record(0.297, 0.210, "*.drt"));
        defn.extend(size_record(
            0.297,
            0.210,
            r"C:\templates\a4 - landscape.slddrt",
        ));
        defn.extend_from_slice(b"\xff\xff\x01\x00\x0e\x00moAbsoluteView");
        defn.extend_from_slice(b"\xff\xff\x01\x00\x0c\x00moDetailView");
        defn.extend_from_slice(b"\xff\xff\x01\x00\x13\x00moDetailViewLabel_c");
        bytes.extend(make_block(0x01, "Contents/Definition", &defn));

        bytes.extend(make_block(0x01, "Images/Sheet_0", &minimal_png()));
        bytes.extend(make_block(
            0x01,
            "docProps/core.xml",
            br#"<?xml version="1.0"?><cp:coreProperties xmlns:cp="u" xmlns:dc="d"><dc:lastModifiedBy>tester</dc:lastModifiedBy></cp:coreProperties>"#,
        ));
        bytes
    }

    #[test]
    fn parse_sheet_names_reads_names_and_active_index() {
        let parsed =
            parse_sheet_names_bytes(&sheet_names_payload(&["Sheet1", "Sheet2"], Some(1))).unwrap();
        assert_eq!(parsed.names, vec!["Sheet1", "Sheet2"]);
        assert_eq!(parsed.active_index, Some(1));
    }

    #[test]
    fn a_format_size_in_a_typed_property_child_is_read() {
        let mut bytes = outer_header();
        bytes.extend(make_block(
            0x01,
            "docProps/custom.xml",
            br#"<?xml version="1.0"?><Properties xmlns:vt="u"><property name="SWFormatSize"><vt:lpwstr>210mm*297mm</vt:lpwstr></property></Properties>"#,
        ));
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
        let scan = crate::container::scan(&ctx, root).unwrap();
        let size = extract_format_size_from_custom_xml(&ctx, &scan, &mut Vec::new()).unwrap();
        assert_eq!(size, Some((210.0, 297.0)));
    }

    #[test]
    fn parse_format_size_mm_accepts_metric_pair() {
        assert_eq!(parse_format_size_mm("210mm*297mm"), Some((210.0, 297.0)));
        assert_eq!(
            parse_format_size_mm("215.9mm * 279.4mm"),
            Some((215.9, 279.4))
        );
        assert_eq!(parse_format_size_mm("invalid"), None);
    }

    #[test]
    fn a_sheet_image_that_is_not_a_png_is_reported() {
        let mut bytes = synthetic_slddrw();
        bytes.extend(make_block(0x01, "Images/Sheet_1", b"not a png"));
        let decoded = crate::SldprtCodec
            .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
            .expect("slddrw decodes");
        let found = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == "drawing.sheet-image-unreadable")
            .count();
        assert_eq!(found, 1);
    }

    #[test]
    fn synthetic_slddrw_decodes_sheets_template_previews_and_refs_without_part_errors() {
        let bytes = synthetic_slddrw();
        let decoded = crate::SldprtCodec
            .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
            .expect("slddrw decodes");
        let ir = decoded.ir();

        let report = validate_neutral(ir).expect("validate neutral");
        let errors: Vec<_> = report
            .findings
            .iter()
            .filter(|f| f.severity >= cadmpeg_ir::report::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "validation errors: {errors:#?}");

        let sheets: Vec<_> = ir
            .model
            .drawings
            .iter()
            .filter(|d| matches!(d.definition, DrawingDefinition::Sheet(_)))
            .collect();
        assert_eq!(sheets.len(), 2);
        assert_eq!(sheets[0].name.as_deref(), Some("Sheet1"));
        assert_eq!(sheets[0].assets.len(), 1);
        assert_eq!(sheets[1].name.as_deref(), Some("Sheet2"));
        assert!(sheets[1].assets.is_empty());

        let templates: Vec<_> = ir
            .model
            .drawings
            .iter()
            .filter(|d| matches!(d.definition, DrawingDefinition::Template(_)))
            .collect();
        assert_eq!(templates.len(), 1);
        assert_eq!(templates[0].name.as_deref(), Some("a4 - landscape.slddrt"));

        assert_eq!(ir.model.assets.len(), 1);
        let external_models: Vec<_> = ir
            .model
            .product_definitions
            .iter()
            .filter(|def| matches!(def.storage, Storage::External(_)))
            .collect();
        assert_eq!(external_models.len(), 2);
        assert!(ir
            .model
            .product_definitions
            .iter()
            .any(ProductDefinition::is_root));

        let attrs = &ir.source.as_ref().expect("source meta").attributes;
        assert_eq!(
            attrs.get(&cadmpeg_core::nonblank_literal!("sw_document_kind")),
            Some(&"drawing".to_owned())
        );
        assert_eq!(
            attrs.get(&cadmpeg_core::nonblank_literal!("sw_drawing_view_count")),
            Some(&"2".to_owned())
        );
        assert_eq!(
            attrs.get(&cadmpeg_core::nonblank_literal!("sw_active_sheet_index")),
            Some(&"1".to_owned())
        );
        assert_eq!(
            attrs.get(&cadmpeg_core::nonblank_literal!("sw_last_modified_by")),
            Some(&"tester".to_owned())
        );

        let codes: Vec<_> = decoded
            .report()
            .losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect();
        assert!(codes.contains(&SldprtLossCode::DrawingViewsNotTransferred.kind()));
        assert!(codes.contains(&SldprtLossCode::DrawingModelsExternal.kind()));
        assert!(!codes.contains(&SldprtLossCode::GeometryParasolidNotTransferred.kind()));
        assert!(!codes.contains(&SldprtLossCode::TopologyGraphNotTransferred.kind()));
        assert!(!codes.contains(&SldprtLossCode::ContainerNoParasolidStream.kind()));
    }

    #[test]
    fn is_drawing_detects_dwg_header_and_rejects_part() {
        let arena = DecodeArena::new();
        let bytes = synthetic_slddrw();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
        let scan = crate::container::scan(&ctx, root).unwrap();
        assert!(crate::container::is_drawing(&scan));

        let part = crate::test_support::container::synthetic_sldprt();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&part, &arena, &DecodePolicy::service()).unwrap();
        let scan = crate::container::scan(&ctx, root).unwrap();
        assert!(!crate::container::is_drawing(&scan));
    }
}
