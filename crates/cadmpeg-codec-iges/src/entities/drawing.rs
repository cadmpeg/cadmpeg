// SPDX-License-Identifier: Apache-2.0
//! Views, drawings, and view-dependent presentation relationships.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use super::geometry::ProjectionOutcome;
use super::properties::{
    attached_properties, attached_property, property_value, PropertyRead, PropertyValue,
};
use super::structure::has_association_back_pointer;

use crate::directory::{negated_target, stated_target, DirectoryEntry, Subordinate, UseFlag};
use crate::global::{GlobalTable, ProjectedGlobal};
use crate::loss::IgesLossCode;
use crate::parameter::{ParameterRecord, TrailingPointerAnalysis};
use crate::profile::{color_definition_type, line_font_definition_type};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, Placed, Sheet, SheetSize, View};
use cadmpeg_ir::ids::DrawingId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, PositiveLength, PositiveReal};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector, NonzeroVector};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet};

fn finite_vector(record: &ParameterRecord, start: usize) -> Option<FiniteVector<3>> {
    let values = [
        record.number_or(start, 0.0)?,
        record.number_or(start.checked_add(1_usize)?, 0.0)?,
        record.number_or(start.checked_add(2_usize)?, 0.0)?,
    ];
    FiniteVector::new(values)
}

fn has_in_plane_component(normal: [f64; 3], up: [f64; 3]) -> bool {
    let normal_scale = normal.iter().map(|value| value.abs()).fold(0.0, f64::max);
    let up_scale = up.iter().map(|value| value.abs()).fold(0.0, f64::max);
    if normal_scale == 0.0 || up_scale == 0.0 {
        return false;
    }
    let normal = normal.map(|value| value / normal_scale);
    let up = up.map(|value| value / up_scale);
    let cross = [
        normal[1] * up[2] - normal[2] * up[1],
        normal[2] * up[0] - normal[0] * up[2],
        normal[0] * up[1] - normal[1] * up[0],
    ];
    cross.iter().any(|value| *value != 0.0)
}

fn depth_clipping_valid(value: i64) -> bool {
    matches!(value, 0..=3)
}

fn display_flag_valid(value: i64) -> bool {
    matches!(value, 0..=1)
}

fn standard_line_font_valid(value: i64) -> bool {
    matches!(value, 1..=5)
}

