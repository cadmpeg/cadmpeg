// SPDX-License-Identifier: Apache-2.0
//! Product definitions, occurrences, and ordered assembly relationships.

use super::curve_conversion::angularly_equal;
use super::geometry::{
    curve_geometry_coplanar, linear_nurbs_parameters, planar_polyline_has_self_intersection,
    plane_coordinates, resolve_transform, PlanarPairBudget, ProjectionOutcome, TransformFailure,
    TransformResolutionError,
};
use crate::directory::{DirectoryEntry, Hierarchy, Subordinate, UseFlag};
use crate::global::{GlobalTable, ProjectedGlobal, RealPrecision};
use crate::parameter::{
    connect_node_layout, signal_string_layout, text_node_layout, ParameterRecord, TokenValue,
    TrailingPointerAnalysis,
};
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::draft::{CommitSession, ModelDraft};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::{nurbs::NurbsCurve, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{CurveId, FaceId, VertexId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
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

#[derive(Clone)]
struct SubfigureDefinition {
    depth: usize,
    members: Vec<u32>,
}

#[derive(Clone)]
struct NetworkDefinition {
    depth: usize,
    members: Vec<u32>,
    connect_points: Vec<Option<u32>>,
}

#[derive(Clone)]
struct NetworkInstance {
    definition: u32,
    connect_points: Vec<Option<u32>>,
}

fn network_connect_points(
    record: &ParameterRecord,
    count_index: usize,
    first_pointer_index: usize,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    global_table: GlobalTable,
) -> Option<Vec<Option<u32>>> {
    let count = record.count(count_index)?;
    let mut points = Vec::new();
    for index in 0..count {
        let value = if matches!(global_table, GlobalTable::V4_0) {
            record.integer(first_pointer_index + index)
        } else {
            record.integer_or(first_pointer_index + index, 0)
        };
        let value = value?;
        let point = if value == 0 {
            if matches!(global_table, GlobalTable::V4_0) {
                return None;
            }
            None
        } else {
            let sequence = u32::try_from(value).ok().filter(|sequence| {
                sequence % 2 == 1
                    && entries
                        .get(sequence)
                        .is_some_and(|entry| entry.entity_type == 132)
            })?;
            Some(sequence)
        };

        points.push(point);
    }
    Some(points)
}

fn network_connectivity_valid(
    definition: &[Option<u32>],
    instance: &[Option<u32>],
    global_table: GlobalTable,
) -> bool {
    let slots_match = definition
        .iter()
        .zip(instance)
        .all(|(definition, instance)| definition.is_some() || instance.is_none());
    definition.len() == instance.len()
        && slots_match
        && (!matches!(global_table, GlobalTable::V4_0)
            || (definition.iter().all(Option::is_some) && instance.iter().all(Option::is_some)))
}

/// How a Type 308 or Type 320 definition holds one member.
#[derive(Clone, Copy)]
enum Member {
    /// The member is not an instance, or it is a decodable instance of a
    /// shallower definition.
    Held,
    /// The member instance places a definition whose depth is not below the
    /// containing definition's depth.
    TooDeep(u32),
    /// The member has no decodable instance in the projection.
    Needed(u32),
}

/// Decodes the Type 308 or Type 320 definition `entry` whose members are
/// held as `members`, or charges its loss. Invalid own fields and a member
/// of a definition that is not shallower break the definition's rules. A
/// member that the projection does not hold makes the definition a
/// dependent of that member.
fn settle_definition(
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    decoded: &mut BTreeSet<u32>,
    entry: &DirectoryEntry,
    fields_valid: bool,
    members: &[Member],
    kind: &str,
) {
    let too_deep = members.iter().find_map(|member| match member {
        Member::TooDeep(sequence) => Some(*sequence),
        Member::Held | Member::Needed(_) => None,
    });
    if !fields_valid {
        super::push_entity_loss(
            losses,
            entry,
            Cause::Unreadable,
            format_args!("{kind} definition fields or nesting depth is invalid"),
        );
        return;
    }
    if let Some(sequence) = too_deep {
        super::push_entity_loss(
            losses,
            entry,
            Cause::Unreadable,
            format_args!(
                "{kind} definition member D{sequence} places a definition whose depth is not \
                 below this definition's depth"
            ),
        );
        return;
    }
    let needed = members
        .iter()
        .filter_map(|member| match member {
            Member::Needed(sequence) => Some(*sequence),
            Member::Held | Member::TooDeep(_) => None,
        })
        .collect::<Vec<_>>();
    if needed.is_empty() {
        decoded.insert(entry.sequence);
        return;
    }
    for sequence in needed {
        super::push_entity_loss_needing(
            losses,
            entry,
            Some(sequence),
            Cause::Undecoded,
            format_args!("{kind} definition member D{sequence} is not decoded"),
        );
    }
}

fn subfigure_definition_directory_fields_valid(
    entry: &DirectoryEntry,
    global_table: GlobalTable,
) -> bool {
    entry.status.use_flag(global_table) == Some(UseFlag::Definition)
        && (!matches!(global_table, GlobalTable::V4_0)
            || (entry.status.subordinate() == Some(Subordinate::Independent)
                && (entry.status.hierarchy() == Some(Hierarchy::GlobalDefer)
                    || entry.line_font.is_none_or(|value| value != 0))))
}

fn subfigure_definition_label_display_valid(
    entry: &DirectoryEntry,
    entries: &BTreeMap<u32, &DirectoryEntry>,
) -> bool {
    entry.label_display.is_none_or(|pointer| {
        pointer == 0
            || u32::try_from(pointer)
                .ok()
                .filter(|sequence| sequence % 2 == 1)
                .is_some_and(|sequence| {
                    entries
                        .get(&sequence)
                        .is_some_and(|target| target.entity_type == 402 && target.form == 5)
                })
    })
}

fn subfigure_definition_transform_valid(
    entry: &DirectoryEntry,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    global: &ProjectedGlobal,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    match resolve_transform(
        entry.transform,
        entries,
        records,
        global.length_factor_mm(),
        global.real_precision(),
        &mut BTreeSet::new(),
        ctx,
    ) {
        Ok(_) => Ok(true),
        Err(error) => {
            error.non_resource()?;
            Ok(false)
        }
    }
}

#[derive(Clone)]
struct FlowAssociativity {
    form: i64,
    associated: Vec<u32>,
    continuations: Vec<Option<u32>>,
}

fn single_target_cycle(
    sequence: u32,
    targets: &BTreeMap<u32, u32>,
    visited: &mut BTreeSet<u32>,
) -> bool {
    if visited.contains(&sequence) {
        return false;
    }

    let mut path = Vec::new();
    let mut visiting = BTreeSet::new();
    let mut current = sequence;
    loop {
        if visited.contains(&current) {
            for node in path {
                visited.insert(node);
            }
            return false;
        }
        if !visiting.insert(current) {
            return true;
        }

        path.push(current);
        let Some(target) = targets
            .get(&current)
            .copied()
            .filter(|target| targets.contains_key(target))
        else {
            for node in path {
                visited.insert(node);
            }
            return false;
        };
        current = target;
    }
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
    ) || (entity_type == 402 && matches!(form, 1 | 7 | 14 | 15))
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
    if entry.entity_type != 402 {
        return false;
    }
    match global_table {
        GlobalTable::V4_0 => {
            entry.form == 18 && entry.status.use_flag(global_table) == Some(UseFlag::Other)
        }
        _ => matches!(entry.form, 18 | 20),
    }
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
            && target.entity_type == 402
            && matches!(target.form, 1 | 7 | 14 | 15))
}

