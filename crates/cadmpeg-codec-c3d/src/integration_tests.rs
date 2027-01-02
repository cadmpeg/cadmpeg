// SPDX-License-Identifier: Apache-2.0
//! Boundary integration, refusal, and disambiguation tests for [`C3dCodec`].

use std::io::Cursor;

use cadmpeg_core::container::{CompressionMethod, ContainerRole, EntryStorage};
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, WholeInput,
};
use cadmpeg_core::dialect::Admission;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;
use cadmpeg_test_support::compound::compound_fixture;
use cadmpeg_test_support::detection::confidence;

use crate::loss::C3dLossCode;
use crate::test_support::{
    build_zip, foreign_biomechanics_c3d, synthetic_ascii_model, synthetic_binary_be_model,
    synthetic_binary_le_model, synthetic_c3d_space_ascii, synthetic_corrupt_sections_and_zlib,
    synthetic_labeled_binary_stream, synthetic_mbmodel_header_binary,
    synthetic_truncated_binary_magic, synthetic_unknown_binary_mode,
    synthetic_unknown_reserved_flags, synthetic_unknown_scheme_mode, synthetic_zip_c3d_package,
};
use crate::C3dCodec;

fn decode_with_depth(bytes: &[u8], depth: DecodeDepth) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    C3dCodec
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
    let result = C3dCodec.detect_whole(&ctx, whole).expect("detect_whole");
    ctx.finish_session().expect("session");
    result
}

fn attr<'a>(decoded: &'a cadmpeg_ir::codec::DecodeResult, key: &str) -> Option<&'a str> {
    decoded.ir().source.as_ref().and_then(|source| {
        source
            .attributes
            .iter()
            .find(|(k, _)| k.as_str() == key)
            .map(|(_, v)| v.as_str())
    })
}

#[test]
fn detects_binary_ascii_labeled_and_zip_c3d_variants_at_high_confidence() {
    for fixture in [
        synthetic_binary_le_model(),
        synthetic_binary_be_model(),
        synthetic_labeled_binary_stream(),
        synthetic_ascii_model(),
        synthetic_c3d_space_ascii(),
        synthetic_mbmodel_header_binary(),
        synthetic_zip_c3d_package(),
    ] {
        assert_eq!(confidence(&C3dCodec, &fixture), Confidence::High);
        assert_eq!(detect_whole(&fixture), Confidence::High);
    }
}

#[test]
fn decodes_versioned_binary_le_model_with_sections_metadata_and_typed_losses() {
    let bytes = synthetic_binary_le_model();
    let summary = C3dCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect succeeds");
    assert_eq!(summary.container_kind, ContainerKind::Stream);
    assert_eq!(
        summary
            .dialects()
            .expect("classified")
            .primary()
            .dialect()
            .as_str(),
        "c3d:binary"
    );
    assert!(summary.entries.iter().any(|e| e.name == "header"));
    assert!(summary.entries.iter().any(|e| {
        e.role == ContainerRole::Brep
            && matches!(
                e.storage,
                EntryStorage::Compressed {
                    method: CompressionMethod::Zlib,
                    ..
                }
            )
    }));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.role == ContainerRole::ModelData));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.role == ContainerRole::Paramesh));

    let decoded = decode_with_depth(&bytes, DecodeDepth::Design);
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source
            .dialects()
            .expect("classified")
            .primary()
            .dialect()
            .as_str(),
        "c3d:binary"
    );
    assert_eq!(
        attr(&decoded, "c3d.container_framing"),
        Some("versioned-binary")
    );
    assert_eq!(attr(&decoded, "c3d.stream_encoding"), Some("binary"));
    assert_eq!(attr(&decoded, "c3d.endianness"), Some("little"));
    assert_eq!(attr(&decoded, "c3d.kernel_version"), Some("2024.1.12"));
    assert_eq!(attr(&decoded, "c3d.build"), Some("C3D-Modeler-2024.1-r12"));
    assert_eq!(attr(&decoded, "c3d.precision"), Some("double"));
    assert_eq!(attr(&decoded, "c3d.compression"), Some("zlib"));
    assert_eq!(attr(&decoded, "c3d.declared_section_count"), Some("5"));
    assert_eq!(attr(&decoded, "c3d.section_count"), Some("5"));
    assert_eq!(attr(&decoded, "c3d.model_name"), Some("Gearbox Housing"));
    assert_eq!(attr(&decoded, "c3d.author"), Some("C3D Test Bench"));
    assert_eq!(attr(&decoded, "c3d.application"), Some("C3D Modeler"));
    assert_eq!(attr(&decoded, "c3d.units"), Some("mm"));
    assert_eq!(attr(&decoded, "c3d.schema"), Some("C3D-2024"));
    assert_eq!(
        attr(&decoded, "c3d.comments"),
        Some("Synthetic clean-room test fixture")
    );
    let classes = attr(&decoded, "c3d.object_classes").expect("object classes");
    assert!(classes.contains("MbSolid"));
    assert!(classes.contains("MbAssembly"));
    assert!(classes.contains("MbCurve3D"));
    assert!(classes.contains("MbMesh"));
    assert!(classes.contains("MbAttribute"));

    let losses = decoded.report().losses.as_slice();
    assert!(losses
        .iter()
        .any(|l| C3dLossCode::BrepDecodePending.matches(l)));
    assert!(losses
        .iter()
        .any(|l| C3dLossCode::CurvesDecodePending.matches(l)));
    assert!(losses
        .iter()
        .any(|l| C3dLossCode::MeshDecodePending.matches(l)));
    assert!(losses
        .iter()
        .any(|l| C3dLossCode::AssemblyDecodePending.matches(l)));
    assert!(losses
        .iter()
        .any(|l| C3dLossCode::AttributesDecodePending.matches(l)));
}