fn standard_color_valid(value: i64) -> bool {
    matches!(value, 0..=8)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DirectoryMetadataValidity {
    Canonical,
    Noncanonical,
    Invalid,
}

fn drawing_directory_validity(
    entry: &DirectoryEntry,
    global_table: GlobalTable,
) -> DirectoryMetadataValidity {
    if !(entry.entity_type == 404
        && matches!(entry.form, 0 | 1)
        && entry.status.subordinate() == Some(Subordinate::Independent))
    {
        return DirectoryMetadataValidity::Invalid;
    }
    match global_table {
        GlobalTable::V4_0 | GlobalTable::Legacy => {
            if entry.status.use_flag(global_table) == Some(UseFlag::Geometry) {
                DirectoryMetadataValidity::Invalid
            } else {
                DirectoryMetadataValidity::Canonical
            }
        }
        GlobalTable::V5_0 | GlobalTable::V5Later => {
            let canonical_use = entry.status.use_flag(global_table) == Some(UseFlag::Annotation);
            let noncanonical_use = entry.status.use_flag(global_table) == Some(UseFlag::Definition);
            if !(canonical_use || noncanonical_use) {
                return DirectoryMetadataValidity::Invalid;
            }
            let canonical_fields = entry.structure == 0
                && entry.line_font.is_none_or(|value| value == 0)
                && entry.line_weight.is_none_or(|value| value == 0)
                && entry.color.is_none_or(|value| value == 0);
            if canonical_use && canonical_fields {
                DirectoryMetadataValidity::Canonical
            } else {
                DirectoryMetadataValidity::Noncanonical
            }
        }
    }
}

fn view_directory_valid(entry: &DirectoryEntry, global_table: GlobalTable) -> bool {
    entry.entity_type == 410
        && matches!(entry.form, 0 | 1)
        && match global_table {
            GlobalTable::V4_0 | GlobalTable::Legacy => {
                entry.status.use_flag(global_table) != Some(UseFlag::Geometry)
            }
            GlobalTable::V5_0 | GlobalTable::V5Later => {
                entry.status.use_flag(global_table) == Some(UseFlag::Annotation)
            }
        }
}

fn views_visible_directory_valid(entry: &DirectoryEntry, global_table: GlobalTable) -> bool {
    entry.entity_type == 402
        && matches!(entry.form, 3 | 4 | 19)
        && crate::profile::envelope_a_admits(entry.entity_type, entry.form, global_table)
        && entry.status.subordinate() == Some(Subordinate::Independent)
        && (!matches!(global_table, GlobalTable::V5_0 | GlobalTable::V5Later)
            || entry.status.use_flag(global_table) == Some(UseFlag::Annotation))
}

fn clipping_plane_validity(
    entry: &DirectoryEntry,
    global_table: GlobalTable,
) -> DirectoryMetadataValidity {
    if entry.entity_type != 108 {
        return DirectoryMetadataValidity::Invalid;
    }
    match global_table {
        GlobalTable::V4_0 => {
            if matches!(
                entry.status.use_flag(global_table),
                Some(
                    UseFlag::Geometry
                        | UseFlag::Annotation
                        | UseFlag::Definition
                        | UseFlag::Parametric
                )
            ) {
                DirectoryMetadataValidity::Canonical
            } else {
                DirectoryMetadataValidity::Invalid
            }
        }
        _ => match entry.status.use_flag(global_table) {
            Some(UseFlag::Annotation) => DirectoryMetadataValidity::Canonical,
            Some(UseFlag::Definition) => DirectoryMetadataValidity::Noncanonical,
            _ => DirectoryMetadataValidity::Invalid,
        },
    }
}

pub(super) fn project(
    directory: &[DirectoryEntry],
    parameters: &[ParameterRecord],
    trailing_pointer_analysis: &BTreeMap<u32, TrailingPointerAnalysis>,
    global: &ProjectedGlobal,
    ctx: &DecodeContext<'_>,
    pending: &mut Vec<PendingDrawing>,
) -> Result<ProjectionOutcome, CodecError> {
    let records = crate::parameter::by_directory(parameters);
    let entries = crate::directory::seq_index(directory);
    let mut decoded = BTreeSet::new();
    let mut losses = Vec::new();
    let mut view_transforms = BTreeMap::new();

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 406 && matches!(entry.form, 16 | 17))
    {
        let Some(record) = super::require_entity_finding_record(&records, entry, &mut losses)
        else {
            continue;
        };
        if property_value(entry.form, record).is_some() {
            decoded.insert(entry.sequence);
        } else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("drawing size or unit property fields are invalid"),
            );
        }
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 404 && matches!(entry.form, 0 | 1))
    {
        let Some(record) = super::require_entity_finding_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let properties = attached_properties(trailing_pointer_analysis, record.directory_sequence);
        for form in [15, 16, 17] {
            if matches!(
                attached_property(properties, form, &entries, &records),
                PropertyRead::Conflicting
            ) {
                super::push_attributed_loss(
                    &mut losses,
                    entry,
                    IgesLossCode::DrawingPropertyAmbiguous,
                    format_args!(
                        "IGES drawing has conflicting valid Type 406 Form {form} properties"
                    ),
                );
            }
        }
        let view_count = drawing_view_count(record);
        let width: usize = if entry.form == 0 { 3 } else { 4 };
        let views_valid = view_count.is_some_and(|count| {
            (0..count).all(|index| {
                (|| -> Option<()> {
                    let start: usize = index.checked_mul(width)?.checked_add(2_usize)?;
                    let view = super::pointer(record, start)
                        .and_then(|sequence| entries.get(sequence).copied())?;
                    if view.entity_type != 410 || !view.status.is_logically_dependent() {
                        return None;
                    }
                    record.number(start.checked_add(1_usize)?)?;
                    record.number(start.checked_add(2_usize)?)?;
                    if entry.form != 0 {
                        let angle_index = start.checked_add(3_usize)?;
                        match record.value(angle_index) {
                            None | Some(crate::parameter::TokenValue::Omitted) => {}
                            _ => {
                                record.number(angle_index)?;
                            }
                        }
                    }
                    Some(())
                })()
                .is_some()
            })
        });
        let annotation_count_index = view_count
            .and_then(|count| count.checked_mul(width))
            .and_then(|span| span.checked_add(2_usize));
        let annotations_valid = annotation_count_index.is_some_and(|annotation_count_index| {
            record.count(annotation_count_index).is_some_and(|count| {
                annotation_count_index
                    .checked_add(1_usize)
                    .and_then(|start| start.checked_add(count).map(|end| (start, end)))
                    .is_some_and(|(start, end)| {
                        (start..end).all(|index| {
                            super::pointer(record, index)
                                .and_then(|sequence| entries.get(sequence).copied())
                                .is_some_and(|annotation| {
                                    annotation.status.use_flag(global.global_table())
                                        == Some(UseFlag::Annotation)
                                        && annotation.status.is_physically_dependent()
                                })
                        })
                    })
            })
        });
        let directory_validity = drawing_directory_validity(entry, global.global_table());
        if directory_validity != DirectoryMetadataValidity::Invalid
            && views_valid
            && annotations_valid
        {
            if directory_validity == DirectoryMetadataValidity::Noncanonical {
                super::push_attributed_loss(
                    &mut losses,
                    entry,
                    IgesLossCode::DirectoryMetadataNoncanonical,
                    format_args!(
                        "Directory D{} Type 404 uses noncanonical entity-use flag or display \
                         fields; drawing retained",
                        entry.sequence
                    ),
                );
            }
            decoded.insert(entry.sequence);
        } else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("drawing view placements or drawing-space annotations are invalid"),
            );
        }
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 410 && matches!(entry.form, 0 | 1))
    {
        let Some(record) = super::require_entity_finding_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let view_number_valid = record.integer_or(1, 0).is_some();
        let scale_valid = record
            .number_or(2, if entry.form == 0 { 1.0 } else { 0.0 })
            .is_some_and(|value| value.is_finite() && value > 0.0);
        let mut noncanonical_clipping_planes = Vec::new();
        let form_valid = if entry.form == 0 {
            let transform_valid = if entry.transform == 0 {
                true
            } else {
                let target_valid = stated_target(entry.transform, &entries)
                    .is_some_and(|target| target.entity_type == 124 && target.form == 0);
                if target_valid {
                    if let Some(transform) = super::try_entry_transform(
                        entry,
                        &entries,
                        &records,
                        global.matrix_context(),
                        ctx,
                    )? {
                        view_transforms.insert(entry.sequence, transform);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            let clipping_valid = (3..=8).all(|index| {
                record.integer_or(index, 0).is_some_and(|value| {
                    value == 0
                        || stated_target(value, &entries).is_some_and(|target| {
                            match clipping_plane_validity(target, global.global_table()) {
                                DirectoryMetadataValidity::Canonical => true,
                                DirectoryMetadataValidity::Noncanonical => {
                                    noncanonical_clipping_planes.push(target.sequence);
                                    true
                                }
                                DirectoryMetadataValidity::Invalid => false,
                            }
                        })
                })
            });
            transform_valid && clipping_valid
        } else {
            let normal = finite_vector(record, 3);
            let reference = finite_vector(record, 6);
            let center = finite_vector(record, 9);
            let up = finite_vector(record, 12);
            let vectors_valid = normal
                .zip(up)
                .is_some_and(|(normal, up)| has_in_plane_component(normal.get(), up.get()));
            let window_valid = (15..=19).all(|index| record.number_or(index, 0.0).is_some())
                && record
                    .number_or(16, 0.0)
                    .zip(record.number_or(17, 0.0))
                    .is_some_and(|(min, max)| min < max)
                && record
                    .number_or(18, 0.0)
                    .zip(record.number_or(19, 0.0))
                    .is_some_and(|(min, max)| min < max);
            let depth = record
                .integer_or(20, 0)
                .filter(|value| depth_clipping_valid(*value));
            let depth_values_valid = (21..=22).all(|index| record.number_or(index, 0.0).is_some())
                && (depth != Some(3)
                    || record
                        .number_or(21, 0.0)
                        .zip(record.number_or(22, 0.0))
                        .is_some_and(|(min, max)| min < max));
            entry.transform == 0
                && reference.is_some()
                && center.is_some()
                && vectors_valid
                && window_valid
                && depth.is_some()
                && depth_values_valid
        };
        if view_directory_valid(entry, global.global_table())
            && view_number_valid
            && scale_valid
            && form_valid
        {
            for plane_sequence in noncanonical_clipping_planes {
                super::push_attributed_loss(
                    &mut losses,
                    entry,
                    IgesLossCode::DirectoryMetadataNoncanonical,
                    format_args!(
                        "Directory D{} Type 410 clipping plane D{plane_sequence} entity-use flag \
                         is not annotation; view retained",
                        entry.sequence
                    ),
                );
            }
            decoded.insert(entry.sequence);
        } else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!(
                    "view number, projection, transform, scale, or clipping fields are invalid"
                ),
            );
        }
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 402 && entry.form == 19)
    {
        let Some(record) = super::require_entity_finding_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let count = record.count(1).filter(|count| *count > 0);
        let mut last_view = None;
        let mut closed_views = BTreeSet::new();
        let mut last_breakpoint: Option<FiniteReal> = None;
        let blocks_valid = if let Some(count) = count {
            let mut valid = true;
            for index in 0..count {
                let Some(start) = index
                    .checked_mul(6_usize)
                    .and_then(|offset| offset.checked_add(2_usize))
                else {
                    valid = false;
                    break;
                };
                let (Some(i1), Some(i2), Some(i3), Some(i4), Some(i5)) = (
                    start.checked_add(1_usize),
                    start.checked_add(2_usize),
                    start.checked_add(3_usize),
                    start.checked_add(4_usize),
                    start.checked_add(5_usize),
                ) else {
                    valid = false;
                    break;
                };
                let view = super::pointer(record, start).filter(|sequence| {
                    entries
                        .get(*sequence)
                        .is_some_and(|target| target.entity_type == 410)
                });
                if view != last_view {
                    if let Some(previous) = last_view {
                        closed_views.insert(previous);
                    }
                    last_breakpoint = None;
                }
                let view_order_valid = view.is_some_and(|view| !closed_views.contains(&view));
                let breakpoint = record.number(i1).and_then(FiniteReal::new);
                let breakpoint_order_valid = breakpoint.is_some_and(|value| {
                    last_breakpoint.is_none_or(|previous| value.get() > previous.get())
                });
                last_view = view;
                last_breakpoint = breakpoint;
                let display_valid = record.integer(i2).is_some_and(display_flag_valid);
                let color_valid = match record.value(i3) {
                    None | Some(crate::parameter::TokenValue::Omitted) => true,
                    _ => record.integer(i3).is_some_and(|value| {
                        standard_color_valid(value)
                            || negated_target(value, &entries).is_some_and(|target| {
                                color_definition_type(target.entity_type, target.form)
                            })
                    }),
                };
                let font_valid = match record.value(i4) {
                    None | Some(crate::parameter::TokenValue::Omitted) => true,
                    _ => record.integer(i4).is_some_and(|value| {
                        value == 0
                            || standard_line_font_valid(value)
                            || negated_target(value, &entries).is_some_and(|target| {
                                line_font_definition_type(target.entity_type, target.form)
                            })
                    }),
                };
                let weight_valid = match record.value(i5) {
                    None | Some(crate::parameter::TokenValue::Omitted) => true,
                    _ => record.integer(i5).is_some_and(|value| value >= 0),
                };
                if !(view_order_valid
                    && breakpoint_order_valid
                    && display_valid
                    && color_valid
                    && font_valid
                    && weight_valid)
                {
                    valid = false;
                    break;
                }
            }
            valid
        } else {
            false
        };
        if views_visible_directory_valid(entry, global.global_table()) && blocks_valid {
            decoded.insert(entry.sequence);
        } else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!(
                    "segmented-view blocks, grouping, breakpoints, or display fields are invalid"
                ),
            );
        }
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 402 && matches!(entry.form, 3 | 4))
    {
        let Some(record) = super::require_entity_finding_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let view_count = record.count(1).filter(|count| *count > 0);
        let entity_count =
            crate::parameter::view_visibility_entity_count(record, global.global_table());
        let block_width: usize = if entry.form == 3 { 1 } else { 5 };
        let views_valid = view_count.is_some_and(|count| {
            (0..count).all(|index| {
                (|| -> Option<()> {
                    let start: usize = index.checked_mul(block_width)?.checked_add(3_usize)?;
                    let view = super::pointer(record, start)
                        .and_then(|sequence| entries.get(sequence).copied())?;
                    if view.entity_type != 410
                        || !records.get(&view.sequence).is_some_and(|view_record| {
                            has_association_back_pointer(
                                view_record,
                                entry.sequence,
                                trailing_pointer_analysis,
                            )
                        })
                    {
                        return None;
                    }
                    if entry.form != 3 {
                        let line_font = record.integer(start.checked_add(1_usize)?)?;
                        let definition = record.integer(start.checked_add(2_usize)?)?;
                        let color = record.integer_or(start.checked_add(3_usize)?, 0)?;
                        let weight = record.integer(start.checked_add(4_usize)?)?;
                        let font_ok = line_font == 0 || standard_line_font_valid(line_font);
                        let definition_ok = if line_font == 0 {
                            stated_target(definition, &entries).is_some_and(|target| {
                                line_font_definition_type(target.entity_type, target.form)
                            })
                        } else {
                            definition == 0
                        };
                        let color_ok = standard_color_valid(color)
                            || negated_target(color, &entries).is_some_and(|target| {
                                color_definition_type(target.entity_type, target.form)
                            });
                        if !(font_ok && definition_ok && color_ok && weight >= 0) {
                            return None;
                        }
                    }
                    Some(())
                })()
                .is_some()
            })
        });
        let entities_valid = view_count
            .zip(entity_count)
            .and_then(|(views, count)| {
                let start = views.checked_mul(block_width)?.checked_add(3_usize)?;
                let end = start.checked_add(count)?;
                Some(start..end)
            })
            .is_some_and(|range| {
                range.into_iter().all(|index| {
                    super::pointer(record, index)
                        .is_some_and(|sequence| entries.contains_key(sequence))
                })
            });
        if views_visible_directory_valid(entry, global.global_table())
            && views_valid
            && entities_valid
        {
            decoded.insert(entry.sequence);
        } else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("view-visibility blocks, display overrides, entities, or back pointers are invalid"),
            );
        }
    }

    let drawings = Drawings {
        records: &records,
        entries: &entries,
        trailing_pointer_analysis,
    };
    let units = drawing_units(directory, &drawings, &decoded, global, &mut losses);
    let view_units = view_units(directory, &records, &decoded, &units);
    let views = project_views(
        directory,
        &records,
        &Views {
            decoded: &decoded,
            transforms: &view_transforms,
            units: &view_units,
            global,
        },
        pending,
        &mut losses,
    );
    project_sheets(
        directory,
        &drawings,
        &decoded,
        &units,
        &views,
        pending,
        &mut losses,
    );

    Ok(ProjectionOutcome { decoded, losses })
}

