// SPDX-License-Identifier: Apache-2.0
//! End-to-end integration tests for [`DxfCodec`].

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;

use crate::loss::DxfLossCode;
use crate::test_support::{build_ascii_acds_dxf, build_ascii_dxf, build_binary_dxf};
use crate::DxfCodec;

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
    let confidence = DxfCodec.detect(&ctx, root).unwrap();
    ctx.finish_session().unwrap();
    confidence
}

#[test]
fn detects_ascii_and_binary_dxf_and_rejects_false_positives() {
    for ver in [
        "AC1006", "AC1009", "AC1012", "AC1014", "AC1015", "AC1018", "AC1021", "AC1024", "AC1027",
        "AC1032",
    ] {
        let ascii = build_ascii_dxf(Some(ver), false);
        assert_eq!(detect_bytes(&ascii), Confidence::High, "ascii {ver}");
    }
    let headerless = build_ascii_dxf(None, false);
    assert_eq!(detect_bytes(&headerless), Confidence::High);

    let with_bom = [b"\xEF\xBB\xBF".as_slice(), headerless.as_slice()].concat();
    assert_eq!(detect_bytes(&with_bom), Confidence::High);

    let with_comment = [b"999\ngenerated\n".as_slice(), headerless.as_slice()].concat();
    assert_eq!(detect_bytes(&with_comment), Confidence::High);

    assert_eq!(
        detect_bytes(&build_binary_dxf(false, "AC1009")),
        Confidence::High
    );
    assert_eq!(
        detect_bytes(&build_binary_dxf(true, "AC1015")),
        Confidence::High
    );

    assert_eq!(detect_bytes(b""), Confidence::No);
    assert_eq!(detect_bytes(b"AC1015 binary dwg?"), Confidence::No);
    assert_eq!(
        detect_bytes(b"AutoCAD Binary DXF\r\n\x1a\x00"),
        Confidence::No
    );
    assert_eq!(
        detect_bytes(b"0\nSECTION\n2\nNOTASECTION\n0\nENDSEC\n0\nEOF\n"),
        Confidence::No
    );
    assert_eq!(
        detect_bytes(b"ISO-10303-21;\nHEADER;\nENDSEC;\n"),
        Confidence::No
    );
}

#[test]
fn decodes_ascii_metadata_units_and_inline_acis_sat() {
    let data = build_ascii_dxf(Some("AC1015"), true);
    let summary = DxfCodec
        .inspect(&mut Cursor::new(&data), &InspectOptions::default())
        .unwrap();
    assert_eq!(summary.container_kind, ContainerKind::Flat);
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "dxf:ac1015"
    );
    assert_eq!(summary.entries.len(), 3);

    let decoded = DxfCodec
        .decode(
            &mut Cursor::new(&data),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let source = decoded.ir().source.as_ref().unwrap();
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "dxf:ac1015"
    );
    let attr = |k: &str| source.attributes.get(k).map(String::as_str);
    assert_eq!(attr("dxf.encoding"), Some("ascii"));
    assert_eq!(attr("dxf.version_tag"), Some("AC1015"));
    assert_eq!(attr("dxf.insunits"), Some("4"));
    assert_eq!(attr("dxf.insunits_label"), Some("millimeters"));
    assert_eq!(attr("dxf.measurement"), Some("1"));
    assert_eq!(attr("dxf.layer_count"), Some("1"));
    assert_eq!(attr("dxf.entity_count"), Some("2"));
    assert_eq!(attr("dxf.acis_entity_count"), Some("1"));
    assert_eq!(attr("dxf.acis_sat_version"), Some("700 0 1 0"));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::AcisDecodeFailed.matches(l)));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::AcisPending.matches(l)));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::EntitiesPending.matches(l)));
    let report = cadmpeg_check::validate::validate_neutral(decoded.ir()).unwrap();
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|f| matches!(f.severity, cadmpeg_ir::report::Severity::Error))
        .collect();
    assert!(errors.is_empty(), "errors: {errors:#?}");
}

