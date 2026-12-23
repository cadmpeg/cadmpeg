// SPDX-License-Identifier: Apache-2.0
//! Formula transfer tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use cadmpeg_test_support::{wire, EditableDecodeResult};

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::expr::{Expression, Node};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, ValueKind};

use super::super::expression::Operand;
use crate::test_support::test_formula::{
    standard_catpart_with_alternative_formulas, standard_catpart_with_formula_chain,
    standard_catpart_with_formula_relation, standard_catpart_with_named_value,
    standard_catpart_with_typed_formula_inputs,
    standard_catpart_with_typed_formula_inputs_and_object_payload,
    standard_catpart_with_typed_formula_relation, FormulaChainCase,
};
use crate::test_support::test_parameters::{inputs, name, stored, text, Value};
use crate::CatiaCodec;

/// The count that opens the message of the loss `code`.
fn loss_count(decoded: &DecodeResult, code: crate::loss::CatiaLossCode) -> Option<usize> {
    let loss = decoded
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == code.kind())?;
    loss.message.split(' ').next()?.parse().ok()
}

fn withheld_formulas(decoded: &DecodeResult) -> Option<usize> {
    loss_count(
        decoded,
        crate::loss::CatiaLossCode::HistoryFormulasUntransferred,
    )
}

fn unchecked_formulas(decoded: &DecodeResult) -> Option<usize> {
    loss_count(
        decoded,
        crate::loss::CatiaLossCode::HistoryFormulasUnchecked,
    )
}

fn unread_values(decoded: &DecodeResult) -> Option<usize> {
    loss_count(
        decoded,
        crate::loss::CatiaLossCode::HistoryParameterValueUnread,
    )
}

#[test]
fn decode_transfers_a_complete_typed_input_when_the_formula_output_is_unresolved() {
    use cadmpeg_ir::scalar::Length;

    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_formula_relation(0x4f, false)),
            &DecodeOptions::default(),
        )
        .expect("decode formula with unresolved output");
    let [input] = decoded.ir().design.parameters.as_slice() else {
        panic!("independently typed formula input")
    };

    assert_eq!(name(input), "Thickness");
    assert_eq!(input.position, Some(0));
    assert_eq!(text(input), "35[mm]");
    assert_eq!(
        stored(input),
        Some(Value::Length(Length::new(35.0).unwrap()))
    );
    assert!(inputs(input).is_empty());
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::TRANSFERRED_PARAMETER_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_RESOLVED_FORMULA_OUTPUT_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::UNRESOLVED_FORMULA_OUTPUT_COUNT.as_str()
        ),
        1
    );
    assert!(cadmpeg_ir::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .findings
        .is_empty());
}

#[test]
fn formula_input_with_additional_object_payload_remains_unresolved() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(
                standard_catpart_with_typed_formula_inputs_and_object_payload(
                    0x4f,
                    false,
                    &[("#1_", "LENGTH", "Thickness", 35.0)],
                    "LENGTH",
                    Some(33.0),
                    "#1_-2mm",
                    (&[0x81, 0xfe], None),
                ),
            ),
            &DecodeOptions::default(),
        )
        .expect("decode formula input with additional object payload");

    assert_eq!(decoded.ir().design.parameters.len(), 1);
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::TRANSFERRED_FORMULA_DESIGN_RECORD_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::UNRESOLVED_DESIGN_RECORD_COUNT.as_str()
        ),
        4
    );
}

