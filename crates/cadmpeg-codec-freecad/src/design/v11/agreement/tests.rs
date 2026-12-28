// SPDX-License-Identifier: Apache-2.0
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{self, Expression, ExpressionToken, Neutral};
use cadmpeg_ir::design::expr_eval::Value;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::CadIr;

use super::Values;
use crate::loss::FreecadLossCode;
use crate::test_support::test_archive::{archive, assert_valid_document};
use crate::FcstdCodec;

const LENGTH: &str = "fcstd:design:parameter#Box:Length";

fn document(stored: f64, formula: &str, cells: &[(String, String)]) -> String {
    let count = cells.len();
    let cells = cells
        .iter()
        .map(|(address, content)| format!(r#"<Cell address="{address}" content="{content}"/>"#))
        .collect::<Vec<_>>()
        .concat();
    format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object name="Sheet" type="Spreadsheet::Sheet"/><Object name="Box" type="Part::Box"/></Objects>
<ObjectData Count="2">
<Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="{count}">{cells}</Cells></Property></Properties></Object>
<Object name="Box"><Properties Count="4">
<Property name="Length" type="App::PropertyLength"><Float value="{stored}"/></Property>
<Property name="Width" type="App::PropertyLength"><Float value="3"/></Property>
<Property name="Height" type="App::PropertyLength"><Float value="4"/></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="Length" expression="{formula}"/></ExpressionEngine></Property>
</Properties></Object>
</ObjectData></Document>"#
    )
}

fn cells(cells: &[(&str, &str)]) -> Vec<(String, String)> {
    cells
        .iter()
        .map(|(address, content)| ((*address).to_owned(), (*content).to_owned()))
        .collect()
}

fn decode(document: &str) -> (CadIr, Vec<String>) {
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_valid_document(decoded.ir());
    let code = FreecadLossCode::ParameterExpressionDisagrees.note("").code;
    let messages = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.clone())
        .collect();
    (decoded.ir().clone(), messages)
}

fn parameter<'a>(ir: &'a CadIr, id: &str) -> &'a DesignParameter {
    ir.design
        .parameters
        .iter()
        .find(|parameter| parameter.id.as_str() == id)
        .unwrap_or_else(|| panic!("{id}"))
}

fn is_neutral(parameter: &DesignParameter) -> bool {
    matches!(
        parameter.definition,
        ParameterDefinition::Expression(Expression::Neutral(_))
    )
}

#[test]
fn an_expression_with_another_value_than_the_stored_one_stays_source_text() {
    let sheet = cells(&[("A1", "=4 mm"), ("A2", "=A1 * 3")]);
    let (ir, losses) = decode(&document(12.0, "Sheet.A2", &sheet));
    assert!(is_neutral(parameter(&ir, LENGTH)));
    assert!(losses.is_empty(), "{losses:?}");

    let (ir, losses) = decode(&document(13.0, "Sheet.A2", &sheet));
    let length = parameter(&ir, LENGTH);
    let ParameterDefinition::Expression(Expression::Source {
        tokens, unplaced, ..
    }) = &length.definition
    else {
        panic!("{:?}", length.definition);
    };
    assert_eq!(tokens, &[ExpressionToken::Text("Sheet.A2".to_owned())]);
    let [reference] = unplaced.as_slice() else {
        panic!("{unplaced:?}");
    };
    assert!(
        matches!(&reference.target, RefTarget::Parameter(id) if id.as_str() == "fcstd:design:parameter#Sheet:cell:A2")
    );
    assert_eq!(
        length.value,
        FiniteReal::new(13.0).map(ParameterValue::Number)
    );
    let [loss] = losses.as_slice() else {
        panic!("{losses:?}");
    };
    assert!(
        loss.contains(LENGTH) && loss.contains("13 mm") && loss.contains("gives 12 mm"),
        "{loss}"
    );
}

#[test]
fn an_expression_outside_its_domain_stays_source_text() {
    let (ir, losses) = decode(&document(5.0, "1 mm * sqrt(0 - 4)", &[]));
    assert!(!is_neutral(parameter(&ir, LENGTH)));
    assert!(
        matches!(losses.as_slice(), [loss] if loss.contains("no value")),
        "{losses:?}"
    );
}

#[test]
fn a_long_chain_of_cells_has_a_value() {
    const CELLS: usize = 2000;
    let chain = (1..=CELLS)
        .map(|row| {
            let content = if row == 1 {
                "=1 mm".to_owned()
            } else {
                format!("=A{} + 1 mm", row - 1)
            };
            (format!("A{row}"), content)
        })
        .collect::<Vec<_>>();
    let formula = format!("Sheet.A{CELLS}");
    let (ir, losses) = decode(&document(2000.0, &formula, &chain));
    assert!(is_neutral(parameter(&ir, LENGTH)));
    assert!(losses.is_empty(), "{losses:?}");
    let (_, losses) = decode(&document(1999.0, &formula, &chain));
    assert_eq!(losses.len(), 1, "{losses:?}");
}

