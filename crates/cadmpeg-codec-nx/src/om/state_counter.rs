// SPDX-License-Identifier: Apache-2.0
//! Framed operation-state counter rows.

use super::discriminators::OperationStateCounterKind;
use super::state_index::StateIndexToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StateCounter<O = u64> {
    offset: O,
    kind: OperationStateCounterKind,
    object: StateIndexToken,
    introduced: u8,
    modified: u8,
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
    pub(crate) fn introduced(self) -> u8 {
        self.introduced
    }
    pub(crate) fn modified(self) -> u8 {
        self.modified
    }
    fn byte_len(self) -> usize {
        5 + self.object.raw().len()
    }
}

impl StateCounter<usize> {
    fn read(bytes: &[u8], at: usize, base: usize) -> Option<Self> {
        let tail = bytes.get(at..)?;
        if tail.first() != Some(&0x05) {
            return None;
        }
        let kind = OperationStateCounterKind::try_from(*tail.get(1)?).ok()?;
        let object = StateIndexToken::read_at(tail, 2)?;
        let state_at = 2 + object.raw().len();
        let introduced = *tail.get(state_at)?;
        let modified = *tail.get(state_at + 1)?;
        if tail.get(state_at + 2) != Some(&0x4e) {
            return None;
        }
        let offset = base.checked_add(at)?;
        offset.checked_add(state_at + 3)?;
        Some(Self {
            offset,
            kind,
            object,
            introduced,
            modified,
        })
    }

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

impl StateCounter {
    pub(crate) fn new(
        offset: u64,
        kind: OperationStateCounterKind,
        object: StateIndexToken,
        introduced: u8,
        modified: u8,
    ) -> Result<Self, &'static str> {
        offset
            .checked_add(5 + cadmpeg_core::decode::u64_from_index(object.raw().len()))
            .ok_or("source_offset: counter row extent overflows")?;
        Ok(Self {
            offset,
            kind,
            object,
            introduced,
            modified,
        })
    }

    pub(crate) fn object_offset(self) -> u64 {
        self.offset + 2
    }
}

