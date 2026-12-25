// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::bounds::MAX_EXPRESSION_DEPTH;
use cadmpeg_ir::design::expr::{AddOp, Expression, ExpressionToken, MulOp, Neutral, Node};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::units::Unit;
use cadmpeg_ir::scalar::NonNegativeReal;
use cadmpeg_ir::units::Tolerances;

use super::{read, reference, Equation, Tree};
use crate::history::{Parameter, ParameterKind};

fn parameter(name: &str, kind: ParameterKind, value: f64, equation: &str) -> Parameter {
    Parameter {
        record: 1,
        name: name.to_owned(),
        guid: None,
        kind,
        equation: (!equation.is_empty()).then(|| equation.to_owned()),
        value,
    }
}

fn length(name: &str, value: f64, equation: &str) -> Parameter {
    parameter(name, ParameterKind::Length, value, equation)
}

fn id(at: usize) -> ParameterId {
    ParameterId::try_from(format!("alibre:step:parameter#{}", at + 1)).unwrap()
}

fn equations(parameters: &[Parameter]) -> Vec<Option<Equation>> {
    let ids: Vec<_> = (0..parameters.len()).map(id).collect();
    read(parameters, &ids, &Tolerances::default()).unwrap()
}

/// The equation of a length `X` of `value` beside the lengths `A` of 6 mm and
/// `B` of 4 mm, the angle `T` of 0.5 rad, and the real `K` of 3.
fn beside(text: &str, value: f64) -> Equation {
    equations(&[
        length("A", 6.0, ""),
        length("B", 4.0, ""),
        parameter("T", ParameterKind::Angle, 0.5, ""),
        parameter("K", ParameterKind::Real, 3.0, ""),
        length("X", value, text),
    ])
    .pop()
    .flatten()
    .unwrap()
}

fn name(at: usize) -> Tree {
    Node::Reference(reference(&id(at)))
}

fn number(value: f64) -> Tree {
    Node::Number {
        value: NonNegativeReal::new(value).unwrap(),
        unit: Unit(Vec::new()),
    }
}

#[track_caller]
fn reason(text: &str, value: f64) -> String {
    match beside(text, value) {
        Equation::Kept { reason, .. } => reason,
        Equation::Translated { .. } => panic!("{text} is translated"),
    }
}

#[test]
fn a_parameter_without_text_has_no_equation() {
    assert_eq!(equations(&[length("A", 6.0, "")]), [None]);
}

/// The two forms that `smp_box` stores: `AD_Thickness` and `AD_Thickness/2`.
#[test]
fn a_name_and_a_name_divided_by_a_number_are_read_without_an_assumption() {
    for (text, value, tree) in [
        ("A", 6.0, name(0)),
        ("A/2", 3.0, Node::mul(name(0), MulOp::Divide, number(2.0))),
        (
            " A / 2 ",
            3.0,
            Node::mul(name(0), MulOp::Divide, number(2.0)),
        ),
    ] {
        assert_eq!(
            beside(text, value),
            Equation::Translated {
                expression: Expression::Neutral(Neutral(tree)),
                assumed: false
            },
            "{text}"
        );
    }
}

#[test]
fn other_arithmetic_is_read_where_it_gives_the_stored_value() {
    let product = Node::mul(number(2.0), MulOp::Multiply, name(1));
    for (text, value, tree) in [
        (
            "A*1.5",
            9.0,
            Node::mul(name(0), MulOp::Multiply, number(1.5)),
        ),
        (
            "A+2*B",
            14.0,
            Node::add(name(0), AddOp::Add, product.clone()),
        ),
        (
            "A-(B-A)",
            8.0,
            Node::add(
                name(0),
                AddOp::Subtract,
                Node::add(name(1), AddOp::Subtract, name(0)),
            ),
        ),
        (
            "A/2/K",
            1.0,
            Node::Product {
                first: Box::new(name(0)),
                rest: vec![(MulOp::Divide, number(2.0)), (MulOp::Divide, name(3))],
            },
        ),
    ] {
        assert_eq!(
            beside(text, value),
            Equation::Translated {
                expression: Expression::Neutral(Neutral(tree)),
                assumed: true
            },
            "{text}"
        );
    }
    assert!(matches!(
        beside("-A+1e1*B", 34.0),
        Equation::Translated { assumed: true, .. }
    ));
}

