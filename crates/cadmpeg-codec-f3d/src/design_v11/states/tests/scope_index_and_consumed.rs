// SPDX-License-Identifier: Apache-2.0
//! Targeted tests for `ScopeCurrentIndex`, `Current::firsts` vs `Current::lasts`,
//! compact `ConsumedTimeline` / content-ordered `ConsumedRank`, aggregate-capped
//! `DigestCache`, and scan-free `Reader::emit` fast paths (T17, T18, T23, T25).

use crate::design::scope_histories::ScopeHistories;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, WorkBudget};
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::design::evaluation::StateDelta;
use cadmpeg_ir::design::names::NameEntry;
use cadmpeg_ir::geometry::helix::{HelixCurveConstruction, HelixFrame};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralCurve};
use cadmpeg_ir::ids::{CurveId, EdgeId, ProceduralCurveId, RegionId, ShellId, UnknownId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::topology::{Edge, EdgeCarrier};

use super::super::consumed::{ConsumedRank, ConsumedTimeline, RankedWant};
use super::super::steps::{step_with_revisions, Geometry, RevisionDiff};
use super::super::{
    add_owned_states, prepare_projection_with_workers_and_ids, reset_perf_counters,
    resolve_carry_id, scope_current_index_builds, stated, stated_bodies_builds, unstepped_scans,
    CarryChoice, DigestCache, HistorySource, Inputs, Records, SharedDocumentIds,
    MAX_DIGEST_CACHE_BYTES,
};
use super::*;

fn helix_procedural_curve(id: &str, pitch_z: f64) -> ProceduralCurve {
    let definition = HelixCurveConstruction::try_new(
        [0.0, 1.0],
        HelixFrame {
            center: Point3::new(0.0, 0.0, 0.0),
            major: Vector3::new(1.0, 0.0, 0.0),
            minor: Vector3::new(0.0, 1.0, 0.0),
            pitch: Vector3::new(0.0, 0.0, pitch_z),
            axis: Vector3::new(0.0, 0.0, 1.0),
        },
        0.0,
        None,
    )
    .expect("valid helix");
    ProceduralCurve::new(
        ProceduralCurveId::mint(id.to_owned()).expect("identity grammar"),
        ProceduralCurveDefinition::Helix(definition),
    )
}

fn helix_topology(curve_id: &str, proc_id: &str, pitch_z: f64) -> Topology {
    let proc_curve = helix_procedural_curve(proc_id, pitch_z);
    Topology {
        curves: vec![Curve::new(
            CurveId::mint(curve_id.to_owned()).expect("identity grammar"),
            CurveGeometry::Procedural {
                construction: proc_curve.id.clone(),
                cache: None,
            },
        )],
        procedural_curves: vec![proc_curve],
        ..Topology::default()
    }
}

/// T17: Duplicate current procedural IDs must use `Current::firsts` in
/// `version()` and `Current::lasts` in `stated()` / `Reader::notes`.
#[test]
fn t17_duplicate_current_procedural_ids_use_firsts_in_version_and_lasts_in_stated() {
    let proc_id = "f3d:brep:procedural_curve#dup";
    let curve_id = "f3d:brep:entity#dup_curve";
    let first_proc = helix_procedural_curve(proc_id, -1.0);
    let last_proc = helix_procedural_curve(proc_id, -2.0);
    let head_proc = helix_procedural_curve(proc_id, -3.0);
    assert_ne!(first_proc, last_proc);
    assert_ne!(first_proc, head_proc);
    assert_ne!(last_proc, head_proc);

    let owner_curve = Curve::new(
        CurveId::mint(curve_id.to_owned()).expect("identity grammar"),
        CurveGeometry::Procedural {
            construction: first_proc.id.clone(),
            cache: None,
        },
    );
    let wire_edge = Edge::new(
        EdgeId::mint("f3d:brep:entity#dup_edge").expect("identity grammar"),
        EdgeCarrier::new(Some(owner_curve.id.clone()), Some([0.0, 1.0])).expect("carrier"),
    );
    let mut current = Topology {
        edges: vec![wire_edge.clone()],
        curves: vec![owner_curve.clone()],
        procedural_curves: vec![first_proc.clone(), last_proc.clone()],
        ..Topology::default()
    };
    current.push_wire_body(
        WireBodyIds {
            body: BodyId::mint("f3d:brep:entity#dup_body").expect("identity grammar"),
            region: RegionId::mint("f3d:brep:entity#dup_region").expect("identity grammar"),
            shell: ShellId::mint("f3d:brep:entity#dup_shell").expect("identity grammar"),
        },
        vec![wire_edge.id.clone()],
        Vec::new(),
    );
    let mut head = Topology {
        edges: vec![wire_edge.clone()],
        curves: vec![owner_curve],
        procedural_curves: vec![head_proc],
        ..Topology::default()
    };
    head.push_wire_body(
        WireBodyIds {
            body: BodyId::mint("f3d:brep:entity#dup_body").expect("identity grammar"),
            region: RegionId::mint("f3d:brep:entity#dup_region").expect("identity grammar"),
            shell: ShellId::mint("f3d:brep:entity#dup_shell").expect("identity grammar"),
        },
        vec![wire_edge.id],
        Vec::new(),
    );

    // 1. Direct `version()` check: substituting a head-matching record picks `Current::firsts`.
    let current_index = Current::new(&current);
    let (versions, sparse) = Versions::new_sparse(&head, &current_index);
    let mut delta = StateDelta::default();
    step_with_revisions(
        &Topology::default(),
        &head,
        Geometry {
            head: &sparse,
            current: &current,
        },
        &versions,
        &RevisionDiff::default(),
        &mut delta,
    )
    .expect("step succeeds");
    assert_eq!(
        delta.records.procedural_curves,
        vec![first_proc.clone()],
        "version() must substitute the first current record (`Current::firsts`)"
    );

    // 2. Direct `stated()` check: compares against `Current::lasts`.
    let noted = HashSet::from([proc_id]);
    assert!(
        stated(&delta.records, &current_index, &noted).contains(proc_id),
        "first_proc differs from Current::lasts (last_proc), so stated() must report it"
    );
    let last_only = Topology {
        procedural_curves: vec![last_proc.clone()],
        ..Topology::default()
    };
    assert!(
        stated(&last_only, &current_index, &noted).is_empty(),
        "last_proc equals Current::lasts (last_proc), so stated() must not report it"
    );

    // 3. End-to-end `Reader::emit` / `Reader::notes` check:
    //    State 3 (head) holds `head_proc`, state 2 removes it, and state 1 re-introduces
    //    `head_proc`: `version()` substitutes `first_proc` (from `Current::firsts`) into
    //    evaluation `a`, while `stated()` compares `first_proc` against `last_proc`
    //    (from `Current::lasts`) and emits `HelixAxisAssumed`.
    let mut design = design(&["a", "b", "c"], "c", current.bodies.clone());
    design.ir.geometry = current;
    let state_with_head = StateRecords {
        helix_axes_assumed: 1,
        ..records(head.clone())
    };
    let outcome = run(
        &design,
        vec![
            bound(0, 1, None),
            bound(0, 2, Some(1)),
            bound(0, 3, Some(2)),
        ],
        &[Stored {
            name: "BREP.x",
            states: &[1, 2, 3],
        }],
        &[Ok(read(
            3,
            head,
            vec![
                (want(2, &[]), Ok(records(Topology::default()))),
                (want(1, &[]), Ok(state_with_head)),
            ],
        ))],
        &[Consumed::default()],
        &no_fidelity(),
    );
    let [_, a] = evaluations_after(&outcome, ["b", "a"]);
    assert_eq!(
        content(a).1.records.procedural_curves,
        vec![first_proc],
        "end-to-end version() must substitute Current::firsts"
    );
    let helix_losses = outcome
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::HelixAxisAssumed.kind())
        .count();
    assert_eq!(
        helix_losses, 1,
        "end-to-end stated() must compare first_proc against Current::lasts (last_proc)"
    );

    // Test with empty head so state 2 introduces the helix in `delta.records`:
    let state_first = StateRecords {
        helix_axes_assumed: 1,
        ..records(helix_topology(curve_id, proc_id, -1.0))
    };
    let state_last = StateRecords {
        helix_axes_assumed: 1,
        ..records(helix_topology(curve_id, proc_id, -2.0))
    };
    for (state, expect_helix_loss) in [(state_first, true), (state_last, false)] {
        let outcome = run(
            &design,
            vec![
                bound(0, 1, None),
                bound(0, 2, Some(1)),
                bound(0, 3, Some(2)),
            ],
            &[Stored {
                name: "BREP.x",
                states: &[1, 2, 3],
            }],
            &[Ok(read(
                3,
                Topology::default(),
                vec![
                    (want(2, &[]), Ok(state)),
                    (want(1, &[]), Ok(records(Topology::default()))),
                ],
            ))],
            &[Consumed::default()],
            &no_fidelity(),
        );
        let helix_losses = outcome
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::HelixAxisAssumed.kind())
            .count();
        assert_eq!(
            helix_losses,
            usize::from(expect_helix_loss),
            "stated() must compare against Current::lasts"
        );
    }
}