fn drawing_id(sequence: u32) -> DrawingId {
    crate::ids::drawing(&crate::ids::Stem::directory(sequence))
}

struct ViewFrame {
    direction: NonzeroVector<3>,
    x_direction: NonzeroVector<3>,
    origin: FinitePoint3,
}

fn view_frame(model_to_view: Transform) -> Result<ViewFrame, &'static str> {
    const NO_FRAME: &str = "the model-to-view transformation gives no view frame";
    let [x_row, y_row, z_row] = model_to_view.affine_rows();
    let axis = |row: [f64; 4]| NonzeroVector::new([row[0], row[1], row[2]]);
    let determinant = x_row[0] * (y_row[1] * z_row[2] - y_row[2] * z_row[1])
        - x_row[1] * (y_row[0] * z_row[2] - y_row[2] * z_row[0])
        + x_row[2] * (y_row[0] * z_row[1] - y_row[1] * z_row[0]);
    if determinant.is_finite() && determinant < 0.0 {
        return Err(
            "the model-to-view transformation reflects, so its view frame is not right-handed",
        );
    }
    Ok(ViewFrame {
        direction: axis(z_row).ok_or(NO_FRAME)?,
        x_direction: axis(x_row).ok_or(NO_FRAME)?,
        origin: model_to_view
            .try_inverse_affine()
            .ok()
            .and_then(|inverse| inverse.apply_point(Point3::new(0.0, 0.0, 0.0)))
            .ok_or(NO_FRAME)?,
    })
}

