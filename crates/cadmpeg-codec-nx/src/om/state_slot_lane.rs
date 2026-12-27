// SPDX-License-Identifier: Apache-2.0
//! Operation-state slot lanes with token-derived extents.

use super::state_index::{OperationStateIndex, StateIndexToken};
use super::state_slots::StateSlots;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StateSlotLane<O = usize> {
    offset: O,
    slots: StateSlots<Option<StateIndexToken>>,
}

impl<O: Copy + From<u8> + std::ops::Add<Output = O>> StateSlotLane<O> {
    pub(crate) fn offset(&self) -> O {
        self.offset
    }
    pub(crate) fn slots(&self) -> &StateSlots<Option<StateIndexToken>> {
        &self.slots
    }
    pub(crate) fn into_slots(self) -> StateSlots<Option<StateIndexToken>> {
        self.slots
    }
    pub(crate) fn end_offset(&self) -> O {
        self.slots
            .iter()
            .fold(self.offset + O::from(5), |end, (_, slot)| {
                end + O::from(slot.map_or(1, StateIndexToken::byte_len))
            })
    }
}

impl StateSlotLane {
    fn scan(
        bytes: &[u8],
        at: usize,
        end: usize,
        base: usize,
        mut emit: impl FnMut(Option<StateIndexToken>),
    ) -> Option<usize> {
        let prefix_end = at.checked_add(3)?;
        if bytes.get(at..prefix_end) != Some(&[0x02, 0x01, 0x11]) {
            return None;
        }
        let mut cursor = prefix_end;
        while cursor < end {
            let marker_end = cursor.checked_add(2)?;
            if bytes.get(cursor..marker_end) == Some(&[0x02, 0x11]) {
                base.checked_add(marker_end)?;
                return Some(marker_end);
            }
            let slot = OperationStateIndex::read_at(bytes, cursor, base)?;
            cursor = cursor.checked_add(slot.raw().len())?;
            emit(slot.token());
        }
        None
    }

    pub(super) fn read(bytes: &[u8], at: usize, end: usize, base: usize) -> Option<Self> {
        let mut slots = Vec::new();
        Self::scan(bytes, at, end, base, |slot| slots.push(slot))?;
        Some(Self {
            offset: base.checked_add(at)?,
            slots: StateSlots::new(slots).ok()?,
        })
    }

    pub(super) fn end_at(bytes: &[u8], at: usize, end: usize) -> Option<usize> {
        Self::scan(bytes, at, end, 0, |_| {})
    }
}

impl StateSlotLane<u64> {
    pub(crate) fn new(
        offset: u64,
        slots: StateSlots<Option<StateIndexToken>>,
    ) -> Result<Self, &'static str> {
        let byte_len = slots.iter().fold(5u64, |len, (_, slot)| {
            len + u64::from(slot.map_or(1, StateIndexToken::byte_len))
        });
        offset
            .checked_add(byte_len)
            .ok_or("source_offset: slot-lane extent overflows")?;
        Ok(Self { offset, slots })
    }
}
