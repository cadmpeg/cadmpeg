// SPDX-License-Identifier: Apache-2.0
//! An `Apply` with `Join` needs a body to join in its stored input state.

use crate::validate::design::fixture::{assert_finding, set_base};
use cadmpeg_ir::design::evaluation::{StateBase, StateDelta};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::options::{BodyForm, Boolean, BooleanOp, SolidOutput};
use cadmpeg_ir::design::refs::RecordRef;
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::test_support::design::document;
use cadmpeg_ir::topology::{BodyKind, Unstated};

fn extruding(boolean: Boolean) -> CadIr {
    let mut ir = document();
    ir.design.features[1].definition.operation = FeatureOperation::Extrude(Box::new(Extrude::new(
        Selection::new(Anchor::Input, Picks::Unread),
        SolidOutput {
            body: Some(BodyForm::Solid),
            boolean: Some(boolean),
            ..SolidOutput::new()
        },
    )));
    ir
}

const JOIN: Boolean = Boolean::Apply {
    op: BooleanOp::Join,
    targets: None,
};

fn join_findings(ir: &CadIr) -> Vec<String> {
    crate::validate::design::fixture::design_rule_findings(
        ir,
        "design.join-input-holds-no-target-body",
        None,
    )
    .into_iter()
    .map(|finding| finding.message)
    .collect()
}

#[test]
fn a_join_into_a_stored_state_with_no_solid_body_is_an_error() {
    let mut ir = extruding(JOIN);
    set_base(&mut ir, 0, StateBase::Empty);
    assert_finding(&ir, "design.join-input-holds-no-target-body");
}

#[test]
fn a_join_into_a_solid_and_a_first_new_body_break_no_rule() {
    assert_eq!(join_findings(&extruding(JOIN)), Vec::<String>::new());
    let mut ir = extruding(Boolean::NewBody);
    set_base(&mut ir, 0, StateBase::Empty);
    assert_eq!(join_findings(&ir), Vec::<String>::new());
}

fn wire_input(ir: &mut CadIr, emptied: bool) {
    let mut body = ir.geometry.bodies[0].clone();
    body.kind = BodyKind::Wire;
    let region = ir.geometry.regions[0].id.clone();
    let content = ir.design.evaluations[0].content.as_mut().unwrap();
    content.delta.records.bodies.push(body);
    if emptied {
        content.delta.removed.push(RecordRef::Region(region));
    }
}

#[test]
fn a_solid_joins_a_body_that_an_earlier_feature_emptied() {
    let mut ir = extruding(JOIN);
    wire_input(&mut ir, true);
    assert_eq!(join_findings(&ir), Vec::<String>::new());
}

#[test]
fn a_solid_does_not_join_a_wire_body_that_holds_a_region() {
    let mut ir = extruding(JOIN);
    wire_input(&mut ir, false);
    assert_finding(&ir, "design.join-input-holds-no-target-body");
}

#[test]
fn a_solid_does_not_join_a_body_with_an_unstated_region() {
    let mut ir = extruding(JOIN);
    wire_input(&mut ir, true);
    let content = ir.design.evaluations[0].content.as_mut().unwrap();
    let body = content.delta.records.bodies.last_mut().unwrap();
    body.unstated = Some(Unstated::Members);
    assert_finding(&ir, "design.join-input-holds-no-target-body");
}

