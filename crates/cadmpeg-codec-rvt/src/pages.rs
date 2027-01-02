// SPDX-License-Identifier: Apache-2.0
//! Page interstitial removal and checksum-verified gzip member inflation for
//! Revit `Formats/Latest`, `Global/*`, and `Partitions/*` streams.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::borrow::Cow;
use std::io::Read;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use flate2::read::DeflateDecoder;

/// Payload bytes retained from each stored page (`0xFD80`).
pub(crate) const PAGE_DATA_LEN: usize = 64_896;

/// Non-payload bytes inserted after each full [`PAGE_DATA_LEN`]-byte page (`0x161`).
pub(crate) const PAGE_GAP_LEN: usize = 353;

/// Total stored bytes of one full page (`PAGE_DATA_LEN + PAGE_GAP_LEN`).
pub(crate) const PAGE_UNIT_LEN: usize = PAGE_DATA_LEN + PAGE_GAP_LEN;

/// RFC 1952 gzip header prefix for Deflate members.
pub(crate) const GZIP_MAGIC: [u8; 3] = [0x1f, 0x8b, 0x08];

// resource-cap: MAX_SINGLE_STREAM_STORED_BYTES = 2
pub(crate) const MAX_SINGLE_STREAM_STORED_BYTES: u64 = 128 * 1024 * 1024;

// resource-cap: MAX_PARTITION_STORED_BYTES = 2
pub(crate) const MAX_PARTITION_STORED_BYTES: u64 = 512 * 1024 * 1024;

// resource-cap: MAX_MEMBER_INFLATED_BYTES = 2
pub(crate) const MAX_MEMBER_INFLATED_BYTES: usize = 256 * 1024 * 1024;

const INFLATE_CHUNK_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MemberError {
    MissingHeader,
    TruncatedHeader,
    InflateFailed(String),
    OutputLimitExceeded { max_bytes: usize },
    MissingTrailer,
    UnexpectedTrailingBytes { consumed: usize, available: usize },
}

/// Output of inflating one gzip member from a prepared stream slice.
#[derive(Debug, Clone)]
pub(crate) struct InflatedMember {
    pub(crate) data: Vec<u8>,
    pub(crate) consumed: usize,
    pub(crate) crc_ok: bool,
    pub(crate) isize_ok: bool,
}

impl InflatedMember {
    pub(crate) const fn trailer_ok(&self) -> bool {
        self.crc_ok && self.isize_ok
    }
}

/// Reports whether a CFB stream path uses periodic page interstitials.
pub(crate) fn uses_paged_layout(path: &str) -> bool {
    let trimmed = path.trim_start_matches('/');
    let rel = trimmed
        .strip_prefix("Root Entry/")
        .unwrap_or(trimmed)
        .trim_start_matches('/');
    let Some((storage, name)) = rel.split_once('/') else {
        return false;
    };
    if name.is_empty() || name.contains('/') {
        return false;
    }
    match storage {
        "Formats" => name == "Latest",
        "Global" => true,
        "Partitions" => name.bytes().all(|b| b.is_ascii_digit()),
        _ => false,
    }
}

/// Removes each [`PAGE_GAP_LEN`]-byte interstitial after every full
/// [`PAGE_DATA_LEN`]-byte payload unit, charging `ctx` before allocating.
pub(crate) fn strip_pages_ctx<'a>(
    ctx: Option<&DecodeContext<'_>>,
    stored: &'a [u8],
) -> Result<Cow<'a, [u8]>, CodecError> {
    if stored.len() <= PAGE_DATA_LEN {
        return Ok(Cow::Borrowed(stored));
    }
    let full = stored.len() / PAGE_UNIT_LEN;
    let rem = stored.len() % PAGE_UNIT_LEN;
    let out_len = full
        .checked_mul(PAGE_DATA_LEN)
        .and_then(|n| n.checked_add(rem.min(PAGE_DATA_LEN)))
        .ok_or_else(|| CodecError::Malformed("stripped page length overflow".into()))?;
    if let Some(ctx) = ctx {
        ctx.admit_optional(u64_from_index(out_len), 0, "strip Revit page interstitials")?;
    }
    let mut out = Vec::new();
    out.try_reserve_exact(out_len)
        .map_err(|_| CodecError::Malformed("page interstitial buffer allocation failed".into()))?;
    for unit in stored.chunks(PAGE_UNIT_LEN) {
        let keep = unit.len().min(PAGE_DATA_LEN);
        out.extend_from_slice(unit.get(..keep).unwrap_or(unit));
    }
    Ok(Cow::Owned(out))
}

