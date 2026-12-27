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

fn minimal_part_with_product(product_id: &str, reference_uri: Option<&str>) -> Vec<u8> {
    let reference = reference_uri
        .map(|uri| format!("REFERENCE;#10=<{uri}>;ENDSEC;"))
        .unwrap_or_default();
    format!(
        "ISO-10303-21;\
         HEADER;\
         FILE_DESCRIPTION(('multi-root'),'4;2');\
         FILE_NAME('{product_id}','2026-01-01T00:00:00',(''),(''),'','','');\
         FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\
         ENDSEC;\
         {reference}\
         DATA;\
         #1=APPLICATION_CONTEXT('managed model based 3d engineering');\
         #2=APPLICATION_PROTOCOL_DEFINITION('international standard','ap242_managed_model_based_3d_engineering',2022,#1);\
         #3=PRODUCT('{product_id}','{product_id}','',(#4));\
         #4=PRODUCT_CONTEXT('',#1,'mechanical');\
         #5=PRODUCT_DEFINITION_FORMATION('1','',#3);\
         #6=PRODUCT_DEFINITION('design','',#5,#7);\
         #7=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');\
         ENDSEC;\
         END-ISO-10303-21;"
    )
    .into_bytes()
}

fn part_numbers(decoded: &DecodeResult) -> Vec<String> {
    decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .filter_map(|def| def.part_number.clone())
        .collect()
}

fn excluded_root_losses(losses: &[cadmpeg_ir::report::loss::LossNote]) -> Vec<&str> {
    losses
        .iter()
        .filter(|loss| loss.code == crate::loss::StepLossCode::ContainerRootExcluded.kind())
        .map(|loss| loss.message.as_str())
        .collect()
}

fn refusal_for_root(bytes: &[u8], root_name: &str) -> CodecError {
    let codec = StepCodec::default();
    let inspected = codec
        .inspect_root(
            &mut Cursor::new(bytes),
            root_name,
            &InspectOptions::default(),
        )
        .expect_err("inspect_root refuses the root");
    let DecodeFailure::Codec(decoded) = codec
        .decode_root(
            &mut Cursor::new(bytes),
            root_name,
            &DecodeOptions::default(),
        )
        .expect_err("decode_root refuses the root")
    else {
        panic!("the codec refuses the root");
    };
    assert_eq!(inspected.to_string(), decoded.to_string());
    decoded
}

