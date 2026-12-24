// SPDX-License-Identifier: Apache-2.0
//! The stored forms of a mate limit, and the cause of each one not read.
use crate::test_support::{assembly::*, read_bytes, Charge, Report};
use cadmpeg_core::json;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::{Expression, ExpressionToken};
use cadmpeg_ir::design::ops::shared::{AxisLimits, JointKind};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use serde_json::Value;
use std::path::Path;

const UNRESOLVED: &str = "onshape/assembly.mate-limits-unresolved";
const ASSUMED: &str = "onshape/assembly.mate-limits-assumed";
const TEXT: &str = "onshape/parameter.expression-text";

/// Decodes one mate of `kind` whose feature response states `parameters` and
/// whose evaluated record states `evaluated` as its `mateLimits`.
fn decode(kind: &str, parameters: &Value, evaluated: Value) -> (crate::reader::Model, Report) {
    let mut source = definition();
    let mut limited = mate("limited", kind);
    limited["featureData"]["mateLimits"] = evaluated;
    source["rootAssembly"]["features"] = json!([limited]);
    let bytes = edited(source, |members| {
        members["assemblies/assembly/features.json"]["features"] =
            json!([{"featureId":"limited","parameters":parameters}]);
    });
    let mut report = Report::default();
    let model = read_bytes(Path::new("synthetic.onshape-bundle"), &bytes, &mut report).unwrap();
    let validation = cadmpeg_ir::validate::validate_neutral(&model.ir).unwrap();
    assert!(
        !validation
            .findings
            .iter()
            .any(|finding| finding.severity == cadmpeg_ir::report::Severity::Error),
        "{:?}",
        validation.findings
    );
    (model, report)
}

fn details(report: &Report, code: &str) -> Vec<String> {
    report
        .losses()
        .iter()
        .filter(|loss| loss.states(code, Charge::Any))
        .map(|loss| loss.detail.clone())
        .collect()
}

fn limits(model: &crate::reader::Model) -> &[AxisLimits] {
    let JointKind::Motion { limits, .. } = &joint_of(joint_features(&model.ir)[0]).kind else {
        panic!("expected a motion joint");
    };
    limits
}

/// The parameter that the lower bound of the one translation limit binds.
fn lower(model: &crate::reader::Model) -> &DesignParameter {
    let [AxisLimits::Translation {
        limits: Some(bounds),
        ..
    }] = limits(model)
    else {
        panic!("expected one translation limit: {:?}", limits(model));
    };
    let Some(Dimension::Parameter(id)) = &bounds.min else {
        panic!("expected a bound parameter: {bounds:?}");
    };
    model
        .ir
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id == *id)
        .unwrap()
}

fn enabled(rows: &[Value]) -> Value {
    let mut parameters = vec![json!({"parameterId":"limitsEnabled","value":true})];
    parameters.extend(rows.iter().cloned());
    json!(parameters)
}

#[test]
fn a_bound_with_an_expression_the_reader_does_not_translate_keeps_its_text() {
    for text in ["#travel / 2", "max(1 mm, 2 mm)", "5"] {
        let row = json!({"parameterId":"limitZMin","isNull":false,"expression":text,"value":0.0,"units":""});
        let (model, report) = decode("SLIDER", &enabled(&[row]), json!({}));
        let parameter = lower(&model);
        let ParameterDefinition::Expression(Expression::Source { tokens, .. }) =
            &parameter.definition
        else {
            panic!("{text}: {:?}", parameter.definition);
        };
        assert_eq!(tokens, &[ExpressionToken::Text(text.to_owned())]);
        assert_eq!(parameter.value, None, "{text}");
        assert_eq!(details(&report, TEXT).len(), 1, "{text}");
        assert_eq!(details(&report, ASSUMED).len(), 1, "{text}");
        assert!(details(&report, UNRESOLVED).is_empty(), "{text}");
        assert_eq!(joint_features(&model.ir)[0].unstated, None);
    }
}

