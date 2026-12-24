use super::*;

/// The item `item`, which stores no state id, between two bound items holds
/// the state of the item before it, and the losses name the items.
#[track_caller]
fn assert_holds_the_state_before_it(item: &str) {
    let design = design(&["a", item, "c"], "c", Vec::new());
    let (stored, reads) = two_state_fixture();
    let outcome = run_unconsumed(
        &design,
        vec![bound(0, 1, None), Kind::NoState, bound(0, 2, Some(1))],
        &stored,
        &reads,
    );
    let [held_state, _] = evaluations_after(&outcome, [item, "a"]);
    let (_, delta) = content(held_state);
    assert_eq!(
        delta,
        &StateDelta {
            records: points(vec![point("p", 1.0)]),
            ..StateDelta::default()
        }
    );
    let [poses, held] = outcome.losses.as_slice() else {
        panic!("two losses: {:#?}", outcome.losses);
    };
    assert_eq!(held.code, F3dLossCode::HistoryStateHeld.kind());
    assert!(
        held.message.contains(&format!(
            "features {} store no history state",
            feature_id(item)
        )),
        "{}",
        held.message
    );
    assert_eq!(poses.code, F3dLossCode::HistoryStatePosesAssumed.kind());
    assert!(
        poses.message.contains(&format!(
            "the states after features {} take the current membership",
            feature_id("a")
        )) && poses
            .message
            .contains(&format!("features {} after them", feature_id(item))),
        "{}",
        poses.message
    );
}

#[test]
fn a_joint_with_no_state_id_holds_the_state_of_the_item_before_it() {
    assert_holds_the_state_before_it("joint");
}

#[test]
fn a_geometry_item_with_no_state_id_keeps_the_unread_loss_where_histories_exist() {
    let design = design(&["a", "b", "c"], "c", Vec::new());
    let (stored, reads) = two_state_fixture();
    let outcome = run_unconsumed(
        &design,
        vec![bound(0, 1, None), Kind::NoState, bound(0, 2, Some(1))],
        &stored,
        &reads,
    );
    let unread = F3dLossCode::HistoryStateUnread.kind();
    assert_eq!(outcome.evaluations.len(), 1);
    assert!(outcome.losses.iter().any(|loss| loss.code == unread));
}

#[test]
fn a_move_with_no_state_id_holds_the_state_of_the_item_before_it() {
    assert_holds_the_state_before_it("move");
}

/// Whether the states of the timeline `names`, whose items other than `a` and
/// `c` store no state, take the current poses by assumption.
fn assumes_poses(names: &[&str]) -> bool {
    let design = design(names, "c", Vec::new());
    let kinds = names
        .iter()
        .map(|name| match *name {
            "a" => bound(0, 1, None),
            "c" => bound(0, 2, Some(1)),
            _ => Kind::NoState,
        })
        .collect();
    let stored = [Stored {
        name: "BREP.x",
        states: &[1, 2],
    }];
    let (entries, _) = walk(&design, kinds, &stored);
    let Plan { planned, .. } = plan_of(&entries, &stored);
    PoseGap::new(&design.scope.definition, &entries, &planned)
        .loss(|_| false)
        .is_some()
}

#[test]
fn an_item_that_only_creates_the_occurrences_it_places_assumes_no_pose_before_it() {
    assert!(!assumes_poses(&["a", "place1", "c"]));
    assert!(!assumes_poses(&["a", "place1", "place2", "c"]));
    // The second item places an occurrence that the first one creates.
    assert!(assumes_poses(&["place1", "a", "place1.again", "c"]));
    assert!(assumes_poses(&["a", "place1", "joint", "c"]));
}

#[test]
fn the_state_before_a_cut_paste_names_the_unread_occurrence_membership() {
    let design = design(&["a", "cut", "c"], "c", Vec::new());
    let outcome = run(
        &design,
        vec![bound(0, 1, None), Kind::NoState, bound(0, 2, Some(1))],
        &[Stored {
            name: "BREP.x",
            states: &[1, 2],
        }],
        &[Ok(read(
            2,
            points(vec![point("p", 2.0)]),
            vec![(want(1, &[]), Ok(records(points(vec![point("p", 1.0)]))))],
        ))],
        &[Consumed::default()],
        &no_fidelity(),
    );
    let loss = outcome
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::HistoryStatePosesAssumed.kind())
        .expect("unread occurrence membership");
    assert!(loss.message.contains(feature_id("cut").as_str()));
    assert!(loss.message.contains(feature_id("a").as_str()));
}

