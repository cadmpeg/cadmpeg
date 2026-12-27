// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{CornerRelief, SheetMetal, SheetMetalKind};
use cadmpeg_ir::design::options::NativeOption;

use crate::test_support::{kind_document, Operand, Slot};

const EPS_VALUE: f64 = 1e-9;

fn decode(slots: &[(usize, Slot)]) -> DecodeResult {
    crate::test_support::decode(kind_document(
        "JMCloseCornerAssocFunction",
        &Operand::None,
        slots,
        &[],
    ))
}

#[test]
fn a_close_corner_states_a_seam_and_keeps_its_stored_fields() {
    let result = decode(&[
        (152, Slot::Double(107.0)),
        (180, Slot::Double(0.004)),
        (244, Slot::Dim(0.0005)),
    ]);
    let FeatureOperation::SheetMetal(sheet) = &result.ir().design.features[0].definition.operation
    else {
        panic!("expected a corner seam");
    };
    let SheetMetalKind::CornerSeam {
        corners,
        relief:
            Some(CornerRelief::Round {
                diameter: Some(Dimension::Literal(diameter)),
            }),
        ..
    } = &sheet.kind
    else {
        panic!("expected a round corner relief");
    };
    assert_eq!(corners.len(), 1);
    assert!(corners[0].iter().all(|selection| matches!(
        selection.picks,
        cadmpeg_ir::design::selection::Picks::Unread
    )));
    assert!((diameter.get() - 4.0).abs() <= EPS_VALUE);
    let native_options = &sheet.native_options;
    let get = |name: &str| {
        native_options
            .iter()
            .find(|(key, _)| key.as_str() == format!("solidedge:{name}").as_str())
            .map(|(_, value)| value)
    };
    assert!(matches!(
        get("corner_relief_code"),
        Some(NativeOption::Integer(Dimension::Literal(107)))
    ));
    let Some(NativeOption::Length(Dimension::Literal(size))) = get("corner_relief_size") else {
        panic!("expected the relief size");
    };
    assert!((size.get() - 4.0).abs() <= EPS_VALUE);
    let Some(NativeOption::Length(Dimension::Literal(gap))) = get("corner_gap") else {
        panic!("expected the corner gap");
    };
    assert!((gap.get() - 0.5).abs() <= EPS_VALUE);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "sheet-metal.corner-field-unread"));
}

fn unread(result: &DecodeResult) -> Vec<&str> {
    cadmpeg_test_support::losses::charged_local(
        &result.report().losses,
        "sheet-metal.corner-field-unread",
    )
}

#[test]
fn each_unreadable_slot_is_left_out_and_adds_a_loss() {
    let result = decode(&[]);
    let native_options = &sheet(&result).native_options;
    assert!(native_options.is_empty());
    assert_eq!(unread(&result).len(), 10);
}

#[test]
fn corner_parameters_are_independent_of_selection_direction() {
    use crate::test_support::EdgeSpec;

    let slots = [
        (124, Slot::Double(104.0)),
        (152, Slot::Double(107.0)),
        (180, Slot::Double(0.007)),
        (244, Slot::Dim(0.0008)),
        (272, Slot::Double(0.35)),
    ];
    let reference = decode(&slots);
    let expected = &sheet(&reference).native_options;
    assert_eq!(expected.len(), 5);
    for direction in [[0.6, 0.0, 0.8], [0.0, 0.8, -0.6]] {
        let result = crate::test_support::decode(kind_document(
            "JMCloseCornerAssocFunction",
            &Operand::Edge(EdgeSpec {
                direction,
                ..EdgeSpec::default()
            }),
            &slots,
            &[],
        ));
        let mut native_options = sheet(&result).native_options.clone();
        native_options.retain(|key, _| key.as_str() != "solidedge:corner_edge");
        assert_eq!(&native_options, expected);
    }
}

fn sheet(result: &DecodeResult) -> &SheetMetal {
    let FeatureOperation::SheetMetal(sheet) = &result.ir().design.features[0].definition.operation
    else {
        panic!("expected sheet metal");
    };
    sheet
}

#[test]
fn close_corner_reliefs_use_only_supported_centres_and_keep_other_treatments_native() {
    for (code, offset, typed) in [
        (105, 0.0, true),
        (107, 0.0, true),
        (222, 0.004 * std::f64::consts::FRAC_1_SQRT_2, true),
        (222, 0.0, false),
        (106, 0.0, false),
        (220, 0.0, false),
        (221, 0.0, false),
        (232, 0.0, false),
        (999, 0.0, false),
    ] {
        let result = decode(&[
            (124, Slot::Double(103.0)),
            (152, Slot::Double(f64::from(code))),
            (180, Slot::Double(0.004)),
            (244, Slot::Dim(0.0005)),
            (272, Slot::Double(0.0)),
            (364, Slot::Double(offset)),
            (392, Slot::Double(std::f64::consts::FRAC_PI_4)),
            (420, Slot::Double(0.004)),
        ]);
        let SheetMetalKind::CornerSeam {
            relief: Some(relief),
            ..
        } = &sheet(&result).kind
        else {
            panic!("expected a relief");
        };
        assert_eq!(!matches!(relief, CornerRelief::Native(_)), typed, "{code}");
        assert_eq!(
            result.ir().design.features[0].unstated,
            Some(cadmpeg_ir::topology::Unstated::Members)
        );
    }
}

#[test]
fn close_corner_rejects_negative_lengths_and_nonintegral_codes_without_dropping_siblings() {
    let result = decode(&[
        (124, Slot::Double(103.5)),
        (152, Slot::Double(107.0)),
        (180, Slot::Double(0.004)),
        (244, Slot::Dim(-0.001)),
        (272, Slot::Double(0.35)),
    ]);
    let options = &sheet(&result).native_options;
    for name in ["solidedge:corner_closure_code", "solidedge:corner_gap"] {
        assert!(!options.keys().any(|key| key.as_str() == name));
    }
    assert!(options
        .keys()
        .any(|key| key.as_str() == "solidedge:corner_relief_size"));
    assert!(options
        .keys()
        .any(|key| key.as_str() == "solidedge:corner_overlap_ratio"));
    assert_eq!(unread(&result).len(), 7);
}
