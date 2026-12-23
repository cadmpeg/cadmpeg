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
    let [poses, held] = outcome.losses.as_slice() else {
        panic!("two losses: {:#?}", outcome.losses);
    };
    assert_eq!(held.code, F3dLossCode::HistoryStateHeld.kind());
    assert!(
        held.message.contains(&format!(
            "features {} store no history state",
            feature_id("joint")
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
    let [poses, held] = outcome.losses.as_slice() else {
        panic!("two losses: {:#?}", outcome.losses);
    };
    assert_eq!(held.code, F3dLossCode::HistoryStateHeld.kind());
    assert!(
        held.message.contains(&format!(
            "features {} store no history state",
            feature_id("move")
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
            .contains(&format!("features {} after them", feature_id("move"))),
        "{}",
        poses.message
    );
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
