// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{Hem, HemForm, SheetMetalKind};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::Picks;

use crate::test_support::{kind_document, EdgeSpec, Operand, Slot};

/// Agreement of a computed millimetre value with the hand-computed one.
const EPS_VALUE: f64 = 1e-9;

fn decode(operand: &Operand<'_>, slots: &[(usize, Slot)]) -> DecodeResult {
    crate::test_support::decode(kind_document("JMHemAssocFunction", operand, slots, &[]))
}

fn codes(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .filter(|code| code.starts_with("sheet-metal."))
        .collect()
}

fn hem(result: &DecodeResult) -> (&Hem, &NativeOptions) {
    let FeatureOperation::SheetMetal(sheet) = &result.ir().design.features[0].definition.operation
    else {
        panic!("expected a sheet-metal operation");
    };
    let SheetMetalKind::Hem(hem) = &sheet.kind else {
        panic!("expected a hem");
    };
    (hem, &sheet.native_options)
}

fn option<'a>(options: &'a NativeOptions, name: &str) -> Option<&'a NativeOption> {
    options
        .iter()
        .find(|(key, _)| key.as_str() == format!("solidedge:{name}").as_str())
        .map(|(_, value)| value)
}

fn native_name(hem: &Hem) -> &str {
    let HemForm::Native(name) = &hem.form else {
        panic!("expected a native form");
    };
    name.as_str()
}

#[test]
fn single_hem_states_its_edge_and_stored_lengths() {
    let result = decode(
        &Operand::Edge(EdgeSpec::default()),
        &[
            (96, Slot::Double(208.0)),
            (208, Slot::Double(0.0005)),
            (236, Slot::Double(0.0055)),
        ],
    );
    let (hem, options) = hem(&result);
    assert_eq!(native_name(hem), "solidedge:hem-single");
    let Picks::Named(picks) = &hem.edges.picks else {
        panic!("expected a stated edge");
    };
    assert_eq!(picks.as_slice().len(), 1);
    assert!(hem.side.is_none() && hem.position.is_none());
    let Some(NativeOption::Length(Dimension::Literal(radius))) =
        option(options, "hem_inner_radius")
    else {
        panic!("expected the inner radius");
    };
    assert!((radius.get() - 0.5).abs() <= EPS_VALUE);
    let Some(NativeOption::Length(Dimension::Literal(straight))) =
        option(options, "hem_straight_length")
    else {
        panic!("expected the straight length");
    };
    assert!((straight.get() - 5.5).abs() <= EPS_VALUE);
    assert!(matches!(
        option(options, "hem_form_code"),
        Some(NativeOption::Integer(Dimension::Literal(208)))
    ));
    // The side slot is absent; the second note states the native form.
    assert_eq!(codes(&result), ["sheet-metal.hem-field-unread"; 2]);
}

#[test]
fn another_form_code_states_only_its_code() {
    let result = decode(
        &Operand::Edge(EdgeSpec::default()),
        &[
            (96, Slot::Double(210.0)),
            (208, Slot::Double(0.003)),
            (236, Slot::Double(0.008)),
        ],
    );
    let (hem, options) = hem(&result);
    assert_eq!(native_name(hem), "solidedge:hem-form-210");
    assert_eq!(options.len(), 3);
    assert!(matches!(
        option(options, "hem_form_code"),
        Some(NativeOption::Integer(Dimension::Literal(210)))
    ));
}

#[test]
fn an_unreadable_edge_is_unread_and_the_hem_is_still_stated() {
    let result = decode(&Operand::BlankEdge, &[(96, Slot::Double(208.0))]);
    let (hem, _) = hem(&result);
    assert!(matches!(hem.edges.picks, Picks::Unread));
    // The edge, radius, straight length, side and native form.
    assert_eq!(
        codes(&result)
            .iter()
            .filter(|code| *code == "sheet-metal.hem-field-unread")
            .count(),
        5
    );
}

#[test]
fn a_hem_keeps_its_readable_edge_beside_an_unread_record() {
    let tail = [0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02];
    let mut body = vec![0_u8; 16];
    body.extend_from_slice(&tail);
    body.push(3);
    for value in [0.05, 0.06, 0.022, -1.0, 0.0, 0.0, 0.0, 0.05_f64] {
        body.extend_from_slice(&value.to_le_bytes());
    }
    body.extend_from_slice(&tail);
    body.push(17);
    body.extend([0; 96]);
    let result = decode(&Operand::Proxy(&body, 68), &[(96, Slot::Double(208.0))]);
    let (hem, _) = hem(&result);
    let Picks::Named(picks) = &hem.edges.picks else {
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
                loss.code.local_code() == "sheet-metal.hem-field-unread"
                    && loss.message.contains(text)
            })
            .count()
    };
    assert_eq!(reasons("a record of the edge object does not read"), 1);
    assert_eq!(reasons("does not store a straight edge"), 0);
}

