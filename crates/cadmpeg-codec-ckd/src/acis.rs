// SPDX-License-Identifier: Apache-2.0
//! Bounded embedded ACIS/ASM binary and text segment probing for `.ckd` files.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]
//! Bounded embedded ACIS SAT/SAB segment probing under `WorkBudget`.
//!
//! Recognizes embedded Spatial ACIS / Autodesk ASM binary (`ACIS BinaryFile`,
//! `ASM BinaryFile`) and text SAT headers inside `KeyCreator` / CADKEY streams
//! and records each segment's containing stream, byte offset, byte size,
//! framing kind, and declared save-format version without performing full
//! B-rep lowering.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{View, WorkBudget};

const ACIS_BINARY_MAGIC: &[u8] = b"ACIS BinaryFile";
const ASM_BINARY_MAGIC: &[u8] = b"ASM BinaryFile";
const END_OF_ACIS_DATA: &[u8] = b"End-of-ACIS-data";
const END_OF_ASM_DATA: &[u8] = b"End-of-ASM-data";

// resource-cap: MAX_ACIS_SEGMENTS = 2
pub(crate) const MAX_ACIS_SEGMENTS: usize = 64;

// resource-cap: MAX_ACIS_SCAN_BYTES = 2
pub(crate) const MAX_ACIS_SCAN_BYTES: usize = 16 * 1024 * 1024;

// resource-cap: MAX_SAT_LINE_BYTES = 1
const MAX_SAT_LINE_BYTES: usize = 512;

/// Framing kind of a probed embedded ACIS/ASM segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AcisSegmentKind {
    AcisBinary,
    AsmBinary,
    AcisText,
}

impl AcisSegmentKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::AcisBinary => "sab",
            Self::AsmBinary => "asm-sab",
            Self::AcisText => "sat",
        }
    }
}

/// One embedded ACIS SAT/SAB segment located within a `KeyCreator` stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AcisSegment {
    pub(crate) stream: String,
    pub(crate) kind: AcisSegmentKind,
    pub(crate) offset: usize,
    pub(crate) size: usize,
    pub(crate) save_format_version: Option<u32>,
    pub(crate) units_per_mm: Option<String>,
    pub(crate) terminated: bool,
}

impl AcisSegment {
    /// Deterministic compact summary string (`<stream>@<offset>+<size>(<kind>[,v<ver>])`).
    pub(crate) fn compact_descriptor(&self) -> String {
        match self.save_format_version {
            Some(ver) => format!(
                "{}@{}+{}({},v{ver})",
                self.stream,
                self.offset,
                self.size,
                self.kind.as_str()
            ),
            None => format!(
                "{}@{}+{}({})",
                self.stream,
                self.offset,
                self.size,
                self.kind.as_str()
            ),
        }
    }
}

/// Probes `bytes` belonging to `stream_name` linearly under `work` for
/// embedded ACIS SAB (`ACIS BinaryFile` / `ASM BinaryFile`) and text SAT
/// segments. Returns `true` if scanning hit a work, byte, or segment cap.
pub(crate) fn probe_stream(
    stream_name: &str,
    bytes: &[u8],
    work: &WorkBudget,
    out: &mut Vec<AcisSegment>,
) -> bool {
    let mut capped = bytes.len() > MAX_ACIS_SCAN_BYTES;
    let scan_end = bytes.len().min(MAX_ACIS_SCAN_BYTES);
    let mut cursor = 0usize;

    while cursor < scan_end {
        if out.len() >= MAX_ACIS_SEGMENTS {
            capped = true;
            break;
        }
        if !work.charge() {
            capped = true;
            break;
        }

        let Some(remaining) = bytes.get(cursor..scan_end) else {
            break;
        };
        if remaining.starts_with(ACIS_BINARY_MAGIC) {
            if let Some((seg, consumed)) =
                probe_binary_segment(stream_name, remaining, cursor, AcisSegmentKind::AcisBinary)
            {
                out.push(seg);
                let step = consumed.max(ACIS_BINARY_MAGIC.len());
                if !work.charge_by(step.min(4096)) {
                    capped = true;
                    break;
                }
                let Some(next) = cursor.checked_add(step) else {
                    capped = true;
                    break;
                };
                cursor = next;
                continue;
            }
        } else if remaining.starts_with(ASM_BINARY_MAGIC) {
            if let Some((seg, consumed)) =
                probe_binary_segment(stream_name, remaining, cursor, AcisSegmentKind::AsmBinary)
            {
                out.push(seg);
                let step = consumed.max(ASM_BINARY_MAGIC.len());
                if !work.charge_by(step.min(4096)) {
                    capped = true;
                    break;
                }
                let Some(next) = cursor.checked_add(step) else {
                    capped = true;
                    break;
                };
                cursor = next;
                continue;
            }
        } else if is_sat_line_boundary(bytes, cursor)
            && remaining.first().is_some_and(u8::is_ascii_digit)
        {
            if let Some((seg, consumed)) = probe_text_segment(stream_name, remaining, cursor) {
                out.push(seg);
                let step = consumed.max(1);
                if !work.charge_by(step.min(4096)) {
                    capped = true;
                    break;
                }
                let Some(next) = cursor.checked_add(step) else {
                    capped = true;
                    break;
                };
                cursor = next;
                continue;
            }
        }

        let Some(next) = cursor.checked_add(1) else {
            break;
        };
        cursor = next;
    }

    capped
}

