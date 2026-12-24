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
//! When a tail field check fails (unexpected `flag_1`, blob size, non-finite
//! float, or revision history mismatch), writer, build, and revision are kept
//! with `tail_unverified` set so the caller charges `stream.trailing-bytes`.
//! When a prefix field check fails, the header metadata is dropped with
//! `tail_unverified` set.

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
    let (
        mut header,
        mut revision,
        mut encoding_assumed,
        mut removed_control_chars,
        mut tail_unverified,
    ) = (None, 0, false, 0, false);
    let (unframed_flag, unframed_reason);
    if marker == APP_TAG {
        let prefix = (|| {
            let mut prefix = cursor;
            let writer_raw = read_pstr(&mut prefix).ok()?;
            let build_raw = read_pstr(&mut prefix).ok()?;
            read_pstr(&mut prefix).ok()?;
            read_pstr(&mut prefix).ok()?;
            let flag_0 = prefix.req_u8().ok()?;
            let matrix = prefix.req_take(MATRIX_BYTES).ok()?;
            let rev = prefix.req_u32_le().ok()?;
            let valid = flag_0 <= 1 && all_finite_f32(matrix);
            Some((writer_raw, build_raw, rev, valid, prefix))
        })();
        if let Some((writer_raw, build_raw, rev, valid, tail_cursor)) = prefix {
            revision = rev;
            let (writer, w_assumed, w_removed) = decode_field(writer_raw);
            let (build, b_assumed, b_removed) = decode_field(build_raw);
            if valid {
                encoding_assumed = w_assumed || b_assumed;
                removed_control_chars = w_removed + b_removed;
                header = Some(ApplicationHeader {
                    writer: writer.clone(),
                    build: build.clone(),
                    revision,
                    configuration: None,
                });
            } else {
                tail_unverified = true;
            }
            if revision >= MIN_TAIL_REVISION {
                match parse_tail(
                    stream,
                    tail_cursor,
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
                        return Ok(parsed);
                    }
                    Err(()) => tail_unverified = true,
                }
            }
        } else {
            tail_unverified = true;
        }
        unframed_flag = revision;
        unframed_reason = "unsupported user data header revision";
    } else {
        unframed_flag = u32::from(marker);
        unframed_reason = "unsupported user data header marker";
    }
    let Some((payload, consumed)) = frame_general_bracket(stream, declared_length)? else {
        return Err(undecoded_flag(unframed_flag, unframed_reason));
    };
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

/// Parses the revision-44+ fields through the closing `]`. When a tail field
/// check fails while the prefix is valid, writer, build, and revision are kept
/// and `tail_unverified` is set. When `prefix_valid` is false, header metadata
/// is dropped and `tail_unverified` is set.
fn parse_tail<'a>(
    stream: View<'a>,
    mut cursor: View<'a>,
    declared_length: u32,
    revision: u32,
    writer: Option<String>,
    build: Option<String>,
    prefix_valid: bool,
) -> Result<ParsedHeader<'a>, ()> {
    let mut tail_valid = true;
    let flag_1 = cursor.req_u8().map_err(|_| ())?;
    if flag_1 > 1 {
        tail_valid = false;
    }
    cursor.req_take(OPAQUE_WORDS_BYTES).map_err(|_| ())?;
    let include_path = read_pstr(&mut cursor).map_err(|_| ())?;
    let blob_0 = read_pstr(&mut cursor).map_err(|_| ())?;
    if !matches!(blob_0.len(), 16 | 24) {
        tail_valid = false;
    }
    let blob_1 = read_pstr(&mut cursor).map_err(|_| ())?;
    if blob_1.len() != 16 {
        tail_valid = false;
    }
    let config_raw = read_pstr(&mut cursor).map_err(|_| ())?;
    cursor.req_take(HISTORY_FLAG_BYTES).map_err(|_| ())?;
    let history = read_pstr(&mut cursor).map_err(|_| ())?;
    if !revision_history_matches(history, revision) {
        tail_valid = false;
    }
    cursor.req_u8().map_err(|_| ())?;
    let blob_2 = read_pstr(&mut cursor).map_err(|_| ())?;
    if !matches!(blob_2.len(), 16 | 24) {
        tail_valid = false;
    }
    let tail = cursor.req_take(REVISION_TAIL_BYTES).map_err(|_| ())?;
    let floats = tail.get(12..44).ok_or(())?;
    if !all_finite_f32(floats) {
        tail_valid = false;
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
    let keep_all = prefix_valid && tail_valid;
    Ok(ParsedHeader {
        header: prefix_valid.then_some(ApplicationHeader {
            writer,
            build,
            revision,
            configuration: if keep_all { configuration } else { None },
        }),
        revision,
        include_path: if keep_all { include_path } else { &[] },
        declared_length,
        payload,
        consumed: cursor.read_len(),
        encoding_assumed: keep_all && c_assumed,
        removed_control_chars: if keep_all { c_removed } else { 0 },
        tail_unverified: !keep_all,
    })
}

