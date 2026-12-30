// SPDX-License-Identifier: Apache-2.0
//! Compact-index column rows with positions derived from their wire layout.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::compact::{
    CheckedOffset, CompactIndexAtom, CompactIndexTarget, LocatedCompactIndex, PositionedIndex,
};
use super::discriminators::{
    u8_discriminator, IndexRowMode, LinkedIndexDiscriminator, LinkedIndexFlag,
};

pub(crate) mod scan;

u8_discriminator! {
    #[derive(PartialOrd, Ord)]
    pub(crate) ColumnRowSlot {
        Zero = 0,
        One = 1,
        Two = 2,
        Three = 3,
    }
    "ColumnRowSlot: expected 0..=3"; ALL
}

const INDEX_PREFIX: [u8; 3] = [0x2d, 0x02, 0x0b];
const INDEX_MIDDLE: [u8; 2] = [0x93, 0x8a];
const INDEX_SUFFIX: [u8; 9] = [0x00, 0x47, 0x04, 0x04, 0x01, 0xc0, 0x44, 0x04, 0x00];
const LINKED_PREFIX: [u8; 2] = [0x02, 0x0b];
const LINKED_MIDDLE: [u8; 2] = [0x93, 0x8c];
const TARGET_PREFIX: [u8; 5] = [0x02, 0x01, 0x01, 0x01, 0x16];
const TARGET_MIDDLE: [u8; 4] = [0xff, 0xff, 0x90, 0xfe];
pub(crate) const ROW_SUFFIX: [u8; 5] = [0x01, 0xc0, 0x44, 0x04, 0x00];

const INDEX_PREFIX_LEN: u8 = 3;
const INDEX_MIDDLE_LEN: u8 = 2;
const INDEX_SUFFIX_LEN: u8 = 9;
const LINKED_PREFIX_LEN: u8 = 2;
const LINKED_MIDDLE_LEN: u8 = 2;
const TARGET_PREFIX_LEN: u8 = 5;
const TARGET_MIDDLE_LEN: u8 = 4;
const ROW_SUFFIX_LEN: u8 = 5;

