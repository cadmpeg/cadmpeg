// SPDX-License-Identifier: Apache-2.0
//! Note and symbol annotations joined through their typed owners.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{EdgeId, PmiId};
use cadmpeg_ir::pmi::{PmiAnnotation, PmiDefinition, PmiTarget, Presentation, PresentationForm};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::container::ContainerScan;
use crate::feature::pmi_notes::{note_rows, NoteLeader, NoteRow};
use crate::loss::CreoLossCode;

use super::references::{dimension_references, DimensionSlots, ATTRIBUTE_TEXT_LIMIT};
use crate::attributes::{Attribute, Value};

const NOTE_TEXT: &[u8] = b"PTC_NOTE_TEXT";
const SYMBOL_NAME: &[u8] = b"PTC_SYMBOL_NAME";
type Owner = (u32, u32);

struct Text {
    content: String,
    cut: bool,
    formatted: bool,
}

fn attribute_text(bytes: &[u8]) -> Option<Text> {
    let cut = bytes.len() >= ATTRIBUTE_TEXT_LIMIT;
    let stored = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) if cut && error.error_len().is_none() => {
            std::str::from_utf8(bytes.get(..error.valid_up_to())?).ok()?
        }
        Err(_) => return None,
    };
    let (text, formatted) = match without_marks(stored) {
        Some(text) => (text, true),
        None => (stored.to_owned(), false),
    };
    (!text.trim().is_empty()).then_some(Text {
        content: text,
        cut,
        formatted,
    })
}

