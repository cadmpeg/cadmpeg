// SPDX-License-Identifier: Apache-2.0
//! Existing flat wire fields for complete column-row frames and shared row encodings.

use cadmpeg_ir::native::bytes::NativeBytes;

use super::{DataBlockColumnRow, IndexRow, LinkedRow, TargetRow};
use crate::om::compact::{atom, row_indices, CompactIndexTarget, RawCompactIndex};
use crate::om::discriminators::{IndexRowMode, LinkedIndexDiscriminator, LinkedIndexFlag};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::native::om) struct LinkedRowEncodingWire<R> {
    pub(in crate::native::om) discriminator: LinkedIndexDiscriminator,
    pub(in crate::native::om) target_index: u32,
    pub(in crate::native::om) raw_target_index: R,
    pub(in crate::native::om) target_index_source_offset: u64,
    pub(in crate::native::om) indices: [u32; 3],
    pub(in crate::native::om) raw_indices: [R; 3],
    pub(in crate::native::om) index_source_offsets: [u64; 3],
    pub(in crate::native::om) flag: LinkedIndexFlag,
    pub(in crate::native::om) mode: IndexRowMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::native::om) struct TargetRowEncodingWire<R> {
    pub(in crate::native::om) target_index: u32,
    pub(in crate::native::om) raw_target_index: R,
    pub(in crate::native::om) target_index_source_offset: u64,
    pub(in crate::native::om) indices: [u32; 3],
    pub(in crate::native::om) raw_indices: [R; 3],
    pub(in crate::native::om) index_source_offsets: [u64; 3],
    pub(in crate::native::om) mode: IndexRowMode,
}

impl LinkedRowEncodingWire<RawCompactIndex> {
    pub(in crate::native::om) fn from_borrowed<T>(row: &LinkedRow<T, u64>) -> Self {
        Self {
            discriminator: row.discriminator(),
            target_index: row.target_index().atom.value(),
            raw_target_index: RawCompactIndex(row.target_index().atom),
            target_index_source_offset: row.target_index().offset,
            indices: row.indices().map(|index| index.atom.value()),
            raw_indices: row.indices().map(|index| RawCompactIndex(index.atom)),
            index_source_offsets: row.indices().map(|index| index.offset),
            flag: row.flag(),
            mode: row.mode(),
        }
    }
}

impl TargetRowEncodingWire<RawCompactIndex> {
    pub(in crate::native::om) fn from_borrowed<T>(row: &TargetRow<T, u64>) -> Self {
        Self {
            target_index: row.target_index().atom.value(),
            raw_target_index: RawCompactIndex(row.target_index().atom),
            target_index_source_offset: row.target_index().offset,
            indices: row.indices().map(|index| index.atom.value()),
            raw_indices: row.indices().map(|index| RawCompactIndex(index.atom)),
            index_source_offsets: row.indices().map(|index| index.offset),
            mode: row.mode(),
        }
    }
}

#[cfg(test)]
impl LinkedRowEncodingWire<NativeBytes<Vec<u8>>> {
    pub(in crate::native::om) fn from_owned<T>(row: &LinkedRow<T, u64>) -> Self {
        Self {
            discriminator: row.discriminator(),
            target_index: row.target_index().atom.value(),
            raw_target_index: row.target_index().atom.raw().to_vec().into(),
            target_index_source_offset: row.target_index().offset,
            indices: row.indices().map(|index| index.atom.value()),
            raw_indices: row.indices().map(|index| index.atom.raw().to_vec().into()),
            index_source_offsets: row.indices().map(|index| index.offset),
            flag: row.flag(),
            mode: row.mode(),
        }
    }
}

#[cfg(test)]
impl TargetRowEncodingWire<NativeBytes<Vec<u8>>> {
    pub(in crate::native::om) fn from_owned<T>(row: &TargetRow<T, u64>) -> Self {
        Self {
            target_index: row.target_index().atom.value(),
            raw_target_index: row.target_index().atom.raw().to_vec().into(),
            target_index_source_offset: row.target_index().offset,
            indices: row.indices().map(|index| index.atom.value()),
            raw_indices: row.indices().map(|index| index.atom.raw().to_vec().into()),
            index_source_offsets: row.indices().map(|index| index.offset),
            mode: row.mode(),
        }
    }
}

fn check_offset(actual: u64, expected: u64, label: &str) -> Result<(), String> {
    if actual != expected {
        return Err(format!("{label} differs from the row layout"));
    }
    Ok(())
}

