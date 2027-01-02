// SPDX-License-Identifier: Apache-2.0
//! Integration tests for the `SolveSpace` `.slvs` codec facade.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::AssetContent;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};

use crate::loss::SlvsLossCode;
use crate::test_support;
use crate::SlvsCodec;

#[test]
fn detects_rev_a_magic_and_rejects_invalid_inputs() {
    let codec = SlvsCodec;
    let arena = DecodeArena::new();

    for bytes in [
        test_support::minimal_header_only(),
        test_support::synthetic_full_document(),
        b"\xb1\xb2\xb3SolveSpaceREVa\r\n".to_vec(),
    ] {
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("root bytes");
        assert_eq!(codec.detect(&ctx, root).expect("detect"), Confidence::High);
        ctx.finish_session().expect("finish session");
    }

    for rejected in [
        &b""[..],
        b"SolveSpaceREVa\n",
        b"\xb1\xb2\xb3SolveSpaceREVa",
        b"\xb1\xb2\xb3SolveSpaceREVaEXTRA\n",
        b"\xb1\xb2\xb3SolveSpaceREVb\n",
        "±²³SolveSpaceREVa\n".as_bytes(),
        b"ISO-10303-21;\n",
    ] {
        let (ctx, root) =
            DecodeContext::from_root_bytes(rejected, &arena, &DecodePolicy::service())
                .expect("root bytes");
        assert_eq!(codec.detect(&ctx, root).expect("detect"), Confidence::No);
        ctx.finish_session().expect("finish session");
    }

    let err = codec
        .inspect(
            &mut Cursor::new(b"not a slvs file"),
            &InspectOptions::default(),
        )
        .expect_err("wrong format");
    assert!(matches!(err, CodecError::WrongFormat(_)));
}

#[test]
fn inspects_container_sections_and_external_links() {
    let codec = SlvsCodec;
    let data = test_support::synthetic_full_document();
    let summary = codec
        .inspect(&mut Cursor::new(&data), &InspectOptions::default())
        .expect("inspect");

    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "slvs:rev-a"
    );
    let names: Vec<&str> = summary.entries.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"header"));
    assert!(names.contains(&"groups"));
    assert!(names.contains(&"params"));
    assert!(names.contains(&"requests"));
    assert!(names.contains(&"entities"));
    assert!(names.contains(&"constraints"));
    assert!(names.contains(&"styles"));
    assert!(names.contains(&"surfaces"));
    assert!(names.contains(&"curves"));
    assert!(names.contains(&"bracket.slvs"));
}

#[test]
fn decodes_metadata_assets_analytic_curves_and_pending_losses() {
    let codec = SlvsCodec;
    let data = test_support::synthetic_full_document();
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    let report = codec
        .decode(&mut Cursor::new(&data), &options)
        .expect("decode");
    let source = report.ir().source.as_ref().expect("source metadata");

    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "slvs:rev-a"
    );
    let attr = |key: &str| {
        source
            .attributes
            .iter()
            .find(|(k, _)| k.as_str() == key)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(attr("slvs.revision"), Some("a"));
    assert_eq!(attr("slvs.units"), Some("mm"));
    assert_eq!(attr("slvs.group_count"), Some("3"));
    assert_eq!(attr("slvs.suppressed_group_count"), Some("1"));
    assert_eq!(attr("slvs.linked_group_count"), Some("1"));
    assert_eq!(attr("slvs.param_count"), Some("2"));
    assert_eq!(attr("slvs.param_valued_count"), Some("1"));
    assert_eq!(attr("slvs.request_count"), Some("2"));
    assert_eq!(attr("slvs.entity_count"), Some("10"));
    assert_eq!(attr("slvs.entity_line_count"), Some("2"));
    assert_eq!(attr("slvs.entity_circle_count"), Some("1"));
    assert_eq!(attr("slvs.entity_arc_count"), Some("1"));
    assert_eq!(attr("slvs.constraint_count"), Some("1"));
    assert_eq!(attr("slvs.style_count"), Some("1"));
    assert_eq!(attr("slvs.surface_count"), Some("1"));
    assert_eq!(attr("slvs.surface_ctrl_count"), Some("4"));
    assert_eq!(attr("slvs.surface_trim_count"), Some("1"));
    assert_eq!(attr("slvs.curve_count"), Some("1"));
    assert_eq!(attr("slvs.curve_ctrl_count"), Some("2"));
    assert_eq!(attr("slvs.curve_point_count"), Some("2"));
    assert_eq!(attr("slvs.validated_analytic_curve_count"), Some("3"));

    assert_eq!(report.ir().model.product_definitions.len(), 1);
    assert_eq!(report.ir().model.assets.len(), 1);
    assert!(matches!(
        &report.ir().model.assets[0].content,
        AssetContent::External { uri } if uri.as_str() == "bracket.slvs"
    ));
    assert!(report.ir().geometry.curves.is_empty());

    assert!(report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::LinkUnresolved.matches(l)));
    assert!(report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::DesignPending.matches(l)));
    assert!(report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::ConstraintsPending.matches(l)));
    assert!(report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::SurfacePending.matches(l)));
    assert!(report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::CurvePending.matches(l)));
    assert!(!report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::StylePending.matches(l)));
    assert_eq!(report.ir().model.appearances.len(), 1);
    assert_eq!(report.ir().model.presentation_layers.len(), 1);

    let validation =
        cadmpeg_check::validate::validate_neutral(report.ir()).expect("validate neutral");
    assert!(
        validation.findings.is_empty(),
        "unexpected validation findings: {:?}",
        validation.findings
    );
}

