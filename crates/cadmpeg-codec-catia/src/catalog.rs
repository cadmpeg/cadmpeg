// SPDX-License-Identifier: Apache-2.0
//! Framed CATIA `7C02` UTF-8 string catalogs.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashSet;
use std::ops::Range;

use cadmpeg_core::decode::View;

use crate::value_block::ValueBlock;
use crate::wire::source_frame::blocks;
use crate::wire::tokens::compact_atom;

const PREFIX: [&str; 4] = ["CATCatalogManager", "catalogManager", "catalogLinks", ""];

const SHORT_PREFIX: [&str; 3] = ["catalogManager", "catalogLinks", ""];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Opening {
    /// The catalog opens with a manager prefix.
    Prefixed,
    /// A value block ends where the catalog starts.
    AfterValueBlock,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Catalog {
    pub(crate) pos: usize,
    pub(crate) total_len: usize,
    pub(crate) entries: Vec<CatalogEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CatalogEntry {
    pub(crate) ordinal: u32,
    pub(crate) pos: usize,
    pub(crate) value: String,
}

// resource-cap: MAX_CATALOG_WALK_BYTES_PER_INPUT_BYTE = 4
pub(crate) const MAX_CATALOG_WALK_BYTES_PER_INPUT_BYTE: usize = 4;

#[derive(Debug, Default)]
pub(crate) struct CatalogScan {
    pub(crate) catalogs: Vec<Catalog>,
    pub(crate) bounded_candidates: usize,
}

/// The catalogs of `bytes`. A `7C02` candidate is a catalog when it opens with a
/// manager prefix, or when it stands directly after one of `value_blocks`, whose
/// end fixes its framing.
pub(crate) fn parse(bytes: &[u8], value_blocks: &[ValueBlock]) -> CatalogScan {
    let mut walk_allowance = bytes
        .len()
        .checked_mul(MAX_CATALOG_WALK_BYTES_PER_INPUT_BYTE)
        .unwrap_or(bytes.len());
    let mut bounded_candidates = 0_usize;
    let mut read =
        |frame, opening| match parse_candidate(bytes, frame, opening, &mut walk_allowance) {
            Candidate::Catalog(catalog) => Some(catalog),
            Candidate::Rejected => None,
            Candidate::Bounded => {
                if let Some(next) = bounded_candidates.checked_add(1) {
                    bounded_candidates = next;
                }
                None
            }
        };
    let mut catalogs = blocks(bytes, 0x02, 0, |frame| read(frame, Opening::Prefixed));
    let found = catalogs
        .iter()
        .map(|catalog| catalog.pos)
        .collect::<HashSet<_>>();
    for start in value_blocks
        .iter()
        .filter_map(|block| block.pos.checked_add(block.total_len()))
        .filter(|start| !found.contains(start))
    {
        let frame = bytes
            .get(start..)
            .filter(|tail| tail.starts_with(&[0x7c, 0x02]))
            .and_then(|_| View::u32_le_at(bytes, start.checked_add(2)?))
            .and_then(|length| start.checked_add(usize::try_from(length).ok()?))
            .filter(|end| *end <= bytes.len())
            .map(|end| start..end);
        if let Some(catalog) = frame.and_then(|frame| read(frame, Opening::AfterValueBlock)) {
            catalogs.push(catalog);
        }
    }
    catalogs.sort_by_key(|catalog| catalog.pos);
    CatalogScan {
        catalogs,
        bounded_candidates,
    }
}

enum Candidate {
    Catalog(Catalog),
    Rejected,
    Bounded,
}

fn parse_candidate(
    bytes: &[u8],
    frame: Range<usize>,
    opening: Opening,
    allowance: &mut usize,
) -> Candidate {
    let Some((entry_count, mut at)) = entry_run(bytes, &frame) else {
        return Candidate::Rejected;
    };
    let Range { start: pos, end } = frame;
    let mut entries = Vec::new();
    let mut manager = None;
    for ordinal in 0..entry_count {
        let Some((value_len, header_len)) = entry_header(bytes, at) else {
            return Candidate::Rejected;
        };
        let Some(value_start) = at.checked_add(header_len) else {
            return Candidate::Rejected;
        };
        let Some(next) = value_start
            .checked_add(value_len)
            .filter(|next| *next <= end)
        else {
            return Candidate::Rejected;
        };
        let Some(span) = next.checked_sub(at) else {
            return Candidate::Rejected;
        };
        let Some(remaining) = allowance.checked_sub(span) else {
            return Candidate::Bounded;
        };
        *allowance = remaining;
        let Some(raw) = bytes.get(value_start..next) else {
            return Candidate::Rejected;
        };
        if opening == Opening::Prefixed && !prefix_entry(&mut manager, ordinal, raw) {
            return Candidate::Rejected;
        }
        let (Ok(value), Ok(ordinal)) = (std::str::from_utf8(raw), u32::try_from(ordinal)) else {
            return Candidate::Rejected;
        };
        entries.push((ordinal, at, value));
        at = next;
    }
    let prefixed = opening == Opening::AfterValueBlock
        || manager.is_some_and(|manager| entries.len() >= manager.len());
    if at != end || !prefixed {
        return Candidate::Rejected;
    }
    let Some(total_len) = end.checked_sub(pos) else {
        return Candidate::Rejected;
    };
    Candidate::Catalog(Catalog {
        pos,
        total_len,
        entries: entries
            .into_iter()
            .map(|(ordinal, pos, value)| CatalogEntry {
                ordinal,
                pos,
                value: value.to_owned(),
            })
            .collect(),
    })
}

fn prefix_entry(manager: &mut Option<&'static [&'static str]>, ordinal: usize, raw: &[u8]) -> bool {
    if ordinal == 0 {
        *manager = [&PREFIX[..], &SHORT_PREFIX[..]]
            .into_iter()
            .find(|prefix| prefix.first().is_some_and(|first| raw == first.as_bytes()));
        return manager.is_some();
    }
    manager.is_some_and(|manager| {
        manager
            .get(ordinal)
            .is_none_or(|prefix| raw == prefix.as_bytes())
    })
}

fn entry_run(bytes: &[u8], frame: &Range<usize>) -> Option<(usize, usize)> {
    if frame.len() < 7 {
        return None;
    }
    let (declared_count, at) = compact_atom(bytes, frame.start.checked_add(6)?)?;
    let entry_count = usize::try_from(declared_count.checked_sub(1)?).ok()?;
    (entry_count <= frame.end.checked_sub(at)?).then_some((entry_count, at))
}

fn entry_header(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    match *bytes.get(at)? {
        0 => Some((
            usize::try_from(View::u32_le_at(bytes, at.checked_add(1)?)?).ok()?,
            5,
        )),
        len => Some((usize::from(len).checked_sub(1)?, 1)),
    }
}

#[cfg(test)]
mod tests;
