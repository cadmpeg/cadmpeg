// SPDX-License-Identifier: Apache-2.0
//! Drawing structure extracted from `CATDrwCont` object graphs in `.CATDrawing`
//! documents: the drawing set, sheets, paper formats, and placed views.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::drawings::{
    Drawing, DrawingDefinition, DrawingSet, Placed, ProjectionAngle, SetSheet, Sheet, SheetSize,
    View,
};
use cadmpeg_ir::ids::DrawingId;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::scalar::{Angle, PositiveLength, PositiveReal};

use crate::container::{InnerDir, OuterContainerDeclaration, V5DocumentKind};
use crate::legacy_entity::restatement::DesignSource;
use crate::legacy_entity::RunStreams;
use crate::loss::CatiaLossCode;
use crate::native::named_records::{NamedGraph, NamedRecord, NamedRecords};
use crate::native::named_value::{StoredValue, ValueSuffix};
use crate::native::object_layer::ObjectLayer;

const DRAWING_CLASS: &str = "DrwDrawing";
const SHEET_CLASS: &str = "Sheet";
const FORMAT_CLASS: &str = "DrwFormat";
const STANDARD_CLASS: &str = "DrwStandard";
const VIEW_CLASS: &str = "View";
const VIEW_MAKEUP_CLASS: &str = "ViewMakeUp";
const VIEW_NAME_CLASS: &str = "ViewName";

const UNSET_NAME: &str = "NO VALUE";
const MICROMETRES_TO_MM: f64 = 1.0e-3;

const TEXT_CLASSES: [&str; 1] = ["DrwText"];
const DIMENSION_CLASSES: [&str; 2] = ["DrwDimension", "ConstraintDRW"];
const GEOMETRY_2D_CLASSES: [&str; 9] = [
    "2DPoint",
    "2DLine",
    "2DCircle",
    "2DArc",
    "2DEllipse",
    "2DSpline",
    "2DParabola",
    "2DHyperbola",
    "2DCurve",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DrawingAdmission {
    NotTransferred,
    Transferred(DrawingLosses),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DrawingLosses {
    pub(crate) unread_sheets: u64,
    pub(crate) unread_views: u64,
    pub(crate) texts: u64,
    pub(crate) dimensions: u64,
    pub(crate) geometry_2d: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DrawingStructure {
    drawing_entity_id: u32,
    drawing_object_id: String,
    standard_name: Option<String>,
    sheets: Vec<SheetRecord>,
    losses: DrawingLosses,
}

#[derive(Debug, Clone, PartialEq)]
struct SheetRecord {
    entity_id: u32,
    object_id: String,
    name: Option<String>,
    format_name: Option<String>,
    size_mm: Option<[f64; 2]>,
    scale: Option<f64>,
    projection: Option<ProjectionAngle>,
    views: Vec<ViewRecord>,
}

#[derive(Debug, Clone, PartialEq)]
struct ViewRecord {
    entity_id: u32,
    object_id: String,
    name: Option<String>,
    position_mm: Option<[f64; 2]>,
    rotation_rad: Option<f64>,
    scale: Option<f64>,
    view_type: Option<i32>,
    lock: Option<i32>,
    hidden_lines_mode: Option<i32>,
}

pub(crate) fn admission(
    ctx: &DecodeContext<'_>,
    kind: V5DocumentKind,
    data: &[u8],
    outer: Option<(&InnerDir, &[OuterContainerDeclaration])>,
) -> Result<DrawingAdmission, CodecError> {
    if kind != V5DocumentKind::CatDrawing {
        return Ok(DrawingAdmission::NotTransferred);
    }
    let streams = RunStreams::of_charged(ctx, data)?;
    let runs = streams.runs();
    let design = DesignSource::new(ctx, data, &runs, outer)?;
    let layer = ObjectLayer::for_design(ctx, &design)?;
    let named = NamedRecords::of(
        design.bytes(),
        &layer.catalogs,
        &layer.object_graphs,
        &layer.entity_records,
    );
    Ok(
        read(ctx, kind, &named)?.map_or(DrawingAdmission::NotTransferred, |structure| {
            DrawingAdmission::Transferred(structure.losses)
        }),
    )
}

pub(crate) fn read(
    ctx: &DecodeContext<'_>,
    kind: V5DocumentKind,
    named: &NamedRecords<'_>,
) -> Result<Option<DrawingStructure>, CodecError> {
    if kind != V5DocumentKind::CatDrawing {
        return Ok(None);
    }
    let Some(graph) = named
        .graphs()
        .iter()
        .find(|graph| !graph.legacy && graph.names(DRAWING_CLASS) && graph.names(SHEET_CLASS))
    else {
        return Ok(None);
    };
    let records = named.records(graph);
    let Some(drawing) = records
        .iter()
        .find(|record| record.class() == DRAWING_CLASS)
    else {
        return Ok(None);
    };
    let standard_name = records
        .iter()
        .find(|record| record.class() == STANDARD_CLASS)
        .and_then(|record| stated_prop_text(record, "StandardName"))
        .map(str::to_owned);

    let mut sheets = Vec::new();
    let mut unread_sheets = 0_u64;
    let mut unread_views = 0_u64;
    let mut seen_sheets = HashSet::new();

    for &sheet_id in drawing.fields().entities("SheetList") {
        if sheet_id == 0 || !seen_sheets.insert(sheet_id) {
            continue;
        }
        let Some(sheet) = named
            .record(graph.id, sheet_id)
            .filter(|record| record.class() == SHEET_CLASS)
        else {
            unread_sheets = unread_sheets.checked_add(1).ok_or_else(|| {
                CodecError::malformed("CATIA unread drawing sheet count overflow")
            })?;
            continue;
        };
        ctx.charge_entities(1, "read CATIA drawing sheet")?;
        let (sheet_record, missing_views) = read_sheet(ctx, named, graph, sheet)?;
        unread_views = unread_views
            .checked_add(missing_views)
            .ok_or_else(|| CodecError::malformed("CATIA unread drawing view count overflow"))?;
        sheets.push(sheet_record);
    }

    let mut texts = 0_u64;
    let mut dimensions = 0_u64;
    let mut geometry_2d = 0_u64;
    for record in records {
        let class = record.class();
        if TEXT_CLASSES.contains(&class) {
            texts = texts
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("CATIA drawing text count overflow"))?;
        } else if DIMENSION_CLASSES.contains(&class) {
            dimensions = dimensions
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("CATIA drawing dimension count overflow"))?;
        } else if GEOMETRY_2D_CLASSES.contains(&class) {
            geometry_2d = geometry_2d
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("CATIA drawing 2D geometry count overflow"))?;
        }
    }

    Ok(Some(DrawingStructure {
        drawing_entity_id: drawing.entity.entity_id,
        drawing_object_id: drawing.object.id.clone(),
        standard_name,
        sheets,
        losses: DrawingLosses {
            unread_sheets,
            unread_views,
            texts,
            dimensions,
            geometry_2d,
        },
    }))
}

