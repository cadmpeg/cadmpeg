// SPDX-License-Identifier: Apache-2.0
//! The logical ledger of an archive: the byte spans of its entries by what
//! each span holds.

use crate::container::push_logical_span;
use crate::gui;
use crate::native::element_map::ElementMapRecord;
use crate::native::EntryFacts;
use crate::native::LogicalClassification;
use crate::native::LogicalSpan;
use crate::native::PropertyRecord;
use crate::native::StringTableRecord;
use crate::property_type::PropertyFamily;
use cadmpeg_core::CodecError;
use std::collections::HashSet;

pub(crate) fn logical_ledger(
    entries: &[impl EntryFacts],
    properties: &[PropertyRecord],
    gui: &gui::Graph,
    shape_entries: &[String],
    string_tables: &[StringTableRecord],
    element_maps: &[ElementMapRecord],
) -> Result<Vec<LogicalSpan>, CodecError> {
    let mut typed_entries = shape_entries
        .iter()
        .map(String::as_str)
        .collect::<HashSet<_>>();
    for name in string_tables
        .iter()
        .filter_map(|table| table.source_entry.as_deref())
    {
        typed_entries.insert(name);
    }
    for name in element_maps
        .iter()
        .filter_map(|map| map.source_entry.as_deref())
    {
        typed_entries.insert(name);
    }
    let mut output = Vec::new();
    for entry in entries {
        if typed_entries.contains(entry.id()) || typed_entries.contains(entry.name()) {
            push_logical_span(
                &mut output,
                entry,
                0,
                entry.byte_len(),
                LogicalClassification::Typed {
                    owner: entry.id().to_owned(),
                },
            )?;
        } else if entry.name() == "Document.xml" || entry.name() == "GuiDocument.xml" {
            let mut ranges = Vec::new();
            if entry.name() == "Document.xml" {
                for property in properties {
                    ranges.push((
                        property.xml.start(),
                        property.xml.end(),
                        if property.family == PropertyFamily::Unknown {
                            "named_opaque"
                        } else {
                            "typed"
                        },
                        property.id.clone(),
                    ));
                }
            } else {
                for property in &gui.properties {
                    ranges.push((
                        property.xml.start(),
                        property.xml.end(),
                        if gui::property_value::has_registered_property_grammar(
                            &property.name,
                            &property.type_name,
                        ) {
                            "typed"
                        } else {
                            "named_opaque"
                        },
                        property.id.clone(),
                    ));
                }
                for document in &gui.documents {
                    for state in &document.states {
                        ranges.push((
                            state.xml.start(),
                            state.xml.end(),
                            "typed",
                            state.id.clone(),
                        ));
                    }
                }
            }
            ranges.sort_by_key(|left| left.0);
            let mut cursor = 0_u64;
            for (start, end, classification, owner) in ranges {
                if start < cursor || end < start || end > entry.byte_len() {
                    return Err(CodecError::malformed(format_args!(
                        "overlapping or invalid {} record spans",
                        entry.name()
                    )));
                }
                push_logical_span(
                    &mut output,
                    entry,
                    cursor,
                    start,
                    LogicalClassification::Structural,
                )?;
                let classification = match classification {
                    "typed" => LogicalClassification::Typed { owner },
                    _ => LogicalClassification::NamedOpaque { owner },
                };
                push_logical_span(&mut output, entry, start, end, classification)?;
                cursor = end;
            }
            push_logical_span(
                &mut output,
                entry,
                cursor,
                entry.byte_len(),
                LogicalClassification::Structural,
            )?;
        } else {
            push_logical_span(
                &mut output,
                entry,
                0,
                entry.byte_len(),
                LogicalClassification::NamedOpaque {
                    owner: entry.id().to_owned(),
                },
            )?;
        }
    }
    Ok(output)
}
