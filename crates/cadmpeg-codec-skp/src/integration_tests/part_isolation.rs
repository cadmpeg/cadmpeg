// SPDX-License-Identifier: Apache-2.0
//! Partial-decode isolation and resource-limit boundary tests for `skp`.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodePolicy, LimitScope, ResourceLimits};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeFailure, DecodeOptions};
use cadmpeg_test_support::zip_fixture::{archive, deflate_stored_block, RawEntry, DEFLATE};

use crate::loss::SkpLossCode;
use crate::test_support::{
    build_classic_skp, build_meta_dat, build_model_dat, build_vff_skp, minimal_png, push_tlv,
    skp_preamble, vff_header_bytes, ClassicFixture,
};
use crate::SkpCodec;

fn build_vff_raw(version: &str, entries: &[RawEntry]) -> Vec<u8> {
    let mut out = skp_preamble(version);
    out.extend_from_slice(&vff_header_bytes(1, 17, 0x5566_7788));
    out.extend_from_slice(&archive(entries));
    out
}

#[test]
fn corrupt_meta_dat_preserves_model_dat_and_header() {
    let model = build_model_dat(&[]);
    let bytes = build_vff_skp(
        "24.0.1",
        1,
        17,
        &[("meta/meta.dat", b"not-valid-tlv"), ("model.dat", &model)],
    );
    let result = SkpCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let attrs = &result.ir().source.as_ref().unwrap().attributes;
    assert_eq!(attrs["skp.version"], "24.0.1");
    assert_eq!(attrs["skp.model_sections"], "0");
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| SkpLossCode::MetadataUnreadable.matches(loss)));
}

#[test]
fn truncated_meta_dat_tail_keeps_leading_metadata() {
    let mut meta = build_meta_dat("24.0.1", 24, 1, 1, 17, "Meter", None, None);
    // Append a truncated TLV header after the root record's inner payload.
    let len = u32::from_le_bytes([meta[2], meta[3], meta[4], meta[5]]);
    let new_len = len.checked_add(3).unwrap();
    let bytes_len = new_len.to_le_bytes();
    meta[2..6].copy_from_slice(&bytes_len);
    meta.extend_from_slice(&[0x99, 0x00, 0x10]);
    let model = build_model_dat(&[]);
    let bytes = build_vff_skp(
        "24.0.1",
        1,
        17,
        &[("meta/meta.dat", &meta), ("model.dat", &model)],
    );
    let result = SkpCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let attrs = &result.ir().source.as_ref().unwrap().attributes;
    assert_eq!(attrs["skp.meta_version"], "24.0.1");
    assert_eq!(attrs["skp.units"], "Meters");
}

#[test]
fn per_expand_limit_on_meta_dat_preserves_model_and_session() {
    let mut meta = build_meta_dat("24.0.1", 24, 1, 1, 17, "Meter", None, None);
    meta.resize(4096, 0);
    let model = build_model_dat(&[]);
    let bytes = build_vff_raw(
        "24.0.1",
        &[
            RawEntry::compressed(
                "meta/meta.dat",
                DEFLATE,
                &deflate_stored_block(&meta),
                &meta,
            ),
            RawEntry::stored("model.dat", &model),
        ],
    );
    let options = DecodeOptions {
        policy: DecodePolicy {
            limits: ResourceLimits {
                max_decompressed_bytes_per_expand: 1024,
                ..ResourceLimits::default()
            },
        },
        ..DecodeOptions::default()
    };
    let result = SkpCodec.decode(&mut Cursor::new(&bytes), &options).unwrap();
    let attrs = &result.ir().source.as_ref().unwrap().attributes;
    assert_eq!(attrs["skp.version"], "24.0.1");
    assert_eq!(attrs["skp.model_sections"], "0");
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| SkpLossCode::MetadataUnreadable.matches(loss)));
}

#[test]
fn damaged_model_section_preserves_sibling_sections() {
    let mut bad_camera = Vec::new();
    // Wrap camera in deeply nested empty TLVs past the recursion limit.
    let mut inner = vec![0x01_u8; 4];
    for _ in 0..16 {
        let mut next = Vec::new();
        push_tlv(&mut next, 0x01F6, &inner);
        inner = next;
    }
    bad_camera.extend_from_slice(&inner);
    let axes = vec![0_u8; 96];
    let model = build_model_dat(&[(0x01F9, &bad_camera), (0x01FB, &axes)]);
    let bytes = build_vff_skp("24.0.1", 1, 17, &[("model.dat", &model)]);
    let options = DecodeOptions {
        policy: DecodePolicy {
            limits: ResourceLimits {
                max_recursion_depth: 4,
                ..ResourceLimits::default()
            },
        },
        ..DecodeOptions::default()
    };
    let result = SkpCodec.decode(&mut Cursor::new(&bytes), &options).unwrap();
    let attrs = &result.ir().source.as_ref().unwrap().attributes;
    assert_eq!(attrs["skp.version"], "24.0.1");
    assert_eq!(attrs["skp.model_sections"], "2");
}

#[test]
fn classic_damaged_version_map_and_thumbnail_preserve_header() {
    let png = minimal_png();
    let bytes = build_classic_skp(&ClassicFixture {
        version: "17.0.0",
        saved_path: "sample.skp",
        timestamp: 1_600_000_000,
        class_entries: &[("CModel", 1)],
        include_terminator: false,
        include_v18_prefix: false,
        thumbnail_format: Some(4),
        thumbnail_bytes: Some(&png),
        trailing_bytes: &[],
    });
    let result = SkpCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let attrs = &result.ir().source.as_ref().unwrap().attributes;
    assert_eq!(attrs["skp.version"], "17.0.0");
    assert_eq!(attrs["skp.saved_path"], "sample.skp");
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| SkpLossCode::VersionMapUnreadable.matches(loss)));
}

#[test]
fn session_scoped_limits_propagate_out_of_skp_decode() {
    let model = build_model_dat(&[]);
    let bytes = build_vff_skp("24.0.1", 1, 17, &[("model.dat", &model)]);
    let options = DecodeOptions {
        policy: DecodePolicy {
            limits: ResourceLimits {
                max_input_bytes: 0,
                ..ResourceLimits::default()
            },
        },
        ..DecodeOptions::default()
    };
    let error = SkpCodec
        .decode(&mut Cursor::new(&bytes), &options)
        .unwrap_err();
    assert!(
        matches!(
            error,
            DecodeFailure::Codec(CodecError::ResourceLimit(limit))
                if limit.scope == LimitScope::Session
        ),
        "expected Session-scoped ResourceLimit, got {error:?}"
    );
}
