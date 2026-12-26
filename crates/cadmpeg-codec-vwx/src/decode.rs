// SPDX-License-Identifier: Apache-2.0
//! `Vectorworks` `.vwx` document decode.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{index_from_u64, DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::SourceMeta;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::{CadIr, SourceFidelity};
use memchr::memmem;

use crate::container::{self, BodyCompression};
use crate::dialect;
use crate::loss::VwxLossCode;
use crate::snappy::{self, ExpandOutcome};

/// Base work allowance for unpacking and walking a `Vectorworks` body stream;
/// larger inputs scale with physical input byte length.
// resource-cap: MAX_BODY_SCAN_WORK = 4
const MAX_BODY_SCAN_WORK: usize = 256 * 1024;

/// Maximum distinct `Parasolid` schema tokens retained in `SourceMeta`.
// resource-cap: MAX_PARASOLID_SCHEMAS = 4
const MAX_PARASOLID_SCHEMAS: usize = 256;

/// Maximum byte length of a `SCH_*` `Parasolid` schema token.
// resource-cap: MAX_SCHEMA_TOKEN_LEN = 1
const MAX_SCHEMA_TOKEN_LEN: usize = 64;

/// Maximum forward scan window from `PS\0\0` to `TRANSMIT FILE`.
// resource-cap: MAX_PARASOLID_HEADER_WINDOW = 1
const MAX_PARASOLID_HEADER_WINDOW: usize = 256;

const RECORD_LENGTH_FIELD_BYTES: u64 = 8;
const PARASOLID_MAGIC: &[u8] = b"PS\x00\x00";
const PARASOLID_TRANSMIT_MARKER: &[u8] = b"TRANSMIT FILE";
const PARASOLID_SCHEMA_PREFIX: &[u8] = b"SCH_";
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

#[derive(Debug, Default)]
struct BodyScan {
    record_count: u64,
    parasolid_stream_count: u64,
    parasolid_schemas: BTreeSet<String>,
    png_image_count: u64,
    malformed_reason: Option<String>,
    capped: bool,
}

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let opened = container::open(ctx, root)?;
    let mut losses = opened.losses;
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let declared = container::declared_entries(&opened.header);

    attributes.insert(
        cadmpeg_core::nonblank_const!("vwx.version_banner"),
        opened.header.version_banner.clone(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("vwx.format_version"),
        opened.header.format_version.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("vwx.compression"),
        opened.header.compression.label(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("vwx.doc_header_len"),
        opened.header.doc_header_len.to_string(),
    );
    if let Some(build) = &opened.header.build {
        attributes.insert(cadmpeg_core::nonblank_const!("vwx.build"), build.clone());
    }
    if let Some(framing) = opened.snappy_framing {
        attributes.insert(
            cadmpeg_core::nonblank_const!("vwx.snappy_block_count"),
            framing.block_count.to_string(),
        );
    }

    if !ctx.container_only() {
        let work = WorkBudget::new(MAX_BODY_SCAN_WORK.max(root.window().len()));
        let unpacked: Option<View<'_>> = match opened.header.compression {
            BodyCompression::Uncompressed => Some(opened.body_raw),
            BodyCompression::SnappyBlocks => {
                match snappy::decompress_stream(ctx, opened.body_raw, &work)? {
                    ExpandOutcome::Expanded(view) => Some(view),
                    ExpandOutcome::Unreadable(reason) => {
                        losses.push(VwxLossCode::BodyUnreadable.note(reason));
                        None
                    }
                    ExpandOutcome::WorkCapped => {
                        losses.push(VwxLossCode::BodyScanCapped.note(
                            "Snappy body expansion reached its work bound; body records were not scanned",
                        ));
                        None
                    }
                }
            }
            BodyCompression::Unknown(flag) => {
                losses.push(VwxLossCode::BodyUnreadable.note(format!(
                    "unsupported Vectorworks body compression flag {flag}"
                )));
                None
            }
        };

        if let Some(body_view) = unpacked {
            let scan = scan_body_records(body_view, &work);
            attributes.insert(
                cadmpeg_core::nonblank_const!("vwx.record_count"),
                scan.record_count.to_string(),
            );
            attributes.insert(
                cadmpeg_core::nonblank_const!("vwx.parasolid_stream_count"),
                scan.parasolid_stream_count.to_string(),
            );
            if !scan.parasolid_schemas.is_empty() {
                let schemas = scan
                    .parasolid_schemas
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(",");
                attributes.insert(
                    cadmpeg_core::nonblank_const!("vwx.parasolid_schemas"),
                    schemas,
                );
            }
            if scan.png_image_count > 0 {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("vwx.png_image_count"),
                    scan.png_image_count.to_string(),
                );
            }

            if let Some(reason) = scan.malformed_reason {
                losses.push(VwxLossCode::BodyUnreadable.note(reason));
            }
            if scan.capped {
                losses.push(VwxLossCode::BodyScanCapped.note(
                    "body record and payload scan reached its work bound; counts may be incomplete",
                ));
            }
            if scan.parasolid_stream_count > 0 {
                losses.push(VwxLossCode::BodiesPending.note(format!(
                    "{} embedded Parasolid transmit stream(s) found; B-rep body decoding is pending",
                    scan.parasolid_stream_count
                )));
            }
            if scan.record_count > 0 {
                losses.push(VwxLossCode::ScenePending.note(format!(
                    "{} Vectorworks body record(s) found; scene object decoding is pending",
                    scan.record_count
                )));
            }
        }
    }

    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(
        dialect::layers(declared),
        attributes,
    ));
    let source_fidelity = SourceFidelity::for_root(root);
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn scan_body_records(body: View<'_>, work: &WorkBudget) -> BodyScan {
    let mut scan = BodyScan::default();
    let mut cursor = body;
    let ps_finder = memmem::Finder::new(PARASOLID_MAGIC);
    let transmit_finder = memmem::Finder::new(PARASOLID_TRANSMIT_MARKER);
    let schema_finder = memmem::Finder::new(PARASOLID_SCHEMA_PREFIX);
    let png_finder = memmem::Finder::new(PNG_SIGNATURE);

    while !cursor.is_empty() {
        if !work.charge() {
            scan.capped = true;
            return scan;
        }
        let Some(record_len_u64) = cursor.u64_le() else {
            scan.malformed_reason = Some(format!(
                "truncated 8-byte record length prefix after {} record(s)",
                scan.record_count
            ));
            return scan;
        };
        if record_len_u64 < RECORD_LENGTH_FIELD_BYTES {
            scan.malformed_reason = Some(format!(
                "invalid record length {record_len_u64} (< 8) at record {}",
                scan.record_count
            ));
            return scan;
        }
        let Some(payload_len_u64) = record_len_u64.checked_sub(RECORD_LENGTH_FIELD_BYTES) else {
            scan.malformed_reason = Some("record payload length underflow".to_owned());
            return scan;
        };
        let Some(payload_len) = index_from_u64(payload_len_u64) else {
            scan.malformed_reason = Some(format!(
                "record {} declares length {record_len_u64} exceeding addressable memory",
                scan.record_count
            ));
            return scan;
        };
        let Some(payload) = cursor.take(payload_len) else {
            scan.malformed_reason = Some(format!(
                "record {} declares {record_len_u64} bytes past end of body",
                scan.record_count
            ));
            return scan;
        };
        let Some(next_records) = scan.record_count.checked_add(1) else {
            scan.capped = true;
            return scan;
        };
        scan.record_count = next_records;

        if !scan_record_payload(
            payload,
            work,
            &ps_finder,
            &transmit_finder,
            &schema_finder,
            &png_finder,
            &mut scan,
        ) {
            scan.capped = true;
            return scan;
        }
    }

    scan
}