#[test]
fn decode_transfers_a_closed_length_formula_and_its_input() {
    use cadmpeg_ir::scalar::Length;

    let bytes = standard_catpart_with_formula_relation(4, false);
    let native = crate::native::CatiaNative::decode(&bytes);
    let output_entity = &native.entity_records[0]
        .formula_relation()
        .expect("complete formula relation")
        .output_entity
        .reference;
    assert_eq!(output_entity.entity_id(), 4);
    assert!(output_entity.entity().is_some());
    assert_eq!(
        output_entity.class_name().map(str::to_owned),
        native
            .object_graphs
            .iter()
            .flat_map(|graph| &graph.records)
            .find(|record| record.entity_id() == Some(4))
            .and_then(|record| record.class_name().map(str::to_owned))
    );

    let decoded = EditableDecodeResult::from(
        CatiaCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode closed length formula"),
    );
    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("closed formula parameters")
    };

    assert_eq!(name(input), "Thickness");
    assert_eq!(text(input), "35[mm]");
    assert_eq!(
        stored(input),
        Some(Value::Length(Length::new(35.0).unwrap()))
    );
    assert_eq!(input.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert!(inputs(input).is_empty());
    assert_eq!(name(output), "Result");
    assert_eq!(output.position, Some(1));
    assert_eq!(text(output), "$0 - 2[mm]");
    assert_eq!(
        stored(output),
        Some(Value::Length(Length::new(33.0).unwrap()))
    );
    assert_eq!(output.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert_eq!(inputs(output).as_slice(), std::slice::from_ref(&input.id));
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::TRANSFERRED_PARAMETER_COUNT.as_str()
        ),
        2
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::TRANSFERRED_FORMULA_DESIGN_RECORD_COUNT.as_str()
        ),
        4
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_RESOLVED_FORMULA_OUTPUT_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_CLASSIFIED_FORMULA_OUTPUT_ENTITY_COUNT.as_str()
        ),
        usize::from(output_entity.class_name().is_some())
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::UNCLASSIFIED_FORMULA_OUTPUT_ENTITY_COUNT.as_str()
        ),
        usize::from(output_entity.class_name().is_none())
    );
    let expression_classified = native.entity_records[0]
        .formula_relation()
        .expect("complete formula relation")
        .expression_entity
        .reference
        .class_name()
        .is_some();
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_CLASSIFIED_FORMULA_EXPRESSION_ENTITY_COUNT.as_str()
        ),
        usize::from(expression_classified)
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::UNCLASSIFIED_FORMULA_EXPRESSION_ENTITY_COUNT.as_str()
        ),
        usize::from(!expression_classified)
    );
    let dependency_candidate = &native.entity_records[0]
        .formula_relation()
        .expect("complete formula relation")
        .parameter_dependencies[0]
        .candidates[0];
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            (crate::coverage::DECODED_CLASSIFIED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT)
                .as_str()
        ),
        usize::from(dependency_candidate.class_name().is_some())
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::UNCLASSIFIED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT.as_str()
        ),
        usize::from(dependency_candidate.class_name().is_none())
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_REFERENCED_RELATION_EXPRESSION_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_FORMULA_REFERENCED_RELATION_EXPRESSION_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::UNRESOLVED_UNREFERENCED_RELATION_EXPRESSION_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::UNRESOLVED_FORMULA_OUTPUT_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::UNRESOLVED_DESIGN_RECORD_COUNT.as_str()
        ),
        0
    );
    assert!(decoded.report().losses.iter().all(|loss| {
        loss.code.category() != cadmpeg_ir::report::loss::LossCategory::DesignIntent
            || loss.severity != cadmpeg_ir::report::Severity::Blocking
    }));
    assert_eq!(
        decoded.source_fidelity().annotations.exactness()[input.id.as_str()].fields()["definition"],
        cadmpeg_ir::Exactness::Derived
    );
    assert_eq!(
        decoded.source_fidelity().annotations.exactness()[input.id.as_str()].fields()["kind"],
        cadmpeg_ir::Exactness::Derived
    );
    assert_eq!(
        decoded.source_fidelity().annotations.exactness()[output.id.as_str()].fields()["kind"],
        cadmpeg_ir::Exactness::Derived
    );
    assert!(cadmpeg_ir::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .findings
        .is_empty());
}

#[test]
fn a_formula_that_contradicts_its_stored_result_leaves_a_plain_output() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                4,
                false,
                &[("#1_", "LENGTH", "Width", 35.0)],
                "LENGTH",
                Some(34.0),
                "#1_-2mm",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode formula with mismatched stored result");

    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("the input and the output")
    };
    assert_eq!(name(input), "Width");
    assert!(inputs(input).is_empty());
    assert_eq!(name(output), "Result");
    assert_eq!(text(output), "34[mm]");
    assert!(inputs(output).is_empty());
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::TRANSFERRED_FORMULA_DESIGN_RECORD_COUNT.as_str()
        ),
        2
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::UNRESOLVED_DESIGN_RECORD_COUNT.as_str()
        ),
        2
    );
    assert_eq!(withheld_formulas(&decoded), Some(1));
}

#[test]
fn a_slash_after_a_symbol_divides_it() {
    for (output, formula) in [(None, true), (Some(35.0), false), (Some(17.5), true)] {
        let decoded = CatiaCodec
            .decode(
                &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                    4,
                    false,
                    &[("#1_", "LENGTH", "Width", 35.0)],
                    "LENGTH",
                    output,
                    "#1_ /2",
                )),
                &DecodeOptions::default(),
            )
            .expect("decode formula with a slash after its symbol");
        let [_, result] = decoded.ir().design.parameters.as_slice() else {
            panic!("the input and the output")
        };
        assert_eq!(!inputs(result).is_empty(), formula, "{output:?}");
        if formula {
            assert_eq!(text(result), "$0 / 2");
        }
        assert_eq!(
            withheld_formulas(&decoded),
            (!formula).then_some(1),
            "{output:?}"
        );
    }
}

#[test]
fn decode_transfers_a_closed_constant_formula() {
    let decoded = EditableDecodeResult::from(
        CatiaCodec
            .decode(
                &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                    3,
                    false,
                    &[],
                    "LENGTH",
                    Some(12.0),
                    "10mm+2mm",
                )),
                &DecodeOptions::default(),
            )
            .expect("decode constant formula"),
    );

    let [output] = decoded.ir().design.parameters.as_slice() else {
        panic!("constant formula output")
    };
    assert_eq!(name(output), "Result");
    assert_eq!(text(output), "10[mm] + 2[mm]");
    assert!(inputs(output).is_empty());
    assert_eq!(
        stored(output),
        Some(Value::Length(
            cadmpeg_ir::scalar::Length::new(12.0).unwrap()
        ))
    );
    assert!(decoded
        .source_fidelity()
        .annotations
        .exactness()
        .get(output.id.as_str())
        .is_none_or(|annotation| !annotation.fields().contains_key("expression")));
}

