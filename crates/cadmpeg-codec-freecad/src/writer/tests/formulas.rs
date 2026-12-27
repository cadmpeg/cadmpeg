// SPDX-License-Identifier: Apache-2.0
//! Neutral formulas in the expression language of `FreeCAD`.

use std::fs;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken};
use cadmpeg_ir::design::expr_eval::{evaluate, Value};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::Quantity;

use super::live::{freecad_cli_path, output_directory, run_script};
use super::parametric::{
    authored_design, check_native_redecode, expect_bodies_without_history, formula, losses_of,
    xml_text,
};
use crate::FcstdCodec;

pub(super) fn cell_content(bytes: &[u8], alias: &str) -> String {
    let xml = xml_text(bytes);
    let document = roxmltree::Document::parse(&xml).expect("valid Document.xml");
    let cell = document
        .descendants()
        .find(|node| node.has_tag_name("Cell") && node.attribute("alias") == Some(alias))
        .expect("parameter cell");
    cell.attribute("content").expect("cell content").to_owned()
}

/// Neutral formulas of the length `$0`, and the cells that hold them where
/// `A2` holds the length.
const FORMULAS: &[(&str, &str)] = &[
    (
        "if($0 > 1[mm], max($0, 3[mm]), 2[mm])",
        "=((A2 > 1 mm) ? max(A2; 3 mm) : 2 mm)",
    ),
    (
        "if($0 > 1[mm] and not ($0 == 3[mm]), $0, 2[mm])",
        "=((((A2 > 1 mm) ? ((((A2 == 3 mm) ? 0 : 1) == 1) ? 1 : 0) : 0) == 1) ? A2 : 2 mm)",
    ),
    (
        "if($0 < 1[mm] or $0 >= 2[mm], $0, 5[mm])",
        "=((((A2 < 1 mm) ? 1 : ((A2 >= 2 mm) ? 1 : 0)) == 1) ? A2 : 5 mm)",
    ),
    ("abs(sin(30[deg])) * $0", "=(abs(sin(30 deg)) * A2)"),
    ("mod($0, 3[mm])", "=(A2 - trunc(A2 / 3 mm) * 3 mm)"),
    (
        "5[mm] + mod(-$0, 3[mm])",
        "=(5 mm + (-(A2) - trunc(-(A2) / 3 mm) * 3 mm))",
    ),
    ("if(true, $0, 5[mm])", "=((1 == 1) ? A2 : 5 mm)"),
    ("ln(e) * $0", "=(log(e) * A2)"),
    ("ceil($0 / 3[mm]) * 1[mm]", "=(ceil((A2 / 3 mm)) * 1 mm)"),
    (
        "sign($0) * 3[mm]",
        "=(((A2 > -(A2)) ? 1 : ((A2 < -(A2)) ? -1 : 0)) * 3 mm)",
    ),
    ("$0 * (2[kg] / 1[g])", "=(A2 * (2 kg / 1 g))"),
    ("6[mm^2] / $0", "=((6 mm^2) / A2)"),
    (
        "$0 * (6[mm*kg] / 3[mm*kg])",
        "=(A2 * ((6 (mm*kg)) / (3 (mm*kg))))",
    ),
    ("$0 * tan(50[grad])", "=(A2 * tan(50 gon))"),
    ("$0 * tan(30[arcmin])", "=(A2 * tan(30 M))"),
    ("$0 * tan(30[arcsec])", "=(A2 * tan(30 AS))"),
    ("$0 * tan(0.125[rev])", "=(A2 * tan(45 deg))"),
];

