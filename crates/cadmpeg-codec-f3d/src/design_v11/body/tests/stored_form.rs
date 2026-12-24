// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use super::{group, scope, scope_at, Document, Stated};
use crate::loss::F3dLossCode;
use crate::records::feature::direct_face::DesignMoveOperation;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::{
    DesignStoredFlag, DesignSweepConstruction, DesignSweepOrientation,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut, DesignSweepScope};
use crate::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::BodyForm;

/// The output body kinds of a case.
#[derive(Clone, Copy, Debug)]
enum Made {
    Nothing,
    Solid,
    Sheet,
    Mixed,
    General,
}

/// A six-lane Sweep with `operation`, the solid flag `flag`, and an output
/// bodies of the kinds `made`.
fn swept(operation: DesignExtrudeOperation, flag: Option<u8>, made: Made) -> Stated {
    swept_document(operation, flag, made).stated()
}

fn swept_document(operation: DesignExtrudeOperation, flag: Option<u8>, made: Made) -> Document {
    let mut scope = scope(DesignFeatureKind::Sweep);
    let DesignScopePayloadMut::Sweep(slot) = scope.payload_mut() else {
        panic!("sweep scope")
    };
    *slot = Some(DesignSweepScope {
        construction: Some(DesignSweepConstruction {
            profile_scaling: None,
            operation,
            operation_offset: 25,
            values: crate::test_support::reals([1.0, 0.0, 1.0, 1.0, 0.0, 0.0]).to_vec(),
            record_indexes: (30..36).collect(),
            value_offsets: Vec::new(),
            orientation: Some(DesignSweepOrientation {
                value: 1,
                offset: 153,
            }),
            solid_flag: flag.map(|value| DesignStoredFlag { value, offset: 36 }),
        }),
        sweep_profile: None,
    });
    let mut document = Document::new([scope]).groups([
        group(0, 100, &[101], DesignOperandRole::PROFILE),
        group(1, 102, &[103], DesignOperandRole::ROLE_0X5),
    ]);
    let kinds: &[&str] = match made {
        Made::Nothing => &[],
        Made::Solid => &["solid"],
        Made::Sheet => &["sheet"],
        Made::Mixed => &["solid", "sheet"],
        Made::General => &["general"],
    };
    for (ordinal, kind) in kinds.iter().enumerate() {
        let body: cadmpeg_ir::topology::Body =
            cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "id": format!("f3d:model:body#{ordinal}"), "kind": kind
            }))
            .unwrap();
        document.records.design_parameter_scopes[0]
            .output_bodies
            .push(body.id.clone());
        document.ir.geometry.bodies.push(body);
    }
    document
}

fn body(stated: &Stated) -> Option<BodyForm> {
    let FeatureOperation::Sweep(sweep) = &stated.operation else {
        panic!("expected a sweep")
    };
    sweep.output.body.clone()
}

/// The note of the inferred body form, if the feature charges one.
fn inferred(stated: &Stated) -> Option<&str> {
    stated
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::FeatureSweepResultModeInferred.kind())
        .map(|loss| loss.message.as_str())
}

/// The form of the Sweep of `inserting_document`.
fn inserted_form(operation: DesignExtrudeOperation, closed: bool, read: bool) -> Option<BodyForm> {
    let stated = inserting_document(operation, closed, read).stated();
    assert_eq!(inferred(&stated).is_some(), read);
    body(&stated)
}

/// A Sweep with `operation` and without an output body, whose history transition inserts
/// one body: closed when `closed`, and with its loops read when `read`.
fn inserting_document(operation: DesignExtrudeOperation, closed: bool, read: bool) -> Document {
    use crate::test_support::history::edit;

    let mut document = swept_document(operation, None, Made::Nothing);
    let mut history = super::combine_transition(
        &mut document.records.design_parameter_scopes[0],
        true,
        !read,
    );
    let before = history
        .topology(&history.states()[1])
        .expect("the topology before the transition");
    edit(&mut history, 0, |topology, _| {
        *topology = (*before).clone();
        if !closed {
            topology.edges.push(15);
            let mut coedges = topology.coedge_topology.iter().cloned().collect::<Vec<_>>();
            coedges[1].edge = 15;
            topology.coedge_topology = coedges.into();
        }
    });
    edit(&mut history, 1, |topology, _| {
        *topology = crate::history_records::AsmHistoricalTopology::default();
    });
    document.records.histories.push(history);
    document
}

