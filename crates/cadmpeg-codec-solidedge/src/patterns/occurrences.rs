// SPDX-License-Identifier: Apache-2.0
//! Pattern occurrence tables and smart-group entries (§8.1, §8.3).

use std::collections::BTreeSet;

use cadmpeg_core::decode::{bounded_len, View};
use cadmpeg_ir::design::names::InstanceIndex;

use super::{
    after_counted_name, word, FIRST_COUNT_AFTER_GUID, KIND_AFTER_GUID, KIND_CIRCULAR,
    SECOND_COUNT_AFTER_GUID, WORD,
};
use crate::layout::{
    pattern_occurrence, pattern_occurrence_table, smart_pattern_group, smart_pattern_occurrence,
};
use crate::psm::Object;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Occurrences {
    counts: [u32; 2],
    total: u32,
    suppressed: BTreeSet<[u32; 2]>,
}

impl Occurrences {
    pub(super) fn counts(&self) -> [u32; 2] {
        self.counts
    }

    pub(super) fn active_copies(&self) -> Option<usize> {
        usize::try_from(self.total)
            .ok()?
            .checked_sub(self.suppressed.len().checked_add(1)?)
    }

    pub(super) fn copy_positions(&self) -> impl Iterator<Item = usize> + '_ {
        (1..self.total)
            .filter(|position| {
                !self
                    .suppressed
                    .contains(&[position / self.counts[1], position % self.counts[1]])
            })
            .filter_map(|position| usize::try_from(position).ok())
    }

    pub(super) fn skipped(&self, two_runs: bool) -> Result<Vec<InstanceIndex>, String> {
        self.suppressed
            .iter()
            .map(|indices| {
                indices
                    .iter()
                    .take(if two_runs { 2 } else { 1 })
                    .map(|&index| i32::try_from(index))
                    .collect::<Result<Vec<_>, _>>()
                    .map(InstanceIndex)
                    .map_err(|_| "an occurrence index does not fit".to_owned())
            })
            .collect()
    }
}

pub(super) fn parameter_counts(object: &Object<'_>, base: usize) -> Result<[u32; 2], String> {
    let at = |offset: usize, what: &str| {
        word(
            object,
            base.checked_add(offset)
                .ok_or_else(|| "an offset overflows".to_owned())?,
            what,
        )
    };
    Ok([
        at(FIRST_COUNT_AFTER_GUID, "first count")?,
        if at(KIND_AFTER_GUID, "pattern kind")? == KIND_CIRCULAR {
            1
        } else {
            at(SECOND_COUNT_AFTER_GUID, "second count")?
        },
    ])
}

pub(super) fn table(
    object: &Object<'_>,
    base: usize,
    counts: [u32; 2],
) -> Result<Occurrences, String> {
    let invalid =
        || "the occurrence table does not fit or has invalid indices or states".to_owned();
    let read = || {
        let count = View::u32_le_at(
            object.bytes,
            base.checked_add(pattern_occurrence_table::COUNT)?,
        )?;
        if counts[0] == 0 || counts[1] == 0 || counts[0].checked_mul(counts[1]) != Some(count) {
            return None;
        }
        let start = base.checked_add(pattern_occurrence_table::LEN)?;
        let size = bounded_len(
            u64::from(count),
            pattern_occurrence::LEN,
            object.bytes.len().checked_sub(start)?,
        )?
        .checked_mul(pattern_occurrence::LEN)?;
        let entries = object.bytes.get(start..start.checked_add(size)?)?;
        let mut seen = BTreeSet::new();
        let mut suppressed = BTreeSet::new();
        for entry in entries.chunks_exact(pattern_occurrence::LEN) {
            let index = [
                u32::from(View::u16_le_at(entry, pattern_occurrence::FIRST_INDEX)?),
                u32::from(View::u16_le_at(entry, pattern_occurrence::SECOND_INDEX)?),
            ];
            if index[0] >= counts[0] || index[1] >= counts[1] || !seen.insert(index) {
                return None;
            }
            match (
                View::u32_le_at(entry, pattern_occurrence::SUPPRESSED)?,
                View::u32_le_at(entry, pattern_occurrence::SUPPRESSED_REPEAT)?,
            ) {
                (0, 0) => {}
                (1, 1) if index != [0, 0] => {
                    suppressed.insert(index);
                }
                _ => return None,
            }
        }
        Some(Occurrences {
            counts,
            total: count,
            suppressed,
        })
    };
    read().ok_or_else(invalid)
}

pub(super) fn smart_entries(group: &Object<'_>) -> Option<(Occurrences, usize)> {
    let bytes = group.bytes;
    let counts = [
        View::u32_le_at(bytes, smart_pattern_group::FIRST_COUNT)?,
        View::u32_le_at(bytes, smart_pattern_group::SECOND_COUNT)?,
    ];
    let total = counts[0].checked_mul(counts[1])?;
    let mut at = smart_pattern_group::LEN;
    if total < 2 || counts[1] == 0 {
        return None;
    }
    bounded_len(
        u64::from(total),
        smart_pattern_occurrence::LEN + 1,
        bytes.len().checked_sub(at)?,
    )?;
    let mut suppressed = BTreeSet::new();
    for position in 0..total {
        let made = View::u32_le_at(bytes, at.checked_add(smart_pattern_occurrence::MADE)?)?;
        if View::u32_le_at(bytes, at.checked_add(smart_pattern_occurrence::SEPARATOR)?)? != 1 {
            return None;
        }
        match (position, made) {
            (0, 0) | (1.., 1) => {}
            (1.., 0) => {
                suppressed.insert([position / counts[1], position % counts[1]]);
            }
            _ => return None,
        }
        at = after_counted_name(
            bytes,
            at.checked_add(smart_pattern_occurrence::NAME_LENGTH)?,
        )?;
    }
    (View::u32_le_at(bytes, at)? == 0).then_some((
        Occurrences {
            counts,
            total,
            suppressed,
        },
        at.checked_add(WORD)?,
    ))
}
