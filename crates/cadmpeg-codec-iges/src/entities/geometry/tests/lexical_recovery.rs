// SPDX-License-Identifier: Apache-2.0
//! Required geometry fields, optional claims and source point dependency.
use crate::test_support::test_curves_and_surfaces::polynomial_nurbs_curve_file;
use crate::test_support::test_owned::{owned_test_file_with_global, OwnedTestEntity};
use crate::test_support::{decode, reports_text, GLOBAL_V4_0};
use crate::{loss::IgesLossCode, IgesCodec};
use cadmpeg_ir::codec::{Codec, DecodeFailure, DecodeOptions};
use std::io::Cursor;

#[test]
fn physically_dependent_point_retains_source_without_becoming_a_free_vertex() {
    let bytes = crate::test_support::test_owned::owned_test_file(&[
        crate::test_support::test_owned::OwnedTestEntity {
            entity_type: 116,
            form: 0,
            label: "SUPPORT".into(),
            status: "00010000",
            parameters: "116,2,3,4,0;".into(),
        },
    ]);
    let result = IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.points.len(), 1);
    assert!(result.ir().geometry.vertices.is_empty());
    let source = result.ir().geometry.points[0]
        .source_object
        .as_ref()
        .unwrap();
    assert_eq!(source.object_id.as_str(), "D1");
    assert_eq!(
        source.geometry_role,
        Some(cadmpeg_ir::SourceGeometryRole::Support)
    );
}

/// A curve whose required pole does not read is given up, so a pinned decode
/// refuses on the curve's `record.unreadable` whatever the literal.
#[test]
fn a_pinned_decode_refuses_an_unreadable_nurbs_pole() {
    for (literal, unusable) in [
        ("3Hbad", false),
        ("", false),
        ("1E999", true),
        ("bad", true),
    ] {
        let parameters = format!("126,1,1,0,0,1,0,0,0,1,1,1,1,{literal},0,0,2,0,0,0,1,0,0,1;");
        let bytes = polynomial_nurbs_curve_file(parameters.as_bytes());
        let recovered = IgesCodec
            .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
            .unwrap();
        assert!(recovered.ir().geometry.curves.is_empty(), "{literal}");
        assert!(recovered
            .report()
            .losses
            .iter()
            .any(|loss| crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)));
        crate::test_support::assert_gives_up(recovered.report(), &[("entity", 1)]);
        let mut pinned = DecodeOptions::default();
        pinned.strictness.pinned = true;
        match IgesCodec.decode(&mut Cursor::new(bytes), &pinned) {
            Err(DecodeFailure::StrictRejected { rejection }) => {
                crate::test_support::assert_given_up(rejection.loss(), ("entity", 1));
                assert_eq!(
                    rejection
                        .report()
                        .losses
                        .iter()
                        .any(|loss| loss.code == IgesLossCode::ParameterLiteralUnusable.kind()),
                    unusable,
                    "{literal}"
                );
            }
            Ok(_) => panic!("{literal}: expected a strict refusal"),
            Err(other) => panic!("{literal}: {other:?}"),
        }
    }
}

#[test]
fn optional_nurbs_literals_do_not_hide_readable_poles() {
    for (claim, normal) in [("1E999", "0,0,1"), ("bad", "0,0,1"), ("0", "bad,1E999,")] {
        let parameters = format!("126,1,1,{claim},0,1,0,0,0,1,1,1,1,0,0,0,2,0,0,0,1,{normal};");
        let result = IgesCodec
            .decode(
                &mut Cursor::new(polynomial_nurbs_curve_file(parameters.as_bytes())),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert_eq!(result.ir().geometry.curves.len(), 1, "{claim}, {normal}");
        assert_eq!(
            crate::test_support::code_count(
                result.report(),
                IgesLossCode::ParameterDataQuarantined
            ),
            0,
            "{claim}, {normal}"
        );
    }
}

#[test]
fn a_pinned_decode_admits_a_recovered_spline_claim() {
    let parameters = b"126,1,1,2,0,1,0,0,0,1,1,1,1,0,0,0,2,0,0,0,1,0,0,1;";
    let input = polynomial_nurbs_curve_file(parameters);
    let recovered = IgesCodec
        .decode(&mut Cursor::new(&input), &DecodeOptions::default())
        .unwrap();
    assert_eq!(recovered.ir().geometry.curves.len(), 1);
    assert!(recovered
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::IgesLossCode::SplineClaimRecovered.kind()));
    let mut pinned = DecodeOptions::default();
    pinned.strictness.pinned = true;
    IgesCodec
        .decode(&mut Cursor::new(input), &pinned)
        .expect("a recovered spline claim pins no strict floor");
}

#[test]
fn unusable_metadata_use_flag_does_not_report_a_geometry_drop() {
    let bytes = owned_test_file_with_global(
        &[
            OwnedTestEntity::new(116, 0, "POINT", "00000000", "116,1,2,3,0;"),
            OwnedTestEntity::new(314, 0, "COLOR", "00000600", "314,100,0,0;"),
        ],
        GLOBAL_V4_0,
    );
    let result = decode(bytes);
    assert_eq!(result.ir().geometry.points.len(), 1);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)));
    assert!(reports_text(
        result.report(),
        IgesLossCode::EntityNotProjected,
        "Entity Use Flag 06 is outside"
    ));
}