fn scan_record_payload(
    payload: &[u8],
    work: &WorkBudget,
    ps_finder: &memmem::Finder<'_>,
    transmit_finder: &memmem::Finder<'_>,
    schema_finder: &memmem::Finder<'_>,
    png_finder: &memmem::Finder<'_>,
    scan: &mut BodyScan,
) -> bool {
    for offset in ps_finder.find_iter(payload) {
        if !work.charge() {
            return false;
        }
        let window_end = offset
            .checked_add(MAX_PARASOLID_HEADER_WINDOW)
            .map_or(payload.len(), |end| end.min(payload.len()));
        if let Some(window) = payload.get(offset..window_end) {
            if transmit_finder.find(window).is_some() {
                if let Some(next) = scan.parasolid_stream_count.checked_add(1) {
                    scan.parasolid_stream_count = next;
                }
            }
        }
    }

    for offset in schema_finder.find_iter(payload) {
        if !work.charge() {
            return false;
        }
        if let Some(token) = parse_schema_token(payload, offset) {
            if scan.parasolid_schemas.len() < MAX_PARASOLID_SCHEMAS {
                scan.parasolid_schemas.insert(token);
            }
        }
    }

    for _offset in png_finder.find_iter(payload) {
        if !work.charge() {
            return false;
        }
        if let Some(next) = scan.png_image_count.checked_add(1) {
            scan.png_image_count = next;
        }
    }

    true
}

fn parse_schema_token(payload: &[u8], start: usize) -> Option<String> {
    if let Some(prev_idx) = start.checked_sub(1) {
        if let Some(&prev) = payload.get(prev_idx) {
            if prev.is_ascii_alphanumeric() || prev == b'_' {
                return None;
            }
        }
    }
    let max_end = start
        .checked_add(MAX_SCHEMA_TOKEN_LEN)
        .map_or(payload.len(), |end| end.min(payload.len()));
    let tail = payload.get(start..max_end)?;
    let len = tail
        .iter()
        .take_while(|&&byte| byte.is_ascii_alphanumeric() || byte == b'_')
        .count();
    let token_bytes = tail.get(..len)?;
    let text = std::str::from_utf8(token_bytes).ok()?;
    let rest = text.strip_prefix("SCH_")?;
    let mut parts = rest.split('_');
    let first = parts.next()?;
    let second = parts.next()?;
    let third = parts.next()?;
    if first.is_empty()
        || second.is_empty()
        || third.is_empty()
        || parts.any(str::is_empty)
        || !third.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some(text.to_owned())
}
