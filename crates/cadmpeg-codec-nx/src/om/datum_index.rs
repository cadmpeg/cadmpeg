// SPDX-License-Identifier: Apache-2.0
//! Terminal datum-plane index lanes with derived token positions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use super::compact::{CheckedOffset, CompactIndexAtom, CountedIndexMembers, LocatedCompactIndex};
use cadmpeg_core::decode::View;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DatumIndexLane<O = usize> {
    offset: O,
    indices_offset: O,
    indices: CountedIndexMembers<CompactIndexAtom, 1>,
    trailer: u32,
}

impl<O> DatumIndexLane<O> {
    pub(crate) fn declared_count(&self) -> u8 {
        self.indices.declared_count()
    }
    pub(crate) fn trailer(&self) -> u32 {
        self.trailer
    }
    fn byte_len(&self) -> u16 {
        [
            7_u16,
            self.indices
                .as_slice()
                .iter()
                .map(|atom| u16::from(atom.byte_len()))
                .sum::<u16>(),
        ]
        .into_iter()
        .sum()
    }
}

impl<O: CheckedOffset> DatumIndexLane<O> {
    pub(crate) fn offset(&self) -> O {
        self.offset
    }
    pub(crate) fn indices(&self) -> impl Iterator<Item = LocatedCompactIndex<O>> + Clone + '_ {
        super::compact::positioned_compact_stream(
            self.indices.as_slice(),
            self.indices_offset,
            |atom| usize::from(atom.byte_len()),
            |atom, offset| LocatedCompactIndex {
                atom: *atom,
                offset,
            },
        )
    }
}

macro_rules! checked_origin {
    ($offset:ty) => {
        impl DatumIndexLane<$offset> {
            pub(crate) fn new(
                indices: CountedIndexMembers<CompactIndexAtom, 1>,
                trailer: u32,
                offset: $offset,
            ) -> Option<Self> {
                let indices_offset = offset.checked_add(2)?;
                let lane = Self {
                    offset,
                    indices_offset,
                    indices,
                    trailer,
                };
                offset.checked_add(<$offset>::from(lane.byte_len()))?;
                Some(lane)
            }
        }
    };
}
checked_origin!(usize);
checked_origin!(u64);

impl DatumIndexLane<usize> {
    pub(crate) fn into_u64(self) -> DatumIndexLane<u64> {
        DatumIndexLane {
            offset: cadmpeg_core::decode::u64_from_index(self.offset),
            indices_offset: cadmpeg_core::decode::u64_from_index(self.indices_offset),
            indices: self.indices,
            trailer: self.trailer,
        }
    }
}

pub(crate) fn scan(bytes: &[u8]) -> Vec<DatumIndexLane> {
    let mut lanes = Vec::new();
    for start in bytes
        .len()
        .checked_sub(7)
        .into_iter()
        .flat_map(|last| 0..last)
    {
        if bytes.get(start) != Some(&0x01) {
            continue;
        }
        let Some(&declared_count) = start.checked_add(1_usize).and_then(|i| bytes.get(i)) else {
            continue;
        };
        if declared_count < 2 {
            continue;
        }
        let Some(mut at) = start.checked_add(2_usize) else {
            continue;
        };
        let Some(expected) = declared_count.checked_sub(1_u8) else {
            continue;
        };
        let mut indices = Vec::new();
        let mut complete = true;
        for _ in 1..declared_count {
            let Some(atom) = bytes.get(at..).and_then(CompactIndexAtom::read) else {
                complete = false;
                break;
            };
            let Some(next) = at.checked_add(atom.raw().len()) else {
                complete = false;
                break;
            };
            at = next;
            indices.push(atom);
        }
        if !complete
            || bytes.get(at) != Some(&0x00)
            || at.checked_add(5_usize) != Some(bytes.len())
            || indices.len() != usize::from(expected)
        {
            continue;
        }
        let Some(indices) = CountedIndexMembers::new(indices).ok() else {
            continue;
        };
        let Some(trailer) = at
            .checked_add(1_usize)
            .and_then(|offset| View::u32_be_at(bytes, offset))
        else {
            continue;
        };
        if let Some(lane) = DatumIndexLane::<usize>::new(indices, trailer, start) {
            lanes.push(lane);
        }
    }
    lanes
}
