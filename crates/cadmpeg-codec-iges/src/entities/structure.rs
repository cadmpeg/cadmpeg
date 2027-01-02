// SPDX-License-Identifier: Apache-2.0
//! Product definitions, occurrences, and ordered assembly relationships.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use super::curve_conversion::angularly_equal;
use super::geometry::{
    curve_geometry_coplanar, linear_nurbs_points, plane_coordinates, points_coincide,
    resolve_transform, PlanarPairBudget, ProjectionOutcome, TransformFailure,
    TransformResolutionError,
};
use super::trimming::winding::{closed_curve_winding, BoundaryWinding};
use super::{existing_pointer, point_position};
use crate::directory::{
    negated_sequence, negated_text_font, stated_sequence, stated_target, DirectoryEntry, Hierarchy,
    Subordinate, UseFlag,
};
use crate::global::{GlobalTable, MatrixContext, ProjectedGlobal};
use crate::parameter::attribute_table;
use crate::parameter::{
    connect_node_layout, pointer_owners, signal_string_layout, text_node_layout, trailing_groups,
    ParameterRecord, ResolvedGroups, TokenValue, TrailingPointerAnalysis,
};
use crate::profile::{assembly_item_type, dimension_type, group_type, solid_instance_target_type};
use cadmpeg_check::draft::{CommitSession, ModelDraft};
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::graph::keyed_cycles;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::topology::parallel;
use cadmpeg_ir::topology::{Body, BodyKind, Coedge, Edge, Face, Loop, Region, Sense, Shell};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::Cause;
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet};

const DEFAULT_DIMENSION_UNITS_CHARACTER_SET: i64 = 1;
const LEGACY_PLANE_NORMAL_EPSILON: f64 = 1.0e-10;

fn attribute_list_type_meaning(value: i64, global_table: GlobalTable) -> Option<&'static str> {
    match (global_table, value) {
        (GlobalTable::V4_0, 0) => Some("property-entity-defined"),
        (_, 0) => Some("type406-form15-defined"),
        (_, 1) => Some("general"),
        (_, 2) => Some("electrical"),
        (_, 3) => Some("aec"),
        (_, 4) => Some("process-plant"),
        (GlobalTable::V4_0, 5..=5000) => Some("other-application-area"),
        (GlobalTable::V4_0, 5001..=9999) => Some("user-defined"),
        (_, 5) => Some("electrical-lep-manufacturing"),
        (_, 6..=5000) => Some("other-application-area"),
        (_, 5001..=9999) => Some("implementor-defined"),
        _ => None,
    }
}

fn connect_point_function_code_valid(value: i64, global_table: GlobalTable) -> bool {
    match global_table {
        GlobalTable::V4_0 => matches!(value, 0..=5),
        _ => matches!(value, 0..=49 | 98..=99 | 5001..=9999),
    }
}

