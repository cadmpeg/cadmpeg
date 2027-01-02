// SPDX-License-Identifier: Apache-2.0
//! End-to-end integration tests for [`PlnCodec`].

use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;

use crate::container::{KIND_ROOT, ROF_FDB_MAGIC, ZBLK_MARKER};
use crate::loss::PlnLossCode;
use crate::metadata::{KIND_EMBEDDED_PNG, KIND_PREVIEW_CACHE};
use crate::PlnCodec;

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
    let confidence = PlnCodec.detect(&ctx, root).unwrap();
    ctx.finish_session().unwrap();
    confidence
}

fn push_bl(out: &mut Vec<u8>, kind: u16, payload: &[u8]) {
    let total = (payload.len() + 15) & !15;
    let total = total.max(16);
    let npara = u32::try_from(total / 16).unwrap();
    let start = out.len();
    out.resize(start + total, 0);
    let copy_len = payload.len().min(total.saturating_sub(11));
    out[start..start + 2].copy_from_slice(b"BL");
    out[start + 2..start + 6].copy_from_slice(&npara.to_le_bytes());
    out[start + 6..start + 8].copy_from_slice(&kind.to_le_bytes());
    out[start + 8] = 0x01;
    out[start + 9] = 0xB1;
    out[start + 10] = 0x80;
    out[start + 11..start + 11 + copy_len].copy_from_slice(&payload[..copy_len]);
}

fn build_rof_fdb_header(out: &mut Vec<u8>) {
    out.extend_from_slice(ROF_FDB_MAGIC);
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&[0x01, 0x01]);
    out.extend_from_slice(&[0_u8; 16]);
}