fn formula_document(ir: &mut cadmpeg_ir::CadIr, text: &str) -> Vec<u8> {
    ir.design.parameters[0].definition = formula(text, &[&ir.design.parameters[1].id]);
    ir.design.parameters[0].value = None;
    let plan = FcstdCodec.plan(EncodeInput::new(ir, None)).unwrap();
    for code in ["parameter.flattened", "writer.history-omitted"] {
        let losses = losses_of(plan.report(), code);
        assert!(losses.is_empty(), "{text}: {losses:?}");
    }
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn functions_and_conditions_are_written_in_the_freecad_expression_language() {
    let mut ir = authored_design(false);
    for (text, expected) in FORMULAS {
        let bytes = formula_document(&mut ir, text);
        assert_eq!(cell_content(&bytes, "p_1"), *expected, "{text}");
        check_native_redecode(&bytes);
    }
}

#[test]
fn parametric_live_freecad_computes_the_value_of_each_formula() {
    let Some(cli) = freecad_cli_path().expect("valid FreeCAD CLI selection") else {
        return;
    };
    let directory = output_directory("formulas");
    let mut ir = authored_design(false);
    for (index, (text, _)) in FORMULAS.iter().enumerate() {
        let bytes = formula_document(&mut ir, text);
        fs::write(directory.join(format!("{index}.FCStd")), bytes).expect("write the document");
    }
    let output = run_script(
        &cli,
        &directory,
        r#"import FreeCAD as App
import os

directory = os.environ["CADMPEG_FREECAD_DIRECTORY"]
index = 0
while os.path.exists(os.path.join(directory, f"{index}.FCStd")):
    document = App.openDocument(os.path.join(directory, f"{index}.FCStd"))
    sheet = document.getObject("Parameters")
    sheet.touch()
    document.recompute()
    value = sheet.get("p_1")
    print("\nCELL", index, value.Value, *value.Unit.Signature, flush=True)
    App.closeDocument(document.Name)
    index += 1
"#,
    );
    let cells = output
        .lines()
        .filter_map(|line| line.strip_prefix("CELL "))
        .collect::<Vec<_>>();
    assert_eq!(cells.len(), FORMULAS.len(), "{output}");
    let Some(ParameterValue::Number(length)) = ir.design.parameters[1].value else {
        panic!("the length has a value")
    };
    for ((text, _), cell) in FORMULAS.iter().zip(cells) {
        let words = cell.split(' ').collect::<Vec<_>>();
        assert_eq!(words[2..5], ["1", "0", "0"], "{text}: a length: {cell}");
        let ParameterDefinition::Expression(Expression::Neutral(tree)) =
            formula(text, &[&ir.design.parameters[1].id])
        else {
            panic!("a neutral formula")
        };
        let evaluated = evaluate(&tree.0, &mut |_| {
            Some(Value::Number {
                value: length,
                quantity: Quantity::LENGTH,
            })
        });
        let Ok(Value::Number { value, .. }) = evaluated else {
            panic!("{text}: {evaluated:?}")
        };
        let computed: f64 = words[1].parse().expect("a number");
        assert!((computed - value.get()).abs() < 1e-9, "{text}: {cell}");
    }
}

#[test]
fn an_expression_without_a_freecad_form_is_written_as_its_stored_value() {
    let base = authored_design(false);
    let radius = &base.design.parameters[1].id;
    let source = |dialect| {
        ParameterDefinition::Expression(Expression::Source {
            dialect,
            tokens: vec![ExpressionToken::Text("height()".to_owned())],
            unplaced: Vec::new(),
        })
    };
    for (definition, reason) in [
        (source(ExpressionDialect::FreeCad), "Expression::Source"),
        (source(ExpressionDialect::Spreadsheet), "Expression::Source"),
    ] {
        let mut ir = base.clone();
        ir.design.parameters[0].definition = definition;
        ir.design.parameters[1].definition = formula("$0 / 5", &[&base.design.parameters[0].id]);
        let plan = FcstdCodec.plan(EncodeInput::new(&ir, None)).unwrap();
        assert!(losses_of(plan.report(), "writer.history-omitted").is_empty());
        let flattened = losses_of(plan.report(), "parameter.flattened");
        assert_eq!(flattened.len(), 1, "{flattened:?}");
        assert!(flattened[0].contains(ir.design.parameters[0].id.as_str()));
        assert!(flattened[0].contains(reason), "{flattened:?}");
        assert!(!flattened[0].contains(radius.as_str()), "{flattened:?}");
        let mut bytes = Vec::new();
        plan.write_to(&mut bytes).unwrap();
        assert_eq!(cell_content(&bytes, "p_1"), "=10 mm");
        assert_eq!(cell_content(&bytes, "p_2"), "=(A1 / 5)");
        check_native_redecode(&bytes);

        ir.design.parameters[0].value = None;
        expect_bodies_without_history(&ir);
    }
}
