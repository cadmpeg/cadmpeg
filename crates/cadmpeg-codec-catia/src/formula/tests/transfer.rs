// SPDX-License-Identifier: Apache-2.0
//! Formula transfer tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use cadmpeg_test_support::EditableDecodeResult;

use cadmpeg_ir::design::expr::{Expression, Node};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, ValueKind};

use super::{
    assert_stored, coverage, decode, decode_formula, loss_count, unchecked_formulas, unread_values,
    withheld_formulas,
};
use crate::coverage::{
    DECODED_CLASSIFIED_FORMULA_EXPRESSION_ENTITY_COUNT,
    DECODED_CLASSIFIED_FORMULA_OUTPUT_ENTITY_COUNT,
    DECODED_CLASSIFIED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT,
    DECODED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT,
    DECODED_FORMULA_PARAMETER_DEPENDENCY_COUNT,
    DECODED_FORMULA_REFERENCED_RELATION_EXPRESSION_COUNT,
    DECODED_REFERENCED_RELATION_EXPRESSION_COUNT, DECODED_RESOLVED_FORMULA_OUTPUT_COUNT,
    DECODED_RESOLVED_FORMULA_PARAMETER_DEPENDENCY_COUNT, TRANSFERRED_FORMULA_DESIGN_RECORD_COUNT,
    TRANSFERRED_PARAMETER_COUNT, UNCLASSIFIED_FORMULA_EXPRESSION_ENTITY_COUNT,
    UNCLASSIFIED_FORMULA_OUTPUT_ENTITY_COUNT,
    UNCLASSIFIED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT, UNRESOLVED_DESIGN_RECORD_COUNT,
    UNRESOLVED_FORMULA_OUTPUT_COUNT, UNRESOLVED_FORMULA_PARAMETER_DEPENDENCY_COUNT,
    UNRESOLVED_UNREFERENCED_RELATION_EXPRESSION_COUNT,
};
use crate::formula::expression::Operand;
use crate::test_support::test_formula::{
    standard_catpart_with_alternative_formulas, standard_catpart_with_formula_chain,
    standard_catpart_with_formula_relation, standard_catpart_with_named_value,
    standard_catpart_with_typed_formula_inputs,
    standard_catpart_with_typed_formula_inputs_and_object_payload, FormulaChainCase,
};
use crate::test_support::test_parameters::{inputs, name, stored, text, Value};

#[test]
fn decode_transfers_a_complete_typed_input_when_the_formula_output_is_unresolved() {
    use cadmpeg_ir::scalar::Length;

    let decoded = decode(standard_catpart_with_formula_relation(0x4f, false));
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
    for (counter, expected) in [
        (TRANSFERRED_PARAMETER_COUNT, 1),
        (DECODED_RESOLVED_FORMULA_OUTPUT_COUNT, 0),
        (UNRESOLVED_FORMULA_OUTPUT_COUNT, 1),
    ] {
        assert_eq!(
            coverage(decoded.report(), counter),
            expected,
            "{}",
            counter.as_str()
        );
    }
    assert!(cadmpeg_ir::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .findings
        .is_empty());
}