fn read_sheet<'a>(
    ctx: &DecodeContext<'_>,
    named: &NamedRecords<'a>,
    graph: &NamedGraph<'a>,
    sheet: &NamedRecord<'a>,
) -> Result<(SheetRecord, u64), CodecError> {
    let format = sheet
        .fields()
        .entity("FormatSheet")
        .and_then(|id| named.record(graph.id, id))
        .filter(|record| record.class() == FORMAT_CLASS);
    let format_name = format
        .and_then(|record| stated_prop_text(record, "FormatName"))
        .map(str::to_owned);
    let size_mm = format.and_then(|record| {
        let width = length_mm(named, graph, record, "FormatWidth")?;
        let height = length_mm(named, graph, record, "FormatHeight")?;
        Some([width, height])
    });
    let scale = sheet
        .properties()
        .reals("Scale")
        .and_then(|values| (values.len() == 1).then_some(values[0]))
        .filter(|value| value.is_finite() && *value > 0.0);
    let projection = match sheet.properties().integer("ProjectionMethod") {
        Some(0) => Some(ProjectionAngle::First),
        Some(1) => Some(ProjectionAngle::Third),
        _ => None,
    };

    let mut makeup_by_view = HashMap::new();
    for &makeup_id in sheet.fields().entities("ViewMU") {
        if makeup_id == 0 {
            continue;
        }
        let Some(makeup) = named
            .record(graph.id, makeup_id)
            .filter(|record| record.class() == VIEW_MAKEUP_CLASS)
        else {
            continue;
        };
        if let Some(view_id) = makeup.fields().entity("View") {
            makeup_by_view.entry(view_id).or_insert(makeup);
        }
    }

    let mut views = Vec::new();
    let mut unread_views = 0_u64;
    let mut seen_views = HashSet::new();
    for &view_id in sheet.fields().entities("ViewList") {
        if view_id == 0 || !seen_views.insert(view_id) {
            continue;
        }
        let Some(view) = named
            .record(graph.id, view_id)
            .filter(|record| record.class() == VIEW_CLASS)
        else {
            unread_views = unread_views
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("CATIA unread drawing view count overflow"))?;
            continue;
        };
        ctx.charge_entities(1, "read CATIA drawing view")?;
        let makeup = makeup_by_view.get(&view_id).copied();
        let position_mm = makeup.and_then(|record| {
            let x = real_field(named, graph, record, "X")?;
            let y = real_field(named, graph, record, "Y")?;
            (x.is_finite() && y.is_finite()).then_some([x, y])
        });
        let rotation_rad = makeup
            .and_then(|record| real_field(named, graph, record, "Angle"))
            .filter(|value| value.is_finite());
        let view_scale = makeup
            .and_then(|record| real_field(named, graph, record, "Scale"))
            .filter(|value| value.is_finite() && *value > 0.0);
        let props = view.properties();
        views.push(ViewRecord {
            entity_id: view.entity.entity_id,
            object_id: view.object.id.clone(),
            name: view_name(named, graph, view),
            position_mm,
            rotation_rad,
            scale: view_scale,
            view_type: props.integer("Type"),
            lock: props.integer("Lock"),
            hidden_lines_mode: props.integer("HiddenLinesMode"),
        });
    }

    Ok((
        SheetRecord {
            entity_id: sheet.entity.entity_id,
            object_id: sheet.object.id.clone(),
            name: sheet.display_name().map(str::to_owned).or_else(|| {
                sheet
                    .second_name()
                    .filter(|name| !name.trim().is_empty() && name != SHEET_CLASS)
            }),
            format_name,
            size_mm,
            scale,
            projection,
            views,
        },
        unread_views,
    ))
}