#[derive(Clone)]
struct SolidAssembly {
    form: i64,
    items: Vec<(u32, u32)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SubfigureDirectoryFields {
    Canonical,
    NoncanonicalUseFlag,
    Invalid,
}

fn subfigure_definition_directory_fields(
    entry: &DirectoryEntry,
    global_table: GlobalTable,
) -> SubfigureDirectoryFields {
    let v4_extra_ok = !matches!(global_table, GlobalTable::V4_0)
        || (entry.status.subordinate() == Some(Subordinate::Independent)
            && (entry.status.hierarchy() == Some(Hierarchy::GlobalDefer)
                || entry.line_font.is_none_or(|value| value != 0)));
    if !v4_extra_ok {
        return SubfigureDirectoryFields::Invalid;
    }
    match entry.status.use_flag(global_table) {
        Some(UseFlag::Definition) => SubfigureDirectoryFields::Canonical,
        Some(UseFlag::Geometry)
            if entry.entity_type == 308
                && matches!(global_table, GlobalTable::V5_0 | GlobalTable::V5Later) =>
        {
            SubfigureDirectoryFields::NoncanonicalUseFlag
        }
        _ => SubfigureDirectoryFields::Invalid,
    }
}

fn subfigure_definition_label_display_valid(
    entry: &DirectoryEntry,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
) -> bool {
    entry.label_display.is_none_or(|pointer| {
        pointer == 0
            || stated_target(pointer, entries)
                .is_some_and(|target| target.entity_type == 402 && target.form == 5)
    })
}

fn subfigure_definition_transform_valid(
    entry: &DirectoryEntry,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    global: &ProjectedGlobal,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    Ok(
        super::try_entry_transform(entry, entries, records, global.matrix_context(), ctx)?
            .is_some(),
    )
}

#[derive(Clone)]
struct FlowAssociativity {
    form: i64,
    associated: Vec<u32>,
    continuations: Vec<Option<u32>>,
}

pub(crate) fn array_base_type(entity_type: i64, form: i64) -> bool {
    matches!(
        entity_type,
        100 | 104
            | 110
            | 112
            | 116
            | 126
            | 202
            | 206
            | 208
            | 210
            | 212
            | 214
            | 216
            | 218
            | 220
            | 222
            | 228
            | 308
            | 412
            | 414
    ) || group_type(entity_type, form)
}

pub(crate) fn signal_string_geometry_target(entity_type: i64, form: i64) -> bool {
    matches!(
        (entity_type, form),
        (100 | 102 | 112 | 116 | 130 | 132, 0)
            | (104, 0..=3)
            | (106, 11 | 12)
            | (110, 0..=2)
            | (126, 0..=5)
    )
}

pub(crate) fn flow_join_target_valid(target: &DirectoryEntry, global_table: GlobalTable) -> bool {
    target.entity_type == 408
        || (target.status.use_flag(global_table) == Some(UseFlag::Geometry)
            && !matches!(
                target.entity_type,
                0 | 132
                    | 134
                    | 136
                    | 138
                    | 146
                    | 148
                    | 180
                    | 182
                    | 184
                    | 202
                    | 204
                    | 206
                    | 208
                    | 210
                    | 212
                    | 213
                    | 214
                    | 216
                    | 218
                    | 220
                    | 222
                    | 228
                    | 230
                    | 302
                    | 304
                    | 306
                    | 308
                    | 310
                    | 312
                    | 314
                    | 316
                    | 320
                    | 322
                    | 402
                    | 404
                    | 406
                    | 410
                    | 412
                    | 414
                    | 416
                    | 418
                    | 420
                    | 422
                    | 430
                    | 502
                    | 504
                    | 508
                    | 510
                    | 514
            ))
}

fn flow_associativity_directory_valid(entry: &DirectoryEntry, global_table: GlobalTable) -> bool {
    entry.entity_type == 402
        && matches!(entry.form, 18 | 20)
        && crate::profile::envelope_a_admits(entry.entity_type, entry.form, global_table)
        && (global_table != GlobalTable::V4_0
            || entry.status.use_flag(global_table) == Some(UseFlag::Other))
}

fn flow_connection_target_valid(
    target: &DirectoryEntry,
    form: i64,
    global_table: GlobalTable,
) -> bool {
    if form != 18 {
        return target.entity_type == 132;
    }
    target.entity_type == 132
        || (!matches!(global_table, GlobalTable::V4_0)
            && group_type(target.entity_type, target.form))
}

fn flow_display_target_valid(
    target: &DirectoryEntry,
    form: i64,
    global_table: GlobalTable,
) -> bool {
    target.entity_type == 312
        || (form == 18
            && !matches!(global_table, GlobalTable::V4_0)
            && crate::profile::general_note_type(target.entity_type, target.form))
}

fn flow_continuation_target_valid(
    target: &DirectoryEntry,
    form: i64,
    global_table: GlobalTable,
) -> bool {
    target.entity_type == 402
        && if form == 18 {
            target.form == 18 || (!matches!(global_table, GlobalTable::V4_0) && target.form == 11)
        } else {
            target.form == 20
        }
}

fn array_mask_valid(
    record: &ParameterRecord,
    count_index: usize,
    flag_index: usize,
    first_position_index: usize,
    total: usize,
) -> bool {
    let Some(count) =
        record.count_with_stride_at(count_index, first_position_index, 1, record.parameter_end())
    else {
        return false;
    };
    let Some(flag) = record
        .integer(flag_index)
        .filter(|value| matches!(*value, 0..=1))
    else {
        return false;
    };
    let mut positions = BTreeSet::new();
    for index in 0..count {
        let Some(field) = first_position_index.checked_add(index) else {
            return false;
        };
        let Some(position) = record
            .integer(field)
            .and_then(|value| usize::try_from(value).ok())
            .filter(|position| *position >= 1 && *position <= total)
        else {
            return false;
        };
        if !positions.insert(position) {
            return false;
        }
    }

    count == 0
        || if flag == 0 {
            count <= total / 2
        } else {
            count >= total.div_ceil(2)
        }
}

pub(super) fn has_association_back_pointer(
    record: &ParameterRecord,
    group_sequence: u32,
    trailing_pointer_analysis: &BTreeMap<u32, TrailingPointerAnalysis>,
) -> bool {
    trailing_groups(trailing_pointer_analysis, record.directory_sequence)
        .is_some_and(|groups| groups.associations().contains(&group_sequence))
}

fn legacy_primary_end_valid(
    record: &ParameterRecord,
    primary_end: usize,
    trailing_pointer_analysis: &BTreeMap<u32, TrailingPointerAnalysis>,
) -> bool {
    record.parameter_end() == primary_end
        || trailing_groups(trailing_pointer_analysis, record.directory_sequence)
            .is_some_and(|groups| groups.token_start == primary_end)
}

struct LegacyAssociativityContext<'map, 'data> {
    entry: &'map DirectoryEntry,
    entries: &'map crate::directory::SeqIndex<&'data DirectoryEntry>,
    records: &'map BTreeMap<u32, &'data ParameterRecord>,
    trailing_pointer_analysis: &'map BTreeMap<u32, TrailingPointerAnalysis>,
}

impl LegacyAssociativityContext<'_, '_> {
    fn pointer_list_valid(
        &self,
        record: &ParameterRecord,
        mut indices: std::ops::Range<usize>,
        accepts: fn(&DirectoryEntry) -> bool,
        back_pointers_required: bool,
    ) -> bool {
        indices.all(|index| {
            let Some(sequence) = existing_pointer(record, index, self.entries) else {
                return false;
            };
            let Some(target) = self.entries.get(sequence) else {
                return false;
            };
            accepts(target)
                && (!back_pointers_required
                    || self.records.get(&sequence).is_some_and(|record| {
                        has_association_back_pointer(
                            record,
                            self.entry.sequence,
                            self.trailing_pointer_analysis,
                        )
                    }))
        })
    }
}

fn connect_node_target(target: &DirectoryEntry) -> bool {
    target.entity_type == 402 && target.form == 11
}

fn point_target(target: &DirectoryEntry) -> bool {
    target.entity_type == 116 && target.form == 0
}

fn negative_font_pointer_valid(
    record: &ParameterRecord,
    index: usize,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
) -> bool {
    match record.integer_or(index, 1) {
        Some(value) if value > 0 => true,
        Some(value) => negated_text_font(value, entries),
        None => false,
    }
}

fn legacy_associativity_valid(
    entry: &DirectoryEntry,
    record: &ParameterRecord,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    trailing_pointer_analysis: &BTreeMap<u32, TrailingPointerAnalysis>,
    global_table: GlobalTable,
) -> bool {
    let context = LegacyAssociativityContext {
        entry,
        entries,
        records,
        trailing_pointer_analysis,
    };
    match entry.form {
        8 => {
            let Some(layout) = signal_string_layout(record, &mut |_, _| {}) else {
                return false;
            };
            let names_valid = layout.signal_names().all(|index| {
                matches!(
                    record.value(index),
                    Some(TokenValue::String(_) | TokenValue::Omitted)
                )
            });
            names_valid
                && context.pointer_list_valid(
                    record,
                    layout.connections(),
                    connect_node_target,
                    true,
                )
                && context.pointer_list_valid(
                    record,
                    layout.schematic(),
                    |target| signal_string_geometry_target(target.entity_type, target.form),
                    true,
                )
                && context.pointer_list_valid(
                    record,
                    layout.physical(),
                    |target| signal_string_geometry_target(target.entity_type, target.form),
                    true,
                )
                && legacy_primary_end_valid(record, layout.primary_end(), trailing_pointer_analysis)
        }
        10 => {
            let Some(layout) = text_node_layout(record, &mut |_, _| {}) else {
                return false;
            };
            let description = layout.description_start();
            let (Some(d1), Some(d2), Some(d3), Some(d4), Some(d5), Some(d6)) = (
                description.checked_add(1_usize),
                description.checked_add(2_usize),
                description.checked_add(3_usize),
                description.checked_add(4_usize),
                description.checked_add(5_usize),
                description.checked_add(6_usize),
            ) else {
                return false;
            };
            let numeric_fields_valid = record.number_or(description, 0.0).is_some()
                && record.number_or(d1, 0.0).is_some()
                && record.number_or(d3, std::f64::consts::FRAC_PI_2).is_some()
                && record.number_or(d4, 0.0).is_some();
            let mirror_valid = record
                .integer_or(d5, 0)
                .is_some_and(|value| matches!(value, 0..=2));
            let rotate_internal_valid = record
                .integer_or(d6, 0)
                .is_some_and(|value| matches!(value, 0..=1));
            let points_valid =
                context.pointer_list_valid(record, layout.geometry(), point_target, true);
            entry.status.use_flag(global_table) == Some(UseFlag::LogicalPositional)
                && !layout.geometry().is_empty()
                && points_valid
                && numeric_fields_valid
                && negative_font_pointer_valid(record, d2, entries)
                && mirror_valid
                && rotate_internal_valid
                && legacy_primary_end_valid(record, layout.primary_end(), trailing_pointer_analysis)
        }
        11 => {
            let Some(layout) = connect_node_layout(record, &mut |_, _| {}) else {
                return false;
            };
            let data_valid = layout.data().all(|index| record.value(index).is_some());
            entry.status.use_flag(global_table) == Some(UseFlag::LogicalPositional)
                && !layout.points().is_empty()
                && context.pointer_list_valid(record, layout.points(), point_target, true)
                && data_valid
                && legacy_primary_end_valid(record, layout.primary_end(), trailing_pointer_analysis)
        }
        _ => false,
    }
}

fn attribute_value_valid(
    record: &ParameterRecord,
    index: usize,
    data_type: i64,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
) -> bool {
    match (data_type, record.value(index)) {
        (0 | 5, Some(TokenValue::Omitted))
        | (1, Some(TokenValue::Integer(_)))
        | (3, Some(TokenValue::String(_))) => true,
        (2, Some(TokenValue::Integer(_) | TokenValue::Real(_))) => record.number(index).is_some(),
        (4, Some(TokenValue::Integer(value))) => stated_target(*value, entries).is_some(),
        (6, Some(TokenValue::Integer(value))) => matches!(*value, 0..=1),
        _ => false,
    }
}

fn unit_value_valid(unit_type: &[u8], value: &[u8]) -> bool {
    match unit_type {
        b"LENGTH" => matches!(
            value,
            b"A" | b"AU" | b"FT" | b"IN" | b"LY" | b"M" | b"UM" | b"MIL" | b"MI" | b"KN" | b"Y"
        ),
        b"MASS" => matches!(
            value,
            b"C" | b"DR" | b"GA" | b"KG" | b"MT" | b"OU" | b"LB" | b"S"
        ),
        b"TIME" => matches!(value, b"D" | b"HR" | b"M" | b"S" | b"W" | b"Y"),
        b"CURRENT" => value == b"A",
        b"TEMPERATURE" => matches!(value, b"C" | b"F" | b"K" | b"R"),
        b"AMOUNT" => value == b"M",
        b"INTENSITY" => value == b"C",
        b"PLANE" => matches!(value, b"D" | b"G" | b"M" | b"R" | b"REV" | b"S"),
        b"SOLID" => value == b"C",
        _ => false,
    }
}

fn line_font_property_code_valid(value: i64) -> bool {
    matches!(
        value,
        12 | 14
            | 16
            | 18
            | 22
            | 42
            | 44
            | 46
            | 48
            | 52
            | 54
            | 152
            | 154
            | 156
            | 162
            | 164
            | 166
            | 172
            | 174
            | 176
            | 178
            | 192
            | 194
            | 198
            | 200
            | 203
            | 206
            | 223
            | 227
            | 230
            | 232
            | 237
            | 239
            | 240
            | 253
            | 270
            | 330
            | 355
            | 360
            | 380
            | 385
            | 390
            | 395
            | 400
            | 405
            | 410
            | 415
            | 420
            | 425
            | 430
            | 445
            | 485
    )
}

const FUNCTIONAL_LEVEL_IDENTIFIERS: &[&[u8]] = &[
    b"Annotation",
    b"Drilled Holes",
    b"Errors",
    b"Panel_Outline",
    b"Placement_Keepin",
    b"Placement_Keepout",
    b"PRD_ID",
    b"Routing_Keepin",
    b"Routing_Keepout",
    b"Signal_Guide",
    b"Substrate_Outline",
    b"Trace_Keepin",
    b"Trace_Keepout",
    b"Undefined",
    b"Unplaced_Components",
    b"Via_Keepin",
    b"Via_Keepout",
    b"Via_Placement",
];

const SIDE_QUALIFIED_FUNCTIONAL_LEVEL_IDENTIFIERS: &[&[u8]] = &[
    b"Bond_Pad",
    b"Breakout",
    b"Chip_Pad",
    b"Component_Outline",
    b"Component_Placement",
    b"Crossover",
    b"Deposition_Components",
    b"Dielectric",
    b"Glue_Mask",
    b"Ground",
    b"Hole_Fill",
    b"Laser-Trim-Path",
    b"Pad",
    b"Pin_ID",
    b"Pin_Placement",
    b"Power",
    b"Sheet_Dielectric",
    b"Signal",
    b"Signal_ID",
    b"Silkscreen",
    b"Solder_Mask",
    b"Solder_Paste-Mask",
    b"Thermal_Outline",
    b"Wire-Bond",
];

fn functional_level_identifier_valid(value: &[u8]) -> bool {
    if FUNCTIONAL_LEVEL_IDENTIFIERS
        .iter()
        .any(|identifier| value.eq_ignore_ascii_case(identifier))
    {
        return true;
    }

    if SIDE_QUALIFIED_FUNCTIONAL_LEVEL_IDENTIFIERS
        .iter()
        .any(|identifier| value.eq_ignore_ascii_case(identifier))
    {
        return true;
    }

    SIDE_QUALIFIED_FUNCTIONAL_LEVEL_IDENTIFIERS
        .iter()
        .any(|identifier| {
            value
                .split_at_checked(identifier.len())
                .and_then(|(prefix, rest)| prefix.eq_ignore_ascii_case(identifier).then_some(rest))
                .and_then(<[u8]>::split_first)
                .is_some_and(|(&separator, suffix)| {
                    separator == b'_' && !suffix.is_empty() && functional_level_suffix_valid(suffix)
                })
        })
}

fn functional_level_suffix_valid(value: &[u8]) -> bool {
    if value.eq_ignore_ascii_case(b"T") || value.eq_ignore_ascii_case(b"B") {
        return true;
    }

    if value.is_empty() {
        return false;
    }
    let mut number = 0_u64;
    for byte in value {
        if !byte.is_ascii_digit() {
            return false;
        }
        let Some(digit) = byte.checked_sub(b'0') else {
            return false;
        };
        let Some(next) = number
            .checked_mul(10_u64)
            .and_then(|value| value.checked_add(u64::from(digit)))
        else {
            return false;
        };
        number = next;
    }
    number >= 2
}

fn generic_property_value_valid(
    record: &ParameterRecord,
    index: usize,
    data_type: i64,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
) -> bool {
    match data_type {
        0 => matches!(record.value(index), Some(TokenValue::Omitted)),
        1 => record.integer(index).is_some(),
        2 => record.number(index).is_some(),
        3 => record.string(index).is_some(),
        4 => existing_pointer(record, index, entries).is_some(),
        6 => record
            .integer(index)
            .is_some_and(|value| matches!(value, 0..=1)),
        _ => false,
    }
}

fn closure_owner_dimension(entity_type: i64) -> Option<usize> {
    if matches!(
        entity_type,
        100 | 102 | 104 | 106 | 110 | 112 | 126 | 130 | 142
    ) {
        Some(1)
    } else if matches!(
        entity_type,
        108 | 114 | 118 | 120 | 122 | 128 | 140 | 190 | 192 | 194 | 196 | 198
    ) {
        Some(2)
    } else {
        None
    }
}

fn iges_datetime_valid(value: &[u8]) -> bool {
    let dot = match value.len() {
        13 => 6,
        15 => 8,
        _ => return false,
    };
    value.get(dot) == Some(&b'.')
        && value
            .iter()
            .enumerate()
            .all(|(index, byte)| index == dot || byte.is_ascii_digit())
}

fn property_fields_valid(
    entry: &DirectoryEntry,
    record: &ParameterRecord,
    end: usize,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
) -> bool {
    let exact = |count: u64| {
        record
            .integer(1)
            .and_then(|declared| u64::try_from(declared).ok())
            == Some(count)
            && count.checked_add(2_u64) == Some(u64_from_index(end))
    };
    let integer_range = |index, range: std::ops::RangeInclusive<i64>| {
        record
            .integer(index)
            .is_some_and(|value| range.contains(&value))
    };
    match entry.form {
        2 => exact(3) && (2..=4).all(|index| integer_range(index, 0..=2)),
        3 => exact(2) && record.integer_or(2, 0).is_some() && record.string(3).is_some(),
        4 => {
            exact(2)
                && integer_range(2, 0..=2)
                && record.integer(3).is_some_and(|value| {
                    value == 0 || existing_pointer(record, 3, entries).is_some()
                })
        }
        5 => {
            exact(5)
                && record
                    .number(2)
                    .is_some_and(|value| value.is_finite() && value >= 0.0)
                && integer_range(3, 0..=1)
                && integer_range(4, 0..=2)
                && integer_range(5, 0..=2)
                && record.number(6).is_some()
        }
        6 => {
            exact(5)
                && (2..=3).all(|index| {
                    record
                        .number(index)
                        .is_some_and(|value| value.is_finite() && value >= 0.0)
                })
                && integer_range(4, 0..=1)
                && record
                    .integer(5)
                    .zip(record.integer(6))
                    .is_some_and(|(lower, upper)| lower >= 0 && upper >= lower)
        }
        7 | 8 | 15 => exact(1) && record.string(2).is_some_and(|value| !value.is_empty()),
        9 => exact(4) && (2..=5).all(|index| record.string(index).is_some()),
        10 => exact(6) && (2..=7).all(|index| integer_range(index, 0..=1)),
        11 => {
            let dependent_count = record.count(3).filter(|count| *count > 0 && *count <= end);
            let independent_count = record.count(4).filter(|count| *count <= end);
            let Some((dependent_count, independent_count)) = dependent_count.zip(independent_count)
            else {
                return false;
            };
            let Some(types_end) = independent_count.checked_add(5_usize) else {
                return false;
            };
            let Some(counts_end) = types_end.checked_add(independent_count) else {
                return false;
            };
            let types_valid = (5..types_end).all(|index| integer_range(index, 1..=8));
            let counts = (types_end..counts_end)
                .map(|index| {
                    record
                        .integer(index)
                        .and_then(|value| usize::try_from(value).ok())
                        .filter(|count| *count > 0)
                })
                .try_fold((0_usize, 1_usize), |(sum, product), count| {
                    let count = count?;
                    Some((sum.checked_add(count)?, product.checked_mul(count)?))
                });
            let Some((independent_values, point_count)) = counts else {
                return false;
            };
            let expected_end =
                dependent_count
                    .checked_mul(point_count)
                    .and_then(|dependent_values| {
                        counts_end
                            .checked_add(independent_values)?
                            .checked_add(dependent_values)
                    });
            record
                .integer(2)
                .is_some_and(|value| matches!(value, 1..=9999))
                && types_valid
                && expected_end == Some(end)
                && record.integer(1)
                    == end
                        .checked_sub(2_usize)
                        .and_then(|value| i64::try_from(value).ok())
                && (counts_end..end).all(|index| record.number(index).is_some())
        }
        12 | 14 => record.count(1).is_some_and(|count| {
            count > 0
                && count.checked_add(2_usize).is_some_and(|values_end| {
                    end == values_end && (2..values_end).all(|index| record.string(index).is_some())
                })
        }),
        13 => {
            matches!(record.integer(1), Some(2 | 3))
                && record
                    .integer(1)
                    .and_then(|value| usize::try_from(value).ok())
                    .and_then(|value| value.checked_add(2_usize))
                    == Some(end)
                && record.number(2).is_some()
                && record.string(3).is_some()
                && (record.integer(1) == Some(2) || record.string(4).is_some())
        }
        18 => {
            exact(1)
                && record
                    .number(2)
                    .is_some_and(|value| (0.0..=100.0).contains(&value))
        }
        19 => exact(1) && record.integer(2).is_some_and(line_font_property_code_valid),
        20 | 21 => exact(1) && integer_range(2, 0..=1),
        22 => {
            exact(9)
                && (2..=4).all(|index| integer_range(index, 0..=1))
                && (5..=6).all(|index| record.number(index).is_some())
                && (7..=8).all(|index| {
                    record
                        .number(index)
                        .is_some_and(|value| value.is_finite() && value > 0.0)
                })
                && (9..=10).all(|index| record.integer(index).is_some_and(|value| value >= 0))
                && (record.integer(2) != Some(1)
                    || (9..=10).all(|index| record.integer(index).is_some_and(|value| value > 0)))
        }
        23 => {
            exact(2)
                && integer_range(2, 1..=9999)
                && record.string(3).is_some_and(|value| !value.is_empty())
        }
        24 => record
            .count(2)
            .filter(|count| *count > 0)
            .is_some_and(|count| {
                u64_from_index(count)
                    .checked_mul(4_u64)
                    .and_then(|span| span.checked_add(1_u64))
                    .is_some_and(exact)
                    && (0..count).all(|offset| {
                        (|| -> Option<()> {
                            let start: usize = offset.checked_mul(4_usize)?.checked_add(3_usize)?;
                            if record.integer(start).is_none_or(|value| value < 0) {
                                return None;
                            }
                            record.string(start.checked_add(1_usize)?)?;
                            if record
                                .integer(start.checked_add(2_usize)?)
                                .is_none_or(|value| value < 0)
                            {
                                return None;
                            }
                            if !record
                                .string(start.checked_add(3_usize)?)
                                .is_some_and(functional_level_identifier_valid)
                            {
                                return None;
                            }
                            Some(())
                        })()
                        .is_some()
                    })
            }),
        25 => record
            .count(3)
            .filter(|count| *count > 0 && *count <= end)
            .is_some_and(|count| {
                u64_from_index(count).checked_add(2_u64).is_some_and(exact)
                    && record.string(2).is_some_and(|value| !value.is_empty())
                    && count.checked_add(4_usize).is_some_and(|values_end| {
                        (4..values_end)
                            .all(|index| record.integer(index).is_some_and(|value| value >= 0))
                    })
            }),
        26 => {
            exact(3)
                && (2..=3).all(|index| {
                    record
                        .number(index)
                        .is_some_and(|value| value.is_finite() && value > 0.0)
                })
                && record
                    .integer(4)
                    .is_some_and(|value| matches!(value, 1..=5 | 5001..=9999))
        }
        27 => record
            .count(3)
            .filter(|count| *count > 0)
            .is_some_and(|count| {
                u64_from_index(count)
                    .checked_mul(2_u64)
                    .and_then(|span| span.checked_add(2_u64))
                    .is_some_and(exact)
                    && record.string(2).is_some_and(|value| !value.is_empty())
                    && (0..count).all(|offset| {
                        (|| -> Option<()> {
                            let index: usize = offset.checked_mul(2_usize)?.checked_add(4_usize)?;
                            let data_type = record.integer(index)?;
                            generic_property_value_valid(
                                record,
                                index.checked_add(1_usize)?,
                                data_type,
                                entries,
                            )
                            .then_some(())
                        })()
                        .is_some()
                    })
            }),
        28 => {
            let units_valid = record
                .integer(3)
                .is_some_and(|value| matches!(value, 0..=11 | 100..=106));
            let charset_valid = record
                .integer_or(4, DEFAULT_DIMENSION_UNITS_CHARACTER_SET)
                .is_some_and(|value| matches!(value, 1 | 1001..=1003));
            let fraction = record.integer(6);
            exact(6)
                && integer_range(2, 0..=4)
                && units_valid
                && charset_valid
                && record.string(5).is_some()
                && fraction.is_some_and(|value| matches!(value, 0..=1))
                && record
                    .integer(7)
                    .is_some_and(|value| value >= 0 && (fraction != Some(1) || value > 0))
        }
        29 => {
            let fraction = record.integer(8);
            exact(8)
                && integer_range(2, 0..=2)
                && integer_range(3, 1..=10)
                && record
                    .integer_or(4, 2)
                    .is_some_and(|value| (1..=4).contains(&value))
                && (5..=6).all(|index| record.number(index).is_some())
                && integer_range(7, 0..=1)
                && fraction.is_some_and(|value| matches!(value, 0..=2))
                && record
                    .integer(9)
                    .is_some_and(|value| value >= 0 && (fraction == Some(0) || value > 0))
        }
        30 => record
            .count(13)
            .filter(|count| *count <= end)
            .is_some_and(|count| {
                record.integer(1) == Some(14)
                    && count.checked_mul(3).and_then(|span| span.checked_add(14)) == Some(end)
                    && integer_range(2, 0..=2)
                    && integer_range(3, 0..=4)
                    && record
                        .integer_or(4, 1)
                        .is_some_and(|value| matches!(value, 1 | 1001..=1003))
                    && record.string(5).is_some()
                    && integer_range(6, 0..=1)
                    && record.number_or(7, std::f64::consts::FRAC_PI_2).is_some()
                    && integer_range(8, 0..=1)
                    && integer_range(9, 0..=2)
                    && integer_range(10, 0..=2)
                    && integer_range(11, 0..=1)
                    && record.number(12).is_some()
                    && (0..count).all(|offset| {
                        (|| -> Option<()> {
                            let start: usize =
                                offset.checked_mul(3_usize)?.checked_add(14_usize)?;
                            if !integer_range(start, 1..=4) {
                                return None;
                            }
                            let first = record.integer(start.checked_add(1_usize)?)?;
                            let last = record.integer(start.checked_add(2_usize)?)?;
                            (first > 0 && last >= first).then_some(())
                        })()
                        .is_some()
                    })
            }),
        31 => exact(8) && (2..=9).all(|index| record.number(index).is_some()),
        32 => {
            exact(3)
                && record.string(2).is_some_and(|value| !value.is_empty())
                && record.string(3).is_some()
                && record.string(4).is_some_and(iges_datetime_valid)
        }
        33 => {
            exact(2)
                && record.integer(2).is_some_and(|value| value > 0)
                && record.string(3).is_some_and(|value| !value.is_empty())
        }
        34 | 35 => record
            .count(2)
            .filter(|count| *count > 0 && *count <= end)
            .is_some_and(|count| {
                u64_from_index(count)
                    .checked_mul(3_u64)
                    .and_then(|span| span.checked_add(1_u64))
                    .is_some_and(exact)
                    && (0..count).all(|offset| {
                        (|| -> Option<()> {
                            let start: usize = offset.checked_mul(3_usize)?.checked_add(3_usize)?;
                            if record.integer(start).is_none_or(|value| value <= 0) {
                                return None;
                            }
                            let first = record.integer(start.checked_add(1_usize)?)?;
                            let last = record.integer(start.checked_add(2_usize)?)?;
                            (first > 0 && last >= first).then_some(())
                        })()
                        .is_some()
                    })
            }),
        36 => {
            matches!(record.integer(1), Some(1 | 2))
                && record
                    .integer(1)
                    .and_then(|value| usize::try_from(value).ok())
                    .and_then(|value| value.checked_add(2_usize))
                    == Some(end)
                && integer_range(2, 0..=2)
                && (record.integer(1) == Some(1) || integer_range(3, 0..=2))
        }
        _ => false,
    }
}

fn type402_structure_valid(entry: &DirectoryEntry, global_table: GlobalTable) -> bool {
    matches!(global_table, GlobalTable::V4_0) || entry.structure == 0
}

fn predefined_associativity_valid(
    entry: &DirectoryEntry,
    record: &ParameterRecord,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    trailing_pointer_analysis: &BTreeMap<u32, TrailingPointerAnalysis>,
    association_owners: &BTreeMap<u32, Vec<u32>>,
) -> bool {
    let end = record.parameter_end();
    match entry.form {
        5 => {
            let Some(count) = record.count(1).filter(|count| *count > 0) else {
                return false;
            };
            let Some(expected_end) = count
                .checked_mul(7_usize)
                .and_then(|span| span.checked_add(2_usize))
            else {
                return false;
            };
            end == expected_end
                && (0..count).all(|offset| {
                    (|| -> Option<()> {
                        let start: usize = offset.checked_mul(7_usize)?.checked_add(2_usize)?;
                        let view = existing_pointer(record, start, entries)?;
                        if entries
                            .get(view)
                            .is_none_or(|target| target.entity_type != 410)
                        {
                            return None;
                        }
                        for field in start.checked_add(1_usize)?..=start.checked_add(3_usize)? {
                            record.number(field)?;
                        }
                        let leader =
                            existing_pointer(record, start.checked_add(4_usize)?, entries)?;
                        if entries
                            .get(leader)
                            .is_none_or(|target| target.entity_type != 214)
                        {
                            return None;
                        }
                        if record
                            .integer(start.checked_add(5_usize)?)
                            .is_none_or(|level| level < 0)
                        {
                            return None;
                        }
                        existing_pointer(record, start.checked_add(6_usize)?, entries)?;
                        Some(())
                    })()
                    .is_some()
                })
        }
        6 => {
            let visible_count = (record.integer(1) == Some(1))
                .then(|| record.count(2))
                .flatten();
            let view = existing_pointer(record, 3, entries);
            let Some(expected_end) = visible_count.and_then(|count| count.checked_add(4_usize))
            else {
                return false;
            };
            let visible_valid = (4..expected_end).all(|index| {
                existing_pointer(record, index, entries)
                    .and_then(|sequence| records.get(&sequence))
                    .is_some_and(|owner| {
                        has_association_back_pointer(
                            owner,
                            entry.sequence,
                            trailing_pointer_analysis,
                        )
                    })
            });
            end == expected_end
                && view.is_some_and(|sequence| {
                    entries
                        .get(sequence)
                        .is_some_and(|target| target.entity_type == 410)
                        && records.get(&sequence).is_some_and(|record| {
                            has_association_back_pointer(
                                record,
                                entry.sequence,
                                trailing_pointer_analysis,
                            )
                        })
                })
                && visible_valid
        }
        9 => {
            let child_count = record.count(2).filter(|count| *count > 0);
            let Some(expected_end) = child_count.and_then(|count| count.checked_add(4_usize))
            else {
                return false;
            };
            let linked = |index: usize| {
                existing_pointer(record, index, entries)
                    .and_then(|sequence| records.get(&sequence))
                    .is_some_and(|member| {
                        has_association_back_pointer(
                            member,
                            entry.sequence,
                            trailing_pointer_analysis,
                        )
                    })
            };
            let plane_parent = existing_pointer(record, 3, entries)
                .and_then(|parent| entries.get(parent))
                .is_some_and(|parent| parent.entity_type == 108 && parent.form == 1);
            let plane_slot = |index: usize| {
                plane_parent
                    && match existing_pointer(record, index, entries) {
                        Some(child) => entries
                            .get(child)
                            .is_some_and(|child| child.entity_type == 108),
                        None => record.integer(index).is_some(),
                    }
            };
            let members_valid =
                linked(3) && (4..expected_end).all(|index| linked(index) || plane_slot(index));
            record.integer(1) == Some(1) && end == expected_end && members_valid
        }
        2 | 12 => {
            let count = record.count(1).filter(|count| *count > 0);
            count
                .and_then(|count| {
                    let expected_end = count.checked_mul(2_usize)?.checked_add(2_usize)?;
                    Some((count, expected_end))
                })
                .is_some_and(|(count, expected_end)| {
                    end == expected_end
                        && (0..count).all(|offset| {
                            (|| -> Option<()> {
                                let start: usize =
                                    offset.checked_mul(2_usize)?.checked_add(2_usize)?;
                                if record.string(start).is_none_or(<[u8]>::is_empty) {
                                    return None;
                                }
                                existing_pointer(record, start.checked_add(1_usize)?, entries)?;
                                Some(())
                            })()
                            .is_some()
                        })
                })
        }
        13 => {
            let geometry_count = record.count(2).filter(|count| *count > 0);
            let dimension = existing_pointer(record, 3, entries);
            record.integer(1) == Some(1)
                && geometry_count
                    .and_then(|count| count.checked_add(4_usize))
                    .is_some_and(|expected_end| {
                        end == expected_end
                            && (4..expected_end)
                                .all(|index| existing_pointer(record, index, entries).is_some())
                    })
                && dimension.is_some_and(|sequence| {
                    entries
                        .get(sequence)
                        .is_some_and(|target| dimension_type(target.entity_type))
                        && records.get(&sequence).is_some_and(|member| {
                            has_association_back_pointer(
                                member,
                                entry.sequence,
                                trailing_pointer_analysis,
                            )
                        })
                })
        }
        16 => {
            let count = record.count(2).filter(|count| *count > 0);
            let transform_valid = match record.integer(3) {
                Some(0) => true,
                Some(_) => existing_pointer(record, 3, entries).is_some_and(|sequence| {
                    entries
                        .get(sequence)
                        .is_some_and(|target| target.entity_type == 124 && target.form == 0)
                }),
                None => false,
            };
            record.integer(1) == Some(1)
                && transform_valid
                && count
                    .and_then(|count| count.checked_add(4_usize))
                    .is_some_and(|expected_end| {
                        end == expected_end
                            && (4..expected_end)
                                .all(|index| existing_pointer(record, index, entries).is_some())
                    })
        }
        21 => {
            let geometry_count = record.count(2).filter(|count| *count > 0);
            let dimension = existing_pointer(record, 3, entries);
            let dimension_entry = dimension.and_then(|sequence| entries.get(sequence).copied());
            let orientation_valid = record.integer(4).is_some_and(|orientation| {
                dimension_entry.is_some_and(|dimension| match dimension.entity_type {
                    202 => matches!(orientation, 0..=3),
                    216 => matches!(orientation, 4..=7),
                    218 => matches!(orientation, 6..=7),
                    206 | 220 | 222 => orientation == 0,
                    _ => false,
                })
            });
            let angle_valid = record.number(5).is_some();
            let geometry_valid = geometry_count
                .and_then(|count| {
                    let expected_end = count.checked_mul(5_usize)?.checked_add(6_usize)?;
                    Some((count, expected_end))
                })
                .is_some_and(|(count, expected_end)| {
                    end == expected_end
                        && (0..count).all(|offset| {
                            (|| -> Option<()> {
                                let start: usize =
                                    offset.checked_mul(5_usize)?.checked_add(6_usize)?;
                                let pointer_valid = match record.integer(start) {
                                    Some(0) => offset.checked_add(1_usize) == Some(count),
                                    Some(_) => existing_pointer(record, start, entries).is_some(),
                                    None => false,
                                };
                                if !pointer_valid {
                                    return None;
                                }
                                if !record
                                    .integer(start.checked_add(1_usize)?)
                                    .is_some_and(|location| matches!(location, 0..=5))
                                {
                                    return None;
                                }
                                for field in
                                    start.checked_add(2_usize)?..=start.checked_add(4_usize)?
                                {
                                    record.number(field)?;
                                }
                                Some(())
                            })()
                            .is_some()
                        })
                });
            let arrow_cardinality_valid = dimension_entry.is_none_or(|dimension| {
                if dimension.entity_type != 216 {
                    return true;
                }
                let arrow_count = records
                    .get(&dimension.sequence)
                    .map(|dimension_record| {
                        [2, 3]
                            .into_iter()
                            .filter_map(|index| existing_pointer(dimension_record, index, entries))
                            .filter(|sequence| {
                                entries
                                    .get(*sequence)
                                    .is_some_and(|leader| leader.form != 4)
                            })
                            .count()
                    })
                    .unwrap_or_default();
                arrow_count != 2 || geometry_count == Some(2)
            });
            record.integer(1) == Some(1)
                && orientation_valid
                && angle_valid
                && geometry_valid
                && arrow_cardinality_valid
                && dimension.is_some_and(|dimension| {
                    association_owners
                        .get(&entry.sequence)
                        .is_some_and(|owners| owners.as_slice() == [dimension])
                })
                && entry.status.is_physically_dependent()
        }
        _ => false,
    }
}

fn plane_carrier(index: &ModelIndex<'_>, sequence: u32) -> Option<(Point3, UnitVector3)> {
    let mut key_storage = [0_u8; 64];
    let key = crate::ids::directory_lookup_key("iges:model:surface#D", sequence, &mut key_storage)?;
    let surface = index.surfaces(key, cadmpeg_ir::index::StandardIndex)?;
    match surface.geometry.solved() {
        Some(SolvedSurfaceGeometry::Plane(plane_surface)) => {
            let origin = plane_surface.origin().get();
            Some((origin, *plane_surface.frame().axis()))
        }
        _ => None,
    }
}

fn planes_are_coplanar(
    parent: (Point3, UnitVector3),
    child: (Point3, UnitVector3),
    resolution: f64,
) -> bool {
    parallel::planes(parent, child, LEGACY_PLANE_NORMAL_EPSILON)
        .is_some_and(|(_, distance)| distance.abs() <= resolution)
}

fn linear_nurbs_is_simple_closed(
    nurbs: &NurbsCurve,
    parameter_range: [f64; 2],
    context: PlaneBoundarySimplicity<'_, '_>,
) -> Result<bool, PlaneBoundaryError> {
    let Some(points) =
        linear_nurbs_points(nurbs, parameter_range, |weight| weight <= 0.0, context.ctx)?
    else {
        return Ok(false);
    };
    let Some(points) = points
        .into_iter()
        .map(|point| {
            context
                .transform
                .apply_point(point)
                .map(cadmpeg_ir::scalar::FinitePoint3::get)
        })
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(false);
    };
    closed_points_are_simple(&points, context)
}

