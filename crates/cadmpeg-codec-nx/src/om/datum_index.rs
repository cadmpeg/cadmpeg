// SPDX-License-Identifier: Apache-2.0
//! Terminal datum-plane index lanes with derived token positions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use super::compact::{
    byte_len_sum, CheckedOffset, CompactIndexAtom, CountedIndexMembers, LocatedCompactIndex,
};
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
    fn byte_len(&self) -> Option<u16> {
        let indices = byte_len_sum(self.indices.as_slice(), |atom| atom.raw().len());
        u16::try_from(indices).ok()?.checked_add(7_u16)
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
                offset.checked_add(<$offset>::from(lane.byte_len()?))?;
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
        let Some((indices, at)) =
            CountedIndexMembers::read_prefixed(bytes, start, CompactIndexAtom::read_sized)
        else {
            continue;
        };
        if bytes.get(at) != Some(&0x00) || at.checked_add(5_usize) != Some(bytes.len()) {
            continue;
        }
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
