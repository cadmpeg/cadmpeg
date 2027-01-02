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

mod part_isolation;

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
        Some(("SketchUp Client 23.2.0", 1_700_000_000)),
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
        version: "16.0.1",
        saved_path: "part.skp",
        timestamp: 1_500_000_000,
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
        Some("16.0.1")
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
        Some("Meters")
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
        thumbnail_format: Some(9),
        thumbnail_bytes: Some(b"BAD!"),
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
    let depth_decoded = SkpCodec
        .decode(
            &mut Cursor::new(&vff),
            &DecodeOptions {
                policy: tiny_depth,
                ..DecodeOptions::default()
            },
        )
        .expect("Part-scoped recursion ceiling isolates deep meta TLV");
    let depth_attrs = &depth_decoded
        .ir()
        .source
        .as_ref()
        .expect("source meta")
        .attributes;
    assert_eq!(
        depth_attrs.get("skp.meta_version").map(String::as_str),
        Some("23.2.0")
    );
    assert!(!depth_attrs.contains_key(&cadmpeg_core::nonblank_const!("skp.last_saved_by")));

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
        .any(|note| SkpLossCode::ThumbnailOverBudget.matches(note)));
}

#[test]
fn sniffs_jpeg_bmp_and_webp_previews_under_png_name() {
    let jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F'];
    let bmp = [b'B', b'M', 0x36, 0x00, 0x00, 0x00, 0x00, 0x00];
    let webp = *b"RIFF\x18\x00\x00\x00WEBPVP8 ";
    let png = minimal_png();
    let cases: [(&[u8], &str); 4] = [
        (&png, "image/png"),
        (&jpeg, "image/jpeg"),
        (&bmp, "image/bmp"),
        (&webp, "image/webp"),
    ];
    for (payload, expected_mime) in cases {
        let model = build_model_dat(&[]);
        let bytes = build_vff_skp(
            "25.0.0",
            1,
            17,
            &[("meta/model_thumbnail.png", payload), ("model.dat", &model)],
        );
        let decoded = SkpCodec
            .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
            .expect("preview decodes");
        assert!(!decoded
            .report()
            .losses
            .iter()
            .any(|note| SkpLossCode::ThumbnailUnreadable.matches(note)));
        assert_eq!(decoded.ir().model.assets.len(), 1);
        assert_eq!(
            decoded.ir().model.assets[0]
                .media_type
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some(expected_mime)
        );
    }
}

fn patch_zip_uncompressed_size(zip_bytes: &mut [u8], target_name: &str, fake_size: u32) {
    let name_bytes = target_name.as_bytes();
    let mut pos = 0usize;
    while pos + 30 <= zip_bytes.len() {
        if &zip_bytes[pos..pos + 4] == b"PK\x03\x04" {
            let nlen = usize::from(u16::from_le_bytes([
                zip_bytes[pos + 26],
                zip_bytes[pos + 27],
            ]));
            let elen = usize::from(u16::from_le_bytes([
                zip_bytes[pos + 28],
                zip_bytes[pos + 29],
            ]));
            if pos + 30 + nlen <= zip_bytes.len()
                && &zip_bytes[pos + 30..pos + 30 + nlen] == name_bytes
            {
                zip_bytes[pos + 22..pos + 26].copy_from_slice(&fake_size.to_le_bytes());
            }
            let csz = cadmpeg_core::decode::index_from_u32(u32::from_le_bytes([
                zip_bytes[pos + 18],
                zip_bytes[pos + 19],
                zip_bytes[pos + 20],
                zip_bytes[pos + 21],
            ]));
            pos += 30 + nlen + elen + csz;
        } else if &zip_bytes[pos..pos + 4] == b"PK\x01\x02" && pos + 46 <= zip_bytes.len() {
            let nlen = usize::from(u16::from_le_bytes([
                zip_bytes[pos + 28],
                zip_bytes[pos + 29],
            ]));
            let elen = usize::from(u16::from_le_bytes([
                zip_bytes[pos + 30],
                zip_bytes[pos + 31],
            ]));
            let clen = usize::from(u16::from_le_bytes([
                zip_bytes[pos + 32],
                zip_bytes[pos + 33],
            ]));
            if pos + 46 + nlen <= zip_bytes.len()
                && &zip_bytes[pos + 46..pos + 46 + nlen] == name_bytes
            {
                zip_bytes[pos + 24..pos + 28].copy_from_slice(&fake_size.to_le_bytes());
            }
            pos += 46 + nlen + elen + clen;
        } else {
            pos += 1;
        }
    }
}

