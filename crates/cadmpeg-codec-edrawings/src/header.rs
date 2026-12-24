// SPDX-License-Identifier: Apache-2.0
//! Reader for the leading `[` `0xBE` application block of an eDrawings HSF
//! model stream (docs/formats/edrawings.md section 3.4).
//!
//! Layout of the block payload after `[` and the `u32` LE declared length:
//! - tag byte `0xbe`;
//! - four `pstr` values: writer release, build string, and two auxiliary
//!   strings (empty in `SolidWorks` exports, `<none>` in add-in exports);
//! - `flag_0` (`u8`, 0 or 1), 16 `f32` LE (64 bytes), and the revision `u32` LE;
//! - for revisions 44 and later: `flag_1` (`u8`, 0 or 1), 16 opaque bytes,
//!   include path (`pstr`), two opaque `pstr` blobs (16 or 24 bytes, then 16
//!   bytes), the active configuration (`pstr`), two flag bytes, the
//!   semicolon-terminated revision history (`pstr`), one flag byte, a third
//!   opaque `pstr` blob (16 or 24 bytes), and a 48-byte tail (with 8 finite
//!   `f32` values at tail offsets `12..44`);
//! - closing `]`.
//!
//! Revisions below 44 have no verified tail layout (open item EDR-11). Their
//! writer, build, and revision fields are kept when readable, and the block is
//! framed with the general bracket rule (`declared_length` bytes then `]`).
//! When a field check fails (unexpected flag, blob size, non-finite float, or
//! revision history mismatch), the header metadata is dropped without losing
//! the stream.

use cadmpeg_core::decode::View;
use cadmpeg_core::text::attribute_text_checked;

/// Opcode that opens the application block.
const BLOCK_OPEN: u8 = b'[';
/// Byte that closes the application block.
const BLOCK_CLOSE: u8 = b']';
/// Private tag byte identifying an eDrawings application block.
const APP_TAG: u8 = 0xbe;
/// Size of the `[` opcode plus the `u32` declared length.
const BLOCK_PREFIX_BYTES: usize = 5;
/// Upper bound accepted for the declared block length.
// resource-cap: MAX_DECLARED_LEN = 2
const MAX_DECLARED_LEN: u32 = 4090;
/// Size of the 4x4 float matrix inside the application block.
const MATRIX_BYTES: usize = 64;
/// Size of the opaque word block after `flag_1`.
const OPAQUE_WORDS_BYTES: usize = 16;
/// Size of the two flag bytes before the revision history string.
const HISTORY_FLAG_BYTES: usize = 2;
/// Lowest revision with the verified 48-byte tail layout.
const MIN_TAIL_REVISION: u32 = 44;
/// Size of the fixed tail in revisions 44 and later.
const REVISION_TAIL_BYTES: usize = 48;
/// Maximum shortfall allowed between the declared length and the closing `]`.
// resource-cap: MAX_DECLARED_SHORTFALL = 2
const MAX_DECLARED_SHORTFALL: usize = 3;
/// Placeholder emitted by add-in writers for an unset text field.
const UNSET_TEXT: &str = "<none>";

/// Metadata extracted from the leading application block of the model stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ApplicationHeader {
    /// Writer release string (for example `2020-01.00`), when stated.
    pub(crate) writer: Option<String>,
    /// Writer build string (for example `SWeModels-28.2.0.0064-2020062`), when stated.
    pub(crate) build: Option<String>,
    /// Integer revision carried in the block.
    pub(crate) revision: u32,
    /// Active configuration name, when stated.
    pub(crate) configuration: Option<String>,
}

/// A parsed leading `[` application block and its framing span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedHeader<'a> {
    /// Extracted metadata, or `None` when the block is not a verified `0xbe`
    /// application header or failed a field check.
    pub(crate) header: Option<ApplicationHeader>,
    /// Integer revision carried in the block (`0` when not read).
    pub(crate) revision: u32,
    pub(crate) include_path: &'a [u8],
    pub(crate) declared_length: u32,
    pub(crate) payload: &'a [u8],
    /// Total bytes consumed from `[` through the closing `]`, inclusive.
    pub(crate) consumed: usize,
    /// True when a header text field fell back from invalid UTF-8 to Latin-1.
    pub(crate) encoding_assumed: bool,
    /// Number of control characters stripped from header text fields.
    pub(crate) removed_control_chars: usize,
    /// True when a revision `>= 44` block fell back after tail framing failed
    /// and kept only writer, build, and revision metadata.
    pub(crate) tail_unverified: bool,
}