#[test]
fn decode_transfers_linear_interpolation_formula() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                6,
                false,
                &[
                    ("#1_", "Real", "Start", 2.0),
                    ("#2_", "Real", "End", 10.0),
                    ("#3_", "Real", "Fraction", 0.25),
                ],
                "Real",
                Some(4.0),
                "LinearInterpolation(#1_,#2_,#3_)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode linear interpolation formula");

    let [start, end, fraction, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("linear interpolation parameters")
    };
    assert_eq!(
        stored(start),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(2.0).unwrap()
        ))
    );
    assert_eq!(
        stored(end),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(10.0).unwrap()
        ))
    );
    assert_eq!(
        stored(fraction),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(0.25).unwrap()
        ))
    );
    assert_eq!(
        stored(output),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(4.0).unwrap()
        ))
    );
    assert_eq!(
        inputs(output).as_slice(),
        vec![start.id.clone(), end.id.clone(), fraction.id.clone()]
    );
}

#[test]
fn decode_transfers_cubic_interpolation_formula() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                6,
                false,
                &[
                    ("#1_", "Real", "Start", 2.0),
                    ("#2_", "Real", "End", 10.0),
                    ("#3_", "Real", "Fraction", 0.25),
                ],
                "Real",
                Some(3.25),
                "CubicInterpolation(#1_,#2_,#3_)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode cubic interpolation formula");

    let [start, end, fraction, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("cubic interpolation parameters")
    };
    assert_eq!(
        stored(start),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(2.0).unwrap()
        ))
    );
    assert_eq!(
        stored(end),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(10.0).unwrap()
        ))
    );
    assert_eq!(
        stored(fraction),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(0.25).unwrap()
        ))
    );
    assert_eq!(
        stored(output),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(3.25).unwrap()
        ))
    );
    assert_eq!(
        inputs(output).as_slice(),
        vec![start.id.clone(), end.id.clone(), fraction.id.clone()]
    );
}

#[test]
fn decode_transfers_dimensioned_linear_interpolation_formula() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                6,
                false,
                &[
                    ("#1_", "LENGTH", "Start", 2.0),
                    ("#2_", "LENGTH", "End", 10.0),
                    ("#3_", "Real", "Fraction", 0.25),
                ],
                "LENGTH",
                Some(4.0),
                "LinearInterpolation(#1_,#2_,#3_)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode dimensioned linear interpolation formula");

    let [start, end, fraction, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("dimensioned linear interpolation parameters")
    };
    assert_eq!(
        stored(start),
        Some(Value::Length(cadmpeg_ir::scalar::Length::new(2.0).unwrap()))
    );
    assert_eq!(
        stored(end),
        Some(Value::Length(
            cadmpeg_ir::scalar::Length::new(10.0).unwrap()
        ))
    );
    assert_eq!(
        stored(fraction),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(0.25).unwrap()
        ))
    );
    assert_eq!(
        stored(output),
        Some(Value::Length(cadmpeg_ir::scalar::Length::new(4.0).unwrap()))
    );
    assert_eq!(
        inputs(output).as_slice(),
        vec![start.id.clone(), end.id.clone(), fraction.id.clone()]
    );
}

#[test]
fn decode_transfers_typed_integer_to_angle_formula() {
    use cadmpeg_ir::scalar::Angle;

    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_relation(
                4,
                false,
                "Integer",
                "ANGLE",
                2.0,
                30.0,
                "#1_*15deg",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode typed formula");
    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("typed formula parameters")
    };

    assert_eq!(text(input), "2");
    assert_eq!(stored(input), Some(Value::Integer(2)));
    assert_eq!(
        stored(output),
        Some(Value::Angle(Angle::new(30.0_f64.to_radians()).unwrap()))
    );
    assert_eq!(inputs(output).as_slice(), std::slice::from_ref(&input.id));
    assert!(cadmpeg_ir::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .findings
        .is_empty());
}

#[test]
fn decode_transfers_dimensionless_real_formula() {
    let decoded = EditableDecodeResult::from(
        CatiaCodec
            .decode(
                &mut Cursor::new(standard_catpart_with_typed_formula_relation(
                    4, false, "Real", "R", 2.5, 1.25, "#1_*0.5",
                )),
                &DecodeOptions::default(),
            )
            .expect("decode real formula"),
    );
    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("real formula parameters")
    };

    assert_eq!(text(input), "2.5");
    assert_eq!(
        stored(input),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(2.5).unwrap()
        ))
    );
    assert_eq!(input.kind, Some(ValueKind::Quantity(Quantity::REAL)));
    assert_eq!(
        stored(output),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(1.25).unwrap()
        ))
    );
    assert_eq!(output.kind, Some(ValueKind::Quantity(Quantity::REAL)));
    assert_eq!(inputs(output).as_slice(), std::slice::from_ref(&input.id));
    for parameter in [input, output] {
        assert_eq!(
            decoded.source_fidelity().annotations.exactness()[parameter.id.as_str()].fields()
                ["kind"],
            cadmpeg_ir::Exactness::Derived
        );
    }
}

#[test]
fn decode_transfers_an_unset_typed_formula_result() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                4,
                false,
                &[("#1_", "LENGTH", "Width", 12.0)],
                "LENGTH",
                None,
                "#1_+1mm",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode unset formula result");
    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("unset formula parameters")
    };

    assert_eq!(stored(output), None);
    assert_eq!(inputs(output).as_slice(), std::slice::from_ref(&input.id));
    assert_eq!(text(output), "$0 + 1[mm]");
    assert_eq!(output.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
}