/// The stored value holds 15 digits: 10 mm divided by 3.
#[test]
fn the_digits_that_the_stream_drops_are_no_disagreement() {
    let found = equations(&[
        length("A", 10.0, ""),
        length("X", 3.333_333_333_333_33, "A/3"),
    ]);
    assert!(matches!(found[1], Some(Equation::Translated { .. })));
}

#[test]
fn a_text_that_is_not_arithmetic_of_names_and_numbers_is_kept() {
    for (text, part) in [
        ("sqrt(A)", "the function \"sqrt\""),
        ("A^2", "the mark '^'"),
        ("A+2mm", "the unit or name \"mm\""),
        ("A+2\"", "the mark '\"'"),
        ("A B", "not one expression"),
        ("A/", "not one expression"),
        ("/2", "not one expression"),
        ("(A", "not one expression"),
        ("A)", "not one expression"),
        (".", "the mark '.'"),
        ("C", "no parameter holds the name \"C\""),
        ("a", "no parameter holds the name \"a\""),
        ("A/1e999", "not finite"),
    ] {
        let reason = reason(text, 6.0);
        assert!(reason.contains(part), "{text}: {reason}");
    }
}

#[test]
fn a_tree_that_does_not_give_the_stored_value_is_kept() {
    for (text, value, part) in [
        ("A/2", 6.0, "its value is 3, and the record stores 6"),
        ("A+1", 7.0, "differ in quantity"),
        ("A+T", 6.5, "differ in quantity"),
        ("7", 7.0, "not of the kind"),
        ("A*B", 24.0, "not of the kind"),
        ("K", 3.0, "not of the kind"),
        ("A/(B-B)", 6.0, ""),
    ] {
        let reason = reason(text, value);
        assert!(reason.contains(part), "{text}: {reason}");
    }
}

#[test]
fn a_kept_text_names_its_parameters_in_place() {
    let Equation::Kept { expression, .. } = beside("sin(A)+B", 6.0) else {
        panic!("kept");
    };
    let Expression::Source {
        tokens, unplaced, ..
    } = expression
    else {
        panic!("source text");
    };
    assert_eq!(
        tokens,
        [
            ExpressionToken::Text("sin(".to_owned()),
            ExpressionToken::Reference(reference(&id(0))),
            ExpressionToken::Text(")+".to_owned()),
            ExpressionToken::Reference(reference(&id(1))),
        ]
    );
    assert!(unplaced.is_empty());
}

/// The parameter `A` beside parameters named as a unit and as a function: the
/// text names `A` alone.
#[test]
fn a_kept_text_links_only_the_names_that_stand_as_operands() {
    let kept = |text: &str| {
        let equation = equations(&[
            length("A", 6.0, ""),
            length("mm", 1.0, ""),
            length("sin", 1.0, ""),
            length("Part", 1.0, ""),
            length("X", 9.0, text),
        ])
        .pop()
        .flatten()
        .unwrap();
        let Equation::Kept {
            expression: Expression::Source {
                tokens, unplaced, ..
            },
            ..
        } = equation
        else {
            panic!("{text} is kept");
        };
        assert!(unplaced.is_empty(), "{text}");
        tokens
    };
    let text = |text: &str| ExpressionToken::Text(text.to_owned());
    let a = || ExpressionToken::Reference(reference(&id(0)));
    assert_eq!(kept("sin(A)"), [text("sin("), a(), text(")")]);
    assert_eq!(kept("A+2mm"), [a(), text("+2mm")]);
    assert_eq!(kept("Part.A"), [text("Part.A")]);
    assert_eq!(kept("\"A\""), [text("\"A\"")]);
    assert_eq!(kept("max(A, 2)"), [text("max("), a(), text(", 2)")]);
}

/// `A` followed by a letter outside ASCII is another name than `A`.
#[test]
fn a_name_holds_the_letters_outside_ascii() {
    let found = equations(&[
        length("A", 6.0, ""),
        length("A\u{e9}", 4.0, ""),
        length("X", 4.0, "A\u{e9}"),
        length("Y", 6.0, "A\u{e8}"),
    ]);
    assert_eq!(
        found[2],
        Some(Equation::Translated {
            expression: Expression::Neutral(Neutral(name(1))),
            assumed: false
        })
    );
    let Some(Equation::Kept { expression, reason }) = &found[3] else {
        panic!("kept");
    };
    assert_eq!(reason, "no parameter holds the name \"A\u{e8}\"");
    assert!(matches!(expression, Expression::Source { tokens, .. }
        if matches!(tokens.as_slice(), [ExpressionToken::Text(_)])));
}