/// Why the leading `[` application block could not be framed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeaderError {
    Undecoded {
        flag: u32,
        reason: &'static str,
    },
    Malformed {
        flag: Option<u32>,
        reason: &'static str,
    },
}

fn malformed(reason: &'static str) -> HeaderError {
    HeaderError::Malformed { flag: None, reason }
}

fn malformed_flag(flag: u32, reason: &'static str) -> HeaderError {
    HeaderError::Malformed {
        flag: Some(flag),
        reason,
    }
}

fn undecoded_flag(flag: u32, reason: &'static str) -> HeaderError {
    HeaderError::Undecoded { flag, reason }
}

/// Parses the leading `[` application block at the front of `stream`.
pub(crate) fn parse(stream: View<'_>) -> Result<ParsedHeader<'_>, HeaderError> {
    let mut cursor = stream;
    let open = cursor
        .req_u8()
        .map_err(|_| malformed("user data header is truncated"))?;
    if open != BLOCK_OPEN {
        return Err(malformed("user data header is missing opening bracket"));
    }
    let declared_length = cursor
        .req_u32_le()
        .map_err(|_| malformed("user data header length is truncated"))?;
    if declared_length > MAX_DECLARED_LEN {
        return Err(undecoded_flag(
            declared_length,
            "user data header length exceeds cap",
        ));
    }
    let marker = cursor
        .req_u8()
        .map_err(|_| malformed("user data header marker is truncated"))?;
    if marker != APP_TAG {
        return frame_general_bracket(stream, declared_length, None, 0, false, 0, false)
            .map_err(|_| undecoded_flag(u32::from(marker), "unsupported user data header marker"));
    }
    let mut valid = true;
    let Ok(writer_raw) = read_pstr(&mut cursor) else {
        return frame_general_bracket(stream, declared_length, None, 0, false, 0, false);
    };
    let Ok(build_raw) = read_pstr(&mut cursor) else {
        return frame_general_bracket(stream, declared_length, None, 0, false, 0, false);
    };
    if read_pstr(&mut cursor).is_err() || read_pstr(&mut cursor).is_err() {
        return frame_general_bracket(stream, declared_length, None, 0, false, 0, false);
    }
    let Ok(flag_0) = cursor.req_u8() else {
        return frame_general_bracket(stream, declared_length, None, 0, false, 0, false);
    };
    if flag_0 > 1 {
        valid = false;
    }
    let Ok(matrix) = cursor.req_take(MATRIX_BYTES) else {
        return frame_general_bracket(stream, declared_length, None, 0, false, 0, false);
    };
    if !all_finite_f32(matrix) {
        valid = false;
    }
    let Ok(revision) = cursor.req_u32_le() else {
        return frame_general_bracket(stream, declared_length, None, 0, false, 0, false);
    };
    let (writer, w_assumed, w_removed) = decode_field(writer_raw);
    let (build, b_assumed, b_removed) = decode_field(build_raw);
    let encoding_assumed = valid && (w_assumed || b_assumed);
    let removed_control_chars = if valid { w_removed + b_removed } else { 0 };
    let partial = valid.then(|| ApplicationHeader {
        writer: writer.clone(),
        build: build.clone(),
        revision,
        configuration: None,
    });
    if revision < MIN_TAIL_REVISION {
        return frame_general_bracket(
            stream,
            declared_length,
            partial,
            revision,
            encoding_assumed,
            removed_control_chars,
            false,
        );
    }
    match parse_tail(
        stream,
        cursor,
        declared_length,
        revision,
        writer,
        build,
        valid,
    ) {
        Ok(mut parsed) => {
            if parsed.header.is_some() {
                parsed.encoding_assumed |= encoding_assumed;
                parsed.removed_control_chars += removed_control_chars;
            }
            Ok(parsed)
        }
        Err(()) => frame_general_bracket(
            stream,
            declared_length,
            partial,
            revision,
            encoding_assumed,
            removed_control_chars,
            valid,
        ),
    }
}

/// Parses the revision-44+ fields through the closing `]`. Any unexpected flag,
/// blob size, non-finite float, or history mismatch drops header metadata
/// while still framing the block if its closing `]` matches.
fn parse_tail<'a>(
    stream: View<'a>,
    mut cursor: View<'a>,
    declared_length: u32,
    revision: u32,
    writer: Option<String>,
    build: Option<String>,
    mut valid: bool,
) -> Result<ParsedHeader<'a>, ()> {
    let flag_1 = cursor.req_u8().map_err(|_| ())?;
    if flag_1 > 1 {
        valid = false;
    }
    cursor.req_take(OPAQUE_WORDS_BYTES).map_err(|_| ())?;
    let include_path = read_pstr(&mut cursor).map_err(|_| ())?;
    let blob_0 = read_pstr(&mut cursor).map_err(|_| ())?;
    if !matches!(blob_0.len(), 16 | 24) {
        valid = false;
    }
    let blob_1 = read_pstr(&mut cursor).map_err(|_| ())?;
    if blob_1.len() != 16 {
        valid = false;
    }
    let config_raw = read_pstr(&mut cursor).map_err(|_| ())?;
    cursor.req_take(HISTORY_FLAG_BYTES).map_err(|_| ())?;
    let history = read_pstr(&mut cursor).map_err(|_| ())?;
    if !revision_history_matches(history, revision) {
        valid = false;
    }
    cursor.req_u8().map_err(|_| ())?;
    let blob_2 = read_pstr(&mut cursor).map_err(|_| ())?;
    if !matches!(blob_2.len(), 16 | 24) {
        valid = false;
    }
    let tail = cursor.req_take(REVISION_TAIL_BYTES).map_err(|_| ())?;
    let floats = tail.get(12..44).ok_or(())?;
    if !all_finite_f32(floats) {
        valid = false;
    }
    let payload_end = cursor.read_len();
    if cursor.req_u8().map_err(|_| ())? != BLOCK_CLOSE {
        return Err(());
    }
    let payload = stream
        .unread()
        .get(BLOCK_PREFIX_BYTES..payload_end)
        .ok_or(())?;
    let (configuration, c_assumed, c_removed) = decode_field(config_raw);
    Ok(ParsedHeader {
        header: valid.then_some(ApplicationHeader {
            writer,
            build,
            revision,
            configuration,
        }),
        revision,
        include_path: if valid { include_path } else { &[] },
        declared_length,
        payload,
        consumed: cursor.read_len(),
        encoding_assumed: valid && c_assumed,
        removed_control_chars: if valid { c_removed } else { 0 },
        tail_unverified: false,
    })
}

