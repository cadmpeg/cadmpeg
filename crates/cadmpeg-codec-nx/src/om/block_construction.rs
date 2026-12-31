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
        at = super::checked_relocate(at, token.raw().len())?;
    }
    Some(offsets)
}

impl BlockConstructionReferenceField {
    pub(crate) fn control(&self) -> u8 {
        self.control
    }

    pub(crate) fn relocate(mut self, base: u64) -> Option<Self> {
        let fixed_bytes = crate::om::checked_relocate(7_u64, TRAILER.len())?;
        self.origin =
            relocate_token_field(self.origin, base, fixed_bytes, self.tokens.iter().map(Some))?;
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
    let mut at = 6_usize;
    let leading: [PayloadIndexToken; 18] =
        super::read_fixed_array(record.payload(), &mut at, |bytes, off| {
            let token = PayloadIndexToken::read(bytes.get(off..)?)?;
            Some((token, token.raw().len()))
        })?;
    if record.payload().get(at) != Some(&0x01) {
        return None;
    }
    at = at.checked_add(1_usize)?;
    let last = PayloadIndexToken::read(record.payload().get(at..)?)?;
    at = at.checked_add(last.raw().len())?;
    let tokens = std::array::from_fn(|slot| if slot < 18 { leading[slot] } else { last });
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
