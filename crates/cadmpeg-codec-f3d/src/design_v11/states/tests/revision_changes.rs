// SPDX-License-Identifier: Apache-2.0

use super::super::steps::{
    step_with_revisions, Change, CompactStepPayload, Current, Dirty, Geometry, RevisionDiff,
    Stepper, Target, Versions,
};
use crate::history::stored_states::patch::DirtyArenas;
use crate::history::stored_states::{CompactStep, Revisions, Sink, StateRecords, Want};
use cadmpeg_core::decode::{ResourceLimits, WorkBudget};
use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::ids::{CurveId, EdgeId, ProductDefinitionId, VertexId};
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds};
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

fn edge(end: i64, parameter: f64) -> Edge {
    Edge {
        id: EdgeId::mint("f3d:brep:entity#7").unwrap(),
        carrier: EdgeCarrier::new(
            Some(CurveId::mint("f3d:brep:entity#10").unwrap()),
            Some([0.0, parameter]),
        )
        .unwrap(),
        ends: Some(EdgeEnds::new(
            VertexId::mint("f3d:brep:entity#30").unwrap(),
            VertexId::mint(format!("f3d:brep:entity#{end}")).unwrap(),
        )),
        tolerance: None,
    }
}

fn topology(edge: Edge) -> Topology {
    Topology {
        edges: vec![edge],
        ..Topology::default()
    }
}

fn revisions(revision: i64) -> Revisions {
    [(7, revision), (10, 10), (30, 30)].into_iter().collect()
}

/// The delta of the step from `before` to `after`, the head of its history,
/// over the current geometry `current`.
#[track_caller]
fn stepped(
    before: &Topology,
    after: &Topology,
    current: &Topology,
    diff: &RevisionDiff,
    dirty: Option<Dirty<'_>>,
) -> StateDelta {
    let mut delta = StateDelta::default();
    step_with_revisions(
        before,
        after,
        Geometry {
            head: after,
            current,
        },
        &Versions::new(after, &Current::new(current)),
        diff,
        dirty,
        &mut delta,
    )
    .unwrap();
    delta
}

#[test]
fn archived_revision_switch_restores_edge_without_a_local_bulletin() {
    let current = topology(edge(31, 20.0));
    let target = topology(edge(32, 5.0));
    let head_versions = revisions(70);
    let target_versions = revisions(71);
    let diff = RevisionDiff::from_revisions(
        Some(&head_versions),
        Some(&target_versions),
        Some(&head_versions),
    );
    let delta = stepped(&target, &target, &current, &diff, None);
    assert_eq!(delta.records.edges, target.edges);
    assert!(delta.removed.is_empty());

    let scope = ProductDefinitionId::mint("test:design:definition#scope").unwrap();
    let base_id = EvaluationId::mint("test:design:evaluation#base").unwrap();
    let target_id = EvaluationId::mint("test:design:evaluation#target").unwrap();
    let mut ir = CadIr::empty();
    for (id, base, delta) in [
        (
            base_id.clone(),
            StateBase::Empty,
            StateDelta {
                records: current,
                ..StateDelta::default()
            },
        ),
        (target_id.clone(), StateBase::Evaluation(base_id), delta),
    ] {
        ir.design.evaluations.push(Evaluation {
            id,
            scope: scope.clone(),
            configuration: None,
            of: Evaluated::State(Position::After(Member::Feature(super::feature_id("split")))),
            status: EvaluationStatus::Current,
            content: Some(StateContent { base, delta }),
            native_ref: None,
        });
    }
    let resolved = ir
        .resolved_evaluation_state(&target_id, &ResourceLimits::default())
        .unwrap();
    assert_eq!(resolved.records().edges, target.edges);
}

#[test]
fn changed_edge_uses_archived_value_instead_of_equal_head_value() {
    let before = topology(edge(31, 20.0));
    let after = topology(edge(32, 5.0));
    let diff = RevisionDiff::from_revisions(
        Some(&revisions(70)),
        Some(&revisions(71)),
        Some(&revisions(70)),
    );
    let delta = stepped(&before, &after, &before, &diff, None);
    assert_eq!(delta.records.edges, after.edges);
}

