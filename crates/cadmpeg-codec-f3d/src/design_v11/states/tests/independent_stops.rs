// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::records::bodies::{DesignBodyBinding, DesignBodyBindingWire};

const BULK: &str = "f3d:Design/BulkStream.dat";

/// A body-map pair of the blob `blob` with the entity suffix `suffix`, whose
/// history-only body the scopes `consumers` consume.
fn binding(at: u64, blob: &str, suffix: u64, consumers: &[u64]) -> DesignBodyBinding {
    DesignBodyBinding::try_from(DesignBodyBindingWire {
        component_owner: None,
        component_owner_unresolved: false,
        history_only: !consumers.is_empty(),
        selector_ordinal: false,
        consumers: consumers.to_vec(),
        id: format!("{BULK}:design-body-binding#{at}"),
        stream: "Design/BulkStream.dat".to_owned(),
        pair_count: 1,
        pair_ordinal: 0,
        asm_body_key: at,
        asm_body_key_offset: at,
        entity_suffix: suffix,
        entity_suffix_offset: at + 8,
        blob_name: blob.to_owned(),
        blob_name_offset: at + 20,
        body: None,
    })
    .expect("a body-map pair")
}

#[test]
fn reordered_items_stop_only_their_history_with_repeated_state_ids() {
    let design = design(&["a", "b", "c", "d", "e", "f"], "f", Vec::new());
    let stored = [
        Stored {
            name: "BREP.x",
            states: &[1, 2, 3, 4],
        },
        Stored {
            name: "BREP.y",
            states: &[1, 2, 3, 4],
        },
    ];
    let (entries, _) = walk(
        &design,
        vec![
            Kind::Ambiguous {
                state: 1,
                stored: vec![0, 1],
                previous: None,
                contested: None,
            },
            bound(0, 3, Some(2)),
            bound(1, 2, Some(1)),
            bound(0, 2, Some(1)),
            bound(1, 4, Some(2)),
            bound(0, 4, Some(2)),
        ],
        &stored,
    );
    assert_eq!(entries[0].kind, bound(1, 1, None));
    let plan = plan_of(&entries, &stored);
    assert_eq!(
        plan.planned
            .iter()
            .map(|item| item.entry)
            .collect::<Vec<_>>(),
        [4, 3, 2, 0]
    );
    assert_eq!(plan.planned.last().unwrap().targets, [None, Some(1)]);
    assert_eq!(plan.stop.unwrap().features, [feature_id("b")]);
}

#[test]
fn each_stopped_history_states_its_own_reason() {
    let design = design(&["a", "b", "c", "d"], "d", Vec::new());
    let stored = [
        Stored {
            name: "BREP.x",
            states: &[1, 2, 3, 4],
        },
        Stored {
            name: "BREP.y",
            states: &[1, 2, 3, 4],
        },
    ];
    let (entries, _) = walk(
        &design,
        vec![
            bound(1, 3, Some(2)),
            bound(0, 3, Some(2)),
            bound(1, 4, Some(2)),
            bound(0, 4, Some(2)),
        ],
        &stored,
    );
    let (plan, stopped) = super::super::plan_histories(
        &entries,
        &[Some(4), Some(4)],
        &["BREP.x", "BREP.y"],
        &[BTreeSet::new(), BTreeSet::new()],
    );
    assert_eq!(stopped.keys().copied().collect::<Vec<_>>(), [0, 1]);
    assert!(stopped[&0].contains(feature_id("b").as_str()));
    assert!(!stopped[&0].contains("BREP.y"));
    assert!(stopped[&1].contains(feature_id("a").as_str()));
    assert!(!stopped[&1].contains("BREP.x"));
    assert_eq!(
        plan.stop.unwrap().features,
        [feature_id("b"), feature_id("a")]
    );
}

#[test]
fn an_item_that_holds_every_history_has_no_state_where_one_stops() {
    let design = design(&["a", "b", "c", "d", "e"], "e", Vec::new());
    let stored = [
        Stored {
            name: "BREP.x",
            states: &[1, 2, 3, 4],
        },
        Stored {
            name: "BREP.y",
            states: &[1, 2, 3, 4],
        },
    ];
    let (mut entries, _) = walk(
        &design,
        vec![
            bound(0, 3, Some(2)),
            bound(1, 2, Some(1)),
            Kind::NoState,
            bound(0, 4, Some(2)),
            bound(1, 4, Some(2)),
        ],
        &stored,
    );
    entries[2].moves = Moves::Holds;
    let plan = plan_of(&entries, &stored);
    assert_eq!(
        plan.planned
            .iter()
            .map(|item| (item.entry, item.targets.clone()))
            .collect::<Vec<_>>(),
        [(3, vec![Some(4), Some(2)]), (1, vec![None, Some(2)])]
    );
    assert_eq!(
        plan.stop.unwrap().features,
        [feature_id("c"), feature_id("a")]
    );
}

