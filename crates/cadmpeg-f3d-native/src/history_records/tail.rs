// SPDX-License-Identifier: Apache-2.0
//! Record content comparison and compacted tail records for revision checks.

use super::archive::HistoricalRecordArchive;
use super::fast_map::FastMap;
use cadmpeg_asm::history::content::payload;
use cadmpeg_asm::history::{
    ArchiveLease, ArchiveRecordKey, ChunkRef, ChunkSummary, IntegerTag, RevisionMeta, TokenCursor,
};
use cadmpeg_asm::sab::{Record, Token};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_ir::identity_hash::{FastBuildHasher, IdentityHasher};
use std::hash::Hasher;

pub struct TailRecord {
    pub tokens: usize,
    pub attribute: bool,
    pub shape: Option<Box<[i64; 5]>>,
    content: Content,
}

enum Content {
    Class(i64),
    /// A record containing a NaN can compare unequal even to itself.
    Unordered,
}

impl TailRecord {
    pub fn same_content(&self, other: &Self) -> bool {
        match (&self.content, &other.content) {
            (Content::Class(left), Content::Class(right)) => left == right,
            _ => false,
        }
    }
}

pub fn compact(archive: &HistoricalRecordArchive) -> FastMap<i64, TailRecord> {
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
                        attribute: record.is_attribute(),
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
                        attribute: record.is_attribute(),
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
        let parts = Schedule::at_once(workers).map(ranges.len(), |i| compact_chunk(ranges[i]));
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

/// Streaming variant of [`compact`] operating directly over a leased
/// [`cadmpeg_asm::history::RawSabArchive`], without materializing
/// `HistoricalRecordArchive` or `TokenSlice` slabs.
pub fn compact_lease(lease: &ArchiveLease<'_>) -> FastMap<i64, TailRecord> {
    let archive = lease.archive();
    let mut rows = (0..archive.revision_count())
        .filter_map(|index| {
            let revision = i64::try_from(index).ok()?;
            let key = archive.record_key(revision)?;
            let slot = archive.slot_of(key)?;
            Some((slot.get(), revision, key))
        })
        .collect::<Vec<_>>();
    rows.sort_unstable_by_key(|&(slot, _, _)| slot);
    let compact_chunk = |slice: &[(i64, i64, ArchiveRecordKey)]| -> Vec<(i64, TailRecord)> {
        let mut local = Vec::new();
        let mut buckets: FastMap<u64, Vec<(i64, ArchiveRecordKey)>> = FastMap::default();
        for group in slice.chunk_by(|a, b| a.0 == b.0) {
            if group.len() == 1 {
                let (_, revision, key) = group[0];
                let Some(meta) = archive.meta(key) else {
                    continue;
                };
                let name = archive.kind_name(meta.kind());
                let content = match stream_tail_cursor(lease, key, name) {
                    Some(cursor) => {
                        if stream_tail_has_nan(cursor) {
                            Content::Unordered
                        } else {
                            Content::Class(revision)
                        }
                    }
                    None => Content::Unordered,
                };
                local.push((
                    revision,
                    TailRecord {
                        tokens: cadmpeg_core::decode::index_from_u32(meta.token_count()),
                        attribute: meta.has(RevisionMeta::IS_ATTRIBUTE),
                        shape: stream_shape(lease, key, meta, name).map(Box::new),
                        content,
                    },
                ));
                continue;
            }
            buckets.clear();
            for &(_, revision, key) in group {
                let Some(meta) = archive.meta(key) else {
                    continue;
                };
                let name = archive.kind_name(meta.kind());
                let content = match stream_tail_content_hash(lease, key, name) {
                    None => Content::Unordered,
                    Some(hash) => {
                        let bucket = buckets.entry(hash).or_default();
                        let equal = bucket.iter().find(|&&(_, other_key)| {
                            same_stream_tail_content(lease, key, other_key)
                        });
                        if let Some(&(rep, _)) = equal {
                            Content::Class(rep)
                        } else {
                            bucket.push((revision, key));
                            Content::Class(revision)
                        }
                    }
                };
                local.push((
                    revision,
                    TailRecord {
                        tokens: cadmpeg_core::decode::index_from_u32(meta.token_count()),
                        attribute: meta.has(RevisionMeta::IS_ATTRIBUTE),
                        shape: stream_shape(lease, key, meta, name).map(Box::new),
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
        let parts = Schedule::at_once(workers).map(ranges.len(), |i| compact_chunk(ranges[i]));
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

/// Advance past an embedded `End-of-ASM-History-Section` name-chain prefix
/// (matching `cadmpeg_asm::history::content::payload`) and then skip the
/// leading attribute-chain ref (plus face key `Token::Long` on `face`),
/// matching [`tail_fields`].
fn stream_tail_cursor<'a>(
    lease: &ArchiveLease<'a>,
    key: ArchiveRecordKey,
    name: &str,
) -> Option<TokenCursor<'a>> {
    let base = lease.cursor(key)?;
    let mut payload_cursor = base.clone();
    let mut probe = base.clone();
    let mut rest = name;
    while let Some(Ok(token)) = probe.next() {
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
            Token::Ident(part) if rest == part => {
                payload_cursor = probe;
                break;
            }
            _ => break,
        }
    }
    let mut after_first = payload_cursor.clone();
    if let Some(Ok(Token::Ref(_))) = after_first.next() {
        if name == "face" {
            let mut after_second = after_first.clone();
            if let Some(Ok(Token::Long(_))) = after_second.next() {
                return Some(after_second);
            }
        }
        return Some(after_first);
    }
    Some(payload_cursor)
}

fn token_has_nan(token: &Token) -> bool {
    match token {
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
    }
}

fn stream_tail_has_nan(cursor: TokenCursor<'_>) -> bool {
    for item in cursor {
        let Ok(token) = item else {
            return true;
        };
        if token_has_nan(&token) {
            return true;
        }
    }
    false
}

fn hash_token(hasher: &mut IdentityHasher, token: &Token) -> Option<()> {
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
            hash_f64(hasher, *value)?;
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
                hash_f64(hasher, *value)?;
            }
        }
        Token::Vector3(values) => {
            hasher.write_u8(20);
            for value in values {
                hash_f64(hasher, *value)?;
            }
        }
        Token::Vector2(values) => {
            hasher.write_u8(22);
            for value in values {
                hash_f64(hasher, *value)?;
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
    Some(())
}

fn stream_tail_content_hash(
    lease: &ArchiveLease<'_>,
    key: ArchiveRecordKey,
    name: &str,
) -> Option<u64> {
    let cursor = stream_tail_cursor(lease, key, name)?;
    let mut hasher = IdentityHasher::default();
    hasher.write(name.as_bytes());
    let mut count = 0_usize;
    for item in cursor {
        let token = item.ok()?;
        hash_token(&mut hasher, &token)?;
        count += 1;
    }
    hasher.write_usize(count);
    Some(hasher.finish())
}

fn same_stream_tail_content(
    lease: &ArchiveLease<'_>,
    left: ArchiveRecordKey,
    right: ArchiveRecordKey,
) -> bool {
    let (Some(left_name), Some(right_name)) = (
        lease.archive().record_name(left),
        lease.archive().record_name(right),
    ) else {
        return false;
    };
    if left_name != right_name {
        return false;
    }
    let (Some(mut left_cur), Some(mut right_cur)) = (
        stream_tail_cursor(lease, left, left_name),
        stream_tail_cursor(lease, right, right_name),
    ) else {
        return false;
    };
    loop {
        match (left_cur.next(), right_cur.next()) {
            (None, None) => return true,
            (Some(Ok(l)), Some(Ok(r))) if l == r => {}
            _ => return false,
        }
    }
}

fn chunk_ref_value(summary: ChunkSummary) -> Option<i64> {
    match summary {
        ChunkSummary::Ref(ChunkRef::Resolved(slot)) => Some(slot.get()),
        ChunkSummary::Ref(ChunkRef::Negative(value)) => Some(value),
        _ => None,
    }
}

fn stream_shape(
    lease: &ArchiveLease<'_>,
    key: ArchiveRecordKey,
    meta: &RevisionMeta,
    name: &str,
) -> Option<[i64; 5]> {
    if name != "body" || meta.chunk_count() != 6 {
        return None;
    }
    let c0 = lease.chunk(key, 0).ok()??;
    let c1 = lease.chunk(key, 1).ok()??;
    let c2 = lease.chunk(key, 2).ok()??;
    let c3 = lease.chunk(key, 3).ok()??;
    let c4 = lease.chunk(key, 4).ok()??;
    let c5 = lease.chunk(key, 5).ok()??;
    if !c0.is_ref() {
        return None;
    }
    let ChunkSummary::Integer {
        tag: IntegerTag::Long,
        value: body_key,
    } = c1
    else {
        return None;
    };
    Some([
        body_key,
        chunk_ref_value(c2)?,
        chunk_ref_value(c3)?,
        chunk_ref_value(c4)?,
        chunk_ref_value(c5)?,
    ])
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

fn hash_f64(hasher: &mut IdentityHasher, value: f64) -> Option<()> {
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
    let mut hasher = IdentityHasher::default();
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

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_asm::history::{ArchiveKey, ExecutionAuthority, MemoryLedger, RawSabArchive};
    use cadmpeg_asm::kernel_header::RefWidth;
    use cadmpeg_asm::test_support::carrier::{
        put_double, put_header, put_int, put_name, put_plain, put_state, INT, REF,
    };
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    #[test]
    fn compact_lease_matches_compact_over_historical_archive() {
        let width = RefWidth::Eight;
        let mut bytes = Vec::new();
        put_header(&mut bytes, width);
        bytes[39] |= 1;
        put_plain(&mut bytes, width, "asmheader", &[]);
        // Slot 1: body (6 chunks -> shape)
        put_plain(
            &mut bytes,
            width,
            "body",
            &[
                (REF, -1),
                (INT, 7),
                (REF, -1),
                (REF, 2),
                (REF, -1),
                (REF, -1),
            ],
        );
        // Slot 2: face (skips 2 leading tokens: Ref + Long)
        put_plain(
            &mut bytes,
            width,
            "face",
            &[(REF, -1), (INT, 100), (REF, 1)],
        );
        // Slot 3: point with -0.0
        put_name(&mut bytes, "point");
        put_int(&mut bytes, width, REF, -1);
        put_double(&mut bytes, -0.0);
        bytes.push(0x11);
        // Slot 4: point with NaN (Unordered)
        put_name(&mut bytes, "point");
        put_int(&mut bytes, width, REF, -1);
        put_double(&mut bytes, f64::NAN);
        bytes.push(0x11);
        // Slot 5: attribute
        put_plain(&mut bytes, width, "name-attrib", &[(REF, -1), (INT, 1)]);

        put_name(&mut bytes, "Begin-of-ASM-History-Data");
        bytes.push(0x11);
        // Archive revisions 6..=9 updating slots 1, 2, 3, 4:
        // rev 6 (slot 1): wrapped End-of-ASM-History-Section body identical to slot 1 except attr ref!
        // rev 7 (slot 2): face with different face key Long(200) but identical tail -> same_content == true!
        // rev 8 (slot 3): point with +0.0 -> same_content == true (-0.0 == +0.0)!
        // rev 9 (slot 4): point with NaN -> Unordered (same_content == false even with itself)!
        put_state(
            &mut bytes,
            width,
            (2, -1, -1, 0),
            &[(6, 1), (7, 2), (8, 3), (9, 4), (-1, 5)],
        );
        // rev 6: wrapped body
        put_name(&mut bytes, "End-of-ASM-History-Section");
        put_plain(
            &mut bytes,
            width,
            "body",
            &[
                (REF, 5),
                (INT, 7),
                (REF, -1),
                (REF, 2),
                (REF, -1),
                (REF, -1),
            ],
        );
        // rev 7: face with different key (200) and same tail (Ref(1))
        put_plain(&mut bytes, width, "face", &[(REF, 5), (INT, 200), (REF, 1)]);
        // rev 8: point with +0.0
        put_name(&mut bytes, "point");
        put_int(&mut bytes, width, REF, 5);
        put_double(&mut bytes, 0.0);
        bytes.push(0x11);
        // rev 9: point with NaN
        put_name(&mut bytes, "point");
        put_int(&mut bytes, width, REF, -1);
        put_double(&mut bytes, f64::NAN);
        bytes.push(0x11);

        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
        let archive = RawSabArchive::build(&ctx, ArchiveKey::new(99), &bytes, width)
            .unwrap()
            .built()
            .unwrap();
        let lease = archive.lease(&bytes).unwrap();
        let ledger = MemoryLedger::unlimited();
        let materialized = HistoricalRecordArchive::from_lease(
            &lease,
            &ledger,
            ExecutionAuthority::GlobalCoordinator,
        )
        .unwrap();

        let expected = compact(&materialized);
        let streamed = compact_lease(&lease);
        assert_eq!(expected.len(), streamed.len());
        for (&rev, exp) in &expected {
            let got = streamed.get(&rev).expect("revision present");
            assert_eq!(got.tokens, exp.tokens, "tokens mismatch at rev {rev}");
            assert_eq!(
                got.attribute, exp.attribute,
                "attribute mismatch at rev {rev}"
            );
            assert_eq!(got.shape, exp.shape, "shape mismatch at rev {rev}");
            for (&other, exp_other) in &expected {
                let got_other = streamed.get(&other).unwrap();
                assert_eq!(
                    got.same_content(got_other),
                    exp.same_content(exp_other),
                    "same_content({rev}, {other}) mismatch"
                );
            }
        }
        // Spot-check key invariants directly:
        assert!(streamed[&1].same_content(&streamed[&6]));
        assert!(streamed[&2].same_content(&streamed[&7]));
        assert!(streamed[&3].same_content(&streamed[&8]));
        assert!(!streamed[&4].same_content(&streamed[&4]));
        assert!(!streamed[&4].same_content(&streamed[&9]));
        assert_eq!(streamed[&1].shape.as_deref(), Some(&[7, -1, 2, -1, -1]));
        assert!(streamed[&5].attribute);
    }
}
