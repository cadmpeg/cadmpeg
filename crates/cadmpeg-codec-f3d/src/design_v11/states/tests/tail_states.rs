use super::*;
use crate::history::stored_states::UNNUMBERED_HEAD;

#[test]
fn the_one_body_removal_that_stores_no_state_id_after_the_last_item_of_a_history_takes_its_head() {
    let design = design(&["a", "b", "remove"], "remove", Vec::new());
    let (entries, inferred) = walk_deleting(
        &design,
        vec![bound(0, 3, Some(2)), bound(1, 4, Some(3)), Kind::NoState],
        &[None, None, Some(1)],
        &[
            Stored {
                name: "BREP.x",
                states: &[2, 3, 4],
            },
            Stored {
                name: "BREP.y",
                states: &[3, 4, 5],
            },
        ],
    );
    assert_eq!(entries[2].kind, bound(1, 5, Some(4)));
    let [(2, why)] = inferred.as_slice() else {
        panic!("one placed state: {inferred:#?}");
    };
    assert!(
        why.contains("a scope tail that stores no state id") && why.contains("is the head"),
        "{why}"
    );
}

#[test]
fn a_body_removal_binds_only_to_the_history_of_its_deleted_bodies() {
    let design = design(&["a", "b", "remove"], "remove", Vec::new());
    let stored = [
        Stored {
            name: "BREP.x",
            states: &[2, 3, 4],
        },
        Stored {
            name: "BREP.y",
            states: &[3, 4, 5],
        },
    ];
    let kinds = || vec![bound(0, 3, Some(2)), bound(1, 4, Some(3)), Kind::NoState];
    let (entries, _) = walk_deleting(&design, kinds(), &[None, None, Some(0)], &stored);
    assert_eq!(entries[2].kind, bound(0, 4, Some(3)));
    let (entries, inferred) = walk_deleting(&design, kinds(), &[None, None, None], &stored);
    assert_eq!(entries[2].kind, Kind::NoState);
    assert!(inferred.is_empty());
}

#[test]
fn a_body_removal_with_no_history_above_its_last_item_stays_without_a_state() {
    let design = design(&["a", "remove"], "remove", Vec::new());
    let (entries, inferred) = walk(
        &design,
        vec![bound(0, 3, Some(2)), Kind::NoState],
        &[Stored {
            name: "BREP.x",
            states: &[2, 3],
        }],
    );
    assert_eq!(entries[1].kind, Kind::NoState);
    assert!(inferred.is_empty());
}

#[test]
fn two_body_removals_in_one_gap_keep_the_states_around_it() {
    let design = design(&["a", "remove1", "remove2"], "remove2", Vec::new());
    let (entries, inferred) = walk(
        &design,
        vec![bound(0, 3, Some(2)), Kind::NoState, Kind::NoState],
        &[Stored {
            name: "BREP.x",
            states: &[2, 3, 4, 5],
        }],
    );
    assert_eq!(entries[1].kind, Kind::NoState);
    assert_eq!(entries[2].kind, Kind::NoState);
    assert!(inferred.is_empty());
}