#[test]
fn reports_noncanonical_and_unknown_records_without_failing() {
    let mut data = test_support::minimal_header_only();
    data.extend_from_slice(
        b"Param.h.v=00010010\nAddParam\nUnknown.foo=bar\nAddFutureRecord\nGroup.h.v=00000001\nGroup.remap={\n    1 00020000 1002\n",
    );
    let codec = SlvsCodec;
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    let report = codec
        .decode(&mut Cursor::new(&data), &options)
        .expect("decode");
    assert!(report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::ContainerNoncanonical.matches(l)));
    assert!(report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::RecordUnknown.matches(l)));
}

#[test]
fn damaged_surface_truncations_and_session_limits_behave_safely() {
    use cadmpeg_core::decode::LimitScope;

    let codec = SlvsCodec;
    let full = test_support::synthetic_full_document();
    for cut in [
        0_usize,
        1,
        8,
        18,
        full.len() / 2,
        full.len().saturating_sub(1),
    ] {
        let slice = full.get(..cut).unwrap_or(&full);
        // discarded-value: truncated inputs may legitimately return WrongFormat or Ok
        let _ = codec.inspect(&mut Cursor::new(slice), &InspectOptions::default());
        // discarded-value: truncated inputs may legitimately return WrongFormat or Ok
        let _ = codec.decode(&mut Cursor::new(slice), &DecodeOptions::default());
    }

    // Bogus huge surface/curve degree alongside valid Style & Group survives cleanly.
    let mut bad = test_support::minimal_header_only();
    bad.extend_from_slice(
        b"Surface.h.v=00000010\n\
Surface.degM=9999999\n\
Surface.degN=9999999\n\
AddSurface\n\
Curve.h.v=00000020\n\
Curve.isExact=1\n\
Curve.degree=9999999\n\
AddCurve\n\
Style.h.v=00000100\n\
Style.name=kept\n\
Style.color=0000ff\n\
AddStyle\n",
    );
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    let report = codec
        .decode(&mut Cursor::new(&bad), &options)
        .expect("bad surface/curve degree must not abort file");
    assert_eq!(report.ir().model.presentation_layers.len(), 1);
    assert!(report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::SurfacePending.matches(l)));
    assert!(report
        .report()
        .losses
        .iter()
        .any(|l| SlvsLossCode::CurvePending.matches(l)));

    // Session-scoped resource refusal still escapes run_part.
    let mut strict = DecodeOptions::default();
    strict.policy.limits.max_input_bytes = 0;
    let err = codec
        .decode(&mut Cursor::new(&full), &strict)
        .expect_err("max_input_bytes=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Session
    ));
}
