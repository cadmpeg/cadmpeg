// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::NativeOption;

use crate::test_support::{kind_document, Operand, Slot};

const EPS_VALUE: f64 = 1e-9;

mod relief;

fn decode(slots: &[(usize, Slot)]) -> DecodeResult {
    crate::test_support::decode(kind_document(
        "JMCloseCornerAssocFunction",
        &Operand::None,
        slots,
        &[],
    ))
}

#[test]
fn a_close_corner_stays_native_and_keeps_its_stored_fields() {
    let result = decode(&[
        (152, Slot::Double(107.0)),
        (180, Slot::Double(0.004)),
        (244, Slot::Dim(0.0005)),
    ]);
    let FeatureOperation::Native {
        kind,
        native_options,
        ..
    } = &result.ir().design.features[0].definition.operation
    else {
        panic!("expected a native operation");
    };
    assert_eq!(kind.as_str(), "solidedge:JMCloseCornerAssocFunction");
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
        .any(|loss| loss.code.local_code() == "feature.kind-unknown"));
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
    let FeatureOperation::Native { native_options, .. } =
        &result.ir().design.features[0].definition.operation
    else {
        panic!("expected a native operation");
    };
    assert!(native_options.is_empty());
    assert_eq!(unread(&result).len(), 8);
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
    let FeatureOperation::Native {
        native_options: expected,
        ..
    } = &reference.ir().design.features[0].definition.operation
    else {
        panic!("expected a native operation");
    };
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
        let FeatureOperation::Native { native_options, .. } =
            &result.ir().design.features[0].definition.operation
        else {
            panic!("expected a native operation");
        };
        assert_eq!(native_options, expected);
    }
}

/// §15.7: a selection that names two edges gives the two walls of the corner.
#[test]
fn a_close_corner_between_two_edges_is_a_corner_seam() {
    use crate::test_support::{edges_proxy, EdgeSpec};
    use cadmpeg_ir::design::ops::sheet_metal::{CornerRelief, CornerSeamForm, SheetMetalKind};
    use cadmpeg_ir::scalar::PositiveLength;

    let proxy = edges_proxy(&[
        EdgeSpec::default(),
        EdgeSpec {
            direction: [0.0, 1.0, 0.0],
            ..EdgeSpec::default()
        },
    ]);
    let native = |name: &str| {
        CornerRelief::Native(cadmpeg_core::text::NonBlankString::new(name.to_owned()).unwrap())
    };
    for (closure, treatment, relief) in [
        (103.0, 105.0, CornerRelief::Absent),
        (104.0, 105.0, CornerRelief::Absent),
        (
            104.0,
            107.0,
            CornerRelief::Round {
                diameter: Some(Dimension::Literal(PositiveLength::new(7.0).unwrap())),
            },
        ),
        (
            104.0,
            222.0,
            CornerRelief::Square {
                width: Some(Dimension::Literal(PositiveLength::new(11.0).unwrap())),
            },
        ),
        (104.0, 220.0, native("solidedge:corner_relief:220")),
    ] {
        let result = crate::test_support::decode(kind_document(
            "JMCloseCornerAssocFunction",
            &Operand::Proxy(&proxy, 68),
            &[
                (124, Slot::Double(closure)),
                (152, Slot::Double(treatment)),
                (180, Slot::Double(0.007)),
                (244, Slot::Dim(0.0008)),
                (272, Slot::Double(0.35)),
                (364, Slot::Double(0.011 * std::f64::consts::FRAC_1_SQRT_2)),
                (392, Slot::Double(std::f64::consts::FRAC_PI_4)),
                (420, Slot::Double(0.011)),
            ],
            &[],
        ));
        let feature = &result.ir().design.features[0];
        let FeatureOperation::SheetMetal(sheet) = &feature.definition.operation else {
            panic!("expected a sheet-metal operation");
        };
        let SheetMetalKind::CornerSeam {
            corners,
            seam,
            relief: stated,
            ..
        } = &sheet.kind
        else {
            panic!("expected a corner seam");
        };
        let [[first, second]] = corners.as_slice() else {
            panic!("expected one corner");
        };
        assert_ne!(first, second);
        assert_eq!(stated.as_ref(), Some(&relief));
        if closure > 103.5 {
            let CornerSeamForm::Overlap {
                gap: Some(Dimension::Literal(gap)),
                over: None,
            } = seam
            else {
                panic!("expected an overlap with a gap");
            };
            assert!((gap.get() - 0.8).abs() <= EPS_VALUE);
        } else {
            assert!(matches!(seam, CornerSeamForm::Native(_)));
        }
        assert_eq!(sheet.native_options.len(), 8);
        assert!(feature.unstated.is_none());
        let charged =
            |code| cadmpeg_test_support::losses::charged_local(&result.report().losses, code).len();
        assert_eq!(charged("sheet-metal.corner-unstated"), 1);
        assert_eq!(charged("feature.kind-unknown"), 0);
    }
}
