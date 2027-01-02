// SPDX-License-Identifier: Apache-2.0
//! Boundary integration and disambiguation tests for [`CoCreateCodec`].

use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, WholeInput,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;
use cadmpeg_test_support::detection::confidence;
use cadmpeg_test_support::zip_fixture::stored_archive;

use crate::loss::CoCreateLossCode;
use crate::test_support::{
    corrupt_central_directory_pkg_zip, generic_tar_archive, gzip_bytes, lzw_bytes,
    zip_bundle_archive, zip_single_pkg_archive, zip_single_sdpc_archive, BDL_STREAM, PKG_STREAM,
    SDAC_STREAM, SDPC_STREAM,
};
use crate::CoCreateCodec;

fn decode_with_depth(bytes: &[u8], depth: DecodeDepth) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    CoCreateCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode succeeds")
}

fn detect_whole(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).expect("root");
    let whole = WholeInput::of_source(root, &mut Cursor::new(bytes))
        .expect("length")
        .expect("whole input");
    let result = CoCreateCodec
        .detect_whole(&ctx, whole)
        .expect("detect_whole");
    ctx.finish_session().expect("session");
    result
}

#[test]
fn detects_all_cocreate_dialects_and_transports_at_high_confidence() {
    let pkg_gz = gzip_bytes(PKG_STREAM);
    let bdl_lzw = lzw_bytes(BDL_STREAM);
    let sdpc_gz = gzip_bytes(SDPC_STREAM);
    let sdac_lzw = lzw_bytes(SDAC_STREAM);
    let zip_bdl = zip_bundle_archive();
    let zip_sdpc = zip_single_sdpc_archive();
    let zip_pkg = zip_single_pkg_archive();

    let samples: &[(&str, &[u8])] = &[
        ("plain_pkg", PKG_STREAM),
        ("plain_bdl", BDL_STREAM),
        ("plain_sdpc", SDPC_STREAM),
        ("plain_sdac", SDAC_STREAM),
        ("gzip_pkg", &pkg_gz),
        ("lzw_bdl", &bdl_lzw),
        ("gzip_sdpc", &sdpc_gz),
        ("lzw_sdac", &sdac_lzw),
        ("zip_bdl", &zip_bdl),
        ("zip_sdpc", &zip_sdpc),
        ("zip_pkg", &zip_pkg),
        ("pesd_banner", b"PESD-Package 4.0\nunits: mm\n"),
        (
            "soliddesigner_banner",
            b"# SolidDesigner 2007 Package\nunits: mm\n",
        ),
        ("cocreate_banner", b"CoCreate Modeling 17.0\nunits: mm\n"),
        ("onespace_banner", b"OneSpace Designer 2006\nunits: mm\n"),
        (
            "creo_elements_direct",
            b"Creo Elements/Direct Modeling 20.5\nunits: mm\n",
        ),
        (
            "contents_with_corroboration",
            b"contents\nproduct: SolidDesigner 2007\nmember a.sdpc type=part size=4\n",
        ),
        (
            "pkg_record_with_corroboration",
            b"pkg_header 2.0\nproduct: CoCreate Modeling\nmember a.sdpc type=part size=4\n",
        ),
    ];

    for (label, bytes) in samples {
        assert_eq!(
            confidence(&CoCreateCodec, bytes),
            Confidence::High,
            "prefix detection for {label}"
        );
        assert_eq!(
            detect_whole(bytes),
            Confidence::High,
            "whole detection for {label}"
        );
    }
}