pub(crate) struct PendingDrawing {
    drawing: Drawing,
    /// The entities that a sheet lists among its annotations.
    annotations: Vec<u32>,
    /// The millimetre length of the drawing-space unit of a sheet, where it
    /// resolves.
    unit: Option<f64>,
    /// Where the source states the record.
    provenance: cadmpeg_ir::SourceProvenance,
}

/// The sheet that lists an annotation, and the millimetre length of its
/// drawing-space unit where that resolves.
pub(super) type SheetSpace = (DrawingId, Option<f64>);

/// The first sheet of `pending` that lists each annotation.
pub(super) fn sheet_spaces(pending: &[PendingDrawing]) -> BTreeMap<u32, SheetSpace> {
    let mut spaces = BTreeMap::new();
    for sheet in pending {
        for annotation in &sheet.annotations {
            spaces
                .entry(*annotation)
                .or_insert_with(|| (sheet.drawing.id.clone(), sheet.unit));
        }
    }
    spaces
}

/// Charges each sheet of `pending` for the annotations that it lists and
/// that are not among `placed`, the annotations placed on the first sheet
/// that lists them.
pub(super) fn settle_annotations(
    pending: &mut [PendingDrawing],
    placed: &BTreeSet<u32>,
    losses: &mut Vec<LossNote>,
) {
    let spaces = sheet_spaces(pending);
    for sheet in pending {
        let left = sheet
            .annotations
            .iter()
            .filter(|&annotation| {
                !placed.contains(annotation)
                    || spaces
                        .get(annotation)
                        .is_none_or(|(on, _)| *on != sheet.drawing.id)
            })
            .count();
        if left == 0 {
            continue;
        }
        sheet.drawing.unstated = Some(Unstated::Members);
        losses.push(
            IgesLossCode::DrawingAnnotationsNotProjected
                .note(format!(
                    "the {left} drawing-space annotation(s) of the drawing are not stated"
                ))
                .with_provenance(sheet.provenance.clone()),
        );
    }
}