#[test]
fn hostile_inputs_are_bounded_and_keep_rest_of_file_readable() {
    use crate::vff::{
        MAX_ID_LIST_ITEMS, MAX_TEXTURE_MEMBERS, MAX_UNKNOWN_TLV_RECORDS, MAX_XML_MEMBERS,
    };

    let png = minimal_png();
    let meta = build_meta_dat(
        "25.0.0",
        25,
        0,
        1,
        17,
        "Inches",
        Some("meta/preview_thumbnail.png"),
        None,
    );

    // 1. Deeply nested XML attribute <value type="11"> (depth > 16)
    let mut nested_xml = String::from(
        r#"<materialDocument><mat:material xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material" name="Deep" xmlns:n0="http://sketchup.google.com/schemas/1.0/types"><n0:AttributeDictionaries><n0:AttributeDictionary name="D"><n0:Attribute key="k" type="11">"#,
    );
    for _ in 0..24 {
        nested_xml.push_str(r#"<n0:value type="11">"#);
    }
    nested_xml.push_str(r#"<n0:value type="4">1</n0:value>"#);
    for _ in 0..24 {
        nested_xml.push_str("</n0:value>");
    }
    nested_xml.push_str("</n0:Attribute></n0:AttributeDictionary></n0:AttributeDictionaries></mat:material></materialDocument>");
    let mut mat_sec = Vec::new();
    let mut mat_item = Vec::new();
    let mut eb = Vec::new();
    push_tlv(&mut eb, 0x05DE, &[10]);
    push_tlv(&mut mat_item, 0x05DC, &eb);
    push_tlv(&mut mat_item, 0x32CC, b"Deep");
    let mut mat_list = Vec::new();
    push_tlv(&mut mat_list, 0x32C8, &mat_item);
    let mut mat_wrap = Vec::new();
    push_tlv(&mut mat_wrap, 0x30D5, &mat_list);
    push_tlv(&mut mat_sec, 0x30D4, &mat_wrap);
    let deep_xml_skp = build_vff_skp(
        "25.0.0",
        1,
        17,
        &[
            ("meta/meta.dat", &meta),
            ("meta/preview_thumbnail.png", &png),
            ("materials/Deep/material.xml", nested_xml.as_bytes()),
            ("model.dat", &build_model_dat(&[(0x01F7, &mat_sec)])),
        ],
    );
    let decoded = SkpCodec
        .decode(&mut Cursor::new(&deep_xml_skp), &DecodeOptions::default())
        .expect("deep xml decodes cleanly");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SkpLossCode::NestingLimit.matches(n)));
    assert_eq!(decoded.ir().model.assets.len(), 1);

    // 2. Trailing bytes after model.dat root 0x01F4
    let mut trailing_model = build_model_dat(&[]);
    trailing_model.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
    let trailing_skp = build_vff_skp(
        "25.0.0",
        1,
        17,
        &[
            ("meta/meta.dat", &meta),
            ("meta/preview_thumbnail.png", &png),
            ("model.dat", &trailing_model),
        ],
    );
    let decoded = SkpCodec
        .decode(&mut Cursor::new(&trailing_skp), &DecodeOptions::default())
        .expect("trailing model bytes decode cleanly");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SkpLossCode::RecordMalformed.matches(n)));
    assert_eq!(decoded.ir().model.assets.len(), 1);

    // 3. Huge unknown TLV count inside 0x1388
    let mut defc = Vec::new();
    for _ in 0..(MAX_UNKNOWN_TLV_RECORDS + 32) {
        push_tlv(&mut defc, 0x7FF0, &[]);
    }
    let unknown_skp = build_vff_skp(
        "25.0.0",
        1,
        17,
        &[
            ("meta/meta.dat", &meta),
            ("meta/preview_thumbnail.png", &png),
            (
                "model.dat",
                &build_model_dat(&[(0x01F6, &{
                    let mut e = Vec::new();
                    push_tlv(&mut e, 0x1388, &defc);
                    e
                })]),
            ),
        ],
    );
    let decoded = SkpCodec
        .decode(&mut Cursor::new(&unknown_skp), &DecodeOptions::default())
        .expect("unknown tlv flood decodes cleanly");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SkpLossCode::ModelScanCapped.matches(n)));
    assert_eq!(decoded.ir().model.assets.len(), 1);

    // 4. Huge len-prefixed ID list in scene hidden layers
    let mut huge_ids = Vec::with_capacity((MAX_ID_LIST_ITEMS + 16) * 2);
    for _ in 0..(MAX_ID_LIST_ITEMS + 16) {
        huge_ids.push(1);
        huge_ids.push(1);
    }
    let mut page_body = Vec::new();
    push_tlv(&mut page_body, 0x7150, &huge_ids);
    let mut page = Vec::new();
    push_tlv(&mut page, 0x7148, &page_body);
    let mut page_items = Vec::new();
    push_tlv(&mut page_items, 0x6D61, &page);
    let mut page_list = Vec::new();
    push_tlv(&mut page_list, 0x6D60, &page_items);
    let id_skp = build_vff_skp(
        "25.0.0",
        1,
        17,
        &[
            ("meta/meta.dat", &meta),
            ("meta/preview_thumbnail.png", &png),
            ("model.dat", &build_model_dat(&[(0x0207, &page_list)])),
        ],
    );
    let decoded = SkpCodec
        .decode(&mut Cursor::new(&id_skp), &DecodeOptions::default())
        .expect("huge id list decodes cleanly");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SkpLossCode::ModelScanCapped.matches(n)));
    assert_eq!(decoded.ir().model.assets.len(), 1);

    // 5. XML member count cap
    let mut xml_names = Vec::new();
    for i in 0..=(MAX_XML_MEMBERS + 4) {
        xml_names.push(format!("materials/m{i}/material.xml"));
    }
    let mut xml_entries: Vec<(&str, &[u8])> = vec![
        ("meta/meta.dat", &meta),
        ("meta/preview_thumbnail.png", &png),
    ];
    let model_empty = build_model_dat(&[]);
    xml_entries.push(("model.dat", &model_empty));
    for name in &xml_names {
        xml_entries.push((name.as_str(), b"<materialDocument/>"));
    }
    let xml_cap_skp = build_vff_skp("25.0.0", 1, 17, &xml_entries);
    let decoded = SkpCodec
        .decode(&mut Cursor::new(&xml_cap_skp), &DecodeOptions::default())
        .expect("xml member cap decodes cleanly");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SkpLossCode::ModelScanCapped.matches(n)));
    assert_eq!(decoded.ir().model.assets.len(), 1);

    // 6. Texture member count cap (300 materials x 4 PBR textures = 1200 refs)
    let tex_xml = br#"<materialDocument><mat:material xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material" name="T"><mat:pbrMR><mat:metallic_texture file_name="a.png"/><mat:roughness_texture file_name="b.png"/><mat:normal_texture file_name="c.png"/><mat:occlusion_texture file_name="d.png"/></mat:pbrMR></mat:material></materialDocument>"#;
    let tex_mat_count = (MAX_TEXTURE_MEMBERS / 4) + 2;
    let mut tex_names = Vec::new();
    for i in 0..tex_mat_count {
        tex_names.push(format!("materials/t{i}/material.xml"));
    }
    let mut tex_entries: Vec<(&str, &[u8])> = vec![
        ("meta/meta.dat", &meta),
        ("meta/preview_thumbnail.png", &png),
        ("model.dat", &model_empty),
    ];
    for name in &tex_names {
        tex_entries.push((name.as_str(), tex_xml));
    }
    let tex_cap_skp = build_vff_skp("25.0.0", 1, 17, &tex_entries);
    let decoded = SkpCodec
        .decode(&mut Cursor::new(&tex_cap_skp), &DecodeOptions::default())
        .expect("texture cap decodes cleanly");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SkpLossCode::TextureUnreadable.matches(n)));
    assert_eq!(decoded.ir().model.assets.len(), 1);

    // 7. False huge size & expanding Deflate member (zip bomb) on optional XML
    let big_xml = format!(
        "<materialDocument>{}</materialDocument>",
        "a".repeat(65_536)
    );
    let mut bomb_skp = build_vff_skp(
        "25.0.0",
        1,
        17,
        &[
            ("meta/meta.dat", &meta),
            ("meta/preview_thumbnail.png", &png),
            ("materials/Bomb/material.xml", big_xml.as_bytes()),
            ("model.dat", &model_empty),
        ],
    );
    patch_zip_uncompressed_size(&mut bomb_skp, "materials/Bomb/material.xml", 16);
    let decoded = SkpCodec
        .decode(&mut Cursor::new(&bomb_skp), &DecodeOptions::default())
        .expect("expanding optional member is isolated");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SkpLossCode::MaterialXmlUnreadable.matches(n)));
    assert_eq!(decoded.ir().model.assets.len(), 1);

    let mut false_big_skp = build_vff_skp(
        "25.0.0",
        1,
        17,
        &[
            ("meta/meta.dat", &meta),
            ("meta/preview_thumbnail.png", &png),
            ("materials/Huge/material.xml", b"<materialDocument/>"),
            ("model.dat", &model_empty),
        ],
    );
    patch_zip_uncompressed_size(
        &mut false_big_skp,
        "materials/Huge/material.xml",
        500_000_000,
    );
    let decoded = SkpCodec
        .decode(&mut Cursor::new(&false_big_skp), &DecodeOptions::default())
        .expect("false huge declared size is isolated");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SkpLossCode::MaterialXmlUnreadable.matches(n)));
    assert_eq!(decoded.ir().model.assets.len(), 1);

    // 8. Remaining total decompression budget exceeded by second optional Deflate member
    let medium_xml_a = format!(
        "<materialDocument>{}</materialDocument>",
        "x".repeat(14_000)
    );
    let medium_xml_b = format!(
        "<materialDocument>{}</materialDocument>",
        "y".repeat(14_000)
    );
    let rem_budget_skp = build_vff_skp(
        "25.0.0",
        1,
        17,
        &[
            ("meta/meta.dat", &meta),
            ("meta/preview_thumbnail.png", &png),
            ("materials/A/material.xml", medium_xml_a.as_bytes()),
            ("materials/B/material.xml", medium_xml_b.as_bytes()),
            ("model.dat", &model_empty),
        ],
    );
    let mut tight_decomp = DecodePolicy::service();
    tight_decomp.limits.max_decompressed_bytes_total = 20_000;
    let decoded = SkpCodec
        .decode(
            &mut Cursor::new(&rem_budget_skp),
            &DecodeOptions {
                policy: tight_decomp,
                ..DecodeOptions::default()
            },
        )
        .expect("remaining decompression budget isolates one optional member");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SkpLossCode::MaterialXmlUnreadable.matches(n)));
    assert_eq!(decoded.ir().model.assets.len(), 1);

    // 9. Component definition cycle through public decode path
    let mut def_a = Vec::new();
    let mut cont_a = Vec::new();
    let mut d_hdr_a = Vec::new();
    let mut eb_a = Vec::new();
    push_tlv(&mut eb_a, 0x05DE, &[100]);
    push_tlv(&mut d_hdr_a, 0x05DC, &eb_a);
    push_tlv(&mut cont_a, 0x07D0, &d_hdr_a);
    let mut inst_a = Vec::new();
    let mut i_eb_a = Vec::new();
    push_tlv(&mut i_eb_a, 0x05DE, &[101]);
    let mut i_hdr_a = Vec::new();
    push_tlv(&mut i_hdr_a, 0x05DC, &i_eb_a);
    push_tlv(&mut inst_a, 0x07D0, &i_hdr_a);
    push_tlv(&mut inst_a, 0x1967, &[100]);
    let mut i_rec_a = Vec::new();
    push_tlv(&mut i_rec_a, 0x1964, &inst_a);
    push_tlv(&mut cont_a, 0x138C, &i_rec_a);
    push_tlv(&mut def_a, 0x1388, &cont_a);
    let mut def_rec = Vec::new();
    push_tlv(&mut def_rec, 0x157C, &def_a);
    let mut def_list = Vec::new();
    push_tlv(&mut def_list, 0x1771, &def_rec);
    let mut def_sec = Vec::new();
    push_tlv(&mut def_sec, 0x1770, &def_list);
    let cycle_skp = build_vff_skp(
        "25.0.0",
        1,
        17,
        &[
            ("meta/meta.dat", &meta),
            ("meta/preview_thumbnail.png", &png),
            ("model.dat", &build_model_dat(&[(0x01F9, &def_sec)])),
        ],
    );
    let decoded = SkpCodec
        .decode(&mut Cursor::new(&cycle_skp), &DecodeOptions::default())
        .expect("cycle decodes cleanly");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| SkpLossCode::DefinitionCycle.matches(n)));
    assert_eq!(decoded.ir().model.assets.len(), 1);

    // 10. Tight entity budget on line styles and options skips excess cleanly
    let mut ls_list = Vec::new();
    for i in 0..40_u8 {
        let mut ls = Vec::new();
        let mut eb = Vec::new();
        push_tlv(&mut eb, 0x05DE, &[10 + i]);
        push_tlv(&mut ls, 0x05DC, &eb);
        push_tlv(&mut ls, 0x4077, b"Dash");
        push_tlv(&mut ls_list, 0x4076, &ls);
    }
    let mut ls_wrap = Vec::new();
    push_tlv(&mut ls_wrap, 0x4075, &ls_list);
    let mut ls_mgr = Vec::new();
    push_tlv(&mut ls_mgr, 0x4074, &ls_wrap);
    let budget_skp = build_vff_skp(
        "25.0.0",
        1,
        17,
        &[
            ("meta/meta.dat", &meta),
            ("meta/preview_thumbnail.png", &png),
            ("model.dat", &build_model_dat(&[(0x0208, &ls_mgr)])),
        ],
    );
    let mut tight_entities = DecodePolicy::service();
    tight_entities.limits.max_entities = 10;
    let decoded = SkpCodec.decode(
        &mut Cursor::new(&budget_skp),
        &DecodeOptions {
            policy: tight_entities,
            ..DecodeOptions::default()
        },
    );
    match decoded {
        Ok(doc) => {
            assert!(doc
                .report()
                .losses
                .iter()
                .any(|n| SkpLossCode::RecordMalformed.matches(n)));
            assert_eq!(doc.ir().model.assets.len(), 1);
        }
        Err(DecodeFailure::Codec(CodecError::ResourceLimit(limit))) => {
            assert_eq!(limit.dimension, ResourceDimension::Entities);
        }
        Err(other) => panic!("unexpected failure under tight entity budget: {other:?}"),
    }
}