#[test]
fn a_stopped_history_leaves_a_forward_gap_of_its_state_id_unplaced() {
    let design = design(&["a", "b", "c", "d", "e"], "e", Vec::new());
    let stored = [
        Stored {
            name: "BREP.x",
            states: &[1, 2, 3, 4],
        },
        Stored {
            name: "BREP.y",
            states: &[1, 2, 3, 4],
        },
    ];
    let ambiguous = Kind::Ambiguous {
        state: 1,
        stored: vec![0, 1],
        previous: None,
        contested: None,
    };
    let (entries, placed) = walk(
        &design,
        vec![
            ambiguous.clone(),
            bound(0, 3, Some(2)),
            bound(1, 3, Some(2)),
            bound(0, 2, Some(1)),
            bound(0, 4, Some(2)),
        ],
        &stored,
    );
    assert_eq!(entries[0].kind, ambiguous);
    assert!(placed.is_empty());
}

#[test]
fn independent_states_are_emitted_after_another_history_stops() {
    let design = design(&["a", "b", "c", "d", "e", "f"], "f", Vec::new());
    let x = |at| points(vec![point("p", at)]);
    let y = |at| points(vec![point("q", at)]);
    let outcome = run(
        &design,
        vec![
            bound(1, 1, None),
            bound(0, 3, Some(2)),
            bound(1, 2, Some(1)),
            bound(0, 2, Some(1)),
            bound(1, 4, Some(2)),
            bound(0, 4, Some(2)),
        ],
        &[
            Stored {
                name: "BREP.x",
                states: &[1, 2, 3, 4],
            },
            Stored {
                name: "BREP.y",
                states: &[1, 2, 3, 4],
            },
        ],
        &[
            Ok(read(4, x(4.0), vec![(want(2, &[]), Ok(records(x(2.0))))])),
            Ok(read(
                4,
                y(4.0),
                vec![
                    (want(2, &[]), Ok(records(y(2.0)))),
                    (want(1, &[]), Ok(records(y(1.0)))),
                ],
            )),
        ],
        &[Consumed::default(), Consumed::default()],
        &no_fidelity(),
    );
    assert_eq!(
        outcome
            .evaluations
            .iter()
            .map(|item| item.of.clone())
            .collect::<Vec<_>>(),
        [after("e"), after("d"), after("c"), after("a")]
    );
    assert_eq!(
        content(outcome.evaluations.last().unwrap())
            .1
            .records
            .points,
        [point("q", 1.0)]
    );
    for loss in &outcome.losses {
        if loss.code == F3dLossCode::HistoryStateUnread.kind() {
            assert!(!loss.message.contains(feature_id("a").as_str()));
            assert!(!loss.message.contains(feature_id("c").as_str()));
        }
    }
}

/// The walk reads no earlier state of the contradicted history, whose only
/// step leaves its head.
#[test]
fn a_history_that_stops_at_its_last_item_leaves_the_states_of_the_others() {
    let design = design(&["a", "b", "c", "d", "e"], "e", Vec::new());
    let y = |at| points(vec![point("q", at)]);
    let outcome = run(
        &design,
        vec![
            bound(1, 1, None),
            bound(0, 3, Some(2)),
            bound(1, 2, Some(1)),
            bound(1, 4, Some(2)),
            bound(0, 4, Some(2)),
        ],
        &[
            Stored {
                name: "BREP.x",
                states: &[1, 2, 3, 4],
            },
            Stored {
                name: "BREP.y",
                states: &[1, 2, 4],
            },
        ],
        &[
            Ok(read(4, points(vec![point("p", 4.0)]), Vec::new())),
            Ok(read(
                4,
                y(4.0),
                vec![
                    (want(2, &[]), Ok(records(y(2.0)))),
                    (want(1, &[]), Ok(records(y(1.0)))),
                ],
            )),
        ],
        &[Consumed::default(), Consumed::default()],
        &no_fidelity(),
    );
    let [d, c, a] = outcome.evaluations.as_slice() else {
        panic!("three evaluations: {:#?}", outcome.losses);
    };
    assert_eq!(
        [&d.of, &c.of, &a.of],
        [&after("d"), &after("c"), &after("a")]
    );
    assert_eq!(content(d).1.removed, [RecordRef::Point(point("p", 0.0).id)]);
    assert_eq!(content(c).1.records.points, [point("q", 2.0)]);
    assert_eq!(content(a).1.records.points, [point("q", 1.0)]);
    let unread = outcome
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::HistoryStateUnread.kind())
        .collect::<Vec<_>>();
    let [loss] = unread[..] else {
        panic!("one loss: {unread:#?}");
    };
    for (name, named) in [("a", false), ("b", true), ("c", false), ("d", false)] {
        assert_eq!(
            loss.message
                .contains(&format!("features {}", feature_id(name).as_str())),
            named,
            "{name}: {}",
            loss.message
        );
    }
}

