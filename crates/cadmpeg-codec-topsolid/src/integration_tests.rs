// SPDX-License-Identifier: Apache-2.0
//! Boundary integration and disambiguation tests for [`TopSolidCodec`].

use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, WholeInput,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, CodecBackend, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;
use cadmpeg_test_support::compound::compound_fixture;
use cadmpeg_test_support::detection::confidence;
use cadmpeg_test_support::zip_fixture::{archive, stored_archive, RawEntry};

use crate::loss::TopSolidLossCode;
use crate::test_support::{
    foreign_cfb_with_stream, generic_zip, synthetic_v6_cfb, synthetic_v6_stream,
    synthetic_v7_asm_magic_stream, synthetic_v7_asm_zip, synthetic_v7_part_stream,
    synthetic_v7_part_zip, EMBEDDED_PARASOLID_ASCII, EMBEDDED_PARASOLID_BINARY,
    V7_PART_MANIFEST_XML,
};
use crate::TopSolidCodec;

fn decode_with_depth(bytes: &[u8], depth: DecodeDepth) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    TopSolidCodec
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
    let result = TopSolidCodec
        .detect_whole(&ctx, whole)
        .expect("detect_whole");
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

fn primary_dialect(decoded: &cadmpeg_ir::codec::DecodeResult) -> &str {
    decoded
        .ir()
        .source
        .as_ref()
        .expect("source")
        .dialects()
        .expect("dialects")
        .primary()
        .dialect()
        .as_str()
}

fn summary_dialect(summary: &cadmpeg_ir::ContainerSummary) -> &str {
    summary
        .dialects()
        .expect("classified")
        .primary()
        .dialect()
        .as_str()
}

#[test]
fn detects_all_topsolid_v7_and_v6_containers_at_high_confidence() {
    for (label, bytes) in [
        ("v7_part_zip", synthetic_v7_part_zip()),
        ("v7_asm_zip", synthetic_v7_asm_zip()),
        ("v7_part_stream", synthetic_v7_part_stream()),
        ("v7_asm_magic_stream", synthetic_v7_asm_magic_stream()),
        ("v6_cfb", synthetic_v6_cfb()),
        ("v6_stream", synthetic_v6_stream()),
    ] {
        assert_eq!(
            confidence(&TopSolidCodec, &bytes),
            Confidence::High,
            "fixture `{label}` must detect at High"
        );
        assert_eq!(
            detect_whole(&bytes),
            Confidence::High,
            "fixture `{label}` must detect_whole at High"
        );
    }

    // TopSolid ZIP where manifest appears after an unrelated leading member still resolves High.
    let second_member = stored_archive(&[
        ("notes.txt", b"leading"),
        ("TopSolid/manifest.xml", V7_PART_MANIFEST_XML),
    ]);
    assert_eq!(confidence(&TopSolidCodec, &second_member), Confidence::High);
    assert_eq!(detect_whole(&second_member), Confidence::High);
}