/// A source expression holds a text token, so a name alone is text beside its
/// dependency.
#[test]
fn a_kept_name_alone_is_text_with_its_dependency() {
    let Equation::Kept { expression, .. } = beside("A", 7.0) else {
        panic!("kept");
    };
    let Expression::Source {
        tokens, unplaced, ..
    } = expression
    else {
        panic!("source text");
    };
    assert_eq!(tokens, [ExpressionToken::Text("A".to_owned())]);
    assert_eq!(unplaced, [reference(&id(0))]);
}

#[test]
fn a_name_that_two_parameters_hold_names_neither() {
    let found = equations(&[
        length("A", 6.0, ""),
        length("A", 6.0, ""),
        length("X", 6.0, "A"),
    ]);
    let Some(Equation::Kept { expression, reason }) = &found[2] else {
        panic!("kept");
    };
    assert_eq!(reason, "two parameters hold the name \"A\"");
    assert!(
        matches!(expression, Expression::Source { tokens, unplaced, .. }
            if matches!(tokens.as_slice(), [ExpressionToken::Text(_)]) && unplaced.is_empty())
    );
}

/// `A` and `B` name each other, `C` names itself, and `X` names `A` from
/// outside the cycle.
#[test]
fn a_cycle_of_equations_states_no_reference() {
    let found = equations(&[
        length("A", 6.0, "B"),
        length("B", 6.0, "A"),
        length("C", 6.0, "C"),
        length("X", 6.0, "A"),
    ]);
    for equation in &found[..3] {
        let Some(Equation::Kept { expression, reason }) = equation else {
            panic!("kept");
        };
        assert!(reason.contains("its own parameter"), "{reason}");
        assert!(
            matches!(expression, Expression::Source { tokens, unplaced, .. }
                if matches!(tokens.as_slice(), [ExpressionToken::Text(_)]) && unplaced.is_empty())
        );
    }
    assert!(matches!(found[3], Some(Equation::Translated { .. })));
}

/// `X` is named by the cycle of `A` and `B` and names the cycle of `C` and
/// `D`, and depends on itself through neither.
#[test]
fn an_equation_between_two_cycles_is_read() {
    let found = equations(&[
        length("A", 6.0, "B+X-X"),
        length("B", 6.0, "A"),
        length("C", 6.0, "D"),
        length("D", 6.0, "C"),
        length("X", 6.0, "C"),
    ]);
    for equation in &found[..4] {
        assert!(matches!(equation, Some(Equation::Kept { .. })));
    }
    assert!(matches!(found[4], Some(Equation::Translated { .. })));
}

#[test]
fn a_positive_sign_before_an_operand_is_read() {
    assert!(matches!(
        beside("+A*2", 12.0),
        Equation::Translated { assumed: true, .. }
    ));
}

#[test]
fn an_integer_takes_a_whole_dimensionless_value() {
    let of = |value: i64, stored: f64, text: &str| {
        equations(&[
            parameter("N", ParameterKind::Integer(6), 6.0, ""),
            parameter("M", ParameterKind::Integer(value), stored, text),
        ])
        .pop()
        .flatten()
        .unwrap()
    };
    assert!(matches!(of(3, 3.0, "N/2"), Equation::Translated { .. }));
    assert!(matches!(of(2, 2.0, "N/2"), Equation::Kept { .. }));
    assert!(matches!(of(1, 1.0, "N/4"), Equation::Kept { .. }));
}

#[test]
fn nesting_is_bounded_and_a_long_chain_is_not() {
    let nested = |levels: usize| format!("{}A{}", "(".repeat(levels), ")".repeat(levels));
    assert!(matches!(
        beside(&nested(MAX_EXPRESSION_DEPTH - 1), 6.0),
        Equation::Translated { .. }
    ));
    let signs = |levels: usize| format!("{}A", "-".repeat(levels));
    assert!(matches!(
        beside(&signs(MAX_EXPRESSION_DEPTH - 2), 6.0),
        Equation::Translated { .. }
    ));
    assert!(reason(&signs(MAX_EXPRESSION_DEPTH), 6.0).contains("at most 64 levels"));
    assert!(reason(&signs(30_000), 6.0).contains("at most 64 levels"));
    let chain = format!("A{}", "+A".repeat(4_999));
    assert!(matches!(
        beside(&chain, 30_000.0),
        Equation::Translated { .. }
    ));
}
