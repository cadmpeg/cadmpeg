// SPDX-License-Identifier: Apache-2.0
//! Codec-wide inspect and decode contracts over synthetic packages.

use cadmpeg_test_support::losses::loss_kinds;
use cadmpeg_test_support::zip_fixture::stored_archive;
use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeDepth, InspectOptions};
use cadmpeg_core::dialect::{Admission, DialectId};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::ContainerSummary;

use crate::loss::EdrawingsLossCode;
use crate::test_support::{
    assembly_package, emodel, emodel_with, package_of, part_package, zlib_stored,
};
use crate::EdrawingsCodec;

const MIN_HEADER_LEN: usize = 4;

fn inspect(bytes: &[u8]) -> Result<ContainerSummary, CodecError> {
    EdrawingsCodec.inspect(&mut Cursor::new(bytes), &InspectOptions::default())
}

fn decode_with(bytes: &[u8], options: &DecodeOptions) -> Result<DecodeResult, CodecError> {
    EdrawingsCodec
        .decode(&mut Cursor::new(bytes), options)
        .map_err(|failure| match failure {
            cadmpeg_ir::DecodeFailure::Codec(error) => error,
            other => panic!("unexpected decode failure: {other}"),
        })
}

fn decode(bytes: &[u8]) -> Result<DecodeResult, CodecError> {
    decode_with(bytes, &DecodeOptions::default())
}

fn decode_container(bytes: &[u8]) -> Result<DecodeResult, CodecError> {
    let options = DecodeOptions {
        demand: DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    decode_with(bytes, &options)
}

#[test]
fn inspect_lists_every_member_with_its_role() {
    let summary = inspect(&assembly_package(b"body")).unwrap();

    assert_eq!(summary.format(), "edrawings");
    assert_eq!(summary.container_kind.as_str(), "zip");
    let primary = summary.dialects().unwrap().primary();
    assert_eq!(primary.dialect().as_str(), "edrawings:hsf-19-10");
    assert_eq!(primary.admission(), &Admission::Admitted);
    assert!(summary.losses.is_empty());

    let rows = summary
        .entries
        .iter()
        .map(|entry| (entry.name.as_str(), entry.role))
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            ("eModel", ContainerRole::ModelData),
            ("preview.jpg", ContainerRole::PreviewImage),
            ("OLE", ContainerRole::Opaque),
            ("scene.xml", ContainerRole::Auxiliary),
            ("materials.xml", ContainerRole::MaterialTexture),
            ("FileProperties.xml", ContainerRole::Properties),
        ]
    );
    let model = summary.entries.first().unwrap();
    assert_eq!(
        model.attributes.get("hsf_version").map(String::as_str),
        Some("19.10")
    );
}

#[test]
fn inspect_of_an_unknown_stream_version_names_the_rules_it_borrows() {
    let member = emodel_with("20.00", &[], &zlib_stored(b"x"), &[]);
    let summary = inspect(&package_of(&member, &[])).unwrap();
    let primary = summary.dialects().unwrap().primary();
    assert_eq!(primary.dialect().as_str(), "edrawings:unknown");
    assert_eq!(
        primary.using().as_ref().map(DialectId::as_str),
        Some("edrawings:hsf-19-10")
    );
    assert_eq!(
        summary
            .losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [EdrawingsLossCode::SourceDialectUnverified.kind()]
    );
}

#[test]
fn inspect_reports_a_model_member_whose_wrapper_does_not_read() {
    let summary = inspect(&package_of(b"not a stream", &[])).unwrap();
    let primary = summary.dialects().unwrap().primary();
    assert_eq!(primary.dialect().as_str(), "edrawings:unknown");
    let model = summary.entries.first().unwrap();
    assert!(model.attributes.contains_key("wrapper_error"));
}

#[test]
fn decode_classifies_the_package_and_gives_up_a_stream_with_an_unknown_opcode() {
    let package = part_package(b"synth\x7ftic model stream");
    let result = decode(&package).unwrap();

    let source = result.ir().source.as_ref().unwrap();
    let primary = source.dialect().unwrap();
    assert_eq!(primary.dialect().as_str(), "edrawings:hsf-19-10");
    assert_eq!(primary.admission(), &Admission::Admitted);
    assert_eq!(
        source
            .attributes
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect::<Vec<_>>(),
        [
            ("hsf_version", "19.10"),
            ("member_count", "4"),
            ("model_stream_bytes", "22"),
        ]
    );

    assert!(!result.report().geometry_transferred());
    assert_eq!(
        loss_kinds(&result),
        [cadmpeg_ir::unknown::part::record_undecoded_kind()]
    );
    let note = result.report().losses.first().unwrap();
    assert!(
        note.message.contains("0x7f") && note.message.contains('5'),
        "{}",
        note.message
    );
    assert!(result.ir().geometry.bodies.is_empty());

    let report = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    assert!(report.is_ok(), "{report:?}");

    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    let pinned = decode_with(&package, &options).unwrap();
    assert_eq!(
        loss_kinds(&pinned),
        [cadmpeg_ir::unknown::part::record_undecoded_kind()]
    );
}

