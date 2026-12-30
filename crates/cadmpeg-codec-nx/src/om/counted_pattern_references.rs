// SPDX-License-Identifier: Apache-2.0
//! Byte-counted pattern references with derived contiguous token positions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::branch_items::BranchItems;
use super::operation_record::OperationPayload;
use super::reference_index::{checked_token_frame_end, token_offsets, PayloadIndexToken};
use cadmpeg_core::decode::u64_from_index;

const TRAILER: [u8; 19] = [
    0, 0, 0, 0x37, 0xff, 0xff, 1, 0, 0, 0, 0x38, 0xff, 1, 0xff, 0xff, 0xff, 0xff, 1, 0xff,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CountedPatternReferences<B> {
    offset: u64,
    entries_offset: u64,
    entries: BranchItems<(PayloadIndexToken, B)>,
}

impl<B> CountedPatternReferences<B> {
    pub(crate) fn new(
        offset: u64,
        entries: BranchItems<(PayloadIndexToken, B)>,
    ) -> Result<Self, &'static str> {
        let fixed_bytes = 2_u64
            .checked_add(cadmpeg_core::decode::u64_from_index(TRAILER.len()))
            .ok_or("source_offset: counted reference frame overflows")?;
        checked_token_frame_end(
            offset,
            fixed_bytes,
            entries.as_slice().iter().map(|(token, _)| Some(token)),
            "source_offset: counted reference frame overflows",
        )?;
        let entries_offset = offset
            .checked_add(2_u64)
            .ok_or("source_offset: counted reference frame overflows")?;
        Ok(Self {
            offset,
            entries_offset,
            entries,
        })
    }

    pub(crate) fn offset(&self) -> u64 {
        self.offset
    }

    pub(crate) fn declared_count(&self) -> u8 {
        self.entries.declared_count()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (u64, PayloadIndexToken, &B)> + Clone {
        token_offsets(
            self.entries.as_slice(),
            self.entries_offset,
            |(token, _)| token.raw().len(),
        )
        .zip(self.entries.as_slice())
        .map(|(offset, (token, target))| (offset, *token, target))
    }
}

impl CountedPatternReferences<()> {
    pub(crate) fn read(record: OperationPayload<'_>) -> Option<CountedPatternReferences<()>> {
        if record.name() != "Pattern Feature" {
            return None;
        }
        let bytes = record.payload();
        let shape = |start: usize| {
            let (items, end_items) = BranchItems::read(bytes, start)?;
            let end = end_items.checked_add(TRAILER.len())?;
            if bytes.get(end_items..end) != Some(&TRAILER) {
                return None;
            }
            record.payload_offset().checked_add(end)?;
            Some((start, items))
        };
        let (start, items) = super::unique_candidate((0..bytes.len()).filter_map(shape))?;
        let offset = record.payload_offset().checked_add(start)?;
        let entries = items.map_indexed(|_, token| (token, ()));
        Self::new(u64_from_index(offset), entries).ok()
    }

    pub(crate) fn resolve<B>(
        self,
        file_base: u64,
        target: impl FnMut(PayloadIndexToken) -> B,
    ) -> Option<CountedPatternReferences<B>> {
        let fixed_bytes = 2_u64.checked_add(u64_from_index(TRAILER.len()))?;
        let offset = super::reference_index::relocate_token_field(
            self.offset,
            file_base,
            fixed_bytes,
            self.entries
                .as_slice()
                .iter()
                .map(|(token, ())| Some(token)),
        )?;
        CountedPatternReferences::new(offset, self.entries.resolve_tokens(target)).ok()
    }
}
