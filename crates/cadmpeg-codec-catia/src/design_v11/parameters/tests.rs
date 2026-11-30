// SPDX-License-Identifier: Apache-2.0
//! Part parameters and formulas in the v11 design layer.

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{
    self, AddOp, Expression, ExpressionDialect, ExpressionToken, Neutral, Node,
};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::features::ParameterId;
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
    let legacy = &result.ir().model.parameters[0];
    assert_eq!(
        thickness.native_ref,
        legacy
            .native_ref
            .clone()
            .and_then(cadmpeg_ir::native::native_record_id)
    );
}

/// A user parameter takes its rank in the stored order of the user
/// parameters as its position.
#[test]
fn a_user_parameter_is_placed_by_its_stored_rank() {
    let result = decode(standard_catpart_with_formula_relation(4, false));
    let legacy = &result.ir().model.parameters;
    assert!(legacy.len() > 1);
    for model in legacy {
        assert_eq!(
            parameter(&result, &model.name).position,
            Some(model.ordinal)
        );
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
fn a_predicate_keeps_its_source_text_with_resolved_bindings() {
    let result = decode(standard_catpart_with_typed_formula_inputs(
        5,
        false,
        &[
            ("#1_", "Real", "X", "#1_ /2", 5.0),
            ("#2_", "Real", "Y", "#2_ /2", 3.0),
        ],
        "Boolean",
        None,
        "(#1_ /2>#2_ /2) and (#1_ /2>=0)",
    ));
    let x = reference(&parameter(&result, "X").id);
    let y = reference(&parameter(&result, "Y").id);
    let output = parameter(&result, "Result");
    assert_eq!(output.kind, Some(ValueKind::Boolean));
    assert_eq!(output.value, None);
    assert_eq!(
        output.definition,
        ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::Catia,
            tokens: vec![
                ExpressionToken::Text("(".into()),
                ExpressionToken::Reference(x.clone()),
                ExpressionToken::Text(">".into()),
                ExpressionToken::Reference(y),
                ExpressionToken::Text(") and (".into()),
                ExpressionToken::Reference(x),
                ExpressionToken::Text(">=0)".into()),
            ],
            unplaced: Vec::new(),
        })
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
        0.5,
        "#1_ /2*0.25rad",
    ));
    let input = parameter(&result, "Thickness");
    assert_eq!(input.kind, Some(ValueKind::Integer));
    assert_eq!(input.value, Some(ParameterValue::Integer(2)));
    assert_eq!(input.definition, neutral("2", &[]));
    let output = parameter(&result, "Result");
    assert_eq!(output.kind, Some(ValueKind::Quantity(Quantity::ANGLE)));
    assert_eq!(
        output.definition,
        neutral("$0 * 0.25[rad]", &[reference(&input.id)])
    );
}

#[test]
fn a_formula_whose_tree_disagrees_with_its_stored_value_keeps_its_source_text() {
    let result = decode(
        standard_catpart_with_typed_formula_inputs_and_object_payload(
            4,
            false,
            &[("#1_", "LENGTH", "Width", "#1_ /2", 12.0)],
            "LENGTH",
            None,
            "#1_ /2+1mm",
            (&[0xfe], Some(0)),
        ),
    );
    let width = reference(&parameter(&result, "Width").id);
    let formula = result
        .ir()
        .model
        .parameters
        .iter()
        .find(|parameter| !parameter.dependencies.is_empty())
        .unwrap();
    let output = result
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id == formula.id)
        .unwrap();
    assert_eq!(
        output.value,
        Some(ParameterValue::Number(FiniteReal::new(1.0).unwrap()))
    );
    assert_eq!(
        output.definition,
        ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::Catia,
            tokens: vec![
                ExpressionToken::Reference(width),
                ExpressionToken::Text("+1mm".into()),
            ],
            unplaced: Vec::new(),
        })
    );
}

