// SPDX-License-Identifier: Apache-2.0
//! Bounded RFC 1952 gzip decompression for BRL-CAD v5 compressed `Attributes`
//! and `Body` sections (`ZZZ == 1`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::bytes::take_at;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, ExpandSpec, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::BrlcadLossCode;

/// BRL-CAD v5 `AFlags`/`BFlags` `ZZZ` code: uncompressed section.
pub(crate) const DB5_ZZZ_UNCOMPRESSED: u8 = 0;

/// BRL-CAD v5 `AFlags`/`BFlags` `ZZZ` code: RFC 1952 gzip-compressed section.
pub(crate) const DB5_ZZZ_GZIP: u8 = 1;

/// Maximum decompressed size admitted for one BRL-CAD v5 gzip section (64 MiB).
// resource-cap: MAX_V5_GZIP_EXPAND_BYTES = 2
pub(crate) const MAX_V5_GZIP_EXPAND_BYTES: usize = 64 * 1024 * 1024;

const GZIP_ID1: u8 = 0x1f;
const GZIP_ID2: u8 = 0x8b;
const GZIP_CM_DEFLATE: u8 = 8;
const GZIP_FLG_FHCRC: u8 = 0x02;
const GZIP_FLG_FEXTRA: u8 = 0x04;
const GZIP_FLG_FNAME: u8 = 0x08;
const GZIP_FLG_FCOMMENT: u8 = 0x10;
const GZIP_FLG_RESERVED: u8 = 0xe0;
const GZIP_HEADER_MIN_BYTES: usize = 10;
const GZIP_FOOTER_BYTES: usize = 8;

/// Decompresses a single RFC 1952 gzip member covering `section` under `ctx`.
///
/// Returns `Ok(Some(bytes))` on valid gzip with matching CRC32 and `ISIZE`.
/// Returns `Ok(None)` after recording a typed `brlcad/*` loss for malformed
/// gzip framing, checksum mismatch, or output exceeding the resource cap.
pub(crate) fn inflate_gzip_section(
    ctx: &DecodeContext<'_>,
    section: View<'_>,
    object_name: &str,
    section_label: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Option<Vec<u8>>, CodecError> {
    let raw = section.unread();
    let Some(header_len) = parse_gzip_header(raw) else {
        losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
            "BRL-CAD v5 object `{object_name}` has malformed gzip {section_label} header"
        )));
        return Ok(None);
    };

    let Some(min_total) = header_len.checked_add(GZIP_FOOTER_BYTES) else {
        losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
            "BRL-CAD v5 object `{object_name}` gzip {section_label} length overflow"
        )));
        return Ok(None);
    };
    if raw.len() < min_total {
        losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
            "BRL-CAD v5 object `{object_name}` gzip {section_label} is truncated ({} bytes)",
            raw.len()
        )));
        return Ok(None);
    }

    let Some(deflate_len) = raw.len().checked_sub(min_total) else {
        return Ok(None);
    };
    if deflate_len < 2 {
        losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
            "BRL-CAD v5 object `{object_name}` gzip {section_label} deflate stream is truncated ({deflate_len} bytes)"
        )));
        return Ok(None);
    }
    let Some(footer_start) = header_len.checked_add(deflate_len) else {
        return Ok(None);
    };
    let Some(footer) = raw.get(footer_start..) else {
        return Ok(None);
    };
    let mut footer_view = View::over_retained(footer);
    let (Some(expected_crc), Some(expected_isize)) = (footer_view.u32_le(), footer_view.u32_le())
    else {
        return Ok(None);
    };

    let base_pos = section.position();
    let (Some(deflate_start), Some(deflate_end)) = (
        base_pos.checked_add(header_len),
        base_pos.checked_add(footer_start),
    ) else {
        return Ok(None);
    };
    let Some(deflate_view) = section.child(deflate_start, deflate_end) else {
        losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
            "BRL-CAD v5 object `{object_name}` gzip {section_label} deflate slice invalid"
        )));
        return Ok(None);
    };

    let allowance = usize::try_from(ctx.per_expand_allowance()).unwrap_or(MAX_V5_GZIP_EXPAND_BYTES);
    let cap = MAX_V5_GZIP_EXPAND_BYTES.min(allowance);
    let probe_cap = cap.checked_add(1).unwrap_or(cap);

    let Some(inflated) = ctx.inflate_probe(deflate_view, probe_cap, false)? else {
        losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
            "BRL-CAD v5 object `{object_name}` gzip {section_label} deflate stream is corrupt"
        )));
        return Ok(None);
    };

    if inflated.len() > cap {
        losses.push(BrlcadLossCode::ScanCapped.note(format!(
            "BRL-CAD v5 object `{object_name}` gzip {section_label} exceeds decompression cap ({cap} bytes)"
        )));
        return Ok(None);
    }

    let actual_crc = ieee_crc32(&inflated);
    if actual_crc != expected_crc {
        losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
            "BRL-CAD v5 object `{object_name}` gzip {section_label} CRC32 mismatch (expected 0x{expected_crc:08x}, got 0x{actual_crc:08x})"
        )));
        return Ok(None);
    }

    let actual_isize = u32::try_from(u64_from_index(inflated.len()) & 0xffff_ffff).unwrap_or(0);
    if actual_isize != expected_isize {
        losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
            "BRL-CAD v5 object `{object_name}` gzip {section_label} ISIZE mismatch (expected {expected_isize}, got {actual_isize})"
        )));
        return Ok(None);
    }

    if inflated.is_empty() {
        return Ok(Some(inflated));
    }

    let mut writer = ctx.begin_expand(ExpandSpec::Exact(u64_from_index(inflated.len())))?;
    writer.write(&inflated)?;
    let admitted = writer.finalize_owned()?;
    Ok(Some(admitted))
}

