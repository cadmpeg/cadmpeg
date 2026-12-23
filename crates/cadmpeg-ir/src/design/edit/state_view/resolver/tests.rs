// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_core::text::NonBlankString;

use super::*;
use crate::design::edit::states::{remove, upsert};
use crate::design::evaluation::{
    CurrentState, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use crate::design::names::{NativeName, NativeNameValue};
use crate::design::refs::{Evaluated, RecordRef};
use crate::design::scope::DesignScope;
use crate::design::selection::{PathStep, StepRef};
use crate::products::{InstanceBodies, ProductDefinition, Storage};
use crate::topology::{Body, BodyKind, Region};
use crate::transform::Transform;

fn id<T>(kind: &str, key: u32) -> T
where
    T: TryFrom<String>,
    T::Error: Debug,
{
    T::try_from(format!("test:resolver:{kind}#{key}")).unwrap()
}

fn position(key: u32) -> Position {
    Position::Start(id("container", key))
}

fn path(key: u32) -> OccurrencePath {
    OccurrencePath(vec![PathStep {
        occurrence: StepRef::Occurrence(id("occurrence", key)),
        configuration: None,
    }])
}

fn name(text: &str) -> NameEntry {
    NameEntry {
        name: None,
        native: Some(NativeName {
            codec: crate::codec_id!("test"),
            value: NativeNameValue::Text(NonBlankString::new(text).unwrap()),
        }),
    }
}

fn body(key: u32, label: Option<&str>) -> Body {
    Body {
        unstated: None,
        id: id("body", key),
        kind: BodyKind::Solid,
        transform: None,
        name: label.map(str::to_owned),
        color: None,
        visible: None,
    }
}

fn region(key: u32, body_key: u32) -> Region {
    Region::new(id("region", key), id("body", body_key), Vec::new())
}

fn eval_record(key: u32, scope_key: u32, base: StateBase, delta: StateDelta) -> Evaluation {
    Evaluation {
        id: id("evaluation", key),
        scope: id("definition", scope_key),
        configuration: None,
        of: Evaluated::State(position(key + 1)),
        status: EvaluationStatus::Current,
        content: Some(StateContent { base, delta }),
        native_ref: None,
    }
}

/// The state of an evaluation whose chain states every content, with each
/// delta applied to a whole copy of the state before it.
fn composed(ir: &CadIr, id: &EvaluationId) -> State {
    fn overlaid<K: Ord + Clone, V: Clone>(
        map: BTreeMap<K, V>,
        delta: &BTreeMap<K, Option<V>>,
    ) -> BTreeMap<K, V> {
        let kept = map.into_iter().filter(|(key, _)| !delta.contains_key(key));
        let set = delta
            .iter()
            .filter_map(|(key, value)| Some((key.clone(), value.clone()?)));
        kept.chain(set).collect()
    }
    let mut deltas = Vec::new();
    let mut next = Some(id);
    let mut state = State::default();
    while let Some(id) = next.take() {
        let mut evaluations = ir.design.evaluations.iter();
        let evaluation = evaluations.find(|found| &found.id == id).unwrap();
        let content = evaluation.content.as_ref().unwrap();
        deltas.push(&content.delta);
        match &content.base {
            StateBase::Evaluation(base) => next = Some(base),
            StateBase::Current(at) => {
                if let Some(current) = ir.current_state(&evaluation.scope, at) {
                    state = ir.extent(&evaluation.scope, current).unwrap();
                }
            }
            StateBase::Empty => {}
        }
    }
    for delta in deltas.into_iter().rev() {
        let removed = delta
            .removed
            .iter()
            .map(|record| record_ref_id(record).to_owned())
            .collect();
        remove(&mut state.records, &removed);
        upsert(&mut state.records, delta.records.clone());
        state = State {
            records: state.records,
            names: overlaid(state.names, &delta.names),
            owners: overlaid(state.owners, &delta.owners),
            members: overlaid(state.members, &delta.members),
            instance_bodies: overlaid(state.instance_bodies, &delta.instance_bodies),
            poses: overlaid(state.poses, &delta.poses),
        };
    }
    state
}

fn assert_equivalent_to_independent(
    ir: &CadIr,
    resolver: &mut EvaluationResolver<'_>,
    eval_id: &EvaluationId,
    limits: &ResourceLimits,
) -> Result<ResolvedState, StateResolutionError> {
    let expected = ir.resolved_evaluation_state(eval_id, limits);
    let actual = resolver.resolve(eval_id, limits);
    assert_eq!(actual, expected, "mismatch for {eval_id}");
    if let Ok(ref state) = actual {
        if let Some(eval) = ir.design.evaluations.iter().find(|e| &e.id == eval_id) {
            let mut raw = composed(ir, eval_id);
            let records = std::mem::take(&mut raw.records);
            let direct = ResolvedState::new(ir, &eval.scope, std::borrow::Cow::Owned(records), raw);
            assert_eq!(state, &direct, "direct compositor mismatch for {eval_id}");
        }
    }
    actual
}

fn chain_document(len: u32, current_root: bool, base_records: u32) -> CadIr {
    let mut ir = CadIr::empty();
    let mut owner_def = ProductDefinition::new(id("definition", 2), Storage::Embedded);
    let mut scope_def = ProductDefinition::new(id("definition", 1), Storage::Embedded);
    scope_def.occurrences = vec![id("occurrence", 1), id("occurrence", 2)];

    let mut root_bodies = Vec::new();
    let mut root_regions = Vec::new();
    for k in 1..=base_records {
        let b = body(k, Some(&format!("root-{k}")));
        let r = region(k, k);
        if k % 2 == 0 {
            owner_def.bodies.push(b.id.clone());
        } else {
            scope_def.bodies.push(b.id.clone());
        }
        root_bodies.push(b);
        root_regions.push(r);
    }
    if current_root {
        ir.geometry.bodies = root_bodies.clone();
        ir.geometry.regions = root_regions.clone();
        ir.design.names = (1..=base_records)
            .map(|k| (EntityRef::Body(id("body", k)), name(&format!("n-{k}"))))
            .collect::<BTreeMap<_, _>>()
            .into();
        scope_def.instance_bodies.push(InstanceBodies {
            occurrence: path(1),
            bodies: root_bodies.iter().take(1).map(|b| b.id.clone()).collect(),
        });
        ir.design.scopes.push(DesignScope {
            definition: id("definition", 1),
            roots: Vec::new(),
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: vec![CurrentState {
                at: position(1),
                bodies: root_bodies.iter().map(|b| b.id.clone()).collect(),
                poses: BTreeMap::from([(path(1), Transform::identity())]),
                status: EvaluationStatus::Current,
                native_ref: None,
            }],
            unproduced: BTreeSet::new(),
            unstated: None,
        });
    }
    ir.model.product_definitions.push(owner_def);
    ir.model.product_definitions.push(scope_def);

    for i in 1..=len {
        let mut delta = StateDelta::default();
        let base = if i == 1 {
            if current_root {
                StateBase::Current(position(1))
            } else {
                delta.records.bodies = root_bodies.clone();
                delta.records.regions = root_regions.clone();
                StateBase::Empty
            }
        } else {
            StateBase::Evaluation(id("evaluation", i - 1))
        };
        let target_body = 10_000 + i;
        delta
            .records
            .bodies
            .push(body(target_body, Some(&format!("step-{i}"))));
        delta.names.insert(
            EntityRef::Body(id("body", target_body)),
            Some(name(&format!("step-name-{i}"))),
        );
        delta.owners.insert(
            id("body", target_body),
            Some(id("definition", if i % 2 == 0 { 2 } else { 3 })),
        );
        delta
            .members
            .insert(id("occurrence", 1), Some(id("definition", (i % 3) + 1)));
        if i > 1 && i % 5 == 0 {
            delta
                .removed
                .push(RecordRef::Body(id("body", 10_000 + i - 1)));
            delta
                .names
                .insert(EntityRef::Body(id("body", 10_000 + i - 1)), None);
            delta.poses.insert(path(1), None);
        } else if i % 4 == 0 {
            delta.poses.insert(path(1), Some(Transform::identity()));
        }
        if i % 6 == 0 {
            delta
                .instance_bodies
                .insert(path(2), Some(vec![id("body", target_body)]));
        }
        ir.design.evaluations.push(eval_record(i, 1, base, delta));
    }
    ir
}

#[test]
fn forward_reverse_repeated_and_sibling_branches_match_independent_resolution() {
    for current_root in [false, true] {
        let n = 60_u32;
        let mut ir = chain_document(n, current_root, 4);
        // Add sibling branches off evaluations 10 and 30.
        let mut branch_a = eval_record(
            1001,
            1,
            StateBase::Evaluation(id("evaluation", 10)),
            StateDelta {
                records: crate::document::Topology {
                    bodies: vec![body(20_001, Some("branch-a"))],
                    ..Default::default()
                },
                removed: vec![RecordRef::Body(id("body", 10_009))],
                ..Default::default()
            },
        );
        branch_a.of = Evaluated::State(position(1001));
        let branch_b = eval_record(
            1002,
            1,
            StateBase::Evaluation(id("evaluation", 10)),
            StateDelta {
                records: crate::document::Topology {
                    bodies: vec![body(20_002, Some("branch-b"))],
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let branch_c = eval_record(
            1003,
            1,
            StateBase::Evaluation(id("evaluation", 30)),
            StateDelta {
                names: BTreeMap::from([(EntityRef::Body(id("body", 1)), None)]),
                ..Default::default()
            },
        );
        ir.design.evaluations.push(branch_a);
        ir.design.evaluations.push(branch_b);
        ir.design.evaluations.push(branch_c);

        let limits = ResourceLimits::default();
        let mut resolver = ir.evaluation_resolver().with_max_cached_states(16);

        // Forward order
        for i in 1..=n {
            assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", i), &limits)
                .unwrap();
        }
        // Repeated requests
        for i in [1, 15, 30, 60, 60, 15] {
            assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", i), &limits)
                .unwrap();
        }
        // Sibling branches
        for b in [1001, 1002, 1003] {
            assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", b), &limits)
                .unwrap();
        }
        // Reverse order on a fresh bounded session
        let mut rev_resolver = ir.evaluation_resolver().with_max_cached_states(16);
        for i in (1..=n).rev() {
            assert_equivalent_to_independent(&ir, &mut rev_resolver, &id("evaluation", i), &limits)
                .unwrap();
        }
        assert!(rev_resolver.cached_state_count() <= 16);
    }
}

#[test]
fn scaling_counters_grow_with_unique_ancestry_not_sum_of_ancestry_lengths() {
    let n = 120_u32;
    let mut ir = chain_document(n, true, 10);
    // Add 1500 unrelated evaluations to verify O(1) lookup rather than O(E * N^2).
    for k in 5_000..6_500 {
        ir.design
            .evaluations
            .push(eval_record(k, 1, StateBase::Empty, StateDelta::default()));
    }
    let limits = ResourceLimits::default();

    // 1) Forward pass over all N evaluations: O(N) deltas and links, 1 extent.
    let mut forward = ir.evaluation_resolver();
    for i in 1..=n {
        forward.resolve(&id("evaluation", i), &limits).unwrap();
    }
    let f_stats = *forward.stats();
    assert_eq!(f_stats.applied_deltas, usize::try_from(n).unwrap());
    assert_eq!(f_stats.extent_computations, 1);
    assert!(
        f_stats.traversed_links <= usize::try_from(n * 2).unwrap(),
        "expected linear link traversal, got {}",
        f_stats.traversed_links
    );

    // 2) Repeated requests hit cache with 0 extra deltas, 0 traversed links, 0 extents.
    forward.reset_stats();
    for i in (n - 20)..=n {
        forward.resolve(&id("evaluation", i), &limits).unwrap();
    }
    let repeat_stats = *forward.stats();
    assert_eq!(repeat_stats.applied_deltas, 0);
    assert_eq!(repeat_stats.traversed_links, 0);
    assert_eq!(repeat_stats.extent_computations, 0);
    assert_eq!(repeat_stats.cache_hits, 21);

    // 3) Reverse pass with bounded cache (32 slots for N = 120): O(N) deltas, NOT N*(N+1)/2 = 7260.
    let mut reverse = ir.evaluation_resolver().with_max_cached_states(32);
    for i in (1..=n).rev() {
        reverse.resolve(&id("evaluation", i), &limits).unwrap();
    }
    let r_stats = *reverse.stats();
    assert_eq!(r_stats.extent_computations, 1);
    assert!(
        r_stats.applied_deltas <= usize::try_from(n * 2).unwrap(),
        "expected <= 2*N deltas in reverse order, got {}",
        r_stats.applied_deltas
    );
    assert!(
        r_stats.traversed_links <= usize::try_from(n * 3).unwrap(),
        "expected linear links in reverse order, got {}",
        r_stats.traversed_links
    );

    // 4) Sibling branches sharing a deep trunk: shared trunk walked/applied once.
    let trunk = 80_u32;
    let branches = 25_u32;
    let mut branched_ir = chain_document(trunk, true, 5);
    for b in 1..=branches {
        let mut delta = StateDelta::default();
        delta.records.bodies.push(body(30_000 + b, Some("branch")));
        branched_ir.design.evaluations.push(eval_record(
            1_000 + b,
            1,
            StateBase::Evaluation(id("evaluation", trunk)),
            delta,
        ));
    }
    let mut branched = branched_ir.evaluation_resolver().with_max_cached_states(16);
    for b in 1..=branches {
        branched
            .resolve(&id("evaluation", 1_000 + b), &limits)
            .unwrap();
    }
    let b_stats = *branched.stats();
    assert_eq!(b_stats.extent_computations, 1);
    assert_eq!(
        b_stats.applied_deltas,
        usize::try_from(trunk + branches).unwrap()
    );
}

#[test]
fn hashed_identities_scale_with_base_plus_deltas_when_modifying_large_arena() {
    let base_bodies = 200_u32;
    let chain_len = 80_u32;
    let mut ir = chain_document(chain_len, false, base_bodies);
    // Every delta modifies one existing body in the 200-body arena.
    for i in 2..=chain_len {
        let target = ((i - 2) % base_bodies) + 1;
        ir.design.evaluations[usize::try_from(i - 1).unwrap()]
            .content
            .as_mut()
            .unwrap()
            .delta
            .records
            .bodies = vec![body(target, Some(&format!("updated-{i}")))];
    }
    let limits = ResourceLimits::default();

    // Resolving the tip of an 80-step chain over 200 bodies hashes only O(M + N),
    // NOT O(M * N) from rebuilding arena indexes per delta.
    let mut tip_resolver = ir.evaluation_resolver();
    assert_equivalent_to_independent(
        &ir,
        &mut tip_resolver,
        &id("evaluation", chain_len),
        &limits,
    )
    .unwrap();
    let tip_hashed = tip_resolver.stats().hashed_identities;
    assert!(
        tip_hashed < usize::try_from(base_bodies * 4 + chain_len * 4).unwrap(),
        "tip hashed identities grew with M * N: {tip_hashed}"
    );

    // Resolving all N outputs scales with O(M + N * output_bodies), NOT O(M * N^2).
    let mut resolver = ir.evaluation_resolver();
    for i in 1..=chain_len {
        assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", i), &limits)
            .unwrap();
    }
    let hashed = resolver.stats().hashed_identities;
    assert!(
        hashed
            < usize::try_from(base_bodies * chain_len + base_bodies * 4 + chain_len * 10).unwrap(),
        "hashed identities grew super-linearly: {hashed}"
    );
}

#[test]
fn bounded_cache_retention_and_structural_sharing_bound_unique_records() {
    let base_records = 50_u32;
    let chain_len = 120_u32;
    let ir = chain_document(chain_len, false, base_records);
    let limits = ResourceLimits::default();

    // Small bounded cache: retains at most 6 snapshots, and regions are structurally shared.
    let mut bounded = ir.evaluation_resolver().with_max_cached_states(6);
    for i in 1..=chain_len {
        bounded.resolve(&id("evaluation", i), &limits).unwrap();
        assert!(bounded.cached_state_count() <= 6);
    }
    let retained = bounded.retained_topology_stats();
    assert_eq!(retained.cached_states, 6);
    assert!(
        retained.unique_records < retained.logical_records,
        "expected structural sharing (unique {} < logical {})",
        retained.unique_records,
        retained.logical_records
    );
    // Regions arena is never modified after evaluation 1, so only 1 shared region Vec exists.
    assert!(
        retained.unique_arenas <= 7,
        "expected shared region arena + <= 6 body arenas, got {}",
        retained.unique_arenas
    );

    // Shrinking max_cached_states evicts immediately.
    bounded.set_max_cached_states(2);
    assert!(bounded.cached_state_count() <= 2);
    assert!(bounded.retained_topology_stats().cached_states <= 2);

    // Explicit eviction & clearing drop retained topology records.
    assert!(bounded.evict_state(&id("evaluation", chain_len)));
    bounded.clear_state_cache();
    let cleared = bounded.retained_topology_stats();
    assert_eq!(cleared.cached_states, 0);
    assert_eq!(cleared.logical_records, 0);
    assert_eq!(cleared.unique_records, 0);
    assert_eq!(cleared.unique_arenas, 0);

    // Zero cache mode retains nothing across calls while still resolving accurately.
    let mut zero_cache = ir.evaluation_resolver().with_max_cached_states(0);
    let s = assert_equivalent_to_independent(
        &ir,
        &mut zero_cache,
        &id("evaluation", chain_len),
        &limits,
    )
    .unwrap();
    assert!(!s.records().bodies.is_empty());
    assert_eq!(zero_cache.cached_state_count(), 0);
    assert_eq!(zero_cache.retained_topology_stats().unique_records, 0);
}

#[test]
fn duplicate_ids_preserve_first_match_semantics() {
    let mut ir = CadIr::empty();
    let first = eval_record(
        1,
        1,
        StateBase::Empty,
        StateDelta {
            records: crate::document::Topology {
                bodies: vec![body(1, Some("first"))],
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let second_same_id = eval_record(
        1,
        2,
        StateBase::Empty,
        StateDelta {
            records: crate::document::Topology {
                bodies: vec![body(99, Some("second"))],
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let child = eval_record(
        2,
        1,
        StateBase::Evaluation(id("evaluation", 1)),
        StateDelta::default(),
    );
    ir.design.evaluations = vec![first, second_same_id, child];

    let limits = ResourceLimits::default();
    let mut resolver = ir.evaluation_resolver();
    assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", 1), &limits).unwrap();
    let state = assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", 2), &limits)
        .unwrap();
    assert_eq!(state.records().bodies, vec![body(1, Some("first"))]);

    // First entry without content shadows a later entry that has content.
    let mut unstored_first = eval_record(3, 1, StateBase::Empty, StateDelta::default());
    unstored_first.content = None;
    let stored_later = eval_record(3, 1, StateBase::Empty, StateDelta::default());
    let child_of_3 = eval_record(
        4,
        1,
        StateBase::Evaluation(id("evaluation", 3)),
        StateDelta::default(),
    );
    ir.design
        .evaluations
        .extend([unstored_first, stored_later, child_of_3]);

    let mut resolver2 = ir.evaluation_resolver();
    assert_eq!(
        assert_equivalent_to_independent(&ir, &mut resolver2, &id("evaluation", 3), &limits),
        Err(StateResolutionError::MissingContent(id("evaluation", 3)))
    );
    assert_eq!(
        assert_equivalent_to_independent(&ir, &mut resolver2, &id("evaluation", 4), &limits),
        Err(StateResolutionError::MissingContent(id("evaluation", 3)))
    );
}

#[test]
fn cycles_missing_content_and_depth_limit_boundaries_preserve_all_refusals() {
    let mut ir = CadIr::empty();
    // 2-cycle (1 <-> 2) plus tail (3 -> 1)
    let e1 = eval_record(
        1,
        1,
        StateBase::Evaluation(id("evaluation", 2)),
        StateDelta::default(),
    );
    let e2 = eval_record(
        2,
        1,
        StateBase::Evaluation(id("evaluation", 1)),
        StateDelta::default(),
    );
    let e3 = eval_record(
        3,
        1,
        StateBase::Evaluation(id("evaluation", 1)),
        StateDelta::default(),
    );
    // Missing content (4) and child (5 -> 4)
    let mut e4 = eval_record(4, 1, StateBase::Empty, StateDelta::default());
    e4.content = None;
    let e5 = eval_record(
        5,
        1,
        StateBase::Evaluation(id("evaluation", 4)),
        StateDelta::default(),
    );
    // Missing base (6 -> 999)
    let e6 = eval_record(
        6,
        1,
        StateBase::Evaluation(id("evaluation", 999)),
        StateDelta::default(),
    );
    // Missing current state (7 -> Current(1))
    let e7 = eval_record(7, 1, StateBase::Current(position(1)), StateDelta::default());
    // Valid chain of depth 3: 10 -> 11 -> 12
    let e10 = eval_record(10, 1, StateBase::Empty, StateDelta::default());
    let e11 = eval_record(
        11,
        1,
        StateBase::Evaluation(id("evaluation", 10)),
        StateDelta::default(),
    );
    let e12 = eval_record(
        12,
        1,
        StateBase::Evaluation(id("evaluation", 11)),
        StateDelta::default(),
    );

    ir.design.evaluations = vec![e1, e2, e3, e4, e5, e6, e7, e10, e11, e12];

    let default_limits = ResourceLimits::default();
    let limit_zero = ResourceLimits {
        max_state_chain_depth: 0,
        ..ResourceLimits::default()
    };
    let limit_one = ResourceLimits {
        max_state_chain_depth: 1,
        ..ResourceLimits::default()
    };
    let limit_two = ResourceLimits {
        max_state_chain_depth: 2,
        ..ResourceLimits::default()
    };

    let mut resolver = ir.evaluation_resolver();

    // Cycles preserve exact starting entry node id across shared session queries.
    assert_eq!(
        assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", 1), &limit_one),
        Err(StateResolutionError::ChainDepthExceeded { limit: 1 })
    );
    assert_eq!(
        assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", 1), &default_limits),
        Err(StateResolutionError::Cycle(id("evaluation", 1)))
    );
    assert_eq!(
        assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", 2), &default_limits),
        Err(StateResolutionError::Cycle(id("evaluation", 2)))
    );
    assert_eq!(
        assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", 3), &limit_two),
        Err(StateResolutionError::ChainDepthExceeded { limit: 2 })
    );
    assert_eq!(
        assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", 3), &default_limits),
        Err(StateResolutionError::Cycle(id("evaluation", 1)))
    );

    // Missing content and limit=0 boundary.
    assert_eq!(
        assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", 4), &limit_zero),
        Err(StateResolutionError::MissingContent(id("evaluation", 4)))
    );
    assert_eq!(
        assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", 5), &limit_zero),
        Err(StateResolutionError::ChainDepthExceeded { limit: 0 })
    );
    assert_eq!(
        assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", 5), &limit_one),
        Err(StateResolutionError::MissingContent(id("evaluation", 4)))
    );

    // Missing evaluation & missing current state across limit boundaries.
    for target in [6, 7] {
        assert_eq!(
            assert_equivalent_to_independent(
                &ir,
                &mut resolver,
                &id("evaluation", target),
                &limit_zero
            ),
            Err(StateResolutionError::ChainDepthExceeded { limit: 0 })
        );
        assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", target), &limit_one)
            .unwrap_err();
    }
    assert_eq!(
        assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", 999), &limit_zero),
        Err(StateResolutionError::MissingEvaluation(id(
            "evaluation",
            999
        )))
    );

    // Cached deeper chain MUST NOT bypass a subsequent shorter depth ceiling,
    // and cached failure at shorter ceiling MUST NOT prevent a deeper limit from succeeding.
    assert!(assert_equivalent_to_independent(
        &ir,
        &mut resolver,
        &id("evaluation", 12),
        &default_limits
    )
    .is_ok());
    assert_eq!(
        assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", 12), &limit_two),
        Err(StateResolutionError::ChainDepthExceeded { limit: 2 })
    );
    assert_eq!(
        assert_equivalent_to_independent(&ir, &mut resolver, &id("evaluation", 11), &limit_one),
        Err(StateResolutionError::ChainDepthExceeded { limit: 1 })
    );
    assert!(assert_equivalent_to_independent(
        &ir,
        &mut resolver,
        &id("evaluation", 11),
        &limit_two
    )
    .is_ok());

    // Repeated failure lookups traverse 0 links once cached.
    resolver.reset_stats();
    for _ in 0..5 {
        assert_eq!(
            resolver.resolve(&id("evaluation", 3), &default_limits),
            Err(StateResolutionError::Cycle(id("evaluation", 1)))
        );
    }
    assert_eq!(resolver.stats().traversed_links, 0);
}

#[test]
fn resolve_with_parent_advances_incrementally_and_preserves_scope_and_limits() {
    let mut ir = chain_document(30, true, 6);
    // Evaluation 31 is in scope 9 (different from parent 30's scope 1).
    let cross_scope = eval_record(
        31,
        9,
        StateBase::Evaluation(id("evaluation", 30)),
        StateDelta {
            records: crate::document::Topology {
                bodies: vec![body(50_001, Some("unowned-body"))],
                ..Default::default()
            },
            ..Default::default()
        },
    );
    ir.design.evaluations.push(cross_scope);

    let limits = ResourceLimits::default();
    let mut resolver = ir.evaluation_resolver().with_max_cached_states(0);
    let mut prev_id = id("evaluation", 1);
    let mut prev_state = resolver.resolve(&prev_id, &limits).unwrap();
    assert_eq!(
        prev_state,
        ir.resolved_evaluation_state(&prev_id, &limits).unwrap()
    );

    let mut e30_state = None;
    for i in 2..=31 {
        let cur_id = id("evaluation", i);
        let cur_state = resolver
            .resolve_with_parent(&prev_id, &prev_state, &cur_id, &limits)
            .unwrap();
        assert_eq!(
            cur_state,
            ir.resolved_evaluation_state(&cur_id, &limits).unwrap(),
            "mismatch at {cur_id}"
        );
        if i == 30 {
            e30_state = Some(cur_state.clone());
        }
        prev_id = cur_id;
        prev_state = cur_state;
    }
    assert_eq!(resolver.cached_state_count(), 0);
    assert_eq!(resolver.stats().applied_deltas, 31);
    assert_eq!(resolver.stats().extent_computations, 1);

    // Passing a valid parent does NOT bypass a tighter depth ceiling on the child.
    let tight = ResourceLimits {
        max_state_chain_depth: 10,
        ..ResourceLimits::default()
    };
    let e30_state = e30_state.unwrap();
    assert_eq!(
        resolver.resolve_with_parent(
            &id("evaluation", 30),
            &e30_state,
            &id("evaluation", 31),
            &tight
        ),
        Err(StateResolutionError::ChainDepthExceeded { limit: 10 })
    );

    // Passing an unrelated parent falls back cleanly to resolving the target.
    let unrelated = resolver.resolve(&id("evaluation", 5), &limits).unwrap();
    let e20 = resolver
        .resolve_with_parent(
            &id("evaluation", 5),
            &unrelated,
            &id("evaluation", 20),
            &limits,
        )
        .unwrap();
    assert_eq!(
        e20,
        ir.resolved_evaluation_state(&id("evaluation", 20), &limits)
            .unwrap()
    );
}

#[test]
fn resolve_current_reuses_extent_cache_and_matches_resolved_current_state() {
    let ir = chain_document(5, true, 6);
    let mut resolver = ir.evaluation_resolver();
    let scope = id("definition", 1);
    let at = position(1);
    let first = resolver.resolve_current(&scope, &at).unwrap();
    assert_eq!(first, ir.resolved_current_state(&scope, &at).unwrap());
    assert_eq!(resolver.stats().extent_computations, 1);

    let second = resolver.resolve_current(&scope, &at).unwrap();
    assert_eq!(second, first);
    assert_eq!(resolver.stats().extent_computations, 1);
    assert_eq!(resolver.stats().cache_hits, 1);

    // Evaluation based on the same current state reuses the cached extent too.
    let eval_one = resolver
        .resolve(&id("evaluation", 1), &ResourceLimits::default())
        .unwrap();
    assert_eq!(
        eval_one,
        ir.resolved_evaluation_state(&id("evaluation", 1), &ResourceLimits::default())
            .unwrap()
    );
    assert_eq!(resolver.stats().extent_computations, 1);
}

#[test]
fn empty_current_state_root_and_direct_compositor_equivalence() {
    let mut ir = chain_document(15, true, 0);
    // Replace current state with empty bodies and verify empty current root.
    ir.design.scopes[0].current[0].bodies.clear();
    ir.geometry.bodies.clear();
    ir.geometry.regions.clear();
    let limits = ResourceLimits::default();
    let mut resolver = ir.evaluation_resolver();
    for i in 1..=15 {
        let eval_id = id("evaluation", i);
        let resolved = resolver.resolve(&eval_id, &limits).unwrap();
        let mut raw = composed(&ir, &eval_id);
        let records = std::mem::take(&mut raw.records);
        let via_compositor = ResolvedState::new(
            &ir,
            &ir.design.evaluations[usize::try_from(i - 1).unwrap()].scope,
            std::borrow::Cow::Owned(records),
            raw,
        );
        assert_eq!(resolved, via_compositor);
    }
}