#[test]
fn a_missing_form_slot_gives_a_form_without_a_code() {
    let result = decode(&Operand::Edge(EdgeSpec::default()), &[]);
    let (hem, options) = hem(&result);
    assert_eq!(native_name(hem), "solidedge:hem-form");
    assert!(options.is_empty());
    assert_eq!(
        codes(&result),
        [
            "sheet-metal.hem-field-unread",
            "sheet-metal.hem-field-unread",
            "sheet-metal.hem-field-unread",
            "sheet-metal.hem-field-unread",
            "sheet-metal.hem-field-unread"
        ]
    );
}

#[test]
fn a_non_positive_stored_length_is_unread() {
    let result = decode(
        &Operand::Edge(EdgeSpec::default()),
        &[
            (96, Slot::Double(208.0)),
            (208, Slot::Double(0.0)),
            (236, Slot::Double(0.004)),
        ],
    );
    let (_, options) = hem(&result);
    assert!(option(options, "hem_inner_radius").is_none());
    assert!(option(options, "hem_straight_length").is_some());
    assert_eq!(codes(&result).len(), 3);
}

#[test]
fn every_form_states_its_radius_straight_length_and_side_code() {
    for (form, side) in [(207_i32, 1_i32), (209, 2), (210, 9), (212, 1)] {
        let result = decode(
            &Operand::Edge(EdgeSpec::default()),
            &[
                (96, Slot::Double(f64::from(form))),
                (124, Slot::Double(f64::from(side))),
                (208, Slot::Double(0.003)),
                (236, Slot::Double(0.008)),
            ],
        );
        let (_, options) = hem(&result);
        let Some(NativeOption::Length(Dimension::Literal(radius))) =
            option(options, "hem_inner_radius")
        else {
            panic!("expected the inner radius");
        };
        assert!((radius.get() - 3.0).abs() <= EPS_VALUE);
        let Some(NativeOption::Length(Dimension::Literal(straight))) =
            option(options, "hem_straight_length")
        else {
            panic!("expected the straight length");
        };
        assert!((straight.get() - 8.0).abs() <= EPS_VALUE);
        let expected = i64::from(side);
        assert!(matches!(
            option(options, "hem_side_code"),
            Some(NativeOption::Integer(Dimension::Literal(code))) if *code == expected
        ));
    }
}

#[test]
fn an_unreadable_side_slot_leaves_the_side_code_out() {
    let result = decode(
        &Operand::Edge(EdgeSpec::default()),
        &[(96, Slot::Double(208.0))],
    );
    let (_, options) = hem(&result);
    assert!(option(options, "hem_side_code").is_none());
}

#[test]
fn loop_forms_keep_both_bends_and_the_sweep() {
    for form in [211, 213] {
        let result = decode(
            &Operand::Edge(EdgeSpec::default()),
            &[
                (96, Slot::Double(f64::from(form))),
                (208, Slot::Double(0.006)),
                (236, Slot::Double(0.017)),
                (264, Slot::Double(0.0025)),
                (292, Slot::Double(0.019)),
                (320, Slot::Double(2.7)),
            ],
        );
        let (_, options) = hem(&result);
        for (name, expected) in [("hem_second_radius", 2.5), ("hem_second_length", 19.0)] {
            let Some(NativeOption::Length(Dimension::Literal(value))) = option(options, name)
            else {
                panic!("expected a loop length");
            };
            assert!((value.get() - expected).abs() <= EPS_VALUE);
        }
        let Some(NativeOption::Angle(Dimension::Literal(value))) =
            option(options, "hem_sweep_angle")
        else {
            panic!("expected a sweep angle");
        };
        assert!((value.get() - 2.7).abs() <= EPS_VALUE);
    }
}

#[test]
fn a_missing_form_keeps_readable_lengths_and_side() {
    let result = decode(
        &Operand::Edge(EdgeSpec::default()),
        &[
            (124, Slot::Double(1.0)),
            (208, Slot::Double(0.003)),
            (236, Slot::Double(0.008)),
        ],
    );
    let (_, options) = hem(&result);
    assert!(option(options, "hem_inner_radius").is_some());
    assert!(option(options, "hem_straight_length").is_some());
    assert!(option(options, "hem_side_code").is_some());
    assert_eq!(
        result.ir().design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
}

#[test]
fn a_missing_side_marks_the_hem_incomplete_and_reports_the_slot() {
    let result = decode(
        &Operand::Edge(EdgeSpec::default()),
        &[
            (96, Slot::Double(208.0)),
            (208, Slot::Double(0.003)),
            (236, Slot::Double(0.008)),
        ],
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("side slot names no object")));
    assert_eq!(
        result.ir().design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
}

#[test]
fn unreadable_loop_sweep_reports_the_underlying_slot_error() {
    let result = decode(
        &Operand::Edge(EdgeSpec::default()),
        &[
            (96, Slot::Double(211.0)),
            (208, Slot::Double(0.006)),
            (236, Slot::Double(0.017)),
            (264, Slot::Double(0.0025)),
            (292, Slot::Double(0.019)),
        ],
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("sweep slot names no object")));
}
