// SPDX-License-Identifier: Apache-2.0
//! Facts used when comparing revisions of the same entity in a body tail.

use crate::history::{binding::FastMap, HistoricalRecordArchive};

use cadmpeg_asm::sab::{Record, Token};

use crate::history::binding::transition_geometry::payload;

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
pub(crate) fn compact(archive: HistoricalRecordArchive) -> FastMap<i64, TailRecord> {
    let mut rows = archive
        .iter()
        .map(|(revision, record)| (record.index, revision))
        .collect::<Vec<_>>();
    rows.sort_unstable_by_key(|&(slot, _)| slot);
    let mut archive = archive;
    let mut out = FastMap::with_capacity_and_hasher(
        rows.len(),
        crate::history::binding::FastBuildHasher::default(),
    );
    for group in rows.chunk_by(|a, b| a.0 == b.0) {
        for (at, &(_, revision)) in group.iter().enumerate() {
            let Some(record) = archive.get(revision) else {
                continue;
            };
            let tokens = record.tokens.len();
            let attribute = record.name.ends_with("-attrib");
            let shape = shape(record).map(Box::new);
            let content = if group.len() > 8 {
                let Ok(index) = usize::try_from(revision) else {
                    continue;
                };
                let Some(record) = archive.0[index].take() else {
                    continue;
                };
                Content::Original(Box::new(record))
            } else if !same_content(record, record) {
                Content::Unordered
            } else {
                let equal = group[..at].iter().find(|(_, id)| {
                    archive
                        .get(*id)
                        .is_some_and(|other| same_content(record, other))
                });
                Content::Class(equal.map_or(revision, |(_, id)| *id))
            };
            out.insert(
                revision,
                TailRecord {
                    tokens,
                    attribute,
                    shape,
                    content,
                },
            );
        }
    }
    out
}

fn same_content(before: &Record, after: &Record) -> bool {
    if before.name != after.name {
        return false;
    }
    let fields = |record: &Record| {
        let tokens = payload(record);
        match tokens {
            [Token::Ref(_), Token::Long(_), ..] if record.name == "face" => 2,
            [Token::Ref(_), ..] => 1,
            _ => 0,
        }
    };
    payload(before)[fields(before)..] == payload(after)[fields(after)..]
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