#[test]
fn disambiguates_against_creo_parametric_step_tar_generic_gzip_and_foreign_zips() {
    let gzipped_step = gzip_bytes(b"ISO-10303-21;\nHEADER;\nENDSEC;\nEND-ISO-10303-21;\n");
    let gzipped_text = gzip_bytes(b"hello world plain text\ncontents of readme\n");
    let lzw_text = lzw_bytes(b"plain text not cocreate at all\n");
    let tar = generic_tar_archive();
    let gzipped_tar = gzip_bytes(&tar);

    let non_zip_foreign: &[(&str, &[u8])] = &[
        ("creo_parametric_v1", b"#UGC:1 PART 100 200\nP_OBJECT\n"),
        ("creo_parametric_v2", b"#UGC:2 ASSEMBLY 400 800\n"),
        ("step_clear_text", b"ISO-10303-21;\nHEADER;\nENDSEC;\n"),
        ("gzipped_step", &gzipped_step),
        ("gzipped_text", &gzipped_text),
        ("lzw_text", &lzw_text),
        ("plain_tar", &tar),
        ("gzipped_tar", &gzipped_tar),
        ("xml_doc", b"<?xml version=\"1.0\"?><Model_3dxml/>"),
        ("dwf_legacy", b"(DWF V00.55)(Title 'Plan')(EndOfDWF)"),
        ("cadir_json", br#"{"schema_version":11}"#),
        (
            "plain_contents_word",
            b"contents\nchapter 1: introduction\n",
        ),
        ("plain_pkg_word", b"pkg install foo\n"),
        ("empty", b""),
    ];

    for (label, bytes) in non_zip_foreign {
        assert_eq!(
            confidence(&CoCreateCodec, bytes),
            Confidence::No,
            "prefix confidence must be No for {label}"
        );
        assert_eq!(
            detect_whole(bytes),
            Confidence::No,
            "whole confidence must be No for {label}"
        );
        let err = CoCreateCodec
            .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
            .expect_err("foreign stream refused");
        assert!(
            matches!(err, CodecError::WrongFormat(_)),
            "foreign stream {label} inspect must be WrongFormat, got {err:?}"
        );
    }

    let foreign_zips: &[(&str, Vec<u8>)] = &[
        (
            "dwf_v6",
            stored_archive(&[
                ("manifest.xml", b"<dwf:Manifest version=\"6.0\"/>"),
                ("com.autodesk.dwf.eModel_01/model.w3d", b";; HSF V10.00\n"),
            ]),
        ),
        (
            "3dxml",
            stored_archive(&[
                (
                    "Manifest.xml",
                    b"<Manifest><Root>Part.3dxml</Root></Manifest>",
                ),
                ("Part.3dxml", b"<Model_3dxml/>"),
            ]),
        ),
        (
            "scdoc",
            stored_archive(&[
                ("[Content_Types].xml", b"<Types/>"),
                ("SpaceClaim/document.xml", b"<Document/>"),
            ]),
        ),
        (
            "pvz",
            stored_archive(&[
                ("model.pvs", b"PV-PVS0304\0"),
                ("model.ol", b"DIV-OL09BL\0"),
            ]),
        ),
        (
            "fcstd",
            stored_archive(&[
                ("Document.xml", b"<Document/>"),
                ("GuiDocument.xml", b"<Gui/>"),
            ]),
        ),
        (
            "generic_zip",
            stored_archive(&[("readme.txt", b"hello world")]),
        ),
        (
            "generic_macos_pkg_zip",
            stored_archive(&[("installer.pkg", b"xar!not-cocreate-binary")]),
        ),
    ];

    for (label, bytes) in foreign_zips {
        assert_eq!(
            confidence(&CoCreateCodec, bytes),
            Confidence::Low,
            "prefix confidence for foreign ZIP {label}"
        );
        assert_eq!(
            detect_whole(bytes),
            Confidence::No,
            "whole confidence for foreign ZIP {label}"
        );
        let err = CoCreateCodec
            .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
            .expect_err("foreign ZIP refused");
        assert!(
            matches!(err, CodecError::WrongFormat(_)),
            "foreign ZIP {label} inspect must be WrongFormat"
        );
    }
}

#[test]
fn package_and_member_hooks_only_claim_cocreate_packages() {
    assert!(CoCreateCodec.is_package(&["parts/flange.sdpc"]));
    assert!(CoCreateCodec.is_package(&["main.sdac"]));
    assert!(CoCreateCodec.is_package(&["bundle_info", "housing.pkg"]));

    assert!(!CoCreateCodec.is_package(&["housing.pkg"])); // generic .pkg without sd manifest
    assert!(!CoCreateCodec.is_package(&["contents", "readme.txt"]));
    assert!(!CoCreateCodec.is_package(&["Manifest.xml", "Part.3dxml"]));
    assert!(!CoCreateCodec.is_package(&["model.pvs", "model.ol"]));
    assert!(!CoCreateCodec.is_package(&["SpaceClaim/document.xml", "parts/flange.sdpc"]));

    assert!(CoCreateCodec.is_package_member("housing.pkg", Some(PKG_STREAM)));
    assert!(CoCreateCodec.is_package_member("parts/flange.sdpc", Some(&gzip_bytes(SDPC_STREAM))));
    assert!(CoCreateCodec.is_package_member("bundle.bdl", Some(&lzw_bytes(BDL_STREAM))));
    assert!(!CoCreateCodec.is_package_member("installer.pkg", Some(b"xar!not-cocreate")));
    assert!(!CoCreateCodec.is_package_member("readme.txt", Some(PKG_STREAM)));
    assert!(!CoCreateCodec.is_package_member("housing.pkg", None));
}

#[test]
fn inspects_and_decodes_plain_and_gzip_pkg_stream() {
    for (bytes, expected_transport) in [
        (PKG_STREAM.to_vec(), "plain"),
        (gzip_bytes(PKG_STREAM), "gzip"),
    ] {
        let summary = CoCreateCodec
            .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
            .expect("inspect pkg");
        assert_eq!(summary.container_kind, ContainerKind::Stream);
        let primary = summary.dialects().expect("dialects").primary();
        assert_eq!(primary.dialect().as_str(), "cocreate:pkg");
        assert_eq!(
            primary.declared().get("transport").map(String::as_str),
            Some(expected_transport)
        );
        assert_eq!(
            primary.declared().get("version").map(String::as_str),
            Some("3.0")
        );
        assert_eq!(
            primary.declared().get("units").map(String::as_str),
            Some("millimeters")
        );
        assert_eq!(summary.entries.len(), 3);
        assert_eq!(summary.entries[0].name, "stream.pkg");
        assert_eq!(summary.entries[1].name, "body_01.sdpc");
        assert_eq!(summary.entries[1].role, ContainerRole::ModelData);

        let container_only = decode_with_depth(&bytes, DecodeDepth::Container);
        assert!(container_only.report().losses.is_empty());

        let decoded = decode_with_depth(&bytes, DecodeDepth::Design);
        let report = validate_neutral(decoded.ir()).expect("validate neutral");
        assert!(report.is_ok(), "validation findings: {report:?}");

        let source = decoded.ir().source.as_ref().expect("source meta");
        assert_eq!(
            source
                .attributes
                .get("cocreate.transport")
                .map(String::as_str),
            Some(expected_transport)
        );
        assert_eq!(
            source
                .attributes
                .get("cocreate.product")
                .map(String::as_str),
            Some("Creo Elements/Direct Modeling 20.5")
        );
        assert_eq!(
            source.attributes.get("cocreate.author").map(String::as_str),
            Some("Ada Lovelace")
        );
        assert_eq!(
            source
                .attributes
                .get("cocreate.part_number")
                .map(String::as_str),
            Some("PN-1042")
        );
        assert_eq!(
            source
                .attributes
                .get("cocreate.binary_payload_bytes")
                .map(String::as_str),
            Some("16")
        );

        let losses = &decoded.report().losses;
        assert!(losses
            .iter()
            .any(|loss| CoCreateLossCode::BrepDecodePending.matches(loss)));
        assert!(losses
            .iter()
            .any(|loss| CoCreateLossCode::FeatureDirectModelingDecodePending.matches(loss)));
    }
}

#[test]
fn inspects_and_decodes_lzw_bdl_and_lisp_sdac_streams() {
    let bdl_lzw = lzw_bytes(BDL_STREAM);
    let summary = CoCreateCodec
        .inspect(&mut Cursor::new(&bdl_lzw), &InspectOptions::default())
        .expect("inspect bdl lzw");
    assert_eq!(summary.container_kind, ContainerKind::Stream);
    let primary = summary.dialects().expect("dialects").primary();
    assert_eq!(primary.dialect().as_str(), "cocreate:bdl");
    assert_eq!(
        primary.declared().get("transport").map(String::as_str),
        Some("compress-lzw")
    );
    assert_eq!(
        primary.declared().get("units").map(String::as_str),
        Some("inches")
    );

    let decoded = decode_with_depth(&bdl_lzw, DecodeDepth::Design);
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source
            .attributes
            .get("cocreate.assembly_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("cocreate.part_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("cocreate.instance_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("cocreate.transform_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("cocreate.hierarchy_depth")
            .map(String::as_str),
        Some("2")
    );
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|loss| CoCreateLossCode::BrepDecodePending.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| CoCreateLossCode::AssemblyRelationsDecodePending.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| CoCreateLossCode::FeatureDirectModelingDecodePending.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| CoCreateLossCode::DrawingDecodePending.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| CoCreateLossCode::PreviewDecodePending.matches(loss)));

    let sdac_decoded = decode_with_depth(SDAC_STREAM, DecodeDepth::Design);
    let sdac_primary = sdac_decoded
        .ir()
        .source
        .as_ref()
        .expect("source")
        .dialects()
        .expect("dialects")
        .primary();
    assert_eq!(sdac_primary.dialect().as_str(), "cocreate:sdac");
    assert!(sdac_decoded
        .report()
        .losses
        .iter()
        .any(|loss| CoCreateLossCode::AssemblyRelationsDecodePending.matches(loss)));
}