fn closed_points_are_simple(
    points: &[Point3],
    context: PlaneBoundarySimplicity<'_, '_>,
) -> Result<bool, PlaneBoundaryError> {
    let resolution = context.resolution;
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return Ok(false);
    };
    if points.len() < 3 || !points_coincide(first, last, resolution) {
        return Ok(false);
    }
    if !context.pairs.admit(points.len()) {
        return Err(PlaneBoundaryError::PairLimit);
    }
    let Some(projected) = plane_coordinates(points, context.plane) else {
        return Ok(false);
    };
    Ok(super::geometry::closed_polyline_is_simple(
        points,
        &projected,
        resolution,
        |point| *point,
    ))
}

fn analytic_curve_is_simple_closed(
    geometry: &SolvedCurveGeometry,
    parameter_range: [f64; 2],
) -> bool {
    let period = parameter_range[1] - parameter_range[0];
    if !period.is_finite() || period <= 0.0 || !angularly_equal(period, std::f64::consts::TAU) {
        return false;
    }
    matches!(
        geometry,
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)
    )
}

#[derive(Clone, Copy)]
struct PlaneBoundarySimplicity<'pass, 'ctx> {
    plane: (Point3, Vector3),
    resolution: f64,
    pairs: &'pass PlanarPairBudget,
    transform: Transform,
    ctx: &'ctx DecodeContext<'ctx>,
}