#[test]
fn decode_transfers_a_typed_boolean_predicate_formula() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                5,
                false,
                &[("#1_", "Real", "X", 5.0), ("#2_", "Real", "Y", 3.0)],
                "Boolean",
                None,
                "(#1_>#2_) and (#1_>=0)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode Boolean predicate formula");
    let [x, y, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("predicate formula parameters")
    };

    assert_eq!(stored(output), None);
    assert_eq!(output.kind, Some(ValueKind::Boolean));
    assert_eq!(text(output), "$0 > $1 and $0 >= 0");
    assert_eq!(inputs(output).as_slice(), [x.id.clone(), y.id.clone()]);
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::TRANSFERRED_FORMULA_DESIGN_RECORD_COUNT.as_str()
        ),
        5
    );
    assert!(cadmpeg_ir::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn one_and_zero_literals_are_the_values_that_their_formulas_use() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                5,
                false,
                &[
                    ("#1_", "LENGTH", "Width", 1.0),
                    ("#2_", "LENGTH", "Offset", 0.0),
                ],
                "LENGTH",
                Some(2.0),
                "#1_+#2_+1mm",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode formula over literals");
    let [width, offset, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("two inputs and the output")
    };
    for (parameter, value) in [(width, 1.0), (offset, 0.0), (output, 2.0)] {
        assert_eq!(
            stored(parameter),
            Some(Value::Length(
                cadmpeg_ir::scalar::Length::new(value).unwrap()
            ))
        );
    }
    assert_eq!(
        inputs(output).as_slice(),
        [width.id.clone(), offset.id.clone()]
    );
    assert_eq!(withheld_formulas(&decoded), None);
}

#[test]
fn a_formula_that_divides_by_zero_does_not_drive_its_output() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                4,
                false,
                &[("#1_", "LENGTH", "Width", 1.0)],
                "LENGTH",
                None,
                "1mm*1mm/(#1_-1mm)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode a formula with a zero divisor");
    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("the input and the output")
    };
    assert_eq!(text(input), "1[mm]");
    assert!(text(output).is_empty());
    assert!(inputs(output).is_empty());
    assert_eq!(withheld_formulas(&decoded), Some(1));
}

#[test]
fn decode_transfers_unset_non_numeric_formula_inputs_without_deriving_the_output() {
    for (parameter_type, kind) in [("Boolean", ValueKind::Boolean), ("String", ValueKind::Text)] {
        let decoded = CatiaCodec
            .decode(
                &mut Cursor::new(
                    standard_catpart_with_typed_formula_inputs_and_object_payload(
                        4,
                        false,
                        &[("#1_", parameter_type, "Value", 1.0)],
                        "Real",
                        Some(1.0),
                        "#1_",
                        (&[0xfe], Some(0)),
                    ),
                ),
                &DecodeOptions::default(),
            )
            .expect("decode unset non-numeric formula input");
        let [input, output] = decoded.ir().design.parameters.as_slice() else {
            panic!("the unset input and the output")
        };

        assert_eq!(name(input), "Value");
        assert_eq!(stored(input), None);
        assert!(text(input).is_empty());
        assert!(inputs(input).is_empty());
        assert_eq!(input.kind, Some(kind));
        assert!(inputs(output).is_empty());
        assert_eq!(withheld_formulas(&decoded), Some(1));
        assert_eq!(unread_values(&decoded), Some(1));
        assert!(cadmpeg_ir::validate::validate_neutral(decoded.ir())
            .expect("validate the neutral model")
            .is_ok());
    }
}

#[test]
fn decode_transfers_an_unset_string_formula_result_without_evaluation() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(
                standard_catpart_with_typed_formula_inputs_and_object_payload(
                    4,
                    false,
                    &[("#1_", "String", "Value", 1.0)],
                    "String",
                    None,
                    "#1_",
                    (&[0xfe], Some(0)),
                ),
            ),
            &DecodeOptions::default(),
        )
        .expect("decode unset String formula result");
    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("unset String formula parameters")
    };

    assert_eq!(stored(input), None);
    assert_eq!(input.kind, Some(ValueKind::Text));
    assert_eq!(stored(output), None);
    assert_eq!(text(output), "$0");
    assert_eq!(inputs(output).as_slice(), std::slice::from_ref(&input.id));
    assert_eq!(output.kind, Some(ValueKind::Text));
    assert!(cadmpeg_ir::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn decode_does_not_treat_numeric_packets_as_non_numeric_formula_values() {
    for parameter_type in ["Boolean", "String"] {
        let decoded = CatiaCodec
            .decode(
                &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                    4,
                    false,
                    &[("#1_", parameter_type, "Value", 1.0)],
                    "Real",
                    Some(1.0),
                    "#1_",
                )),
                &DecodeOptions::default(),
            )
            .expect("decode non-numeric formula input with numeric packet");

        let [input, output] = decoded.ir().design.parameters.as_slice() else {
            panic!("the input and the output")
        };
        assert_eq!(stored(input), None);
        assert!(inputs(output).is_empty());
        assert_eq!(unread_values(&decoded), Some(1));
    }
}

#[test]
fn decode_rejects_nonintegral_integer_formula_input() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_relation(
                4, false, "Integer", "I", 3.5, 4.0, "#1_-2mm",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode invalid integer formula");

    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("the input and the output")
    };
    assert_eq!(stored(input), None);
    assert!(inputs(output).is_empty());
    assert_eq!(unread_values(&decoded), Some(1));
}

