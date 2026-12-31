// SPDX-License-Identifier: Apache-2.0
//! Every sheet-metal type, written, read back strictly, and
//! written again; the two texts are equal. Their stated wire forms, and
//! their schemas.

use std::collections::BTreeMap;
use std::path::Path;

use cadmpeg_core::json;

use super::*;
use crate::design::ops::shared::tests::fixtures::*;
use crate::design::tests::unit_variants::{assert_units_refuse_value, reads, Reader};
use crate::test_support::round_trip::{refuses, round_trip, to_value};

/// §2.5: each value has one spelling, so a unit variant of an adjacently
/// tagged enum is its `kind` alone and refuses a stated `value`.
#[test]
fn every_adjacent_unit_variant_refuses_a_stated_value() {
    let readers: [(&'static str, Reader); 5] = [
        ("BendQuantity", reads::<BendQuantity>),
        ("CornerBreak", reads::<CornerBreak>),
        ("CornerRelief", reads::<CornerRelief>),
        ("FlangeWidth", reads::<FlangeWidth>),
        ("ReliefShape", reads::<ReliefShape>),
    ];
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/design/ops/sheet_metal.rs");
    assert_units_refuse_value(&[file], &BTreeMap::from(readers));
}

#[test]
fn a_corner_seam_has_one_spelling() {
    let seam = SheetMetalKind::CornerSeam {
        corners: vec![[selection(1), selection(2)]],
        seam: CornerSeamForm::Overlap {
            gap: Some(lit(nonnegative(0.5))),
            over: Some(PairElement::First),
        },
        relief: Some(CornerRelief::Tear),
        rule: None,
    };
    let written = to_value(&seam);
    assert_eq!(written["kind"], json!("corner_seam"));
    assert_eq!(
        written["value"]["seam"],
        json!({"kind": "overlap", "value": {"gap": {"kind": "literal", "value": 0.5}, "over": "first"}})
    );
    assert_eq!(written["value"]["relief"], json!({"kind": "tear"}));
    assert!(written["value"].get("rule").is_none());
    round_trip(&seam).unwrap();

    let mut one = written.clone();
    one["value"]["corners"][0].as_array_mut().unwrap().pop();
    refuses::<SheetMetalKind>(&one.to_string());
    let third: SetSelection = selection(3);
    let mut three = written.clone();
    three["value"]["corners"][0]
        .as_array_mut()
        .unwrap()
        .push(to_value(&third));
    refuses::<SheetMetalKind>(&three.to_string());
    for field in ["relief", "rule"] {
        let mut null = written.clone();
        null["value"][field] = json!(null);
        refuses::<SheetMetalKind>(&null.to_string());
    }
    let mut extra = written;
    extra["value"]["extra"] = json!(1);
    refuses::<SheetMetalKind>(&extra.to_string());

    refuses::<CornerSeamForm>(r#"{"kind": "butt", "value": {"gap": null}}"#);
    refuses::<CornerSeamForm>(r#"{"kind": "overlap", "value": {"over": null}}"#);
    refuses::<CornerSeamForm>(r#"{"kind": "overlap", "value": {"over": "third"}}"#);
    refuses::<CornerSeamForm>(r#"{"kind": "butt", "value": {"x": 1}}"#);
    refuses::<CornerRelief>(r#"{"kind": "round", "value": {"diameter": null}}"#);
    refuses::<CornerRelief>(r#"{"kind": "square", "value": {"width": null}}"#);
    refuses::<CornerRelief>(
        r#"{"kind": "round", "value": {"diameter": {"kind": "literal", "value": 0.0}}}"#,
    );
    refuses::<CornerRelief>(r#"{"kind": "native", "value": ""}"#);
    for unit in ["absent", "tear", "trim_to_bend"] {
        refuses::<CornerRelief>(&format!(r#"{{"kind": "{unit}", "value": null}}"#));
        refuses::<CornerRelief>(&format!(r#"{{"kind": "{unit}", "value": {{}}}}"#));
    }
}

#[test]
fn a_k_factor_is_from_0_to_1() {
    for factor in [0.0, 0.44, 1.0] {
        assert!(super::k_factor_in_sheet(factor));
    }
    for factor in [-0.01, 1.5, f64::NAN] {
        assert!(!super::k_factor_in_sheet(factor));
    }
}