#[test]
fn the_states_after_the_last_item_that_moves_occurrences_take_no_pose_loss() {
    let design = design(&["joint", "a", "c"], "c", Vec::new());
    let outcome = run(
        &design,
        vec![Kind::NoState, bound(0, 1, None), bound(0, 2, Some(1))],
        &[Stored {
            name: "BREP.x",
            states: &[1, 2],
        }],
        &[Ok(read(
            2,
            points(vec![point("p", 2.0)]),
            vec![(want(1, &[]), Ok(records(points(vec![point("p", 1.0)]))))],
        ))],
        &[Consumed::default()],
        &no_fidelity(),
    );
    assert_eq!(outcome.evaluations.len(), 1);
    assert!(
        outcome
            .losses
            .iter()
            .all(|loss| loss.code != F3dLossCode::HistoryStatePosesAssumed.kind()),
        "{:#?}",
        outcome.losses
    );
}

/// The losses of the timeline `a`, `item`, `c`, where `item` has the state
/// `kind` and holds the state of `a`.
#[track_caller]
fn losses_of_held(item: &str, kind: Kind) -> Vec<LossNote> {
    let design = design(&["a", item, "c"], "c", Vec::new());
    let (stored, reads) = two_state_fixture();
    let outcome = run_unconsumed(
        &design,
        vec![bound(0, 1, None), kind, bound(0, 2, Some(1))],
        &stored,
        &reads,
    );
    let [held, a] = evaluations_after(&outcome, [item, "a"]);
    assert_eq!(content(held).1.records.points, [point("p", 1.0)]);
    assert_eq!(held.native_ref, None);
    let (base, delta) = content(a);
    assert_eq!(*base, StateBase::Evaluation(held.id.clone()));
    assert_eq!(*delta, StateDelta::default());
    outcome.losses
}

#[test]
fn the_remove_of_a_component_holds_the_state_and_a_loss_names_the_occurrence_it_removes() {
    let losses = losses_of_held("unplace", Kind::Tailless);
    let [held, removal] = losses.as_slice() else {
        panic!("two losses: {losses:#?}");
    };
    let remove = feature_id("unplace");
    assert_eq!(held.code, F3dLossCode::HistoryStateHeld.kind());
    assert!(
        held.message
            .contains(&format!("features {remove} store no history state")),
        "{}",
        held.message
    );
    assert_eq!(removal.code, F3dLossCode::HistoryStatePosesAssumed.kind());
    assert_eq!(
        removal.message,
        format!(
            "scope test:design:definition#root: features {remove} each remove an occurrence of a component: every state takes the current occurrence membership, so no state shows the item at which a removed occurrence leaves."
        )
    );
}

#[test]
fn a_derive_context_and_a_mesh_import_hold_the_state_and_change_no_occurrence() {
    for (item, kind) in [("derive", Kind::Tailless), ("mesh", Kind::NoState)] {
        let losses = losses_of_held(item, kind);
        let [held] = losses.as_slice() else {
            panic!("one loss of {item}: {losses:#?}");
        };
        assert_eq!(held.code, F3dLossCode::HistoryStateHeld.kind());
        assert!(
            held.message.contains(feature_id(item).as_str()),
            "{}",
            held.message
        );
    }
}

#[test]
fn the_one_component_remove_in_a_gap_of_a_history_takes_the_gap() {
    let design = design(&["a", "unplace", "c"], "c", Vec::new());
    let stored = [Stored {
        name: "BREP.x",
        states: &[1, 2, 3],
    }];
    let kinds = vec![bound(0, 1, None), Kind::Tailless, bound(0, 3, Some(2))];
    let (entries, inferred) = walk(&design, kinds, &stored);
    assert_eq!(entries[1].kind, bound(0, 2, Some(1)));
    let [(1, why)] = inferred.as_slice() else {
        panic!("one placed state: {inferred:#?}");
    };
    assert!(
        why.contains("it is the one item with no scope tail between"),
        "{why}"
    );
}