fn build_minimal_pln(with_zblk: bool, with_assets: bool, bad_pad: bool) -> Vec<u8> {
    let mut out = Vec::new();
    build_rof_fdb_header(&mut out);

    // Root BL block (0xFDE8, 64 bytes).
    let mut root_payload = [0_u8; 53];
    root_payload[..16].copy_from_slice(&[0x11; 16]);
    root_payload[16..20].copy_from_slice(&0x14_u32.to_le_bytes());
    root_payload[20..24].copy_from_slice(&0x8236_u32.to_le_bytes());
    root_payload[24..40].copy_from_slice(&[0x22; 16]);
    push_bl(&mut out, KIND_ROOT, &root_payload);

    if with_zblk {
        let mut inner = Vec::new();
        push_bl(&mut inner, 0x0099, &[0xAA; 20]);
        let mut qlz = vec![0x46];
        qlz.extend_from_slice(&u32::try_from(inner.len() + 9).unwrap().to_le_bytes());
        qlz.extend_from_slice(&u32::try_from(inner.len()).unwrap().to_le_bytes());
        qlz.extend_from_slice(&inner);

        out.extend_from_slice(&ZBLK_MARKER);
        out.extend_from_slice(&u64::try_from(inner.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&1_u64.to_le_bytes());
        out.extend_from_slice(&u32::try_from(qlz.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&qlz);
        let pos = out.len();
        let pad_len = (16 - ((pos + 2) % 16)) % 16;
        out.extend_from_slice(&u16::try_from(pad_len).unwrap().to_le_bytes());
        if bad_pad && pad_len > 0 {
            out.resize(pos + 2 + pad_len, 0xFF);
        } else {
            out.resize(pos + 2 + pad_len, 0);
        }
    }

    if with_assets {
        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        png.extend_from_slice(&13_u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&64_u32.to_be_bytes());
        png.extend_from_slice(&48_u32.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        png.extend_from_slice(&0_u32.to_be_bytes());
        png.extend_from_slice(b"IEND");
        png.extend_from_slice(&[0_u8; 4]);
        let mut png_payload = vec![0_u8; 16];
        png_payload.extend_from_slice(&u32::try_from(png.len()).unwrap().to_le_bytes());
        png_payload.extend_from_slice(&png);
        push_bl(&mut out, KIND_EMBEDDED_PNG, &png_payload);

        let fake_jpeg =
            b"\xFF\xD8\xFF\xE0\x00\x10JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00\xFF\xD9";
        let mut cache_payload = vec![0_u8; 16];
        cache_payload.extend_from_slice(b"\x0aimage/jpeg");
        cache_payload.extend_from_slice(&u32::try_from(fake_jpeg.len()).unwrap().to_le_bytes());
        cache_payload.extend_from_slice(fake_jpeg);
        push_bl(&mut out, KIND_PREVIEW_CACHE, &cache_payload);
    }

    out
}

fn build_legacy_pln(tag: [u8; 2]) -> Vec<u8> {
    let mut out = vec![0_u8; 64];
    out[0..2].copy_from_slice(&tag);
    out[4..12].copy_from_slice(b"ArchiCAD");
    out
}

#[test]
fn detects_modern_and_legacy_pln_and_rejects_false_positives() {
    let modern = build_minimal_pln(true, false, false);
    assert_eq!(detect_bytes(&modern), Confidence::High);

    for tag in [*b"MM", *b"mm", *b"WW"] {
        assert_eq!(detect_bytes(&build_legacy_pln(tag)), Confidence::High);
    }

    // Bare magic without valid block header or random MM prefix must not false-positive.
    assert_eq!(detect_bytes(b"ROF FDB "), Confidence::No);
    assert_eq!(detect_bytes(b"MM\x00*\x00\x00\x00\x08TIFF"), Confidence::No);
    assert_eq!(detect_bytes(b"not an archicad file"), Confidence::No);

    let err = PlnCodec
        .inspect(&mut Cursor::new(b"not a pln"), &InspectOptions::default())
        .unwrap_err();
    assert!(matches!(err, CodecError::WrongFormat(_)));
}

#[test]
fn inspects_and_decodes_rof_fdb_with_zblk_and_assets() {
    let bytes = build_minimal_pln(true, true, false);
    let summary = PlnCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .unwrap();
    assert_eq!(summary.container_kind, ContainerKind::Binary);
    assert!(summary
        .entries
        .iter()
        .any(|e| e.role == ContainerRole::Preview));
    assert!(summary.entries.iter().any(|e| e.name == "rof-fdb/zblk/0"));

    let opts = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::default(),
        ..DecodeOptions::default()
    };
    let decoded = PlnCodec.decode(&mut Cursor::new(&bytes), &opts).unwrap();
    let source = decoded.ir().source.as_ref().expect("source metadata");
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "pln:rof-fdb-v2"
    );
    let attrs = &source.attributes;
    assert_eq!(
        attrs
            .get(&cadmpeg_core::nonblank_const!("pln.top_level_bl_count"))
            .map(String::as_str),
        Some("3")
    );
    assert_eq!(
        attrs
            .get(&cadmpeg_core::nonblank_const!("pln.inner_bl_count"))
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        attrs
            .get(&cadmpeg_core::nonblank_const!("pln.zblk_count"))
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        attrs
            .get(&cadmpeg_core::nonblank_const!(
                "pln.embedded_png_dimensions"
            ))
            .map(String::as_str),
        Some("64x48")
    );
    assert_eq!(
        attrs
            .get(&cadmpeg_core::nonblank_const!(
                "pln.preview_cache_jpeg_count"
            ))
            .map(String::as_str),
        Some("1")
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| PlnLossCode::DatabasePending.matches(l)));
}

#[test]
fn reports_noncanonical_padding_and_truncated_block() {
    let bad_pad = build_minimal_pln(true, false, true);
    let opts = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::default(),
        ..DecodeOptions::default()
    };
    let decoded = PlnCodec.decode(&mut Cursor::new(&bad_pad), &opts).unwrap();
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| PlnLossCode::ContainerNoncanonical.matches(l)));

    let mut truncated = build_minimal_pln(true, false, false);
    truncated.truncate(truncated.len() - 4);
    let decoded_trunc = PlnCodec
        .decode(&mut Cursor::new(&truncated), &opts)
        .unwrap();
    assert!(decoded_trunc
        .report()
        .losses
        .iter()
        .any(|l| PlnLossCode::ContainerNoncanonical.matches(l)));
}

#[test]
fn decodes_legacy_archicad_with_pending_loss() {
    let legacy = build_legacy_pln(*b"WW");
    let opts = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::default(),
        ..DecodeOptions::default()
    };
    let decoded = PlnCodec.decode(&mut Cursor::new(&legacy), &opts).unwrap();
    let source = decoded.ir().source.as_ref().expect("source metadata");
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "pln:legacy"
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| PlnLossCode::LegacyPending.matches(l)));
}