#[derive(Clone, Copy)]
struct PlaneBoundaryRules<'pass> {
    resolution: f64,
    pairs: &'pass PlanarPairBudget,
}

fn bounded_plane_curve_is_simple(
    geometry: &SolvedCurveGeometry,
    context: PlaneBoundarySimplicity<'_, '_>,
    source_is_certified_simple: bool,
    parameter_range: Option<[f64; 2]>,
) -> Result<bool, PlaneBoundaryError> {
    let _nested = context.ctx.enter_nested("iges plane boundary simplicity")?;
    match geometry {
        SolvedCurveGeometry::Degenerate(_)
        | SolvedCurveGeometry::Line(_)
        | SolvedCurveGeometry::Parabola(_)
        | SolvedCurveGeometry::Hyperbola(_)
        | SolvedCurveGeometry::Composite { .. }
        | SolvedCurveGeometry::Unknown { .. } => Ok(false),
        SolvedCurveGeometry::Transformed(placed) => {
            let Ok(transform) = context.transform.compose(*placed.transform()) else {
                return Ok(false);
            };
            bounded_plane_curve_is_simple(
                placed.basis(),
                PlaneBoundarySimplicity {
                    transform,
                    ..context
                },
                source_is_certified_simple,
                parameter_range,
            )
        }
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => {
            Ok(parameter_range
                .is_some_and(|range| analytic_curve_is_simple_closed(geometry, range)))
        }
        SolvedCurveGeometry::Nurbs(nurbs) => {
            if source_is_certified_simple {
                return Ok(true);
            }
            let Some(range) = parameter_range else {
                return Ok(false);
            };
            linear_nurbs_is_simple_closed(nurbs, range, context)
        }
        SolvedCurveGeometry::Polyline(polyline) => {
            let active_range_matches = parameter_range.is_none_or(|range| {
                polyline.parameters().is_some_and(|mut parameters| {
                    let first = parameters.next();
                    let last = parameters.last().or(first);
                    first.map(cadmpeg_ir::scalar::FiniteReal::get) == Some(range[0])
                        && last.map(cadmpeg_ir::scalar::FiniteReal::get) == Some(range[1])
                })
            });
            if !active_range_matches {
                return Ok(false);
            }
            let points = polyline
                .points()
                .map(|point| {
                    context
                        .transform
                        .apply_point(point.get())
                        .map(cadmpeg_ir::scalar::FinitePoint3::get)
                })
                .collect::<Option<Vec<_>>>();
            let Some(points) = points else {
                return Ok(false);
            };
            closed_points_are_simple(&points, context)
        }
    }
}

enum PlaneBoundaryError {
    MissingEdge,
    MissingCurve,
    MissingCurveCarrier,
    NotSimple,
    NotCoplanar,
    MissingStart,
    MissingEnd,
    NotClosed,
    PairLimit,
    Resource(CodecError),
}

impl PlaneBoundaryError {
    fn message(self) -> Result<&'static str, CodecError> {
        Ok(match self {
            Self::MissingEdge => "plane boundary curve was not projected as a bounded edge",
            Self::MissingCurve => "plane boundary edge has no curve carrier",
            Self::MissingCurveCarrier => "plane boundary edge curve carrier is missing",
            Self::NotSimple => {
                "plane boundary curve is not proven simple, degenerate, cyclic, or self-intersecting"
            }
            Self::PairLimit => {
                "plane boundary simplicity check does not fit the pass's remaining MAX_PLANAR_POINT_PAIRS allowance"
            }
            Self::NotCoplanar => "plane boundary curve does not lie in the plane",
            Self::MissingStart => "plane boundary start vertex is missing",
            Self::MissingEnd => "plane boundary end vertex is missing",
            Self::NotClosed => "plane boundary curve is not closed",
            Self::Resource(error) => return Err(error),
        })
    }
}

impl From<CodecError> for PlaneBoundaryError {
    fn from(error: CodecError) -> Self {
        Self::Resource(error)
    }
}

struct PlaneBoundary {
    index: usize,
    edge: Edge,
    winding: BoundaryWinding,
}

fn push_unresolved_plane_windings(
    losses: &mut Vec<LossNote>,
    entry: &DirectoryEntry,
    boundaries: &[PlaneBoundary],
) {
    for boundary in boundaries {
        if let BoundaryWinding::Unresolved(reason) = boundary.winding {
            super::push_attributed_loss(
                losses,
                entry,
                crate::loss::IgesLossCode::BoundaryWindingUnresolved,
                format_args!(
                    "IGES plane boundary {} keeps its source traversal: {reason}",
                    boundary.index
                ),
            );
        }
    }
}

fn plane_boundary(
    index: &ModelIndex<'_>,
    (origin, normal): (Point3, UnitVector3),
    face_normal: UnitVector3,
    (boundary_index, boundary_sequence): (usize, u32),
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    rules: PlaneBoundaryRules<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<PlaneBoundary, PlaneBoundaryError> {
    let plane = (origin, *normal.as_raw());
    let resolution = rules.resolution;
    let mut key_storage = [0_u8; 64];
    let key =
        crate::ids::directory_lookup_key("iges:model:edge#D", boundary_sequence, &mut key_storage)
            .ok_or(PlaneBoundaryError::MissingEdge)?;
    let source_edge = index
        .edges(key, cadmpeg_ir::index::StandardIndex)
        .ok_or(PlaneBoundaryError::MissingEdge)?;
    let curve_id = source_edge
        .curve()
        .ok_or(PlaneBoundaryError::MissingCurve)?;
    let curve = index
        .curves(curve_id.as_str(), cadmpeg_ir::index::StandardIndex)
        .ok_or(PlaneBoundaryError::MissingCurveCarrier)?;
    let Some(geometry) = curve.geometry.solved() else {
        return Err(PlaneBoundaryError::MissingCurveCarrier);
    };
    let source_is_certified_simple = entries
        .get(boundary_sequence)
        .is_some_and(|entry| entry.entity_type == 106 && entry.form == 63);
    let simple = match ctx.run_part(|| {
        match bounded_plane_curve_is_simple(
            geometry,
            PlaneBoundarySimplicity {
                plane,
                resolution,
                pairs: rules.pairs,
                transform: Transform::identity(),
                ctx,
            },
            source_is_certified_simple,
            source_edge
                .param_range()
                .map(cadmpeg_ir::scalar::FiniteVector::get),
        ) {
            Ok(simple) => Ok(Ok(simple)),
            Err(PlaneBoundaryError::Resource(error)) => Err(error),
            Err(other) => Ok(Err(other)),
        }
    })? {
        Ok(Ok(simple)) => simple,
        Ok(Err(other)) => return Err(other),
        Err(_) => return Err(PlaneBoundaryError::NotSimple),
    };
    if !simple {
        return Err(PlaneBoundaryError::NotSimple);
    }
    if !curve_geometry_coplanar(
        geometry,
        index,
        Transform::identity(),
        plane,
        resolution,
        &mut BTreeSet::new(),
        ctx,
    )? {
        return Err(PlaneBoundaryError::NotCoplanar);
    }
    let start = source_edge
        .start()
        .and_then(|vertex| point_position(index, vertex).map(FinitePoint3::get))
        .ok_or(PlaneBoundaryError::MissingStart)?;
    let end = source_edge
        .end()
        .and_then(|vertex| point_position(index, vertex).map(FinitePoint3::get))
        .ok_or(PlaneBoundaryError::MissingEnd)?;
    if !points_coincide(start, end, resolution) {
        return Err(PlaneBoundaryError::NotClosed);
    }
    let winding = match source_edge.param_range() {
        Some(range) => closed_curve_winding(
            (&curve.geometry, range.get()),
            *face_normal.as_raw(),
            boundary_index == 0,
            ctx,
        )?,
        None => BoundaryWinding::Unresolved("its curve states no parameter range"),
    };
    Ok(PlaneBoundary {
        index: boundary_index,
        edge: source_edge.clone(),
        winding,
    })
}

fn plane_face_draft(
    surface_sequence: u32,
    source_sequence: u32,
    stem: &crate::ids::Stem,
    boundaries: Vec<PlaneBoundary>,
    resolution: f64,
    sequences: &mut super::geometry::SourceSequences,
    ctx: &DecodeContext<'_>,
) -> Result<ModelDraft, LegacyPlaneError> {
    let tolerance = if resolution > 0.0 {
        Some(
            cadmpeg_ir::scalar::PositiveLength::new(resolution)
                .ok_or("face tolerance must be finite")?,
        )
    } else {
        None
    };
    let body_id = crate::ids::body(stem);
    sequences.record_body(&body_id, source_sequence, stem);
    let region_id = crate::ids::region(stem);
    let shell_id = crate::ids::shell(stem);
    let face_id = crate::ids::face(stem);
    sequences.record_face(&face_id, source_sequence);
    let mut candidate = ModelDraft::new();
    let mut loop_ids = Vec::new();
    for PlaneBoundary {
        index: boundary_index,
        edge,
        winding,
    } in boundaries
    {
        let edge_id = edge.id.clone();

        ctx.charge_entities(1, "iges_geometry_structure")?;
        candidate.geometry_mut().edges.push(edge);
        let loop_id = crate::ids::r#loop(&stem.slot(boundary_index));
        let coedge_id = crate::ids::coedge(&stem.slot(boundary_index));

        ctx.charge_entities(1, "iges_geometry_structure")?;
        candidate.geometry_mut().coedges.push(Coedge::new(
            coedge_id.clone(),
            loop_id.clone(),
            edge_id,
            coedge_id.clone(),
            if winding == BoundaryWinding::Reversed {
                Sense::Reversed
            } else {
                Sense::Forward
            },
        ));
        let ring_coedges = vec![coedge_id];
        let Ok(ring) = cadmpeg_ir::topology::LoopRing::new(ring_coedges, Vec::new()) else {
            return Err("legacy plane loop ring is invalid".into());
        };

        ctx.charge_entities(1, "iges_geometry_structure")?;
        candidate.geometry_mut().loops.push(Loop {
            id: loop_id.clone(),
            face: face_id.clone(),
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(ring),
        });
        loop_ids.push(loop_id);
    }
    let face_loops = if loop_ids.is_empty() {
        cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new())
    } else {
        let outer = loop_ids.remove(0);
        cadmpeg_ir::topology::FaceLoops::classified(outer, loop_ids)
    };

    ctx.charge_entities(1, "iges_geometry_structure")?;
    candidate.geometry_mut().faces.push(Face {
        tolerance,
        ..Face::new(
            face_id.clone(),
            shell_id.clone(),
            crate::ids::surface(&crate::ids::Stem::directory(surface_sequence)),
            Sense::Forward,
            face_loops,
        )
    });
    let shell = Shell::new(shell_id.clone(), region_id.clone());

    ctx.charge_entities(1, "iges_geometry_structure")?;
    candidate.geometry_mut().shells.push(shell);
    let region_shells = vec![shell_id];

    ctx.charge_entities(1, "iges_geometry_structure")?;
    candidate.geometry_mut().regions.push(Region::new(
        region_id.clone(),
        body_id.clone(),
        region_shells,
    ));

    ctx.charge_entities(1, "iges_geometry_structure")?;
    candidate
        .geometry_mut()
        .bodies
        .push(Body::new(body_id, BodyKind::Sheet));
    candidate.model_mut().finalize();
    Ok(candidate)
}

