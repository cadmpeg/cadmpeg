// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{
    BendPosition, Flange, FlangeHeight, FlangeWidth, HeightDatum, RadiusSide, ReliefShape,
    SheetMetal, SheetMetalKind,
};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::Picks;

use crate::test_support::{flange_document, variable_table, FlangeSpec};

/// Agreement of a computed millimetre or radian value with the hand-computed
/// one.
const EPS_VALUE: f64 = 1e-9;

fn decode(specs: &[FlangeSpec]) -> DecodeResult {
    decode_with(specs, &[])
}

fn decode_with(specs: &[FlangeSpec], streams: &[(&str, Vec<u8>)]) -> DecodeResult {
    crate::test_support::decode(flange_document(specs, streams))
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
        panic!("expected a sheet-metal operation");
    };
    sheet
}

fn flange(result: &DecodeResult, index: usize) -> &Flange {
    let SheetMetalKind::Flange(flange) = &sheet_metal(result, index).kind else {
        panic!("expected a flange");
    };
    flange
}

fn millimetres(dimension: Option<&Dimension<cadmpeg_ir::scalar::PositiveLength>>) -> f64 {
    let Some(Dimension::Literal(value)) = dimension else {
        panic!("expected a literal length");
    };
    value.get()
}

fn radius_millimetres(dimension: Option<&Dimension<cadmpeg_ir::scalar::NonNegativeLength>>) -> f64 {
    let Some(Dimension::Literal(value)) = dimension else {
        panic!("expected a literal length");
    };
    value.get()
}

#[test]
fn full_edge_flange_states_its_fields() {
    let result = decode(&[FlangeSpec::default()]);
    let flange = flange(&result, 0);
    let Some(FlangeHeight::Distance(Dimension::Literal(height))) = &flange.height else {
        panic!("expected a distance height");
    };
    assert!((height.get() - 10.0).abs() <= EPS_VALUE);
    assert_eq!(flange.height_datum, Some(HeightDatum::OuterSharp));
    let Some(Dimension::Literal(angle)) = &flange.angle else {
        panic!("expected a literal angle");
    };
    assert!((angle.get() - std::f64::consts::FRAC_PI_2).abs() <= EPS_VALUE);
    assert_eq!(flange.width, Some(FlangeWidth::Full));
    assert!((radius_millimetres(flange.bend.radius.as_ref()) - 3.0).abs() <= EPS_VALUE);
    assert_eq!(flange.bend.radius_side, Some(RadiusSide::Inside));
    assert!(flange.bend.relief.is_none());
    assert_eq!(flange.position, Some(BendPosition::MaterialInside));
    let Picks::Named(picks) = &flange.edges.picks else {
        panic!("expected a stated edge");
    };
    assert_eq!(picks.as_slice().len(), 1);
    assert!(sheet_metal(&result, 0)
        .native_options
        .keys()
        .all(|key| !key.as_str().ends_with("_overrides_rule")));
    assert!(codes(&result)
        .iter()
        .all(|code| !code.starts_with("sheet-metal.flange")));
}

#[test]
fn entered_angle_is_the_half_turn_less_the_turn() {
    let result = decode(&[FlangeSpec {
        angle: std::f64::consts::FRAC_PI_3,
        ..FlangeSpec::default()
    }]);
    let Some(Dimension::Literal(angle)) = &flange(&result, 0).angle else {
        panic!("expected a literal angle");
    };
    assert!((angle.get() - 2.0 * std::f64::consts::FRAC_PI_3).abs() <= EPS_VALUE);
}

/// The setbacks of the width of a flange, in millimetres.
fn setbacks(result: &DecodeResult) -> (f64, f64) {
    let Some(FlangeWidth::FromEnds {
        first: Some(Dimension::Literal(first)),
        second: Some(Dimension::Literal(second)),
    }) = &flange(result, 0).width
    else {
        panic!("expected setbacks from both ends");
    };
    (first.get(), second.get())
}

#[test]
fn offset_from_the_start_leaves_the_rest_of_the_edge_at_the_end() {
    // Edge 40 mm, offset 5 mm, width 12 mm: 23 mm remain at the end.
    let result = decode(&[FlangeSpec {
        extent: 138.0,
        offset: 0.005,
        partial_width: 0.012,
        ..FlangeSpec::default()
    }]);
    let (first, second) = setbacks(&result);
    assert!((first - 5.0).abs() <= EPS_VALUE);
    assert!((second - 23.0).abs() <= EPS_VALUE);
    assert!(codes(&result)
        .iter()
        .all(|code| !code.starts_with("sheet-metal.flange")));
}

