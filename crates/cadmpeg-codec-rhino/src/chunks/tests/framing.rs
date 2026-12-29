// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::disallowed_methods)]

use std::io::Cursor;

use cadmpeg_core::decode::InspectOptions;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence};

use crate::chunks::{
    checked_count_bytes, chunk_at, crc16, direct_checksum_ranges, long_chunk_at, open_long_chunk,
    parse_header, validate_eof, verify_checksum, visit_children_through_class_end, ArchiveVersion,
    BoundedReader, ChecksumStatus, FramingError, TCODE_CLASS_END, TCODE_CRC, TCODE_SHORT,
};
use crate::layout::endoffile_record_wide as eof_wide;
use crate::layout::file_header;
use crate::layout::long_chunk_header_narrow as long_narrow;
use crate::layout::long_chunk_header_wide as long_wide;
use crate::test_support::test_dump::{eof, header, long_chunk, short_chunk};
use crate::{RhinoCodec, MAGIC};

#[test]
fn count_error_reports_unrepresentable_end_as_overflow() {
    assert!(matches!(
        checked_count_bytes(2, 1, 0, 2, usize::MAX),
        Err(FramingError::Overflow { offset: usize::MAX })
    ));
}

#[test]
fn class_end_visit_ceiling_is_a_framing_error() {
    let archive = ArchiveVersion::V8;
    let cap = 3;
    let child = short_chunk(archive, TCODE_SHORT | 7, 0);
    let class_end = short_chunk(archive, TCODE_CLASS_END, 0);
    let mut bytes = child.repeat(cap);
    bytes.extend(&class_end);
    let error = visit_children_through_class_end(
        &bytes,
        0..bytes.len(),
        archive,
        cap,
        "class stream",
        |_| Ok(()),
    )
    .expect_err("child ceiling rejects the class-end slot");
    assert!(
        matches!(error, FramingError::InvalidLength { offset, value }
        if offset == bytes.len() - class_end.len()
            && value == i128::try_from(cap).expect("fixture count fits"))
    );
}

#[test]
fn class_end_visit_accepts_the_ceiling() {
    let archive = ArchiveVersion::V8;
    let cap = 3;
    let child = short_chunk(archive, TCODE_SHORT | 7, 0);
    let mut bytes = child.repeat(cap - 1);
    bytes.extend(short_chunk(archive, TCODE_CLASS_END, 0));
    let ranges = visit_children_through_class_end(
        &bytes,
        0..bytes.len(),
        archive,
        cap,
        "class stream",
        |_| Ok(()),
    )
    .expect("class end is within the child ceiling");
    assert_eq!(ranges.len(), cap);
    assert_eq!(ranges.first(), Some(&(0..child.len())));
    assert_eq!(
        ranges.last(),
        Some(&(bytes.len() - child.len()..bytes.len()))
    );
}

#[test]
fn long_chunk_at_rejects_a_short_chunk() {
    let archive = ArchiveVersion::V4;
    let bytes = short_chunk(archive, crate::wire::ANONYMOUS, 0);
    let error = long_chunk_at(
        &bytes,
        0,
        bytes.len(),
        archive,
        crate::wire::ANONYMOUS,
        "expected a long anonymous chunk",
    )
    .expect_err("short chunk");
    assert!(matches!(
        error,
        FramingError::Structural { offset: 0, ref message }
            if message == "expected a long anonymous chunk"
    ));
}

#[test]
fn long_chunk_at_rejects_the_wrong_typecode() {
    let archive = ArchiveVersion::V4;
    let bytes = long_chunk(archive, 0x0001_0002, &[1, 2, 3, 4]);
    let error = long_chunk_at(
        &bytes,
        0,
        bytes.len(),
        archive,
        crate::wire::ANONYMOUS,
        "wrong typecode",
    )
    .expect_err("wrong typecode");
    assert!(matches!(
        error,
        FramingError::Structural { offset: 0, ref message } if message == "wrong typecode"
    ));
}

#[test]
fn open_long_chunk_exposes_the_body() {
    let archive = ArchiveVersion::V4;
    let payload = [9u8, 8, 7, 6];
    let mut stored = payload.to_vec();
    stored.extend(0u32.to_le_bytes());
    let bytes = long_chunk(archive, crate::wire::ANONYMOUS, &stored);
    let (_chunk, mut reader) = open_long_chunk(
        &bytes,
        0,
        bytes.len(),
        archive,
        crate::wire::ANONYMOUS,
        "anonymous body",
    )
    .expect("anonymous chunk");
    assert_eq!(reader.take(payload.len()).expect("body"), &payload);
    assert_eq!(reader.remaining(), 0);
}

#[test]
fn advance_past_lands_on_the_chunk_end() {
    let archive = ArchiveVersion::V4;
    let bytes = long_chunk(archive, 0x0001_0002, &[1, 2, 3, 4]);
    let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
    let chunk =
        long_chunk_at(&bytes, 0, bytes.len(), archive, 0x0001_0002, "chunk").expect("chunk");
    reader.advance_past(&chunk).expect("advance");
    assert_eq!(reader.position(), bytes.len());
    assert_eq!(reader.remaining(), 0);
}