/// Frames an application block using the general bracket rule
/// (`declared_length` plus 0 to 3 payload bytes followed by `]` and a known
/// HSF opcode, or exact end of stream when the shortfall is zero), keeping
/// `header` when its fields were readable.
fn frame_general_bracket(
    stream: View<'_>,
    declared_length: u32,
    header: Option<ApplicationHeader>,
    revision: u32,
    encoding_assumed: bool,
    removed_control_chars: usize,
    tail_unverified: bool,
) -> Result<ParsedHeader<'_>, HeaderError> {
    let payload_len = usize::try_from(declared_length)
        .map_err(|_| malformed_flag(declared_length, "user data header length overflows"))?;
    let base_end = BLOCK_PREFIX_BYTES
        .checked_add(payload_len)
        .ok_or_else(|| malformed_flag(declared_length, "user data header length overflows"))?;
    let bytes = stream.unread();
    let mut payload_end = None;
    for delta in 0..=MAX_DECLARED_SHORTFALL {
        let Some(end) = base_end.checked_add(delta) else {
            break;
        };
        if bytes.get(end) != Some(&BLOCK_CLOSE) {
            continue;
        }
        let next = bytes.get(end + 1).copied();
        let valid_follower = match next {
            Some(opcode) => crate::hsf::is_known_opcode(opcode),
            None => delta == 0,
        };
        if valid_follower {
            payload_end = Some(end);
            break;
        }
    }
    let Some(payload_end) = payload_end else {
        return Err(undecoded_flag(
            revision,
            "unsupported user data header revision",
        ));
    };
    let consumed = payload_end
        .checked_add(1)
        .ok_or_else(|| malformed_flag(declared_length, "user data header length overflows"))?;
    let payload = bytes
        .get(BLOCK_PREFIX_BYTES..payload_end)
        .ok_or_else(|| malformed("user data header payload lies outside the stream"))?;
    Ok(ParsedHeader {
        header,
        revision,
        include_path: &[],
        declared_length,
        payload,
        consumed,
        encoding_assumed,
        removed_control_chars,
        tail_unverified,
    })
}

