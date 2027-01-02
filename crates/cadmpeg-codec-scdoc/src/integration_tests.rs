// SPDX-License-Identifier: Apache-2.0
//! Boundary integration tests for [`ScdocCodec`].

use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, WholeInput,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions, DecodeResult};
use cadmpeg_ir::ContainerKind;
use cadmpeg_test_support::detection::confidence;
use cadmpeg_test_support::zip_fixture::stored_archive;

use crate::loss::ScdocLossCode;
use crate::test_support::{
    build_acis_scdoc, build_discovery_dsco, build_generic_spaceclaim_zip, build_parasolid_scdocx,
    SAMPLE_ACIS_DOCUMENT,
};
use crate::ScdocCodec;

fn decode_options(depth: DecodeDepth) -> DecodeOptions {
    DecodeOptions {
        demand: depth.into(),
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    }
}

fn detect_whole(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service()).expect("root");
    let whole = WholeInput::of_source(root, &mut Cursor::new(bytes))
        .expect("length")
        .expect("whole input");
    let result = ScdocCodec.detect_whole(&ctx, whole).expect("detect_whole");
    ctx.finish_session().expect("session");
    result
}

fn attr<'a>(result: &'a DecodeResult, key: &str) -> Option<&'a str> {
    result
        .ir()
        .source
        .as_ref()
        .and_then(|source| source.attributes.get(key))
        .map(String::as_str)
}

fn dialect_id(result: &DecodeResult) -> &str {
    result
        .ir()
        .source
        .as_ref()
        .expect("source meta")
        .dialects()
        .expect("dialects")
        .primary()
        .dialect()
        .as_str()
}

#[test]
fn detects_scdoc_scdocx_and_dsco_packages() {
    let first_member = build_generic_spaceclaim_zip();
    assert_eq!(confidence(&ScdocCodec, &first_member), Confidence::High);
    assert_eq!(detect_whole(&first_member), Confidence::High);

    for bytes in [
        build_acis_scdoc(),
        build_parasolid_scdocx(),
        build_discovery_dsco(),
    ] {
        assert_eq!(confidence(&ScdocCodec, &bytes), Confidence::Medium);
        assert_eq!(detect_whole(&bytes), Confidence::High);
    }
}

#[test]
fn rejects_scdoc_man_page_text_and_unrelated_zip() {
    let manpage = b"mytool(1)\n\n# NAME\n\nmytool - manual page written in scdoc\n";
    assert_eq!(confidence(&ScdocCodec, manpage), Confidence::No);
    assert_eq!(detect_whole(manpage), Confidence::No);

    let other_zip = stored_archive(&[(
        "word/document.xml",
        b"<w:document xmlns:w=\"urn:example\"/>",
    )]);
    assert_eq!(confidence(&ScdocCodec, &other_zip), Confidence::Low);
    assert_eq!(detect_whole(&other_zip), Confidence::No);

    let err = ScdocCodec
        .decode(
            &mut Cursor::new(other_zip),
            &decode_options(DecodeDepth::Design),
        )
        .expect_err("unrelated zip must fail forced decode");
    assert!(
        matches!(err, DecodeFailure::Codec(CodecError::WrongFormat(_))),
        "got {err:?}"
    );
}

#[test]
fn package_callbacks_match_spaceclaim_document_member() {
    assert!(ScdocCodec.is_package(&["SpaceClaim/document.xml"]));
    assert!(!ScdocCodec.is_package(&["Manifest.xml"]));
    assert!(ScdocCodec.is_package_member("SpaceClaim/document.xml", Some(SAMPLE_ACIS_DOCUMENT)));
    assert!(!ScdocCodec.is_package_member(
        "SpaceClaim/document.xml",
        Some(b"<Document xmlns=\"urn:other\"/>")
    ));
}

