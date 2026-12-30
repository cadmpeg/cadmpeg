// SPDX-License-Identifier: Apache-2.0
//! Resolved counted and ABR compact-index lanes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::control_index_data_block;
use crate::container::Container;
use crate::om::compact_lane::scan::{abr_lanes, counted_lanes};
use crate::om::compact_lane::{AbrLane, CountedLane};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::CodecError;
use serde::Deserialize;
use wire::{DataBlockAbrReferenceLaneWire, DataBlockCountedIndexLaneWire};

mod borrowed_wires;
mod wire;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "DataBlockCountedIndexLaneWire")]
pub(in crate::native) struct DataBlockCountedIndexLane {
    id: String,
    data_block: String,
    ordinal: u32,
    frame: CountedLane<String, u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "DataBlockAbrReferenceLaneWire")]
pub(in crate::native) struct DataBlockAbrReferenceLane {
    pub(in crate::native) id: String,
    section_ordinal: u32,
    ordinal: u32,
    pub(in crate::native) frame: AbrLane<String, u64>,
    source_entry: String,
}

fn push_resolved_lanes<L, T>(
    output: &mut Vec<T>,
    entry_offset: u64,
    relative_offset: usize,
    lanes: impl IntoIterator<Item = L>,
    overflow_message: &'static str,
    mut build: impl FnMut(L, u64, usize, u32) -> Result<Option<T>, CodecError>,
) -> Result<(), CodecError> {
    let Some(source_base) = crate::om::checked_relocate(entry_offset, relative_offset) else {
        return Ok(());
    };
    let mut ordinal: usize = 0;
    for lane in lanes {
        let row_ordinal =
            u32::try_from(ordinal).map_err(|_| CodecError::malformed(overflow_message))?;
        if let Some(record) = build(lane, source_base, ordinal, row_ordinal)? {
            output.push(record);
            ordinal = ordinal
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed(overflow_message))?;
        }
    }
    Ok(())
}

pub(in crate::native) fn data_block_counted_index_lanes(
    container: &Container,
) -> Result<Vec<DataBlockCountedIndexLane>, CodecError> {
    let mut output = Vec::new();
    super::column_row::for_each_offset_store_section(
        container,
        |section_ordinal, _, entry_offset, _, records| {
            let block_count = records
                .len()
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("NX counted lane block count overflows"))?;
            for (record_ordinal, block) in records.iter().enumerate() {
                let block_ordinal = record_ordinal.checked_add(1_usize).ok_or_else(|| {
                    CodecError::malformed("NX counted lane block ordinal overflows")
                })?;
                push_resolved_lanes(
                    &mut output,
                    entry_offset,
                    block.offset,
                    counted_lanes(block.bytes)?,
                    "NX counted lane ordinal overflows u32",
                    |lane, source_base, ordinal, row_ordinal| {
                        let Some(frame) = lane.into_absolute(source_base).and_then(|lane| {
                            lane.try_resolve(|atom| {
                                control_index_data_block(section_ordinal, block_count, atom.value())
                            })
                        }) else {
                            return Ok(None);
                        };
                        Ok(Some(DataBlockCountedIndexLane {
                            id: format!(
                                "nx:om-data-block-counted-index-lanes-{section_ordinal}-{block_ordinal}:lane#{ordinal}"
                            ),
                            data_block: crate::container::OffsetBlockId::mint(
                                section_ordinal,
                                block_ordinal,
                            ),
                            ordinal: row_ordinal,
                            frame,
                        }))
                    },
                )?;
            }
            Ok(())
        },
    )?;
    Ok(output)
}

pub(in crate::native) fn data_block_abr_reference_lanes(
    container: &Container,
) -> Result<Vec<DataBlockAbrReferenceLane>, CodecError> {
    let mut output = Vec::new();
    super::column_row::for_each_offset_store_section(
        container,
        |section_ordinal, entry_name, entry_offset, storage, records| {
            let Some(storage_offset) = records.first().map(|record| record.offset) else {
                return Ok(());
            };
            let block_count = records
                .len()
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("NX ABR lane block count overflows"))?;
            push_resolved_lanes(
                &mut output,
                entry_offset,
                storage_offset,
                abr_lanes(storage),
                "NX ABR lane ordinal overflows u32",
                |lane, source_base, ordinal, row_ordinal| {
                    let Some(lane) = lane.into_absolute(source_base) else {
                        return Ok(None);
                    };
                    let Some(frame) = lane.try_resolve(|atom| {
                        Ok(control_index_data_block(
                            section_ordinal,
                            block_count,
                            atom.value(),
                        ))
                    })?
                    else {
                        return Ok(None);
                    };
                    let section_number = u32::try_from(section_ordinal).map_err(|_| {
                        CodecError::malformed("NX ABR lane section ordinal overflows u32")
                    })?;
                    Ok(Some(DataBlockAbrReferenceLane {
                        id: format!(
                            "nx:om-data-block-abr-reference-lanes-{section_ordinal}:lane#{ordinal}"
                        ),
                        section_ordinal: section_number,
                        ordinal: row_ordinal,
                        frame,
                        source_entry: entry_name.to_owned(),
                    }))
                },
            )
        },
    )?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use crate::test_support::test_om::offset_only_indexed_om_section;

    #[test]
    fn native_abr_lane_resolves_nullable_slots_within_its_offset_store() {
        let mut store = offset_only_indexed_om_section();
        let index_start = 8 + 1 + b"UGS::ModlFeature".len() + 1;
        let end_at = index_start + 3 * 4;
        let end = cadmpeg_core::decode::index_from_u32(u32::from_le_bytes(
            store[end_at..end_at + 4]
                .try_into()
                .expect("required invariant"),
        ));
        let mut lane = vec![0x11, 0x02];
        lane.extend_from_slice(&[0xff; 15]);
        lane.extend_from_slice(&[0x02, 0x11, b'A', b'B', b'R', 0xff, 0x03]);
        store.splice(end..end, lane.iter().copied());
        store[end_at..end_at + 4].copy_from_slice(
            &(u32::try_from(end + lane.len()).expect("fixture value fits u32")).to_le_bytes(),
        );
        let container = crate::test_support::test_prt::ug_part_container(store);

        let lanes =
            crate::native::om::compact_lane::data_block_abr_reference_lanes(&container).unwrap();
        assert_eq!(lanes.len(), 1);
        assert_eq!(
            lanes[0].frame.slots()[0]
                .atom
                .map(|target| target.atom.value()),
            Some(2)
        );
        assert_eq!(
            lanes[0].frame.slots()[0]
                .atom
                .map(|target| target.target.as_str()),
            Some("nx:om-data-blocks-0:block#2")
        );
        assert!(lanes[0].frame.slots()[1..]
            .iter()
            .all(|slot| slot.atom.is_none()));
        assert_eq!(lanes[0].frame.slots().len(), 16);
        assert_eq!(
            lanes[0].frame.slots()[0].offset,
            lanes[0].frame.offset() + 1
        );
    }
}
