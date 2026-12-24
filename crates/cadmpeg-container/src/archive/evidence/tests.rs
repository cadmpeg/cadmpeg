// SPDX-License-Identifier: Apache-2.0

use std::io::Write as _;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_test_support::bytes::put_u32;
use cadmpeg_test_support::zip_fixture::{archive, stored_archive, RawEntry, DEFLATE};

use super::{PackageEvidence, HEAD_BYTES};
use crate::layout::{end_record, local_header};

fn evidence(prefix: &[u8]) -> PackageEvidence {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    PackageEvidence::read(
        &ctx,
        prefix,
        |name| name == "model",
        |head| head.starts_with(b"signature"),
    )
    .expect("evidence")
}

fn deflated(name: &str, plain: &[u8]) -> RawEntry {
    let mut encoder =
        flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(plain).expect("fixture");
    RawEntry::compressed(name, DEFLATE, &encoder.finish().expect("fixture"), plain)
}

#[test]
fn a_first_member_longer_than_the_head_keeps_its_signature() {
    let mut plain = b"signature".to_vec();
    plain.resize(4 * HEAD_BYTES, b'x');
    let bytes = archive(&[deflated("model", &plain)]);
    assert_eq!(evidence(&bytes), PackageEvidence::Signed);
    assert_eq!(evidence(&bytes[..bytes.len() / 2]), PackageEvidence::Signed);
}

#[test]
fn a_member_name_counts_only_in_a_header() {
    let named = stored_archive(&[("notes", b"text"), ("model", b"signature")]);
    assert_eq!(evidence(&named), PackageEvidence::Named);
    let mentioned = stored_archive(&[("notes", b"a model has a signature")]);
    assert_eq!(evidence(&mentioned), PackageEvidence::Zip);
    let part_of_name = stored_archive(&[("model.txt", b"signature")]);
    assert_eq!(evidence(&part_of_name), PackageEvidence::Zip);
}

#[test]
fn a_member_after_one_without_a_stated_size_is_found() {
    let mut bytes = archive(&[
        RawEntry::stored("notes", b"text").with_flags(0x0008),
        RawEntry::stored("model", b"signature"),
    ]);
    put_u32(&mut bytes, local_header::COMPRESSED_LENGTH, 0);
    put_u32(&mut bytes, local_header::EXPANDED_LENGTH, 0);
    assert_eq!(evidence(&bytes), PackageEvidence::Named);
}

#[test]
fn a_cut_name_ends_the_walk() {
    let bytes = stored_archive(&[("model", b"signature")]);
    for length in 0..bytes.len() {
        let expected = match length {
            0..4 => PackageEvidence::None,
            4..35 => PackageEvidence::Zip,
            35..44 => PackageEvidence::Named,
            _ => PackageEvidence::Signed,
        };
        assert_eq!(evidence(&bytes[..length]), expected, "{length}");
    }
}

#[test]
fn a_directory_after_other_bytes_lists_its_members() {
    let mut bytes = stored_archive(&[("model", b"signature")]);
    bytes[0] ^= 1;
    assert_eq!(evidence(&bytes), PackageEvidence::Listed);
    assert_eq!(evidence(&bytes[..1]), PackageEvidence::None);
    let end = bytes.len() - end_record::LEN;
    assert_eq!(evidence(&bytes[end..]), PackageEvidence::None);
}
