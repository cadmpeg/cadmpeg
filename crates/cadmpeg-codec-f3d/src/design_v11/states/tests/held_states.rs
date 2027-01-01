use super::super::Stop;
use super::*;
use cadmpeg_ir::design::ops::surface::{MeshFeature, MeshKind};
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};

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
fn a_state_loss_names_each_of_its_features() {
    let joints = (10..30)
        .map(|item| format!("joint{item}"))
        .collect::<Vec<_>>();
    let mut names = vec!["a"];
    names.extend(joints.iter().map(String::as_str));
    names.push("c");
    let design = design(&names, "c", Vec::new());
    let (stored, reads) = two_state_fixture();
    let mut kinds = vec![bound(0, 1, None)];
    kinds.extend(joints.iter().map(|_| Kind::NoState));
    kinds.push(bound(0, 2, Some(1)));
    let outcome = run_unconsumed(&design, kinds, &stored, &reads);

    let features = joints
        .iter()
        .map(|name| feature_id(name))
        .collect::<Vec<_>>();
    let list = features
        .iter()
        .map(FeatureId::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let held = outcome
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::HistoryStateHeld.kind())
        .expect("the held states");
    let stop = Stop {
        reason: "the reason".to_owned(),
        features,
    };
    let definition = &design.scope.definition;
    for loss in [
        held.clone(),
        bridged(definition, &stop).expect("the inferred states"),
        stopped(definition, &stop).expect("the unread states"),
    ] {
        assert!(loss.message.contains(&list), "{}", loss.message);
    }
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
    assert!(assumes_poses(&["place1", "a", "place1.again", "c"]));
    assert!(assumes_poses(&["a", "place1", "joint", "c"]));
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

fn between_two_bodies(item: &str, read: bool) -> (Design, Vec<LossNote>) {
    between_with_tail(item, read.then(|| tail(None, None)))
}

fn tail(state: Option<i64>, previous: Option<i64>) -> Tail<'static> {
    Tail {
        state,
        previous,
        flags: None,
        history: None,
        linked: &[],
    }
}

fn between_with_tail(item: &str, stored: Option<Tail<'_>>) -> (Design, Vec<LossNote>) {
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
    let mut tails = Tails::from([
        ((STREAM, 10), tail(Some(2), None)),
        ((STREAM, 12), tail(Some(3), Some(2))),
    ]);
    if let Some(stored) = stored {
        tails.insert((STREAM, 11), stored);
    }
    let losses = project_blob(&mut design, &tails, &smbh, &[]);
    (design, losses)
}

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
    for (item, read) in [
        ("unplace", false),
        ("derive", true),
        ("source", true),
        ("source-empty", true),
    ] {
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

#[test]
fn an_active_item_without_a_state_id_or_a_current_result_holds_the_stored_history() {
    let flags = |suppressed: bool, no_result: bool, rolled_back: bool| DesignScopeTailFlags {
        suppression: [suppressed, false],
        unevaluated: no_result,
        wide_state: None,
        state_offset: 0,
        no_result,
        rolled_back,
        no_result_offset: 0,
        envelope_offset: None,
    };
    let read = |name: &str, stored: Tail<'static>| {
        let item = feature_id(name);
        let named = |losses: &[LossNote], code: F3dLossCode| {
            losses
                .iter()
                .any(|loss| loss.code == code.kind() && loss.message.contains(item.as_str()))
        };
        let (design, losses) = between_with_tail(name, Some(stored));
        assert!(losses
            .iter()
            .all(|loss| loss.code != F3dLossCode::HistoryStatePosesAssumed.kind()));
        (
            removed_bodies(&design, name),
            named(&losses, F3dLossCode::HistoryStateHeld),
            named(&losses, F3dLossCode::HistoryStateUnread),
        )
    };
    let uncomputed = Tail {
        flags: Some(flags(false, true, false)),
        ..tail(None, None)
    };
    assert_eq!(read("b", uncomputed), (Some(1), true, false));
    assert_eq!(read("form", uncomputed), (None, false, true));
    for other in [
        tail(None, None),
        Tail {
            previous: Some(2),
            ..uncomputed
        },
        Tail {
            flags: Some(flags(false, false, false)),
            ..uncomputed
        },
        Tail {
            flags: Some(flags(true, true, false)),
            ..uncomputed
        },
        Tail {
            flags: Some(flags(false, true, true)),
            ..uncomputed
        },
    ] {
        assert_eq!(read("b", other), (None, false, true));
    }
}

