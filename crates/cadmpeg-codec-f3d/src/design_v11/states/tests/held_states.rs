use super::*;

#[test]
fn a_joint_with_no_state_id_holds_the_state_of_the_item_before_it() {
    let design = design(&["a", "joint", "c"], "c", Vec::new());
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
    let [joint, a] = outcome.evaluations.as_slice() else {
        panic!("two evaluations: {:#?}", outcome.evaluations);
    };
    assert_eq!(a.of, after("a"));
    assert_eq!(joint.of, after("joint"));
    let (_, delta) = content(joint);
    assert_eq!(
        delta,
        &StateDelta {
            records: points(vec![point("p", 1.0)]),
            ..StateDelta::default()
        }
    );
    let [poses] = outcome.losses.as_slice() else {
        panic!("one loss: {:#?}", outcome.losses);
    };
    assert_eq!(poses.code, F3dLossCode::HistoryStatePosesAssumed.kind());
    assert!(
        poses.message.contains(&format!(
            "the states after features {} take the current occurrence poses",
            feature_id("a")
        )) && poses
            .message
            .contains(&format!("features {} after them", feature_id("joint"))),
        "{}",
        poses.message
    );
}

#[test]
fn a_geometry_item_with_no_state_id_keeps_the_unread_loss_where_histories_exist() {
    let design = design(&["a", "b", "c"], "c", Vec::new());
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
    let unread = F3dLossCode::HistoryStateUnread.kind();
    assert_eq!(outcome.evaluations.len(), 1);
    assert!(outcome.losses.iter().any(|loss| loss.code == unread));
}

#[test]
fn a_move_with_no_state_id_holds_the_state_of_the_item_before_it() {
    let design = design(&["a", "move", "c"], "c", Vec::new());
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
    let [moved, a] = outcome.evaluations.as_slice() else {
        panic!("two evaluations: {:#?}", outcome.evaluations);
    };
    assert_eq!(a.of, after("a"));
    assert_eq!(moved.of, after("move"));
    let (_, delta) = content(moved);
    assert_eq!(
        delta,
        &StateDelta {
            records: points(vec![point("p", 1.0)]),
            ..StateDelta::default()
        }
    );
    let [poses] = outcome.losses.as_slice() else {
        panic!("one loss: {:#?}", outcome.losses);
    };
    assert_eq!(poses.code, F3dLossCode::HistoryStatePosesAssumed.kind());
    assert!(
        poses.message.contains(&format!(
            "the states after features {} take the current occurrence poses",
            feature_id("a")
        )) && poses
            .message
            .contains(&format!("features {} after them", feature_id("move"))),
        "{}",
        poses.message
    );
}

/// The held-state loss of the items `names` of kinds `kinds` over the
/// histories `stored`, after `alter` changes the walked entries and the items
/// whose states the walk places.
fn held_after(
    names: &[&str],
    kinds: Vec<Kind>,
    stored: &[Stored],
    alter: impl FnOnce(&mut Vec<Entry<'_>>, &mut Vec<(usize, String)>),
) -> Option<LossNote> {
    let design = design(names, names[names.len() - 1], Vec::new());
    let (mut entries, mut inferred) = walk(&design, kinds, stored);
    alter(&mut entries, &mut inferred);
    let planned = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.evaluated())
        .map(|(entry, _)| Planned {
            entry,
            targets: Vec::new(),
        })
        .collect::<Vec<_>>();
    assert!(planned
        .iter()
        .any(|planned| entries[planned.entry].moves == Moves::Holds));
    holding(
        &design.scope.definition,
        &entries,
        &planned,
        &histories(stored),
        &inferred,
    )
}

fn held(names: &[&str], kinds: Vec<Kind>, stored: &[Stored]) -> Option<LossNote> {
    held_after(names, kinds, stored, |_, _| {})
}

const ONE_TWO: &[Stored] = &[Stored {
    name: "BREP.x",
    states: &[1, 2],
}];

const ONE_TWO_THREE: &[Stored] = &[Stored {
    name: "BREP.x",
    states: &[1, 2, 3],
}];

#[test]
fn a_held_item_between_equal_stored_identities_takes_no_loss() {
    let kinds = vec![bound(0, 1, None), Kind::NoState, bound(0, 2, Some(1))];
    assert_eq!(held(&["a", "joint", "c"], kinds, ONE_TWO), None);
}

#[test]
fn a_held_item_between_unequal_stored_identities_keeps_the_loss() {
    let kinds = vec![bound(0, 1, None), Kind::NoState, bound(0, 3, Some(2))];
    let loss = held(&["a", "joint", "c"], kinds, ONE_TWO_THREE).expect("a loss");
    assert_eq!(loss.code, F3dLossCode::HistoryStateHeld.kind());
    assert!(
        loss.message.contains(&format!(
            "features {} store no history state",
            feature_id("joint")
        )),
        "{}",
        loss.message
    );
}

