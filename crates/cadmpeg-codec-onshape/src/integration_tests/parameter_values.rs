// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::indexing_slicing, clippy::panic)]
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

use crate::reader::id;
use crate::test_support::projection::{base_fixture, variable, with_variables};
use crate::test_support::review;

#[test]
fn variable_reassignment_keeps_each_expression_and_binds_the_preceding_assignment() {
    let bytes = with_variables(
        &base_fixture(),
        &[
            variable("first", "span", "LENGTH", "lengthValue", "7 mm"),
            variable("second", "span", "LENGTH", "lengthValue", "#span + 3 mm"),
            variable("consumer", "reach", "LENGTH", "lengthValue", "#span * 2"),
        ],
        |_| {},
    );
    let result = crate::test_support::review::decode(&bytes);
    let parameters = &result.ir().design.parameters;
    for (native, preceding) in [
        ("first", None),
        ("second", Some("first")),
        ("consumer", Some("second")),
    ] {
        let parameter = parameters
            .iter()
            .find(|parameter| parameter.id.as_str() == id("parameter", native))
            .unwrap();
        assert!(parameter.value.is_none());
        if let Some(preceding) = preceding {
            let wire = json::to_value(&parameter.definition).unwrap();
            assert_eq!(
                wire["value"]["value"]["refs"][0]["target"]["value"],
                id("parameter", preceding)
            );
        } else {
            assert!(parameter.unit.is_some());
        }
    }
    crate::test_support::review::validate(result);
}

#[test]
fn assigned_variable_ignores_measurements_and_checks_the_value_alias() {
    for same_expression in [true, false] {
        let mut assignment = variable("assigned", "span", "LENGTH", "lengthValue", "7 mm");
        assignment["parameters"]
            .as_array_mut()
            .unwrap()
            .extend([
                json!({"parameterId":"measurementMode","value":"DISTANCE"}),
                json!({"parameterId":"distance","expression":"19 mm"}),
                json!({"parameterId":"value","expression":if same_expression { "7 mm" } else { "8 mm" }}),
            ]);
        let bytes = with_variables(&base_fixture(), &[assignment], |_| {});
        let (_, report) = super::bundle::read(&bytes).unwrap();
        for key in ["measurementMode", "distance"] {
            assert!(!report
                .losses()
                .iter()
                .any(|loss| { loss.detail.starts_with(&format!("parameter {key} ")) }));
        }
        assert_eq!(
            report
                .losses()
                .iter()
                .any(|loss| loss.detail.starts_with("parameter value ")),
            !same_expression
        );
    }
}

#[test]
fn refused_assignment_blocks_consumers_until_a_later_read_assignment() {
    let stored = |native, expression, value| {
        let mut assignment = variable(native, "span", "LENGTH", "lengthValue", expression);
        let quantity = crate::test_support::review::parameter(&mut assignment, "lengthValue");
        quantity["value"] = json!(value);
        quantity["units"] = json!("mm");
        assignment
    };
    for invalid in ["unsupported", "missing-name", "repeated-name"] {
        let mut refused = variable(
            "refused",
            "span",
            "LENGTH",
            "lengthValue",
            "unsupported(4 mm)",
        );
        if invalid == "missing-name" {
            refused["parameters"]
                .as_array_mut()
                .unwrap()
                .retain(|parameter| parameter["parameterId"] != "name");
        }
        if invalid == "repeated-name" {
            refused["parameters"]
                .as_array_mut()
                .unwrap()
                .push(json!({"parameterId":"name","value":"span"}));
        }
        let bytes = with_variables(
            &base_fixture(),
            &[
                stored("first", "4 mm", 4.0),
                variable(
                    "first-consumer",
                    "firstRead",
                    "LENGTH",
                    "lengthValue",
                    "#span",
                ),
                refused,
                variable("blocked", "blockedRead", "LENGTH", "lengthValue", "#span"),
                stored("last", "9 mm", 9.0),
                variable(
                    "last-consumer",
                    "lastRead",
                    "LENGTH",
                    "lengthValue",
                    "#span",
                ),
            ],
            |_| {},
        );
        let (model, report) = super::bundle::read(&bytes).unwrap();
        let blocked: Vec<_> = report
            .losses()
            .iter()
            .filter(|loss| loss.detail.contains("unresolved latest binding"))
            .collect();
        assert_eq!(blocked.len(), 1, "{:?}", report.losses());
        assert!(blocked[0].detail.contains("blocked"));
        for (consumer, assignment) in [("first-consumer", "first"), ("last-consumer", "last")] {
            let parameter = model
                .ir
                .design
                .parameters
                .iter()
                .find(|parameter| parameter.id.as_str() == id("parameter", consumer))
                .unwrap();
            let wire = json::to_value(&parameter.definition).unwrap();
            assert_eq!(
                wire["value"]["value"]["refs"][0]["target"]["value"],
                id("parameter", assignment)
            );
        }
    }
}

#[test]
fn valid_reassignment_drives_the_consuming_extrude_with_the_latest_value() {
    use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
    use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
    use cadmpeg_ir::design::expr_eval::{evaluate, Value};
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
    use cadmpeg_ir::design::units::Quantity;

    fn expression(parameter: &DesignParameter) -> &Node<ParameterRef> {
        let ParameterDefinition::Expression(Expression::Neutral(Neutral(tree))) =
            &parameter.definition
        else {
            panic!("expected a neutral parameter expression");
        };
        tree
    }

    let fixture = crate::test_support::fixture("plate-fillet");
    let bytes = review::edit(&fixture, |path, response| {
        if !path.ends_with("features.json") {
            return;
        }
        let features = response["features"].as_array_mut().unwrap();
        review::parameter(&mut features[1], "depth")["expression"] = json!("#span");
        features.insert(1, review::variable("span", "replacement", "LENGTH", "2 mm"));
        features.insert(1, review::variable("span", "original", "LENGTH", "1 mm"));
    });
    let result = review::decode(&bytes);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("unresolved latest binding")));
    let design = &result.ir().design;
    let replacement = design
        .parameters
        .iter()
        .find(|parameter| parameter.id.as_str() == id("parameter", "replacement"))
        .unwrap();
    let latest = evaluate(expression(replacement), &mut |_| None).unwrap();
    let extrude = design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::Extrude(extrude) => Some(extrude),
            _ => None,
        })
        .unwrap();
    let Some(Span::Between { end, .. }) = &extrude.span else {
        panic!("expected an extrusion with a blind end");
    };
    let Limit::Amount(Dimension::Parameter(depth)) = end.as_ref() else {
        panic!("expected a parameter-driven extrusion depth");
    };
    let depth = design
        .parameters
        .iter()
        .find(|parameter| &parameter.id == depth)
        .unwrap();
    let value = evaluate(expression(depth), &mut |reference| {
        matches!(&reference.target, RefTarget::Parameter(id) if id == &replacement.id)
            .then(|| latest.clone())
    })
    .unwrap();
    assert!(matches!(
        value,
        Value::Number { value, quantity }
            if quantity == Quantity::LENGTH && (value.get() - 2.0).abs() < 1e-12
    ));
    review::validate(result);
}