#[test]
fn inspects_and_decodes_zip_bundle_and_single_sdpc() {
    let bdl_zip = zip_bundle_archive();
    let summary = CoCreateCodec
        .inspect(&mut Cursor::new(&bdl_zip), &InspectOptions::default())
        .expect("inspect zip bundle");
    assert_eq!(summary.container_kind, ContainerKind::Zip);
    assert_eq!(
        summary
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "cocreate:bdl"
    );
    let role_of = |name: &str| {
        summary
            .entries
            .iter()
            .find(|e| e.name == name)
            .map(|e| e.role)
    };
    assert_eq!(role_of("contents"), Some(ContainerRole::Manifest));
    assert_eq!(role_of("main.sdac"), Some(ContainerRole::ModelData));
    assert_eq!(role_of("parts/flange.sdpc"), Some(ContainerRole::ModelData));
    assert_eq!(role_of("drawings/sheet1.mi"), Some(ContainerRole::Document));
    assert_eq!(
        role_of("preview_thumb.png"),
        Some(ContainerRole::PreviewImage)
    );

    let decoded = decode_with_depth(&bdl_zip, DecodeDepth::Design);
    assert!(validate_neutral(decoded.ir()).expect("validate").is_ok());
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source
            .attributes
            .get("cocreate.transport")
            .map(String::as_str),
        Some("zip")
    );
    assert_eq!(
        source
            .attributes
            .get("cocreate.sdpc_member_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("cocreate.sdac_member_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("cocreate.inner_transports")
            .map(String::as_str),
        Some("gzip,plain")
    );
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|loss| CoCreateLossCode::BrepDecodePending.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| CoCreateLossCode::AssemblyRelationsDecodePending.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| CoCreateLossCode::FeatureDirectModelingDecodePending.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| CoCreateLossCode::DrawingDecodePending.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| CoCreateLossCode::PreviewDecodePending.matches(loss)));

    let sdpc_zip = zip_single_sdpc_archive();
    let sdpc_summary = CoCreateCodec
        .inspect(&mut Cursor::new(&sdpc_zip), &InspectOptions::default())
        .expect("inspect sdpc zip");
    assert_eq!(
        sdpc_summary
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "cocreate:sdpc"
    );
}