#[test]
fn forced_decode_rejects_non_pln_with_wrong_format() {
    let opts = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::default(),
        ..DecodeOptions::default()
    };
    let err = PlnCodec
        .decode(&mut Cursor::new(b"not an archicad file"), &opts)
        .unwrap_err();
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::WrongFormat(_))
    ));
}

#[test]
fn reports_unreadable_compression_preview_and_scan_cap_losses() {
    let opts = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::default(),
        ..DecodeOptions::default()
    };

    // Unreadable QuickLZ chunk (unsupported level 2 flag 0x48) + invalid embedded PNG block.
    let mut bad_qlz = Vec::new();
    build_rof_fdb_header(&mut bad_qlz);
    push_bl(&mut bad_qlz, KIND_ROOT, &[0x11; 40]);
    bad_qlz.extend_from_slice(&ZBLK_MARKER);
    bad_qlz.extend_from_slice(&32_u64.to_le_bytes());
    bad_qlz.extend_from_slice(&1_u64.to_le_bytes());
    bad_qlz.extend_from_slice(&3_u32.to_le_bytes());
    bad_qlz.extend_from_slice(&[0x48, 3, 0]);
    let pos = bad_qlz.len();
    let pad_len = (16 - ((pos + 2) % 16)) % 16;
    bad_qlz.extend_from_slice(&u16::try_from(pad_len).unwrap().to_le_bytes());
    bad_qlz.resize(pos + 2 + pad_len, 0);
    push_bl(&mut bad_qlz, KIND_EMBEDDED_PNG, &[0x00; 24]);

    let decoded = PlnCodec.decode(&mut Cursor::new(&bad_qlz), &opts).unwrap();
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| PlnLossCode::CompressionUnreadable.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| PlnLossCode::PreviewUnreadable.matches(l)));

    // Oversized declared ZBLK uncompressed size triggers scan cap without allocating.
    let mut capped = Vec::new();
    build_rof_fdb_header(&mut capped);
    push_bl(&mut capped, KIND_ROOT, &[0x11; 40]);
    capped.extend_from_slice(&ZBLK_MARKER);
    capped.extend_from_slice(&(200_u64 * 1024 * 1024).to_le_bytes());
    capped.extend_from_slice(&1_u64.to_le_bytes());
    capped.extend_from_slice(&3_u32.to_le_bytes());
    capped.extend_from_slice(&[0x44, 3, 0]);
    let pos = capped.len();
    let pad_len = (16 - ((pos + 2) % 16)) % 16;
    capped.extend_from_slice(&u16::try_from(pad_len).unwrap().to_le_bytes());
    capped.resize(pos + 2 + pad_len, 0);

    let decoded_cap = PlnCodec.decode(&mut Cursor::new(&capped), &opts).unwrap();
    assert!(decoded_cap
        .report()
        .losses
        .iter()
        .any(|l| PlnLossCode::BodyScanCapped.matches(l)));
    assert_eq!(
        decoded_cap
            .ir()
            .source
            .as_ref()
            .unwrap()
            .attributes
            .get(&cadmpeg_core::nonblank_const!("pln.scan_capped"))
            .map(String::as_str),
        Some("true")
    );
}

#[test]
fn survives_truncation_and_propagates_session_limit() {
    use cadmpeg_core::decode::LimitScope;

    let mut sample = Vec::new();
    build_rof_fdb_header(&mut sample);
    push_bl(&mut sample, KIND_ROOT, &[0x11; 40]);

    let len = sample.len();
    for cut in [0, 1, 16, len / 2, len - 1] {
        // discarded-value: panic-freedom sweep over truncated prefixes
        let _ = PlnCodec.inspect(&mut Cursor::new(&sample[..cut]), &InspectOptions::default());
        // discarded-value: panic-freedom sweep over truncated prefixes
        let _ = PlnCodec.decode(&mut Cursor::new(&sample[..cut]), &DecodeOptions::default());
    }

    let mut session_opts = DecodeOptions::default();
    session_opts.policy.limits.max_input_bytes = 0;
    let err = PlnCodec
        .decode(&mut Cursor::new(&sample), &session_opts)
        .expect_err("max_input_bytes=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Session
    ));
}
