// SPDX-License-Identifier: Apache-2.0
//! Text annotation entities.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::geometry::{curve_geometry_coplanar, entry_transform, ProjectionOutcome};
use super::presentation::{
    general_note_font_valid_for_global_table, new_general_note_charset_valid,
    new_general_note_font_valid,
};
use super::{existing_pointer, mirror_flag_valid, vertical_text_flag_valid};
use crate::directory::{DirectoryEntry, UseFlag};
use crate::global::{GlobalTable, ProjectedGlobal};
use crate::parameter::{CountedList, DefaultTailCount, ParameterRecord};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnnotationKind {
    AngularDimension,
    CurveDimension,
    DiameterDimension,
    FlagNote,
    GeneralLabel,
    GeneralNote,
    NewGeneralNote,
    Leader,
    LinearDimension,
    OrdinateDimension,
    PointDimension,
    RadiusDimension,
    GeneralSymbol,
    SectionedArea,
}

fn sectioned_area_pattern_plane(
    record: &ParameterRecord,
    transform: Transform,
    length_factor: f64,
) -> Option<(Point3, Vector3)> {
    let z = record.number_or(5, 0.0)? * length_factor;
    if !z.is_finite() || !length_factor.is_finite() {
        return None;
    }
    let point = transform.apply_point(Point3::new(0.0, 0.0, z))?.get();
    let normal = transform
        .apply_normal(Vector3::new(0.0, 0.0, 1.0))
        .and_then(|normal| cadmpeg_ir::scalar::FiniteVector3::from(normal).unit_nonzero())?;
    Some((point, normal))
}

