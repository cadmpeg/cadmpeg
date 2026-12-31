// SPDX-License-Identifier: Apache-2.0

use crate::test_support::findings_under;
use cadmpeg_core::serde_erase::json;
use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodePolicy, LimitScope, ResourceLimit};
use cadmpeg_core::CodecError;

use crate::validate::design::fixture::{
    assert_finding, assert_no_design_finding, design_findings, set_base,
};
use cadmpeg_ir::design::configuration::{FeatureStateOverride, ParameterOverride};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus, StateBase};
use cadmpeg_ir::design::expr::{
    parse, Expression, ExpressionDialect, ExpressionToken, Neutral, Node,
};
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily, StoredOrigin};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::read;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::test_support::design::{
    after, body, configuration, document, evaluation, feature, id, parameter, stored, unresolved,
};

#[test]
fn an_evaluation_names_a_configuration_exactly_when_its_scope_has_them() {
    let mut ir = document();
    ir.design.evaluations[0].configuration = None;
    assert_finding(
        &ir,
        "design.evaluation-states-no-configuration-scope-configurations",
    );
    let mut ir = document();
    ir.design.evaluations[0].configuration = Some(id("configuration", "missing"));
    assert_finding(&ir, "design.evaluation-names-no-configuration-scope");
}

#[test]
fn evaluation_keys_and_positions() {
    let mut ir = document();
    let mut repeat = ir.design.evaluations[0].clone();
    repeat.id = id("evaluation", "repeat");
    ir.design.evaluations.push(repeat);
    assert_finding(
        &ir,
        "design.evaluation-repeats-scope-configuration-evaluation",
    );
    let mut ir = document();
    ir.design.evaluations[1].of = Evaluated::State(Position::After(Member::Container(id(
        "container",
        "missing",
    ))));
    assert_finding(&ir, "design.names-no-member-container-no-ordered");
    let mut ir = document();
    ir.design.evaluations[1].of = Evaluated::State(Position::After(Member::Container(id(
        "container",
        "timeline",
    ))));
    assert_finding(
        &ir,
        "design.evaluation-evaluates-state-ordered-container-rollback",
    );
    let mut ir = document();
    ir.design.evaluations[1].of = Evaluated::State(Position::Start(id("container", "missing")));
    assert_finding(&ir, "design.names-no-ordered-container-design");
    let mut ir = document();
    ir.design.evaluations[1].of = Evaluated::Tool(feature("missing"));
    assert_finding(&ir, "design.evaluation-evaluates-tool-body-no-feature");
}

#[test]
fn an_evaluation_at_an_unstated_rollback_is_allowed() {
    let mut ir = document();
    ir.design.evaluations[1].of = Evaluated::State(Position::After(Member::Container(id(
        "container",
        "timeline",
    ))));
    let Container::Ordered { rollback, .. } = &mut ir.design.containers[0] else {
        panic!("unexpected branch")
    };
    *rollback = None;
    assert!(!design_findings(&ir)
        .iter()
        .any(|finding| finding.rule.as_str()
            == "design.evaluation-evaluates-state-ordered-container-rollback"));
    let Container::Ordered { rollback, .. } = &mut ir.design.containers[0] else {
        panic!("unexpected branch")
    };
    *rollback = Some(Rollback::End);
    assert_finding(
        &ir,
        "design.evaluation-evaluates-state-ordered-container-rollback",
    );
}

#[test]
fn a_stateless_feature_has_no_evaluation() {
    let mut ir = document();
    ir.design.features[0].definition.operation =
        FeatureOperation::unresolved(OperationFamily::Sketch);
    assert_finding(
        &ir,
        "design.feature-stateless-evaluation-configuration-no-evaluation",
    );
    let mut ir = document();
    ir.design.configurations[0].overrides.features.insert(
        feature("extrude"),
        FeatureStateOverride {
            suppressed: Some(true),
            ..FeatureStateOverride::new()
        },
    );
    assert_finding(
        &ir,
        "design.feature-stateless-evaluation-configuration-no-evaluation",
    );
    let mut ir = document();
    ir.design.features[1].suppressed = Some(Dimension::Literal(true));
    assert_finding(
        &ir,
        "design.feature-stateless-evaluation-configuration-no-evaluation",
    );
    let mut ir = document();
    let mut flag = parameter("flag", ValueKind::Boolean);
    flag.value = Some(ParameterValue::Boolean(false));
    ir.design.parameters.push(flag);
    ir.design.features[0].suppressed = Some(Dimension::Negated(id("parameter", "flag")));
    assert_finding(
        &ir,
        "design.feature-stateless-evaluation-configuration-no-evaluation",
    );
}