/// The number of views that the Type 404 drawing `record` places. An omitted
/// count is zero.
fn drawing_view_count(record: &ParameterRecord) -> Option<usize> {
    record
        .count(1)
        .or_else(|| (record.integer_or(1, 0) == Some(0)).then_some(0))
}

/// The entities that the Type 404 drawing `record` of form `form` lists
/// among its annotations. A view count that does not read lists nothing.
pub(super) fn listed_annotations(record: &ParameterRecord, form: i64) -> Vec<u32> {
    let width = match form {
        0 => 3,
        1 => 4,
        _ => return Vec::new(),
    };
    let Some(count_index) = drawing_view_count(record)
        .and_then(|views| views.checked_mul(width))
        .and_then(|span| span.checked_add(2))
    else {
        return Vec::new();
    };
    let Some(count) = record.count(count_index) else {
        return Vec::new();
    };
    let Some(start) = count_index.checked_add(1_usize) else {
        return Vec::new();
    };
    let Some(end) = start.checked_add(count) else {
        return Vec::new();
    };
    (start..end)
        .filter_map(|index| super::pointer(record, index))
        .collect()
}

/// States each record of `pending` that the entity budget left by every other
/// record admits, in order. Each record takes one entity and a refused one
/// takes none, so once a view is refused every later record is refused too,
/// and no stated sheet places a view whose record is not stated.
pub(crate) fn admit(
    ir: &mut CadIr,
    pending: Vec<PendingDrawing>,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) {
    for PendingDrawing {
        mut drawing,
        provenance,
        ..
    } in pending
    {
        if !crate::depth::delivers_native_arenas(ctx) {
            drawing.native_ref = None;
        }
        if super::admit_last(ctx, losses, 1, "admit IGES drawing record", |reason| {
            IgesLossCode::DrawingRecordNotProjected
                .note(format!("the record {reason}"))
                .with_provenance(provenance)
        }) {
            ir.model.drawings.push(drawing);
        }
    }
}

