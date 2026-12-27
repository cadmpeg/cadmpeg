// SPDX-License-Identifier: Apache-2.0
use crate::design_v11::tests::body_results::{join, result};
use cadmpeg_test_support::ids::mint;
use std::collections::HashMap;

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{GenerationRole, NameKind};
use cadmpeg_ir::design::options::Boolean;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::CadIr;

use super::*;

fn part(first: Boolean, second: Boolean) -> (CadIr, BodyId) {
    let (mut ir, body) = crate::design_v11::tests::body_results::part(first, second);
    crate::design_v11::place_current_bodies(&mut ir);
    (ir, body)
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
        Some(mint::<FeatureId>("inventor:design:feature#first"))
    );
}

#[test]
fn a_new_body_boundary_patch_generates_its_result_body() {
    use cadmpeg_ir::design::ops::surface::{Patch, PatchBounds};
    use cadmpeg_ir::design::options::{SheetOutput, Solidify};
    use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};

    let patch_op = || {
        FeatureOperation::Patch(Box::new(Patch {
            bounds: PatchBounds::Profile(Selection {
                at: Anchor::Input,
                picks: Picks::Unread,
                native: None,
            }),
            passing: None,
            planar: None,
            simplified: None,
            output: SheetOutput {
                solid: Some(Solidify::Sheet),
                boolean: Some(Boolean::NewBody),
            },
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
        }))
    };

    let (mut ir, body) = part(join(), join());
    ir.design.features[0].definition.operation = patch_op();
    project(
        &mut ir,
        &[result("first", "w1"), result("second", "w1")],
        &wrappers(&[("w1", &body)]),
    );
    assert_eq!(
        generated(&ir, &body),
        Some(mint::<FeatureId>("inventor:design:feature#first"))
    );

    let (mut ir, body) = part(Boolean::NewBody, join());
    ir.design.features[1].definition.operation = patch_op();
    project(
        &mut ir,
        &[result("first", "w1"), result("second", "w2")],
        &wrappers(&[("w1", &body), ("w2", &body)]),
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
