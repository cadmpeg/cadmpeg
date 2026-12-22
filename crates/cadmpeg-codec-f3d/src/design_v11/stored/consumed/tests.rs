// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::topology::{Body, BodyKind};

use super::*;

const STREAM: &str = "f3d:Design/BulkStream.dat";

fn body(key: &str) -> BodyId {
    BodyId::mint(format!("f3d:brep:entity#{key}")).unwrap()
}

fn id(key: &str) -> FeatureId {
    FeatureId::mint(format!("f3d:design:feature#{key}")).unwrap()
}

fn base(suffixes: &[i64]) -> FeatureOperation {
    FeatureOperation::Native {
        kind: CodecName::new(&cadmpeg_ir::codec_id!("f3d"), "Base Feature").unwrap(),
        marker: None,
        native_options: [(
            suffix_option(),
            NativeOption::List(
                suffixes
                    .iter()
                    .map(|suffix| NativeOption::Integer(Dimension::Literal(*suffix)))
                    .collect(),
            ),
        )]
        .into(),
        source_settings: NativeOptions::new(),
    }
}

/// The document of the timeline `before`, `base`, where each of `states`
/// gives the bodies after one item.
fn document(operation: FeatureOperation, states: &[(&str, &[&str])]) -> (CadIr, Scope) {
    let definition = ProductDefinitionId::mint("f3d:model:product-definition#root").unwrap();
    let mut ir = CadIr::empty();
    let other = FeatureOperation::unresolved(cadmpeg_ir::design::feature::OperationFamily::Extrude);
    ir.design.features = [("before", other), ("base", operation)]
        .into_iter()
        .map(|(key, operation)| Feature {
            id: id(key),
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation,
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            unstated: None,
            native_ref: None,
        })
        .collect();
    ir.design.evaluations = states
        .iter()
        .map(|(after, bodies)| Evaluation {
            id: EvaluationId::mint(format!("f3d:eval:evaluation#{after}")).unwrap(),
            scope: definition.clone(),
            configuration: None,
            of: Evaluated::State(Position::After(Member::Feature(id(after)))),
            status: EvaluationStatus::Current,
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: StateDelta {
                    records: Topology {
                        bodies: bodies
                            .iter()
                            .map(|key| Body {
                                id: body(key),
                                kind: BodyKind::Solid,
                                transform: None,
                                name: None,
                                color: None,
                                visible: None,
                                unstated: None,
                            })
                            .collect(),
                        ..Topology::default()
                    },
                    ..StateDelta::default()
                },
            }),
            native_ref: None,
        })
        .collect();
    let members = ["before", "base"].map(|key| Member::Feature(id(key)));
    let scope = Scope::of_items(
        definition,
        members.to_vec(),
        [(id("base"), (STREAM.to_owned(), 1))].into(),
    );
    (ir, scope)
}

fn losses() -> Vec<LossNote> {
    let feature = id("base");
    vec![
        F3dLossCode::FeatureDesignOperandNative.note(format!(
            "feature {feature}: the design operation states all or part of f3d:body_entity_suffixes in the terms of the source alone."
        )),
        F3dLossCode::FeatureDesignOperandOmitted.note(format!(
            "feature {feature}: the design operation does not state {UNREAD_BODIES}."
        )),
    ]
}

fn run(ir: &mut CadIr, scope: &Scope, pairs: &[(u64, &str)]) -> (Restated, Vec<LossNote>) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut held = PairBodies::new();
    for (suffix, key) in pairs {
        pair(&mut held, STREAM, *suffix, &body(key));
    }
    // The losses of an archive member's states join the document's losses
    // only after the states are committed.
    let mut found = Vec::new();
    let restated = restate(&ctx, ir, scope, &held, &mut found).unwrap();
    let mut losses = losses();
    restated.note(&mut losses, &mut BTreeSet::new(), &mut BTreeSet::new());
    losses.extend(found);
    (restated, losses)
}