fn drawing_units(
    directory: &[DirectoryEntry],
    drawings: &Drawings<'_>,
    decoded: &BTreeSet<u32>,
    global: &ProjectedGlobal,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<u32, Option<f64>> {
    directory
        .iter()
        .filter(|entry| entry.entity_type == 404 && decoded.contains(&entry.sequence))
        .filter_map(|entry| {
            let record = drawings.records.get(&entry.sequence).copied()?;
            Some((
                entry.sequence,
                drawings.unit_mm(entry, record, global, losses),
            ))
        })
        .collect()
}

#[derive(Clone, Copy)]
enum ViewUnit {
    Placed(f64),
    Unplaced,
    Unresolved,
}

fn view_units(
    directory: &[DirectoryEntry],
    records: &BTreeMap<u32, &ParameterRecord>,
    decoded: &BTreeSet<u32>,
    units: &BTreeMap<u32, Option<f64>>,
) -> BTreeMap<u32, ViewUnit> {
    let mut placing: BTreeMap<u32, Vec<Option<f64>>> = BTreeMap::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 404 && decoded.contains(&entry.sequence))
    {
        let (Some(record), Some(&unit)) =
            (records.get(&entry.sequence), units.get(&entry.sequence))
        else {
            continue;
        };
        let width: usize = if entry.form == 0 { 3 } else { 4 };
        for index in 0..drawing_view_count(record).unwrap_or_default() {
            let Some(field) = index
                .checked_mul(width)
                .and_then(|offset| offset.checked_add(2_usize))
            else {
                break;
            };
            if let Some(view) = super::pointer(record, field) {
                placing.entry(view).or_default().push(unit);
            }
        }
    }
    directory
        .iter()
        .filter(|entry| entry.entity_type == 410 && decoded.contains(&entry.sequence))
        .map(|entry| {
            let unit = match placing.get(&entry.sequence).map(Vec::as_slice) {
                None | Some([]) => ViewUnit::Unplaced,
                Some([first, rest @ ..]) => first
                    .filter(|unit| rest.iter().all(|other| *other == Some(*unit)))
                    .map_or(ViewUnit::Unresolved, ViewUnit::Placed),
            };
            (entry.sequence, unit)
        })
        .collect()
}

struct Views<'a> {
    decoded: &'a BTreeSet<u32>,
    transforms: &'a BTreeMap<u32, Transform>,
    units: &'a BTreeMap<u32, ViewUnit>,
    global: &'a ProjectedGlobal,
}

