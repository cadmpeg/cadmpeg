// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::{FRAC_PI_3, FRAC_PI_4, FRAC_PI_6};

use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::{evaluate, Value as Evaluated};
use cadmpeg_ir::design::expr as ir;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::FiniteReal;

use super::super::formula::{parse, Kind, Path, Python, Scope, Value};
use super::{text, unquantified};

const TOLERANCE: f64 = 1e-12;

/// The operands of the test formulas: 12.5 mm, 0.5, the integer 3, 60 degrees,
/// true, and a text.
const NAMES: [&str; 6] = ["len", "num", "cnt", "ang", "flag", "txt"];

struct Operands;

impl Scope for Operands {
    fn path(&mut self, path: &Path) -> Value {
        let (kind, python) = match path.components.join(".").as_str() {
            "len" => (Kind::Quantity(Quantity::LENGTH), Python::Object),
            "num" => (Kind::Quantity(Quantity::REAL), Python::Unsettled),
            "cnt" => (Kind::Quantity(Quantity::REAL), Python::Int),
            "ang" => (Kind::Quantity(Quantity::ANGLE), Python::Object),
            "flag" => (Kind::Boolean, Python::Int),
            "txt" => (Kind::Text, Python::Object),
            _ => (Kind::Unknown, Python::Object),
        };
        Value::new(kind, python)
    }

    fn range(&mut self, _from: &str, _to: &str) -> Option<Vec<Value>> {
        None
    }

    fn assume_integer(&mut self) {}
}

fn number(value: f64, quantity: Quantity) -> Evaluated {
    Evaluated::Number {
        value: FiniteReal::new(value).unwrap(),
        quantity,
    }
}

fn operand(index: usize) -> Evaluated {
    match NAMES[index] {
        "len" => number(12.5, Quantity::LENGTH),
        "num" => number(0.5, Quantity::REAL),
        "cnt" => number(3.0, Quantity::REAL),
        "ang" => number(FRAC_PI_3, Quantity::ANGLE),
        "flag" => Evaluated::Boolean(true),
        _ => Evaluated::Text("left".to_owned()),
    }
}

fn references() -> Vec<ParameterRef> {
    NAMES
        .iter()
        .map(|name| ParameterRef {
            target: RefTarget::Parameter(
                ParameterId::mint(format!("fcstd:design:parameter#Test:{name}")).unwrap(),
            ),
            through: None,
        })
        .collect()
}

fn neutral(formula: &str) -> Option<String> {
    let node = parse(formula).unwrap_or_else(|unparsed| panic!("{formula:?}: {unparsed:?}"));
    text(&node, &mut Operands, &mut |path| {
        let name = path.components.join(".");
        let index = NAMES.iter().position(|known| *known == name)?;
        Some(format!("${index}"))
    })
}

fn tree(formula: &str) -> ir::Node<ParameterRef> {
    let text = neutral(formula).unwrap_or_else(|| panic!("{formula:?} has no neutral text"));
    ir::parse(&text, &references(), &[]).unwrap_or_else(|error| panic!("{text:?}: {error}"))
}

fn evaluated(formula: &str) -> Evaluated {
    let references = references();
    evaluate(&tree(formula), &mut |reference| {
        let index = references.iter().position(|known| known == reference)?;
        Some(operand(index))
    })
    .unwrap_or_else(|error| panic!("{formula:?}: {error}"))
}

fn check(formula: &str, expected: f64, quantity: Quantity) {
    let Evaluated::Number {
        value,
        quantity: found,
    } = evaluated(formula)
    else {
        panic!("{formula:?} is no number");
    };
    assert_eq!(found, quantity, "{formula:?}");
    assert!(
        (value.get() - expected).abs() <= TOLERANCE * expected.abs().max(1.0),
        "{formula:?}: {} is not {expected}",
        value.get()
    );
}