#[test]
fn decodes_big_endian_binary_and_embedded_zlib_stream() {
    let bytes = synthetic_binary_be_model();
    let decoded = decode_with_depth(&bytes, DecodeDepth::Design);
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .expect("source")
            .dialects()
            .expect("classified")
            .primary()
            .dialect()
            .as_str(),
        "c3d:binary"
    );
    assert_eq!(attr(&decoded, "c3d.endianness"), Some("big"));
    assert_eq!(attr(&decoded, "c3d.kernel_version"), Some("2023.2.4"));
    assert_eq!(attr(&decoded, "c3d.precision"), Some("float"));
    assert_eq!(attr(&decoded, "c3d.zlib_stream_count"), Some("1"));
    assert_eq!(attr(&decoded, "c3d.model_name"), Some("BigEndianBracket"));
    assert_eq!(attr(&decoded, "c3d.units"), Some("m"));
    assert!(decoded
        .report()
        .losses
        .as_slice()
        .iter()
        .any(|l| C3dLossCode::BrepDecodePending.matches(l)));
    assert!(decoded
        .report()
        .losses
        .as_slice()
        .iter()
        .any(|l| C3dLossCode::AttributesDecodePending.matches(l)));
}

#[test]
fn decodes_ascii_c3d_model_with_section_inventory_and_metadata() {
    let bytes = synthetic_ascii_model();
    let summary = C3dCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect succeeds");
    assert_eq!(summary.container_kind, ContainerKind::Stream);
    assert_eq!(
        summary
            .dialects()
            .expect("classified")
            .primary()
            .dialect()
            .as_str(),
        "c3d:ascii"
    );
    assert!(summary.entries.iter().any(|e| e.name == "HEADER"));
    assert!(summary.entries.iter().any(|e| e.name == "TOPOLOGY"));
    assert!(summary.entries.iter().any(|e| e.name == "ATTRIBUTES"));

    let decoded = decode_with_depth(&bytes, DecodeDepth::Design);
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .expect("source")
            .dialects()
            .expect("classified")
            .primary()
            .dialect()
            .as_str(),
        "c3d:ascii"
    );
    assert_eq!(attr(&decoded, "c3d.stream_encoding"), Some("ascii"));
    assert_eq!(attr(&decoded, "c3d.kernel_version"), Some("2024.1"));
    assert_eq!(attr(&decoded, "c3d.build"), Some("C3D-ASCII-Test"));
    assert_eq!(attr(&decoded, "c3d.model_name"), Some("Flange Plate"));
    assert_eq!(attr(&decoded, "c3d.author"), Some("Clean Room"));
    assert_eq!(attr(&decoded, "c3d.application"), Some("C3D Viewer"));
    assert_eq!(attr(&decoded, "c3d.units"), Some("mm"));
    assert_eq!(attr(&decoded, "c3d.created"), Some("2026-01-15"));
    assert_eq!(attr(&decoded, "c3d.section_count"), Some("3"));
    assert!(decoded
        .report()
        .losses
        .as_slice()
        .iter()
        .any(|l| C3dLossCode::BrepDecodePending.matches(l)));
    assert!(decoded
        .report()
        .losses
        .as_slice()
        .iter()
        .any(|l| C3dLossCode::CurvesDecodePending.matches(l)));
    assert!(decoded
        .report()
        .losses
        .as_slice()
        .iter()
        .any(|l| C3dLossCode::AttributesDecodePending.matches(l)));
}

