// SPDX-License-Identifier: Apache-2.0
//! Little-endian TLV framing, scalar readers, and `meta/meta.dat` parsing.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::bytes::take_at;
use cadmpeg_core::bytes::{assemble_u16_le, assemble_u32_le, assemble_u64_le};
use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;

use crate::model::{DiagnosticKind, DrawFlags, Rgba, SkpModel};

use super::tags::{
    TAG_HISTORY_CLIENT, TAG_HISTORY_ENTRY, TAG_HISTORY_LIST, TAG_HISTORY_TIMESTAMP,
    TAG_HISTORY_TOKEN, TAG_HISTORY_WRAPPER, TAG_META_DESCRIPTION, TAG_META_GUID,
    TAG_META_MODEL_THUMBNAIL, TAG_META_NAME, TAG_META_NATIVE_FLAG, TAG_META_PREVIEW_THUMBNAIL,
    TAG_META_ROOT, TAG_META_SAVED_PATH, TAG_META_SAVE_HISTORY, TAG_META_SCHEMA_MAJOR,
    TAG_META_SCHEMA_MINOR, TAG_META_UNITS, TAG_META_VERSION, TAG_META_VFF_MAJOR,
    TAG_META_VFF_MINOR, TAG_THUMBNAIL_PATH, TAG_THUMBNAIL_RECORD,
};
use super::{
    SaveHistoryEntry, VffMetaSummary, MAX_ID_LIST_ITEMS, MAX_META_TLV_NODES, MAX_UNMAPPED_TAG_KINDS,
};

pub(super) fn next_tlv<'a>(cursor: &mut View<'a>) -> Result<Option<(u16, View<'a>)>, CodecError> {
    if cursor.is_empty() {
        return Ok(None);
    }
    let tag = cursor
        .u16_le()
        .ok_or_else(|| CodecError::malformed("TLV header truncated before tag"))?;
    let len_u32 = cursor
        .u32_le()
        .ok_or_else(|| CodecError::malformed("TLV header truncated before length"))?;
    let len = index_from_u32(len_u32);
    let start = cursor.position();
    let end = start
        .checked_add(len)
        .ok_or_else(|| CodecError::malformed("TLV payload length overflows stream position"))?;
    if cursor.skip(len).is_none() {
        return Err(CodecError::malformed("TLV payload truncated before end"));
    }
    let payload = cursor
        .child(start, end)
        .ok_or_else(|| CodecError::malformed("TLV payload escapes enclosing window"))?;
    Ok(Some((tag, payload)))
}

/// Reads next TLV, recording a truncation diagnostic on `model` instead of
/// failing the enclosing container.
pub(super) fn next_tlv_soft<'a>(
    cursor: &mut View<'a>,
    model: &mut SkpModel,
    context: &str,
) -> Option<(u16, View<'a>)> {
    match next_tlv(cursor) {
        Ok(item) => item,
        Err(error) => {
            model.push_diagnostic(
                DiagnosticKind::TruncatedRecord,
                format!("{context}: {error}"),
                None,
            );
            cursor.seek_to_end();
            None
        }
    }
}

pub(super) fn read_var_le_u64(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    let mut padded = [0_u8; 8];
    cadmpeg_core::bytes::overwrite(&mut padded, 0, bytes).ok()?;
    Some(assemble_u64_le(padded))
}

pub(super) fn is_all_zero(bytes: &[u8]) -> bool {
    bytes.iter().all(|&b| b == 0)
}

