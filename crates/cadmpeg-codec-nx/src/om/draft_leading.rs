// SPDX-License-Identifier: Apache-2.0
//! Draft leading index frames with token positions derived from their encodings.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use super::compact::{CheckedOffset, CompactIndexTarget, CountedIndexMembers, PositionedIndex};
use super::core_reader::Reader;
use super::operation_record::OperationPayload;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DraftLeadingLane<T = (), O = usize> {
    offset: O,
    indices_offset: O,
    indices: CountedIndexMembers<CompactIndexTarget<T>, 1>,
}

impl<T, O> DraftLeadingLane<T, O> {
    pub(crate) fn declared_count(&self) -> u8 {
        self.indices.declared_count()
    }
    fn byte_len(&self) -> u16 {
        [
            26_u16,
            super::compact::compact_targets_byte_len(self.indices.as_slice().iter().map(Some)),
        ]
        .into_iter()
        .sum()
    }
}

impl<T, O: CheckedOffset> DraftLeadingLane<T, O> {
    pub(crate) fn indices(&self) -> impl Iterator<Item = PositionedIndex<'_, T, O>> + Clone {
        super::compact::positioned_compact_stream(
            self.indices.as_slice(),
            self.indices_offset,
            |token| usize::from(token.atom.byte_len()),
            |token, offset| token.positioned(offset),
        )
    }
}

macro_rules! checked_origin {
    ($offset:ty) => {
        impl<T> DraftLeadingLane<T, $offset> {
            pub(crate) fn new(
                indices: CountedIndexMembers<CompactIndexTarget<T>, 1>,
                offset: $offset,
            ) -> Option<Self> {
                let indices_offset = offset.checked_add(24)?;
                let lane = Self {
                    offset,
                    indices_offset,
                    indices,
                };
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
        DraftLeadingLane::<(), u64>::new(self.indices, super::checked_relocate(base, self.offset)?)
    }
}

impl<O> DraftLeadingLane<(), O> {
    pub(crate) fn resolve<T>(self, mut resolve: impl FnMut(u32) -> T) -> DraftLeadingLane<T, O> {
        DraftLeadingLane {
            offset: self.offset,
            indices_offset: self.indices_offset,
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
            indices_offset: self.indices_offset,
            indices: self
                .indices
                .try_map(|token| token.try_resolve(|atom| resolve(atom.value())))?,
        })
    }
}

pub(crate) fn scan(record: OperationPayload<'_>) -> Option<DraftLeadingLane> {
    const PREFIX: [u8; 22] = [
        0x67, 0x00, 0x00, 0x01, 0x00, 0x2f, 0xa4, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b, 0x03, 0xff,
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    ];
    if record.name() != "DRAFT" {
        return None;
    }
    let mut r = Reader {
        bytes: record.payload(),
        at: 0,
    };
    r.fixed(&PREFIX)?;
    r.fixed(&[0x01])?;
    let declared_count = r.byte()?;
    if declared_count < 2 {
        return None;
    }
    let mut indices = Vec::new();
    for _ in 1..declared_count {
        indices.push(r.compact()?.into());
    }
    r.fixed(&[0x01, 0x02])?;

    CountedIndexMembers::new(indices)
        .ok()
        .and_then(|indices| DraftLeadingLane::<(), usize>::new(indices, record.payload_offset()))
}

#[cfg(test)]
mod tests {
    use super::Reader;

    #[test]
    fn reader_rejects_truncated_and_oversized_counts_without_panicking() {
        let sample = [0x01_u8, 0xff, 0x01, 0x02];
        for end in 0..sample.len() {
            let mut r = Reader {
                bytes: &sample[..end],
                at: 0,
            };
            assert!(r.fixed(&sample).is_none());
        }
        let mut r = Reader { bytes: &[], at: 0 };
        assert!(r.byte().is_none());
        assert!(r.compact().is_none());
    }
}