/// T18: Content-ordered `ConsumedRank` differential test — `{5}` encountered
/// before `{3, 5}`, `{24}`/`{23, 24}`/`{23, 24, 25}`, empty set rank `0`,
/// randomized differential parity with `BTreeSet<u64>`, and ordering parity
/// under work and entity budgets.
#[test]
fn t18_content_ordered_consumed_rank_matches_btreeset_order_and_budgets() {
    // 1. Encounter-order reversal: `{5}` encountered before `{3, 5}` on backward walk.
    let placed = BTreeMap::from([(5_u64, Some(2_usize)), (3_u64, Some(1_usize))]);
    let timeline = ConsumedTimeline::try_new(7, &placed).expect("timeline builds");

    let rank_empty = timeline.rank_at(2);
    let rank_5 = timeline.rank_at(1);
    let rank_3_5 = timeline.rank_at(0);

    assert_eq!(rank_empty, ConsumedRank::EMPTY);
    assert_eq!(rank_empty.raw(), 0);
    assert_eq!(timeline.materialize_rank(rank_empty), BTreeSet::new());
    assert_eq!(timeline.materialize_rank(rank_5), BTreeSet::from([5]));
    assert_eq!(timeline.materialize_rank(rank_3_5), BTreeSet::from([3, 5]));
    // `{3, 5}` MUST sort strictly before `{5}` even though `{5}` is at a later position.
    assert!(rank_empty < rank_3_5);
    assert!(rank_3_5 < rank_5);

    // Cutoff <-> rank round-trips.
    assert_eq!(timeline.history_timeline_id(), 7);
    for pos in 0..=3 {
        let cutoff = timeline.cutoff_at(pos);
        assert_eq!(cutoff.history_timeline_id(), 7);
        let rank = timeline.rank_of_cutoff(cutoff).expect("known cutoff");
        assert_eq!(rank, timeline.rank_at(pos));
        assert_eq!(timeline.cutoff_of_rank(rank), Some(cutoff));
    }

    // Empty-set range lookup on `BTreeSet<RankedWant>` matches `stored_states.rs:161-170`.
    let ranked_set = BTreeSet::from([
        RankedWant::new(7, rank_5),
        RankedWant::new(7, rank_3_5),
        RankedWant::empty(7),
        RankedWant::new(8, rank_5),
    ]);
    let at_7: Vec<Want> = ranked_set
        .range(RankedWant::empty(7)..)
        .take_while(|want| want.state == 7)
        .map(|&want| timeline.materialize_want(want))
        .collect();
    assert_eq!(at_7, vec![want(7, &[]), want(7, &[3, 5]), want(7, &[5])]);

    // 2. `{24}`, `{23, 24}`, `{23, 24, 25}` from `revision_changes.rs:260-280`.
    let placed_23 = BTreeMap::from([(24_u64, Some(3)), (23_u64, Some(2)), (25_u64, Some(1))]);
    let timeline_23 = ConsumedTimeline::try_new(0, &placed_23).expect("timeline builds");
    let r_empty = timeline_23.rank_at(3);
    let r_24 = timeline_23.rank_at(2);
    let r_23_24 = timeline_23.rank_at(1);
    let r_23_24_25 = timeline_23.rank_at(0);
    assert_eq!(r_empty, ConsumedRank::EMPTY);
    assert!(r_empty < r_23_24);
    assert!(r_23_24 < r_23_24_25);
    assert!(r_23_24_25 < r_24);
    assert_eq!(
        [r_empty, r_23_24, r_23_24_25, r_24]
            .into_iter()
            .map(|r| timeline_23.materialize_rank(r))
            .collect::<Vec<_>>(),
        vec![
            BTreeSet::new(),
            BTreeSet::from([23, 24]),
            BTreeSet::from([23, 24, 25]),
            BTreeSet::from([24]),
        ]
    );

    // 2b. Extreme wire-key boundaries (`0` and `u64::MAX`), including `u64::MAX`
    //     as the sole minimum key of a non-final consumer group.
    for extreme_placed in [
        BTreeMap::from([(u64::MAX, Some(1_usize)), (5_u64, Some(2_usize))]),
        BTreeMap::from([(0_u64, Some(1)), (u64::MAX, Some(2)), (5_u64, Some(3))]),
        BTreeMap::from([
            (u64::MAX, Some(1)),
            (0_u64, Some(2)),
            (u64::MAX - 1, Some(3)),
        ]),
    ] {
        let tl = ConsumedTimeline::try_new(99, &extreme_placed).expect("extreme timeline builds");
        let max_pos = extreme_placed
            .values()
            .flatten()
            .copied()
            .max()
            .unwrap_or(0);
        let expected: Vec<BTreeSet<u64>> = (0..=max_pos)
            .map(|pos| {
                extreme_placed
                    .iter()
                    .filter(|(_, c)| c.is_some_and(|c| c > pos))
                    .map(|(&k, _)| k)
                    .collect()
            })
            .collect();
        let ranks: Vec<ConsumedRank> = (0..=max_pos).map(|pos| tl.rank_at(pos)).collect();
        assert_eq!(ranks[max_pos], ConsumedRank::EMPTY);
        for (rank, exp) in ranks.iter().zip(&expected) {
            assert_eq!(tl.materialize_rank(*rank), *exp);
        }
        for a in 0..=max_pos {
            for b in 0..=max_pos {
                assert_eq!(ranks[a].cmp(&ranks[b]), expected[a].cmp(&expected[b]));
            }
        }
    }

    // 3. Exhaustive deterministic differential check across 64 pseudo-random timelines.
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next_u64 = || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        seed
    };
    for case in 0..64_u32 {
        let key_count = usize::try_from(next_u64() % 24).expect("small") + 1;
        let max_pos = usize::try_from(next_u64() % 12).expect("small") + 2;
        let mut placed_case = BTreeMap::new();
        for _ in 0..key_count {
            let key = next_u64() % 200;
            let consumer = if next_u64() % 7 == 0 {
                None
            } else {
                Some(
                    usize::try_from(next_u64() % u64::try_from(max_pos).expect("pos")).expect("u")
                        + 1,
                )
            };
            placed_case.insert(key, consumer);
        }
        let tl = ConsumedTimeline::try_new(case, &placed_case).expect("timeline");
        let expected: Vec<BTreeSet<u64>> = (0..=max_pos)
            .map(|pos| {
                placed_case
                    .iter()
                    .filter(|(_, c)| c.is_some_and(|c| c > pos))
                    .map(|(&k, _)| k)
                    .collect()
            })
            .collect();
        let ranks: Vec<ConsumedRank> = (0..=max_pos).map(|pos| tl.rank_at(pos)).collect();
        assert_eq!(ranks[max_pos], ConsumedRank::EMPTY);
        for (pos, (rank, exp)) in ranks.iter().zip(&expected).enumerate() {
            assert_eq!(
                tl.materialize_rank(*rank),
                *exp,
                "materialized mismatch at case {case} pos {pos}"
            );
        }
        for a in 0..=max_pos {
            for b in 0..=max_pos {
                assert_eq!(
                    ranks[a].cmp(&ranks[b]),
                    expected[a].cmp(&expected[b]),
                    "Ord mismatch at case {case} positions ({a}, {b}): {:?} vs {:?}",
                    expected[a],
                    expected[b]
                );
            }
        }
    }

    // 4. Handoff & budget parity: `{5}` encountered before `{3, 5}` for the same
    //    state `2` produces the exact same `BTreeSet<Want>` iteration order and
    //    exact same `Stepper` / `Reader::emit` result under tight entity & work budgets.
    let (wanted, handoff_targets) = timeline.materialize_handoff(
        [RankedWant::new(2, rank_5), RankedWant::new(2, rank_3_5)],
        &[
            Some(RankedWant::empty(3)),
            Some(RankedWant::new(2, rank_5)),
            Some(RankedWant::new(2, rank_3_5)),
        ],
    );
    let ordered_wants: Vec<Want> = wanted.into_iter().collect();
    assert_eq!(
        ordered_wants,
        vec![want(2, &[3, 5]), want(2, &[5])],
        "handoff BTreeSet<Want> must order {{3, 5}} strictly before {{5}}"
    );
    assert_eq!(
        handoff_targets,
        vec![
            Some(want(3, &[])),
            Some(want(2, &[5])),
            Some(want(2, &[3, 5]))
        ]
    );

    // Run under a tight work budget (allowing 1 revision check) and tight entity limit.
    let current = points(vec![point("1", 0.0)]);
    let current_index = Current::new(&current);
    let names = HashSet::new();
    let run_stepper = |targets: Vec<Option<Want>>, budget: usize| {
        let mut stepper = Stepper::new(targets, false, &current_index, &names, "f3d:brep:");
        stepper.set_revision_budget(std::rc::Rc::new(WorkBudget::new(budget)));
        stepper.head(current.clone(), 0);
        // Deliver in content order (`{3, 5}` before `{5}`), as `stored_states` does!
        stepper.state(
            &want(2, &[3, 5]),
            Ok(records(points(vec![point("1", 1.0)]))),
        );
        stepper.state(&want(2, &[5]), Ok(records(points(vec![point("1", 2.0)]))));
        stepper.finish()
    };
    let expected_targets = vec![
        Some(want(3, &[])),
        Some(want(2, &[5])),
        Some(want(2, &[3, 5])),
    ];
    for budget in [0_usize, 1, 100] {
        assert_eq!(
            run_stepper(handoff_targets.clone(), budget),
            run_stepper(expected_targets.clone(), budget)
        );
    }

    // Tight entity limit in `Reader::emit` with same-state wants `{5}` then `{3, 5}`.
    let design = design(&["a", "b", "c"], "c", Vec::new());
    let consumed = Consumed {
        placed: BTreeMap::from([(5, Some(2)), (3, Some(1))]),
        ..Consumed::default()
    };
    let mut tight_policy = DecodePolicy::default();
    tight_policy.limits.max_entities = 2;
    let outcome = run_under(
        &tight_policy,
        &design,
        vec![
            bound(0, 2, Some(1)),
            bound(0, 2, Some(2)),
            bound(0, 3, Some(2)),
        ],
        &[Stored {
            name: "BREP.x",
            states: &[1, 2, 3],
        }],
        &[Ok(read(
            3,
            Topology::default(),
            vec![
                (want(2, &[3, 5]), Ok(records(points(vec![point("a", 1.0)])))),
                (want(2, &[5]), Ok(records(points(vec![point("b", 2.0)])))),
            ],
        ))],
        &[consumed],
        &no_fidelity(),
    );
    assert_eq!(outcome.evaluations.len(), 1);
    assert_eq!(outcome.evaluations[0].of, after("b"));
    assert_eq!(
        content(&outcome.evaluations[0]).1.records.points,
        vec![point("b", 2.0)]
    );
}