pub(super) fn read_len_prefixed_id_list_charged(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    model: &mut SkpModel,
    context: &str,
) -> Vec<u64> {
    let mut count = 0usize;
    let mut pos = 0usize;
    let mut capped = false;
    while let Some(&raw_width) = bytes.get(pos) {
        if count >= MAX_ID_LIST_ITEMS {
            capped = true;
            break;
        }
        let width = usize::from(raw_width);
        let Some(next_pos) = pos.checked_add(1) else {
            break;
        };
        pos = next_pos;
        if width == 0 || width > 8 {
            break;
        }
        if take_at(bytes, &mut pos, width).is_none() {
            break;
        }
        if let Some(next) = count.checked_add(1) {
            count = next;
        } else {
            capped = true;
            break;
        }
    }
    if capped {
        model.push_diagnostic(
            DiagnosticKind::ScanCapped,
            format!("{context}: id list exceeded cap of {MAX_ID_LIST_ITEMS}"),
            None,
        );
    }
    if count == 0 {
        return Vec::new();
    }
    let Some(byte_cost) = u64_from_index(count).checked_mul(u64_from_index(size_of::<u64>()))
    else {
        model.push_diagnostic(
            DiagnosticKind::ResourceSkipped,
            format!("{context}: id list byte size overflowed"),
            None,
        );
        return Vec::new();
    };
    if ctx.admit_optional(byte_cost, 0, "skp id list").is_err() {
        model.push_diagnostic(
            DiagnosticKind::ResourceSkipped,
            format!("{context}: id list exceeds retained-byte allowance"),
            None,
        );
        return Vec::new();
    }
    let mut out = Vec::new();
    if out.try_reserve_exact(count).is_err() {
        model.push_diagnostic(
            DiagnosticKind::ResourceSkipped,
            format!("{context}: id list allocation failed"),
            None,
        );
        return Vec::new();
    }
    let mut pos = 0usize;
    while out.len() < count {
        let Some(&raw_width) = bytes.get(pos) else {
            break;
        };
        let width = usize::from(raw_width);
        let Some(next_pos) = pos.checked_add(1) else {
            break;
        };
        pos = next_pos;
        if width == 0 || width > 8 {
            break;
        }
        let Some(run) = take_at(bytes, &mut pos, width) else {
            break;
        };
        if let Some(id) = read_var_le_u64(run) {
            out.push(id);
        }
    }
    out
}

pub(super) fn read_f64_array<const N: usize>(bytes: &[u8]) -> Option<[f64; N]> {
    let needed = N.checked_mul(8)?;
    if bytes.len() != needed {
        return None;
    }
    let mut out = [0.0_f64; N];
    let mut view = View::over_retained(bytes);
    for slot in &mut out {
        *slot = view.f64_le()?;
    }
    Some(out)
}

pub(super) fn read_u32_exact(bytes: &[u8]) -> Option<u32> {
    bytes.try_into().ok().map(assemble_u32_le)
}

pub(super) fn read_i32_exact(bytes: &[u8]) -> Option<i32> {
    read_u32_exact(bytes).map(u32::cast_signed)
}

pub(super) fn read_u16_exact(bytes: &[u8]) -> Option<u16> {
    bytes.try_into().ok().map(assemble_u16_le)
}

enum Utf8Read {
    Ok(String),
    Invalid,
    OverBudget,
}

fn read_utf8_checked(ctx: &DecodeContext<'_>, bytes: &[u8], op: &'static str) -> Utf8Read {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Utf8Read::Invalid;
    };
    if !text.is_empty()
        && ctx
            .admit_optional(u64_from_index(text.len()), 0, op)
            .is_err()
    {
        return Utf8Read::OverBudget;
    }
    Utf8Read::Ok(text.to_owned())
}

fn read_utf8_admitted(ctx: &DecodeContext<'_>, bytes: &[u8], op: &'static str) -> Option<String> {
    match read_utf8_checked(ctx, bytes, op) {
        Utf8Read::Ok(text) => Some(text),
        Utf8Read::Invalid | Utf8Read::OverBudget => None,
    }
}

pub(super) fn read_utf8_charged(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    model: &mut SkpModel,
    op: &'static str,
) -> Option<String> {
    match read_utf8_checked(ctx, bytes, op) {
        Utf8Read::Ok(text) => Some(text),
        Utf8Read::Invalid => None,
        Utf8Read::OverBudget => {
            model.push_diagnostic(
                DiagnosticKind::ResourceSkipped,
                format!("{op} exceeds retained-byte allowance"),
                None,
            );
            None
        }
    }
}

pub(super) fn read_guid_16(bytes: &[u8]) -> Option<[u8; 16]> {
    bytes.try_into().ok()
}

pub(super) fn unpack_abgr_u32(word: u32) -> Rgba {
    let [r, g, b, a] = word.to_le_bytes();
    Rgba { r, g, b, a }
}

pub(super) fn draw_flags_from_u8(raw: u8) -> DrawFlags {
    let mut flags = DrawFlags::from_bits(0);
    flags = flags.with(DrawFlags::HIDDEN, (raw & 0x01) != 0);
    flags = flags.with(DrawFlags::CASTS_SHADOWS, (raw & 0x02) != 0);
    flags = flags.with(DrawFlags::RECEIVES_SHADOWS, (raw & 0x04) != 0);
    flags = flags.with(DrawFlags::SMOOTH, (raw & 0x08) != 0);
    flags = flags.with(DrawFlags::SOFT, (raw & 0x10) != 0);
    flags
}

