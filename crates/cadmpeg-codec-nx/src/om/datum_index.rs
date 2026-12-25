// SPDX-License-Identifier: Apache-2.0
//! Terminal datum-plane index lanes with derived token positions.

use super::compact::NullableCompactIndex;
use super::compact::{CompactIndexAtom, CountedIndexMembers, LocatedCompactIndex};
use cadmpeg_core::decode::View;
use std::ops::Add;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DatumIndexLane<O = usize> {
    offset: O,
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
        7 + self
            .indices
            .as_slice()
            .iter()
            .map(|atom| u16::from(atom.byte_len()))
            .sum::<u16>()
    }
}

impl<O: Copy + Add<Output = O> + From<u16>> DatumIndexLane<O> {
    pub(crate) fn offset(&self) -> O {
        self.offset
    }
    pub(crate) fn indices(&self) -> impl Iterator<Item = LocatedCompactIndex<O>> + Clone + '_ {
        let mut offset = self.offset + O::from(2);
        self.indices.as_slice().iter().map(move |atom| {
            let token = LocatedCompactIndex {
                atom: *atom,
                offset,
            };
            offset = offset + O::from(u16::from(atom.byte_len()));
            token
        })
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
                let lane = Self {
                    offset,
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
            indices: self.indices,
            trailer: self.trailer,
        }
    }
}

/// Decode unique datum-plane index lanes ending at the logical payload boundary.
pub(crate) fn scan(bytes: &[u8]) -> Vec<DatumIndexLane> {
    let mut lanes = Vec::new();
    for start in bytes
        .len()
        .checked_sub(7)
        .into_iter()
        .flat_map(|last| 0..last)
    {
        if bytes[start] != 0x01 {
            continue;
        }
        let declared_count = bytes[start + 1];
        if declared_count < 2 {
            continue;
        }
        let mut scan_at = start + 2;
        let mut complete = true;
        for _ in 1..declared_count {
            let Some(token) =
                NullableCompactIndex::read(bytes, scan_at).filter(|token| token.atom.is_some())
            else {
                complete = false;
                break;
            };
            scan_at += token.raw().len();
        }
        if !complete || bytes.get(scan_at) != Some(&0x00) || scan_at + 5 != bytes.len() {
            continue;
        }
        let mut indices = Vec::new();
        let mut at = start + 2;
        for _ in 1..declared_count {
            let Some(token) = LocatedCompactIndex::read(&bytes[..scan_at], at) else {
                break;
            };
            at += token.atom.raw().len();
            indices.push(token.atom);
        }
        if indices.len() != usize::from(declared_count - 1) {
            continue;
        }
        let Some(indices) = CountedIndexMembers::new(indices).ok() else {
            continue;
        };
        let Some(trailer) = View::u32_be_at(bytes, scan_at + 1) else {
            continue;
        };
        if let Some(lane) = DatumIndexLane::<usize>::new(indices, trailer, start) {
            lanes.push(lane);
        }
    }
    lanes
}
