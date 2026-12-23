// SPDX-License-Identifier: Apache-2.0
//! Part parameters and formulas in the v11 design layer.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{
    self, AddOp, Expression, ExpressionDialect, ExpressionToken, Neutral, Node,
};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::test_formula::{
    standard_catpart_with_formula_relation, standard_catpart_with_typed_formula_inputs,
    standard_catpart_with_typed_formula_inputs_and_object_payload,
    standard_catpart_with_typed_formula_relation,
};
use crate::CatiaCodec;

fn decode(bytes: Vec<u8>) -> EditableDecodeResult {
    EditableDecodeResult::from(
        CatiaCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap(),
    )
}

fn parameter<'a>(result: &'a EditableDecodeResult, name: &str) -> &'a DesignParameter {
    result
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                == Some(name)
        })
        .unwrap()
}

fn reference(id: &ParameterId) -> ParameterRef {
    ParameterRef {
        target: RefTarget::Parameter(id.clone()),
        through: None,
    }
}

fn neutral(text: &str, refs: &[ParameterRef]) -> ParameterDefinition {
    ParameterDefinition::Expression(Expression::Neutral(Neutral(
        expr::parse(text, refs, &[]).unwrap(),
    )))
}

#[test]
fn a_literal_parameter_holds_its_stored_value() {
    let result = decode(standard_catpart_with_formula_relation(4, false));
    let thickness = parameter(&result, "Thickness");
    assert_eq!(thickness.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert_eq!(
        thickness.value,
        Some(ParameterValue::Number(FiniteReal::new(35.0).unwrap()))
    );
    assert_eq!(thickness.definition, neutral("35[mm]", &[]));
    assert_eq!(thickness.owner, None);
    assert_eq!(thickness.unit, None);
    let native = crate::native::CatiaNative::load(
        result
            .ir()
            .native
            .namespace_any("catia")
            .expect("native namespace"),
    )
    .expect("load CATIA native records");
    let [stored] = native
        .entity_records
        .iter()
        .filter(|entity| entity.entity_id == 3)
        .collect::<Vec<_>>()[..]
    else {
        panic!("one record of the parameter");
    };
    assert_eq!(
        thickness
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(stored.id.as_str())
    );
}

fn source(
    tokens: Vec<ExpressionToken<ParameterRef>>,
    unplaced: Vec<ParameterRef>,
) -> ParameterDefinition {
    ParameterDefinition::Expression(Expression::Source {
        dialect: ExpressionDialect::Catia,
        tokens,
        unplaced,
    })
}

/// A user parameter takes its rank in the stored order of the user
/// parameters as its position.
#[test]
fn a_user_parameter_is_placed_by_its_stored_rank() {
    let result = decode(standard_catpart_with_formula_relation(4, false));
    for (rank, name) in (0..).zip(["Thickness", "Result"]) {
        assert_eq!(parameter(&result, name).position, Some(rank));
    }
}

#[test]
fn a_formula_of_unit_arithmetic_is_neutral() {
    let result = decode(standard_catpart_with_formula_relation(4, false));
    let thickness = parameter(&result, "Thickness");
    let output = parameter(&result, "Result");
    assert_eq!(output.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert_eq!(
        output.value,
        Some(ParameterValue::Number(FiniteReal::new(33.0).unwrap()))
    );
    let ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Sum { first, rest }))) =
        &output.definition
    else {
        panic!("a neutral difference: {:?}", output.definition);
    };
    assert_eq!(rest.first().map(|(op, _)| *op), Some(AddOp::Subtract));
    assert_eq!(**first, Node::Reference(reference(&thickness.id)));
    assert_eq!(
        output.definition,
        neutral("$0 - 2[mm]", &[reference(&thickness.id)])
    );
}

#[test]
fn a_constant_formula_keeps_its_formula() {
    let result = decode(standard_catpart_with_typed_formula_inputs(
        3,
        false,
        &[],
        "LENGTH",
        Some(12.0),
        "10mm+2mm",
    ));
    let output = parameter(&result, "Result");
    assert_eq!(output.definition, neutral("10[mm] + 2[mm]", &[]));
}

#[test]
fn a_predicate_is_neutral() {
    let result = decode(standard_catpart_with_typed_formula_inputs(
        5,
        false,
        &[("#1_", "Real", "X", 5.0), ("#2_", "Real", "Y", 3.0)],
        "Boolean",
        None,
        "(#1_>#2_) and (#1_>=0)",
    ));
    let x = reference(&parameter(&result, "X").id);
    let y = reference(&parameter(&result, "Y").id);
    let output = parameter(&result, "Result");
    assert_eq!(output.kind, Some(ValueKind::Boolean));
    assert_eq!(output.value, None);
    assert_eq!(output.definition, neutral("$0 > $1 and $0 >= 0", &[x, y]));
}

