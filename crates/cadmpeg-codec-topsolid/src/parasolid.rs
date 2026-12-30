// SPDX-License-Identifier: Apache-2.0
//! Bounded, linear-time detection of embedded Parasolid transmit segments
//! (`**ABCDEFGHIJKLMNOPQRSTUVWXYZ**`, `SCH_...`, and binary Parasolid headers)
//! inside `TopSolid` containers under [`WorkBudget`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes;
use cadmpeg_core::decode::{View, WorkBudget};

const PARASOLID_TEXT_BANNER_PREFIX: &[u8] = b"**ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const PARASOLID_TEXT_END_DATA: &[u8] = b"**END_OF_DATA**";
const PARASOLID_TEXT_END_HEADER: &[u8] = b"**END_OF_HEADER**";
const PARASOLID_BINARY_MAGIC_NEUTRAL: &[u8; 4] = b"PS\x00\x00";
const PARASOLID_BINARY_MAGIC_BE: &[u8; 4] = b"\x00\x00SP";
const PARASOLID_TRANSMIT_MARKER: &[u8] = b"TRANSMIT FILE";
const PARASOLID_SCHEMA_PREFIX: &[u8] = b"SCH_";

// resource-cap: MAX_PARASOLID_SCAN_BYTES = 2
pub(crate) const MAX_PARASOLID_SCAN_BYTES: usize = 8 * 1024 * 1024;

// resource-cap: MAX_PARASOLID_PAYLOADS = 4
pub(crate) const MAX_PARASOLID_PAYLOADS: usize = 64;

// resource-cap: MAX_PARASOLID_SCHEMA_LEN = 1
const MAX_PARASOLID_SCHEMA_LEN: usize = 64;

// resource-cap: MAX_PARASOLID_HEADER_LOOKAHEAD = 1
const MAX_PARASOLID_HEADER_LOOKAHEAD: usize = 256;

// resource-cap: MAX_PARASOLID_WORK = 4
pub(crate) const MAX_PARASOLID_WORK: usize = 256 * 1024;

/// Classification of an embedded Parasolid transmit or schema segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParasolidPayloadKind {
    /// Text-format Parasolid transmit opening with `**ABCDEFGHIJKLMNOPQRSTUVWXYZ...`.
    TextTransmit,
    /// Binary Parasolid transmit opening with `PS\0\0` / `\0\0SP` + `TRANSMIT FILE` / `SCH_`.
    BinaryTransmit,
    /// Standalone Parasolid schema marker (`SCH_<digits>_<digits>`) observed in a binary stream.
    SchemaMarker,
}

impl ParasolidPayloadKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::TextTransmit => "text-transmit",
            Self::BinaryTransmit => "binary-transmit",
            Self::SchemaMarker => "schema-marker",
        }
    }
}

/// One bounded Parasolid transmit payload or schema boundary discovered inside
/// a `TopSolid` archive member, CFB stream, or binary stream body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParasolidPayload {
    pub(crate) carrier: String,
    pub(crate) kind: ParasolidPayloadKind,
    pub(crate) offset: usize,
    pub(crate) size: usize,
    pub(crate) schema: Option<String>,
}

/// Outcome of scanning a carrier buffer for embedded Parasolid payloads.
#[derive(Debug, Default)]
pub(crate) struct ParasolidScanReport {
    pub(crate) payloads: Vec<ParasolidPayload>,
    pub(crate) capped: bool,
}

