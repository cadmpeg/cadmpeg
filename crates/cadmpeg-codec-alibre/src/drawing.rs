// SPDX-License-Identifier: Apache-2.0
//! Inspect and decode support for Alibre Design 2D drawings (`.AD_DRW`).
//!
//! An Alibre Design drawing is a Microsoft Compound File without `SAB_DATA`.
//! It carries Alibre drawing workspace evidence through dedicated drawing
//! streams (such as `DRAWING_DATA`), a `VERSION` stream with document kind `3`,
//! `PROP_DATA` with `subType = 3`, or `STEP_DATA` drawing workspace entities.
//!
//! This module extracts container summary notes, document provenance and
//! identity metadata, sheet/template structure, and external 3D model
//! references, and reports explicit typed losses for unmodeled 2D drawing
//! sheets, views, dimensions, and annotations.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, DecodeDepth, View};
use cadmpeg_core::text::{named_entries, NamedCount, NonBlankString};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::drawings::{
    Drawing, DrawingDefinition, DrawingSet, SetSheet, Sheet, SheetSize, Template,
};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::{DrawingId, ProductDefinitionId};
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::SourceMeta;

use crate::container::{
    readable_part, AlibreContainer, CONSTITUENTS_STREAM, PROPERTIES_STREAM, STEP_STREAM,
    VERSION_STREAM,
};
use crate::dialect::classify_drawing;
use crate::loss::AlibreLossCode;
use crate::part21::{Instance, Part21, Value};
use crate::properties::{self, first_profile_text, unique_profile_pair};
use crate::references::{self, Record as ReferenceRecord, Reference};
use crate::units::{display_units, DisplayUnits, CM_TO_MM};

/// Maximum plausible drawing sheet dimension in millimetres (100 m).
// resource-cap: MAX_SHEET_DIMENSION_MM = N
const MAX_SHEET_DIMENSION_MM: f64 = 100_000.0;

/// Maximum examples listed in one drawing diagnostic loss.
// resource-cap: MAX_LOSS_EXAMPLES = 4
const MAX_LOSS_EXAMPLES: usize = 16;

const SHEET_ENTITIES: &[&str] = &["DRAWINGSHEET", "DESIGNDRAWINGSHEET"];
const TEMPLATE_ENTITIES: &[&str] = &["DRAWINGTEMPLATE", "SHEETTEMPLATE", "DRAWINGBORDER"];
const VIEW_ENTITIES: &[&str] = &[
    "DRAWINGVIEW",
    "STANDARDVIEW",
    "ORTHOGRAPHICVIEW",
    "PROJECTEDVIEW",
    "SECTIONVIEW",
    "DETAILVIEW",
    "AUXILIARYVIEW",
    "BROKENVIEW",
    "BROKENOUTSECTIONVIEW",
    "ISOMETRICVIEW",
    "PARTIALVIEW",
    "EMPTYVIEW",
];
const DIMENSION_ENTITIES: &[&str] = &[
    "DRAWINGDIMENSION",
    "LINEARDIMENSION",
    "ANGULARDIMENSION",
    "RADIALDIMENSION",
    "DIAMETERDIMENSION",
    "ORDINATEDIMENSION",
    "CHAMFERDIMENSION",
    "ARCLENGTHDIMENSION",
];
const ANNOTATION_ENTITIES: &[&str] = &[
    "DRAWINGNOTE",
    "TEXTNOTE",
    "CALLOUT",
    "BALLOON",
    "LEADERNOTE",
    "DATUMFEATURE",
    "FEATURECONTROLFRAME",
    "SURFACEFINISH",
    "WELDSYMBOL",
    "CENTERLINE",
    "CENTERMARK",
    "BOMTABLE",
    "GENERALTABLE",
    "HOLETABLE",
    "REVISIONTABLE",
    "HATCHREGION",
    "SKETCHTEXT",
];

#[derive(Debug, Clone, PartialEq)]
struct TemplateMeta {
    step_id: u32,
    name: String,
    size_mm: Option<(f64, f64)>,
}