/// T23 (Part A): 4,000 timeline positions with 4,000 progressively consumed keys
/// must take `O(|placed|)` memory (not `Θ(T × |placed|)`) and produce exact
/// content-ordered `ConsumedRank`s.
#[test]
fn t23_consumed_timeline_4000_positions_is_linear_in_placed() {
    const N: usize = 4_000;
    let features: Vec<FeatureId> = (0..N).map(|i| feature_id(&format!("f{i}"))).collect();
    let entries: Vec<Entry<'_>> = features
        .iter()
        .enumerate()
        .map(|(pos, feature)| Entry {
            feature,
            stream: STREAM,
            record: u64::try_from(pos + 1).expect("record"),
            position: pos,
            stateless: false,
            moves: Moves::No,
            role: Role::Geometry,
            current: false,
            deleted_in: None,
            open: None,
            kind: bound(0, i64::try_from(pos + 1).expect("state"), None),
            state_of: StateOf::Item,
            creates: false,
        })
        .collect();
    // Planned items follow reverse timeline order (`N-1` down to `0`).
    let planned: Vec<Planned> = (0..N)
        .rev()
        .map(|pos| Planned {
            entry: pos,
            targets: vec![Some(i64::try_from(pos + 1).expect("state"))],
        })
        .collect();

    // 4,000 progressively consumed keys with scrambled key values so ranking is non-trivial.
    let mut consumed = Consumed::default();
    for i in 1..=N {
        let scrambled = (u64::try_from(i).expect("i").wrapping_mul(2_654_435_761) & 0xFFFF_FFFF)
            << 16
            | u64::try_from(i).expect("i");
        consumed.placed.insert(scrambled, Some(i));
    }

    let planned_wants = wants(&entries, &planned, &[consumed]).expect("planned wants");
    assert_eq!(planned_wants.rows.len(), N);
    let timeline = &planned_wants.timelines[0];
    assert_eq!(timeline.event_count(), N);
    assert_eq!(timeline.unique_rank_count(), N + 1);
    assert!(
        timeline.estimated_bytes() < 512 * 1024,
        "ConsumedTimeline must be O(|placed|), got {} bytes",
        timeline.estimated_bytes()
    );

    // Verify DescendingCursor results and exact content ordering on sampled positions.
    let samples = [0_usize, 1, 7, 128, 1000, 2000, 3500, 3998, 3999];
    let materialized: Vec<(ConsumedRank, BTreeSet<u64>)> = samples
        .iter()
        .map(|&pos| {
            let row_idx = N - 1 - pos;
            let ranked = planned_wants.rows[row_idx][0].expect("target");
            assert_eq!(ranked.content_rank, timeline.rank_at(pos));
            let set = timeline.materialize_rank(ranked.content_rank);
            assert_eq!(set.len(), N - pos);
            (ranked.content_rank, set)
        })
        .collect();
    for a in 0..samples.len() {
        for b in 0..samples.len() {
            assert_eq!(
                materialized[a].0.cmp(&materialized[b].0),
                materialized[a].1.cmp(&materialized[b].1),
                "rank order must match BTreeSet<u64> order at samples ({}, {})",
                samples[a],
                samples[b]
            );
        }
    }
}