#[test]
fn offset_and_width_past_the_edge_end_leave_the_width_unread() {
    for extent in [138.0, 139.0] {
        let result = decode(&[FlangeSpec {
            extent,
            offset: 0.03,
            partial_width: 0.02,
            ..FlangeSpec::default()
        }]);
        assert!(flange(&result, 0).width.is_none());
        assert!(codes(&result).contains(&"sheet-metal.flange-field-unread".to_owned()));
    }
}

#[test]
fn from_ends_extent_states_the_setbacks_and_shifts_the_relief_type() {
    let result = decode(&[FlangeSpec {
        extent: 140.0,
        offset: 0.003,
        partial_width: 0.008,
        relief_type: 52.0,
        relief_width: 0.0015,
        relief_length: 0.003,
        ..FlangeSpec::default()
    }]);
    let flange = flange(&result, 0);
    let Some(FlangeWidth::FromEnds {
        first: Some(Dimension::Literal(first)),
        second: Some(Dimension::Literal(second)),
    }) = &flange.width
    else {
        panic!("expected setbacks from both ends");
    };
    assert!((first.get() - 3.0).abs() <= EPS_VALUE);
    assert!((second.get() - 8.0).abs() <= EPS_VALUE);
    let relief = flange.bend.relief.as_ref().unwrap();
    assert_eq!(relief.shape, Some(ReliefShape::Obround));
    assert!((millimetres(relief.width.as_ref()) - 1.5).abs() <= EPS_VALUE);
    assert!(codes(&result)
        .iter()
        .all(|code| !code.starts_with("sheet-metal.flange")));
}

#[test]
fn square_relief_is_a_native_shape_and_a_zero_length_stays_native_with_a_loss() {
    let result = decode(&[FlangeSpec {
        relief_type: 51.0,
        ..FlangeSpec::default()
    }]);
    let relief = flange(&result, 0).bend.relief.as_ref().unwrap();
    let Some(ReliefShape::Native(name)) = &relief.shape else {
        panic!("expected a native shape");
    };
    assert_eq!(name.as_str(), "square");
    assert!((millimetres(relief.width.as_ref()) - 1.0).abs() <= EPS_VALUE);
    assert!(relief.depth.is_none());
    let options = &sheet_metal(&result, 0).native_options;
    let Some((_, NativeOption::Length(Dimension::Literal(length)))) = options
        .iter()
        .find(|(key, _)| key.as_str() == "solidedge:relief_length")
    else {
        panic!("expected the stored relief length");
    };
    assert!(length.get().abs() <= EPS_VALUE);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code.local_code() == "sheet-metal.flange-field-unread"
            && loss.message.contains("relief length is zero")
    }));
}

#[test]
fn radius_without_a_relation_overrides_the_rule() {
    let result = decode(&[FlangeSpec {
        radius: 0.002,
        radius_bound: false,
        ..FlangeSpec::default()
    }]);
    assert!((radius_millimetres(flange(&result, 0).bend.radius.as_ref()) - 2.0).abs() <= EPS_VALUE);
    let options = &sheet_metal(&result, 0).native_options;
    let overrides: Vec<_> = options
        .iter()
        .filter(|(key, _)| key.as_str().ends_with("_overrides_rule"))
        .collect();
    assert_eq!(overrides.len(), 1);
    let (key, value) = overrides[0];
    assert_eq!(key.as_str(), "solidedge:bend_radius_overrides_rule");
    assert_eq!(value, &NativeOption::Bool(Dimension::Literal(true)));
}

#[test]
fn a_flange_keeps_its_readable_edge_beside_an_unread_record() {
    let result = decode(&[FlangeSpec {
        unread_edge_records: 1,
        ..FlangeSpec::default()
    }]);
    let Picks::Named(picks) = &flange(&result, 0).edges.picks else {
        panic!("expected the readable edge");
    };
    let picks = picks.as_slice();
    assert_eq!(picks.len(), 2);
    assert!(picks[0].witness.is_some());
    assert!(picks[1].witness.is_none() && picks[1].native.is_some());
    let reasons = |text: &str| {
        result
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code.local_code() == "sheet-metal.flange-field-unread"
                    && loss.message.contains(text)
            })
            .count()
    };
    assert_eq!(reasons("a record of the edge object does not read"), 1);
    assert_eq!(reasons("does not store a straight edge"), 0);
}