/// Computes the RFC 1952 gzip header length starting at `offset`.
pub(crate) fn gzip_header_len(data: &[u8], offset: usize) -> Result<usize, MemberError> {
    let head = data
        .get(offset..offset.checked_add(3).ok_or(MemberError::TruncatedHeader)?)
        .ok_or(MemberError::MissingHeader)?;
    if head != GZIP_MAGIC {
        return Err(MemberError::MissingHeader);
    }
    let flags = *data
        .get(offset.checked_add(3).ok_or(MemberError::TruncatedHeader)?)
        .ok_or(MemberError::TruncatedHeader)?;
    let mut pos = offset.checked_add(10).ok_or(MemberError::TruncatedHeader)?;
    if flags & 0x04 != 0 {
        let xlen_end = pos.checked_add(2).ok_or(MemberError::TruncatedHeader)?;
        let xlen = usize::from(View::u16_le_at(data, pos).ok_or(MemberError::TruncatedHeader)?);
        pos = xlen_end
            .checked_add(xlen)
            .ok_or(MemberError::TruncatedHeader)?;
    }
    if flags & 0x08 != 0 {
        pos = skip_c_string(data, pos)?;
    }
    if flags & 0x10 != 0 {
        pos = skip_c_string(data, pos)?;
    }
    if flags & 0x02 != 0 {
        pos = pos.checked_add(2).ok_or(MemberError::TruncatedHeader)?;
    }
    if pos > data.len() {
        return Err(MemberError::TruncatedHeader);
    }
    pos.checked_sub(offset).ok_or(MemberError::TruncatedHeader)
}

fn skip_c_string(data: &[u8], start: usize) -> Result<usize, MemberError> {
    let tail = data.get(start..).ok_or(MemberError::TruncatedHeader)?;
    let rel = memchr::memchr(0, tail).ok_or(MemberError::TruncatedHeader)?;
    start
        .checked_add(rel)
        .and_then(|v| v.checked_add(1))
        .ok_or(MemberError::TruncatedHeader)
}

/// Inflates one gzip member starting at `offset` in `data`, charging output
/// bytes to `ctx` when provided, and checks its RFC 1952 CRC32 and ISIZE
/// trailer. When `require_exact_end` is true, leftover bytes after the trailer
/// are rejected.
pub(crate) fn inflate_member(
    ctx: Option<&DecodeContext<'_>>,
    data: &[u8],
    offset: usize,
    max_output_bytes: usize,
    require_exact_end: bool,
) -> Result<Result<InflatedMember, MemberError>, CodecError> {
    let header_len = match gzip_header_len(data, offset) {
        Ok(len) => len,
        Err(err) => return Ok(Err(err)),
    };
    let Some(body_start) = offset.checked_add(header_len) else {
        return Ok(Err(MemberError::TruncatedHeader));
    };
    let Some(body) = data.get(body_start..) else {
        return Ok(Err(MemberError::TruncatedHeader));
    };

    let mut decoder = DeflateDecoder::new(body);
    let mut hasher = crc32fast::Hasher::new();
    let mut out = Vec::new();
    let mut chunk = [0_u8; INFLATE_CHUNK_BYTES];
    loop {
        let n = match decoder.read(&mut chunk) {
            Ok(n) => n,
            Err(err) => return Ok(Err(MemberError::InflateFailed(err.to_string()))),
        };
        if n == 0 {
            break;
        }
        let next_len = match out.len().checked_add(n) {
            Some(v) if v <= max_output_bytes => v,
            _ => {
                return Ok(Err(MemberError::OutputLimitExceeded {
                    max_bytes: max_output_bytes,
                }));
            }
        };
        if let Some(ctx) = ctx {
            ctx.admit_optional(u64_from_index(n), 0, "inflate Revit gzip member")?;
        }
        let Some(slice) = chunk.get(..n) else {
            return Ok(Err(MemberError::InflateFailed(
                "deflate read length exceeds chunk buffer".into(),
            )));
        };
        hasher.update(slice);
        out.extend_from_slice(slice);
        debug_assert_eq!(out.len(), next_len);
    }

    let Ok(deflate_in) = usize::try_from(decoder.total_in()) else {
        return Ok(Err(MemberError::InflateFailed(
            "input counter overflow".into(),
        )));
    };
    let Some(trailer_start) = body_start.checked_add(deflate_in) else {
        return Ok(Err(MemberError::MissingTrailer));
    };
    let Some(trailer_end) = trailer_start.checked_add(8) else {
        return Ok(Err(MemberError::MissingTrailer));
    };
    let Some(expected_crc) = View::u32_le_at(data, trailer_start) else {
        return Ok(Err(MemberError::MissingTrailer));
    };
    let Some(crc_end) = trailer_start.checked_add(4) else {
        return Ok(Err(MemberError::MissingTrailer));
    };
    let Some(expected_len) = View::u32_le_at(data, crc_end) else {
        return Ok(Err(MemberError::MissingTrailer));
    };
    let actual_crc = hasher.finalize();
    let actual_len = u32::from_ne_bytes(
        (out.len() & 0xffff_ffff)
            .to_ne_bytes()
            .get(..4)
            .and_then(|b| <[u8; 4]>::try_from(b).ok())
            .unwrap_or([0_u8; 4]),
    );
    let crc_ok = actual_crc == expected_crc;
    let isize_ok = actual_len == expected_len;
    let Some(consumed) = trailer_end.checked_sub(offset) else {
        return Ok(Err(MemberError::MissingTrailer));
    };

    if require_exact_end && trailer_end != data.len() {
        let Some(available) = data.len().checked_sub(offset) else {
            return Ok(Err(MemberError::MissingTrailer));
        };
        return Ok(Err(MemberError::UnexpectedTrailingBytes {
            consumed,
            available,
        }));
    }

    Ok(Ok(InflatedMember {
        data: out,
        consumed,
        crc_ok,
        isize_ok,
    }))
}