#[test]
fn container_depth_decode_skips_the_model_stream() {
    let result = decode_container(&part_package(b"body")).unwrap();
    assert!(!result.report().geometry_transferred());
    assert!(loss_kinds(&result).is_empty());
}

#[test]
fn an_unknown_stream_version_decodes_with_the_rules_of_a_known_one() {
    let member = emodel_with("20.00", &[], &zlib_stored(b"z"), &[0]);
    let result = decode(&package_of(&member, &[])).unwrap();
    let primary = result.ir().source.as_ref().unwrap().dialect().unwrap();
    assert_eq!(primary.dialect().as_str(), "edrawings:unknown");
    assert_eq!(
        loss_kinds(&result),
        [
            EdrawingsLossCode::SourceDialectUnverified.kind(),
            EdrawingsLossCode::ModelNoGeometry.kind(),
        ]
    );
}

#[test]
fn bytes_after_the_zlib_stream_are_charged_unless_they_are_the_observed_tail() {
    let member = emodel_with("19.10", &[], &zlib_stored(b"z"), &[0, 1, 2]);
    let result = decode(&package_of(&member, &[])).unwrap();
    assert_eq!(
        loss_kinds(&result),
        [
            EdrawingsLossCode::StreamTrailingBytes.kind(),
            EdrawingsLossCode::ModelNoGeometry.kind(),
        ]
    );
}

#[test]
fn a_truncated_zlib_stream_gives_up_the_model_member() {
    let member = emodel(&[9_u8; 200]);
    let cut = member[..member.len() - 8].to_vec();
    let package = package_of(&cut, &[]);
    let result = decode(&package).unwrap();
    assert_eq!(
        loss_kinds(&result),
        [cadmpeg_ir::unknown::part::record_unreadable_kind()]
    );
    let note = result.report().losses.first().unwrap();
    assert_eq!(
        note.code,
        cadmpeg_ir::unknown::part::record_unreadable_kind()
    );
    assert!(note.message.contains("eModel"), "{}", note.message);
    assert!(!result.report().geometry_transferred());

    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    let failure = EdrawingsCodec
        .decode(&mut Cursor::new(package), &options)
        .expect_err("a pinned decode refuses an unreadable model member");
    let cadmpeg_ir::codec::DecodeFailure::StrictRejected { rejection } = &failure else {
        panic!("expected a strict rejection, got {failure:?}");
    };
    assert_eq!(
        rejection.loss().code,
        cadmpeg_ir::unknown::part::record_unreadable_kind()
    );
}

#[test]
fn an_expansion_past_the_session_cap_is_a_resource_refusal() {
    use cadmpeg_core::decode::LimitScope;

    let mut options = DecodeOptions::default();
    options.policy.limits.max_decompressed_bytes_total = 128;
    let error = decode_with(&part_package(&[3_u8; 4096]), &options).unwrap_err();
    assert!(
        matches!(error, CodecError::ResourceLimit(limit) if limit.scope == LimitScope::Session),
        "{error}"
    );
}

#[test]
fn hostile_packages_are_errors_and_never_panics() {
    let not_edrawings = stored_archive(&[("readme.txt", b"text")]);
    assert!(matches!(
        decode(&not_edrawings),
        Err(CodecError::WrongFormat(_))
    ));
    assert!(matches!(
        inspect(&not_edrawings),
        Err(CodecError::WrongFormat(_))
    ));

    let package = part_package(b"body");
    for len in [0, 1, 4, 30, 40, 100, package.len() / 2, package.len() - 1] {
        let cut = package.get(..len).unwrap();
        let (decoded, inspected) = (decode(cut), inspect(cut));
        if len <= MIN_HEADER_LEN {
            if len == MIN_HEADER_LEN {
                assert!(
                    matches!(decoded, Err(CodecError::WrongFormat(_)))
                        && matches!(inspected, Err(CodecError::WrongFormat(_))),
                    "{len}: decoded={decoded:?} inspected={inspected:?}"
                );
            } else {
                assert!(
                    matches!(decoded, Err(CodecError::Malformed(_)))
                        && matches!(inspected, Err(CodecError::Malformed(_))),
                    "{len}: decoded={decoded:?} inspected={inspected:?}"
                );
            }
        }
    }
    let empty = emodel_with("19.10", &[], &[], &[]);
    let result = decode(&package_of(&empty, &[])).unwrap();
    assert_eq!(
        loss_kinds(&result),
        [cadmpeg_ir::unknown::part::record_unreadable_kind()]
    );
}

