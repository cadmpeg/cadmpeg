// SPDX-License-Identifier: Apache-2.0
//! Swept and loft wire-form tests.

use std::collections::BTreeMap;
use std::path::Path;

use super::*;
use crate::design::ops::shared::tests::fixtures::{direction, id, lit, selection};
use crate::design::options::{BodyForm, BooleanOp};
use crate::design::tests::unit_variants::{assert_units_refuse_value, reads, Reader};

fn solid() -> SolidOutput {
    SolidOutput {
        body: Some(BodyForm::Solid),
        boolean: Some(Boolean::Apply {
            op: BooleanOp::Join,
            targets: None,
        }),
    }
}

/// §2.5: each value has one spelling, so a unit variant of an adjacently
/// tagged enum is its `kind` alone and refuses a stated `value`.
#[test]
fn every_adjacent_unit_variant_refuses_a_stated_value() {
    let readers: [(&'static str, Reader); 7] = [
        ("CornerTransition", reads::<CornerTransition>),
        ("CouplingMode", reads::<CouplingMode>),
        ("ExtrudeOrigin", reads::<ExtrudeOrigin>),
        ("LoftStyle", reads::<LoftStyle>),
        ("RibGrowth", reads::<RibGrowth>),
        ("ScalingLaw", reads::<ScalingLaw>),
        ("SweepOrientation", reads::<SweepOrientation>),
    ];
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/design/ops/swept.rs");
    assert_units_refuse_value(&[file], &BTreeMap::from(readers));
}

#[test]
fn a_fixed_direction_parallel_to_the_profile_normal_is_a_reversal() {
    let extrude = |construction, lengths_along_normal| Extrude {
        profile: selection(1),
        loops: None,
        direction: Some(ExtrudeDirection::Along {
            direction: Box::new(construction),
            lengths_along_normal,
        }),
        origin: None,
        span: None,
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: solid(),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    };
    let fixed = |x, y, z| {
        Construction::new(
            Vec::new(),
            UnitVector3::normalized(crate::math::Vector3::new(x, y, z)),
        )
    };
    let normal = Some(UnitVector3::Z_AXIS);
    for (construction, lengths_along_normal, normal, reversal) in [
        (fixed(0.0, 0.0, 1.0), None, normal, Some(false)),
        (
            fixed(4.0e-5, 0.0, -1.0),
            Some(lit(true)),
            normal,
            Some(true),
        ),
        (fixed(5.0e-5, 0.0, 1.0), None, normal, None),
        (fixed(0.0, 0.0, 1.0), None, None, None),
        (
            fixed(0.0, 0.0, 1.0),
            Some(Dimension::Parameter(id("parameter", 1))),
            normal,
            None,
        ),
        (direction(), None, Some(UnitVector3::X_AXIS), None),
    ] {
        assert_eq!(
            extrude(construction, lengths_along_normal).normal_reversal(normal),
            reversal.map(Dimension::Literal)
        );
    }
}

#[test]
fn reversal_against_normal_accepts_the_profile_normal_cone() {
    let unit =
        |x, y, z| UnitVector3::normalized(crate::math::Vector3::new(x, y, z)).expect("unit vector");
    let normal = UnitVector3::Z_AXIS;
    assert_eq!(
        ExtrudeDirection::reversal_against_normal(unit(0.0, 0.0, 1.0), normal),
        Some(false)
    );
    assert_eq!(
        ExtrudeDirection::reversal_against_normal(unit(1.0e-7, 0.0, 1.0), normal),
        Some(false)
    );
    assert_eq!(
        ExtrudeDirection::reversal_against_normal(unit(4.0e-5, 0.0, -1.0), normal),
        Some(true)
    );
    assert_eq!(
        ExtrudeDirection::reversal_against_normal(unit(5.0e-5, 0.0, 1.0), normal),
        None
    );
}