/// The items of the timeline `names` with no kind in `kinds` have no scope tail.
/// None of them takes or holds a state, and a loss names each before the current
/// position.
#[track_caller]
fn unplaced_in_a_gap(names: &[&str], kinds: [Option<Kind>; 4]) {
    let design = design(names, names[names.len() - 1], Vec::new());
    let stored = [Stored {
        name: "BREP.x",
        states: &[1, 2, 3],
    }];
    let open = kinds.each_ref().map(Option::is_none);
    let kinds = kinds.map(|kind| kind.unwrap_or(Kind::Tailless)).to_vec();
    let (entries, inferred) = walk(&design, kinds, &stored);
    assert!(inferred.is_empty(), "{inferred:#?}");
    let losses = unresolved(&design.scope.definition, &entries, &histories(&stored));
    for (index, name) in names.iter().enumerate().filter(|(index, _)| open[*index]) {
        assert_eq!(entries[index].kind, Kind::Tailless, "{name}");
        assert_ne!(entries[index].moves, Moves::Holds, "{name}");
        assert!(plan_of(&entries, &stored)
            .planned
            .iter()
            .all(|item| item.entry != index));
        if !entries[index].current {
            assert!(
                losses.iter().any(|loss| {
                    loss.code == F3dLossCode::HistoryStateUnread.kind()
                        && loss.message.contains(feature_id(name).as_str())
                }),
                "{losses:#?}"
            );
        }
    }
}

#[test]
fn several_items_with_no_scope_tail_in_one_gap_hold_no_state() {
    for others in [
        ["unplace1", "unplace2"],
        ["unplace", "derive"],
        ["holes", "unplace"],
    ] {
        let [first, second] = others;
        unplaced_in_a_gap(
            &["a", first, second, "c"],
            [
                Some(bound(0, 1, None)),
                None,
                None,
                Some(bound(0, 3, Some(2))),
            ],
        );
        unplaced_in_a_gap(
            &["a", "c", first, second],
            [
                Some(bound(0, 1, None)),
                Some(bound(0, 2, Some(1))),
                None,
                None,
            ],
        );
    }
}

/// The state 3 of the history lies after `c`, and one of the items after it
/// can store it. The `Remove` before `c` lies in no gap.
#[test]
fn a_component_remove_outside_the_gap_of_two_others_holds_the_state() {
    let design = design(
        &["a", "unplace1", "c", "unplace2", "unplace3"],
        "c",
        Vec::new(),
    );
    let stored = [Stored {
        name: "BREP.x",
        states: &[1, 2, 3],
    }];
    let kinds = vec![
        bound(0, 1, None),
        Kind::Tailless,
        bound(0, 2, Some(1)),
        Kind::Tailless,
        Kind::Tailless,
    ];
    let (entries, _) = walk(&design, kinds, &stored);
    assert_eq!(
        [1, 3, 4].map(|index| entries[index].kind.clone()),
        [Kind::NoState, Kind::Tailless, Kind::Tailless]
    );
}

#[test]
fn the_item_before_a_component_remove_at_the_end_of_the_timeline_has_an_evaluation() {
    let design = design(&["a", "c", "unplace"], "unplace", Vec::new());
    let (stored, reads) = two_state_fixture();
    let outcome = run_unconsumed(
        &design,
        vec![bound(0, 1, None), bound(0, 2, Some(1)), Kind::Tailless],
        &stored,
        &reads,
    );
    let [c, _] = evaluations_after(&outcome, ["c", "a"]);
    let (base, delta) = content(c);
    assert_eq!(*base, StateBase::Current(design.scope.at.clone()));
    assert_eq!(*delta, StateDelta::default());
}

#[test]
fn a_component_remove_in_a_scope_with_no_history_has_no_evaluation() {
    let mut design = design(&["unplace", "second"], "second", Vec::new());
    let message = unread_message(&mut design, &[11]);
    assert!(
        message.contains(feature_id("unplace").as_str())
            && message.contains("they store no history state"),
        "{message}"
    );
}