#[test]
fn decode_deduplicates_repeated_single_input_formula_symbols() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_relation(
                4, false, "ANGLE", "ANGLE", 15.0, 30.0, "#1_+#1_",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode repeated formula input");
    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("repeated formula input parameters")
    };

    assert_eq!(
        stored(input),
        Some(Value::Angle(
            cadmpeg_ir::scalar::Angle::new(15.0_f64.to_radians()).unwrap()
        ))
    );
    assert_eq!(inputs(output).as_slice(), std::slice::from_ref(&input.id));
}

#[test]
fn decode_transfers_ordered_multi_input_formula_dependencies() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                5,
                false,
                &[
                    ("#1_", "Real", "Width", 12.0),
                    ("#2_", "Integer", "Count", 3.0),
                ],
                "Real",
                Some(15.0),
                "#1_+#2_",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode multi-input formula");
    let [width, count, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("multi-input formula parameters")
    };

    assert_eq!(
        stored(width),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(12.0).unwrap()
        ))
    );
    assert_eq!(
        [width.position, count.position, output.position],
        [Some(0), Some(1), Some(2)]
    );
    assert_eq!(stored(count), Some(Value::Integer(3)));
    assert_eq!(
        inputs(output).as_slice(),
        [width.id.clone(), count.id.clone()].as_slice()
    );
    assert_eq!(
        stored(output),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(15.0).unwrap()
        ))
    );
    assert!(cadmpeg_ir::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .findings
        .is_empty());
}

#[test]
fn decode_transfers_a_closed_formula_with_bare_symbols() {
    use cadmpeg_ir::scalar::Length;

    let bytes = standard_catpart_with_typed_formula_inputs(
        4,
        false,
        &[("#1_", "LENGTH", "Thickness", 35.0)],
        "LENGTH",
        Some(33.0),
        "#1_-2mm",
    );
    let decoded = CatiaCodec
        .decode(&mut Cursor::new(bytes.clone()), &DecodeOptions::default())
        .expect("decode bare-symbol formula");
    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("closed bare-symbol formula parameters")
    };

    assert_eq!(
        stored(input),
        Some(Value::Length(Length::new(35.0).unwrap()))
    );
    assert_eq!(text(output), "$0 - 2[mm]");
    assert_eq!(
        stored(output),
        Some(Value::Length(Length::new(33.0).unwrap()))
    );
    assert_eq!(inputs(output).as_slice(), std::slice::from_ref(&input.id));

    let native = crate::native::CatiaNative::decode(&bytes);
    let excluded = crate::test_support::with_service_context(|ctx| {
        crate::formula::transfer_parameters(
            ctx,
            &crate::native::named_records::NamedRecords::new(&bytes, &native),
            &native,
            &crate::decode::ModelingGraphScope::Unresolved,
            None,
        )
    })
    .expect("valid exactness fields");
    assert!(excluded.parameters.is_empty());
    assert!(excluded.consumed_object_records.is_empty());
}

#[test]
fn formula_parameter_entity_limit_refuses_before_model_extend() {
    let bytes = standard_catpart_with_typed_formula_inputs(
        4,
        false,
        &[("#1_", "LENGTH", "Thickness", 35.0)],
        "LENGTH",
        Some(33.0),
        "#1_-2mm",
    );
    let native = crate::native::CatiaNative::decode(&bytes);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_entities = 1;
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy)
        .expect("formula input fits service input limit");
    let Err(error) = crate::formula::transfer_parameters(
        &ctx,
        &crate::native::named_records::NamedRecords::new(&bytes, &native),
        &native,
        &crate::decode::ModelingGraphScope::Unscoped,
        None,
    ) else {
        panic!("two parameters exceed one entity");
    };
    assert!(
        matches!(error, cadmpeg_core::CodecError::ResourceLimit(limit)
        if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities
            && limit.operation == "admit CATIA formula candidate")
    );
}

#[test]
fn formula_candidate_entity_limit_refuses_before_first_candidate() {
    let bytes = standard_catpart_with_typed_formula_inputs(
        4,
        false,
        &[("#1_", "LENGTH", "Thickness", 35.0)],
        "LENGTH",
        Some(33.0),
        "#1_-2mm",
    );
    let native = crate::native::CatiaNative::decode(&bytes);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_entities = 0;
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy)
        .expect("formula input fits service input limit");
    let Err(cadmpeg_core::CodecError::ResourceLimit(limit)) = crate::formula::transfer_parameters(
        &ctx,
        &crate::native::named_records::NamedRecords::new(&bytes, &native),
        &native,
        &crate::decode::ModelingGraphScope::Unscoped,
        None,
    ) else {
        panic!("first candidate must exceed the zero entity limit");
    };
    assert_eq!(
        limit.dimension,
        cadmpeg_core::decode::ResourceDimension::Entities
    );
    assert_eq!(limit.used, 0);
    assert_eq!(limit.operation, "admit CATIA formula candidate");
}

