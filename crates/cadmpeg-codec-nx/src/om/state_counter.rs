// SPDX-License-Identifier: Apache-2.0
//! Framed operation-state counter rows and trailing `05..4e` row tables.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::compact::CompactIndexAtom;
use super::discriminators::OperationStateCounterKind;
use super::state_index::{read_framed_row, StateIndexToken};

pub(super) const COUNTER_WINDOW: usize = 12;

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
            let object = StateIndexToken::read_at(tail, *cursor)?;
            *cursor = cursor.checked_add(object.raw().len())?;
            let introduced = CompactIndexAtom::read(tail.get(*cursor..)?)?;
            *cursor = cursor.checked_add(usize::from(introduced.byte_len()))?;
            let modified = CompactIndexAtom::read(tail.get(*cursor..)?)?;
            *cursor = cursor.checked_add(usize::from(modified.byte_len()))?;
            width = cursor.checked_add(1)?;
            Some((
                kind,
                object,
                u16::try_from(introduced.value()).ok()?,
                u16::try_from(modified.value()).ok()?,
            ))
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
    let mut rows = Vec::with_capacity(count);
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
    object: StateIndexToken,
    introduced: u16,
    modified: u16,
}

impl<O: Copy> StateCounter<O> {
    pub(crate) fn offset(self) -> O {
        self.offset
    }
    pub(crate) fn kind(self) -> OperationStateCounterKind {
        self.kind
    }
    pub(crate) fn object(self) -> StateIndexToken {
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
            base.checked_add(u64::try_from(self.offset).ok()?)?,
            self.kind,
            self.object,
            self.introduced,
            self.modified,
        )
        .ok()
    }
}

fn compact_u15_len(value: u16) -> Result<u64, &'static str> {
    match value {
        0..=0x7f => Ok(1),
        0x80..=0x7eff => Ok(2),
        _ => Err("state counter timestamp exceeds compact u15 range"),
    }
}

impl StateCounter {
    pub(crate) fn new(
        offset: u64,
        kind: OperationStateCounterKind,
        object: StateIndexToken,
        introduced: u16,
        modified: u16,
    ) -> Result<Self, &'static str> {
        let introduced_len = compact_u15_len(introduced)?;
        let modified_len = compact_u15_len(modified)?;
        let frame_len = 3_u64
            .checked_add(cadmpeg_core::decode::u64_from_index(object.raw().len()))
            .and_then(|n| n.checked_add(introduced_len))
            .and_then(|n| n.checked_add(modified_len))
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
                        row.object().value(),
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
            [(0, 0x4d, 5, 1), (6, 0x4e, 1, 1), (12, 0x4f, 1, 1)]
        );
        assert_eq!(
            rows(&[
                0x05, 0x02, 0x90, 0x4e, 0x04, 0x01, 0x80, 0x90, 0x4e, 0x05, 0x01, 0x90, 0x4e, 0x05,
                0x01, 0x80, 0x90, 0x4e, 0x05, 0x01, 0x90, 0x4e, 0x06, 0x01, 0x80, 0x90, 0x4e,
            ]),
            [
                (0, 0x4e04, 1, 0x90),
                (9, 0x4e05, 1, 0x90),
                (18, 0x4e06, 1, 0x90)
            ]
        );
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
                    row.object().value(),
                    row.introduced(),
                    row.modified(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            rows,
            [
                (0, 2, 0x0123, 0x0105, 0x10),
                (8, 1, 0x0102_0304, 0x80, 0x81)
            ]
        );
    }
}
