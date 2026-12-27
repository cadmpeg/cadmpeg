// SPDX-License-Identifier: Apache-2.0
//! The packages that the CAx-IF File Compression recommended practice names.

use std::io::Cursor;

use cadmpeg_core::decode::{InspectOptions, ResourceDimension};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions, DecodeResult};
use cadmpeg_ir::DecodeFailure;
use cadmpeg_test_support::detection::confidence;
use cadmpeg_test_support::zip_fixture::{
    archive, deflate_stored_block, gzip_member, stored_archive, RawEntry,
};

use crate::test_support::exchange::decode_source;
use crate::StepCodec;

const DEFLATE: u16 = 8;
const PART: &[u8] = include_bytes!("../../../tests/fixtures/ap242_geometry.p21");
const ASSEMBLY: &[u8] = include_bytes!("../../../tests/fixtures/ap242_assembly.p21");
const INDEX: &[u8] = b"; root file of the STEP archive\n[root files]\nNames = \"root_assy.stp\"\n";

fn deflated(name: &str, plain: &[u8]) -> RawEntry {
    RawEntry::compressed(name, DEFLATE, &deflate_stored_block(plain), plain)
}

fn refusal(bytes: &[u8]) -> CodecError {
    let codec = StepCodec::default();
    let inspected = codec
        .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
        .expect_err("inspect refuses the package");
    let DecodeFailure::Codec(decoded) = codec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect_err("decode refuses the package")
    else {
        panic!("the codec refuses the package");
    };
    assert_eq!(inspected.to_string(), decoded.to_string());
    decoded
}

/// The document with the facts of its container taken out.
fn content(decoded: &DecodeResult) -> serde_json::Value {
    let mut document = cadmpeg_core::serde_erase::json::to_value(decoded.ir()).expect("document");
    let attributes = document["source"]["attributes"]
        .as_object_mut()
        .expect("source attributes");
    attributes.remove("container_kind");
    attributes.remove("archive_root");
    document
}

#[test]
fn every_package_decodes_to_the_document_of_its_root_exchange() {
    let packages = [
        ("gzip", gzip_member(PART), "iso-10303-21-gzip", None),
        (
            "root that Part 21 names",
            archive(&[
                deflated("other.stp", ASSEMBLY),
                deflated("ISO-10303.p21", PART),
            ]),
            "iso-10303-21-zip",
            Some("ISO-10303.p21"),
        ),
        (
            "one deflated member",
            archive(&[deflated("bracket.stp", PART)]),
            "iso-10303-21-zip",
            Some("bracket.stp"),
        ),
        (
            "one member in a folder with other files",
            archive(&[
                RawEntry::stored("model/", b""),
                RawEntry::stored("readme.txt", b"about ISO-10303-21; files"),
                deflated("model/bracket.p21", PART),
                RawEntry::stored("model/bracket.step.bak", b"no exchange"),
            ]),
            "iso-10303-21-zip",
            Some("model/bracket.p21"),
        ),
        (
            "archive with an index",
            archive(&[
                deflated("part.stp", ASSEMBLY),
                RawEntry::stored("stpa.ini", INDEX),
                deflated("root_assy.stp", PART),
            ]),
            "iso-10303-21-zip",
            Some("root_assy.stp"),
        ),
    ];
    let plain = decode_source(PART);
    for (package, bytes, kind, root) in packages {
        let decoded = decode_source(&bytes);
        assert_eq!(content(&decoded), content(&plain), "{package}");
        assert_eq!(decoded.report().losses, plain.report().losses, "{package}");
        let attributes = &decoded.ir().source.as_ref().expect("source").attributes;
        assert_eq!(attributes["container_kind"], kind, "{package}");
        assert_eq!(
            attributes.get("archive_root").map(String::as_str),
            root,
            "{package}"
        );
        let summary = StepCodec::default()
            .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
            .expect("inspect");
        assert_eq!(summary.container_kind, kind, "{package}");
        let roots: Vec<_> = summary
            .entries
            .iter()
            .filter(|entry| entry.role.as_str() == "root-exchange")
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(roots, Vec::from_iter(root), "{package}");
    }
}