#[test]
fn is_package_and_is_package_member_strictly_disambiguate_zip_formats() {
    assert!(<TopSolidCodec as CodecBackend>::is_package(&[
        "TopSolid/manifest.xml",
        "TopSolid/BrepData.x_t",
    ]));
    assert!(<TopSolidCodec as CodecBackend>::is_package(&[
        "TopSolid.Cad.Assembly/AssemblyConstraints.xml",
        "TopSolid.manifest",
    ]));
    assert!(<TopSolidCodec as CodecBackend>::is_package(&[
        "model.TopPrt"
    ]));
    assert!(<TopSolidCodec as CodecBackend>::is_package(&[
        "assembly.TopAsm"
    ]));

    // Foreign ZIP packages must be rejected even if combined with generic manifest names.
    for foreign in [
        &["manifest.xml", "com.autodesk.dwf.eModel_01/model.w3d"][..],
        &["[Content_Types].xml", "dwf/documents/1/manifest.xml"][..],
        &["Manifest.xml", "Part.3dxml"][..],
        &["FusionAssetName[Active]/Breps.BlobParts/body.smbh"][..],
        &["Document.xml", "GuiDocument.xml", "PartShape.brp"][..],
        &["[Content_Types].xml", "SpaceClaim/document.xml"][..],
        &["metadata.json", "workspace.shapr"][..],
        &["model.pvs", "model.ol"][..],
        &["[Content_Types].xml", "word/document.xml"][..],
        &["[Content_Types].xml", "xl/workbook.xml"][..],
        &["[Content_Types].xml", "ppt/presentation.xml"][..],
        &["readme.txt", "data.bin"][..],
        // Poisoned hybrid carrying foreign marker alongside TopSolid path.
        &["TopSolid/manifest.xml", "Part.3dxml"][..],
    ] {
        assert!(
            !<TopSolidCodec as CodecBackend>::is_package(foreign),
            "foreign member list {foreign:?} must not match TopSolid::is_package"
        );
    }

    assert!(<TopSolidCodec as CodecBackend>::is_package_member(
        "TopSolid/manifest.xml",
        Some(V7_PART_MANIFEST_XML),
    ));
    assert!(!<TopSolidCodec as CodecBackend>::is_package_member(
        "manifest.xml",
        Some(br#"<dwf:Manifest xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest"/>"#),
    ));
    assert!(!<TopSolidCodec as CodecBackend>::is_package_member(
        "Manifest.xml",
        Some(br#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"/>"#),
    ));
    assert!(!<TopSolidCodec as CodecBackend>::is_package_member(
        "Document.xml",
        Some(br#"<Document ProgramVersion="0.21" FreeCAD="true"/>"#),
    ));
    assert!(!<TopSolidCodec as CodecBackend>::is_package_member(
        "TopSolid/manifest.xml",
        None,
    ));
}

#[test]
fn strictly_rejects_all_foreign_zip_ole2_and_binary_formats() {
    let foreign_zips: &[(&str, Vec<u8>)] = &[
        (
            "dwf_v6",
            stored_archive(&[
                (
                    "manifest.xml",
                    br#"<dwf:Manifest version="6.0" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest"/>"#,
                ),
                ("com.autodesk.dwf.eModel_01/model.w3d", b";; HSF V10.00 \n"),
            ]),
        ),
        (
            "dwfx",
            stored_archive(&[
                (
                    "[Content_Types].xml",
                    br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#,
                ),
                ("dwf/documents/1/manifest.xml", b"<dwf:Manifest/>"),
            ]),
        ),
        (
            "3dxml",
            stored_archive(&[
                ("Manifest.xml", b"<Manifest><Root>Part.3dxml</Root></Manifest>"),
                ("Part.3dxml", b"<Model_3dxml/>"),
            ]),
        ),
        (
            "f3d",
            stored_archive(&[(
                "FusionAssetName[Active]/Breps.BlobParts/body.smbh",
                b"acis-blob",
            )]),
        ),
        (
            "fcstd",
            stored_archive(&[("Document.xml", b"<Document/>"), ("GuiDocument.xml", b"<Gui/>")]),
        ),
        (
            "scdoc",
            stored_archive(&[
                ("[Content_Types].xml", b"<Types/>"),
                ("SpaceClaim/document.xml", b"<Document/>"),
            ]),
        ),
        (
            "shapr3d",
            stored_archive(&[("workspace.shapr", b"shapr"), ("body.x_b", b"parasolid")]),
        ),
        (
            "pvz",
            stored_archive(&[("model.pvs", b"PV-PVS0304\0"), ("model.ol", b"DIV-OL09BL\0")]),
        ),
        (
            "ooxml_docx",
            stored_archive(&[
                ("[Content_Types].xml", b"<Types/>"),
                ("word/document.xml", b"<w:document/>"),
            ]),
        ),
        (
            "ooxml_xlsx",
            stored_archive(&[
                ("[Content_Types].xml", b"<Types/>"),
                ("xl/workbook.xml", b"<workbook/>"),
            ]),
        ),
    ];

    for (label, bytes) in foreign_zips {
        assert_eq!(
            confidence(&TopSolidCodec, bytes),
            Confidence::No,
            "foreign ZIP `{label}` must return Confidence::No on prefix detect"
        );
        assert_eq!(
            detect_whole(bytes),
            Confidence::No,
            "foreign ZIP `{label}` must return Confidence::No on detect_whole"
        );
        assert!(
            matches!(
                TopSolidCodec.inspect(&mut Cursor::new(bytes), &InspectOptions::default()),
                Err(CodecError::WrongFormat(_))
            ),
            "foreign ZIP `{label}` must be refused by inspect"
        );
    }

    // Generic markerless ZIP yields Low on prefix (catalog ambiguity contract),
    // No on detect_whole, and WrongFormat on open/inspect/decode.
    let plain_zip = generic_zip();
    assert_eq!(confidence(&TopSolidCodec, &plain_zip), Confidence::Low);
    assert_eq!(detect_whole(&plain_zip), Confidence::No);
    assert!(matches!(
        TopSolidCodec.inspect(&mut Cursor::new(&plain_zip), &InspectOptions::default()),
        Err(CodecError::WrongFormat(_))
    ));

    // Foreign OLE2 CFB formats and non-TopSolid binary/text inputs.
    let foreign_other: &[(&str, Vec<u8>)] = &[
        ("empty", Vec::new()),
        ("short", b"TopSol".to_vec()),
        ("empty_cfb", compound_fixture()),
        ("solidworks_cfb", foreign_cfb_with_stream("SwXmlContents")),
        ("inventor_cfb", foreign_cfb_with_stream("RSeStorage")),
        ("alibre_cfb", foreign_cfb_with_stream("AlibreDesign")),
        ("ironcad_cfb", foreign_cfb_with_stream("SceneData")),
        ("solidedge_cfb", foreign_cfb_with_stream("PSMroots")),
        ("revit_cfb", foreign_cfb_with_stream("BasicFileInfo")),
        ("nwd_cfb", foreign_cfb_with_stream("NwdDocument")),
        ("word_cfb", foreign_cfb_with_stream("WordDocument")),
        (
            "dwf_legacy",
            b"(DWF V00.55)(Title 'Plan')(EndOfDWF)".to_vec(),
        ),
        (
            "nwd_lcustream",
            b"#LcUStream-V1.1 binary double release C lichunk-007 navisworks:448 lizlib\n".to_vec(),
        ),
        ("raw_parasolid_xt", EMBEDDED_PARASOLID_ASCII.to_vec()),
        ("raw_parasolid_xb", EMBEDDED_PARASOLID_BINARY.to_vec()),
        (
            "prose_topsolid",
            b"TopSolid is a CAD/CAM software package from Missler.\n".to_vec(),
        ),
        (
            "prose_missler",
            b"Missler Software released TopSolid 7 in Europe.\n".to_vec(),
        ),
    ];

    for (label, bytes) in foreign_other {
        assert_eq!(
            confidence(&TopSolidCodec, bytes),
            Confidence::No,
            "foreign input `{label}` must not match TopSolid prefix detect"
        );
        assert_eq!(
            detect_whole(bytes),
            Confidence::No,
            "foreign input `{label}` must not match TopSolid detect_whole"
        );
        assert!(
            matches!(
                TopSolidCodec.decode(&mut Cursor::new(bytes), &DecodeOptions::default()),
                Err(DecodeFailure::Codec(CodecError::WrongFormat(_)))
            ),
            "foreign input `{label}` must fail decode with WrongFormat (`topsolid:unknown` refused)"
        );
    }
}

#[test]
fn decodes_and_inspects_v7_part_zip_with_parasolid_boundaries_and_losses() {
    let bytes = synthetic_v7_part_zip();
    let summary = TopSolidCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect succeeds");
    assert_eq!(summary.container_kind, ContainerKind::Zip);
    assert_eq!(summary_dialect(&summary), "topsolid:v7-part");
    assert_eq!(summary.entries.len(), 5);

    let brep_entry = summary
        .entries
        .iter()
        .find(|e| e.name == "TopSolid/BrepData.x_t")
        .expect("brep entry present");
    assert_eq!(brep_entry.role, ContainerRole::ParasolidStream);
    assert_eq!(
        brep_entry
            .attributes
            .get("parasolid_offset")
            .map(String::as_str),
        Some("0")
    );
    assert_eq!(
        brep_entry
            .attributes
            .get("parasolid_size")
            .map(String::as_str),
        Some(EMBEDDED_PARASOLID_ASCII.len().to_string().as_str())
    );
    assert_eq!(
        brep_entry
            .attributes
            .get("parasolid_schema")
            .map(String::as_str),
        Some("SCH_3401176_13006")
    );
    assert!(summary
        .notes
        .iter()
        .any(|n| n.contains("embedded Parasolid text-transmit")));

    let decoded = decode_with_depth(&bytes, DecodeDepth::Design);
    assert_eq!(primary_dialect(&decoded), "topsolid:v7-part");
    assert_eq!(attr(&decoded, "topsolid.container_framing"), Some("zip"));
    assert_eq!(attr(&decoded, "topsolid.version"), Some("7.18.400"));
    assert_eq!(
        attr(&decoded, "topsolid.application"),
        Some("TopSolid 7.18")
    );
    assert_eq!(attr(&decoded, "topsolid.author"), Some("M. Designer"));
    assert_eq!(attr(&decoded, "topsolid.title"), Some("Bracket Housing"));
    assert_eq!(
        attr(&decoded, "topsolid.pdm.part_number"),
        Some("TS-BRK-0042")
    );
    assert_eq!(attr(&decoded, "topsolid.pdm.revision"), Some("B"));
    assert_eq!(attr(&decoded, "topsolid.pdm.state"), Some("Released"));
    assert_eq!(
        attr(&decoded, "topsolid.parasolid_payload_count"),
        Some("1")
    );
    assert_eq!(
        attr(&decoded, "topsolid.parasolid_schemas"),
        Some("SCH_3401176_13006")
    );

    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|l| TopSolidLossCode::FeatureTreeDecodePending.matches(l)));
    assert!(losses
        .iter()
        .any(|l| TopSolidLossCode::ParasolidBodyDecodePending.matches(l)));
    assert!(losses
        .iter()
        .any(|l| TopSolidLossCode::BrepDecodePending.matches(l)));
    assert!(losses
        .iter()
        .any(|l| TopSolidLossCode::PdmPropertiesDecodePending.matches(l)));
    assert!(losses
        .iter()
        .any(|l| TopSolidLossCode::PreviewDecodePending.matches(l)));
    assert!(!losses
        .iter()
        .any(|l| TopSolidLossCode::AssemblyConstraintsDecodePending.matches(l)));
}

#[test]
fn decodes_v7_assembly_zip_and_stream_with_constraints_loss() {
    let zip_bytes = synthetic_v7_asm_zip();
    let decoded = decode_with_depth(&zip_bytes, DecodeDepth::Design);
    assert_eq!(primary_dialect(&decoded), "topsolid:v7-asm");
    assert_eq!(attr(&decoded, "topsolid.version"), Some("7.19.100"));
    assert_eq!(
        attr(&decoded, "topsolid.title"),
        Some("Valve Actuator Subassembly")
    );
    assert_eq!(
        attr(&decoded, "topsolid.parasolid_payload_count"),
        Some("1")
    );
    assert_eq!(
        attr(&decoded, "topsolid.parasolid_schemas"),
        Some("SCH_3500100_35000")
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| TopSolidLossCode::AssemblyConstraintsDecodePending.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| TopSolidLossCode::ParasolidBodyDecodePending.matches(l)));

    let stream_bytes = synthetic_v7_asm_magic_stream();
    let stream_summary = TopSolidCodec
        .inspect(&mut Cursor::new(&stream_bytes), &InspectOptions::default())
        .expect("inspect magic stream");
    assert_eq!(stream_summary.container_kind, ContainerKind::Stream);
    assert_eq!(summary_dialect(&stream_summary), "topsolid:v7-asm");
    assert!(stream_summary
        .entries
        .iter()
        .any(|e| e.role == ContainerRole::ParasolidStream));

    let stream_decoded = decode_with_depth(&stream_bytes, DecodeDepth::Design);
    assert_eq!(
        attr(&stream_decoded, "topsolid.title"),
        Some("Gearbox Housing Assembly")
    );
    assert_eq!(
        attr(&stream_decoded, "topsolid.parasolid_payload_count"),
        Some("1")
    );
}

