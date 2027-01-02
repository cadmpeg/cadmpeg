// SPDX-License-Identifier: Apache-2.0
//! Partition segment framing walker for Revit `Partitions/<digits>` streams.
//!
//! Handles tagged segments (2012+), tagless segments (2011, header word `6`),
//! and single-member three-section partitions (2008-2010, header words `4`/`5`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::bytes::{take_at_checked, RangeError};
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{utf16le_lossy, DecodeContext, View};
use cadmpeg_core::CodecError;

use crate::elem_table::{route_episode, ElemTable, IncrementRow};
use crate::pages::{inflate_member, MAX_MEMBER_INFLATED_BYTES};
use crate::schema::Schema;

const TAGLESS_HEADER: u32 = 6;
const SINGLE_MEMBER_HEADERS: [u32; 2] = [4, 5];

// resource-cap: MAX_PARTITION_GROUP_BYTES = 2
pub(crate) const MAX_PARTITION_GROUP_BYTES: usize = 256 * 1024 * 1024;
// resource-cap: MAX_SIGNATURE_BYTES = 2
const MAX_SIGNATURE_BYTES: usize = 1_000_000;

/// Metadata for one reassembled continuation group inside a partition stream.
#[derive(Debug, Clone)]
pub(crate) struct GroupMeta {
    pub(crate) content_key: Option<[u8; 16]>,
    pub(crate) channel: u64,
    pub(crate) first_marker_offset: usize,
    pub(crate) segment_count: usize,
    pub(crate) declared_objects: u64,
    pub(crate) declared_body_bytes: u64,
}

/// Summary counters returned after walking one partition stream.
#[derive(Debug, Default, Clone)]
pub(crate) struct PartitionStats {
    pub(crate) segments: usize,
    pub(crate) groups: usize,
    pub(crate) crc_ok: usize,
    pub(crate) crc_mismatch: usize,
    pub(crate) opaque_tail_bytes: usize,
}

/// One framed element record inside a reassembled group buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FramedRecord {
    pub(crate) id: u64,
    pub(crate) body_start: usize,
    pub(crate) body_end: usize,
}

/// Resolves which partition holds the current copy of every element id.
#[derive(Debug, Default)]
pub(crate) struct CurrentCopyIndex {
    holders: BTreeMap<(u64, u64), BTreeSet<u32>>,
    resolved: BTreeMap<(u64, u64), (u32, bool)>,
}

impl CurrentCopyIndex {
    /// Records that `partition` holds a main-document record of `(channel, id)`.
    pub(crate) fn note_holder(&mut self, channel: u64, id: u64, partition: u32) {
        self.holders
            .entry((channel, id))
            .or_default()
            .insert(partition);
    }

    /// Computes the current partition for every `(channel, id)` using
    /// `route_episode`, falling back to the latest partition holding a copy
    /// when the routed partition lacks one.
    pub(crate) fn finalize(
        &mut self,
        elem_table: &ElemTable,
        increments: &[IncrementRow],
        present_partitions: &BTreeSet<u32>,
    ) {
        self.resolved.clear();
        for (&(channel, id), parts) in &self.holders {
            let routed = elem_table.entries.get(&id).and_then(|ident| {
                route_episode(ident.stored_revision, increments, present_partitions)
            });
            match routed {
                Some(r) if parts.contains(&r) => {
                    self.resolved.insert((channel, id), (r, false));
                }
                Some(_) | None => {
                    if let Some(&latest) = parts.last() {
                        self.resolved
                            .insert((channel, id), (latest, routed.is_some()));
                    }
                }
            }
        }
    }

    /// Returns `(is_current, outside_route)` for a main-document record copy.
    pub(crate) fn check(&self, channel: u64, id: u64, partition: u32) -> (bool, bool) {
        match self.resolved.get(&(channel, id)) {
            Some(&(current, outside_route)) => (current == partition, outside_route),
            None => (true, false),
        }
    }
}

