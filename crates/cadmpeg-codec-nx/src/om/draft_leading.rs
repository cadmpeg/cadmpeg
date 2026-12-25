// SPDX-License-Identifier: Apache-2.0
//! Draft leading index frames with token positions derived from their encodings.

use super::compact::{
    CompactIndexTarget, CountedIndexMembers, LocatedCompactIndex, PositionedIndex,
};
use super::operation_record::OperationPayload;
use std::ops::Add;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DraftLeadingLane<T = (), O = usize> {
    offset: O,
    indices: CountedIndexMembers<CompactIndexTarget<T>, 1>,
}

impl<T, O> DraftLeadingLane<T, O> {
    pub(crate) fn declared_count(&self) -> u8 {
        self.indices.declared_count()
    }
    fn byte_len(&self) -> u16 {
        26 + self
            .indices
            .as_slice()
            .iter()
            .map(|token| u16::from(token.atom.byte_len()))
            .sum::<u16>()
    }
}

impl<T, O: Copy + Add<Output = O> + From<u16>> DraftLeadingLane<T, O> {
    pub(crate) fn indices(&self) -> impl Iterator<Item = PositionedIndex<'_, T, O>> + Clone {
        let mut offset = self.offset + O::from(24);
        self.indices.as_slice().iter().map(move |token| {
            let positioned = PositionedIndex {
                atom: token.atom,
                target: &token.target,
                offset,
            };
            offset = offset + O::from(u16::from(token.atom.byte_len()));
            positioned
        })
    }
}

macro_rules! checked_origin {
    ($offset:ty) => {
        impl<T> DraftLeadingLane<T, $offset> {
            pub(crate) fn new(
                indices: CountedIndexMembers<CompactIndexTarget<T>, 1>,
                offset: $offset,
            ) -> Option<Self> {
                let lane = Self { offset, indices };
                offset.checked_add(<$offset>::from(lane.byte_len()))?;
                Some(lane)
            }
        }
    };
}
checked_origin!(usize);
checked_origin!(u64);

impl DraftLeadingLane<(), usize> {
    pub(crate) fn into_absolute(self, base: u64) -> Option<DraftLeadingLane<(), u64>> {
        DraftLeadingLane::<(), u64>::new(
            self.indices,
            base.checked_add(cadmpeg_core::decode::u64_from_index(self.offset))?,
        )
    }
}

impl<O> DraftLeadingLane<(), O> {
    pub(crate) fn resolve<T>(self, mut resolve: impl FnMut(u32) -> T) -> DraftLeadingLane<T, O> {
        DraftLeadingLane {
            offset: self.offset,
            indices: self.indices.map(|token| CompactIndexTarget {
                atom: token.atom,
                target: resolve(token.atom.value()),
            }),
        }
    }

    pub(crate) fn try_resolve<T>(
        self,
        mut resolve: impl FnMut(u32) -> Option<T>,
    ) -> Option<DraftLeadingLane<T, O>> {
        Some(DraftLeadingLane {
            offset: self.offset,
            indices: self
                .indices
                .try_map(|token| token.try_resolve(|atom| resolve(atom.value())))?,
        })
    }
}

/// Decode the exactly positioned counted compact-index lane preceding a `DRAFT` graph.
pub(crate) fn scan(record: OperationPayload<'_>) -> Option<DraftLeadingLane> {
    const PREFIX: [u8; 22] = [
        0x67, 0x00, 0x00, 0x01, 0x00, 0x2f, 0xa4, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b, 0x03, 0xff,
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    ];
    if record.name() != "DRAFT" || record.payload().get(..PREFIX.len()) != Some(&PREFIX) {
        return None;
    }
    let mut at = PREFIX.len();
    if record.payload().get(at) != Some(&0x01) {
        return None;
    }
    let &declared_count = record.payload().get(at + 1)?;
    if declared_count < 2 {
        return None;
    }
    at += 2;
    let mut scan_at = at;
    for _ in 1..declared_count {
        let token = LocatedCompactIndex::read(record.payload(), scan_at)?;
        scan_at += token.atom.raw().len();
    }
    if record.payload().get(scan_at..scan_at + 2) != Some(&[0x01, 0x02]) {
        return None;
    }
    let mut indices = Vec::new();
    for _ in 1..declared_count {
        let token = LocatedCompactIndex::read(record.payload(), at)?;
        at += token.atom.raw().len();
        indices.push(token.atom.into());
    }

    CountedIndexMembers::new(indices)
        .ok()
        .and_then(|indices| DraftLeadingLane::<(), usize>::new(indices, record.payload_offset()))
}
