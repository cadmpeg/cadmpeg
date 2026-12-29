// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_f3d_native::records::bodies::{DesignBodyBinding, DesignBodyBindingWire};

const BULK: &str = "f3d:Design/BulkStream.dat";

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

#[test]
fn independent_states_are_emitted_after_another_history_step_fails() {
    let design = design(&["a", "b", "c", "d"], "d", Vec::new());
    let x = |at| points(vec![point("p", at)]);
    let y = |at| points(vec![point("q", at)]);
    let outcome = run_stopping(
        false,
        &DecodePolicy::default(),
        &design,
        vec![
            bound(1, 1, None),
            bound(0, 1, None),
            bound(1, 2, Some(1)),
            bound(0, 2, Some(1)),
        ],
        &[
            Stored {
                name: "BREP.x",
                states: &[1, 2],
            },
            Stored {
                name: "BREP.y",
                states: &[1, 2],
            },
        ],
        &[
            Ok(read(2, x(2.0), vec![(want(1, &[]), Err("boom".into()))])),
            Ok(read(2, y(2.0), vec![(want(1, &[]), Ok(records(y(1.0))))])),
        ],
        &[Consumed::default(), Consumed::default()],
        &no_fidelity(),
    );
    let emitted = outcome
        .evaluations
        .iter()
        .map(|item| item.of.clone())
        .collect::<Vec<_>>();
    assert!(
        emitted.contains(&after("c")) && emitted.contains(&after("a")),
        "expected independent history Y evaluations c and a to be emitted, got: {emitted:?}"
    );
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