#[test]
fn decodes_zip_wrapped_c3d_package() {
    let bytes = synthetic_zip_c3d_package();
    let summary = C3dCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect succeeds");
    assert_eq!(summary.container_kind, ContainerKind::Zip);
    assert_eq!(
        summary
            .dialects()
            .expect("classified")
            .primary()
            .dialect()
            .as_str(),
        "c3d:zip"
    );
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "zip/models/housing.c3d"));
    assert!(summary.entries.iter().any(|e| e.name == "zip/readme.txt"));

    let decoded = decode_with_depth(&bytes, DecodeDepth::Design);
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .expect("source")
            .dialects()
            .expect("classified")
            .primary()
            .dialect()
            .as_str(),
        "c3d:zip"
    );
    assert_eq!(attr(&decoded, "c3d.container_framing"), Some("zip"));
    assert_eq!(attr(&decoded, "c3d.zip_member_count"), Some("2"));
    assert_eq!(
        attr(&decoded, "c3d.zip_primary_member"),
        Some("models/housing.c3d")
    );
    assert_eq!(attr(&decoded, "c3d.model_name"), Some("Gearbox Housing"));
    assert!(decoded
        .report()
        .losses
        .as_slice()
        .iter()
        .any(|l| C3dLossCode::BrepDecodePending.matches(l)));
}

#[test]
fn refuses_unknown_or_unsupported_c3d_framing_under_c3d_unknown() {
    let unknown_zip = build_zip(&[("bad.c3d", &synthetic_unknown_scheme_mode(), false)]);
    for fixture in [
        synthetic_unknown_binary_mode(),
        synthetic_unknown_reserved_flags(),
        synthetic_unknown_scheme_mode(),
        synthetic_truncated_binary_magic(),
        b"#C3D-V2024.1 unknown_mode\n".to_vec(),
        unknown_zip,
    ] {
        assert_eq!(confidence(&C3dCodec, &fixture), Confidence::No);
        assert_eq!(detect_whole(&fixture), Confidence::No);

        let summary = C3dCodec
            .inspect(&mut Cursor::new(&fixture), &InspectOptions::default())
            .expect("inspect reports refused c3d:unknown");
        let primary = summary.dialects().expect("classified").primary();
        assert_eq!(primary.dialect().as_str(), "c3d:unknown");
        assert_eq!(primary.admission(), &Admission::Refused);
        assert!(summary
            .losses
            .iter()
            .any(|l| C3dLossCode::ContainerNoncanonical.matches(l)));
        assert!(summary
            .losses
            .iter()
            .any(|l| C3dLossCode::HeaderUnreadable.matches(l)));

        let err = C3dCodec
            .decode(&mut Cursor::new(&fixture), &DecodeOptions::default())
            .expect_err("decode must refuse c3d:unknown");
        match err {
            DecodeFailure::Codec(CodecError::UnsupportedDialect { dialects, .. }) => {
                assert_eq!(dialects.primary().dialect().as_str(), "c3d:unknown");
                assert_eq!(dialects.primary().admission(), &Admission::Refused);
            }
            other => panic!("expected UnsupportedDialect for c3d:unknown, got {other:?}"),
        }
    }
}

