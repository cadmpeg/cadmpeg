// SPDX-License-Identifier: Apache-2.0
//! Tests of the text of an equation.

use cadmpeg_ir::design::expr::{AddOp, MulOp};

use super::{names, parse, quoted, quoted_name, tokens, Function, Name, Tree};

fn tree(text: &str) -> Option<Tree<'_, String>> {
    parse(tokens(text).map(|token| token?.1.resolved(|name| Some(name.into_owned()))))
}

fn name(text: &str) -> Tree<'static, String> {
    Tree::Name(text.to_owned())
}

#[track_caller]
fn spelled(equation: &str) -> Vec<String> {
    let names = names(equation).expect("closed quotes");
    names
        .into_iter()
        .map(|name| name.text.into_owned())
        .collect()
}

#[test]
fn a_run_of_operators_of_one_rank_is_one_node() {
    let word = Tree::Word;
    assert_eq!(
        tree("\"L\" - 2 * 3mm / \"a \"\"b\"\"\" + 1.5e-3"),
        Some(Tree::Sum(
            Box::new(name("L")),
            vec![
                (
                    AddOp::Subtract,
                    Tree::Product(
                        Box::new(word("2")),
                        vec![
                            (MulOp::Multiply, word("3mm")),
                            (MulOp::Divide, name("a \"b\""))
                        ]
                    )
                ),
                (AddOp::Add, word("1.5e-3")),
            ]
        ))
    );
}

#[test]
fn a_sign_is_outside_a_power_and_an_exponent_holds_its_sign() {
    let word = Tree::Word;
    assert_eq!(
        tree("-x ^ -2"),
        Some(Tree::Negate(Box::new(Tree::Power(Box::new([
            word("x"),
            Tree::Negate(Box::new(word("2")))
        ])))))
    );
    assert_eq!(tree("+ +x"), Some(word("x")));
}

#[test]
fn a_function_takes_comparisons_as_its_arguments() {
    let word = Tree::Word;
    assert_eq!(
        tree("IIF(a >= 1, <MOD-DIAM> 4, (b))"),
        Some(Tree::Call(
            Function::Iif,
            vec![
                Tree::Comparison(Box::new([word("a"), word("1")]), ">="),
                Tree::Display("4"),
                word("b"),
            ]
        ))
    );
}

#[test]
fn text_that_is_no_equation_has_no_tree() {
    for text in [
        "",
        "1 +",
        "* 2",
        "1 2",
        "\"L\" \"B\"",
        "(1",
        "1)",
        "f(1)",
        "abs()",
        "a < b < c",
        "\"L",
        "2 * \"L",
        "<MOD-DIAM>\"L\"",
    ] {
        assert_eq!(tree(text), None, "{text}");
    }
}

#[test]
fn nesting_past_the_limit_has_no_tree() {
    let nested = |depth: usize| "(".repeat(depth) + "1" + &")".repeat(depth);
    assert_eq!(tree(&nested(63)), Some(Tree::Word("1")));
    assert_eq!(tree(&nested(64)), None);
    assert!(tree(&("-".repeat(63) + "1")).is_some());
    assert_eq!(tree(&("-".repeat(64) + "1")), None);
    assert!(tree(&("1".to_owned() + &" - 1".repeat(1000))).is_some());
}

#[test]
fn a_quoted_name_is_read_as_it_is_written() {
    for name in ["D1@Sketch1", "a \"b\"", "\"", "Höhe"] {
        let text = quoted(name) + " * 2";
        let (read, after) = quoted_name(&text).unwrap();
        assert_eq!((&*read, after), (name, " * 2"));
    }
    assert_eq!(quoted_name("\"a\"\""), None);
    assert_eq!(quoted_name("a\"b\""), None);
}

#[test]
fn an_empty_quoted_run_is_not_a_parameter_reference() {
    let read = names("\"\" + Width").expect("closed quotes");
    assert_eq!(spelled("\"\" + Width"), ["Width"]);
    assert!(!read.iter().any(Name::is_definite));

    let named = names("\"D1@Sketch1\"").expect("closed quotes");
    assert_eq!(spelled("\"D1@Sketch1\""), ["D1@Sketch1"]);
    assert!(named.iter().all(Name::is_definite));
}

#[test]
fn subtraction_separates_unquoted_parameter_references() {
    assert_eq!(
        spelled("D1@Sketch1-D2@Sketch1"),
        ["D1@Sketch1", "D2@Sketch1"]
    );
}

#[test]
fn a_name_holds_each_letter_of_any_script() {
    let text = "2 * D1@草图1 + Höhe";
    assert_eq!(spelled(text), ["D1@草图1", "Höhe"]);
    let names = names(text).unwrap();
    assert_eq!(&text[names[0].at.clone()], "D1@草图1");
}

#[test]
fn a_number_a_constant_and_a_function_are_no_names() {
    assert_eq!(
        spelled("4 + 1.5e-3mm * PI - sin (abs) + true, sqr"),
        ["abs", "sqr"]
    );
}

#[test]
fn a_name_with_other_letter_case_reaches_its_parameter() {
    let mut names = super::ParameterNames::default();
    let id = cadmpeg_ir::design::ids::ParameterId::mint("sldprt:model:parameter#1")
        .expect("parameter id");
    names.insert(
        &id,
        &super::Naming {
            name: "Width",
            equation_id: None,
            feature: None,
            feature_name: None,
            global: true,
        },
    );
    assert_eq!(names.resolve("width", None), Some(&id));
}
