// SPDX-License-Identifier: Apache-2.0
//! Bounded identities from datum-tag and datum-definition array rows.

use super::pmi_framing::unique_field;
use crate::psb::{annotation_array, compact, expect, ArrayHeader};
use cadmpeg_core::bytes::find_iter;
use cadmpeg_core::decode::{BoundedCount, DecodeContext, View};
use cadmpeg_core::CodecError;

const GTOL_DATUM_ARRAY: &[u8] = b"\xe0\x00gtol_datum_def_xar\0";
const SET_DATUM_TAG_ARRAY: &[u8] = b"\xe0\x00set_datum_tag_xar\0";
const TAG_ARRAY_NEXT_FIELD: &[u8] = b"\xe0\x00drf_data_xar\0";
const DATUM_TYPE_FIELD: &[u8] = b"\xe0\x01datum_type\0";
const DATUM_ID_FIELD: &[u8] = b"\xe0\x01datum_id\0";
const FEATURE_ID_FIELD: &[u8] = b"\xe0\x01feat_id\0";
const GTOL_ID_FIELD: &[u8] = b"\xe0\x01gtol_id\0";
const DATUM_TAG_PROTOTYPE: &[u8] = b"\xe3\xe0\x09attributes\0";
const DATUM_DEFINITION_ID_FIELD: &[u8] = b"\xe0\x01dtm_def_id\0";
const SLAVE_INFO_FIELD: &[u8] = b"\xe0\x00p_sld_info\0";
const COSMETIC_FIELD: &[u8] = b"\xe0\x00p_cosm\0";
const GENERAL_INFO_FIELD: &[u8] = b"\xe0\x00gen_info\0";
const TEXT_FIELD: &[u8] = b"\xe0\x00p_text\0";
const ADDITIONAL_TEXT_FIELD: &[u8] = b"\xe0\x00p_addl_text\0";
const ATTACHMENT_FIELD: &[u8] = b"\xe0\x00p_attach\0";
const DATUM_TAG_NAME_FIELD: &[u8] = b"\xe0\x0ap_datum_tag_name\0";
const LEADER_FIELD: &[u8] = b"\xe0\x00p_ldr\0";
const NOTE_ATTACHMENT_FIELD: &[u8] = b"\xe0\x00note_att\0";
const ATTACHMENT_OFFSETS_FIELD: &[u8] = b"\xe0\x00att_offsets\0";
const TYPE_FIELD: &[u8] = b"\xe0\x01type\0";
const ATTACHMENT_ID_FIELD: &[u8] = b"\xe0\x01attach_id\0";
const POSITIONAL_SLAVE_INFO: &[u8] = b"\xe3\x80\xdb";
const POSITIONAL_TEXT_VALUE: &[u8] = b"\xe3\x3e\x12";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DatumTagIdentity {
    pub(crate) source_offset: usize,
    pub(crate) definition_id: Option<u32>,
    pub(crate) definition_slot: Option<u32>,
    pub(crate) identification: String,
    pub(crate) attachment: Option<DatumAttachment>,
    pub(crate) additional_text: Option<(String, usize)>,
    pub(crate) unread_additional_text: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DatumTagOutcome {
    AbsentOrEmpty,
    Decoded {
        tags: Vec<DatumTagIdentity>,
        unresolved_populated_slots: usize,
        unparsed_label_slots: usize,
    },
    Unresolved {
        populated_slots: Option<usize>,
    },
}

impl DatumTagOutcome {
    pub(crate) fn label_roster_complete(&self) -> bool {
        match self {
            Self::AbsentOrEmpty => true,
            Self::Decoded {
                unparsed_label_slots,
                ..
            } => *unparsed_label_slots == 0,
            Self::Unresolved {
                populated_slots: Some(0),
            } => true,
            Self::Unresolved { .. } => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DatumAttachment {
    pub(crate) reference_type: u32,
    pub(crate) id: u32,
}

pub(crate) fn datum_tags(
    ctx: &DecodeContext<'_>,
    section: View<'_>,
) -> Result<DatumTagOutcome, CodecError> {
    let mut tag_fields = find_iter(section.window(), SET_DATUM_TAG_ARRAY);
    let Some(tag_array) = tag_fields.next() else {
        return Ok(DatumTagOutcome::AbsentOrEmpty);
    };
    if tag_fields.next().is_some() {
        return Ok(DatumTagOutcome::Unresolved {
            populated_slots: None,
        });
    }
    let Some(tag_array) = section.start().checked_add(tag_array) else {
        return Ok(DatumTagOutcome::Unresolved {
            populated_slots: None,
        });
    };
    let Some(tag_array_end) =
        unique_field(section, TAG_ARRAY_NEXT_FIELD).filter(|offset| *offset > tag_array)
    else {
        return Ok(DatumTagOutcome::Unresolved {
            populated_slots: None,
        });
    };
    let Some((array, header, leading_nulls)) =
        array_at(section, tag_array, SET_DATUM_TAG_ARRAY, tag_array_end)
    else {
        return Ok(DatumTagOutcome::Unresolved {
            populated_slots: None,
        });
    };
    let Some(populated_slots) = header.count.get().checked_sub(leading_nulls) else {
        return Ok(DatumTagOutcome::Unresolved {
            populated_slots: None,
        });
    };
    let Ok(populated_slots_u64) = u64::try_from(populated_slots) else {
        return Ok(DatumTagOutcome::Unresolved {
            populated_slots: Some(populated_slots),
        });
    };
    let Some(populated_slots) = array.counted(populated_slots_u64, 1).map(BoundedCount::get) else {
        return Ok(DatumTagOutcome::Unresolved {
            populated_slots: Some(populated_slots),
        });
    };
    if populated_slots == 0 {
        return Ok(DatumTagOutcome::AbsentOrEmpty);
    }

    let first_row = array.position();
    let Some(row_end) = first_row_end(array, first_row, header.class) else {
        return Ok(DatumTagOutcome::Unresolved {
            populated_slots: Some(populated_slots),
        });
    };
    let Some(row) = array.child(first_row, row_end) else {
        return Ok(DatumTagOutcome::Unresolved {
            populated_slots: Some(populated_slots),
        });
    };
    let Some(first_tag) = first_datum_tag(row, header.class) else {
        return Ok(DatumTagOutcome::Unresolved {
            populated_slots: Some(populated_slots),
        });
    };
    let definition_array =
        unique_field(section, GTOL_DATUM_ARRAY).filter(|offset| *offset < tag_array);
    let first_definition_slot =
        definition_array.and_then(|field| first_datum_slot(section, field, tag_array));
    let first_attachment =
        definition_array.and_then(|field| leader_attachment(section, field, tag_array));
    let later_definitions = definition_array.and_then(|field| {
        let slot = first_datum_slot(section, field, tag_array)?;
        later_definition_attachments(section, field, tag_array, slot)
    });
    let placeholder = DatumTagIdentity {
        source_offset: 0,
        definition_id: None,
        definition_slot: None,
        identification: String::new(),
        attachment: None,
        additional_text: None,
        unread_additional_text: false,
    };
    let mut tags = ctx.alloc_filled(populated_slots, placeholder, "creo datum tag rows")?;
    let Some(first) = tags.first_mut() else {
        return Ok(DatumTagOutcome::AbsentOrEmpty);
    };
    *first = DatumTagIdentity {
        source_offset: first_tag.source_offset,
        definition_id: first_tag.definition_id,
        definition_slot: None,
        identification: first_tag.identification,
        attachment: None,
        additional_text: first_tag.additional_text,
        unread_additional_text: first_tag.unread_additional_text,
    };

    let remaining_slots = populated_slots
        .checked_sub(1)
        .ok_or_else(|| CodecError::malformed("invalid Creo datum slot count"))?;
    let later = if remaining_slots == 0 {
        TagRows {
            parsed: 0,
            unread: 0,
        }
    } else {
        positional_tag_rows(
            array,
            row_end,
            tag_array_end,
            remaining_slots,
            tags.get_mut(1..).unwrap_or_default(),
        )
    };
    tags.truncate(
        later
            .parsed
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("Creo datum row count overflow"))?,
    );
    for tag in &mut tags {
        let Some(definition_id) = tag.definition_id else {
            continue;
        };
        if Some(definition_id) == first_definition_slot {
            tag.definition_slot = first_definition_slot;
            tag.attachment = first_attachment;
        } else if let Some((slot, attachment)) = later_definitions
            .as_ref()
            .and_then(|definitions| definitions.iter().find(|(slot, _)| *slot == definition_id))
        {
            tag.definition_slot = Some(*slot);
            tag.attachment = *attachment;
        }
    }
    let unparsed_label_slots = later.unread;
    let unresolved_populated_slots = tags
        .iter()
        .filter(|tag| tag.definition_slot.is_none())
        .count()
        .checked_add(unparsed_label_slots)
        .ok_or_else(|| CodecError::malformed("Creo unresolved datum count overflow"))?;
    Ok(DatumTagOutcome::Decoded {
        tags,
        unresolved_populated_slots,
        unparsed_label_slots,
    })
}

struct DatumTagPrototype {
    source_offset: usize,
    definition_id: Option<u32>,
    identification: String,
    additional_text: Option<(String, usize)>,
    unread_additional_text: bool,
}

enum NullableCompact {
    Null,
    Value(u32),
}

struct PositionalTag {
    opener: usize,
    definition_id: u32,
}

struct TagRows {
    parsed: usize,
    unread: usize,
}

fn first_datum_slot(section: View<'_>, field: usize, bound: usize) -> Option<u32> {
    let (array, header, leading_nulls) = array_at(section, field, GTOL_DATUM_ARRAY, bound)?;
    (leading_nulls < header.count.get()).then_some(())?;
    let row_end = first_row_end(array, array.position(), header.class)?;
    let mut row = array.child(array.position(), row_end)?;
    expect(&mut row, &[0xe3])?;
    expect(&mut row, DATUM_TYPE_FIELD)?;
    (compact(&mut row)? == 1).then_some(u32::try_from(leading_nulls).ok()?)
}

fn first_datum_tag(mut row: View<'_>, class_id: u32) -> Option<DatumTagPrototype> {
    if !row.unread().starts_with(DATUM_TAG_PROTOTYPE) {
        return None;
    }

    expect(&mut row, DATUM_TAG_PROTOTYPE)?;
    (compact(&mut row)? == 1).then_some(())?;
    expect(&mut row, DATUM_DEFINITION_ID_FIELD)?;
    let definition_id = match nullable_compact(&mut row)? {
        NullableCompact::Null => None,
        NullableCompact::Value(value) => Some(value),
    };
    expect(&mut row, SLAVE_INFO_FIELD)?;
    expect(&mut row, &[0xe3])?;

    let p_cosm = find_from(row, COSMETIC_FIELD, row.position())?;
    let gen_info = find_from(
        row,
        GENERAL_INFO_FIELD,
        p_cosm.checked_add(COSMETIC_FIELD.len())?,
    )?;
    let text = find_from(
        row,
        TEXT_FIELD,
        gen_info.checked_add(GENERAL_INFO_FIELD.len())?,
    )?;
    let additional_text = find_from(
        row,
        ADDITIONAL_TEXT_FIELD,
        text.checked_add(TEXT_FIELD.len())?,
    )?;
    let attachment = find_from(
        row,
        ATTACHMENT_FIELD,
        additional_text.checked_add(ADDITIONAL_TEXT_FIELD.len())?,
    )?;
    let additional_start = additional_text.checked_add(ADDITIONAL_TEXT_FIELD.len())?;
    let additional_text = row
        .child(additional_start, attachment)
        .and_then(additional_text_value);
    let unread_additional_text = additional_text.is_none();
    let additional_text = additional_text
        .filter(|text| !text.is_empty())
        .map(|text| (text, additional_start));
    row.seek(attachment.checked_add(ATTACHMENT_FIELD.len())?)?;
    if row.unread().first() == Some(&0xf1) {
        row.skip(1)?;
    }
    expect(&mut row, &[0xe1])?;
    let source_offset = row.position();
    expect(&mut row, DATUM_TAG_NAME_FIELD)?;
    let label_length = row.unread().iter().position(|byte| *byte == 0)?;
    let identification = std::str::from_utf8(row.take(label_length)?)
        .ok()?
        .to_owned();
    if identification.is_empty() {
        return None;
    }
    expect(&mut row, &[0])?;
    expect(&mut row, &[0xf1, 0xf7])?;
    (compact(&mut row)? == class_id).then_some(())?;
    if !row.is_empty() {
        return None;
    }

    Some(DatumTagPrototype {
        source_offset,
        definition_id,
        identification,
        additional_text,
        unread_additional_text,
    })
}

fn additional_text_value(mut view: View<'_>) -> Option<String> {
    if view.unread().first() == Some(&0xf1) {
        view.skip(1)?;
    }
    expect(&mut view, &[0xe3])?;
    class_reference(&mut view)?;
    expect(&mut view, b"\x3e\x12")?;
    let length = view.unread().iter().position(|byte| *byte == 0)?;
    let text = std::str::from_utf8(view.take(length)?).ok()?;
    Some(text.to_owned())
}

fn array_at<'a>(
    section: View<'a>,
    field: usize,
    name: &[u8],
    bound: usize,
) -> Option<(View<'a>, ArrayHeader, usize)> {
    let mut view = section.child(field, bound)?;
    view.seek(field.checked_add(name.len())?)?;
    let (header, leading_nulls) = annotation_array(&mut view)?;
    Some((view, header, leading_nulls))
}

fn first_row_end(view: View<'_>, prototype: usize, class_id: u32) -> Option<usize> {
    let mut marker = [0xf1, 0xf7, 0, 0];
    let class_length = write_compact(class_id, marker.get_mut(2..)?)?;
    let marker_length = class_length.checked_add(2)?;
    let close = find_from(view, marker.get(..marker_length)?, prototype)?;
    close.checked_add(marker_length)
}

fn leader_attachment(
    section: View<'_>,
    datum_array: usize,
    tag_array: usize,
) -> Option<DatumAttachment> {
    let (array, header, leading_nulls) =
        array_at(section, datum_array, GTOL_DATUM_ARRAY, tag_array)?;
    (leading_nulls < header.count.get()).then_some(())?;
    let row_end = first_row_end(array, array.position(), header.class)?;
    let mut row = array.child(array.position(), row_end)?;
    expect(&mut row, &[0xe3])?;
    expect(&mut row, DATUM_TYPE_FIELD)?;
    (compact(&mut row)? == 1).then_some(())?;
    expect(&mut row, DATUM_ID_FIELD)?;
    nullable_compact(&mut row)?;
    expect(&mut row, FEATURE_ID_FIELD)?;
    nullable_compact(&mut row)?;
    expect(&mut row, GTOL_ID_FIELD)?;
    nullable_compact(&mut row)?;
    expect(&mut row, LEADER_FIELD)?;
    expect(&mut row, &[0xe3])?;
    if row.unread().first() == Some(&0xf7) {
        class_reference(&mut row)?;
        compact(&mut row)?;
        return positional_attachment(&mut row);
    }

    let note_attachment = find_from(row, NOTE_ATTACHMENT_FIELD, row.position())?;
    row.seek(note_attachment.checked_add(NOTE_ATTACHMENT_FIELD.len())?)?;
    if !row.unread().starts_with(b"\xe3\xe0") {
        return positional_attachment(&mut row);
    }
    let offsets = find_from(row, ATTACHMENT_OFFSETS_FIELD, row.position())?;
    let mut note = row.child(row.position(), offsets)?;
    expect(&mut note, &[0xe3])?;
    expect(&mut note, TYPE_FIELD)?;
    let reference_type = compact(&mut note)?;
    expect(&mut note, ATTACHMENT_ID_FIELD)?;
    let id = compact(&mut note)?;
    note.is_empty()
        .then_some(DatumAttachment { reference_type, id })
}

fn positional_attachment(row: &mut View<'_>) -> Option<DatumAttachment> {
    expect(row, &[0xe3])?;
    if row.unread().first() == Some(&0xf0) {
        row.skip(1)?;
    }
    if row.unread().first() == Some(&0xf7) {
        row.skip(1)?;
        compact(row)?;
    }
    Some(DatumAttachment {
        reference_type: compact(row)?,
        id: compact(row)?,
    })
}

fn later_definition_attachments(
    section: View<'_>,
    datum_array: usize,
    tag_array: usize,
    prototype_slot: u32,
) -> Option<Vec<(u32, Option<DatumAttachment>)>> {
    let (array, header, leading_nulls) =
        array_at(section, datum_array, GTOL_DATUM_ARRAY, tag_array)?;
    (leading_nulls < header.count.get()).then_some(())?;
    let row_start = first_row_end(array, array.position(), header.class)?;
    let lane = array.child(row_start, tag_array)?;
    let mut rows = Vec::new();
    let mut slot = prototype_slot;
    for offset in find_iter(lane.window(), &[0xe3]) {
        let Some(mut row) = array.child(row_start.checked_add(offset)?, tag_array) else {
            continue;
        };
        let row_prefix = (|| {
            expect(&mut row, &[0xe3])?;
            class_reference(&mut row)?;
            (compact(&mut row)? == 1).then_some(())?;
            for _ in 0..3 {
                matches!(nullable_compact(&mut row)?, NullableCompact::Null).then_some(())?;
            }
            expect(&mut row, &[0xe3])
        })();
        if row_prefix.is_some() {
            let empty = empty_slots_before(lane, row_start.checked_add(offset)?);
            slot = slot
                .checked_add(u32::try_from(empty).ok()?)?
                .checked_add(1)?;
            let leader = compact(&mut row).and_then(|_| positional_attachment(&mut row));
            rows.push((slot, leader));
        }
    }
    let trailing = u32::try_from(empty_slots_before(lane, tag_array)).ok()?;
    (slot.checked_add(trailing)?.checked_add(1)? == u32::try_from(header.count.get()).ok()?)
        .then_some(rows)
}

fn positional_tag_rows(
    array: View<'_>,
    start: usize,
    end: usize,
    expected_rows: usize,
    output: &mut [DatumTagIdentity],
) -> TagRows {
    let refused = || TagRows {
        parsed: 0,
        unread: expected_rows,
    };
    let Some(bounded) = array.child(start, end) else {
        return refused();
    };
    let Some(row_count) = u64::try_from(expected_rows)
        .ok()
        .and_then(|count| bounded.counted(count, 1))
        .map(BoundedCount::get)
    else {
        return refused();
    };
    let actual_leaders = find_iter(bounded.window(), POSITIONAL_SLAVE_INFO).count();
    let mut filled = empty_slots_before(bounded, end);
    for offset in find_iter(bounded.window(), POSITIONAL_SLAVE_INFO) {
        let Some(leader) = start.checked_add(offset) else {
            return refused();
        };
        let empty = positional_tag(bounded, leader)
            .map_or(0, |tag| empty_slots_before(bounded, tag.opener));
        let Some(next) = filled.checked_add(empty).and_then(|n| n.checked_add(1)) else {
            return refused();
        };
        filled = next;
    }
    if filled != row_count || output.len() != row_count {
        return refused();
    }
    let mut parsed = 0_usize;
    for offset in find_iter(bounded.window(), POSITIONAL_SLAVE_INFO) {
        let Some(leader) = start.checked_add(offset) else {
            continue;
        };
        let Some(after) = leader.checked_add(POSITIONAL_SLAVE_INFO.len()) else {
            continue;
        };
        let row_end = find_from(bounded, POSITIONAL_SLAVE_INFO, after).unwrap_or(end);
        let Some(texts) = array.child(leader, row_end).and_then(positional_tag_texts) else {
            continue;
        };
        let definition_id = positional_tag(bounded, leader).map(|tag| tag.definition_id);
        let Some(output_row) = output.get_mut(parsed) else {
            return refused();
        };
        *output_row = DatumTagIdentity {
            source_offset: texts.source_offset,
            definition_id,
            definition_slot: None,
            identification: texts.identification,
            attachment: None,
            additional_text: texts.additional,
            unread_additional_text: false,
        };
        let Some(next) = parsed.checked_add(1) else {
            return refused();
        };
        parsed = next;
    }
    TagRows {
        parsed,
        unread: match actual_leaders.checked_sub(parsed) {
            Some(count) => count,
            None => return refused(),
        },
    }
}

fn positional_tag(array: View<'_>, leader: usize) -> Option<PositionalTag> {
    let mut found = None;
    for length in 3..=11_usize {
        let Some(tag) = (|| {
            let opener = leader.checked_sub(length)?;
            let mut view = array.child(opener, leader)?;
            expect(&mut view, &[0xe3])?;
            class_reference(&mut view)?;
            compact(&mut view)?;
            let definition_id = compact(&mut view)?;
            view.is_empty().then_some(PositionalTag {
                opener,
                definition_id,
            })
        })() else {
            continue;
        };
        if found.replace(tag).is_some() {
            return None;
        }
    }
    found
}

struct TagTexts {
    identification: String,
    source_offset: usize,
    additional: Option<(String, usize)>,
}

fn positional_tag_texts(mut row: View<'_>) -> Option<TagTexts> {
    let (identification, source_offset) = positional_text(&mut row)?;
    let (additional, additional_offset) = positional_text(&mut row)?;
    if identification.is_empty() || find_from(row, POSITIONAL_TEXT_VALUE, row.position()).is_some()
    {
        return None;
    }
    Some(TagTexts {
        identification,
        source_offset,
        additional: (!additional.is_empty()).then_some((additional, additional_offset)),
    })
}

pub(super) fn empty_slots_before(view: View<'_>, end: usize) -> usize {
    let mut cursor = end;
    let mut slots = 0_usize;
    while cursor > view.start() {
        let mut class_start = None;
        for width in 2..=4_usize {
            let Some(start) = cursor.checked_sub(width) else {
                continue;
            };
            let Some(mut candidate) = view.child(start, cursor) else {
                continue;
            };
            if expect(&mut candidate, &[0xf7]).is_some()
                && compact(&mut candidate).is_some()
                && candidate.is_empty()
                && class_start.replace(start).is_some()
            {
                return 0;
            }
        }
        if let Some(start) = class_start {
            cursor = start;
            continue;
        }
        let Some(previous) = cursor.checked_sub(1) else {
            break;
        };
        let Some(byte) = view
            .child(previous, cursor)
            .and_then(|mut field| field.u8())
        else {
            break;
        };
        if byte != 0xe1 {
            break;
        }
        let Some(next) = slots.checked_add(1) else {
            return 0;
        };
        slots = next;
        cursor = previous;
    }
    slots
}

fn class_reference(view: &mut View<'_>) -> Option<()> {
    if view.unread().first() == Some(&0xf7) {
        view.skip(1)?;
        compact(view)?;
    }
    Some(())
}

fn positional_text(row: &mut View<'_>) -> Option<(String, usize)> {
    let field = find_from(*row, POSITIONAL_TEXT_VALUE, row.position())?;
    row.seek(field.checked_add(POSITIONAL_TEXT_VALUE.len())?)?;
    let label_length = row.unread().iter().position(|byte| *byte == 0)?;
    let value = std::str::from_utf8(row.take(label_length)?)
        .ok()?
        .to_owned();
    expect(row, &[0])?;
    Some((value, field))
}

fn nullable_compact(view: &mut View<'_>) -> Option<NullableCompact> {
    if view.unread().first() == Some(&0xf6) {
        view.skip(1)?;
        Some(NullableCompact::Null)
    } else {
        compact(view).map(NullableCompact::Value)
    }
}

fn write_compact(value: u32, output: &mut [u8]) -> Option<usize> {
    match value {
        0..=0x7f => {
            *output.first_mut()? = u8::try_from(value).ok()?;
            Some(1)
        }
        0x80..=0x3fff => {
            *output.first_mut()? = 0x80 | u8::try_from(value >> 8).ok()?;
            *output.get_mut(1)? = u8::try_from(value & 0xff).ok()?;
            Some(2)
        }
        _ => None,
    }
}

fn find_from(view: View<'_>, needle: &[u8], from: usize) -> Option<usize> {
    let offset = from.checked_sub(view.start())?;
    find_iter(view.window().get(offset..)?, needle)
        .next()
        .and_then(|relative| from.checked_add(relative))
}

#[cfg(test)]
mod tests;