#[test]
fn a_formula_that_is_one_text_or_integer_input_is_its_reference() {
    let text = standard_catpart_with_typed_formula_inputs_and_object_payload(
        4,
        false,
        &[("#1_", "String", "Value", "#1_", 1.0)],
        "String",
        None,
        "#1_",
        (&[0xfe], Some(0)),
    );
    let integer = standard_catpart_with_typed_formula_relation(
        4, false, "Integer", "Integer", 2.0, 2.0, "#1_ /2",
    );
    for (bytes, kind) in [(text, ValueKind::Text), (integer, ValueKind::Integer)] {
        let result = decode(bytes);
        let [input, formula] = result.ir().model.parameters.as_slice() else {
            panic!("an input and a formula");
        };
        let output = result
            .ir()
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id == formula.id)
            .unwrap();
        assert_eq!(output.kind.as_ref(), Some(&kind));
        assert_eq!(
            output.definition,
            ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Reference(
                reference(&input.id)
            ))))
        );
        assert!(dropped_input_notes(&result).is_empty(), "{kind:?}");
    }
}

#[test]
fn a_formula_that_is_one_input_of_another_kind_keeps_its_text() {
    let result = decode(
        standard_catpart_with_typed_formula_inputs_and_object_payload(
            4,
            false,
            &[("#1_", "String", "Value", "#1_", 1.0)],
            "String",
            None,
            "#1_",
            (&[0xfe], Some(0)),
        ),
    );
    let [input, _] = result.ir().model.parameters.as_slice() else {
        panic!("an input and a formula");
    };
    let input = crate::formula::record::Parameter {
        id: input.id.clone(),
        ordinal: input.ordinal,
        name: input.name.clone(),
        expression: input.expression.clone(),
        value: None,
        dependencies: Vec::new(),
        properties: input.properties.clone(),
        native_ref: input.native_ref.clone(),
    };
    let parameters = BTreeMap::from([(&input.id, &input)]);
    for kind in [ValueKind::Boolean, ValueKind::Quantity(Quantity::LENGTH)] {
        assert_eq!(
            super::whole_reference(&reference(&input.id), "#1_", Some(&kind), &parameters),
            Expression::Source {
                dialect: ExpressionDialect::Catia,
                tokens: vec![ExpressionToken::Text("#1_".into())],
                unplaced: Vec::new(),
            }
        );
    }
}

fn dropped_input_notes(result: &EditableDecodeResult) -> Vec<&cadmpeg_ir::report::loss::LossNote> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code == crate::loss::CatiaLossCode::DesignParameterReferenceAsText.kind()
        })
        .collect()
}

#[test]
fn a_formula_that_is_one_input_with_no_neutral_reading_is_named_as_dropping_it() {
    let result = decode(standard_catpart_with_typed_formula_relation(
        4, false, "Real", "Integer", 2.0, 2.0, "#1_ /2",
    ));
    let output = parameter(&result, "Result");
    assert_eq!(
        output.definition,
        ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::Catia,
            tokens: vec![ExpressionToken::Text("#1_ /2".into())],
            unplaced: Vec::new(),
        })
    );
    let input = &parameter(&result, "Thickness").id;
    let notes = dropped_input_notes(&result);
    let [note] = notes.as_slice() else {
        panic!("one note: {:?}", result.report().losses);
    };
    assert_eq!(
        note.message,
        format!(
            "1 parameters hold an input parameter the decoder resolved as text, or omit it, and \
             state no dependency on that parameter (each with the inputs it loses): \
             {} ({input})",
            output.id
        )
    );
}

