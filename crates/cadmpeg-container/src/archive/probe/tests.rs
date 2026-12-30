// SPDX-License-Identifier: Apache-2.0
//! ZIP64 footer boundaries and non-structural signatures in comments.

use crate::{
    layout::{end_record, zip64_end, zip64_locator},
    ArchiveSnapshot,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use std::io::{Cursor, Write};

#[test]
fn zip64_end_record_with_maximum_comment_keeps_the_directory_namespace() {
    use cadmpeg_test_support::bytes::{put_u16, put_u32, put_u64};
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file("Document.xml", zip::write::SimpleFileOptions::default())
        .expect("member");
    writer.write_all(b"authored document").expect("payload");
    let original = writer.finish().expect("archive").into_inner();
    let end = original.len() - end_record::LEN;
    let directory_size =
        View::u32_le_at(&original, end + end_record::DIRECTORY_SIZE).expect("size");
    let directory_start =
        View::u32_le_at(&original, end + end_record::DIRECTORY_POSITION).expect("offset");
    for (count_sentinel, size_sentinel) in [(false, false), (true, true), (false, true)] {
        let mut bytes = original[..end].to_vec();
        let record = bytes.len();
        bytes.resize(record + zip64_end::LEN + zip64_locator::LEN, 0);
        put_u32(&mut bytes, record, 0x0606_4b50);
        put_u64(&mut bytes, record + zip64_end::RECORD_SIZE, 44);
        put_u16(&mut bytes, record + zip64_end::PRODUCER_VERSION, 45);
        put_u16(&mut bytes, record + zip64_end::EXTRACTION_VERSION, 45);
        put_u64(&mut bytes, record + zip64_end::DISK_ENTRIES, 1);
        put_u64(&mut bytes, record + zip64_end::ENTRIES, 1);
        put_u64(
            &mut bytes,
            record + zip64_end::DIRECTORY_SIZE,
            u64::from(directory_size),
        );
        put_u64(
            &mut bytes,
            record + zip64_end::DIRECTORY_POSITION,
            u64::from(directory_start),
        );
        let locator = record + zip64_end::LEN;
        put_u32(&mut bytes, locator, 0x0706_4b50);
        put_u64(
            &mut bytes,
            locator + zip64_locator::END_RECORD_POSITION,
            cadmpeg_core::decode::u64_from_index(record),
        );
        put_u32(&mut bytes, locator + zip64_locator::DISKS, 1);
        let end = bytes.len();
        bytes.extend_from_slice(&original[original.len() - end_record::LEN..]);
        if count_sentinel {
            put_u16(&mut bytes, end + end_record::DISK_ENTRIES, u16::MAX);
            put_u16(&mut bytes, end + end_record::ENTRIES, u16::MAX);
        }
        if size_sentinel {
            put_u32(&mut bytes, end + end_record::DIRECTORY_SIZE, u32::MAX);
            put_u32(&mut bytes, end + end_record::DIRECTORY_POSITION, u32::MAX);
        }
        put_u16(&mut bytes, end + end_record::COMMENT_LENGTH, u16::MAX);
        bytes.resize(bytes.len() + usize::from(u16::MAX), b'c');
        bytes[0] ^= 1;
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("context");
        let image = ArchiveSnapshot::detection_image(&ctx, &mut Cursor::new(&bytes))
            .expect("probe")
            .expect("namespace image");
        assert!(ArchiveSnapshot::contains_matching_name(
            &ctx,
            View::over_retained(&image),
            |name| name == "Document.xml"
        )
        .expect("admitted namespace"));
        let snapshot = ArchiveSnapshot::new(&ctx, root).expect("native ZIP64 namespace");
        assert!(snapshot.entry("Document.xml").is_some());
        ctx.finish_session().expect("session");
    }
}

#[test]
fn an_end_signature_inside_an_opaque_comment_does_not_select_payload_bytes() {
    use cadmpeg_test_support::bytes::put_u32;
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file(
            "Document.xml",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .expect("member");
    writer
        .write_all(&vec![b'x'; 2 * 1024 * 1024])
        .expect("payload");
    let mut comment = vec![0; end_record::LEN];
    put_u32(&mut comment, 0, 0x0605_4b50);
    put_u32(&mut comment, end_record::DIRECTORY_SIZE, 1024 * 1024);
    writer
        .set_raw_comment(comment.into_boxed_slice())
        .expect("opaque comment");
    let bytes = writer.finish().expect("archive").into_inner();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("context");
    let image = ArchiveSnapshot::detection_image(&ctx, &mut Cursor::new(&bytes))
        .expect("probe")
        .expect("namespace image");
    assert!(image.len() < 1024);
    assert!(ArchiveSnapshot::contains_matching_name(
        &ctx,
        View::over_retained(&image),
        |name| name == "Document.xml"
    )
    .expect("namespace"));
    let snapshot = ArchiveSnapshot::new(&ctx, root)
        .expect("opaque footer signatures do not change native namespace selection");
    assert!(snapshot.entry("Document.xml").is_some());
    assert_eq!(
        snapshot
            .open(&ctx, "Document.xml")
            .expect("member")
            .window()
            .len(),
        2 * 1024 * 1024
    );
    let spans = snapshot
        .physical_ledger()
        .expect("original source partition");
    assert_eq!(
        spans.last().expect("end record").end,
        cadmpeg_core::decode::u64_from_index(bytes.len())
    );
    ctx.finish_session().expect("session");
}

#[test]
fn a_false_comment_directory_is_framed_before_its_declared_bytes_are_acquired() {
    use crate::layout::{central_header, local_header};
    use cadmpeg_test_support::bytes::{put_u16, put_u32};
    for count in [0, 1] {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file(
                "Document.xml",
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .expect("member");
        let mut payload = vec![b'x'; 2 * 1024 * 1024];
        payload[..central_header::LEN].fill(0);
        payload[..4].copy_from_slice(b"PK\x01\x02");
        writer.write_all(&payload).expect("payload");
        writer
            .set_raw_comment(vec![0; end_record::LEN].into_boxed_slice())
            .expect("comment");
        let mut bytes = writer.finish().expect("archive").into_inner();
        let fake = bytes.len() - end_record::LEN;
        let payload_start = local_header::LEN + "Document.xml".len();
        put_u32(&mut bytes, fake, 0x0605_4b50);
        put_u16(&mut bytes, fake + end_record::DISK_ENTRIES, count);
        put_u16(&mut bytes, fake + end_record::ENTRIES, count);
        put_u32(
            &mut bytes,
            fake + end_record::DIRECTORY_SIZE,
            u32::try_from(fake - payload_start).expect("size"),
        );
        put_u32(
            &mut bytes,
            fake + end_record::DIRECTORY_POSITION,
            u32::try_from(payload_start).expect("offset"),
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("context");
        let image = ArchiveSnapshot::detection_image(&ctx, &mut Cursor::new(&bytes))
            .expect("invalid comment declaration is skipped before allocation")
            .expect("directory");
        assert!(image.len() < 1024);
        assert!(ArchiveSnapshot::contains_matching_name(
            &ctx,
            View::over_retained(&image),
            |name| name == "Document.xml"
        )
        .expect("namespace"));
        assert!(ArchiveSnapshot::new(&ctx, root)
            .expect("original archive")
            .entry("Document.xml")
            .is_some());
        ctx.finish_session().expect("session");
    }
}

#[test]
fn signed_directory_detection_handles_included_and_excluded_signature_sizes() {
    use cadmpeg_test_support::bytes::put_u32;
    for prefix in [0, 123] {
        for included in [false, true] {
            let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
            writer
                .start_file("Document.xml", zip::write::SimpleFileOptions::default())
                .expect("member");
            writer.write_all(b"authored document").expect("payload");
            let mut bytes = writer.finish().expect("archive").into_inner();
            let end = bytes.len() - end_record::LEN;
            bytes.splice(end..end, *b"PK\x05\x05\x03\x00abc");
            if included {
                let size =
                    View::u32_le_at(&bytes, end + 9 + end_record::DIRECTORY_SIZE).expect("size");
                put_u32(&mut bytes, end + 9 + end_record::DIRECTORY_SIZE, size + 9);
            }
            bytes.splice(0..0, vec![b'x'; prefix]);
            let arena = DecodeArena::new();
            let policy = DecodePolicy::service();
            let (ctx, _) = DecodeContext::from_root_bytes(b"", &arena, &policy).expect("context");
            let image = ArchiveSnapshot::detection_image(&ctx, &mut Cursor::new(&bytes))
                .expect("probe")
                .expect("signed directory");
            assert!(ArchiveSnapshot::contains_matching_name(
                &ctx,
                View::over_retained(&image),
                |name| name == "Document.xml"
            )
            .expect("namespace"));
            ctx.finish_session().expect("session");
        }
    }
}

#[test]
fn an_embedded_member_directory_does_not_acquire_the_outer_payload_as_index_metadata() {
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut nested = zip::ZipWriter::new(Cursor::new(Vec::new()));
    nested
        .start_file("notes.txt", options)
        .expect("nested member");
    nested
        .write_all(b"authored nested member")
        .expect("payload");
    let nested = nested.finish().expect("nested archive").into_inner();
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer.start_file("archive.zip", options).expect("member");
    writer.write_all(&nested).expect("nested payload");
    writer.start_file("preview.bin", options).expect("member");
    writer
        .write_all(&vec![b'x'; 2 * 1024 * 1024])
        .expect("large payload");
    writer.start_file("Document.xml", options).expect("member");
    writer
        .write_all(b"authored document")
        .expect("required payload");
    let bytes = writer.finish().expect("archive").into_inner();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("context");
    let snapshot =
        ArchiveSnapshot::new(&ctx, root).expect("only outer directory metadata is acquired");
    assert_eq!(snapshot.entries().len(), 3);
    assert_eq!(
        snapshot
            .open(&ctx, "Document.xml")
            .expect("required member")
            .window(),
        b"authored document"
    );
    ctx.finish_session().expect("session");
}

#[test]
fn conflicting_terminal_namespaces_are_a_required_declaration_failure() {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file("Document.xml", zip::write::SimpleFileOptions::default())
        .expect("member");
    writer.write_all(b"authored document").expect("payload");
    let mut comment = vec![0; end_record::LEN];
    comment[..4].copy_from_slice(b"PK\x05\x06");
    writer
        .set_raw_comment(comment.into_boxed_slice())
        .expect("comment");
    let bytes = writer.finish().expect("archive").into_inner();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("context");
    assert!(
        matches!(ArchiveSnapshot::new(&ctx, root), Err(cadmpeg_core::CodecError::Malformed(message)) if message.contains("ambiguous terminal"))
    );
    ctx.finish_session().expect("session");
}

fn nested_end_records(count: usize, stride: usize, write: impl Fn(&mut [u8], usize)) -> Vec<u8> {
    use cadmpeg_test_support::bytes::{put_u16, put_u32};
    let prefix = 1 << 20;
    let mut bytes = vec![0; prefix + count * stride];
    for index in 0..count {
        let end = prefix + index * stride + stride - end_record::LEN;
        put_u32(&mut bytes, end, 0x0605_4b50);
        put_u16(&mut bytes, end + end_record::ENTRIES, 1);
        let comment = bytes.len() - end - end_record::LEN;
        put_u16(
            &mut bytes,
            end + end_record::COMMENT_LENGTH,
            u16::try_from(comment).expect("comment length"),
        );
        write(&mut bytes, end);
    }
    bytes
}

fn admission_error(bytes: &[u8]) -> String {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy).expect("context");
    let Err(cadmpeg_core::CodecError::Malformed(message)) =
        super::super::preflight_central_directory(&ctx, bytes)
    else {
        panic!("expected a malformed archive");
    };
    ctx.finish_session().expect("session");
    message
}

#[test]
fn nested_end_records_search_for_central_headers_once() {
    use cadmpeg_test_support::bytes::put_u32;
    let bytes = nested_end_records(1 << 11, end_record::LEN, |bytes, end| {
        put_u32(
            bytes,
            end + end_record::DIRECTORY_SIZE,
            u32::try_from(end).expect("directory size"),
        );
    });
    assert_eq!(admission_error(&bytes), "ZIP central header is absent");
}

#[test]
fn nested_zip64_locators_search_for_end_records_once() {
    use cadmpeg_test_support::bytes::put_u32;
    let stride = zip64_locator::LEN + end_record::LEN;
    let bytes = nested_end_records(1 << 10, stride, |bytes, end| {
        put_u32(bytes, end - zip64_locator::LEN, 0x0706_4b50);
    });
    assert_eq!(admission_error(&bytes), "ZIP64 end record is absent");
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(b"", &arena, &policy).expect("context");
    assert!(
        ArchiveSnapshot::detection_image(&ctx, &mut Cursor::new(bytes))
            .expect("probe")
            .is_none()
    );
    ctx.finish_session().expect("session");
}

#[test]
fn members_are_matched_by_name_and_first_expanded_bytes() {
    use cadmpeg_test_support::zip_fixture::{archive, deflate_stored_block, RawEntry};
    const DEFLATE: u16 = 8;
    const ZSTD: u16 = 93;
    let long = vec![b'l'; 9000];
    let bytes = archive(&[
        RawEntry::stored("stored.txt", b"stored text"),
        RawEntry::compressed(
            "folder/packed.txt",
            DEFLATE,
            &deflate_stored_block(b"packed text"),
            b"packed text",
        ),
        RawEntry::stored("long.txt", &long),
        RawEntry::stored("locked.txt", b"locked text").with_flags(1),
        RawEntry::compressed("frame.txt", ZSTD, b"frame", b"frame text"),
        RawEntry::compressed("broken.txt", DEFLATE, b"\xff\xff\xff", b"broken text"),
        RawEntry::stored("empty.txt", b""),
    ]);
    let expected: [(&str, Option<&[u8]>); 7] = [
        ("stored.txt", Some(b"stored text")),
        ("folder/packed.txt", Some(b"packed text")),
        ("long.txt", Some(&long[..crate::compression::PROBE_BYTES])),
        ("locked.txt", None),
        ("frame.txt", None),
        ("broken.txt", None),
        ("empty.txt", Some(b"")),
    ];
    for prefix in [0, 123] {
        let mut source = vec![b'x'; prefix];
        source.extend_from_slice(&bytes);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(b"", &arena, &policy).expect("context");
        let mut cursor = Cursor::new(&source);
        cursor.set_position(7);
        let mut seen = Vec::new();
        let matched = ArchiveSnapshot::source_has_member(&ctx, &mut cursor, |name, start| {
            seen.push((name.to_owned(), start.map(<[u8]>::to_vec)));
            false
        })
        .expect("members");
        assert!(!matched);
        assert_eq!(cursor.position(), 7);
        let expected: Vec<_> = expected
            .iter()
            .map(|(name, start)| ((*name).to_owned(), start.map(<[u8]>::to_vec)))
            .collect();
        assert_eq!(seen, expected, "prefix of {prefix} bytes");
        assert!(
            ArchiveSnapshot::source_has_member(&ctx, &mut cursor, |name, _| {
                name == "stored.txt"
            })
            .expect("members")
        );
    }

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("context");
    let snapshot = ArchiveSnapshot::new(&ctx, root).expect("snapshot");
    for (name, start) in expected {
        let entry = snapshot.entry(name).expect("declared member");
        let actual = snapshot.member_start(&ctx, entry).expect("member start");
        assert_eq!(actual.as_deref(), start, "{name}");
    }
}

#[test]
fn a_source_without_a_directory_has_no_members() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(b"", &arena, &policy).expect("context");
    let truncated = b"PK\x03\x04 no directory";
    assert!(
        !ArchiveSnapshot::source_has_member(&ctx, &mut Cursor::new(truncated), |_, _| true)
            .expect("no members")
    );
}

/// An archive that ends at `held` of the bytes that its size promises.
struct ShortSource {
    archive: Cursor<Vec<u8>>,
    held: u64,
    failure: Option<std::io::ErrorKind>,
}

impl std::io::Read for ShortSource {
    fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
        let left = self.held.saturating_sub(self.archive.position());
        if left == 0 {
            return self.failure.map_or(Ok(0), |kind| Err(kind.into()));
        }
        let length = usize::try_from(left).map_or(output.len(), |left| left.min(output.len()));
        self.archive.read(&mut output[..length])
    }
}

impl std::io::Seek for ShortSource {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.archive.seek(to)
    }
}

#[test]
fn a_short_archive_is_damage_and_a_failed_read_is_an_error() {
    use cadmpeg_core::{error::readable, CodecError};
    use cadmpeg_test_support::zip_fixture::{archive, RawEntry};
    let bytes = archive(&[RawEntry::stored("stored.txt", b"stored text")]);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(b"", &arena, &policy).expect("context");
    let source = |held: usize, failure| ShortSource {
        archive: Cursor::new(bytes.clone()),
        held: cadmpeg_core::decode::u64_from_index(held),
        failure,
    };
    for held in [0, bytes.len() / 2, bytes.len() - 1] {
        let image = ArchiveSnapshot::detection_image(&ctx, &mut source(held, None));
        assert_eq!(readable(image).expect("damage").flatten(), None, "{held}");
        let member = ArchiveSnapshot::source_has_member(&ctx, &mut source(held, None), |_, _| true);
        assert_ne!(readable(member).expect("damage"), Some(true), "{held}");
        let failed = ArchiveSnapshot::detection_image(
            &ctx,
            &mut source(held, Some(std::io::ErrorKind::PermissionDenied)),
        );
        assert!(matches!(failed, Err(CodecError::Io(_))), "{held}");
    }
}
