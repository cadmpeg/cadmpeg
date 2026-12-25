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
        held.entry((STREAM.to_owned(), *suffix))
            .and_modify(|held| *held = None)
            .or_insert_with(|| Some(body(key)));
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
    assert!(loss.message.contains("the body entity suffix 7;"));
}

#[test]
fn suffixes_that_no_pair_names_are_the_other_bodies_that_the_state_adds() {
    for (suffixes, pairs, expected, named) in [
        (
            &[7, 8, 9][..],
            &[][..],
            &["a", "b", "c"][..],
            "the body entity suffixes 7, 8, 9, and no record states which body",
        ),
        // A pair names one of the bodies, and its suffix keeps its place.
        (
            &[7, 8, 9][..],
            &[(8, "a")][..],
            &["b", "a", "c"][..],
            "the body entity suffixes 7, 9, and no record states which body",
        ),
        // One suffix is left for the one other body.
        (
            &[7, 8, 9][..],
            &[(7, "c"), (8, "a")][..],
            &["c", "a", "b"][..],
            "the body entity suffix 9;",
        ),
    ] {
        let (mut ir, scope) = document(
            base(suffixes),
            &[("before", &["x"]), ("base", &["x", "a", "b", "c"])],
        );
        let (_, losses) = run(&mut ir, &scope, pairs);
        let FeatureOperation::Stored { bodies, .. } = &ir.design.features[1].definition.operation
        else {
            panic!("expected stored bodies")
        };
        let expected = expected.iter().map(|key| body(key)).collect::<Vec<_>>();
        assert_eq!(bodies.as_deref(), Some(expected.as_slice()));
        let [loss] = losses.as_slice() else {
            panic!("expected one loss, got {losses:?}")
        };
        assert_eq!(
            loss.code,
            F3dLossCode::FeatureBaseFeatureStateBodyAssumed.kind()
        );
        assert!(loss.message.contains(named), "{}", loss.message);
    }
}

#[test]
fn suffixes_that_no_pair_names_stay_native_where_the_state_adds_another_count() {
    for (suffixes, after, pairs) in [
        // Fewer bodies than suffixes, then more.
        (&[7, 8][..], &["x", "a"][..], &[][..]),
        (&[7, 8][..], &["x", "a", "b", "c"][..], &[][..]),
        // One other body for two suffixes without a pair.
        (&[7, 8, 9][..], &["x", "a", "b"][..], &[(7, "a")][..]),
        // The state before the feature holds the body that a pair names.
        (&[7, 8][..], &["x", "a"][..], &[(7, "x")][..]),
        // One suffix twice does not select two bodies.
        (&[7, 7][..], &["x", "a", "b"][..], &[][..]),
        // The pairs of a suffix select two bodies.
        (&[7, 8][..], &["x", "a", "b"][..], &[(7, "a"), (7, "b")][..]),
    ] {
        let (mut ir, scope) = document(base(suffixes), &[("before", &["x"]), ("base", after)]);
        let before = ir.design.features[1].clone();
        let (restated, found) = run(&mut ir, &scope, pairs);
        assert_eq!(ir.design.features[1], before);
        assert!(restated.0.is_empty());
        assert_eq!(found, losses());
    }
}

