// SPDX-License-Identifier: Apache-2.0
//! Notes shared by NX decode and inspection summaries.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;

use crate::container::Container;
use crate::parasolid::StreamKind;
use crate::scan::{BodylessContent, Scan};

pub(super) fn summarize(
    scan: &Scan,
    bodyless: Option<BodylessContent>,
) -> Result<(crate::dialect::LayerClassification, Vec<String>), CodecError> {
    let c = &scan.container;
    let header_entry_count = c.entry_count(crate::container::Region::Header);
    let footer_entry_count = c.entry_count(crate::container::Region::Footer);
    let mut notes = Vec::new();
    match c.layout {
        crate::container::ContainerLayout::LegacyCfb { .. } => notes.push(format!(
            "legacy CFB container: {} directory entr{}",
            header_entry_count,
            if header_entry_count == 1 { "y" } else { "ies" },
        )),
        crate::container::ContainerLayout::Modern {
            part_offset,
            footer: Some(footer),
            ..
        } => notes.push(format!(
            "SPLMSSTR container: part offset {}, footer offset {}, {} HEADER and {} FOOTER directory entry/ies, checksum {:08x}",
            part_offset,
            footer.offset,
            header_entry_count,
            footer_entry_count,
            footer.checksum.stated,
        )),
        crate::container::ContainerLayout::Modern {
            part_offset,
            footer: None,
            ..
        } => notes.push(format!(
            "SPLMSSTR container: part offset {part_offset}, no FOOTER region, {header_entry_count} HEADER directory entry/ies"
        )),
    }
    notes.push(format!(
            "embedded streams: {} partition, {} deltas, {} plain (cached body), {} preview/non-Parasolid",
            scan.count(StreamKind::Partition),
            scan.count(StreamKind::Deltas),
            scan.count(StreamKind::Plain),
            scan.count(StreamKind::Preview),
        ),
    );
    let (control_count, classified_control_count) = offset_store_control_counts(c);
    if control_count != 0 {
        notes.push(format!(
                "NX object model: {classified_control_count} of {control_count} bounded offset-store control block(s) have an admitted complete grammar"
            ),
        );
    }
    let framed_om_sections = c.om_sections()?;
    if !framed_om_sections.is_empty() {
        let declarations = framed_om_sections
            .iter()
            .map(|(_, section)| section.types.len())
            .sum::<usize>();

        let fields = framed_om_sections
            .iter()
            .map(|(_, section)| section.fields.len())
            .sum::<usize>();
        notes.push(format!(
                "NX object model: {} size-framed section(s), {} class declaration(s), {} field declaration(s)",
                framed_om_sections.len(),
                declarations,
                fields
            ),
        );
    }
    let om_sections = c.indexed_om_sections();
    if !om_sections.is_empty() {
        let entities = om_sections
            .iter()
            .filter_map(|(_, section)| section.as_fixed())
            .map(<[crate::om::FixedEntityRecord<'_>]>::len)
            .sum::<usize>();

        let blocks = om_sections
            .iter()
            .filter_map(|(_, section)| section.as_offset_only())
            .try_fold(0_usize, |acc, (_control, _, records)| {
                records
                    .len()
                    .checked_add(1_usize)
                    .and_then(|count| acc.checked_add(count))
            })
            .ok_or_else(|| CodecError::malformed("NX offset-only block count overflow"))?;
        if blocks == 0 {
            notes.push(format!(
                "NX object model: {} indexed section(s), {} bounded entity record(s)",
                om_sections.len(),
                entities
            ));
        } else {
            notes.push(format!(
                    "NX object model: {} indexed section(s), {} ID-bounded entity record(s), {} offset-only data block(s)",
                    om_sections.len(),
                    entities,
                    blocks
                ),
            );
        }
    }
    let references = c.external_reference_records();
    let without_handles = references
        .iter()
        .filter(|(_, entry)| entry.handles.serialized().is_empty())
        .count();
    if without_handles != 0 {
        notes.push(format!(
            "external references: {without_handles} of {} entries have no persistent handle",
            references.len()
        ));
    }
    match bodyless {
        Some(BodylessContent::Assembly) => notes.push(
            "no inline Parasolid geometry (assembly .prt: geometry in external child parts)"
                .to_string(),
        ),
        Some(BodylessContent::Part) => {
            notes.push("no inline Parasolid geometry (the part has no body)".to_string());
        }
        Some(BodylessContent::Unstated) | None => {}
    }
    Ok((crate::dialect::classify_layers(scan), notes))
}

pub(super) fn offset_store_control_counts(container: &Container) -> (usize, usize) {
    let mut total = 0_usize;
    let mut classified = 0_usize;
    for ((_, section), form) in container
        .indexed_om_sections()
        .into_iter()
        .zip(container.offset_store_control_forms())
    {
        if section.as_offset_only().is_none() {
            continue;
        }
        if let Some(next) = total.checked_add(1_usize) {
            total = next;
        }
        if form.is_some() {
            if let Some(next) = classified.checked_add(1_usize) {
                classified = next;
            }
        }
    }
    (total, classified)
}