fn literal(value: bool) -> Expression {
    Expression::Neutral(Neutral(Node::Boolean(value)))
}

fn suppressed_by_override(cached: bool, overridden: bool) -> CadIr {
    let mut ir = document();
    let mut flag = parameter("flag", ValueKind::Boolean);
    flag.definition = ParameterDefinition::Expression(literal(cached));
    flag.value = Some(ParameterValue::Boolean(cached));
    ir.design.parameters.push(flag);
    ir.design.features[0].suppressed = Some(Dimension::Parameter(id("parameter", "flag")));
    ir.design.configurations[1].overrides.parameters.insert(
        id("parameter", "flag"),
        ParameterOverride {
            expression: Some(literal(overridden)),
            ..ParameterOverride::new()
        },
    );
    ir.design.evaluations.push(evaluation(
        "large-after-extrude",
        "large",
        Evaluated::State(after("extrude")),
        Some(stored(StateBase::Current(after("fillet")))),
    ));
    ir
}

#[test]
fn a_suppression_override_with_no_cache_resolves_through_its_expression() {
    let ir = suppressed_by_override(false, true);
    assert_finding(
        &ir,
        "design.feature-stateless-evaluation-configuration-no-evaluation",
    );
    let mut ir = suppressed_by_override(true, false);
    ir.design.evaluations.remove(0);
    assert_no_design_finding(&ir);
}

fn suppressed_by_text(text: &str) -> CadIr {
    let mut ir = suppressed_by_override(false, false);
    ir.design.parameters[0].value = None;
    let mut undecided = parameter("other", ValueKind::Boolean);
    undecided.definition = ParameterDefinition::Expression(Expression::Source {
        dialect: ExpressionDialect::Fusion,
        tokens: vec![ExpressionToken::Text("unread".into())],
        unplaced: Vec::new(),
    });
    ir.design.parameters.push(undecided);
    let other = ParameterRef::new(RefTarget::Parameter(id("parameter", "other")));
    let node = parse(text, &[other], &[]).unwrap();
    ir.design.configurations[1].overrides.parameters.insert(
        id("parameter", "flag"),
        ParameterOverride {
            expression: Some(Expression::Neutral(Neutral(node))),
            ..ParameterOverride::new()
        },
    );
    ir
}

fn reports_stateless(ir: &CadIr) -> bool {
    design_findings(ir).iter().any(|finding| {
        finding.rule.as_str() == "design.feature-stateless-evaluation-configuration-no-evaluation"
    })
}

#[test]
fn a_boolean_operator_with_an_undecided_operand_decides_no_suppression() {
    for text in [
        "true or $0",
        "$0 or true",
        "true or \"mm\"",
        "not (false and $0)",
        "not ($0 and false)",
        "if($0, true, true)",
    ] {
        assert!(!reports_stateless(&suppressed_by_text(text)), "{text}");
    }
    for text in [
        "true or false",
        "not false",
        "true != false",
        "true == (1[mm] < 2[mm])",
        "if(true, true, $0)",
    ] {
        assert!(reports_stateless(&suppressed_by_text(text)), "{text}");
    }
    for text in [
        "true and false",
        "false or false",
        "not (true or false)",
        "2 * 3 > 1[in] / 1[mm]",
        "if(true, false, $0)",
        "if(false, true, false)",
    ] {
        assert_no_design_finding(&suppressed_by_text(text));
    }
}