#[test]
fn a_revised_record_outside_the_dirty_candidates_is_stepped() {
    let state = topology(edge(32, 5.0));
    let diff = RevisionDiff::from_revisions(
        Some(&revisions(70)),
        Some(&revisions(71)),
        Some(&revisions(70)),
    );
    let candidates = DirtyArenas::default();
    let delta = stepped(
        &state,
        &state,
        &state,
        &diff,
        Some(Dirty {
            arenas: &candidates,
            after_here: true,
            revised_included: false,
        }),
    );
    assert_eq!(delta.records.edges, state.edges);
    assert!(delta.removed.is_empty());
}

#[test]
fn equal_active_revisions_leave_the_delta_empty() {
    let state = topology(edge(32, 5.0));
    let versions = revisions(71);
    let diff = RevisionDiff::from_revisions(Some(&versions), Some(&versions), Some(&versions));
    let delta = stepped(&state, &state, &state, &diff, None);
    assert_eq!(delta, StateDelta::default());
}

fn want(state: i64) -> Want {
    Want {
        state,
        consumed: BTreeSet::default(),
    }
}

fn state_records(records: Topology) -> StateRecords {
    StateRecords {
        records,
        projected_ends: 0,
        unknowns: Vec::new(),
        notes: Vec::new(),
        helix_axes_assumed: 0,
        sequence: 0,
        dirty: None,
        prior: None,
    }
}

#[test]
fn stepper_keeps_the_first_targets_head_revisions_across_steps() {
    let current = topology(edge(31, 20.0));
    let archived = topology(edge(32, 5.0));
    let names = HashSet::new();
    let indexed = Current::new(&current);
    let mut stepper = Stepper::new(
        vec![Some(want(9)), Some(want(8)), Some(want(7))],
        false,
        &indexed,
        &names,
        "f3d:brep",
    );
    stepper.revisions(9, revisions(70));
    stepper.head(archived.clone(), 0);
    for (state, revision) in [(8, 71), (7, 70)] {
        stepper.revisions(state, revisions(revision));
        stepper.state(&want(state), Ok(state_records(archived.clone())));
    }
    let steps = stepper.finish();
    assert_eq!(steps.changes.len(), 2);
    for (change, expected) in steps.changes.iter().zip([&archived, &current]) {
        let Change::Stepped(delta, _) = change else {
            panic!("state step failed");
        };
        assert_eq!(delta.records.edges, expected.edges);
        assert!(delta.removed.is_empty());
    }
}

/// The changes of a history that steps into the states `into` from the head
/// state 9, and the comparison work it leaves of `limit`.
fn steps_into(into: &[i64], limit: usize) -> (Vec<Change>, usize) {
    let current = topology(edge(31, 20.0));
    let names = HashSet::new();
    let indexed = Current::new(&current);
    let targets = std::iter::once(&9).chain(into);
    let budget = Rc::new(WorkBudget::new(limit));
    let mut stepper = Stepper::new(
        targets.map(|state| Some(want(*state))).collect(),
        false,
        &indexed,
        &names,
        "f3d:brep",
    );
    stepper.set_revision_budget(budget.clone());
    stepper.revisions(9, revisions(70));
    stepper.head(current.clone(), 0);
    for state in into.iter().copied().collect::<BTreeSet<_>>() {
        stepper.revisions(state, revisions(70 + state));
        stepper.state(&want(state), Ok(state_records(current.clone())));
    }
    (stepper.finish().changes, budget.remaining())
}

/// A want of the state `state` that keeps the consumed bodies `consumed`.
fn keeping(state: i64, consumed: &[u64]) -> Want {
    Want {
        state,
        consumed: consumed.iter().copied().collect(),
    }
}

/// The pairs of consecutive wants of `walk` whose step a segment worker
/// takes, for the targets `into` after the head state 9, once the states
/// `taken` are handed over.
fn compacted(into: &[Want], taken: &[Want], walk: &[Want]) -> Vec<(Want, Want)> {
    let current = topology(edge(31, 20.0));
    let names = HashSet::new();
    let indexed = Current::new(&current);
    let targets = std::iter::once(want(9)).chain(into.iter().cloned());
    let mut stepper = Stepper::new(
        targets.map(Some).collect(),
        false,
        &indexed,
        &names,
        "f3d:brep",
    );
    stepper.head(current.clone(), 0);
    for want in taken {
        stepper.state(want, Ok(state_records(current.clone())));
    }
    let wants = walk.iter().collect::<Vec<_>>();
    let compactor = stepper.step_compactor(&wants).expect("a compactor");
    walk.windows(2)
        .filter(|pair| compactor.can_compact(&pair[0], &pair[1]))
        .map(|pair| (pair[0].clone(), pair[1].clone()))
        .collect()
}

