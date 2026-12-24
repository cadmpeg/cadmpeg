// SPDX-License-Identifier: Apache-2.0
//! Readings of relation expression text.

use std::collections::HashMap;

use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::{evaluate, Value};
use cadmpeg_ir::design::expr;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::units::{Quantity, ValueKind};

use super::{read, Operand, Reading};

const LENGTH: ValueKind = ValueKind::Quantity(Quantity::LENGTH);
const ANGLE: ValueKind = ValueKind::Quantity(Quantity::ANGLE);
const REAL: ValueKind = ValueKind::Quantity(Quantity::REAL);

/// The parameters of the symbols `#1_` to `#6_`.
fn references() -> Vec<ParameterRef> {
    (1..=6)
        .map(|index| ParameterRef {
            target: RefTarget::Parameter(
                ParameterId::mint(format!("synthetic:test:id#{index}")).expect("identity grammar"),
            ),
            through: None,
        })
        .collect()
}

/// Reads `text` where `#1_` to `#6_` are a length, an angle, a real, an
/// integer, a Boolean, and a text, and `#7_` is an unread operand.
fn reading(text: &str, result: &ValueKind) -> Option<Reading> {
    let kinds = [
        LENGTH,
        ANGLE,
        REAL,
        ValueKind::Integer,
        ValueKind::Boolean,
        ValueKind::Text,
    ];
    let operands = references()
        .into_iter()
        .zip(kinds)
        .map(|(reference, kind)| Operand::Parameter(reference, kind))
        .chain([Operand::Unread])
        .collect::<Vec<_>>();
    let symbols = ["#1_", "#2_", "#3_", "#4_", "#5_", "#6_", "#7_"];
    let operands = symbols
        .into_iter()
        .zip(&operands)
        .collect::<HashMap<_, _>>();
    read(text, &operands, result)
}

fn tree(text: &str, exact: bool) -> Reading {
    let tree = expr::parse(text, &references(), &[]).expect("neutral text");
    Reading::Tree { tree, exact }
}

#[test]
fn each_operator_and_function_has_its_neutral_form() {
    for (text, result, neutral) in [
        ("#1_ /2", LENGTH, "$0 / 2"),
        ("#1_ /2/#4_+.5mm", LENGTH, "$0 / 2 / $3 + 0.5[mm]"),
        ("( #1_ - 2 mm ) * 2.5e1", LENGTH, "($0 - 2[mm]) * 25"),
        ("#1_\u{2212}20MM", LENGTH, "$0 - 20[mm]"),
        ("-2**3**2", REAL, "-(2 ^ (3 ^ 2))"),
        ("sqrt((#1_)**2)", LENGTH, "sqrt($0 ^ 2)"),
        ("log(10)+ln(E)", REAL, "log10(10) + ln(e)"),
        ("mod(7.8,3)", REAL, "mod(trunc(7.8), 3)"),
        ("max(#1_)", LENGTH, "$0"),
        ("min(#1_,2mm,1in)", LENGTH, "min($0, 2[mm], 1[in])"),
        (
            "#1_>2mm ? #1_ ; #1_<1mm ? 1mm ; 2mm",
            LENGTH,
            "if($0 > 2[mm], $0, if($0 < 1[mm], 1[mm], 2[mm]))",
        ),
        (
            "not #5_ and #3_<>1 or #6_==\"a\"",
            ValueKind::Boolean,
            "not $4 and $2 != 1 or $5 == \"a\"",
        ),
        (
            "#5_ == (#3_>1)",
            ValueKind::Boolean,
            "if($4, $2 > 1, not ($2 > 1))",
        ),
        ("\"a\"", ValueKind::Text, "\"a\""),
        ("#4_ *2+int(#3_)", ValueKind::Integer, "$3 * 2 + trunc($2)"),
    ] {
        assert_eq!(reading(text, &result), Some(tree(neutral, true)), "{text}");
    }
}

/// An angle and a dimensionless number are one quantity, in radians.
#[test]
fn an_angle_is_its_number_of_radians() {
    for (text, result, neutral) in [
        ("sin(PI/2)", REAL, "sin(pi / 2 * 1[rad])"),
        ("PI-#2_", ANGLE, "pi * 1[rad] - $1"),
        ("#2_*#1_", LENGTH, "$1 * $0 / 1[rad]"),
        ("max(1,#2_)", ANGLE, "max(1 * 1[rad], $1)"),
        ("cos(#2_)*atan(1)", ANGLE, "cos($1) * atan(1)"),
        ("log(#2_)", REAL, "log10($1 / 1[rad])"),
        ("sqrt(#2_)", REAL, "sqrt($1 / 1[rad])"),
        ("#3_ > 0 ? #2_ ; 0", ANGLE, "if($2 > 0, $1, 0 * 1[rad])"),
    ] {
        assert_eq!(reading(text, &result), Some(tree(neutral, true)), "{text}");
    }
}

