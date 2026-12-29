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
        ("7", Dimension::Count, 7.0, None, false),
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

#[test]
fn yard_micron_and_revolution_units_evaluate_and_track_dependencies() {
    use super::{evaluate, stored, Dimension};
    use crate::reader::parameter::{self, Kind, Parameter, Row};
    let mut history = crate::reader::history::History::default();
    let row = cadmpeg_core::json!({"parameterId": "value", "value": 10.0, "units": "millimeter"});
    let var_id = parameter::mint("a").unwrap();
    history.parameters.push(Parameter {
        id: var_id.clone(),
        owner: None,
        name: "a".to_owned(),
        dimension: Dimension::Length,
        value: Some(10.0),
        definition: super::Definition::stated("10 mm".to_owned()),
        kind: Kind::Variable {
            display_unit: Some("mm".to_owned()),
            description: None,
            active: true,
            reference: None,
        },
        row: Row::new(&row, Dimension::Length, 0, 0),
    });
    for (source, dimension, expected, unit) in [
        ("1 yd", Dimension::Length, 914.4, "yd"),
        ("1 yard", Dimension::Length, 914.4, "yd"),
        ("500 um", Dimension::Length, 0.5, "um"),
        ("500 micron", Dimension::Length, 0.5, "um"),
        ("500 micrometer", Dimension::Length, 0.5, "um"),
        ("2 rev", Dimension::Angle, 4.0 * std::f64::consts::PI, "rev"),
        (
            "0.5 revolution",
            Dimension::Angle,
            std::f64::consts::PI,
            "rev",
        ),
    ] {
        let evaluated =
            evaluate(source, dimension, &history).unwrap_or_else(|e| panic!("{source}: {e}"));
        assert!(
            (evaluated.value - expected).abs() < 1e-9,
            "{source}: got {} expected {expected}",
            evaluated.value
        );
        assert_eq!(evaluated.display_unit.as_deref(), Some(unit), "{source}");
    }
    let dependent = evaluate("#a + 500 um", Dimension::Length, &history)
        .unwrap_or_else(|e| panic!("#a + 500 um: {e}"));
    assert!((dependent.value - 10.5).abs() < 1e-9);
    assert_eq!(dependent.dependencies, vec![var_id]);
    for (unit_word, dimension, expected) in [
        ("yard", Dimension::Length, 914.4),
        ("micron", Dimension::Length, 0.001),
        ("micrometer", Dimension::Length, 0.001),
        ("revolution", Dimension::Angle, std::f64::consts::TAU),
    ] {
        let param = cadmpeg_core::json!({"value": 1.0, "units": unit_word});
        let got = stored(&param, dimension).unwrap_or_else(|| panic!("stored {unit_word}"));
        assert!((got - expected).abs() < 1e-9, "{unit_word}: {got}");
    }
}