fn check_offsets<const N: usize>(actual: [u64; N], expected: [u64; N]) -> Result<(), String> {
    if actual != expected {
        return Err("index_source_offsets differ from the row layout".into());
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(in crate::native::om) struct TargetFieldsRef<'a> {
    pub(in crate::native::om) target_index: u32,
    pub(in crate::native::om) raw_target_index: &'a [u8],
    pub(in crate::native::om) target_index_source_offset: u64,
    pub(in crate::native::om) indices: &'a [u32; 3],
    pub(in crate::native::om) raw_indices: &'a [NativeBytes<Vec<u8>>; 3],
    pub(in crate::native::om) index_source_offsets: [u64; 3],
    pub(in crate::native::om) mode: IndexRowMode,
}

impl LinkedRowEncodingWire<NativeBytes<Vec<u8>>> {
    pub(in crate::native::om) fn target_fields(&self) -> TargetFieldsRef<'_> {
        TargetFieldsRef {
            target_index: self.target_index,
            raw_target_index: &self.raw_target_index,
            target_index_source_offset: self.target_index_source_offset,
            indices: &self.indices,
            raw_indices: &self.raw_indices,
            index_source_offsets: self.index_source_offsets,
            mode: self.mode,
        }
    }
}

impl TargetRowEncodingWire<NativeBytes<Vec<u8>>> {
    pub(in crate::native::om) fn target_fields(&self) -> TargetFieldsRef<'_> {
        TargetFieldsRef {
            target_index: self.target_index,
            raw_target_index: &self.raw_target_index,
            target_index_source_offset: self.target_index_source_offset,
            indices: &self.indices,
            raw_indices: &self.raw_indices,
            index_source_offsets: self.index_source_offsets,
            mode: self.mode,
        }
    }
}

fn compact_targets_3<T>(
    indices: &[u32; 3],
    raw_indices: &[NativeBytes<Vec<u8>>; 3],
    targets: [T; 3],
) -> Result<[CompactIndexTarget<T>; 3], String> {
    let [a0, a1, a2] = row_indices(indices, raw_indices);
    let [t0, t1, t2] = targets;
    Ok([
        CompactIndexTarget {
            atom: a0?,
            target: t0,
        },
        CompactIndexTarget {
            atom: a1?,
            target: t1,
        },
        CompactIndexTarget {
            atom: a2?,
            target: t2,
        },
    ])
}

fn compact_targets_4<T>(
    indices: &[u32; 4],
    raw_indices: &[NativeBytes<Vec<u8>>; 4],
    targets: [T; 4],
) -> Result<[CompactIndexTarget<T>; 4], String> {
    let [a0, a1, a2, a3] = row_indices(indices, raw_indices);
    let [t0, t1, t2, t3] = targets;
    Ok([
        CompactIndexTarget {
            atom: a0?,
            target: t0,
        },
        CompactIndexTarget {
            atom: a1?,
            target: t1,
        },
        CompactIndexTarget {
            atom: a2?,
            target: t2,
        },
        CompactIndexTarget {
            atom: a3?,
            target: t3,
        },
    ])
}

#[derive(Clone, Copy)]
pub(in crate::native::om) struct IndexRowQuad<'a> {
    pub(in crate::native::om) indices: &'a [u32; 4],
    pub(in crate::native::om) raw: &'a [NativeBytes<Vec<u8>>; 4],
    pub(in crate::native::om) offsets: [u64; 4],
}

pub(in crate::native::om) fn build_index_row<T>(
    first: (u32, &[u8], u64),
    flag: u8,
    indices: IndexRowQuad<'_>,
    targets: [T; 4],
    source_offset: u64,
) -> Result<IndexRow<T, u64>, String> {
    let indices_out = compact_targets_4(indices.indices, indices.raw, targets)?;
    let first_atom = atom(first.0, first.1, "first_index/raw_first_index")?;
    let flag = LinkedIndexFlag::try_from(flag).map_err(|_| "flag: must be 3 or 7")?;
    let frame = IndexRow::<T, u64>::new(first_atom, flag, indices_out, source_offset)
        .ok_or("source_offset: row extent overflows")?;
    check_offset(
        frame.first_index().offset,
        first.2,
        "first_index_source_offset",
    )?;
    check_offsets(frame.indices().map(|index| index.offset), indices.offsets)?;
    Ok(frame)
}

