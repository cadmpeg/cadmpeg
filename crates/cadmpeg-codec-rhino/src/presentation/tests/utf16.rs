// SPDX-License-Identifier: Apache-2.0
//! Legacy font-face UTF-16 replacement and admission.

use crate::chunks::ArchiveVersion;
use crate::presentation::{parse_text_style, TextStyleParseInput};

fn replacement_face_bytes() -> Vec<u8> {
    let mut bytes = super::legacy_text_style_bytes();
    let face_start = 1 + 4 + super::utf16_bytes("Helvetica Neue").len();
    bytes[face_start..face_start + 128].fill(0);
    bytes[face_start..face_start + 2].copy_from_slice(&0xd800_u16.to_le_bytes());
    bytes
}

#[test]
fn legacy_font_face_replacement_decodes_the_replacement_character() {
    let bytes = replacement_face_bytes();
    let parsed = parse_text_style(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &bytes,
        TextStyleParseInput {
            range: 0..bytes.len(),
            archive: ArchiveVersion::V8,
            writer_version: Some(201_802_231),
            apple_runtime: false,
            source_offset: 42,
        },
        &mut Vec::new(),
    )
    .expect("legacy replacement field");
    assert_eq!(parsed.font.windows_logfont_name, "�");
    assert_eq!(parsed.font.postscript_name, "Helvetica Neue");
}

#[test]
fn user_string_list_drains_entry_crc_warning_when_later_entry_fails() {
    use crate::loss::RhinoLossCode;
    let mut bad_crc_entry = super::anonymous(
        0,
        &[super::utf16_bytes("First"), super::utf16_bytes("value")].concat(),
    );
    let last = bad_crc_entry.len() - 1;
    bad_crc_entry[last] ^= 1;
    let bad_version_entry = super::anonymous(
        1,
        &[super::utf16_bytes("Second"), super::utf16_bytes("value")].concat(),
    );
    let mut body = 2_i32.to_le_bytes().to_vec();
    let e1_start = body.len();
    body.extend_from_slice(&bad_crc_entry);
    let e1_end = body.len();
    let e2_start = body.len();
    body.extend_from_slice(&bad_version_entry);
    let e2_end = body.len();
    let mut list = crate::test_support::test_dump::anonymous_chunk_excluding(
        ArchiveVersion::V8,
        0,
        &body,
        &[e1_start..e1_end, e2_start..e2_end],
    );
    // Replace entry 2's major version (1 -> 2) after chunk construction by flipping it inside list.
    let e2_major_offset = list.len() - bad_version_entry.len() - 4 + 12;
    list[e2_major_offset..e2_major_offset + 4].copy_from_slice(&2_i32.to_le_bytes());

    let mut losses = Vec::new();
    let records = crate::presentation::read_user_string_records(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &list,
        ArchiveVersion::V8,
        Some(0..list.len()),
        0,
        "geometry user strings",
        &mut losses,
    )
    .expect("bad user-string list should be dropped with warnings");
    assert!(records.is_empty());
    assert!(
        losses
            .iter()
            .any(|loss| loss.code == RhinoLossCode::IntegrityFailure.kind()),
        "expected entry-1 CRC warning even when entry 2 fails: {losses:?}"
    );
    assert!(
        losses
            .iter()
            .any(|loss| loss.code == RhinoLossCode::ObjectDecodeDiagnostic.kind()),
        "expected dropped-list diagnostic: {losses:?}"
    );
}
