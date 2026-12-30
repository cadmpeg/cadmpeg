// SPDX-License-Identifier: Apache-2.0
//! Native column rows retain one checked source frame with resolved targets.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{column_storage_block_at, control_index_data_block};
use crate::container::Container;
use crate::om::column_row::{IndexRow, LinkedRow, TargetRow};
use crate::om::compact::{CompactIndexAtom, PositionedIndex};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::CodecError;

mod borrowed_wires;
pub(super) mod wire;

/// Self-framed column row in contiguous offset-store column storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native) struct DataBlockColumnRow<F> {
    /// Globally unique row identity.
    pub(in crate::native) id: String,
    /// Zero-based indexed-section ordinal within the container.
    pub(in crate::native) section_ordinal: u32,
    /// Zero-based row order within the section's column storage.
    pub(in crate::native) ordinal: u32,
    /// Complete row with resolved targets and derived token positions.
    pub(in crate::native) frame: F,
    /// Directory entry containing the offset-only store.
    pub(in crate::native) source_entry: String,
    /// Column block containing the row's opening byte.
    pub(in crate::native) opening_data_block: String,
    /// Byte offset of the row opening within `opening_data_block`.
    pub(in crate::native) opening_block_offset: u32,
}

pub(in crate::native) type DataBlockIndexRow = DataBlockColumnRow<IndexRow<String, u64>>;
pub(in crate::native) type DataBlockLinkedIndexRow = DataBlockColumnRow<LinkedRow<String, u64>>;
pub(in crate::native) type DataBlockTargetIndexRow = DataBlockColumnRow<TargetRow<String, u64>>;

fn resolve_target_and_indices<R, F>(
    row: R,
    (section, block_count, source_base): (usize, usize, u64),
    offset: impl FnOnce(&R) -> usize,
    target_index: impl FnOnce(&R) -> PositionedIndex<'_, (), usize>,
    indices: impl FnOnce(&R) -> [PositionedIndex<'_, (), usize>; 3],
    resolve: impl FnOnce(R, u64, &mut dyn FnMut(CompactIndexAtom) -> Option<String>) -> Option<F>,
) -> Option<(usize, F)> {
    let row_offset = offset(&row);
    let target = control_index_data_block(section, block_count, target_index(&row).atom.value());
    let [a, b, c] = indices(&row)
        .map(|index| control_index_data_block(section, block_count, index.atom.value()));
    let mut targets = [target, a, b, c].into_iter();
    let frame = resolve(row, source_base, &mut |_| targets.next().flatten())?;
    Some((row_offset, frame))
}

pub(in crate::native) fn data_block_index_rows(
    container: &Container,
) -> Result<Vec<DataBlockIndexRow>, CodecError> {
    project_column_rows(
        container,
        "index",
        crate::om::column_row::scan::index_rows,
        |row, section, block_count, source_base| {
            let offset = row.offset();
            let [a, b, c, d] = row
                .indices()
                .map(|index| control_index_data_block(section, block_count, index.atom.value()));
            let mut targets = [a, b, c, d].into_iter();
            let frame = row
                .into_absolute(source_base)
                .and_then(|row| row.try_resolve(|_| targets.next().flatten()))?;
            Some((offset, frame))
        },
    )
}

pub(in crate::native) fn data_block_linked_index_rows(
    container: &Container,
) -> Result<Vec<DataBlockLinkedIndexRow>, CodecError> {
    project_column_rows(
        container,
        "linked-index",
        crate::om::column_row::scan::linked_rows,
        |row, section, block_count, source_base| {
            resolve_target_and_indices(
                row,
                (section, block_count, source_base),
                LinkedRow::offset,
                LinkedRow::target_index,
                LinkedRow::indices,
                |row, base, next| row.into_absolute(base)?.try_resolve(next),
            )
        },
    )
}

pub(in crate::native) fn data_block_target_index_rows(
    container: &Container,
) -> Result<Vec<DataBlockTargetIndexRow>, CodecError> {
    project_column_rows(
        container,
        "target-index",
        crate::om::column_row::scan::target_rows,
        |row, section, block_count, source_base| {
            resolve_target_and_indices(
                row,
                (section, block_count, source_base),
                TargetRow::offset,
                TargetRow::target_index,
                TargetRow::indices,
                |row, base, next| row.into_absolute(base)?.try_resolve(next),
            )
        },
    )
}

pub(super) fn for_each_offset_store_section(
    container: &Container,
    mut f: impl FnMut(usize, &str, u64, &[u8], &[crate::om::EntityRecord<'_>]) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    for (section_ordinal, (entry, section)) in
        container.indexed_om_sections().into_iter().enumerate()
    {
        let Some((_, storage, records)) = section.as_offset_only() else {
            continue;
        };
        let entry_offset = entry.file_span().map_or(0, |(offset, _)| offset);
        f(section_ordinal, &entry.name, entry_offset, storage, records)?;
    }
    Ok(())
}

fn project_column_rows<R, F>(
    container: &Container,
    id_slug: &str,
    scan: impl Fn(&[u8]) -> Vec<R>,
    resolve: impl Fn(R, usize, usize, u64) -> Option<(usize, F)>,
) -> Result<Vec<DataBlockColumnRow<F>>, CodecError> {
    let mut result = Vec::new();
    for_each_offset_store_section(
        container,
        |section_ordinal, entry_name, entry_offset, storage, records| {
            let Some(storage_offset) = records.first().map(|record| record.offset) else {
                return Ok(());
            };
            let source_base = entry_offset
                .checked_add(u64_from_index(storage_offset))
                .ok_or_else(|| CodecError::malformed("NX column row source base overflows"))?;
            let block_count = records
                .len()
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("NX column row block count overflows"))?;
            let rows = scan(storage);
            let mut ordinal: usize = 0;
            for row in rows {
                let Some((offset, frame)) = resolve(row, section_ordinal, block_count, source_base)
                else {
                    continue;
                };
                let Some(opening_offset) = storage_offset.checked_add(offset) else {
                    continue;
                };
                let Some((block_ordinal, block_offset)) =
                    column_storage_block_at(records, opening_offset)
                else {
                    continue;
                };
                let section_number = u32::try_from(section_ordinal).map_err(|_| {
                    CodecError::malformed("NX column row section ordinal overflows u32")
                })?;
                let row_number = u32::try_from(ordinal)
                    .map_err(|_| CodecError::malformed("NX column row ordinal overflows u32"))?;
                result.push(DataBlockColumnRow {
                    id: format!(
                        "nx:om-data-block-{id_slug}-rows-{section_ordinal}:row#{row_number}"
                    ),
                    section_ordinal: section_number,
                    ordinal: row_number,
                    frame,
                    source_entry: entry_name.to_owned(),
                    opening_data_block: crate::container::OffsetBlockId::mint(
                        section_ordinal,
                        block_ordinal,
                    ),
                    opening_block_offset: block_offset,
                });
                ordinal = ordinal
                    .checked_add(1_usize)
                    .ok_or_else(|| CodecError::malformed("NX column row ordinal overflows"))?;
            }
            Ok(())
        },
    )?;
    Ok(result)
}