/// Builds the view record of each decoded Type 410 Form 0 view, and the
/// native record of each decoded Type 410 Form 1 view, into `pending`, and
/// returns the record id of each, by Directory sequence.
fn project_views(
    directory: &[DirectoryEntry],
    records: &BTreeMap<u32, &ParameterRecord>,
    views_of: &Views<'_>,
    pending: &mut Vec<PendingDrawing>,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<u32, DrawingId> {
    let mut views = BTreeMap::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 410 && views_of.decoded.contains(&entry.sequence))
    {
        let id = drawing_id(entry.sequence);
        let mut state = |definition: DrawingDefinition, unstated: bool| {
            let mut drawing = Drawing::new(id.clone(), definition);
            drawing.native_ref = Some(super::entity_record(entry.sequence));
            drawing.unstated = unstated.then_some(Unstated::Members);
            pending.push(PendingDrawing {
                annotations: Vec::new(),
                unit: None,
                drawing,
                provenance: entry.loss_provenance(),
            });
            views.insert(entry.sequence, id.clone());
        };
        if entry.form != 0 {
            super::push_attributed_loss(
                losses,
                entry,
                IgesLossCode::DrawingRecordNotProjected,
                format_args!(
                    "the view is a native drawing record: the perspective view entity is \
                     untested in IGES 5.3, so the decoder states no reading of it"
                ),
            );
            state(
                DrawingDefinition::Native {
                    native_type: NonBlankString::new("Perspective View".to_owned()),
                },
                false,
            );
            continue;
        }
        let transform = views_of
            .transforms
            .get(&entry.sequence)
            .copied()
            .unwrap_or_else(Transform::identity);
        let frame = match view_frame(transform) {
            Ok(frame) => frame,
            Err(reason) => {
                super::push_attributed_loss(
                    losses,
                    entry,
                    IgesLossCode::DrawingRecordNotProjected,
                    format_args!("the view has no neutral view record: {reason}"),
                );
                continue;
            }
        };
        let stored = records
            .get(&entry.sequence)
            .and_then(|record| record.number_or(2, 1.0))
            .unwrap_or(1.0);
        let scale = view_scale(entry, stored, views_of, losses);
        let clipped = records
            .get(&entry.sequence)
            .is_some_and(|record| (3..=8).any(|index| record.integer_or(index, 0) != Some(0)));
        if clipped {
            super::push_attributed_loss(
                losses,
                entry,
                IgesLossCode::ViewClippingNotProjected,
                format_args!("the view's clipping planes are not stated"),
            );
        }
        state(
            DrawingDefinition::View(Box::new(View {
                scale,
                direction: Some(frame.direction),
                x_direction: Some(frame.x_direction),
                origin: Some(frame.origin),
                ..View::default()
            })),
            clipped,
        );
    }
    views
}

fn view_scale(
    entry: &DirectoryEntry,
    stored: f64,
    views_of: &Views<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<PositiveReal> {
    let unit = match views_of.units.get(&entry.sequence).copied() {
        Some(ViewUnit::Placed(unit)) => unit,
        Some(ViewUnit::Unplaced) | None => {
            super::push_attributed_loss(
                losses,
                entry,
                IgesLossCode::ViewScaleUnitAssumed,
                format_args!(
                    "no decoded drawing places the view, so its scale is read with the model \
                     unit as its drawing unit"
                ),
            );
            views_of.global.unit_mm()
        }
        Some(ViewUnit::Unresolved) => {
            super::push_attributed_loss(
                losses,
                entry,
                IgesLossCode::DrawingUnitsUnresolved,
                format_args!(
                    "the decoded drawings that place the view resolve no one drawing unit, so the \
                     view states no scale"
                ),
            );
            return None;
        }
    };
    let value = stored * unit / views_of.global.length_factor_mm();
    let scale = PositiveReal::new(value);
    if scale.is_none() {
        let reason = if value.is_finite() {
            "is not positive"
        } else {
            "is not finite"
        };
        super::push_attributed_loss(
            losses,
            entry,
            IgesLossCode::DrawingValueUnusable,
            format_args!("the view scale {reason} in sheet millimetres"),
        );
    }
    scale
}

struct Drawings<'a> {
    records: &'a BTreeMap<u32, &'a ParameterRecord>,
    entries: &'a crate::directory::SeqIndex<&'a DirectoryEntry>,
    trailing_pointer_analysis: &'a BTreeMap<u32, TrailingPointerAnalysis>,
}

impl Drawings<'_> {
    fn properties(&self, record: &ParameterRecord) -> Option<&[u32]> {
        match self
            .trailing_pointer_analysis
            .get(&record.directory_sequence)
        {
            Some(TrailingPointerAnalysis::Unambiguous(groups)) => Some(groups.properties()),
            None | Some(TrailingPointerAnalysis::Macro) => Some(&[]),
            Some(TrailingPointerAnalysis::Ambiguous { candidates: 0, .. }) => {
                let form = self
                    .entries
                    .get(record.directory_sequence)
                    .map_or(0, |entry| entry.form);
                (record.tokens().len() <= crate::parameter::drawing_primary_end(record, form))
                    .then_some(&[][..])
            }
            Some(_) => None,
        }
    }

    fn property(&self, record: &ParameterRecord, form: i64) -> Option<PropertyRead<'_>> {
        let properties = self.properties(record)?;
        Some(attached_property(
            properties,
            form,
            self.entries,
            self.records,
        ))
    }

    fn unit_mm(
        &self,
        entry: &DirectoryEntry,
        record: &ParameterRecord,
        global: &ProjectedGlobal,
        losses: &mut Vec<LossNote>,
    ) -> Option<f64> {
        let reason = match self.property(record, 17) {
            Some(PropertyRead::Absent) => return Some(global.unit_mm()),
            Some(PropertyRead::Value {
                value: PropertyValue::Units(flag, name),
                ..
            }) => {
                let factor = crate::global::drawing_unit_factor_mm(flag, name);
                if factor.is_some() {
                    return factor;
                }
                "the drawing-units property names no known unit; the view placements and the \
                 size are not stated"
            }
            Some(PropertyRead::Value { .. } | PropertyRead::Unreadable) => {
                "the drawing names no drawing-units property that reads; the view placements \
                 and the size are not stated"
            }
            Some(PropertyRead::Conflicting) => {
                "the drawing names drawing-units properties that do not state one unit; the view \
                 placements and the size are not stated"
            }
            None => {
                "the property pointers of the drawing do not read; the view placements, the size, \
                 and the name are not stated"
            }
        };
        super::push_attributed_loss(
            losses,
            entry,
            IgesLossCode::DrawingUnitsUnresolved,
            format_args!("{reason}"),
        );
        None
    }
}