#[derive(Debug, Clone, PartialEq)]
struct SheetMeta {
    name: String,
    size_mm: Option<(f64, f64)>,
    template_step_id: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ReferencedModel {
    path: String,
    document_id: String,
    kind: i64,
}

#[derive(Debug, Default)]
struct StepDrawingMeta {
    product_version: Option<String>,
    source_name: Option<String>,
    description: Option<String>,
    part_number: Option<String>,
    revision: Option<String>,
    disagreeing: BTreeSet<&'static str>,
    display_units: DisplayUnits,
    templates: Vec<TemplateMeta>,
    sheets: Vec<SheetMeta>,
    view_names: Vec<String>,
    view_count: usize,
    dimension_count: usize,
    annotation_count: usize,
    references: Vec<Reference>,
}

fn first_non_empty_string(instance: &Instance) -> Option<&str> {
    instance
        .args
        .iter()
        .find_map(|value| value.as_str().filter(|text| !text.trim().is_empty()))
}

fn first_two_positive_cm_as_mm(instance: &Instance) -> Option<(f64, f64)> {
    let mut dims = instance.args.iter().filter_map(|value| {
        let cm = match value {
            Value::Real(v) => Some(*v),
            _ => None,
        }?;
        let mm = cm * CM_TO_MM;
        (mm.is_finite() && mm > 0.0 && mm <= MAX_SHEET_DIMENSION_MM).then_some(mm)
    });
    let width = dims.next()?;
    let height = dims.next()?;
    Some((width, height))
}

fn positive_sheet_size((width_mm, height_mm): (f64, f64)) -> Option<SheetSize> {
    let width = PositiveLength::new(width_mm)?;
    let height = PositiveLength::new(height_mm)?;
    Some(SheetSize { width, height })
}

fn extract_step_meta(part: &Part21) -> Result<StepDrawingMeta, CodecError> {
    let product_version = part
        .instances
        .values()
        .find(|instance| matches!(instance.name.as_str(), "SCHEMAVERSION" | "PRODUCTVERSION"))
        .and_then(|instance| instance.arg(0))
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            unique_profile_pair(part, "STRINGVALUEPAIR", "stepFileVersion")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        });

    let product_name = part
        .instances
        .values()
        .find(|instance| instance.name == "PRODUCT")
        .and_then(|product| {
            product
                .arg(1)
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .or_else(|| {
                    product
                        .arg(0)
                        .and_then(Value::as_str)
                        .filter(|text| !text.is_empty())
                })
        })
        .map(str::to_owned);

    let mut disagreeing = BTreeSet::new();
    let source_name = product_name.or_else(|| {
        first_profile_text(part, "name", "source_name", &mut disagreeing)
            .or_else(|| first_profile_text(part, "title", "source_name", &mut disagreeing))
    });
    let description = first_profile_text(part, "description", "description", &mut disagreeing);
    let part_number = first_profile_text(part, "number", "part_number", &mut disagreeing);
    let revision = first_profile_text(part, "revision", "revision", &mut disagreeing);

    let mut templates = Vec::new();
    let mut template_step_ids = BTreeSet::new();
    for instance in part.instances.values() {
        if TEMPLATE_ENTITIES.contains(&instance.name.as_str()) {
            let name = match first_non_empty_string(instance) {
                Some(name) => name.to_owned(),
                None => format!(
                    "Template{}",
                    templates
                        .len()
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("drawing template count overflows"))?
                ),
            };
            let size_mm = first_two_positive_cm_as_mm(instance);
            template_step_ids.insert(instance.id);
            templates.push(TemplateMeta {
                step_id: instance.id,
                name,
                size_mm,
            });
        }
    }

    let mut sheets = Vec::new();
    let mut view_names = Vec::new();
    let mut view_count = 0usize;
    let mut dimension_count = 0usize;
    let mut annotation_count = 0usize;
    let mut refs = Vec::new();

    for instance in part.instances.values() {
        let name = instance.name.as_str();
        if SHEET_ENTITIES.contains(&name) {
            let sheet_name = match first_non_empty_string(instance) {
                Some(name) => name.to_owned(),
                None => format!(
                    "Sheet{}",
                    sheets
                        .len()
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("drawing sheet count overflows"))?
                ),
            };
            let size_mm = first_two_positive_cm_as_mm(instance);
            let template_step_id = instance.args.iter().find_map(|arg| {
                let id = arg.as_ref()?;
                template_step_ids.contains(&id).then_some(id)
            });
            sheets.push(SheetMeta {
                name: sheet_name,
                size_mm,
                template_step_id,
            });
        } else if VIEW_ENTITIES.contains(&name) {
            view_count = view_count
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("drawing view count overflows"))?;
            if let Some(label) = first_non_empty_string(instance) {
                view_names.push(label.to_owned());
            }
        } else if DIMENSION_ENTITIES.contains(&name) {
            dimension_count = dimension_count
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("drawing dimension count overflows"))?;
        } else if ANNOTATION_ENTITIES.contains(&name) {
            annotation_count = annotation_count
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("drawing annotation count overflows"))?;
        } else if name == "REPOSITORYVERSIONREFERENCE" {
            if let Some(reference) = references::stated(instance) {
                refs.push(reference);
            }
        }
    }

    Ok(StepDrawingMeta {
        product_version,
        source_name,
        description,
        part_number,
        revision,
        disagreeing,
        display_units: display_units(part),
        templates,
        sheets,
        view_names,
        view_count,
        dimension_count,
        annotation_count,
        references: refs,
    })
}

