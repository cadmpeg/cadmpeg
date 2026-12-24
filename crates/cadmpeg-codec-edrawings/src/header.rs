// SPDX-License-Identifier: Apache-2.0
//! Reader for the leading `[` `0xBE` application block of an eDrawings HSF
//! model stream (docs/formats/edrawings.md section 3.2).
//!
//! Layout of the block payload after `[` and the `u32` LE declared length:
//! - tag byte `0xbe`;
//! - four `pstr` values: writer release, build string, and two auxiliary
//!   strings (empty in `SolidWorks` exports, `<none>` in add-in exports);
//! - `flag_0` (`u8`, 0 or 1), 16 `f32` LE (64 bytes), and the revision `u32` LE;
//! - `flag_1` (`u8`, 0 or 1), 16 opaque bytes, include path (`pstr`),
//!   two opaque `pstr` blobs, the active configuration (`pstr`), two flag bytes,
//!   and the semicolon-terminated revision history (`pstr`);
//! - for revisions after 17, one flag byte, a third opaque `pstr` blob, and a
//!   fixed tail (4 bytes for revision 22, 12 bytes for revision 26, 48 bytes
//!   for revision 33 and later);
//! - closing `]`.

use cadmpeg_core::decode::View;
use cadmpeg_core::text::attribute_text_checked;

/// Opcode that opens the application block.
const BLOCK_OPEN: u8 = b'[';
/// Byte that closes the application block.
const BLOCK_CLOSE: u8 = b']';
/// Private tag byte identifying an eDrawings application block.
const APP_TAG: u8 = 0xbe;
/// Upper bound accepted for the declared block length.
// resource-cap: MAX_DECLARED_LEN = 2
const MAX_DECLARED_LEN: u32 = 4090;
/// Size of the 4x4 float matrix inside the application block.
const MATRIX_BYTES: usize = 64;
/// Size of the opaque word block after `flag_1`.
const OPAQUE_WORDS_BYTES: usize = 16;
/// Size of the two flag bytes before the revision history string.
const HISTORY_FLAG_BYTES: usize = 2;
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

/// Reads the leading `[` `0xBE` application block at the start of `stream`.
/// Returns `None` when the stream does not begin with a well-formed eDrawings
/// application block.
pub(crate) fn read(stream: View<'_>) -> Option<ApplicationHeader> {
    let mut cursor = stream;
    if cursor.req_u8().ok()? != BLOCK_OPEN {
        return None;
    }
    let declared_len = cursor.req_u32_le().ok()?;
    if declared_len > MAX_DECLARED_LEN {
        return None;
    }
    if cursor.req_u8().ok()? != APP_TAG {
        return None;
    }
    let writer_raw = read_pstr(&mut cursor)?;
    let build_raw = read_pstr(&mut cursor)?;
    let _aux_a = read_pstr(&mut cursor)?;
    let _aux_b = read_pstr(&mut cursor)?;
    let flag_0 = cursor.req_u8().ok()?;
    if flag_0 > 1 {
        return None;
    }
    let matrix = cursor.req_take(MATRIX_BYTES).ok()?;
    if !all_finite_f32(matrix) {
        return None;
    }
    let revision = cursor.req_u32_le().ok()?;
    let tail_layout = tail_bytes_for_revision(revision)?;
    let flag_1 = cursor.req_u8().ok()?;
    if flag_1 > 1 {
        return None;
    }
    cursor.req_take(OPAQUE_WORDS_BYTES).ok()?;
    let include_path = read_pstr(&mut cursor)?;
    let blob_0 = read_pstr(&mut cursor)?;
    let blob_1 = read_pstr(&mut cursor)?;
    if !matches!((blob_0.len(), blob_1.len()), (16 | 24, 16)) {
        return None;
    }
    let config_raw = read_pstr(&mut cursor)?;
    cursor.req_take(HISTORY_FLAG_BYTES).ok()?;
    let history = read_pstr(&mut cursor)?;
    if !revision_history_matches(history, revision) {
        return None;
    }
    let has_tail = matches!(tail_layout, RevisionTail::Bytes(_));
    if let RevisionTail::Bytes(tail_len) = tail_layout {
        cursor.req_u8().ok()?;
        let blob_2 = read_pstr(&mut cursor)?;
        if !matches!(blob_2.len(), 16 | 24) {
            return None;
        }
        let tail = cursor.req_take(tail_len).ok()?;
        if tail_len == 48 {
            let floats = tail.get(12..44)?;
            if !all_finite_f32(floats) {
                return None;
            }
        }
    }
    let payload_len = u32::try_from(cursor.position().checked_sub(stream.start() + 5)?).ok()?;
    let deficit = u32::from(has_tail) + u32::from(include_path.is_empty());
    let short_by = payload_len.checked_sub(declared_len)?;
    let alt_deficit = (has_tail && flag_0 == 1 && !include_path.is_empty()).then_some(deficit + 3);
    if short_by != deficit && alt_deficit != Some(short_by) {
        return None;
    }
    if cursor.req_u8().ok()? != BLOCK_CLOSE {
        return None;
    }
    Some(ApplicationHeader {
        writer: decode_field(writer_raw),
        build: decode_field(build_raw),
        revision,
        configuration: decode_field(config_raw),
    })
}