fn checked_positions<T, O: CheckedOffset, const N: usize>(
    indices: &[CompactIndexTarget<T>; N],
    mut offset: O,
) -> Option<[O; N]> {
    let mut out = [offset; N];
    for (slot, index) in out.iter_mut().zip(indices) {
        *slot = offset;
        offset = offset.checked_add_u16(u16::from(index.atom.byte_len()))?;
    }
    Some(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IndexRow<T = (), O = usize> {
    offset: O,
    first_index_offset: O,
    index_offsets: [O; 4],
    first_index: CompactIndexAtom,
    flag: LinkedIndexFlag,
    indices: [CompactIndexTarget<T>; 4],
}

impl<T, O> IndexRow<T, O> {
    fn indices_start(&self) -> u8 {
        [
            INDEX_PREFIX_LEN,
            self.first_index.byte_len(),
            INDEX_MIDDLE_LEN,
            1_u8,
        ]
        .into_iter()
        .sum()
    }
    fn byte_len(&self) -> u8 {
        self.indices_start()
            .wrapping_add(
                u8::try_from(super::compact::compact_targets_byte_len(
                    self.indices.iter().map(Some),
                ))
                .unwrap_or(u8::MAX),
            )
            .wrapping_add(INDEX_SUFFIX_LEN)
    }
    pub(crate) fn flag(&self) -> LinkedIndexFlag {
        self.flag
    }
}

impl<T, O: Copy> IndexRow<T, O> {
    pub(crate) fn offset(&self) -> O {
        self.offset
    }
    pub(crate) fn first_index(&self) -> LocatedCompactIndex<O> {
        LocatedCompactIndex {
            atom: self.first_index,
            offset: self.first_index_offset,
        }
    }
    pub(crate) fn indices(&self) -> [PositionedIndex<'_, T, O>; 4] {
        std::array::from_fn(|i| self.indices[i].positioned(self.index_offsets[i]))
    }
}

impl<T> IndexRow<T, usize> {
    pub(crate) fn into_absolute(self, base: u64) -> Option<IndexRow<T, u64>> {
        IndexRow::<T, u64>::new(
            self.first_index,
            self.flag,
            self.indices,
            super::checked_relocate(base, self.offset)?,
        )
    }
}

impl<O> IndexRow<(), O> {
    pub(crate) fn try_resolve<U>(
        self,
        resolve: impl FnMut(CompactIndexAtom) -> Option<U>,
    ) -> Option<IndexRow<U, O>> {
        Some(IndexRow {
            offset: self.offset,
            first_index_offset: self.first_index_offset,
            index_offsets: self.index_offsets,
            indices: super::compact::try_resolve_array(self.indices, resolve)?,
            first_index: self.first_index,
            flag: self.flag,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LinkedRow<T = (), O = usize> {
    offset: O,
    first_index_offset: O,
    target_index_offset: O,
    index_offsets: [O; 3],
    first_index: CompactIndexAtom,
    discriminator: LinkedIndexDiscriminator,
    target_index: CompactIndexTarget<T>,
    indices: [CompactIndexTarget<T>; 3],
    flag: LinkedIndexFlag,
    mode: IndexRowMode,
}

impl<T, O> LinkedRow<T, O> {
    fn indices_start(&self) -> u8 {
        [
            LINKED_PREFIX_LEN,
            self.first_index.byte_len(),
            LINKED_MIDDLE_LEN,
            1_u8,
            self.target_index.atom.byte_len(),
            TARGET_MIDDLE_LEN,
        ]
        .into_iter()
        .sum()
    }
    fn byte_len(&self) -> u8 {
        self.indices_start()
            .wrapping_add(
                u8::try_from(super::compact::compact_targets_byte_len(
                    self.indices.iter().map(Some),
                ))
                .unwrap_or(u8::MAX),
            )
            .wrapping_add(4_u8)
            .wrapping_add(ROW_SUFFIX_LEN)
    }
    pub(crate) fn discriminator(&self) -> LinkedIndexDiscriminator {
        self.discriminator
    }
    pub(crate) fn flag(&self) -> LinkedIndexFlag {
        self.flag
    }
    pub(crate) fn mode(&self) -> IndexRowMode {
        self.mode
    }
}

impl<T, O: Copy> LinkedRow<T, O> {
    pub(crate) fn offset(&self) -> O {
        self.offset
    }
    pub(crate) fn first_index(&self) -> LocatedCompactIndex<O> {
        LocatedCompactIndex {
            atom: self.first_index,
            offset: self.first_index_offset,
        }
    }
    pub(crate) fn target_index(&self) -> PositionedIndex<'_, T, O> {
        self.target_index.positioned(self.target_index_offset)
    }
    pub(crate) fn indices(&self) -> [PositionedIndex<'_, T, O>; 3] {
        std::array::from_fn(|i| self.indices[i].positioned(self.index_offsets[i]))
    }
}

impl<T> LinkedRow<T, usize> {
    pub(crate) fn into_absolute(self, base: u64) -> Option<LinkedRow<T, u64>> {
        LinkedRow::<T, u64>::new(
            self.first_index,
            self.discriminator,
            self.target_index,
            self.indices,
            self.flag,
            self.mode,
            super::checked_relocate(base, self.offset)?,
        )
    }
}

impl<O> LinkedRow<(), O> {
    pub(crate) fn try_resolve<U>(
        self,
        mut resolve: impl FnMut(CompactIndexAtom) -> Option<U>,
    ) -> Option<LinkedRow<U, O>> {
        let target_index = self.target_index.try_resolve(&mut resolve)?;
        Some(LinkedRow {
            offset: self.offset,
            first_index_offset: self.first_index_offset,
            target_index_offset: self.target_index_offset,
            index_offsets: self.index_offsets,
            indices: super::compact::try_resolve_array(self.indices, resolve)?,
            first_index: self.first_index,
            discriminator: self.discriminator,
            flag: self.flag,
            mode: self.mode,
            target_index,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TargetRow<T = (), O = usize> {
    offset: O,
    target_index_offset: O,
    index_offsets: [O; 3],
    target_index: CompactIndexTarget<T>,
    indices: [CompactIndexTarget<T>; 3],
    mode: IndexRowMode,
}

impl<T, O> TargetRow<T, O> {
    fn indices_start(&self) -> u8 {
        [
            TARGET_PREFIX_LEN,
            self.target_index.atom.byte_len(),
            TARGET_MIDDLE_LEN,
        ]
        .into_iter()
        .sum()
    }
    fn byte_len(&self) -> u8 {
        self.indices_start()
            .wrapping_add(
                u8::try_from(super::compact::compact_targets_byte_len(
                    self.indices.iter().map(Some),
                ))
                .unwrap_or(u8::MAX),
            )
            .wrapping_add(4_u8)
            .wrapping_add(ROW_SUFFIX_LEN)
    }
    pub(crate) fn mode(&self) -> IndexRowMode {
        self.mode
    }
}

impl<T, O: Copy> TargetRow<T, O> {
    pub(crate) fn offset(&self) -> O {
        self.offset
    }
    pub(crate) fn target_index(&self) -> PositionedIndex<'_, T, O> {
        self.target_index.positioned(self.target_index_offset)
    }
    pub(crate) fn indices(&self) -> [PositionedIndex<'_, T, O>; 3] {
        std::array::from_fn(|i| self.indices[i].positioned(self.index_offsets[i]))
    }
}

impl<T> TargetRow<T, usize> {
    pub(crate) fn into_absolute(self, base: u64) -> Option<TargetRow<T, u64>> {
        TargetRow::<T, u64>::new(
            self.target_index,
            self.indices,
            self.mode,
            super::checked_relocate(base, self.offset)?,
        )
    }
}

impl<O> TargetRow<(), O> {
    pub(crate) fn try_resolve<U>(
        self,
        mut resolve: impl FnMut(CompactIndexAtom) -> Option<U>,
    ) -> Option<TargetRow<U, O>> {
        let target_index = self.target_index.try_resolve(&mut resolve)?;
        Some(TargetRow {
            offset: self.offset,
            target_index_offset: self.target_index_offset,
            index_offsets: self.index_offsets,
            indices: super::compact::try_resolve_array(self.indices, resolve)?,
            mode: self.mode,
            target_index,
        })
    }
}

macro_rules! checked_origins {
    ($offset:ty) => {
        impl<T> IndexRow<T, $offset> {
            pub(crate) fn new(
                first_index: CompactIndexAtom,
                flag: LinkedIndexFlag,
                indices: [CompactIndexTarget<T>; 4],
                offset: $offset,
            ) -> Option<Self> {
                let first_index_offset = offset.checked_add(<$offset>::from(INDEX_PREFIX_LEN))?;
                let mut row = Self {
                    offset,
                    first_index_offset,
                    index_offsets: [offset; 4],
                    first_index,
                    flag,
                    indices,
                };
                let indices_offset = offset.checked_add(<$offset>::from(row.indices_start()))?;
                row.index_offsets = checked_positions(&row.indices, indices_offset)?;
                offset.checked_add(<$offset>::from(row.byte_len()))?;
                Some(row)
            }
        }
        impl<T> LinkedRow<T, $offset> {
            pub(crate) fn new(
                first_index: CompactIndexAtom,
                discriminator: LinkedIndexDiscriminator,
                target_index: CompactIndexTarget<T>,
                indices: [CompactIndexTarget<T>; 3],
                flag: LinkedIndexFlag,
                mode: IndexRowMode,
                offset: $offset,
            ) -> Option<Self> {
                let first_index_offset = offset.checked_add(<$offset>::from(LINKED_PREFIX_LEN))?;
                let target_start: u8 = [
                    LINKED_PREFIX_LEN,
                    first_index.byte_len(),
                    LINKED_MIDDLE_LEN,
                    1_u8,
                ]
                .into_iter()
                .sum();
                let target_index_offset = offset.checked_add(<$offset>::from(target_start))?;
                let mut row = Self {
                    offset,
                    first_index_offset,
                    target_index_offset,
                    index_offsets: [offset; 3],
                    first_index,
                    discriminator,
                    target_index,
                    indices,
                    flag,
                    mode,
                };
                let indices_offset = offset.checked_add(<$offset>::from(row.indices_start()))?;
                row.index_offsets = checked_positions(&row.indices, indices_offset)?;
                offset.checked_add(<$offset>::from(row.byte_len()))?;
                Some(row)
            }
        }
        impl<T> TargetRow<T, $offset> {
            pub(crate) fn new(
                target_index: CompactIndexTarget<T>,
                indices: [CompactIndexTarget<T>; 3],
                mode: IndexRowMode,
                offset: $offset,
            ) -> Option<Self> {
                let target_index_offset = offset.checked_add(<$offset>::from(TARGET_PREFIX_LEN))?;
                let mut row = Self {
                    offset,
                    target_index_offset,
                    index_offsets: [offset; 3],
                    target_index,
                    indices,
                    mode,
                };
                let indices_offset = offset.checked_add(<$offset>::from(row.indices_start()))?;
                row.index_offsets = checked_positions(&row.indices, indices_offset)?;
                offset.checked_add(<$offset>::from(row.byte_len()))?;
                Some(row)
            }
        }
    };
}
checked_origins!(usize);
checked_origins!(u64);

#[cfg(test)]
mod tests;