/// Splits one reassembled continuation group into element records.
pub(crate) fn group_records(
    group: &GroupMeta,
    bytes: &[u8],
    release_year: Option<u32>,
) -> Result<Vec<FramedRecord>, String> {
    let id_bytes: usize = if release_year.is_some_and(|y| y >= 2024) {
        8
    } else {
        4
    };
    let header_len: usize = match group.channel {
        101 => id_bytes
            .checked_add(4)
            .ok_or("record header length overflow")?,
        102 | 103 => id_bytes
            .checked_add(8)
            .ok_or("record header length overflow")?,
        other => return Err(format!("unsupported partition channel {other}")),
    };
    let min_record_len = header_len
        .checked_add(4)
        .ok_or("record minimum length overflow")?;
    let len_rel = header_len
        .checked_sub(4)
        .ok_or("record length offset overflow")?;
    let mut pos = 0_usize;
    let mut out = Vec::new();
    let mut body_sum = 0_u64;
    while pos < bytes.len() {
        let remaining = bytes
            .len()
            .checked_sub(pos)
            .ok_or("record offset overflow")?;
        if remaining < min_record_len {
            return Err(format!("truncated record header at {pos}"));
        }
        let id = if id_bytes == 4 {
            u64::from(View::u32_le_at(bytes, pos).ok_or("truncated record id")?)
        } else {
            View::u64_le_at(bytes, pos).ok_or("truncated 64-bit record id")?
        };
        let Some(len_at) = pos.checked_add(len_rel) else {
            return Err(format!("record length offset overflow at {pos}"));
        };
        let body_len =
            usize::try_from(View::u32_le_at(bytes, len_at).ok_or("truncated record length")?)
                .map_err(|_| "record length overflow")?;
        let body_start = pos
            .checked_add(header_len)
            .ok_or("record body start overflow")?;
        let body_end = body_start
            .checked_add(body_len)
            .ok_or("record body end overflow")?;
        let next = body_end
            .checked_add(4)
            .ok_or("record trailing length overflow")?;
        if next > bytes.len() {
            return Err(format!("record {id} exceeds group boundary"));
        }
        let end_len =
            usize::try_from(View::u32_le_at(bytes, body_end).ok_or("truncated end length")?)
                .map_err(|_| "end length overflow")?;
        if end_len != body_len {
            return Err(format!(
                "record {id} dual lengths disagree ({body_len} != {end_len})"
            ));
        }
        out.push(FramedRecord {
            id,
            body_start,
            body_end,
        });
        body_sum = body_sum
            .checked_add(cadmpeg_core::decode::u64_from_index(body_len))
            .ok_or("group body sum overflow")?;
        pos = next;
    }
    let count = cadmpeg_core::decode::u64_from_index(out.len());
    let legacy_count_match = release_year.is_some_and(|y| y <= 2017)
        && count
            .checked_mul(4)
            .and_then(|pad| body_sum.checked_add(pad))
            == Some(group.declared_body_bytes);
    if count != group.declared_objects
        || (body_sum != group.declared_body_bytes && !legacy_count_match)
    {
        return Err(format!(
            "group declared ({}, {}) disagrees with parsed ({count}, {body_sum})",
            group.declared_objects, group.declared_body_bytes
        ));
    }
    Ok(out)
}

