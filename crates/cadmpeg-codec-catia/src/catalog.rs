// SPDX-License-Identifier: Apache-2.0
//! Framed CATIA `7C02` UTF-8 string catalogs.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::ops::Range;

use cadmpeg_core::decode::View;

use crate::wire::source_frame::blocks;
use crate::wire::tokens::compact_atom;

const PREFIX: [&str; 4] = ["CATCatalogManager", "catalogManager", "catalogLinks", ""];

const SHORT_PREFIX: [&str; 3] = ["catalogManager", "catalogLinks", ""];

#[derive(Clone, Copy)]
enum Opening {
    Long,
    Short,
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

pub(crate) fn parse(bytes: &[u8]) -> CatalogScan {
    let mut walk_allowance = bytes
        .len()
        .checked_mul(MAX_CATALOG_WALK_BYTES_PER_INPUT_BYTE)
        .unwrap_or(bytes.len());
    let mut bounded_candidates = 0_usize;
    let catalogs = blocks(bytes, 0x02, 0, |frame| {
        match parse_candidate(bytes, frame, &mut walk_allowance) {
            Candidate::Catalog(catalog) => Some(catalog),
            Candidate::Rejected => None,
            Candidate::Bounded => {
                if let Some(next) = bounded_candidates.checked_add(1) {
                    bounded_candidates = next;
                }
                None
            }
        }
    });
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

fn parse_candidate(bytes: &[u8], frame: Range<usize>, allowance: &mut usize) -> Candidate {
    let Some((entry_count, mut at)) = entry_run(bytes, &frame) else {
        return Candidate::Rejected;
    };
    let Range { start: pos, end } = frame;
    let mut entries = Vec::new();
    let mut opening = None;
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
        if !prefix_entry(&mut opening, ordinal, raw) {
            return Candidate::Rejected;
        }
        let (Ok(value), Ok(ordinal)) = (std::str::from_utf8(raw), u32::try_from(ordinal)) else {
            return Candidate::Rejected;
        };
        entries.push((ordinal, at, value));
        at = next;
    }
    let Some(opening) = opening else {
        return Candidate::Rejected;
    };
    let prefix_len = match opening {
        Opening::Long => PREFIX.len(),
        Opening::Short => SHORT_PREFIX.len(),
    };
    if at != end || entries.len() < prefix_len {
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

fn prefix_entry(opening: &mut Option<Opening>, ordinal: usize, raw: &[u8]) -> bool {
    if ordinal == 0 {
        if raw == PREFIX[0].as_bytes() {
            *opening = Some(Opening::Long);
            return true;
        }
        if raw == SHORT_PREFIX[0].as_bytes() {
            *opening = Some(Opening::Short);
            return true;
        }
        return false;
    }
    let expected = match opening {
        Some(Opening::Long) => PREFIX.get(ordinal),
        Some(Opening::Short) => SHORT_PREFIX.get(ordinal),
        None => return false,
    };
    expected.is_none_or(|prefix| raw == prefix.as_bytes())
}

fn entry_run(bytes: &[u8], frame: &Range<usize>) -> Option<(usize, usize)> {
    if frame.len() < 8 {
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
