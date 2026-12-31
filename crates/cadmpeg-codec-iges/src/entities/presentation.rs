// SPDX-License-Identifier: Apache-2.0
//! Directory display attributes and color definitions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::geometry::ProjectionOutcome;
use super::properties::{attached_properties, attached_property, PropertyRead, PropertyValue};
use super::{mirror_flag_valid, push_attributed_loss, vertical_text_flag_valid};
use cadmpeg_ir::unknown::part::Cause;

use crate::directory::{
    negated_sequence, negated_target, negated_text_font, DirectoryEntry, Hierarchy, Subordinate,
    UseFlag,
};
use crate::global::{GlobalTable, ProjectedGlobal};
use crate::loss::IgesLossCode;
use crate::parameter::{ParameterRecord, TokenValue, TrailingPointerAnalysis};
use crate::profile::{color_definition_type, line_font_definition_type};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::graph::keyed_cycles;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::document::Model;
use cadmpeg_ir::ids::AppearanceId;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet, HashSet};

#[derive(Clone, Copy)]
struct TextFontDefinition {
    supersedes: Option<u32>,
}

pub(crate) fn standard_color(number: i64) -> Option<Color> {
    let (r, g, b) = match number {
        1 => (0.0, 0.0, 0.0),
        2 => (1.0, 0.0, 0.0),
        3 => (0.0, 1.0, 0.0),
        4 => (0.0, 0.0, 1.0),
        5 => (1.0, 1.0, 0.0),
        6 => (1.0, 0.0, 1.0),
        7 => (0.0, 1.0, 1.0),
        8 => (1.0, 1.0, 1.0),
        _ => return None,
    };
    Color::new(r, g, b, 1.0)
}

/// The decoded Definition Levels property whose sequence a level field states as
/// its negative.
fn definition_levels<'a>(
    level: i64,
    entries: &crate::directory::SeqIndex<&'a DirectoryEntry>,
    decoded: &BTreeSet<u32>,
) -> Option<&'a DirectoryEntry> {
    negated_target(level, entries).filter(|target| {
        target.entity_type == 406 && target.form == 1 && decoded.contains(&target.sequence)
    })
}

fn push_retained_presentation_loss(
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    entry: &DirectoryEntry,
    reason: &str,
) {
    losses.push(super::LossDomain::DisplayData.note(entry, format_args!("{reason}")));
}

fn require_display_record<'a>(
    records: &BTreeMap<u32, &'a ParameterRecord>,
    entry: &DirectoryEntry,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<&'a ParameterRecord> {
    let record = records.get(&entry.sequence).copied();
    if record.is_none() {
        push_retained_presentation_loss(losses, entry, "Parameter Data record is missing");
    }
    record
}

pub(super) fn general_note_font_valid_for_global_table(
    value: i64,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    global_table: GlobalTable,
) -> bool {
    let standard = match global_table {
        GlobalTable::V4_0 => {
            matches!(
                value,
                0 | 1 | 2 | 3 | 6 | 12 | 13 | 14 | 17 | 18 | 19 | 1001..=1003
            )
        }
        GlobalTable::V5_0 => matches!(
            value,
            0 | 1 | 2 | 3 | 6 | 12 | 13 | 14 | 17 | 18 | 19 | 1001..=1003 | 2001
        ),
        GlobalTable::Legacy | GlobalTable::V5Later => {
            matches!(
                value,
                0 | 1 | 2 | 3 | 6 | 12 | 13 | 14 | 17 | 18 | 19 | 1001..=1003 | 2001 | 3001
            )
        }
    };
    standard || negated_text_font(value, entries)
}

pub(super) fn new_general_note_font_valid(value: i64) -> bool {
    matches!(value, 1 | 2 | 3 | 6 | 12 | 13 | 14 | 17 | 18 | 19)
}

pub(super) fn new_general_note_charset_valid(
    value: i64,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
) -> bool {
    matches!(value, 1 | 1001 | 1002 | 1003 | 2001 | 3001) || negated_text_font(value, entries)
}

