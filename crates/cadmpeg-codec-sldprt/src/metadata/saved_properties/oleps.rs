// SPDX-License-Identifier: Apache-2.0
//! The MS-OLEPS form of a saved property set.

use cadmpeg_container::property_set::frame::{Dictionary, NamePadding, PropertySetStream, Section};
use cadmpeg_container::property_set::value::{
    StoredText, Value, ValueHeader, CODE_PAGE_UTF16, VT_FILETIME,
};
use cadmpeg_container::property_set::{
    is_user_pid, DOCUMENT_SUMMARY_INFORMATION, PID_DICTIONARY, SUMMARY_INFORMATION,
    USER_DEFINED_PROPERTIES,
};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::AttributeValue;
use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::property_sections::{open, stated_code_page, unread};

use super::{Alias, SavedValue, Stored, Table, FORMULA_PID};

pub(super) fn table(ctx: &DecodeContext<'_>, payload: &[u8]) -> Result<Table, CodecError> {
    let root = View::over_retained(payload);
    user_defined(ctx, root, &open(root)?)
}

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
    slots_table(ctx, section.property_count(), &slots)
}

fn slots_table(
    ctx: &DecodeContext<'_>,
    property_count: usize,
    slots: &cadmpeg_container::property_set::frame::Slots<'_>,
) -> Result<Table, CodecError> {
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
    let code_page = stated_code_page(slots)?;
    let formulas = slots
        .iter()
        .map(|slot| slot.id)
        .filter(|pid| pid & FORMULA_PID != 0)
        .collect::<HashSet<_>>();
    let mut table = Table {
        values: ctx.alloc_filled(
            property_count,
            SavedValue {
                pid: PID_DICTIONARY,
                stored: Stored::Unread,
                formula: false,
            },
            "allocate saved property values",
        )?,
        aliases: Vec::new(),
        utf16_damaged: false,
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

fn stored(ctx: &DecodeContext<'_>, slot: View<'_>, code_page: u16) -> Result<Stored, CodecError> {
    let mut cursor = slot;
    let type_code = ValueHeader::read_padded(&mut cursor)?.type_code;
    let kind = match type_code {
        cadmpeg_container::property_set::value::VT_EMPTY => "empty",
        cadmpeg_container::property_set::value::VT_NULL => "null",
        cadmpeg_container::property_set::value::VT_I2 => "i2",
        cadmpeg_container::property_set::value::VT_I4 => "i4",
        4 => "r4",
        5 => "r8",
        11 => "bool",
        16 => "i1",
        17 => "ui1",
        18 => "ui2",
        cadmpeg_container::property_set::value::VT_UI4 => "ui4",
        20 => "i8",
        21 => "ui8",
        cadmpeg_container::property_set::value::VT_LPSTR => "lpstr",
        cadmpeg_container::property_set::value::VT_LPWSTR => "lpwstr",
        VT_FILETIME => "filetime",
        _ => return Ok(Stored::Unread),
    };
    let integer = AttributeValue::Integer;
    let stored = match Value::read(&mut cursor, type_code, code_page)? {
        Value::Empty => Stored::Nil(kind),
        Value::Signed(value) => Stored::scalar(kind, integer(value)),
        Value::Unsigned(value) | Value::Filetime(value) => {
            Stored::scalar(kind, i64::try_from(value).ok().map(integer))
        }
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

const SUMMARY_NAMES: &[(u32, &str)] = &[
    (2, "title"),
    (3, "subject"),
    (4, "author"),
    (5, "keywords"),
    (6, "comments"),
    (7, "template"),
    (8, "last_saved_by"),
    (9, "revision_number"),
    (10, "edit_time"),
    (11, "last_printed"),
    (12, "created"),
    (13, "last_saved"),
    (14, "page_count"),
    (15, "word_count"),
    (16, "char_count"),
    (18, "app_name"),
    (19, "security"),
];

const DOC_SUMMARY_NAMES: &[(u32, &str)] = &[
    (2, "category"),
    (3, "presentation_target"),
    (4, "byte_count"),
    (5, "line_count"),
    (6, "paragraph_count"),
    (7, "slide_count"),
    (8, "note_count"),
    (9, "hidden_count"),
    (10, "mm_clip_count"),
    (11, "scale_crop"),
    (14, "manager"),
    (15, "company"),
    (16, "links_dirty"),
    (17, "char_with_spaces"),
    (19, "shared_doc"),
    (20, "link_base"),
    (22, "hyperlinks_changed"),
    (23, "app_version"),
];

pub(super) fn append_summary(
    ctx: &DecodeContext<'_>,
    owner: crate::container::Section<'_>,
    out: &mut Vec<cadmpeg_ir::attributes::SourceAttribute>,
    annotations: &mut cadmpeg_ir::annotations::Annotations,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let stream_name = owner.source_stream().as_str();
    let note_loss = |losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>, message: String| {
        losses.push(crate::loss::SldprtLossCode::MetadataSummaryUnsupported.note(message));
    };
    let root = View::over_retained(owner.payload());
    let set = match ctx.run_part(|| open(root))? {
        Ok(set) => set,
        Err(error) => {
            note_loss(
                losses,
                format!("Summary stream {stream_name} could not be decoded: {error}"),
            );
            return Ok(());
        }
    };
    // A second section of one format would state the same properties again.
    let mut formats = BTreeSet::new();
    for entry in set.sections() {
        if !formats.insert(entry.fmtid) {
            note_loss(
                losses,
                format!("Summary stream {stream_name} repeats a property section."),
            );
            continue;
        }
        if entry.fmtid == USER_DEFINED_PROPERTIES {
            let (section_count, slots) = match ctx.run_part(|| {
                let section = Section::read(root, entry.offset)?;
                let slots = section.slots(ctx)?;
                Ok::<_, CodecError>((section.property_count(), slots))
            })? {
                Ok(pair) => pair,
                Err(error) => {
                    note_loss(
                        losses,
                        format!(
                            "Summary stream {stream_name} user-defined section could not be read: {error}"
                        ),
                    );
                    continue;
                }
            };
            if !slots.iter().any(|slot| is_user_pid(slot.id)) {
                continue;
            }
            let mut table = match ctx.run_part(|| slots_table(ctx, section_count, &slots))? {
                Ok(table) => table,
                Err(error) => {
                    note_loss(
                        losses,
                        format!(
                            "Summary stream {stream_name} user-defined section could not be read: {error}"
                        ),
                    );
                    continue;
                }
            };
            for (name, selection) in table.selections() {
                match selection {
                    super::Selection::Property(property) => {
                        let values = property.value.cloned().into_iter().collect();
                        out.push(super::attribute(
                            ctx,
                            owner,
                            &property,
                            super::Statement {
                                namespace: cadmpeg_ir::identity_namespace!(
                                    "sldprt", "metadata", "summary-user"
                                ),
                                family: "summary_user_property",
                                name: name.to_owned(),
                                values,
                            },
                            annotations,
                        )?);
                    }
                    super::Selection::Unusable(pid) => note_loss(
                        losses,
                        format!(
                            "Summary stream {stream_name} user-defined property {pid} ({name}) has an unsupported value."
                        ),
                    ),
                    super::Selection::SeveralIdentifiers => note_loss(
                        losses,
                        format!(
                            "Summary stream {stream_name} user-defined property {name:?} names multiple identifiers."
                        ),
                    ),
                    super::Selection::SeveralValues(pid) => note_loss(
                        losses,
                        format!(
                            "Summary stream {stream_name} user-defined property {name:?} repeats identifier {pid}."
                        ),
                    ),
                }
            }
            for pid in table.unnamed_pids() {
                note_loss(
                    losses,
                    format!(
                        "Summary stream {stream_name} user-defined PID {pid} has no dictionary name."
                    ),
                );
            }
            continue;
        }
        let table = if entry.fmtid == SUMMARY_INFORMATION {
            SUMMARY_NAMES
        } else if entry.fmtid == DOCUMENT_SUMMARY_INFORMATION {
            DOC_SUMMARY_NAMES
        } else {
            note_loss(
                losses,
                format!("Summary stream {stream_name} has a property section that is not decoded."),
            );
            continue;
        };
        let (slots, code_page) = match ctx.run_part(|| {
            let slots = Section::read(root, entry.offset)?.slots(ctx)?;
            let code_page = stated_code_page(&slots)?;
            Ok::<_, CodecError>((slots, code_page))
        })? {
            Ok(pair) => pair,
            Err(error) => {
                note_loss(
                    losses,
                    format!("Summary stream {stream_name} section could not be read: {error}"),
                );
                continue;
            }
        };
        let mut pid_repeats = BTreeMap::<u32, bool>::new();
        for slot in slots.iter() {
            if is_user_pid(slot.id) {
                pid_repeats
                    .entry(slot.id)
                    .and_modify(|repeated| *repeated = true)
                    .or_insert(false);
            }
        }
        for (&pid, &repeated) in &pid_repeats {
            if repeated {
                note_loss(
                    losses,
                    format!("Summary stream {stream_name} repeats PID {pid}."),
                );
            }
        }
        for slot in slots.iter() {
            if !is_user_pid(slot.id) || pid_repeats.get(&slot.id) == Some(&true) {
                continue;
            }
            let Some((_, name)) = table.iter().find(|(pid, _)| *pid == slot.id) else {
                note_loss(
                    losses,
                    format!(
                        "Summary stream {stream_name} PID {} is not decoded.",
                        slot.id
                    ),
                );
                continue;
            };
            match ctx.run_part(|| stored(ctx, slot.view, code_page))? {
                Ok(Stored::Scalar { kind, value }) => {
                    if kind == "filetime" && value == AttributeValue::Integer(0) {
                        continue;
                    }
                    let kind = if kind == "filetime"
                        && entry.fmtid == SUMMARY_INFORMATION
                        && slot.id == 10
                    {
                        "duration"
                    } else {
                        kind
                    };
                    let property = super::Property {
                        name,
                        pid: slot.id,
                        kind,
                        value: Some(&value),
                        formula: false,
                    };
                    out.push(super::attribute(
                        ctx,
                        owner,
                        &property,
                        super::Statement {
                            namespace: cadmpeg_ir::identity_namespace!(
                                "sldprt", "metadata", "summary"
                            ),
                            family: "summary_property",
                            name: (*name).to_owned(),
                            values: vec![value.clone()],
                        },
                        annotations,
                    )?);
                }
                Ok(Stored::Nil(_)) => {}
                Ok(Stored::Unread) | Err(_) => note_loss(
                    losses,
                    format!(
                        "Summary stream {stream_name} PID {} ({name}) has an unsupported value.",
                        slot.id
                    ),
                ),
            }
        }
    }
    Ok(())
}
