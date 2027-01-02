// SPDX-License-Identifier: Apache-2.0
//! The inspection summary of a container scan: its sections, their storage,
//! and the dialect that admits them.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{CompressionMethod, EntryStorage, VerbatimLabel};
use cadmpeg_core::ContainerEntry;
use cadmpeg_ir::ContainerSummary;

use crate::compress::UNIX_COMPRESS_MAGIC;
use crate::container::{expanded_section_for, notes, section_region, ContainerScan};
use crate::dialect::DialectClassification;
use crate::loss::CreoLossCode;

pub(crate) fn summarize(
    scan: &ContainerScan,
    classification: DialectClassification,
) -> ContainerSummary {
    let mut entries = Vec::new();
    for s in &scan.framing.sections {
        let mut attributes = BTreeMap::new();
        let offset = s.stored().map_or(s.offset(), |stored| stored.offset);
        attributes.insert("offset".to_owned(), format!("{offset}"));
        if s.raw_name != s.name() {
            attributes.insert("raw_name".to_owned(), s.raw_name.clone());
        }
        let expanded = expanded_section_for(scan, s);
        let compressed = section_region(&scan.framing.data, s)
            .and_then(|region| {
                s.raw_name
                    .len()
                    .checked_add(2)
                    .and_then(|start| region.get(start..))
            })
            .is_some_and(|payload| payload.starts_with(UNIX_COMPRESS_MAGIC));
        if let Some(expanded) = expanded {
            attributes.insert(
                "expanded_payload_size".to_owned(),
                format!("{}", expanded.data.len()),
            );
        }
        let name = s.name().to_owned();
        entries.push(ContainerEntry {
            name,
            role: s.role().into(),
            storage: if let Some(stored) = s.stored() {
                EntryStorage::Compressed {
                    method: CompressionMethod::UnixCompress,
                    stored: Some(cadmpeg_core::decode::u64_from_index(stored.length)),
                    expanded: Some(cadmpeg_core::decode::u64_from_index(s.length())),
                }
            } else if compressed {
                EntryStorage::Compressed {
                    method: CompressionMethod::UnixCompress,
                    stored: Some(cadmpeg_core::decode::u64_from_index(s.length())),
                    expanded: expanded.and_then(|expanded| {
                        expanded
                            .data
                            .len()
                            .checked_add(s.raw_name.len())?
                            .checked_add(2)
                            .map(cadmpeg_core::decode::u64_from_index)
                    }),
                }
            } else {
                EntryStorage::verbatim(
                    VerbatimLabel::None,
                    cadmpeg_core::decode::u64_from_index(s.length()),
                )
            },
            attributes,
        });
    }

    let notes = notes(scan);
    let mut losses = Vec::new();
    for message in &scan.framing.expansion_losses {
        let message = message.message.clone();
        losses.push(CreoLossCode::CompressedSectionUnexpanded.note(message));
    }
    for failure in &scan.framing.part_failures {
        losses.push(CreoLossCode::ContainerCensus.note(failure.message.clone()));
    }
    if let Some(loss) = classification.loss() {
        losses.push(loss);
    }

    ContainerSummary::new(
        cadmpeg_core::dialect::DialectLayers::of(classification.into_matched()),
        cadmpeg_ir::ContainerKind::Psb,
        entries,
        losses,
        notes,
    )
}