fn line_font_definition_directory_valid(entry: &DirectoryEntry, global_table: GlobalTable) -> bool {
    entry.status.subordinate() == Some(Subordinate::Independent)
        && entry.status.use_flag(global_table) == Some(UseFlag::Definition)
        && entry.line_font.is_none_or(|font| (1..=5).contains(&font))
}

fn text_template_directory_valid(entry: &DirectoryEntry, global_table: GlobalTable) -> bool {
    match global_table {
        GlobalTable::V4_0 | GlobalTable::V5_0 => {
            entry.status.subordinate() != Some(Subordinate::Independent)
                && entry.status.use_flag(global_table) == Some(UseFlag::Annotation)
                && entry.line_font.is_none_or(|value| value != 0)
        }
        GlobalTable::Legacy | GlobalTable::V5Later => {
            entry.status.subordinate() == Some(Subordinate::Independent)
                && entry.status.use_flag(global_table) == Some(UseFlag::Definition)
                && entry.structure == 0
                && entry.line_font.is_none_or(|value| value == 0)
                && entry.view.is_none_or(|value| value == 0)
                && entry.transform == 0
                && entry.label_display.is_none_or(|value| value == 0)
                && entry.line_weight.is_none_or(|value| value == 0)
                && entry.status.hierarchy() == Some(Hierarchy::GlobalTopDown)
        }
    }
}

fn directory_color_is_semantic(entry: &DirectoryEntry, global_table: GlobalTable) -> bool {
    !(matches!(global_table, GlobalTable::V4_0) && matches!(entry.entity_type, 124 | 406))
}

fn directory_line_weight_is_semantic(entry: &DirectoryEntry, global_table: GlobalTable) -> bool {
    !(matches!(global_table, GlobalTable::V4_0) && matches!(entry.entity_type, 124 | 314 | 406))
}

#[derive(Default)]
struct Colors(HashSet<AppearanceId>);

impl Colors {
    fn state(
        &mut self,
        model: &mut Model,
        id: &AppearanceId,
        name: Option<String>,
        color: Color,
        ctx: &DecodeContext<'_>,
    ) -> Result<(), CodecError> {
        if self.0.contains(id) {
            return Ok(());
        }
        ctx.charge_entities(1, "iges_geometry_presentation")?;
        self.0.insert(id.clone());
        model.appearances.push(Appearance {
            name,
            ..Appearance::of_color(id.clone(), "IGES color", color)
        });
        Ok(())
    }
}

fn text_font_definition(
    entry: &DirectoryEntry,
    record: &ParameterRecord,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    global_table: GlobalTable,
) -> Option<TextFontDefinition> {
    let parameter_end = record.parameter_end();
    let directory_valid = entry.status.subordinate() == Some(Subordinate::Independent)
        && entry.status.use_flag(global_table) == Some(UseFlag::Definition);
    if !directory_valid
        || record.integer(1).is_none_or(|value| value < 0)
        || record.string(2).is_none_or(<[u8]>::is_empty)
        || record.integer(4).is_none_or(|scale| scale <= 0)
    {
        return None;
    }
    let supersedes = match record.value(3) {
        None | Some(TokenValue::Omitted) => None,
        Some(TokenValue::Integer(value)) if *value >= 0 => None,
        Some(TokenValue::Integer(value)) => {
            negated_sequence(*value).filter(|_| negated_text_font(*value, entries))
        }
        Some(TokenValue::Real(_) | TokenValue::String(_) | TokenValue::Unreadable(_)) => {
            return None
        }
    };
    if record.integer(3).is_some_and(|value| value < 0) && supersedes.is_none() {
        return None;
    }
    let count = record.count(5).filter(|count| *count > 0)?;
    let mut cursor = 6;
    let mut character_codes = 0_u128;
    for _ in 0..count {
        let character_code = record
            .integer(cursor)
            .filter(|value| matches!(value, 0..=127))?;
        let mask = 1_u128.checked_shl(u32::try_from(character_code).ok()?)?;
        if character_codes & mask != 0 {
            return None;
        }
        character_codes |= mask;
        record.integer(cursor.checked_add(1)?)?;
        record.integer(cursor.checked_add(2)?)?;
        let motion_count = record.count(cursor.checked_add(3)?)?;
        cursor = cursor.checked_add(4)?;
        for _ in 0..motion_count {
            record
                .integer_or(cursor, 0)
                .filter(|value| matches!(value, 0..=1))?;
            record.integer(cursor.checked_add(1)?)?;
            record.integer(cursor.checked_add(2)?)?;
            cursor = cursor.checked_add(3)?;
        }
    }
    (cursor == parameter_end).then_some(TextFontDefinition { supersedes })
}