#[test]
fn a_function_without_a_neutral_form_keeps_its_source_text() {
    let result = decode(standard_catpart_with_typed_formula_relation(
        4,
        false,
        "Real",
        "Real",
        2.5,
        2.0,
        "round(#1_)",
    ));
    let input = reference(&parameter(&result, "Thickness").id);
    assert_eq!(
        parameter(&result, "Result").definition,
        source(
            vec![
                ExpressionToken::Text("round(".into()),
                ExpressionToken::Reference(input),
                ExpressionToken::Text(")".into()),
            ],
            Vec::new(),
        )
    );
}

#[test]
fn a_formula_of_an_integer_and_an_angle_is_neutral() {
    let result = decode(standard_catpart_with_typed_formula_relation(
        4,
        false,
        "Integer",
        "ANGLE",
        2.0,
        30.0,
        "#1_*15deg",
    ));
    let input = parameter(&result, "Thickness");
    assert_eq!(input.kind, Some(ValueKind::Integer));
    assert_eq!(input.value, Some(ParameterValue::Integer(2)));
    assert_eq!(input.definition, neutral("2", &[]));
    let output = parameter(&result, "Result");
    assert_eq!(output.kind, Some(ValueKind::Quantity(Quantity::ANGLE)));
    assert_eq!(
        output.definition,
        neutral("$0 * 15[deg]", &[reference(&input.id)])
    );
}

#[test]
fn an_output_that_its_formula_does_not_reproduce_is_its_stored_value() {
    let result = decode(standard_catpart_with_typed_formula_relation(
        4, false, "LENGTH", "LENGTH", 1.0, 1.0, "#1_+1mm",
    ));
    let output = parameter(&result, "Result");
    assert_eq!(
        output.value,
        Some(ParameterValue::Number(FiniteReal::new(1.0).unwrap()))
    );
    assert_eq!(output.definition, neutral("1[mm]", &[]));
}

#[test]
fn a_formula_that_is_one_text_or_integer_input_is_its_reference() {
    let text = standard_catpart_with_typed_formula_inputs_and_object_payload(
        4,
        false,
        &[("#1_", "String", "Value", 1.0)],
        "String",
        None,
        "#1_",
        (&[0xfe], Some(0)),
    );
    let integer = standard_catpart_with_typed_formula_relation(
        4, false, "Integer", "Integer", 2.0, 2.0, "#1_",
    );
    for (bytes, kind) in [(text, ValueKind::Text), (integer, ValueKind::Integer)] {
        let result = decode(bytes);
        let [input, output] = result.ir().design.parameters.as_slice() else {
            panic!("an input and a formula");
        };
        assert_eq!(output.kind.as_ref(), Some(&kind));
        assert_eq!(
            output.definition,
            ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Reference(
                reference(&input.id)
            ))))
        );
    }
}

/// The conversion of a real to an integer has no neutral form, and a `Source`
/// expression holds a text token.
#[test]
fn a_text_that_is_one_symbol_states_its_input_unplaced() {
    let result = decode(standard_catpart_with_typed_formula_relation(
        4, false, "Real", "Integer", 2.0, 2.0, "#1_",
    ));
    let input = reference(&parameter(&result, "Thickness").id);
    assert_eq!(
        parameter(&result, "Result").definition,
        source(vec![ExpressionToken::Text("#1_".into())], vec![input])
    );
}

