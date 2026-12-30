// SPDX-License-Identifier: Apache-2.0
//! Exact draft construction graph with derived reference positions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::core_reader::Reader;
use super::operation_record::OperationPayload;
use super::reference_index::{relocate_token_field, PayloadIndexToken};

const PAYLOAD_PREFIX: [u8; 14] = [
    0x67, 0x00, 0x00, 0x01, 0x00, 0x2f, 0xa4, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b, 0x03,
];
const GRAPH_PREFIX: [u8; 2] = [0x01, 0x02];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DraftFeaturePayloadReferenceField {
    origin: u64,
    middle_len: usize,
    tokens: [PayloadIndexToken; 4],
    offsets: [u64; 4],
}

impl DraftFeaturePayloadReferenceField {
    pub(crate) fn relocate(mut self, base: u64) -> Option<Self> {
        let fixed_bytes = 2_u64
            .checked_mul(cadmpeg_core::decode::u64_from_index(GRAPH_PREFIX.len()))?
            .checked_add(cadmpeg_core::decode::u64_from_index(self.middle_len))?
            .checked_add(5_u64)?;
        self.origin =
            relocate_token_field(self.origin, base, fixed_bytes, self.tokens.iter().map(Some))?;
        self.offsets = [
            base.checked_add(self.offsets[0])?,
            base.checked_add(self.offsets[1])?,
            base.checked_add(self.offsets[2])?,
            base.checked_add(self.offsets[3])?,
        ];
        Some(self)
    }
    pub(crate) fn references(&self) -> [(PayloadIndexToken, u64); 4] {
        [
            (self.tokens[0], self.offsets[0]),
            (self.tokens[1], self.offsets[1]),
            (self.tokens[2], self.offsets[2]),
            (self.tokens[3], self.offsets[3]),
        ]
    }
}

pub(crate) fn draft_feature_payload_references(
    record: OperationPayload<'_>,
) -> Option<DraftFeaturePayloadReferenceField> {
    let bytes = record.payload();
    if record.name() != "DRAFT" || bytes.get(..PAYLOAD_PREFIX.len()) != Some(&PAYLOAD_PREFIX) {
        return None;
    }
    let decode = |start: usize| {
        let mut r = Reader { bytes, at: start };
        r.fixed(&GRAPH_PREFIX)?;
        let first = r.payload()?;
        r.fixed(&GRAPH_PREFIX)?;
        let second = r.payload()?;
        let middle_start = r.at;
        r.fixed(&[0x68])?;
        r.manager_options()?;
        r.fixed(&[0x01])?;
        let middle_len = r.at.checked_sub(middle_start)?;
        let third = r.payload()?;
        r.fixed(&[0xff, 0x00, 0x00, 0x00])?;
        let fourth = r.payload()?;
        r.fixed(&[0xff])?;
        let origin = record.payload_offset().checked_add(start)?;
        let o0 = origin.checked_add(GRAPH_PREFIX.len())?;
        let o1 = o0
            .checked_add(first.raw().len())?
            .checked_add(GRAPH_PREFIX.len())?;
        let o2 = o1
            .checked_add(second.raw().len())?
            .checked_add(middle_len)?;
        let o3 = o2.checked_add(third.raw().len())?.checked_add(4_usize)?;
        Some(DraftFeaturePayloadReferenceField {
            tokens: [first, second, third, fourth],
            middle_len,
            origin: cadmpeg_core::decode::u64_from_index(origin),
            offsets: [
                cadmpeg_core::decode::u64_from_index(o0),
                cadmpeg_core::decode::u64_from_index(o1),
                cadmpeg_core::decode::u64_from_index(o2),
                cadmpeg_core::decode::u64_from_index(o3),
            ],
        })
    };
    super::unique_candidate(
        (bytes
            .len()
            .checked_sub(GRAPH_PREFIX.len())
            .into_iter()
            .flat_map(|last| PAYLOAD_PREFIX.len()..=last))
        .filter(|&start| {
            start
                .checked_add(GRAPH_PREFIX.len())
                .and_then(|end| bytes.get(start..end))
                == Some(&GRAPH_PREFIX)
        })
        .filter_map(decode),
    )
}