#[test]
fn a_bound_keeps_the_number_its_row_states() {
    for (row, number) in [
        (
            json!({"parameterId":"limitZMin","expression":"-5 mm","value":0.0,"units":""}),
            None,
        ),
        (
            json!({"parameterId":"limitZMin","expression":"#travel","value":-0.005,"units":"meter"}),
            Some(-5.0),
        ),
        (
            json!({"parameterId":"limitZMin","value":-0.005,"units":"meter"}),
            Some(-5.0),
        ),
        (
            json!({"parameterId":"limitZMin","expression":" ","value":0.0,"units":"millimeter"}),
            Some(0.0),
        ),
    ] {
        let (model, report) = decode("SLIDER", &enabled(std::slice::from_ref(&row)), json!({}));
        assert!(details(&report, UNRESOLVED).is_empty(), "{row}");
        match (&lower(&model).value, number) {
            (None, None) => {}
            (Some(ParameterValue::Number(value)), Some(number)) => {
                assert!((value.get() - number).abs() < 1e-12, "{row}");
            }
            (value, _) => panic!("{row}: {value:?}"),
        }
    }
}

#[test]
fn each_limit_not_read_is_named_under_its_cause() {
    let quantity = |name: &str, text: &str| json!({"parameterId":name,"isNull":false,"expression":text,"value":0.0,"units":""});
    for (kind, parameters, evaluated, cause, names) in [
        (
            "SLIDER",
            json!([quantity("limitZMin", "1 mm")]),
            json!({}),
            "no switch states whether the bound applies",
            "limitZMin",
        ),
        (
            "SLIDER",
            enabled(&[json!({"parameterId":"limitZMin","value":0.5,"units":""})]),
            json!({}),
            "the bound states neither an expression nor a number with a unit",
            "limitZMin",
        ),
        (
            "SLIDER",
            enabled(&[quantity("limitZMin", "5 deg")]),
            json!({}),
            "the bound measures a length for an angle or an angle for a length",
            "limitZMin",
        ),
        (
            "SLIDER",
            enabled(&[
                json!({"parameterId":"limitZMin","expression":"#turn","value":5.0,"units":"degree"}),
            ]),
            json!({}),
            "the bound measures a length for an angle or an angle for a length",
            "limitZMin",
        ),
        (
            "REVOLUTE",
            enabled(&[
                quantity("limitAxialZMin", "20 deg"),
                quantity("limitAxialZMax", "10 deg"),
            ]),
            json!({}),
            "the lower bound is above the upper bound",
            "limitAxialZMax, limitAxialZMin",
        ),
        (
            "BALL",
            enabled(&[quantity("limitEulerConeAngleMax", "30 deg")]),
            json!({}),
            "a joint limit holds no cone angle",
            "limitEulerConeAngleMax",
        ),
        (
            "SLIDER",
            enabled(&[]),
            json!({"form":1}),
            "the evaluated limits have no known form",
            "mateLimits",
        ),
        (
            "SLIDER",
            json!([{"parameterId":"mateOffsetEnabled","value":true}, quantity("offsetX", "3 mm")]),
            json!({}),
            "the connector frames do not state whether they include the offset",
            "offsetX",
        ),
        (
            "SLIDER",
            enabled(&[quantity("limitTwist", "3 deg")]),
            json!({}),
            "the axis and side of the limit are not known",
            "limitTwist",
        ),
        (
            "SLIDER",
            json!([{"parameterId":"unknownControl","value":false}]),
            json!({}),
            "the meaning of the parameter is not known",
            "unknownControl",
        ),
    ] {
        let (model, report) = decode(kind, &parameters, evaluated);
        let details = details(&report, UNRESOLVED);
        let [detail] = details.as_slice() else {
            panic!("{cause}: {details:?}");
        };
        assert!(detail.contains(&format!("{cause}: {names}")), "{detail}");
        assert!(limits(&model).is_empty(), "{cause}");
        assert!(model.ir.design.parameters.is_empty(), "{cause}");
        assert_eq!(
            joint_features(&model.ir)[0].unstated,
            Some(cadmpeg_ir::topology::Unstated::Members),
            "{cause}"
        );
    }
}