fn suppressed_by_cache(definition: ParameterDefinition, differs: bool) -> CadIr {
    let mut ir = document();
    let mut flag = parameter("flag", ValueKind::Boolean);
    flag.definition = definition;
    flag.value = Some(ParameterValue::Boolean(true));
    ir.design.parameters.push(flag);
    ir.design.features[0].suppressed = Some(Dimension::Parameter(id("parameter", "flag")));
    if differs {
        ir.design.configurations[0].overrides.features.insert(
            feature("fillet"),
            FeatureStateOverride {
                suppressed: Some(false),
                ..FeatureStateOverride::new()
            },
        );
    }
    ir
}

#[test]
fn a_cache_that_reads_a_measure_or_the_geometry_holds_only_where_nothing_differs() {
    use cadmpeg_ir::design::expr::{Measure, MeasureKind, MeasureTarget};
    use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
    use cadmpeg_ir::scalar::FiniteReal;

    let measured = Measure {
        cached: Some(FiniteReal::new(2.0).unwrap()),
        ..Measure::new(
            MeasureKind::Length,
            MeasureTarget::Selection(Selection::new(
                Anchor::Pinned(after("extrude")),
                Picks::Unread,
            )),
        )
    };
    let reads_measure = || {
        ParameterDefinition::Expression(Expression::Neutral(Neutral(
            parse("@0 > 1[mm]", &[], std::slice::from_ref(&measured)).unwrap(),
        )))
    };
    for (name, definition) in [
        ("a measure", reads_measure()),
        ("the geometry", ParameterDefinition::Driven),
    ] {
        assert!(
            reports_stateless(&suppressed_by_cache(definition.clone(), false)),
            "{name}: the cache holds where the configuration states nothing"
        );
        assert!(
            !reports_stateless(&suppressed_by_cache(definition, true)),
            "{name}: the cache decides nothing where the configuration differs"
        );
    }
}

fn state_chain(count: usize) -> CadIr {
    let mut ir = document();
    for at in 0..count {
        let key = format!("c{at}");
        ir.design.configurations.push(configuration(&key, None));
        let base = match at.checked_sub(1) {
            Some(previous) => StateBase::Evaluation(id("evaluation", &format!("e{previous}"))),
            None => StateBase::Empty,
        };
        ir.design.evaluations.push(evaluation(
            &format!("e{at}"),
            &key,
            Evaluated::State(after("extrude")),
            Some(stored(base)),
        ));
    }
    ir.finalize();
    ir
}

#[test]
fn a_state_chain_past_the_ceiling_refuses_the_session_and_is_no_finding() {
    let mut policy = DecodePolicy::default();
    policy.limits.max_state_chain_depth = 8;
    let ceiling = policy.limits.max_state_chain_depth;
    let depth = usize::try_from(ceiling).unwrap();
    let ir = state_chain(depth + 1);
    let refusal = findings_under(&ir, &policy, Check::Design).unwrap_err();
    assert!(
        matches!(
            refusal,
            CodecError::ResourceLimit(ResourceLimit {
                scope: LimitScope::Session,
                limit,
                ..
            }) if limit == ceiling
        ),
        "{refusal:?}"
    );
    let text = json::to_string(&ir).unwrap();
    assert!(read::from_str::<CadIr>(&text, &policy.limits).is_err());
    let ir = state_chain(depth);
    let findings = findings_under(&ir, &policy, Check::Design).unwrap();
    assert!(findings.is_empty(), "{findings:#?}");
    let text = json::to_string(&ir).unwrap();
    assert!(read::from_str::<CadIr>(&text, &policy.limits).is_ok());
}

#[test]
fn a_state_chain_past_the_ceiling_that_ends_in_a_cycle_refuses_the_session() {
    let mut policy = DecodePolicy::default();
    policy.limits.max_state_chain_depth = 8;
    let returning = |count| {
        let mut ir = state_chain(count);
        let first = id("evaluation", "e0");
        for evaluation in &mut ir.design.evaluations {
            if evaluation.id == first {
                evaluation.content = Some(stored(StateBase::Evaluation(id("evaluation", "e2"))));
            }
        }
        ir
    };
    assert!(matches!(
        findings_under(&returning(9), &policy, Check::Design),
        Err(CodecError::ResourceLimit(_))
    ));
    let findings = findings_under(&returning(8), &policy, Check::Design).unwrap();
    assert!(
        findings
            .iter()
            .any(|finding| finding.rule.as_str()
                == "design.evaluation-own-ancestor-through-state-bases"),
        "{findings:#?}"
    );
}