fn project_sheets(
    directory: &[DirectoryEntry],
    drawings: &Drawings<'_>,
    decoded: &BTreeSet<u32>,
    units: &BTreeMap<u32, Option<f64>>,
    views: &BTreeMap<u32, DrawingId>,
    pending: &mut Vec<PendingDrawing>,
    losses: &mut Vec<LossNote>,
) {
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 404 && decoded.contains(&entry.sequence))
    {
        let Some(record) = drawings.records.get(&entry.sequence).copied() else {
            continue;
        };
        let unit = units.get(&entry.sequence).copied().flatten();
        let mut unstated = false;
        let width: usize = if entry.form == 0 { 3 } else { 4 };
        let view_count = drawing_view_count(record).unwrap_or_default();
        let mut items = Vec::new();
        for index in 0..view_count {
            let Some(start) = index
                .checked_mul(width)
                .and_then(|offset| offset.checked_add(2_usize))
            else {
                break;
            };
            let (Some(x_index), Some(y_index)) =
                (start.checked_add(1_usize), start.checked_add(2_usize))
            else {
                break;
            };
            let Some(sequence) = super::pointer(record, start) else {
                continue;
            };
            let Some(view) = views.get(&sequence) else {
                unstated = true;
                super::push_attributed_loss(
                    losses,
                    entry,
                    IgesLossCode::DrawingRecordNotProjected,
                    format_args!(
                        "the drawing places view D{sequence}, which has no neutral view record"
                    ),
                );
                continue;
            };
            let position = unit
                .zip(record.number(x_index).zip(record.number(y_index)))
                .and_then(|(factor, (x, y))| {
                    let position = FiniteVector::new([x * factor, y * factor]);
                    if position.is_none() {
                        super::push_attributed_loss(
                            losses,
                            entry,
                            IgesLossCode::DrawingValueUnusable,
                            format_args!(
                                "the origin of view D{sequence} is not finite in sheet millimetres"
                            ),
                        );
                    }
                    position
                });
            let rotation = if entry.form == 1 {
                start
                    .checked_add(3_usize)
                    .and_then(|angle_index| record.number_or(angle_index, 0.0))
            } else {
                Some(0.0)
            }
            .and_then(Angle::new);
            items.push(Placed {
                position,
                rotation,
                ..Placed::new(view.clone())
            });
        }
        let size = match drawings.property(record, 16) {
            Some(PropertyRead::Value {
                value: PropertyValue::Size(size),
                ..
            }) => unit.and_then(|factor| {
                let [width, height] = size.get();
                let (width, height) = (width * factor, height * factor);
                let size = PositiveLength::new(width)
                    .zip(PositiveLength::new(height))
                    .map(|(width, height)| SheetSize { width, height });
                if size.is_none() {
                    let (code, reason) = if width.is_finite() && height.is_finite() {
                        (IgesLossCode::DrawingSizeUnusable, "is not positive")
                    } else {
                        (
                            IgesLossCode::DrawingValueUnusable,
                            "is not finite in sheet millimetres",
                        )
                    };
                    super::push_attributed_loss(
                        losses,
                        entry,
                        code,
                        format_args!("the drawing-size property {reason}"),
                    );
                }
                size
            }),
            _ => None,
        };
        let mut drawing = Drawing::new(
            drawing_id(entry.sequence),
            DrawingDefinition::Sheet(Sheet {
                size,
                items,
                ..Sheet::default()
            }),
        );
        drawing.name = match drawings.property(record, 15) {
            Some(PropertyRead::Value {
                value: PropertyValue::Name(name),
                ..
            }) => Some(String::from_utf8_lossy(name).into_owned()),
            _ => None,
        };
        drawing.native_ref = Some(super::entity_record(entry.sequence));
        drawing.unstated = unstated.then_some(Unstated::Members);
        pending.push(PendingDrawing {
            annotations: listed_annotations(record, entry.form),
            unit,
            drawing,
            provenance: entry.loss_provenance(),
        });
    }
}

#[cfg(test)]
mod tests;