fn read_pstr<'a>(cursor: &mut View<'a>) -> Result<&'a [u8], HeaderError> {
    let len = usize::from(
        cursor
            .req_u8()
            .map_err(|_| malformed("user data header string length is truncated"))?,
    );
    cursor
        .req_take(len)
        .map_err(|_| malformed("user data header string is truncated"))
}

fn all_finite_f32(bytes: &[u8]) -> bool {
    if !bytes.len().is_multiple_of(4) {
        return false;
    }
    (0..bytes.len())
        .step_by(4)
        .all(|offset| View::f32_le_at(bytes, offset).is_some_and(f32::is_finite))
}

fn revision_history_matches(text: &[u8], revision: u32) -> bool {
    let text = text.strip_prefix(UNSET_TEXT.as_bytes()).unwrap_or(text);
    let Some(body) = text.strip_suffix(b";") else {
        return false;
    };
    if body.is_empty() || body.len() > 128 {
        return false;
    }
    let mut last = None;
    for part in body.split(|&byte| byte == b';') {
        if part.is_empty() || part.len() > 10 || !part.iter().all(u8::is_ascii_digit) {
            return false;
        }
        last = std::str::from_utf8(part)
            .ok()
            .and_then(|digits| digits.parse::<u32>().ok());
        if last.is_none() {
            return false;
        }
    }
    last == Some(revision)
}