#[test]
fn formula_input_with_additional_object_payload_remains_unresolved() {
    let decoded = decode(
        standard_catpart_with_typed_formula_inputs_and_object_payload(
            0x4f,
            false,
            &[("#1_", "LENGTH", "Thickness", 35.0)],
            "LENGTH",
            Some(33.0),
            "#1_-2mm",
            (&[0x81, 0xfe], None),
        ),
    );

    assert_eq!(decoded.ir().design.parameters.len(), 1);
    assert_eq!(
        coverage(
            decoded.report(),
            crate::coverage::TRANSFERRED_FORMULA_DESIGN_RECORD_COUNT
        ),
        0
    );
    assert_eq!(
        coverage(
            decoded.report(),
            crate::coverage::UNRESOLVED_DESIGN_RECORD_COUNT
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

    let decoded = EditableDecodeResult::from(decode(bytes));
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
    let expression_classified = native.entity_records[0]
        .formula_relation()
        .expect("complete formula relation")
        .expression_entity
        .reference
        .class_name()
        .is_some();
    let dependency_candidate = &native.entity_records[0]
        .formula_relation()
        .expect("complete formula relation")
        .parameter_dependencies[0]
        .candidates[0];
    for (counter, expected) in [
        (TRANSFERRED_PARAMETER_COUNT, 2),
        (TRANSFERRED_FORMULA_DESIGN_RECORD_COUNT, 4),
        (DECODED_RESOLVED_FORMULA_OUTPUT_COUNT, 1),
        (
            DECODED_CLASSIFIED_FORMULA_OUTPUT_ENTITY_COUNT,
            usize::from(output_entity.class_name().is_some()),
        ),
        (
            UNCLASSIFIED_FORMULA_OUTPUT_ENTITY_COUNT,
            usize::from(output_entity.class_name().is_none()),
        ),
        (
            DECODED_CLASSIFIED_FORMULA_EXPRESSION_ENTITY_COUNT,
            usize::from(expression_classified),
        ),
        (
            UNCLASSIFIED_FORMULA_EXPRESSION_ENTITY_COUNT,
            usize::from(!expression_classified),
        ),
        (DECODED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT, 1),
        (
            DECODED_CLASSIFIED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT,
            usize::from(dependency_candidate.class_name().is_some()),
        ),
        (
            UNCLASSIFIED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT,
            usize::from(dependency_candidate.class_name().is_none()),
        ),
        (DECODED_REFERENCED_RELATION_EXPRESSION_COUNT, 1),
        (DECODED_FORMULA_REFERENCED_RELATION_EXPRESSION_COUNT, 1),
        (UNRESOLVED_UNREFERENCED_RELATION_EXPRESSION_COUNT, 0),
        (UNRESOLVED_FORMULA_OUTPUT_COUNT, 0),
        (UNRESOLVED_DESIGN_RECORD_COUNT, 0),
    ] {
        assert_eq!(
            coverage(decoded.report(), counter),
            expected,
            "{}",
            counter.as_str()
        );
    }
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
    let decoded = decode_formula(
        &[("#1_", "LENGTH", "Width", 35.0)],
        "LENGTH",
        Some(34.0),
        "#1_-2mm",
    );

    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("the input and the output")
    };
    assert_eq!(name(input), "Width");
    assert!(inputs(input).is_empty());
    assert_eq!(name(output), "Result");
    assert_eq!(text(output), "34[mm]");
    assert!(inputs(output).is_empty());
    assert_eq!(
        coverage(
            decoded.report(),
            crate::coverage::TRANSFERRED_FORMULA_DESIGN_RECORD_COUNT
        ),
        2
    );
    assert_eq!(
        coverage(
            decoded.report(),
            crate::coverage::UNRESOLVED_DESIGN_RECORD_COUNT
        ),
        2
    );
    assert_eq!(withheld_formulas(&decoded), Some(1));
}

#[test]
fn a_slash_after_a_symbol_divides_it() {
    for (output, formula) in [(None, true), (Some(35.0), false), (Some(17.5), true)] {
        let decoded = decode_formula(
            &[("#1_", "LENGTH", "Width", 35.0)],
            "LENGTH",
            output,
            "#1_ /2",
        );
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
    let decoded = EditableDecodeResult::from(decode_formula(&[], "LENGTH", Some(12.0), "10mm+2mm"));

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
fn decode_transfers_typed_integer_to_angle_formula() {
    use cadmpeg_ir::scalar::Angle;

    let decoded = decode_formula(
        &[("#1_", "Integer", "Thickness", 2.0)],
        "ANGLE",
        Some(30.0),
        "#1_*15deg",
    );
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
    let decoded = EditableDecodeResult::from(decode_formula(
        &[("#1_", "Real", "Thickness", 2.5)],
        "R",
        Some(1.25),
        "#1_*0.5",
    ));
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
    let decoded = decode_formula(
        &[("#1_", "LENGTH", "Width", 12.0)],
        "LENGTH",
        None,
        "#1_+1mm",
    );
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
    let decoded = decode_formula(
        &[("#1_", "Real", "X", 5.0), ("#2_", "Real", "Y", 3.0)],
        "Boolean",
        None,
        "(#1_>#2_) and (#1_>=0)",
    );
    let [x, y, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("predicate formula parameters")
    };

    assert_eq!(stored(output), None);
    assert_eq!(output.kind, Some(ValueKind::Boolean));
    assert_eq!(text(output), "$0 > $1 and $0 >= 0");
    assert_eq!(inputs(output).as_slice(), [x.id.clone(), y.id.clone()]);
    assert_eq!(
        coverage(
            decoded.report(),
            crate::coverage::TRANSFERRED_FORMULA_DESIGN_RECORD_COUNT
        ),
        5
    );
    assert!(cadmpeg_ir::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn a_formula_that_divides_by_zero_does_not_drive_its_output() {
    let decoded = decode_formula(
        &[("#1_", "LENGTH", "Width", 1.0)],
        "LENGTH",
        None,
        "1mm*1mm/(#1_-1mm)",
    );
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
        let decoded = decode(
            standard_catpart_with_typed_formula_inputs_and_object_payload(
                4,
                false,
                &[("#1_", parameter_type, "Value", 1.0)],
                "Real",
                Some(1.0),
                "#1_",
                (&[0xfe], Some(0)),
            ),
        );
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
    let decoded = decode(
        standard_catpart_with_typed_formula_inputs_and_object_payload(
            4,
            false,
            &[("#1_", "String", "Value", 1.0)],
            "String",
            None,
            "#1_",
            (&[0xfe], Some(0)),
        ),
    );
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
        let decoded = decode_formula(
            &[("#1_", parameter_type, "Value", 1.0)],
            "Real",
            Some(1.0),
            "#1_",
        );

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
    let decoded = decode_formula(
        &[("#1_", "Integer", "Thickness", 3.5)],
        "I",
        Some(4.0),
        "#1_-2mm",
    );

    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("the input and the output")
    };
    assert_eq!(stored(input), None);
    assert!(inputs(output).is_empty());
    assert_eq!(unread_values(&decoded), Some(1));
}

#[test]
fn decode_deduplicates_repeated_single_input_formula_symbols() {
    let decoded = decode_formula(
        &[("#1_", "ANGLE", "Thickness", 15.0)],
        "ANGLE",
        Some(30.0),
        "#1_+#1_",
    );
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
    let decoded = decode_formula(
        &[
            ("#1_", "Real", "Width", 12.0),
            ("#2_", "Integer", "Count", 3.0),
        ],
        "Real",
        Some(15.0),
        "#1_+#2_",
    );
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
    let decoded = decode(bytes.clone());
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

    let excluded = crate::test_support::with_service_context(|ctx| {
        transfer(ctx, &bytes, &crate::decode::ModelingGraphScope::Unresolved)
    })
    .expect("valid exactness fields");
    assert!(excluded.parameters.is_empty());
    assert!(excluded.consumed_object_records.is_empty());
}

/// Transfers the parameters of `bytes` in the scope `scope`.
fn transfer(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    scope: &crate::decode::ModelingGraphScope,
) -> Result<crate::formula::FormulaTransfer, cadmpeg_core::CodecError> {
    let native = crate::native::CatiaNative::decode(bytes);
    crate::formula::transfer_parameters(
        ctx,
        &crate::native::named_records::NamedRecords::new(bytes, &native),
        &native,
        scope,
        None,
    )
}

/// The formula `#1_-2mm` over the length `Thickness`.
fn thickness_formula() -> Vec<u8> {
    standard_catpart_with_typed_formula_inputs(
        4,
        false,
        &[("#1_", "LENGTH", "Thickness", 35.0)],
        "LENGTH",
        Some(33.0),
        "#1_-2mm",
    )
}

/// The resource limit that the transfer of the formula meets at
/// `max_entities`.
fn entity_refusal(max_entities: u64) -> cadmpeg_core::decode::ResourceLimit {
    let bytes = thickness_formula();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_entities = max_entities;
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy)
        .expect("formula input fits service input limit");
    let Err(cadmpeg_core::CodecError::ResourceLimit(limit)) =
        transfer(&ctx, &bytes, &crate::decode::ModelingGraphScope::Unscoped)
    else {
        panic!("the formula must exceed {max_entities} entities");
    };
    assert_eq!(
        limit.dimension,
        cadmpeg_core::decode::ResourceDimension::Entities
    );
    assert_eq!(limit.operation, "admit CATIA formula candidate");
    limit
}

#[test]
fn formula_parameter_entity_limit_refuses_before_model_extend() {
    entity_refusal(1);
}

#[test]
fn formula_candidate_entity_limit_refuses_before_first_candidate() {
    assert_eq!(entity_refusal(0).used, 0);
}

#[test]
fn decode_transfers_each_supported_formula_input_independently() {
    let decoded = decode_formula(
        &[
            ("#1_", "LENGTH", "Width", 12.0),
            ("#2_", "String", "Label", 0.25),
            ("#3_", "Real", "Depth", 6.5),
        ],
        "Real",
        Some(3.0),
        "#1_+#2_+#3_",
    );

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
        coverage(
            decoded.report(),
            crate::coverage::TRANSFERRED_FORMULA_DESIGN_RECORD_COUNT
        ),
        4
    );
    assert_eq!(
        coverage(
            decoded.report(),
            crate::coverage::UNRESOLVED_DESIGN_RECORD_COUNT
        ),
        2
    );
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code.category() == cadmpeg_ir::report::loss::LossCategory::DesignIntent
            && loss.severity == cadmpeg_ir::report::Severity::Blocking
            && loss.message.contains("2 modeling-scope field record(s)")
    }));
}