fn tlv(tag: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + payload.len());
    crate::test_support::push_tlv(&mut out, tag, payload);
    out
}

fn tlv_many(items: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (tag, payload) in items {
        crate::test_support::push_tlv(&mut out, *tag, payload);
    }
    out
}

fn f64s(vals: &[f64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vals.len() * 8);
    for v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn var_id(id: u64) -> Vec<u8> {
    let raw = id.to_le_bytes();
    let end = raw.iter().rposition(|&b| b != 0).map_or(1, |i| i + 1);
    raw[..end].to_vec()
}

#[test]
fn decodes_vff_looks_end_to_end_via_public_path() {
    let png = minimal_png();
    let meta = build_meta_dat("26.1.0", 26, 0, 1, 20, "Inches", None, None);
    let mat_shift_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<materialDocument xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material">
  <mat:material name="TileShift" type="2" workflow="0" colorRed="200" colorGreen="100" colorBlue="50" colorizeType="0" trans="0.7" useTrans="1" hasTexture="1">
    <mat:texture textureFilename="dir\tile.png" xScale="10" yScale="20" avgColor="4286611584">
      <mat:images><mat:image id="1" path="./tile.png" file_name="tile.png"/></mat:images>
    </mat:texture>
  </mat:material>
</materialDocument>"#;
    let mat_pbr_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<materialDocument xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material">
  <mat:material name="Steel" type="1" workflow="1" colorRed="180" colorGreen="180" colorBlue="180" colorizeType="0" trans="0.7" useTrans="0" hasTexture="1">
    <mat:texture textureFilename="tile.png" xScale="10" yScale="20" avgColor="4286611584">
      <mat:images><mat:image id="1" path="materials/TileShift/tile.png" file_name="tile.png"/></mat:images>
    </mat:texture>
    <mat:pbrMR xScale="10" yScale="20">
      <mat:enable_metalness>0</mat:enable_metalness>
      <mat:metallicFactor>1</mat:metallicFactor>
      <mat:enable_roughness>1</mat:enable_roughness>
      <mat:roughnessFactor>0.35</mat:roughnessFactor>
    </mat:pbrMR>
  </mat:material>
</materialDocument>"#;
    let mat_layer_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<materialDocument xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material">
  <mat:material name="Layer_Layer0" type="0" colorRed="100" colorGreen="120" colorBlue="140" trans="0" useTrans="0" hasTexture="0"/>
</materialDocument>"#;
    let sty_saved_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<styleDocument xmlns:sty="http://sketchup.google.com/schemas/sketchup/1.0/style" xmlns:t="http://sketchup.google.com/schemas/sketchup/1.0/types">
  <sty:style name="Default">
    <sty:item id="2002"><t:variant type="4">-1</t:variant></sty:item>
    <sty:item id="4000"><t:variant type="4">-1</t:variant></sty:item>
    <sty:item id="5000"><t:variant type="1">1</t:variant></sty:item>
    <sty:item id="5001"><t:variant type="13"><wmlist count="1"><screenimages><screenimage name="Logo" info_filename="dir/secret/logo.png"><images><image id="1" path="watermarks/logo.png"/></images></screenimage></screenimages></wmlist></t:variant></sty:item>
    <sty:item id="7011"><t:variant type="1">0</t:variant></sty:item>
  </sty:style>
</styleDocument>"#;
    let sty_work_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<styleDocument xmlns:sty="http://sketchup.google.com/schemas/sketchup/1.0/style" xmlns:t="http://sketchup.google.com/schemas/sketchup/1.0/types">
  <sty:style name="Default">
    <sty:item id="7011"><t:variant type="1">1</t:variant></sty:item>
  </sty:style>
</styleDocument>"#;

    let mats_sec = tlv(
        0x30D4,
        &tlv(
            0x30D5,
            &tlv_many(&[
                (
                    0x32C8,
                    tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(11))),
                        (0x32CC, b"Steel".to_vec()),
                    ]),
                ),
                (
                    0x32C8,
                    tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(10))),
                        (0x32CC, b"TileShift".to_vec()),
                    ]),
                ),
            ]),
        ),
    );
    let layers_sec = tlv(
        0x3A98,
        &tlv(
            0x3A99,
            &tlv(
                0x3C8C,
                &tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(30))),
                    (0x3C8D, b"Layer0".to_vec()),
                    (0x3C8E, vec![0]),
                    (
                        0x3C8F,
                        tlv(
                            0x32C8,
                            &tlv_many(&[
                                (0x05DC, tlv(0x05DE, &var_id(31))),
                                (0x32CC, b"Layer_Layer0".to_vec()),
                                (0x32CA, vec![1]),
                            ]),
                        ),
                    ),
                ]),
            ),
        ),
    );
    let styles_sec = tlv(
        0x6978,
        &tlv_many(&[
            (
                0x6979,
                tlv(
                    0x6B6C,
                    &tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(20))),
                        (0x6B6F, b"Default".to_vec()),
                        (0x6B6E, b"dir/example.style".to_vec()),
                    ]),
                ),
            ),
            (0x697A, var_id(20)),
            (0x697B, tlv(0x6B6C, &tlv(0x6B6F, b"Work"))),
        ]),
    );
    let expected_uv = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 2.0, 3.0, 1.0];
    let uv_side = tlv(
        0x2713,
        &tlv_many(&[
            (0x2714, 1_u32.to_le_bytes().to_vec()),
            (0x2715, f64s(&expected_uv)),
        ]),
    );
    let uv_rec = tlv(0x2710, &tlv(0x2711, &uv_side));
    let verts = tlv_many(&[
        (
            0x09C4,
            tlv_many(&[
                (0x05DC, tlv(0x05DE, &var_id(1))),
                (0x09C5, f64s(&[0.0, 0.0, 0.0])),
            ]),
        ),
        (
            0x09C4,
            tlv_many(&[
                (0x05DC, tlv(0x05DE, &var_id(2))),
                (0x09C5, f64s(&[10.0, 0.0, 0.0])),
            ]),
        ),
        (
            0x09C4,
            tlv_many(&[
                (0x05DC, tlv(0x05DE, &var_id(3))),
                (0x09C5, f64s(&[0.0, 10.0, 0.0])),
            ]),
        ),
    ]);
    let edges = tlv_many(&[
        (
            0x0BB8,
            tlv_many(&[
                (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(4)))),
                (0x0BB9, var_id(1)),
                (0x0BBA, var_id(2)),
            ]),
        ),
        (
            0x0BB8,
            tlv_many(&[
                (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(5)))),
                (0x0BB9, var_id(2)),
                (0x0BBA, var_id(3)),
            ]),
        ),
        (
            0x0BB8,
            tlv_many(&[
                (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(6)))),
                (0x0BB9, var_id(3)),
                (0x0BBA, var_id(1)),
            ]),
        ),
    ]);
    let edge_uses = tlv_many(&[
        (0x0FA0, tlv_many(&[(0x0FA1, var_id(4))])),
        (0x0FA0, tlv_many(&[(0x0FA1, var_id(5))])),
        (0x0FA0, tlv_many(&[(0x0FA1, var_id(6))])),
    ]);
    let loop_tlv = tlv(0x1194, &tlv(0x1195, &edge_uses));
    let face = tlv(
        0x0DAC,
        &tlv_many(&[
            (
                0x07D0,
                tlv_many(&[
                    (
                        0x05DC,
                        tlv_many(&[
                            (0x05DE, var_id(7)),
                            (0x05DD, tlv(0x36B1, &tlv(0x36B2, &uv_rec))),
                        ]),
                    ),
                    (0x07D1, var_id(10)),
                ]),
            ),
            (0x0DAD, f64s(&[0.0, 0.0, 1.0, 0.0])),
            (0x0DAE, loop_tlv),
            (0x0DAF, var_id(11)),
        ]),
    );
    let entities = tlv(
        0x1388,
        &tlv_many(&[(0x1389, verts), (0x138A, edges), (0x138B, face)]),
    );
    let model_dat = build_model_dat(&[
        (0x01F6, &entities),
        (0x01F7, &mats_sec),
        (0x01F8, &layers_sec),
        (0x0206, &styles_sec),
    ]);
    let skp = build_vff_skp(
        "26.1.0",
        1,
        20,
        &[
            ("meta/meta.dat", &meta),
            ("materials/TileShift/material.xml", mat_shift_xml),
            ("materials/TileShift/tile.png", &png),
            ("materials/Steel/material.xml", mat_pbr_xml),
            ("materials/Layer_Layer0/material.xml", mat_layer_xml),
            ("styles/Default/style.xml", sty_saved_xml),
            ("styles/Work/style.xml", sty_work_xml),
            ("model.dat", &model_dat),
        ],
    );
    let decoded = SkpCodec
        .decode(&mut Cursor::new(&skp), &DecodeOptions::default())
        .expect("VFF looks fixture decodes");
    let ir = decoded.ir();
    assert_eq!(ir.model.assets.len(), 1);
    assert!(
        !ir.model
            .appearances
            .iter()
            .any(|a| a.name.as_deref() == Some("Layer_Layer0")),
        "internal tag-only material must not appear in model.appearances"
    );
    let shift = ir
        .model
        .appearances
        .iter()
        .find(|a| a.name.as_deref() == Some("TileShift"))
        .unwrap();
    assert!((shift.base_color.unwrap().a.get() - 0.3).abs() < 1e-6);
    assert_eq!(shift.properties.get("skp.colorized").unwrap().get(), 1.0);
    let steel = ir
        .model
        .appearances
        .iter()
        .find(|a| a.name.as_deref() == Some("Steel"))
        .unwrap();
    assert!((steel.base_color.unwrap().a.get() - 1.0).abs() < 1e-6);
    assert!(!steel.properties.contains_key("metallic"));
    assert!((steel.properties.get("roughness").unwrap().get() - 0.35).abs() < 1e-6);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| SkpLossCode::ColorizedTexture.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| SkpLossCode::ColorByTagActive.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| SkpLossCode::StyleWatermarks.matches(l)
            && l.severity == cadmpeg_ir::report::Severity::Info));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| SkpLossCode::BackFaceMaterial.matches(l)
            && l.severity == cadmpeg_ir::report::Severity::Warning));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| SkpLossCode::FaceUvMapping.matches(l)));
    let ns = ir.native.namespace_any("skp").unwrap();
    let uv_json = ns.arenas().get("face_uv_mappings").unwrap()[0]
        .stored_fields_json()
        .unwrap();
    let uv_val: serde_json::Value = serde_json::from_str(uv_json).unwrap();
    let got_uv: Vec<f64> = uv_val["matrix_3x3"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    assert_eq!(got_uv, expected_uv);
    let style_json = ns.arenas().get("styles").unwrap()[0].canonical_json_view();
    assert!(style_json.contains("dir/example.style"));
    assert!(style_json.contains("logo.png"));
    assert!(validate_neutral(ir)
        .unwrap()
        .findings
        .iter()
        .all(|f| f.check != cadmpeg_ir::report::check::Check::ArenaOrder));
}