#[test]
fn detection_reads_the_start_of_a_gzip_stream_and_the_names_of_a_zip() {
    let codec = StepCodec::default();
    let part = gzip_member(PART);
    assert_eq!(confidence(&codec, &part), Confidence::Medium);
    assert_eq!(confidence(&codec, &part[..200]), Confidence::Medium);
    assert_eq!(confidence(&codec, &gzip_member(b"a text")), Confidence::No);
    for (members, expected) in [
        (["part.stp", "stpa.ini"], Confidence::Medium),
        (["part.stp", "STPA.INI"], Confidence::Medium),
        (["part.stp", "folder/stpa.ini"], Confidence::Low),
        (["part.stp", "part.txt"], Confidence::Low),
    ] {
        let bytes = stored_archive(&members.map(|name| (name, PART)));
        assert_eq!(confidence(&codec, &bytes), expected, "{members:?}");
        assert_eq!(
            codec.is_package(&members),
            expected == Confidence::Medium,
            "{members:?}"
        );
    }
}

#[test]
fn a_package_member_is_known_by_its_first_bytes() {
    let codec = StepCodec::default();
    assert!(codec.is_package_member("data.bin", Some(PART)));
    assert!(!codec.is_package_member("part.stp", Some(b"solid ascii")));
    assert!(codec.is_package_member("folder/part.STP", None));
    assert!(!codec.is_package_member("part.txt", None));
}

#[test]
fn a_package_with_several_roots_is_refused_with_their_names() {
    let two_members = stored_archive(&[("left.stp", PART), ("folder/right.p21", PART)]);
    let two_names = stored_archive(&[
        (
            "stpa.ini",
            b"[root files]\nNames = \"left.stp\" \"folder/right.p21\"\n",
        ),
        ("left.stp", PART),
        ("folder/right.p21", PART),
    ]);
    for bytes in [two_members, two_names] {
        let CodecError::NotImplemented(message) = refusal(&bytes) else {
            panic!("a package with two roots is not readable");
        };
        assert!(message.contains("left.stp"), "{message}");
        assert!(message.contains("folder/right.p21"), "{message}");
    }

    let names: Vec<_> = (0..40).map(|index| format!("part{index:02}.stp")).collect();
    let members: Vec<_> = names.iter().map(|name| (name.as_str(), PART)).collect();
    let CodecError::NotImplemented(message) = refusal(&stored_archive(&members)) else {
        panic!("a package with many roots is not readable");
    };
    assert!(message.contains("part15.stp"), "{message}");
    assert!(!message.contains("part16.stp"), "{message}");
    assert!(message.contains("40 root exchanges"), "{message}");
}

#[test]
fn an_index_without_a_present_root_is_malformed() {
    for index in [
        INDEX,
        b"[root files]\n",
        b"[root files]\nNames = \"../root_assy.stp\"\n",
    ] {
        let bytes = stored_archive(&[("stpa.ini", index), ("part.stp", PART)]);
        assert!(matches!(refusal(&bytes), CodecError::Malformed(_)));
    }
}

#[test]
fn an_unsafe_member_path_is_malformed_for_every_root() {
    for root in ["ISO-10303.p21", "part.stp"] {
        for path in ["../outside.bin", "folder/../../outside.bin"] {
            let bytes = stored_archive(&[(root, PART), (path, b"outside")]);
            assert!(
                matches!(refusal(&bytes), CodecError::Malformed(_)),
                "{root} {path}"
            );
        }
    }
}