fn without_marks(mut rest: &str) -> Option<String> {
    let mut text = String::new();
    while let Some(first) = rest.chars().next() {
        if let Some(after) = rest.strip_prefix("@[").or_else(|| rest.strip_prefix("@]")) {
            rest = after;
            continue;
        }
        if let Some(after) = rest.strip_prefix('{') {
            let (number, body) = after.split_once(':')?;
            (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then_some(())?;
            let (value, after) = body.split_once('}')?;
            text.push_str(value);
            rest = after;
        } else {
            text.push(first);
            rest = rest.strip_prefix(first)?;
        }
    }
    Some(text)
}

fn agrees(attribute: &Text, row: &NoteRow) -> bool {
    let normalized = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    if attribute.formatted && !attribute.cut && !attribute.content.contains('&') {
        return normalized(&attribute.content) == normalized(&row.text);
    }
    let prefix = attribute
        .content
        .split(['&', '{', '@'])
        .next()
        .unwrap_or_default();
    if !normalized(&row.text).starts_with(&normalized(prefix)) {
        return false;
    }
    let named = dimension_references(&attribute.content, attribute.cut);
    named.is_empty() || (!row.unread_dimensions && named == row.dimensions)
}

struct Reading {
    text: Option<String>,
    dimensions: Vec<u32>,
    unread_dimensions: bool,
    leader: NoteLeader,
    source: (&'static str, usize),
}

fn read_note(
    attribute: Option<&Attribute<'_>>,
    row: Option<&NoteRow>,
    key: &str,
    losses: &mut Vec<LossNote>,
) -> Option<Reading> {
    let text = match attribute {
        Some(Attribute {
            value: Value::Text(bytes),
            ..
        }) => attribute_text(bytes),
        _ => None,
    };
    if attribute.is_some() && text.is_none() {
        losses.push(
            CreoLossCode::PmiNoteTextUnresolved
                .note(format!("Note {key} has an unread neutral text attribute."))
                .with_entity(super::pmi_record(key)),
        );
    }
    let row = row.filter(|row| !row.text.trim().is_empty());
    if let Some(row) = row.filter(|row| text.as_ref().is_none_or(|text| agrees(text, row))) {
        if text
            .as_ref()
            .is_some_and(|text| text.cut || !text.formatted || text.content.contains('&'))
        {
            losses.push(CreoLossCode::PmiNoteTextAssumed.note(format!(
                "Note {key} uses the Notes row by assumption from its text prefix and dimension references."
            )).with_entity(super::pmi_record(key)));
        }
        return Some(Reading {
            text: Some(row.text.clone()),
            dimensions: row.dimensions.clone(),
            unread_dimensions: row.unread_dimensions,
            leader: row.leader,
            source: ("Notes", row.source_offset),
        });
    }
    if row.is_some() {
        losses.push(
            CreoLossCode::PmiNoteTextUnresolved
                .note(format!(
            "Note {key} has conflicting attribute and Notes text; its attribute text is retained."
        ))
                .with_entity(super::pmi_record(key)),
        );
    }
    let text = text?;
    let dimensions = dimension_references(&text.content, text.cut);
    if text.cut || !text.formatted || text.content.contains('&') {
        losses.push(
            CreoLossCode::PmiNoteTextUnresolved
                .note(format!(
            "Note {key} has incomplete or unexpanded attribute text and no agreeing Notes row."
        ))
                .with_entity(super::pmi_record(key)),
        );
    }
    Some(Reading {
        text: Some(text.content),
        dimensions,
        unread_dimensions: false,
        leader: NoteLeader::Unread,
        source: ("NeuPrtSld", attribute?.offset),
    })
}

pub(super) fn transfer(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut tables = Vec::new();
    for name in ["BasFullData", "FullMData"] {
        let Some(section) = super::section(scan, name) else {
            continue;
        };
        match super::elements::elements(ctx, section)? {
            super::elements::ElementsTable::Absent => {}
            super::elements::ElementsTable::Read(elements) => tables.push((name, elements)),
            super::elements::ElementsTable::Unread(unread) => {
                losses.push(CreoLossCode::PmiNoteOwnerUnresolved.note(format!(
                    "{name} annot_elems is unread ({:?}): {}",
                    unread.cause, unread.why
                )));
            }
        }
    }
    let attributes = if let Some(section) = super::section(scan, "NeuPrtSld").filter(|section| {
        [
            b"PTC_NOTE_TEXT\0".as_slice(),
            b"PTC_SYMBOL_NAME\0".as_slice(),
        ]
        .into_iter()
        .any(|name| cadmpeg_core::bytes::contains(section.window(), name))
    }) {
        match crate::attributes::attributes(ctx, section)? {
            Ok(attributes) => attributes,
            Err(unread) => {
                losses.push(CreoLossCode::PmiNoteTextUnresolved.note(format!(
                    "NeuPrtSld attributes are unread ({:?}): {}",
                    unread.cause, unread.why
                )));
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };
    let mut owners = BTreeSet::<Owner>::new();
    let mut elements = BTreeMap::new();
    let mut note_owners = BTreeMap::new();
    for (section, table) in &tables {
        for element in table.iter().flatten() {
            let owner = (element.owner, element.owner_type);
            elements
                .entry(owner)
                .and_modify(|held| *held = None)
                .or_insert(Some((*section, *element)));
            if matches!(element.annotation_type, Some(0x44 | 0x4c)) {
                owners.insert(owner);
            }
            if let (Some(0x44), Some(slot)) = (element.annotation_type, element.annotation) {
                note_owners
                    .entry(slot)
                    .and_modify(|held| *held = None)
                    .or_insert(Some(owner));
            }
        }
    }
    let mut stored = BTreeMap::new();
    let mut repeated = Vec::new();
    for attribute in attributes
        .iter()
        .flatten()
        .filter(|a| matches!(a.name, NOTE_TEXT | SYMBOL_NAME))
    {
        let Some(owner) = attribute.owner.zip(attribute.owner_type) else {
            losses.push(CreoLossCode::PmiRecordUnresolved.note(format!(
                "Note or symbol attribute at NeuPrtSld:{} has no owner.",
                attribute.offset
            )));
            continue;
        };
        owners.insert(owner);
        match stored.entry(owner) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(attribute);
            }
            std::collections::btree_map::Entry::Occupied(_) => {
                let record = super::pmi_record(format_args!("{}:{}", owner.1, owner.0));
                repeated.push((record, String::new()));
            }
        }
    }
    let table = if let Some(section) = super::section(scan, "Notes") {
        match note_rows(section) {
            Some(table) => table,
            None => {
                losses.push(CreoLossCode::PmiNoteTextUnresolved.note(format!(
                    "The Notes array at {} has unread row boundaries.",
                    section.start()
                )));
                crate::feature::pmi_notes::NoteTable::default()
            }
        }
    } else {
        crate::feature::pmi_notes::NoteTable::default()
    };
    for slot in &table.unread_slots {
        losses.push(
            CreoLossCode::PmiNoteTextUnresolved
                .note(format!("Notes slot {slot} has unread text fields.")),
        );
    }
    let unselected: Vec<_> = table
        .rows
        .iter()
        .filter(|(slot, _)| !note_owners.contains_key(slot))
        .map(|(slot, row)| format!("{slot} (type {})", row.kind))
        .collect();
    if !unselected.is_empty() {
        losses.push(CreoLossCode::PmiNoteOwnerUnresolved.note(format!(
            "{} Notes slot(s) have no note annotation element; their text and leaders remain native: {}.",
            unselected.len(),
            unselected.join(", ")
        )));
    }
    let rows = table.rows;
    let dimensions = DimensionSlots::new(&tables, &ir.model.pmi);
    for owner in owners {
        let key = format!("{}:{}", owner.1, owner.0);
        let attribute = stored.get(&owner).copied();
        let Some((section, element)) = elements.get(&owner).copied().flatten() else {
            losses.push(CreoLossCode::PmiRecordUnresolved.note(format!(
                "Note or symbol {key} has no unique annotation element."
            )));
            continue;
        };
        let note_slot = element
            .annotation
            .filter(|slot| note_owners.get(slot).copied().flatten() == Some(owner));
        if element.annotation_type == Some(0x44) && note_slot.is_none() {
            losses.push(
                CreoLossCode::PmiNoteOwnerUnresolved
                    .note(format!("Note {key} has no unique Notes slot owner."))
                    .with_entity(super::pmi_record(&key)),
            );
        }
        let reading = match (element.annotation_type, attribute.map(|a| a.name)) {
            (Some(0x44), None | Some(NOTE_TEXT)) => read_note(
                attribute,
                note_slot.and_then(|slot| rows.get(&slot)),
                &key,
                losses,
            ),
            (Some(0x4c), Some(SYMBOL_NAME)) => attribute.map(|attribute| Reading {
                text: None,
                dimensions: Vec::new(),
                unread_dimensions: false,
                leader: NoteLeader::Unread,
                source: ("NeuPrtSld", attribute.offset),
            }),
            _ => None,
        };
        let Some(reading) = reading else {
            losses.push(CreoLossCode::PmiNoteTextUnresolved.note(format!(
                "Note or symbol {key} has no readable text or matching annotation type."
            )));
            continue;
        };
        let id = PmiId::try_from(super::pmi_record(&key))
            .map_err(|_| CodecError::malformed("invalid Creo note identity"))?;
        let mut semantics = Vec::new();
        let mut unread = reading.unread_dimensions;
        for slot in &reading.dimensions {
            if let Some(dimension) = dimensions.at(section, *slot) {
                if !semantics.contains(dimension) {
                    semantics.push(dimension.clone());
                }
            } else {
                unread = true;
            }
        }
        if unread {
            losses.push(
                CreoLossCode::PmiAssociationsUnresolved
                    .note(format!(
                        "Note {key} names a dimension that has no unique transferred slot."
                    ))
                    .with_entity(super::pmi_record(&key)),
            );
        }
        let targets = note_target(reading.leader, ir, &key, losses);
        if reading.leader != NoteLeader::Absent && targets.is_empty() {
            losses.push(
                CreoLossCode::PmiNoteTargetUnresolved
                    .note(format!(
                        "Note or symbol {key} has no resolved leader target."
                    ))
                    .with_entity(super::pmi_record(&key)),
            );
        }
        let mut presentation = Presentation::new(reading.text, None, semantics);
        presentation.form = Some(if element.annotation_type == Some(0x4c) {
            PresentationForm::Symbol
        } else {
            PresentationForm::Note
        });
        let mut annotation = PmiAnnotation::new(
            id,
            targets.into_iter().map(Into::into).collect(),
            PmiDefinition::Presentation(presentation),
        );
        if element.annotation_type == Some(0x4c) {
            let symbol = attribute.and_then(|a| match a.value {
                Value::Text(text) => std::str::from_utf8(text).ok().and_then(NonBlankString::new),
                _ => None,
            });
            let Some(symbol) = symbol else {
                losses.push(
                    CreoLossCode::PmiSymbolUnresolved
                        .note(format!("Symbol {key} has no readable definition name.")),
                );
                continue;
            };
            annotation.native_options.insert(
                cadmpeg_ir::codec_name!("creo:symbol_name"),
                NativeOption::Text(Dimension::Literal(symbol)),
            );
            losses.push(CreoLossCode::PmiSymbolUnresolved.note(format!("Symbol {key} retains its definition name; its definition geometry and leader are unread.")).with_entity(super::pmi_record(&key)));
        }
        ctx.charge_entities(1, "Creo note or symbol")?;
        super::super::native::annotate(
            annotations,
            &annotation.id,
            reading.source.0,
            cadmpeg_core::decode::u64_from_index(reading.source.1),
            "note or symbol",
            Exactness::Derived,
        )?;
        ir.model.pmi.push(annotation);
    }
    losses.extend(super::annotation_notes(
        CreoLossCode::PmiFirstAttributeAssumed,
        "The note or symbol uses its first text attribute by assumption",
        &repeated,
    ));
    ir.model.pmi.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}

fn note_target(
    leader: NoteLeader,
    ir: &CadIr,
    key: &str,
    losses: &mut Vec<LossNote>,
) -> Vec<PmiTarget> {
    match leader {
        NoteLeader::Attached {
            reference_type: 1,
            id,
        } => {
            let Ok(edge) = EdgeId::try_from(format!("creo:visibgeom:edge#{id}")) else {
                return Vec::new();
            };
            ir.geometry
                .edges
                .iter()
                .any(|item| item.id == edge)
                .then_some(PmiTarget::Edge { edge })
                .into_iter()
                .collect()
        }
        NoteLeader::Attached {
            reference_type: 0x25,
            id,
        } => {
            let index = super::targets::TargetIndex::new(&ir.geometry);
            let (face, note) = super::targets::attached_face(&index, id, || format!("Note {key}"));
            losses.extend(note);
            if face.is_some() {
                losses.push(
                    CreoLossCode::PmiNoteTargetInferred
                        .note(format!(
                            "Note {key} uses the unique face of surface {id} by assumption."
                        ))
                        .with_entity(super::pmi_record(key)),
                );
            }
            face.into_iter().collect()
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests;
