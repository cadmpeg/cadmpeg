// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]
use crate::test_support::FlangeSpec;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{Flange, HeightDatum, SheetMetal, SheetMetalKind};
use cadmpeg_ir::design::options::NativeOption;

const EPS_VALUE: f64 = 1e-9;
fn decode(specs: &[FlangeSpec]) -> DecodeResult {
    crate::test_support::decode(crate::test_support::flange_document(specs, &[]))
}
fn codes(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect()
}
fn sheet_metal(result: &DecodeResult, index: usize) -> &SheetMetal {
    let FeatureOperation::SheetMetal(sheet) =
        &result.ir().design.features[index].definition.operation
    else {
        panic!("expected sheet metal");
    };
    sheet
}
fn flange(result: &DecodeResult, index: usize) -> &Flange {
    let SheetMetalKind::Flange(flange) = &sheet_metal(result, index).kind else {
        panic!("expected flange");
    };
    flange
}

#[test]
fn dimension_side_selects_height_datum() {
    for (code, expected) in [
        (97.0, Some(HeightDatum::InnerSharp)),
        (98.0, Some(HeightDatum::OuterSharp)),
        (1234.0, None),
    ] {
        let result = decode(&[FlangeSpec {
            dimension_side: code,
            ..FlangeSpec::default()
        }]);
        assert_eq!(flange(&result, 0).height_datum, expected);
        assert_eq!(
            codes(&result)
                .iter()
                .any(|code| code == "sheet-metal.flange-field-unread"),
            expected.is_none()
        );
    }
}

#[test]
fn flange_options_keep_nondefault_codes() {
    let result = decode(&[FlangeSpec {
        relief_extension: 157.0,
        option_mask: 1.0,
        corner_relief: 55.0,
        ..FlangeSpec::default()
    }]);
    let options = &sheet_metal(&result, 0).native_options;
    for (name, expected) in [
        ("relief_extension", 157.0),
        ("flange_options", 1.0),
        ("corner_relief", 55.0),
    ] {
        let key =
            cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name)
                .unwrap();
        let NativeOption::Real(Dimension::Literal(value)) = options.get(&key).unwrap() else {
            panic!("expected a code");
        };
        assert!((value.get() - expected).abs() <= EPS_VALUE);
    }
    assert!(!codes(&result)
        .iter()
        .any(|code| code == "sheet-metal.flange-field-unread"));
}