#[test]
fn public_decode_covers_camera_unit_dir_radial_curve_target_scene_flags_and_design_only_guide() {
    let meta = build_meta_dat("26.0.0", 26, 0, 1, 18, "Inches", None, None);
    let cam_sec = tlv(
        0x34BC,
        &tlv_many(&[
            (0x34BD, f64s(&[10.0, 0.0, 0.0])),
            (0x34BE, f64s(&[0.0, 0.0, 0.0])),
            (0x34BF, f64s(&[0.0, 0.0, 1.0])),
            (0x34C2, vec![1]),
            (0x34C4, f64s(&[35.0])),
        ]),
    );
    let page_sec = tlv(
        0x6D60,
        &tlv(
            0x6D61,
            &tlv(
                0x7148,
                &tlv_many(&[
                    (0x6F54, tlv(0x05DC, &tlv(0x05DE, &var_id(90)))),
                    (0x7149, 0x0004_u32.to_le_bytes().to_vec()),
                    (0x714E, tlv(0x6590, &[])),
                    (0x7153, b"ShadowsOnly".to_vec()),
                ]),
            ),
        ),
    );
    let verts = tlv_many(&[
        (
            0x09C4,
            tlv_many(&[
                (0x05DC, tlv(0x05DE, &var_id(1))),
                (0x09C5, f64s(&[5.0, 0.0, 0.0])),
            ]),
        ),
        (
            0x09C4,
            tlv_many(&[
                (0x05DC, tlv(0x05DE, &var_id(2))),
                (0x09C5, f64s(&[0.0, 5.0, 0.0])),
            ]),
        ),
    ]);
    let edge = tlv(
        0x0BB8,
        &tlv_many(&[
            (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(3)))),
            (0x0BB9, var_id(1)),
            (0x0BBA, var_id(2)),
            (0x0BBB, var_id(4)),
        ]),
    );
    let arc = tlv(
        0x4C2C,
        &tlv_many(&[
            (
                0x4A38,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(4))),
                    (0x4A39, 4_u32.to_le_bytes().to_vec()),
                ]),
            ),
            (
                0x4C2D,
                f64s(&[
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    1.0,
                    0.0,
                    1.0,
                    0.0,
                    0.0,
                    0.0,
                    1.0,
                    0.0,
                    5.0,
                    0.0,
                    std::f64::consts::FRAC_PI_2,
                ]),
            ),
        ]),
    );
    let rad_dim = tlv(
        0x5DC0,
        &tlv_many(&[
            (0x59D8, tlv(0x07D0, &tlv(0x05DC, &tlv(0x05DE, &var_id(50))))),
            (0x5DC1, var_id(3)),
            (0x5DC3, f64s(&[0.5])),
            (0x5DC4, f64s(&[1.25])),
            (0x5DC5, vec![0]),
        ]),
    );
    let guide_pt = tlv(
        0x426C,
        &tlv_many(&[
            (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(60)))),
            (0x426D, f64s(&[1.0, 2.0, 3.0])),
            (0x426E, f64s(&[0.0, 0.0, 0.0])),
            (0x426F, vec![1]),
        ]),
    );
    let comp_def = tlv(
        0x1770,
        &tlv(
            0x1771,
            &tlv(
                0x157C,
                &tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(70))),
                    (0x157E, b"WithGuide".to_vec()),
                    (0x1388, tlv(0x1392, &guide_pt)),
                ]),
            ),
        ),
    );
    let entities = tlv(
        0x1388,
        &tlv_many(&[
            (0x1389, verts),
            (0x138A, edge),
            (0x1397, arc),
            (0x139A, rad_dim),
        ]),
    );
    let model_dat = build_model_dat(&[
        (0x01F6, &entities),
        (0x01F9, &comp_def),
        (0x01FA, &cam_sec),
        (0x0207, &page_sec),
    ]);
    let skp = build_vff_skp(
        "26.0.0",
        1,
        18,
        &[("meta/meta.dat", &meta), ("model.dat", &model_dat)],
    );

    let decoded = SkpCodec
        .decode(&mut Cursor::new(&skp), &DecodeOptions::default())
        .expect("public VFF notes fixture decodes");
    let ir = decoded.ir();
    let cam = ir
        .model
        .drawings
        .iter()
        .find(|d| d.id.as_str().ends_with("#camera"))
        .expect("model camera present");
    let cadmpeg_ir::drawings::DrawingDefinition::View(view) = &cam.definition else {
        panic!("expected view");
    };
    let dir = cadmpeg_ir::math::Vector3::from(*view.direction.expect("dir").as_raw());
    assert!(
        (dir.norm() - 1.0).abs() < 1e-12,
        "camera direction must be unit length, got {}",
        dir.norm()
    );
    assert!((view.perspective.expect("persp").get() - 254.0).abs() < 1e-9);

    let scene_losses: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|l| SkpLossCode::ScenePropertiesNative.matches(l))
        .collect();
    assert_eq!(scene_losses.len(), 1);
    assert_eq!(scene_losses[0].severity, cadmpeg_ir::report::Severity::Info);
    assert_eq!(scene_losses[0].count, Some(2));

    let rad_sem = ir
        .model
        .pmi
        .iter()
        .find(|p| p.id == crate::ids::pmi_id("dim-sem", 0, 50))
        .expect("radial dim sem");
    assert!(
        matches!(
            rad_sem.targets.first().map(|t| &t.entity),
            Some(cadmpeg_ir::pmi::PmiTarget::Curve { curve }) if *curve == crate::ids::curve_id(0, 4)
        ),
        "expected radial dim target curve, got {:?}",
        rad_sem.targets
    );
    let rad_pres = ir
        .model
        .pmi
        .iter()
        .find(|p| p.id == crate::ids::pmi_id("dim-pres", 0, 50))
        .expect("radial dim pres");
    let off_key = cadmpeg_ir::design::names::CodecName::new(
        &cadmpeg_ir::design::names::CodecId::new("skp").unwrap(),
        "offset_mm",
    )
    .unwrap();
    assert!(matches!(
        rad_pres.source_settings.get(&off_key),
        Some(cadmpeg_ir::design::options::NativeOption::Real(
            cadmpeg_ir::design::dimension::Dimension::Literal(r)
        )) if (r.get() - 1.25 * 25.4).abs() < 1e-9
    ));

    // Guide point in WithGuide emits a design datum with summed Info metadata note.
    assert!(
        !ir.design.features.is_empty(),
        "expected guide datum feature in full decode"
    );
    let guide_notes: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|l| SkpLossCode::GuidePropertiesNative.matches(l))
        .collect();
    assert_eq!(guide_notes.len(), 1);
    assert_eq!(guide_notes[0].severity, cadmpeg_ir::report::Severity::Info);
}

