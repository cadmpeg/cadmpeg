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

fn keeping(state: i64, consumed: &[u64]) -> Want {
    Want {
        state,
        consumed: consumed.iter().copied().collect(),
    }
}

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
fn a_worker_takes_no_step_across_a_state_that_two_physical_states_of_the_wave_store() {
    let targets = [want(7), want(6)];
    assert_eq!(
        compacted(&targets, &[], &[want(7), want(6)]),
        [(want(7), want(6))]
    );
    assert!(compacted(&targets, &[], &[want(7), want(7), want(6)]).is_empty());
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

    let head: Revisions = [(0, 0), (1, 1), (2, 2), (3, 3)].into_iter().collect();
    let before: Revisions = [(0, 0), (1, 101), (2, 2), (3, 3), (4, 104)]
        .into_iter()
        .collect();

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

#[test]
fn t17_row_edit_current_global_row_handle_on_partial_resolved_state_view_extent() {
    use cadmpeg_ir::design::edit::state_view::{GlobalRowHandle, TopologyArena};
    use cadmpeg_ir::ids::{BodyId, RegionId, ShellId};
    use cadmpeg_ir::topology::{Body, BodyKind, Region, Shell};

    use super::super::steps::{CompactChange, CurrentIndex, PartialGlobalHandles, RowEdit};

    // Construct a CadIr where global `ir.geometry.edges = [edge_a, edge_b]`
    // and the design scope's current state holds ONLY `body_b`, so
    // `resolved_current_state_view` resolves to a PARTIAL extent containing
    // ONLY `edge_b` (local index 0 -> global index 1).
    let mut edge_a = edge(101, 10.0);
    edge_a.id = EdgeId::mint("f3d:brep:entity#101").unwrap();
    edge_a.carrier = EdgeCarrier::new(
        Some(CurveId::mint("f3d:brep:entity#110").unwrap()),
        Some([0.0, 10.0]),
    )
    .unwrap();
    edge_a.ends = Some(EdgeEnds::new(
        VertexId::mint("f3d:brep:entity#130").unwrap(),
        VertexId::mint("f3d:brep:entity#131").unwrap(),
    ));
    let mut edge_b = edge(202, 20.0);
    edge_b.id = EdgeId::mint("f3d:brep:entity#202").unwrap();
    let mut edge_b_hist = edge(202, 99.0);
    edge_b_hist.id = EdgeId::mint("f3d:brep:entity#202").unwrap();

    let make_body = |n: u32, wire_edge: &Edge| {
        let body_id = BodyId::mint(format!("f3d:brep:body#{n}")).unwrap();
        let region_id = RegionId::mint(format!("f3d:brep:region#{n}")).unwrap();
        let shell_id = ShellId::mint(format!("f3d:brep:shell#{n}")).unwrap();
        (
            Body {
                id: body_id.clone(),
                kind: BodyKind::Wire,
                transform: None,
                name: None,
                color: None,
                visible: None,
                unstated: None,
            },
            Region::new(region_id.clone(), body_id, vec![shell_id.clone()]),
            Shell::with_wire_edge(shell_id, region_id, wire_edge.id.clone()),
        )
    };
    let (body_a, region_a, shell_a) = make_body(1, &edge_a);
    let (body_b, region_b, shell_b) = make_body(2, &edge_b);

    let mut design = super::design(&["a"], "a", vec![body_b.clone()]);
    design.ir.geometry.bodies = vec![body_a, body_b];
    design.ir.geometry.regions = vec![region_a, region_b];
    design.ir.geometry.shells = vec![shell_a, shell_b];
    design.ir.geometry.edges = vec![edge_a, edge_b.clone()];

    // Resolve the PARTIAL view for the scope and verify `local_to_global` maps
    // local index 0 (`edge_b`) -> global index 1 in `design.ir.geometry.edges`.
    let view = design
        .ir
        .resolved_current_state_view(&design.scope.definition, &design.scope.at)
        .expect("partial current state view");
    assert!(!view.is_whole_extent(), "view must be a partial extent");
    assert_eq!(view.records().edges, vec![edge_b.clone()]);
    assert_eq!(
        view.local_to_global(TopologyArena::Edges, 0),
        Some(GlobalRowHandle::new(TopologyArena::Edges, 1))
    );

    let handles = PartialGlobalHandles::capture(&view);
    let partial_records = view.into_records();
    let current_index = CurrentIndex::new_partial(&partial_records, handles);
    let current = Current::from_index(&partial_records, &design.ir.geometry, &current_index);
    let names = HashSet::new();

    // Step Head(edge_b) -> State 8(edge_b_hist) -> State 7(edge_b restored to current!).
    let mut stepper = Stepper::new(
        vec![Some(want(9)), Some(want(8)), Some(want(7))],
        false,
        &current,
        &names,
        "f3d:brep",
    );
    stepper.revisions(9, [(202, 202)].into_iter().collect());
    stepper.head(topology(edge_b.clone()), 0);
    stepper.revisions(8, [(202, 802)].into_iter().collect());
    stepper.state(&want(8), Ok(state_records(topology(edge_b_hist))));
    stepper.revisions(7, [(202, 202)].into_iter().collect());
    stepper.state(&want(7), Ok(state_records(topology(edge_b.clone()))));

    let compact = stepper.finish_compact();
    assert_eq!(compact.changes.len(), 2);
    let CompactChange::Stepped(step_back_to_current, _) = &compact.changes[1] else {
        panic!("expected stepped change back to current");
    };
    assert_eq!(step_back_to_current.records.edges.len(), 1);
    match &step_back_to_current.records.edges[0] {
        RowEdit::Current(handle) => {
            assert_eq!(*handle, GlobalRowHandle::new(TopologyArena::Edges, 1));
        }
        RowEdit::Historical(_) => {
            panic!("expected RowEdit::Current(GlobalRowHandle) for partial extent row matching current");
        }
    }

    // Materialize from `&design.ir.geometry` AFTER `ResolvedStateView` was dropped.
    let mut materialized = StateDelta::default();
    step_back_to_current
        .as_ref()
        .clone()
        .materialize_into(&design.ir.geometry, &mut materialized);
    assert_eq!(materialized.records.edges, vec![edge_b]);
}

#[test]
fn t18_stepper_snapshots_duplicate_physical_states_and_single_owner_kept() {
    use crate::history::stored_states::row_snapshot::{RequestedSnapshot, SlotRevisionTree};

    // Targets: Head(8) -> 7 -> 6 -> 7 (repeated want) plus duplicate physical
    // delivery `7a` then `7b` while `7` is still pending/re-visited.
    let edge_head = edge(31, 10.0);
    let edge_7a = edge(31, 20.0);
    let edge_7b = edge(31, 30.0);
    let edge_6 = edge(31, 40.0);
    let current_topo = topology(edge_head.clone());
    let current = Current::new(&current_topo);
    let names = HashSet::new();

    // Targets: [8, 6, 7] so `7a` arrives BEFORE `6` and stays in `pending`, then
    // duplicate physical `7b` replaces `pending[7]` BEFORE `6` arrives!
    let mut stepper = Stepper::new(
        vec![Some(want(8)), Some(want(6)), Some(want(7))],
        false,
        &current,
        &names,
        "f3d:brep",
    );
    let tree_8 = SlotRevisionTree::from_revisions(&[(31, 31)].into_iter().collect());
    let tree_7a = SlotRevisionTree::from_revisions(&[(31, 170)].into_iter().collect());
    let tree_7b = SlotRevisionTree::from_revisions(&[(31, 270)].into_iter().collect());
    let tree_6 = SlotRevisionTree::from_revisions(&[(31, 160)].into_iter().collect());

    stepper.revisions_tree(8, tree_8);
    stepper.head(topology(edge_head), 0);
    assert_eq!(stepper.kept(), 0);

    // First physical state `7a` arrives out of target order -> buffered in `pending`,
    // `saved_revisions[7]` captures FIRST-SEEN `tree_7a`, `kept` accounts for `7a`.
    stepper.revisions_tree(7, tree_7a);
    let snap_7a = RequestedSnapshot::from_state_records(&state_records(topology(edge_7a)));
    let expected_kept_7a = snap_7a.rows.logical_entity_count;
    assert_eq!(expected_kept_7a, 1);
    stepper.state_snapshot(&want(7), Ok(snap_7a));
    assert_eq!(stepper.kept(), expected_kept_7a);

    // Duplicate physical state `7b` arrives -> `saved_revisions[7]` MUST NOT be
    // overwritten by `tree_7b`, while `pending[7]` is updated to `7b` and `kept`
    // stays exact (single-owner accounting, no double counting!).
    stepper.revisions_tree(7, tree_7b);
    let mut two_edges = topology(edge_7b.clone());
    two_edges.edges.push(edge(32, 35.0));
    let snap_7b = RequestedSnapshot::from_state_records(&state_records(two_edges));
    let expected_kept_7b = snap_7b.rows.logical_entity_count;
    assert_eq!(expected_kept_7b, 2);
    stepper.state_snapshot(&want(7), Ok(snap_7b));
    assert_eq!(stepper.kept(), expected_kept_7b);

    // State `6` arrives -> advances `8 -> 6` AND drains `6 -> 7` (using `7b`'s
    // geometry and `7a`'s FIRST-SEEN revision tree!). After both advance, `kept` == 0.
    stepper.revisions_tree(6, tree_6);
    stepper.state_snapshot(
        &want(6),
        Ok(RequestedSnapshot::from_state_records(&state_records(
            topology(edge_6),
        ))),
    );
    assert_eq!(stepper.kept(), 0);

    let steps = stepper.finish();
    assert_eq!(steps.changes.len(), 2);
    assert!(steps
        .changes
        .iter()
        .all(|c| matches!(c, Change::Stepped(..))));
    // Verify `7b`'s 2 edges were emitted into the second step (`6 -> 7`).
    let Change::Stepped(delta_6_to_7, _) = &steps.changes[1] else {
        panic!("expected stepped change 6 -> 7");
    };
    assert_eq!(delta_6_to_7.records.edges.len(), 2);
    assert!(delta_6_to_7.records.edges.contains(&edge_7b));
}