#[test]
fn an_evaluation_with_no_content_is_stale_or_failed() {
    let mut ir = document();
    ir.design.evaluations[1].status = EvaluationStatus::Current;
    assert_finding(&ir, "design.evaluation-no-content-status-current-stale");
}

#[test]
fn the_active_configuration_has_no_evaluation_at_a_current_state() {
    let mut ir = document();
    ir.design.evaluations[1].configuration = Some(id("configuration", "base"));
    assert_finding(
        &ir,
        "design.evaluation-active-configuration-repeats-current-state",
    );
}

#[test]
fn a_current_state_alias_has_an_empty_delta_and_the_same_current_base() {
    let mut ir = document();
    ir.design.evaluations[1].configuration = Some(id("configuration", "base"));
    let Evaluated::State(position) = ir.design.evaluations[1].of.clone() else {
        panic!("state evaluation");
    };
    ir.design.evaluations[1].content = Some(cadmpeg_ir::design::evaluation::StateContent {
        base: StateBase::Current(position),
        delta: cadmpeg_ir::design::evaluation::StateDelta::default(),
    });
    assert_no_design_finding(&ir);
    ir.design.evaluations[1]
        .content
        .as_mut()
        .unwrap()
        .delta
        .records
        .bodies
        .push(ir.geometry.bodies[0].clone());
    assert_finding(
        &ir,
        "design.evaluation-active-configuration-repeats-current-state",
    );
}

#[test]
fn state_bases_name_states_with_content() {
    let mut ir = document();
    set_base(&mut ir, 0, StateBase::Current(after("extrude")));
    assert_finding(&ir, "design.state-base-names-position-no-current");
    let mut ir = document();
    set_base(
        &mut ir,
        0,
        StateBase::Evaluation(id("evaluation", "missing")),
    );
    assert_finding(&ir, "design.state-base-no-evaluation-design");
    ir.fragment = true;
    assert_finding(&ir, "design.fragment-does-not-hold-evaluation-base");
    let mut ir = document();
    set_base(
        &mut ir,
        0,
        StateBase::Evaluation(id("evaluation", "large-after-fillet")),
    );
    assert_finding(&ir, "design.state-base-evaluation-no-content");
    let mut ir = document();
    set_base(
        &mut ir,
        1,
        StateBase::Evaluation(id("evaluation", "after-extrude")),
    );
    set_base(
        &mut ir,
        0,
        StateBase::Evaluation(id("evaluation", "large-after-fillet")),
    );
    assert_finding(&ir, "design.evaluation-own-ancestor-through-state-bases");
}

#[test]
fn current_states_list_bodies_of_the_current_geometry_once() {
    let mut ir = document();
    ir.design.scopes[0].current[0]
        .bodies
        .push(id("body", "missing"));
    assert_finding(&ir, "design.current-state-lists-no-body-current");
    let mut ir = document();
    let body = body(&ir);
    ir.design.scopes[0].current[0].bodies.push(body);
    assert_finding(&ir, "design.body-belongs-current-states-unproduced-sets");
    let mut ir = document();
    ir.design.scopes[0].current[0].bodies.clear();
    assert_finding(&ir, "design.body-definition-scope-spans-belongs-no");
}

#[test]
fn a_scope_has_one_current_state_at_a_position() {
    let mut ir = document();
    let mut again = ir.design.scopes[0].current[0].clone();
    again.bodies.clear();
    ir.design.scopes[0].current.push(again);
    assert_finding(&ir, "design.two-current-states-stand-one-position");
}