fn parse_gzip_header(raw: &[u8]) -> Option<usize> {
    if raw.len() < GZIP_HEADER_MIN_BYTES {
        return None;
    }
    let (Some(&id1), Some(&id2), Some(&cm), Some(&flg)) =
        (raw.first(), raw.get(1), raw.get(2), raw.get(3))
    else {
        return None;
    };
    if id1 != GZIP_ID1 || id2 != GZIP_ID2 || cm != GZIP_CM_DEFLATE {
        return None;
    }
    if (flg & GZIP_FLG_RESERVED) != 0 {
        return None;
    }
    let mut pos = GZIP_HEADER_MIN_BYTES;

    if (flg & GZIP_FLG_FEXTRA) != 0 {
        let mut xv = View::over_retained(take_at(raw, &mut pos, 2)?);
        let xlen = usize::from(xv.u16_le()?);
        take_at(raw, &mut pos, xlen)?;
    }
    if (flg & GZIP_FLG_FNAME) != 0 {
        pos = skip_c_string(raw, pos)?;
    }
    if (flg & GZIP_FLG_FCOMMENT) != 0 {
        pos = skip_c_string(raw, pos)?;
    }
    if (flg & GZIP_FLG_FHCRC) != 0 {
        let header_slice = raw.get(..pos)?;
        let mut hv = View::over_retained(take_at(raw, &mut pos, 2)?);
        let expected = hv.u16_le()?;
        let actual = u16::try_from(ieee_crc32(header_slice) & 0xffff).unwrap_or(0);
        if actual != expected {
            return None;
        }
    }
    Some(pos)
}

fn skip_c_string(raw: &[u8], start: usize) -> Option<usize> {
    let rest = raw.get(start..)?;
    let rel = rest.iter().position(|&b| b == 0)?;
    start.checked_add(rel)?.checked_add(1)
}

/// Computes the standard IEEE 802.3 CRC32 (reflected polynomial `0xEDB8_8320`)
/// used by RFC 1952 gzip headers and trailers.
fn ieee_crc32(data: &[u8]) -> u32 {
    const POLY: u32 = 0xedb8_8320;
    let mut crc = u32::MAX;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ POLY;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}