#[test]
fn a_construct_without_a_neutral_form_is_opaque() {
    for text in [
        "length(#7_)",
        "#7_.Evaluate(#3_)*1mm",
        "#7_ ->Evaluate(#3_) *1mm",
        "length(#7_,#7_,TRUE) / 5",
        "TRUE ? length(#7_,FALSE) ; 1mm",
        "round(#3_)*#1_",
        "\"a\"+#6_",
        "#6_.Search(\"a\",0)",
        "#7_ > 1 ? 2mm ; 3mm",
        "-(length(#7_)+#1_)/2",
    ] {
        assert_eq!(reading(text, &LENGTH), Some(Reading::Opaque), "{text}");
    }
}

#[test]
fn a_text_outside_the_grammar_or_the_types_has_no_reading() {
    for text in [
        "",
        "#1_ #1_",
        "#8_",
        "2d+0.3mm",
        "`x`",
        "#1_+1rad",
        "#1_+#6_",
        "#1_*#5_",
        "#5_+1",
        "sqrt(#1_)",
        "(#1_)**0.5*1mm",
        "#1_**#4_",
        "((#1_)**2147483647)**2",
        "exp(#1_)*1mm",
        "abs(#5_)",
        "atan(#1_)",
        "max()",
        "max(#1_,1)",
        "sin(1,2)*1mm",
        "1 ? #1_ ; #1_",
        "#5_ ? #1_ ; 1",
        "#5_ ? #1_ : #1_",
        "not #1_",
        "#1_ or #5_",
        "(1 < 2 < 3) ? 1mm ; 2mm",
        "(#5_ >= #5_) ? 1mm ; 2mm",
        "\"open",
        "#1_.5",
        "#3_",
    ] {
        assert_eq!(reading(text, &LENGTH), None, "{text}");
    }
}

/// The source states no rule for the integer that a real result gives.
#[test]
fn a_real_result_of_an_integer_is_not_exact() {
    for (text, neutral, exact) in [
        ("#3_", "$2", false),
        ("#4_/2", "$3 / 2", false),
        ("#4_+1", "$3 + 1", true),
        ("max(#4_,ceil(#3_))", "max($3, ceil($2))", true),
        ("#4_*0.5", "$3 * 0.5", false),
    ] {
        assert_eq!(
            reading(text, &ValueKind::Integer),
            Some(tree(neutral, exact)),
            "{text}"
        );
    }
}

#[test]
fn an_identity_has_the_value_of_its_function() {
    for (text, expected) in [
        ("sinh(1.5)", 1.5_f64.sinh()),
        ("cosh(1.5)", 1.5_f64.cosh()),
        ("tanh(0.5)", 0.5_f64.tanh()),
        ("asinh(1.5)", 1.5_f64.asinh()),
        ("acosh(1.5)", 1.5_f64.acosh()),
        ("atanh(0.5)", 0.5_f64.atanh()),
        ("LinearInterpolation(2,10,0.25)", 4.0),
        ("CubicInterpolation(2,10,0.25)", 3.25),
        ("mod(-7.5,3)", -1.0),
        ("log(100)", 2.0),
    ] {
        let Some(Reading::Tree { tree, exact: true }) = reading(text, &REAL) else {
            panic!("a tree: {text}");
        };
        let Ok(Value::Number { value, .. }) = evaluate(&tree, &mut |_| None) else {
            panic!("a number: {text}");
        };
        assert!(
            (value.get() - expected).abs() <= 1e-12 * expected.abs(),
            "{text}: {} != {expected}",
            value.get()
        );
    }
}

#[test]
fn nesting_and_arguments_are_bounded() {
    for (count, accepted) in [(128, true), (129, false)] {
        let signs = format!("{}#1_", "+".repeat(count));
        assert_eq!(
            reading(&signs, &LENGTH),
            accepted.then(|| tree("$0", true)),
            "{count}"
        );
        let branches = format!("{}1{}", "true ? ".repeat(count), " ; 1".repeat(count));
        assert_eq!(reading(&branches, &REAL).is_some(), accepted, "{count}");
        let arguments = format!("max({})", vec!["1"; count].join(","));
        assert_eq!(reading(&arguments, &REAL).is_some(), accepted, "{count}");
    }
}

#[test]
fn a_tree_that_a_document_cannot_hold_is_not_exact() {
    for (count, held) in [(63, true), (64, false)] {
        let signs = format!("{}#1_", "-".repeat(count));
        assert!(
            matches!(
                reading(&signs, &LENGTH),
                Some(Reading::Tree { exact, .. }) if exact == held
            ),
            "{count}"
        );
    }
    let nested = format!("{}1{}", "sinh(".repeat(40), ")".repeat(40));
    assert_eq!(reading(&nested, &REAL), Some(Reading::Opaque));
}