#[test]
fn a_worker_takes_each_step_between_targets_in_walk_order() {
    let walk = [
        want(8),
        keeping(7, &[2]),
        keeping(7, &[2, 3]),
        keeping(6, &[2, 3]),
    ];
    let pairs = walk
        .windows(2)
        .map(|pair| (pair[0].clone(), pair[1].clone()))
        .collect::<Vec<_>>();
    assert_eq!(compacted(&walk, &[], &walk), pairs);
}

#[test]
fn a_worker_takes_no_step_from_a_target_that_the_steps_reach_later_in_the_walk() {
    let [first, second, third] = [
        keeping(7, &[24]),
        keeping(7, &[23, 24]),
        keeping(7, &[23, 24, 25]),
    ];
    let later = [keeping(6, &[23, 24, 25]), keeping(5, &[23, 24, 25])];
    let [after, last] = later.clone();
    let targets = [
        first.clone(),
        second.clone(),
        third.clone(),
        after.clone(),
        last.clone(),
    ];
    // The walk hands over the wants of one state in the order of their keys.
    let walk = [second, third, first, after, last];
    assert_eq!(
        compacted(&targets, &[], &walk),
        [(later[0].clone(), later[1].clone())]
    );
}

#[test]
fn a_worker_takes_no_step_into_a_state_that_is_an_earlier_target_too() {
    let targets = [want(8), want(6), want(7), want(6)];
    let walk = [want(8), want(7), want(6)];
    assert!(compacted(&targets, &[], &walk).is_empty());
}

#[test]
fn a_worker_takes_no_step_after_a_target_that_the_wave_does_not_hand_over() {
    let targets = [want(7), want(8), want(6), want(5)];
    let walk = [want(7), want(6), want(5)];
    assert!(compacted(&targets, &[], &walk).is_empty());
    assert_eq!(compacted(&targets, &[want(8)], &walk), [(want(6), want(5))]);
}

#[test]
fn a_compact_step_that_is_not_the_next_one_fails_its_target() {
    let current = topology(edge(31, 20.0));
    let names = HashSet::new();
    let indexed = Current::new(&current);
    let mut stepper = Stepper::new(
        vec![Some(want(9)), Some(want(8)), Some(want(7))],
        false,
        &indexed,
        &names,
        "f3d:brep",
    );
    stepper.head(current.clone(), 0);
    let payload: CompactStepPayload = (Box::default(), Target::default());
    stepper.commit_compact_step(
        &want(7),
        CompactStep {
            outcome: Ok(Box::new(payload)),
            sequence: 1,
            records: None,
            count: 0,
        },
    );
    stepper.state(&want(8), Ok(state_records(current.clone())));
    let changes = stepper.finish().changes;
    assert!(matches!(
        changes.as_slice(),
        [Change::Stepped(..), Change::Failed(_)]
    ));
}

#[test]
fn a_first_step_into_a_state_charges_no_comparison_work() {
    let (changes, left) = steps_into(&[7, 8], 0);
    assert_eq!(changes.len(), 2);
    assert!(changes
        .iter()
        .all(|change| matches!(change, Change::Stepped(..))));
    assert_eq!(left, 0);
}

#[test]
fn a_repeated_step_into_a_state_charges_its_revision_table() {
    let table = revisions(77).len();
    let (changes, left) = steps_into(&[7, 8, 7], table);
    assert_eq!(changes.len(), 3);
    assert!(changes
        .iter()
        .all(|change| matches!(change, Change::Stepped(..))));
    assert_eq!(left, 0);

    let (changes, _) = steps_into(&[7, 8, 7], table - 1);
    assert_eq!(changes.len(), 3);
    assert!(matches!(changes[1], Change::Stepped(..)));
    assert!(matches!(changes[2], Change::Failed(_)));
}