/// T23 (Part B & C): `ScopeCurrentIndex` is built ONCE across Pass 1 + Pass 2 +
/// `owned.settle` retries, `current.names().is_empty()` skips `unstepped`, and
/// `stated_bodies` is built ONCE per projection across multiple histories.
#[test]
fn t23_scope_current_index_built_once_and_emit_fast_paths_skip_redundant_scans() {
    const BULK: &str = "f3d:Design/BulkStream.dat";
    let smbh = crate::test_support::history_stream::DesignScale {
        states: 2,
        bodies: 2,
        faces_per_body: 1,
        updates_per_state: 1,
    }
    .history_smbh();
    let decoded = crate::test_support::round_trip::decode_smbh(&smbh, "two bodies");
    let geometry = decoded.ir().geometry.clone();
    let mut design = design(&["a", "pcb", "c"], "c", geometry.bodies.clone());
    design.ir.geometry = geometry;
    // Remap scope item records to BulkStream so `owned::Items` matches them cleanly.
    for (stream, _) in design.scope.items.values_mut() {
        *stream = BULK.to_owned();
    }
    let pcb_record = design.scope.items[&feature_id("pcb")].1;
    let a_record = design.scope.items[&feature_id("a")].1;
    let c_record = design.scope.items[&feature_id("c")].1;

    // Build an owned component record for `"pcb"` claiming state `(2, 3)` while `"c"`
    // claims `(3, 1)` -> triggers a contradiction on Pass 2 attempt 1 so `owned.settle`
    // retries on Pass 2 attempt 2 (3 total `attempt()` calls: Pass 1 + 2 Pass-2 attempts!).
    let bytes = f3d_with_smbh(&smbh);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("archive opens");
    let scan = crate::container::scan(&ctx, root).expect("archive scans");
    let stream_name = super::super::histories(HistorySource::Member(&scan))
        .expect("histories")
        .expect("ok")
        .first()
        .expect("one history")
        .blob
        .stream
        .to_owned();
    let pcb_record_u32 = u32::try_from(pcb_record).expect("u32 record");
    let records = super::owned_states::document(
        vec![super::owned_states::component(
            80,
            (2, 3),
            pcb_record_u32,
            40,
        )],
        &[pcb_record],
    );
    let scope_id = records.design_parameter_scopes[0].id.clone();
    let scope_histories =
        crate::test_support::history::settled_histories([(scope_id, stream_name)]);
    let history_owners = HashMap::new();
    let fidelity = no_fidelity();
    let walk = Inputs {
        histories: HistorySource::Member(&scan),
        scope_histories: &scope_histories,
        history_owners: &history_owners,
        fidelity: &fidelity,
    };
    let tail = |state, previous| Tail {
        state,
        previous,
        flags: None,
        history: None,
        linked: &[],
    };
    let tails = Tails::from([
        ((BULK, a_record), tail(Some(2), None)),
        ((BULK, c_record), tail(Some(3), Some(2))),
    ]);
    let shared_ids =
        SharedDocumentIds::new(cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec));

    reset_perf_counters();
    let pass1 = prepare_projection_with_workers_and_ids(
        &ctx,
        &design.ir,
        &records,
        &walk,
        &design.scope,
        &tails,
        (1, &shared_ids),
    )
    .expect("pass 1 succeeds");
    assert_eq!(
        scope_current_index_builds(),
        1,
        "Pass 1 must build ScopeCurrentIndex once"
    );
    assert_eq!(
        unstepped_scans(),
        0,
        "empty current.names() must skip unstepped scan"
    );
    assert_eq!(
        stated_bodies_builds(),
        1,
        "stated_bodies must build once per projection"
    );
    let pass1_index = Arc::clone(pass1.scope_index().expect("scope_index populated"));

    let pass2 = add_owned_states(
        &ctx,
        &design.ir,
        &records,
        &walk,
        (&design.scope, &tails),
        (1, &shared_ids),
        (Some(0), pass1),
    )
    .expect("pass 2 succeeds");
    assert_eq!(
        scope_current_index_builds(),
        1,
        "Pass 2 and all owned.settle retries must reuse Pass 1's ScopeCurrentIndex"
    );
    assert!(
        Arc::ptr_eq(
            &pass1_index,
            pass2.scope_index().expect("scope_index preserved")
        ),
        "Pass 2 must carry the exact same Arc<ScopeCurrentIndex>"
    );
    assert_eq!(
        unstepped_scans(),
        0,
        "empty current.names() must continue skipping unstepped across retries"
    );

    // Multi-history projection check: 3 histories (all `Ok`) must still build `stated_bodies` ONCE!
    let multi_zip = crate::test_support::zip_fixture::manifest_archive(&[
        ("FusionAssetName[Active]/Breps.BlobParts/BREP.0.smbh", &smbh),
        ("FusionAssetName[Active]/Breps.BlobParts/BREP.1.smbh", &smbh),
        ("FusionAssetName[Active]/Breps.BlobParts/BREP.2.smbh", &smbh),
    ]);
    let mut multi_cursor = std::io::Cursor::new(&multi_zip);
    let multi_decoded = cadmpeg_ir::codec::Codec::decode(
        &crate::F3dCodec,
        &mut multi_cursor,
        &cadmpeg_ir::DecodeOptions::default(),
    )
    .expect("multi-blob archive decodes");
    let multi_geometry = multi_decoded.ir().geometry.clone();
    assert_eq!(multi_geometry.bodies.len(), 6);
    let mut multi_design = super::design(&["a", "pcb", "c"], "c", multi_geometry.bodies.clone());
    multi_design.ir.geometry = multi_geometry;
    for (stream, _) in multi_design.scope.items.values_mut() {
        *stream = BULK.to_owned();
    }
    let (multi_ctx, multi_root) =
        DecodeContext::from_root_bytes(&multi_zip, &arena, &policy).expect("multi zip opens");
    let multi_scan = crate::container::scan(&multi_ctx, multi_root).expect("multi scan");
    let multi_histories = super::super::histories(HistorySource::Member(&multi_scan))
        .expect("multi histories")
        .expect("ok");
    assert_eq!(multi_histories.len(), 3);
    let empty_scopes = ScopeHistories::default();
    let multi_walk = Inputs {
        histories: HistorySource::Member(&multi_scan),
        scope_histories: &empty_scopes,
        history_owners: &history_owners,
        fidelity: &fidelity,
    };
    let multi_history0 = format!("f3d:Breps/{}:asm-history", multi_histories[0].name);
    let multi_tails = Tails::from([
        (
            (BULK, a_record),
            Tail {
                state: Some(2),
                previous: None,
                flags: None,
                history: Some(multi_history0.as_str()),
                linked: &[],
            },
        ),
        (
            (BULK, c_record),
            Tail {
                state: Some(3),
                previous: Some(2),
                flags: None,
                history: Some(multi_history0.as_str()),
                linked: &[],
            },
        ),
    ]);

    reset_perf_counters();
    let multi_prepared = prepare_projection_with_workers_and_ids(
        &multi_ctx,
        &multi_design.ir,
        &Records::default(),
        &multi_walk,
        &multi_design.scope,
        &multi_tails,
        (1, &shared_ids),
    )
    .expect("multi projection succeeds");
    assert!(
        matches!(
            multi_prepared.outcome,
            super::super::PreparedOutcome::Projected(ref proj) if !proj.evaluations.is_empty()
        ),
        "3-history projection must emit evaluations"
    );
    assert_eq!(scope_current_index_builds(), 1);
    assert_eq!(unstepped_scans(), 0);
    assert_eq!(
        stated_bodies_builds(),
        1,
        "3-history projection must build stated_bodies ONCE (not 3*3=9 times)"
    );

    // Non-empty `current.names()` must still perform the unstepped scan once and track names.
    if let Some(body) = multi_design.ir.geometry.bodies.first() {
        multi_design.ir.design.names =
            BTreeMap::from([(EntityRef::Body(body.id.clone()), NameEntry::new())]).into();
        reset_perf_counters();
        let _named_prepared = prepare_projection_with_workers_and_ids(
            &multi_ctx,
            &multi_design.ir,
            &Records::default(),
            &multi_walk,
            &multi_design.scope,
            &multi_tails,
            (1, &shared_ids),
        )
        .expect("named projection succeeds");
        assert_eq!(
            unstepped_scans(),
            1,
            "non-empty current.names() must compute unstepped once"
        );
        assert_eq!(stated_bodies_builds(), 1);
    }
}