#[test]
fn a_bound_not_read_leaves_the_other_bounds_of_the_mate() {
    let parameters = enabled(&[
        json!({"parameterId":"limitZMin","expression":"1 mm"}),
        json!({"parameterId":"limitZMax","value":0.5,"units":""}),
        json!({"parameterId":"mateOffsetEnabled","value":true}),
        json!({"parameterId":"offsetZ","expression":"#gap","value":0.0}),
    ]);
    let (model, report) = decode("SLIDER", &parameters, json!({}));
    lower(&model);
    let details = details(&report, UNRESOLVED);
    assert_eq!(details.len(), 1);
    assert!(details[0].contains("limitZMax"), "{details:?}");
    assert!(details[0].contains("offsetZ"), "{details:?}");
    assert!(!details[0].contains("limitZMin"), "{details:?}");
}

#[test]
fn values_without_effect_charge_no_limit_loss() {
    for parameters in [
        json!([{"parameterId":"limitsEnabled","value":false},{"parameterId":"limitZMin","expression":"#travel"}]),
        json!([{"parameterId":"mateOffsetEnabled","value":false},{"parameterId":"offsetX","expression":"3 mm","value":0.0}]),
        json!([{"parameterId":"mateOffsetEnabled","value":true},{"parameterId":"offsetX","expression":"0*mm","value":0.0}]),
        json!([{"parameterId":"limitZMin","isNull":true,"expression":"1 mm"}]),
        enabled(&[json!({"parameterId":"limitXMin","expression":"1 mm"})]),
    ] {
        let (model, report) = decode("SLIDER", &parameters, json!({}));
        assert!(details(&report, UNRESOLVED).is_empty(), "{parameters}");
        assert!(details(&report, ASSUMED).is_empty(), "{parameters}");
        assert!(limits(&model).is_empty(), "{parameters}");
    }
}

#[test]
fn a_bound_that_two_lists_state_binds_one_parameter() {
    let rows = enabled(&[json!({"parameterId":"limitZMin","expression":"1 mm"})]);
    let (model, report) = two_lists("SLIDER", &rows, &rows);
    assert!(!details(&report, ASSUMED)[0].contains("differ"));
    assert_eq!(model.ir.design.parameters.len(), 1);
}

/// Decodes a mate of `kind` whose evaluated record states the parameters `first`
/// and whose feature response states `last`.
fn two_lists(kind: &str, first: &Value, last: &Value) -> (crate::reader::Model, Report) {
    let mut source = definition();
    let mut limited = mate("limited", kind);
    limited["parameters"] = first.clone();
    source["rootAssembly"]["features"] = json!([limited]);
    let bytes = edited(source, |members| {
        members["assemblies/assembly/features.json"]["features"] =
            json!([{"featureId":"limited","parameters":last}]);
    });
    let mut report = Report::default();
    let model = read_bytes(Path::new("synthetic.onshape-bundle"), &bytes, &mut report).unwrap();
    (model, report)
}

#[test]
fn lists_that_differ_read_the_last_one_and_name_the_parameter() {
    let bound = |millimetres: f64| json!({"parameterId":"limitZMin","value":millimetres,"units":"millimeter"});
    let (model, report) = two_lists("SLIDER", &enabled(&[bound(1.0)]), &enabled(&[bound(2.0)]));
    let Some(ParameterValue::Number(value)) = &lower(&model).value else {
        panic!("expected a number");
    };
    assert!((value.get() - 2.0).abs() < 1e-12);
    let assumed = details(&report, ASSUMED);
    assert_eq!(assumed.len(), 1);
    assert!(
        assumed[0].contains("the last one is read: limitZMin"),
        "{assumed:?}"
    );

    let off = json!([{"parameterId":"limitsEnabled","value":false}, bound(1.0)]);
    let (model, report) = two_lists("SLIDER", &enabled(&[bound(1.0)]), &off);
    assert!(limits(&model).is_empty());
    let assumed = details(&report, ASSUMED);
    assert_eq!(assumed.len(), 1);
    assert!(
        assumed[0].contains("the last one is read: limitsEnabled"),
        "{assumed:?}"
    );
}

