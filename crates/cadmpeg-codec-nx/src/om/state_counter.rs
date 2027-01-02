// SPDX-License-Identifier: Apache-2.0
//! Framed operation-state counter rows and trailing `05..4e` row tables.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use super::discriminators::OperationStateCounterKind;
use super::number_token::read_short;
use super::state_index::{read_framed_row, NumberToken};

/// The most bytes of a row: two, an object id of four, two numbers of three,
/// and one.
pub(super) const COUNTER_WINDOW: usize = 13;

pub(super) fn read_counter_row(
    bytes: &[u8],
    at: usize,
    base: usize,
) -> Option<(StateCounter<usize>, usize)> {
    let mut width: usize = 0;
    let (offset, (kind, object, introduced, modified)) =
        read_framed_row(bytes, at, base, 0x05, 0x4e, |tail, cursor| {
            let kind = OperationStateCounterKind::try_from(*tail.get(*cursor)?).ok()?;
            *cursor = cursor.checked_add(1)?;
            let object = NumberToken::read_at(tail, *cursor)?;
            *cursor = cursor.checked_add(object.raw().len())?;
            let introduced = u16::try_from(read_short(tail, cursor)?).ok()?;
            let modified = u16::try_from(read_short(tail, cursor)?).ok()?;
            width = cursor.checked_add(1)?;
            Some((kind, object, introduced, modified))
        })?;
    Some((
        StateCounter {
            offset,
            object_offset: offset.checked_add(2)?,
            kind,
            object,
            introduced,
            modified,
        },
        width,
    ))
}