#[test]
fn reverse_chain_body_presence_matches_bottom_up_replay() {
    use std::collections::{BTreeMap, HashMap};

    use cadmpeg_ir::brep::Topology;
    use cadmpeg_ir::identity_hash::FastBuildHasher;
    use cadmpeg_ir::ids::BodyId;
    use cadmpeg_ir::topology::{Body, BodyKind};

    use cadmpeg_ir::queries::states::Arena;

    type Layer<'a> = (&'a Topology, &'a HashMap<&'a str, u16, FastBuildHasher>);

    fn naive_bottom_up<'a>(
        layers: &[Layer<'a>],
        arena: &HashMap<&'a str, &'a Body, FastBuildHasher>,
        bottom: &[&'a str],
    ) -> (bool, bool) {
        let mut bodies: BTreeMap<&'a str, &'a Body> = bottom
            .iter()
            .filter_map(|&id| Some((id, *arena.get(id)?)))
            .collect();
        for (records, removed) in layers.iter().rev() {
            bodies.retain(|id, _| removed.get(id).is_none_or(|m| m & Arena::Body.bit() == 0));
            bodies.extend(records.bodies.iter().map(|body| (body.id.as_str(), body)));
        }
        let has_any = !bodies.is_empty();
        let has_solid = bodies
            .values()
            .any(|body| matches!(body.kind, BodyKind::Solid | BodyKind::General));
        (has_any, has_solid)
    }

    fn rem<'a>(names: &[&'a str]) -> HashMap<&'a str, u16, FastBuildHasher> {
        names
            .iter()
            .map(|&name| (name, Arena::Body.bit()))
            .collect()
    }

    let template = document().geometry.bodies[0].clone();
    let make_body = |name: &str, kind: BodyKind| -> Body {
        let mut body = template.clone();
        body.id = BodyId::mint(format!("test:join:body#{name}")).expect("body id");
        body.kind = kind;
        body
    };

    let topo = |bodies: Vec<(&str, BodyKind)>| Topology {
        bodies: bodies.into_iter().map(|(n, k)| make_body(n, k)).collect(),
        ..Topology::default()
    };

    let empty = topo(vec![]);
    let solid_a = topo(vec![("a", BodyKind::Solid)]);
    let sheet_a = topo(vec![("a", BodyKind::Sheet)]);
    let general_b = topo(vec![("b", BodyKind::General)]);
    let dup_solid_then_sheet = topo(vec![("a", BodyKind::Solid), ("a", BodyKind::Sheet)]);
    let dup_sheet_then_solid = topo(vec![("a", BodyKind::Sheet), ("a", BodyKind::Solid)]);
    let empty_rem = rem(&[]);
    let rem_a = rem(&["test:join:body#a"]);
    let rem_b = rem(&["test:join:body#b"]);
    let arena: HashMap<&str, &Body, FastBuildHasher> = HashMap::default();

    let cases = [
        ("empty", vec![(&empty, &empty_rem)]),
        ("add solid", vec![(&solid_a, &empty_rem)]),
        ("add sheet", vec![(&sheet_a, &empty_rem)]),
        ("add general", vec![(&general_b, &empty_rem)]),
        (
            "remove solid",
            vec![(&empty, &rem_a), (&solid_a, &empty_rem)],
        ),
        (
            "remove solid then re-add sheet",
            vec![
                (&sheet_a, &empty_rem),
                (&empty, &rem_a),
                (&solid_a, &empty_rem),
            ],
        ),
        (
            "same layer remove and add solid",
            vec![(&solid_a, &rem_a), (&sheet_a, &empty_rem)],
        ),
        (
            "duplicate solid overridden by sheet",
            vec![(&dup_solid_then_sheet, &empty_rem)],
        ),
        (
            "duplicate sheet overridden by solid",
            vec![(&dup_sheet_then_solid, &empty_rem)],
        ),
        (
            "remove unrelated keeps solid",
            vec![(&empty, &rem_b), (&solid_a, &empty_rem)],
        ),
    ];

    for (label, layers) in cases {
        let deltas: Vec<StateDelta> = layers
            .iter()
            .map(|&(records, removed)| StateDelta {
                records: records.clone(),
                removed: removed
                    .keys()
                    .map(|&id| RecordRef::Body(BodyId::mint(id).expect("body id")))
                    .collect(),
                ..StateDelta::default()
            })
            .collect();
        let stated: Vec<_> = (deltas.iter())
            .zip(layers.iter().map(|&(_, removed)| removed))
            .collect();
        let got =
            super::chain_body_presence(&stated, None, |id| arena.get(id).map(|body| body.kind));
        let want = naive_bottom_up(&layers, &arena, &[]);
        assert_eq!(got, want, "{label}");
    }
}

#[test]
fn a_join_introduced_only_by_a_configuration_override_is_checked() {
    use cadmpeg_ir::design::configuration::FeatureStateOverride;
    use cadmpeg_ir::design::feature::FeatureDefinition;
    use cadmpeg_ir::design::refs::Evaluated;
    use cadmpeg_ir::test_support::design::{after, evaluation, feature, stored};

    let mut ir = extruding(Boolean::NewBody);
    let join_operation = FeatureOperation::Extrude(Box::new(Extrude::new(
        Selection::new(Anchor::Input, Picks::Unread),
        SolidOutput {
            body: Some(BodyForm::Solid),
            boolean: Some(JOIN),
            ..SolidOutput::new()
        },
    )));
    ir.design.configurations[1].overrides.features.insert(
        feature("fillet"),
        FeatureStateOverride {
            definition: Some(FeatureDefinition::new(join_operation)),
            ..FeatureStateOverride::new()
        },
    );
    ir.design.evaluations.push(evaluation(
        "large-after-extrude",
        "large",
        Evaluated::State(after("extrude")),
        Some(stored(StateBase::Empty)),
    ));
    assert_finding(&ir, "design.join-input-holds-no-target-body");
}