fn length_mm(
    named: &NamedRecords<'_>,
    graph: &NamedGraph<'_>,
    record: &NamedRecord<'_>,
    field: &str,
) -> Option<f64> {
    let value = real_field(named, graph, record, field)? * MICROMETRES_TO_MM;
    (value.is_finite() && value > 0.0).then_some(value)
}

fn real_field(
    named: &NamedRecords<'_>,
    graph: &NamedGraph<'_>,
    record: &NamedRecord<'_>,
    field: &str,
) -> Option<f64> {
    let target = named.record(graph.id, record.fields().entity(field)?)?;
    ValueSuffix::read(target.entity, target.catalog)?.real()
}

fn text_field<'a>(
    named: &NamedRecords<'a>,
    graph: &NamedGraph<'a>,
    record: &NamedRecord<'a>,
    field: &str,
) -> Option<&'a str> {
    let target = named.record(graph.id, record.fields().entity(field)?)?;
    match ValueSuffix::read(target.entity, target.catalog)?.value {
        StoredValue::Text(text) if !text.trim().is_empty() => Some(text),
        _ => None,
    }
}

fn stated_prop_text<'a>(record: &NamedRecord<'a>, name: &str) -> Option<&'a str> {
    let value = record.properties().text(name)?.entry.value.as_str();
    (!value.trim().is_empty() && value != UNSET_NAME).then_some(value)
}