/// Contiguous map with at least two complete rows.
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

    /// Decode the contiguous operation-state counter-map suffix of a bounded area.
    ///
    /// The map is the longest run of complete `05, row_kind, index, state,
    /// state, 4e` rows whose remaining bounded tail is small enough to be an
    /// area footer, and the earliest of equal runs. This end anchor prevents a
    /// syntactically valid short lane in an operation payload from becoming a
    /// state map.
    pub(super) fn read(bytes: &[u8], base_offset: usize) -> Option<Self> {
        // resource-cap: MAX_COUNTER_TAIL_BYTES = 1
        const MAX_COUNTER_TAIL_BYTES: usize = 64;

        /// The bytes of a row with the widest object token.
        const WIDEST_ROW: usize = 8;

        /// The contiguous rows from one byte on.
        #[derive(Clone, Copy)]
        struct Run {
            rows: usize,
            end: usize,
        }

        // Any byte can be a state, so a row can hold the shape of another row:
        // each start has its own run. A slot keeps the run of a start until no
        // row can end there.
        let mut runs = [None::<Run>; WIDEST_ROW + 1];
        let mut best: Option<(usize, Run)> = None;
        for at in (0..bytes.len().saturating_sub(2)).rev() {
            let run = StateCounter::read(bytes, at, base_offset).map(|row| {
                let end = at + row.byte_len();
                runs[end % runs.len()].map_or(Run { rows: 1, end }, |next| Run {
                    rows: next.rows + 1,
                    end: next.end,
                })
            });
            runs[at % runs.len()] = run;
            let Some(run) = run else {
                continue;
            };
            if run.rows >= 2
                && bytes.len() - run.end <= MAX_COUNTER_TAIL_BYTES
                && best.is_none_or(|(_, longest)| run.rows >= longest.rows)
            {
                best = Some((at, run));
            }
        }
        let (start, Run { end, .. }) = best?;
        let first = StateCounter::read(bytes, start, base_offset)?;
        let second_at = start.checked_add(first.byte_len())?;
        let second = StateCounter::read(bytes, second_at, base_offset)?;
        let mut rest = Vec::new();
        let mut cursor = second_at.checked_add(second.byte_len())?;
        while cursor < end {
            let row = StateCounter::read(bytes, cursor, base_offset)?;
            let next = cursor.checked_add(row.byte_len())?;
            cursor = next;
            rest.push(row);
        }
        (cursor == end).then_some(Self {
            first: [first, second],
            rest,
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn operation_state_counter_map_anchors_to_the_longest_bounded_suffix() {
        let mut bytes = vec![0x41, 0x83, 0x20, 0x3f];
        bytes.extend([
            0x05, 0x01, 0x90, 0x12, 0x34, 0x56, 0x57, 0x4e, 0x05, 0x02, 0xa3, 0x1f, 0x85, 0x2a,
            0x2b, 0x4e, 0x05, 0x01, 0x7d, 0x63, 0x63, 0x4e,
        ]);
        bytes.extend([
            0xb8, 0x6e, 0x58, 0x81, 0xd8, 0xb9, 0x96, 0x62, 0xdf, 0x59, 0xb8, 0x59, 0xc0, 0xd1,
            0xf1, 0xed,
        ]);

        let map = crate::om::state_counter::StateCounterMap::read(&bytes, 1000)
            .expect("counter-map suffix");
        assert_eq!(map.offset(), 1004);
        let rows: Vec<_> = map.into_rows().collect();
        assert_eq!(rows.len(), 3);
        let end_offset = rows[2].offset() + rows[2].byte_len();
        assert_eq!(end_offset, 1004 + 8 + 8 + 6);
        assert_eq!(bytes.len() - (end_offset - 1000), 16);
        assert_eq!(u8::from(rows[0].kind()), 1);
        assert_eq!(Some(rows[0].object().value()), Some(0x1234));
        assert_eq!(rows[0].introduced(), 0x56);
        assert_eq!(rows[0].modified(), 0x57);
        assert_eq!(u8::from(rows[1].kind()), 2);
        assert_eq!(Some(rows[1].object().value()), Some(0x31f85));
        assert_eq!(rows[1].introduced(), 0x2a);
        assert_eq!(rows[1].modified(), 0x2b);
        assert_eq!(rows[2].object().raw().len(), 1);
    }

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
        // The states 05 01 and the first two bytes of the next row have the
        // shape of a row for the object 4e.
        assert_eq!(
            rows(&[
                0x05, 0x01, 0x4d, 0x05, 0x01, 0x4e, 0x05, 0x01, 0x4e, 0x01, 0x01, 0x4e, 0x05, 0x01,
                0x4f, 0x01, 0x01, 0x4e,
            ]),
            [(0, 0x4d, 5, 1), (6, 0x4e, 1, 1), (12, 0x4f, 1, 1)]
        );
        // The same with word tokens, and with the shape in a middle row.
        assert_eq!(
            rows(&[
                0x05, 0x02, 0x90, 0x4e, 0x04, 0x01, 0x90, 0x4e, 0x05, 0x01, 0x90, 0x4e, 0x05, 0x01,
                0x90, 0x4e, 0x05, 0x01, 0x90, 0x4e, 0x06, 0x01, 0x90, 0x4e,
            ]),
            [
                (0, 0x4e04, 1, 0x90),
                (8, 0x4e05, 1, 0x90),
                (16, 0x4e06, 1, 0x90)
            ]
        );
    }

    #[test]
    fn operation_state_counter_map_rejects_a_short_non_suffix_lane() {
        let bytes = [
            0x05, 0x01, 0x12, 0x34, 0x56, 0x4e, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99,
            0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99,
            0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99,
            0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99,
            0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99,
        ];
        assert!(crate::om::state_counter::StateCounterMap::read(&bytes, 0).is_none());
    }
}
