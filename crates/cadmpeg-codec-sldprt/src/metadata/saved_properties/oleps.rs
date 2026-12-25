// SPDX-License-Identifier: Apache-2.0
//! The MS-OLEPS form of a saved property set.

use cadmpeg_container::property_set::frame::{Dictionary, NamePadding, PropertySetStream, Section};
use cadmpeg_container::property_set::value::{StoredText, Value, ValueHeader, CODE_PAGE_UTF16};
use cadmpeg_container::property_set::{
    DOCUMENT_SUMMARY_INFORMATION, PID_DICTIONARY, USER_DEFINED_PROPERTIES,
};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::AttributeValue;
use std::collections::HashSet;

use crate::property_sections::{open, stated_code_page, unread};

use super::{Alias, SavedValue, Stored, Table};

/// The bit that the identifier of a value's formula adds to the value's own.
const FORMULA_PID: u32 = 0x0100_0000;

pub(super) fn table(ctx: &DecodeContext<'_>, payload: &[u8]) -> Result<Table, CodecError> {
    let root = View::over_retained(payload);
    user_defined(ctx, root, &open(root)?)
}

/// Reads the user-defined set, which is the last section of `stream`.
fn user_defined(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    stream: &PropertySetStream<'_>,
) -> Result<Table, CodecError> {
    let (sets, other_sets) = if stream.section_count() == 1 {
        (
            &[USER_DEFINED_PROPERTIES][..],
            "saved-property missing UserDefined set",
        )
    } else {
        (
            &[DOCUMENT_SUMMARY_INFORMATION, USER_DEFINED_PROPERTIES][..],
            "saved-property two-section FMTID order",
        )
    };
    let mut last = 0;
    for (entry, set) in stream.sections().zip(sets) {
        if entry.fmtid != *set {
            return Err(unread(other_sets));
        }
        if !entry.offset.is_multiple_of(4) {
            return Err(unsupported("saved-property section offset"));
        }
        last = entry.offset;
    }
    section_table(ctx, &Section::read(root, last)?)
}

fn section_table(ctx: &DecodeContext<'_>, section: &Section<'_>) -> Result<Table, CodecError> {
    let slots = section.slots(ctx)?;
    if !slots.in_order {
        return Err(unsupported("saved-property directory offset order"));
    }
    if slots
        .iter()
        .filter(|slot| slot.id == PID_DICTIONARY)
        .count()
        != 1
    {
        return Err(unsupported("saved-property dictionary identity"));
    }
    let code_page = stated_code_page(&slots)?;
    let formulas = slots
        .iter()
        .map(|slot| slot.id)
        .filter(|pid| pid & FORMULA_PID != 0)
        .collect::<HashSet<_>>();
    let mut table = Table {
        values: ctx.alloc_filled(
            section.property_count(),
            SavedValue {
                pid: PID_DICTIONARY,
                stored: Stored::Unread,
                formula: false,
            },
            "allocate saved property values",
        )?,
        aliases: Vec::new(),
    };
    for (slot, saved) in slots.iter().zip(&mut table.values) {
        if slot.id == PID_DICTIONARY {
            table.aliases = read_dictionary(ctx, slot.view, code_page)?;
            continue;
        }
        *saved = SavedValue {
            pid: slot.id,
            stored: stored(ctx, slot.view, code_page)?,
            formula: slot.id & FORMULA_PID != 0 || formulas.contains(&(slot.id | FORMULA_PID)),
        };
    }
    table.values.retain(|value| value.pid != PID_DICTIONARY);
    Ok(table)
}

fn read_dictionary(
    ctx: &DecodeContext<'_>,
    value: View<'_>,
    code_page: u16,
) -> Result<Vec<Alias>, CodecError> {
    let padding = if code_page == CODE_PAGE_UTF16 {
        NamePadding::Zero
    } else {
        NamePadding::Packed
    };
    let mut entries = Dictionary::read(value, code_page, padding)?;
    let mut aliases = ctx.alloc_filled(
        entries.left(),
        Alias {
            pid: 0,
            name: String::new(),
        },
        "allocate saved dictionary aliases",
    )?;
    for (alias, entry) in aliases.iter_mut().zip(&mut entries) {
        let (pid, name) = entry?;
        *alias = Alias {
            name: text(ctx, name)?,
            pid,
        };
    }
    if !is_padding(entries.rest()) {
        return Err(unsupported("saved-property dictionary trailing bytes"));
    }
    aliases.retain(|alias| !alias.name.is_empty());
    Ok(aliases)
}

/// Reads the value that fills `slot`.
fn stored(ctx: &DecodeContext<'_>, slot: View<'_>, code_page: u16) -> Result<Stored, CodecError> {
    let mut cursor = slot;
    let type_code = ValueHeader::read_padded(&mut cursor)?.type_code;
    let kind = match type_code {
        0 => "empty",
        1 => "null",
        2 => "i2",
        3 => "i4",
        4 => "r4",
        5 => "r8",
        11 => "bool",
        16 => "i1",
        17 => "ui1",
        18 => "ui2",
        19 => "ui4",
        20 => "i8",
        21 => "ui8",
        30 => "lpstr",
        31 => "lpwstr",
        _ => return Ok(Stored::Unread),
    };
    let integer = AttributeValue::Integer;
    let stored = match Value::read(&mut cursor, type_code, code_page)? {
        Value::Empty => Stored::Nil(kind),
        Value::Signed(value) => Stored::scalar(kind, integer(value)),
        Value::Unsigned(value) => Stored::scalar(kind, i64::try_from(value).ok().map(integer)),
        Value::Float(value) => Stored::scalar(kind, AttributeValue::float(value)),
        Value::Bool(0) => Stored::scalar(kind, AttributeValue::Boolean(false)),
        Value::Bool(-1) => Stored::scalar(kind, AttributeValue::Boolean(true)),
        Value::Text(value) => Stored::scalar(kind, AttributeValue::String(text(ctx, value)?)),
        _ => Stored::Unread,
    };
    if !is_padding(cursor.unread()) {
        return Err(unsupported("saved-property typed extent padding"));
    }
    Ok(stored)
}

/// Whether `bytes` only fill a value to a multiple of four bytes.
fn is_padding(bytes: &[u8]) -> bool {
    bytes.len() < 4 && bytes.iter().all(|byte| *byte == 0)
}

fn text(ctx: &DecodeContext<'_>, stored: StoredText<'_>) -> Result<String, CodecError> {
    let bound = stored
        .decoded_bound()
        .ok_or_else(|| unsupported("saved property text length overflow"))?;
    ctx.retain_bytes(bound, "retain saved property text")?;
    Ok(stored.decode()?)
}

fn unsupported(what: &str) -> CodecError {
    CodecError::malformed(what)
}
