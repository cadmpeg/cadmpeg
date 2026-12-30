// SPDX-License-Identifier: Apache-2.0
//! Fixed block-construction payload frame.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::operation_record::OperationPayload;
use super::reference_index::{relocate_token_field, PayloadIndexToken};

const TRAILER: [u8; 15] = [
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BlockConstructionReferenceField {
    control: u8,
    origin: u64,
    tokens: [PayloadIndexToken; 19],
    offsets: [u64; 19],
}

fn compute_offsets(origin: u64, tokens: &[PayloadIndexToken; 19]) -> Option<[u64; 19]> {
    let mut at = origin.checked_add(6_u64)?;
    let mut offsets = [0_u64; 19];
    for (slot, (offset, token)) in offsets.iter_mut().zip(tokens).enumerate() {
        if slot == 18 {
            at = at.checked_add(1_u64)?;
        }
        *offset = at;
        at = at.checked_add(cadmpeg_core::decode::u64_from_index(token.raw().len()))?;
    }
    at.checked_add(cadmpeg_core::decode::u64_from_index(TRAILER.len()))?;
    Some(offsets)
}

impl BlockConstructionReferenceField {
    pub(crate) fn control(&self) -> u8 {
        self.control
    }

    pub(crate) fn relocate(mut self, base: u64) -> Option<Self> {
        let fixed_bytes = 7_u64.checked_add(cadmpeg_core::decode::u64_from_index(TRAILER.len()))?;
        self.origin = relocate_token_field(self.origin, base, fixed_bytes, &self.tokens)?;
        self.offsets = compute_offsets(self.origin, &self.tokens)?;
        Some(self)
    }

    pub(crate) fn references(&self) -> [(PayloadIndexToken, u64); 19] {
        std::array::from_fn(|slot| (self.tokens[slot], self.offsets[slot]))
    }
}

pub(crate) fn block_construction_references(
    record: OperationPayload<'_>,
) -> Option<BlockConstructionReferenceField> {
    if record.name() != "BLOCK"
        || record.payload().get(1..6) != Some(&[0x00, 0x00, 0x01, 0x00, 0x00])
    {
        return None;
    }
    let first = PayloadIndexToken::read(record.payload().get(6..)?)?;
    let mut at = 6_usize.checked_add(first.raw().len())?;
    let mut tokens = [first; 19];
    for (slot, token) in tokens.iter_mut().enumerate().skip(1) {
        if slot == 18 {
            if record.payload().get(at) != Some(&0x01) {
                return None;
            }
            at = at.checked_add(1_usize)?;
        }
        *token = PayloadIndexToken::read(record.payload().get(at..)?)?;
        at = at.checked_add(token.raw().len())?;
    }
    let end = at.checked_add(TRAILER.len())?;
    if record.payload().get(at..end) != Some(&TRAILER) {
        return None;
    }
    let origin = cadmpeg_core::decode::u64_from_index(record.payload_offset());
    let offsets = compute_offsets(origin, &tokens)?;
    Some(BlockConstructionReferenceField {
        control: record.payload()[0],
        origin,
        tokens,
        offsets,
    })
}
