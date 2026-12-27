// SPDX-License-Identifier: Apache-2.0
//! Integration tests for `SkpCodec` detection, container inspection, bounded
//! decode, preview extraction, resource caps, and loss coverage.

use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, ResourceDimension,
    WholeInput,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::AssetContent;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;

use crate::classic::MAX_VERSION_MAP_ENTRIES;
use crate::loss::SkpLossCode;
use crate::test_support::{
    build_classic_skp, build_meta_dat, build_model_dat, build_vff_skp, minimal_png, push_tlv,
    skp_preamble, vff_header_bytes, ClassicFixture,
};
use crate::vff::{MAX_META_TLV_NODES, MAX_MODEL_SECTIONS};
use crate::SkpCodec;

fn detect_prefix(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, view) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    let confidence = SkpCodec.detect(&ctx, view).unwrap();
    ctx.finish_session().unwrap();
    confidence
}

fn detect_whole(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, view) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    let whole = WholeInput::of_source(view, &mut Cursor::new(bytes))
        .unwrap()
        .unwrap();
    let confidence = SkpCodec.detect_whole(&ctx, whole).unwrap();
    ctx.finish_session().unwrap();
    confidence
}

fn default_vff_skp() -> Vec<u8> {
    let meta = build_meta_dat(
        "23.2.0",
        23,
        3,
        1,
        13,
        "Meter",
        Some("meta/preview_thumbnail.png"),
        Some(("SketchUp Client 23.2.0", 1_706_606_654)),
    );
    let model = build_model_dat(&[(501, &[1, 2, 3, 4]), (505, &[9, 8, 7])]);
    let png = minimal_png();
    build_vff_skp(
        "23.2.0",
        1,
        13,
        &[
            ("meta/meta.dat", &meta),
            ("meta/preview_thumbnail.png", &png),
            (
                "materials/Layer_Layer0/material.xml",
                b"<materialDocument/>",
            ),
            ("styles/Simple/style.xml", b"<styleDocument/>"),
            ("model.dat", &model),
        ],
    )
}

fn default_classic_skp() -> Vec<u8> {
    let png = minimal_png();
    build_classic_skp(&ClassicFixture {
        version: "16.1.1449",
        saved_path: "part.skp",
        timestamp: 1_480_176_499,
        class_entries: &[("CArcCurve", 3), ("CAttribute", 0), ("CFace", 4)],
        include_terminator: true,
        include_v18_prefix: false,
        thumbnail_format: Some(4),
        thumbnail_bytes: Some(&png),
        trailing_bytes: &[0x01, 0x02, 0x03, 0x04],
    })
}

#[test]
fn detects_classic_and_vff_prefixes_and_rejects_unrelated_inputs() {
    let classic = default_classic_skp();
    assert_eq!(detect_prefix(&classic), Confidence::High);
    assert_eq!(detect_whole(&classic), Confidence::High);
    assert_eq!(detect_prefix(&classic[..40]), Confidence::Medium);
    assert_eq!(detect_prefix(&classic[..60]), Confidence::Medium);

    let vff = default_vff_skp();
    assert_eq!(detect_prefix(&vff), Confidence::High);
    assert_eq!(detect_whole(&vff), Confidence::High);
    assert_eq!(detect_prefix(&vff[..55]), Confidence::Medium);

    assert_eq!(detect_prefix(b""), Confidence::No);
    assert_eq!(detect_prefix(b"PK\x03\x04not-skp"), Confidence::No);
    assert_eq!(detect_whole(b"PK\x03\x04not-skp"), Confidence::No);

    let mut bad_vff = skp_preamble("23.2.0");
    bad_vff.extend_from_slice(&vff_header_bytes(1, 13, 0));
    bad_vff.extend_from_slice(b"NOT_A_ZIP_ARCHIVE");
    assert_eq!(detect_prefix(&bad_vff), Confidence::No);
    assert_eq!(detect_whole(&bad_vff), Confidence::No);
    assert!(matches!(
        SkpCodec.inspect(&mut Cursor::new(&bad_vff), &InspectOptions::default()),
        Err(CodecError::WrongFormat(_))
    ));
    assert!(matches!(
        SkpCodec.decode(&mut Cursor::new(&bad_vff), &DecodeOptions::default()),
        Err(DecodeFailure::Codec(CodecError::WrongFormat(_)))
    ));
}