#[test]
fn revisions_linear_two_pointer_changes_match_unordered_last_write_wins() {
    let before: Revisions = [(5, 50), (1, 10), (3, 30), (1, 11)].into_iter().collect();
    let current: Revisions = [(9, 90), (3, 31), (1, 11), (7, 70), (3, 32)]
        .into_iter()
        .collect();
    let head: Revisions = [(1, 11), (3, 32), (12, 120)].into_iter().collect();

    assert_eq!(before.len(), 3);
    assert_eq!(current.len(), 4);

    let (changed, historical) = current.changes(Some(&before), Some(&head));
    for slot in [3, 7, 9] {
        assert!(changed.contains(slot), "expected slot {slot} changed");
    }
    assert!(!changed.contains(1));
    assert!(!changed.contains(5));
    for slot in [7, 9] {
        assert!(historical.contains(slot), "expected slot {slot} historical");
    }
    assert!(!historical.contains(1));
    assert!(!historical.contains(3));
    assert!(!historical.contains(12));

    let (all_changed, all_historical) = current.changes(None, None);
    for slot in [1, 3, 7, 9] {
        assert!(all_changed.contains(slot));
        assert!(all_historical.contains(slot));
    }
}

#[test]
fn revision_diff_from_delta_matches_from_revisions_with_identity_head() {
    use super::super::steps::step_with_revisions;
    use cadmpeg_asm::history::SlotVersions;

    // Identity head over slots 0..4: each slot maps to rev == slot.
    let head: Revisions = [(0, 0), (1, 1), (2, 2), (3, 3)].into_iter().collect();
    // Before state updated slot 1 to archived rev 101 and inserted overflow slot 4 -> 104.
    let before: Revisions = [(0, 0), (1, 101), (2, 2), (3, 3), (4, 104)]
        .into_iter()
        .collect();

    // After state keeps slot 0 == 0, updates slot 1 -> 201, deletes slot 2, keeps slot 3 == 3,
    // updates overflow slot 4 -> 204, and inserts overflow slot 5 -> 205.
    let mut after_slots = SlotVersions::new(4);
    after_slots.insert(1, 201);
    after_slots.remove(2);
    after_slots.insert(4, 204);
    after_slots.insert(5, 205);
    let after: Revisions = Revisions::from_slot_versions(&after_slots);

    let mut changed_delta = crate::history::stored_states::Slots::default();
    changed_delta.insert(1);
    changed_delta.insert(4);
    changed_delta.insert(5);

    let ref_diff = RevisionDiff::from_revisions(Some(&before), Some(&after), Some(&head));
    let delta_diff = RevisionDiff::from_delta(&changed_delta, &after_slots, 4);

    // Check against every slot id in 0..=5 via step_with_revisions on matching Topologies.
    let topo = Topology {
        edges: (0..=5)
            .map(|slot| Edge {
                id: EdgeId::mint(format!("f3d:brep:entity#{slot}")).unwrap(),
                carrier: EdgeCarrier::new(
                    Some(CurveId::mint("f3d:brep:entity#10").unwrap()),
                    Some([0.0, 5.0]),
                )
                .unwrap(),
                ends: Some(EdgeEnds::new(
                    VertexId::mint("f3d:brep:entity#30").unwrap(),
                    VertexId::mint("f3d:brep:entity#32").unwrap(),
                )),
                tolerance: None,
            })
            .collect(),
        ..Topology::default()
    };
    let current = topology(edge(31, 20.0));
    let mut out_ref = StateDelta::default();
    let mut out_delta = StateDelta::default();
    step_with_revisions(
        &topo,
        &topo,
        Geometry {
            head: &topo,
            current: &current,
        },
        &Versions::new(&topo, &Current::new(&current)),
        &ref_diff,
        None,
        &mut out_ref,
    )
    .unwrap();
    step_with_revisions(
        &topo,
        &topo,
        Geometry {
            head: &topo,
            current: &current,
        },
        &Versions::new(&topo, &Current::new(&current)),
        &delta_diff,
        None,
        &mut out_delta,
    )
    .unwrap();
    assert_eq!(out_delta, out_ref);
    assert_eq!(out_delta.records.edges.len(), 3);
}
