// SPDX-License-Identifier: Apache-2.0
//! Counted roll-forward group rows and their derived source positions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::discriminators::OperationStatePairTag;
use super::state_group::{OperationStateGroupCount, OperationStateGroupOpener, StateGroupMembers};
use super::state_index::{OperationStateIndex, StateIndexToken};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OperationStateGroupRow {
    List {
        object_index: StateIndexToken,
        position: StateIndexToken,
    },
    Pair {
        tag: OperationStatePairTag,
        first: StateIndexToken,
        second: StateIndexToken,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OperationStateGroup<O = usize> {
    offset: O,
    end_offset: O,
    opener: OperationStateGroupOpener,
    members: StateGroupMembers<OperationStateGroupRow>,
}

impl OperationStateGroupRow {
    fn checked_byte_len(self) -> Option<u16> {
        let (base, first, second) = match self {
            Self::List {
                object_index,
                position,
            } => (
                2_u16,
                u16::from(object_index.byte_len()),
                u16::from(position.byte_len()),
            ),
            Self::Pair { first, second, .. } => (
                3_u16,
                u16::from(first.byte_len()),
                u16::from(second.byte_len()),
            ),
        };
        base.checked_add(first)
            .and_then(|len| len.checked_add(second))
    }

    pub(crate) fn byte_len(self) -> u16 {
        // StateIndexToken::byte_len is in 1..=4, so row length is strictly in 4..=11.
        let base: u16 = match self {
            Self::List { .. } => 2,
            Self::Pair { .. } => 3,
        };
        self.checked_byte_len().unwrap_or(base)
    }
}

fn checked_group_byte_len(
    count: OperationStateGroupCount,
    members: &StateGroupMembers<OperationStateGroupRow>,
) -> Option<u16> {
    let header_len: u16 = if count.prefix().is_some() { 4 } else { 3 };
    members
        .rows()
        .iter()
        .copied()
        .try_fold(header_len, |total, row| {
            total.checked_add(row.checked_byte_len()?)
        })
}

impl<O: Copy> OperationStateGroup<O> {
    pub(crate) fn offset(&self) -> O {
        self.offset
    }
    pub(crate) fn opener(&self) -> OperationStateGroupOpener {
        self.opener
    }
    pub(crate) fn members(&self) -> &StateGroupMembers<OperationStateGroupRow> {
        &self.members
    }
    #[cfg(test)]
    fn header_len(&self) -> u16 {
        if self.members.count().prefix().is_some() {
            4
        } else {
            3
        }
    }
    pub(crate) fn end_offset(&self) -> O {
        self.end_offset
    }
}

#[cfg(test)]
impl<O: Copy + From<u16> + std::ops::Add<Output = O>> OperationStateGroup<O> {
    pub(crate) fn map_rows<R>(
        self,
        mut map: impl FnMut(u8, O, OperationStateGroupRow) -> R,
    ) -> StateGroupMembers<R> {
        let mut offset = self.offset + O::from(self.header_len());
        self.members.map_rows(|ordinal, row| {
            let row_offset = offset;
            offset = offset + O::from(row.byte_len());
            map(ordinal, row_offset, row)
        })
    }
}

impl OperationStateGroup {
    pub(crate) fn into_absolute(self, base: u64) -> Option<OperationStateGroup<u64>> {
        OperationStateGroup::new(
            base.checked_add(u64::try_from(self.offset).ok()?)?,
            self.opener,
            self.members,
        )
        .ok()
    }
}

impl OperationStateGroup<u64> {
    pub(crate) fn new(
        offset: u64,
        opener: OperationStateGroupOpener,
        members: StateGroupMembers<OperationStateGroupRow>,
    ) -> Result<Self, &'static str> {
        let byte_len = checked_group_byte_len(members.count(), &members)
            .ok_or("source_offset: roll-forward group extent overflows")?;
        let end_offset = offset
            .checked_add(u64::from(byte_len))
            .ok_or("source_offset: roll-forward group extent overflows")?;
        Ok(Self {
            offset,
            end_offset,
            opener,
            members,
        })
    }
}

fn operation_state_group_header_at(
    bytes: &[u8],
    at: usize,
) -> Option<(OperationStateGroupOpener, OperationStateGroupCount, usize)> {
    let opener_end = at.checked_add(2_usize)?;
    let raw_opener: [u8; 2] = bytes.get(at..opener_end)?.try_into().ok()?;
    let opener = OperationStateGroupOpener::try_from(raw_opener).ok()?;
    let count_at = opener_end;
    let (count, cursor) = match bytes.get(count_at) {
        Some(0) => (
            OperationStateGroupCount::Empty,
            count_at.checked_add(1_usize)?,
        ),
        Some(1) => (
            OperationStateGroupCount::Counted(*bytes.get(count_at.checked_add(1_usize)?)?),
            count_at.checked_add(2_usize)?,
        ),
        _ => return None,
    };
    Some((opener, count, cursor))
}

fn operation_state_group_row_at(
    bytes: &[u8],
    cursor: usize,
    base_offset: usize,
) -> Option<(OperationStateGroupRow, usize)> {
    let tag = *bytes.get(cursor)?;
    match tag {
        0x4a => {
            let object_at = cursor.checked_add(1)?;
            let object_index =
                OperationStateIndex::read_at(bytes, object_at, base_offset)?.token()?;
            let position_at = object_at.checked_add(object_index.raw().len())?;
            let position =
                OperationStateIndex::read_at(bytes, position_at, base_offset)?.token()?;
            let sentinel_at = position_at.checked_add(position.raw().len())?;
            let row_end = sentinel_at.checked_add(1)?;
            (bytes.get(sentinel_at) == Some(&0xff)).then_some((
                OperationStateGroupRow::List {
                    object_index,
                    position,
                },
                row_end,
            ))
        }
        tag => {
            let tag = OperationStatePairTag::try_from(tag).ok()?;
            let first_at = cursor.checked_add(1)?;
            let first = OperationStateIndex::read_at(bytes, first_at, base_offset)?.token()?;
            let second_at = first_at.checked_add(first.raw().len())?;
            let second = OperationStateIndex::read_at(bytes, second_at, base_offset)?.token()?;
            let sentinels_at = second_at.checked_add(second.raw().len())?;
            let row_end = sentinels_at.checked_add(2)?;
            (bytes.get(sentinels_at..row_end) == Some(&[0xff, 0xff]))
                .then_some((OperationStateGroupRow::Pair { tag, first, second }, row_end))
        }
    }
}

fn scan_operation_state_group(
    bytes: &[u8],
    at: usize,
    end: usize,
    base_offset: usize,
    mut emit: impl FnMut(OperationStateGroupRow),
) -> Option<(OperationStateGroupOpener, OperationStateGroupCount, usize)> {
    let (opener, count, mut cursor) = operation_state_group_header_at(bytes, at)?;
    for _ in 0..count.member_row_count() {
        let (row, row_end) = operation_state_group_row_at(bytes, cursor, base_offset)?;
        emit(row);
        cursor = row_end;
    }
    (cursor <= end).then_some((opener, count, cursor))
}

pub(super) fn operation_state_group_end_at(
    bytes: &[u8],
    at: usize,
    end: usize,
    base_offset: usize,
) -> Option<usize> {
    scan_operation_state_group(bytes, at, end, base_offset, |_| {}).map(|(_, _, end)| end)
}

pub(super) fn operation_state_group_at(
    bytes: &[u8],
    at: usize,
    end: usize,
    base_offset: usize,
) -> Option<OperationStateGroup> {
    let mut rows = Vec::new();
    let (opener, count, group_end) =
        scan_operation_state_group(bytes, at, end, base_offset, |row| rows.push(row))?;
    let offset = base_offset.checked_add(at)?;
    let end_offset = base_offset.checked_add(group_end)?;
    let members = StateGroupMembers::new(count, rows).ok()?;
    let _byte_len = checked_group_byte_len(members.count(), &members)?;
    Some(OperationStateGroup {
        offset,
        end_offset,
        opener,
        members,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OperationStateGroupTable {
    groups: cadmpeg_core::nonempty::NonEmpty<OperationStateGroup>,
    footer: GroupTableFooter,
    end_offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GroupTableFooter {
    Empty,
    Marker,
}

impl TryFrom<&[u8]> for GroupTableFooter {
    type Error = &'static str;
    fn try_from(bytes: &[u8]) -> Result<Self, Self::Error> {
        match bytes {
            [] => Ok(Self::Empty),
            [1, 1] => Ok(Self::Marker),
            _ => Err("table_trailing_bytes: invalid roll-forward table footer"),
        }
    }
}

impl GroupTableFooter {
    pub(crate) fn bytes(self) -> &'static [u8] {
        match self {
            Self::Empty => &[],
            Self::Marker => &[1, 1],
        }
    }
}

impl OperationStateGroupTable {
    pub(super) fn new(groups: Vec<OperationStateGroup>, trailing_bytes: &[u8]) -> Option<Self> {
        let footer = GroupTableFooter::try_from(trailing_bytes).ok()?;
        let groups = cadmpeg_core::nonempty::NonEmpty::from_admitted_vec(groups)?;
        let mut end = groups.first().offset();
        for group in groups.iter() {
            if group.offset() != end {
                return None;
            }
            end = group.end_offset();
        }
        let end_offset = end.checked_add(trailing_bytes.len())?;
        Some(Self {
            groups,
            footer,
            end_offset,
        })
    }
    pub(super) fn offset(&self) -> usize {
        self.groups.first().offset()
    }
    pub(crate) fn end_offset(&self) -> usize {
        self.end_offset
    }
    pub(crate) fn footer(&self) -> GroupTableFooter {
        self.footer
    }
    #[cfg(test)]
    pub(super) fn trailing_bytes(&self) -> &'static [u8] {
        self.footer.bytes()
    }
    pub(super) fn groups(&self) -> &cadmpeg_core::nonempty::NonEmpty<OperationStateGroup> {
        &self.groups
    }
    pub(crate) fn into_groups(self) -> cadmpeg_core::nonempty::NonEmpty<OperationStateGroup> {
        self.groups
    }
}
