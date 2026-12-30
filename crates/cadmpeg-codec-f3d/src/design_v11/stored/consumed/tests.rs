// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::design::refs::Evaluated;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::topology::{Body, BodyKind};

use super::*;
use crate::test_support::stored_states::{base, body, document, id, STREAM};

fn losses() -> Vec<LossNote> {
    let feature = id("base");
    vec![
        crate::design_v11::state_picks::native_operand_loss(
            &feature,
            &BTreeSet::from(["f3d:body_entity_suffixes".to_owned()]),
        ),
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
        cadmpeg_core::decode::insert_unique_with(&mut held, (STREAM.to_owned(), *suffix), || {
            Some(body(key))
        });
    }
    let mut found = Vec::new();
    let not_current = (&held, &BTreeMap::new(), &BTreeSet::new());
    let restated = restate(&ctx, ir, scope, not_current, &mut found).unwrap();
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
fn a_base_feature_that_states_its_bodies_still_omits_their_placement() {
    let (mut ir, scope) = document(base(&[7]), &[("before", &["x"]), ("base", &["x", "a"])]);
    let (restated, _) = run(&mut ir, &scope, &[(7, "a")]);
    let omitted = |operands: &str| {
        F3dLossCode::FeatureDesignOperandOmitted.note(format!(
            "feature {}: the design operation does not state {operands}.",
            id("base")
        ))
    };
    let mut losses = vec![omitted(&format!("{UNREAD_BODIES}, the placement"))];
    let mut incomplete = BTreeSet::from([id("base")]);
    restated.note(&mut losses, &mut incomplete, &mut BTreeSet::new());
    assert_eq!(losses, [omitted("the placement")]);
    assert_eq!(incomplete, BTreeSet::from([id("base")]));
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
        (&[("before", &["x"][..])][..], &[(7, "a")][..]),
        (&[("base", &["x"][..])][..], &[(7, "a")][..]),
        (
            &[("before", &["a"][..]), ("base", &["a"][..])][..],
            &[(7, "a")][..],
        ),
        (&[("base", &["a", "b"][..])][..], &[][..]),
        (&[("before", &["a"][..]), ("base", &["a"][..])][..], &[][..]),
        (&[("base", &["a", "b"][..])][..], &[(7, "a"), (7, "b")][..]),
    ] {
        let (mut ir, scope) = document(base(&[7]), states);
        let before = ir.design.features[1].clone();
        let (restated, found) = run(&mut ir, &scope, pairs);
        assert_eq!(ir.design.features[1], before);
        assert!(restated.base.is_empty());
        assert_eq!(found, losses());
    }
}

#[test]
fn a_listed_body_that_the_state_after_the_feature_lacks_keeps_the_whole_list_native() {
    let (mut ir, scope) = document(base(&[7, 8]), &[("before", &["x"]), ("base", &["x", "a"])]);
    let before = ir.design.features[1].clone();
    let (restated, found) = run(&mut ir, &scope, &[(7, "a"), (8, "b")]);
    assert_eq!(ir.design.features[1], before);
    assert!(restated.base.is_empty());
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
        (
            &[7, 8, 9][..],
            &[(8, "a")][..],
            &["b", "a", "c"][..],
            "the body entity suffixes 7, 9, and no record states which body",
        ),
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
        (&[7, 8][..], &["x", "a"][..], &[][..]),
        (&[7, 8][..], &["x", "a", "b", "c"][..], &[][..]),
        (&[7, 8, 9][..], &["x", "a", "b"][..], &[(7, "a")][..]),
        (&[7, 8][..], &["x", "a"][..], &[(7, "x")][..]),
        (&[7, 7][..], &["x", "a", "b"][..], &[][..]),
        (&[7, 8][..], &["x", "a", "b"][..], &[(7, "a"), (7, "b")][..]),
    ] {
        let (mut ir, scope) = document(base(suffixes), &[("before", &["x"]), ("base", after)]);
        let before = ir.design.features[1].clone();
        let (restated, found) = run(&mut ir, &scope, pairs);
        assert_eq!(ir.design.features[1], before);
        assert!(restated.base.is_empty());
        assert_eq!(found, losses());
    }
}

const UNSTATED: &str = "the design operation states neither the controls of its scope nor the 1 records that the scope lists.";

/// The operation of `base` once the states of `ir` give its bodies, and the
/// losses. The bodies `consumed` are those that its states insert and that are
/// not current.
fn run_derived(
    operation: FeatureOperation,
    states: &[(&str, &[&str])],
    consumed: &[&str],
    inferred: &[&str],
) -> (FeatureOperation, Vec<LossNote>) {
    let (mut ir, scope) = document(operation, states);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let consumed = consumed.iter().map(|key| body(key)).collect::<Vec<_>>();
    let derived = Unbound::Derived {
        changed: consumed.clone(),
        inserted: consumed,
    };
    let reported = Reported {
        id: id("base"),
        unbound: derived,
    };
    let unbound = [(id("base"), vec![reported])].into();
    let inferred = inferred.iter().map(|key| id(key)).collect();
    let mut losses = ["before", "base"].map(|key| native_loss(&id(key))).to_vec();
    let not_current = (&PairBodies::new(), &unbound, &inferred);
    let restated = restate(&ctx, &mut ir, &scope, not_current, &mut losses).unwrap();
    let mut incomplete = BTreeSet::from([id("base")]);
    let mut cleared = BTreeSet::new();
    restated.note(&mut losses, &mut incomplete, &mut cleared);
    assert_eq!(incomplete, BTreeSet::from([id("base")]));
    assert!(cleared.is_empty());
    let operation = ir.design.features[1].definition.operation.clone();
    (operation, losses)
}

