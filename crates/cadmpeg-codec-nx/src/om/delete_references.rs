// SPDX-License-Identifier: Apache-2.0
//! Byte-counted nullable payload references in a DELETE frame.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::branch_items::BranchItems;
use super::operation_record::OperationPayload;
use super::reference_index::{checked_token_frame_end, token_offsets, PayloadIndexToken};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeleteReferences<B> {
    offset: u64,
    slots_offset: u64,
    control: u8,
    slots: BranchItems<Option<(PayloadIndexToken, B)>>,
}

impl<B> DeleteReferences<B> {
    pub(crate) fn new(
        offset: u64,
        control: u8,
        slots: BranchItems<Option<(PayloadIndexToken, B)>>,
    ) -> Result<Self, &'static str> {
        checked_token_frame_end(
            offset,
            8,
            slots
                .as_slice()
                .iter()
                .map(|slot| slot.as_ref().map(|(token, _)| token)),
            "source_offset: DELETE frame overflows",
        )?;
        let slots_offset = offset
            .checked_add(7_u64)
            .ok_or("source_offset: DELETE frame overflows")?;
        Ok(Self {
            offset,
            slots_offset,
            control,
            slots,
        })
    }

    pub(crate) fn offset(&self) -> u64 {
        self.offset
    }
    pub(crate) fn control(&self) -> u8 {
        self.control
    }
    pub(crate) fn slots(&self) -> &[Option<(PayloadIndexToken, B)>] {
        self.slots.as_slice()
    }
    pub(crate) fn reference_offsets(&self) -> impl Iterator<Item = u64> + Clone + '_ {
        token_offsets(self.slots.as_slice(), self.slots_offset, |slot| {
            slot.as_ref().map_or(1, |(token, _)| token.raw().len())
        })
    }
}

impl DeleteReferences<()> {
    pub(crate) fn read(record: OperationPayload<'_>) -> Option<Self> {
        let bytes = record.payload();
        if record.name() != "DELETE" || bytes.get(1..6) != Some(&[0, 0, 1, 0, 1]) {
            return None;
        }
        let count = bytes.get(6)?.checked_sub(1)?;
        if count == 0 {
            return None;
        }
        let mut slots = Vec::new();
        let mut at = 7_usize;
        for _ in 0..count {
            let slot = if bytes.get(at) == Some(&0xff) {
                at = at.checked_add(1_usize)?;
                None
            } else {
                let token = PayloadIndexToken::read(bytes.get(at..)?)?;
                at = at.checked_add(token.raw().len())?;
                Some((token, ()))
            };
            slots.push(slot);
        }
        if bytes.get(at) != Some(&0) {
            return None;
        }
        BranchItems::new(slots).ok().and_then(|slots| {
            Self::new(
                cadmpeg_core::decode::u64_from_index(record.payload_offset()),
                bytes[0],
                slots,
            )
            .ok()
        })
    }

    pub(crate) fn resolve<B>(
        self,
        file_base: u64,
        mut target: impl FnMut(PayloadIndexToken) -> B,
    ) -> Option<DeleteReferences<B>> {
        let offset = super::reference_index::relocate_token_field(
            self.offset,
            file_base,
            8,
            self.slots
                .as_slice()
                .iter()
                .map(|slot| slot.as_ref().map(|(token, ())| token)),
        )?;
        let slots = self
            .slots
            .map_indexed(|_, slot| slot.map(|(token, ())| (token, target(token))));
        DeleteReferences::new(offset, self.control, slots).ok()
    }
}