fn decode_field(bytes: &[u8]) -> (Option<String>, bool, usize) {
    if bytes.is_empty() || bytes == UNSET_TEXT.as_bytes() {
        return (None, false, 0);
    }
    let (raw, assumed) = match std::str::from_utf8(bytes) {
        Ok(text) => (text.to_owned(), false),
        Err(_) => (bytes.iter().map(|&byte| char::from(byte)).collect(), true),
    };
    let (cleaned, removed) = attribute_text_checked(&raw);
    let removed_count = if removed {
        raw.chars().filter(|c| c.is_control()).count()
    } else {
        0
    };
    (
        cleaned.filter(|text| text != UNSET_TEXT),
        assumed,
        removed_count,
    )
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;

    use super::{parse, ApplicationHeader, HeaderError};

    fn push_pstr(out: &mut Vec<u8>, bytes: &[u8]) {
        out.push(u8::try_from(bytes.len()).unwrap());
        out.extend_from_slice(bytes);
    }

    struct BlockSpec<'a> {
        writer: &'a [u8],
        build: &'a [u8],
        aux: &'a [u8],
        flag_0: u8,
        revision: u32,
        include_path: &'a [u8],
        blob_0_len: usize,
        blob_2_len: usize,
        config: &'a [u8],
        history: &'a [u8],
        declared_delta: i32,
    }

    fn build_block(spec: &BlockSpec<'_>) -> Vec<u8> {
        let mut payload = vec![0xbe];
        push_pstr(&mut payload, spec.writer);
        push_pstr(&mut payload, spec.build);
        push_pstr(&mut payload, spec.aux);
        push_pstr(&mut payload, spec.aux);
        payload.push(spec.flag_0);
        payload.extend_from_slice(&[0_u8; 64]);
        payload.extend_from_slice(&spec.revision.to_le_bytes());
        payload.push(1);
        payload.extend_from_slice(&[0_u8; 16]);
        push_pstr(&mut payload, spec.include_path);
        push_pstr(&mut payload, &vec![0x11_u8; spec.blob_0_len]);
        push_pstr(&mut payload, &[0x22_u8; 16]);
        push_pstr(&mut payload, spec.config);
        payload.extend_from_slice(&[1, 0]);
        push_pstr(&mut payload, spec.history);
        payload.push(0);
        push_pstr(&mut payload, &vec![0x33_u8; spec.blob_2_len]);
        payload.extend(std::iter::repeat_n(0_u8, 48));
        let len = i32::try_from(payload.len()).unwrap() + spec.declared_delta;
        let declared = u32::try_from(len).unwrap();
        let mut out = vec![b'['];
        out.extend_from_slice(&declared.to_le_bytes());
        out.extend_from_slice(&payload);
        out.push(b']');
        out
    }

    #[test]
    fn reads_empty_include_header_block() {
        let block = build_block(&BlockSpec {
            writer: b"2026-01.00",
            build: b"SWeModels-34.1.0.0001-2026001",
            aux: b"",
            flag_0: 1,
            revision: 51,
            include_path: b"",
            blob_0_len: 16,
            blob_2_len: 24,
            config: b"Config-0",
            history: b"46;50;51;",
            declared_delta: -2,
        });
        let parsed = parse(View::over_retained(&block)).unwrap();
        assert_eq!(
            parsed.header,
            Some(ApplicationHeader {
                writer: Some("2026-01.00".to_owned()),
                build: Some("SWeModels-34.1.0.0001-2026001".to_owned()),
                revision: 51,
                configuration: Some("Config-0".to_owned()),
            })
        );
        assert_eq!(parsed.include_path, b"");
        assert_eq!(parsed.consumed, block.len());
    }

    #[test]
    fn reads_unset_writer_and_ignores_declared_length_deficit() {
        let block = build_block(&BlockSpec {
            writer: b"<none>",
            build: b"Synthetic Importer (1.0)",
            aux: b"<none>",
            flag_0: 0,
            revision: 51,
            include_path: b"/include library/model_0_include",
            blob_0_len: 24,
            blob_2_len: 24,
            config: b"",
            history: b"<none>51;",
            declared_delta: -1,
        });
        let parsed = parse(View::over_retained(&block)).unwrap();
        assert_eq!(
            parsed.header,
            Some(ApplicationHeader {
                writer: None,
                build: Some("Synthetic Importer (1.0)".to_owned()),
                revision: 51,
                configuration: None,
            })
        );
        assert_eq!(parsed.include_path, b"/include library/model_0_include");
        assert_eq!(parsed.consumed, block.len());

        let flagged = build_block(&BlockSpec {
            writer: b"2020-01.00",
            build: b"SWeModels-28.0.0.0001-2020001",
            aux: b"",
            flag_0: 1,
            revision: 45,
            include_path: b"/include library/model_0_include",
            blob_0_len: 16,
            blob_2_len: 24,
            config: b"Default",
            history: b"45;",
            declared_delta: -4,
        });
        let parsed_flagged = parse(View::over_retained(&flagged)).unwrap();
        assert_eq!(parsed_flagged.revision, 45);
        assert_eq!(parsed_flagged.consumed, flagged.len());
    }

    #[test]
    fn falls_back_to_general_bracket_rule_for_unverified_revision() {
        let mut payload = vec![0xbe];
        push_pstr(&mut payload, b"2010-01.00");
        push_pstr(&mut payload, b"SWeModels-18.0");
        push_pstr(&mut payload, b"");
        push_pstr(&mut payload, b"");
        payload.push(0);
        payload.extend_from_slice(&[0_u8; 64]);
        payload.extend_from_slice(&26_u32.to_le_bytes());
        payload.extend_from_slice(&[0_u8; 12]);
        let declared = u32::try_from(payload.len()).unwrap();
        let mut block = vec![b'['];
        block.extend_from_slice(&declared.to_le_bytes());
        block.extend_from_slice(&payload);
        block.push(b']');

        let parsed = parse(View::over_retained(&block)).unwrap();
        assert_eq!(
            parsed.header,
            Some(ApplicationHeader {
                writer: Some("2010-01.00".to_owned()),
                build: Some("SWeModels-18.0".to_owned()),
                revision: 26,
                configuration: None,
            })
        );
        assert_eq!(parsed.consumed, block.len());

        let mut broken = block;
        *broken.last_mut().unwrap() = b'x';
        assert!(matches!(
            parse(View::over_retained(&broken)),
            Err(HeaderError::Undecoded { flag: 26, .. })
        ));
    }

    #[test]
    fn field_mismatch_drops_header_metadata_without_losing_stream() {
        let bad_rev_history = build_block(&BlockSpec {
            writer: b"2026-01.00",
            build: b"SWeModels-34.1",
            aux: b"",
            flag_0: 1,
            revision: 51,
            include_path: b"",
            blob_0_len: 16,
            blob_2_len: 24,
            config: b"Config-0",
            history: b"50;",
            declared_delta: -2,
        });
        let parsed = parse(View::over_retained(&bad_rev_history)).unwrap();
        assert!(parsed.header.is_none());
        assert_eq!(parsed.consumed, bad_rev_history.len());

        let bad_blob = build_block(&BlockSpec {
            writer: b"2026-01.00",
            build: b"SWeModels-34.1",
            aux: b"",
            flag_0: 0,
            revision: 52,
            include_path: b"",
            blob_0_len: 20,
            blob_2_len: 12,
            config: b"Config-0",
            history: b"52;",
            declared_delta: -2,
        });
        let parsed_blob = parse(View::over_retained(&bad_blob)).unwrap();
        assert!(parsed_blob.header.is_none());
        assert_eq!(parsed_blob.consumed, bad_blob.len());

        // Non-0xbe block framed by general bracket rule succeeds with no header.
        let other = parse(View::over_retained(b"[\x03\x00\x00\x00\x00\x00\x00]")).unwrap();
        assert!(other.header.is_none());
        assert_eq!(other.consumed, 9);

        assert!(parse(View::over_retained(b"")).is_err());
        let mut truncated = bad_rev_history;
        truncated.truncate(20);
        assert!(parse(View::over_retained(&truncated)).is_err());
    }

    #[test]
    fn frames_new_revision_changed_layout_with_short_declared_length() {
        let mut payload = vec![0xbe];
        push_pstr(&mut payload, b"2030-01.00");
        push_pstr(&mut payload, b"SWeModels-40.0");
        push_pstr(&mut payload, b"");
        push_pstr(&mut payload, b"");
        payload.push(0);
        payload.extend_from_slice(&[0_u8; 64]);
        payload.extend_from_slice(&99_u32.to_le_bytes());
        // Changed layout: shorter tail that fails `parse_tail`.
        payload.extend_from_slice(&[0xaa_u8; 10]);
        let declared = u32::try_from(payload.len() - 2).unwrap();
        let mut stream = vec![b'['];
        stream.extend_from_slice(&declared.to_le_bytes());
        stream.extend_from_slice(&payload);
        stream.push(b']');
        let header_end = stream.len();
        stream.push(b';');

        let parsed = parse(View::over_retained(&stream)).unwrap();
        assert_eq!(parsed.revision, 99);
        assert_eq!(parsed.consumed, header_end);
        assert!(parsed.tail_unverified);
        assert!(!parsed.encoding_assumed);
        assert_eq!(parsed.removed_control_chars, 0);
        assert_eq!(
            parsed.header,
            Some(ApplicationHeader {
                writer: Some("2030-01.00".to_owned()),
                build: Some("SWeModels-40.0".to_owned()),
                revision: 99,
                configuration: None,
            })
        );

        // Non-UTF-8 writer bytes and control characters set loss flags.
        let mut latin = build_block(&BlockSpec {
            writer: b"2026-\xe9\x07.00",
            build: b"SWeModels-34.1",
            aux: b"",
            flag_0: 0,
            revision: 51,
            include_path: b"",
            blob_0_len: 16,
            blob_2_len: 16,
            config: b"Config-0",
            history: b"51;",
            declared_delta: -2,
        });
        latin.push(b';');
        let parsed_latin = parse(View::over_retained(&latin)).unwrap();
        assert!(parsed_latin.encoding_assumed);
        assert_eq!(parsed_latin.removed_control_chars, 1);
        assert!(!parsed_latin.tail_unverified);

        // A bracket at a positive delta followed by an unknown opcode is rejected.
        let mut bad_follower = stream;
        *bad_follower.last_mut().unwrap() = 0x99;
        assert!(matches!(
            parse(View::over_retained(&bad_follower)),
            Err(HeaderError::Undecoded { flag: 99, .. })
        ));
    }
}
