// SPDX-License-Identifier: Apache-2.0

#[test]
fn variable_arithmetic_refuses_forward_references_wrong_units_and_excessive_nesting() {
    use super::{evaluate, Dimension};
    let history = crate::reader::history::History::default();
    for source in ["#missing", "1 mm + 2 deg", "1 mm / 0", "sin(2 mm)"] {
        assert!(
            evaluate(source, Dimension::Length, &history).is_err(),
            "{source}"
        );
    }
    let nested = format!("{}1 mm{}", "-(".repeat(100), ")".repeat(100));
    assert!(evaluate(&nested, Dimension::Length, &history).is_err());
    let grouped = format!("{}1 mm{}", "(".repeat(100), ")".repeat(100));
    assert_eq!(
        evaluate(&grouped, Dimension::Length, &history)
            .unwrap()
            .value,
        1.0
    );
    assert_eq!(
        evaluate("2 * (3 mm + 1 cm)", Dimension::Length, &history)
            .unwrap()
            .value,
        26.0
    );
}

#[test]
fn a_value_is_that_of_the_operators_signs_and_units_of_its_text() {
    use super::{evaluate, Dimension};
    let history = crate::reader::history::History::default();
    for (source, dimension, value, unit, computed) in [
        ("+.5 inch", Dimension::Length, 12.7, Some("in"), false),
        ("5. mm", Dimension::Length, 5.0, Some("mm"), false),
        ("foot", Dimension::Length, 304.8, Some("ft"), false),
        ("1.5e1mm", Dimension::Length, 15.0, Some("mm"), false),
        (
            "-2 cm + -(1 mm)",
            Dimension::Length,
            -21.0,
            Some("cm"),
            true,
        ),
        (
            "3 mm * 4 mm / 2 mm",
            Dimension::Length,
            6.0,
            Some("mm"),
            true,
        ),
        ("3 mm / 2 mm", Dimension::Scalar, 1.5, Some("mm"), true),
        ("7", Dimension::Scalar, 7.0, None, false),
    ] {
        let read = evaluate(source, dimension, &history).unwrap();
        assert!(
            (read.value - value).abs() < 1e-12,
            "{source}: {}",
            read.value
        );
        assert_eq!(read.display_unit.as_deref(), unit, "{source}");
        assert_eq!(read.computed, computed, "{source}");
    }
    for source in [
        "", "+", "1 2", "1 mm 2", "2 * / 3", "3e mm", "1.2.3", "2 ^ 3", "(1", "1e999",
    ] {
        assert!(
            evaluate(source, Dimension::Scalar, &history).is_err(),
            "{source}"
        );
    }
}

#[test]
fn a_variable_spans_its_mark_and_its_qualified_name() {
    let source = "sin(#a) + # table.b.c - #1";
    let found = super::variables(source)
        .map(|(span, name)| (&source[span], name))
        .collect::<Vec<_>>();
    assert_eq!(found, [("#a", "a"), ("# table.b", "table.b")]);
}