#[test]
fn decodes_classic_skp_geometry_looks_and_notes_end_to_end() {
    fn u16le(out: &mut Vec<u8>, v: u16) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    fn u32le(out: &mut Vec<u8>, v: u32) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    fn u64le(out: &mut Vec<u8>, v: u64) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    fn f64le(out: &mut Vec<u8>, v: f64) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    fn vec3(out: &mut Vec<u8>, v: [f64; 3]) {
        for c in v {
            f64le(out, c);
        }
    }
    fn new_cls(out: &mut Vec<u8>, schema: u16, name: &str) {
        u16le(out, 0xFFFF);
        u16le(out, schema);
        u16le(out, u16::try_from(name.len()).unwrap());
        out.extend_from_slice(name.as_bytes());
    }
    fn pre(out: &mut Vec<u8>) {
        u16le(out, 0);
        out.push(0);
    }
    fn draw(out: &mut Vec<u8>, mat_slot: u16, layer_slot: u16) {
        u16le(out, mat_slot);
        out.extend_from_slice(&[0, 1, 1, 0, 0, 0]);
        u16le(out, layer_slot);
    }
    let mut out = skp_preamble("20.0.1");
    out.extend_from_slice(&[0x22; 16]);
    crate::test_support::push_mfc_utf16(&mut out, "synthetic.skp");
    u32le(&mut out, 1_700_000_000);
    out.extend_from_slice(&crate::classic::VERSION_MAP_MARKER);
    for (cls, ver) in [
        ("CCamera", 5_u32),
        ("CDrawingElement", 9),
        ("CEntity", 5),
        ("CLayer", 3),
        ("CLayerManager", 7),
        ("CRenderingOptions", 39),
        ("CSkFont", 1),
        ("CSketchUpModel", 29),
        ("CSkpStyle", 2),
        ("CTextStyle", 5),
        (crate::classic::VERSION_MAP_TERMINATOR, 0),
    ] {
        crate::test_support::push_mfc_utf16(&mut out, cls);
        u32le(&mut out, ver);
    }
    u32le(&mut out, 1);
    u32le(&mut out, 1200);
    u32le(&mut out, 0);
    u64le(&mut out, 500);
    u16le(&mut out, 0);
    u32le(&mut out, 1);
    out.extend_from_slice(&[0; 7]);
    u32le(&mut out, 0);
    crate::test_support::push_mfc_utf16(&mut out, "");
    u32le(&mut out, 3);
    u32le(&mut out, 0);
    u16le(&mut out, 0);
    u16le(&mut out, 0);
    // Start camera (cls 3 obj 4)
    new_cls(&mut out, 5, "CCamera");
    vec3(&mut out, [0.0, -10.0, 0.0]);
    vec3(&mut out, [0.0, 0.0, 0.0]);
    vec3(&mut out, [0.0, 0.0, 1.0]);
    f64le(&mut out, 1.0);
    f64le(&mut out, 100.0);
    out.push(1);
    f64le(&mut out, 35.0);
    f64le(&mut out, 10.0);
    vec3(&mut out, [0.0, 0.0, 0.0]);
    f64le(&mut out, 1.0);
    out.push(1);
    out.push(0);
    crate::test_support::push_mfc_utf16(&mut out, "");
    f64le(&mut out, 0.0);
    out.push(0);
    f64le(&mut out, 1.0);
    f64le(&mut out, 0.0);
    f64le(&mut out, 0.0);
    // CRenderingOptions@39 + post_ro
    pre(&mut out);
    out.extend_from_slice(&[0; 213]);
    u32le(&mut out, 0);
    u32le(&mut out, 1);
    // Root CComponent base
    pre(&mut out);
    draw(&mut out, 0, 0);
    // CMaterialManager: 2 materials (cls 5, obj 6 & obj 7)
    pre(&mut out);
    u32le(&mut out, 2);
    new_cls(&mut out, 12, "CMaterial");
    pre(&mut out);
    crate::test_support::push_mfc_utf16(&mut out, "OpaqueIgnored");
    u16le(&mut out, 0);
    out.extend_from_slice(&[100, 150, 200, 80]);
    crate::test_support::push_mfc_utf16(&mut out, "");
    u32le(&mut out, 0);
    u32le(&mut out, 0);
    f64le(&mut out, 0.7);
    out.push(0); // use_transparency = 0 -> opacity 1.0
    u16le(&mut out, 0x8005);
    pre(&mut out);
    crate::test_support::push_mfc_utf16(&mut out, "Translucent");
    u16le(&mut out, 0);
    out.extend_from_slice(&[100, 150, 200, 255]);
    crate::test_support::push_mfc_utf16(&mut out, "");
    u32le(&mut out, 0);
    u32le(&mut out, 0);
    f64le(&mut out, 0.7);
    out.push(1); // use_transparency = 1 -> opacity 0.3
    u16le(&mut out, 0); // active_material
                        // CLayerManager (cls 8, obj 9)
    pre(&mut out);
    u32le(&mut out, 1);
    new_cls(&mut out, 3, "CLayer");
    pre(&mut out);
    crate::test_support::push_mfc_utf16(&mut out, "Layer0");
    out.extend_from_slice(&[0, 0, 0, 0]);
    crate::test_support::push_mfc_utf16(&mut out, "Layer_Layer0");
    u16le(&mut out, 0x0100);
    out.extend_from_slice(&[255, 255, 255, 255]);
    crate::test_support::push_mfc_utf16(&mut out, "");
    out.extend_from_slice(&[0; 21]);
    u16le(&mut out, 0);
    u16le(&mut out, 9);
    // CDefinitionList (CLayerManager@7 root CLayerGroup)
    pre(&mut out);
    crate::test_support::push_mfc_utf16(&mut out, "");
    u32le(&mut out, 0);
    u32le(&mut out, 0);
    out.push(1);
    u32le(&mut out, 0);
    // RootEntities: 1 triangle face (with CFaceTextureCoords) + 1 text
    u32le(&mut out, 2);
    new_cls(&mut out, 3, "CFace"); // cls 10, obj 11
    u16le(&mut out, 0); // attr container null
    out.push(0);
    draw(&mut out, 7, 9);
    for c in [0.0, 0.0, 1.0, 0.0] {
        f64le(&mut out, c);
    }
    u32le(&mut out, 1);
    new_cls(&mut out, 1, "CLoop"); // cls 12, obj 13
    pre(&mut out);
    out.extend_from_slice(&[1, 0]);
    new_cls(&mut out, 1, "CEdgeUse"); // cls 14, obj 15
    pre(&mut out);
    new_cls(&mut out, 2, "CEdge"); // cls 16, obj 17
    pre(&mut out);
    draw(&mut out, 0, 9);
    new_cls(&mut out, 0, "CVertex"); // cls 18, obj 19
    pre(&mut out);
    vec3(&mut out, [0.0, 0.0, 0.0]);
    u16le(&mut out, 0x8012); // obj 20
    pre(&mut out);
    vec3(&mut out, [10.0, 0.0, 0.0]);
    u16le(&mut out, 0);
    out.push(0);
    u16le(&mut out, 13);
    u16le(&mut out, 0x800E); // obj 21
    pre(&mut out);
    u16le(&mut out, 0x8010); // obj 22
    pre(&mut out);
    draw(&mut out, 0, 9);
    u16le(&mut out, 20);
    u16le(&mut out, 0x8012); // obj 23
    pre(&mut out);
    vec3(&mut out, [0.0, 10.0, 0.0]);
    u16le(&mut out, 0);
    out.push(0);
    u16le(&mut out, 13);
    u16le(&mut out, 0x800E); // obj 24
    pre(&mut out);
    u16le(&mut out, 0x8010); // obj 25
    pre(&mut out);
    draw(&mut out, 0, 9);
    u16le(&mut out, 23);
    u16le(&mut out, 19);
    u16le(&mut out, 0);
    out.push(0);
    u16le(&mut out, 13);
    u16le(&mut out, 0);
    u16le(&mut out, 6); // back material = OpaqueIgnored
                        // CText (cls 26, obj 27)
    new_cls(&mut out, 1, "CText");
    pre(&mut out);
    draw(&mut out, 0, 9);
    new_cls(&mut out, 1, "CSkFont"); // cls 28, obj 29
    pre(&mut out);
    crate::test_support::push_mfc_utf16(&mut out, "Arial");
    u16le(&mut out, 0);
    u32le(&mut out, 12);
    out.push(0);
    f64le(&mut out, 10.0);
    f64le(&mut out, 0.25);
    f64le(&mut out, 0.75);
    u32le(&mut out, 0); // conn kind 0 (screen)
    u32le(&mut out, 4); // conn constant 4
    vec3(&mut out, [0.0, 0.0, 0.0]); // conn params
    u16le(&mut out, 0); // target
    u16le(&mut out, 0); // extra
    u32le(&mut out, 0); // path1 len
    u32le(&mut out, 0); // path2 len
    out.extend_from_slice(&[0; 63]);
    crate::test_support::push_mfc_utf16(&mut out, "Hello");
    out.extend_from_slice(&[0; 5]);
    // Root rels
    u32le(&mut out, 0);
    u16le(&mut out, 0);
    // CShadowInfo
    pre(&mut out);
    u32le(&mut out, 0);
    out.push(0);
    crate::test_support::push_mfc_utf16(&mut out, "");
    crate::test_support::push_mfc_utf16(&mut out, "");
    f64le(&mut out, 0.0);
    f64le(&mut out, 0.0);
    f64le(&mut out, 0.0);
    vec3(&mut out, [0.0, 1.0, 0.0]);
    out.extend_from_slice(&[0; 4]);
    u32le(&mut out, 80);
    u32le(&mut out, 45);
    out.push(0);
    // CPageList
    pre(&mut out);
    u32le(&mut out, 0);
    u16le(&mut out, 0);
    // CSketchCS + post_axes
    pre(&mut out);
    pre(&mut out);
    out.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0]);
    vec3(&mut out, [0.0, 0.0, 0.0]);
    vec3(&mut out, [1.0, 0.0, 0.0]);
    vec3(&mut out, [0.0, 1.0, 0.0]);
    vec3(&mut out, [0.0, 0.0, 1.0]);
    out.extend_from_slice(&[0; 68]);
    // CDimensionStyle, CTextStyle, CFontManager, CLineStyleManager
    pre(&mut out);
    u16le(&mut out, 29);
    out.extend_from_slice(&[0; 58]);
    pre(&mut out);
    u16le(&mut out, 29);
    out.extend_from_slice(&[0; 22]);
    u16le(&mut out, 29);
    pre(&mut out);
    u32le(&mut out, 0);
    pre(&mut out);
    u32le(&mut out, 0);
    u16le(&mut out, 0);
    // CSkpStyleManager (1 style with front+back face colors)
    pre(&mut out);
    u32le(&mut out, 1);
    new_cls(&mut out, 2, "CSkpStyle");
    pre(&mut out);
    out.extend_from_slice(&[0x33; 16]);
    crate::test_support::push_mfc_utf16(&mut out, "styles/classic.style");
    u32le(&mut out, 1);
    crate::test_support::push_mfc_utf16(&mut out, "Classic");
    crate::test_support::push_mfc_utf16(&mut out, "");
    u32le(&mut out, 1);
    u32le(&mut out, 2002);
    u32le(&mut out, 1);
    u32le(&mut out, 4);
    u32le(&mut out, 0xFFFF_FFFF);
    u16le(&mut out, 31);
    u16le(&mut out, 0);
    out.push(0);
    // CWatermarkManager + schemas + EOF u32
    pre(&mut out);
    u32le(&mut out, 0);
    u32le(&mut out, 0);
    out.push(1);
    u32le(&mut out, 0);
    u32le(&mut out, 1);

    let decoded = SkpCodec
        .decode(&mut Cursor::new(&out), &DecodeOptions::default())
        .expect("classic end-to-end fixture decodes");
    let report = validate_neutral(decoded.ir()).expect("validate succeeds");
    assert!(
        report.findings.is_empty(),
        "unexpected validation findings: {:?}",
        report.findings
    );
    let ir = decoded.ir();
    assert_eq!(
        ir.geometry.faces.len(),
        1,
        "expected 1 classic face, losses={:?}",
        decoded.report().losses
    );
    assert_eq!(ir.geometry.edges.len(), 3);
    assert_eq!(
        ir.model.pmi.len(),
        1,
        "expected 1 classic text PMI, losses={:?}",
        decoded.report().losses
    );
    let opaque = ir
        .model
        .appearances
        .iter()
        .find(|a| a.name.as_deref() == Some("OpaqueIgnored"))
        .expect("OpaqueIgnored appearance");
    assert!((opaque.base_color.unwrap().a.get() - 1.0).abs() < 1e-6);
    let trans = ir
        .model
        .appearances
        .iter()
        .find(|a| a.name.as_deref() == Some("Translucent"))
        .expect("Translucent appearance");
    assert!((trans.base_color.unwrap().a.get() - 0.3).abs() < 1e-6);
    let cam = ir
        .model
        .drawings
        .iter()
        .find(|d| d.id.as_str().ends_with("#camera"))
        .expect("classic model camera");
    let cadmpeg_ir::drawings::DrawingDefinition::View(view) = &cam.definition else {
        panic!("expected view");
    };
    let dir = cadmpeg_ir::math::Vector3::from(*view.direction.expect("dir").as_raw());
    assert!((dir.norm() - 1.0).abs() < 1e-12);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| SkpLossCode::BackFaceMaterial.matches(l)));
}