fn flow_display_target_valid(
    target: &DirectoryEntry,
    form: i64,
    global_table: GlobalTable,
) -> bool {
    target.entity_type == 312
        || (form == 18 && !matches!(global_table, GlobalTable::V4_0) && target.entity_type == 212)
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
        let Some(position) = record
            .integer(first_position_index + index)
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

fn has_association_back_pointer(
    record: &ParameterRecord,
    group_sequence: u32,
    trailing_pointer_analysis: &BTreeMap<u32, TrailingPointerAnalysis>,
) -> bool {
    trailing_pointer_analysis
        .get(&record.directory_sequence)
        .and_then(|analysis| match analysis {
            TrailingPointerAnalysis::Unambiguous(groups) => Some(groups),
            _ => None,
        })
        .is_some_and(|groups| groups.associations().contains(&group_sequence))
}

/// The records whose unambiguous trailing property group names each
/// property, in ascending record sequence.
fn property_owners(
    records: &BTreeMap<u32, &ParameterRecord>,
    trailing_pointer_analysis: &BTreeMap<u32, TrailingPointerAnalysis>,
) -> BTreeMap<u32, Vec<u32>> {
    let mut owners_by_property = BTreeMap::<u32, Vec<u32>>::new();
    for (sequence, record) in records {
        let Some(TrailingPointerAnalysis::Unambiguous(groups)) =
            trailing_pointer_analysis.get(&record.directory_sequence)
        else {
            continue;
        };
        for property in groups.properties() {
            let owners = owners_by_property.entry(*property).or_default();
            if owners.last() != Some(sequence) {
                owners.push(*sequence);
            }
        }
    }
    owners_by_property
}

fn legacy_primary_end_valid(
    record: &ParameterRecord,
    primary_end: usize,
    trailing_pointer_analysis: &BTreeMap<u32, TrailingPointerAnalysis>,
) -> bool {
    record.parameter_end() == primary_end
        || trailing_pointer_analysis
            .get(&record.directory_sequence)
            .and_then(|analysis| match analysis {
                TrailingPointerAnalysis::Unambiguous(groups) => Some(groups),
                _ => None,
            })
            .is_some_and(|groups| groups.token_start == primary_end)
}

struct LegacyAssociativityContext<'map, 'data> {
    entry: &'map DirectoryEntry,
    entries: &'map BTreeMap<u32, &'data DirectoryEntry>,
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
            let Some(target) = self.entries.get(&sequence) else {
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
    entries: &BTreeMap<u32, &DirectoryEntry>,
) -> bool {
    match record.integer_or(index, 1) {
        Some(value) if value > 0 => true,
        Some(value) if value < 0 => value
            .checked_neg()
            .and_then(|value| u32::try_from(value).ok())
            .is_some_and(|sequence| {
                sequence % 2 == 1
                    && entries
                        .get(&sequence)
                        .is_some_and(|target| target.entity_type == 310 && target.form == 0)
            }),
        _ => false,
    }
}

fn legacy_associativity_valid(
    entry: &DirectoryEntry,
    record: &ParameterRecord,
    entries: &BTreeMap<u32, &DirectoryEntry>,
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
            let Some(layout) = signal_string_layout(record) else {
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
            let Some(layout) = text_node_layout(record) else {
                return false;
            };
            let description = layout.description_start();
            let numeric_fields_valid = record.number_or(description, 0.0).is_some()
                && record.number_or(description + 1, 0.0).is_some()
                && record
                    .number_or(description + 3, std::f64::consts::FRAC_PI_2)
                    .is_some()
                && record.number_or(description + 4, 0.0).is_some();
            let mirror_valid = record
                .integer_or(description + 5, 0)
                .is_some_and(|value| matches!(value, 0..=2));
            let rotate_internal_valid = record
                .integer_or(description + 6, 0)
                .is_some_and(|value| matches!(value, 0..=1));
            let points_valid =
                context.pointer_list_valid(record, layout.geometry(), point_target, true);
            entry.status.use_flag(global_table) == Some(UseFlag::LogicalPositional)
                && !layout.geometry().is_empty()
                && points_valid
                && numeric_fields_valid
                && negative_font_pointer_valid(record, description + 2, entries)
                && mirror_valid
                && rotate_internal_valid
                && legacy_primary_end_valid(record, layout.primary_end(), trailing_pointer_analysis)
        }
        11 => {
            let Some(layout) = connect_node_layout(record) else {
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
    entries: &BTreeMap<u32, &DirectoryEntry>,
) -> bool {
    match (data_type, record.value(index)) {
        (0 | 5, Some(TokenValue::Omitted))
        | (1, Some(TokenValue::Integer(_)))
        | (3, Some(TokenValue::String(_))) => true,
        (2, Some(TokenValue::Integer(_) | TokenValue::Real(_))) => record.number(index).is_some(),
        (4, Some(TokenValue::Integer(value))) => u32::try_from(*value)
            .ok()
            .filter(|sequence| sequence % 2 == 1)
            .is_some_and(|sequence| entries.contains_key(&sequence)),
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
            let identifier_length = identifier.len();
            value.len() > identifier_length + 1
                && value[..identifier_length].eq_ignore_ascii_case(identifier)
                && value[identifier_length] == b'_'
                && functional_level_suffix_valid(&value[identifier_length + 1..])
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
        let Some(next) = number
            .checked_mul(10)
            .and_then(|value| value.checked_add(u64::from(*byte - b'0')))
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
    entries: &BTreeMap<u32, &DirectoryEntry>,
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

fn dimension_entity_type(entity_type: i64) -> bool {
    matches!(entity_type, 202 | 206 | 216 | 218 | 220 | 222)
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
    entries: &BTreeMap<u32, &DirectoryEntry>,
) -> bool {
    // The property count is stated in `u64`: every caller derives it from an
    // in-memory token count, and the record's own declaration is compared in
    // that width. A declaration a `u64` cannot state — a negative one — equals
    // no count, so it is refused by the comparison rather than folded.
    let exact = |count: u64| {
        record
            .integer(1)
            .and_then(|declared| u64::try_from(declared).ok())
            == Some(count)
            && u64_from_index(end) == count + 2
    };
    let integer_range = |index, range: std::ops::RangeInclusive<i64>| {
        record
            .integer(index)
            .is_some_and(|value| range.contains(&value))
    };
    match entry.form {
        2 => exact(3) && (2..=4).all(|index| integer_range(index, 0..=2)),
        3 => exact(2) && record.integer(2).is_some() && record.string(3).is_some(),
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
            let types_valid = (0..independent_count).all(|offset| integer_range(5 + offset, 1..=8));
            let counts = (0..independent_count)
                .map(|offset| {
                    record
                        .integer(5 + independent_count + offset)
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
                        5_usize
                            .checked_add(2 * independent_count)?
                            .checked_add(independent_values)?
                            .checked_add(dependent_values)
                    });
            record
                .integer(2)
                .is_some_and(|value| matches!(value, 1..=9999))
                && types_valid
                && expected_end == Some(end)
                && record.integer(1) == i64::try_from(end - 2).ok()
                && (5 + 2 * independent_count..end).all(|index| record.number(index).is_some())
        }
        12 | 14 => record.count(1).is_some_and(|count| {
            count > 0
                && end == count + 2
                && (0..count).all(|offset| record.string(2 + offset).is_some())
        }),
        13 => {
            matches!(record.integer(1), Some(2 | 3))
                && record
                    .integer(1)
                    .and_then(|value| usize::try_from(value).ok())
                    .is_some_and(|value| end == value + 2)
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
                exact(1 + 4 * u64_from_index(count))
                    && (0..count).all(|offset| {
                        let start = 3 + offset * 4;
                        record.integer(start).is_some_and(|value| value >= 0)
                            && record.string(start + 1).is_some()
                            && record.integer(start + 2).is_some_and(|value| value >= 0)
                            && record
                                .string(start + 3)
                                .is_some_and(functional_level_identifier_valid)
                    })
            }),
        25 => record
            .count(3)
            .filter(|count| *count > 0 && *count <= end)
            .is_some_and(|count| {
                exact(2 + u64_from_index(count))
                    && record.string(2).is_some_and(|value| !value.is_empty())
                    && (0..count)
                        .all(|offset| record.integer(4 + offset).is_some_and(|value| value >= 0))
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
                exact(2 + 2 * u64_from_index(count))
                    && record.string(2).is_some_and(|value| !value.is_empty())
                    && (0..count).all(|offset| {
                        let index = 4 + offset * 2;
                        record.integer(index).is_some_and(|data_type| {
                            generic_property_value_valid(record, index + 1, data_type, entries)
                        })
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
                        let start = 14 + offset * 3;
                        integer_range(start, 1..=4)
                            && record
                                .integer(start + 1)
                                .zip(record.integer(start + 2))
                                .is_some_and(|(first, last)| first > 0 && last >= first)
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
                exact(1 + u64_from_index(count) * 3)
                    && (0..count).all(|offset| {
                        let start = 3 + offset * 3;
                        record.integer(start).is_some_and(|value| value > 0)
                            && record
                                .integer(start + 1)
                                .zip(record.integer(start + 2))
                                .is_some_and(|(first, last)| first > 0 && last >= first)
                    })
            }),
        36 => {
            matches!(record.integer(1), Some(1 | 2))
                && record
                    .integer(1)
                    .and_then(|value| usize::try_from(value).ok())
                    .is_some_and(|value| end == value + 2)
                && integer_range(2, 0..=2)
                && (record.integer(1) == Some(1) || integer_range(3, 0..=2))
        }
        _ => false,
    }
}

fn existing_pointer(
    record: &ParameterRecord,
    index: usize,
    entries: &BTreeMap<u32, &DirectoryEntry>,
) -> Option<u32> {
    record
        .integer(index)
        .and_then(|value| u32::try_from(value).ok())
        .filter(|sequence| sequence % 2 == 1 && entries.contains_key(sequence))
}

fn type402_structure_valid(entry: &DirectoryEntry, global_table: GlobalTable) -> bool {
    matches!(global_table, GlobalTable::V4_0) || entry.structure == 0
}

fn predefined_associativity_valid(
    entry: &DirectoryEntry,
    record: &ParameterRecord,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    trailing_pointer_analysis: &BTreeMap<u32, TrailingPointerAnalysis>,
) -> bool {
    let end = record.parameter_end();
    match entry.form {
        5 => {
            let Some(count) = record.count(1).filter(|count| *count > 0) else {
                return false;
            };
            end == 2 + count * 7
                && (0..count).all(|offset| {
                    let start = 2 + offset * 7;
                    existing_pointer(record, start, entries).is_some_and(|sequence| {
                        entries
                            .get(&sequence)
                            .is_some_and(|target| target.entity_type == 410)
                    }) && (start + 1..=start + 3).all(|index| record.number(index).is_some())
                        && existing_pointer(record, start + 4, entries).is_some_and(|sequence| {
                            entries
                                .get(&sequence)
                                .is_some_and(|target| target.entity_type == 214)
                        })
                        && record.integer(start + 5).is_some_and(|level| level >= 0)
                        && existing_pointer(record, start + 6, entries).is_some()
                })
        }
        6 => {
            let visible_count = (record.integer(1) == Some(1))
                .then(|| record.count(2))
                .flatten();
            let view = existing_pointer(record, 3, entries);
            let visible_valid = visible_count.is_some_and(|count| {
                (0..count).all(|offset| {
                    existing_pointer(record, 4 + offset, entries)
                        .and_then(|sequence| records.get(&sequence))
                        .is_some_and(|owner| {
                            has_association_back_pointer(
                                owner,
                                entry.sequence,
                                trailing_pointer_analysis,
                            )
                        })
                })
            });
            visible_count.is_some_and(|count| end == 4 + count)
                && view.is_some_and(|sequence| {
                    entries
                        .get(&sequence)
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
            // The legacy bounded-plane face gives up the slot of a child
            // pointer that names no entry, and of a Type 108 child without
            // its back pointer, and keeps its other holes.
            let plane_parent = existing_pointer(record, 3, entries)
                .and_then(|parent| entries.get(&parent))
                .is_some_and(|parent| parent.entity_type == 108 && parent.form == 1);
            let plane_slot = |index: usize| {
                plane_parent
                    && match existing_pointer(record, index, entries) {
                        Some(child) => entries
                            .get(&child)
                            .is_some_and(|child| child.entity_type == 108),
                        None => record.integer(index).is_some(),
                    }
            };
            let members_valid = child_count.is_some_and(|count| {
                linked(3) && (4..4 + count).all(|index| linked(index) || plane_slot(index))
            });
            record.integer(1) == Some(1)
                && child_count.is_some_and(|count| end == 4 + count)
                && members_valid
        }
        2 | 12 => {
            let count = record.count(1).filter(|count| *count > 0);
            count.is_some_and(|count| {
                end == 2 + count * 2
                    && (0..count).all(|offset| {
                        let start = 2 + offset * 2;
                        record.string(start).is_some_and(|name| !name.is_empty())
                            && existing_pointer(record, start + 1, entries).is_some()
                    })
            })
        }
        13 => {
            let geometry_count = record.count(2).filter(|count| *count > 0);
            let dimension = existing_pointer(record, 3, entries);
            record.integer(1) == Some(1)
                && geometry_count.is_some_and(|count| {
                    end == 4 + count
                        && (0..count)
                            .all(|offset| existing_pointer(record, 4 + offset, entries).is_some())
                })
                && dimension.is_some_and(|sequence| {
                    entries.get(&sequence).is_some_and(|target| {
                        matches!(target.entity_type, 202 | 206 | 216 | 218 | 220 | 222)
                    }) && records.get(&sequence).is_some_and(|member| {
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
                        .get(&sequence)
                        .is_some_and(|target| target.entity_type == 124 && target.form == 0)
                }),
                None => false,
            };
            record.integer(1) == Some(1)
                && transform_valid
                && count.is_some_and(|count| {
                    end == 4 + count
                        && (0..count)
                            .all(|offset| existing_pointer(record, 4 + offset, entries).is_some())
                })
        }
        21 => {
            let geometry_count = record.count(2).filter(|count| *count > 0);
            let dimension = existing_pointer(record, 3, entries);
            let dimension_entry = dimension.and_then(|sequence| entries.get(&sequence).copied());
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
            let geometry_valid = geometry_count.is_some_and(|count| {
                end == 6 + count * 5
                    && (0..count).all(|offset| {
                        let start = 6 + offset * 5;
                        let pointer_valid = match record.integer(start) {
                            Some(0) => offset + 1 == count,
                            Some(_) => existing_pointer(record, start, entries).is_some(),
                            None => false,
                        };
                        pointer_valid
                            && record
                                .integer(start + 1)
                                .is_some_and(|location| matches!(location, 0..=5))
                            && (start + 2..=start + 4).all(|index| record.number(index).is_some())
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
                                entries.get(sequence).is_some_and(|leader| leader.form != 4)
                            })
                            .count()
                    })
                    .unwrap_or_default();
                arrow_count != 2 || geometry_count == Some(2)
            });
            let mut back_pointer_owners = records.iter().filter_map(|(sequence, owner)| {
                has_association_back_pointer(owner, entry.sequence, trailing_pointer_analysis)
                    .then_some(*sequence)
            });
            record.integer(1) == Some(1)
                && orientation_valid
                && angle_valid
                && geometry_valid
                && arrow_cardinality_valid
                && dimension.is_some_and(|dimension| {
                    back_pointer_owners.next() == Some(dimension)
                        && back_pointer_owners.next().is_none()
                })
                && entry.status.is_physically_dependent()
        }
        _ => false,
    }
}

fn vertex_position(index: &ModelIndex<'_>, vertex: &VertexId) -> Option<Point3> {
    let vertex = index.vertices(vertex.as_str(), cadmpeg_ir::index::StandardIndex)?;
    index
        .points(vertex.point.as_str(), cadmpeg_ir::index::StandardIndex)
        .map(|point| point.position().get())
}

fn plane_carrier(index: &ModelIndex<'_>, sequence: u32) -> Option<(Point3, Vector3)> {
    let mut key_storage = [0_u8; 64];
    let key = crate::ids::directory_lookup_key("iges:model:surface#D", sequence, &mut key_storage)?;
    let surface = index.surfaces(key, cadmpeg_ir::index::StandardIndex)?;
    match surface.geometry.solved() {
        Some(SolvedSurfaceGeometry::Plane(plane_surface)) => {
            let origin = plane_surface.origin().get();
            let normal = plane_surface.frame().axis().as_raw();
            Some((origin, *normal))
        }
        _ => None,
    }
}

fn planes_are_coplanar(
    parent: (Point3, Vector3),
    child: (Point3, Vector3),
    resolution: f64,
) -> bool {
    let (parent_origin, parent_normal) = parent;
    let (child_origin, child_normal) = child;
    parent_normal.cross(child_normal).norm() <= LEGACY_PLANE_NORMAL_EPSILON
        && child_origin
            .vector_from(parent_origin)
            .dot(parent_normal)
            .abs()
            <= resolution
}

fn points_coincident(left: Point3, right: Point3, resolution: f64) -> bool {
    let distance = left.distance(right);
    distance == 0.0 || (resolution > 0.0 && distance < resolution)
}

fn linear_nurbs_boundary_points(
    nurbs: &NurbsCurve,
    parameter_range: [f64; 2],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<Point3>>, CodecError> {
    if (0..nurbs.pole_count()).any(|index| {
        nurbs
            .pole_rows()
            .weight_at(index)
            .is_some_and(|weight| weight <= 0.0)
    }) {
        return Ok(None);
    }
    let Some(parameters) = linear_nurbs_parameters(
        nurbs.degree(),
        nurbs.knots(),
        nurbs.pole_count(),
        nurbs.periodic(),
        parameter_range,
    ) else {
        return Ok(None);
    };
    let mut points = Vec::new();
    for parameter in parameters {
        let Some(point) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, nurbs, parameter),
        )?)?
        else {
            return Ok(None);
        };
        points.push(point.get());
    }
    Ok(Some(points))
}

fn linear_nurbs_is_simple_closed(
    nurbs: &NurbsCurve,
    parameter_range: [f64; 2],
    context: PlaneBoundarySimplicity<'_, '_, '_>,
) -> Result<bool, PlaneBoundaryError> {
    let Some(points) = linear_nurbs_boundary_points(nurbs, parameter_range, context.ctx)? else {
        return Ok(false);
    };
    let Some(points) = points
        .into_iter()
        .map(|point| {
            context
                .transform
                .apply_point(point)
                .map(cadmpeg_ir::units::FinitePoint3::get)
        })
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(false);
    };
    closed_points_are_simple(&points, context)
}

/// Whether a closed point sequence has no coincident points and, projected
/// into the plane, no self-intersection.
fn closed_points_are_simple(
    points: &[Point3],
    context: PlaneBoundarySimplicity<'_, '_, '_>,
) -> Result<bool, PlaneBoundaryError> {
    let resolution = context.resolution;
    if points.len() < 3
        || !points_coincident(points[0], *points.last().unwrap_or(&points[0]), resolution)
    {
        return Ok(false);
    }
    if !context.pairs.admit(points.len()) {
        return Err(PlaneBoundaryError::PairLimit);
    }
    if super::geometry::closed_polyline_has_duplicate(points, |left, right| {
        points_coincident(*left, *right, resolution)
    }) {
        return Ok(false);
    }
    let Some(projected) = plane_coordinates(points, context.plane) else {
        return Ok(false);
    };
    Ok(!planar_polyline_has_self_intersection(&projected))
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
struct PlaneBoundarySimplicity<'index, 'ir, 'ctx> {
    index: &'index ModelIndex<'ir>,
    plane: (Point3, Vector3),
    resolution: f64,
    pairs: &'index PlanarPairBudget,
    transform: Transform,
    ctx: &'ctx DecodeContext<'ctx>,
}

/// The tolerance and point-pair allowance that one structure pass's plane
/// boundary checks share.
#[derive(Clone, Copy)]
struct PlaneBoundaryRules<'pass> {
    resolution: f64,
    pairs: &'pass PlanarPairBudget,
}

fn bounded_plane_curve_is_simple(
    geometry: &SolvedCurveGeometry,
    context: PlaneBoundarySimplicity<'_, '_, '_>,
    source_is_certified_simple: bool,
    parameter_range: Option<[f64; 2]>,
    active: &mut BTreeSet<CurveId>,
) -> Result<bool, PlaneBoundaryError> {
    let _nested = context.ctx.enter_nested("iges plane boundary simplicity")?;
    match geometry {
        SolvedCurveGeometry::Degenerate(_)
        | SolvedCurveGeometry::Line(_)
        | SolvedCurveGeometry::Parabola(_)
        | SolvedCurveGeometry::Hyperbola(_)
        | SolvedCurveGeometry::Unknown { .. } => Ok(false),
        SolvedCurveGeometry::Composite {
            segments,
            self_intersect,
        } => {
            if self_intersect != &Some(false) {
                return Ok(false);
            }
            for segment in segments {
                let Some(curve) = context
                    .index
                    .curves(segment.curve.as_str(), cadmpeg_ir::index::StandardIndex)
                else {
                    return Ok(false);
                };
                if active.contains(&segment.curve) {
                    return Ok(false);
                }
                let active_id = segment.curve.clone();
                active.insert(active_id);
                let Some(geometry) = curve.geometry.solved() else {
                    active.remove(&segment.curve);
                    return Ok(false);
                };
                let valid = bounded_plane_curve_is_simple(geometry, context, false, None, active);
                active.remove(&segment.curve);
                if !valid? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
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
                active,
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
                        .map(cadmpeg_ir::units::FinitePoint3::get)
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

    fn legacy_message(self) -> Result<&'static str, CodecError> {
        Ok(match self {
            Self::MissingEdge => "legacy single-parent plane boundary was not projected",
            Self::MissingCurve | Self::MissingCurveCarrier => {
                "legacy single-parent plane boundary carrier is invalid"
            }
            Self::NotSimple => {
                "legacy single-parent plane boundary is not proven simple, degenerate, cyclic, or self-intersecting"
            }
            Self::PairLimit => {
                "legacy single-parent plane boundary simplicity check does not fit the pass's remaining MAX_PLANAR_POINT_PAIRS allowance"
            }
            Self::NotCoplanar => "legacy single-parent plane boundary does not lie in the plane",
            Self::MissingStart => "legacy single-parent boundary start vertex is missing",
            Self::MissingEnd => "legacy single-parent boundary end vertex is missing",
            Self::NotClosed => "legacy single-parent plane boundary is not closed",
            Self::Resource(error) => return Err(error),
        })
    }
}

impl From<CodecError> for PlaneBoundaryError {
    fn from(error: CodecError) -> Self {
        Self::Resource(error)
    }
}

fn plane_boundary_edge(
    index: &ModelIndex<'_>,
    plane: (Point3, Vector3),
    boundary_sequence: u32,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    rules: PlaneBoundaryRules<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Edge, PlaneBoundaryError> {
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
        .get(&boundary_sequence)
        .is_some_and(|entry| entry.entity_type == 106 && entry.form == 63);
    let mut active = BTreeSet::new();
    let active_id = curve_id.clone();
    if !active.insert(active_id)
        || !bounded_plane_curve_is_simple(
            geometry,
            PlaneBoundarySimplicity {
                index,
                plane,
                resolution,
                pairs: rules.pairs,
                transform: Transform::identity(),
                ctx,
            },
            source_is_certified_simple,
            source_edge
                .param_range()
                .map(cadmpeg_ir::units::FiniteVector::get),
            &mut active,
        )?
    {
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
        .and_then(|vertex| vertex_position(index, vertex))
        .ok_or(PlaneBoundaryError::MissingStart)?;
    let end = source_edge
        .end()
        .and_then(|vertex| vertex_position(index, vertex))
        .ok_or(PlaneBoundaryError::MissingEnd)?;
    if start.distance(end) > resolution {
        return Err(PlaneBoundaryError::NotClosed);
    }
    Ok(super::trimming::clone_boundary_edge(source_edge))
}

fn plane_face_draft(
    surface_sequence: u32,
    source_sequence: u32,
    stem: &crate::ids::Stem,
    boundary_edges: Vec<(usize, Edge)>,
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
    for (boundary_index, edge) in boundary_edges {
        let edge_id = edge.id.clone();

        ctx.charge_entities(1, "iges_geometry_structure")?;
        candidate.geometry_mut().edges.push(edge);
        let loop_id = crate::ids::r#loop(&stem.slot(boundary_index));
        let coedge_id = crate::ids::coedge(&stem.slot(boundary_index));

        ctx.charge_entities(1, "iges_geometry_structure")?;
        candidate.geometry_mut().coedges.push(Coedge {
            id: coedge_id.clone(),
            owner_loop: loop_id.clone(),
            edge: edge_id,
            radial_next: coedge_id.clone(),
            sense: Sense::Forward,
            pcurves: Vec::new(),
            use_curve: None,
        });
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
        id: face_id.clone(),
        shell: shell_id.clone(),
        surface: crate::ids::surface(&crate::ids::Stem::directory(surface_sequence)),
        sense: Sense::Forward,
        loops: face_loops,
        name: None,
        color: None,
        tolerance,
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
    candidate.geometry_mut().bodies.push(Body {
        id: body_id,
        kind: BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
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
    record: &'a ParameterRecord,
    /// The sequence of the Type 108 Form 1 face that bounds the hole.
    parent: u32,
    trailing_pointer_analysis: &'a BTreeMap<u32, TrailingPointerAnalysis>,
}

/// A child of a Type 402 Form 9 relation that bounds no hole of the
/// relation's face: the loop it would state, the child it names, and why.
struct LostHole {
    loop_id: cadmpeg_ir::ids::LoopId,
    child: LostChild,
}

/// The child of a [`LostHole`].
enum LostChild {
    Malformed,
    /// The child pointer names no Directory entry.
    Dangling(i64),
    /// The child at this Directory sequence bounds no hole, and why.
    Unbounded(u32, &'static str),
}

/// The face a Type 402 Form 9 relation states: its draft, the Type 108
/// planes it bounds with, and the children that bound no hole of it.
struct LegacyFace {
    draft: ModelDraft,
    planes: Vec<u32>,
    lost: Vec<LostHole>,
}

fn legacy_single_parent_face(
    ir: &CadIr,
    source: LegacyPlaneSource<'_>,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    rules: PlaneBoundaryRules<'_>,
    ctx: &DecodeContext<'_>,
    sequences: &mut super::geometry::SourceSequences,
) -> Result<Option<LegacyFace>, LegacyPlaneError> {
    let LegacyPlaneSource {
        entry,
        record,
        parent: parent_sequence,
        trailing_pointer_analysis,
    } = source;
    let Some(child_count) = record.count(2).filter(|count| *count > 0) else {
        return Err("legacy single-parent plane hole has no children".into());
    };
    let mut children = Vec::new();
    for offset in 0..child_count {
        children.push((
            record.integer(4 + offset),
            existing_pointer(record, 4 + offset, entries),
        ));
    }
    let has_plane_child = children.iter().any(|(_, sequence)| {
        sequence
            .and_then(|sequence| entries.get(&sequence))
            .is_some_and(|child| child.entity_type == 108 && child.form == -1)
    });
    let has_independent_plane = children.iter().any(|(_, sequence)| {
        sequence
            .and_then(|sequence| entries.get(&sequence))
            .is_some_and(|child| child.entity_type == 108 && child.form == 1)
    });
    if !has_plane_child
        && (has_independent_plane || children.iter().all(|(_, sequence)| sequence.is_some()))
    {
        return Ok(None);
    }

    let index = ModelIndex::new_model_only(ir);
    let resolution = rules.resolution;
    let stem =
        crate::ids::Stem::word_directory(crate::ids::Word::LegacySingleParent, entry.sequence);
    let boundary_edge = |boundary_index: usize,
                         plane_sequence: u32,
                         plane: (Point3, Vector3)|
     -> Result<(usize, Edge), LegacyPlaneError> {
        let boundary_sequence = records
            .get(&plane_sequence)
            .and_then(|plane| existing_pointer(plane, 5, entries))
            .ok_or("legacy single-parent plane has an invalid boundary pointer")?;
        let mut edge = plane_boundary_edge(&index, plane, boundary_sequence, entries, rules, ctx)
            .map_err(|error| match error.legacy_message() {
            Ok(message) => LegacyPlaneError::Invalid(message),
            Err(resource) => LegacyPlaneError::Resource(resource),
        })?;
        edge.id = crate::ids::edge(&stem.tail_index(boundary_index));
        if let Some(ends) = &mut edge.ends {
            ends.end = ends.start.clone();
        }
        Ok((boundary_index, edge))
    };
    let parent_plane = plane_carrier(&index, parent_sequence)
        .ok_or("legacy single-parent parent plane was not projected")?;
    let mut boundary_edges = vec![boundary_edge(0, parent_sequence, parent_plane)?];
    let mut planes = vec![parent_sequence];
    // Each child bounds its own hole: one that does not leaves the holes of
    // the others stated (§3.3).
    let mut lost = Vec::new();
    for (offset, (pointer, child)) in children.into_iter().enumerate().filter(|(_, (_, child))| {
        !child
            .and_then(|id| entries.get(&id))
            .is_some_and(|entry| entry.entity_type == 108 && entry.form == 1)
            && (has_plane_child || child.is_none())
    }) {
        let boundary_index = offset + 1;
        let Some(child) = child else {
            lost.push(LostHole {
                loop_id: crate::ids::r#loop(&stem.slot(boundary_index)),
                child: pointer.map_or(LostChild::Malformed, LostChild::Dangling),
            });
            continue;
        };
        let hole = entries
            .get(&child)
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
                plane_carrier(&index, child)
                    .ok_or("legacy single-parent child plane was not projected")
            })
            .and_then(|plane| {
                planes_are_coplanar(parent_plane, plane, resolution)
                    .then_some(plane)
                    .ok_or("legacy single-parent plane boundaries are not coplanar")
            })
            .map_err(LegacyPlaneError::Invalid)
            .and_then(|plane| boundary_edge(boundary_index, child, plane));
        match hole {
            Ok(edge) => {
                boundary_edges.push(edge);
                planes.push(child);
            }
            Err(LegacyPlaneError::Invalid(why)) => lost.push(LostHole {
                loop_id: crate::ids::r#loop(&stem.slot(boundary_index)),
                child: LostChild::Unbounded(child, why),
            }),
            Err(resource) => return Err(resource),
        }
    }
    let mut draft = plane_face_draft(
        parent_sequence,
        entry.sequence,
        &stem,
        boundary_edges,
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

enum FlowPointer {
    Null,
    Sequence(u32),
}

fn read_flow_pointer(
    record: &ParameterRecord,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    cursor: &mut usize,
    nullable: bool,
) -> Option<FlowPointer> {
    let raw = record.integer(*cursor)?;
    let index = *cursor;
    *cursor = cursor.checked_add(1)?;
    if nullable && raw == 0 {
        return Some(FlowPointer::Null);
    }
    existing_pointer(record, index, entries).map(FlowPointer::Sequence)
}

fn read_flow_required_pointers(
    record: &ParameterRecord,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    cursor: &mut usize,
    count: usize,
) -> Option<Vec<u32>> {
    let mut pointers = Vec::new();
    for _ in 0..count {
        let Some(FlowPointer::Sequence(sequence)) =
            read_flow_pointer(record, entries, cursor, false)
        else {
            return None;
        };
        pointers.push(sequence);
    }
    Some(pointers)
}

fn read_flow_optional_pointers(
    record: &ParameterRecord,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    cursor: &mut usize,
    count: usize,
) -> Option<Vec<Option<u32>>> {
    let mut pointers = Vec::new();
    for _ in 0..count {
        let pointer = read_flow_pointer(record, entries, cursor, true)?;
        pointers.push(match pointer {
            FlowPointer::Null => None,
            FlowPointer::Sequence(sequence) => Some(sequence),
        });
    }
    Some(pointers)
}

/// The `count` member pointers of a Type 308 or Type 320 definition, each a
/// positive odd Directory sequence. A member that the projection does not
/// hold makes the definition a dependent of that member.
fn definition_members(record: &ParameterRecord, count: usize) -> Option<Vec<u32>> {
    let mut members = Vec::new();
    for index in 0..count {
        let sequence = record
            .integer(4 + index)
            .and_then(|value| u32::try_from(value).ok())
            .filter(|sequence| sequence % 2 == 1)?;
        members.push(sequence);
    }
    Some(members)
}

fn flow_associativity(
    entry: &DirectoryEntry,
    record: &ParameterRecord,
    entries: &BTreeMap<u32, &DirectoryEntry>,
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
    let associated = read_flow_required_pointers(record, entries, &mut cursor, counts[0])?;
    let connections = read_flow_required_pointers(record, entries, &mut cursor, counts[1])?;
    let joins = read_flow_required_pointers(record, entries, &mut cursor, counts[2])?;
    for _ in 0..counts[3] {
        if record.string(cursor).is_none_or(<[u8]>::is_empty) {
            return None;
        }
        let next = cursor.checked_add(1)?;
        cursor = next;
    }
    let displays = read_flow_required_pointers(record, entries, &mut cursor, counts[4])?;
    let continuations = read_flow_optional_pointers(record, entries, &mut cursor, counts[5])?;
    let associated_valid = associated.iter().all(|sequence| {
        entries
            .get(sequence)
            .is_some_and(|target| target.entity_type == 402 && target.form == form)
    });
    let connections_valid = connections.iter().all(|sequence| {
        entries
            .get(sequence)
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
                .get(sequence)
                .is_some_and(|target| flow_join_target_valid(target, global_table))
    });
    let displays_valid = displays.iter().all(|sequence| {
        entries
            .get(sequence)
            .is_some_and(|target| flow_display_target_valid(target, form, global_table))
    });
    let continuations_valid = continuations.iter().flatten().all(|sequence| {
        entries
            .get(sequence)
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

/// The structure admission failure for one product instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlacementRejection {
    MissingRecord,
    InvalidDefinition,
    InvalidPlacement,
    InvalidMetadata { definition: u32 },
}

/// The local affine placement of a subfigure or network instance.
pub(crate) enum PlacementAffineError {
    Invalid(PlacementFailure),
    Resource(CodecError),
}

/// Why the placement of a subfigure or network instance has no affine
/// transform.
#[derive(Debug)]
pub(crate) enum PlacementFailure {
    /// The definition pointer or a supplied placement field has the wrong
    /// lexical type, a non-finite value, or a non-positive scale.
    Field,
    /// The finite placement fields compose to a non-finite transform.
    NonFinite,
    /// The Directory transformation does not resolve.
    Transform(TransformFailure),
}

impl PlacementFailure {
    /// The cause of the give-up of the instance that this failure keeps
    /// from its placement.
    pub(crate) fn cause(&self) -> Cause {
        match self {
            Self::Field => Cause::Unreadable,
            Self::NonFinite => Cause::Undecoded,
            Self::Transform(failure) => failure.cause(),
        }
    }

    /// The transformation entity that has no Directory Entry in the
    /// projection.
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
    entries: &BTreeMap<u32, &DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    length_factor: f64,
    precision: RealPrecision,
    ctx: &DecodeContext<'_>,
) -> Result<(u32, Transform), PlacementAffineError> {
    let definition = u32::try_from(record.integer(1).ok_or(())?).map_err(|_| ())?;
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
            length_factor,
            precision,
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
    pub(super) global: &'a ProjectedGlobal,
    pub(super) limits: super::geometry::ProjectionLimits,
}

pub(super) fn project(
    ir: &mut CadIr,
    inputs: ProjectInputs<'_>,
    ctx: &DecodeContext<'_>,
    sequences: &mut super::geometry::SourceSequences,
) -> Result<(ProjectionOutcome, BTreeMap<u32, PlacementRejection>), CodecError> {
    let ProjectInputs {
        directory,
        parameters,
        trailing_pointer_analysis,
        global,
        limits,
    } = inputs;
    let mut records = BTreeMap::new();
    for record in parameters {
        records.insert(record.directory_sequence, record);
    }
    let mut entries = BTreeMap::new();
    for entry in directory {
        entries.insert(entry.sequence, entry);
    }
    let mut decoded = BTreeSet::new();
    let mut losses = Vec::new();
    let planar_pairs = PlanarPairBudget::new(limits);
    let boundary_rules = PlaneBoundaryRules {
        resolution: global.minimum_resolution_mm(),
        pairs: &planar_pairs,
    };
    let mut placement_rejections = BTreeMap::new();
    let mut assemblies = BTreeMap::new();
    let mut attribute_shapes = BTreeMap::<u32, Vec<(i64, usize)>>::new();
    let mut legacy_face_candidates = Vec::<(&DirectoryEntry, u32, FaceId, ModelDraft)>::new();
    let mut legacy_plane_sequences = BTreeSet::new();
    let mut failed_holes = Vec::<(&DirectoryEntry, u32, cadmpeg_ir::report::loss::LossNote)>::new();
    let mut lost_holes = Vec::<(&DirectoryEntry, FaceId, LostHole)>::new();
    // The Type 402 Form 9 relation that names each Type 108 child of a
    // Type 108 Form 1 parent.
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

    let owners_by_property = property_owners(&records, trailing_pointer_analysis);
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 406 && matches!(entry.form, 2..=15 | 18..=36))
    {
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("Parameter Data record is missing"),
            );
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
        let attachment_valid =
            entry.status.subordinate() == Some(Subordinate::Independent) || !owners.is_empty();
        let reference_designator_valid = entry.form != 7
            || owners.iter().all(|owner| {
                entries
                    .get(owner)
                    .is_some_and(|owner| owner.entity_type != 420)
            });
        let owner_kind_valid = match entry.form {
            22 => {
                !owners.is_empty()
                    && owners.iter().all(|owner| {
                        entries
                            .get(owner)
                            .is_some_and(|owner| owner.entity_type == 404)
                    })
            }
            23 => {
                !owners.is_empty()
                    && owners.iter().all(|owner| {
                        entries.get(owner).is_some_and(|owner| {
                            owner.entity_type == 402 && matches!(owner.form, 1 | 7 | 14 | 15)
                        })
                    })
            }
            26 => {
                !owners.is_empty()
                    && owners.iter().all(|owner| {
                        entries
                            .get(owner)
                            .is_some_and(|owner| matches!(owner.entity_type, 116 | 132))
                    })
            }
            27 => entry.status.is_physically_dependent() && owners.len() == 1,
            28 | 29 => {
                !owners.is_empty()
                    && owners.iter().all(|owner| {
                        entries
                            .get(owner)
                            .is_some_and(|owner| dimension_entity_type(owner.entity_type))
                    })
            }
            30 => {
                let note_count = record.count(13).unwrap_or_default();
                let owners_valid = !owners.is_empty()
                    && (note_count == 0 || owners.len() == 1)
                    && owners.iter().all(|owner| {
                        let Some(owner_entry) = entries.get(owner) else {
                            return false;
                        };
                        if !dimension_entity_type(owner_entry.entity_type) {
                            return false;
                        }
                        let Some(owner_record) = records.get(owner) else {
                            return false;
                        };
                        let groups = trailing_pointer_analysis
                            .get(&owner_record.directory_sequence)
                            .and_then(|analysis| match analysis {
                                TrailingPointerAnalysis::Unambiguous(groups) => Some(groups),
                                _ => None,
                            });
                        let has_basic = groups.as_ref().is_some_and(|groups| {
                            groups.properties().iter().any(|sequence| {
                                entries.get(sequence).is_some_and(|property| {
                                    property.entity_type == 406 && property.form == 31
                                })
                            })
                        });
                        let display_count = groups.as_ref().map_or(0, |groups| {
                            groups
                                .properties()
                                .iter()
                                .filter(|sequence| {
                                    entries.get(sequence).is_some_and(|property| {
                                        property.entity_type == 406 && property.form == 30
                                    })
                                })
                                .count()
                        });
                        let basic_consistent = (record.integer(2) == Some(2)) == has_basic;
                        let notes_valid = note_count == 0
                            || existing_pointer(owner_record, 1, &entries).is_some_and(|note| {
                                entries
                                    .get(&note)
                                    .is_some_and(|note| note.entity_type == 212)
                                    && records
                                        .get(&note)
                                        .and_then(|note| note.integer(1))
                                        .is_some_and(|text_count| {
                                            (0..note_count).all(|offset| {
                                                record
                                                    .integer(16 + offset * 3)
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
                    && entries
                        .get(&owners[0])
                        .is_some_and(|owner| dimension_entity_type(owner.entity_type))
            }
            32 => {
                !owners.is_empty()
                    && owners.iter().all(|owner| {
                        entries
                            .get(owner)
                            .is_some_and(|owner| owner.entity_type == 404)
                    })
            }
            33 => {
                let identity = record.integer(2).zip(record.string(3));
                let unique_identity = identity.is_some_and(|identity| {
                    directory
                        .iter()
                        .filter(|candidate| candidate.entity_type == 406 && candidate.form == 33)
                        .filter(|candidate| {
                            records.get(&candidate.sequence).is_some_and(|candidate| {
                                candidate.integer(2).zip(candidate.string(3)) == Some(identity)
                            })
                        })
                        .count()
                        == 1
                });
                let sole_sheet_id = owners.first().is_some_and(|owner| {
                    records.get(owner).is_some_and(|owner_record| {
                        trailing_pointer_analysis
                            .get(&owner_record.directory_sequence)
                            .and_then(|analysis| match analysis {
                                TrailingPointerAnalysis::Unambiguous(groups) => Some(groups),
                                _ => None,
                            })
                            .is_some_and(|groups| {
                                groups
                                    .properties()
                                    .iter()
                                    .filter(|sequence| {
                                        entries.get(sequence).is_some_and(|property| {
                                            property.entity_type == 406 && property.form == 33
                                        })
                                    })
                                    .count()
                                    == 1
                            })
                    })
                });
                owners.len() == 1
                    && entries
                        .get(&owners[0])
                        .is_some_and(|owner| owner.entity_type == 404)
                    && unique_identity
                    && sole_sheet_id
            }
            34 => {
                owners.len() == 1
                    && entries
                        .get(&owners[0])
                        .is_some_and(|owner| owner.entity_type == 212)
            }
            35 => {
                owners.len() == 1
                    && entries
                        .get(&owners[0])
                        .is_some_and(|owner| matches!(owner.entity_type, 212 | 312))
            }
            36 => {
                let arity = record
                    .integer(1)
                    .and_then(|value| usize::try_from(value).ok());
                !owners.is_empty()
                    && owners.iter().all(|owner| {
                        entries
                            .get(owner)
                            .and_then(|owner| closure_owner_dimension(owner.entity_type))
                            == arity
                    })
            }
            _ => true,
        };
        if fields_valid && attachment_valid && reference_designator_valid && owner_kind_valid {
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
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let name_valid = matches!(
            record.value(1),
            Some(TokenValue::String(_) | TokenValue::Omitted)
        );
        let list_type_valid = record.integer(2).is_some_and(|value| {
            attribute_list_type_meaning(value, global.global_table()).is_some()
        });
        let attribute_count = record.count(3).filter(|count| *count > 0);
        let mut cursor = 4;
        let mut attributes_valid = attribute_count.is_some();
        let mut attribute_types = BTreeSet::new();
        let mut shape = Vec::new();
        for _ in 0..attribute_count.unwrap_or_default() {
            let attribute_type_valid = match record.integer(cursor) {
                Some(value) if (0..=9999).contains(&value) => attribute_types.insert(value),
                _ => false,
            };
            let data_type = record
                .integer(cursor + 1)
                .filter(|value| matches!(value, 0..=6));
            let value_count = match record.value(cursor + 2) {
                None | Some(TokenValue::Omitted) => record.integer_or(cursor + 2, 1).map(|_| 1),
                Some(TokenValue::Integer(value)) => {
                    usize::try_from(*value).ok().and_then(|count| {
                        (entry.form == 0
                            || cursor
                                .checked_add(3)
                                .and_then(|start| record.parameter_end().checked_sub(start))
                                .is_some_and(|available| count <= available))
                        .then_some(count)
                    })
                }
                Some(TokenValue::Real(_) | TokenValue::String(_) | TokenValue::Unreadable(_)) => {
                    None
                }
            };
            cursor += 3;
            attributes_valid &=
                attribute_type_valid && data_type.is_some() && value_count.is_some();
            if let Some(descriptor) = data_type.zip(value_count) {
                shape.push(descriptor);
            }
            if entry.form != 0 {
                for _ in 0..value_count.unwrap_or_default() {
                    attributes_valid &= data_type.is_some_and(|data_type| {
                        attribute_value_valid(record, cursor, data_type, &entries)
                    });
                    cursor += 1;
                    if entry.form == 2 {
                        attributes_valid &= record.integer_or(cursor, 0).is_some_and(|value| {
                            value == 0
                                || u32::try_from(value).ok().is_some_and(|sequence| {
                                    entries
                                        .get(&sequence)
                                        .is_some_and(|target| target.entity_type == 312)
                                })
                        });
                        cursor += 1;
                    }
                }
            }
        }
        if name_valid && list_type_valid && attributes_valid {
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
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let definition = entry
            .structure
            .checked_neg()
            .and_then(|value| u32::try_from(value).ok())
            .filter(|sequence| sequence % 2 == 1);
        let shape = definition.and_then(|sequence| attribute_shapes.get(&sequence));
        let declared_row_count = if entry.form == 0 {
            Some(1)
        } else {
            record.count(1).filter(|count| *count > 0)
        };
        let value_start = if entry.form == 0 { 1 } else { 2 };
        let values_per_row = shape.and_then(|shape| {
            shape
                .iter()
                .try_fold(0_usize, |total, (_, count)| total.checked_add(*count))
        });
        let row_count = declared_row_count
            .zip(values_per_row)
            .and_then(|(rows, width)| {
                record
                    .parameter_end()
                    .checked_sub(value_start)
                    .and_then(|available| (width == 0 || rows <= available / width).then_some(rows))
            });
        let mut cursor = value_start;
        let mut values_valid = shape.is_some() && row_count.is_some();
        for _ in 0..row_count.unwrap_or_default() {
            for (data_type, count) in shape.into_iter().flatten() {
                for _ in 0..*count {
                    values_valid &= attribute_value_valid(record, cursor, *data_type, &entries);
                    cursor += 1;
                }
            }
        }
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
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let count = record.count(1).filter(|count| *count > 0);
        let mut types = BTreeSet::<&[u8]>::new();
        let mut units_valid = count.is_some_and(|count| record.parameter_end() == 2 + count * 3);
        if let Some(count) = count.filter(|_| units_valid) {
            for offset in 0..count {
                let start = 2 + offset * 3;
                let valid = if let Some((unit_type, value)) =
                    record.string(start).zip(record.string(start + 1))
                {
                    unit_value_valid(unit_type, value)
                        && types.insert(unit_type)
                        && record
                            .number(start + 2)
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
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let class_count = record.count(1).filter(|count| *count > 0);
        let mut cursor = 2;
        let mut classes_valid = class_count.is_some();
        for _ in 0..class_count.unwrap_or_default() {
            classes_valid &= record
                .integer(cursor)
                .is_some_and(|value| matches!(value, 1..=2));
            classes_valid &= record
                .integer(cursor + 1)
                .is_some_and(|value| matches!(value, 1..=2));
            let item_count = record.count(cursor + 2).filter(|count| *count > 0);
            cursor += 3;
            for _ in 0..item_count.unwrap_or_default() {
                classes_valid &= record
                    .integer(cursor)
                    .is_some_and(|value| matches!(value, 1..=3));
                cursor += 1;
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
        .filter(|entry| entry.entity_type == 402 && matches!(entry.form, 1 | 7 | 14 | 15))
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
        let members_valid = count.is_some_and(|count| {
            (0..count).all(|index| {
                record
                    .integer(2 + index)
                    .and_then(|value| u32::try_from(value).ok())
                    .filter(|sequence| sequence % 2 == 1 && entries.contains_key(sequence))
                    .is_some_and(|sequence| {
                        !matches!(entry.form, 1 | 14)
                            || records.get(&sequence).is_some_and(|member_record| {
                                has_association_back_pointer(
                                    member_record,
                                    entry.sequence,
                                    trailing_pointer_analysis,
                                )
                            })
                    })
            })
        });
        if members_valid {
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
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("Parameter Data record is missing"),
            );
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
                )
            };
        let recoverable_plane_relation = entry.form == 9
            && type402_structure_valid(entry, global.global_table())
            && record.integer(1) == Some(1)
            && record
                .count(2)
                .filter(|count| *count > 0)
                .is_some_and(|count| record.parameter_end() == 4 + count)
            && existing_pointer(record, 3, &entries).is_some_and(|parent| {
                entries
                    .get(&parent)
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
                    .get(parent)
                    .is_some_and(|parent| parent.entity_type == 108 && parent.form == 1)
            });
            if let (9, Some(parent)) = (entry.form, parent) {
                let count = record.count(2).unwrap_or(0);
                hole_relations.extend(
                    (4..4 + count)
                        .filter_map(|index| existing_pointer(record, index, &entries))
                        .map(|child| (child, entry.sequence)),
                );
                match legacy_single_parent_face(
                    ir,
                    LegacyPlaneSource {
                        entry,
                        record,
                        parent,
                        trailing_pointer_analysis,
                    },
                    &entries,
                    &records,
                    boundary_rules,
                    ctx,
                    sequences,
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

    let index = ModelIndex::new_model_only(ir);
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
            1 => match plane_boundary_edge(
                &index,
                plane,
                boundary_sequence,
                &entries,
                boundary_rules,
                ctx,
            ) {
                Ok(mut edge) => {
                    edge.id = crate::ids::edge(&stem);
                    if let Some(ends) = &mut edge.ends {
                        ends.end = ends.start.clone();
                    }
                    let boundary_edges = vec![(0, edge)];
                    let candidate = plane_face_draft(
                        entry.sequence,
                        entry.sequence,
                        &stem,
                        boundary_edges,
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
            -1 => match plane_boundary_edge(
                &index,
                plane,
                boundary_sequence,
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
    let mut commit_session = CommitSession::new(ir, ctx, None)?;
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

    let mut visited_flows = BTreeSet::new();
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
                    entries.get(target).is_some_and(|target_entry| {
                        (flow.form == 18 && target_entry.form == 11)
                            || flows
                                .get(target)
                                .is_some_and(|target_flow| target_flow.form == flow.form)
                    })
                })
        });
        let cyclic = super::directed_cycle(entry.sequence, &mut visited_flows, |sequence| {
            flows
                .get(&sequence)
                .into_iter()
                .flat_map(|flow| flow.continuations.iter().flatten().copied())
                .filter(|target| flows.contains_key(target))
        });
        if flow_targets_valid && !cyclic {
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
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("Parameter Data record is missing"),
            );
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
            .and_then(|value| u32::try_from(value).ok())
        {
            array_targets.insert(entry.sequence, target);
        }
    }
    let mut visited_arrays = BTreeSet::new();
    for entry in directory
        .iter()
        .filter(|entry| matches!(entry.entity_type, 412 | 414) && entry.form == 0)
    {
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let target_valid = array_targets.get(&entry.sequence).is_some_and(|target| {
            target % 2 == 1
                && entries
                    .get(target)
                    .is_some_and(|base| array_base_type(base.entity_type, base.form))
        });
        let cyclic = single_target_cycle(entry.sequence, &array_targets, &mut visited_arrays);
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
            decoded.insert(entry.sequence);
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
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let position_valid = (1..=3).all(|index| record.number(index).is_some());
        let optional_pointer_valid = |index: usize, entity_type: Option<i64>| {
            record.integer_or(index, 0).is_some_and(|value| {
                value == 0
                    || u32::try_from(value).ok().is_some_and(|sequence| {
                        sequence % 2 == 1
                            && entries.get(&sequence).is_some_and(|target| {
                                entity_type.is_none_or(|expected| target.entity_type == expected)
                            })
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
                || u32::try_from(value).ok().is_some_and(|sequence| {
                    sequence % 2 == 1
                        && entries
                            .get(&sequence)
                            .is_some_and(|target| matches!(target.entity_type, 320 | 420))
                })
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
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let target = record.integer(1).and_then(|value| {
            let sequence = u32::try_from(value).ok()?;
            (sequence % 2 == 1).then_some(sequence)
        });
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

    let mut visited_instances = BTreeSet::new();
    for (sequence, target) in &solid_instances {
        let entry = entries[sequence];
        let target_valid = entries.get(target).is_some_and(|target_entry| {
            if entry.form == 1 {
                target_entry.entity_type == 186
            } else {
                matches!(
                    target_entry.entity_type,
                    150 | 152 | 154 | 156 | 158 | 160 | 162 | 164 | 168 | 180 | 184 | 430
                )
            }
        });
        let transform_valid =
            subfigure_definition_transform_valid(entry, &entries, &records, global, ctx)?;
        let cyclic = single_target_cycle(*sequence, &solid_instances, &mut visited_instances);
        if target_valid && transform_valid && !cyclic {
            decoded.insert(*sequence);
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
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!("Parameter Data record is missing"),
            );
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
        let mut items = Vec::new();
        let mut items_valid = true;
        for index in 0..count {
            let Some(item) = (|| {
                let item = record.integer(2 + index).and_then(|value| {
                    let sequence = u32::try_from(value).ok()?;
                    (sequence % 2 == 1).then_some(sequence)
                })?;
                let transformation = record
                    .integer(2 + count + index)
                    .and_then(|value| u32::try_from(value).ok())?;
                (transformation == 0 || transformation % 2 == 1).then_some((item, transformation))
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

    let mut visited = BTreeSet::new();
    for (sequence, assembly) in &assemblies {
        let entry = entries[sequence];
        let has_brep = assembly.items.iter().any(|(item, _)| {
            entries
                .get(item)
                .is_some_and(|target| target.entity_type == 186)
        });
        let mut items_valid = true;
        for (item, transformation) in &assembly.items {
            let item_valid = entries.get(item).is_some_and(|target| {
                matches!(
                    target.entity_type,
                    150 | 152 | 154 | 156 | 158 | 160 | 162 | 164 | 168 | 180 | 184 | 430
                ) || (assembly.form == 1 && target.entity_type == 186)
            });
            let transform_valid = if *transformation == 0 {
                true
            } else if entries
                .get(transformation)
                .is_some_and(|target| target.entity_type == 124)
            {
                match resolve_transform(
                    i64::from(*transformation),
                    &entries,
                    &records,
                    global.length_factor_mm(),
                    global.real_precision(),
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
        let cyclic = super::directed_cycle(*sequence, &mut visited, |sequence| {
            assemblies
                .get(&sequence)
                .into_iter()
                .flat_map(|definition| definition.items.iter().map(|(item, _)| *item))
                .filter(|item| assemblies.contains_key(item))
        });
        let own_transform_valid =
            subfigure_definition_transform_valid(entry, &entries, &records, global, ctx)?;
        if entry.status.use_flag(global.global_table()) != Some(UseFlag::Definition)
            || (assembly.form == 1) != has_brep
            || !items_valid
            || cyclic
            || !own_transform_valid
        {
            super::push_entity_finding(
                &mut losses,
                entry,
                format_args!(
                    "solid-assembly use flag, form, members, transforms, or acyclicity is invalid"
                ),
            );
            continue;
        }
        decoded.insert(*sequence);
    }

    let mut definitions = BTreeMap::new();
    let mut definition_fields_valid = BTreeSet::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 308 && entry.form == 0)
    {
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let depth = record
            .integer(1)
            .and_then(|value| usize::try_from(value).ok());
        let name_valid = record.string(2).is_some_and(|name| !name.is_empty());
        let count = record.count(3);
        let members = match count {
            Some(count) => definition_members(record, count),
            None => None,
        };
        let (Some(depth), Some(members)) = (depth, members) else {
            super::push_entity_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("subfigure depth, member count, or member pointer is invalid"),
            );
            continue;
        };
        definitions.insert(entry.sequence, SubfigureDefinition { depth, members });
        if name_valid
            && subfigure_definition_directory_fields_valid(entry, global.global_table())
            && subfigure_definition_label_display_valid(entry, &entries)
            && subfigure_definition_transform_valid(entry, &entries, &records, global, ctx)?
        {
            definition_fields_valid.insert(entry.sequence);
        }
    }

    let mut instances = BTreeMap::new();
    let mut instance_fields_valid = BTreeSet::new();
    // The placement failure of each parsed Type 408 or Type 420 instance.
    let mut placement_failures = BTreeMap::<u32, PlacementFailure>::new();
    // The parsed Type 420 instances whose own fields or connect-point list
    // break their rules.
    let mut network_instance_fields_damaged = BTreeSet::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 408 && entry.form == 0)
    {
        let Some(record) = records.get(&entry.sequence).copied() else {
            placement_rejections.insert(entry.sequence, PlacementRejection::MissingRecord);
            super::push_entity_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let definition = record.integer(1).and_then(|value| {
            let sequence = u32::try_from(value).ok()?;
            (sequence % 2 == 1 && definitions.contains_key(&sequence)).then_some(sequence)
        });
        let placement = match placement_affine(
            entry,
            record,
            &entries,
            &records,
            global.length_factor_mm(),
            global.real_precision(),
            ctx,
        ) {
            Ok(_) => None,
            Err(error) => Some(error.non_resource()?),
        };
        if placement.is_some() {
            placement_rejections.insert(entry.sequence, PlacementRejection::InvalidPlacement);
        }
        let placement_damaged = placement
            .as_ref()
            .is_some_and(|failure| failure.cause() == Cause::Unreadable);
        let Some(definition) = definition else {
            placement_rejections
                .entry(entry.sequence)
                .or_insert(PlacementRejection::InvalidDefinition);
            super::push_entity_loss_needing(
                &mut losses,
                entry,
                super::pointer(record, 1).filter(|target| {
                    !placement_damaged
                        && entries
                            .get(target)
                            .is_none_or(|target| target.entity_type == 308)
                }),
                Cause::Unreadable,
                format_args!("subfigure-instance definition pointer is invalid"),
            );
            continue;
        };
        instances.insert(entry.sequence, definition);
        match placement {
            Some(failure) => {
                placement_failures.insert(entry.sequence, failure);
            }
            None => {
                instance_fields_valid.insert(entry.sequence);
            }
        }
    }

    let mut network_definitions = BTreeMap::new();
    let mut network_definition_fields_valid = BTreeSet::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 320 && entry.form == 0)
    {
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_entity_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let depth = record
            .integer(1)
            .and_then(|value| usize::try_from(value).ok());
        let name_valid = record.string(2).is_some_and(|name| !name.is_empty());
        let member_count = record.count(3);
        let members = match member_count {
            Some(count) => definition_members(record, count),
            None => None,
        };
        let Some((depth, member_count, members)) = depth
            .zip(member_count)
            .zip(members)
            .map(|((depth, member_count), members)| (depth, member_count, members))
        else {
            super::push_entity_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("network definition header or member list is invalid"),
            );
            continue;
        };
        let type_flag_valid = record
            .integer(4 + member_count)
            .is_some_and(|value| matches!(value, 0..=2));
        let designator_valid = record.string_or_empty(5 + member_count).is_some();
        let display_valid = record.integer_or(6 + member_count, 0).is_some_and(|value| {
            value == 0
                || u32::try_from(value).ok().is_some_and(|sequence| {
                    entries
                        .get(&sequence)
                        .is_some_and(|target| target.entity_type == 312)
                })
        });
        let Some(connect_points) = network_connect_points(
            record,
            7 + member_count,
            8 + member_count,
            &entries,
            global.global_table(),
        ) else {
            super::push_entity_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("network definition connect-point count is invalid"),
            );
            continue;
        };
        network_definitions.insert(
            entry.sequence,
            NetworkDefinition {
                depth,
                members,
                connect_points,
            },
        );
        if name_valid
            && type_flag_valid
            && designator_valid
            && display_valid
            && subfigure_definition_directory_fields_valid(entry, global.global_table())
            && subfigure_definition_label_display_valid(entry, &entries)
            && subfigure_definition_transform_valid(entry, &entries, &records, global, ctx)?
        {
            network_definition_fields_valid.insert(entry.sequence);
        }
    }

    let mut network_instances = BTreeMap::new();
    let mut network_instance_fields_valid = BTreeSet::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 420 && entry.form == 0)
    {
        let Some(record) = records.get(&entry.sequence).copied() else {
            placement_rejections.insert(entry.sequence, PlacementRejection::MissingRecord);
            super::push_entity_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let definition = record.integer(1).and_then(|value| {
            let sequence = u32::try_from(value).ok()?;
            network_definitions
                .contains_key(&sequence)
                .then_some(sequence)
        });
        let type_flag_valid = record
            .integer_or(8, 0)
            .is_some_and(|value| matches!(value, 0..=2));
        let designator_valid = record.string_or_empty(9).is_some();
        let display_valid = record.integer_or(10, 0).is_some_and(|value| {
            value == 0
                || u32::try_from(value).ok().is_some_and(|sequence| {
                    entries
                        .get(&sequence)
                        .is_some_and(|target| target.entity_type == 312)
                })
        });
        let connect_points =
            network_connect_points(record, 11, 12, &entries, global.global_table());
        let placement = match placement_affine(
            entry,
            record,
            &entries,
            &records,
            global.length_factor_mm(),
            global.real_precision(),
            ctx,
        ) {
            Ok(_) => None,
            Err(error) => Some(error.non_resource()?),
        };
        if placement.is_some() {
            placement_rejections.insert(entry.sequence, PlacementRejection::InvalidPlacement);
        }
        let placement_damaged = placement
            .as_ref()
            .is_some_and(|failure| failure.cause() == Cause::Unreadable);
        let connect_points_valid = connect_points.is_some();
        let (Some(definition), Some(connect_points)) = (definition, connect_points) else {
            placement_rejections
                .entry(entry.sequence)
                .or_insert_with(|| match definition {
                    Some(definition) => PlacementRejection::InvalidMetadata { definition },
                    None => PlacementRejection::InvalidDefinition,
                });
            super::push_entity_loss_needing(
                &mut losses,
                entry,
                super::pointer(record, 1).filter(|target| {
                    definition.is_none()
                        && entries
                            .get(target)
                            .is_none_or(|target| target.entity_type == 320)
                        && connect_points_valid
                        && !placement_damaged
                        && type_flag_valid
                        && designator_valid
                        && display_valid
                }),
                Cause::Unreadable,
                format_args!("network instance definition or count is invalid"),
            );
            continue;
        };
        network_instances.insert(
            entry.sequence,
            NetworkInstance {
                definition,
                connect_points,
            },
        );
        if !(type_flag_valid && designator_valid && display_valid) {
            network_instance_fields_damaged.insert(entry.sequence);
        } else if let Some(failure) = placement {
            placement_failures.insert(entry.sequence, failure);
        } else {
            network_instance_fields_valid.insert(entry.sequence);
        }
    }

    // How a definition of depth `depth` holds its member `member`.
    let member = |member: u32, depth: usize| {
        let Some(member_entry) = entries.get(&member) else {
            return Member::Needed(member);
        };
        let (fields_valid, child_depth) = match member_entry.entity_type {
            408 => {
                let Some(definition) = instances.get(&member) else {
                    return Member::Needed(member);
                };
                (
                    instance_fields_valid.contains(&member)
                        && definition_fields_valid.contains(definition),
                    definitions.get(definition).map(|child| child.depth),
                )
            }
            420 => {
                let Some(instance) = network_instances.get(&member) else {
                    return Member::Needed(member);
                };
                (
                    network_instance_fields_valid.contains(&member)
                        && network_definition_fields_valid.contains(&instance.definition),
                    network_definitions
                        .get(&instance.definition)
                        .map(|child| child.depth),
                )
            }
            _ => return Member::Held,
        };
        match child_depth {
            Some(child_depth) if child_depth >= depth => Member::TooDeep(member),
            Some(_) if fields_valid => Member::Held,
            _ => Member::Needed(member),
        }
    };
    for (sequence, definition) in &definitions {
        let entry = entries[sequence];
        let members = definition
            .members
            .iter()
            .map(|sequence| member(*sequence, definition.depth))
            .collect::<Vec<_>>();
        settle_definition(
            &mut losses,
            &mut decoded,
            entry,
            definition_fields_valid.contains(sequence),
            &members,
            "subfigure",
        );
    }
    for (sequence, definition_sequence) in &instances {
        let entry = entries[sequence];
        if instance_fields_valid.contains(sequence)
            && definition_fields_valid.contains(definition_sequence)
            && decoded.contains(definition_sequence)
        {
            decoded.insert(*sequence);
            continue;
        }
        placement_rejections
            .entry(*sequence)
            .or_insert(PlacementRejection::InvalidDefinition);
        match placement_failures.get(sequence) {
            Some(failure) => super::push_entity_loss_needing(
                &mut losses,
                entry,
                failure.needs(),
                failure.cause(),
                format_args!("subfigure-instance placement is invalid: {failure}"),
            ),
            None => super::push_entity_loss_needing(
                &mut losses,
                entry,
                Some(*definition_sequence),
                Cause::Undecoded,
                format_args!("subfigure-instance definition D{definition_sequence} is not decoded"),
            ),
        }
    }
    for (sequence, definition) in &network_definitions {
        let entry = entries[sequence];
        let members = definition
            .members
            .iter()
            .map(|sequence| member(*sequence, definition.depth))
            .collect::<Vec<_>>();
        settle_definition(
            &mut losses,
            &mut decoded,
            entry,
            network_definition_fields_valid.contains(sequence),
            &members,
            "network",
        );
    }
    for (sequence, instance) in &network_instances {
        let entry = entries[sequence];
        let connectivity_valid =
            network_definitions
                .get(&instance.definition)
                .is_some_and(|definition| {
                    network_connectivity_valid(
                        &definition.connect_points,
                        &instance.connect_points,
                        global.global_table(),
                    )
                });
        if network_instance_fields_valid.contains(sequence)
            && connectivity_valid
            && decoded.contains(&instance.definition)
        {
            decoded.insert(*sequence);
            continue;
        }
        placement_rejections.entry(*sequence).or_insert(
            if decoded.contains(&instance.definition) {
                PlacementRejection::InvalidMetadata {
                    definition: instance.definition,
                }
            } else {
                PlacementRejection::InvalidDefinition
            },
        );
        if network_instance_fields_damaged.contains(sequence) || !connectivity_valid {
            super::push_entity_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("network instance fields or connection list is invalid"),
            );
        } else if let Some(failure) = placement_failures.get(sequence) {
            super::push_entity_loss_needing(
                &mut losses,
                entry,
                failure.needs(),
                failure.cause(),
                format_args!("network instance placement is invalid: {failure}"),
            );
        } else {
            super::push_entity_loss_needing(
                &mut losses,
                entry,
                Some(instance.definition),
                Cause::Undecoded,
                format_args!(
                    "network instance definition D{} is not decoded",
                    instance.definition
                ),
            );
        }
    }

    Ok((ProjectionOutcome { decoded, losses }, placement_rejections))
}

#[cfg(test)]
mod tests;