#[test]
fn decode_transfers_each_supported_formula_input_independently() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                6,
                false,
                &[
                    ("#1_", "LENGTH", "Width", 12.0),
                    ("#2_", "String", "Label", 0.25),
                    ("#3_", "Real", "Depth", 6.5),
                ],
                "Real",
                Some(3.0),
                "#1_+#2_+#3_",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode incomplete multi-input formula");

    let [width, label, depth, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("three inputs and the output")
    };
    assert_eq!(name(width), "Width");
    assert_eq!(
        stored(width),
        Some(Value::Length(
            cadmpeg_ir::scalar::Length::new(12.0).unwrap()
        ))
    );
    assert!(inputs(width).is_empty());
    assert_eq!(name(label), "Label");
    assert_eq!(stored(label), None);
    assert_eq!(name(depth), "Depth");
    assert_eq!(
        stored(depth),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(6.5).unwrap()
        ))
    );
    assert!(inputs(depth).is_empty());
    assert!(inputs(output).is_empty());
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::TRANSFERRED_FORMULA_DESIGN_RECORD_COUNT.as_str()
        ),
        4
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::UNRESOLVED_DESIGN_RECORD_COUNT.as_str()
        ),
        2
    );
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code.category() == cadmpeg_ir::report::loss::LossCategory::DesignIntent
            && loss.severity == cadmpeg_ir::report::Severity::Blocking
            && loss.message.contains("2 modeling-scope field record(s)")
    }));
}

#[test]
fn decode_transfers_a_chained_formula_definition_once() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_formula_chain(
                FormulaChainCase::Linear,
            )),
            &DecodeOptions::default(),
        )
        .expect("decode formula chain");
    let [input, intermediate, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("formula chain parameters")
    };

    assert_eq!(text(intermediate), "$0 + 1[mm]");
    assert_eq!(
        inputs(intermediate).as_slice(),
        std::slice::from_ref(&input.id)
    );
    assert_eq!(text(output), "$0 + 1[mm]");
    assert_eq!(
        inputs(output).as_slice(),
        std::slice::from_ref(&intermediate.id)
    );
    assert!(cadmpeg_ir::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .findings
        .is_empty());
}

#[test]
fn an_output_of_two_formulas_keeps_only_its_stored_value() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_formula_chain(
                FormulaChainCase::DuplicateTerminal,
            )),
            &DecodeOptions::default(),
        )
        .expect("decode duplicate formula output");

    let [input, intermediate] = decoded.ir().design.parameters.as_slice() else {
        panic!("the input and the output")
    };
    assert_eq!(name(input), "Input");
    assert_eq!(name(intermediate), "Intermediate");
    assert_eq!(text(intermediate), "2[mm]");
    for parameter in [input, intermediate] {
        assert!(inputs(parameter).is_empty());
    }
    assert_eq!(withheld_formulas(&decoded), Some(2));
}

#[test]
fn decode_retains_a_typed_input_with_ambiguous_formula_definitions() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_formula_chain(
                FormulaChainCase::DuplicateIntermediate,
            )),
            &DecodeOptions::default(),
        )
        .expect("decode ambiguous intermediate formula output");
    let [input, intermediate, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("scalar fallback and downstream formula parameters")
    };

    assert_eq!(name(input), "Input");
    assert_eq!(name(intermediate), "Intermediate");
    assert_eq!(text(intermediate), "2[mm]");
    assert_eq!(
        stored(intermediate),
        Some(Value::Length(cadmpeg_ir::scalar::Length::new(2.0).unwrap()))
    );
    assert!(inputs(intermediate).is_empty());
    assert_eq!(text(output), "$0 + 1[mm]");
    assert_eq!(
        inputs(output).as_slice(),
        std::slice::from_ref(&intermediate.id)
    );
    assert!(cadmpeg_ir::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .findings
        .is_empty());
}

#[test]
fn decode_rejects_an_incompatible_downstream_formula_without_erasing_its_input() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_formula_chain(
                FormulaChainCase::IncompatibleDownstream,
            )),
            &DecodeOptions::default(),
        )
        .expect("decode incompatible downstream formula");
    let [input, intermediate, last] = decoded.ir().design.parameters.as_slice() else {
        panic!("the three parameters")
    };

    assert_eq!(name(input), "Input");
    assert_eq!(name(intermediate), "Intermediate");
    assert_eq!(text(intermediate), "$0 + 1[mm]");
    assert_eq!(
        inputs(intermediate).as_slice(),
        std::slice::from_ref(&input.id)
    );
    assert_eq!(text(last), "3");
    assert!(inputs(last).is_empty());
    assert!(cadmpeg_ir::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .findings
        .is_empty());
}

#[test]
fn the_outputs_of_a_formula_cycle_keep_their_stored_values() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_formula_chain(
                FormulaChainCase::Cyclic,
            )),
            &DecodeOptions::default(),
        )
        .expect("decode cyclic formula component");

    let [intermediate, last] = decoded.ir().design.parameters.as_slice() else {
        panic!("the two parameters of the cycle")
    };
    for parameter in [intermediate, last] {
        assert_eq!(text(parameter), "3[mm]");
        assert!(inputs(parameter).is_empty());
    }
    assert_eq!(withheld_formulas(&decoded), Some(2));
}