/// The Sweep of `inserting_document` after its histories are compacted, beside
/// a Move Face that is bound to the history of the Sweep. With `ambiguous`, a
/// second history holds the state pair of both.
fn compacted_form(ambiguous: bool) -> Stated {
    let mut document = inserting_document(DesignExtrudeOperation::NewBody, true, true);
    let bound = document.records.histories[0].id.clone();
    if ambiguous {
        let mut second = document.records.histories[0].clone();
        second.id = "f3d:asm-history#2".into();
        document.records.histories.push(second);
    }
    let mut moved = scope_at(DesignFeatureKind::MoveFace, 20);
    moved
        .try_edit(|draft| {
            draft.history_state_id = Some(1);
            draft.previous_history_state_id = Some(0);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let DesignScopePayloadMut::MoveFace(slot) = moved.payload_mut() else {
        panic!("move face scope")
    };
    *slot = Some(DesignMoveOperation::default());
    let scope_histories = HashMap::from([(moved.id.clone(), bound.clone())]);
    document.records.design_parameter_scopes.push(moved);
    document
        .records
        .compact_histories(&[], Some(&scope_histories));
    let [kept] = document.records.histories.as_slice() else {
        panic!("one history stays")
    };
    assert_eq!(kept.id, bound);
    document.stated()
}

#[test]
fn a_state_pair_of_two_histories_gives_no_form_when_one_of_them_stays() {
    let unique = compacted_form(false);
    assert_eq!(body(&unique), Some(BodyForm::Solid));
    assert!(inferred(&unique).is_some());
    let ambiguous = compacted_form(true);
    assert_eq!(body(&ambiguous), None);
    assert_eq!(inferred(&ambiguous), None);
}

#[test]
fn a_sweep_without_a_current_body_takes_the_form_of_the_bodies_it_inserts() {
    use DesignExtrudeOperation::{Cut, NewBody};
    assert_eq!(inserted_form(NewBody, true, true), Some(BodyForm::Solid));
    assert_eq!(inserted_form(NewBody, false, true), Some(BodyForm::Sheet));
    assert_eq!(inserted_form(NewBody, true, false), None);
    // A Cut keeps the form that its result operation implies.
    assert_eq!(inserted_form(Cut, false, true), Some(BodyForm::Solid));
}

/// Gives the state after the transition of `inserting_document` the wire body
/// 40 beside the inserted body, or alone.
fn with_wire_body(mut document: Document, alone: bool) -> Document {
    use crate::history_records::{AsmHistoricalRelation, AsmHistoricalTopology};

    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    crate::test_support::history::edit(&mut document.records.histories[0], 0, |topology, _| {
        if alone {
            *topology = AsmHistoricalTopology::default();
        }
        topology.bodies.push(40);
        topology.regions.push(41);
        topology.shells.push(42);
        topology.edges.push(43);
        for (rows, row) in [
            (&mut topology.body_regions, relation(40, vec![41])),
            (&mut topology.region_shells, relation(41, vec![42])),
            (&mut topology.shell_wire_edges, relation(42, vec![43])),
        ] {
            *rows = rows.iter().cloned().chain([row]).collect::<Vec<_>>().into();
        }
    });
    document
}

#[test]
fn an_inserted_wire_body_leaves_the_form_to_the_bodies_with_faces() {
    let form = |closed, read, alone| {
        let document = inserting_document(DesignExtrudeOperation::NewBody, closed, read);
        body(&with_wire_body(document, alone).stated())
    };
    assert_eq!(form(true, true, false), Some(BodyForm::Solid));
    assert_eq!(form(false, true, false), Some(BodyForm::Sheet));
    assert_eq!(form(true, false, false), None);
    assert_eq!(form(true, true, true), None);
}

#[test]
fn a_solid_flag_of_zero_or_one_states_the_body_form_that_the_bodies_and_operation_allow() {
    use DesignExtrudeOperation::{Join, NewBody};
    for (operation, flag, made, expected) in [
        (NewBody, 1, Made::Nothing, BodyForm::Solid),
        (NewBody, 0, Made::Nothing, BodyForm::Sheet),
        (NewBody, 1, Made::Solid, BodyForm::Solid),
        (NewBody, 0, Made::Sheet, BodyForm::Sheet),
        (Join, 1, Made::Nothing, BodyForm::Solid),
        (Join, 1, Made::Solid, BodyForm::Solid),
    ] {
        let stated = swept(operation, Some(flag), made);
        assert_eq!(
            body(&stated),
            Some(expected.clone()),
            "{operation:?} {flag} {made:?}"
        );
        assert_eq!(inferred(&stated), None, "{operation:?} {flag} {made:?}");
    }
}

#[test]
fn a_contradicted_or_unknown_solid_flag_keeps_the_inferred_form_and_names_the_flag() {
    use DesignExtrudeOperation::{Join, NewBody};
    for (operation, flag, made, expected, named) in [
        (
            NewBody,
            1,
            Made::Sheet,
            BodyForm::Sheet,
            "its solid flag at offset 36 names a solid body, and a body that the feature makes is not a resolved solid",
        ),
        (
            NewBody,
            0,
            Made::Solid,
            BodyForm::Solid,
            "its solid flag at offset 36 names a surface body, and a body that the feature makes is not a resolved sheet",
        ),
        (
            Join,
            0,
            Made::Nothing,
            BodyForm::Solid,
            "its solid flag at offset 36 names a surface body, which the result operation contradicts",
        ),
        (
            Join,
            0,
            Made::Sheet,
            BodyForm::Sheet,
            "its solid flag at offset 36 names a surface body, which the result operation contradicts",
        ),
        (
            NewBody,
            2,
            Made::Sheet,
            BodyForm::Sheet,
            "its solid flag at offset 36 stores 2",
        ),
    ] {
        let stated = swept(operation, Some(flag), made);
        assert_eq!(body(&stated), Some(expected), "{operation:?} {flag} {made:?}");
        let note = inferred(&stated).expect("the inferred body form");
        assert!(note.ends_with(&format!("; {named}.")), "{note}");
    }
}

#[test]
fn a_solid_flag_over_mixed_or_unusable_bodies_leaves_the_body_form_unstated() {
    let solid = "its solid flag at offset 36 names a solid body, and a body that the feature makes is not a resolved solid";
    let sheet = "its solid flag at offset 36 names a surface body, and a body that the feature makes is not a resolved sheet";
    for (flag, made, named) in [
        (1, Made::Mixed, solid),
        (0, Made::Mixed, sheet),
        (0, Made::General, sheet),
        (7, Made::Mixed, "its solid flag at offset 36 stores 7"),
    ] {
        let stated = swept(DesignExtrudeOperation::NewBody, Some(flag), made);
        assert_eq!(body(&stated), None, "{flag} {made:?}");
        assert_eq!(inferred(&stated), None, "{flag} {made:?}");
        assert!(stated.marked, "{flag} {made:?}");
        assert!(
            stated.lost(&format!("the body form ({named})")),
            "{flag} {made:?}"
        );
    }
}

#[test]
fn a_sweep_without_a_solid_flag_infers_its_body_form() {
    let stated = swept(DesignExtrudeOperation::NewBody, None, Made::Sheet);
    assert_eq!(body(&stated), Some(BodyForm::Sheet));
    assert!(inferred(&stated).is_some_and(
        |note| note.ends_with("the body form follows the bodies that the feature makes.")
    ));
    let unstated = swept(DesignExtrudeOperation::NewBody, None, Made::Nothing);
    assert_eq!(body(&unstated), None);
    assert_eq!(inferred(&unstated), None);
}