#[test]
fn values_bound_to_document_variables_follow_the_rule() {
    // §15.3: a value that has a relation follows the document variable. With
    // a rule stated, the feature leaves those fields `None` (the rule's value)
    // and states only the values set on the flange.
    let records: Vec<(u32, f64)> = (2..=13).map(|index| (index, 0.001)).collect();
    let rule = || vec![("CustomPropertyVariableInfo", variable_table(12, &records))];
    let spec = FlangeSpec {
        relief_type: 51.0,
        relief_width: 0.0015,
        relief_length: 0.003,
        ..FlangeSpec::default()
    };
    let bound = decode_with(std::slice::from_ref(&spec), &rule());
    let found = flange(&bound, 0);
    assert!(found.bend.radius.is_none());
    let relief = found.bend.relief.as_ref().unwrap();
    assert!(relief.width.is_none());
    assert!(relief.depth.is_none());

    let own = decode_with(
        &[FlangeSpec {
            radius: 0.002,
            radius_bound: false,
            ..spec
        }],
        &rule(),
    );
    assert!((radius_millimetres(flange(&own, 0).bend.radius.as_ref()) - 2.0).abs() <= EPS_VALUE);
}

/// A document whose rule states a neutral factor of 0.33.
fn decode_with_rule(spec: FlangeSpec) -> DecodeResult {
    let records: Vec<(u32, f64)> = (2..=13)
        .map(|index| {
            (
                index,
                match index {
                    8 => 0.33,
                    13 => 0.0,
                    _ => 0.001,
                },
            )
        })
        .collect();
    decode_with(
        &[spec],
        &[("CustomPropertyVariableInfo", variable_table(12, &records))],
    )
}

fn option<'a>(result: &'a DecodeResult, name: &str) -> Option<&'a NativeOption> {
    sheet_metal(result, 0)
        .native_options
        .iter()
        .find(|(key, _)| key.as_str() == format!("solidedge:{name}"))
        .map(|(_, value)| value)
}

fn bend_value_losses(result: &DecodeResult) -> usize {
    codes(result)
        .iter()
        .filter(|code| *code == "sheet-metal.bend-value-unstated")
        .count()
}

#[test]
fn own_bend_deduction_and_allowance_are_stated_for_each_extent_layout() {
    for extent in [134.0, 135.0, 138.0, 139.0, 140.0] {
        for (bend_method, name, millimetres) in
            [(1.0, "bend_deduction", 1.7), (2.0, "bend_allowance", 2.3)]
        {
            let result = decode_with_rule(FlangeSpec {
                extent,
                bend_method,
                bend_deduction: 0.0017,
                bend_allowance: 0.0023,
                bend_method_bound: false,
                bend_values_bound: false,
                ..FlangeSpec::default()
            });
            let Some(NativeOption::Length(Dimension::Literal(value))) = option(&result, name)
            else {
                panic!("expected a literal {name}");
            };
            assert!((value.get() - millimetres).abs() <= EPS_VALUE);
            assert!(option(&result, "neutral_factor").is_none());
            assert_eq!(bend_value_losses(&result), 1);
        }
    }
}

#[test]
fn a_named_field_that_does_not_read_marks_the_flange_as_incomplete() {
    const RELIEF_ROUND: f64 = 52.0;
    const BEND_DEDUCTION: f64 = 1.0;
    const BEND_ALLOWANCE: f64 = 2.0;
    let plain = FlangeSpec::default();
    let relieved = FlangeSpec {
        relief_type: RELIEF_ROUND,
        ..plain.clone()
    };
    let deducted = FlangeSpec {
        bend_method: BEND_DEDUCTION,
        ..plain.clone()
    };
    let allowed = FlangeSpec {
        bend_method: BEND_ALLOWANCE,
        ..plain.clone()
    };
    for (spec, slot) in [
        (&plain, 100),
        (&plain, 128),
        (&plain, 184),
        (&plain, 212),
        (&plain, 240),
        (&plain, 296),
        (&plain, 324),
        (&relieved, 380),
        (&relieved, 408),
        (&plain, 496),
        (&plain, 832),
        (&deducted, 860),
        (&allowed, 888),
    ] {
        let result = decode(&[FlangeSpec {
            unread_slot: Some(slot),
            ..spec.clone()
        }]);
        assert_eq!(
            result.ir().design.features[0].unstated,
            Some(cadmpeg_ir::topology::Unstated::Members),
            "slot {slot}"
        );
        assert!(codes(&result).contains(&"sheet-metal.flange-field-unread".to_owned()));
    }
}