/// Frames an application block using the general bracket rule
/// (`declared_length` plus 0 to 3 payload bytes followed by `]` and a known
/// HSF opcode, or exact end of stream when the shortfall is zero), returning
/// `(payload, consumed)` or `Ok(None)` when no closing `]` matches.
fn frame_general_bracket(
    stream: View<'_>,
    declared_length: u32,
) -> Result<Option<(&[u8], usize)>, HeaderError> {
    let payload_len = usize::try_from(declared_length)
        .map_err(|_| malformed_flag(declared_length, "user data header length overflows"))?;
    let base_end = BLOCK_PREFIX_BYTES
        .checked_add(payload_len)
        .ok_or_else(|| malformed_flag(declared_length, "user data header length overflows"))?;
    let bytes = stream.unread();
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
            let consumed = end.checked_add(1).ok_or_else(|| {
                malformed_flag(declared_length, "user data header length overflows")
            })?;
            let payload = bytes
                .get(BLOCK_PREFIX_BYTES..end)
                .ok_or_else(|| malformed("user data header payload lies outside the stream"))?;
            return Ok(Some((payload, consumed)));
        }
    }
    Ok(None)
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
        matrix_nan: bool,
        revision: u32,
        flag_1: u8,
        include_path: &'a [u8],
        blob_0_len: usize,
        blob_1_len: usize,
        blob_2_len: usize,
        config: &'a [u8],
        history: &'a [u8],
        tail_nan: bool,
        declared_delta: i32,
    }

    impl Default for BlockSpec<'_> {
        fn default() -> Self {
            Self {
                writer: b"2026-01.00",
                build: b"SWeModels-34.1",
                aux: b"",
                flag_0: 1,
                matrix_nan: false,
                revision: 51,
                flag_1: 1,
                include_path: b"/include library/model_0_include",
                blob_0_len: 16,
                blob_1_len: 16,
                blob_2_len: 24,
                config: b"Config-0",
                history: b"51;",
                tail_nan: false,
                declared_delta: -2,
            }
        }
    }

    fn build_block(spec: &BlockSpec<'_>) -> Vec<u8> {
        let mut payload = vec![0xbe];
        push_pstr(&mut payload, spec.writer);
        push_pstr(&mut payload, spec.build);
        push_pstr(&mut payload, spec.aux);
        push_pstr(&mut payload, spec.aux);
        payload.push(spec.flag_0);
        let mut matrix = [0_u8; 64];
        if spec.matrix_nan {
            matrix[0..4].copy_from_slice(&f32::NAN.to_le_bytes());
        }
        payload.extend_from_slice(&matrix);
        payload.extend_from_slice(&spec.revision.to_le_bytes());
        payload.push(spec.flag_1);
        payload.extend_from_slice(&[0_u8; 16]);
        push_pstr(&mut payload, spec.include_path);
        push_pstr(&mut payload, &vec![0x11_u8; spec.blob_0_len]);
        push_pstr(&mut payload, &vec![0x22_u8; spec.blob_1_len]);
        push_pstr(&mut payload, spec.config);
        payload.extend_from_slice(&[1, 0]);
        push_pstr(&mut payload, spec.history);
        payload.push(0);
        push_pstr(&mut payload, &vec![0x33_u8; spec.blob_2_len]);
        let mut tail = [0_u8; 48];
        if spec.tail_nan {
            tail[12..16].copy_from_slice(&f32::NAN.to_le_bytes());
        }
        payload.extend_from_slice(&tail);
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
            build: b"SWeModels-34.1.0.0001-2026001",
            include_path: b"",
            history: b"46;50;51;",
            ..BlockSpec::default()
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
            blob_0_len: 24,
            config: b"",
            history: b"<none>51;",
            declared_delta: -1,
            ..BlockSpec::default()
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
            revision: 45,
            config: b"Default",
            history: b"45;",
            declared_delta: -4,
            ..BlockSpec::default()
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
    fn field_mismatch_sets_tail_unverified_and_keeps_prefix_for_tail_failures() {
        let tail_cases = [
            (
                "flag_1",
                BlockSpec {
                    flag_1: 2,
                    ..BlockSpec::default()
                },
            ),
            (
                "blob_0",
                BlockSpec {
                    blob_0_len: 20,
                    ..BlockSpec::default()
                },
            ),
            (
                "blob_1",
                BlockSpec {
                    blob_1_len: 12,
                    ..BlockSpec::default()
                },
            ),
            (
                "history",
                BlockSpec {
                    history: b"50;",
                    ..BlockSpec::default()
                },
            ),
            (
                "blob_2",
                BlockSpec {
                    blob_2_len: 12,
                    ..BlockSpec::default()
                },
            ),
            (
                "tail_nan",
                BlockSpec {
                    tail_nan: true,
                    ..BlockSpec::default()
                },
            ),
        ];
        for (name, spec) in tail_cases {
            let block = build_block(&spec);
            let parsed = parse(View::over_retained(&block)).unwrap();
            assert!(parsed.tail_unverified, "{name} must set tail_unverified");
            assert_eq!(
                parsed.header,
                Some(ApplicationHeader {
                    writer: Some("2026-01.00".to_owned()),
                    build: Some("SWeModels-34.1".to_owned()),
                    revision: 51,
                    configuration: None,
                }),
                "{name} must keep writer, build, and revision"
            );
            assert_eq!(parsed.include_path, b"", "{name} must drop include_path");
            assert_eq!(parsed.consumed, block.len(), "{name} framing length");
        }

        // Dropped configuration encoding flags must not leak when tail fails,
        // while prefix encoding flags remain reported.
        let mixed = build_block(&BlockSpec {
            writer: b"2026-\xe9\x07.00",
            config: b"Cfg-\xe9\x08\x09",
            flag_1: 2,
            ..BlockSpec::default()
        });
        let parsed_mixed = parse(View::over_retained(&mixed)).unwrap();
        assert!(parsed_mixed.tail_unverified);
        assert!(parsed_mixed.encoding_assumed);
        assert_eq!(parsed_mixed.removed_control_chars, 1);

        // Prefix validation failures drop metadata and still set tail_unverified.
        for (name, spec) in [
            (
                "flag_0",
                BlockSpec {
                    flag_0: 2,
                    ..BlockSpec::default()
                },
            ),
            (
                "matrix_nan",
                BlockSpec {
                    matrix_nan: true,
                    ..BlockSpec::default()
                },
            ),
        ] {
            let block = build_block(&spec);
            let parsed = parse(View::over_retained(&block)).unwrap();
            assert!(parsed.tail_unverified, "{name} must set tail_unverified");
            assert!(parsed.header.is_none(), "{name} must drop header metadata");
            assert_eq!(parsed.include_path, b"", "{name} must drop include_path");
            assert_eq!(parsed.consumed, block.len(), "{name} framing length");
        }

        // Truncated 0xbe prefix framed by general bracket rule sets tail_unverified.
        let short_be = b"[\x03\x00\x00\x00\xbe\x05a]";
        let parsed_short = parse(View::over_retained(short_be)).unwrap();
        assert!(parsed_short.tail_unverified);
        assert!(parsed_short.header.is_none());
        assert_eq!(parsed_short.consumed, short_be.len());

        // Non-0xbe block framed by general bracket rule succeeds with no header or loss flag.
        let other = parse(View::over_retained(b"[\x03\x00\x00\x00\x00\x00\x00]")).unwrap();
        assert!(other.header.is_none());
        assert!(!other.tail_unverified);
        assert_eq!(other.consumed, 9);

        assert!(parse(View::over_retained(b"")).is_err());
        let mut truncated = build_block(&BlockSpec::default());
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
            flag_0: 0,
            include_path: b"",
            blob_2_len: 16,
            ..BlockSpec::default()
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