#[test]
fn decode_rejects_a_formula_exceeding_the_expression_depth_limit() {
    let boundary_expression = format!("{}#1_", "+".repeat(128));
    let boundary = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_relation(
                4,
                false,
                "LENGTH",
                "LENGTH",
                12.0,
                12.0,
                &boundary_expression,
            )),
            &DecodeOptions::default(),
        )
        .expect("decode formula at depth limit");
    assert_eq!(boundary.ir().design.parameters.len(), 2);

    let expression = format!("{}#1_", "+".repeat(129));
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_relation(
                4,
                false,
                "LENGTH",
                "LENGTH",
                12.0,
                12.0,
                &expression,
            )),
            &DecodeOptions::default(),
        )
        .expect("decode depth-limited formula");

    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("the input and the output")
    };
    assert_eq!(name(input), "Thickness");
    assert!(inputs(input).is_empty());
    assert!(inputs(output).is_empty());
}

#[test]
fn decode_transfers_the_listed_input_of_a_formula_beside_an_equal_parameter() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_formula_relation(5, true)),
            &DecodeOptions::default(),
        )
        .expect("decode formula beside an equal parameter");

    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("the listed input and the output")
    };
    assert_eq!(name(input), "Thickness");
    assert_eq!(text(output), "$0 - 2[mm]");
    assert_eq!(inputs(output).as_slice(), std::slice::from_ref(&input.id));
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_FORMULA_PARAMETER_DEPENDENCY_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_RESOLVED_FORMULA_PARAMETER_DEPENDENCY_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::UNRESOLVED_FORMULA_PARAMETER_DEPENDENCY_COUNT.as_str()
        ),
        0
    );
}

#[test]
fn named_parameter_candidate_carries_source_name_and_entity_ref() {
    let bytes = standard_catpart_with_named_value("ANGLE", "Slope", Some(90.0));
    let native = crate::native::CatiaNative::decode(&bytes);
    let [entity] = native.entity_records.as_slice() else {
        panic!("one named value")
    };
    let mut candidates = super::super::Candidates::default();
    let mut operand = |declared| {
        crate::test_support::with_service_context(|ctx| {
            candidates.operand(ctx, entity, &native.catalogs[0], declared)
        })
        .expect("read the operand")
    };

    for declared in [None, Some("ANGLE"), Some("Curve")] {
        assert!(
            matches!(
                operand(declared),
                Some(Operand::Parameter(_, ValueKind::Quantity(Quantity::ANGLE)))
            ),
            "{declared:?}"
        );
    }
    assert!(operand(Some("LENGTH")).is_none());
    let admitted = candidates.0.into_values().collect::<Vec<_>>();
    let [admitted] = admitted.as_slice() else {
        panic!("one candidate for one record")
    };
    assert_eq!(admitted.parameter.name, "Slope");
    assert_eq!(
        admitted.parameter.value,
        Some(ParameterValue::Number(
            cadmpeg_ir::scalar::FiniteReal::new(std::f64::consts::FRAC_PI_2).unwrap()
        ))
    );
    assert_eq!(
        admitted.parameter.native_ref.as_deref(),
        Some(entity.id.as_str())
    );
}

#[test]
fn formula_output_expression_charges_its_retained_text() {
    let expression = "#1_-2mm";
    let bytes = standard_catpart_with_typed_formula_inputs(
        4,
        false,
        &[("#1_", "LENGTH", "Thickness", 35.0)],
        "LENGTH",
        Some(33.0),
        expression,
    );
    let native = crate::native::CatiaNative::decode(&bytes);
    let transfer = |limit: u64| {
        crate::test_support::with_retained_limit(limit, |ctx| {
            crate::formula::transfer_parameters(
                ctx,
                &crate::native::named_records::NamedRecords::new(&bytes, &native),
                &native,
                &crate::decode::ModelingGraphScope::Unscoped,
                None,
            )
        })
    };
    let signature = "(#1_ : #In LENGTH) : LENGTH";
    let length = u64::try_from(expression.len() + signature.len()).unwrap();

    let fits = transfer(length).expect("the output expression fits its retained text");
    assert!(fits.parameters.iter().any(|parameter| matches!(
        &parameter.definition,
        ParameterDefinition::Expression(Expression::Neutral(tree))
            if matches!(tree.0, Node::Sum { .. })
    )));
    let Err(cadmpeg_core::CodecError::ResourceLimit(limit)) = transfer(length - 1) else {
        panic!("the output expression exceeds the retained limit");
    };
    assert_eq!(
        limit.dimension,
        cadmpeg_core::decode::ResourceDimension::RetainedBytes
    );
    assert_eq!(limit.operation, "retain CATIA formula output expression");
}

#[test]
fn relations_that_apply_one_expression_to_equal_inputs_share_its_reading() {
    let native =
        crate::native::CatiaNative::decode(&standard_catpart_with_formula_relation(4, false));
    let [relation, expression, ..] = native.entity_records.as_slice() else {
        panic!("a relation and its expression")
    };
    let relation = relation.formula_relation().expect("the formula relation");
    let mut other = relation.clone();
    other.parameter_dependencies.clear();
    let calls = std::cell::Cell::new(0_usize);
    let mut readings = super::super::Readings::default();
    for (relation, expected) in [(relation, 1), (relation, 1), (&other, 2), (relation, 2)] {
        readings.of(expression, relation, || {
            calls.set(calls.get() + 1);
            None
        });
        assert_eq!(calls.get(), expected);
    }
}

