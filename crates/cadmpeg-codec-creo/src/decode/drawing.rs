// SPDX-License-Identifier: Apache-2.0
//! Projection of scanned Creo `.drw` metadata into `cadmpeg_ir::drawings`.

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::drawings::{
    Drawing, DrawingDefinition, DrawingId, DrawingSet, SetSheet, Sheet, SheetSize, Template,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::container::ContainerScan;
use crate::drawing::{declares_drawing, SheetRecord};
use crate::loss::CreoLossCode;

use super::native::annotate;

const DRAWING_SET: cadmpeg_ir::ids::IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "drawing", "set");
const DRAWING_SHEET: cadmpeg_ir::ids::IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "drawing", "sheet");
const DRAWING_TEMPLATE: cadmpeg_ir::ids::IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "drawing", "template");

pub(super) fn transfer_drawing(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let is_drawing = declares_drawing(&scan.framing.version_line);
    let Some(drawing) = scan.drawing.as_ref() else {
        if is_drawing {
            losses.push(CreoLossCode::DrawingContentNotTransferred.note(
                "the header declares a drawing, but no readable Dwg_Models, Dwg_Objects, \
                 Dwg_Drawing, or DwgData metadata was located",
            ));
        }
        return Ok(());
    };

    let mut used_keys = std::collections::BTreeSet::new();
    let mut set_sheets = Vec::new();
    let mut unresolved_sizes = 0_usize;
    for (index, sheet) in drawing.sheets.iter().enumerate() {
        let base_key = sheet
            .page_number
            .filter(|&page| page > 0)
            .map_or_else(|| format!("index-{index}"), |page| format!("page-{page}"));
        let key = if used_keys.insert(base_key.clone()) {
            base_key
        } else {
            format!("{base_key}@{}", sheet.offset)
        };
        let sheet_id = crate::identity::compose_checked::<DrawingId>(&DRAWING_SHEET, &key)?;
        let size = sheet_size(sheet);
        if size.is_none() {
            unresolved_sizes += 1;
        }
        let template = match sheet.format_name.as_deref().filter(|name| !name.is_empty()) {
            Some(name) => {
                let template_id =
                    crate::identity::compose_checked::<DrawingId>(&DRAWING_TEMPLATE, &key)?;
                ctx.charge_entities(1, "admit Creo drawing template")?;
                let mut record = Drawing::new(
                    template_id.clone(),
                    DrawingDefinition::Template(Template {
                        size,
                        ..Template::default()
                    }),
                );
                record.name = Some(name.to_owned());
                annotate(
                    annotations,
                    &template_id,
                    super::coverage::source_section_ref(scan, sheet.offset),
                    u64_from_index(sheet.offset),
                    "drawing_format",
                    Exactness::Derived,
                )?;
                ir.model.drawings.push(record);
                Some(template_id)
            }
            None => None,
        };

        ctx.charge_entities(1, "admit Creo drawing sheet")?;
        let mut sheet_record = Drawing::new(
            sheet_id.clone(),
            DrawingDefinition::Sheet(Sheet {
                size: if template.is_some() { None } else { size },
                template,
                ..Sheet::default()
            }),
        );
        sheet_record.name = sheet
            .sheet_name
            .as_deref()
            .filter(|name| !name.is_empty())
            .map(str::to_owned);
        annotate(
            annotations,
            &sheet_id,
            super::coverage::source_section_ref(scan, sheet.offset),
            u64_from_index(sheet.offset),
            "drawing_sheet",
            Exactness::Derived,
        )?;
        ir.model.drawings.push(sheet_record);
        set_sheets.push(SetSheet {
            number: sheet
                .page_number
                .filter(|&page| page > 0)
                .and_then(|page| NonBlankString::new(page.to_string())),
            ..SetSheet::new(sheet_id)
        });
    }

    if !set_sheets.is_empty() {
        let set_id = crate::identity::compose_checked::<DrawingId>(&DRAWING_SET, "root")?;
        ctx.charge_entities(1, "admit Creo drawing set")?;
        let mut set = Drawing::new(
            set_id.clone(),
            DrawingDefinition::Set(DrawingSet {
                sheets: set_sheets,
                ..DrawingSet::default()
            }),
        );
        set.name = scan
            .framing
            .model_name
            .as_ref()
            .map(|name| name.name.clone())
            .filter(|name| !name.is_empty());
        ir.model.drawings.push(set);
    }

    if unresolved_sizes > 0 {
        losses.push(CreoLossCode::DrawingSheetSizeUnresolved.note(format!(
            "{unresolved_sizes} drawing sheet(s) carry no resolved unit or screen scale; \
             sheet size omitted"
        )));
    }
    if !drawing.referenced_models.is_empty() {
        let names = drawing
            .referenced_models
            .iter()
            .map(|model| model.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        losses.push(CreoLossCode::DrawingReferencedModelsExternal.note(format!(
            "drawing references {} external model file(s) (not opened): {names}",
            drawing.referenced_models.len()
        )));
    }
    let declared_views = drawing
        .total_declared_views()
        .ok_or_else(|| CodecError::malformed("drawing declared view count overflow"))?;
    if declared_views > 0 {
        losses.push(CreoLossCode::DrawingViewsNotTransferred.note(format!(
            "{declared_views} drawing view record(s) across {} view_ptrs array(s) are not \
             transferred to CADIR views",
            drawing.view_arrays.len()
        )));
    }
    if is_drawing && drawing.sheets.is_empty() {
        losses.push(CreoLossCode::DrawingContentNotTransferred.note(
            "the drawing decoded no sheet format_info records; 2D entities, annotations, and \
             tables are not transferred",
        ));
    }
    Ok(())
}

fn sheet_size(sheet: &SheetRecord) -> Option<SheetSize> {
    let (width, height) = sheet.size_mm()?;
    Some(SheetSize {
        width: PositiveLength::new(width)?,
        height: PositiveLength::new(height)?,
    })
}