/// Walks an already page-stripped `Partitions/<digits>` stream, inflating and
/// invoking `on_group` only for complete continuation groups whose
/// `(content_key, channel)` satisfies `want_group`.
pub(crate) fn walk_partition_prepared(
    ctx: Option<&DecodeContext<'_>>,
    bytes: &[u8],
    schema: &Schema,
    mut want_group: impl FnMut(Option<[u8; 16]>, u64) -> bool,
    mut on_group: impl FnMut(&GroupMeta, Vec<u8>) -> Result<(), CodecError>,
) -> Result<Result<PartitionStats, String>, CodecError> {
    if bytes.len() < 8 {
        return Ok(Err("partition shorter than 8-byte header".into()));
    }
    let hdr0 = View::u32_le_at(bytes, 0).unwrap_or(0);
    if schema.named("SegmentMarker").is_none() && SINGLE_MEMBER_HEADERS.contains(&hdr0) {
        return walk_single_member(ctx, bytes, hdr0 == 5, want_group, on_group);
    }

    let tagless = schema.named("SegmentMarker").is_none() && hdr0 == TAGLESS_HEADER;
    let (content_tag, content_key_tag, segment_tag, checkback_tag) = if tagless {
        (None, None, None, None)
    } else {
        let Some(cm) = schema.named("ContentMarker") else {
            return Ok(Err("ContentMarker absent from schema".into()));
        };
        let Some(ck) = schema.named("ContentKey") else {
            return Ok(Err("ContentKey absent from schema".into()));
        };
        let Some(sm) = schema.named("SegmentMarker") else {
            return Ok(Err("SegmentMarker absent from schema".into()));
        };
        let Some(sc) = schema.named("SegmentCheckback") else {
            return Ok(Err("SegmentCheckback absent from schema".into()));
        };
        (Some(cm.tag), Some(ck.tag), Some(sm.tag), Some(sc.tag))
    };
    let sig_tag = schema.named("SignatureMarker").map(|c| c.tag);

    let mut view = View::over_retained(bytes);
    if view.skip(8).is_none() {
        return Ok(Err("truncated partition header".into()));
    }
    let mut stats = PartitionStats::default();
    let mut content_key: Option<[u8; 16]> = None;
    let mut last_size: Option<u32> = None;
    let mut active: Option<(GroupMeta, Vec<u8>)> = None;

    while !view.unread().is_empty() {
        let off = view.read_len();
        let (pending_tagless, tag) = if tagless {
            let Some(flags) = view.u32_le() else {
                return Ok(Err(format!("truncated tagless flags at {off}")));
            };
            if flags == 0 {
                if active.is_some() {
                    return Ok(Err("partition ends inside continued segment".into()));
                }
                let Some(tail) = bytes.len().checked_sub(off) else {
                    return Ok(Err(format!("tagless offset {off} past end of partition")));
                };
                stats.opaque_tail_bytes = tail;
                return Ok(Ok(stats));
            }
            let (Some(size), Some(raw_sz), Some(count)) =
                (view.u32_le(), view.u32_le(), view.u32_le())
            else {
                return Ok(Err(format!("truncated tagless segment header at {off}")));
            };
            (Some((flags, count, size, raw_sz)), None)
        } else {
            let Some(t) = view.u16_le() else {
                return Ok(Err(format!("truncated marker tag at {off}")));
            };
            (None, Some(t))
        };

        if pending_tagless.is_none() && tag == content_tag {
            if active.is_some() {
                return Ok(Err("content marker interrupts continued segment".into()));
            }
            let Some(token) = view.u32_le() else {
                return Ok(Err("truncated content marker token".into()));
            };
            if token == 0 {
                content_key = None;
                let Some(cnt) = view.u32_le() else {
                    return Ok(Err("truncated content marker count".into()));
                };
                if cnt == u32::MAX {
                    stats.opaque_tail_bytes = view.unread().len();
                    return Ok(Ok(stats));
                }
            } else {
                if token != u32::MAX {
                    return Ok(Err(format!("unsupported content key token {token:#x}")));
                }
                if view.u16_le() != content_key_tag {
                    return Ok(Err("content key class tag mismatch".into()));
                }
                if view.u32_le().is_none() {
                    return Ok(Err("truncated content key element count".into()));
                }
                let Some(raw_key) = view.take(16) else {
                    return Ok(Err("truncated content key bytes".into()));
                };
                let mut key = [0_u8; 16];
                key.copy_from_slice(raw_key);
                content_key = Some(key);
            }
        } else if pending_tagless.is_some() || tag == segment_tag {
            let (flags, count, size, raw_sz) = match pending_tagless {
                Some(t) => t,
                None => {
                    let (Some(fl), Some(cnt), Some(sz), Some(rs)) =
                        (view.u32_le(), view.u32_le(), view.u32_le(), view.u32_le())
                    else {
                        return Ok(Err(format!("truncated segment header at {off}")));
                    };
                    (fl, cnt, sz, rs)
                }
            };
            if size == 0 {
                continue;
            }
            if flags >> 2 == 0 || size < 18 {
                return Ok(Err(format!("invalid segment flags/size at {off}")));
            }
            let Some(channel) = view.u64_le() else {
                return Ok(Err(format!("truncated segment channel at {off}")));
            };
            let Some(comp_len) = size.checked_sub(8).and_then(|v| usize::try_from(v).ok()) else {
                return Ok(Err(format!("segment payload length overflow at {off}")));
            };
            let Some(compressed) = view.take(comp_len) else {
                return Ok(Err(format!("truncated segment payload at {off}")));
            };
            let from_prev = flags & 1 != 0;
            let to_next = flags & 2 != 0;
            if !want_group(content_key, channel) {
                last_size = Some(size);
                if tagless {
                    let Some(cb) = view.u32_le() else {
                        return Ok(Err("truncated tagless checkback".into()));
                    };
                    if last_size != Some(cb) {
                        return Ok(Err(format!("tagless checkback mismatch at {off}")));
                    }
                    last_size = None;
                }
                continue;
            }
            let member = match inflate_member(
                ctx,
                compressed,
                0,
                MAX_MEMBER_INFLATED_BYTES.min(MAX_PARTITION_GROUP_BYTES),
                true,
            )? {
                Ok(m) => m,
                Err(err) => {
                    return Ok(Err(format!("segment inflate failed at {off}: {err:?}")));
                }
            };
            stats.segments = stats
                .segments
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("segment counter overflow".into()))?;
            if member.trailer_ok() {
                stats.crc_ok = stats
                    .crc_ok
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("crc counter overflow".into()))?;
            } else {
                stats.crc_mismatch = stats
                    .crc_mismatch
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("crc mismatch counter overflow".into()))?;
            }
            if from_prev != active.is_some() {
                return Ok(Err(format!("segment continuation mismatch at {off}")));
            }
            last_size = Some(size);
            if let Some((meta, buf)) = active.as_mut() {
                if meta.channel != channel || meta.content_key != content_key {
                    return Ok(Err("continuation channel or content key mismatch".into()));
                }
                let next_buf = buf
                    .len()
                    .checked_add(member.data.len())
                    .ok_or_else(|| CodecError::Malformed("group buffer overflow".into()))?;
                if next_buf > MAX_PARTITION_GROUP_BYTES {
                    return Ok(Err("reassembled partition group exceeds cap".into()));
                }
                buf.extend_from_slice(&member.data);
                meta.segment_count = meta
                    .segment_count
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("segment count overflow".into()))?;
                meta.declared_objects = meta
                    .declared_objects
                    .checked_add(u64::from(count))
                    .ok_or_else(|| CodecError::Malformed("declared objects overflow".into()))?;
                meta.declared_body_bytes = meta
                    .declared_body_bytes
                    .checked_add(u64::from(raw_sz))
                    .ok_or_else(|| CodecError::Malformed("declared body bytes overflow".into()))?;
            } else {
                active = Some((
                    GroupMeta {
                        content_key,
                        channel,
                        first_marker_offset: off,
                        segment_count: 1,
                        declared_objects: u64::from(count),
                        declared_body_bytes: u64::from(raw_sz),
                    },
                    member.data,
                ));
            }
            if !to_next {
                if let Some((meta, buf)) = active.take() {
                    on_group(&meta, buf)?;
                    stats.groups = stats
                        .groups
                        .checked_add(1)
                        .ok_or_else(|| CodecError::Malformed("group counter overflow".into()))?;
                }
            }
            if tagless {
                let Some(cb) = view.u32_le() else {
                    return Ok(Err("truncated tagless checkback".into()));
                };
                if last_size != Some(cb) {
                    return Ok(Err(format!("tagless checkback mismatch at {off}")));
                }
                last_size = None;
            }
        } else if tag == checkback_tag {
            let Some(cb) = view.u32_le() else {
                return Ok(Err("truncated checkback".into()));
            };
            if last_size != Some(cb) {
                return Ok(Err(format!("segment checkback mismatch at {off}")));
            }
            last_size = None;
        } else if sig_tag.is_some() && tag == sig_tag {
            let Some(sig_len) = view.u32_le() else {
                return Ok(Err("truncated signature length".into()));
            };
            let Ok(sig_bytes) = usize::try_from(sig_len) else {
                return Ok(Err("signature length overflow".into()));
            };
            if sig_bytes > MAX_SIGNATURE_BYTES || view.skip(sig_bytes).is_none() {
                return Ok(Err("invalid signature bytes".into()));
            }
            let Some(units) = view.u32_le() else {
                return Ok(Err("truncated signature string length".into()));
            };
            let Some(str_bytes) = usize::try_from(units).ok().and_then(|u| u.checked_mul(2)) else {
                return Ok(Err("signature string length overflow".into()));
            };
            if str_bytes > MAX_SIGNATURE_BYTES {
                return Ok(Err("signature string exceeds cap".into()));
            }
            let Some(raw_str) = view.take(str_bytes) else {
                return Ok(Err("truncated signature string".into()));
            };
            // discarded-value: signature text is verified for framing only
            let _ = utf16le_lossy(raw_str);
        } else {
            return Ok(Err(format!(
                "unsupported partition marker {tag:?} at {off}"
            )));
        }
    }
    if active.is_some() {
        return Ok(Err("truncated continued segment group at EOF".into()));
    }
    Ok(Ok(stats))
}