/// Convenience helper for single-member streams (`Formats/Latest`, `Global/*`).
/// Tries `preferred_offset` first, then `0`, then probes up to 64 bytes for the
/// gzip header signature.
pub(crate) fn inflate_single_stream(
    ctx: Option<&DecodeContext<'_>>,
    path: &str,
    stored: &[u8],
    preferred_offset: usize,
    max_output_bytes: usize,
) -> Result<Result<(usize, InflatedMember, usize), MemberError>, CodecError> {
    let prepared = if uses_paged_layout(path) {
        strip_pages_ctx(ctx, stored)?
    } else {
        Cow::Borrowed(stored)
    };
    let bytes = prepared.as_ref();
    let offset = if has_gzip_at(bytes, preferred_offset) {
        preferred_offset
    } else if has_gzip_at(bytes, 0) {
        0
    } else {
        let probe_len = bytes.len().min(64);
        find_gzip_magic(bytes.get(..probe_len).unwrap_or(bytes)).unwrap_or(preferred_offset)
    };
    match inflate_member(ctx, bytes, offset, max_output_bytes, false)? {
        Ok(member) => {
            let tail_res = offset
                .checked_add(member.consumed)
                .and_then(|end| bytes.len().checked_sub(end))
                .ok_or(MemberError::TruncatedHeader);
            let tail_len = match tail_res {
                Ok(t) => t,
                Err(err) => return Ok(Err(err)),
            };
            Ok(Ok((offset, member, tail_len)))
        }
        Err(err) => Ok(Err(err)),
    }
}

/// Convenience helper to check a gzip magic at `offset`.
pub(crate) fn has_gzip_at(data: &[u8], offset: usize) -> bool {
    offset
        .checked_add(GZIP_MAGIC.len())
        .and_then(|end| data.get(offset..end))
        == Some(GZIP_MAGIC.as_slice())
}

fn find_gzip_magic(data: &[u8]) -> Option<usize> {
    let mut i = 0_usize;
    while let Some(end) = i.checked_add(GZIP_MAGIC.len()) {
        if end > data.len() {
            break;
        }
        let [first_magic, _, _] = GZIP_MAGIC;
        let rel = memchr::memchr(first_magic, data.get(i..)?)?;
        let at = i.checked_add(rel)?;
        if has_gzip_at(data, at) {
            return Some(at);
        }
        i = at.checked_add(1)?;
    }
    None
}