#[test]
fn a_model_member_whose_wrapper_does_not_read_is_given_up_alone() {
    for (member, version) in [
        (&b"\xff\xff\xff\xff"[..], None),
        (b";; HSF V19.10 \nQ", Some("19.10")),
    ] {
        let package = package_of(member, &[]);
        let mut expected = Vec::new();
        if version.is_none() {
            expected.push(EdrawingsLossCode::SourceDialectUnverified.kind());
        }
        let container = decode_container(&package).unwrap();
        assert_eq!(loss_kinds(&container), expected);
        expected.push(cadmpeg_ir::unknown::part::record_unreadable_kind());
        let result = decode(&package).unwrap();
        assert_eq!(loss_kinds(&result), expected);
        for result in [&container, &result] {
            assert_eq!(
                result
                    .ir()
                    .source
                    .as_ref()
                    .unwrap()
                    .attributes
                    .get(&cadmpeg_core::nonblank_const!("hsf_version"))
                    .map(String::as_str),
                version
            );
        }
    }
}

#[test]
fn members_recovered_from_local_headers_are_charged() {
    let package = part_package(b"z");
    let cut = cadmpeg_test_support::zip_fixture::local_members(&package);
    let result = decode(cut).unwrap();
    assert_eq!(
        loss_kinds(&result),
        [
            EdrawingsLossCode::ContainerDirectoryRecovered.kind(),
            EdrawingsLossCode::ModelNoGeometry.kind(),
        ]
    );
    let summary = inspect(cut).unwrap();
    assert_eq!(summary.losses.len(), 1);
}

#[test]
fn prefixed_package_bare_stream_and_header_attributes_decode() {
    let mut header = vec![b'['];
    let mut payload = vec![0xbe];
    for text in [
        b"2026-01.00".as_slice(),
        b"SWeModels-34.1.1.0011-2026013",
        b"",
        b"",
    ] {
        payload.push(u8::try_from(text.len()).unwrap());
        payload.extend_from_slice(text);
    }
    payload.push(1);
    payload.extend_from_slice(&[0_u8; 64]);
    payload.extend_from_slice(&51_u32.to_le_bytes());
    payload.push(1);
    payload.extend_from_slice(&[0_u8; 16]);
    payload.push(0);
    payload.push(16);
    payload.extend_from_slice(&[0x11_u8; 16]);
    payload.push(16);
    payload.extend_from_slice(&[0x22_u8; 16]);
    payload.push(8);
    payload.extend_from_slice(b"Config-0");
    payload.extend_from_slice(&[1, 0, 3]);
    payload.extend_from_slice(b"51;");
    payload.push(0);
    payload.push(24);
    payload.extend_from_slice(&[0x33_u8; 24]);
    payload.extend_from_slice(&[0_u8; 48]);
    let declared = u32::try_from(payload.len()).unwrap() - 2;
    header.extend_from_slice(&declared.to_le_bytes());
    header.extend_from_slice(&payload);
    header.push(b']');
    header.push(b'z');

    let mut records = vec![b'I'];
    records.extend_from_slice(&0x8004_u32.to_le_bytes());
    records.extend_from_slice(&[b'B', 0, 0]);
    for value in crate::test_support::DEFAULT_BOUNDS {
        records.extend_from_slice(&value.to_le_bytes());
    }
    let model = emodel_with("20.90", &records, &zlib_stored(&header), &[0]);
    let pkg = crate::test_support::prefixed(&package_of(
        &model,
        &[
            ("preview.png", b"\x89PNG"),
            ("attachments.xml", b"<Attachments/>"),
            ("Attachments.zip", b"zip"),
            ("AttachmentPreviews\\item.jpg", b"\xff\xd8"),
            ("allreviews.markup", b"markup"),
            ("allreviews.markup", b"markup"),
        ],
    ));

    let summary = inspect(&pkg).unwrap();
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "edrawings:hsf-20-90"
    );
    assert!(summary.losses.is_empty());
    assert!(summary.notes.iter().any(|note| note.contains("92 byte")));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "preview.png" && e.role == ContainerRole::PreviewImage));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "attachments.xml" && e.role == ContainerRole::Manifest));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "Attachments.zip" && e.role == ContainerRole::NestedArchive));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "AttachmentPreviews\\item.jpg" && e.role == ContainerRole::Thumbnail));
    assert_eq!(
        summary
            .entries
            .iter()
            .filter(|e| e.name == "allreviews.markup" && e.role == ContainerRole::Auxiliary)
            .count(),
        2
    );

    let decoded = decode(&pkg).unwrap();
    let attrs = &decoded.ir().source.as_ref().unwrap().attributes;
    assert_eq!(
        attrs.get("hsf_writer").map(String::as_str),
        Some("2026-01.00")
    );
    assert_eq!(
        attrs.get("hsf_build").map(String::as_str),
        Some("SWeModels-34.1.1.0011-2026013")
    );
    assert_eq!(attrs.get("hsf_revision").map(String::as_str), Some("51"));

    let raw_summary = inspect(&model).unwrap();
    assert_eq!(raw_summary.container_kind.as_str(), "stream");
    assert_eq!(raw_summary.entries.len(), 1);
    let raw_decoded = decode(&model).unwrap();
    assert_eq!(
        raw_decoded
            .ir()
            .source
            .as_ref()
            .unwrap()
            .attributes
            .get("hsf_revision")
            .map(String::as_str),
        Some("51")
    );
}