#[test]
fn an_item_that_adds_no_body_and_stores_one_identity_holds_the_stored_history() {
    let read = |name: &str, stored: Tail<'static>| {
        let item = feature_id(name);
        let named = |losses: &[LossNote], code: F3dLossCode, text: &str| {
            losses.iter().any(|loss| {
                loss.code == code.kind() && loss.message.contains(&format!("{item}{text}"))
            })
        };
        let (design, losses) = between_with_tail(name, Some(stored));
        assert!(losses
            .iter()
            .all(|loss| loss.code != F3dLossCode::HistoryStatePosesAssumed.kind()));
        (
            removed_bodies(&design, name),
            named(
                &losses,
                F3dLossCode::HistoryStateHeld,
                " add no body and store one identity",
            ),
            named(&losses, F3dLossCode::HistoryStateUnread, " is not stated"),
        )
    };
    let once = tail(Some(9), Some(9));
    assert_eq!(read("nothing", once), (Some(1), true, false));
    assert_eq!(read("nothing", tail(Some(9), Some(8))), (None, false, true));
    assert_eq!(read("b", once), (None, false, true));
}

#[test]
fn a_derive_context_that_is_not_known_to_link_no_scope_has_no_evaluation() {
    for item in ["derive", "source", "source-empty"] {
        let (design, losses) = between_two_bodies(item, false);
        assert_eq!(removed_bodies(&design, item), None);
        let derive = feature_id(item);
        assert!(losses.iter().any(|loss| {
            loss.code == F3dLossCode::HistoryStateUnread.kind()
                && loss.message.contains(derive.as_str())
        }));
        assert!(losses.iter().all(|loss| {
            loss.code != F3dLossCode::HistoryStateHeld.kind()
                || !loss.message.contains(derive.as_str())
        }));
    }
}

#[test]
fn a_stored_feature_of_meshes_alone_is_outside_the_histories() {
    let stored = |bodies: &[&str], meshes: &[&str]| FeatureOperation::Stored {
        bodies: Some(bodies.iter().map(|name| body(name, None).id).collect()),
        tessellations: meshes
            .iter()
            .map(|id| cadmpeg_ir::ids::TessellationId::mint(*id).expect("identity grammar"))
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

#[test]
fn an_edit_of_mesh_bodies_holds_the_bodies_of_the_stored_history() {
    let (design, losses) = between_two_bodies("facets", true);
    assert_eq!(
        ["facets", "a"].map(|name| removed_bodies(&design, name)),
        [Some(1), Some(0)]
    );
    let codes = losses.iter().map(|loss| &loss.code).collect::<Vec<_>>();
    assert!(
        !codes.contains(&&F3dLossCode::HistoryStateUnread.kind()),
        "{losses:#?}"
    );
}

#[test]
fn an_operation_that_makes_or_takes_brep_bodies_is_not_outside_the_histories() {
    let mesh = |kind| {
        role(&FeatureOperation::Mesh(Box::new(MeshFeature::new(
            Selection::new(Anchor::Input, Picks::Unread),
            kind,
        ))))
    };
    assert_eq!(mesh(MeshKind::Repair), Role::Outside);
    assert_eq!(mesh(MeshKind::Remove), Role::Outside);
    assert_eq!(mesh(MeshKind::Convert { method: None }), Role::Geometry);
    for (kind, expected) in [
        ("MeshReduce", Role::Outside),
        ("MeshSection", Role::Outside),
        ("Convert Mesh", Role::Geometry),
        ("MeshTessellate", Role::Geometry),
    ] {
        assert_eq!(role(&native(kind)), expected, "{kind}");
    }
}