#[test]
fn an_expression_drops_an_input_where_it_holds_no_reference_to_it() {
    let result = decode(
        standard_catpart_with_typed_formula_inputs_and_object_payload(
            4,
            false,
            &[("#1_", "LENGTH", "Width", "#1_ /2", 12.0)],
            "LENGTH",
            None,
            "#1_ /2+1mm",
            (&[0xfe], Some(0)),
        ),
    );
    assert!(dropped_input_notes(&result).is_empty());
    let formula = result
        .ir()
        .model
        .parameters
        .iter()
        .find(|parameter| !parameter.dependencies.is_empty())
        .unwrap();
    let formula = crate::formula::record::Parameter {
        id: formula.id.clone(),
        ordinal: formula.ordinal,
        name: formula.name.clone(),
        expression: formula.expression.clone(),
        value: None,
        dependencies: formula.dependencies.iter().cloned().collect(),
        properties: BTreeMap::new(),
        native_ref: None,
    };
    let width_id = &parameter(&result, "Width").id;
    let width = reference(width_id);
    let source = |tokens| Expression::Source {
        dialect: ExpressionDialect::Catia,
        tokens,
        unplaced: Vec::new(),
    };
    let tree = |text: &str, refs: &[ParameterRef]| {
        Expression::Neutral(Neutral(expr::parse(text, refs, &[]).unwrap()))
    };
    let held = [
        source(vec![
            ExpressionToken::Reference(width.clone()),
            ExpressionToken::Text("+1mm".into()),
        ]),
        tree("$0 + 1[mm]", &[width]),
    ];
    for expression in &held {
        assert!(
            super::dropped_inputs(&formula, expression).is_empty(),
            "{expression:?}"
        );
    }
    let dropped = [
        source(vec![ExpressionToken::Text("#1_ /2+1mm".into())]),
        tree("13[mm]", &[]),
    ];
    for expression in &dropped {
        assert_eq!(
            super::dropped_inputs(&formula, expression),
            [width_id],
            "{expression:?}"
        );
    }
}

/// A signature that does not declare `value_type` has the kind of its value.
#[test]
fn a_parameter_whose_signature_declares_no_value_type_has_its_values_kind() {
    let value = crate::formula::record::Value::Real(FiniteReal::new(1.5).unwrap());
    let expression = crate::formula::parameter_expression(&value);
    let admit = |name: &str, ordinal: u32, value_type: Option<&str>| {
        let mut properties = BTreeMap::new();
        if let Some(value_type) = value_type {
            properties.insert(
                cadmpeg_core::nonblank_literal!("value_type"),
                value_type.to_owned(),
            );
        }
        crate::formula::record::Parameter {
            id: ParameterId::mint(format!("catia:model:parameter#{name}")).unwrap(),
            ordinal,
            name: name.to_owned(),
            expression: expression.clone(),
            value: Some(value.clone()),
            dependencies: Vec::new(),
            properties,
            native_ref: None,
        }
    };
    let records = [admit("bare", 0, None), admit("declared", 1, Some("Real"))];
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut losses = Vec::new();
    crate::test_support::with_service_context(|ctx| {
        crate::design_v11::project(
            ctx,
            &mut ir,
            &crate::native::CatiaNative::default(),
            &crate::decode::ModelingGraphScope::Unscoped,
            &crate::design_v11::Records {
                parameters: &records,
                constraints: &[],
                operations: &[],
            },
            &mut losses,
        )
    })
    .unwrap();
    let mut stated = cadmpeg_ir::AnnotationBuilder::new();
    crate::design_v11::mark_parameter_exactness(&ir, &mut stated).unwrap();
    let annotations = stated.build();
    let stated = |name: &str| {
        let parameter = ir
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
            .unwrap();
        assert_eq!(parameter.kind, Some(ValueKind::Quantity(Quantity::REAL)));
        let fields = annotations.exactness()[parameter.id.as_str()].fields();
        (
            parameter.value.clone(),
            fields["kind"],
            fields["definition"],
            fields["value"],
        )
    };
    let (bare_value, bare_kind, bare_definition, bare_stored) = stated("bare");
    assert_eq!(
        bare_value,
        Some(ParameterValue::Number(FiniteReal::new(1.5).unwrap()))
    );
    assert_eq!(bare_kind, cadmpeg_ir::Exactness::Derived);
    assert_eq!(bare_definition, cadmpeg_ir::Exactness::Derived);
    assert_eq!(bare_stored, cadmpeg_ir::Exactness::Derived);
    let (_, declared_kind, declared_definition, declared_stored) = stated("declared");
    assert_eq!(declared_kind, cadmpeg_ir::Exactness::Derived);
    assert_eq!(declared_definition, cadmpeg_ir::Exactness::Derived);
    assert_eq!(declared_stored, cadmpeg_ir::Exactness::Derived);
}