pub(in crate::native::om) fn build_linked_row<T>(
    first: (u32, &[u8], &str, u64),
    discriminator: LinkedIndexDiscriminator,
    flag: LinkedIndexFlag,
    fields: TargetFieldsRef<'_>,
    targets: (T, [T; 3]),
    source_offset: u64,
    overflow_field: &str,
) -> Result<LinkedRow<T, u64>, String> {
    let indices = compact_targets_3(fields.indices, fields.raw_indices, targets.1)?;
    let first_atom = atom(first.0, first.1, first.2)?;
    let target = CompactIndexTarget {
        atom: atom(
            fields.target_index,
            fields.raw_target_index,
            "target_index/raw_target_index",
        )?,
        target: targets.0,
    };
    let frame = LinkedRow::<T, u64>::new(
        first_atom,
        discriminator,
        target,
        indices,
        flag,
        fields.mode,
        source_offset,
    )
    .ok_or_else(|| format!("{overflow_field}: row extent overflows"))?;
    check_offset(
        frame.first_index().offset,
        first.3,
        "first_index_source_offset",
    )?;
    check_offset(
        frame.target_index().offset,
        fields.target_index_source_offset,
        "target_index_source_offset",
    )?;
    check_offsets(
        frame.indices().map(|index| index.offset),
        fields.index_source_offsets,
    )?;
    Ok(frame)
}

pub(in crate::native::om) fn build_target_row<T>(
    fields: TargetFieldsRef<'_>,
    targets: (T, [T; 3]),
    source_offset: u64,
    overflow_field: &str,
) -> Result<TargetRow<T, u64>, String> {
    let indices = compact_targets_3(fields.indices, fields.raw_indices, targets.1)?;
    let target = CompactIndexTarget {
        atom: atom(
            fields.target_index,
            fields.raw_target_index,
            "target_index/raw_target_index",
        )?,
        target: targets.0,
    };
    let frame = TargetRow::<T, u64>::new(target, indices, fields.mode, source_offset)
        .ok_or_else(|| format!("{overflow_field}: row extent overflows"))?;
    check_offset(
        frame.target_index().offset,
        fields.target_index_source_offset,
        "target_index_source_offset",
    )?;
    check_offsets(
        frame.indices().map(|index| index.offset),
        fields.index_source_offsets,
    )?;
    Ok(frame)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ColumnRowMetaWire {
    id: String,
    section_ordinal: u32,
    ordinal: u32,
    source_entry: String,
    opening_data_block: String,
    opening_block_offset: u32,
    source_offset: u64,
}

#[cfg(test)]
impl ColumnRowMetaWire {
    fn from_parts(
        id: String,
        section_ordinal: u32,
        ordinal: u32,
        source_entry: String,
        opening_data_block: String,
        opening_block_offset: u32,
        source_offset: u64,
    ) -> Self {
        Self {
            id,
            section_ordinal,
            ordinal,
            source_entry,
            opening_data_block,
            opening_block_offset,
            source_offset,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TargetAndIndicesWire {
    #[serde(flatten)]
    encoding: TargetRowEncodingWire<NativeBytes<Vec<u8>>>,
    data_blocks: [String; 4],
}

#[cfg(test)]
impl TargetAndIndicesWire {
    fn from_parts(
        target: &crate::om::compact::PositionedIndex<'_, String, u64>,
        indices: &[crate::om::compact::PositionedIndex<'_, String, u64>; 3],
        mode: IndexRowMode,
    ) -> Self {
        Self {
            encoding: TargetRowEncodingWire {
                target_index: target.atom.value(),
                raw_target_index: target.atom.raw().to_vec().into(),
                target_index_source_offset: target.offset,
                indices: indices.each_ref().map(|index| index.atom.value()),
                raw_indices: indices
                    .each_ref()
                    .map(|index| index.atom.raw().to_vec().into()),
                index_source_offsets: indices.each_ref().map(|index| index.offset),
                mode,
            },
            data_blocks: [
                target.target.clone(),
                indices[0].target.clone(),
                indices[1].target.clone(),
                indices[2].target.clone(),
            ],
        }
    }
}

fn split_target_blocks(blocks: [String; 4]) -> (String, [String; 3]) {
    let [target, a, b, c] = blocks;
    (target, [a, b, c])
}

#[cfg(test)]
fn owned_atom(atom: crate::om::compact::CompactIndexAtom) -> (u32, NativeBytes<Vec<u8>>) {
    (atom.value(), atom.raw().to_vec().into())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct DataBlockIndexRowWire {
    #[serde(flatten)]
    meta: ColumnRowMetaWire,
    first_index: u32,
    raw_first_index: NativeBytes<Vec<u8>>,
    flag: u8,
    indices: [u32; 4],
    raw_indices: [NativeBytes<Vec<u8>>; 4],
    data_blocks: [String; 4],
    first_index_source_offset: u64,
    index_source_offsets: [u64; 4],
}

impl<'de> Deserialize<'de> for DataBlockColumnRow<IndexRow<String, u64>> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        DataBlockIndexRowWire::deserialize(deserializer)?
            .try_into()
            .map_err(serde::de::Error::custom)
    }
}

impl<'de> Deserialize<'de> for DataBlockColumnRow<LinkedRow<String, u64>> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        DataBlockLinkedIndexRowWire::deserialize(deserializer)?
            .try_into()
            .map_err(serde::de::Error::custom)
    }
}

impl<'de> Deserialize<'de> for DataBlockColumnRow<TargetRow<String, u64>> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        DataBlockTargetIndexRowWire::deserialize(deserializer)?
            .try_into()
            .map_err(serde::de::Error::custom)
    }
}

