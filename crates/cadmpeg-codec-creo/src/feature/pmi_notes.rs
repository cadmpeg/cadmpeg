// SPDX-License-Identifier: Apache-2.0
//! Counted note lines, displayed values, and leader attachments.

use std::collections::BTreeMap;

use cadmpeg_core::bytes::find_iter;
use cadmpeg_core::decode::View;

use super::pmi_datums::empty_slots_before;
use super::pmi_framing::{class_reference, nul_terminated, point, unique_field};
use crate::psb::{annotation_array, compact, consume_if, expect, skip_class_ref};

const NOTES: &[u8] = b"\xe0\x00notes\0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoteLeader {
    Absent,
    Attached { reference_type: u32, id: u32 },
    Unread,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoteRow {
    pub(crate) kind: u32,
    pub(crate) source_offset: usize,
    pub(crate) text: String,
    pub(crate) dimensions: Vec<u32>,
    pub(crate) unread_dimensions: bool,
    pub(crate) leader: NoteLeader,
}

#[derive(Default)]
pub(crate) struct NoteTable {
    pub(crate) rows: BTreeMap<u32, NoteRow>,
    pub(crate) unread_slots: Vec<u32>,
}

pub(crate) fn note_rows(section: View<'_>) -> Option<NoteTable> {
    let window = section.window();
    let tail = window.strip_suffix(b"#\n").unwrap_or(window);
    let body = tail.strip_prefix(b"#Notes\n").unwrap_or(tail);
    if body == b"\xe0\x00Sld_Notes\0\xe3\xf1" {
        return Some(NoteTable::default());
    }
    let field = unique_field(section, NOTES)?;
    let close = if matches!(tail.last(), Some(0xf2 | 0xf3)) {
        section.start().checked_add(tail.len().checked_sub(1)?)?
    } else {
        let close = window.iter().rposition(|byte| *byte == 0xf3)?;
        section.start().checked_add(close)?
    };
    let mut array = section.child(field, close)?;
    array.seek(field.checked_add(NOTES.len())?)?;
    let (header, first_slot) = annotation_array(&mut array)?;
    if first_slot == header.count.get() {
        return Some(NoteTable::default());
    }
    row_fields(array)?;
    let first = array.position();
    let lane = array.child(first.checked_add(1)?, close)?;
    let mut openers = BTreeMap::from([(first_slot, first)]);
    let mut slot = first_slot;
    for relative in find_iter(lane.window(), &[0xe3]) {
        let opener = lane.start().checked_add(relative)?;
        if row_fields(array.child(opener, close)?).is_none() {
            continue;
        }
        slot = slot
            .checked_add(empty_slots_before(lane, opener))?
            .checked_add(1)?;
        (slot < header.count.get()).then_some(())?;
        openers.insert(slot, opener);
    }
    (slot
        .checked_add(empty_slots_before(lane, close))?
        .checked_add(1)?
        == header.count.get())
    .then_some(())?;
    let mut table = NoteTable::default();
    let mut entries = openers.iter().peekable();
    while let Some((slot, start)) = entries.next() {
        let end = entries.peek().map_or(close, |(_, start)| **start);
        let slot = u32::try_from(*slot).ok()?;
        match section.child(*start, end).and_then(note_row) {
            Some(row) => {
                table.rows.insert(slot, row);
            }
            None => table.unread_slots.push(slot),
        }
    }
    Some(table)
}