fn native_loss(feature: &FeatureId) -> LossNote {
    F3dLossCode::FeatureNativeValueOmitted
        .note(format!("feature {feature}: {UNSTATED}"))
        .about(feature)
}

fn derived_base() -> FeatureOperation {
    FeatureOperation::Native {
        kind: CodecName::new(&cadmpeg_ir::codec_id!("f3d"), "Derived Base Feature").unwrap(),
        marker: None,
        geometry: None,
        native_options: cadmpeg_ir::design::options::NativeOptions::new(),
        source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
    }
}

fn stored(keys: &[&str]) -> FeatureOperation {
    super::super::bodies(keys.iter().map(|key| body(key)).collect())
}

#[test]
fn a_derived_base_states_the_consumed_bodies_that_the_state_after_it_adds() {
    let omitted = F3dLossCode::FeatureDesignOperandOmitted.note(format!(
        "feature {}: the design operation does not state the source and the frame of the derived bodies.",
        id("base")
    ));
    for (states, consumed, expected) in [
        (&[("base", &["a"][..])][..], &["a"][..], &["a"][..]),
        (
            &[("before", &["x"][..]), ("base", &["x", "a", "b"][..])][..],
            &["a", "b"][..],
            &["a", "b"][..],
        ),
        // The state before the feature holds one of the bodies.
        (
            &[("before", &["x"][..]), ("base", &["x", "a"][..])][..],
            &["x", "a"][..],
            &["a"][..],
        ),
    ] {
        let (operation, losses) = run_derived(derived_base(), states, consumed, &[]);
        assert_eq!(operation, stored(expected));
        assert_eq!(losses, [native_loss(&id("before")), omitted.clone()]);
    }
}

#[test]
fn a_derived_base_that_states_its_current_bodies_gains_the_consumed_ones() {
    let kept = ["before", "base"].map(|key| native_loss(&id(key)));
    let states = [("before", &["x"][..]), ("base", &["x", "a", "b", "c"][..])];
    let (operation, losses) = run_derived(stored(&["b"]), &states, &["a", "c"], &[]);
    assert_eq!(operation, stored(&["b", "a", "c"]));
    assert_eq!(losses, kept);
    // The state does not add the body that the feature states.
    for current in ["x", "d"] {
        let consumed = ["a", "b", "c"];
        let (operation, losses) = run_derived(stored(&[current]), &states, &consumed, &[]);
        assert_eq!(operation, stored(&[current]));
        assert_eq!(losses, kept);
    }
}

#[test]
fn a_derived_base_stays_native_where_the_states_do_not_prove_its_bodies() {
    let kept = ["before", "base"].map(|key| native_loss(&id(key)));
    for (states, consumed, inferred) in [
        // No state after the feature, and one that adds no body.
        (&[("before", &["x"][..])][..], &["a"][..], &[][..]),
        (
            &[("before", &["a"][..]), ("base", &["a"][..])][..],
            &["a"][..],
            &[][..],
        ),
        // The state adds a body that the scope does not insert.
        (&[("base", &["a", "b"][..])][..], &["a"][..], &[][..]),
        // The history of the feature is an inference.
        (&[("base", &["a"][..])][..], &["a"][..], &["base"][..]),
    ] {
        let (operation, losses) = run_derived(derived_base(), states, consumed, inferred);
        assert_eq!(operation, derived_base());
        assert_eq!(losses, kept);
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
                        .map(|key| Body::new(body(key), BodyKind::Solid))
                        .collect(),
                    ..Topology::default()
                },
                ..StateDelta::default()
            },
        }),
        ..Evaluation::new(
            EvaluationId::mint(format!("f3d:eval:evaluation#{eval_key}")).unwrap(),
            scope_def.clone(),
            Evaluated::State(Position::After(Member::Feature(id(after)))),
            EvaluationStatus::Current,
        )
    }
}

#[test]
fn body_states_resolves_multi_hop_and_current_chains_and_deltas() {
    use cadmpeg_ir::design::evaluation::CurrentState;
    use cadmpeg_ir::design::scope::DesignScope;
    let (mut ir, scope) = document(base(&[7]), &[]);
    let def = scope.definition.clone();
    ir.geometry
        .bodies
        .push(Body::new(body("seed"), BodyKind::Solid));
    let at_end = Position::After(Member::Feature(id("base")));
    ir.design.scopes.push(DesignScope {
        definition: def.clone(),
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: vec![CurrentState {
            bodies: vec![body("seed"), body("missing_from_geom")],
            ..CurrentState::new(at_end.clone(), EvaluationStatus::Current)
        }],
        unproduced: BTreeSet::new(),
        unstated: None,
    });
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
    assert!(resolver.resolve(0).is_none());
    assert!(resolver.resolve(1).is_none());
    assert!(resolver.resolve(2).is_none());
    assert!(resolver.resolve(3).is_none());
    assert!(resolver.resolve(4).is_none());
    assert!(resolver.resolve(5).is_some());
    assert!(resolver.resolve(6).is_none());
}
