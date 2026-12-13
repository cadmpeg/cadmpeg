// SPDX-License-Identifier: Apache-2.0
//! Views, drawings, and view-dependent presentation relationships.

use super::geometry::{resolve_transform, ProjectionOutcome};

use crate::directory::{DirectoryEntry, Subordinate, UseFlag};
use crate::global::{GlobalTable, ProjectedGlobal};
use crate::loss::IgesLossCode;
use crate::parameter::{ParameterRecord, TrailingPointerAnalysis};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, DrawingId, Placed, Sheet, SheetSize, View};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, PositiveLength, PositiveReal};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector, NonzeroVector};
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet};

fn finite_vector(record: &ParameterRecord, start: usize) -> Option<FiniteVector<3>> {
    let values = [
        record.number_or(start, 0.0)?,
        record.number_or(start + 1, 0.0)?,
        record.number_or(start + 2, 0.0)?,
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

fn drawing_directory_valid(entry: &DirectoryEntry, global_table: GlobalTable) -> bool {
    entry.entity_type == 404
        && matches!(entry.form, 0 | 1)
        && entry.status.subordinate() == Some(Subordinate::Independent)
        && match global_table {
            GlobalTable::V4_0 | GlobalTable::Legacy => {
                entry.status.use_flag(global_table) != Some(UseFlag::Geometry)
            }
            GlobalTable::V5_0 | GlobalTable::V5Later => {
                entry.status.use_flag(global_table) == Some(UseFlag::Annotation)
                    && entry.structure == 0
                    && entry.line_font.is_none_or(|value| value == 0)
                    && entry.line_weight.is_none_or(|value| value == 0)
                    && entry.color.is_none_or(|value| value == 0)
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
        && match global_table {
            GlobalTable::V4_0 => matches!(entry.form, 3 | 4),
            _ => matches!(entry.form, 3 | 4 | 19),
        }
        && entry.status.subordinate() == Some(Subordinate::Independent)
        && (!matches!(global_table, GlobalTable::V5_0 | GlobalTable::V5Later)
            || entry.status.use_flag(global_table) == Some(UseFlag::Annotation))
}

fn clipping_plane_valid(entry: &DirectoryEntry, global_table: GlobalTable) -> bool {
    entry.entity_type == 108
        && match global_table {
            GlobalTable::V4_0 => matches!(
                entry.status.use_flag(global_table),
                Some(
                    UseFlag::Geometry
                        | UseFlag::Annotation
                        | UseFlag::Definition
                        | UseFlag::Parametric
                )
            ),
            _ => entry.status.use_flag(global_table) == Some(UseFlag::Annotation),
        }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum DrawingPropertyValue<'a> {
    Name(&'a [u8]),
    Size(FiniteVector<2>),
    Units(i64, &'a [u8]),
}

pub(crate) fn drawing_property_value(
    form: i64,
    record: &ParameterRecord,
) -> Option<DrawingPropertyValue<'_>> {
    match form {
        15 => (record.integer(1) == Some(1))
            .then(|| record.string(2).filter(|value| !value.is_empty()))
            .flatten()
            .map(DrawingPropertyValue::Name),
        16 => {
            if record.integer(1) != Some(2) {
                return None;
            }
            let size = [record.number(2)?, record.number(3)?];
            FiniteVector::new(size).map(DrawingPropertyValue::Size)
        }
        17 => {
            let units = record.integer(2).filter(|value| (1..=11).contains(value))?;
            let name = record.string(3).filter(|value| !value.is_empty())?;
            (record.integer(1) == Some(2)).then_some(DrawingPropertyValue::Units(units, name))
        }
        _ => None,
    }
}

fn conflicting_drawing_property_forms(
    record: &ParameterRecord,
    form: i64,
    directory: &BTreeMap<u32, &DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    trailing_pointer_analysis: &BTreeMap<u32, TrailingPointerAnalysis>,
) -> bool {
    let Some(groups) = trailing_pointer_analysis
        .get(&record.directory_sequence)
        .and_then(|analysis| match analysis {
            TrailingPointerAnalysis::Unambiguous(groups) => Some(groups),
            _ => None,
        })
    else {
        return false;
    };
    let mut values = groups
        .properties()
        .iter()
        .copied()
        .filter(|sequence| {
            directory
                .get(sequence)
                .is_some_and(|entry| entry.entity_type == 406 && entry.form == form)
        })
        .filter_map(|sequence| records.get(&sequence))
        .filter_map(|record| drawing_property_value(form, record));
    let Some(first) = values.next() else {
        return false;
    };
    values.any(|value| value != first)
}

/// Checks each view, drawing, and view relationship, and returns in
/// `pending` the view and sheet records of those that it admits.
pub(super) fn project(
    directory: &[DirectoryEntry],
    parameters: &[ParameterRecord],
    trailing_pointer_analysis: &BTreeMap<u32, TrailingPointerAnalysis>,
    global: &ProjectedGlobal,
    ctx: &DecodeContext<'_>,
    pending: &mut Vec<PendingDrawing>,
) -> Result<ProjectionOutcome, CodecError> {
    let records = crate::parameter::by_directory(parameters);
    let entries = crate::directory::by_sequence(directory);
    let mut decoded = BTreeSet::new();
    let mut losses = Vec::new();
    let mut view_transforms = BTreeMap::new();

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 406 && matches!(entry.form, 16 | 17))
    {
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let valid = if entry.form == 16 {
            record.integer(1) == Some(2) && (2..=3).all(|index| record.number(index).is_some())
        } else {
            record.integer(1) == Some(2)
                && record
                    .integer(2)
                    .is_some_and(|value| matches!(value, 1..=11))
                && record.string(3).is_some_and(|value| !value.is_empty())
        };
        if valid {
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
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        for form in [15, 16, 17] {
            if conflicting_drawing_property_forms(
                record,
                form,
                &entries,
                &records,
                trailing_pointer_analysis,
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
        let view_count = record.count(1);
        let width = if entry.form == 0 { 3 } else { 4 };
        let views_valid = view_count.is_some_and(|count| {
            (0..count).all(|index| {
                let start = 2 + index * width;
                record
                    .integer(start)
                    .and_then(|value| u32::try_from(value).ok())
                    .and_then(|sequence| entries.get(&sequence).copied())
                    .is_some_and(|view| {
                        view.entity_type == 410 && view.status.is_logically_dependent()
                    })
                    && (start + 1..=start + 2).all(|index| record.number(index).is_some())
                    && (entry.form == 0
                        || match record.value(start + 3) {
                            None | Some(crate::parameter::TokenValue::Omitted) => true,
                            _ => record.number(start + 3).is_some(),
                        })
            })
        });
        let annotation_count_index = 2 + view_count.unwrap_or_default() * width;
        let annotation_count = record.count(annotation_count_index);
        let annotations_valid = annotation_count.is_some_and(|count| {
            (0..count).all(|index| {
                record
                    .integer(annotation_count_index + 1 + index)
                    .and_then(|value| u32::try_from(value).ok())
                    .and_then(|sequence| entries.get(&sequence).copied())
                    .is_some_and(|annotation| {
                        annotation.status.use_flag(global.global_table())
                            == Some(UseFlag::Annotation)
                            && annotation.status.is_physically_dependent()
                    })
            })
        });
        if drawing_directory_valid(entry, global.global_table()) && views_valid && annotations_valid
        {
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
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let view_number_valid = record.integer_or(1, 0).is_some();
        let scale_valid = record
            .number_or(2, if entry.form == 0 { 1.0 } else { 0.0 })
            .is_some_and(|value| value.is_finite() && value > 0.0);
        let form_valid = if entry.form == 0 {
            let transform_valid = if entry.transform == 0 {
                true
            } else {
                let target_valid = u32::try_from(entry.transform).ok().is_some_and(|sequence| {
                    entries
                        .get(&sequence)
                        .is_some_and(|target| target.entity_type == 124 && target.form == 0)
                });
                if target_valid {
                    match resolve_transform(
                        entry.transform,
                        &entries,
                        &records,
                        global.length_factor_mm(),
                        global.real_precision(),
                        &mut BTreeSet::new(),
                        ctx,
                    ) {
                        Ok(transform) => {
                            view_transforms.insert(entry.sequence, transform);
                            true
                        }
                        Err(error) => {
                            error.non_resource()?;
                            false
                        }
                    }
                } else {
                    false
                }
            };
            let clipping_valid = (3..=8).all(|index| {
                record.integer_or(index, 0).is_some_and(|value| {
                    value == 0
                        || u32::try_from(value).ok().is_some_and(|sequence| {
                            entries.get(&sequence).is_some_and(|target| {
                                clipping_plane_valid(target, global.global_table())
                            })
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
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let count = record.count(1).filter(|count| *count > 0);
        let mut last_view = None;
        let mut closed_views = BTreeSet::new();
        let mut last_breakpoint: Option<FiniteReal> = None;
        let blocks_valid = if let Some(count) = count {
            let mut valid = true;
            for index in 0..count {
                let start = 2 + index * 6;
                let view = record
                    .integer(start)
                    .and_then(|value| u32::try_from(value).ok())
                    .filter(|sequence| {
                        entries
                            .get(sequence)
                            .is_some_and(|target| target.entity_type == 410)
                    });
                if view != last_view {
                    if let Some(previous) = last_view {
                        closed_views.insert(previous);
                    }
                    last_breakpoint = None;
                }
                let view_order_valid = view.is_some_and(|view| !closed_views.contains(&view));
                let breakpoint = record.number(start + 1).and_then(FiniteReal::new);
                let breakpoint_order_valid = breakpoint.is_some_and(|value| {
                    last_breakpoint.is_none_or(|previous| value.get() > previous.get())
                });
                last_view = view;
                last_breakpoint = breakpoint;
                let display_valid = record.integer(start + 2).is_some_and(display_flag_valid);
                let color_valid = match record.value(start + 3) {
                    None | Some(crate::parameter::TokenValue::Omitted) => true,
                    _ => record.integer(start + 3).is_some_and(|value| {
                        standard_color_valid(value)
                            || value
                                .checked_neg()
                                .and_then(|value| {
                                    u32::try_from(value).ok().filter(|sequence| {
                                        entries
                                            .get(sequence)
                                            .is_some_and(|target| target.entity_type == 314)
                                    })
                                })
                                .is_some()
                    }),
                };
                let font_valid = match record.value(start + 4) {
                    None | Some(crate::parameter::TokenValue::Omitted) => true,
                    _ => record.integer(start + 4).is_some_and(|value| {
                        value == 0
                            || standard_line_font_valid(value)
                            || value
                                .checked_neg()
                                .and_then(|value| {
                                    u32::try_from(value).ok().filter(|sequence| {
                                        entries
                                            .get(sequence)
                                            .is_some_and(|target| target.entity_type == 304)
                                    })
                                })
                                .is_some()
                    }),
                };
                let weight_valid = match record.value(start + 5) {
                    None | Some(crate::parameter::TokenValue::Omitted) => true,
                    _ => record.integer(start + 5).is_some_and(|value| value >= 0),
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
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let view_count = record.count(1).filter(|count| *count > 0);
        let entity_count =
            crate::parameter::view_visibility_entity_count(record, global.global_table());
        let block_width = if entry.form == 3 { 1 } else { 5 };
        let views_valid = view_count.is_some_and(|count| {
            (0..count).all(|index| {
                let start = 3 + index * block_width;
                record
                    .integer(start)
                    .and_then(|value| u32::try_from(value).ok())
                    .and_then(|sequence| entries.get(&sequence).copied())
                    .is_some_and(|view| {
                        view.entity_type == 410
                            && records.get(&view.sequence).is_some_and(|view_record| {
                                trailing_pointer_analysis
                                    .get(&view_record.directory_sequence)
                                    .and_then(|analysis| match analysis {
                                        TrailingPointerAnalysis::Unambiguous(groups) => {
                                            Some(groups)
                                        }
                                        _ => None,
                                    })
                                    .is_some_and(|groups| {
                                        groups.associations().contains(&entry.sequence)
                                    })
                            })
                    })
                    && (entry.form == 3 || {
                        let line_font = record.integer(start + 1);
                        let definition = record.integer(start + 2);
                        let color = record.integer_or(start + 3, 0);
                        let weight = record.integer(start + 4);
                        line_font.is_some_and(|value| value == 0 || standard_line_font_valid(value))
                            && definition.is_some_and(|value| {
                                if line_font == Some(0) {
                                    u32::try_from(value).ok().is_some_and(|sequence| {
                                        entries
                                            .get(&sequence)
                                            .is_some_and(|target| target.entity_type == 304)
                                    })
                                } else {
                                    value == 0
                                }
                            })
                            && color.is_some_and(|value| {
                                standard_color_valid(value)
                                    || value
                                        .checked_neg()
                                        .and_then(|value| {
                                            u32::try_from(value).ok().filter(|sequence| {
                                                entries
                                                    .get(sequence)
                                                    .is_some_and(|target| target.entity_type == 314)
                                            })
                                        })
                                        .is_some()
                            })
                            && weight.is_some_and(|value| value >= 0)
                    })
            })
        });
        let entities_valid = view_count.zip(entity_count).is_some_and(|(views, count)| {
            (0..count).all(|index| {
                record
                    .integer(3 + views * block_width + index)
                    .and_then(|value| u32::try_from(value).ok())
                    .filter(|sequence| sequence % 2 == 1)
                    .is_some_and(|sequence| entries.contains_key(&sequence))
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

/// The id of the neutral drawing record of the entity of Directory sequence
/// `sequence`.
fn drawing_id(sequence: u32) -> DrawingId {
    crate::ids::drawing(&crate::ids::Stem::directory(sequence))
}

/// The view frame of a Type 410 Form 0 view in model space.
struct ViewFrame {
    /// The view frame's z axis.
    direction: NonzeroVector<3>,
    /// The view frame's x axis.
    x_direction: NonzeroVector<3>,
    /// The model point at the view frame's origin, millimetres.
    origin: FinitePoint3,
}

/// The view frame of the model-to-view transformation `model_to_view`. The
/// rows of its rotation are the view frame's x, y, and z axes in model space,
/// and the z axis points toward the viewer.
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

/// A view or sheet record that waits for the entity budget that every other
/// record leaves.
pub(crate) struct PendingDrawing {
    drawing: Drawing,
    /// Where the source states the record.
    provenance: cadmpeg_ir::SourceProvenance,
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
    } in pending
    {
        if !crate::native::delivers_native_arenas(ctx) {
            drawing.native_ref = None;
        }
        if ctx
            .admit_optional(0, 1, "admit IGES drawing record")
            .is_err()
        {
            losses.push(
                IgesLossCode::DrawingRecordNotProjected
                    .note(
                        "the record is not stated: the entities budget left by the model cannot \
                         hold it",
                    )
                    .with_provenance(provenance),
            );
            continue;
        }
        ir.model.drawings.push(drawing);
    }
}

/// The millimetre length of the drawing-space unit of each decoded Type 404
/// drawing, by Directory sequence, or `None` where it does not resolve.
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

/// The drawing unit of a view: the millimetre length of the one unit of the
/// decoded drawings that place it.
#[derive(Clone, Copy)]
enum ViewUnit {
    Placed(f64),
    Unplaced,
    Unresolved,
}

/// The drawing unit of each decoded Type 410 view, from the decoded Type 404
/// drawings that place it and their units `units`.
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
        let width = if entry.form == 0 { 3 } else { 4 };
        for index in 0..record.count(1).unwrap_or_default() {
            if let Some(view) = record
                .integer(2 + index * width)
                .and_then(|value| u32::try_from(value).ok())
            {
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

/// What a Type 410 view reads besides its own record.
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

/// The scale of the view `entry`, whose stored scale is `stored` drawing
/// units over model units, as sheet millimetres over view-frame millimetres.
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

/// What the drawing properties of one form that a drawing names state.
enum PropertyRead<'r> {
    Absent,
    Value(DrawingPropertyValue<'r>),
    Conflicting,
    Unreadable,
    PointersUnread,
}

/// What a Type 404 drawing reads besides its own record.
struct Drawings<'a> {
    records: &'a BTreeMap<u32, &'a ParameterRecord>,
    entries: &'a BTreeMap<u32, &'a DirectoryEntry>,
    trailing_pointer_analysis: &'a BTreeMap<u32, TrailingPointerAnalysis>,
}

impl Drawings<'_> {
    /// The property sequences that `record` names, or `None` where its
    /// property pointers do not read.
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
                    .get(&record.directory_sequence)
                    .map_or(0, |entry| entry.form);
                (record.tokens().len() <= crate::parameter::drawing_primary_end(record, form))
                    .then_some(&[][..])
            }
            Some(_) => None,
        }
    }

    /// What the drawing properties of form `form` that `record` names state.
    /// A property that does not read is not a candidate, as in the native
    /// drawing arena.
    fn property<'r>(&'r self, record: &ParameterRecord, form: i64) -> PropertyRead<'r> {
        let Some(properties) = self.properties(record) else {
            return PropertyRead::PointersUnread;
        };
        let values = properties
            .iter()
            .filter(|sequence| {
                self.entries
                    .get(sequence)
                    .is_some_and(|entry| entry.entity_type == 406 && entry.form == form)
            })
            .map(|sequence| {
                self.records
                    .get(sequence)
                    .and_then(|record| drawing_property_value(form, record))
            })
            .collect::<Vec<_>>();
        let mut valid = values.iter().flatten();
        match (values.is_empty(), valid.next()) {
            (true, _) => PropertyRead::Absent,
            (false, None) => PropertyRead::Unreadable,
            (false, Some(first)) => {
                if valid.all(|value| value == first) {
                    PropertyRead::Value(*first)
                } else {
                    PropertyRead::Conflicting
                }
            }
        }
    }

    /// The millimetre length of the drawing-space unit of `record`: that of
    /// its drawing-units property, or the model unit when it names none.
    fn unit_mm(
        &self,
        entry: &DirectoryEntry,
        record: &ParameterRecord,
        global: &ProjectedGlobal,
        losses: &mut Vec<LossNote>,
    ) -> Option<f64> {
        let reason = match self.property(record, 17) {
            PropertyRead::Absent => return Some(global.unit_mm()),
            PropertyRead::Value(DrawingPropertyValue::Units(flag, name)) => {
                let factor = crate::global::drawing_unit_factor_mm(flag, name);
                if factor.is_some() {
                    return factor;
                }
                "the drawing-units property names no known unit; the view placements and the \
                 size are not stated"
            }
            PropertyRead::Value(_) | PropertyRead::Unreadable => {
                "the drawing names no drawing-units property that reads; the view placements \
                 and the size are not stated"
            }
            PropertyRead::Conflicting => {
                "the drawing names drawing-units properties that do not state one unit; the view \
                 placements and the size are not stated"
            }
            PropertyRead::PointersUnread => {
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

/// Builds the sheet record of each decoded Type 404 drawing, whose drawing
/// unit `units` gives, into `pending`.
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
        let width = if entry.form == 0 { 3 } else { 4 };
        let view_count = record.count(1).unwrap_or_default();
        let mut items = Vec::with_capacity(view_count);
        for index in 0..view_count {
            let start = 2 + index * width;
            let Some(sequence) = record
                .integer(start)
                .and_then(|value| u32::try_from(value).ok())
            else {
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
                .zip(record.number(start + 1).zip(record.number(start + 2)))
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
                record.number_or(start + 3, 0.0)
            } else {
                Some(0.0)
            }
            .and_then(Angle::new);
            items.push(Placed {
                drawing: view.clone(),
                position,
                rotation,
            });
        }
        let annotation_count = record.count(2 + view_count * width).unwrap_or_default();
        if annotation_count > 0 {
            unstated = true;
            super::push_attributed_loss(
                losses,
                entry,
                IgesLossCode::DrawingAnnotationsNotProjected,
                format_args!(
                    "the {annotation_count} drawing-space annotation(s) of the drawing are not \
                     stated"
                ),
            );
        }
        let size = match drawings.property(record, 16) {
            PropertyRead::Value(DrawingPropertyValue::Size(size)) => unit.and_then(|factor| {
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
            PropertyRead::Value(DrawingPropertyValue::Name(name)) => {
                Some(String::from_utf8_lossy(name).into_owned())
            }
            _ => None,
        };
        drawing.native_ref = Some(super::entity_record(entry.sequence));
        drawing.unstated = unstated.then_some(Unstated::Members);
        pending.push(PendingDrawing {
            drawing,
            provenance: entry.loss_provenance(),
        });
    }
}

#[cfg(test)]
mod tests;
