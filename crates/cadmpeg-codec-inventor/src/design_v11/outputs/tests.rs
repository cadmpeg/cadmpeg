// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::options::{Boolean, BooleanOp, SolidOutput, Targets};
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::Body;
use cadmpeg_ir::CadIr;

use super::*;
use crate::feature::node::{Node, NodeKind, Nodes};
use crate::test_support::root_part_ir;

fn node(key: &str, ordinal: u64) -> Node {
    Node {
        id: FeatureId::mint(format!("inventor:design:feature#{key}")).expect("id"),
        record: format!("inventor:pmdc:feature#{key}"),
        ordinal,
        name: Some(key.to_owned()),
        suppressed: Some(false),
        placed: true,
        below_end: false,
        flat_pattern: false,
        holder: crate::feature::history::WorkGeometryHolder::User,
        inputs: Vec::new(),
        shown: None,
        kind: NodeKind::Feature("InventorFeature".into()),
    }
}

fn extrude(boolean: Boolean) -> FeatureOperation {
    FeatureOperation::Extrude(Box::new(Extrude {
        profile: Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        },
        loops: None,
        direction: None,
        origin: None,
        span: None,
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: None,
            boolean: Some(boolean),
        },
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    }))
}

fn join() -> Boolean {
    Boolean::Apply {
        op: BooleanOp::Join,
        targets: Some(Targets::unread(Anchor::Input)),
    }
}

fn result(feature: &str, wrapper: &str) -> FeatureResult {
    FeatureResult {
        output_of: FeatureId::mint(format!("inventor:design:feature#{feature}")).expect("id"),
        bodies: vec![NonBlankString::new(wrapper.to_owned()).expect("wrapper")],
        edges: Vec::new(),
        native_ref: format!("inventor:pmdc:property#{feature}"),
    }
}

/// A part whose features `first` and `second` hold the operations given, and
/// whose current state holds one body.
fn part(first: Boolean, second: Boolean) -> (CadIr, BodyId) {
    let mut ir = root_part_ir();
    let body: Body = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "id": "inventor:brep:entity#7", "kind": "solid"
    }))
    .expect("body");
    let id = body.id.clone();
    ir.geometry.bodies.push(body);
    ir.model.product_definitions[0].bodies = vec![id.clone()];
    let nodes = [node("first", 0), node("second", 1)];
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let reads = crate::design_v11::Reads {
        nodes: Nodes {
            nodes: &nodes,
            operations: &crate::feature::operation::NO_OPERATIONS,
        },
        ..crate::design_v11::Reads::EMPTY
    };
    crate::design_v11::project_history(&ctx, &mut ir, reads, false, &mut Vec::new())
        .expect("history");
    for (feature, boolean) in ir.design.features.iter_mut().zip([first, second]) {
        feature.definition.operation = extrude(boolean);
    }
    crate::design_v11::place_current_bodies(&mut ir).expect("placement");
    (ir, id)
}

fn generated(ir: &CadIr, body: &BodyId) -> Option<FeatureId> {
    match ir
        .design
        .names
        .entries()
        .get(&EntityRef::Body(body.clone()))?
        .name
        .as_ref()?
    {
        TopoName::Generated {
            kind: NameKind::Body,
            feature,
            role: Some(GenerationRole::Body),
            generator: None,
            index: None,
        } => Some(feature.clone()),
        other => panic!("unexpected name {other:?}"),
    }
}

fn wrappers(pairs: &[(&str, &BodyId)]) -> HashMap<String, BodyId> {
    pairs
        .iter()
        .map(|(wrapper, body)| ((*wrapper).to_owned(), (*body).clone()))
        .collect()
}

#[test]
fn a_new_body_extrusion_generates_its_result_body() {
    let (mut ir, body) = part(Boolean::NewBody, join());
    project(
        &mut ir,
        &[result("first", "w1"), result("second", "w1")],
        &wrappers(&[("w1", &body)]),
    );
    assert_eq!(
        generated(&ir, &body),
        Some(FeatureId::mint("inventor:design:feature#first").expect("id"))
    );
}

#[test]
fn a_joined_result_is_not_generated_by_its_feature() {
    let (mut ir, body) = part(join(), join());
    project(
        &mut ir,
        &[result("first", "w1"), result("second", "w1")],
        &wrappers(&[("w1", &body)]),
    );
    assert_eq!(generated(&ir, &body), None);
}

#[test]
fn a_body_that_two_new_body_results_name_stays_unstated() {
    let (mut ir, body) = part(Boolean::NewBody, Boolean::NewBody);
    project(
        &mut ir,
        &[result("first", "w1"), result("second", "w2")],
        &wrappers(&[("w1", &body), ("w2", &body)]),
    );
    assert_eq!(generated(&ir, &body), None);
}

#[test]
fn a_body_the_current_state_does_not_hold_stays_unstated() {
    let (mut ir, _) = part(Boolean::NewBody, join());
    let other = BodyId::mint("inventor:brep:entity#99").expect("id");
    project(
        &mut ir,
        &[result("first", "w1")],
        &wrappers(&[("w1", &other)]),
    );
    assert_eq!(generated(&ir, &other), None);
}

#[test]
fn a_result_of_several_bodies_stays_unstated() {
    let (mut ir, body) = part(Boolean::NewBody, join());
    let mut several = result("first", "w1");
    several
        .bodies
        .push(NonBlankString::new("w2".to_owned()).expect("wrapper"));
    project(
        &mut ir,
        &[several],
        &wrappers(&[("w1", &body), ("w2", &body)]),
    );
    assert_eq!(generated(&ir, &body), None);
}

#[test]
fn a_history_state_without_the_named_body_drops_its_name() {
    use cadmpeg_ir::design::evaluation::{
        Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
    };
    use cadmpeg_ir::design::ids::EvaluationId;
    use cadmpeg_ir::design::refs::{Evaluated, RecordRef};

    let (mut ir, body) = part(Boolean::NewBody, join());
    let scope = ir.design.scopes[0].definition.clone();
    let at = ir.design.scopes[0].current[0].at.clone();
    let removing = |id: &str, removed: Vec<RecordRef>| Evaluation {
        id: EvaluationId::mint(id).expect("id"),
        scope: scope.clone(),
        configuration: None,
        of: Evaluated::State(at.clone()),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Current(at.clone()),
            delta: StateDelta {
                removed,
                ..StateDelta::default()
            },
        }),
        native_ref: None,
    };
    ir.design.evaluations.push(removing(
        "inventor:design:evaluation#0",
        vec![RecordRef::Body(body.clone())],
    ));
    ir.design
        .evaluations
        .push(removing("inventor:design:evaluation#1", Vec::new()));
    project(
        &mut ir,
        &[result("first", "w1")],
        &wrappers(&[("w1", &body)]),
    );
    assert!(generated(&ir, &body).is_some());
    let entity = EntityRef::Body(body);
    let names = |index: usize| {
        &ir.design.evaluations[index]
            .content
            .as_ref()
            .expect("content")
            .delta
            .names
    };
    assert_eq!(names(0).get(&entity), Some(&None));
    assert!(names(1).get(&entity).is_none());
}
