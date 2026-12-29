// SPDX-License-Identifier: Apache-2.0
//! Family-of-assemblies documents (`docs/formats/solidedge.md` §1.1): the
//! active member, the occurrences the member table lists for it and the
//! occurrences it excludes.

use std::collections::BTreeSet;

use cadmpeg_core::decode::View;

use crate::layout::{
    family_block, family_member_header, family_occurrence_entry, family_replacement_entry,
    family_replacement_tail,
};

pub(crate) const MEMBERS_PATH: &str = "Master\u{1}/Family of Assemblies Members";

const RECORD_TAG: [u8; 4] = *b"QQQ\0";
/// Identifiers of members are `0xa000` plus a nonzero ordinal.
const MEMBER_ID_BASE: u32 = 0xa000;
const FIRST_ACTIVE_BIT: u32 = 2;
fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    View::u32_le_at(bytes, at)
}

fn name_at(bytes: &[u8], at: usize) -> Option<(String, usize)> {
    let (text, end) = crate::counted_utf16(bytes, at)?;
    let name = text.strip_suffix('\0')?;
    (!name.is_empty() && !name.contains('\0')).then(|| (name.to_owned(), end))
}

pub(crate) fn active_name(bytes: &[u8]) -> Option<String> {
    name_at(bytes, 0).map(|(name, _)| name)
}

fn record_starts(table: &[u8]) -> Vec<usize> {
    (0..table
        .len()
        .checked_sub(family_member_header::LEN)
        .map_or(0, |last| last + 1))
        .filter(|&at| {
            table[at..at + 4] == RECORD_TAG
                && u32_at(table, at + family_member_header::MEMBER)
                    .is_some_and(|id| id > MEMBER_ID_BASE && id & 0xffff_f000 == MEMBER_ID_BASE)
        })
        .collect()
}

struct Record {
    excluded: BTreeSet<u32>,
    listed: BTreeSet<u32>,
    word: u32,
    has_replacements: bool,
}

pub(crate) struct Selection {
    pub(crate) listed: BTreeSet<u32>,
    pub(crate) excluded: BTreeSet<u32>,
    pub(crate) unresolved: bool,
    pub(crate) has_replacements: bool,
}

fn record_at(table: &[u8], start: usize, end: usize) -> Option<Record> {
    let (_, name_end) = name_at(table, start + family_member_header::LEN)?;
    let record = table.get(start..end)?;
    let after_name = name_end - start;
    let (excluded, replacement_at) = crate::counted_words(record, after_name)?;
    let (replacements, replacements_end) =
        crate::counted_span(record, replacement_at, family_replacement_entry::LEN)?;
    let blocks = replacements_end.checked_add(family_replacement_tail::LEN)?;
    for block in 0..2 {
        let at = blocks.checked_add(block * family_block::LEN)?;
        (u32_at(record, at)? == family_block::OPENING_VALUE
            && u32_at(record, at.checked_add(family_block::CLOSING)?)?
                == family_block::CLOSING_VALUE)
            .then_some(())?;
    }
    let count_at = blocks.checked_add(2 * family_block::LEN)?;
    let (occurrences, after_list) =
        crate::counted_span(record, count_at, family_occurrence_entry::LEN)?;
    let listed = occurrences
        .chunks_exact(family_occurrence_entry::LEN)
        .map(|entry| u32_at(entry, 0))
        .collect::<Option<BTreeSet<u32>>>()?;
    let word = u32_at(record, record.len().checked_sub(4)?)?;
    (record.len() >= after_list.checked_add(4)?).then_some(())?;
    Some(Record {
        excluded,
        listed,
        word,
        has_replacements: !replacements.is_empty(),
    })
}

pub(crate) fn select(table: &[u8], named: &str) -> Option<Selection> {
    let starts = record_starts(table);
    let records: Vec<Option<Record>> = starts
        .iter()
        .enumerate()
        .map(|(index, &start)| {
            let end = starts.get(index + 1).copied().unwrap_or(table.len());
            record_at(table, start, end)
        })
        .collect();
    let named_index = starts.iter().position(|&start| {
        name_at(table, start + family_member_header::LEN)
            .is_some_and(|(name, _)| name.eq_ignore_ascii_case(named))
    })?;
    let mut active = named_index;
    let mut unresolved = false;
    match records.first().and_then(Option::as_ref) {
        Some(first) if first.word & FIRST_ACTIVE_BIT != 0 => unresolved = named_index != 0,
        Some(_) if records.len() == 2 => active = 1,
        _ => unresolved = true,
    }
    let record = records.into_iter().nth(active)??;
    Some(Selection {
        listed: record.listed,
        excluded: record.excluded,
        unresolved,
        has_replacements: record.has_replacements,
    })
}

#[cfg(test)]
mod tests;