/// A design of two bodies, where each of the states 2 and 3 of its history adds
/// one, whose items `a` and `c` store these states around `item`. The tail of
/// `item` stores no state id where `read` holds, and is unread elsewhere.
/// Returns the design with its evaluations, and its losses.
fn between_two_bodies(item: &str, read: bool) -> (Design, Vec<LossNote>) {
    let smbh = crate::test_support::history_stream::DesignScale {
        states: 2,
        bodies: 2,
        faces_per_body: 1,
        updates_per_state: 1,
    }
    .history_smbh();
    let decoded = crate::test_support::round_trip::decode_smbh(&smbh, "two bodies");
    let geometry = decoded.ir().geometry.clone();
    let mut design = design(&["a", item, "c"], "c", geometry.bodies.clone());
    design.ir.geometry = geometry;
    let tail = |state, previous| Tail {
        state,
        previous,
        flags: None,
        history: None,
        linked: &[],
    };
    let mut tails = Tails::from([
        ((STREAM, 10), tail(Some(2), None)),
        ((STREAM, 12), tail(Some(3), Some(2))),
    ]);
    if read {
        tails.insert((STREAM, 11), tail(None, None));
    }
    let losses = project_blob(&mut design, &tails, &smbh, &[]);
    (design, losses)
}

/// The count of bodies that the evaluation after `name` removes from its base,
/// or `None` where the item has no evaluation.
fn removed_bodies(design: &Design, name: &str) -> Option<usize> {
    let evaluation = design
        .ir
        .design
        .evaluations
        .iter()
        .find(|evaluation| evaluation.of == after(name))?;
    Some(
        content(evaluation)
            .1
            .removed
            .iter()
            .filter(|record| matches!(record, RecordRef::Body(_)))
            .count(),
    )
}

#[test]
fn a_remove_and_an_unlinked_derive_context_hold_the_bodies_of_the_stored_history() {
    for (item, read) in [("unplace", false), ("derive", true)] {
        let (design, losses) = between_two_bodies(item, read);
        assert_eq!(
            [item, "a"].map(|name| removed_bodies(&design, name)),
            [Some(1), Some(0)]
        );
        assert!(
            losses
                .iter()
                .all(|loss| loss.code != F3dLossCode::HistoryStateUnread.kind()),
            "{item}: {losses:#?}"
        );
    }
}

/// The tail of the context links a scope, or is not read, so the item can
/// change a history.
#[test]
fn a_derive_context_that_is_not_known_to_link_no_scope_has_no_evaluation() {
    let (design, losses) = between_two_bodies("derive", false);
    assert_eq!(removed_bodies(&design, "derive"), None);
    let derive = feature_id("derive");
    assert!(losses.iter().any(|loss| {
        loss.code == F3dLossCode::HistoryStateUnread.kind()
            && loss.message.contains(derive.as_str())
    }));
    assert!(losses.iter().all(|loss| {
        loss.code != F3dLossCode::HistoryStateHeld.kind() || !loss.message.contains(derive.as_str())
    }));
}

#[test]
fn a_record_type_with_no_scope_gives_the_role_of_its_item() {
    use crate::design_v11::operation::{type_family, Family};
    for (guid, expected) in [
        ("D3DC9613-9714-4DBE-99C4-0A76DB3327F1", Role::Removal),
        ("428956bd-1956-4baf-a4f8-d01d0c465ff1", Role::Context),
        ("99F6967E-ED35-4222-B906-5CCF0AC70B53", Role::Outside),
        ("29EF07D3-7BAF-4FA1-A28A-43A36279EA6E", Role::Geometry),
    ] {
        let Family::Native(kind, _) = type_family(guid) else {
            panic!("a native kind of {guid}");
        };
        assert_eq!(role(&native(&kind)), expected, "{kind}");
    }
}

#[test]
fn a_stored_feature_of_meshes_alone_is_outside_the_histories() {
    let stored = |bodies: &[&str], meshes: &[&str]| FeatureOperation::Stored {
        bodies: Some(bodies.iter().map(|name| body(name, None).id).collect()),
        tessellations: meshes
            .iter()
            .map(|id| {
                cadmpeg_ir::tessellation::TessellationId::mint(*id).expect("identity grammar")
            })
            .collect(),
        origin: cadmpeg_ir::design::feature::StoredOrigin::Base {},
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };
    let mesh = ["f3d:mesh:tessellation#1"];
    assert_eq!(role(&stored(&[], &mesh)), Role::Outside);
    assert_eq!(role(&stored(&["1"], &mesh)), Role::Geometry);
    assert_eq!(role(&stored(&[], &[])), Role::Geometry);
    assert!(!Role::Outside.moves(&bound(0, 1, None)));
    assert_eq!(Role::Context.settled(Some(false)), Role::Outside);
    assert_eq!(Role::Context.settled(None), Role::Geometry);
}
