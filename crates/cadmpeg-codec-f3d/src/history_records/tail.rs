// SPDX-License-Identifier: Apache-2.0
//! Record content comparison and compacted tail records for revision checks.

use super::archive::HistoricalRecordArchive;
use super::fast_map::{FastBuildHasher, FastMap, SlotHasher};
use cadmpeg_asm::sab::{Record, Token};
use std::hash::Hasher;

pub(crate) struct TailRecord {
    pub(crate) tokens: usize,
    pub(crate) attribute: bool,
    pub(crate) shape: Option<Box<[i64; 5]>>,
    content: Content,
}

enum Content {
    /// The revision of a representative with exactly equal content.
    Class(i64),
    /// A record containing a NaN can compare unequal even to itself.
    Unordered,
}

impl TailRecord {
    pub(crate) fn same_content(&self, other: &Self) -> bool {
        match (&self.content, &other.content) {
            (Content::Class(left), Content::Class(right)) => left == right,
            _ => false,
        }
    }
}

pub(crate) fn same_content(before: &Record, after: &Record) -> bool {
    if before.name != after.name {
        return false;
    }
    let (before, after) = (payload(before), payload(after));
    match (before.split_first(), after.split_first()) {
        (Some((Token::Ref(_), before)), Some((Token::Ref(_), after))) => before == after,
        _ => before == after,
    }
}

/// The payload fields of `record`. The first retained snapshot record keeps
/// the entity name chain that the `End-of-ASM-History-Section` chain wraps
/// at the start of its tokens; its fields follow the terminal identifier.
pub(crate) fn payload(record: &Record) -> &[Token] {
    let mut rest = record.name.as_str();
    for (index, token) in record.tokens.iter().enumerate() {
        match token {
            Token::SubIdent(part) => {
                let Some(tail) = rest
                    .strip_prefix(part.as_str())
                    .and_then(|suffix| suffix.strip_prefix('-'))
                else {
                    break;
                };
                rest = tail;
            }
            Token::Ident(part) if rest == part => return &record.tokens[index + 1..],
            _ => break,
        }
    }
    &record.tokens
}

/// The archive maps each revision to its stable entity index. Tail comparisons
/// always read the two revisions of one slot. Group equal payloads in that slot
/// by a 64-bit hash bucket and verify exact token equality against bucket
/// representatives, retaining no decoded `Record` copies.
pub(crate) fn compact(archive: &HistoricalRecordArchive) -> FastMap<i64, TailRecord> {
    let mut rows = archive
        .iter()
        .map(|(revision, record)| (record.index, revision))
        .collect::<Vec<_>>();
    rows.sort_unstable_by_key(|&(slot, _)| slot);
    let compact_chunk = |slice: &[(usize, i64)]| -> Vec<(i64, TailRecord)> {
        let mut local = Vec::new();
        let mut buckets: FastMap<u64, Vec<i64>> = FastMap::default();
        for group in slice.chunk_by(|a, b| a.0 == b.0) {
            if group.len() == 1 {
                let revision = group[0].1;
                let Some(record) = archive.get(revision) else {
                    continue;
                };
                let content = if tail_has_nan(tail_fields(record)) {
                    Content::Unordered
                } else {
                    Content::Class(revision)
                };
                local.push((
                    revision,
                    TailRecord {
                        tokens: record.tokens.len(),
                        attribute: record.name.ends_with("-attrib"),
                        shape: shape(record).map(Box::new),
                        content,
                    },
                ));
                continue;
            }
            buckets.clear();
            for &(_, revision) in group {
                let Some(record) = archive.get(revision) else {
                    continue;
                };
                let content = match tail_content_hash(record) {
                    None => Content::Unordered,
                    Some(hash) => {
                        let bucket = buckets.entry(hash).or_default();
                        let equal = bucket.iter().find(|&&id| {
                            archive
                                .get(id)
                                .is_some_and(|other| same_tail_content(record, other))
                        });
                        if let Some(&rep) = equal {
                            Content::Class(rep)
                        } else {
                            bucket.push(revision);
                            Content::Class(revision)
                        }
                    }
                };
                local.push((
                    revision,
                    TailRecord {
                        tokens: record.tokens.len(),
                        attribute: record.name.ends_with("-attrib"),
                        shape: shape(record).map(Box::new),
                        content,
                    },
                ));
            }
        }
        local
    };
    let workers = cadmpeg_core::parallelism();
    let mut out = FastMap::with_capacity_and_hasher(rows.len(), FastBuildHasher::default());
    if workers > 1 && rows.len() >= 16_384 {
        let target = rows.len().div_ceil(workers * 2).max(2048);
        let mut ranges = Vec::new();
        let mut start = 0_usize;
        while start < rows.len() {
            let mut end = (start + target).min(rows.len());
            while end < rows.len() && rows[end].0 == rows[end - 1].0 {
                end += 1;
            }
            ranges.push(&rows[start..end]);
            start = end;
        }
        let parts = crate::scoped::ordered(ranges.len(), |i| compact_chunk(ranges[i]));
        for part in parts {
            for (rev, rec) in part {
                out.insert(rev, rec);
            }
        }
        return out;
    }
    for (rev, rec) in compact_chunk(&rows) {
        out.insert(rev, rec);
    }
    out
}

