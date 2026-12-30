// SPDX-License-Identifier: Apache-2.0
//! Exact draft construction graph with derived reference positions.

use super::core_reader::Reader;
use super::operation_record::OperationPayload;
use super::reference_index::{located_tokens, relocate_token_field, PayloadIndexToken};

const PAYLOAD_PREFIX: [u8; 14] = [
    0x67, 0x00, 0x00, 0x01, 0x00, 0x2f, 0xa4, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b, 0x03,
];
const GRAPH_PREFIX: [u8; 2] = [0x01, 0x02];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DraftFeaturePayloadReferenceField {
    origin: u64,
    middle_len: usize,
    tokens: [PayloadIndexToken; 4],
}

impl DraftFeaturePayloadReferenceField {
    pub(crate) fn relocate(mut self, base: u64) -> Option<Self> {
        self.origin = relocate_token_field(
            self.origin,
            base,
            2 * cadmpeg_core::decode::u64_from_index(GRAPH_PREFIX.len())
                + cadmpeg_core::decode::u64_from_index(self.middle_len)
                + 5,
            &self.tokens,
        )?;
        Some(self)
    }
    pub(crate) fn references(&self) -> [(PayloadIndexToken, u64); 4] {
        located_tokens(&self.tokens, self.origin, |slot, at| {
            at + cadmpeg_core::decode::u64_from_index(
                [GRAPH_PREFIX.len(), GRAPH_PREFIX.len(), self.middle_len, 4][slot],
            )
        })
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
        let middle_len = r.at - middle_start;
        let third = r.payload()?;
        r.fixed(&[0xff, 0x00, 0x00, 0x00])?;
        let fourth = r.payload()?;
        r.fixed(&[0xff])?;
        Some(DraftFeaturePayloadReferenceField {
            tokens: [first, second, third, fourth],
            middle_len,
            origin: cadmpeg_core::decode::u64_from_index(record.payload_offset() + start),
        })
    };
    super::unique_candidate(
        (bytes
            .len()
            .checked_sub(GRAPH_PREFIX.len())
            .into_iter()
            .flat_map(|last| PAYLOAD_PREFIX.len()..=last))
        .filter(|&start| bytes.get(start..start + GRAPH_PREFIX.len()) == Some(&GRAPH_PREFIX))
        .filter_map(decode),
    )
}