#[test]
fn a_current_state_in_an_ordered_container_is_at_its_rollback() {
    let mut ir = document();
    ir.design.scopes[0].current[0].at = after("extrude");
    assert_finding(&ir, "design.current-state-not-rollback-position-container");
    let mut ir = document();
    ir.design.scopes[0].current[0].at = timeline_end();
    assert_finding(&ir, "design.current-state-stated-rollback-position-spelled");
    let mut ir = document();
    set_base(&mut ir, 0, StateBase::Current(timeline_end()));
    assert_finding(&ir, "design.state-base-names-stated-rollback-position");
}

fn timeline_end() -> Position {
    Position::After(Member::Container(id("container", "timeline")))
}

fn unstated_rollback() -> CadIr {
    let mut ir = document();
    let Container::Ordered { rollback, .. } = &mut ir.design.containers[0] else {
        panic!("unexpected branch")
    };
    *rollback = None;
    ir.design.scopes[0].current[0].at = timeline_end();
    set_base(&mut ir, 0, StateBase::Current(timeline_end()));
    ir
}

#[test]
fn a_root_at_an_unstated_rollback_spells_its_current_state_after_the_container() {
    assert_no_design_finding(&unstated_rollback());
    let mut ir = unstated_rollback();
    ir.design.scopes[0].current[0].at = after("fillet");
    set_base(&mut ir, 0, StateBase::Current(after("fillet")));
    assert_finding(&ir, "design.current-state-not-rollback-position-container");
    let mut ir = unstated_rollback();
    ir.design.evaluations[1].of = Evaluated::State(timeline_end());
    assert_no_design_finding(&ir);
    ir.design.evaluations[1].configuration = ir.design.scopes[0].active_configuration.clone();
    assert_finding(
        &ir,
        "design.evaluation-active-configuration-repeats-current-state",
    );
}

fn nested_body(rollback: Option<Rollback>, at: Position) -> CadIr {
    let mut ir = document();
    let Container::Ordered { members, .. } = &mut ir.design.containers[0] else {
        panic!("unexpected branch")
    };
    members.push(Member::Container(id("container", "body")));
    ir.design.containers.push(Container::Ordered {
        name: None,
        id: id("container", "body"),
        kind: OrderedKind::Body,
        members: vec![Member::Feature(feature("pad"))],
        folders: Vec::new(),
        rollback,
        placement: None,
    });
    ir.design
        .features
        .push(unresolved("pad", OperationFamily::Extrude));
    ir.design.scopes[0]
        .current
        .push(CurrentState::new(at, EvaluationStatus::Current));
    ir
}

#[test]
fn a_nested_container_at_an_unstated_rollback_spells_its_state_after_the_container() {
    let body = || Position::After(Member::Container(id("container", "body")));
    assert_no_design_finding(&nested_body(None, body()));
    assert_finding(
        &nested_body(None, after("pad")),
        "design.current-state-not-rollback-position-container",
    );
    assert_finding(
        &nested_body(Some(Rollback::End), body()),
        "design.current-state-stated-rollback-position-spelled",
    );
    assert_no_design_finding(&nested_body(Some(Rollback::End), after("pad")));
}

#[test]
fn the_state_leaving_a_container_member_is_spelled_through_the_feature_before_it() {
    let body = || Position::After(Member::Container(id("container", "body")));
    for rollback in [
        Rollback::End,
        Rollback::Before(Member::Container(id("container", "body"))),
    ] {
        let mut ir = nested_body(None, body());
        let Container::Ordered { rollback: at, .. } = &mut ir.design.containers[0] else {
            panic!("unexpected branch")
        };
        *at = Some(rollback);
        assert_eq!(ir.design.scopes[0].current[0].at, after("fillet"));
        assert_no_design_finding(&ir);
    }
}