#[test]
fn a_preceding_identity_that_the_next_item_does_not_store_keeps_the_loss() {
    for stored in [None, Some(0)] {
        let kinds = vec![bound(0, 1, None), Kind::NoState, bound(0, 2, Some(1))];
        let loss = held_after(&["a", "joint", "c"], kinds, ONE_TWO, |entries, _| {
            entries[2].previous = stored;
        });
        assert!(loss.is_some(), "{stored:?}");
    }
}

#[test]
fn a_neighbour_whose_state_is_inferred_keeps_the_loss() {
    for neighbour in [0, 2] {
        let kinds = vec![bound(0, 1, None), Kind::NoState, bound(0, 2, Some(1))];
        let loss = held_after(&["a", "joint", "c"], kinds, ONE_TWO, |_, inferred| {
            inferred.push((neighbour, String::new()));
        });
        assert!(loss.is_some(), "{neighbour}");
    }
}

/// The item "a" of one history, "b" of another with the states `states`, the
/// held item, and the item "c" of the first history.
fn held_after_the_last_item_of(states: &'static [i64]) -> Option<LossNote> {
    held(
        &["a", "b", "joint", "c"],
        vec![
            bound(0, 1, None),
            bound(1, 1, None),
            Kind::NoState,
            bound(0, 2, Some(1)),
        ],
        &[
            Stored {
                name: "BREP.x",
                states: &[1, 2],
            },
            Stored {
                name: "BREP.y",
                states,
            },
        ],
    )
}

#[test]
fn a_held_item_after_the_last_item_of_a_history_takes_no_loss_at_its_head() {
    assert_eq!(held_after_the_last_item_of(&[1]), None);
}

#[test]
fn a_head_above_the_last_item_of_one_history_keeps_the_loss() {
    assert!(held_after_the_last_item_of(&[1, 2]).is_some());
}

#[test]
fn a_held_item_before_the_first_item_of_a_history_takes_no_loss_at_its_start() {
    for first in [bound(0, 1, None), bound(0, 2, Some(1))] {
        let kinds = vec![Kind::NoState, first, bound(0, 3, Some(2))];
        assert_eq!(held(&["joint", "a", "c"], kinds, ONE_TWO_THREE), None);
    }
}

#[test]
fn a_first_item_that_starts_above_the_first_state_keeps_the_loss() {
    for stored in [None, Some(2)] {
        let kinds = vec![Kind::NoState, bound(0, 3, Some(2)), bound(0, 4, Some(3))];
        let loss = held_after(
            &["joint", "a", "c"],
            kinds,
            &[Stored {
                name: "BREP.x",
                states: &[1, 2, 3, 4],
            }],
            |entries, _| entries[1].previous = stored,
        );
        assert!(loss.is_some(), "{stored:?}");
    }
}

#[test]
fn a_history_that_no_item_selects_keeps_the_loss() {
    let kinds = vec![bound(0, 1, None), Kind::NoState, bound(0, 2, Some(1))];
    let loss = held(
        &["a", "joint", "c"],
        kinds,
        &[
            Stored {
                name: "BREP.x",
                states: &[1, 2],
            },
            Stored {
                name: "BREP.y",
                states: &[1],
            },
        ],
    );
    assert!(loss.is_some());
}

#[test]
fn an_item_keeps_the_preceding_identity_that_its_scope_tail_stores() {
    let design = design(&["a"], "a", Vec::new());
    let histories = histories(ONE_TWO);
    let fidelity = no_fidelity();
    for stored in [None, Some(0), Some(1)] {
        let tails = Tails::from([(
            (STREAM, 10),
            Tail {
                state: Some(2),
                previous: stored,
                flags: None,
                history: None,
            },
        )]);
        crate::test_support::with_decode_context(|ctx| {
            let pairs = std::collections::HashMap::new();
            let shared_ids = crate::design_v11::states::SharedDocumentIds::new(
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            );
            let reader = Reader {
                workers: 1,
                projected_ends: 0,
                ctx,
                ir: &design.ir,
                fidelity: &fidelity,
                scope: &design.scope,
                tails: &tails,
                pairs: &pairs,
                bindings: &[],
                body_states: &BTreeSet::new(),
                shared_ids: &shared_ids,
                digests: crate::design_v11::states::DigestCache::default(),
                losses: &mut Vec::new(),
                head_consumed: &mut BTreeMap::new(),
            };
            let entry = reader
                .entry(&design.scope.members[0], 0, &histories, None)
                .unwrap()
                .unwrap();
            assert_eq!(entry.previous, stored);
            assert_eq!(entry.kind, bound(0, 2, Some(1)));
        });
    }
}