#[derive(Clone, Copy)]
pub(super) struct Earlier<'a> {
    pub(super) sequences: &'a super::geometry::SourceSequences,
    pub(super) admitted: &'a BTreeSet<u32>,
}

/// The appearance of the Directory color of each admitted Type 106 line
/// display that has one, by Directory sequence.
pub(super) type LineColors = BTreeMap<u32, AppearanceId>;

pub(super) fn project(
    ir: &mut CadIr,
    directory: &[DirectoryEntry],
    parameters: &[ParameterRecord],
    trailing_pointer_analysis: &BTreeMap<u32, TrailingPointerAnalysis>,
    global: &ProjectedGlobal,
    ctx: &DecodeContext<'_>,
    earlier: &Earlier<'_>,
) -> Result<(ProjectionOutcome, LineColors), CodecError> {
    let Earlier {
        sequences,
        admitted,
    } = *earlier;
    let records = crate::parameter::by_directory(parameters);
    let entries = crate::directory::seq_index(directory);
    let mut decoded = BTreeSet::new();
    let mut losses = Vec::new();
    let mut colors = Colors::default();
    let mut defined = BTreeMap::new();
    let mut text_fonts = BTreeMap::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 310 && entry.form == 0)
    {
        if let Some(font) = records
            .get(&entry.sequence)
            .copied()
            .and_then(|record| text_font_definition(entry, record, &entries, global.global_table()))
        {
            text_fonts.insert(entry.sequence, font);
        }
    }
    let superseded = text_fonts
        .iter()
        .map(|(&sequence, font)| (sequence, font.supersedes));
    let cyclic: BTreeSet<u32> = keyed_cycles(superseded).unordered().collect();

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 310 && entry.form == 0)
    {
        let target_valid = text_fonts.get(&entry.sequence).is_some_and(|font| {
            font.supersedes
                .is_none_or(|target| text_fonts.contains_key(&target))
        });
        if target_valid && !cyclic.contains(&entry.sequence) {
            decoded.insert(entry.sequence);
        } else {
            push_retained_presentation_loss(&mut losses, entry, "font header, superseded-font chain, character grammar, pen motions, or Directory fields are invalid");
        }
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 312 && matches!(entry.form, 0..=1))
    {
        let Some(record) = require_display_record(&records, entry, &mut losses) else {
            continue;
        };
        let parameter_end = record.parameter_end();
        let font = record.integer_or(3, 1);
        let font_valid = font.is_some_and(|font| {
            general_note_font_valid_for_global_table(font, &entries, global.global_table())
        });
        let directory_valid = text_template_directory_valid(entry, global.global_table());
        let fields_valid = parameter_end <= 11
            && (1..=2).all(|index| {
                record
                    .number_or(index, 0.0)
                    .is_some_and(|value| value.is_finite() && value >= 0.0)
            })
            && font_valid
            && record.number_or(4, std::f64::consts::FRAC_PI_2).is_some()
            && record.number_or(5, 0.0).is_some()
            && record.integer_or(6, 0).is_some_and(mirror_flag_valid)
            && record
                .integer_or(7, 0)
                .is_some_and(vertical_text_flag_valid)
            && (8..=10).all(|index| record.number_or(index, 0.0).is_some());
        if directory_valid && fields_valid {
            decoded.insert(entry.sequence);
        } else {
            push_retained_presentation_loss(&mut losses, entry, "text-template metrics, font, orientation, placement, or Directory fields are invalid");
        }
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 406 && entry.form == 1)
    {
        let Some(record) = require_display_record(&records, entry, &mut losses) else {
            continue;
        };
        let levels_valid = if let Some(count) = record.count(1).filter(|count| *count > 0) {
            let mut levels = BTreeSet::new();
            let mut valid = true;
            for index in 0..count {
                let Some(level) = 2_usize
                    .checked_add(index)
                    .and_then(|field| record.integer(field))
                    .filter(|level| *level >= 0)
                else {
                    valid = false;
                    break;
                };
                if !levels.insert(level) {
                    valid = false;
                    break;
                }
            }
            valid
        } else {
            false
        };
        if levels_valid {
            decoded.insert(entry.sequence);
        } else {
            push_retained_presentation_loss(
                &mut losses,
                entry,
                "definition-level count, value, or uniqueness is invalid",
            );
        }
    }

    for entry in directory
        .iter()
        .filter(|entry| line_font_definition_type(entry.entity_type, entry.form))
    {
        let Some(record) = require_display_record(&records, entry, &mut losses) else {
            continue;
        };
        if !line_font_definition_directory_valid(entry, global.global_table()) {
            push_retained_presentation_loss(
                &mut losses,
                entry,
                "line-font definition use flag or fallback pattern is invalid",
            );
            continue;
        }
        let valid = if entry.form == 1 {
            let template = super::pointer(record, 2);
            matches!(record.integer(1), Some(0 | 1))
                && template.is_some_and(|sequence| {
                    entries
                        .get(sequence)
                        .is_some_and(|target| target.entity_type == 308 && target.form == 0)
                })
                && record
                    .number(3)
                    .is_some_and(|value| value.is_finite() && value > 0.0)
                && record
                    .number(4)
                    .is_some_and(|value| value.is_finite() && value > 0.0)
        } else {
            let count = record.count(1).filter(|count| *count > 0);
            count.is_some_and(|count| {
                let expected_digits = count.div_ceil(4);
                let Some(limit) = line_font_first_digit_limit(count) else {
                    return false;
                };
                (0..count).all(|index| {
                    2_usize
                        .checked_add(index)
                        .and_then(|field| record.number(field))
                        .is_some_and(|value| value.is_finite() && value > 0.0)
                }) && 2_usize
                    .checked_add(count)
                    .and_then(|field| record.string(field))
                    .is_some_and(|pattern| {
                        pattern.len() == expected_digits
                            && pattern.iter().all(u8::is_ascii_hexdigit)
                            && u8::from_str_radix(
                                std::str::from_utf8(&pattern[..1]).unwrap_or_default(),
                                16,
                            )
                            .is_ok_and(|first| first < limit)
                    })
            })
        };
        if valid {
            decoded.insert(entry.sequence);
        } else {
            push_retained_presentation_loss(
                &mut losses,
                entry,
                "line-font definition parameters are invalid",
            );
        }
    }

    for entry in directory
        .iter()
        .filter(|entry| color_definition_type(entry.entity_type, entry.form))
    {
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_domain_loss(
                &mut losses,
                entry,
                super::LossDomain::DisplayData,
                Cause::Unreadable,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let components = [1, 2, 3].map(|index| {
            record
                .number(index)
                .filter(|value| (0.0..=100.0).contains(value))
        });
        let [Some(red), Some(green), Some(blue)] = components else {
            super::push_domain_loss(
                &mut losses,
                entry,
                super::LossDomain::DisplayData,
                Cause::Unreadable,
                format_args!("RGB percentage is outside 0 through 100"),
            );
            continue;
        };
        let name = match record.value(4) {
            None | Some(crate::parameter::TokenValue::Omitted) => None,
            Some(crate::parameter::TokenValue::String(_)) => match record.string(4) {
                Some(bytes) => std::str::from_utf8(bytes).ok().map(str::to_owned),
                None => None,
            },
            Some(crate::parameter::TokenValue::Integer(0))
                if matches!(global.global_table(), GlobalTable::V4_0) =>
            {
                None
            }
            Some(crate::parameter::TokenValue::Unreadable(
                crate::parameter::ParameterDefect::HollerithCountZero,
            )) => None,
            Some(
                crate::parameter::TokenValue::Integer(_)
                | crate::parameter::TokenValue::Real(_)
                | crate::parameter::TokenValue::Unreadable(_),
            ) => {
                super::push_domain_loss(
                    &mut losses,
                    entry,
                    super::LossDomain::DisplayData,
                    Cause::Unreadable,
                    format_args!("optional color name is not a string"),
                );
                continue;
            }
        };
        let (Some(subordinate), Some(use_flag)) = (
            entry.status.subordinate(),
            entry.status.use_flag(global.global_table()),
        ) else {
            super::push_domain_loss(
                &mut losses,
                entry,
                super::LossDomain::DisplayData,
                Cause::Unreadable,
                format_args!("color definition Directory fields are invalid"),
            );
            continue;
        };
        if !entry.color.is_none_or(|color| matches!(color, 0..=8)) {
            super::push_domain_loss(
                &mut losses,
                entry,
                super::LossDomain::DisplayData,
                Cause::Unreadable,
                format_args!("color definition Directory fields are invalid"),
            );
            continue;
        }
        if subordinate != Subordinate::Independent || use_flag != UseFlag::Definition {
            push_attributed_loss(
                &mut losses,
                entry,
                IgesLossCode::DirectoryMetadataNoncanonical,
                format_args!(
                    "Directory D{} Type 314 status is not independent definition; color retained",
                    entry.sequence
                ),
            );
        }
        let color = Color::new(red / 100.0, green / 100.0, blue / 100.0, 1.0);
        let Some(color) = color else {
            super::push_domain_loss(
                &mut losses,
                entry,
                super::LossDomain::DisplayData,
                Cause::Unreadable,
                format_args!("color definition components are outside [0, 100]"),
            );
            continue;
        };
        defined.insert(entry.sequence, color);
        colors.state(
            &mut ir.model,
            &crate::ids::appearance_color(&crate::ids::Stem::directory(entry.sequence)),
            name,
            color,
            ctx,
        )?;
        decoded.insert(entry.sequence);
    }

    let resolve_color = |value: i64| -> Option<Color> {
        match value.cmp(&0) {
            std::cmp::Ordering::Greater => standard_color(value),
            std::cmp::Ordering::Less => {
                let entry = negated_target(value, &entries)?;
                if !color_definition_type(entry.entity_type, entry.form) {
                    return None;
                }
                defined.get(&entry.sequence).copied()
            }
            std::cmp::Ordering::Equal => None,
        }
    };
    let resolve = |value: i64| -> Result<Option<(AppearanceId, Color)>, CodecError> {
        let Some(color) = resolve_color(value) else {
            return Ok(None);
        };
        let id = if value > 0 {
            crate::ids::appearance_standard(&crate::ids::Stem::number(value))
        } else {
            let Some(sequence) = negated_sequence(value) else {
                return Ok(None);
            };
            crate::ids::appearance_color(&crate::ids::Stem::directory(sequence))
        };
        Ok(Some((id, color)))
    };

    for entry in directory.iter().filter(|entry| {
        entry.color.is_none_or(|value| value != 0)
            && directory_color_is_semantic(entry, global.global_table())
    }) {
        if entry
            .color
            .is_some_and(|number| resolve_color(number).is_none())
        {
            push_retained_presentation_loss(
                &mut losses,
                entry,
                "Directory color number or definition pointer is invalid",
            );
        }
    }
    for (entry, level) in directory.iter().filter_map(|entry| {
        entry
            .level
            .filter(|level| *level < 0)
            .map(|level| (entry, level))
    }) {
        if definition_levels(level, &entries, &decoded).is_none() {
            push_retained_presentation_loss(
                &mut losses,
                entry,
                "negative Directory level does not reference a decoded Definition Levels property",
            );
        }
    }
    for entry in directory.iter().filter(|entry| {
        entry.line_weight.is_none_or(|value| value != 0)
            && directory_line_weight_is_semantic(entry, global.global_table())
    }) {
        if entry
            .line_weight
            .is_some_and(|number| !global.line_weight_number_is_valid(number))
        {
            push_retained_presentation_loss(
                &mut losses,
                entry,
                "line-weight number is outside the Global gradation range",
            );
        }
    }

    let bodies = ir.geometry.bodies.iter().map(|body| {
        let target = AppearanceTarget::Body(body.id.clone());
        (sequences.body(&body.id), crate::ids::Word::Body, target)
    });
    let faces = ir.geometry.faces.iter().map(|face| {
        let target = AppearanceTarget::Face(face.id.clone());
        (sequences.face(&face.id), crate::ids::Word::Face, target)
    });
    for (sequence, word, target) in bodies.chain(faces) {
        let Some((sequence, color_number)) =
            sequence.and_then(|sequence| Some((sequence, entries.get(sequence)?.color?)))
        else {
            continue;
        };
        let Some((appearance, color)) = resolve(color_number)? else {
            continue;
        };
        colors.state(&mut ir.model, &appearance, None, color, ctx)?;
        ctx.charge_entities(1, "iges_geometry_presentation")?;
        ir.model.appearance_bindings.push(AppearanceBinding::new(
            crate::ids::appearance_binding(&crate::ids::Stem::word_directory(word, sequence)),
            target,
            appearance,
        ));
    }
    for body in &mut ir.geometry.bodies {
        let Some(sequence) = sequences.body(&body.id) else {
            continue;
        };
        body.visible = entries.get(sequence).map(|entry| entry.status.is_visible());
        match attached_property(
            attached_properties(trailing_pointer_analysis, sequence),
            15,
            &entries,
            &records,
        ) {
            PropertyRead::Conflicting => {
                if let Some(entry) = entries.get(sequence) {
                    push_attributed_loss(
                        &mut losses,
                        entry,
                        IgesLossCode::BodyNameAmbiguous,
                        format_args!(
                            "IGES body owner D{sequence} has conflicting valid Type 406 Form 15 names"
                        ),
                    );
                }
            }
            PropertyRead::Value {
                value: PropertyValue::Name(name),
                ..
            } => body.name = Some(String::from_utf8_lossy(name).into_owned()),
            _ => {}
        }
    }
    for face in &mut ir.geometry.faces {
        let Some((sequence, entry)) = sequences
            .face(&face.id)
            .and_then(|sequence| Some((sequence, entries.get(sequence)?)))
            .filter(|(_, entry)| entry.entity_type == 510)
        else {
            continue;
        };
        match attached_property(
            attached_properties(trailing_pointer_analysis, sequence),
            15,
            &entries,
            &records,
        ) {
            PropertyRead::Conflicting => push_attributed_loss(
                &mut losses,
                entry,
                IgesLossCode::FaceNameAmbiguous,
                format_args!("IGES face D{sequence} has conflicting valid Type 406 Form 15 names"),
            ),
            PropertyRead::Value {
                value: PropertyValue::Name(name),
                ..
            } => face.name = Some(String::from_utf8_lossy(name).into_owned()),
            _ => {}
        }
    }

    let mut line_colors = LineColors::new();
    for entry in directory.iter().filter(|entry| {
        entry.entity_type == 106
            && super::copious::presentation_form(entry.form)
            && admitted.contains(&entry.sequence)
    }) {
        if let Some((id, color)) = entry.color.map(resolve).transpose()?.flatten() {
            colors.state(&mut ir.model, &id, None, color, ctx)?;
            line_colors.insert(entry.sequence, id);
        }
    }
    carriers::state(
        ir,
        &carriers::Sources {
            entries: &entries,
            records: &records,
            decoded: &decoded,
            admitted,
            sequences,
        },
        &resolve,
        &mut colors,
        ctx,
        &mut losses,
    )?;

    Ok((ProjectionOutcome { decoded, losses }, line_colors))
}

pub(super) mod carriers;
#[cfg(test)]
mod tests;

fn line_font_first_digit_limit(count: usize) -> Option<u8> {
    if count == 0 {
        return None;
    }
    let rem = count % 4;
    let bits = if rem == 0 {
        4_u32
    } else {
        u32::try_from(rem).ok()?
    };
    1_u8.checked_shl(bits)
}
