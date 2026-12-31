// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::changes::Literal;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{CornerRelief, SheetMetal, SheetMetalKind};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::ParameterOwner;
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};

use crate::loss::SolidEdgeLossCode;
use crate::test_support::kinds::kind_document_named;
use crate::test_support::{edges_proxy, kind_document, EdgeSpec, Operand, Slot};

const EPS: f64 = 1e-9;

fn slots(treatment: f64) -> Vec<(usize, Slot)> {
    vec![
        (124, Slot::Double(104.0)),
        (152, Slot::Double(treatment)),
        (180, Slot::Double(0.003)),
        (244, Slot::Dim(0.0006)),
        (272, Slot::Double(0.4)),
        (364, Slot::Double(0.008 * std::f64::consts::FRAC_1_SQRT_2)),
        (392, Slot::Double(std::f64::consts::FRAC_PI_4)),
        (420, Slot::Double(0.008)),
    ]
}

fn proxy() -> Vec<u8> {
    edges_proxy(&[
        EdgeSpec::default(),
        EdgeSpec {
            direction: [0.0, 1.0, 0.0],
            ..EdgeSpec::default()
        },
    ])
}

fn decode(slots: &[(usize, Slot)]) -> DecodeResult {
    crate::test_support::decode(kind_document(
        "JMCloseCornerAssocFunction",
        &Operand::Proxy(&proxy(), 68),
        slots,
        &[],
    ))
}

fn sheet(result: &DecodeResult) -> &SheetMetal {
    let FeatureOperation::SheetMetal(sheet) = &result.ir().design.features[0].definition.operation
    else {
        panic!("expected sheet metal");
    };
    sheet
}

fn relief(sheet: &SheetMetal) -> &CornerRelief {
    let SheetMetalKind::CornerSeam {
        corners, relief, ..
    } = &sheet.kind
    else {
        panic!("expected a corner seam");
    };
    assert_eq!(corners.len(), 1);
    assert_ne!(corners[0][0], corners[0][1]);
    relief.as_ref().unwrap()
}

fn dimension(relief: &CornerRelief) -> Option<&Dimension<PositiveLength>> {
    match relief {
        CornerRelief::Round { diameter } => diameter.as_ref(),
        CornerRelief::Square { width } => width.as_ref(),
        _ => panic!("expected round or square relief"),
    }
}

fn charged(result: &DecodeResult, code: SolidEdgeLossCode) -> usize {
    let code = code.note("").code;
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .count()
}

fn native_length(sheet: &SheetMetal, name: &str) -> Option<f64> {
    let key = super::super::option_key(name)?;
    match sheet.native_options.get(&key)? {
        NativeOption::Length(Dimension::Literal(length)) => Some(length.get()),
        _ => None,
    }
}

fn assert_native_length(sheet: &SheetMetal, name: &str, expected: f64) {
    assert!((native_length(sheet, name).unwrap() - expected).abs() <= EPS);
}

#[test]
fn relief_sizes_are_full_diameter_and_full_side_in_millimetres() {
    for (treatment, expected) in [(107.0, 3.0), (222.0, 8.0)] {
        let result = decode(&slots(treatment));
        let sheet = sheet(&result);
        let Some(Dimension::Literal(size)) = dimension(relief(sheet)) else {
            panic!("expected a literal size");
        };
        assert!((size.get() - expected).abs() <= EPS);
        assert_eq!(sheet.native_options.len(), 8);
        assert_native_length(sheet, "corner_relief_size", 3.0);
        assert_native_length(sheet, "corner_square_side", 8.0);
        assert_eq!(
            charged(&result, SolidEdgeLossCode::SheetMetalCornerAssumed),
            1
        );
        assert_eq!(
            charged(&result, SolidEdgeLossCode::SheetMetalCornerFieldUnread),
            0
        );
    }
}

