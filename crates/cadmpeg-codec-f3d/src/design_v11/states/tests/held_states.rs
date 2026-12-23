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
            "the states after features {} take the current occurrence poses",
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