#[test]
fn owned_scalar_tolerance_transfers_deviations_and_keeps_reversed_native() {
    use cadmpeg_ir::design::names::CodecName;
    use cadmpeg_ir::design::parameter::{Deviations, Tolerance};
    use cadmpeg_ir::report::check::Check;

    use crate::loss::CatiaLossCode;
    use crate::test_support::test_container::outer_container_catpart;
    use crate::test_support::test_feature_tree::{part, CATALOG};
    use crate::test_support::test_object_graph::{
        catalog_stream, entity_table_record_with_definition_and_value, object_graph_from_records,
        object_graph_record,
    };

    let mut catalog = CATALOG.to_vec();
    let length_tok = 0x34 + u8::try_from(catalog.len()).unwrap();
    catalog.push("LENGTH");
    let angle_tok = 0x34 + u8::try_from(catalog.len()).unwrap();
    catalog.push("ANGLE");
    let constraint_tok = 0x34 + u8::try_from(catalog.len()).unwrap();
    catalog.push("ConstraintDYS");
    let depth_tok = 0x34 + u8::try_from(catalog.len()).unwrap();
    catalog.push("Depth");
    let rev_tok = 0x34 + u8::try_from(catalog.len()).unwrap();
    catalog.push("Width");
    let ang_name_tok = 0x34 + u8::try_from(catalog.len()).unwrap();
    catalog.push("Swing");
    let tol_tok = 0x34 + u8::try_from(catalog.len()).unwrap();
    catalog.push("Tolerance");
    let val_tok = 0x34 + u8::try_from(catalog.len()).unwrap();
    catalog.push("value");

    let tol_props = |pair: [f64; 2]| -> Vec<u8> {
        let mut props = vec![tol_tok, 0x81, 0xe8, 0xe0, 0x07, val_tok, 0x83, 0x81];
        for real in pair {
            props.push(0xe6);
            props.extend(real.to_le_bytes());
        }
        props.extend([0xfe, 0xfe]);
        props
    };

    let listed = part()
        .into_iter()
        .map(|(entity_id, prefix, payload)| (entity_id, prefix, payload, 2_u8, None, Vec::new()));
    let owned = [
        (
            8_u8,
            [0, 0, constraint_tok, constraint_tok],
            5_u8,
            None,
            None,
        ),
        (
            9_u8,
            [0, 0, length_tok, depth_tok],
            8_u8,
            Some(12.5_f64),
            Some([-0.05_f64, 0.05]),
        ),
        (
            10_u8,
            [0, 0, angle_tok, ang_name_tok],
            8_u8,
            Some(45.0_f64),
            Some([-1.0_f64, 2.0]),
        ),
        (
            11_u8,
            [0, 0, length_tok, rev_tok],
            8_u8,
            Some(10.0_f64),
            Some([0.1_f64, -0.1]),
        ),
    ];
    let mut graph = Vec::new();
    let mut objects = Vec::new();
    for (entity_id, prefix, payload, owner, value, props) in listed.chain(owned.into_iter().map(
        |(entity_id, prefix, owner, value, tol)| {
            let props = tol.map_or_else(|| vec![0xfe], tol_props);
            (
                u32::from(entity_id),
                prefix.to_vec(),
                vec![0xfe],
                owner,
                value,
                props,
            )
        },
    )) {
        let mut entity = entity_table_record_with_definition_and_value(entity_id, &prefix, &props);
        if let Some(value) = value {
            entity[6] = 0x02;
            entity.extend([0x84, 0x96, 0x82, prefix[2], 0xe6]);
            entity.extend(value.to_le_bytes());
            entity.extend([0x81, 0xdb]);
        }
        let entity_len = u32::try_from(entity.len()).unwrap();
        entity[2..6].copy_from_slice(&entity_len.to_le_bytes());
        graph.extend(entity);
        objects.push(object_graph_record(&[0x12, 0x85, 0x81 + owner], &payload));
    }
    graph.push(0xde);
    graph.extend(object_graph_from_records(&objects));
    graph.extend(catalog_stream(&catalog));
    let result = decode(outer_container_catpart(&graph).0);

    assert_eq!(
        parameter(&result, "Depth").tolerance,
        Some(Tolerance::Deviations(Deviations {
            lower: FiniteReal::new(-0.05).unwrap(),
            upper: FiniteReal::new(0.05).unwrap(),
        }))
    );
    let Some(Tolerance::Deviations(ang)) = &parameter(&result, "Swing").tolerance else {
        panic!(
            "expected angle deviations: {:?}",
            parameter(&result, "Swing").tolerance
        );
    };
    assert!((ang.lower.get() - (-1.0_f64).to_radians()).abs() < 1e-12);
    assert!((ang.upper.get() - 2.0_f64.to_radians()).abs() < 1e-12);

    let tol_key =
        CodecName::new(&cadmpeg_ir::codec_id!("catia"), "tolerance").expect("tolerance option");
    assert_eq!(parameter(&result, "Width").tolerance, None);
    assert!(parameter(&result, "Width")
        .native_options
        .contains_key(&tol_key));
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == CatiaLossCode::HistoryParameterToleranceNative.kind())
        .expect("expected history.parameter-tolerance-native");
    assert_eq!(loss.count, Some(1));
    assert!(loss.message.contains("DI-18"));
    let report = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(report.findings.iter().all(|f| f.check != Check::Design));
    assert!(report.is_ok());
}