fn collect_referenced_models(
    constituents: Option<&[ReferenceRecord]>,
    step_refs: &[Reference],
) -> Vec<ReferencedModel> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push_ref = |reference: &Reference| {
        let doc_id = reference.document_id().to_ascii_uppercase();
        let path = reference.path().to_owned();
        let key = if doc_id.is_empty() {
            path.to_ascii_lowercase()
        } else {
            doc_id.clone()
        };
        if seen.insert(key) {
            out.push(ReferencedModel {
                path,
                document_id: doc_id,
                kind: reference.kind(),
            });
        }
    };
    if let Some(records) = constituents {
        for record in records {
            push_ref(record.reference());
        }
    }
    for reference in step_refs {
        push_ref(reference);
    }
    out
}

fn path_stem(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn drawing_id(kind: &str, index: usize) -> DrawingId {
    let namespace = match kind {
        "set" => cadmpeg_ir::identity_namespace!("alibre", "drawing", "set"),
        "sheet" => cadmpeg_ir::identity_namespace!("alibre", "drawing", "sheet"),
        _ => cadmpeg_ir::identity_namespace!("alibre", "drawing", "template"),
    };
    DrawingId::compose(&namespace, index)
}

fn external_model_id(index: usize) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("alibre", "xref", "product-definition"),
        cadmpeg_ir::ids::IdentityKey::encode_segment(&format!("m{index}")),
    )
}