#[test]
fn only_an_active_formula_drives_its_output() {
    for (active, formula, inactive, withheld) in [
        ([true, false], Some("$0 + 1[mm]"), Some(1), None),
        ([false, true], None, Some(1), Some(1)),
        ([false, false], None, Some(2), None),
        ([true, true], None, None, Some(2)),
    ] {
        let decoded = CatiaCodec
            .decode(
                &mut Cursor::new(standard_catpart_with_alternative_formulas(active)),
                &DecodeOptions::default(),
            )
            .expect("decode two formulas of one output");
        let [input, output] = decoded.ir().design.parameters.as_slice() else {
            panic!("the input and the output")
        };
        assert_eq!(text(input), "1[mm]");
        assert_eq!(text(output), formula.unwrap_or("2[mm]"), "{active:?}");
        assert_eq!(
            stored(output),
            Some(Value::Length(cadmpeg_ir::scalar::Length::new(2.0).unwrap()))
        );
        assert_eq!(
            loss_count(
                &decoded,
                crate::loss::CatiaLossCode::HistoryFormulasInactive
            ),
            inactive,
            "{active:?}"
        );
        assert_eq!(withheld_formulas(&decoded), withheld, "{active:?}");
    }
}

#[test]
fn a_formula_of_measured_geometry_transfers_its_text_unchecked() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                5,
                false,
                &[
                    ("#1_", "Curve", "Edge", 1.0),
                    ("#2_", "Real", "Factor", 2.5),
                ],
                "LENGTH",
                Some(20.0),
                "length(#1_)*#2_",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode a formula of geometry");
    let [factor, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("the real input and the output")
    };
    assert_eq!(text(output), "length(#1_)*$0");
    assert_eq!(inputs(output).as_slice(), std::slice::from_ref(&factor.id));
    assert_eq!(
        stored(output),
        Some(Value::Length(
            cadmpeg_ir::scalar::Length::new(20.0).unwrap()
        ))
    );
    assert_eq!(withheld_formulas(&decoded), None);
    assert_eq!(unchecked_formulas(&decoded), Some(1));
    assert!(cadmpeg_ir::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn a_stored_result_beside_an_input_without_a_value_is_unchecked() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(
                standard_catpart_with_typed_formula_inputs_and_object_payload(
                    4,
                    false,
                    &[("#1_", "LENGTH", "Width", 12.0)],
                    "LENGTH",
                    Some(13.0),
                    "#1_+1mm",
                    (&[0xfe], Some(0)),
                ),
            ),
            &DecodeOptions::default(),
        )
        .expect("decode a formula of an unset input");
    let [_, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("the input and the output")
    };
    assert_eq!(text(output), "$0 + 1[mm]");
    assert_eq!(unchecked_formulas(&decoded), Some(1));
}

#[test]
fn a_mass_formula_uses_units_of_the_metre_and_the_kilogram() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                5,
                false,
                &[
                    ("#1_", "VOLUME", "Volume", 0.002),
                    ("#2_", "DENSITY", "Density", 2500.0),
                ],
                "MASS",
                Some(5.0),
                "#1_*#2_",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode a mass formula");
    let [volume, density, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("the volume, the density, and the mass")
    };
    assert_eq!(text(volume), "0.002[m^3]");
    assert_eq!(text(density), "2500[kg/m^3]");
    assert_eq!(text(output), "$0 * $1");
    assert_eq!(
        loss_count(
            &decoded,
            crate::loss::CatiaLossCode::HistoryParameterUnitAssumed
        ),
        Some(3)
    );
}

#[test]
fn reference_tokens_counts_dropped_parameter_references() {
    use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
    use cadmpeg_ir::design::ids::ParameterId;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    use std::collections::HashMap;

    let id = ParameterId::mint("catia:test:id#p1".to_owned()).expect("id");
    let operand = Operand::Parameter(
        ParameterRef {
            target: RefTarget::Parameter(id),
            through: None,
        },
        ValueKind::Quantity(Quantity::LENGTH),
    );
    let symbols = HashMap::from([("#1_", &operand)]);
    let (_, dropped) = super::super::reference_tokens(
        "#1_ + #1_",
        &[(0, "#1_".to_owned()), (2, "#1_".to_owned())],
        &symbols,
    );
    assert_eq!(dropped, 1);
    let (_, dropped_oob) =
        super::super::reference_tokens("#1_", &[(99, "#1_".to_owned())], &symbols);
    assert_eq!(dropped_oob, 1);
    let (_, dropped_ok) =
        super::super::reference_tokens("#1_ + 1", &[(0, "#1_".to_owned())], &symbols);
    assert_eq!(dropped_ok, 0);
}

#[test]
fn a_legacy_typed_value_without_an_identity_is_charged_as_unresolved() {
    let mut run = crate::test_support::test_legacy_run::Run::new(&[]);
    run.identity(1).value_head("LENGTH", 10);
    run.identity(2)
        .text("name", "Width")
        .real_value("LENGTH", 12.5);
    let mut native = crate::native::CatiaNative::decode(&run.closed());
    native.legacy_entity_runs[0].identities.clear();
    let named = crate::native::named_records::NamedRecords::new(&[], &native);
    let transfer = crate::test_support::with_service_context(|ctx| {
        super::super::transfer_parameters(
            ctx,
            &named,
            &native,
            &crate::decode::ModelingGraphScope::Unscoped,
            None,
        )
    })
    .expect("transfer parameters");
    assert!(transfer.parameters.is_empty());
    assert_eq!(transfer.legacy.unnamed, 1);
}