#[test]
fn decodes_v7_part_binary_stream_with_multiple_parasolid_segments() {
    let bytes = synthetic_v7_part_stream();
    let summary = TopSolidCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect stream");
    assert_eq!(summary.container_kind, ContainerKind::Stream);
    assert_eq!(summary_dialect(&summary), "topsolid:v7-part");
    let ps_entries: Vec<_> = summary
        .entries
        .iter()
        .filter(|e| e.name.starts_with("parasolid/"))
        .collect();
    assert_eq!(ps_entries.len(), 2);

    let decoded = decode_with_depth(&bytes, DecodeDepth::Design);
    assert_eq!(attr(&decoded, "topsolid.version"), Some("7.18"));
    assert_eq!(attr(&decoded, "topsolid.title"), Some("Drive Shaft"));
    assert_eq!(attr(&decoded, "topsolid.author"), Some("J. Martin"));
    assert_eq!(
        attr(&decoded, "topsolid.pdm.part_number"),
        Some("TS-SHF-100")
    );
    assert_eq!(
        attr(&decoded, "topsolid.parasolid_payload_count"),
        Some("2")
    );
}

#[test]
fn decodes_v6_cfb_and_v6_stream_containers() {
    let cfb_bytes = synthetic_v6_cfb();
    let summary = TopSolidCodec
        .inspect(&mut Cursor::new(&cfb_bytes), &InspectOptions::default())
        .expect("inspect v6 cfb");
    assert_eq!(summary.container_kind, ContainerKind::Cfb);
    assert_eq!(summary_dialect(&summary), "topsolid:v6");
    let brep = summary
        .entries
        .iter()
        .find(|e| e.name == "TopSolidBrep")
        .expect("TopSolidBrep entry");
    assert_eq!(brep.role, ContainerRole::ParasolidStream);
    assert_eq!(
        brep.attributes.get("parasolid_offset").map(String::as_str),
        Some("16")
    );

    let decoded = decode_with_depth(&cfb_bytes, DecodeDepth::Design);
    assert_eq!(primary_dialect(&decoded), "topsolid:v6");
    assert_eq!(attr(&decoded, "topsolid.container_framing"), Some("cfb"));
    assert_eq!(attr(&decoded, "topsolid.version"), Some("6.22"));
    assert_eq!(attr(&decoded, "topsolid.title"), Some("Mold Core Insert"));
    assert_eq!(attr(&decoded, "topsolid.author"), Some("P. Moreau"));
    assert_eq!(
        attr(&decoded, "topsolid.parasolid_payload_count"),
        Some("1")
    );

    let stream_bytes = synthetic_v6_stream();
    let stream_decoded = decode_with_depth(&stream_bytes, DecodeDepth::Design);
    assert_eq!(primary_dialect(&stream_decoded), "topsolid:v6");
    assert_eq!(attr(&stream_decoded, "topsolid.version"), Some("6.24"));
    assert_eq!(
        attr(&stream_decoded, "topsolid.title"),
        Some("Legacy Mold Base")
    );
    assert_eq!(
        attr(&stream_decoded, "topsolid.parasolid_schemas"),
        Some("SCH_2700161_27000")
    );
}