fn walk_single_member(
    ctx: Option<&DecodeContext<'_>>,
    bytes: &[u8],
    with_ids: bool,
    mut want_group: impl FnMut(Option<[u8; 16]>, u64) -> bool,
    mut on_group: impl FnMut(&GroupMeta, Vec<u8>) -> Result<(), CodecError>,
) -> Result<Result<PartitionStats, String>, CodecError> {
    let member = match inflate_member(
        ctx,
        bytes,
        8,
        MAX_MEMBER_INFLATED_BYTES.min(MAX_PARTITION_GROUP_BYTES),
        false,
    )? {
        Ok(m) => m,
        Err(err) => return Ok(Err(format!("single-member inflate failed: {err:?}"))),
    };
    let mut stats = PartitionStats {
        segments: 1,
        groups: 0,
        crc_ok: usize::from(member.trailer_ok()),
        crc_mismatch: usize::from(!member.trailer_ok()),
        opaque_tail_bytes: member
            .consumed
            .checked_add(8)
            .and_then(|end| bytes.len().checked_sub(end))
            .unwrap_or(0),
    };
    let buf = &member.data;
    let mut pos = 0_usize;
    let mut ids: Vec<u32> = Vec::new();
    for (channel, wid, has_word) in [
        (101_u64, true, false),
        (102, with_ids, true),
        (103, with_ids, true),
    ] {
        let Some(header) = usize::from(wid)
            .checked_add(usize::from(has_word))
            .and_then(|n| n.checked_add(1))
            .and_then(|n| n.checked_mul(4))
        else {
            return Ok(Err("single-member record header overflow".into()));
        };
        let Some(len_rel) = header.checked_sub(4) else {
            return Ok(Err("single-member record header overflow".into()));
        };
        let start = pos;
        let mut recs = 0_u64;
        let mut body_sum = 0_u64;
        loop {
            let id = if wid {
                let Some(v) = View::u32_le_at(buf, pos) else {
                    return Ok(Err("truncated single-member record id".into()));
                };
                Some(v)
            } else {
                None
            };
            let Some(len_off) = pos.checked_add(len_rel) else {
                return Ok(Err("single-member record header offset overflow".into()));
            };
            let Some(len_u32) = View::u32_le_at(buf, len_off) else {
                return Ok(Err("truncated single-member record length".into()));
            };
            let Ok(body_len) = usize::try_from(len_u32) else {
                return Ok(Err("single-member record length overflow".into()));
            };
            let Some(end) = pos
                .checked_add(header)
                .and_then(|s| s.checked_add(body_len))
            else {
                return Ok(Err("single-member record overflow".into()));
            };
            let Some(end_len) = View::u32_le_at(buf, end) else {
                return Ok(Err("truncated single-member trailing length".into()));
            };
            if end_len != len_u32 {
                return Ok(Err("single-member dual length mismatch".into()));
            }
            let closing = if channel == 101 {
                id == Some(u32::MAX)
            } else {
                usize::try_from(recs).ok() == Some(ids.len())
            };
            if closing {
                let Some(first_marker_offset) = start.checked_add(8) else {
                    return Ok(Err("single-member offset overflow".into()));
                };
                let meta = GroupMeta {
                    content_key: None,
                    channel,
                    first_marker_offset,
                    segment_count: 1,
                    declared_objects: recs,
                    declared_body_bytes: body_sum,
                };
                let Some(sec) = buf.get(start..pos) else {
                    return Ok(Err("single-member section out of bounds".into()));
                };
                if !want_group(None, channel) {
                    // Still collect channel-101 IDs below when `with_ids` is false.
                } else if wid {
                    on_group(&meta, sec.to_vec())?;
                } else {
                    let cap = ids
                        .len()
                        .checked_mul(4)
                        .and_then(|extra| sec.len().checked_add(extra))
                        .ok_or_else(|| CodecError::Malformed("2008 rebuild overflow".into()))?;
                    let mut rebuilt = Vec::new();
                    rebuilt.try_reserve_exact(cap).map_err(|_| {
                        CodecError::Malformed("2008 rebuild allocation failed".into())
                    })?;
                    let mut sp = 0_usize;
                    for &rid in &ids {
                        let Some(rl_off) = sp.checked_add(4) else {
                            return Ok(Err("2008 record offset overflow".into()));
                        };
                        let Some(rl_u32) = View::u32_le_at(sec, rl_off) else {
                            return Ok(Err("truncated 2008 record".into()));
                        };
                        let Ok(rl) = usize::try_from(rl_u32) else {
                            return Ok(Err("2008 record length overflow".into()));
                        };
                        let Some(step) = rl.checked_add(12) else {
                            return Ok(Err("2008 record offset overflow".into()));
                        };
                        let rec_slice = match take_at_checked(sec, &mut sp, step) {
                            Ok(record) => record,
                            Err(RangeError::Overflow) => {
                                return Ok(Err("2008 record offset overflow".into()))
                            }
                            Err(_) => return Ok(Err("2008 record past section end".into())),
                        };
                        rebuilt.extend_from_slice(&rid.to_le_bytes());
                        rebuilt.extend_from_slice(rec_slice);
                    }
                    on_group(&meta, rebuilt)?;
                }
                stats.groups = stats
                    .groups
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("group counter overflow".into()))?;
                pos = end
                    .checked_add(4)
                    .ok_or_else(|| CodecError::Malformed("section offset overflow".into()))?;
                break;
            }
            if channel == 101 {
                if let Some(rid) = id {
                    ids.push(rid);
                }
            }
            recs = recs
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("record counter overflow".into()))?;
            body_sum = body_sum
                .checked_add(u64::from(len_u32))
                .ok_or_else(|| CodecError::Malformed("body sum overflow".into()))?;
            pos = end
                .checked_add(4)
                .ok_or_else(|| CodecError::Malformed("record offset overflow".into()))?;
        }
    }
    Ok(Ok(stats))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema;
    use crate::test_support::{gzip_encode, SchemaBuilder};

    #[test]
    fn rejects_truncated_continued_segment_group_at_eof() {
        let mut sb = SchemaBuilder::new(true);
        let cm = sb.add_class("ContentMarker", 0, &[]);
        sb.add_class("ContentKey", 0, &[]);
        let sm = sb.add_class("SegmentMarker", 0, &[]);
        let sc = sb.add_class("SegmentCheckback", 0, &[]);
        let sch = schema::parse(None, &sb.finish()).unwrap().unwrap();

        let gz = gzip_encode(b"partial-group");
        let size = u32::try_from(8 + gz.len()).unwrap();
        let mut buf = Vec::new();
        buf.extend_from_slice(&9_u32.to_le_bytes());
        buf.extend_from_slice(&0_u32.to_le_bytes());
        // flags: bit 1 set (continues to next segment), bit 2 set (valid)
        buf.extend_from_slice(&sm.to_le_bytes());
        buf.extend_from_slice(&((1_u32 << 2) | 2).to_le_bytes());
        buf.extend_from_slice(&1_u32.to_le_bytes());
        buf.extend_from_slice(&size.to_le_bytes());
        buf.extend_from_slice(&13_u32.to_le_bytes());
        buf.extend_from_slice(&102_u64.to_le_bytes());
        buf.extend_from_slice(&gz);
        buf.extend_from_slice(&sc.to_le_bytes());
        buf.extend_from_slice(&size.to_le_bytes());
        let res = walk_partition_prepared(None, &buf, &sch, |_, _| true, |_, _| Ok(())).unwrap();
        assert!(
            res.is_err(),
            "expected EOF continued-segment error, got {res:?}"
        );

        // Also reject ContentMarker terminator interrupting a continued segment.
        buf.extend_from_slice(&cm.to_le_bytes());
        buf.extend_from_slice(&0_u32.to_le_bytes());
        buf.extend_from_slice(&u32::MAX.to_le_bytes());
        let res2 = walk_partition_prepared(None, &buf, &sch, |_, _| true, |_, _| Ok(())).unwrap();
        assert!(
            res2.is_err(),
            "expected interrupted continued-segment error"
        );
    }
}
