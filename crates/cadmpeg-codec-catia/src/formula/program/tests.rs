// SPDX-License-Identifier: Apache-2.0
//! The statement grammar of rules and its evaluation (`catia.md` §7.3.5).

use std::collections::HashMap;

use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::Value;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::program::Statement;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::FiniteReal;

use super::super::expression::Operand;
use super::Program;

fn id(ordinal: u32) -> ParameterId {
    ParameterId::mint(format!("synthetic:test:parameter#{ordinal}")).expect("identity grammar")
}

fn length(value: f64) -> Value {
    Value::Number {
        value: FiniteReal::new(value).expect("finite"),
        quantity: Quantity::LENGTH,
    }
}

/// The operands `#1_` (LENGTH), `#2_` (LENGTH), `#3_` (Boolean), and `#4_`
/// (Integer), and the entity `#5_` without a value.
fn operands() -> Vec<(String, Operand)> {
    let length = ValueKind::Quantity(Quantity::LENGTH);
    let mut operands = (1..)
        .zip([
            length.clone(),
            length,
            ValueKind::Boolean,
            ValueKind::Integer,
        ])
        .map(|(ordinal, kind)| {
            let reference = ParameterRef {
                target: RefTarget::Parameter(id(ordinal)),
                through: None,
            };
            (format!("#{ordinal}_"), Operand::Parameter(reference, kind))
        })
        .collect::<Vec<_>>();
    operands.push(("#5_".to_owned(), Operand::Unread));
    operands
}

fn read(text: &str) -> Option<Program> {
    let operands = operands();
    let symbols = operands
        .iter()
        .map(|(symbol, operand)| (symbol.as_str(), operand))
        .collect::<HashMap<_, _>>();
    Program::read(text, &symbols, &["#2_", "#3_", "#4_", "#5_"])
}

/// The value of output `#2_` after `text` ran with `#1_` at 3 mm and `#2_` at
/// 1 mm.
fn second(text: &str) -> Option<Value> {
    let outcome = read(text)
        .expect("a covered text")
        .run(&|parameter| match parameter {
            it if *it == id(1) => Some(length(3.0)),
            it if *it == id(2) => Some(length(1.0)),
            _ => None,
        });
    outcome
        .get(&id(2))
        .cloned()
        .unwrap_or_else(|| Some(length(1.0)))
}

#[test]
fn a_later_statement_reads_and_replaces_an_earlier_assignment() {
    assert_eq!(
        second("/* sizes */ #2_ = #1_ + 1mm\r\n#2_ = #2_ * 2;"),
        Some(length(8.0))
    );
}

#[test]
fn a_condition_selects_one_branch() {
    let text = "If #1_ > 5mm { #2_ = 1mm } else if #1_ > 2mm\r\n#2_ = 7mm else { #2_ = 9mm }";
    assert_eq!(second(text), Some(length(7.0)));
    let statements = read(text).unwrap().into_statements().expect("neutral");
    let [Statement::If {
        then, otherwise, ..
    }] = statements.as_slice()
    else {
        panic!("one statement: {statements:?}");
    };
    assert!(matches!(then.as_slice(), [Statement::Assign { .. }]));
    assert!(matches!(otherwise.as_slice(), [Statement::If { .. }]));
}

#[test]
fn an_output_outside_the_taken_path_keeps_its_value() {
    let program = read("if #1_ > 5mm { #2_ = 9mm }").unwrap();
    assert!(program.assigned().contains(&id(2)));
    assert_eq!(second("if #1_ > 5mm { #2_ = 9mm }"), Some(length(1.0)));
}

#[test]
fn a_condition_without_a_value_makes_both_branches_unknown() {
    assert_eq!(second("if #3_ == true { #2_ = 9mm }"), None);
    assert_eq!(
        second("if #3_ == true { #4_ = 9 } #2_ = 2mm"),
        Some(length(2.0))
    );
}

#[test]
fn a_message_and_an_output_without_a_value_keep_the_source_text() {
    for text in [
        "{ #2_ = #1_ Message(\"Too small.\") }",
        "#5_ = #1_ #2_ = #1_",
    ] {
        assert_eq!(second(text), Some(length(3.0)), "{text}");
        assert!(read(text).unwrap().into_statements().is_none(), "{text}");
    }
}

#[test]
fn a_fraction_is_no_value_of_an_integer_output() {
    let run = |text| {
        read(text)
            .unwrap()
            .run(&|_| Some(length(3.0)))
            .remove(&id(4))
            .expect("an assignment")
    };
    assert_eq!(run("#4_ = 7 / 2"), None);
    assert!(run("#4_ = 6 / 2").is_some());
}

#[test]
fn a_text_outside_the_grammar_has_no_statements() {
    for text in [
        "#1_ = 2mm",
        "#2_ == 2mm",
        "#2_ = true",
        "#2_ .Activity = false",
        "if #1_ { #2_ = 1mm }",
        "{ #2_ = 1mm",
        "#2_ = 2.4V",
    ] {
        assert!(read(text).is_none(), "{text}");
    }
    let nested = format!("{}#2_ = 1mm{}", "{".repeat(200), "}".repeat(200));
    assert!(read(&nested).is_none());
}
