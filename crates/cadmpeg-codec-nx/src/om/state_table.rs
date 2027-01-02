// SPDX-License-Identifier: Apache-2.0
//! Ordered status-table bodies with positions derived from one origin.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::compact::{byte_len_sum, checked_frame_end};
use super::state_index::StateIndexToken;
use super::state_slots::StateSlots;
use super::state_status::StateStatus;
use cadmpeg_core::nonempty::NonEmpty;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StateTableEntry<'a> {
    Status(StateStatus<&'a str, &'a [u8]>),
    Slots(StateSlots<Option<StateIndexToken>>),
}

impl StateTableEntry<'_> {
    pub(super) fn byte_len(&self) -> usize {
        match self {
            Self::Status(body) => body.byte_len(),
            Self::Slots(slots) => [
                5_usize,
                byte_len_sum(slots.iter(), |(_, slot)| {
                    usize::from(slot.map_or(1, StateIndexToken::byte_len))
                }),
            ]
            .into_iter()
            .sum(),
        }
    }
}

/// The offset behind the entries that start at `offset`, or `None` if it does
/// not fit `usize`.
pub(super) fn entries_end<'e, 'a: 'e>(
    offset: usize,
    entries: impl IntoIterator<Item = &'e StateTableEntry<'a>>,
) -> Option<usize> {
    checked_frame_end(
        offset,
        0,
        entries.into_iter().map(StateTableEntry::byte_len),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OperationStateStatusTable<'a> {
    offset: usize,
    entries: NonEmpty<StateTableEntry<'a>>,
}

impl<'a> OperationStateStatusTable<'a> {
    pub(super) fn new(offset: usize, entries: NonEmpty<StateTableEntry<'a>>) -> Option<Self> {
        entries_end(offset, entries.iter())?;
        Some(Self { offset, entries })
    }

    pub(crate) fn into_entries(self) -> impl Iterator<Item = (usize, StateTableEntry<'a>)> {
        let mut next = Some(self.offset);
        self.entries.into_iter().map_while(move |entry| {
            let start = next?;
            next = start.checked_add(entry.byte_len());
            Some((start, entry))
        })
    }
}
