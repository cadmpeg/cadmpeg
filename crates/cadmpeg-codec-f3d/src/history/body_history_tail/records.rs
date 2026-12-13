// SPDX-License-Identifier: Apache-2.0
//! Facts used when comparing revisions of the same entity in a body tail.

use std::collections::HashMap;

use cadmpeg_asm::sab::{Record, Token};

use crate::history::binding::transition_geometry::same_content;

pub(crate) struct TailRecord {
    pub(super) tokens: usize,
    pub(super) attribute: bool,
    pub(super) shape: Option<Box<[i64; 5]>>,
    content: Content,
}

enum Content {
    /// The revision of a representative with exactly equal content.
    Class(i64),
    /// A record containing a NaN can compare unequal even to itself.
    Unordered,
    Original(Box<Record>),
}

impl TailRecord {
    pub(super) fn same_content(&self, other: &Self) -> bool {
        match (&self.content, &other.content) {
            (Content::Class(left), Content::Class(right)) => left == right,
            (Content::Original(left), Content::Original(right)) => same_content(left, right),
            _ => false,
        }
    }
}

/// The archive maps each revision to its stable entity index. Tail comparisons
/// always read the two revisions of one slot. Give equal payloads in that slot
/// one representative, without relying on a digest for equality. Keep long
/// revision runs verbatim so building the index never takes quadratic work.
pub(crate) fn compact(archive: HashMap<i64, Record>) -> HashMap<i64, TailRecord> {
    let mut rows = archive.into_iter().collect::<Vec<_>>();
    rows.sort_unstable_by_key(|(_, record)| record.index);
    let mut out = HashMap::with_capacity(rows.len());
    for group in rows.chunk_by(|(_, a), (_, b)| a.index == b.index) {
        for (at, (revision, record)) in group.iter().enumerate() {
            let content = if group.len() > 8 {
                Content::Original(Box::new(record.clone()))
            } else if !same_content(record, record) {
                Content::Unordered
            } else {
                let equal = group[..at]
                    .iter()
                    .find(|(_, other)| same_content(record, other));
                Content::Class(equal.map_or(*revision, |(id, _)| *id))
            };
            out.insert(
                *revision,
                TailRecord {
                    tokens: record.tokens.len(),
                    attribute: record.name.ends_with("-attrib"),
                    shape: shape(record).map(Box::new),
                    content,
                },
            );
        }
    }
    out
}

fn shape(record: &Record) -> Option<[i64; 5]> {
    if record.name != "body" || record.chunk_len() != 6 {
        return None;
    }
    match (
        record.chunk(0),
        record.chunk(1),
        record.chunk(2),
        record.chunk(3),
        record.chunk(4),
        record.chunk(5),
    ) {
        (
            Some(Token::Ref(_)),
            Some(Token::Long(key)),
            Some(Token::Ref(pattern)),
            Some(Token::Ref(lump)),
            Some(Token::Ref(wire)),
            Some(Token::Ref(transform)),
        ) => Some([*key, *pattern, *lump, *wire, *transform]),
        _ => None,
    }
}