#[test]
fn inspects_container_roles_for_acis_package() {
    let bytes = build_acis_scdoc();
    let summary = ScdocCodec
        .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
        .expect("inspect");
    assert_eq!(summary.container_kind, ContainerKind::Zip);
    assert_eq!(
        summary
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "scdoc:acis"
    );
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "SpaceClaim/document.xml" && e.role == ContainerRole::Document));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "SpaceClaim/Geometry/part1bodies.sab"
            && e.role == ContainerRole::AcisBinary));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "SpaceClaim/Graphics/facets.bin" && e.role == ContainerRole::ModelData));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "docProps/thumbnail.png" && e.role == ContainerRole::PreviewImage));
}

#[test]
fn decodes_acis_scdoc_metadata_counts_and_pending_losses() {
    let bytes = build_acis_scdoc();
    let result = ScdocCodec
        .decode(
            &mut Cursor::new(bytes),
            &decode_options(DecodeDepth::Design),
        )
        .expect("decode");
    assert_eq!(dialect_id(&result), "scdoc:acis");
    assert_eq!(attr(&result, "scdoc.application"), Some("SpaceClaim"));
    assert_eq!(attr(&result, "scdoc.modeler"), Some("Acis"));
    assert_eq!(attr(&result, "scdoc.modeler_version"), Some("29.0.0"));
    assert_eq!(attr(&result, "scdoc.schema_release"), Some("2023.2"));
    assert_eq!(attr(&result, "scdoc.format_version"), Some("1.610"));
    assert_eq!(attr(&result, "scdoc.design_name"), Some("SyntheticDesign"));
    assert_eq!(attr(&result, "scdoc.unit_length_type"), Some("MM"));
    assert_eq!(attr(&result, "scdoc.unit_length_factor"), Some("1000"));
    assert_eq!(attr(&result, "scdoc.version_count"), Some("2"));
    assert_eq!(attr(&result, "scdoc.min_release"), Some("610"));
    assert_eq!(attr(&result, "scdoc.max_release"), Some("610"));
    assert_eq!(attr(&result, "scdoc.title"), Some("Bracket"));
    assert_eq!(attr(&result, "scdoc.creator"), Some("Engineer"));
    assert_eq!(attr(&result, "scdoc.part_count"), Some("1"));
    assert_eq!(attr(&result, "scdoc.body_count"), Some("1"));
    assert_eq!(attr(&result, "scdoc.face_count"), Some("2"));
    assert_eq!(attr(&result, "scdoc.edge_count"), Some("1"));
    assert_eq!(attr(&result, "scdoc.component_count"), Some("1"));
    assert_eq!(attr(&result, "scdoc.named_selection_count"), Some("1"));
    assert_eq!(attr(&result, "scdoc.layer_count"), Some("1"));
    assert_eq!(attr(&result, "scdoc.geometry_sab_count"), Some("1"));
    assert_eq!(
        attr(&result, "scdoc.geometry_sab_valid_magic_count"),
        Some("1")
    );
    assert_eq!(attr(&result, "scdoc.facets_valid_magic"), Some("true"));
    assert_eq!(attr(&result, "scdoc.thumbnail_valid_png"), Some("true"));

    let losses = &result.report().losses;
    assert!(losses
        .iter()
        .any(|n| ScdocLossCode::BodyDecodePending.matches(n)));
    assert!(losses
        .iter()
        .any(|n| ScdocLossCode::FacetsDecodePending.matches(n)));
    assert!(losses
        .iter()
        .any(|n| ScdocLossCode::AssemblyDecodePending.matches(n)));
    assert!(losses
        .iter()
        .any(|n| ScdocLossCode::SelectionDecodePending.matches(n)));
    assert!(!losses
        .iter()
        .any(|n| ScdocLossCode::SimulationDecodePending.matches(n)));
}