pub(super) fn read_trailing_row_table<Row, const WINDOW: usize>(
    bytes: &[u8],
    read_row: impl Fn(&[u8], usize) -> Option<(Row, usize)>,
    valid_end: impl Fn(usize) -> bool,
) -> Option<Vec<Row>> {
    #[derive(Clone, Copy)]
    struct Run {
        rows: usize,
        end: usize,
    }

    let mut runs = [None::<Run>; WINDOW];
    let mut best: Option<(usize, Run)> = None;
    for at in (0..bytes.len()).rev() {
        let run = read_row(bytes, at).and_then(|(_, width)| {
            let end = at.checked_add(width)?;
            let slot = end.checked_rem(runs.len())?;
            if let Some(next) = runs.get(slot).copied().flatten() {
                Some(Run {
                    rows: next.rows.checked_add(1)?,
                    end: next.end,
                })
            } else if valid_end(end) {
                Some(Run { rows: 1, end })
            } else {
                None
            }
        });
        let slot = at.checked_rem(runs.len())?;
        if let Some(entry) = runs.get_mut(slot) {
            *entry = run;
        }
        if let Some(run) = run {
            if run.rows >= 2 && best.is_none_or(|(_, longest)| run.rows >= longest.rows) {
                best = Some((at, run));
            }
        }
    }
    let (start, Run { end, rows: count }) = best?;
    let mut rows = Vec::new();
    let mut cursor = start;
    while cursor < end {
        let (row, width) = read_row(bytes, cursor)?;
        cursor = cursor.checked_add(width)?;
        rows.push(row);
    }
    (cursor == end).then_some(rows)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StateCounter<O = u64> {
    offset: O,
    object_offset: O,
    kind: OperationStateCounterKind,
    object: NumberToken,
    /// The number of the save that made the object.
    introduced: u16,
    /// The number of the last save that changed it.
    modified: u16,
}

impl<O: Copy> StateCounter<O> {
    pub(crate) fn offset(self) -> O {
        self.offset
    }
    pub(crate) fn kind(self) -> OperationStateCounterKind {
        self.kind
    }
    pub(crate) fn object(self) -> NumberToken {
        self.object
    }
    pub(crate) fn introduced(self) -> u16 {
        self.introduced
    }
    pub(crate) fn modified(self) -> u16 {
        self.modified
    }
}

impl StateCounter<usize> {
    pub(crate) fn into_absolute(self, base: u64) -> Option<StateCounter> {
        StateCounter::new(
            super::checked_relocate(base, self.offset)?,
            self.kind,
            self.object,
            self.introduced,
            self.modified,
        )
        .ok()
    }
}

/// The width of a save number in its shortest form.
fn save_number_len(save: u16) -> u64 {
    match save {
        0..=0x7e => 1,
        0x7f..=0xfff => 2,
        _ => 3,
    }
}

impl StateCounter {
    pub(crate) fn new(
        offset: u64,
        kind: OperationStateCounterKind,
        object: NumberToken,
        introduced: u16,
        modified: u16,
    ) -> Result<Self, &'static str> {
        let frame_len = super::checked_relocate(3_u64, object.raw().len())
            .and_then(|n| n.checked_add(save_number_len(introduced)))
            .and_then(|n| n.checked_add(save_number_len(modified)))
            .ok_or("source_offset: counter row extent overflows")?;
        offset
            .checked_add(frame_len)
            .ok_or("source_offset: counter row extent overflows")?;
        let object_offset = offset
            .checked_add(2)
            .ok_or("source_offset: counter row extent overflows")?;
        Ok(Self {
            offset,
            object_offset,
            kind,
            object,
            introduced,
            modified,
        })
    }

    pub(crate) fn object_offset(self) -> u64 {
        self.object_offset
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StateCounterMap {
    first: [StateCounter<usize>; 2],
    rest: Vec<StateCounter<usize>>,
}

impl StateCounterMap {
    pub(super) fn offset(&self) -> usize {
        self.first[0].offset()
    }

    pub(crate) fn into_rows(self) -> impl Iterator<Item = StateCounter<usize>> {
        self.first.into_iter().chain(self.rest)
    }

    pub(super) fn read(bytes: &[u8], base_offset: usize) -> Option<Self> {
        // resource-cap: MAX_COUNTER_TAIL_BYTES = 1
        const MAX_COUNTER_TAIL_BYTES: usize = 64;

        let mut rows = read_trailing_row_table::<_, COUNTER_WINDOW>(
            bytes,
            |slice, at| read_counter_row(slice, at, base_offset),
            |end| {
                bytes
                    .len()
                    .checked_sub(end)
                    .is_some_and(|tail| tail <= MAX_COUNTER_TAIL_BYTES)
            },
        )?
        .into_iter();
        Some(Self {
            first: [rows.next()?, rows.next()?],
            rest: rows.collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_row_shape_inside_a_row_does_not_break_the_counter_map() {
        let rows = |bytes: &[u8]| {
            crate::om::state_counter::StateCounterMap::read(bytes, 0)
                .expect("counter-map suffix")
                .into_rows()
                .map(|row| {
                    (
                        row.offset(),
                        row.object().number(),
                        row.introduced(),
                        row.modified(),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            rows(&[
                0x05, 0x01, 0x4d, 0x05, 0x01, 0x4e, 0x05, 0x01, 0x4e, 0x01, 0x01, 0x4e, 0x05, 0x01,
                0x4f, 0x01, 0x01, 0x4e,
            ]),
            [(0, 0x4c, 4, 0), (6, 0x4d, 0, 0), (12, 0x4e, 0, 0)]
        );
        assert_eq!(
            rows(&[
                0x05, 0x02, 0x90, 0x4e, 0x04, 0x01, 0x80, 0x90, 0x4e, 0x05, 0x01, 0x90, 0x4e, 0x05,
                0x01, 0x80, 0x90, 0x4e, 0x05, 0x01, 0x90, 0x4e, 0x06, 0x01, 0x80, 0x90, 0x4e,
            ]),
            [
                (0, 0x4e04, 0, 0x90),
                (9, 0x4e05, 0, 0x90),
                (18, 0x4e06, 0, 0x90)
            ]
        );
    }

    #[test]
    fn the_save_numbers_go_on_from_one_byte_to_two() {
        // Four rows whose last saves are 125 to 128.
        let bytes = [
            0x05, 0x01, 0x02, 0x01, 0x7e, 0x4e, 0x05, 0x01, 0x03, 0x01, 0x7f, 0x4e, 0x05, 0x01,
            0x04, 0x01, 0x80, 0x7f, 0x4e, 0x05, 0x01, 0x05, 0x01, 0x80, 0x80, 0x4e,
        ];
        let saves: Vec<u16> = crate::om::state_counter::StateCounterMap::read(&bytes, 0)
            .expect("counter map")
            .into_rows()
            .map(super::StateCounter::modified)
            .collect();
        assert_eq!(saves, [125, 126, 127, 128]);
    }

    #[test]
    fn state_counter_map_reads_wide_oids_and_two_byte_timestamps() {
        let bytes = [
            0x05, 0x02, 0x81, 0x23, 0x81, 0x05, 0x10, 0x4e, 0x05, 0x01, 0xc1, 0x02, 0x03, 0x04,
            0x80, 0x80, 0x80, 0x81, 0x4e,
        ];
        let rows = crate::om::state_counter::StateCounterMap::read(&bytes, 0)
            .expect("counter map with 4-byte oid and 2-byte timestamps")
            .into_rows()
            .map(|row| {
                (
                    row.offset(),
                    u8::from(row.kind()),
                    row.object().number(),
                    row.introduced(),
                    row.modified(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            rows,
            [
                (0, 2, 0x0123, 0x0105, 0x0f),
                (8, 1, 0x0102_0304, 0x80, 0x81)
            ]
        );
    }
}