/// A parameter of a formula chain: its name, its text, its stored value, and
/// the positions of the parameters it reads.
type Link = (&'static str, &'static str, f64, &'static [usize]);

#[test]
fn a_formula_chain_transfers_each_formula_that_evaluates() {
    const INPUT: Link = ("Input", "1[mm]", 1.0, &[]);
    let cases: &[(&str, FormulaChainCase, &[Link], Option<usize>)] = &[
        (
            "decode_transfers_a_chained_formula_definition_once",
            FormulaChainCase::Linear,
            &[
                INPUT,
                ("Intermediate", "$0 + 1[mm]", 2.0, &[0]),
                ("Final", "$0 + 1[mm]", 3.0, &[1]),
            ],
            None,
        ),
        (
            "an_output_of_two_formulas_keeps_only_its_stored_value",
            FormulaChainCase::DuplicateTerminal,
            &[INPUT, ("Intermediate", "2[mm]", 2.0, &[])],
            Some(2),
        ),
        (
            "decode_retains_a_typed_input_with_ambiguous_formula_definitions",
            FormulaChainCase::DuplicateIntermediate,
            &[
                INPUT,
                ("Intermediate", "2[mm]", 2.0, &[]),
                ("Final", "$0 + 1[mm]", 3.0, &[1]),
            ],
            Some(2),
        ),
        (
            "decode_rejects_an_incompatible_downstream_formula_without_erasing_its_input",
            FormulaChainCase::IncompatibleDownstream,
            &[
                INPUT,
                ("Intermediate", "$0 + 1[mm]", 2.0, &[0]),
                ("Final", "3", 3.0, &[]),
            ],
            Some(1),
        ),
        (
            "the_outputs_of_a_formula_cycle_keep_their_stored_values",
            FormulaChainCase::Cyclic,
            &[
                ("Intermediate", "3[mm]", 3.0, &[]),
                ("Final", "3[mm]", 3.0, &[]),
            ],
            Some(2),
        ),
        (
            "an_output_that_reads_a_formula_cycle_keeps_its_formula",
            FormulaChainCase::ReadCycle,
            &[
                ("Intermediate", "3[mm]", 3.0, &[]),
                ("Final", "3[mm]", 3.0, &[]),
                ("Reader", "$0 + 1[mm]", 4.0, &[0]),
            ],
            Some(2),
        ),
    ];
    for &(case, chain, links, withheld) in cases {
        let decoded = decode(standard_catpart_with_formula_chain(chain));
        let parameters = &decoded.ir().design.parameters;
        assert_eq!(parameters.len(), links.len(), "{case}");
        for (parameter, &(stated, formula, value, read)) in parameters.iter().zip(links) {
            assert_eq!(name(parameter), stated, "{case}");
            assert_eq!(text(parameter), formula, "{case}: {stated}");
            let value_type = if parameter.kind == Some(ValueKind::Quantity(Quantity::REAL)) {
                "Real"
            } else {
                "LENGTH"
            };
            assert_stored(parameter, value_type, value, case);
            let read = read.iter().map(|&at| parameters[at].id.clone());
            assert_eq!(
                inputs(parameter),
                read.collect::<Vec<_>>(),
                "{case}: {stated}"
            );
        }
        assert_eq!(withheld_formulas(&decoded), withheld, "{case}");
        assert!(
            cadmpeg_ir::validate::validate_neutral(decoded.ir())
                .expect("validate the neutral model")
                .findings
                .is_empty(),
            "{case}"
        );
    }
}

#[test]
fn decode_rejects_a_formula_exceeding_the_expression_depth_limit() {
    let boundary_expression = format!("{}#1_", "+".repeat(128));
    let boundary = decode_formula(
        &[("#1_", "LENGTH", "Thickness", 12.0)],
        "LENGTH",
        Some(12.0),
        &boundary_expression,
    );
    assert_eq!(boundary.ir().design.parameters.len(), 2);

    let expression = format!("{}#1_", "+".repeat(129));
    let decoded = decode_formula(
        &[("#1_", "LENGTH", "Thickness", 12.0)],
        "LENGTH",
        Some(12.0),
        &expression,
    );

    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("the input and the output")
    };
    assert_eq!(name(input), "Thickness");
    assert!(inputs(input).is_empty());
    assert!(inputs(output).is_empty());
}