pub(super) fn parse_meta_tlv(
    ctx: &DecodeContext<'_>,
    view: View<'_>,
) -> Result<VffMetaSummary, CodecError> {
    let mut cursor = view;
    let Some((root_tag, mut root_body)) = next_tlv(&mut cursor)? else {
        return Err(CodecError::malformed("meta.dat is empty"));
    };
    if root_tag != TAG_META_ROOT {
        return Err(CodecError::malformed(format_args!(
            "meta.dat root tag 0x{root_tag:04x} is not 0x{TAG_META_ROOT:04x}"
        )));
    }
    let _depth = ctx.enter_nested("skp meta.dat root")?;
    let budget = WorkBudget::new(MAX_META_TLV_NODES);
    let mut summary = VffMetaSummary::default();

    loop {
        let next = match next_tlv(&mut root_body) {
            Ok(Some(pair)) => pair,
            Ok(None) => break,
            Err(_) => {
                let count = summary.unmapped_tags.entry(("meta-tail", 0)).or_insert(0);
                *count = count
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("skp meta tail count overflow"))?;
                break;
            }
        };
        let (tag, payload) = next;
        if !budget.charge() {
            summary.scan_capped = true;
            break;
        }
        let bytes = payload.window();
        match tag {
            TAG_META_VERSION => {
                if let Some(text) =
                    read_utf8_admitted(ctx, bytes, "skp meta version").filter(|t| !t.is_empty())
                {
                    summary.app_version = Some(text);
                }
            }
            TAG_META_SCHEMA_MAJOR => summary.schema_major = read_u16_exact(bytes),
            TAG_META_SCHEMA_MINOR => summary.schema_minor = read_u16_exact(bytes),
            TAG_META_NATIVE_FLAG => {
                summary.native_flag_0070_count = summary
                    .native_flag_0070_count
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("skp meta flag count overflow"))?;
            }
            TAG_META_VFF_MAJOR | TAG_META_VFF_MINOR => {}
            TAG_META_GUID => summary.model_guid = read_guid_16(bytes),
            TAG_META_NAME => {
                if let Some(text) =
                    read_utf8_admitted(ctx, bytes, "skp meta name").filter(|t| !t.is_empty())
                {
                    summary.name = Some(text);
                }
            }
            TAG_META_DESCRIPTION => {
                if let Some(text) =
                    read_utf8_admitted(ctx, bytes, "skp meta description").filter(|t| !t.is_empty())
                {
                    summary.description = Some(text);
                }
            }
            TAG_META_UNITS => {
                if let Some(text) =
                    read_utf8_admitted(ctx, bytes, "skp meta units").filter(|t| !t.is_empty())
                {
                    summary.units_name = Some(text);
                }
            }
            TAG_META_SAVED_PATH => {
                if let Some(text) =
                    read_utf8_admitted(ctx, bytes, "skp meta saved path").filter(|t| !t.is_empty())
                {
                    summary.saved_path = Some(text);
                }
            }
            TAG_META_MODEL_THUMBNAIL => {
                if let Ok(path) = ctx.run_part(|| {
                    parse_thumbnail_ref(ctx, payload, &budget, &mut summary.scan_capped)
                })? {
                    summary.model_thumbnail_path = path;
                }
            }
            TAG_META_PREVIEW_THUMBNAIL => {
                if let Ok(path) = ctx.run_part(|| {
                    parse_thumbnail_ref(ctx, payload, &budget, &mut summary.scan_capped)
                })? {
                    summary.preview_thumbnail_path = path;
                }
            }
            TAG_META_SAVE_HISTORY => {
                // discarded-value: damaged optional save history does not fail meta.dat
                let _ = ctx.run_part(|| parse_save_history(ctx, payload, &budget, &mut summary))?;
            }
            0x0069 | 0x006C | 0x0071 | 0x0072 | 0x0079 => {}
            0x006E => {
                if !bytes.is_empty() {
                    if summary.unmapped_tags.len() < MAX_UNMAPPED_TAG_KINDS
                        || summary.unmapped_tags.contains_key(&("meta", tag))
                    {
                        let count = summary.unmapped_tags.entry(("meta", tag)).or_insert(0);
                        *count = count.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("skp meta unmapped tag count overflow")
                        })?;
                    } else {
                        summary.unmapped_overflow_count = summary
                            .unmapped_overflow_count
                            .checked_add(1)
                            .ok_or_else(|| {
                                CodecError::malformed("skp meta overflow count overflow")
                            })?;
                    }
                }
            }
            other => {
                if summary.unmapped_tags.len() < MAX_UNMAPPED_TAG_KINDS
                    || summary.unmapped_tags.contains_key(&("meta", other))
                {
                    let count = summary.unmapped_tags.entry(("meta", other)).or_insert(0);
                    *count = count.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("skp meta unmapped tag count overflow")
                    })?;
                } else {
                    summary.unmapped_overflow_count = summary
                        .unmapped_overflow_count
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("skp meta overflow count overflow"))?;
                }
            }
        }
    }
    if !cursor.is_empty() {
        let count = summary.unmapped_tags.entry(("meta-tail", 0)).or_insert(0);
        *count = count
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("skp meta tail count overflow"))?;
    }
    Ok(summary)
}