fn is_sat_line_boundary(bytes: &[u8], offset: usize) -> bool {
    match offset.checked_sub(1) {
        None => true,
        Some(prev) => matches!(bytes.get(prev), Some(b'\n' | b'\r' | 0)),
    }
}

fn probe_binary_segment(
    stream_name: &str,
    remaining: &[u8],
    offset: usize,
    kind: AcisSegmentKind,
) -> Option<(AcisSegment, usize)> {
    // Both `ACIS BinaryFile` (15 bytes) and `ASM BinaryFile\0` (15 bytes with
    // trailing NUL, or 14 bytes followed by NUL/header) are followed by four
    // u32_le header fields: save_format_version, num_records, num_entities, flags.
    let magic_len = match kind {
        AcisSegmentKind::AcisBinary => ACIS_BINARY_MAGIC.len(),
        AcisSegmentKind::AsmBinary => {
            if remaining.get(ASM_BINARY_MAGIC.len()) == Some(&0) {
                ASM_BINARY_MAGIC.len().checked_add(1)?
            } else {
                ASM_BINARY_MAGIC.len()
            }
        }
        AcisSegmentKind::AcisText => return None,
    };

    let version_offset = magic_len;
    let save_format_version =
        View::u32_le_at(remaining, version_offset).filter(|&v| (100..=100_000).contains(&v));

    // Locate the end of this binary segment: either an End-of-ACIS/ASM-data
    // terminator, or a subsequent ACIS/ASM header, or the end of the slice.
    let search_from = magic_len.min(remaining.len());
    let tail = remaining.get(search_from..).unwrap_or(&[]);
    let (end_rel, terminated) = if let Some(term_end) = find_terminator_end(tail) {
        let total = search_from.checked_add(term_end)?;
        (total, true)
    } else if let Some(next_magic) = find_next_binary_magic(tail) {
        let total = search_from.checked_add(next_magic)?;
        (total, false)
    } else {
        (remaining.len(), false)
    };

    let min_unterminated_len = magic_len.checked_add(16)?;
    if save_format_version.is_none() && !terminated && end_rel < min_unterminated_len {
        return None;
    }

    let seg = AcisSegment {
        stream: stream_name.to_owned(),
        kind,
        offset,
        size: end_rel,
        save_format_version,
        units_per_mm: None,
        terminated,
    };
    Some((seg, end_rel))
}

fn probe_text_segment(
    stream_name: &str,
    remaining: &[u8],
    offset: usize,
) -> Option<(AcisSegment, usize)> {
    // Line 1: `<save_format_version> <num_records> <num_entities> <flags>`
    let (line1, after1) = next_line(remaining)?;
    let save_format_version = parse_sat_header_line1(line1)?;

    // Line 2: `<len> <product_id> ...` (must begin with a positive ASCII integer length
    // followed by whitespace and printable text).
    let rest2 = remaining.get(after1..)?;
    let (line2, after2_rel) = next_line(rest2)?;
    if !is_sat_header_line2(line2) {
        return None;
    }
    let after2 = after1.checked_add(after2_rel)?;

    // Line 3: `<units_per_mm> <resabs> <resnor>`
    let rest3 = remaining.get(after2..)?;
    let (line3, after3_rel) = next_line(rest3)?;
    let units_per_mm = parse_sat_header_line3(line3)?;
    let after3 = after2.checked_add(after3_rel)?;

    // Determine segment extent: scan forward to `End-of-ACIS-data` / `End-of-ASM-data`
    // (including its trailing newline) or a NUL boundary / end of stream.
    let body = remaining.get(after3..).unwrap_or(&[]);
    let (size, terminated) = if let Some(term_end) = find_text_terminator_end(body) {
        let total = after3.checked_add(term_end)?;
        (total, true)
    } else if let Some(nul_pos) = body.iter().position(|&b| b == 0) {
        let total = after3.checked_add(nul_pos)?;
        (total, false)
    } else {
        (remaining.len(), false)
    };

    let seg = AcisSegment {
        stream: stream_name.to_owned(),
        kind: AcisSegmentKind::AcisText,
        offset,
        size,
        save_format_version: Some(save_format_version),
        units_per_mm: Some(units_per_mm),
        terminated,
    };
    Some((seg, size))
}

fn next_line(bytes: &[u8]) -> Option<(&str, usize)> {
    let limit = bytes.len().min(MAX_SAT_LINE_BYTES);
    let window = bytes.get(..limit)?;
    let nl = window.iter().position(|&b| b == b'\n')?;
    let line_end = match nl.checked_sub(1) {
        Some(prev) if window.get(prev) == Some(&b'\r') => prev,
        _ => nl,
    };
    let text = std::str::from_utf8(window.get(..line_end)?).ok()?;
    let after = nl.checked_add(1)?;
    Some((text, after))
}