fn root_definition_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("alibre", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

fn format_examples(items: impl IntoIterator<Item = String>) -> String {
    let mut count = NamedCount::showing(MAX_LOSS_EXAMPLES);
    for item in items {
        count.push(item);
    }
    let formatted = count.separated(", ").to_string();
    formatted
}

/// Builds container summary notes for an Alibre `.AD_DRW` drawing.
pub(crate) fn inspect_notes(
    ctx: &DecodeContext<'_>,
    container: &AlibreContainer<'_>,
) -> Result<Vec<String>, CodecError> {
    let step_meta = match readable_part(ctx, || container.optional_stream(ctx, STEP_STREAM))? {
        Some(Some(stream)) => match ctx.run_part(|| crate::part21::parse(ctx, stream.window()))? {
            Ok(part) => Some(extract_step_meta(&part)?),
            Err(_) => None,
        },
        _ => None,
    };
    let constituents =
        match readable_part(ctx, || container.optional_stream(ctx, CONSTITUENTS_STREAM))? {
            Some(Some(stream)) => Some(references::constituents(stream).records),
            _ => None,
        };
    let referenced = collect_referenced_models(
        constituents.as_deref(),
        step_meta.as_ref().map_or(&[], |m| m.references.as_slice()),
    );
    let sheet_count = step_meta.as_ref().map_or(0, |m| m.sheets.len());
    let view_count = step_meta.as_ref().map_or(0, |m| m.view_count);
    let drawing_streams = container.drawing_stream_names();

    let mut notes = vec![format!(
        "Alibre Design drawing (.AD_DRW): {sheet_count} sheet(s), {view_count} view(s), {} referenced model(s)",
        referenced.len()
    )];
    if !drawing_streams.is_empty() {
        notes.push(format!(
            "drawing streams present: {}",
            drawing_streams.join(", ")
        ));
    }
    notes.push(
        "document metadata, sheet/template records, and external model references are decoded; \
         2D drawing sheets, views, dimensions, and annotations remain untransferred"
            .to_owned(),
    );
    Ok(notes)
}

/// Decodes an Alibre Design `.AD_DRW` drawing into structured CADIR metadata
/// and explicit typed losses for unmodeled 2D drawing content.
pub(crate) fn decode_drawing<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    container: &AlibreContainer<'a>,
) -> Result<Decoded, CodecError> {
    let digest = Sha256Digest::digest(root.window());
    let classification = classify_drawing();
    let mut losses = container.deviation_losses();

    if ctx.container_only() {
        let mut attrs = BTreeMap::new();
        attrs.insert("alibre_document_kind".to_owned(), "drawing".to_owned());
        let ir = CadIr::decoded(SourceMeta::classified(
            classification.layers()?,
            named_entries("the alibre drawing", attrs)?,
        ));
        let mut body = DecodeBody::new(DecodeTransfer::ContainerOnly {});
        body.losses = losses;
        body.notes = inspect_notes(ctx, container)?;
        return Ok(Decoded {
            ir,
            body,
            source_fidelity: cadmpeg_ir::SourceFidelity::new(digest),
        });
    }

    let own_version = readable_part(ctx, || container.optional_stream(ctx, VERSION_STREAM))?
        .flatten()
        .and_then(references::version);
    let version_carried = own_version
        .as_ref()
        .is_some_and(|record| record.is_carried_version(references::DRAWING_KIND));

    let prop_read = readable_part(ctx, || container.optional_stream(ctx, PROPERTIES_STREAM))?
        .flatten()
        .and_then(properties::read_drawing);
    let prop_carried = prop_read.as_ref().is_some_and(|read| read.carried);

    let mut step_carried = false;
    let step_meta = match readable_part(ctx, || container.optional_stream(ctx, STEP_STREAM))? {
        Some(Some(stream)) => match ctx.run_part(|| crate::part21::parse(ctx, stream.window()))? {
            Ok(part) => {
                step_carried = true;
                if let Some(message) = part.unread.message() {
                    losses.push(AlibreLossCode::DrawingStreamUnread.note(message));
                }
                if let Some(message) = part.rounded_message() {
                    losses.push(AlibreLossCode::HistoryIntegerRounded.note(message));
                }
                let meta = extract_step_meta(&part)?;
                losses.extend(properties::disagreement_loss(&meta.disagreeing));
                Some(meta)
            }
            Err(error) => {
                let reason = match &error {
                    CodecError::Malformed(reason) => reason.clone(),
                    other => other.to_string(),
                };
                losses.push(AlibreLossCode::DrawingStreamUnread.note(format!(
                    "the STEP_DATA stream of the drawing could not be parsed: {reason}"
                )));
                None
            }
        },
        _ => None,
    };

    let constituents = readable_part(ctx, || container.optional_stream(ctx, CONSTITUENTS_STREAM))?
        .flatten()
        .map(references::constituents);
    losses.extend(
        constituents
            .as_ref()
            .and_then(references::Constituents::note)
            .map(|message| AlibreLossCode::DrawingStreamUnread.note(message)),
    );
    let constituents_carried = constituents.as_ref().is_some_and(|read| {
        read.damaged == 0 && references::repeats(&read.records, own_version.as_ref())
    });
    let constituents = constituents.map(|read| read.records);

    let referenced_models = collect_referenced_models(
        constituents.as_deref(),
        step_meta.as_ref().map_or(&[], |m| m.references.as_slice()),
    );

    let title = step_meta
        .as_ref()
        .and_then(|m| m.source_name.clone())
        .or_else(|| prop_read.as_ref().and_then(|p| p.title.clone()));
    let number = step_meta
        .as_ref()
        .and_then(|m| m.part_number.clone())
        .or_else(|| prop_read.as_ref().and_then(|p| p.number.clone()));
    let description = step_meta
        .as_ref()
        .and_then(|m| m.description.clone())
        .or_else(|| prop_read.as_ref().and_then(|p| p.description.clone()));
    let revision = step_meta
        .as_ref()
        .and_then(|m| m.revision.clone())
        .or_else(|| prop_read.as_ref().and_then(|p| p.revision.clone()));

    let sheet_count = step_meta.as_ref().map_or(0, |m| m.sheets.len());
    let view_count = step_meta.as_ref().map_or(0, |m| m.view_count);
    let dimension_count = step_meta.as_ref().map_or(0, |m| m.dimension_count);
    let annotation_count = step_meta.as_ref().map_or(0, |m| m.annotation_count);

    let mut attributes = BTreeMap::new();
    attributes.insert("alibre_document_kind".to_owned(), "drawing".to_owned());
    if let Some(version) = step_meta.as_ref().and_then(|m| m.product_version.clone()) {
        attributes.insert("product_version".to_owned(), version);
    }
    if let Some(read) = &prop_read {
        for (key, value) in &read.attributes {
            attributes
                .entry(key.clone())
                .or_insert_with(|| value.clone());
        }
    }
    if let Some(value) = &title {
        attributes.insert("drawing_title".to_owned(), value.clone());
    }
    if let Some(value) = &number {
        attributes.insert("drawing_number".to_owned(), value.clone());
    }
    if let Some(value) = &revision {
        attributes.insert("drawing_revision".to_owned(), value.clone());
    }
    if sheet_count > 0 {
        attributes.insert("drawing_sheet_count".to_owned(), sheet_count.to_string());
    }
    if view_count > 0 {
        attributes.insert("drawing_view_count".to_owned(), view_count.to_string());
    }
    if dimension_count > 0 {
        attributes.insert(
            "drawing_dimension_count".to_owned(),
            dimension_count.to_string(),
        );
    }
    if annotation_count > 0 {
        attributes.insert(
            "drawing_annotation_count".to_owned(),
            annotation_count.to_string(),
        );
    }
    if !referenced_models.is_empty() {
        attributes.insert(
            "drawing_referenced_model_count".to_owned(),
            referenced_models.len().to_string(),
        );
    }

    let mut ir = CadIr::decoded(SourceMeta::classified(
        classification.layers()?,
        named_entries("the alibre drawing", attributes)?,
    ));

    let mut template_by_step_id: BTreeMap<u32, (DrawingId, bool)> = BTreeMap::new();
    if let Some(meta) = &step_meta {
        for (idx, template_meta) in meta.templates.iter().enumerate() {
            ctx.charge_entities(1, "admit Alibre drawing template")?;
            let id = drawing_id("template", idx);
            let size = template_meta.size_mm.and_then(positive_sheet_size);
            let sized = size.is_some();
            let mut drawing = Drawing::new(
                id.clone(),
                DrawingDefinition::Template(Template {
                    size,
                    ..Template::new()
                }),
            );
            drawing.name = Some(template_meta.name.clone());
            drawing.unstated = Some(Unstated::Members);
            ir.model.drawings.push(drawing);
            template_by_step_id.insert(template_meta.step_id, (id, sized));
        }

        let mut set_sheets = Vec::with_capacity(meta.sheets.len());
        for (idx, sheet_meta) in meta.sheets.iter().enumerate() {
            ctx.charge_entities(1, "admit Alibre drawing sheet")?;
            let id = drawing_id("sheet", idx);
            let measured_size = sheet_meta.size_mm.and_then(positive_sheet_size);
            let linked = sheet_meta
                .template_step_id
                .and_then(|step_id| template_by_step_id.get(&step_id).cloned());
            // Per `drawings.size-of-sheet-and-template`, a sheet linked to a
            // sized template must leave its own `size` empty.
            let (template, size) = match linked {
                Some((template_id, true)) => (Some(template_id), None),
                Some((template_id, false)) => (Some(template_id), measured_size),
                None => (None, measured_size),
            };
            let mut drawing = Drawing::new(
                id.clone(),
                DrawingDefinition::Sheet(Sheet {
                    size,
                    template,
                    ..Sheet::new()
                }),
            );
            drawing.name = Some(sheet_meta.name.clone());
            drawing.unstated = Some(Unstated::Members);
            ir.model.drawings.push(drawing);
            set_sheets.push(SetSheet {
                number: NonBlankString::new(
                    idx.checked_add(1)
                        .ok_or_else(|| CodecError::malformed("drawing sheet index overflows"))?
                        .to_string(),
                ),
                ..SetSheet::new(id)
            });
        }

        if !set_sheets.is_empty() {
            ctx.charge_entities(1, "admit Alibre drawing set")?;
            let set_id = drawing_id("set", 0);
            ir.model.drawings.push(Drawing::new(
                set_id,
                DrawingDefinition::Set(DrawingSet {
                    number: number.as_deref().and_then(NonBlankString::new),
                    drawing_type: Some(cadmpeg_core::nonblank_literal!("drawing")),
                    revision: revision.as_deref().and_then(NonBlankString::new),
                    sheets: set_sheets,
                    ..DrawingSet::new()
                }),
            ));
        }
    }

    for (idx, model) in referenced_models.iter().enumerate() {
        ctx.charge_entities(1, "admit Alibre drawing referenced model")?;
        let mut ext = ExternalDocument::path(&model.path);
        ext.document_id = NonBlankString::new(model.document_id.clone());
        let mut definition = ProductDefinition::new(external_model_id(idx), Storage::External(ext));
        definition.source_name = Some(path_stem(&model.path).to_owned());
        definition.kind = match model.kind {
            1 | 7 => Some(ProductDefinitionKind::Part),
            2 => Some(ProductDefinitionKind::Assembly),
            _ => None,
        };
        definition.unstated = Some(Unstated::Members);
        ir.model.product_definitions.push(definition);
    }

    let root_document = own_version
        .as_ref()
        .map_or_else(ExternalDocument::default, |record| {
            ExternalDocument::document_id(record.document_id())
        });
    if let Some(definition) = ir.state_root_definition(ctx, root_definition_id(), root_document)? {
        definition.source_name = title;
        definition.description = description;
        definition.part_number = number;
        definition.units = step_meta
            .as_ref()
            .and_then(|meta| meta.display_units.system());
        definition.unstated = Some(Unstated::Members);
    }

    let sheet_loss = if let Some(meta) = step_meta.as_ref().filter(|m| !m.sheets.is_empty()) {
        let names = format_examples(meta.sheets.iter().map(|s| s.name.clone()));
        format!(
            "Alibre drawing declares {} sheet(s) ({names}); 2D sheet geometry, borders, and \
             title-block graphics are not transferred",
            meta.sheets.len()
        )
    } else {
        "Alibre drawing 2D sheet layouts, borders, and title-block graphics are not transferred"
            .to_owned()
    };
    losses.push(AlibreLossCode::DrawingSheetsNotTransferred.note(sheet_loss));

    let view_loss = if view_count > 0 {
        let suffix = step_meta
            .as_ref()
            .filter(|m| !m.view_names.is_empty())
            .map(|m| format!(" ({})", format_examples(m.view_names.iter().cloned())))
            .unwrap_or_default();
        format!(
            "Alibre drawing declares {view_count} view(s){suffix}; 2D projected, section, detail, \
             and auxiliary views are not transferred"
        )
    } else {
        "Alibre drawing 2D views (orthographic, section, detail, and auxiliary) are not transferred"
            .to_owned()
    };
    losses.push(AlibreLossCode::DrawingViewsNotTransferred.note(view_loss));

    let dimension_loss = if dimension_count > 0 {
        format!(
            "Alibre drawing declares {dimension_count} dimension(s); 2D drawing dimensions and \
             tolerances are not transferred"
        )
    } else {
        "Alibre drawing 2D dimensions and tolerances are not transferred".to_owned()
    };
    losses.push(AlibreLossCode::DrawingDimensionsNotTransferred.note(dimension_loss));

    let annotation_loss = if annotation_count > 0 {
        format!(
            "Alibre drawing declares {annotation_count} annotation or table record(s); 2D notes, \
             callouts, balloons, symbols, hatches, and tables are not transferred"
        )
    } else {
        "Alibre drawing 2D annotations, notes, symbols, hatches, and tables are not transferred"
            .to_owned()
    };
    losses.push(AlibreLossCode::DrawingAnnotationsNotTransferred.note(annotation_loss));

    if !referenced_models.is_empty() {
        let names = format_examples(referenced_models.iter().map(|m| {
            let stem = path_stem(&m.path);
            if m.document_id.is_empty() {
                stem.to_owned()
            } else {
                format!("{stem} ({})", m.document_id)
            }
        }));
        losses.push(AlibreLossCode::DrawingModelsExternal.note(format!(
            "{} referenced 3D model(s) remain external and are not expanded: {names}",
            referenced_models.len()
        )));
    }

    let carried: Vec<&str> = [
        (STEP_STREAM, step_carried),
        (VERSION_STREAM, version_carried),
        (PROPERTIES_STREAM, prop_carried),
        (CONSTITUENTS_STREAM, constituents_carried),
    ]
    .into_iter()
    .filter_map(|(stream, carried)| carried.then_some(stream))
    .collect();
    if let Some(note) = container.undecoded_streams_loss(ctx, &carried)? {
        losses.push(note);
    }

    let mut body = DecodeBody::new(DecodeTransfer::at(DecodeDepth::Design, false));
    body.losses = losses;
    body.notes = inspect_notes(ctx, container)?;
    Ok(Decoded {
        ir,
        body,
        source_fidelity: cadmpeg_ir::SourceFidelity::new(digest),
    })
}
