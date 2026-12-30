// SPDX-License-Identifier: Apache-2.0
//! End-anchored draft indices with positions derived from the fixed frame.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::compact::{ExtendedCompactIndex, LocatedCompactIndex};
use super::operation_record::OperationPayload;

const FIXED: [u8; 11] = [
    0x01, 0x03, 0x02, 0x01, 0x02, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00,
];
const BYTE_LEN: u16 = 4 + 11 + 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DraftTerminalLane<O = usize> {
    offset: O,
    second_offset: O,
    indices: [ExtendedCompactIndex; 2],
    tail: [u8; 3],
}

impl<O: Copy> DraftTerminalLane<O> {
    pub(crate) fn offset(&self) -> O {
        self.offset
    }
    pub(crate) fn indices(&self) -> [LocatedCompactIndex<O, ExtendedCompactIndex>; 2] {
        [
            LocatedCompactIndex {
                atom: self.indices[0],
                offset: self.offset,
            },
            LocatedCompactIndex {
                atom: self.indices[1],
                offset: self.second_offset,
            },
        ]
    }
    pub(crate) fn tail(&self) -> [u8; 3] {
        self.tail
    }
}

macro_rules! checked_origin {
    ($offset:ty) => {
        impl DraftTerminalLane<$offset> {
            pub(crate) fn new(
                indices: [ExtendedCompactIndex; 2],
                tail: [u8; 3],
                offset: $offset,
            ) -> Option<Self> {
                let second_offset = offset.checked_add(2)?;
                offset.checked_add(<$offset>::from(BYTE_LEN))?;
                Some(Self {
                    offset,
                    second_offset,
                    indices,
                    tail,
                })
            }
        }
    };
}
checked_origin!(usize);
checked_origin!(u64);

impl DraftTerminalLane<usize> {
    pub(crate) fn into_absolute(self, base: u64) -> Option<DraftTerminalLane<u64>> {
        DraftTerminalLane::<u64>::new(
            self.indices,
            self.tail,
            super::checked_relocate(base, self.offset)?,
        )
    }
}

pub(crate) fn scan(record: OperationPayload<'_>) -> Option<DraftTerminalLane> {
    if record.name() != "DRAFT" {
        return None;
    }
    let start = record.payload().len().checked_sub(usize::from(BYTE_LEN))?;
    let first = ExtendedCompactIndex::read(record.payload().get(start..)?)?;
    let second = ExtendedCompactIndex::read(record.payload().get(start.checked_add(2_usize)?..)?)?;
    let at = start.checked_add(4_usize)?;
    let fixed_end = at.checked_add(FIXED.len())?;
    (record.payload().get(at..fixed_end) == Some(&FIXED)).then_some(())?;
    let at = fixed_end;
    let tail_end = at.checked_add(3_usize)?;
    let tail = record.payload().get(at..tail_end)?.try_into().ok()?;
    (record.payload().get(tail_end) == Some(&0x00)).then_some(())?;
    DraftTerminalLane::<usize>::new(
        [first, second],
        tail,
        record.payload_offset().checked_add(start)?,
    )
}