/// Scans `bytes` linearly under `budget` for embedded Parasolid text transmit,
/// binary transmit, and standalone `SCH_` schema segments, recording exact
/// `(offset, size)` boundaries relative to `base_offset`.
pub(crate) fn scan_carrier(
    carrier: &str,
    bytes: &[u8],
    base_offset: usize,
    budget: &WorkBudget,
    report: &mut ParasolidScanReport,
) {
    let scan_len = bytes.len().min(MAX_PARASOLID_SCAN_BYTES);
    if bytes.len() > MAX_PARASOLID_SCAN_BYTES {
        report.capped = true;
    }
    let slice = &bytes[..scan_len];
    let mut cursor = 0usize;

    while cursor < slice.len() {
        if report.payloads.len() >= MAX_PARASOLID_PAYLOADS {
            report.capped = true;
            break;
        }
        if !budget.charge() {
            report.capped = true;
            break;
        }

        let Some(next) = next_candidate(slice, cursor) else {
            break;
        };

        let Some(delta) = next.offset.checked_sub(cursor) else {
            break;
        };
        let step_cost = (delta / 64).max(1);
        if !budget.charge_by(step_cost) {
            report.capped = true;
            break;
        }

        let next_cursor = match next.kind {
            CandidateKind::TextBanner => {
                if let Some((span_len, schema)) = parse_text_transmit(slice, next.offset) {
                    if let Some(abs_offset) = base_offset.checked_add(next.offset) {
                        report.payloads.push(ParasolidPayload {
                            carrier: carrier.to_owned(),
                            kind: ParasolidPayloadKind::TextTransmit,
                            offset: abs_offset,
                            size: span_len,
                            schema,
                        });
                    }
                    next.offset.checked_add(span_len.max(1))
                } else {
                    next.offset.checked_add(1)
                }
            }
            CandidateKind::BinaryMagic => {
                if let Some((span_len, schema)) = parse_binary_transmit(slice, next.offset) {
                    if let Some(abs_offset) = base_offset.checked_add(next.offset) {
                        report.payloads.push(ParasolidPayload {
                            carrier: carrier.to_owned(),
                            kind: ParasolidPayloadKind::BinaryTransmit,
                            offset: abs_offset,
                            size: span_len,
                            schema,
                        });
                    }
                    next.offset.checked_add(span_len.max(4))
                } else {
                    next.offset.checked_add(2)
                }
            }
            CandidateKind::Schema => {
                if let Some((schema, token_len)) = extract_schema_at(slice, next.offset) {
                    if let Some(abs_offset) = base_offset.checked_add(next.offset) {
                        report.payloads.push(ParasolidPayload {
                            carrier: carrier.to_owned(),
                            kind: ParasolidPayloadKind::SchemaMarker,
                            offset: abs_offset,
                            size: token_len,
                            schema: Some(schema),
                        });
                    }
                    next.offset.checked_add(token_len.max(4))
                } else {
                    next.offset.checked_add(4)
                }
            }
        };
        let Some(advanced) = next_cursor else {
            break;
        };
        cursor = advanced;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CandidateKind {
    TextBanner,
    BinaryMagic,
    Schema,
}

#[derive(Debug, Clone, Copy)]
struct Candidate {
    offset: usize,
    kind: CandidateKind,
}

fn next_candidate(slice: &[u8], from: usize) -> Option<Candidate> {
    let mut best: Option<Candidate> = None;

    let mut consider = |pos: Option<usize>, kind: CandidateKind| {
        if let Some(offset) = pos {
            let replace = match best {
                None => true,
                Some(current) => {
                    offset < current.offset
                        || (offset == current.offset && priority(kind) < priority(current.kind))
                }
            };
            if replace {
                best = Some(Candidate { offset, kind });
            }
        }
    };

    consider(
        bytes::find_from(slice, PARASOLID_TEXT_BANNER_PREFIX, from),
        CandidateKind::TextBanner,
    );
    consider(
        bytes::find_from(slice, PARASOLID_BINARY_MAGIC_NEUTRAL, from),
        CandidateKind::BinaryMagic,
    );
    consider(
        bytes::find_from(slice, PARASOLID_BINARY_MAGIC_BE, from),
        CandidateKind::BinaryMagic,
    );
    consider(
        bytes::find_from(slice, PARASOLID_SCHEMA_PREFIX, from),
        CandidateKind::Schema,
    );

    best
}

const fn priority(kind: CandidateKind) -> u8 {
    match kind {
        CandidateKind::TextBanner => 0,
        CandidateKind::BinaryMagic => 1,
        CandidateKind::Schema => 2,
    }
}

fn parse_text_transmit(slice: &[u8], start: usize) -> Option<(usize, Option<String>)> {
    let rest = slice.get(start..)?;
    if !rest.starts_with(PARASOLID_TEXT_BANNER_PREFIX) {
        return None;
    }
    let after_upper = rest.get(PARASOLID_TEXT_BANNER_PREFIX.len()..)?;
    let valid_banner =
        after_upper.starts_with(b"**") || after_upper.starts_with(b"abcdefghijklmnopqrstuvwxyz");
    if !valid_banner {
        return None;
    }

    // Look for explicit `**END_OF_DATA**` boundary before any subsequent text banner.
    let next_banner = bytes::find_from(
        rest,
        PARASOLID_TEXT_BANNER_PREFIX,
        PARASOLID_TEXT_BANNER_PREFIX.len(),
    );
    let search_limit = next_banner.unwrap_or(rest.len());
    let bounded = &rest[..search_limit];

    let span_len = if let Some(end_pos) = bytes::find(bounded, PARASOLID_TEXT_END_DATA) {
        let mut stop = end_pos
            .checked_add(PARASOLID_TEXT_END_DATA.len())
            .unwrap_or(bounded.len());
        while let Some(&b) = bounded.get(stop) {
            if b == b'\r' || b == b'\n' {
                let Some(next) = stop.checked_add(1) else {
                    break;
                };
                stop = next;
            } else {
                break;
            }
        }
        stop
    } else if bytes::contains(bounded, PARASOLID_TEXT_END_HEADER)
        || bytes::contains(bounded, b"**PART")
        || bytes::contains(bounded, b"**FILE")
    {
        search_limit
    } else {
        // Standalone banner line without trailing Parasolid sections still counts
        // as a detected boundary up to the line end or available slice.
        bytes::find_byte(bounded, b'\n')
            .and_then(|nl| nl.checked_add(1))
            .unwrap_or(search_limit)
    };

    let header_slice = &bounded[..bounded.len().min(4096)];
    let schema = find_first_schema(header_slice);
    Some((span_len, schema))
}

fn parse_binary_transmit(slice: &[u8], start: usize) -> Option<(usize, Option<String>)> {
    let rest = slice.get(start..)?;
    if rest.len() < 16 {
        return None;
    }
    let is_neutral = rest.starts_with(PARASOLID_BINARY_MAGIC_NEUTRAL);
    let is_be = rest.starts_with(PARASOLID_BINARY_MAGIC_BE);
    if !is_neutral && !is_be {
        return None;
    }

    let lookahead_len = rest.len().min(MAX_PARASOLID_HEADER_LOOKAHEAD);
    let lookahead = &rest[..lookahead_len];

    // Confirm genuine binary Parasolid framing via `TRANSMIT FILE` or a valid `SCH_`
    // token within the header window so arbitrary `PS\0\0` bytes do not false-match.
    let has_transmit = bytes::contains(lookahead, PARASOLID_TRANSMIT_MARKER);
    let schema = find_first_schema(lookahead);
    let desc_len_plausible = View::u16_be_at(rest, 4)
        .or_else(|| View::u16_le_at(rest, 4))
        .is_some_and(|len| {
            usize::from(len) >= 8 && usize::from(len) <= MAX_PARASOLID_HEADER_LOOKAHEAD
        });

    if !(has_transmit || (schema.is_some() && desc_len_plausible)) {
        return None;
    }

    // Bound payload span up to the next distinct Parasolid transmit header (if any),
    // otherwise the remainder of the carrier stream.
    let next_text = bytes::find_from(rest, PARASOLID_TEXT_BANNER_PREFIX, 16);
    let next_neutral = bytes::find_from(rest, PARASOLID_BINARY_MAGIC_NEUTRAL, 16);
    let next_be = bytes::find_from(rest, PARASOLID_BINARY_MAGIC_BE, 16);

    let mut span_len = rest.len();
    for candidate in [next_text, next_neutral, next_be].into_iter().flatten() {
        if candidate < span_len {
            span_len = candidate;
        }
    }

    Some((span_len, schema))
}

fn find_first_schema(slice: &[u8]) -> Option<String> {
    let mut from = 0usize;
    while let Some(pos) = bytes::find_from(slice, PARASOLID_SCHEMA_PREFIX, from) {
        if let Some((schema, _)) = extract_schema_at(slice, pos) {
            return Some(schema);
        }
        let Some(next) = pos.checked_add(PARASOLID_SCHEMA_PREFIX.len()) else {
            break;
        };
        from = next;
    }
    None
}

/// Parses a Parasolid schema token matching `SCH_<alnum+>_<digits+>` (e.g.
/// `SCH_3401176_13006` or `SCH_2700161_27000`).
pub(crate) fn extract_schema_at(slice: &[u8], start: usize) -> Option<(String, usize)> {
    let rest = slice.get(start..)?;
    if !rest.starts_with(PARASOLID_SCHEMA_PREFIX) {
        return None;
    }
    if start
        .checked_sub(1)
        .and_then(|idx| slice.get(idx))
        .is_some_and(u8::is_ascii_alphanumeric)
    {
        return None;
    }
    let mut len = PARASOLID_SCHEMA_PREFIX.len();
    let max_len = rest.len().min(MAX_PARASOLID_SCHEMA_LEN);
    while len < max_len {
        let b = rest[len];
        if b.is_ascii_alphanumeric() || b == b'_' {
            let Some(next) = len.checked_add(1) else {
                break;
            };
            len = next;
        } else {
            break;
        }
    }
    if len < 9 {
        return None;
    }
    let token = std::str::from_utf8(&rest[..len]).ok()?;
    let suffix = token.strip_prefix("SCH_")?;
    let mut parts = suffix.split('_');
    let first = parts.next()?;
    let second = parts.next()?;
    let has_digits =
        first.bytes().any(|b| b.is_ascii_digit()) && second.bytes().any(|b| b.is_ascii_digit());
    if !has_digits || first.is_empty() || second.is_empty() {
        return None;
    }
    Some((token.to_owned(), len))
}

/// Checks whether a standalone input opens directly as a raw Parasolid file
/// (`.x_t` / `.x_b`) so `TopSolidCodec` never claims raw Parasolid transmits.
pub(crate) fn looks_like_raw_parasolid(bytes: &[u8]) -> bool {
    if bytes.starts_with(PARASOLID_TEXT_BANNER_PREFIX) {
        return true;
    }
    if bytes.len() >= 16
        && (bytes.starts_with(PARASOLID_BINARY_MAGIC_NEUTRAL)
            || bytes.starts_with(PARASOLID_BINARY_MAGIC_BE))
    {
        let cap = bytes.len().min(MAX_PARASOLID_HEADER_LOOKAHEAD);
        return bytes::contains(&bytes[..cap], PARASOLID_TRANSMIT_MARKER)
            || find_first_schema(&bytes[..cap]).is_some();
    }
    false
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::WorkBudget;

    use super::{scan_carrier, ParasolidPayloadKind, ParasolidScanReport};

    #[test]
    fn locates_ascii_binary_and_schema_parasolid_boundaries() {
        let mut buf = b"TopSolid binary preamble\0".to_vec();
        let text_offset = buf.len();
        let text_payload = b"**ABCDEFGHIJKLMNOPQRSTUVWXYZ**\n**FILE\n**PART1;MC=TopSolid;SCH=SCH_3401176_13006;\n**END_OF_HEADER**\nbody-data\n**END_OF_DATA**\n";
        buf.extend_from_slice(text_payload);
        buf.extend_from_slice(b"\0\0\0\0");
        let bin_offset = buf.len();
        let bin_payload =
            b"PS\x00\x00\x00\x2a: TRANSMIT FILE (partition) created by TopSolid\x00\x00\x11SCH_3500100_35000\x00payload";
        buf.extend_from_slice(bin_payload);

        let budget = WorkBudget::new(10_000);
        let mut report = ParasolidScanReport::default();
        scan_carrier("stream", &buf, 0, &budget, &mut report);

        assert!(!report.capped);
        assert_eq!(report.payloads.len(), 2);

        assert_eq!(report.payloads[0].kind, ParasolidPayloadKind::TextTransmit);
        assert_eq!(report.payloads[0].offset, text_offset);
        assert_eq!(report.payloads[0].size, text_payload.len());
        assert_eq!(
            report.payloads[0].schema.as_deref(),
            Some("SCH_3401176_13006")
        );

        assert_eq!(
            report.payloads[1].kind,
            ParasolidPayloadKind::BinaryTransmit
        );
        assert_eq!(report.payloads[1].offset, bin_offset);
        assert_eq!(report.payloads[1].size, bin_payload.len());
        assert_eq!(
            report.payloads[1].schema.as_deref(),
            Some("SCH_3500100_35000")
        );
    }

    #[test]
    fn detects_standalone_schema_marker_and_respects_work_budget() {
        let buf = b"prefix\0SCH_2700161_27000\0tail";
        let budget = WorkBudget::new(1_000);
        let mut report = ParasolidScanReport::default();
        scan_carrier("TopSolidBrep", buf, 100, &budget, &mut report);

        assert_eq!(report.payloads.len(), 1);
        assert_eq!(report.payloads[0].kind, ParasolidPayloadKind::SchemaMarker);
        assert_eq!(report.payloads[0].offset, 107);
        assert_eq!(report.payloads[0].size, "SCH_2700161_27000".len());
        assert_eq!(
            report.payloads[0].schema.as_deref(),
            Some("SCH_2700161_27000")
        );

        let tiny = WorkBudget::new(0);
        let mut capped = ParasolidScanReport::default();
        scan_carrier("TopSolidBrep", buf, 0, &tiny, &mut capped);
        assert!(capped.capped);
        assert!(capped.payloads.is_empty());
    }
}