#[test]
fn inspects_and_decodes_classic_skp_with_preview_and_passes_validation() {
    let bytes = default_classic_skp();
    let summary = SkpCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("classic inspect succeeds");
    assert_eq!(summary.container_kind, ContainerKind::Flat);
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "skp:classic"
    );
    assert!(summary
        .entries
        .iter()
        .any(|entry| entry.name == "CDib" && entry.role == ContainerRole::PreviewImage));
    assert!(summary
        .entries
        .iter()
        .any(|entry| entry.name == "model_stream" && entry.role == ContainerRole::ModelData));

    let decoded = SkpCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("classic decode succeeds");
    let report = validate_neutral(decoded.ir()).unwrap();
    assert!(
        report.findings.is_empty(),
        "unexpected validation findings: {:?}",
        report.findings
    );
    let source = decoded.ir().source.as_ref().expect("source meta present");
    assert_eq!(
        decoded
            .report()
            .dialects()
            .unwrap()
            .primary()
            .dialect()
            .as_str(),
        "skp:classic"
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!("skp.version"))
            .map(String::as_str),
        Some("16.1.1449")
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!("skp.version_map_entries"))
            .map(String::as_str),
        Some("3")
    );
    assert_eq!(decoded.ir().model.assets.len(), 1);
    assert!(matches!(
        decoded.ir().model.assets[0].content,
        AssetContent::Embedded { .. }
    ));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| SkpLossCode::GeometryPending.matches(note)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| SkpLossCode::AppearancePending.matches(note)));

    let container_only = SkpCodec
        .decode(
            &mut Cursor::new(&bytes),
            &DecodeOptions {
                demand: DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("container-only decode succeeds");
    assert!(container_only.ir().model.assets.is_empty());
    assert!(container_only.report().losses.is_empty());
}

#[test]
fn inspects_and_decodes_vff_skp_with_metadata_and_preview() {
    let bytes = default_vff_skp();
    let summary = SkpCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("vff inspect succeeds");
    assert_eq!(summary.container_kind, ContainerKind::Zip);
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "skp:vff"
    );
    assert!(summary
        .entries
        .iter()
        .any(|entry| entry.name == "meta/meta.dat" && entry.role == ContainerRole::Metadata));
    assert!(summary
        .entries
        .iter()
        .any(|entry| entry.name == "model.dat" && entry.role == ContainerRole::ModelData));
    assert!(summary
        .entries
        .iter()
        .any(|entry| entry.name == "meta/preview_thumbnail.png"
            && entry.role == ContainerRole::PreviewImage));
    assert!(summary
        .entries
        .iter()
        .any(|entry| entry.name == "materials/Layer_Layer0/material.xml"
            && entry.role == ContainerRole::MaterialTexture));

    let decoded = SkpCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("vff decode succeeds");
    let report = validate_neutral(decoded.ir()).unwrap();
    assert!(
        report.findings.is_empty(),
        "unexpected validation findings: {:?}",
        report.findings
    );
    let source = decoded.ir().source.as_ref().expect("source meta present");
    assert_eq!(
        decoded
            .report()
            .dialects()
            .unwrap()
            .primary()
            .dialect()
            .as_str(),
        "skp:vff"
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!("skp.units"))
            .map(String::as_str),
        Some("Meter")
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!("skp.schema_version"))
            .map(String::as_str),
        Some("23.3")
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!("skp.model_sections"))
            .map(String::as_str),
        Some("2")
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!("skp.last_saved_by"))
            .map(String::as_str),
        Some("SketchUp Client 23.2.0")
    );
    assert_eq!(decoded.ir().model.assets.len(), 1);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| SkpLossCode::GeometryPending.matches(note)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| SkpLossCode::AppearancePending.matches(note)));

    let container_only = SkpCodec
        .decode(
            &mut Cursor::new(&bytes),
            &DecodeOptions {
                demand: DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("container-only vff decode succeeds");
    assert!(container_only.ir().model.assets.is_empty());
    assert!(container_only.report().losses.is_empty());
}

#[test]
fn emits_every_declared_loss_code_on_matching_degraded_inputs() {
    // 1. ContainerNoncanonical (recovered VFF ZIP without central directory)
    let mut recovered_vff = default_vff_skp();
    let eocd_pos = recovered_vff
        .windows(4)
        .rposition(|window| window == b"PK\x05\x06")
        .expect("eocd present");
    recovered_vff.truncate(eocd_pos);
    let decoded_recovered = SkpCodec
        .decode(&mut Cursor::new(&recovered_vff), &DecodeOptions::default())
        .expect("recovered VFF decodes");
    assert!(decoded_recovered
        .report()
        .losses
        .iter()
        .any(|note| SkpLossCode::ContainerNoncanonical.matches(note)));

    // 2. VersionMapUnreadable (classic missing End-Of-Version-Map)
    let unterminated = build_classic_skp(&ClassicFixture {
        version: "17.0.1",
        saved_path: "",
        timestamp: 0,
        class_entries: &[("CArcCurve", 3)],
        include_terminator: false,
        include_v18_prefix: false,
        thumbnail_format: None,
        thumbnail_bytes: None,
        trailing_bytes: &[],
    });
    let decoded_unterminated = SkpCodec
        .decode(&mut Cursor::new(&unterminated), &DecodeOptions::default())
        .expect("unterminated classic decodes");
    assert!(decoded_unterminated
        .report()
        .losses
        .iter()
        .any(|note| SkpLossCode::VersionMapUnreadable.matches(note)));

    // 3. VersionMapCapped (classic with more than MAX_VERSION_MAP_ENTRIES classes)
    let many_entries: Vec<(&str, u32)> = vec![("CClass", 1); MAX_VERSION_MAP_ENTRIES + 4];
    let capped_classic = build_classic_skp(&ClassicFixture {
        version: "17.0.1",
        saved_path: "",
        timestamp: 0,
        class_entries: &many_entries,
        include_terminator: true,
        include_v18_prefix: false,
        thumbnail_format: None,
        thumbnail_bytes: None,
        trailing_bytes: &[],
    });
    let decoded_capped_cvm = SkpCodec
        .decode(&mut Cursor::new(&capped_classic), &DecodeOptions::default())
        .expect("capped classic decodes");
    assert!(decoded_capped_cvm
        .report()
        .losses
        .iter()
        .any(|note| SkpLossCode::VersionMapCapped.matches(note)));

    // 4 & 7. MetadataUnreadable and ModelStreamUnreadable (VFF missing meta.dat & model.dat)
    let bare_vff = build_vff_skp("23.0.0", 1, 13, &[("styles/S/style.xml", b"<s/>")]);
    let decoded_bare = SkpCodec
        .decode(&mut Cursor::new(&bare_vff), &DecodeOptions::default())
        .expect("bare VFF decodes");
    assert!(decoded_bare
        .report()
        .losses
        .iter()
        .any(|note| SkpLossCode::MetadataUnreadable.matches(note)));
    assert!(decoded_bare
        .report()
        .losses
        .iter()
        .any(|note| SkpLossCode::ModelStreamUnreadable.matches(note)));
    assert!(decoded_bare
        .report()
        .losses
        .iter()
        .any(|note| SkpLossCode::AppearancePending.matches(note)));

    // 5. MetadataScanCapped (meta.dat exceeding MAX_META_TLV_NODES)
    let mut meta_children = Vec::new();
    for _ in 0..(MAX_META_TLV_NODES + 4) {
        push_tlv(&mut meta_children, 0x0069, &[1]);
    }
    let mut big_meta = Vec::new();
    push_tlv(&mut big_meta, 0x0064, &meta_children);
    let capped_meta_vff = build_vff_skp(
        "24.0.0",
        1,
        15,
        &[
            ("meta/meta.dat", &big_meta),
            ("model.dat", &build_model_dat(&[(501, &[1])])),
        ],
    );
    let decoded_meta_cap = SkpCodec
        .decode(
            &mut Cursor::new(&capped_meta_vff),
            &DecodeOptions::default(),
        )
        .expect("capped meta VFF decodes");
    assert!(decoded_meta_cap
        .report()
        .losses
        .iter()
        .any(|note| SkpLossCode::MetadataScanCapped.matches(note)));

    // 6. ThumbnailUnreadable (classic non-PNG format and VFF non-PNG bytes)
    let bad_thumb_classic = build_classic_skp(&ClassicFixture {
        version: "16.0.1",
        saved_path: "",
        timestamp: 0,
        class_entries: &[("CArcCurve", 3)],
        include_terminator: true,
        include_v18_prefix: false,
        thumbnail_format: Some(1),
        thumbnail_bytes: Some(&[0x42, 0x4D, 0x00, 0x00]),
        trailing_bytes: &[],
    });
    let decoded_bad_thumb_classic = SkpCodec
        .decode(
            &mut Cursor::new(&bad_thumb_classic),
            &DecodeOptions::default(),
        )
        .expect("classic with non-PNG CDib decodes");
    assert!(decoded_bad_thumb_classic
        .report()
        .losses
        .iter()
        .any(|note| SkpLossCode::ThumbnailUnreadable.matches(note)));

    let bad_thumb_vff = build_vff_skp(
        "23.0.0",
        1,
        13,
        &[
            ("meta/preview_thumbnail.png", b"NOT_A_PNG"),
            ("model.dat", &build_model_dat(&[(501, &[1])])),
        ],
    );
    let decoded_bad_thumb_vff = SkpCodec
        .decode(&mut Cursor::new(&bad_thumb_vff), &DecodeOptions::default())
        .expect("VFF with non-PNG thumbnail decodes");
    assert!(decoded_bad_thumb_vff
        .report()
        .losses
        .iter()
        .any(|note| SkpLossCode::ThumbnailUnreadable.matches(note)));

    // 8. ModelScanCapped (model.dat exceeding MAX_MODEL_SECTIONS)
    let many_sections: Vec<(u16, &[u8])> = vec![(501, &[]); MAX_MODEL_SECTIONS + 4];
    let capped_model_vff = build_vff_skp(
        "24.0.0",
        1,
        15,
        &[
            (
                "meta/meta.dat",
                &build_meta_dat("24.0.0", 24, 0, 1, 15, "Inches", None, None),
            ),
            ("model.dat", &build_model_dat(&many_sections)),
        ],
    );
    let decoded_model_cap = SkpCodec
        .decode(
            &mut Cursor::new(&capped_model_vff),
            &DecodeOptions::default(),
        )
        .expect("capped model VFF decodes");
    assert!(decoded_model_cap
        .report()
        .losses
        .iter()
        .any(|note| SkpLossCode::ModelScanCapped.matches(note)));
    assert!(decoded_model_cap
        .report()
        .losses
        .iter()
        .any(|note| SkpLossCode::GeometryPending.matches(note)));
}

#[test]
fn enforces_session_resource_limits() {
    let vff = default_vff_skp();
    let mut tiny_input = DecodePolicy::service();
    tiny_input.limits.max_input_bytes = 32;
    let err = SkpCodec
        .decode(
            &mut Cursor::new(&vff),
            &DecodeOptions {
                policy: tiny_input,
                ..DecodeOptions::default()
            },
        )
        .expect_err("input ceiling refuses oversized input");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::InputBytes
    ));

    let mut tiny_depth = DecodePolicy::service();
    tiny_depth.limits.max_recursion_depth = 2;
    let depth_err = SkpCodec
        .decode(
            &mut Cursor::new(&vff),
            &DecodeOptions {
                policy: tiny_depth,
                ..DecodeOptions::default()
            },
        )
        .expect_err("recursion ceiling refuses deep meta TLV");
    assert!(matches!(
        depth_err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::RecursionDepth
    ));

    let mut tiny_retain = DecodePolicy::service();
    tiny_retain.limits.max_retained_bytes = 4;
    let decoded = SkpCodec
        .decode(
            &mut Cursor::new(&vff),
            &DecodeOptions {
                policy: tiny_retain,
                ..DecodeOptions::default()
            },
        )
        .expect("thumbnail skips cleanly when retained bytes are tight");
    assert!(decoded.ir().model.assets.is_empty());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| SkpLossCode::ThumbnailUnreadable.matches(note)));
}
