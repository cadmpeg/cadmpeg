// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use cadmpeg_core::json;
use serde_json::Value;

use super::{at, camel, operand, put, restored, rows, selector, snake, take, Form, Operand, Row};

const SCHEMA: &str = include_str!("../../../schemas/cadmpegDesign/schema.usda");

const OPERATIONS: &[(&str, &str, &[&str])] = &[
    ("extrude", "", &[""]),
    ("revolve", "", &[""]),
    ("sweep", "", &[""]),
    ("loft", "", &[""]),
    ("fillet", "", &[""]),
    ("chamfer", "", &[""]),
    ("hole", "", &[""]),
    ("draft", "", &[""]),
    ("primitive", "", &[""]),
    ("pattern", "layout/kind", &["linear", "circular", "mirror"]),
    ("datum", "element/kind", &["axis", "plane", "frame"]),
];

fn every_row() -> Vec<&'static Row> {
    let mut out = Vec::new();
    for (operation, path, kinds) in OPERATIONS {
        for kind in *kinds {
            let mut value = json!({});
            if !path.is_empty() {
                put(&mut value, path, Value::from(*kind));
            }
            out.extend(rows(operation, &value));
        }
        out.extend(selector(operation));
    }
    out
}

/// The declaration of the property of `row` in the committed schema.
fn declaration(row: &Row) -> &'static str {
    let (api, instance) = row.schema.split_once(':').unwrap_or((row.schema, ""));
    let class = SCHEMA
        .split_once(&format!("class \"{api}\" ("))
        .unwrap_or_else(|| panic!("the schema has no class {api}"))
        .1;
    let class = class.split_once("\n}\n").map_or(class, |(body, _)| body);
    let name = if instance.is_empty() {
        row.property
    } else {
        row.property
            .split_once(&format!(":{instance}:"))
            .unwrap_or_else(|| panic!("{} has not the instance {instance}", row.property))
            .1
    };
    let head = format!(" {name} (\n");
    let at = class
        .find(&head)
        .unwrap_or_else(|| panic!("{api} has no property {name}"));
    let start = class[..at].rfind('\n').map_or(0, |start| start + 1);
    let end = class[at..]
        .find("\n    )")
        .map_or(class.len(), |end| at + end);
    &class[start..end]
}

#[test]
fn each_row_is_a_property_of_the_committed_schema() {
    for row in every_row() {
        let declared = declaration(row);
        let ty = match row.form {
            Form::Token(_) => "uniform token ",
            Form::Text => "uniform string ",
            Form::LengthDimension | Form::AngleDimension | Form::RatioDimension => "double ",
            Form::CountDimension => "int ",
            Form::BooleanDimension => "bool ",
            Form::Point => "uniform point3d ",
            Form::Direction => "uniform vector3d ",
        };
        assert!(
            declared.trim_start().starts_with(ty),
            "{} is no {ty}: {declared}",
            row.property
        );
        if let Form::Token(tokens) = row.form {
            for token in tokens {
                assert!(
                    declared.contains(&format!("\"{token}\"")),
                    "{} does not allow {token}",
                    row.property
                );
                assert_eq!(camel(&snake(token)), *token);
            }
        }
    }
}

#[test]
fn an_operand_and_its_property_value_are_inverses() {
    let literal = |value: Value| json!({ "kind": "literal", "value": value });
    let triple = json!({ "x": 10.0, "y": 0.0, "z": -5.0 });
    for (form, record, property) in [
        (
            Form::LengthDimension,
            literal(json!(25.0)),
            Operand::Real(2.5),
        ),
        (
            Form::AngleDimension,
            literal(json!(std::f64::consts::PI)),
            Operand::Real(180.0),
        ),
        (Form::CountDimension, literal(json!(3)), Operand::Count(3)),
        (
            Form::BooleanDimension,
            literal(json!(true)),
            Operand::Bool(true),
        ),
        (
            Form::LengthDimension,
            json!({ "kind": "parameter", "value": "p" }),
            Operand::Driven("p".to_owned()),
        ),
        (
            Form::Token(&["throughAll"]),
            json!("through_all"),
            Operand::Token("throughAll".to_owned()),
        ),
        (Form::Text, json!("M6"), Operand::Text("M6".to_owned())),
        (
            Form::Point,
            triple.clone(),
            Operand::Point([1.0, 0.0, -0.5]),
        ),
        (
            Form::Direction,
            triple,
            Operand::Direction([10.0, 0.0, -5.0]),
        ),
    ] {
        let held = operand(form, &record, 10.0);
        assert_eq!(held.as_ref(), Some(&property));
        assert_eq!(restored(form, property, 10.0), record);
    }
}

#[test]
fn a_value_that_the_property_cannot_state_stays_in_the_record() {
    for (form, record) in [
        (Form::Token(&["next"]), json!("last")),
        (Form::Token(&["Next"]), json!("Next")),
        (
            Form::LengthDimension,
            json!({ "kind": "negated", "value": "p" }),
        ),
        (Form::LengthDimension, json!(1.0)),
        (
            Form::BooleanDimension,
            json!({ "kind": "parameter", "value": "p" }),
        ),
        (Form::Point, json!({ "x": 1.0, "y": 2.0 })),
    ] {
        assert_eq!(operand(form, &record, 1.0), None, "{record}");
    }
}

#[test]
fn a_taken_member_leaves_no_empty_structure() {
    let mut record = json!({ "a": { "b": { "c": 1 } }, "list": [{ "d": 2 }] });
    assert_eq!(at(&record, "list/0/d"), Some(&json!(2)));
    assert_eq!(take(&mut record, "a/b/c"), Some(json!(1)));
    assert_eq!(record.get("a"), None);
    assert_eq!(take(&mut record, "a/b/c"), None);
    assert!(put(&mut record, "a/b/c", json!(1)));
    assert_eq!(at(&record, "a/b/c"), Some(&json!(1)));
}

#[test]
fn no_two_rows_of_an_operation_write_one_property_for_one_kind() {
    for (operation, path, kinds) in OPERATIONS {
        for kind in *kinds {
            let mut value = json!({});
            if !path.is_empty() {
                put(&mut value, path, Value::from(*kind));
            }
            let mut seen = BTreeSet::new();
            for row in rows(operation, &value) {
                assert!(
                    seen.insert((row.property, row.path, row.when)),
                    "{operation} states {} twice",
                    row.property
                );
            }
        }
    }
}
