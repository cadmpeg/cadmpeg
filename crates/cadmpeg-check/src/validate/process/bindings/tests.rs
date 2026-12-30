// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use crate::validate::process::fixture::{assert_error, assert_finding};
use cadmpeg_ir::design::dimension::{Dimension, ParamRef, ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken, Neutral, Node};
use cadmpeg_ir::process::groups::ProcessDefinition;
use cadmpeg_ir::process::setup::JobKind;
use cadmpeg_ir::process::Choice;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::test_support::process::{document, id};

#[test]
fn every_choice_parameter_resolves_and_a_choice_without_one_has_a_value() {
    let mut ir = document();
    ir.process.setups[0].job = Some(Choice {
        parameters: BTreeSet::from([id("parameter", "missing")]),
        ..Choice::new()
    });
    assert_error(&ir, "process.choice-names-no-process-parameter");

    let mut ir = document();
    ir.process.setups[0].job = Some(Choice::<JobKind>::new());
    assert_error(&ir, "process.choice-names-no-parameter-states-no");
}

#[test]
fn every_param_ref_resolves() {
    let mut ir = document();
    ir.process.operations[2].technology.stepdown = Some(Dimension::Parameter(ParamRef::Process(
        id("parameter", "missing"),
    )));
    assert_error(&ir, "process.reference-names-no-process-parameter");

    let mut ir = document();
    ir.process.operations[2].technology.stepover = Some(Dimension::Negated(ParamRef::Design(
        ParameterRef::new(RefTarget::Parameter(id("parameter", "missing"))),
    )));
    assert_error(&ir, "process.reference-names-no-design-parameter");
}

#[test]
fn a_parameter_dependency_cycle_is_a_warning() {
    let mut ir = document();
    ir.process.parameters[0].definition = ProcessDefinition::Expression(Expression::Neutral(
        Neutral(Node::Reference(ParamRef::Process(id("parameter", "depth")))),
    ));
    assert_finding(
        &ir,
        Severity::Warning,
        "process.process-parameter-depends-itself-through-expression",
    );
}

#[test]
fn a_parameter_expressions_missing_reference_is_reported_once() {
    let missing = || ParamRef::Process(id("parameter", "missing"));
    for expression in [
        Expression::Neutral(Neutral(Node::Reference(missing()))),
        Expression::source(ExpressionDialect::FreeCad, "Tool.Feed", [], [missing()]),
    ] {
        let mut ir = document();
        ir.process.parameters[0].definition = ProcessDefinition::Expression(expression);
        let findings: Vec<_> = crate::validate::validate_neutral(&ir)
            .unwrap()
            .findings
            .into_iter()
            .filter(|finding| {
                finding.rule.as_str() == "design.expression-references-no-process-parameter"
            })
            .collect();
        assert_eq!(findings.len(), 1, "{findings:#?}");
    }
}

#[test]
fn a_process_source_expression_names_one_unplaced_reference_twice() {
    let reference = ParamRef::Process(id("parameter", "depth"));
    let mut ir = document();
    ir.process.parameters[0].definition = ProcessDefinition::Expression(Expression::Source {
        dialect: ExpressionDialect::FusionCam,
        tokens: vec![ExpressionToken::Text("1".to_owned())],
        unplaced: vec![reference.clone(), reference],
    });
    let findings: Vec<_> = crate::validate::validate_neutral(&ir)
        .unwrap()
        .findings
        .into_iter()
        .filter(|finding| {
            finding.rule.as_str() == "design.source-expression-repeats-unplaced-reference"
        })
        .collect();
    assert_eq!(findings.len(), 1, "{findings:#?}");
}