impl TryFrom<DataBlockIndexRowWire> for DataBlockColumnRow<IndexRow<String, u64>> {
    type Error = String;
    fn try_from(wire: DataBlockIndexRowWire) -> Result<Self, Self::Error> {
        let frame = build_index_row(
            (
                wire.first_index,
                &wire.raw_first_index,
                wire.first_index_source_offset,
            ),
            wire.flag,
            IndexRowQuad {
                indices: &wire.indices,
                raw: &wire.raw_indices,
                offsets: wire.index_source_offsets,
            },
            wire.data_blocks,
            wire.meta.source_offset,
        )?;
        Ok(Self {
            frame,
            id: wire.meta.id,
            section_ordinal: wire.meta.section_ordinal,
            ordinal: wire.meta.ordinal,
            source_entry: wire.meta.source_entry,
            opening_data_block: wire.meta.opening_data_block,
            opening_block_offset: wire.meta.opening_block_offset,
        })
    }
}

#[cfg(test)]
impl From<DataBlockColumnRow<IndexRow<String, u64>>> for DataBlockIndexRowWire {
    fn from(value: DataBlockColumnRow<IndexRow<String, u64>>) -> Self {
        let (first_index, raw_first_index) = owned_atom(value.frame.first_index().atom);
        Self {
            meta: ColumnRowMetaWire::from_parts(
                value.id,
                value.section_ordinal,
                value.ordinal,
                value.source_entry,
                value.opening_data_block,
                value.opening_block_offset,
                value.frame.offset(),
            ),
            first_index,
            raw_first_index,
            first_index_source_offset: value.frame.first_index().offset,
            indices: value.frame.indices().map(|index| index.atom.value()),
            raw_indices: value
                .frame
                .indices()
                .map(|index| index.atom.raw().to_vec().into()),
            index_source_offsets: value.frame.indices().map(|index| index.offset),
            data_blocks: value.frame.indices().map(|index| index.target.clone()),
            flag: u8::from(value.frame.flag()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct DataBlockLinkedIndexRowWire {
    #[serde(flatten)]
    meta: ColumnRowMetaWire,
    first_index: u32,
    raw_first_index: NativeBytes<Vec<u8>>,
    discriminator: LinkedIndexDiscriminator,
    #[serde(flatten)]
    tail: TargetAndIndicesWire,
    flag: LinkedIndexFlag,
    first_index_source_offset: u64,
}

impl TryFrom<DataBlockLinkedIndexRowWire> for DataBlockColumnRow<LinkedRow<String, u64>> {
    type Error = String;
    fn try_from(wire: DataBlockLinkedIndexRowWire) -> Result<Self, Self::Error> {
        let frame = build_linked_row(
            (
                wire.first_index,
                &wire.raw_first_index,
                "first_index/raw_first_index",
                wire.first_index_source_offset,
            ),
            wire.discriminator,
            wire.flag,
            wire.tail.encoding.target_fields(),
            split_target_blocks(wire.tail.data_blocks),
            wire.meta.source_offset,
            "source_offset",
        )?;
        Ok(Self {
            frame,
            id: wire.meta.id,
            section_ordinal: wire.meta.section_ordinal,
            ordinal: wire.meta.ordinal,
            source_entry: wire.meta.source_entry,
            opening_data_block: wire.meta.opening_data_block,
            opening_block_offset: wire.meta.opening_block_offset,
        })
    }
}

#[cfg(test)]
impl From<DataBlockColumnRow<LinkedRow<String, u64>>> for DataBlockLinkedIndexRowWire {
    fn from(value: DataBlockColumnRow<LinkedRow<String, u64>>) -> Self {
        let (first_index, raw_first_index) = owned_atom(value.frame.first_index().atom);
        Self {
            meta: ColumnRowMetaWire::from_parts(
                value.id,
                value.section_ordinal,
                value.ordinal,
                value.source_entry,
                value.opening_data_block,
                value.opening_block_offset,
                value.frame.offset(),
            ),
            first_index,
            raw_first_index,
            first_index_source_offset: value.frame.first_index().offset,
            discriminator: value.frame.discriminator(),
            flag: value.frame.flag(),
            tail: TargetAndIndicesWire::from_parts(
                &value.frame.target_index(),
                &value.frame.indices(),
                value.frame.mode(),
            ),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct DataBlockTargetIndexRowWire {
    #[serde(flatten)]
    meta: ColumnRowMetaWire,
    #[serde(flatten)]
    tail: TargetAndIndicesWire,
}

impl TryFrom<DataBlockTargetIndexRowWire> for DataBlockColumnRow<TargetRow<String, u64>> {
    type Error = String;
    fn try_from(wire: DataBlockTargetIndexRowWire) -> Result<Self, Self::Error> {
        let frame = build_target_row(
            wire.tail.encoding.target_fields(),
            split_target_blocks(wire.tail.data_blocks),
            wire.meta.source_offset,
            "source_offset",
        )?;
        Ok(Self {
            frame,
            id: wire.meta.id,
            section_ordinal: wire.meta.section_ordinal,
            ordinal: wire.meta.ordinal,
            source_entry: wire.meta.source_entry,
            opening_data_block: wire.meta.opening_data_block,
            opening_block_offset: wire.meta.opening_block_offset,
        })
    }
}

#[cfg(test)]
impl From<DataBlockColumnRow<TargetRow<String, u64>>> for DataBlockTargetIndexRowWire {
    fn from(value: DataBlockColumnRow<TargetRow<String, u64>>) -> Self {
        Self {
            meta: ColumnRowMetaWire::from_parts(
                value.id,
                value.section_ordinal,
                value.ordinal,
                value.source_entry,
                value.opening_data_block,
                value.opening_block_offset,
                value.frame.offset(),
            ),
            tail: TargetAndIndicesWire::from_parts(
                &value.frame.target_index(),
                &value.frame.indices(),
                value.frame.mode(),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::DataBlockIndexRow;
    use super::super::DataBlockLinkedIndexRow;
    use super::super::DataBlockTargetIndexRow;
    use crate::test_support::test_wire::check_wire;

    #[test]
    fn column_rows_keep_wire_order_and_reject_mismatched_tokens() {
        check_wire::<DataBlockIndexRow>(
            r#"{"id":"row","section_ordinal":0,"ordinal":0,"first_index":1,"raw_first_index":"01","flag":3,"indices":[2,3,4,5],"raw_indices":["02","03","04","05"],"data_blocks":["a","b","c","d"],"source_entry":"entry","opening_data_block":"opening","opening_block_offset":0,"source_offset":10,"first_index_source_offset":13,"index_source_offsets":[17,18,19,20]}"#,
            "raw_first_index",
            cadmpeg_core::json!("ff"),
        );
        check_wire::<DataBlockLinkedIndexRow>(
            r#"{"id":"row","section_ordinal":0,"ordinal":0,"first_index":1,"raw_first_index":"01","discriminator":22,"target_index":2,"raw_target_index":"02","indices":[3,4,5],"raw_indices":["03","04","05"],"data_blocks":["a","b","c","d"],"flag":3,"mode":4,"source_entry":"entry","opening_data_block":"opening","opening_block_offset":0,"source_offset":10,"first_index_source_offset":12,"target_index_source_offset":16,"index_source_offsets":[21,22,23]}"#,
            "raw_target_index",
            cadmpeg_core::json!("03"),
        );
        check_wire::<DataBlockTargetIndexRow>(
            r#"{"id":"row","section_ordinal":0,"ordinal":0,"target_index":2,"raw_target_index":"02","indices":[3,4,5],"raw_indices":["03","04","05"],"data_blocks":["a","b","c","d"],"mode":7,"source_entry":"entry","opening_data_block":"opening","opening_block_offset":0,"source_offset":10,"target_index_source_offset":15,"index_source_offsets":[20,21,22]}"#,
            "raw_indices",
            cadmpeg_core::json!(["03", "04", "06"]),
        );
    }
}