fn prepend_sketches(ir: &mut CadIr, count: usize) {
    use cadmpeg_ir::design::container::Container;
    use cadmpeg_ir::design::evaluation::EvaluationStatus;
    use cadmpeg_ir::design::feature::OperationFamily;
    use cadmpeg_ir::design::ids::SketchId;
    use cadmpeg_ir::design::ops::sketch::{Sketch, SketchPlane, SketchSolve};
    use cadmpeg_ir::design::refs::Member;
    use cadmpeg_ir::test_support::design::{feature, id, unresolved};

    let mut added_members = Vec::with_capacity(count);
    for index in 0..count {
        let key = format!("s{index}");
        let sketch_id: SketchId = id("sketch", &key);
        let mut record = unresolved(&key, OperationFamily::Sketch);
        record.definition.operation = FeatureOperation::Sketch(sketch_id.clone());
        ir.design.sketches.push(Sketch::new(
            sketch_id,
            feature(&key),
            SketchPlane::Block,
            SketchSolve::new(EvaluationStatus::Current),
        ));
        ir.design.features.push(record);
        added_members.push(Member::Feature(feature(&key)));
    }
    let Container::Ordered { members, .. } = &mut ir.design.containers[0] else {
        panic!("timeline container must be ordered");
    };
    added_members.append(members);
    *members = added_members;
}

#[test]
fn joins_check_skips_state_walk_for_non_join_features() {
    use std::sync::Arc;

    use crate::validate::design::index::DesignIndex;
    use crate::validate::design::states::States;
    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::queries::design::DesignRecords;

    let mut ir = extruding(Boolean::NewBody);
    prepend_sketches(&mut ir, 400);

    let records = Arc::new(DesignRecords::new(&ir));
    let index = DesignIndex::with_records(records);
    let ids = ModelIndex::build(&ir);
    let states = States::new(&ir);
    let mut findings = Vec::new();
    super::check(&index, &ids, &states, &mut findings);

    assert!(findings.is_empty(), "{findings:#?}");
    assert_eq!(index.stateless_steps(), 0);
}

#[test]
fn joins_check_and_anchored_states_step_linearly_across_stateless_history() {
    use std::sync::Arc;

    use crate::validate::design::index::DesignIndex;
    use crate::validate::design::selections::{anchored_states, Site};
    use crate::validate::design::states::States;
    use crate::validate::design::Holder;
    use cadmpeg_ir::design::container::Container;
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::OperationFamily;
    use cadmpeg_ir::design::refs::Member;
    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::queries::design::DesignRecords;
    use cadmpeg_ir::test_support::design::{feature, unresolved};

    let sketch_count = 400;
    let join_count = 40;
    let mut ir = extruding(JOIN);
    set_base(&mut ir, 0, StateBase::Empty);
    prepend_sketches(&mut ir, sketch_count);
    for index in 0..join_count {
        let key = format!("j{index}");
        let mut record = unresolved(&key, OperationFamily::Extrude);
        record.suppressed = Some(Dimension::Literal(true));
        record.definition.operation = FeatureOperation::Extrude(Box::new(Extrude::new(
            Selection::new(Anchor::Input, Picks::Unread),
            SolidOutput {
                body: Some(BodyForm::Solid),
                boolean: Some(JOIN),
                ..SolidOutput::new()
            },
        )));
        ir.design.features.push(record);
        let Container::Ordered { members, .. } = &mut ir.design.containers[0] else {
            panic!("timeline container must be ordered");
        };
        members.insert(sketch_count + index, Member::Feature(feature(&key)));
    }

    let records = Arc::new(DesignRecords::new(&ir));
    let index = DesignIndex::with_records(records);
    let ids = ModelIndex::build(&ir);
    let states = States::new(&ir);
    let mut findings = Vec::new();
    super::check(&index, &ids, &states, &mut findings);
    assert!(
        findings
            .iter()
            .any(|finding| finding.rule.as_str() == "design.join-input-holds-no-target-body"),
        "expected join finding in {findings:#?}"
    );

    let input = Anchor::Input;
    for feature in &ir.design.features {
        let site = Site {
            holder: Holder::Definition(feature),
            anchor: &input,
            owner: index.owner_definition(feature.id.as_str()),
        };
        let resolved = anchored_states(&index, &states, site);
        assert!(resolved.len() <= ir.design.configurations.len());
    }

    let total_positions = ir.design.features.len() + 1;
    let config_count = ir.design.configurations.len().max(1);
    let max_linear_steps = total_positions * config_count;
    assert!(
        index.stateless_steps() <= max_linear_steps,
        "expected linear stateless steps <= {max_linear_steps}, got {}",
        index.stateless_steps()
    );
}
