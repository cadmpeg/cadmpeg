// SPDX-License-Identifier: Apache-2.0
//! Byte-counted nullable payload references in a DELETE frame.

use super::branch_items::BranchItems;
use super::operation_record::OperationPayload;
use super::reference_index::PayloadIndexToken;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeleteReferences<B> {
    offset: u64,
    control: u8,
    slots: BranchItems<Option<(PayloadIndexToken, B)>>,
}

impl<B> DeleteReferences<B> {
    pub(crate) fn new(
        offset: u64,
        control: u8,
        slots: BranchItems<Option<(PayloadIndexToken, B)>>,
    ) -> Result<Self, &'static str> {
        let width = slots
            .as_slice()
            .iter()
            .map(|slot| {
                slot.as_ref().map_or(1, |(token, _)| {
                    cadmpeg_core::decode::u64_from_index(token.raw().len())
                })
            })
            .sum::<u64>();
        offset
            .checked_add(8 + width)
            .ok_or("source_offset: DELETE frame overflows")?;
        Ok(Self {
            offset,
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
    pub(crate) fn names_no_object(&self) -> bool {
        self.slots.as_slice().iter().all(Option::is_none)
    }
    pub(crate) fn reference_offsets(&self) -> impl Iterator<Item = u64> + Clone + '_ {
        let mut at = self.offset + 7;
        self.slots.as_slice().iter().map(move |slot| {
            let offset = at;
            at += slot.as_ref().map_or(1, |(token, _)| {
                cadmpeg_core::decode::u64_from_index(token.raw().len())
            });
            offset
        })
    }
}

impl DeleteReferences<()> {
    pub(crate) fn read(record: OperationPayload<'_>) -> Option<Self> {
        let bytes = record.payload();
        let shape = || {
            if record.name() != "DELETE" || bytes.get(1..6) != Some(&[0, 0, 1, 0, 1]) {
                return None;
            }
            let count = bytes.get(6)?.checked_sub(1)?;
            if count == 0 {
                return None;
            }
            let mut at = 7;
            for _ in 0..count {
                if bytes.get(at) == Some(&0xff) {
                    at += 1;
                } else {
                    at += PayloadIndexToken::read(bytes.get(at..)?)?.raw().len();
                }
            }
            (bytes.get(at) == Some(&0)).then_some(count)
        };
        let count = shape()?;
        let mut slots = Vec::new();
        let mut at = 7;
        for _ in 0..count {
            let slot = if bytes.get(at) == Some(&0xff) {
                at += 1;
                None
            } else {
                let token = bytes.get(at..).and_then(PayloadIndexToken::read)?;
                at += token.raw().len();
                Some((token, ()))
            };
            slots.push(slot);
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
        let offset = self.offset.checked_add(file_base)?;
        let slots = self
            .slots
            .map_indexed(|_, slot| slot.map(|(token, ())| (token, target(token))));
        DeleteReferences::new(offset, self.control, slots).ok()
    }
}