/// T25: Aggregate-capped `DigestCache` enforces `MAX_DIGEST_CACHE_BYTES` and
/// falls back cleanly to uncached `sha256_hex` with bit-identical `resolve_carry_id`
/// output and exact byte comparison on cache hits.
#[test]
fn t25_digest_cache_enforces_aggregate_cap_with_exact_uncached_fallback() {
    // 1. Exceed the default 16 MiB `MAX_DIGEST_CACHE_BYTES` cap with 320 × 60 KiB payloads (~19.2 MiB).
    let mut cache = DigestCache::default();
    let payload_size = 60 * 1024;
    let mut payloads = Vec::with_capacity(320);
    for i in 0..320_u32 {
        let mut bytes = vec![u8::try_from(i % 251).expect("byte"); payload_size];
        let tag = i.to_le_bytes();
        bytes[0..4].copy_from_slice(&tag);
        let id = format!("f3d:brep:spline#large-{i}");
        let got = cache.sha256_hex(&id, &bytes);
        let expected = cadmpeg_ir::hash::sha256_hex(&bytes);
        assert_eq!(got, expected);
        assert!(
            cache.total_bytes() <= MAX_DIGEST_CACHE_BYTES,
            "cache bytes {} exceeded cap {} at entry {i}",
            cache.total_bytes(),
            MAX_DIGEST_CACHE_BYTES
        );
        payloads.push((id, bytes, expected));
    }
    assert!(
        cache.total_bytes() > 0 && cache.total_bytes() <= MAX_DIGEST_CACHE_BYTES,
        "cache must retain entries up to cap: {}",
        cache.total_bytes()
    );

    // Re-query both cached (index 0) and post-cap uncached (index 319) entries.
    assert_eq!(
        cache.sha256_hex(&payloads[0].0, &payloads[0].1),
        payloads[0].2
    );
    assert_eq!(
        cache.sha256_hex(&payloads[319].0, &payloads[319].1),
        payloads[319].2
    );

    // Same ID with DIFFERENT bytes must NOT return the cached digest (`same_bytes` preserved!).
    let mut mutated = payloads[0].1.clone();
    mutated[4] ^= 0xFF;
    let mutated_expected = cadmpeg_ir::hash::sha256_hex(&mutated);
    assert_ne!(mutated_expected, payloads[0].2);
    assert_eq!(cache.sha256_hex(&payloads[0].0, &mutated), mutated_expected);
    assert!(cache.total_bytes() <= MAX_DIGEST_CACHE_BYTES);

    // 2. End-to-end `resolve_carry_id` parity under tight cap vs uncached (`cap == 0`).
    let mut fidelity = no_fidelity();
    let mut records = Vec::new();
    let mut retained = Vec::new();
    for i in 0..48_u32 {
        let id = UnknownId::mint(format!("f3d:brep:spline#conflict-{i}")).expect("id");
        retained.push(UnknownRecord::retained(
            id.clone(),
            0,
            vec![0xAA; 128],
            Vec::new(),
        ));
        let mut alt = vec![0xBB; 1024];
        alt[0..4].copy_from_slice(&i.to_le_bytes());
        records.push(UnknownRecord::retained(id, 0, alt, Vec::new()));
    }
    crate::test_support::with_decode_context(|ctx| {
        fidelity
            .attach_native_unknown_records(&mut CadIr::empty(), "f3d", retained, ctx)
            .expect("attach retained");
    });

    let mut capped = DigestCache::with_cap(4096);
    let mut uncached = DigestCache::with_cap(0);
    for unknown in &records {
        let id = unknown.id().as_str();
        let got_capped = resolve_carry_id(id, unknown, &fidelity, &mut capped, |_| false, |_| None);
        let got_uncached =
            resolve_carry_id(id, unknown, &fidelity, &mut uncached, |_| false, |_| None);
        assert!(capped.total_bytes() <= 4096);
        assert_eq!(uncached.total_bytes(), 0);
        match (got_capped, got_uncached) {
            (CarryChoice::Rewrite(a, add_a), CarryChoice::Rewrite(b, add_b)) => {
                assert_eq!((a, add_a), (b, add_b));
            }
            (a, b) => panic!(
                "expected matching Rewrite choices, got {:?} vs {:?}",
                std::mem::discriminant(&a),
                std::mem::discriminant(&b)
            ),
        }
    }
    assert!(capped.total_bytes() > 0 && capped.total_bytes() <= 4096);
}

/// An identity that two arenas hold is listed once, in order, with one worker
/// and with many.
#[test]
fn sorted_ids_list_an_identity_of_two_arenas_once() {
    let mut topology = cadmpeg_ir::brep::Topology::default();
    let id = |n: usize| format!("f3d:brep:entity#{n}");
    topology.points = (0..70_000)
        .rev()
        .map(|n| {
            cadmpeg_ir::topology::Point::new(
                cadmpeg_ir::ids::PointId::mint(id(n)).unwrap(),
                FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                None,
            )
        })
        .collect();
    topology.bodies = vec![cadmpeg_ir::topology::Body::new(
        cadmpeg_ir::ids::BodyId::mint(id(17)).unwrap(),
        cadmpeg_ir::topology::BodyKind::Solid,
    )];
    let mut expected = (0..70_000).map(id).collect::<Vec<_>>();
    expected.sort_unstable();

    let sorted = || {
        super::super::steps::Current::new(&topology)
            .sorted_ids()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(cadmpeg_core::parallelism::serially(sorted), expected);
    assert_eq!(sorted(), expected);
}