fn parse_sat_header_line1(line: &str) -> Option<u32> {
    let mut fields = line.split_ascii_whitespace();
    let version = fields.next()?.parse::<u32>().ok()?;
    if !(100..=100_000).contains(&version) {
        return None;
    }
    if fields.next()?.parse::<u64>().is_err()
        || fields.next()?.parse::<u64>().is_err()
        || fields.next()?.parse::<u64>().is_err()
    {
        return None;
    }
    if fields.next().is_some() {
        return None;
    }
    Some(version)
}

fn is_sat_header_line2(line: &str) -> bool {
    let trimmed = line.trim_start();
    let mut parts = trimmed.split_ascii_whitespace();
    let Some(first) = parts.next() else {
        return false;
    };
    let Ok(len) = first.parse::<usize>() else {
        return false;
    };
    if len == 0 || len > 256 {
        return false;
    }
    parts.next().is_some()
}

fn parse_sat_header_line3(line: &str) -> Option<String> {
    let mut fields = line.split_ascii_whitespace();
    let units_token = fields.next()?;
    let units_val = units_token.parse::<f64>().ok()?;
    let resabs = fields.next()?.parse::<f64>().ok()?;
    let resnor = fields.next()?.parse::<f64>().ok()?;
    if fields.next().is_some() {
        return None;
    }
    if !(units_val.is_finite() && units_val > 0.0 && resabs.is_finite() && resnor.is_finite()) {
        return None;
    }
    Some(units_token.to_owned())
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn find_terminator_end(bytes: &[u8]) -> Option<usize> {
    let acis_pos =
        find_subslice(bytes, END_OF_ACIS_DATA).and_then(|p| p.checked_add(END_OF_ACIS_DATA.len()));
    let asm_pos =
        find_subslice(bytes, END_OF_ASM_DATA).and_then(|p| p.checked_add(END_OF_ASM_DATA.len()));
    match (acis_pos, asm_pos) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn find_text_terminator_end(bytes: &[u8]) -> Option<usize> {
    let pos = find_terminator_end(bytes)?;
    let mut end = pos;
    while let Some(&b) = bytes.get(end) {
        if !matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
            break;
        }
        let saw_nl = b == b'\n';
        end = end.checked_add(1)?;
        if saw_nl {
            break;
        }
    }
    Some(end)
}

fn find_next_binary_magic(bytes: &[u8]) -> Option<usize> {
    let acis = find_subslice(bytes, ACIS_BINARY_MAGIC);
    let asm = find_subslice(bytes, ASM_BINARY_MAGIC);
    match (acis, asm) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_embedded_sab_and_sat_segments() {
        let mut payload = b"HEADER\0\0".to_vec();
        let sab_offset = payload.len();
        payload.extend_from_slice(b"ACIS BinaryFile");
        for word in [21_800_u32, 0, 1, 0] {
            payload.extend_from_slice(&word.to_le_bytes());
        }
        payload.extend_from_slice(b"\x0d\x04body\x0e\x10End-of-ACIS-data");
        let sab_size = payload.len() - sab_offset;

        payload.extend_from_slice(b"\0\0");
        let sat_offset = payload.len();
        let sat_text = concat!(
            "700 0 1 0\n",
            "16 KeyCreator 2024 12 ACIS 2024.0 24 Mon Jan 01 00:00:00 2024\n",
            "25.4 1e-06 1e-10\n",
            "body $-1 -1 $-1 $-1 $-1 #\n",
            "End-of-ACIS-data\n",
        );
        payload.extend_from_slice(sat_text.as_bytes());
        let sat_size = sat_text.len();

        let work = WorkBudget::new(64 * 1024);
        let mut segments = Vec::new();
        let capped = probe_stream("KeyCreator/ACIS", &payload, &work, &mut segments);
        assert!(!capped);
        assert_eq!(segments.len(), 2);

        assert_eq!(segments[0].stream, "KeyCreator/ACIS");
        assert_eq!(segments[0].kind, AcisSegmentKind::AcisBinary);
        assert_eq!(segments[0].offset, sab_offset);
        assert_eq!(segments[0].size, sab_size);
        assert_eq!(segments[0].save_format_version, Some(21_800));
        assert!(segments[0].terminated);

        assert_eq!(segments[1].stream, "KeyCreator/ACIS");
        assert_eq!(segments[1].kind, AcisSegmentKind::AcisText);
        assert_eq!(segments[1].offset, sat_offset);
        assert_eq!(segments[1].size, sat_size);
        assert_eq!(segments[1].save_format_version, Some(700));
        assert_eq!(segments[1].units_per_mm.as_deref(), Some("25.4"));
        assert!(segments[1].terminated);
    }

    #[test]
    fn enforces_work_budget_cap() {
        let payload = vec![b'x'; 2048];
        let work = WorkBudget::new(16);
        let mut segments = Vec::new();
        let capped = probe_stream("ModelData", &payload, &work, &mut segments);
        assert!(capped);
        assert!(segments.is_empty());
    }
}