fn view_name<'a>(
    named: &NamedRecords<'a>,
    graph: &NamedGraph<'a>,
    view: &NamedRecord<'a>,
) -> Option<String> {
    if let Some(vn) = view
        .fields()
        .entity("ViewName")
        .and_then(|id| named.record(graph.id, id))
        .filter(|record| record.class() == VIEW_NAME_CLASS)
    {
        let prefix =
            stated_prop_text(vn, "PrefixRef").or_else(|| text_field(named, graph, vn, "Prefix"));
        let ident = text_field(named, graph, vn, "Ident");
        let suffix = text_field(named, graph, vn, "Suffix");
        let mut assembled = String::new();
        for part in [prefix, ident, suffix].into_iter().flatten() {
            assembled.push_str(part);
        }
        let trimmed = assembled.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    view.display_name().map(str::to_owned).or_else(|| {
        view.second_name()
            .filter(|name| !name.trim().is_empty() && name != VIEW_CLASS)
    })
}

pub(crate) fn apply(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    structure: Option<&DrawingStructure>,
) -> Result<DrawingAdmission, CodecError> {
    let Some(structure) = structure else {
        return Ok(DrawingAdmission::NotTransferred);
    };
    let wants_native = ctx.wants_native("catia");
    let mut set_sheets = Vec::with_capacity(structure.sheets.len());

    for sheet in &structure.sheets {
        let mut items = Vec::with_capacity(sheet.views.len());
        for view in &sheet.views {
            ctx.charge_entities(1, "emit CATIA drawing view")?;
            let view_id = DrawingId::compose(
                &cadmpeg_ir::identity_namespace!("catia", "drawing", "view"),
                view.entity_id,
            );
            let mut record = Drawing::new(
                view_id.clone(),
                DrawingDefinition::View(Box::new(View {
                    scale: view.scale.and_then(PositiveReal::new),
                    ..View::default()
                })),
            );
            record.name.clone_from(&view.name);
            if wants_native {
                record.native_ref = Identity::new(view.object_id.as_str()).ok();
            }
            if let Some(view_type) = view.view_type {
                insert_option(
                    &mut record.native_options,
                    "view_type",
                    NativeOption::Integer(Dimension::Literal(i64::from(view_type))),
                );
            }
            if let Some(lock) = view.lock {
                insert_option(
                    &mut record.native_options,
                    "lock",
                    NativeOption::Integer(Dimension::Literal(i64::from(lock))),
                );
            }
            if let Some(hidden) = view.hidden_lines_mode {
                insert_option(
                    &mut record.native_options,
                    "hidden_lines_mode",
                    NativeOption::Integer(Dimension::Literal(i64::from(hidden))),
                );
            }
            ir.model.drawings.push(record);
            items.push(Placed {
                position: view.position_mm.and_then(FiniteVector::new),
                rotation: view.rotation_rad.and_then(Angle::new),
                ..Placed::new(view_id)
            });
        }

        ctx.charge_entities(1, "emit CATIA drawing sheet")?;
        let sheet_id = DrawingId::compose(
            &cadmpeg_ir::identity_namespace!("catia", "drawing", "sheet"),
            sheet.entity_id,
        );
        let size = sheet.size_mm.and_then(|[w, h]| {
            Some(SheetSize {
                width: PositiveLength::new(w)?,
                height: PositiveLength::new(h)?,
            })
        });
        let mut record = Drawing::new(
            sheet_id.clone(),
            DrawingDefinition::Sheet(Sheet {
                size,
                items,
                scale: sheet.scale.and_then(PositiveReal::new),
                projection: sheet.projection,
                ..Sheet::default()
            }),
        );
        record.name.clone_from(&sheet.name);
        if wants_native {
            record.native_ref = Identity::new(sheet.object_id.as_str()).ok();
        }
        if let Some(format_name) = &sheet.format_name {
            insert_option(
                &mut record.native_options,
                "format_name",
                NativeOption::text(format_name.as_str()),
            );
        }
        ir.model.drawings.push(record);
        set_sheets.push(SetSheet::new(sheet_id));
    }

    ctx.charge_entities(1, "emit CATIA drawing set")?;
    let set_id = DrawingId::compose(
        &cadmpeg_ir::identity_namespace!("catia", "drawing", "set"),
        structure.drawing_entity_id,
    );
    let mut set_record = Drawing::new(
        set_id,
        DrawingDefinition::Set(DrawingSet {
            sheets: set_sheets,
            ..DrawingSet::default()
        }),
    );
    if wants_native {
        set_record.native_ref = Identity::new(structure.drawing_object_id.as_str()).ok();
    }
    if let Some(standard) = &structure.standard_name {
        insert_option(
            &mut set_record.native_options,
            "standard",
            NativeOption::text(standard.as_str()),
        );
    }
    ir.model.drawings.push(set_record);

    Ok(DrawingAdmission::Transferred(structure.losses))
}

fn insert_option(options: &mut NativeOptions, name: &str, value: NativeOption) {
    if let Some(key) = CodecName::new(&cadmpeg_ir::codec_id!("catia"), name) {
        options.insert(key, value);
    }
}

pub(crate) fn record_losses(losses: &mut Vec<LossNote>, admission: DrawingAdmission) {
    let DrawingAdmission::Transferred(found) = admission else {
        return;
    };
    if found.unread_sheets > 0 || found.unread_views > 0 {
        let mut note = CatiaLossCode::DrawingRecordsUnread.note(format!(
            "{} sheet(s) and {} view(s) listed by the drawing could not be resolved",
            found.unread_sheets, found.unread_views
        ));
        if let Some(unread) = found.unread_sheets.checked_add(found.unread_views) {
            note = note.with_count(unread);
        }
        losses.push(note);
    }
    if found.texts > 0 || found.dimensions > 0 || found.geometry_2d > 0 {
        let mut parts = Vec::new();
        for (count, label) in [
            (found.texts, "text"),
            (found.dimensions, "dimension"),
            (found.geometry_2d, "2D geometry"),
        ] {
            if count > 0 {
                parts.push(format!("{count} {label} record(s)"));
            }
        }
        let mut note = CatiaLossCode::DrawingContentNotTransferred.note(format!(
            "drawing content retained in native records was not transferred: {}",
            parts.join(", ")
        ));
        if let Some(content) = found
            .texts
            .checked_add(found.dimensions)
            .and_then(|sum| sum.checked_add(found.geometry_2d))
        {
            note = note.with_count(content);
        }
        losses.push(note);
    }
}

#[cfg(test)]
mod tests;