fn eval_with_base(
    eval_key: &str,
    scope_def: &ProductDefinitionId,
    after: &str,
    base: StateBase,
    added: &[&str],
    removed: &[&str],
    has_content: bool,
) -> Evaluation {
    Evaluation {
        id: EvaluationId::mint(format!("f3d:eval:evaluation#{eval_key}")).unwrap(),
        scope: scope_def.clone(),
        configuration: None,
        of: Evaluated::State(Position::After(Member::Feature(id(after)))),
        status: EvaluationStatus::Current,
        content: has_content.then(|| StateContent {
            base,
            delta: StateDelta {
                removed: removed
                    .iter()
                    .map(|k| cadmpeg_ir::design::refs::RecordRef::Body(body(k)))
                    .collect(),
                records: Topology {
                    bodies: added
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
    }
}

#[test]
fn body_states_resolves_multi_hop_and_current_chains_and_deltas() {
    use cadmpeg_ir::design::evaluation::CurrentState;
    use cadmpeg_ir::design::scope::DesignScope;
    let (mut ir, scope) = document(base(&[7]), &[]);
    let def = scope.definition.clone();
    ir.geometry.bodies.push(Body {
        id: body("seed"),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    let at_end = Position::After(Member::Feature(id("base")));
    ir.design.scopes.push(DesignScope {
        definition: def.clone(),
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: vec![CurrentState {
            at: at_end.clone(),
            bodies: vec![body("seed"), body("missing_from_geom")],
            poses: BTreeMap::new(),
            status: EvaluationStatus::Current,
            native_ref: None,
        }],
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    // Chain: base -> before (adds "a", removes "seed") -> Current(["seed", "missing_from_geom"])
    ir.design.evaluations = vec![
        eval_with_base(
            "before",
            &def,
            "before",
            StateBase::Current(at_end),
            &["tmp"],
            &[],
            true,
        ),
        eval_with_base(
            "base",
            &def,
            "base",
            StateBase::Evaluation(EvaluationId::mint("f3d:eval:evaluation#before").unwrap()),
            &["a"],
            &["tmp", "seed"],
            true,
        ),
    ];
    let (_, losses) = run(&mut ir, &scope, &[(7, "a")]);
    assert!(matches!(
        &ir.design.features[1].definition.operation,
        FeatureOperation::Stored { bodies: Some(b), .. } if b == &[body("a")]
    ));
    assert!(losses.is_empty());

    // Direct ScopeBodies check confirms missing_from_geom is excluded and removed drops "tmp"/"seed".
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut resolver = ScopeBodies::new(&ctx, &ir, &scope);
    let before_set: BTreeSet<&str> = resolver.resolve(0).unwrap().iter().copied().collect();
    assert_eq!(
        before_set,
        BTreeSet::from([body("seed").as_str(), body("tmp").as_str()])
    );
    let base_set: BTreeSet<&str> = resolver.resolve(1).unwrap().iter().copied().collect();
    assert_eq!(base_set, BTreeSet::from([body("a").as_str()]));
}

#[test]
fn body_states_rejects_cycles_missing_targets_and_depth_over_limit() {
    let (mut ir, scope) = document(base(&[7]), &[]);
    let def = scope.definition.clone();
    let id_a = EvaluationId::mint("f3d:eval:evaluation#a").unwrap();
    let id_b = EvaluationId::mint("f3d:eval:evaluation#b").unwrap();
    // Cycle a -> b -> a
    ir.design.evaluations = vec![
        eval_with_base(
            "a",
            &def,
            "before",
            StateBase::Evaluation(id_b.clone()),
            &[],
            &[],
            true,
        ),
        eval_with_base(
            "b",
            &def,
            "base",
            StateBase::Evaluation(id_a.clone()),
            &["x"],
            &[],
            true,
        ),
        eval_with_base("nocontent", &def, "base", StateBase::Empty, &[], &[], false),
        eval_with_base(
            "miss_eval",
            &def,
            "base",
            StateBase::Evaluation(EvaluationId::mint("f3d:eval:evaluation#nope").unwrap()),
            &[],
            &[],
            true,
        ),
        eval_with_base(
            "miss_cur",
            &def,
            "base",
            StateBase::Current(Position::After(Member::Feature(id("base")))),
            &[],
            &[],
            true,
        ),
        eval_with_base("root", &def, "before", StateBase::Empty, &["x"], &[], true),
        eval_with_base(
            "hop1",
            &def,
            "base",
            StateBase::Evaluation(EvaluationId::mint("f3d:eval:evaluation#root").unwrap()),
            &[],
            &[],
            true,
        ),
    ];
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_state_chain_depth = 1;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut resolver = ScopeBodies::new(&ctx, &ir, &scope);
    assert!(resolver.resolve(0).is_none()); // cycle
    assert!(resolver.resolve(1).is_none()); // cycle
    assert!(resolver.resolve(2).is_none()); // missing content
    assert!(resolver.resolve(3).is_none()); // missing eval
    assert!(resolver.resolve(4).is_none()); // missing current
    assert!(resolver.resolve(5).is_some()); // depth 1 == limit
    assert!(resolver.resolve(6).is_none()); // depth 2 > limit
}
