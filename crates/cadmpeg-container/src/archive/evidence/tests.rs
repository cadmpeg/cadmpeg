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
fn a_directory_after_other_bytes_lists_its_members() {
    let mut bytes = stored_archive(&[("model", b"signature")]);
    bytes[0] ^= 1;
    assert_eq!(evidence(&bytes), PackageEvidence::Listed);
    assert_eq!(evidence(&bytes[..1]), PackageEvidence::None);
    let end = bytes.len() - end_record::LEN;
    assert_eq!(evidence(&bytes[end..]), PackageEvidence::None);
}

fn first_evidence(prefix: &[u8]) -> PackageEvidence {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    PackageEvidence::read_first(
        &ctx,
        prefix,
        |name| name == "model",
        |head| head.starts_with(b"signature"),
    )
    .expect("first evidence")
}

#[test]
fn read_first_checks_only_the_earliest_member_and_ignores_later_duplicates() {
    let signed_with_dups = archive(&[
        RawEntry::stored("model", b"signature payload"),
        RawEntry::stored("aux", b"one"),
        RawEntry::stored("aux", b"two"),
    ]);
    assert_eq!(first_evidence(&signed_with_dups), PackageEvidence::Signed);

    let named = stored_archive(&[("model", b"other bytes")]);
    assert_eq!(first_evidence(&named), PackageEvidence::Named);

    let second_only = stored_archive(&[("notes", b"text"), ("model", b"signature")]);
    assert_eq!(first_evidence(&second_only), PackageEvidence::Zip);

    let mut prefixed_first = b"stub".to_vec();
    prefixed_first.extend_from_slice(&signed_with_dups);
    assert_eq!(first_evidence(&prefixed_first), PackageEvidence::Listed);

    let mut prefixed_second = b"stub".to_vec();
    prefixed_second.extend_from_slice(&second_only);
    assert_eq!(first_evidence(&prefixed_second), PackageEvidence::None);
}

#[test]
fn an_encrypted_first_member_is_not_probed_for_a_format_signature() {
    use cadmpeg_test_support::zip_fixture::STORED;
    let flagged = archive(&[RawEntry::stored("model", b"signature").with_flags(1)]);
    assert_eq!(evidence(&flagged), PackageEvidence::Named);
    let aex =
        archive(&[RawEntry::stored("model", b"signature").aes_without_the_encrypted_bit(STORED)]);
    assert_eq!(evidence(&aex), PackageEvidence::Named);
}