enum LegacyPlaneError {
    Invalid(&'static str),
    Resource(CodecError),
}

impl From<&'static str> for LegacyPlaneError {
    fn from(message: &'static str) -> Self {
        Self::Invalid(message)
    }
}

impl From<CodecError> for LegacyPlaneError {
    fn from(error: CodecError) -> Self {
        Self::Resource(error)
    }
}

impl LegacyPlaneError {
    fn non_resource(self) -> Result<&'static str, CodecError> {
        match self {
            Self::Invalid(message) => Ok(message),
            Self::Resource(error) => Err(error),
        }
    }
}

#[derive(Clone, Copy)]
struct LegacyPlaneSource<'a> {
    entry: &'a DirectoryEntry,
    records: &'a BTreeMap<u32, &'a ParameterRecord>,
    record: &'a ParameterRecord,
    /// The sequence of the Type 108 Form 1 face that bounds the hole.
    parent: u32,
    trailing_pointer_analysis: &'a BTreeMap<u32, TrailingPointerAnalysis>,
}

struct LostHole {
    loop_id: cadmpeg_ir::ids::LoopId,
    child: LostChild,
}

enum LostChild {
    Malformed,
    Dangling(i64),
    Unbounded(u32, &'static str),
}

struct LegacyFace {
    draft: ModelDraft,
    planes: Vec<u32>,
    lost: Vec<LostHole>,
}

fn legacy_single_parent_face(
    index: &ModelIndex<'_>,
    source: LegacyPlaneSource<'_>,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    rules: PlaneBoundaryRules<'_>,
    ctx: &DecodeContext<'_>,
    sequences: &mut super::geometry::SourceSequences,
    losses: &mut Vec<LossNote>,
) -> Result<Option<LegacyFace>, LegacyPlaneError> {
    let LegacyPlaneSource {
        entry,
        records,
        record,
        parent: parent_sequence,
        trailing_pointer_analysis,
    } = source;
    let Some(child_count) = record.count(2).filter(|count| *count > 0) else {
        return Err("legacy single-parent plane hole has no children".into());
    };
    let Some(children_end) = child_count.checked_add(4_usize) else {
        return Err("legacy single-parent plane hole child count overflows".into());
    };
    let mut children = Vec::new();
    for field in 4..children_end {
        children.push((
            record.integer(field),
            existing_pointer(record, field, entries),
        ));
    }
    let has_plane_child = children.iter().any(|(_, sequence)| {
        sequence
            .and_then(|sequence| entries.get(sequence))
            .is_some_and(|child| child.entity_type == 108 && child.form == -1)
    });
    let has_independent_plane = children.iter().any(|(_, sequence)| {
        sequence
            .and_then(|sequence| entries.get(sequence))
            .is_some_and(|child| child.entity_type == 108 && child.form == 1)
    });
    if !has_plane_child
        && (has_independent_plane || children.iter().all(|(_, sequence)| sequence.is_some()))
    {
        return Ok(None);
    }

    let resolution = rules.resolution;
    let stem =
        crate::ids::Stem::word_directory(crate::ids::Word::LegacySingleParent, entry.sequence);
    let parent_plane = plane_carrier(index, parent_sequence)
        .ok_or("legacy single-parent parent plane was not projected")?;
    let boundary = |boundary_index: usize,
                    plane_sequence: u32,
                    plane: (Point3, UnitVector3)|
     -> Result<PlaneBoundary, LegacyPlaneError> {
        let boundary_sequence = records
            .get(&plane_sequence)
            .and_then(|plane| existing_pointer(plane, 5, entries))
            .ok_or("legacy single-parent plane has an invalid boundary pointer")?;
        let mut boundary = plane_boundary(
            index,
            plane,
            parent_plane.1,
            (boundary_index, boundary_sequence),
            entries,
            rules,
            ctx,
        )
        .map_err(|error| match error.message() {
            Ok(message) => LegacyPlaneError::Invalid(message),
            Err(resource) => LegacyPlaneError::Resource(resource),
        })?;
        boundary.edge.id = crate::ids::edge(&stem.tail_index(boundary_index));
        if let Some(ends) = &mut boundary.edge.ends {
            ends.end = ends.start.clone();
        }
        Ok(boundary)
    };
    let mut boundaries = vec![boundary(0, parent_sequence, parent_plane)?];
    let mut planes = vec![parent_sequence];
    let mut lost = Vec::new();
    for (offset, (pointer, child)) in children.into_iter().enumerate().filter(|(_, (_, child))| {
        !child
            .and_then(|id| entries.get(id))
            .is_some_and(|entry| entry.entity_type == 108 && entry.form == 1)
            && (has_plane_child || child.is_none())
    }) {
        let Some(boundary_index) = offset.checked_add(1_usize) else {
            return Err("legacy single-parent plane hole index overflows".into());
        };
        let Some(child) = child else {
            lost.push(LostHole {
                loop_id: crate::ids::r#loop(&stem.slot(boundary_index)),
                child: pointer.map_or(LostChild::Malformed, LostChild::Dangling),
            });
            continue;
        };
        let hole = entries
            .get(child)
            .filter(|child| child.entity_type == 108)
            .ok_or("legacy single-parent plane hole names a child that is not a Type 108 plane")
            .and_then(|child_entry| {
                records
                    .get(&child)
                    .is_some_and(|child_record| {
                        has_association_back_pointer(
                            child_record,
                            entry.sequence,
                            trailing_pointer_analysis,
                        )
                    })
                    .then_some(child_entry)
                    .ok_or(
                        "legacy single-parent plane hole child carries no association back \
                         pointer to the relation",
                    )
            })
            .and_then(|child| {
                (child.form == -1 && child.status.is_physically_dependent()).then_some(()).ok_or(
                    "legacy single-parent plane hole requires negative, physically dependent Type 108 children",
                )
            })
            .and_then(|()| {
                plane_carrier(index, child)
                    .ok_or("legacy single-parent child plane was not projected")
            })
            .and_then(|plane| {
                planes_are_coplanar(parent_plane, plane, resolution)
                    .then_some(plane)
                    .ok_or("legacy single-parent plane boundaries are not coplanar")
            })
            .map_err(LegacyPlaneError::Invalid)
            .and_then(|plane| boundary(boundary_index, child, plane));
        match hole {
            Ok(hole) => {
                boundaries.push(hole);
                planes.push(child);
            }
            Err(LegacyPlaneError::Invalid(why)) => lost.push(LostHole {
                loop_id: crate::ids::r#loop(&stem.slot(boundary_index)),
                child: LostChild::Unbounded(child, why),
            }),
            Err(resource) => return Err(resource),
        }
    }
    push_unresolved_plane_windings(losses, entry, &boundaries);
    let mut draft = plane_face_draft(
        parent_sequence,
        entry.sequence,
        &stem,
        boundaries,
        resolution,
        sequences,
        ctx,
    )?;
    if !lost.is_empty() {
        state_holes_unstated(&mut draft);
    }
    Ok(Some(LegacyFace {
        draft,
        planes,
        lost,
    }))
}

/// States the face of `candidate` with its holes not stated in full, for a
/// face whose Type 402 Form 9 hole the projection gives up (§5.6).
fn state_holes_unstated(candidate: &mut ModelDraft) {
    for face in &mut candidate.geometry_mut().faces {
        face.loops = match std::mem::replace(
            &mut face.loops,
            cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
        ) {
            cadmpeg_ir::topology::FaceLoops::Classified { outer, inner } => {
                cadmpeg_ir::topology::FaceLoops::PartialClassified {
                    outer: Some(outer),
                    inner,
                }
            }
            cadmpeg_ir::topology::FaceLoops::Unspecified { loops } => {
                cadmpeg_ir::topology::FaceLoops::PartialUnspecified { loops }
            }
            partial => partial,
        };
    }
}

/// Reads `count` pointers from `cursor`. A zero is null.
fn read_flow_pointers(
    record: &ParameterRecord,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    cursor: &mut usize,
    count: usize,
) -> Option<Vec<Option<u32>>> {
    let end = cursor.checked_add(count)?;
    let pointers = (*cursor..end).map(|index| match record.integer(index)? {
        0 => Some(None),
        _ => existing_pointer(record, index, entries).map(Some),
    });
    *cursor = end;
    pointers.collect()
}

fn flow_associativity(
    entry: &DirectoryEntry,
    record: &ParameterRecord,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    trailing_pointer_analysis: &BTreeMap<u32, TrailingPointerAnalysis>,
    global_table: GlobalTable,
) -> Option<FlowAssociativity> {
    if !flow_associativity_directory_valid(entry, global_table) {
        return None;
    }
    let form = entry.form;
    let context_count = if form == 18 { 2 } else { 1 };
    if record.integer(1) != Some(context_count) {
        return None;
    }
    let counts = (|| {
        Some([
            record.count(2)?,
            record.count(3)?,
            record.count(4)?,
            record.count(5)?,
            record.count(6)?,
            record.count(7)?,
        ])
    })()?;
    if record
        .integer(8)
        .is_none_or(|value| !matches!(value, 0..=2))
    {
        return None;
    }
    let function_flag = (form == 18)
        .then(|| record.integer(9).filter(|value| matches!(value, 0..=2)))
        .flatten();
    if form == 18 && function_flag.is_none() {
        return None;
    }
    let mut cursor = if form == 18 { 10 } else { 9 };
    let required = |cursor: &mut usize, count| -> Option<Vec<u32>> {
        read_flow_pointers(record, entries, cursor, count)?
            .into_iter()
            .collect()
    };
    let associated = required(&mut cursor, counts[0])?;
    let connections = required(&mut cursor, counts[1])?;
    let joins = required(&mut cursor, counts[2])?;
    for _ in 0..counts[3] {
        if record.string(cursor).is_none_or(<[u8]>::is_empty) {
            return None;
        }
        let next = cursor.checked_add(1)?;
        cursor = next;
    }
    let displays = required(&mut cursor, counts[4])?;
    let continuations = read_flow_pointers(record, entries, &mut cursor, counts[5])?;
    let associated_valid = associated.iter().all(|sequence| {
        entries
            .get(*sequence)
            .is_some_and(|target| target.entity_type == 402 && target.form == form)
    });
    let connections_valid = connections.iter().all(|sequence| {
        entries
            .get(*sequence)
            .is_some_and(|target| flow_connection_target_valid(target, form, global_table))
            && (form == 20
                || records.get(sequence).is_some_and(|member| {
                    has_association_back_pointer(member, entry.sequence, trailing_pointer_analysis)
                }))
    });
    let joins_valid = joins.iter().all(|sequence| {
        (form == 20
            || records.get(sequence).is_some_and(|member| {
                has_association_back_pointer(member, entry.sequence, trailing_pointer_analysis)
            }))
            && entries
                .get(*sequence)
                .is_some_and(|target| flow_join_target_valid(target, global_table))
    });
    let displays_valid = displays.iter().all(|sequence| {
        entries
            .get(*sequence)
            .is_some_and(|target| flow_display_target_valid(target, form, global_table))
    });
    let continuations_valid = continuations.iter().flatten().all(|sequence| {
        entries
            .get(*sequence)
            .is_some_and(|target| flow_continuation_target_valid(target, form, global_table))
            && (form == 20
                || records.get(sequence).is_some_and(|member| {
                    has_association_back_pointer(member, entry.sequence, trailing_pointer_analysis)
                }))
    });
    (cursor == record.parameter_end()
        && associated_valid
        && connections_valid
        && joins_valid
        && displays_valid
        && continuations_valid)
        .then_some(FlowAssociativity {
            form,
            associated,
            continuations,
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlacementRejection {
    MissingRecord,
    InvalidDefinition,
    InvalidPlacement,
    InvalidMetadata { definition: u32 },
}

pub(crate) enum PlacementAffineError {
    Invalid(PlacementFailure),
    Resource(CodecError),
}

#[derive(Debug)]
pub(crate) enum PlacementFailure {
    /// The definition pointer or a supplied placement field has the wrong
    /// lexical type, a non-finite value, or a non-positive scale.
    Field,
    /// The finite placement fields compose to a non-finite transform.
    NonFinite,
    Transform(TransformFailure),
}

impl PlacementFailure {
    pub(crate) fn cause(&self) -> Cause {
        match self {
            Self::Field => Cause::Unreadable,
            Self::NonFinite => Cause::Undecoded,
            Self::Transform(failure) => failure.cause(),
        }
    }

    pub(crate) fn needs(&self) -> Option<u32> {
        match self {
            Self::Transform(failure) => failure.needs(),
            Self::Field | Self::NonFinite => None,
        }
    }
}

impl std::fmt::Display for PlacementFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Field => formatter.write_str(
                "a placement field has the wrong lexical type, a non-finite value, or a \
                 non-positive scale",
            ),
            Self::NonFinite => formatter.write_str("the placement is not finite"),
            Self::Transform(failure) => write!(formatter, "{failure}"),
        }
    }
}

impl From<()> for PlacementAffineError {
    fn from((): ()) -> Self {
        Self::Invalid(PlacementFailure::Field)
    }
}

impl From<TransformResolutionError> for PlacementAffineError {
    fn from(error: TransformResolutionError) -> Self {
        match error {
            TransformResolutionError::Invalid(failure) => {
                Self::Invalid(PlacementFailure::Transform(failure))
            }
            TransformResolutionError::Resource(error) => Self::Resource(error),
        }
    }
}

impl PlacementAffineError {
    pub(crate) fn non_resource(self) -> Result<PlacementFailure, CodecError> {
        match self {
            Self::Invalid(failure) => Ok(failure),
            Self::Resource(error) => Err(error),
        }
    }
}

pub(crate) fn placement_affine(
    instance: &DirectoryEntry,
    record: &ParameterRecord,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    matrices: MatrixContext,
    ctx: &DecodeContext<'_>,
) -> Result<(u32, Transform), PlacementAffineError> {
    let length_factor = matrices.length_factor_mm;
    let definition = super::pointer(record, 1).ok_or(())?;
    let translation_component = |index| {
        record
            .number_or(index, 0.0)
            .and_then(FiniteReal::new)
            .ok_or(())
    };
    let scale_component = |index, default| {
        record
            .number_or(index, default)
            .and_then(PositiveReal::new)
            .ok_or(())
    };
    let x_scale = scale_component(5, 1.0)?;
    let scales = if instance.entity_type == 420 {
        [
            x_scale,
            scale_component(6, x_scale.get())?,
            scale_component(7, x_scale.get())?,
        ]
    } else {
        [x_scale; 3]
    };
    let translation = Transform::affine([
        [
            1.0,
            0.0,
            0.0,
            translation_component(2)?.get() * length_factor,
        ],
        [
            0.0,
            1.0,
            0.0,
            translation_component(3)?.get() * length_factor,
        ],
        [
            0.0,
            0.0,
            1.0,
            translation_component(4)?.get() * length_factor,
        ],
    ])
    .ok_or(PlacementAffineError::Invalid(PlacementFailure::NonFinite))?;
    let scale = Transform::affine([
        [scales[0].get(), 0.0, 0.0, 0.0],
        [0.0, scales[1].get(), 0.0, 0.0],
        [0.0, 0.0, scales[2].get(), 0.0],
    ])
    .ok_or(PlacementAffineError::Invalid(PlacementFailure::NonFinite))?;
    let directory = if instance.transform == 0 {
        Transform::identity()
    } else {
        resolve_transform(
            instance.transform,
            entries,
            records,
            matrices,
            &mut std::collections::BTreeSet::new(),
            ctx,
        )
        .map_err(PlacementAffineError::from)?
    };
    let non_finite = |_| PlacementAffineError::Invalid(PlacementFailure::NonFinite);
    Ok((
        definition,
        directory
            .compose(translation.compose(scale).map_err(non_finite)?)
            .map_err(non_finite)?,
    ))
}

#[derive(Clone, Copy)]
pub(super) struct ProjectInputs<'a> {
    pub(super) directory: &'a [DirectoryEntry],
    pub(super) parameters: &'a [ParameterRecord],
    pub(super) trailing_pointer_analysis: &'a BTreeMap<u32, TrailingPointerAnalysis>,
    pub(super) property_owners: &'a BTreeMap<u32, Vec<u32>>,
    pub(super) global: &'a ProjectedGlobal,
    pub(super) limits: super::geometry::ProjectionLimits,
}