#[test]
fn a_history_head_above_the_last_item_of_the_timeline_that_equals_the_current_geometry_charges_no_tail(
) {
    let design = design(&["a", "b", "c", "d"], "d", Vec::new());
    let at = |x| points(vec![point("p", x)]);
    let outcome = run(
        &design,
        vec![
            bound(0, 3, Some(2)),
            bound(0, 4, Some(3)),
            bound(0, 5, Some(4)),
            bound(0, 6, Some(5)),
        ],
        &[Stored {
            name: "BREP.x",
            states: &[2, 3, 4, 5, 6, 7],
        }],
        &[Ok(read(
            7,
            at(7.0),
            vec![
                (want(6, &[]), Ok(records(at(6.0)))),
                (want(5, &[]), Ok(records(at(5.0)))),
                (want(4, &[]), Ok(records(at(4.0)))),
                (want(3, &[]), Ok(records(at(3.0)))),
            ],
        ))],
        &[Consumed::default()],
        &no_fidelity(),
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    let [c, ..] = outcome.evaluations.as_slice() else {
        panic!("evaluations: {:#?}", outcome.evaluations);
    };
    assert_eq!(c.of, after("c"));
}

#[test]
fn a_history_head_whose_read_fails_stops_the_walk_at_the_last_item() {
    let design = design(&["a", "b", "c", "d", "group"], "group", Vec::new());
    let outcome = run(
        &design,
        vec![
            bound(0, 3, Some(2)),
            bound(0, 4, Some(3)),
            bound(0, 5, Some(4)),
            bound(0, 6, Some(5)),
            Kind::NoState,
        ],
        &[Stored {
            name: "BREP.x",
            states: &[1, 2, 3, 4, 5, 6, 7],
        }],
        &[Err(
            "the records of its head differ from the current geometry".to_owned(),
        )],
        &[Consumed::default()],
        &no_fidelity(),
    );
    assert!(outcome.evaluations.is_empty(), "{:#?}", outcome.evaluations);
    assert!(
        outcome.losses.iter().any(|loss| {
            loss.code == F3dLossCode::HistoryStateUnread.kind()
                && loss.message.contains(&feature_id("d").to_string())
        }),
        "{:#?}",
        outcome.losses
    );
}

#[test]
fn an_unnumbered_head_is_evaluated_as_the_state_after_the_last_item() {
    let design = design(&["a", "b"], "b", Vec::new());
    let at = |x| points(vec![point("p", x)]);
    let outcome = run_unconsumed(
        &design,
        vec![bound(0, 3, Some(2)), bound(0, 4, Some(3))],
        &[Stored {
            name: "BREP.x",
            states: &[2, 3, 4, UNNUMBERED_HEAD],
        }],
        &[Ok(read(
            UNNUMBERED_HEAD,
            at(5.0),
            vec![(want(3, &[]), Ok(records(at(3.0))))],
        ))],
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    let [a] = evaluations_after(&outcome, ["a"]);
    assert_eq!(content(a).1.records.points, [point("p", 3.0)]);
}

#[test]
fn an_item_with_no_scope_tail_does_not_take_an_unnumbered_head() {
    let design = design(&["a", "holes"], "holes", Vec::new());
    let (entries, inferred) = walk(
        &design,
        vec![bound(0, 3, Some(2)), Kind::Tailless],
        &[Stored {
            name: "BREP.x",
            states: &[2, 3, UNNUMBERED_HEAD],
        }],
    );
    assert_eq!(entries[1].kind, Kind::Tailless);
    assert!(inferred.is_empty(), "{inferred:#?}");
}

#[test]
fn a_loss_names_an_unnumbered_head_by_its_stored_identity() {
    let design = design(&["a", "holes"], "holes", Vec::new());
    let stored = [Stored {
        name: "BREP.x",
        states: &[2, 3, UNNUMBERED_HEAD],
    }];
    let (entries, _) = walk(&design, vec![bound(0, 3, Some(2)), Kind::Tailless], &stored);
    let losses = tails_assumed(
        &design.scope.definition,
        &entries,
        &histories(&stored),
        |_| true,
        |_, _| Ok(false),
    )
    .expect("the tails");
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(loss.code, F3dLossCode::HistoryStateTailAssumed.kind());
    assert!(
        loss.message.contains("joins the states 0 of BREP.x"),
        "{}",
        loss.message
    );
}

#[test]
fn an_item_with_no_scope_tail_takes_the_last_state_before_an_unnumbered_head() {
    let design = design(&["a", "holes"], "holes", Vec::new());
    let (entries, inferred) = walk(
        &design,
        vec![bound(0, 3, Some(2)), Kind::Tailless],
        &[Stored {
            name: "BREP.x",
            states: &[2, 3, 4, UNNUMBERED_HEAD],
        }],
    );
    assert_eq!(entries[1].kind, bound(0, 4, Some(3)));
    let [(1, why)] = inferred.as_slice() else {
        panic!("one placed state: {inferred:#?}");
    };
    assert!(
        why.contains("its state is state 4") && !why.contains("its state is the head"),
        "{why}"
    );
}

#[test]
fn an_item_that_stores_the_identity_of_an_unnumbered_head_has_no_state() {
    let tail = Tail {
        state: Some(0),
        previous: Some(3),
        flags: None,
        history: None,
        linked: &[],
    };
    let reason = |states: &'static [i64]| {
        let stored = [Stored {
            name: "BREP.x",
            states,
        }];
        let Kind::Unresolved(reason) = bind(&histories(&stored), &tail, 0) else {
            panic!("a state for the identity 0");
        };
        reason
    };
    assert!(reason(&[2, 3, UNNUMBERED_HEAD]).contains("the identity of a history head"));
    assert_eq!(reason(&[2, 3]), "the file stores no state 0");
}