fn tail_fields(record: &Record) -> &[Token] {
    let tokens = payload(record);
    let skip = match tokens {
        [Token::Ref(_), Token::Long(_), ..] if record.name == "face" => 2,
        [Token::Ref(_), ..] => 1,
        _ => 0,
    };
    &tokens[skip..]
}

fn same_tail_content(before: &Record, after: &Record) -> bool {
    before.name == after.name && tail_fields(before) == tail_fields(after)
}

fn hash_f64(hasher: &mut SlotHasher, value: f64) -> Option<()> {
    if value.is_nan() {
        return None;
    }
    let normalized = if value == 0.0 { 0.0 } else { value };
    hasher.write_u64(normalized.to_bits());
    Some(())
}

fn tail_has_nan(tokens: &[Token]) -> bool {
    tokens.iter().any(|token| match token {
        Token::Float(value) => value.is_nan(),
        Token::Double(value) => value.is_nan(),
        Token::Position(values) | Token::Vector3(values) => values.iter().any(|v| v.is_nan()),
        Token::Vector2(values) => values.iter().any(|v| v.is_nan()),
        Token::Char(_)
        | Token::Short(_)
        | Token::Long(_)
        | Token::Str(_)
        | Token::True
        | Token::False
        | Token::Ref(_)
        | Token::SubtypeOpen
        | Token::SubtypeClose
        | Token::Enum(_)
        | Token::Int64(_)
        | Token::Ident(_)
        | Token::SubIdent(_) => false,
    })
}

fn tail_content_hash(record: &Record) -> Option<u64> {
    let mut hasher = SlotHasher::default();
    hasher.write(record.name.as_bytes());
    let tokens = tail_fields(record);
    hasher.write_usize(tokens.len());
    for token in tokens {
        match token {
            Token::Char(value) => {
                hasher.write_u8(2);
                hasher.write_u8(*value);
            }
            Token::Short(value) => {
                hasher.write_u8(3);
                hasher.write_i16(*value);
            }
            Token::Long(value) => {
                hasher.write_u8(4);
                hasher.write_i64(*value);
            }
            Token::Float(value) => {
                if value.is_nan() {
                    return None;
                }
                hasher.write_u8(5);
                let normalized = if *value == 0.0 { 0.0 } else { *value };
                hasher.write_u32(normalized.to_bits());
            }
            Token::Double(value) => {
                hasher.write_u8(6);
                hash_f64(&mut hasher, *value)?;
            }
            Token::Str(value) => {
                hasher.write_u8(7);
                hasher.write(value.as_bytes());
            }
            Token::True => hasher.write_u8(10),
            Token::False => hasher.write_u8(11),
            Token::Ref(value) => {
                hasher.write_u8(12);
                hasher.write_i64(*value);
            }
            Token::SubtypeOpen => hasher.write_u8(15),
            Token::SubtypeClose => hasher.write_u8(16),
            Token::Enum(value) => {
                hasher.write_u8(21);
                hasher.write_i64(*value);
            }
            Token::Position(values) => {
                hasher.write_u8(19);
                for value in values {
                    hash_f64(&mut hasher, *value)?;
                }
            }
            Token::Vector3(values) => {
                hasher.write_u8(20);
                for value in values {
                    hash_f64(&mut hasher, *value)?;
                }
            }
            Token::Vector2(values) => {
                hasher.write_u8(22);
                for value in values {
                    hash_f64(&mut hasher, *value)?;
                }
            }
            Token::Int64(value) => {
                hasher.write_u8(23);
                hasher.write_i64(*value);
            }
            Token::Ident(value) => {
                hasher.write_u8(13);
                hasher.write(value.as_str().as_bytes());
            }
            Token::SubIdent(value) => {
                hasher.write_u8(14);
                hasher.write(value.as_str().as_bytes());
            }
        }
    }
    Some(hasher.finish())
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