pub(super) struct StructureProjection {
    pub(super) outcome: ProjectionOutcome,
    pub(super) placement_rejections: BTreeMap<u32, PlacementRejection>,
    pub(super) root_occurrences: Vec<cadmpeg_ir::ids::OccurrenceId>,
}

pub(super) fn project(
    ir: &mut CadIr,
    inputs: ProjectInputs<'_>,
    ctx: &DecodeContext<'_>,
    sequences: &mut super::geometry::SourceSequences,
) -> Result<StructureProjection, CodecError> {
    let ProjectInputs {
        directory,
        parameters,
        trailing_pointer_analysis,
        property_owners: owners_by_property,
        global,
        limits,
    } = inputs;
    let records = crate::parameter::by_directory(parameters);
    let entries = crate::directory::seq_index(directory);
    let association_owners =
        pointer_owners(trailing_pointer_analysis, ResolvedGroups::associations);
    let sheet_identity = |record: &'_ ParameterRecord| -> Option<(i64, Vec<u8>)> {
        record.integer(2).zip(record.string(3).map(<[u8]>::to_vec))
    };
    let unique_sheets = cadmpeg_core::decode::unique_keys(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 406 && entry.form == 33)
            .filter_map(|entry| sheet_identity(records.get(&entry.sequence)?)),
    );
    let mut decoded = BTreeSet::new();
    let mut losses = Vec::new();
    let planar_pairs = PlanarPairBudget::new(limits);
    let boundary_rules = PlaneBoundaryRules {
        resolution: global.minimum_resolution_mm(),
        pairs: &planar_pairs,
    };
    let mut assemblies = BTreeMap::new();
    let mut attribute_shapes = BTreeMap::<u32, Vec<(i64, usize)>>::new();
    let mut legacy_face_candidates = Vec::<(&DirectoryEntry, u32, FaceId, ModelDraft)>::new();
    let index = ModelIndex::new_model_only(ir);
    let mut legacy_plane_sequences = BTreeSet::new();
    let mut failed_holes = Vec::<(&DirectoryEntry, u32, cadmpeg_ir::report::loss::LossNote)>::new();
    let mut lost_holes = Vec::<(&DirectoryEntry, FaceId, LostHole)>::new();
    let mut hole_relations = BTreeMap::<u32, u32>::new();
    let mut flows = BTreeMap::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 402 && matches!(entry.form, 18 | 20))
    {
        let Some(record) = records.get(&entry.sequence).copied() else {
            continue;
        };
        if let Some(flow) = flow_associativity(
            entry,
            record,
            &entries,
            &records,
            trailing_pointer_analysis,
            global.global_table(),
        ) {
            flows.insert(entry.sequence, flow);
        }
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 406 && matches!(entry.form, 2..=15 | 18..=36))
    {
        let Some(record) = super::require_entity_finding_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let owners = owners_by_property
            .get(&entry.sequence)
            .into_iter()
            .flatten()
            .copied()
            .filter(|sequence| *sequence != entry.sequence)
            .collect::<Vec<_>>();
        let fields_valid = property_fields_valid(entry, record, record.parameter_end(), &entries);
        let noncanonical_unattached_file_list = entry.form == 12
            && owners.is_empty()
            && entry
                .status
                .subordinate()
                .is_some_and(|sub| sub != Subordinate::Independent);
        let attachment_valid = entry.status.subordinate() == Some(Subordinate::Independent)
            || !owners.is_empty()
            || noncanonical_unattached_file_list;
        let noncanonical_generic_data_subordinate = entry.form == 27
            && owners.len() == 1
            && entry.status.subordinate().is_some()
            && !entry.status.is_physically_dependent();
        let reference_designator_valid = entry.form != 7
            || owners.iter().all(|owner| {
                entries
                    .get(*owner)
                    .is_some_and(|owner| owner.entity_type != 420)
            });
        let owner_kind_valid = match entry.form {
            22 => {
                !owners.is_empty()
                    && owners.iter().all(|owner| {
                        entries
                            .get(*owner)
                            .is_some_and(|owner| owner.entity_type == 404)
                    })
            }
            23 => {
                !owners.is_empty()
                    && owners.iter().all(|owner| {
                        entries
                            .get(*owner)
                            .is_some_and(|owner| group_type(owner.entity_type, owner.form))
                    })
            }
            26 => {
                !owners.is_empty()
                    && owners.iter().all(|owner| {
                        entries
                            .get(*owner)
                            .is_some_and(|owner| matches!(owner.entity_type, 116 | 132))
                    })
            }
            27 => {
                owners.len() == 1
                    && (entry.status.is_physically_dependent()
                        || noncanonical_generic_data_subordinate)
            }
            28 | 29 => {
                !owners.is_empty()
                    && owners.iter().all(|owner| {
                        entries
                            .get(*owner)
                            .is_some_and(|owner| dimension_type(owner.entity_type))
                    })
            }
            30 => {
                let note_count = record.count(13).unwrap_or_default();
                let owners_valid = !owners.is_empty()
                    && (note_count == 0 || owners.len() == 1)
                    && owners.iter().all(|owner| {
                        let Some(owner_entry) = entries.get(*owner) else {
                            return false;
                        };
                        if !dimension_type(owner_entry.entity_type) {
                            return false;
                        }
                        let Some(owner_record) = records.get(owner) else {
                            return false;
                        };
                        let groups = trailing_groups(
                            trailing_pointer_analysis,
                            owner_record.directory_sequence,
                        );
                        let has_basic = groups.as_ref().is_some_and(|groups| {
                            groups.properties().iter().any(|sequence| {
                                entries.get(*sequence).is_some_and(|property| {
                                    property.entity_type == 406 && property.form == 31
                                })
                            })
                        });
                        let display_count = groups.as_ref().map_or(0, |groups| {
                            groups
                                .properties()
                                .iter()
                                .filter(|sequence| {
                                    entries.get(**sequence).is_some_and(|property| {
                                        property.entity_type == 406 && property.form == 30
                                    })
                                })
                                .count()
                        });
                        let basic_consistent = (record.integer(2) == Some(2)) == has_basic;
                        let notes_valid = note_count == 0
                            || existing_pointer(owner_record, 1, &entries).is_some_and(|note| {
                                entries.get(note).is_some_and(|note| {
                                    crate::profile::general_note_type(note.entity_type, note.form)
                                }) && records
                                    .get(&note)
                                    .and_then(|note| note.integer(1))
                                    .is_some_and(|text_count| {
                                        (0..note_count).all(|offset| {
                                            offset
                                                .checked_mul(3_usize)
                                                .and_then(|span| span.checked_add(16_usize))
                                                .and_then(|field| record.integer(field))
                                                .is_some_and(|last| last <= text_count)
                                        })
                                    })
                            });
                        display_count == 1 && basic_consistent && notes_valid
                    });
                owners_valid
            }
            31 => {
                entry.status.is_physically_dependent()
                    && owners.len() == 1
                    && owners.first().is_some_and(|&owner| {
                        entries
                            .get(owner)
                            .is_some_and(|owner| dimension_type(owner.entity_type))
                    })
            }
            32 => {
                !owners.is_empty()
                    && owners.iter().all(|owner| {
                        entries
                            .get(*owner)
                            .is_some_and(|owner| owner.entity_type == 404)
                    })
            }
            33 => {
                let unique_identity = sheet_identity(record)
                    .is_some_and(|identity| unique_sheets.contains(&identity));
                let sole_sheet_id = owners.first().is_some_and(|owner| {
                    records.get(owner).is_some_and(|owner_record| {
                        trailing_groups(trailing_pointer_analysis, owner_record.directory_sequence)
                            .is_some_and(|groups| {
                                groups
                                    .properties()
                                    .iter()
                                    .filter(|sequence| {
                                        entries.get(**sequence).is_some_and(|property| {
                                            property.entity_type == 406 && property.form == 33
                                        })
                                    })
                                    .count()
                                    == 1
                            })
                    })
                });
                owners.len() == 1
                    && owners.first().is_some_and(|&owner| {
                        entries
                            .get(owner)
                            .is_some_and(|owner| owner.entity_type == 404)
                    })
                    && unique_identity
                    && sole_sheet_id
            }
            34 => {
                owners.len() == 1
                    && owners.first().is_some_and(|&owner| {
                        entries.get(owner).is_some_and(|owner| {
                            crate::profile::general_note_type(owner.entity_type, owner.form)
                        })
                    })
            }
            35 => {
                owners.len() == 1
                    && owners.first().is_some_and(|&owner| {
                        entries.get(owner).is_some_and(|owner| {
                            owner.entity_type == 312
                                || crate::profile::general_note_type(owner.entity_type, owner.form)
                        })
                    })
            }
            36 => {
                let arity = record
                    .integer(1)
                    .and_then(|value| usize::try_from(value).ok());
                !owners.is_empty()
                    && owners.iter().all(|owner| {
                        entries
                            .get(*owner)
                            .and_then(|owner| closure_owner_dimension(owner.entity_type))
                            == arity
                    })
            }
            _ => true,
        };
        if fields_valid && attachment_valid && reference_designator_valid && owner_kind_valid {
            if noncanonical_unattached_file_list || noncanonical_generic_data_subordinate {
                super::push_attributed_loss(
                    &mut losses,
                    entry,
                    crate::loss::IgesLossCode::DirectoryMetadataNoncanonical,
                    format_args!(
                        "Directory D{} Type 406 Form {} subordinate switch is noncanonical; property retained",
                        entry.sequence, entry.form
                    ),
                );
            }
            decoded.insert(entry.sequence);
        } else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("property value layout, attachment, or owner kind is invalid"),
            );
        }
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 322 && matches!(entry.form, 0..=2))
    {
        let Some(record) = super::require_entity_finding_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let name_valid = matches!(
            record.value(1),
            Some(TokenValue::String(_) | TokenValue::Omitted)
        );
        let list_type_valid = record.integer(2).is_some_and(|value| {
            attribute_list_type_meaning(value, global.global_table()).is_some()
        });
        let attributes = attribute_table::attributes(record, entry.form, record.parameter_end())
            .map_or_else(Vec::new, |(attributes, _)| attributes);
        let mut attribute_types = BTreeSet::new();
        let shape = attributes
            .iter()
            .map(|attribute| {
                record
                    .integer(attribute.at)
                    .filter(|value| (0..=9999).contains(value) && attribute_types.insert(*value))?;
                let data_type = record
                    .integer(attribute.at.checked_add(1_usize)?)
                    .filter(|value| matches!(value, 0..=6))?;
                let values_valid = attribute.values(entry.form).all(|value| {
                    let template_valid = entry.form != 2
                        || value
                            .checked_add(1_usize)
                            .and_then(|field| record.integer_or(field, 0))
                            .is_some_and(|template| {
                                template == 0
                                    || stated_target(template, &entries)
                                        .is_some_and(|target| target.entity_type == 312)
                            });
                    template_valid && attribute_value_valid(record, value, data_type, &entries)
                });
                values_valid.then_some((data_type, attribute.count?))
            })
            .collect::<Option<Vec<_>>>()
            .filter(|shape| !shape.is_empty());
        if let Some(shape) = shape.filter(|_| name_valid && list_type_valid) {
            decoded.insert(entry.sequence);
            if entry.form == 0 {
                attribute_shapes.insert(entry.sequence, shape);
            }
        } else {
            super::push_entity_finding(&mut losses, entry, format_args!("attribute-table definition header, value type, value, or display link is invalid"));
        }
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 422 && matches!(entry.form, 0..=1))
    {
        let Some(record) = super::require_entity_finding_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let definition = negated_sequence(entry.structure);
        let shape = definition.and_then(|sequence| attribute_shapes.get(&sequence));
        let states_rows = entry.form == 0 || record.integer(1).is_some_and(|count| count > 0);
        let values = definition
            .filter(|sequence| {
                entries
                    .get(*sequence)
                    .is_some_and(|entry| entry.entity_type == 322 && entry.form == 0)
            })
            .and_then(|sequence| records.get(&sequence))
            .map(|definition| {
                let width =
                    attribute_table::values_per_row(definition, definition.parameter_end())?;
                attribute_table::instance_values(record, entry.form, width, record.parameter_end())
            })
            .transpose();
        let values = match values {
            Ok(values) => values,
            Err(refusal) => {
                super::push_attributed_loss(
                    &mut losses,
                    entry,
                    crate::loss::IgesLossCode::AttributeTableCountUnstatable,
                    format_args!("{}", refusal.message(entry.sequence)),
                );
                continue;
            }
        };
        let values_valid =
            values
                .zip(shape)
                .filter(|_| states_rows)
                .is_some_and(|(values, shape)| {
                    let types = shape
                        .iter()
                        .flat_map(|(data_type, count)| (0..*count).map(|_| *data_type));
                    values.zip(types.cycle()).all(|(value, data_type)| {
                        attribute_value_valid(record, value, data_type, &entries)
                    })
                });
        if values_valid {
            decoded.insert(entry.sequence);
        } else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!(
                    "attribute-table instance definition, row count, or typed value is invalid"
                ),
            );
        }
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 316 && entry.form == 0)
    {
        let Some(record) = super::require_entity_finding_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let count = record.count(1).filter(|count| *count > 0);
        let mut types = BTreeSet::<&[u8]>::new();
        let mut units_valid = count
            .and_then(|count| count.checked_mul(3_usize))
            .and_then(|span| span.checked_add(2_usize))
            .is_some_and(|expected_end| record.parameter_end() == expected_end);
        if let Some(count) = count.filter(|_| units_valid) {
            for offset in 0..count {
                let Some(start) = offset
                    .checked_mul(3_usize)
                    .and_then(|span| span.checked_add(2_usize))
                else {
                    units_valid = false;
                    break;
                };
                let (Some(value_index), Some(scale_index)) =
                    (start.checked_add(1_usize), start.checked_add(2_usize))
                else {
                    units_valid = false;
                    break;
                };
                let valid = if let Some((unit_type, value)) =
                    record.string(start).zip(record.string(value_index))
                {
                    unit_value_valid(unit_type, value)
                        && types.insert(unit_type)
                        && record
                            .number(scale_index)
                            .is_some_and(|scale| scale.is_finite() && scale > 0.0)
                } else {
                    false
                };
                if !valid {
                    units_valid = false;
                    break;
                }
            }
        }
        let directory_valid = entry.status.subordinate() == Some(Subordinate::Independent)
            && entry.status.use_flag(global.global_table()) == Some(UseFlag::Definition);
        if units_valid && directory_valid {
            decoded.insert(entry.sequence);
        } else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!(
                    "units count, type/value pair, scale factor, uniqueness, or Directory \
                     fields are invalid"
                ),
            );
        }
    }

    for entry in directory.iter().filter(|entry| entry.entity_type == 302) {
        let Some(record) = super::require_entity_finding_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let class_count = record.count(1).filter(|count| *count > 0);
        let mut cursor: usize = 2;
        let mut classes_valid = class_count.is_some();
        for _ in 0..class_count.unwrap_or_default() {
            let (Some(i1), Some(i2), Some(next_cursor)) = (
                cursor.checked_add(1_usize),
                cursor.checked_add(2_usize),
                cursor.checked_add(3_usize),
            ) else {
                classes_valid = false;
                break;
            };
            classes_valid &= record
                .integer(cursor)
                .is_some_and(|value| matches!(value, 1..=2));
            classes_valid &= record
                .integer(i1)
                .is_some_and(|value| matches!(value, 1..=2));
            let item_count = record.count(i2).filter(|count| *count > 0);
            cursor = next_cursor;
            for _ in 0..item_count.unwrap_or_default() {
                classes_valid &= record
                    .integer(cursor)
                    .is_some_and(|value| matches!(value, 1..=3));
                let Some(next) = cursor.checked_add(1_usize) else {
                    classes_valid = false;
                    break;
                };
                cursor = next;
            }
            classes_valid &= item_count.is_some();
        }
        let directory_valid = matches!(entry.form, 5001..=9999)
            && entry.status.subordinate() == Some(Subordinate::Independent)
            && entry.status.use_flag(global.global_table()) == Some(UseFlag::Definition);
        if directory_valid && classes_valid && cursor == record.parameter_end() {
            decoded.insert(entry.sequence);
        } else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!(
                    "associativity form, class count, class flags, item layout, or Directory \
                     fields are invalid"
                ),
            );
        }
    }

    for entry in directory
        .iter()
        .filter(|entry| group_type(entry.entity_type, entry.form))
    {
        let Some(record) = super::require_entity_finding_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let count = record.count(1).filter(|count| *count > 0);
        let member_sequences = count
            .and_then(|count| count.checked_add(2_usize))
            .and_then(|end| {
                (2..end)
                    .map(|index| existing_pointer(record, index, &entries))
                    .collect::<Option<Vec<_>>>()
            });
        let Some(member_sequences) = member_sequences else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("group member list or required association back pointer is invalid"),
            );
            continue;
        };
        if !matches!(entry.form, 1 | 14) {
            decoded.insert(entry.sequence);
            continue;
        }
        let all_have_back_pointer = member_sequences.iter().all(|sequence| {
            records.get(sequence).is_some_and(|member_record| {
                has_association_back_pointer(
                    member_record,
                    entry.sequence,
                    trailing_pointer_analysis,
                )
            })
        });
        if all_have_back_pointer {
            decoded.insert(entry.sequence);
            continue;
        }
        let missing_back_pointer_only = member_sequences.iter().all(|sequence| {
            records.contains_key(sequence)
                && matches!(
                    trailing_pointer_analysis.get(sequence),
                    None | Some(
                        TrailingPointerAnalysis::Unambiguous(_)
                            | TrailingPointerAnalysis::Ambiguous { candidates: 0, .. }
                    )
                )
        });
        if missing_back_pointer_only {
            super::push_attributed_loss(
                &mut losses,
                entry,
                crate::loss::IgesLossCode::DirectoryMetadataNoncanonical,
                format_args!(
                    "Directory D{} Type 402 Form {} group omits required member association back \
                     pointer; group retained",
                    entry.sequence, entry.form
                ),
            );
            decoded.insert(entry.sequence);
        } else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("group member list or required association back pointer is invalid"),
            );
        }
    }

    for entry in directory.iter().filter(|entry| {
        entry.entity_type == 402
            && matches!(entry.form, 2 | 5 | 6 | 8 | 9 | 10 | 11 | 12 | 13 | 16 | 21)
    }) {
        let Some(record) = super::require_entity_finding_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let valid = type402_structure_valid(entry, global.global_table())
            && if matches!(entry.form, 8 | 10 | 11) {
                legacy_associativity_valid(
                    entry,
                    record,
                    &entries,
                    &records,
                    trailing_pointer_analysis,
                    global.global_table(),
                )
            } else {
                predefined_associativity_valid(
                    entry,
                    record,
                    &entries,
                    &records,
                    trailing_pointer_analysis,
                    &association_owners,
                )
            };
        let recoverable_plane_relation = entry.form == 9
            && type402_structure_valid(entry, global.global_table())
            && record.integer(1) == Some(1)
            && record
                .count(2)
                .filter(|count| *count > 0)
                .and_then(|count| count.checked_add(4_usize))
                .is_some_and(|expected_end| record.parameter_end() == expected_end)
            && existing_pointer(record, 3, &entries).is_some_and(|parent| {
                entries
                    .get(parent)
                    .is_some_and(|parent| parent.entity_type == 108 && parent.form == 1)
                    && records.get(&parent).is_some_and(|parent| {
                        has_association_back_pointer(
                            parent,
                            entry.sequence,
                            trailing_pointer_analysis,
                        )
                    })
            });
        if valid || recoverable_plane_relation {
            if valid {
                decoded.insert(entry.sequence);
            }
            let parent = existing_pointer(record, 3, &entries).filter(|parent| {
                entries
                    .get(*parent)
                    .is_some_and(|parent| parent.entity_type == 108 && parent.form == 1)
            });
            if let (9, Some(parent)) = (entry.form, parent) {
                if let Some(children_end) =
                    record.count(2).and_then(|count| count.checked_add(4_usize))
                {
                    hole_relations.extend(
                        (4..children_end)
                            .filter_map(|index| existing_pointer(record, index, &entries))
                            .map(|child| (child, entry.sequence)),
                    );
                }
                match legacy_single_parent_face(
                    &index,
                    LegacyPlaneSource {
                        entry,
                        records: &records,
                        record,
                        parent,
                        trailing_pointer_analysis,
                    },
                    &entries,
                    boundary_rules,
                    ctx,
                    sequences,
                    &mut losses,
                ) {
                    Ok(Some(LegacyFace {
                        draft,
                        planes,
                        lost,
                    })) => {
                        legacy_plane_sequences.extend(planes);
                        let face = crate::ids::face(&crate::ids::Stem::word_directory(
                            crate::ids::Word::LegacySingleParent,
                            entry.sequence,
                        ));
                        lost_holes.extend(lost.into_iter().map(|hole| (entry, face.clone(), hole)));
                        legacy_face_candidates.push((entry, parent, face, draft));
                    }
                    Ok(None) => {}
                    Err(reason) => failed_holes.push((
                        entry,
                        parent,
                        super::entity_note(entry, format_args!("{}", reason.non_resource()?)),
                    )),
                }
            }
        }
        if !valid {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!(
                    "predefined associativity counts, class layout, links, back pointers, or \
                     structure are invalid"
                ),
            );
        }
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 108 && matches!(entry.form, -1 | 1))
    {
        if legacy_plane_sequences.contains(&entry.sequence) {
            continue;
        }
        let stem = crate::ids::Stem::word_directory(crate::ids::Word::BoundedPlane, entry.sequence);
        let face = crate::ids::face(&stem);
        let (Some(record), Some(plane)) = (
            records.get(&entry.sequence).copied(),
            plane_carrier(&index, entry.sequence),
        ) else {
            if entry.form == 1 {
                super::give_up_record(
                    &mut losses,
                    entry,
                    face,
                    Some(entry.sequence),
                    Cause::Undecoded,
                    super::entity_note(
                        entry,
                        format_args!("bounded plane face has no projected plane"),
                    ),
                );
            }
            continue;
        };
        let Some(boundary_sequence) = existing_pointer(record, 5, &entries) else {
            if entry.form == 1 {
                super::give_up_record(
                    &mut losses,
                    entry,
                    face,
                    None,
                    Cause::Unreadable,
                    super::entity_note(entry, format_args!("plane boundary pointer is invalid")),
                );
            }
            continue;
        };
        match entry.form {
            1 => match plane_boundary(
                &index,
                plane,
                plane.1,
                (0, boundary_sequence),
                &entries,
                boundary_rules,
                ctx,
            ) {
                Ok(mut boundary) => {
                    boundary.edge.id = crate::ids::edge(&stem);
                    if let Some(ends) = &mut boundary.edge.ends {
                        ends.end = ends.start.clone();
                    }
                    let boundaries = vec![boundary];
                    push_unresolved_plane_windings(&mut losses, entry, &boundaries);
                    let candidate = plane_face_draft(
                        entry.sequence,
                        entry.sequence,
                        &stem,
                        boundaries,
                        global.minimum_resolution_mm(),
                        sequences,
                        ctx,
                    );
                    match candidate {
                        Ok(candidate) => {
                            legacy_face_candidates.push((entry, entry.sequence, face, candidate));
                        }
                        Err(reason) => super::give_up_record(
                            &mut losses,
                            entry,
                            face,
                            None,
                            Cause::Undecoded,
                            super::entity_note(entry, format_args!("{}", reason.non_resource()?)),
                        ),
                    }
                }
                Err(reason) => {
                    let needs = matches!(reason, PlaneBoundaryError::MissingEdge)
                        .then_some(boundary_sequence);
                    super::give_up_record(
                        &mut losses,
                        entry,
                        face,
                        needs,
                        Cause::Undecoded,
                        super::entity_note(entry, format_args!("{}", reason.message()?)),
                    );
                }
            },
            -1 => match plane_boundary(
                &index,
                plane,
                plane.1,
                (0, boundary_sequence),
                &entries,
                boundary_rules,
                ctx,
            ) {
                Ok(_) => match hole_relations.get(&entry.sequence) {
                    Some(relation) => super::push_entity_finding(
                        &mut losses,
                        entry,
                        format_args!(
                            "negative bounded plane is a child of the Type 402 Form 9 \
                             relation at Directory sequence {relation}, whose face does not \
                             state its hole"
                        ),
                    ),
                    None => super::push_entity_finding(
                        &mut losses,
                        entry,
                        format_args!(
                            "negative bounded plane requires an enclosing positive plane face"
                        ),
                    ),
                },
                Err(reason) => super::push_entity_finding(
                    &mut losses,
                    entry,
                    format_args!("{}", reason.message()?),
                ),
            },
            _ => {}
        }
    }

    drop(index);
    let mut commit_session = CommitSession::new(&mut *ir, ctx, None)?;
    let mut partial_faces = BTreeMap::new();
    let mut committed_faces = BTreeSet::new();
    for (entry, parent, face, mut candidate) in legacy_face_candidates {
        let partial = failed_holes
            .iter()
            .any(|(_, hole_parent, _)| *hole_parent == parent);
        if partial {
            state_holes_unstated(&mut candidate);
        }
        let committed = commit_session.commit_model(candidate)?.is_ok();
        if committed && partial {
            partial_faces.insert(parent, face.clone());
        }
        if committed {
            committed_faces.insert(face.clone());
        }
        if !committed {
            super::give_up_record(
                &mut losses,
                entry,
                face,
                None,
                Cause::Undecoded,
                super::entity_note(
                    entry,
                    format_args!("plane face failed neutral topology validation"),
                ),
            );
        }
    }
    for (entry, face, hole) in lost_holes {
        let (cause, why) = match hole.child {
            LostChild::Malformed => (
                Cause::Unreadable,
                super::attributed_note(
                    entry,
                    crate::loss::IgesLossCode::EntityNotProjected,
                    format_args!(
                        "IGES entity type {} form {} child pointer is unreadable",
                        entry.entity_type, entry.form
                    ),
                ),
            ),
            LostChild::Dangling(pointer) => (
                Cause::Unreadable,
                super::attributed_note(
                    entry,
                    crate::loss::IgesLossCode::EntityNotProjected,
                    format_args!(
                        "IGES entity type {} form {} child pointer {pointer} names no Directory \
                     entry, so its slot bounds no hole of the face",
                        entry.entity_type, entry.form
                    ),
                ),
            ),
            LostChild::Unbounded(child, why) => (
                Cause::Undecoded,
                super::attributed_note(
                    entry,
                    crate::loss::IgesLossCode::EntityNotProjected,
                    format_args!(
                    "IGES entity type {} form {} hole bounded by Directory sequence {child} was \
                     not projected: {why}",
                    entry.entity_type, entry.form
                ),
                ),
            ),
        };
        let marked = committed_faces.contains(&face).then_some(face);
        super::give_up_marking(&mut losses, entry, hole.loop_id, marked, cause, &why);
    }
    for (entry, parent, why) in failed_holes {
        super::give_up_marking(
            &mut losses,
            entry,
            crate::ids::face(&crate::ids::Stem::word_directory(
                crate::ids::Word::LegacySingleParent,
                entry.sequence,
            )),
            partial_faces.get(&parent).cloned(),
            Cause::Undecoded,
            &why,
        );
    }

    let continued = flows
        .iter()
        .map(|(&sequence, flow)| (sequence, flow.continuations.iter().flatten().copied()));
    let cyclic_flows: BTreeSet<u32> = keyed_cycles(continued).unordered().collect();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 402 && matches!(entry.form, 18 | 20))
    {
        let flow = flows.get(&entry.sequence);
        let flow_targets_valid = flow.is_some_and(|flow| {
            flow.form == entry.form
                && flow.associated.iter().all(|target| {
                    flows
                        .get(target)
                        .is_some_and(|target_flow| target_flow.form == flow.form)
                })
                && flow.continuations.iter().flatten().all(|target| {
                    entries.get(*target).is_some_and(|target_entry| {
                        (flow.form == 18 && target_entry.form == 11)
                            || flows
                                .get(target)
                                .is_some_and(|target_flow| target_flow.form == flow.form)
                    })
                })
        });
        if flow_targets_valid && !cyclic_flows.contains(&entry.sequence) {
            decoded.insert(entry.sequence);
        } else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!(
                    "flow class counts, flags, typed links, required back pointers, \
                     continuation tree, or directory status is invalid"
                ),
            );
        }
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 416 && matches!(entry.form, 0..=4))
    {
        let Some(record) = super::require_entity_finding_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let nonempty_string = |index| record.string(index).is_some_and(|value| !value.is_empty());
        let fields_valid = match entry.form {
            0 | 2 | 4 => nonempty_string(1) && nonempty_string(2),
            1 | 3 => nonempty_string(1),
            _ => false,
        };
        if fields_valid {
            decoded.insert(entry.sequence);
        } else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!(
                    "external-reference file, symbolic, or library identifier is empty or invalid"
                ),
            );
        }
    }

    let mut array_targets = BTreeMap::new();
    for entry in directory
        .iter()
        .filter(|entry| matches!(entry.entity_type, 412 | 414) && entry.form == 0)
    {
        if let Some(target) = records
            .get(&entry.sequence)
            .and_then(|record| record.integer(1))
            .and_then(stated_sequence)
        {
            array_targets.insert(entry.sequence, target);
        }
    }
    let bases = array_targets.iter().map(|(&array, &base)| (array, [base]));
    let cyclic_arrays: BTreeSet<u32> = keyed_cycles(bases).unordered().collect();
    for entry in directory
        .iter()
        .filter(|entry| matches!(entry.entity_type, 412 | 414) && entry.form == 0)
    {
        let Some(record) = super::require_entity_finding_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let target_valid = array_targets.get(&entry.sequence).is_some_and(|target| {
            entries
                .get(*target)
                .is_some_and(|base| array_base_type(base.entity_type, base.form))
        });
        let cyclic = cyclic_arrays.contains(&entry.sequence);
        let transform_valid =
            subfigure_definition_transform_valid(entry, &entries, &records, global, ctx)?;
        let fields_valid = if entry.entity_type == 412 {
            let scale_valid = record
                .number_or(2, 1.0)
                .is_some_and(|value| value.is_finite() && value > 0.0);
            let coordinates_valid = (3..=5).all(|index| record.number(index).is_some());
            let columns = record
                .integer(6)
                .and_then(|value| usize::try_from(value).ok());
            let rows = record
                .integer(7)
                .and_then(|value| usize::try_from(value).ok());
            let dimensions = columns.zip(rows).and_then(|(columns, rows)| {
                (columns > 0 && rows > 0)
                    .then(|| columns.checked_mul(rows))
                    .flatten()
            });
            scale_valid
                && coordinates_valid
                && (8..=10).all(|index| record.number(index).is_some())
                && match dimensions {
                    Some(total) => array_mask_valid(record, 11, 12, 13, total),
                    None => false,
                }
        } else {
            let locations = record
                .integer(2)
                .and_then(|value| usize::try_from(value).ok())
                .filter(|count| *count > 0);
            (3..=5).all(|index| record.number(index).is_some())
                && record
                    .number(6)
                    .is_some_and(|value| value.is_finite() && value > 0.0)
                && (7..=8).all(|index| record.number(index).is_some())
                && match locations {
                    Some(total) => array_mask_valid(record, 9, 10, 11, total),
                    None => false,
                }
        };
        if target_valid && !cyclic && transform_valid && fields_valid {
            // Leave valid Type 412/414 arrays out of `decoded` so the reader
            // reports EntityRetainedUnprojected until neutral copies are emitted.
        } else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!(
                    "array base, dimensions, selection mask, transform, or acyclicity is invalid"
                ),
            );
        }
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 132 && entry.form == 0)
    {
        let Some(record) = super::require_entity_finding_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let position_valid = (1..=3).all(|index| record.number(index).is_some());
        let optional_pointer_valid = |index: usize, entity_type: Option<i64>| {
            record.integer_or(index, 0).is_some_and(|value| {
                value == 0
                    || stated_target(value, &entries).is_some_and(|target| {
                        entity_type.is_none_or(|expected| target.entity_type == expected)
                    })
            })
        };
        let type_flag_valid =
            record
                .integer_or(5, 0)
                .is_some_and(|value| match global.global_table() {
                    GlobalTable::V4_0 => matches!(value, 0..=2),
                    _ => matches!(value, 0..=2 | 101..=104 | 201..=203 | 5001..=9999),
                });
        let function_flag_valid = record
            .integer_or(6, 0)
            .is_some_and(|value| matches!(value, 0..=2));
        let strings_valid = record.string(7).is_some() && record.string(9).is_some();
        let identifier_valid = record.integer(11).is_some();
        let function_code_valid = record
            .integer_or(12, 0)
            .is_some_and(|value| connect_point_function_code_valid(value, global.global_table()));
        let swap_valid = record
            .integer_or(13, 0)
            .is_some_and(|value| matches!(value, 0..=1));
        let owner_valid = record.integer_or(14, 0).is_some_and(|value| {
            value == 0
                || stated_target(value, &entries)
                    .is_some_and(|target| matches!(target.entity_type, 320 | 420))
        });
        let transform_valid =
            subfigure_definition_transform_valid(entry, &entries, &records, global, ctx)?;
        if position_valid
            && optional_pointer_valid(4, None)
            && type_flag_valid
            && function_flag_valid
            && strings_valid
            && optional_pointer_valid(8, Some(312))
            && optional_pointer_valid(10, Some(312))
            && identifier_valid
            && function_code_valid
            && swap_valid
            && owner_valid
            && transform_valid
            && entry.status.use_flag(global.global_table()) == Some(UseFlag::LogicalPositional)
        {
            decoded.insert(entry.sequence);
        } else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!(
                    "connect-point fields, references, placement, or use flag are invalid"
                ),
            );
        }
    }

    let mut solid_instances = BTreeMap::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 430 && matches!(entry.form, 0 | 1))
    {
        let Some(record) = super::require_entity_finding_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let target = super::pointer(record, 1);
        if let Some(target) = target {
            solid_instances.insert(entry.sequence, target);
        } else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("solid-instance target pointer is invalid"),
            );
        }
    }

    let instanced = solid_instances
        .iter()
        .map(|(&instance, &solid)| (instance, [solid]));
    let cyclic_instances: BTreeSet<u32> = keyed_cycles(instanced).unordered().collect();
    for (sequence, target) in &solid_instances {
        let Some(entry) = entries.get(*sequence).copied() else {
            continue;
        };
        let target_valid = entries.get(*target).is_some_and(|target_entry| {
            solid_instance_target_type(entry.form, target_entry.entity_type)
        });
        let transform_valid =
            subfigure_definition_transform_valid(entry, &entries, &records, global, ctx)?;
        if target_valid && transform_valid && !cyclic_instances.contains(sequence) {
            // Leave valid Type 430 instances out of `decoded` so the reader
            // reports EntityRetainedUnprojected until neutral copies are emitted.
        } else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("solid-instance form, target, transform, or acyclicity is invalid"),
            );
        }
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 184 && matches!(entry.form, 0 | 1))
    {
        let Some(record) = super::require_entity_finding_record(&records, entry, &mut losses)
        else {
            continue;
        };
        let Some(count) = record.count(1).filter(|count| *count > 0) else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("solid-assembly item count is not positive"),
            );
            continue;
        };
        let Some(transforms_start) = count.checked_add(2_usize) else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("solid-assembly item tuple is invalid"),
            );
            continue;
        };
        let mut items = Vec::new();
        let mut items_valid = true;
        for index in 0..count {
            let Some(item) = (|| {
                let item = super::pointer(record, index.checked_add(2_usize)?)?;
                let transformation = match record.integer(transforms_start.checked_add(index)?)? {
                    0 => 0,
                    value => stated_sequence(value)?,
                };
                Some((item, transformation))
            })() else {
                items_valid = false;
                break;
            };
            items.push(item);
        }
        if !items_valid {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("solid-assembly item tuple is invalid"),
            );
            continue;
        }
        assemblies.insert(
            entry.sequence,
            SolidAssembly {
                form: entry.form,
                items,
            },
        );
    }

    let assembled = assemblies.iter().map(|(&sequence, assembly)| {
        let items = assembly.items.iter();
        (sequence, items.map(|(item, _)| *item))
    });
    let cyclic_assemblies: BTreeSet<u32> = keyed_cycles(assembled).unordered().collect();
    for (sequence, assembly) in &assemblies {
        let Some(entry) = entries.get(*sequence).copied() else {
            continue;
        };
        let has_brep = assembly.items.iter().any(|(item, _)| {
            entries
                .get(*item)
                .is_some_and(|target| target.entity_type == 186)
        });
        let mut items_valid = true;
        for (item, transformation) in &assembly.items {
            let item_valid = entries
                .get(*item)
                .is_some_and(|target| assembly_item_type(assembly.form, target.entity_type));
            let transform_valid = if *transformation == 0 {
                true
            } else if entries
                .get(*transformation)
                .is_some_and(|target| target.entity_type == 124)
            {
                match resolve_transform(
                    i64::from(*transformation),
                    &entries,
                    &records,
                    global.matrix_context(),
                    &mut BTreeSet::new(),
                    ctx,
                ) {
                    Ok(_) => true,
                    Err(error) => {
                        error.non_resource()?;
                        false
                    }
                }
            } else {
                false
            };
            if !(item_valid && transform_valid) {
                items_valid = false;
                break;
            }
        }
        let own_transform_valid =
            subfigure_definition_transform_valid(entry, &entries, &records, global, ctx)?;
        if entry.status.use_flag(global.global_table()) != Some(UseFlag::Definition)
            || (assembly.form == 1) != has_brep
            || !items_valid
            || cyclic_assemblies.contains(sequence)
            || !own_transform_valid
        {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!(
                    "solid-assembly use flag, form, members, transforms, or acyclicity is invalid"
                ),
            );
        }
        // Leave valid Type 184 assemblies out of `decoded` so the reader
        // reports EntityRetainedUnprojected until neutral trees are emitted.
    }

    let (placement_rejections, root_occurrences) = subfigures::project(
        ir,
        &subfigures::Sources {
            directory,
            entries: &entries,
            records: &records,
            global,
            sequences,
            trailing_pointer_analysis,
        },
        &mut decoded,
        &mut losses,
        ctx,
    )?;

    Ok(StructureProjection {
        outcome: ProjectionOutcome { decoded, losses },
        placement_rejections,
        root_occurrences,
    })
}

mod subfigures;
pub(crate) use subfigures::definition_member_pointers;
#[cfg(test)]
mod tests;