#[test]
fn an_encrypted_root_is_refused_as_encrypted() {
    let index_root = archive(&[
        RawEntry::stored("stpa.ini", INDEX),
        deflated("root_assy.stp", PART).with_flags(1),
    ]);
    let sole_member = archive(&[deflated("part.stp", PART).with_flags(1)]);
    for bytes in [index_root, sole_member] {
        assert!(matches!(
            refusal(&bytes),
            CodecError::NotImplemented(message) if message.contains("encrypted ZIP entry")
        ));
    }
}

#[test]
fn a_damaged_gzip_stream_is_malformed() {
    let whole = gzip_member(PART);
    for end in [8, 200, whole.len() - 8, whole.len() - 1] {
        assert!(
            matches!(refusal(&whole[..end]), CodecError::Malformed(_)),
            "{end} bytes"
        );
    }
    assert!(matches!(
        refusal(&gzip_member(b"a text")),
        CodecError::WrongFormat(_)
    ));
}

#[test]
fn a_root_that_expands_beyond_the_session_limit_is_refused() {
    let limit = cadmpeg_core::decode::u64_from_index(PART.len()) - 1;
    let mut options = DecodeOptions::default();
    options.policy.limits.max_decompressed_bytes_total = limit;
    let packages = [
        gzip_member(PART),
        archive(&[deflated("part.stp", PART)]),
        archive(&[deflated("ISO-10303.p21", PART)]),
        archive(&[
            RawEntry::stored("stpa.ini", INDEX),
            deflated("root_assy.stp", PART),
        ]),
    ];
    for bytes in packages {
        let failure = StepCodec::default()
            .decode(&mut Cursor::new(bytes), &options)
            .expect_err("the root is larger than the limit");
        assert!(
            matches!(
                &failure,
                DecodeFailure::Codec(CodecError::ResourceLimit(refused))
                    if refused.dimension == ResourceDimension::DecompressedBytes
            ),
            "{failure:?}"
        );
    }
}

#[test]
fn references_of_a_root_in_a_folder_resolve_from_that_folder() {
    let root = b"ISO-10303-21;HEADER;FILE_DESCRIPTION((''),'4;2');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;REFERENCE;#10=<parts/child.bin#target>;ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;";
    let bytes = stored_archive(&[
        ("model/root.stp", root),
        ("model/parts/child.bin", b"child"),
    ]);
    let summary = StepCodec::default()
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect");
    assert!(summary
        .notes
        .iter()
        .any(|note| note == "internal resource #10 -> model/parts/child.bin#target"));
}

#[test]
fn an_alternate_encoding_in_a_package_is_refused_by_name() {
    const XML: &[u8] = include_bytes!("../../parse/tests/data/ce03_part28_ap242.xml");
    let index = b"[root files]\nNames = \"root.xml\"\n";
    for bytes in [
        gzip_member(XML),
        stored_archive(&[("stpa.ini", index), ("root.xml", XML)]),
    ] {
        let CodecError::UnsupportedDialect { dialects, .. } = refusal(&bytes) else {
            panic!("the encoding is not readable");
        };
        assert_eq!(dialects.primary().dialect().as_str(), "step:part28-xml");
    }
}

#[test]
fn a_bo_model_xml_in_a_package_decodes() {
    const XML: &[u8] = include_bytes!("../../parse/tests/data/bm01_ap242_bo_model_ed2.stpx");
    let index = b"[root files]\nNames = \"root.stpx\"\n";
    for bytes in [
        gzip_member(XML),
        stored_archive(&[("stpa.ini", index), ("root.stpx", XML)]),
        stored_archive(&[("model.stpx", XML)]),
    ] {
        let decoded = StepCodec::default()
            .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
            .expect("packaged AP242 XML decodes");
        assert_eq!(
            decoded
                .ir()
                .source
                .as_ref()
                .expect("source meta")
                .dialects()
                .expect("dialects")
                .primary()
                .dialect()
                .as_str(),
            "step:ap242-bo-model-xml"
        );
    }
}