fn sectioned_area_curves_coplanar(
    index: &ModelIndex<'_>,
    sequences: impl Iterator<Item = u32>,
    pattern_plane: (Point3, Vector3),
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    if !resolution.is_finite() || resolution < 0.0 {
        return Ok(false);
    }
    let identity = Transform::identity();
    let mut active = BTreeSet::new();
    for sequence in sequences {
        let curve_id = crate::ids::curve(&crate::ids::Stem::directory(sequence));
        let Some(curve) = index.curves(curve_id.as_str(), cadmpeg_ir::index::StandardIndex) else {
            return Ok(false);
        };
        if active.contains(&curve_id) {
            return Ok(false);
        }
        let active_id = curve_id.clone();
        active.insert(active_id);
        let Some(geometry) = curve.geometry.solved() else {
            return Ok(false);
        };
        let valid = curve_geometry_coplanar(
            geometry,
            index,
            identity,
            pattern_plane,
            resolution,
            &mut active,
            ctx,
        )?;
        active.remove(&curve_id);
        if !valid {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn classify(entity_type: i64, form: i64) -> Option<AnnotationKind> {
    match (entity_type, form) {
        (202, 0) => Some(AnnotationKind::AngularDimension),
        (204, 0) => Some(AnnotationKind::CurveDimension),
        (206, 0) => Some(AnnotationKind::DiameterDimension),
        (208, 0) => Some(AnnotationKind::FlagNote),
        (210, 0) => Some(AnnotationKind::GeneralLabel),
        (212, form) if crate::profile::general_note_form_admitted(form) => {
            Some(AnnotationKind::GeneralNote)
        }
        (213, 0) => Some(AnnotationKind::NewGeneralNote),
        (214, 1..=12) => Some(AnnotationKind::Leader),
        (216, 0..=2) => Some(AnnotationKind::LinearDimension),
        (218, 0..=1) => Some(AnnotationKind::OrdinateDimension),
        (220, 0) => Some(AnnotationKind::PointDimension),
        (222, 0..=1) => Some(AnnotationKind::RadiusDimension),
        (228, 0..=3 | 5001..=9999) => Some(AnnotationKind::GeneralSymbol),
        (230, 0..=1) => Some(AnnotationKind::SectionedArea),
        _ => None,
    }
}

fn finite(record: &ParameterRecord, index: usize) -> bool {
    record.number(index).is_some()
}

fn exact_parameter_count(record: &ParameterRecord, expected: usize) -> bool {
    record.parameter_end() == expected
}

fn justification_valid(value: i64) -> bool {
    matches!(value, 0..=3)
}

fn fixed_or_variable_valid(value: i64) -> bool {
    matches!(value, 0..=1)
}

fn hexadecimal_byte(bytes: &[u8]) -> Option<u8> {
    let [high, low] = bytes else {
        return None;
    };
    let high: u8 = match *high {
        b'0'..=b'9' => high.checked_sub(b'0')?,
        b'A'..=b'F' => high.checked_sub(b'A')?.checked_add(10_u8)?,
        b'a'..=b'f' => high.checked_sub(b'a')?.checked_add(10_u8)?,
        _ => return None,
    };
    let low: u8 = match *low {
        b'0'..=b'9' => low.checked_sub(b'0')?,
        b'A'..=b'F' => low.checked_sub(b'A')?.checked_add(10_u8)?,
        b'a'..=b'f' => low.checked_sub(b'a')?.checked_add(10_u8)?,
        _ => return None,
    };
    high.checked_mul(16_u8)?.checked_add(low)
}

pub(crate) fn is_v5_general_note_null_string(
    record: &ParameterRecord,
    start: usize,
    text: &[u8],
    global_table: GlobalTable,
) -> bool {
    matches!(global_table, GlobalTable::V5_0)
        && record.integer(1) == Some(1)
        && record.integer(start) == Some(1)
        && text == b" "
}

fn general_note_text_valid_for_global_table(
    text: &[u8],
    font: i64,
    global_table: GlobalTable,
    is_v5_null_string: bool,
) -> bool {
    if font != 2001 {
        return true;
    }
    if matches!(global_table, GlobalTable::V4_0) {
        return false;
    }
    if is_v5_null_string {
        return true;
    }
    text.len().is_multiple_of(4)
        && text.chunks_exact(4).all(|character| {
            character
                .split_at_checked(2)
                .and_then(|(row, column)| hexadecimal_byte(row).zip(hexadecimal_byte(column)))
                .is_some_and(|(row, column)| {
                    (0x21..=0x7e).contains(&row) && (0x21..=0x7e).contains(&column)
                })
        })
}

fn general_note_valid_for_global_table(
    record: &ParameterRecord,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    global_table: GlobalTable,
    form: i64,
) -> bool {
    let parameter_end =
        crate::parameter::entity_primary_end_for_global_table(record, entries, global_table)
            .unwrap_or_else(|| record.parameter_end());
    if !general_note_suffix_structurally_valid(record, parameter_end) {
        return false;
    }
    let count = match record.counted(CountedList::after(1, 12), parameter_end) {
        DefaultTailCount::Held(count)
            if crate::profile::general_note_form_admitted(form)
                && general_note_string_count_valid(form, count) =>
        {
            count
        }
        _ => return false,
    };
    let Some(expected_end) = count
        .checked_mul(12_usize)
        .and_then(|span| span.checked_add(2_usize))
    else {
        return false;
    };
    parameter_end <= expected_end
        && (0..count).all(|index| {
            (|| -> Option<()> {
                let start: usize = index.checked_mul(12_usize)?.checked_add(2_usize)?;
                let text = record.string_or_empty(start.checked_add(11_usize)?)?;
                let declared = usize::try_from(record.integer(start)?).ok()?;
                if declared != text.len() {
                    return None;
                }
                for field in [start.checked_add(1_usize)?, start.checked_add(2_usize)?] {
                    if !record
                        .number_or(field, 0.0)
                        .is_some_and(|value| value.is_finite() && value >= 0.0)
                    {
                        return None;
                    }
                }
                let font = record.integer_or(start.checked_add(3_usize)?, 1)?;
                if !general_note_font_valid_for_global_table(font, entries, global_table)
                    || !general_note_text_valid_for_global_table(
                        text,
                        font,
                        global_table,
                        is_v5_general_note_null_string(record, start, text, global_table),
                    )
                {
                    return None;
                }
                record.number_or(start.checked_add(4_usize)?, std::f64::consts::FRAC_PI_2)?;
                record.number_or(start.checked_add(5_usize)?, 0.0)?;
                if !record
                    .integer_or(start.checked_add(6_usize)?, 0)
                    .is_some_and(mirror_flag_valid)
                    || !record
                        .integer_or(start.checked_add(7_usize)?, 0)
                        .is_some_and(vertical_text_flag_valid)
                {
                    return None;
                }
                for field in start.checked_add(8_usize)?..=start.checked_add(10_usize)? {
                    record.number_or(field, 0.0)?;
                }
                Some(())
            })()
            .is_some()
        })
}

fn general_note_suffix_structurally_valid(record: &ParameterRecord, primary_end: usize) -> bool {
    if record.tokens().len() == primary_end || record.parameter_end() == primary_end {
        return true;
    }
    let Some(first_count) = record
        .tokens()
        .get(primary_end)
        .and_then(|token| match &token.value {
            crate::parameter::TokenValue::Integer(value) => usize::try_from(*value).ok(),
            crate::parameter::TokenValue::Omitted
            | crate::parameter::TokenValue::Real(_)
            | crate::parameter::TokenValue::String(_)
            | crate::parameter::TokenValue::Unreadable(_) => None,
        })
    else {
        return false;
    };
    let Some(first_end) = primary_end
        .checked_add(1)
        .and_then(|end| end.checked_add(first_count))
    else {
        return false;
    };
    if first_end > record.tokens().len() {
        return false;
    }
    if first_end == record.tokens().len() {
        return true;
    }
    let Some(second_count) = record
        .tokens()
        .get(first_end)
        .and_then(|token| match &token.value {
            crate::parameter::TokenValue::Integer(value) => usize::try_from(*value).ok(),
            crate::parameter::TokenValue::Omitted
            | crate::parameter::TokenValue::Real(_)
            | crate::parameter::TokenValue::String(_)
            | crate::parameter::TokenValue::Unreadable(_) => None,
        })
    else {
        return false;
    };
    first_end
        .checked_add(1)
        .and_then(|end| end.checked_add(second_count))
        .is_some_and(|second_end| second_end == record.tokens().len())
}

fn general_note_string_count_valid(form: i64, count: usize) -> bool {
    let minimum = match form {
        0 | 6..=8 => 1,
        1..=4 => 2,
        5 => 3,
        100 => 4,
        101 => 8,
        102 => 9,
        105 => 12,
        _ => return false,
    };
    count >= minimum
}

fn new_general_note_valid(
    record: &ParameterRecord,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
) -> bool {
    let parameter_end = record.parameter_end();
    let count = match record.counted(CountedList::after(12, 20), parameter_end) {
        DefaultTailCount::Held(count) if count > 0 => count,
        _ => return false,
    };
    let Some(expected_end) = count
        .checked_mul(20_usize)
        .and_then(|span| span.checked_add(13_usize))
    else {
        return false;
    };
    parameter_end <= expected_end
        && (1..=2).all(|index| {
            record
                .number_or(index, 0.0)
                .is_some_and(|value| value.is_finite() && value >= 0.0)
        })
        && record.integer_or(3, 0).is_some_and(justification_valid)
        && (4..=11).all(|index| record.number_or(index, 0.0).is_some())
        && (0..count).all(|index| {
            (|| -> Option<()> {
                let start: usize = index.checked_mul(20_usize)?.checked_add(13_usize)?;
                let fixed = record.integer_or(start, 0);
                let width = record.number_or(start.checked_add(1_usize)?, 0.0)?;
                let height = record.number_or(start.checked_add(2_usize)?, 0.0)?;
                // PS-01: variable-width CSPACE has an explicit default of one;
                // fixed-width CSPACE uses the generic real default of zero.
                let spacing_default = if fixed == Some(1) { 1.0 } else { 0.0 };
                let spacing = record.number_or(start.checked_add(3_usize)?, spacing_default)?;
                let text = record.string_or_empty(start.checked_add(19_usize)?)?;
                // PS-01: Type 213 FONT has no explicit default; the generic
                // integer default is zero.
                let font_style = record.integer_or(start.checked_add(5_usize)?, 0)?;
                // PS-04: CHRSET has an entity-specific default of standard ASCII.
                let character_set = record.integer_or(start.checked_add(11_usize)?, 1)?;
                let fixed = fixed.filter(|&value| fixed_or_variable_valid(value))?;
                let spacing_valid = match fixed {
                    0 => spacing >= -width,
                    1 => spacing >= 0.0,
                    _ => false,
                };
                if !(width.is_finite()
                    && width > 0.0
                    && height.is_finite()
                    && height > 0.0
                    && spacing.is_finite()
                    && spacing_valid)
                {
                    return None;
                }
                record.number_or(start.checked_add(4_usize)?, 0.0)?;
                if !record
                    .number_or(start.checked_add(6_usize)?, 0.0)
                    .is_some_and(|value| {
                        value.is_finite() && (0.0..=std::f64::consts::TAU).contains(&value)
                    })
                {
                    return None;
                }
                record.string_or_empty(start.checked_add(7_usize)?)?;
                let declared =
                    usize::try_from(record.integer(start.checked_add(8_usize)?)?).ok()?;
                if declared != text.len() {
                    return None;
                }
                for field in [start.checked_add(9_usize)?, start.checked_add(10_usize)?] {
                    if !record
                        .number_or(field, 0.0)
                        .is_some_and(|value| value.is_finite() && value >= 0.0)
                    {
                        return None;
                    }
                }
                if !new_general_note_font_valid(font_style)
                    || !new_general_note_charset_valid(character_set, entries)
                {
                    return None;
                }
                record.number_or(start.checked_add(12_usize)?, std::f64::consts::FRAC_PI_2)?;
                record.number_or(start.checked_add(13_usize)?, 0.0)?;
                if !record
                    .integer_or(start.checked_add(14_usize)?, 0)
                    .is_some_and(mirror_flag_valid)
                    || !record
                        .integer_or(start.checked_add(15_usize)?, 0)
                        .is_some_and(vertical_text_flag_valid)
                {
                    return None;
                }
                for field in start.checked_add(16_usize)?..=start.checked_add(18_usize)? {
                    record.number_or(field, 0.0)?;
                }
                Some(())
            })()
            .is_some()
        })
}

fn leader_valid_for_global_table(
    entry: &DirectoryEntry,
    record: &ParameterRecord,
    global_table: GlobalTable,
) -> bool {
    let Some(count) = record
        .count_with_stride_at(1, 7, 2, record.parameter_end())
        .filter(|count| *count > 0)
    else {
        return false;
    };
    let dimensions_valid = record
        .number(2)
        .zip(record.number(3))
        .is_some_and(|(height, width)| {
            height.is_finite()
                && width.is_finite()
                && match global_table {
                    GlobalTable::V4_0 => matches!(entry.form, 1..=12),
                    _ => match entry.form {
                        4 => height == 0.0 && width == 0.0,
                        5 | 6 | 12 => height > 0.0 && height == width,
                        1..=3 | 7..=11 => height > 0.0 && width > 0.0,
                        _ => false,
                    },
                }
        });
    let Some(expected_end) = count
        .checked_mul(2_usize)
        .and_then(|span| span.checked_add(7_usize))
    else {
        return false;
    };
    let Some(last_coord) = expected_end.checked_sub(1_usize) else {
        return false;
    };
    exact_parameter_count(record, expected_end)
        && dimensions_valid
        && (4..=last_coord).all(|index| finite(record, index))
}

pub(crate) fn is_leader(entry: &DirectoryEntry) -> bool {
    entry.entity_type == 214 && matches!(entry.form, 1..=12)
}

pub(crate) fn is_witness_line(entry: &DirectoryEntry) -> bool {
    (entry.entity_type, entry.form) == (106, 40)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Child {
    Note,
    Leader,
    CenterLeader,
    Witness,
    Ordinate,
    Curve,
    Enclosure,
    Geometry,
}

#[derive(Clone, Copy)]
pub(crate) struct AnnotationLayout {
    pub(crate) note: usize,
    pub(crate) leaders: Option<(usize, usize)>,
    pub(crate) children: &'static [(usize, Child, bool)],
}

impl AnnotationLayout {
    pub(crate) fn child_at(self, target: Child, nth: usize) -> Option<usize> {
        self.children
            .iter()
            .filter(|&&(_, kind, _)| kind == target)
            .nth(nth)
            .map(|&(param, _, _)| param)
    }
}

#[derive(Clone, Copy)]
struct Children<'a> {
    record: &'a ParameterRecord,
    entries: &'a crate::directory::SeqIndex<&'a DirectoryEntry>,
    records: &'a BTreeMap<u32, &'a ParameterRecord>,
    global_table: GlobalTable,
}

impl<'a> Children<'a> {
    fn entry(&self, index: usize) -> Option<&'a DirectoryEntry> {
        self.entries
            .get(existing_pointer(self.record, index, self.entries)?)
            .copied()
    }

    fn record(&self, index: usize) -> Option<&'a ParameterRecord> {
        self.records
            .get(&existing_pointer(self.record, index, self.entries)?)
            .copied()
    }

    fn valid(&self, index: usize, child: Child) -> bool {
        let table = self.global_table;
        let Some(entry) = self.entry(index).filter(|entry| {
            entry.status.is_physically_dependent()
                && entry.status.use_flag(table) == Some(UseFlag::Annotation)
        }) else {
            return false;
        };
        let record = self.record(index);
        let note = || {
            crate::profile::general_note_form_admitted(entry.form)
                && record.is_some_and(|record| {
                    general_note_valid_for_global_table(record, self.entries, table, entry.form)
                })
        };
        let leader =
            || record.is_some_and(|record| leader_valid_for_global_table(entry, record, table));
        let witness = || is_witness_line(entry) && record.is_some_and(witness_valid);
        match child {
            Child::Note => entry.entity_type == 212 && note(),
            Child::Leader => is_leader(entry) && leader(),
            Child::CenterLeader => {
                entry.entity_type == 214
                    && (matches!(table, GlobalTable::V4_0) || entry.form == 4)
                    && leader()
            }
            Child::Witness => witness(),
            Child::Ordinate => witness() || (is_leader(entry) && leader()),
            Child::Curve => parameterized_curve_type(entry),
            Child::Enclosure => {
                dimension_enclosure_type_allowed(entry.entity_type, entry.form, table)
            }
            Child::Geometry => true,
        }
    }
}

fn general_symbol_note_valid(
    record: &ParameterRecord,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    form: i64,
    global_table: GlobalTable,
) -> bool {
    match record.integer(1) {
        Some(0) => form == 0 && !matches!(global_table, GlobalTable::V4_0),
        Some(_) => Children {
            record,
            entries,
            records,
            global_table,
        }
        .valid(1, Child::Note),
        None => false,
    }
}

pub(crate) fn dimension_enclosure_type_allowed(
    entity_type: i64,
    form: i64,
    global_table: GlobalTable,
) -> bool {
    matches!((entity_type, form), (100 | 102, 0))
        || (!matches!(global_table, GlobalTable::V4_0) && (entity_type, form) == (106, 63))
}

fn dimension_children_valid(
    parent: &DirectoryEntry,
    mut children: impl Iterator<Item = u32> + Clone,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
) -> bool {
    let Some(first_transform) = children
        .clone()
        .next()
        .and_then(|sequence| entries.get(sequence))
        .map(|entry| entry.transform)
    else {
        return false;
    };
    (parent.transform == 0 || first_transform == 0)
        && children.all(|sequence| {
            entries
                .get(sequence)
                .is_some_and(|entry| entry.transform == first_transform)
        })
}

fn witness_valid(record: &ParameterRecord) -> bool {
    let Some(count) = record
        .count_with_stride_at(2, 4, 2, record.parameter_end())
        .filter(|count| *count >= 3 && !count.is_multiple_of(2))
    else {
        return false;
    };
    let Some(expected_end) = count
        .checked_mul(2_usize)
        .and_then(|span| span.checked_add(4_usize))
    else {
        return false;
    };
    record.integer(1) == Some(1)
        && exact_parameter_count(record, expected_end)
        && (3..expected_end).all(|index| finite(record, index))
}

pub(crate) fn parameterized_curve_type(entry: &DirectoryEntry) -> bool {
    matches!(
        entry.entity_type,
        100 | 102 | 104 | 106 | 110 | 112 | 126 | 130 | 142
    )
}

pub(crate) const fn annotation_layout(entity_type: i64, form: i64) -> Option<AnnotationLayout> {
    use Child::{CenterLeader, Curve, Enclosure, Leader, Ordinate, Witness};
    const fn dim(children: &'static [(usize, Child, bool)]) -> AnnotationLayout {
        AnnotationLayout {
            note: 1,
            leaders: None,
            children,
        }
    }
    Some(match (entity_type, form) {
        (202, 0) => dim(&[
            (2, Witness, true),
            (3, Witness, true),
            (7, Leader, false),
            (8, Leader, false),
        ]),
        (204, 0) => dim(&[
            (2, Curve, false),
            (3, Curve, true),
            (4, Leader, false),
            (5, Leader, false),
            (6, Witness, true),
            (7, Witness, true),
        ]),
        (206, 0) => dim(&[(2, Leader, false), (3, Leader, true)]),
        (208, 0) => AnnotationLayout {
            note: 5,
            leaders: Some((6, 7)),
            children: &[],
        },
        (210, 0) => AnnotationLayout {
            note: 1,
            leaders: Some((2, 3)),
            children: &[],
        },
        (216, 0..=2) => dim(&[
            (2, Leader, false),
            (3, Leader, false),
            (4, Witness, true),
            (5, Witness, true),
        ]),
        (218, 0) => dim(&[(2, Ordinate, false)]),
        (218, 1) => dim(&[(2, Witness, false), (3, Leader, false)]),
        (220, 0) => dim(&[(2, Leader, false), (3, Enclosure, true)]),
        (222, 0) => dim(&[(2, Leader, false)]),
        (222, 1) => dim(&[(2, Leader, false), (5, CenterLeader, true)]),
        (228, 0..=3 | 5001..=9999) => AnnotationLayout {
            note: 1,
            leaders: None,
            children: &[],
        },
        _ => return None,
    })
}

fn dimension_valid(
    entry: &DirectoryEntry,
    record: &ParameterRecord,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    global_table: GlobalTable,
) -> bool {
    let children = Children {
        record,
        entries,
        records,
        global_table,
    };
    let fields_valid = match (entry.entity_type, entry.form) {
        (202, 0) => {
            exact_parameter_count(record, 9)
                && (4..=5).all(|index| finite(record, index))
                && record
                    .number(6)
                    .is_some_and(|value| value.is_finite() && value > 0.0)
        }
        (204, 0) => {
            let line = |index| {
                children
                    .entry(index)
                    .is_some_and(|curve| curve.entity_type == 110)
            };
            exact_parameter_count(record, 8) && !(line(2) && line(3))
        }
        (206, 0) => exact_parameter_count(record, 6) && (4..=5).all(|index| finite(record, index)),
        (216, 0..=2) => exact_parameter_count(record, 6),
        (218, 0) => exact_parameter_count(record, 3),
        (218, 1) => exact_parameter_count(record, 4),
        (220, 0) => {
            exact_parameter_count(record, 4)
                && children
                    .record(2)
                    .is_some_and(|leader| leader.integer(1) == Some(3))
        }
        (222, 0..=1) => {
            exact_parameter_count(record, if entry.form == 0 { 5 } else { 6 })
                && (3..=4).all(|index| finite(record, index))
        }
        _ => false,
    };
    let layout = annotation_layout(entry.entity_type, entry.form);
    let children_layout = layout.map_or(&[][..], |layout| layout.children);
    let note_index = layout.map_or(1, |layout| layout.note);
    let sequences = std::iter::once(note_index)
        .chain(children_layout.iter().map(|(index, ..)| *index))
        .filter_map(|index| existing_pointer(record, index, entries));
    fields_valid
        && children.valid(note_index, Child::Note)
        && children_layout.iter().all(|&(index, child, optional)| {
            (optional && record.integer(index) == Some(0)) || children.valid(index, child)
        })
        && dimension_children_valid(entry, sequences, entries)
}

fn flag_or_label_valid(
    entry: &DirectoryEntry,
    record: &ParameterRecord,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    global_table: GlobalTable,
) -> bool {
    let Some(layout) = annotation_layout(entry.entity_type, entry.form) else {
        return false;
    };
    let Some((count_index, leader_start)) = layout.leaders else {
        return false;
    };
    let note_index = layout.note;
    let children = Children {
        record,
        entries,
        records,
        global_table,
    };
    let count = record.count(count_index);
    let leaders_valid = count.is_some_and(|count| {
        leader_start.checked_add(count).is_some_and(|leader_end| {
            (leader_start..leader_end).all(|index| children.valid(index, Child::Leader))
        })
    });
    let shape_valid = if entry.entity_type == 208 {
        count.is_some_and(|count| {
            count
                .checked_add(7_usize)
                .is_some_and(|expected| exact_parameter_count(record, expected))
        }) && (1..=4).all(|index| finite(record, index))
            && children.record(note_index).is_some_and(|note| {
                note.count(1).is_some_and(|strings| {
                    (0..strings)
                        .try_fold(0_i64, |total, offset| {
                            let field = offset.checked_mul(12_usize)?.checked_add(2_usize)?;
                            total.checked_add(note.integer(field).unwrap_or_default())
                        })
                        .is_some_and(|total| total <= 10)
                })
            })
    } else {
        count.is_some_and(|count| {
            count > 0
                && count
                    .checked_add(3_usize)
                    .is_some_and(|expected| exact_parameter_count(record, expected))
        })
    };
    children.valid(note_index, Child::Note) && leaders_valid && shape_valid
}

fn general_symbol_valid(
    record: &ParameterRecord,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    form: i64,
    global_table: GlobalTable,
) -> bool {
    let note_valid = general_symbol_note_valid(record, entries, records, form, global_table);
    let Some(geometry_count) = record.count(2).filter(|count| *count > 0) else {
        return false;
    };
    let children = Children {
        record,
        entries,
        records,
        global_table,
    };
    let Some(leader_count_index) = geometry_count.checked_add(3_usize) else {
        return false;
    };
    let geometry_valid =
        (3..leader_count_index).all(|index| children.valid(index, Child::Geometry));
    let Some(leader_count) = record.count(leader_count_index) else {
        return false;
    };
    let Some(leader_start) = leader_count_index.checked_add(1_usize) else {
        return false;
    };
    let Some(expected_end) = leader_start.checked_add(leader_count) else {
        return false;
    };
    let leaders_valid =
        (leader_start..expected_end).all(|index| children.valid(index, Child::Leader));
    note_valid && geometry_valid && leaders_valid && exact_parameter_count(record, expected_end)
}

pub(crate) fn section_boundary_type(entry: &DirectoryEntry) -> bool {
    matches!(
        (entry.entity_type, entry.form),
        (100 | 102 | 112 | 126, 0) | (104, 1) | (106, 63)
    )
}

fn fill_pattern_valid_for_global_table(pattern: i64, global_table: GlobalTable) -> bool {
    if matches!(global_table, GlobalTable::V4_0) {
        return (0..=19).contains(&pattern);
    }
    matches!(
        pattern,
        0..=20 | 22 | 26 | 28..=29 | 32 | 34 | 36 | 38 | 40..=42 | 46 | 50 | 60
            | 70 | 72 | 80 | 82 | 84 | 86 | 90 | 92 | 94 | 110 | 124 | 134 | 136
            | 140 | 142 | 152 | 154 | 156..=159 | 172 | 174 | 178 | 210 | 220 | 224
            | 226 | 234 | 236 | 240 | 244 | 246 | 252 | 254 | 256 | 262 | 264..=266
            | 268
    )
}

fn zero_or_omitted(record: &ParameterRecord, index: usize) -> bool {
    match record.value(index) {
        None | Some(crate::parameter::TokenValue::Omitted) => true,
        _ => record.number(index) == Some(0.0),
    }
}

fn finite_or_omitted(record: &ParameterRecord, index: usize) -> bool {
    match record.value(index) {
        None | Some(crate::parameter::TokenValue::Omitted) => true,
        _ => finite(record, index),
    }
}

#[derive(Clone, Copy)]
struct SectionedAreaContext {
    global_table: GlobalTable,
    transform: Transform,
    length_factor: f64,
    resolution: f64,
}

fn sectioned_area_valid(
    index: &ModelIndex<'_>,
    record: &ParameterRecord,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    form: i64,
    context: SectionedAreaContext,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let SectionedAreaContext {
        global_table,
        transform,
        length_factor,
        resolution,
    } = context;
    if !matches!(form, 0 | 1) {
        return Ok(false);
    }
    let boundary_sequence = match record.integer(1) {
        Some(0) if form == 1 => Some(None),
        Some(_) => existing_pointer(record, 1, entries).map(Some),
        None => None,
    };
    let boundary_valid = boundary_sequence.is_some_and(|sequence| {
        sequence.is_none_or(|sequence| {
            entries
                .get(sequence)
                .copied()
                .is_some_and(section_boundary_type)
        })
    });
    let Some(island_count) = record.count(8) else {
        return Ok(false);
    };
    if form == 1 && island_count == 0 {
        return Ok(false);
    }
    let Some(expected_end) = island_count.checked_add(9_usize) else {
        return Ok(false);
    };
    let islands_valid = (9..expected_end).all(|index| {
        existing_pointer(record, index, entries).is_some_and(|sequence| {
            entries
                .get(sequence)
                .is_some_and(|entry| section_boundary_type(entry))
        })
    });
    let definition_sequences = boundary_sequence
        .into_iter()
        .flatten()
        .chain((9..expected_end).filter_map(|index| existing_pointer(record, index, entries)));
    let coplanarity_valid = if matches!(global_table, GlobalTable::V4_0) {
        true
    } else if let Some(pattern_plane) =
        sectioned_area_pattern_plane(record, transform, length_factor)
    {
        sectioned_area_curves_coplanar(index, definition_sequences, pattern_plane, resolution, ctx)?
    } else {
        false
    };
    let pattern = record
        .integer(2)
        .filter(|value| fill_pattern_valid_for_global_table(*value, global_table));
    let pattern_parameters_valid = pattern.is_some_and(|pattern| {
        if matches!(pattern, 0 | 19) || pattern > 19 {
            (3..=7).all(|index| zero_or_omitted(record, index))
        } else {
            finite_or_omitted(record, 3)
                && finite_or_omitted(record, 4)
                && finite(record, 5)
                && record
                    .number(6)
                    .is_some_and(|distance| distance.is_finite() && distance > 0.0)
                && finite_or_omitted(record, 7)
        }
    });
    Ok(boundary_valid
        && pattern_parameters_valid
        && islands_valid
        && coplanarity_valid
        && exact_parameter_count(record, expected_end))
}

pub(super) fn project(
    ir: &mut CadIr,
    directory: &[DirectoryEntry],
    parameters: &[ParameterRecord],
    global: &ProjectedGlobal,
    ctx: &DecodeContext<'_>,
    sink: &mut notes::Sink<'_>,
) -> Result<ProjectionOutcome, CodecError> {
    let records = crate::parameter::by_directory(parameters);
    let entries = crate::directory::seq_index(directory);
    let mut decoded = BTreeSet::new();
    let mut losses = Vec::new();
    let index = std::cell::LazyCell::new(|| ModelIndex::new_model_only(ir));

    for (entry, kind) in directory
        .iter()
        .filter_map(|entry| classify(entry.entity_type, entry.form).map(|kind| (entry, kind)))
    {
        let use_flag = entry.status.use_flag(global.global_table());
        let noncanonical_note_use_flag = kind == AnnotationKind::GeneralNote
            && use_flag.is_some_and(|flag| flag != UseFlag::Annotation);
        let use_flag_admitted = use_flag == Some(UseFlag::Annotation) || noncanonical_note_use_flag;
        let valid = records
            .get(&entry.sequence)
            .map(|record| -> Result<bool, CodecError> {
                let resolved_transform = match entry_transform(
                    entry,
                    &entries,
                    &records,
                    global.matrix_context(),
                    ctx,
                ) {
                    Ok(transform) => Some(transform),
                    Err(error) => {
                        error.non_resource()?;
                        None
                    }
                };
                let transform_valid = resolved_transform.is_some();
                Ok(use_flag_admitted
                    && transform_valid
                    && match kind {
                        AnnotationKind::AngularDimension
                        | AnnotationKind::CurveDimension
                        | AnnotationKind::DiameterDimension
                        | AnnotationKind::LinearDimension
                        | AnnotationKind::OrdinateDimension
                        | AnnotationKind::PointDimension
                        | AnnotationKind::RadiusDimension => dimension_valid(
                            entry,
                            record,
                            &entries,
                            &records,
                            global.global_table(),
                        ),
                        AnnotationKind::FlagNote | AnnotationKind::GeneralLabel => {
                            flag_or_label_valid(
                                entry,
                                record,
                                &entries,
                                &records,
                                global.global_table(),
                            )
                        }
                        AnnotationKind::GeneralNote => general_note_valid_for_global_table(
                            record,
                            &entries,
                            global.global_table(),
                            entry.form,
                        ),
                        AnnotationKind::NewGeneralNote => new_general_note_valid(record, &entries),
                        AnnotationKind::Leader => {
                            leader_valid_for_global_table(entry, record, global.global_table())
                        }
                        AnnotationKind::GeneralSymbol => general_symbol_valid(
                            record,
                            &entries,
                            &records,
                            entry.form,
                            global.global_table(),
                        ),
                        AnnotationKind::SectionedArea => {
                            if let Some(transform) = resolved_transform {
                                sectioned_area_valid(
                                    &index,
                                    record,
                                    &entries,
                                    entry.form,
                                    SectionedAreaContext {
                                        global_table: global.global_table(),
                                        transform,
                                        length_factor: global.length_factor_mm(),
                                        resolution: global.minimum_resolution_mm(),
                                    },
                                    ctx,
                                )?
                            } else {
                                false
                            }
                        }
                    })
            })
            .transpose()?
            .unwrap_or(false);
        if valid {
            if noncanonical_note_use_flag {
                super::push_attributed_loss(
                    &mut losses,
                    entry,
                    crate::loss::IgesLossCode::DirectoryMetadataNoncanonical,
                    format_args!(
                        "Directory D{} Type 212 entity-use flag is not annotation; general note retained",
                        entry.sequence
                    ),
                );
            }
            decoded.insert(entry.sequence);
        } else {
            let message = match kind {
                AnnotationKind::AngularDimension
                | AnnotationKind::CurveDimension
                | AnnotationKind::DiameterDimension
                | AnnotationKind::LinearDimension
                | AnnotationKind::OrdinateDimension
                | AnnotationKind::PointDimension
                | AnnotationKind::RadiusDimension => {
                    "dimension components, role types, transforms, or Directory status are invalid"
                }
                AnnotationKind::GeneralSymbol => {
                    "symbol note, defining geometry, or leader list is invalid"
                }
                AnnotationKind::SectionedArea => {
                    "section boundary, fill pattern, hatch geometry, or island list is invalid"
                }
                AnnotationKind::FlagNote
                | AnnotationKind::GeneralLabel
                | AnnotationKind::GeneralNote
                | AnnotationKind::NewGeneralNote
                | AnnotationKind::Leader => "text count, presentation metrics, encoding, placement, or Directory use flag is invalid",
            };
            super::push_entity_finding(&mut losses, entry, format_args!("{message}"));
        }
    }
    notes::project(&records, &entries, &decoded, sink, global, ctx, &mut losses)?;

    Ok(ProjectionOutcome { decoded, losses })
}

mod callouts;
mod frame;
pub(crate) mod notes;

#[cfg(test)]
mod tests;