fn row_fields(mut view: View<'_>) -> Option<(View<'_>, u32)> {
    expect(&mut view, &[0xe3])?;
    skip_class_ref(&mut view, compact)?;
    label(&mut view)?;
    expect(&mut view, &[0xe2])?;
    label(&mut view)?;
    expect(&mut view, &[0xe2])?;
    label(&mut view)?;
    if view.unread().first() == Some(&0xe1) {
        view.skip(1)?;
    } else {
        let name = std::str::from_utf8(nul_terminated(&mut view)?).ok()?;
        (!name.is_empty() && !name.chars().any(char::is_control)).then_some(())?;
    }
    label(&mut view)?;
    let kind = compact(&mut view)?;
    label(&mut view)?;
    if view.unread().first() == Some(&0xf8) {
        view.skip(1)?;
        (compact(&mut view)? == 3).then_some(())?;
    }
    for _ in 0..3 {
        match view.unread().first()? {
            0xe2 => break,
            0xe4 => view.skip(1)?,
            _ => {
                compact(&mut view)?;
            }
        }
        label(&mut view)?;
    }
    expect(&mut view, &[0xe2])?;
    label(&mut view)?;
    scalar(&mut view)?;
    label(&mut view)?;
    nullable(&mut view)?;
    label(&mut view)?;
    Some((view, kind))
}

fn note_row(row: View<'_>) -> Option<NoteRow> {
    let (mut view, kind) = row_fields(row)?;
    let mut text = String::new();
    let mut dimensions = Vec::new();
    let mut unread_dimensions = false;
    for line in 0..array(&mut view)? {
        if line > 0 {
            text.push('\n');
            if matches!(view.unread().first(), Some(0xf1..=0xf3)) {
                view.skip(1)?;
                skip_class_ref(&mut view, compact)?;
            }
        }
        expect(&mut view, &[0xe2])?;
        label(&mut view)?;
        for index in 0..array(&mut view)? {
            if index > 0 {
                consume_if(&mut view, 0xf1)?;
                skip_class_ref(&mut view, compact)?;
            }
            let element = text_element(&mut view)?;
            text.push_str(&element.text);
            dimensions.extend(element.dimension);
            unread_dimensions |= element.unread_dimension;
        }
    }
    Some(NoteRow {
        kind,
        source_offset: row.start(),
        text,
        dimensions,
        unread_dimensions,
        leader: leader(view).unwrap_or(NoteLeader::Unread),
    })
}

struct TextElement {
    text: String,
    dimension: Option<u32>,
    unread_dimension: bool,
}

fn text_element(view: &mut View<'_>) -> Option<TextElement> {
    expect(view, &[0xe2])?;
    skip_class_ref(view, compact)?;
    label(view)?;
    let kind = compact(view)?;
    skip_class_ref(view, compact)?;
    let text = match kind {
        0x86 => String::new(),
        0x12 | 0x10 | 0x2e | 0x81 | 0x823 | 0x845 => {
            label(view)?;
            let bytes = nul_terminated(view)?;
            let text = std::str::from_utf8(bytes.strip_prefix(b"\xe8").unwrap_or(bytes)).ok()?;
            let text = if kind == 0x823 {
                text.replace(['\u{1}', '\u{2}'], "")
            } else {
                text.to_owned()
            };
            skip_class_ref(view, compact)?;
            text
        }
        _ => return None,
    };
    label(view)?;
    let mut owner = None;
    if view.unread().first() == Some(&0xf5) {
        expect(view, b"\xf5\xeb")?;
        view.skip(4)?;
        label(view)?;
        compact(view)?;
        framing(view)?;
        while view.unread().first() != Some(&0xe2) {
            if matches!(view.unread(), [0x00, 0x0c, 0x98 | 0x9a, ..]) {
                scalar(view)?;
                framing(view)?;
                break;
            }
            owner.get_or_insert(compact(view)?);
            framing(view)?;
        }
    } else if kind == 0x81 {
        compact(view)?;
        framing(view)?;
    } else if view.unread().first() != Some(&0xe2) {
        let mut probe = *view;
        let mut after = height(probe);
        for _ in 0..2 {
            if after.is_some() {
                break;
            }
            compact(&mut probe)?;
            label(&mut probe)?;
            skip_class_ref(&mut probe, compact)?;
            after = height(probe);
        }
        *view = after?;
    }
    expect(view, &[0xe2])?;
    let mut extents = 0_u8;
    while extents < 2 {
        framing(view)?;
        if view.unread().first() == Some(&0x10) {
            view.skip(1)?;
            extents = extents.checked_add(1)?;
        } else {
            compact(view)?;
        }
    }
    Some(TextElement {
        text,
        dimension: if kind == 0x10 { owner } else { None },
        unread_dimension: kind == 0x10 && owner.is_none(),
    })
}