fn read_pstr<'a>(cursor: &mut View<'a>) -> Option<&'a [u8]> {
    let len = usize::from(cursor.req_u8().ok()?);
    cursor.req_take(len).ok()
}

fn all_finite_f32(bytes: &[u8]) -> bool {
    if !bytes.len().is_multiple_of(4) {
        return false;
    }
    (0..bytes.len())
        .step_by(4)
        .all(|offset| View::f32_le_at(bytes, offset).is_some_and(f32::is_finite))
}

enum RevisionTail {
    Absent,
    Bytes(usize),
}

fn tail_bytes_for_revision(revision: u32) -> Option<RevisionTail> {
    match revision {
        17 => Some(RevisionTail::Absent),
        22 => Some(RevisionTail::Bytes(4)),
        26 => Some(RevisionTail::Bytes(12)),
        rev if rev >= 33 => Some(RevisionTail::Bytes(48)),
        _ => None,
    }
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

fn decode_field(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() || bytes == UNSET_TEXT.as_bytes() {
        return None;
    }
    let raw = match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|&byte| char::from(byte)).collect(),
    };
    let (cleaned, _removed) = attribute_text_checked(&raw);
    cleaned.filter(|text| text != UNSET_TEXT)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;

    use super::{read, ApplicationHeader};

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
        tail_len: Option<usize>,
        extra_deficit: u32,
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
        if let Some(tail_len) = spec.tail_len {
            payload.push(0);
            push_pstr(&mut payload, &vec![0x33_u8; spec.blob_2_len]);
            payload.extend(std::iter::repeat_n(0_u8, tail_len));
        }
        let deficit = u32::from(spec.tail_len.is_some())
            + u32::from(spec.include_path.is_empty())
            + spec.extra_deficit;
        let declared = u32::try_from(payload.len()).unwrap() - deficit;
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
            build: b"SWeModels-34.1.1.0011-2026013",
            aux: b"",
            flag_0: 1,
            revision: 51,
            include_path: b"",
            blob_0_len: 16,
            blob_2_len: 24,
            config: b"Config-0",
            history: b"51;",
            tail_len: Some(48),
            extra_deficit: 0,
        });
        assert_eq!(
            read(View::over_retained(&block)),
            Some(ApplicationHeader {
                writer: Some("2026-01.00".to_owned()),
                build: Some("SWeModels-34.1.1.0011-2026013".to_owned()),
                revision: 51,
                configuration: Some("Config-0".to_owned()),
            })
        );
    }

    #[test]
    fn reads_include_header_block_with_unset_writer_and_reversed_blobs() {
        let block = build_block(&BlockSpec {
            writer: b"<none>",
            build: b"Synthetic Importer (1.0)",
            aux: b"<none>",
            flag_0: 1,
            revision: 51,
            include_path: b"/include library/model_0_include",
            blob_0_len: 24,
            blob_2_len: 16,
            config: b"<none>",
            history: b"<none>51;",
            tail_len: Some(48),
            extra_deficit: 0,
        });
        assert_eq!(
            read(View::over_retained(&block)),
            Some(ApplicationHeader {
                writer: None,
                build: Some("Synthetic Importer (1.0)".to_owned()),
                revision: 51,
                configuration: None,
            })
        );
    }

    #[test]
    fn reads_flagged_extra_deficit_and_early_revisions() {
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
            tail_len: Some(48),
            extra_deficit: 3,
        });
        assert_eq!(read(View::over_retained(&flagged)).unwrap().revision, 45);

        for (revision, history, tail_len) in [
            (17, b"17;".as_slice(), None),
            (22, b"15;22;".as_slice(), Some(4)),
            (26, b"26;".as_slice(), Some(12)),
        ] {
            let block = build_block(&BlockSpec {
                writer: b"2004-01.00",
                build: b"SWeModels-12.0",
                aux: b"",
                flag_0: 0,
                revision,
                include_path: b"",
                blob_0_len: 16,
                blob_2_len: 24,
                config: b"Default",
                history,
                tail_len,
                extra_deficit: 0,
            });
            let parsed = read(View::over_retained(&block)).unwrap();
            assert_eq!(parsed.revision, revision);
            assert_eq!(parsed.configuration.as_deref(), Some("Default"));
        }
    }

    #[test]
    fn rejects_non_application_or_malformed_blocks() {
        assert_eq!(read(View::over_retained(b"")), None);
        assert_eq!(
            read(View::over_retained(b"[\x03\x00\x00\x00\x00\x00\x00]")),
            None
        );
        let mut bad_rev = build_block(&BlockSpec {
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
            tail_len: Some(48),
            extra_deficit: 0,
        });
        assert_eq!(read(View::over_retained(&bad_rev)), None);
        bad_rev.truncate(20);
        assert_eq!(read(View::over_retained(&bad_rev)), None);
    }
}