#[test]
fn a_trigonometric_function_takes_degrees_or_an_angle() {
    for (formula, expected) in [
        ("sin(30)", 0.5),
        ("sin(ang)", 0.75_f64.sqrt()),
        ("cos(60 deg)", 0.5),
        ("cos(num * 120)", 0.5),
        ("tan(45)", 1.0),
    ] {
        check(formula, expected, Quantity::REAL);
    }
}

#[test]
fn an_inverse_trigonometric_function_gives_an_angle() {
    for (formula, expected) in [
        ("asin(num)", FRAC_PI_6),
        ("acos(num)", FRAC_PI_3),
        ("atan(1)", FRAC_PI_4),
        ("atan2(len; len)", FRAC_PI_4),
        ("atan2(1; 0) / 2", FRAC_PI_4),
    ] {
        check(formula, expected, Quantity::ANGLE);
    }
}

#[test]
fn exponentials_logarithms_and_hyperbolic_functions_take_a_real() {
    for (formula, expected) in [
        ("exp(1)", 1.0_f64.exp()),
        ("log(e)", 1.0),
        ("log10(1000)", 3.0),
        ("sinh(num - 1)", (-0.5_f64).sinh()),
        ("cosh(num - 1)", 0.5_f64.cosh()),
        ("tanh(num - 1)", (-0.5_f64).tanh()),
        ("cbrt(8)", 2.0),
        ("cbrt(num - 8.5)", -2.0),
    ] {
        check(formula, expected, Quantity::REAL);
    }
}

#[test]
fn a_rounding_of_a_quantity_rounds_its_number_in_the_internal_unit() {
    for (formula, expected) in [
        ("round(len)", 13.0),
        ("trunc(len)", 12.0),
        ("ceil(len)", 13.0),
        ("floor(len)", 12.0),
        ("floor(-len)", -13.0),
        ("trunc(-len)", -12.0),
        ("round(-len)", -13.0),
        ("abs(-len)", 12.5),
        ("round(1 in + 1 mm)", 26.0),
    ] {
        check(formula, expected, Quantity::LENGTH);
    }
    check("round(ang + 0.2 deg)", FRAC_PI_3, Quantity::ANGLE);
    check("round(2.5)", 3.0, Quantity::REAL);
    check("trunc(-2.5)", -2.0, Quantity::REAL);
}

#[test]
fn powers_and_roots_scale_the_exponents_of_the_unit() {
    check("len ^ 2", 156.25, Quantity::AREA);
    check("pow(len; 1 + 1)", 156.25, Quantity::AREA);
    check("len ^ -1 * len", 1.0, Quantity::REAL);
    check("sqrt(4 mm^2)", 2.0, Quantity::LENGTH);
    check("sqrt(2.25)", 1.5, Quantity::REAL);
    check("2 ^ num", 2.0_f64.sqrt(), Quantity::REAL);
    check("hypot(3 mm; 4 mm)", 5.0, Quantity::LENGTH);
    check("hypot(1; 2; 2)", 3.0, Quantity::REAL);
    check("cath(5 mm; 4 mm)", 3.0, Quantity::LENGTH);
}

#[test]
fn operators_keep_the_precedence_of_the_source() {
    check("-2 ^ 2", 4.0, Quantity::REAL);
    check("2 ^ 3 ^ 2", 64.0, Quantity::REAL);
    check("10 - (4 - 3)", 9.0, Quantity::REAL);
    check("12 / (3 * 2)", 2.0, Quantity::REAL);
    check("12 / 3 * 2", 8.0, Quantity::REAL);
    check("(1 + 2) * len", 37.5, Quantity::LENGTH);
    check("len / mm", 12.5, Quantity::REAL);
}

#[test]
fn an_aggregate_of_values_keeps_their_quantity() {
    check("min(len; 4 mm)", 4.0, Quantity::LENGTH);
    check("max(1; 2; cnt)", 3.0, Quantity::REAL);
    check("sum(1 mm; 2 mm; len)", 15.5, Quantity::LENGTH);
    check("average(1; 2 - 4)", -0.5, Quantity::REAL);
    check("max(len)", 12.5, Quantity::LENGTH);
}