#[test]
fn strictly_rejects_unrelated_cad_zip_ole2_biomechanics_and_prose_inputs() {
    let ole2 = compound_fixture();
    let generic_zip = build_zip(&[("notes.txt", b"hello world", false)]);
    let zip_with_biomechanics_c3d = build_zip(&[("trial.c3d", &foreign_biomechanics_c3d(), false)]);
    let zip_with_text_c3d = build_zip(&[("fake.c3d", b"not a c3d kernel stream\n", true)]);
    let f3d_zip = build_zip(&[
        ("FusionAssetName", b"Part1", false),
        ("model.c3d", &synthetic_binary_le_model(), false),
    ]);
    let fcstd_zip = build_zip(&[
        ("Document.xml", b"<Document/>", false),
        ("GuiDocument.xml", b"<Document/>", false),
    ]);
    let threedxml_zip = build_zip(&[
        ("Manifest.xml", b"<Manifest/>", false),
        ("Part.3dxml", b"<Model_3dxml/>", false),
    ]);
    let dwf_zip = build_zip(&[
        ("manifest.xml", b"<dwf:Manifest/>", false),
        (
            "com.autodesk.dwf.ePlot_1/descriptor.xml",
            b"<ePlot/>",
            false,
        ),
    ]);

    let negatives: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"short".to_vec(),
        foreign_biomechanics_c3d(),
        ole2,
        generic_zip,
        zip_with_biomechanics_c3d,
        zip_with_text_c3d,
        f3d_zip,
        fcstd_zip,
        threedxml_zip,
        dwf_zip,
        b"ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n".to_vec(),
        b"**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz**************************\n**PART1;\nFORMAT=binary;\n**END_OF_HEADER*****************************************************************\n".to_vec(),
        b"700 0 1 0\n10 test\nEnd-of-ACIS-data\n".to_vec(),
        b"ACIS BinaryFile\x00\x00\x00\x00".to_vec(),
        b"DBRep_DrawableShape\nCASCADE Topology V1, (c) Matra-Datavision\n".to_vec(),
        b"#LcUStream-V1.1 binary double release C lichunk-007 navisworks:448 lizlib\n".to_vec(),
        b"C3D is a geometric modeling kernel developed by C3D Labs.\n".to_vec(),
        b"MbModel represents a 3D model in C++ documentation.\n".to_vec(),
    ];

    for sample in negatives {
        assert_eq!(confidence(&C3dCodec, &sample), Confidence::No);
        assert_eq!(detect_whole(&sample), Confidence::No);
        assert!(matches!(
            C3dCodec.inspect(&mut Cursor::new(&sample), &InspectOptions::default()),
            Err(CodecError::WrongFormat(_))
        ));
        assert!(matches!(
            C3dCodec.decode(&mut Cursor::new(&sample), &DecodeOptions::default()),
            Err(DecodeFailure::Codec(CodecError::WrongFormat(_)))
        ));
    }
}

#[test]
fn reports_corrupt_zlib_and_unreadable_sections_without_panicking() {
    let bytes = synthetic_corrupt_sections_and_zlib();
    let decoded = decode_with_depth(&bytes, DecodeDepth::Design);
    let losses = decoded.report().losses.as_slice();
    assert!(losses
        .iter()
        .any(|l| C3dLossCode::SectionUnreadable.matches(l)));
    assert!(losses
        .iter()
        .any(|l| C3dLossCode::CompressedStreamCorrupt.matches(l)));
}

#[test]
fn container_only_depth_skips_body_metadata_and_pending_losses() {
    let bytes = synthetic_binary_le_model();
    let decoded = decode_with_depth(&bytes, DecodeDepth::Container);
    assert_eq!(attr(&decoded, "c3d.kernel_version"), Some("2024.1.12"));
    assert_eq!(attr(&decoded, "c3d.model_name"), None);
    assert!(decoded.report().losses.as_slice().is_empty());
}

#[test]
fn truncated_prefixes_never_panic_and_part_expand_cap_preserves_metadata() {
    use cadmpeg_core::decode::LimitScope;

    let bytes = synthetic_binary_le_model();
    for len in [0usize, 1, 4, 16, bytes.len() / 2, bytes.len() - 1] {
        let slice = bytes.get(..len).unwrap_or(&bytes);
        let _ = C3dCodec.decode(&mut Cursor::new(slice), &DecodeOptions::default());
        let _ = C3dCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default());
    }

    let mut part_policy = DecodePolicy::default();
    part_policy.limits.max_decompressed_bytes_per_expand = 8;
    let decoded = C3dCodec
        .decode(
            &mut Cursor::new(&bytes),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                policy: part_policy,
                ..DecodeOptions::default()
            },
        )
        .expect("per-part expand cap must not abort C3D decode");
    assert_eq!(attr(&decoded, "c3d.kernel_version"), Some("2024.1.12"));
    assert_eq!(attr(&decoded, "c3d.model_name"), Some("Gearbox Housing"));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(
            |l| l.code.namespace() == "decode" && l.code.local_code() == "record.unreadable"
                || C3dLossCode::CompressedStreamCorrupt.matches(l)
        ));

    let mut session_policy = DecodePolicy::default();
    session_policy.limits.max_input_bytes = 0;
    let err = C3dCodec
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