#[test]
fn the_state_before_the_one_item_of_a_history_holds_none_of_its_records() {
    let design = design(&["a", "b", "c"], "c", Vec::new());
    let y = |at| points(vec![point("q", at)]);
    let outcome = run(
        &design,
        vec![bound(1, 1, None), bound(0, 1, None), bound(1, 2, Some(1))],
        &[
            Stored {
                name: "BREP.x",
                states: &[1],
            },
            Stored {
                name: "BREP.y",
                states: &[1, 2],
            },
        ],
        &[
            Ok(read(1, points(vec![point("p", 1.0)]), Vec::new())),
            Ok(read(2, y(2.0), vec![(want(1, &[]), Ok(records(y(1.0))))])),
        ],
        &[Consumed::default(), Consumed::default()],
        &no_fidelity(),
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    let [b, a] = outcome.evaluations.as_slice() else {
        panic!("two evaluations: {:#?}", outcome.evaluations);
    };
    assert_eq!([&b.of, &a.of], [&after("b"), &after("a")]);
    assert_eq!(content(b).1.records.points, [point("q", 1.0)]);
    assert!(content(a).1.records.points.is_empty());
    assert_eq!(content(a).1.removed, [RecordRef::Point(point("p", 0.0).id)]);
}

#[test]
fn a_history_that_shares_a_consumed_body_stops_with_the_contradicted_one() {
    let design = design(&["a", "b", "c", "d", "e"], "e", Vec::new());
    let stored = [
        Stored {
            name: "BREP.x",
            states: &[1, 2, 3, 4],
        },
        Stored {
            name: "BREP.y",
            states: &[1, 2, 3, 4],
        },
    ];
    let (mut entries, _) = walk(
        &design,
        vec![
            bound(0, 1, None),
            bound(1, 3, Some(2)),
            bound(0, 2, Some(1)),
            bound(1, 4, Some(2)),
            bound(0, 3, Some(2)),
        ],
        &stored,
    );
    for entry in &mut entries {
        entry.stream = BULK;
    }
    let names = ["BREP.x", "BREP.y"];
    // The item of record 11, whose state lies in the second history,
    // consumes a body of the first.
    // The linked scope 40 has no entry, and the item of record 11 holds it.
    let parts = std::collections::HashMap::from([((BULK, 40), 11)]);
    let links_of = |consumer: u64| {
        super::super::history_links(
            &[binding(100, "BREP.x", 1, &[consumer])],
            "",
            &names,
            &entries,
            &parts,
        )
    };
    assert_eq!(links_of(40), links_of(11));
    assert_eq!(links_of(41), [BTreeSet::new(), BTreeSet::new()]);
    let links = links_of(11);
    assert_eq!(links, [BTreeSet::from([1]), BTreeSet::from([0])]);
    let (plan, stopped) =
        super::super::plan_histories(&entries, &[Some(4), Some(4)], &names, &links);
    assert_eq!(stopped.keys().copied().collect::<Vec<_>>(), [0, 1]);
    assert!(stopped[&0].ends_with("BREP.x shares a body with that history"));
    assert_eq!(
        plan.planned
            .iter()
            .map(|item| (item.entry, item.targets.clone()))
            .collect::<Vec<_>>(),
        [(3, vec![Some(2), Some(4)])]
    );
    assert_eq!(
        plan.stop.unwrap().features,
        [feature_id("c"), feature_id("b"), feature_id("a")]
    );
}

#[test]
fn an_item_with_several_states_links_each_history_to_a_body_that_it_consumes() {
    let design = design(&["a", "b", "c"], "c", Vec::new());
    let stored = ["BREP.x", "BREP.y", "BREP.z", "BREP.w"].map(|name| Stored {
        name,
        states: &[1, 2, 3],
    });
    let part = |history| super::super::Part {
        history,
        state: 2,
        previous: Some(1),
    };
    let (mut entries, _) = walk(
        &design,
        vec![
            bound(0, 2, Some(1)),
            Kind::Owned {
                parts: vec![part(1), part(2)],
                open: None,
            },
            bound(3, 2, Some(1)),
        ],
        &stored,
    );
    for entry in &mut entries {
        entry.stream = BULK;
    }
    let links = super::super::history_links(
        &[binding(100, "BREP.x", 1, &[11])],
        "",
        &["BREP.x", "BREP.y", "BREP.z", "BREP.w"],
        &entries,
        &std::collections::HashMap::new(),
    );
    assert_eq!(
        links,
        [
            BTreeSet::from([1, 2]),
            BTreeSet::from([0]),
            BTreeSet::from([0]),
            BTreeSet::new()
        ]
    );
}

#[test]
fn an_entity_suffix_links_the_histories_whose_body_maps_hold_it() {
    let names = ["BREP.x", "BREP.y", "BREP.z", "BREP.w"];
    let links = super::super::history_links(
        &[
            binding(100, "BREP.x", 1, &[]),
            binding(200, "BREP.y", 1, &[]),
            binding(300, "BREP.y", 2, &[]),
            binding(400, "BREP.z", 2, &[]),
            binding(500, "BREP.w", 3, &[]),
        ],
        "",
        &names,
        &[],
        &std::collections::HashMap::new(),
    );
    assert_eq!(
        links,
        [
            BTreeSet::from([1]),
            BTreeSet::from([0, 2]),
            BTreeSet::from([1]),
            BTreeSet::new()
        ]
    );
}

#[test]
fn a_gap_does_not_name_a_feature_whose_evaluation_a_stop_removes() {
    let design = design(&["a", "b", "c", "d", "e", "f"], "f", Vec::new());
    let stored = [
        Stored {
            name: "BREP.x",
            states: &[1, 2, 3, 4, 5],
        },
        Stored {
            name: "BREP.y",
            states: &[1, 2, 3, 4],
        },
    ];
    let (mut entries, _) = walk(
        &design,
        vec![
            bound(1, 2, Some(1)),
            bound(0, 2, Some(1)),
            Kind::NoState,
            bound(0, 4, Some(3)),
            bound(1, 4, Some(1)),
            bound(0, 5, Some(4)),
        ],
        &stored,
    );
    entries[2].moves = Moves::Holds;
    let plan = plan_of(&entries, &stored);
    assert_eq!(
        plan.planned
            .iter()
            .map(|item| (item.entry, item.targets.clone()))
            .collect::<Vec<_>>(),
        [
            (4, vec![Some(4), Some(4)]),
            (3, vec![Some(4), None]),
            (1, vec![Some(2), None])
        ]
    );
    let [gap] = plan.gaps.as_slice() else {
        panic!("one gap: {:#?}", plan.gaps);
    };
    assert!(gap.features.is_empty(), "{:?}", gap.features);
}

#[test]
fn a_stopped_history_states_its_bodies_or_that_its_head_names_none() {
    let design = design(&["a", "b"], "b", Vec::new());
    let scope = &design.scope.definition;
    let bodies = BTreeSet::from([BodyId::mint("f3d:brep:entity#stopped").unwrap()]);
    let reason = "the states contradict";
    let loss = super::super::omitted_stop(scope, "BREP.x", &bodies, reason);
    assert_eq!(loss.code, F3dLossCode::HistoryStateBodyOmitted.kind());
    assert_eq!(
        loss.message,
        format!(
            "scope {scope}: the states after its timeline items omit the bodies f3d:brep:entity#stopped of the head of BREP.x: {reason}."
        )
    );
    let loss = super::super::omitted_stop(scope, "BREP.x", &BTreeSet::new(), reason);
    assert_eq!(loss.code, F3dLossCode::HistoryStateBodyOmitted.kind());
    assert_eq!(
        loss.message,
        format!(
            "scope {scope}: the states after its timeline items omit the states of BREP.x, whose head names no body: {reason}."
        )
    );
}
