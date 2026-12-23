// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::SheetCutNormal;
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::options::NativeOption;

use crate::features::SHEET_CUTOUT_FUNCTION;
use crate::test_support::sheet_cutout::sheet_cutout_document;
use crate::test_support::Slot;
use crate::SolidEdgeCodec;

const SUPPRESSED: u32 = 0x10;

fn decode(function: &str, count: usize, option: Slot, base: Option<u32>) -> DecodeResult {
    SolidEdgeCodec
        .decode(
            &mut Cursor::new(sheet_cutout_document(function, count, option, base)),
            &DecodeOptions::default(),
        )
        .unwrap()
}

fn cut(result: &DecodeResult) -> &Extrude {
    match &result
        .ir()
        .design
        .features
        .last()
        .unwrap()
        .definition
        .operation
    {
        FeatureOperation::Extrude(extrude) => extrude,
        other => panic!("expected an extrude, found {other:?}"),
    }
}

/// The value of the native option that keeps an unstated cut option.
fn kept(result: &DecodeResult) -> Option<f64> {
    cut(result)
        .native_options
        .iter()
        .find(|(key, _)| key.as_str() == "solidedge:sheet-cutout-option")
        .map(|(_, option)| match option {
            NativeOption::Real(Dimension::Literal(value)) => value.get(),
            other => panic!("expected a literal real, found {other:?}"),
        })
}

/// The text of the one sheet-cutout loss.
fn assumption(result: &DecodeResult) -> String {
    let notes: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "feature.sheet-cutout-assumed")
        .map(|loss| loss.message.clone())
        .collect();
    assert_eq!(notes.len(), 1, "{notes:?}");
    notes.into_iter().next().unwrap()
}

fn assert_valid(result: &DecodeResult) {
    let errors: Vec<_> = cadmpeg_ir::validate::validate_neutral(result.ir())
        .unwrap()
        .findings
        .into_iter()
        .filter(|finding| finding.severity >= cadmpeg_ir::report::Severity::Error)
        .map(|finding| finding.message)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn option_181_after_a_sheet_metal_feature_cuts_square_to_the_sheet() {
    for count in [1, 2, 4] {
        let result = decode(SHEET_CUTOUT_FUNCTION, count, Slot::Double(181.0), Some(0));
        assert_eq!(cut(&result).sheet_cut, Some(SheetCutNormal::Both));
        assert_eq!(kept(&result), None);
        assert!(assumption(&result).contains("square to both faces"));
        assert_valid(&result);
    }
}

#[test]
fn option_181_without_an_active_sheet_metal_feature_stays_native() {
    for base in [None, Some(SUPPRESSED)] {
        let result = decode(SHEET_CUTOUT_FUNCTION, 1, Slot::Double(181.0), base);
        assert_eq!(cut(&result).sheet_cut, None);
        assert_eq!(kept(&result), Some(181.0));
        assert!(assumption(&result).contains("no active sheet-metal feature"));
        assert_valid(&result);
    }
}

#[test]
fn another_option_value_stays_native() {
    let result = decode(SHEET_CUTOUT_FUNCTION, 2, Slot::Double(180.0), Some(0));
    assert_eq!(cut(&result).sheet_cut, None);
    assert_eq!(kept(&result), Some(180.0));
    assert!(assumption(&result).contains("180 has no known meaning"));
}

#[test]
fn an_empty_or_unread_option_reads_along_the_profile_normal() {
    for (option, reason) in [
        (Slot::Empty, "names no object"),
        (Slot::Dim(0.181), "does not read"),
    ] {
        let result = decode(SHEET_CUTOUT_FUNCTION, 1, option, Some(0));
        assert_eq!(cut(&result).sheet_cut, None);
        assert_eq!(kept(&result), None);
        let note = assumption(&result);
        assert!(note.contains(reason) && note.contains("along the profile normal"));
    }
}

#[test]
fn a_plain_cutout_has_no_cut_option() {
    let result = decode("JMCutoutFunction", 1, Slot::Double(181.0), Some(0));
    assert_eq!(cut(&result).sheet_cut, None);
    assert_eq!(kept(&result), None);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.sheet-cutout-assumed"));
}
