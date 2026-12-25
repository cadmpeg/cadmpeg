// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::json;
use serde_json::Value;

use super::{dropped_edits, replay_expressions, unwritten_edits, Comparison, DesignEdit, DOCUMENT};
use crate::design::dimension::{ParameterRef, RefTarget};
use crate::design::expr::{parse, Expression, Neutral};
use crate::design::ids::ParameterId;
use crate::design::parameter::{ParameterDefinition, ParameterValue};
use crate::design::units::{Quantity, ValueKind};
use crate::document::CadIr;
use crate::scalar::FiniteReal;
use crate::test_support::driven_parameter;

fn parameter(name: &str) -> ParameterId {
    ParameterId::try_from(format!("test:edits:parameter#{name}")).unwrap()
}

fn expression(text: &str, refs: &[&str]) -> Expression {
    let refs = refs
        .iter()
        .map(|name| ParameterRef {
            target: RefTarget::Parameter(parameter(name)),
            through: None,
        })
        .collect::<Vec<_>>();
    Expression::Neutral(Neutral(parse(text, &refs, &[]).unwrap()))
}

/// A document of the length parameters `a`, 1 mm, and `b`, which is `a`.
fn two_lengths() -> CadIr {
    let mut ir = CadIr::empty();
    for (name, definition) in [
        ("a", expression("1[mm]", &[])),
        ("b", expression("$0", &["a"])),
    ] {
        let mut length = driven_parameter(
            parameter(name),
            crate::ids::ProductDefinitionId::try_from("test:edits:product-definition#1".to_owned())
                .unwrap(),
        );
        length.kind = Some(ValueKind::Quantity(Quantity::LENGTH));
        length.definition = ParameterDefinition::Expression(definition);
        length.value = Some(ParameterValue::Number(FiniteReal::new(1.0).unwrap()));
        ir.design.parameters.push(length);
    }
    ir
}

/// The path of each difference between two designs of one feature, which
/// holds `read` in one and `stored` in the other.
fn differences(read: &Value, stored: &Value) -> Vec<String> {
    differences_in(DOCUMENT, read, stored)
}

fn differences_in(comparison: Comparison, read: &Value, stored: &Value) -> Vec<String> {
    let design = |held: &Value| json!({"features": [{"id": "boss", "held": held}]});
    let stored = design(stored);
    comparison
        .residue(&design(read), &stored, &stored)
        .iter()
        .map(DesignEdit::path)
        .collect()
}

/// A comparison that visits a shared field twice visits the innermost of
/// these objects 2^40 times.
#[test]
fn deeply_nested_records_are_compared() {
    const DEPTH: usize = 40;
    let nested = |leaf: i32| (0..DEPTH).fold(json!(leaf), |inner, _| json!({"inner": inner}));
    assert_eq!(differences(&nested(1), &nested(1)), Vec::<String>::new());
    assert_eq!(
        differences(&nested(1), &nested(2)),
        [format!(
            "design.features[boss].held{}",
            ".inner".repeat(DEPTH)
        )]
    );
}

#[test]
fn a_field_that_one_record_lacks_is_a_difference() {
    let (with, without) = (json!({"name": "A", "comment": "B"}), json!({"name": "A"}));
    let path = ["design.features[boss].held.comment"];
    assert_eq!(differences(&with, &without), path);
    assert_eq!(differences(&without, &with), path);
}

#[test]
fn a_derived_field_is_no_difference() {
    let current = json!({"name": "A", "status": "current"});
    let stale = json!({"name": "A", "status": "stale"});
    let unstated = json!({"name": "A"});
    for (read, stored) in [
        (&current, &stale),
        (&current, &unstated),
        (&unstated, &current),
    ] {
        assert_eq!(differences(read, stored), Vec::<String>::new());
    }
}

/// A write rounds a length, and rounds no count.
#[test]
fn whole_numbers_differ_by_one() {
    let read_back = Comparison {
        tolerance: 1.0e-9,
        derived: &[],
    };
    let path = ["design.features[boss].held"];
    let (count, next) = (json!(2_000_000_000_u32), json!(2_000_000_001_u32));
    assert_eq!(differences_in(read_back, &count, &next), path);
    let (length, rounded) = (json!(2_000_000_000.5), json!(2_000_000_001.5));
    assert_eq!(
        differences_in(read_back, &length, &rounded),
        Vec::<String>::new()
    );
}

/// `b` cannot name itself through `a`, so `a` takes `b` only after `b` is a
/// number of its own.
#[test]
fn an_expression_waits_for_the_one_that_admits_it() {
    let stored = two_lengths();
    let expressions = vec![
        (parameter("a"), expression("$0", &["b"])),
        (parameter("b"), expression("5[mm]", &[])),
    ];
    let mut replayed = stored.clone();
    let refused = replay_expressions(&mut replayed, expressions.clone()).unwrap();
    assert!(refused.is_empty(), "{refused:?}");
    for (at, (_, expression)) in expressions.into_iter().enumerate() {
        let parameter = &replayed.design.parameters[at];
        assert_eq!(
            parameter.definition,
            ParameterDefinition::Expression(expression)
        );
        assert_eq!(
            parameter.value,
            Some(ParameterValue::Number(FiniteReal::new(5.0).unwrap()))
        );
    }
}

#[test]
fn what_a_replay_does_not_hold_is_named_with_its_field() {
    let stored = two_lengths();
    let mut edited = stored.clone();
    edited
        .edit(&crate::report::strictness::Strictness::default())
        .unwrap()
        .set_parameter_expression(&parameter("a"), expression("2[mm]", &[]))
        .unwrap();
    let mut replayed = stored.clone();
    let refused = replay_expressions(
        &mut replayed,
        vec![
            (parameter("a"), expression("2[mm]", &[])),
            (parameter("b"), expression("1[deg]", &[])),
        ],
    )
    .unwrap();
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].0, parameter("b"));
    assert_eq!(
        unwritten_edits(&edited.design, &stored.design, &replayed.design).unwrap(),
        []
    );

    edited.design.parameters[0].comment = Some("edited".into());
    edited.design.parameters.remove(1);
    let found = unwritten_edits(&edited.design, &stored.design, &replayed.design).unwrap();
    assert_eq!(
        found.iter().map(ToString::to_string).collect::<Vec<_>>(),
        [
            format!("design.parameters[{}].comment", parameter("a")),
            format!("design.parameters[{}] (removed)", parameter("b")),
        ]
    );
    let losses = dropped_edits("TEST", &found);
    assert_eq!(losses.len(), 1, "{losses:#?}");
    assert_eq!(losses[0].code.to_string(), "export/edit.dropped");
}