#[test]
fn reports_truncation_invalid_transforms_non_utf8_and_corrupt_zip_recovery() {
    let truncated_member = b"\
SD-PartContent 4.0\n\
units: mm\n\
instance I1 ref=\"P1\" translate=\"1.0 NaN 3.0\"\n\
author: \xff\xfeAda\n\
BEGIN_MEMBER body.brep type=brep size=500\n\
short\n";
    let decoded = decode_with_depth(truncated_member, DecodeDepth::Design);
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|loss| CoCreateLossCode::ContainerNoncanonical.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| CoCreateLossCode::TransformUnreadable.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| CoCreateLossCode::BrepDecodePending.matches(loss)));

    let corrupt_zip = corrupt_central_directory_pkg_zip();
    let recovered = decode_with_depth(&corrupt_zip, DecodeDepth::Design);
    assert!(recovered
        .report()
        .losses
        .iter()
        .any(|loss| CoCreateLossCode::ContainerNoncanonical.matches(loss)));

    // Truncated GZIP with valid CoCreate header prefix fails closed with Malformed.
    let mut truncated_gz = gzip_bytes(PKG_STREAM);
    truncated_gz.truncate(truncated_gz.len() - 6);
    let err = CoCreateCodec
        .decode(&mut Cursor::new(&truncated_gz), &DecodeOptions::default())
        .expect_err("truncated gzip refused");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::Malformed(_) | CodecError::WrongFormat(_))
    ));
}

#[test]
fn truncated_prefixes_never_panic_and_part_expand_cap_isolates_zip_member() {
    use cadmpeg_core::decode::LimitScope;
    use cadmpeg_test_support::zip_fixture::{archive, deflate_stored_block, RawEntry};

    let bytes = zip_single_sdpc_archive();
    for len in [0usize, 1, 8, 16, bytes.len() / 2, bytes.len() - 1] {
        let slice = bytes.get(..len).unwrap_or(&bytes);
        let _ = CoCreateCodec.decode(&mut Cursor::new(slice), &DecodeOptions::default());
        let _ = CoCreateCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default());
    }

    let big_member =
        format!("SD-PartContent 4.0\nunits: mm\n{}", "part P1\n".repeat(16)).into_bytes();
    let deflated = deflate_stored_block(&big_member);
    let zip = archive(&[
        RawEntry::stored("contents", b"SD-PartContent 4.0\nunits: mm\n"),
        RawEntry::compressed("body.sdpc", 8, &deflated, &big_member),
    ]);
    let mut part_policy = DecodePolicy::default();
    part_policy.limits.max_decompressed_bytes_per_expand = 16;
    let decoded = CoCreateCodec
        .decode(
            &mut Cursor::new(&zip),
            &DecodeOptions {
                policy: part_policy,
                ..DecodeOptions::default()
            },
        )
        .expect("per-part expand cap on ZIP member must not fuse CoCreate decode");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| CoCreateLossCode::MemberUnreadable.matches(loss)));

    let mut session_policy = DecodePolicy::default();
    session_policy.limits.max_input_bytes = 0;
    let err = CoCreateCodec
        .decode(
            &mut Cursor::new(&bytes),
            &DecodeOptions {
                policy: session_policy,
                ..DecodeOptions::default()
            },
        )
        .expect_err("zero max_input_bytes must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Session
    ));
}