#[test]
fn a_stored_feature_names_bodies_of_the_state_after_it() {
    let mut ir = document();
    ir.design.features[1].definition.operation = FeatureOperation::Stored {
        bodies: Some(vec![id("body", "missing")]),
        tessellations: vec![id("tessellation", "missing")],
        origin: StoredOrigin::Base {},
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };
    assert_finding(&ir, "design.stored-feature-names-no-body-current");
    assert_finding(&ir, "design.stored-feature-names-no-tessellation-model");
    let mut ir = document();
    ir.design.features[0].definition.operation = FeatureOperation::Stored {
        bodies: Some(vec![id("body", "missing")]),
        tessellations: Vec::new(),
        origin: StoredOrigin::Base {},
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };
    assert_finding(&ir, "design.stored-feature-names-no-body-state");
}

#[test]
fn a_stored_feature_names_definition_meshes_of_its_scope() {
    use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
    let with_mesh = |of: Meshed| {
        let mut ir = document();
        let mesh = Tessellation::new(
            id("tessellation", "mesh"),
            TessellationMesh::List {
                vertices: vec![
                    cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                    cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
                    cadmpeg_ir::math::Point3::new(0.0, 1.0, 0.0),
                ],
                triangles: vec![[0, 1, 2]],
            },
            Vec::new(),
        )
        .unwrap()
        .with_of(of);
        ir.model.tessellations.push(mesh);
        ir.design.features[1].definition.operation = FeatureOperation::Stored {
            bodies: Some(Vec::new()),
            tessellations: vec![id("tessellation", "mesh")],
            origin: StoredOrigin::Base {},
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        };
        ir
    };
    let definition = |key| Meshed::Definition {
        definition: id("definition", key),
        name: None,
        color: None,
        visible: None,
    };
    let ir = with_mesh(definition("part"));
    assert!(!design_findings(&ir).iter().any(|finding| matches!(
        finding.rule.as_str(),
        "design.stored-feature-names-no-body-current"
            | "design.stored-feature-names-no-body-state"
            | "design.stored-feature-names-no-tessellation-model"
            | "design.stored-feature-tessellation-definition-not-spanned"
            | "design.stored-feature-tessellation-not-definition-mesh"
    )));
    assert_finding(
        &with_mesh(definition("other")),
        "design.stored-feature-tessellation-definition-not-spanned",
    );
    assert_finding(
        &with_mesh(Meshed::Display {
            definition: id("definition", "part"),
        }),
        "design.stored-feature-tessellation-not-definition-mesh",
    );
}

#[test]
fn ir_is_stateless_agrees_with_validation_on_uncached_suppression() {
    let mut ir = document();
    let mut flag = parameter("flag", ValueKind::Boolean);
    flag.definition = ParameterDefinition::Expression(literal(true));
    flag.value = None;
    ir.design.parameters.push(flag);
    ir.design.features[0].suppressed = Some(Dimension::Parameter(id("parameter", "flag")));
    let ir_says = ir
        .is_stateless(&feature("extrude"), None)
        .expect("is_stateless");
    let validator_says = reports_stateless(&ir);
    assert_eq!(ir_says, validator_says);
}

#[test]
fn ir_is_stateless_reads_an_uncached_configuration_override() {
    let ir = suppressed_by_override(false, true);
    let large = id("configuration", "large");
    assert_eq!(ir.is_stateless(&feature("extrude"), Some(&large)), Ok(true));
    assert_eq!(
        ir.is_stateless(&feature("extrude"), Some(&id("configuration", "base"))),
        Ok(false)
    );
    assert!(reports_stateless(&ir));
}

#[test]
fn ir_is_stateless_agrees_with_validation_on_non_boolean_cached_suppression() {
    let mut ir = document();
    let mut flag = parameter("flag", ValueKind::Boolean);
    flag.definition = ParameterDefinition::Expression(literal(true));
    flag.value = Some(ParameterValue::Number(
        cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
    ));
    ir.design.parameters.push(flag);
    ir.design.features[0].suppressed = Some(Dimension::Parameter(id("parameter", "flag")));
    let ir_says = ir
        .is_stateless(&feature("extrude"), None)
        .expect("is_stateless");
    let validator_says = reports_stateless(&ir);
    assert!(!ir_says);
    assert_eq!(ir_says, validator_says);
}

mod own_results;
mod tool_bodies;
mod unproduced;
