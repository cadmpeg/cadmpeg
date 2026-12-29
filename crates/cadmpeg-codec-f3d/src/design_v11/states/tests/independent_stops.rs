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
    let outcome = run(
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

fn run_two_history_sibling_failure(
    touch_failed_history: bool,
    deferred: bool,
) -> (Vec<super::super::Stop>, Vec<Evaluation>) {
    use super::super::memo::{DeferredScopeProjection, StoredWalk, StoredWalkSteps, WalkArena};
    use super::super::steps::{Change, Target};
    use super::super::FastSet;
    use cadmpeg_asm::history::MemoryLedger;
    use std::sync::Arc;

    let design = design(&["a", "b", "c", "d"], "d", Vec::new());
    let x = |at| points(vec![point("p", at)]);
    let y = |at| points(vec![point("q", at)]);
    let current = design
        .ir
        .resolved_current_state(&design.scope.definition, &design.scope.at)
        .expect("resolved current state");
    let current_view = ScopeCurrentView::from_resolved(&current);
    let histories = [
        History {
            blob: HistoryBlob {
                stream: "BREP.x",
                width: RefWidth::Eight,
                namespace: None,
                history_boundary: 0,
                source: BlobSource::Bytes(&[]),
            },
            name: "BREP.x",
            space: "f3d:brep:x:".to_owned(),
            states: BTreeMap::new(),
        },
        History {
            blob: HistoryBlob {
                stream: "BREP.y",
                width: RefWidth::Eight,
                namespace: None,
                history_boundary: 0,
                source: BlobSource::Bytes(&[]),
            },
            name: "BREP.y",
            space: "f3d:brep:y:".to_owned(),
            states: BTreeMap::new(),
        },
    ];
    let mut entries = design
        .scope
        .members
        .iter()
        .enumerate()
        .map(|(position, member)| {
            let Member::Feature(feature) = member else {
                panic!("a feature member");
            };
            let (stream, record) = &design.scope.items[feature];
            Entry {
                feature,
                stream,
                record: *record,
                position,
                stateless: false,
                moves: Moves::Yes,
                role: Role::Geometry,
                current: position == 3,
                deleted_in: None,
                open: None,
                kind: Kind::NoState,
                state_of: StateOf::Item,
                creates: false,
            }
        })
        .collect::<Vec<_>>();
    // Item 0 (entry 1): wants [Some(2), Some(2)]; history 0 steps 3->2, history 1 fails.
    // Item 1 (entry 0): wants [Some(1), Some(2)]; history 0 steps 2->1, history 1 is stopped.
    if touch_failed_history {
        entries[1].moves = Moves::Holds;
    } else {
        entries[1].kind = bound(0, 2, Some(1));
    }
    entries[0].kind = bound(0, 1, None);
    let planned = vec![
        Planned {
            entry: 1,
            targets: vec![Some(2), Some(2)],
        },
        Planned {
            entry: 0,
            targets: vec![Some(1), Some(2)],
        },
    ];
    let wants = vec![
        vec![Some(RankedWant::empty(2)), Some(RankedWant::empty(2))],
        vec![Some(RankedWant::empty(1)), Some(RankedWant::empty(2))],
    ];
    let heads = [Some(3), Some(3)];
    let links = [BTreeSet::new(), BTreeSet::new()];
    let held = [BTreeSet::new(), BTreeSet::new()];
    let owners = [None, None];
    let consumed = [Consumed::default(), Consumed::default()];
    let chain = Chain {
        entries: &entries,
        planned: &planned,
        wants: &wants,
        histories: &histories,
        heads: &heads,
        links: &links,
        held: &held,
        owners: &owners,
        consumed: &consumed,
        current: &current_view,
    };
    let make_walk = |head: i64, first_records: Topology, changes: Vec<Change>| Walk {
        read: Read {
            head,
            head_consumed: BTreeMap::new(),
            head_unnamed: BTreeSet::new(),
            head_working: BTreeSet::new(),
            head_key_lost: BTreeSet::new(),
            head_unread: None,
        },
        steps: super::super::steps::Steps {
            first: Target {
                bodies: Vec::new(),
                named: Arc::new(
                    first_records
                        .points
                        .iter()
                        .map(|p| Arc::from(p.id.as_str()))
                        .collect(),
                ),
                source: None,
            },
            changes,
            unnamed: false,
            stops_at: None,
            stops_chain: false,
        },
    };
    let step_delta = |records: Topology| {
        Box::new(StateDelta {
            records,
            ..StateDelta::default()
        })
    };
    let mut walks = vec![
        Ok(make_walk(
            3,
            x(3.0),
            vec![
                Change::Stepped(step_delta(x(2.0)), Target::default()),
                Change::Stepped(step_delta(x(1.0)), Target::default()),
            ],
        )),
        Ok(make_walk(3, y(3.0), vec![Change::Failed("boom".into())])),
    ];
    let policy = DecodePolicy::default();
    let fidelity = no_fidelity();
    let tails = Tails::new();
    let shared_ids = super::super::SharedDocumentIds::new(cadmpeg_ir::codec::Codec::native_token(
        &crate::F3dCodec,
    ));
    let mut losses = Vec::new();
    let mut stops_out = Vec::new();
    let mut out = Vec::new();
    crate::test_support::with_decode_policy(&policy, |ctx| {
        let mut reader = Reader {
            pose_gap: &mut None,
            workers: 1,
            projected_ends: 0,
            ctx,
            ir: &design.ir,
            fidelity: &fidelity,
            scope: &design.scope,
            tails: &tails,
            owned: &super::super::owned::Items::default(),
            unread: &mut BTreeMap::new(),
            pairs: &std::collections::HashMap::new(),
            bindings: &[],
            body_states: &BTreeSet::new(),
            evidence: crate::design_v11::states::unchanged::Evidence::default(),
            shared_ids: &shared_ids,
            digests: super::super::DigestCache::default(),
            losses: &mut losses,
            head_consumed: &mut BTreeMap::new(),
            inferred: &mut BTreeSet::new(),
        };
        let mut marks = Marks::new();
        let mut carried = Vec::new();
        if deferred {
            let ledger = MemoryLedger::unlimited();
            let mut arena = WalkArena::new();
            let walk_ids = walks
                .into_iter()
                .map(|walk| {
                    let trace = ctx.record_trace(|| ()).1;
                    arena
                        .insert(StoredWalk {
                            outcome: walk.map(StoredWalkSteps::from_walk),
                            state_work_used: 0,
                            rev_work_used: 0,
                            trace,
                            reservation: ledger.reserve_mandatory(0),
                        })
                        .expect("insert walk")
                })
                .collect::<Vec<_>>();
            let mut items = Vec::new();
            let mut stated_bodies = FastSet::default();
            let mut backend = super::super::DeferredEmit::new(
                &walk_ids,
                &arena,
                &chain,
                &mut items,
                &mut stated_bodies,
            );
            let (stops, _) = reader
                .emit_with(&chain, None, &mut marks, &mut carried, &mut backend)
                .expect("deferred emit_with");
            stops_out = stops;
            let projected = DeferredScopeProjection {
                items,
                stated_bodies,
                carried,
                projected_ends: 0,
                losses: Vec::new(),
                head_consumed: BTreeMap::new(),
                pose_gap: None,
                pairs: BTreeMap::new(),
                unbound: BTreeMap::new(),
                inferred: BTreeSet::new(),
            };
            let prepared = projected
                .materialize(&mut arena, &design.ir.geometry)
                .expect("materialize");
            out = prepared.evaluations;
        } else {
            let mut backend = super::super::EagerEmit::new(&mut walks, &chain, &mut out);
            let (stops, _) = reader
                .emit_with(&chain, None, &mut marks, &mut carried, &mut backend)
                .expect("eager emit_with");
            stops_out = stops;
        }
    });
    (stops_out, out)
}

#[test]
fn a_failed_history_does_not_shift_a_sibling_history_on_the_same_item() {
    for deferred in [false, true] {
        let (stops, out) = run_two_history_sibling_failure(true, deferred);
        assert_eq!(stops.len(), 1, "deferred={deferred}");
        assert!(stops[0].reason.contains("boom"), "deferred={deferred}");
        assert_eq!(
            out.iter().map(|e| e.of.clone()).collect::<Vec<_>>(),
            [after("a")],
            "deferred={deferred}"
        );
        assert_eq!(
            content(&out[0]).1.records.points,
            [point("p", 1.0)],
            "deferred={deferred}"
        );
    }
}

#[test]
fn a_failed_history_on_an_unrelated_item_does_not_shift_a_sibling_history() {
    for deferred in [false, true] {
        let (stops, out) = run_two_history_sibling_failure(false, deferred);
        assert_eq!(stops.len(), 1, "deferred={deferred}");
        assert!(stops[0].reason.contains("boom"), "deferred={deferred}");
        assert_eq!(
            out.iter().map(|e| e.of.clone()).collect::<Vec<_>>(),
            [after("b"), after("a")],
            "deferred={deferred}"
        );
        assert_eq!(
            content(&out[0]).1.records.points,
            [point("p", 2.0)],
            "deferred={deferred}"
        );
        assert_eq!(
            content(&out[1]).1.records.points,
            [point("p", 1.0)],
            "deferred={deferred}"
        );
    }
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
