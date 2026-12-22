// SPDX-License-Identifier: Apache-2.0

use super::super::steps::{step_with_revisions, Current, Dirty, Geometry, RevisionDiff, Versions};
use crate::history::stored_states::patch::DirtyArenas;
use crate::history::stored_states::Revisions;
use cadmpeg_core::decode::{ResourceLimits, WorkBudget};
use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::ids::{CurveId, EdgeId, ProductDefinitionId, VertexId};
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds};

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

#[test]
fn archived_revision_switch_restores_edge_without_a_local_bulletin() {
    let current = topology(edge(31, 20.0));
    let target = topology(edge(32, 5.0));
    let head_versions = revisions(70);
    let target_versions = revisions(71);
    let diff = RevisionDiff::between(
        Some(&head_versions),
        Some(&target_versions),
        Some(&head_versions),
        &WorkBudget::new(3),
    )
    .unwrap();
    let mut delta = StateDelta::default();
    step_with_revisions(
        &target,
        &target,
        Geometry {
            head: &target,
            current: &current,
        },
        &Versions::new(&target, &Current::new(&current)),
        &diff,
        None,
        &mut delta,
    )
    .unwrap();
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
    let diff = RevisionDiff::between(
        Some(&revisions(70)),
        Some(&revisions(71)),
        Some(&revisions(70)),
        &WorkBudget::new(3),
    )
    .unwrap();
    let mut delta = StateDelta::default();
    step_with_revisions(
        &before,
        &after,
        Geometry {
            head: &after,
            current: &before,
        },
        &Versions::new(&after, &Current::new(&before)),
        &diff,
        None,
        &mut delta,
    )
    .unwrap();
    assert_eq!(delta.records.edges, after.edges);
}

#[test]
fn a_revised_record_outside_the_dirty_candidates_is_stepped() {
    let state = topology(edge(32, 5.0));
    let diff = RevisionDiff::between(
        Some(&revisions(70)),
        Some(&revisions(71)),
        Some(&revisions(70)),
        &WorkBudget::new(3),
    )
    .unwrap();
    let candidates = DirtyArenas::default();
    let mut delta = StateDelta::default();
    step_with_revisions(
        &state,
        &state,
        Geometry {
            head: &state,
            current: &state,
        },
        &Versions::new(&state, &Current::new(&state)),
        &diff,
        Some(Dirty {
            arenas: &candidates,
            after_here: true,
            revised_included: false,
        }),
        &mut delta,
    )
    .unwrap();
    assert_eq!(delta.records.edges, state.edges);
    assert!(delta.removed.is_empty());
}

#[test]
fn equal_active_revisions_leave_the_delta_empty() {
    let state = topology(edge(32, 5.0));
    let versions = revisions(71);
    let diff = RevisionDiff::between(
        Some(&versions),
        Some(&versions),
        Some(&versions),
        &WorkBudget::new(3),
    )
    .unwrap();
    let mut delta = StateDelta::default();
    step_with_revisions(
        &state,
        &state,
        Geometry {
            head: &state,
            current: &state,
        },
        &Versions::new(&state, &Current::new(&state)),
        &diff,
        None,
        &mut delta,
    )
    .unwrap();
    assert_eq!(delta, StateDelta::default());
}

#[test]
fn revision_comparison_refuses_work_beyond_its_table_allowance() {
    let versions = revisions(71);
    assert!(RevisionDiff::between(
        Some(&versions),
        Some(&versions),
        Some(&versions),
        &WorkBudget::new(2)
    )
    .is_err());
}

#[test]
fn stepper_keeps_the_first_targets_head_revisions_across_steps() {
    use super::super::steps::{Change, Stepper};
    use crate::history::stored_states::{Sink, StateRecords, Want};
    use std::collections::HashSet;

    let current = topology(edge(31, 20.0));
    let archived = topology(edge(32, 5.0));
    let names = HashSet::new();
    let indexed = Current::new(&current);
    let want = |state| Want {
        state,
        consumed: std::collections::BTreeSet::default(),
    };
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
        stepper.state(
            &want(state),
            Ok(StateRecords {
                records: archived.clone(),
                projected_ends: 0,
                unknowns: Vec::new(),
                notes: Vec::new(),
                helix_axes_assumed: 0,
                sequence: 0,
                dirty: None,
                prior: None,
            }),
        );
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