#[test]
fn container_only_depth_and_malformed_xml_behave_cleanly() {
    let bytes = synthetic_v7_part_zip();
    let container_only = decode_with_depth(&bytes, DecodeDepth::Container);
    assert_eq!(primary_dialect(&container_only), "topsolid:v7-part");
    assert!(container_only.report().losses.is_empty());
    assert!(attr(&container_only, "topsolid.parasolid_payload_count").is_none());

    // Malformed manifest XML inside a TopSolid ZIP degrades gracefully with manifest.unreadable.
    let malformed = archive(&[RawEntry::stored(
        "TopSolid/manifest.xml",
        b"<TopSolidDocument Version=\"7.18\"><Unclosed>",
    )]);
    let decoded = decode_with_depth(&malformed, DecodeDepth::Design);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| TopSolidLossCode::ManifestUnreadable.matches(l)));
}

#[test]
fn a_stream_with_a_broken_chain_is_given_up() {
    let mut bytes = synthetic_v6_cfb();
    cadmpeg_test_support::compound::break_stream_chain(&mut bytes, "TopSolidBrep");
    let decoded = TopSolidCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode");
    let given_up = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
        .count();
    assert_eq!(given_up, 1);
}

#[test]
fn truncations_and_limit_scopes_behave_safely() {
    use cadmpeg_core::decode::LimitScope;

    let full = synthetic_v7_part_zip();
    for cut in [
        0_usize,
        1,
        8,
        32,
        full.len() / 2,
        full.len().saturating_sub(1),
    ] {
        let slice = full.get(..cut).unwrap_or(&full);
        // discarded-value: truncated inputs may legitimately return WrongFormat or Ok
        let _ = TopSolidCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default());
        // discarded-value: truncated inputs may legitimately return WrongFormat or Ok
        let _ = TopSolidCodec.decode(&mut Cursor::new(slice), &DecodeOptions::default());
    }

    let mut session_opts = DecodeOptions::default();
    session_opts.policy.limits.max_input_bytes = 0;
    let err = TopSolidCodec
        .decode(&mut Cursor::new(&full), &session_opts)
        .expect_err("max_input_bytes=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Session
    ));
}