/// Ensures a `View`'s window fits within `max_bytes` before calling `inflate_single_stream`.
pub(crate) fn inflate_stream_view(
    ctx: &DecodeContext<'_>,
    path: &str,
    view: View<'_>,
    preferred_offset: usize,
) -> Result<Result<(usize, InflatedMember, usize), MemberError>, CodecError> {
    let cap = MAX_MEMBER_INFLATED_BYTES
        .min(usize::try_from(ctx.per_expand_allowance()).unwrap_or(MAX_MEMBER_INFLATED_BYTES));
    inflate_single_stream(Some(ctx), path, view.window(), preferred_offset, cap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn gzip_bytes(payload: &[u8]) -> Vec<u8> {
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(payload).unwrap();
        enc.finish().unwrap()
    }

    fn insert_pages(payload: &[u8], gap_byte: u8) -> Vec<u8> {
        let mut out = Vec::new();
        for chunk in payload.chunks(PAGE_DATA_LEN) {
            out.extend_from_slice(chunk);
            if chunk.len() == PAGE_DATA_LEN {
                out.resize(out.len() + PAGE_GAP_LEN, gap_byte);
            }
        }
        out
    }

    fn pseudo_random(len: usize, mut state: u64) -> Vec<u8> {
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            out.push(u8::try_from((state >> 24) & 0xff).unwrap_or(0));
        }
        out
    }

    #[test]
    fn strips_page_gaps_and_verifies_multi_page_crc() {
        let raw = pseudo_random(PAGE_DATA_LEN * 2 + 123, 0x9e37_79b9_7f4a_7c15);
        let gz = gzip_bytes(&raw);
        assert!(gz.len() > PAGE_DATA_LEN * 2);
        let padded = insert_pages(&gz, 0xaa);
        assert!(padded.len() > gz.len());
        let stripped = strip_pages_ctx(None, &padded).unwrap();
        assert_eq!(stripped.as_ref(), gz.as_slice());

        let member = inflate_member(None, stripped.as_ref(), 0, raw.len() + 64, true)
            .unwrap()
            .unwrap();
        assert!(member.trailer_ok());
        assert_eq!(member.data, raw);
    }

    #[test]
    fn rejects_cut_off_member_and_bad_checksum() {
        let gz = gzip_bytes(b"revit payload bytes for checksum test");
        let cut = &gz[..gz.len() - 4];
        assert_eq!(
            inflate_member(None, cut, 0, 1024, true)
                .unwrap()
                .unwrap_err(),
            MemberError::MissingTrailer
        );

        let mut bad_crc = gz.clone();
        let last = bad_crc.len() - 8;
        bad_crc[last] ^= 0xff;
        let member = inflate_member(None, &bad_crc, 0, 1024, true)
            .unwrap()
            .unwrap();
        assert!(!member.crc_ok);
        assert!(member.isize_ok);
        assert!(!member.trailer_ok());
    }

    #[test]
    fn rejects_wrong_page_size_through_crc_mismatch() {
        let raw = pseudo_random(PAGE_DATA_LEN + 4096, 0xd1b5_4a32_d192_ed03);
        let gz = gzip_bytes(&raw);
        assert!(gz.len() > PAGE_DATA_LEN);
        // Place a gap at the wrong stride (4096 bytes early).
        let mut wrong = Vec::new();
        let split = (PAGE_DATA_LEN - 4096).min(gz.len());
        wrong.extend_from_slice(&gz[..split]);
        wrong.resize(wrong.len() + PAGE_GAP_LEN, 0x55);
        wrong.extend_from_slice(&gz[split..]);
        let stripped = strip_pages_ctx(None, &wrong).unwrap();
        let outcome = inflate_member(None, stripped.as_ref(), 0, raw.len() + 1024, false).unwrap();
        assert!(outcome.is_err() || !outcome.unwrap().trailer_ok());
    }

    #[test]
    fn strip_pages_charges_decode_budget_before_allocating() {
        let stored = vec![0_u8; PAGE_DATA_LEN + PAGE_GAP_LEN + 16];
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::default();
        policy.limits.max_retained_bytes = 1024;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let err = strip_pages_ctx(Some(&ctx), &stored).expect_err("budget exceeded");
        assert!(matches!(err, CodecError::ResourceLimit(_)), "got {err:?}");
    }

    #[test]
    fn classifies_paged_stream_paths() {
        assert!(uses_paged_layout("Formats/Latest"));
        assert!(uses_paged_layout("Global/ElemTable"));
        assert!(uses_paged_layout("Partitions/0"));
        assert!(uses_paged_layout("Root Entry/Partitions/62"));
        assert!(!uses_paged_layout("BasicFileInfo"));
        assert!(!uses_paged_layout("Partitions/notdigits"));
        assert!(!uses_paged_layout("Contents"));
    }
}
