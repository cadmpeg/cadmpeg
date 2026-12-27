// SPDX-License-Identifier: Apache-2.0
//! Fixed block-construction payload frame.

use super::operation_record::OperationPayload;
use super::reference_index::{located_tokens, relocate_token_field, PayloadIndexToken};

const TRAILER: [u8; 15] = [
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BlockConstructionReferenceField {
    control: u8,
    origin: u64,
    tokens: [PayloadIndexToken; 19],
}

impl BlockConstructionReferenceField {
    pub(crate) fn control(&self) -> u8 {
        self.control
    }

    pub(crate) fn relocate(mut self, base: u64) -> Option<Self> {
        self.origin = relocate_token_field(
            self.origin,
            base,
            7 + cadmpeg_core::decode::u64_from_index(TRAILER.len()),
            &self.tokens,
        )?;
        Some(self)
    }

    pub(crate) fn references(&self) -> [(PayloadIndexToken, u64); 19] {
        located_tokens(&self.tokens, self.origin + 6, |slot, at| {
            at + u64::from(slot == 18)
        })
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
    let mut at = 6 + first.raw().len();
    let mut tokens = [first; 19];
    for (slot, token) in tokens.iter_mut().enumerate().skip(1) {
        if slot == 18 {
            if record.payload().get(at) != Some(&0x01) {
                return None;
            }
            at += 1;
        }
        *token = PayloadIndexToken::read(record.payload().get(at..)?)?;
        at += token.raw().len();
    }
    if record.payload().get(at..at + TRAILER.len()) != Some(&TRAILER) {
        return None;
    }
    Some(BlockConstructionReferenceField {
        control: record.payload()[0],
        origin: cadmpeg_core::decode::u64_from_index(record.payload_offset()),
        tokens,
    })
}
