// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::design::expr::{Expression, Neutral, Node, UnaryOp};
use cadmpeg_ir::design::units::{Unit, UnitFactor, UnitSymbol};
use cadmpeg_ir::scalar::NonNegativeReal;

use super::{display_units, literal, DisplayUnits};
use crate::history::ParameterKind;

const CORPUS: DisplayUnits = DisplayUnits {
    length: Some(UnitSymbol::In),
    angle: Some(UnitSymbol::Deg),
};

fn number(
    value: f64,
    symbol: Option<UnitSymbol>,
) -> Node<cadmpeg_ir::design::dimension::ParameterRef> {
    Node::Number {
        value: NonNegativeReal::new(value).unwrap(),
        unit: Unit(
            symbol
                .into_iter()
                .map(|symbol| UnitFactor {
                    symbol,
                    power: std::num::NonZeroI8::new(1).unwrap(),
                })
                .collect(),
        ),
    }
}

/// The units that a stream with these two segments displays.
fn read(length: &str, angle: &str) -> DisplayUnits {
    let text = format!(
        "DATA;#1=MEASUREMENTFORMATPAIR('Distance Format',#2);#2=MEASUREMENTFORMAT((#3));\
         #3=MEASUREMENTSEGMENTFORMAT(10.,.F.,.T.,1,'','',{length},1,.F.);\
         #4=MEASUREMENTFORMATPAIR('Angle Format',#5);#5=MEASUREMENTFORMAT((#6));\
         #6=MEASUREMENTSEGMENTFORMAT(1.,.F.,.T.,1,'','',{angle},1,.F.);ENDSEC;"
    );
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    display_units(&crate::part21::parse(&ctx, text.as_bytes()).unwrap())
}

#[test]
fn a_format_states_a_unit_where_its_suffix_and_scale_agree() {
    let degrees = r"'\X\B0',1,3,0,0.0174532925199433";
    let found = read("'\"',1,3,0,25.4", degrees);
    assert_eq!(found, CORPUS);
    let found = read("'mm',1,3,0,1.", degrees);
    assert_eq!(found.length, Some(UnitSymbol::Mm));
    for other in [
        "'\"',1,3,0,1.",
        "'mm',1,3,0,25.4",
        "'cm',1,3,0,10.",
        "$,1,3,0,1.",
    ] {
        assert_eq!(read(other, degrees).length, None, "{other}");
    }
    for other in [r"'\X\B0',1,3,0,1.", "'rad',1,3,0,1."] {
        assert_eq!(read("'\"',1,3,0,25.4", other).angle, None, "{other}");
    }
}

#[test]
fn a_literal_is_the_shortest_decimal_of_the_display_unit() {
    let inch = Some(UnitSymbol::In);
    let degree = Some(UnitSymbol::Deg);
    for (kind, stored, tree) in [
        (ParameterKind::Length, 7.62, number(0.3, inch)),
        (ParameterKind::Length, 25.4, number(1.0, inch)),
        (ParameterKind::Length, 0.0, number(0.0, inch)),
        (
            ParameterKind::Angle,
            2.094_395_102_393_2,
            number(120.0, degree),
        ),
        (
            ParameterKind::Angle,
            4.712_388_980_384_69,
            number(270.0, degree),
        ),
        (ParameterKind::Real, 0.33, number(0.33, None)),
        (ParameterKind::Integer(1), 1.0, number(1.0, None)),
    ] {
        assert_eq!(
            literal(kind, stored, CORPUS),
            Some(Expression::Neutral(Neutral(tree))),
            "{stored}"
        );
    }
}

#[test]
fn a_document_without_a_display_unit_gives_the_stored_unit() {
    let none = DisplayUnits::default();
    assert_eq!(
        literal(ParameterKind::Length, 15.0, none),
        Some(Expression::Neutral(Neutral(number(
            1.5,
            Some(UnitSymbol::Cm)
        ))))
    );
    assert_eq!(
        literal(ParameterKind::Angle, 0.5, none),
        Some(Expression::Neutral(Neutral(number(
            0.5,
            Some(UnitSymbol::Rad)
        ))))
    );
}

#[test]
fn a_negative_literal_is_a_negated_number() {
    assert_eq!(
        literal(ParameterKind::Length, -25.4, CORPUS),
        Some(Expression::Neutral(Neutral(Node::Unary {
            op: UnaryOp::Negate,
            operand: Box::new(number(1.0, Some(UnitSymbol::In))),
        })))
    );
    assert_eq!(literal(ParameterKind::Length, f64::NAN, CORPUS), None);
}