fn height(mut view: View<'_>) -> Option<View<'_>> {
    scalar(&mut view)?;
    let end = view.position();
    framing(&mut view)?;
    if end != view.position() && view.unread().first() != Some(&0xe2) {
        compact(&mut view)?;
        framing(&mut view)?;
    }
    (view.unread().first() == Some(&0xe2)).then_some(view)
}

fn leader(mut view: View<'_>) -> Option<NoteLeader> {
    label(&mut view)?;
    match view.unread() {
        [0xf4, 0x05, ..] => view.skip(2)?,
        [0xf1..=0xf3, ..] => view.skip(1)?,
        _ => {}
    }
    skip_class_ref(&mut view, compact)?;
    expect(&mut view, &[0xe3])?;
    label(&mut view)?;
    compact(&mut view)?;
    label(&mut view)?;
    let (kind, _) = attachment(&mut view)?;
    (kind == 0x0b).then_some(())?;
    framing(&mut view)?;
    nullable(&mut view)?;
    framing(&mut view)?;
    if view.unread().starts_with(b"\xf8\x03") {
        view.skip(2)?;
    }
    let mut view = point(view)?;
    framing(&mut view)?;
    if view.unread().starts_with(b"\xf8\x04") {
        view.skip(2)?;
    }
    for _ in 0..4 {
        match view.unread().first()? {
            0xeb => view.skip(5)?,
            0xe4 => view.skip(1)?,
            _ => {
                compact(&mut view)?;
            }
        }
    }
    framing(&mut view)?;
    if view.unread().first() != Some(&0xf8) {
        (compact(&mut view)? == 0).then_some(())?;
        return Some(NoteLeader::Absent);
    }
    (array(&mut view)? == 1).then_some(())?;
    expect(&mut view, &[0xe3])?;
    framing(&mut view)?;
    let (reference_type, id) = attachment(&mut view)?;
    Some(NoteLeader::Attached { reference_type, id })
}

fn attachment(view: &mut View<'_>) -> Option<(u32, u32)> {
    expect(view, &[0xe3])?;
    framing(view)?;
    let kind = compact(view)?;
    label(view)?;
    Some((kind, compact(view)?))
}

fn array(view: &mut View<'_>) -> Option<usize> {
    skip_class_ref(view, compact)?;
    expect(view, &[0xf8])?;
    let count = compact(view)?;
    let count = view.counted(u64::from(count), 1)?.get();
    consume_if(view, 0xf0)?;
    class_reference(view)?;
    expect(view, &[0xfb])?;
    Some(count)
}

fn label(view: &mut View<'_>) -> Option<()> {
    if view.unread().first() == Some(&0xe0) {
        view.skip(2)?;
        nul_terminated(view)?;
        consume_if(view, 0xf1)?;
    }
    Some(())
}

fn framing(view: &mut View<'_>) -> Option<()> {
    loop {
        match view.unread().first()? {
            0xe0 => label(view)?,
            0xf0 | 0xf1 => view.skip(1)?,
            0xf7 => skip_class_ref(view, compact)?,
            _ => return Some(()),
        }
    }
}

fn nullable(view: &mut View<'_>) -> Option<()> {
    if view.unread().first() == Some(&0xf6) {
        view.skip(1)
    } else {
        compact(view).map(|_| ())
    }
}

fn scalar(view: &mut View<'_>) -> Option<()> {
    let head = view.u8()?;
    crate::scalar::frame_scalar(head, view).map(|_| ())
}

#[cfg(test)]
mod tests;