fn parse_thumbnail_ref(
    ctx: &DecodeContext<'_>,
    mut payload: View<'_>,
    budget: &WorkBudget,
    scan_capped: &mut bool,
) -> Result<Option<String>, CodecError> {
    if payload.is_empty() {
        return Ok(None);
    }
    let _depth = ctx.enter_nested("skp meta thumbnail ref")?;
    while let Some((tag, mut record)) = next_tlv(&mut payload)? {
        if !budget.charge() {
            *scan_capped = true;
            return Ok(None);
        }
        if tag != TAG_THUMBNAIL_RECORD {
            continue;
        }
        let _inner = ctx.enter_nested("skp meta thumbnail record")?;
        while let Some((inner_tag, inner_payload)) = next_tlv(&mut record)? {
            if !budget.charge() {
                *scan_capped = true;
                return Ok(None);
            }
            if inner_tag == TAG_THUMBNAIL_PATH {
                if let Some(text) =
                    read_utf8_admitted(ctx, inner_payload.window(), "skp meta thumbnail path")
                        .filter(|t| !t.is_empty())
                {
                    return Ok(Some(text));
                }
            }
        }
    }
    Ok(None)
}

fn parse_save_history(
    ctx: &DecodeContext<'_>,
    mut payload: View<'_>,
    budget: &WorkBudget,
    summary: &mut VffMetaSummary,
) -> Result<(), CodecError> {
    if payload.is_empty() {
        return Ok(());
    }
    let _d1 = ctx.enter_nested("skp meta save history")?;
    while let Some((tag, mut wrapper)) = next_tlv(&mut payload)? {
        if !budget.charge() {
            summary.scan_capped = true;
            return Ok(());
        }
        if tag != TAG_HISTORY_WRAPPER {
            continue;
        }
        let _d2 = ctx.enter_nested("skp meta save history wrapper")?;
        while let Some((list_tag, mut list)) = next_tlv(&mut wrapper)? {
            if !budget.charge() {
                summary.scan_capped = true;
                return Ok(());
            }
            if list_tag != TAG_HISTORY_LIST {
                continue;
            }
            let _d3 = ctx.enter_nested("skp meta save history list")?;
            while let Some((entry_tag, mut entry)) = next_tlv(&mut list)? {
                if !budget.charge() {
                    summary.scan_capped = true;
                    return Ok(());
                }
                if entry_tag != TAG_HISTORY_ENTRY {
                    continue;
                }
                let _d4 = ctx.enter_nested("skp meta save history entry")?;
                let mut client = String::new();
                let mut timestamp: Option<u32> = None;
                let mut token: Option<[u8; 8]> = None;
                while let Some((field_tag, field_payload)) = next_tlv(&mut entry)? {
                    if !budget.charge() {
                        summary.scan_capped = true;
                        return Ok(());
                    }
                    let bytes = field_payload.window();
                    match field_tag {
                        TAG_HISTORY_CLIENT => {
                            if let Some(text) =
                                read_utf8_admitted(ctx, bytes, "skp save history client")
                            {
                                client = text;
                            }
                        }
                        TAG_HISTORY_TIMESTAMP => timestamp = read_u32_exact(bytes),
                        TAG_HISTORY_TOKEN => token = bytes.try_into().ok(),
                        _ => {}
                    }
                }
                if ctx
                    .admit_optional(
                        u64_from_index(size_of::<SaveHistoryEntry>()),
                        1,
                        "skp save history entry",
                    )
                    .is_err()
                {
                    summary.scan_capped = true;
                    return Ok(());
                }
                if !client.is_empty() {
                    summary.last_saved_by = Some(client.clone());
                }
                if let Some(ts) = timestamp {
                    summary.last_saved_timestamp = Some(ts);
                }
                summary.save_history.push(SaveHistoryEntry {
                    client,
                    timestamp,
                    token,
                });
            }
        }
    }
    Ok(())
}