#[test]
fn decodes_parasolid_scdocx_and_discovery_dsco_dialects() {
    let scdocx = ScdocCodec
        .decode(
            &mut Cursor::new(build_parasolid_scdocx()),
            &decode_options(DecodeDepth::Design),
        )
        .expect("decode scdocx");
    assert_eq!(dialect_id(&scdocx), "scdoc:parasolid");
    assert_eq!(attr(&scdocx, "scdoc.modeler"), Some("Parasolid"));
    assert_eq!(attr(&scdocx, "scdoc.geometry_xb_count"), Some("1"));
    assert_eq!(
        attr(&scdocx, "scdoc.geometry_xb_valid_magic_count"),
        Some("1")
    );
    assert_eq!(
        attr(&scdocx, "scdoc.parasolid_modeller_version"),
        Some("3601212")
    );
    assert_eq!(
        attr(&scdocx, "scdoc.parasolid_schema"),
        Some("SCH_3601212_36001_13006")
    );

    let dsco = ScdocCodec
        .decode(
            &mut Cursor::new(build_discovery_dsco()),
            &decode_options(DecodeDepth::Design),
        )
        .expect("decode dsco");
    assert_eq!(dialect_id(&dsco), "scdoc:dsco");
    assert_eq!(attr(&dsco, "scdoc.application"), Some("Ansys Discovery"));
    assert_eq!(attr(&dsco, "scdoc.discovery_member_count"), Some("1"));
    assert_eq!(
        attr(&dsco, "scdoc.discovery_root_tag"),
        Some("DiscoveryApplicationPersistenceData")
    );
    assert!(dsco
        .report()
        .losses
        .iter()
        .any(|n| ScdocLossCode::SimulationDecodePending.matches(n)));
}

#[test]
fn classifies_minimal_package_as_generic_and_reports_unreadable_xml() {
    let generic = ScdocCodec
        .decode(
            &mut Cursor::new(build_generic_spaceclaim_zip()),
            &decode_options(DecodeDepth::Design),
        )
        .expect("decode generic");
    assert_eq!(dialect_id(&generic), "scdoc:generic");

    let broken = stored_archive(&[
        ("SpaceClaim/document.xml", b"<broken"),
        ("docProps/app.xml", b"<bad"),
    ]);
    let decoded = ScdocCodec
        .decode(
            &mut Cursor::new(broken),
            &decode_options(DecodeDepth::Design),
        )
        .expect("decode broken");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| ScdocLossCode::DocumentUnreadable.matches(n)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| ScdocLossCode::MetadataUnreadable.matches(n)));
}

#[test]
fn container_depth_skips_design_xml_and_pending_losses() {
    let decoded = ScdocCodec
        .decode(
            &mut Cursor::new(build_acis_scdoc()),
            &decode_options(DecodeDepth::Container),
        )
        .expect("container decode");
    assert_eq!(dialect_id(&decoded), "scdoc:acis");
    assert!(attr(&decoded, "scdoc.format_version").is_none());
    assert!(decoded.report().losses.is_empty());
}

#[test]
fn truncations_and_part_limit_refusals_isolate_cleanly() {
    use cadmpeg_core::decode::LimitScope;

    let full = build_acis_scdoc();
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
        let _ = ScdocCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default());
        // discarded-value: truncated inputs may legitimately return WrongFormat or Ok
        let _ = ScdocCodec.decode(
            &mut Cursor::new(slice),
            &decode_options(DecodeDepth::Design),
        );
    }

    // Tight per-expand limit isolates the XML member instead of aborting the whole archive.
    let mut part_opts = decode_options(DecodeDepth::Design);
    part_opts.policy.limits.max_decompressed_bytes_per_expand = 1;
    let part_res = ScdocCodec.decode(&mut Cursor::new(&full), &part_opts);
    assert!(
        part_res.is_ok()
            || matches!(
                part_res,
                Err(DecodeFailure::Codec(CodecError::ResourceLimit(_)))
            )
    );

    let mut session_opts = decode_options(DecodeDepth::Design);
    session_opts.policy.limits.max_input_bytes = 0;
    let err = ScdocCodec
        .decode(&mut Cursor::new(&full), &session_opts)
        .expect_err("max_input_bytes=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Session
    ));
}