#[test]
fn a_last_row_that_states_no_quantity_leaves_none_from_an_earlier_list() {
    let quantity = |name: &str, unset: bool, text: &str| json!({"parameterId":name,"isNull":unset,"expression":text,"value":0.0,"units":""});
    let offsets = |row: Value| json!([{"parameterId":"mateOffsetEnabled","value":true}, row]);
    for (kind, first, last, name) in [
        (
            "BALL",
            enabled(&[quantity("limitEulerConeAngleMax", false, "30 deg")]),
            enabled(&[quantity("limitEulerConeAngleMax", true, "30 deg")]),
            "limitEulerConeAngleMax",
        ),
        (
            "SLIDER",
            enabled(&[quantity("limitZMin", false, "1 mm")]),
            enabled(&[quantity("limitZMin", true, "1 mm")]),
            "limitZMin",
        ),
        (
            "SLIDER",
            offsets(quantity("offsetX", false, "3 mm")),
            offsets(quantity("offsetX", false, "0 mm")),
            "offsetX",
        ),
    ] {
        let (model, report) = two_lists(kind, &first, &last);
        assert!(details(&report, UNRESOLVED).is_empty(), "{name}");
        assert!(limits(&model).is_empty(), "{name}");
        assert_eq!(joint_features(&model.ir)[0].unstated, None, "{name}");
        let assumed = details(&report, ASSUMED);
        assert_eq!(assumed.len(), 1, "{name}");
        assert!(
            assumed[0].contains(&format!("the last one is read: {name}")),
            "{assumed:?}"
        );
    }
}

#[test]
fn a_restated_parameter_that_is_not_read_charges_no_assumption() {
    let quantity = |name: &str, text: &str| json!({"parameterId":name,"isNull":false,"expression":text,"value":0.0,"units":""});
    for (kind, first, last, name) in [
        (
            "SLIDER",
            json!([quantity("limitZMin", "1 mm")]),
            json!([quantity("limitZMin", "2 mm")]),
            "limitZMin",
        ),
        (
            "BALL",
            enabled(&[quantity("limitEulerConeAngleMax", "30 deg")]),
            enabled(&[quantity("limitEulerConeAngleMax", "40 deg")]),
            "limitEulerConeAngleMax",
        ),
        (
            "SLIDER",
            enabled(&[quantity("limitZMin", "1 mm"), quantity("limitZMax", "4 mm")]),
            enabled(&[quantity("limitZMin", "5 mm"), quantity("limitZMax", "4 mm")]),
            "limitZMin",
        ),
        (
            "SLIDER",
            json!([quantity("offsetX", "0 mm")]),
            json!([quantity("offsetX", "3 mm")]),
            "offsetX",
        ),
    ] {
        let (_, report) = two_lists(kind, &first, &last);
        let unresolved = details(&report, UNRESOLVED);
        assert_eq!(unresolved.len(), 1, "{name}");
        assert!(unresolved[0].contains(name), "{unresolved:?}");
        assert!(details(&report, ASSUMED).is_empty(), "{name}");
    }
}

#[test]
fn a_bound_field_beside_a_row_of_its_name_is_named() {
    let mut source = definition();
    let mut limited = mate("limited", "SLIDER");
    limited["featureData"]["limitZMin"] = json!(0.002);
    source["rootAssembly"]["features"] = json!([limited]);
    let rows = enabled(&[json!({"parameterId":"limitZMin","expression":"1 mm"})]);
    let bytes = edited(source, |members| {
        members["assemblies/assembly/features.json"]["features"] =
            json!([{"featureId":"limited","parameters":rows}]);
    });
    let mut report = Report::default();
    let model = read_bytes(Path::new("synthetic.onshape-bundle"), &bytes, &mut report).unwrap();
    lower(&model);
    let details = details(&report, UNRESOLVED);
    assert_eq!(details.len(), 1);
    assert!(
        details[0].contains("the bound is not a quantity row: limitZMin"),
        "{details:?}"
    );
}