#[test]
fn invalid_active_sizes_keep_the_relief_kind_and_corner() {
    for (treatment, after, name) in [
        (107.0, 180, "corner_relief_size"),
        (222.0, 420, "corner_square_side"),
    ] {
        for invalid in [
            Slot::Empty,
            Slot::Double(0.0),
            Slot::Double(-0.002),
            Slot::Double(f64::NAN),
            Slot::Double(f64::INFINITY),
            Slot::Double(f64::NEG_INFINITY),
            Slot::Double(f64::MAX),
        ] {
            let mut input = slots(treatment);
            *input.iter_mut().find(|(at, _)| *at == after).unwrap() = (after, invalid);
            let result = decode(&input);
            let sheet = sheet(&result);
            let relief = relief(sheet);
            if treatment < 200.0 {
                assert!(matches!(relief, CornerRelief::Round { diameter: None }));
            } else {
                assert!(matches!(relief, CornerRelief::Square { width: None }));
            }
            assert_eq!(
                charged(&result, SolidEdgeLossCode::SheetMetalCornerFieldUnread),
                1
            );
            assert_eq!(charged(&result, SolidEdgeLossCode::FeatureKindUnknown), 0);
            assert!(result.ir().design.features[0].unstated.is_some());
            let expected = matches!(invalid, Slot::Double(value) if value == 0.0).then_some(0.0);
            assert_eq!(native_length(sheet, name), expected);
            assert_native_length(sheet, "corner_gap", 0.6);
        }
    }
}

#[test]
fn unread_extra_fields_keep_readable_sizes_and_existing_fields() {
    for treatment in [107.0, 222.0] {
        for after in [364, 392, 420] {
            if treatment > 200.0 && after == 420 {
                continue;
            }
            for invalid in [Slot::Empty, Slot::Double(f64::NAN)] {
                let mut input = slots(treatment);
                *input.iter_mut().find(|(at, _)| *at == after).unwrap() = (after, invalid);
                let result = decode(&input);
                let sheet = sheet(&result);
                assert!(dimension(relief(sheet)).is_some());
                assert_native_length(sheet, "corner_relief_size", 3.0);
                assert_native_length(sheet, "corner_gap", 0.6);
                assert_eq!(
                    charged(&result, SolidEdgeLossCode::SheetMetalCornerFieldUnread),
                    1
                );
                assert_eq!(charged(&result, SolidEdgeLossCode::FeatureKindUnknown), 0);
            }
        }
    }
}

#[test]
fn absent_extra_slots_keep_the_corner_and_all_original_options() {
    for treatment in [107.0, 222.0] {
        let mut input = slots(treatment);
        input.retain(|(after, _)| *after < 300);
        let result = decode(&input);
        let sheet = sheet(&result);
        let relief = relief(sheet);
        if treatment < 200.0 {
            let Some(Dimension::Literal(size)) = dimension(relief) else {
                panic!("expected the round diameter");
            };
            assert!((size.get() - 3.0).abs() <= EPS);
        } else {
            assert!(matches!(relief, CornerRelief::Square { width: None }));
        }
        assert_eq!(sheet.native_options.len(), 5);
        assert_eq!(
            charged(&result, SolidEdgeLossCode::SheetMetalCornerFieldUnread),
            3
        );
        assert_eq!(charged(&result, SolidEdgeLossCode::FeatureKindUnknown), 0);
    }
}

#[test]
fn a_displaced_square_and_unrepresented_treatments_keep_native_sizes() {
    for treatment in [106, 220, 221, 222, 232, 987] {
        let mut input = slots(f64::from(treatment));
        *input.iter_mut().find(|(at, _)| *at == 364).unwrap() = (364, Slot::Double(0.001));
        let result = decode(&input);
        let sheet = sheet(&result);
        let CornerRelief::Native(name) = relief(sheet) else {
            panic!("expected native relief");
        };
        assert_eq!(
            name.as_str(),
            format!("solidedge:corner_relief:{treatment}")
        );
        assert_native_length(sheet, "corner_relief_size", 3.0);
        assert_native_length(sheet, "corner_square_side", 8.0);
        assert_native_length(sheet, "corner_relief_offset", 1.0);
        assert_eq!(
            charged(&result, SolidEdgeLossCode::SheetMetalCornerUnstated),
            1
        );
        assert_eq!(charged(&result, SolidEdgeLossCode::FeatureKindUnknown), 0);
    }
}