#[test]
fn comparisons_and_conditionals_take_values_of_one_kind() {
    for (formula, expected) in [
        ("len > 10 mm", true),
        ("len <= 1 cm", false),
        ("cnt == 3", true),
        ("cnt != 3", false),
        ("txt == <<left>>", true),
        ("txt != <<left>>", false),
        ("flag == true", true),
        ("(len > 10 mm) == (cnt < 2)", false),
    ] {
        assert_eq!(
            evaluated(formula),
            Evaluated::Boolean(expected),
            "{formula:?}"
        );
    }
    check("len > 10 mm ? 2 mm : 3 mm", 2.0, Quantity::LENGTH);
    check("num - 0.5 ? 1 : 2", 2.0, Quantity::REAL);
    check("flag ? cnt == 1 ? 5 : 6 : 7", 6.0, Quantity::REAL);
    assert_eq!(
        evaluated("flag ? txt : <<right>>"),
        Evaluated::Text("left".to_owned())
    );
}

#[test]
fn a_boolean_is_a_number_in_arithmetic() {
    check("flag + 1", 2.0, Quantity::REAL);
    check("(1 - 2 * flag) * len", -12.5, Quantity::LENGTH);
    check("not(flag)", 0.0, Quantity::REAL);
    check("and(flag; cnt > 5)", 0.0, Quantity::REAL);
    check("or(cnt > 5; cnt)", 1.0, Quantity::REAL);
}

#[test]
fn a_construct_with_no_proved_neutral_value_has_no_neutral_text() {
    for formula in [
        "cnt % 2",
        "mod(7; 2)",
        "sum(A1:A2)",
        "count(1; 2)",
        "stddev(1; 2)",
        "str(len)",
        "<<a>> + <<b>>",
        "<<a\\nb>>",
        "len > 5",
        "len == 5",
        "len + 1",
        "len ^ num",
        "len ^ 0.5",
        "sqrt(len)",
        "cbrt(len ^ 3)",
        "sin(len)",
        "asin(ang)",
        "exp(len)",
        "atan2(len; 1)",
        "hypot(len; 1)",
        "min(len; 1)",
        "flag ? 1 : 1 mm",
        "len ? 1 : 2",
        "elsewhere + 1 mm",
        "Doc#Sheet.w",
        "nosuch(1)",
        "atan(1; 2)",
        "None",
        "5 V",
    ] {
        assert_eq!(neutral(formula), None, "{formula:?}");
    }
}

#[test]
fn a_text_longer_than_the_limit_is_not_stated() {
    let nested = |depth: usize| format!("{}num{}", "cbrt(".repeat(depth), ")".repeat(depth));
    assert!(neutral(&nested(2)).is_some());
    assert_eq!(neutral(&nested(12)), None);
}

#[test]
fn a_target_with_no_quantity_takes_a_value_of_its_kind() {
    let assigned = |formula: &str, kind: Kind, python: Python, target: Option<&ValueKind>| {
        unquantified(&tree(formula), kind, || python, target)
            .map(|tree| ir::print(&tree).unwrap().text)
    };
    let real = Kind::Quantity(Quantity::REAL);
    let (boolean, integer) = (ValueKind::Boolean, ValueKind::Integer);
    assert_eq!(
        assigned("cnt", real, Python::Int, Some(&boolean)).as_deref(),
        Some("$0 != 0")
    );
    assert_eq!(
        assigned("flag", Kind::Boolean, Python::Int, Some(&boolean)).as_deref(),
        Some("$0")
    );
    assert_eq!(
        assigned("cnt + 1", real, Python::Int, Some(&integer)).as_deref(),
        Some("$0 + 1")
    );
    // The rule that makes an integer of another number is not established.
    assert_eq!(
        assigned("num", real, Python::Unsettled, Some(&integer)),
        None
    );
    assert_eq!(
        assigned("txt", Kind::Text, Python::Object, None).as_deref(),
        Some("$0")
    );
    assert_eq!(assigned("num", real, Python::Unsettled, None), None);
}