#[test]
fn checked_count_rejects_a_negative_count() {
    let bytes = (-3_i32).to_le_bytes();
    let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
    let error = reader.checked_count(4, 8).expect_err("negative count");
    assert!(matches!(
        error,
        FramingError::InvalidLength {
            offset: 0,
            value: -3
        }
    ));
}

#[test]
fn empty_checksum_children_cover_the_body() {
    let direct = direct_checksum_ranges(&(4..16), &[]).expect("empty children");
    assert_eq!((&direct).into_iter().collect::<Vec<_>>(), vec![4..16]);
}

#[test]
fn visit_children_skips_the_class_end() {
    let archive = ArchiveVersion::V4;
    let mut bytes = short_chunk(archive, 7, 1);
    bytes.extend(short_chunk(archive, TCODE_CLASS_END, 0));
    let mut visited = Vec::new();
    let ranges = visit_children_through_class_end(
        &bytes,
        0..bytes.len(),
        archive,
        4,
        "class stream",
        |chunk| {
            visited.push(chunk.typecode);
            Ok(())
        },
    )
    .expect("class end closes the stream");
    assert_eq!(visited, vec![TCODE_SHORT | 7]);
    assert_eq!(ranges.len(), 2);
}

#[test]
fn detects_existing_magic_forms() {
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&RhinoCodec, MAGIC),
        Confidence::High
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&RhinoCodec, &MAGIC[..MAGIC.len() - 1]),
        Confidence::No
    );
    let mut incorrect = MAGIC.to_vec();
    incorrect[3] = b'X';
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&RhinoCodec, &incorrect),
        Confidence::No
    );
    let mut prefix = vec![0x00, 0x01, 0x02, 0x03];
    prefix.extend_from_slice(MAGIC);
    prefix.extend_from_slice(&[0x04, 0x05]);
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&RhinoCodec, &prefix),
        Confidence::High
    );
}

#[test]
fn parses_exact_header_and_scope() {
    for (text, expected) in [
        ("1", ArchiveVersion::V1),
        ("2", ArchiveVersion::V2),
        ("3", ArchiveVersion::V3),
        ("4", ArchiveVersion::V4),
        ("5", ArchiveVersion::LegacyV5),
        ("50", ArchiveVersion::V5),
        ("60", ArchiveVersion::V6),
        ("70", ArchiveVersion::V7),
        ("80", ArchiveVersion::V8),
        ("90", ArchiveVersion::V9),
    ] {
        let parsed = parse_header(&header(text)).expect("valid header");
        assert_eq!(parsed.archive_version, expected);
    }
    assert!(matches!(
        parse_header(&header("0")),
        Err(FramingError::InvalidHeader)
    ));
    let mut invalid = header("50");
    invalid[file_header::ARCHIVE_VERSION] = b'0';
    assert!(matches!(
        parse_header(&invalid),
        Err(FramingError::InvalidHeader)
    ));
    invalid = header("50");
    invalid[31] = b' ';
    assert!(matches!(
        parse_header(&invalid),
        Err(FramingError::InvalidHeader)
    ));
    assert!(parse_header(&header("1234567")).is_ok());
    assert!(parse_header(&header("12345678")).is_ok());
    let mut embedded = vec![0x5a; 127];
    embedded.extend(header("80"));
    assert_eq!(
        parse_header(&embedded)
            .expect("embedded archive")
            .start_offset,
        127
    );
}

#[test]
fn parses_widths_short_long_and_bounds() {
    let short = (TCODE_SHORT | 7).to_le_bytes();
    let mut bytes = short.to_vec();
    bytes.extend(42_i32.to_le_bytes());
    let parsed =
        chunk_at(&bytes, 0, bytes.len(), ArchiveVersion::V4, false).expect("required invariant");
    assert!(parsed.short());
    assert_eq!(parsed.value().expect("short chunk value"), 42);
    assert_eq!(parsed.next_offset(), long_narrow::LEN);

    let bytes = long_chunk(ArchiveVersion::V4, 9, &[1, 2, 3]);
    let parsed =
        chunk_at(&bytes, 0, bytes.len(), ArchiveVersion::V4, false).expect("required invariant");
    assert_eq!(parsed.body(), long_narrow::LEN..11);
    assert_eq!(parsed.header_start, 0);
    assert_eq!(parsed.range(), 0..11);
    assert_eq!(parsed.next_offset(), 11);

    let bytes = long_chunk(ArchiveVersion::V5, 9, &[1, 2, 3]);
    let parsed =
        chunk_at(&bytes, 0, bytes.len(), ArchiveVersion::V5, false).expect("required invariant");
    assert_eq!(parsed.body(), long_wide::LEN..15);
    assert_eq!(parsed.header_start, 0);
    assert_eq!(parsed.range(), 0..15);
    assert_eq!(parsed.next_offset(), 15);

    let mut bad = 9_u32.to_le_bytes().to_vec();
    bad.extend((-1_i64).to_le_bytes());
    let bodyless = chunk_at(&bad, 0, bad.len(), ArchiveVersion::V5, false)
        .expect("negative long value is bodyless");
    assert!(bodyless.short());
    assert_eq!(bodyless.body().len(), 0);
    let mut overflow = 9_u32.to_le_bytes().to_vec();
    overflow.extend(i32::MAX.to_le_bytes());
    assert!(matches!(
        chunk_at(&overflow, 0, overflow.len(), ArchiveVersion::V4, false),
        Err(FramingError::OutOfBounds { .. })
    ));
    assert!(matches!(
        chunk_at(&[9, 0, 0], 0, 3, ArchiveVersion::V4, false),
        Err(FramingError::OutOfBounds {
            offset: 0,
            end: 4,
            bound: 3
        })
    ));
}