#[test]
fn decodes_acdsdata_binary_sab_inventory() {
    let data = build_ascii_acds_dxf();
    let decoded = DxfCodec
        .decode(
            &mut Cursor::new(&data),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let source = decoded.ir().source.as_ref().unwrap();
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "dxf:ac1032"
    );
    let attr = |k: &str| source.attributes.get(k).map(String::as_str);
    assert_eq!(attr("dxf.acds_schema_count"), Some("1"));
    assert_eq!(attr("dxf.acds_sab_count"), Some("1"));
    assert_eq!(attr("dxf.acds_sab_bytes"), Some("19"));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::AcisDecodeFailed.matches(l)));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::AcisPending.matches(l)));
}

#[test]
fn decodes_1byte_and_2byte_binary_dxf_streams() {
    for (two_byte, ver, expected_enc, expected_dialect) in [
        (false, "AC1009", "binary-1byte", "dxf:ac1009"),
        (true, "AC1012", "binary-2byte", "dxf:ac1012"),
        (true, "AC1015", "binary-2byte", "dxf:ac1015"),
    ] {
        let data = build_binary_dxf(two_byte, ver);
        let summary = DxfCodec
            .inspect(&mut Cursor::new(&data), &InspectOptions::default())
            .unwrap();
        assert_eq!(summary.container_kind, ContainerKind::Binary);
        assert_eq!(
            summary.dialects().unwrap().primary().dialect().as_str(),
            expected_dialect
        );

        let decoded = DxfCodec
            .decode(
                &mut Cursor::new(&data),
                &DecodeOptions {
                    demand: DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap();
        let source = decoded.ir().source.as_ref().unwrap();
        assert_eq!(
            source.attributes.get("dxf.encoding").map(String::as_str),
            Some(expected_enc)
        );
        assert_eq!(
            source
                .attributes
                .get("dxf.entity_count")
                .map(String::as_str),
            Some("1")
        );
        assert!(!decoded
            .report()
            .losses
            .iter()
            .any(|l| DxfLossCode::ContainerNoncanonical.matches(l)));
    }
}

#[test]
fn reports_missing_eof_and_rejects_wrong_format() {
    let mut truncated = build_ascii_dxf(Some("AC1009"), false);
    truncated.truncate(truncated.len() - 6);
    let decoded = DxfCodec
        .decode(
            &mut Cursor::new(&truncated),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::ContainerNoncanonical.matches(l)));

    let err = DxfCodec
        .decode(
            &mut Cursor::new(b"not a dxf file"),
            &DecodeOptions::default(),
        )
        .unwrap_err();
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::WrongFormat(_))
    ));
}

#[test]
fn emits_metadata_unreadable_and_body_scan_capped_losses() {
    let bad_meta =
        b"0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n9\n$INSUNITS\n70\nabc\n0\nENDSEC\n0\nEOF\n";
    let decoded = DxfCodec
        .decode(
            &mut Cursor::new(bad_meta),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::MetadataUnreadable.matches(l)));

    let mut many_sections = Vec::new();
    for _ in 0..65 {
        many_sections.extend_from_slice(b"0\nSECTION\n2\nENTITIES\n0\nENDSEC\n");
    }
    many_sections.extend_from_slice(b"0\nEOF\n");
    let capped = DxfCodec
        .decode(
            &mut Cursor::new(&many_sections),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    assert!(capped
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::BodyScanCapped.matches(l)));
}

#[test]
fn truncated_prefixes_never_panic_and_zero_input_limit_refuses_session() {
    use cadmpeg_core::decode::{DecodePolicy, LimitScope};

    let bytes =
        b"0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n";
    for len in [0usize, 1, 8, 16, bytes.len() / 2, bytes.len() - 1] {
        let slice = bytes.get(..len).unwrap_or(bytes);
        let _ = DxfCodec.decode(&mut Cursor::new(slice), &DecodeOptions::default());
        let _ = DxfCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default());
    }

    let mut policy = DecodePolicy::default();
    policy.limits.max_input_bytes = 0;
    let err = DxfCodec
        .decode(
            &mut Cursor::new(bytes),
            &DecodeOptions {
                policy,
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