#[test]
fn multi_root_stpa_lists_choices_keeps_default_ambiguity_and_selects_each_root() {
    use crate::{ArchiveRootChoice, ArchiveRootKind, ArchiveRootSource};

    let root_a = minimal_part_with_product("ROOT_ALPHA", Some("parts/top.bin#shape"));
    let root_b = minimal_part_with_product("ROOT_BETA", Some("parts/child.bin#shape"));
    let bytes = stored_archive(&[
        (
            "stpa.ini",
            b"[root files]\nNames = \"a.stp\" \"sub/b.stp\"\n",
        ),
        ("a.stp", &root_a),
        ("parts/top.bin", b"top"),
        ("sub/b.stp", &root_b),
        ("sub/parts/child.bin", b"child"),
    ]);
    let codec = StepCodec::default();

    // 1. Listing choices succeeds without decoding geometry.
    let roots = codec
        .list_archive_roots(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("list archive roots");
    assert_eq!(roots.source, ArchiveRootSource::StpaIndex);
    assert!(roots.duplicates.is_empty());
    assert_eq!(
        roots.choices,
        [
            ArchiveRootChoice {
                name: "a.stp".to_owned(),
                kind: ArchiveRootKind::Part21,
            },
            ArchiveRootChoice {
                name: "sub/b.stp".to_owned(),
                kind: ArchiveRootKind::Part21,
            },
        ]
    );

    // 2. Without a choice, the explicit ambiguity diagnostic stays intact.
    let CodecError::NotImplemented(message) = refusal(&bytes) else {
        panic!("expected ambiguity refusal without a selected root");
    };
    assert!(message.contains("a.stp"), "{message}");
    assert!(message.contains("sub/b.stp"), "{message}");

    // 3. Select each root, verify relative resolution, isolation, excluded loss,
    //    and encode/decode round-trip accounting.
    for (selected, excluded, kept_id, dropped_id, expected_note) in [
        (
            "a.stp",
            "sub/b.stp",
            "ROOT_ALPHA",
            "ROOT_BETA",
            "internal resource #10 -> parts/top.bin#shape",
        ),
        (
            "sub/b.stp",
            "a.stp",
            "ROOT_BETA",
            "ROOT_ALPHA",
            "internal resource #10 -> sub/parts/child.bin#shape",
        ),
    ] {
        let summary = codec
            .inspect_root(
                &mut Cursor::new(&bytes),
                selected,
                &InspectOptions::default(),
            )
            .expect("inspect selected root");
        assert!(
            summary.notes.iter().any(|note| note == expected_note),
            "{selected}: {:?}",
            summary.notes
        );
        let summary_excluded = excluded_root_losses(&summary.losses);
        assert_eq!(
            summary_excluded.len(),
            1,
            "{selected}: {summary_excluded:?}"
        );
        assert!(
            summary_excluded[0].contains(excluded) && summary_excluded[0].contains(selected),
            "{summary_excluded:?}"
        );

        let decoded = codec
            .decode_root(
                &mut Cursor::new(&bytes),
                selected,
                &DecodeOptions::default(),
            )
            .expect("decode selected root");
        let source = decoded.ir().source.as_ref().expect("source metadata");
        assert_eq!(source.attributes["archive_root"], selected);
        assert!(
            decoded
                .report()
                .notes
                .iter()
                .any(|note| note == expected_note),
            "{selected}: {:?}",
            decoded.report().notes
        );
        let products = part_numbers(&decoded);
        assert!(
            products.iter().any(|id| id == kept_id),
            "{selected}: {products:?}"
        );
        assert!(
            !products.iter().any(|id| id == dropped_id),
            "{selected}: {products:?}"
        );

        let decode_excluded = excluded_root_losses(&decoded.report().losses);
        assert_eq!(decode_excluded.len(), 1, "{selected}: {decode_excluded:?}");
        assert!(
            decode_excluded[0].contains(excluded) && decode_excluded[0].contains(selected),
            "{decode_excluded:?}"
        );

        // Round-trip the selected root through the Part 21 writer and back.
        let mut written = Vec::new();
        cadmpeg_ir::codec::write::Encoder::plan(
            &codec,
            cadmpeg_ir::codec::write::EncodeInput::new(decoded.ir(), None),
        )
        .expect("plan selected root export")
        .write_to(&mut written)
        .expect("write selected root");
        let round_tripped = codec
            .decode(&mut Cursor::new(&written), &DecodeOptions::default())
            .expect("decode round-tripped root");
        let rt_products = part_numbers(&round_tripped);
        assert!(
            rt_products.iter().any(|id| id == kept_id),
            "{selected}: {rt_products:?}"
        );
        assert!(
            !rt_products.iter().any(|id| id == dropped_id),
            "{selected}: {rt_products:?}"
        );
    }
}

#[test]
fn multi_root_error_cases_are_distinct() {
    use crate::{ArchiveRootChoice, ArchiveRootKind, ArchiveRootSource};

    const PART28_XML: &[u8] = include_bytes!("../../parse/tests/data/ce03_part28_ap242.xml");
    const HDF5_MAGIC: &[u8] = b"\x89HDF\r\n\x1a\n\x00\x00\x00\x00";
    const STPX_XML: &[u8] = include_bytes!("../../parse/tests/data/bm01_ap242_bo_model_ed2.stpx");

    let root_a = minimal_part_with_product("ROOT_ALPHA", None);
    let root_b = minimal_part_with_product("ROOT_BETA", None);
    let codec = StepCodec::default();

    // Missing declared root in archive alongside a present root.
    let missing_member = stored_archive(&[
        (
            "stpa.ini",
            b"[root files]\nNames = \"a.stp\" \"missing.stp\"\n",
        ),
        ("a.stp", &root_a),
    ]);
    let listed = codec
        .list_archive_roots(
            &mut Cursor::new(&missing_member),
            &InspectOptions::default(),
        )
        .expect("list roots with missing member");
    assert_eq!(listed.source, ArchiveRootSource::StpaIndex);
    assert_eq!(
        listed.choices,
        [
            ArchiveRootChoice {
                name: "a.stp".to_owned(),
                kind: ArchiveRootKind::Part21,
            },
            ArchiveRootChoice {
                name: "missing.stp".to_owned(),
                kind: ArchiveRootKind::Missing,
            },
        ]
    );
    let CodecError::Malformed(msg) = refusal_for_root(&missing_member, "missing.stp") else {
        panic!("missing declared root must be malformed");
    };
    assert!(msg.contains("which the archive does not have"), "{msg}");

    // Requested root not declared in stpa.ini (even when present in the archive).
    let two_roots = stored_archive(&[
        (
            "stpa.ini",
            b"[root files]\nNames = \"a.stp\" \"sub/b.stp\"\n",
        ),
        ("a.stp", &root_a),
        ("sub/b.stp", &root_b),
        ("extra.stp", &root_b),
    ]);
    let CodecError::Malformed(msg) = refusal_for_root(&two_roots, "extra.stp") else {
        panic!("undeclared root must be malformed");
    };
    assert!(msg.contains("does not declare"), "{msg}");
    assert!(msg.contains("a.stp") && msg.contains("sub/b.stp"), "{msg}");

    // Unsafe requested root path.
    let CodecError::Malformed(msg) = refusal_for_root(&two_roots, "../outside.stp") else {
        panic!("unsafe requested root path must be malformed");
    };
    assert!(msg.contains("unsafe STEP ZIP root path"), "{msg}");

    // Repeated root names in stpa.ini are distinct from ambiguity and missing names.
    let repeated = stored_archive(&[
        (
            "stpa.ini",
            b"[root files]\nNames = \"a.stp\" \"sub/b.stp\" \"a.stp\"\n",
        ),
        ("a.stp", &root_a),
        ("sub/b.stp", &root_b),
    ]);
    let listed = codec
        .list_archive_roots(&mut Cursor::new(&repeated), &InspectOptions::default())
        .expect("list roots with duplicates");
    assert_eq!(listed.choices.len(), 2);
    assert_eq!(listed.duplicates, ["a.stp"]);
    let CodecError::Malformed(default_msg) = refusal(&repeated) else {
        panic!("repeated root names must be malformed, not ambiguous NotImplemented");
    };
    assert!(default_msg.contains("repeats root file"), "{default_msg}");
    assert!(default_msg.contains("a.stp"), "{default_msg}");
    let CodecError::Malformed(selected_msg) = refusal_for_root(&repeated, "a.stp") else {
        panic!("repeated root names must also refuse root selection");
    };
    assert!(selected_msg.contains("repeats root file"), "{selected_msg}");

    // Recognized but unsupported root types (Part 28 XML and Part 26 HDF5).
    let mixed = stored_archive(&[
        (
            "stpa.ini",
            b"[root files]\nNames = \"a.stp\" \"p28.xml\" \"p26.h5\"\n",
        ),
        ("a.stp", &root_a),
        ("p28.xml", PART28_XML),
        ("p26.h5", HDF5_MAGIC),
    ]);
    let listed = codec
        .list_archive_roots(&mut Cursor::new(&mixed), &InspectOptions::default())
        .expect("list roots with unsupported encodings");
    assert_eq!(
        listed.choices,
        [
            ArchiveRootChoice {
                name: "a.stp".to_owned(),
                kind: ArchiveRootKind::Part21,
            },
            ArchiveRootChoice {
                name: "p28.xml".to_owned(),
                kind: ArchiveRootKind::Part28Xml,
            },
            ArchiveRootChoice {
                name: "p26.h5".to_owned(),
                kind: ArchiveRootKind::Part26Hdf5,
            },
        ]
    );
    assert!(matches!(refusal(&mixed), CodecError::NotImplemented(_)));
    let CodecError::UnsupportedDialect { dialects, .. } = refusal_for_root(&mixed, "p28.xml")
    else {
        panic!("Part 28 XML root must fail with UnsupportedDialect");
    };
    assert_eq!(dialects.primary().dialect().as_str(), "step:part28-xml");
    let CodecError::UnsupportedDialect { dialects, .. } = refusal_for_root(&mixed, "p26.h5") else {
        panic!("Part 26 HDF5 root must fail with UnsupportedDialect");
    };
    assert_eq!(dialects.primary().dialect().as_str(), "step:part26-hdf5");

    let decoded_a = codec
        .decode_root(&mut Cursor::new(&mixed), "a.stp", &DecodeOptions::default())
        .expect("valid Part 21 root decodes beside unsupported roots");
    let excluded = excluded_root_losses(&decoded_a.report().losses);
    assert_eq!(excluded.len(), 2, "{excluded:?}");
    assert!(excluded[0].contains("p28.xml"));
    assert!(excluded[1].contains("p26.h5"));

    // Selecting an AP242 BO-Model XML root beside a Part 21 root reports the excluded root.
    let mixed_stpx = stored_archive(&[
        (
            "stpa.ini",
            b"[root files]\nNames = \"model.stpx\" \"a.stp\"\n",
        ),
        ("model.stpx", STPX_XML),
        ("a.stp", &root_a),
    ]);
    let stpx_roots = codec
        .list_archive_roots(&mut Cursor::new(&mixed_stpx), &InspectOptions::default())
        .expect("list stpx and p21 roots");
    assert_eq!(stpx_roots.choices[0].kind, ArchiveRootKind::Ap242BoModelXml);
    let stpx_decoded = codec
        .decode_root(
            &mut Cursor::new(&mixed_stpx),
            "model.stpx",
            &DecodeOptions::default(),
        )
        .expect("decode selected stpx root");
    let stpx_excluded = excluded_root_losses(&stpx_decoded.report().losses);
    assert_eq!(stpx_excluded.len(), 1);
    assert!(stpx_excluded[0].contains("a.stp"));
}

#[test]
fn root_selection_supports_archive_scan_and_preserves_single_file_and_limits() {
    use crate::{ArchiveRootKind, ArchiveRootSource};

    let root_a = minimal_part_with_product("ROOT_ALPHA", None);
    let root_b = minimal_part_with_product("ROOT_BETA", None);
    let codec = StepCodec::default();

    // ArchiveScan (no stpa.ini, no ISO-10303.p21).
    let scanned = stored_archive(&[("a.stp", &root_a), ("sub/b.stp", &root_b)]);
    let listed = codec
        .list_archive_roots(&mut Cursor::new(&scanned), &InspectOptions::default())
        .expect("list scanned roots");
    assert_eq!(listed.source, ArchiveRootSource::ArchiveScan);
    assert_eq!(listed.choices.len(), 2);
    let decoded = codec
        .decode_root(
            &mut Cursor::new(&scanned),
            "sub/b.stp",
            &DecodeOptions::default(),
        )
        .expect("decode scanned root");
    assert!(part_numbers(&decoded).iter().any(|id| id == "ROOT_BETA"));
    assert!(!part_numbers(&decoded).iter().any(|id| id == "ROOT_ALPHA"));
    assert_eq!(excluded_root_losses(&decoded.report().losses).len(), 1);

    // Annex A.4 (ISO-10303.p21).
    let annex = stored_archive(&[("ISO-10303.p21", &root_a)]);
    let annex_roots = codec
        .list_archive_roots(&mut Cursor::new(&annex), &InspectOptions::default())
        .expect("list Annex A.4 root");
    assert_eq!(annex_roots.source, ArchiveRootSource::AnnexA4);
    assert_eq!(annex_roots.choices.len(), 1);
    assert_eq!(annex_roots.choices[0].kind, ArchiveRootKind::Part21);
    assert!(matches!(
        refusal_for_root(&annex, "other.stp"),
        CodecError::Malformed(msg) if msg.contains("Annex A.4 root")
    ));

    // Single-file (bare and GZIP) paths stay distinct and preserved.
    for single in [PART.to_vec(), gzip_member(PART)] {
        let roots = codec
            .list_archive_roots(&mut Cursor::new(&single), &InspectOptions::default())
            .expect("list single stream");
        assert_eq!(roots.source, ArchiveRootSource::SingleStream);
        assert!(roots.choices.is_empty());
        assert!(matches!(
            refusal_for_root(&single, "a.stp"),
            CodecError::WrongFormat(_)
        ));
    }

    // Bounded archive limits apply to list_archive_roots and decode_root.
    // `list_archive_roots` uses bounded prefix probes for member classification,
    // so it succeeds even when the full deflated root exceeds the decode budget,
    // while still refusing an oversized deflated `stpa.ini` index.
    let bounded = archive(&[
        RawEntry::stored("stpa.ini", b"[root files]\nNames = \"a.stp\" \"b.stp\"\n"),
        deflated("a.stp", PART),
        deflated("b.stp", ASSEMBLY),
    ]);
    let mut inspect_opts = InspectOptions::default();
    inspect_opts.limits.max_decompressed_bytes_total =
        cadmpeg_core::decode::u64_from_index(PART.len()) - 1;
    let listed = codec
        .list_archive_roots(&mut Cursor::new(&bounded), &inspect_opts)
        .expect("list_archive_roots probes only bounded prefixes");
    assert_eq!(listed.choices.len(), 2);

    let index_bytes = b"[root files]\nNames = \"a.stp\" \"b.stp\"\n";
    let bounded_index = archive(&[
        deflated("stpa.ini", index_bytes),
        deflated("a.stp", PART),
        deflated("b.stp", ASSEMBLY),
    ]);
    let mut index_opts = InspectOptions::default();
    index_opts.limits.max_decompressed_bytes_total =
        cadmpeg_core::decode::u64_from_index(index_bytes.len()) - 1;
    let err = codec
        .list_archive_roots(&mut Cursor::new(&bounded_index), &index_opts)
        .expect_err("list_archive_roots enforces decompression limit on stpa.ini");
    assert!(
        matches!(
            err,
            CodecError::ResourceLimit(refused)
                if refused.dimension == ResourceDimension::DecompressedBytes
        ),
        "{err:?}"
    );

    let mut decode_opts = DecodeOptions::default();
    decode_opts.policy.limits.max_decompressed_bytes_total =
        inspect_opts.limits.max_decompressed_bytes_total;
    let failure = codec
        .decode_root(&mut Cursor::new(&bounded), "a.stp", &decode_opts)
        .expect_err("decode_root enforces decompression limit");
    assert!(
        matches!(
            failure,
            DecodeFailure::Codec(CodecError::ResourceLimit(refused))
                if refused.dimension == ResourceDimension::DecompressedBytes
        ),
        "{failure:?}"
    );
}