#[test]
fn verifies_crc_vectors_and_recoverable_mismatch() {
    assert_eq!(crc16(0, b""), 0);
    assert_eq!(crc16(1, b""), 1);
    assert_eq!(crc16(0, b"123456789"), 0xbeef);
    assert_eq!(crc32fast::hash(b""), 0);
    assert_eq!(crc32fast::hash(b"123456789"), 0xcbf4_3926);

    let body = b"body";
    let mut bytes = (TCODE_CRC | 9).to_le_bytes().to_vec();
    bytes.extend((i32::try_from(body.len() + 4).expect("fixture value fits i32")).to_le_bytes());
    bytes.extend(body);
    bytes.extend(crc32fast::hash(body).to_le_bytes());
    let chunk =
        chunk_at(&bytes, 0, bytes.len(), ArchiveVersion::V2, false).expect("required invariant");
    assert_eq!(verify_checksum(&bytes, &chunk), Ok(ChecksumStatus::Valid));
    *bytes.last_mut().expect("required invariant") ^= 1;
    assert!(matches!(
        verify_checksum(&bytes, &chunk),
        Ok(ChecksumStatus::Mismatch { .. })
    ));

    assert_eq!(
        crate::chunks::checksum_kind(ArchiveVersion::V1, 0x0001_0000, false),
        Some(crate::chunks::ChecksumKind::Crc16)
    );
    assert_eq!(
        crate::chunks::checksum_kind(ArchiveVersion::V1, 0x0002_fffd, true),
        Some(crate::chunks::ChecksumKind::Crc16)
    );
}

#[test]
fn validates_eof_width_and_truncation() {
    for archive in [ArchiveVersion::V4, ArchiveVersion::V5] {
        let mut bytes = vec![0; file_header::LEN];
        let marker = eof(
            archive,
            file_header::LEN
                + 12
                + if archive.uses_eight_byte_values() {
                    16
                } else {
                    8
                },
        );
        bytes.extend(marker);
        let size = bytes.len();
        let marker_start = file_header::LEN;
        let replacement = eof(archive, size);
        bytes[marker_start..].copy_from_slice(&replacement);
        validate_eof(&bytes, marker_start, archive).expect("valid EOF");
        let mut mismatch = bytes.clone();
        let size_offset = marker_start
            + if archive.uses_eight_byte_values() {
                eof_wide::FILE_SIZE
            } else {
                8
            };
        mismatch[size_offset] ^= 1;
        validate_eof(&mismatch, marker_start, archive).expect("size is informational");
        assert!(matches!(
            validate_eof(&bytes[..bytes.len() - 1], marker_start, archive),
            Err(FramingError::OutOfBounds { .. })
        ));
    }
    let bytes = vec![0; file_header::LEN];
    validate_eof(&bytes, file_header::LEN, ArchiveVersion::V1).expect("optional EOF");
    assert!(matches!(
        validate_eof(&bytes, file_header::LEN, ArchiveVersion::V2),
        Err(FramingError::MissingEof)
    ));
}

#[test]
fn archive_boolean_strictness_uses_writer_version_encoding() {
    for writer_version in [Some(200_206_180), None] {
        let bytes = [2_u8];
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
        assert!(reader
            .bool_with_writer_version(writer_version)
            .expect("legacy boolean is normalized"));
    }

    for writer_version in [Some(201_708_240), Some(2_348_836_140)] {
        let bytes = [2_u8];
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
        assert!(matches!(
            reader.bool_with_writer_version(writer_version),
            Err(FramingError::Structural { .. })
        ));
    }

    let bytes = [2_u8];
    let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
    assert_eq!(reader.u8().expect("raw character"), 2);
}

#[test]
fn top_level_framing_preserves_truncation_classification() {
    let bytes = header("50");
    let truncated = &bytes[..bytes.len() - 1];
    assert!(matches!(
        RhinoCodec.inspect(
            &mut Cursor::new(truncated),
            &InspectOptions::default()
        ),
        Err(CodecError::Truncated {
            location,
            operation
        }) if location.offset == 31 && operation == "rhino chunk framing"
    ));
}