#[test]
fn two_cells_that_read_each_other_have_no_value() {
    let sheet = cells(&[
        ("A1", "=A2 + 1 mm"),
        ("A2", "=A1 + 1 mm"),
        ("A3", "=2 mm"),
        ("A4", "=A3 * 2"),
    ]);
    let (ir, losses) = decode(&document(5.0, "Sheet.A1", &sheet));
    let cell = |address: &str| format!("fcstd:design:parameter#Sheet:cell:{address}");
    for id in [cell("A1"), cell("A2"), LENGTH.to_owned()] {
        assert!(!is_neutral(parameter(&ir, &id)), "{id}");
    }
    assert!(losses.is_empty(), "{losses:?}");

    let mut parameters = ir.design.parameters.clone();
    let reader = parameter(&ir, &cell("A4")).id.clone();
    let read = parameters
        .iter_mut()
        .find(|parameter| parameter.id.as_str() == cell("A3"))
        .unwrap();
    let reference = ParameterRef::new(RefTarget::Parameter(reader));
    let tree = expr::parse("$0 / 2", &[reference], &[]).unwrap();
    read.definition = ParameterDefinition::Expression(Expression::Neutral(Neutral(tree)));
    read.value = None;
    let cyclic = Values::new(&parameters);
    assert_eq!(cyclic.known[&cell("A3")], None);
    assert_eq!(cyclic.known[&cell("A4")], None);

    let values = Values::new(&ir.design.parameters);
    assert_eq!(
        values.known[&cell("A4")],
        FiniteReal::new(4.0).map(|value| Value::Number {
            value,
            quantity: Quantity::LENGTH,
        })
    );
}

#[test]
fn uncached_integer_parameter_with_fractional_result_settles_to_none() {
    use cadmpeg_ir::design::ids::ParameterId;
    use cadmpeg_ir::design::units::ValueKind;
    let scope =
        cadmpeg_ir::ids::ProductDefinitionId::mint("fcstd:model:product_definition#doc").unwrap();
    let p1_id = ParameterId::mint("fcstd:design:parameter#P1").unwrap();
    let p2_id = ParameterId::mint("fcstd:design:parameter#P2").unwrap();
    let p1_expr = expr::parse("5 / 2", &[], &[]).unwrap();
    let p2_expr = expr::parse(
        "$0 * 2",
        &[ParameterRef::new(RefTarget::Parameter(p1_id.clone()))],
        &[],
    )
    .unwrap();
    let p1 = DesignParameter {
        kind: Some(ValueKind::Integer),
        value: None,
        ..DesignParameter::new(
            p1_id.clone(),
            scope.clone(),
            ParameterDefinition::Expression(Expression::Neutral(Neutral(p1_expr))),
        )
    };
    let p2 = DesignParameter {
        kind: Some(ValueKind::Quantity(Quantity::of(0, 0, 0, 0))),
        value: FiniteReal::new(5.0).map(ParameterValue::Number),
        ..DesignParameter::new(
            p2_id.clone(),
            scope,
            ParameterDefinition::Expression(Expression::Neutral(Neutral(p2_expr))),
        )
    };
    let values = Values::new(&[p1, p2]);
    assert_eq!(
        values.known.get(p1_id.as_str()).cloned().flatten(),
        None,
        "uncached Integer 5/2 must settle to None"
    );
}

#[test]
fn disagreeing_empty_source_expression_produces_empty_tokens() {
    use crate::design::stored::StoredParameter;
    use cadmpeg_ir::design::ids::ParameterId;
    use cadmpeg_ir::design::units::ValueKind;
    use std::collections::BTreeMap;
    let scope =
        cadmpeg_ir::ids::ProductDefinitionId::mint("fcstd:model:product_definition#doc").unwrap();
    let id = ParameterId::mint("fcstd:design:parameter#Obj:Angle").unwrap();
    let param = DesignParameter {
        kind: Some(ValueKind::Quantity(Quantity::ANGLE)),
        value: FiniteReal::new(1.0).map(ParameterValue::Number),
        ..DesignParameter::new(
            id.clone(),
            scope,
            ParameterDefinition::Expression(Expression::Neutral(Neutral(
                expr::parse("2[rad]", &[], &[]).unwrap(),
            ))),
        )
    };
    let stored = StoredParameter {
        id: id.clone(),
        owner: None,
        position: 0,
        name: "Angle".to_owned(),
        expression: String::new(),
        value: None,
        properties: BTreeMap::from([(
            cadmpeg_core::nonblank_literal!("expression_native_ref"),
            "engine".to_owned(),
        )]),
        native_ref: None,
    };
    let mut params = vec![param];
    let mut losses = Vec::new();
    super::check(
        &mut params,
        [&[stored], &[]],
        &cadmpeg_ir::units::Tolerances::default(),
        &mut losses,
    );
    let ParameterDefinition::Expression(Expression::Source { tokens, .. }) = &params[0].definition
    else {
        panic!("expected source expression: {:?}", params[0].definition);
    };
    assert!(tokens.is_empty(), "expected empty tokens, got {tokens:?}");
}