#[test]
fn decode_transfers_the_listed_input_of_a_formula_beside_an_equal_parameter() {
    let decoded = decode(standard_catpart_with_formula_relation(5, true));

    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("the listed input and the output")
    };
    assert_eq!(name(input), "Thickness");
    assert_eq!(text(output), "$0 - 2[mm]");
    assert_eq!(inputs(output).as_slice(), std::slice::from_ref(&input.id));
    for (counter, expected) in [
        (DECODED_FORMULA_PARAMETER_DEPENDENCY_COUNT, 1),
        (DECODED_RESOLVED_FORMULA_PARAMETER_DEPENDENCY_COUNT, 1),
        (UNRESOLVED_FORMULA_PARAMETER_DEPENDENCY_COUNT, 0),
    ] {
        assert_eq!(
            coverage(decoded.report(), counter),
            expected,
            "{}",
            counter.as_str()
        );
    }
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
    let at = |limit: u64| {
        crate::test_support::with_retained_limit(limit, |ctx| {
            transfer(ctx, &bytes, &crate::decode::ModelingGraphScope::Unscoped)
        })
    };
    let signature = "(#1_ : #In LENGTH) : LENGTH";
    let length = u64::try_from(expression.len() + signature.len()).unwrap();

    let fits = at(length).expect("the output expression fits its retained text");
    assert!(fits.parameters.iter().any(|parameter| matches!(
        &parameter.definition,
        ParameterDefinition::Expression(Expression::Neutral(tree))
            if matches!(tree.0, Node::Sum { .. })
    )));
    let Err(cadmpeg_core::CodecError::ResourceLimit(limit)) = at(length - 1) else {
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
        let decoded = decode(standard_catpart_with_alternative_formulas(active));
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
    let decoded = decode_formula(
        &[
            ("#1_", "Curve", "Edge", 1.0),
            ("#2_", "Real", "Factor", 2.5),
        ],
        "LENGTH",
        Some(20.0),
        "length(#1_)*#2_",
    );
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
    let decoded = decode(
        standard_catpart_with_typed_formula_inputs_and_object_payload(
            4,
            false,
            &[("#1_", "LENGTH", "Width", 12.0)],
            "LENGTH",
            Some(13.0),
            "#1_+1mm",
            (&[0xfe], Some(0)),
        ),
    );
    let [_, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("the input and the output")
    };
    assert_eq!(text(output), "$0 + 1[mm]");
    assert_eq!(unchecked_formulas(&decoded), Some(1));
}

#[test]
fn a_mass_formula_uses_units_of_the_metre_and_the_kilogram() {
    let decoded = decode_formula(
        &[
            ("#1_", "VOLUME", "Volume", 0.002),
            ("#2_", "DENSITY", "Density", 2500.0),
        ],
        "MASS",
        Some(5.0),
        "#1_*#2_",
    );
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
