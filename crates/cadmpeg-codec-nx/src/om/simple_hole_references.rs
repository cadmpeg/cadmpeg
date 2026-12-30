// SPDX-License-Identifier: Apache-2.0
//! Tagged reference pairs after the two simple-hole scalar witnesses.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::core_reader::Reader;
use super::operation_record::OperationPayload;
use super::reference_index::PayloadIndexToken;

pub(crate) const FIRST_PREFIX: [u8; 8] = [0x50, 0x10, 0x00, 0x04, 0x50, 0x49, 0x66, 0x2e];
pub(crate) const SECOND_PREFIX: [u8; 8] = [0x50, 0x21, 0x66, 0x62, 0x50, 0x49, 0x66, 0x2e];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReferencePair {
    tokens: [PayloadIndexToken; 2],
    offset: usize,
    second_offset: usize,
    wrapped: bool,
}

impl ReferencePair {
    pub(crate) fn references(self) -> [(PayloadIndexToken, usize); 2] {
        [
            (self.tokens[0], self.offset),
            (self.tokens[1], self.second_offset),
        ]
    }

    pub(crate) fn wrapped(self) -> bool {
        self.wrapped
    }

    fn read(
        record: OperationPayload<'_>,
        coordinate_offset: usize,
        admitted_prefix: [u8; 8],
    ) -> Option<Self> {
        let relative = coordinate_offset.checked_sub(record.payload_offset())?;
        let mut r = Reader {
            bytes: record.payload(),
            at: relative.checked_add(8_usize)?,
        };
        let mut first_start = r.at;
        let (wrapped, first) = if let Some(first) = r.payload() {
            (false, first)
        } else {
            r.fixed(&admitted_prefix)?;
            first_start = r.at;
            (true, r.payload()?)
        };
        let offset = record.payload_offset().checked_add(first_start)?;
        let second = r.payload()?;
        let second_offset = offset.checked_add(first.raw().len())?;
        second_offset.checked_add(second.raw().len())?;
        Some(Self {
            tokens: [first, second],
            offset,
            second_offset,
            wrapped,
        })
    }
}

pub(crate) fn simple_hole_repeated_scalar_lane_block_references(
    record: OperationPayload<'_>,
) -> Option<[ReferencePair; 2]> {
    let scalars = super::simple_hole_repeated_scalar_lane(record)?;
    let [first, second] = scalars.last().witness_offsets;
    ReferencePair::read(record, first, FIRST_PREFIX)
        .zip(ReferencePair::read(record, second, SECOND_PREFIX))
        .map(|(first, second)| [first, second])
}