#[test]
fn a_base_feature_states_the_consumed_bodies_that_the_state_after_it_adds() {
    let (mut ir, scope) = document(
        base(&[8, 7]),
        &[("before", &["x"]), ("base", &["x", "a", "b"])],
    );
    let (restated, losses) = run(&mut ir, &scope, &[(7, "a"), (8, "b"), (9, "x")]);
    let FeatureOperation::Stored {
        bodies,
        origin: StoredOrigin::Base {},
        native_options,
        ..
    } = &ir.design.features[1].definition.operation
    else {
        panic!("expected stored bodies")
    };
    assert_eq!(bodies.as_deref(), Some(&[body("b"), body("a")][..]));
    assert!(native_options.is_empty());
    assert!(losses.is_empty());
    let mut incomplete = BTreeSet::from([id("base"), id("before")]);
    let mut cleared = BTreeSet::new();
    restated.note(&mut Vec::new(), &mut incomplete, &mut cleared);
    assert_eq!(incomplete, BTreeSet::from([id("before")]));
    assert_eq!(cleared, BTreeSet::from([id("base")]));
}

#[test]
fn a_base_feature_that_keeps_other_native_options_is_not_cleared() {
    let mut operation = base(&[7]);
    let FeatureOperation::Native { native_options, .. } = &mut operation else {
        panic!("expected a native operation")
    };
    native_options.insert(
        cadmpeg_ir::codec_name!("f3d:width"),
        NativeOption::Bool(Dimension::Literal(true)),
    );
    let (mut ir, scope) = document(operation, &[("base", &["a"])]);
    let (restated, _) = run(&mut ir, &scope, &[(7, "a")]);
    let FeatureOperation::Stored { native_options, .. } =
        &ir.design.features[1].definition.operation
    else {
        panic!("expected stored bodies")
    };
    assert_eq!(native_options.len(), 1);
    let mut cleared = BTreeSet::new();
    restated.note(&mut Vec::new(), &mut BTreeSet::new(), &mut cleared);
    assert!(cleared.is_empty());
}

#[test]
fn a_base_feature_stays_native_where_the_states_do_not_prove_its_bodies() {
    for (states, pairs) in [
        // No state after the feature.
        (&[("before", &["x"][..])][..], &[(7, "a")][..]),
        // The state after the feature lacks the body.
        (&[("base", &["x"][..])][..], &[(7, "a")][..]),
        // The state before the feature holds the body.
        (
            &[("before", &["a"][..]), ("base", &["a"][..])][..],
            &[(7, "a")][..],
        ),
        // No pair names the suffix, and the state adds two bodies or none.
        (&[("base", &["a", "b"][..])][..], &[][..]),
        (&[("before", &["a"][..]), ("base", &["a"][..])][..], &[][..]),
        // The suffix selects two bodies.
        (&[("base", &["a", "b"][..])][..], &[(7, "a"), (7, "b")][..]),
    ] {
        let (mut ir, scope) = document(base(&[7]), states);
        let before = ir.design.features[1].clone();
        let (restated, found) = run(&mut ir, &scope, pairs);
        assert_eq!(ir.design.features[1], before);
        assert!(restated.0.is_empty());
        assert_eq!(found, losses());
    }
}

#[test]
fn a_listed_body_that_the_state_after_the_feature_lacks_keeps_the_whole_list_native() {
    let (mut ir, scope) = document(base(&[7, 8]), &[("before", &["x"]), ("base", &["x", "a"])]);
    let before = ir.design.features[1].clone();
    let (restated, found) = run(&mut ir, &scope, &[(7, "a"), (8, "b")]);
    assert_eq!(ir.design.features[1], before);
    assert!(restated.0.is_empty());
    assert_eq!(found, losses());
}

#[test]
fn a_suffix_that_no_pair_names_is_the_one_body_that_the_state_adds() {
    let (mut ir, scope) = document(base(&[7]), &[("before", &["x"]), ("base", &["x", "a"])]);
    let (_, losses) = run(&mut ir, &scope, &[(9, "x")]);
    let FeatureOperation::Stored { bodies, .. } = &ir.design.features[1].definition.operation
    else {
        panic!("expected stored bodies")
    };
    assert_eq!(bodies.as_deref(), Some(&[body("a")][..]));
    let [loss] = losses.as_slice() else {
        panic!("expected one loss, got {losses:?}")
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureBaseFeatureStateBodyAssumed.kind()
    );

    // Two such suffixes leave the order of the bodies open.
    let (mut ir, scope) = document(base(&[7, 8]), &[("base", &["a", "b"])]);
    let before = ir.design.features[1].clone();
    run(&mut ir, &scope, &[]);
    assert_eq!(ir.design.features[1], before);
}
