// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodePolicy, ResourceDimension};
use cadmpeg_core::CodecError;
use cadmpeg_test_support::zip_fixture::gzip_member;

use super::with_root;
use crate::compression::{gzip_start, inflate_gzip, inflate_gzip_member, is_gzip, PROBE_BYTES};

#[test]
fn a_gzip_stream_expands_to_the_text_of_all_its_members() {
    let mut stream = gzip_member(b"first ");
    stream.extend(gzip_member(b"second"));
    assert!(is_gzip(&stream));
    with_root(&stream, &DecodePolicy::default(), |ctx, root| {
        let text = inflate_gzip(ctx, root).expect("two members");
        assert_eq!(text.window(), b"first second");
    });
}

#[test]
fn a_damaged_gzip_stream_is_malformed() {
    let member = gzip_member(b"text of the member");
    let mut wrong_checksum = member.clone();
    let checksum = member.len() - 8;
    wrong_checksum[checksum] ^= 1;
    let mut wrong_length = member.clone();
    let length = member.len() - 4;
    wrong_length[length] ^= 1;
    let mut trailing = member.clone();
    trailing.extend_from_slice(b"trailing");
    let cases = [
        ("header", member[..6].to_vec()),
        ("data", member[..20].to_vec()),
        ("trailer", member[..member.len() - 1].to_vec()),
        ("checksum", wrong_checksum),
        ("length", wrong_length),
        ("trailing bytes", trailing),
    ];
    for (damage, stream) in cases {
        with_root(&stream, &DecodePolicy::default(), |ctx, root| {
            assert!(
                matches!(inflate_gzip(ctx, root), Err(CodecError::Malformed(_))),
                "{damage}"
            );
        });
    }
}

#[test]
fn a_gzip_stream_is_charged_to_the_decompression_limit() {
    let stream = gzip_member(&[b'x'; 4096]);
    let mut policy = DecodePolicy::default();
    policy.limits.max_decompressed_bytes_per_expand = 4095;
    with_root(&stream, &policy, |ctx, root| {
        assert!(matches!(
            inflate_gzip(ctx, root),
            Err(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::DecompressedBytes && limit.limit == 4095
        ));
    });
}

#[test]
fn the_start_of_a_gzip_stream_expands_from_a_prefix_of_it() {
    let long = vec![b'l'; 3 * PROBE_BYTES];
    let stream = gzip_member(&long);
    assert_eq!(gzip_start(&stream), long[..PROBE_BYTES]);
    assert_eq!(gzip_start(&stream[..100]), long[..85]);
    assert_eq!(gzip_start(&stream[..4]), b"");
    assert_eq!(gzip_start(b"plain text"), b"");
}

#[test]
fn a_single_gzip_member_expands_plain_empty_and_optional_header_bytes() {
    for plain in [b"structure".as_slice(), b"".as_slice()] {
        let stream = gzip_member(plain);
        with_root(&stream, &DecodePolicy::default(), |ctx, root| {
            assert_eq!(
                inflate_gzip_member(ctx, root).expect("one member").window(),
                plain
            );
        });
    }
    let plain = gzip_member(b"payload");
    let mut header = plain[..3].to_vec();
    header.push(0x02 | 0x04 | 0x08 | 0x10);
    header.extend_from_slice(&plain[4..10]);
    header.extend_from_slice(&[3, 0, b'x', b'y', b'z']);
    header.extend_from_slice(b"name\0comment\0");
    let hcrc = u16::try_from(cadmpeg_test_support::zip_fixture::crc32(&header) & 0xffff).unwrap();
    header.extend_from_slice(&hcrc.to_le_bytes());
    header.extend_from_slice(&plain[10..]);
    with_root(&header, &DecodePolicy::default(), |ctx, root| {
        assert_eq!(
            inflate_gzip_member(ctx, root)
                .expect("optional header fields")
                .window(),
            b"payload"
        );
    });
}

#[test]
fn a_single_gzip_member_refuses_damaged_headers_trailers_and_trailing_members() {
    let member = gzip_member(b"payload");
    let last = member.len() - 1;
    let mut wrong_crc = member.clone();
    wrong_crc[last - 4] ^= 1;
    let mut wrong_size = member.clone();
    wrong_size[last] ^= 1;
    let mut wrong_magic = member.clone();
    wrong_magic[1] = 0;
    let mut wrong_method = member.clone();
    wrong_method[2] = 7;
    let mut reserved = member.clone();
    reserved[3] = 0x80;
    let mut trailing = member.clone();
    trailing.push(0);
    let mut two_members = gzip_member(b"first");
    two_members.extend(gzip_member(b"second"));
    for stream in [
        wrong_crc,
        wrong_size,
        wrong_magic,
        wrong_method,
        reserved,
        trailing,
        two_members,
        member[..12].to_vec(),
    ] {
        with_root(&stream, &DecodePolicy::default(), |ctx, root| {
            assert!(
                matches!(
                    inflate_gzip_member(ctx, root),
                    Err(CodecError::Malformed(_))
                ),
                "{stream:02x?}"
            );
        });
    }
}