#[test]
fn a_square_with_a_zero_offset_keeps_its_kind_and_a_native_side() {
    let mut input = slots(222.0);
    *input.iter_mut().find(|(at, _)| *at == 364).unwrap() = (364, Slot::Double(0.0));
    let result = decode(&input);
    let sheet = sheet(&result);
    assert!(matches!(
        relief(sheet),
        CornerRelief::Square { width: None }
    ));
    assert_native_length(sheet, "corner_relief_offset", 0.0);
    assert_native_length(sheet, "corner_square_side", 8.0);
    for code in [
        SolidEdgeLossCode::SheetMetalCornerAssumed,
        SolidEdgeLossCode::SheetMetalCornerUnstated,
    ] {
        assert_eq!(charged(&result, code), 1);
    }
    assert_eq!(
        charged(&result, SolidEdgeLossCode::SheetMetalCornerFieldUnread),
        0
    );
}

#[test]
fn square_centring_uses_the_specified_distance_tolerance() {
    for (shift_mm, centred) in [(0.000_000_5, true), (0.000_002, false)] {
        let mut input = slots(222.0);
        let offset_m = 0.008 * std::f64::consts::FRAC_1_SQRT_2 + shift_mm / 1000.0;
        *input.iter_mut().find(|(at, _)| *at == 364).unwrap() = (364, Slot::Double(offset_m));
        let result = decode(&input);
        assert_eq!(
            matches!(relief(sheet(&result)), CornerRelief::Square { .. }),
            centred
        );
        assert_eq!(
            matches!(relief(sheet(&result)), CornerRelief::Native(_)),
            !centred
        );
        assert_eq!(
            charged(&result, SolidEdgeLossCode::SheetMetalCornerAssumed),
            1
        );
    }
}

#[test]
fn size_dimensions_name_their_own_variables_and_follow_edits() {
    for (treatment, after, expected, updated) in [(107.0, 180, 3.0, 4.5), (222.0, 420, 8.0, 12.0)] {
        let result = crate::test_support::decode(kind_document_named(
            "JMCloseCornerAssocFunction",
            &Operand::Proxy(&proxy(), 68),
            &slots(treatment),
            &[(180, "RoundDiameter", 1), (420, "SquareSide", 1)],
        ));
        let mut ir = result.ir().clone();
        let name = if after == 180 {
            "RoundDiameter"
        } else {
            "SquareSide"
        };
        let parameter = ir
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.name.as_ref().is_some_and(|n| n.as_str() == name))
            .unwrap();
        let id = parameter.id.clone();
        assert_eq!(parameter.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
        assert_eq!(
            parameter.owner,
            Some(ParameterOwner::Feature(ir.design.features[0].id.clone()))
        );
        let dim = dimension(relief(sheet(&result))).unwrap().clone();
        assert_eq!(dim, Dimension::Parameter(id.clone()));
        assert!((ir.dimension_value(&dim).unwrap().unwrap().get() - expected).abs() <= EPS);
        let mut editor = cadmpeg_check::edit::Editor::new(&mut ir, &Strictness::default()).unwrap();
        editor
            .set_dimension(
                &id,
                Literal::Number {
                    value: FiniteReal::new(updated).unwrap(),
                    unit: Unit::from(UnitSymbol::Mm),
                },
            )
            .unwrap();
        drop(editor);
        assert!((ir.dimension_value(&dim).unwrap().unwrap().get() - updated).abs() <= EPS);
        assert_eq!(
            charged(&result, SolidEdgeLossCode::ParameterLinkMismatch),
            0
        );
    }
}

#[test]
fn a_variable_with_another_quantity_keeps_the_literal_and_reports_the_mismatch() {
    for (treatment, after, expected) in [(107.0, 180, 3.0), (222.0, 420, 8.0)] {
        let result = crate::test_support::decode(kind_document_named(
            "JMCloseCornerAssocFunction",
            &Operand::Proxy(&proxy(), 68),
            &slots(treatment),
            &[(after, "AngleVariable", 2)],
        ));
        let Some(Dimension::Literal(size)) = dimension(relief(sheet(&result))) else {
            panic!("expected a literal size");
        };
        assert!((size.get() - expected).abs() <= EPS);
        assert_eq!(
            charged(&result, SolidEdgeLossCode::ParameterLinkMismatch),
            1
        );
    }
}
