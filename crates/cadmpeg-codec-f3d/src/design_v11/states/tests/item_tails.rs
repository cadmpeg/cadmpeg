// SPDX-License-Identifier: Apache-2.0
//! The history states that the records of items without a parameter scope
//! give to the walk.

use super::super::{
    contest, item_states_assumed, resolve_items, unplaced_items, usable, without_unplaced,
    ItemTail, Refusal, Unused,
};
use super::*;

const TWO: [Stored; 2] = [
    Stored {
        name: "BREP.x",
        states: &[1, 2],
    },
    Stored {
        name: "BREP.y",
        states: &[2, 3],
    },
];

fn item(associated: bool) -> ItemTail {
    ItemTail { associated }
}

/// The tail of an item that stores `state` and the no-result flag.
fn tail(item: Option<ItemTail>, state: Option<i64>, no_result: bool) -> Tail<'static> {
    let mut tail = rolled_back(1, 1)[&(STREAM, 1)];
    tail.state = state;
    tail.item = item;
    if let Some(flags) = &mut tail.flags {
        flags.no_result = no_result;
    }
    tail
}

#[test]
fn an_item_record_gives_a_tail_where_its_state_can_be_placed() {
    let histories = histories(&TWO);
    let given = |tail: &Tail<'static>, role, refused: bool| {
        let refused = refused.then_some(Refusal::Order);
        usable(Some(tail), role, &histories, refused).is_ok()
    };
    let own = Some(item(false));
    for role in [Role::Geometry, Role::Assembly, Role::Existence] {
        assert!(given(&tail(own, Some(1), false), role, false));
        assert!(given(&tail(own, Some(2), false), role, false));
        assert!(!given(&tail(own, Some(2), false), role, true));
        assert!(!given(&tail(own, Some(1), true), role, false));
        assert!(!given(&tail(own, Some(7), false), role, false));
    }
    assert!(given(&tail(own, None, false), Role::Existence, false));
    assert!(given(&tail(own, None, false), Role::Derive, false));
    assert!(!given(&tail(own, None, false), Role::Assembly, false));
    assert!(!given(&tail(own, None, false), Role::Geometry, false));
    for (state, no_result) in [(None, false), (Some(1), true), (Some(7), false)] {
        assert!(given(&tail(None, state, no_result), Role::Geometry, true));
    }
    assert!(usable(None, Role::Existence, &histories, None).is_err());
    let why = |associated, state, no_result, refused| {
        let tail = tail(Some(item(associated)), Some(state), no_result);
        usable(Some(&tail), Role::Geometry, &histories, refused).err()
    };
    let unused = |state, associated, refusal| {
        Some(Some(Unused {
            state,
            associated,
            refusal,
        }))
    };
    assert_eq!(
        why(false, 1, true, None),
        unused(1, false, Refusal::NoResult)
    );
    assert_eq!(
        why(true, 7, false, None),
        unused(7, true, Refusal::Unstored)
    );
    assert_eq!(
        why(false, 2, false, Some(Refusal::Ambiguous)),
        unused(2, false, Refusal::Ambiguous)
    );
}

#[test]
fn a_state_of_an_item_record_that_the_walk_does_not_place_is_refused() {
    let design = design(&["a", "component"], "component", Vec::new());
    let (mut entries, _) = walk(&design, vec![Kind::Tailless, Kind::Tailless], &TWO);
    entries[1].kind = Kind::Ambiguous {
        state: 2,
        stored: vec![0, 1],
        previous: None,
        contested: None,
    };
    assert!(unplaced_items(&entries).is_empty());
    entries[1].item = Some(item(false));
    assert_eq!(
        unplaced_items(&entries),
        BTreeMap::from([(1, Refusal::Ambiguous)])
    );
    entries[1].kind = bound(1, 2, None);
    assert!(unplaced_items(&entries).is_empty());
}

#[test]
fn a_state_of_an_item_record_that_breaks_the_order_of_its_history_is_refused() {
    let design = design(&["a", "b", "c"], "c", Vec::new());
    let stored = [Stored {
        name: "BREP.x",
        states: &[1, 2, 3, 4, 5],
    }];
    for (kinds, items, refused) in [
        (
            [
                bound(0, 3, Some(2)),
                bound(0, 2, Some(1)),
                bound(0, 5, Some(4)),
            ],
            &[1][..],
            &[1][..],
        ),
        (
            [
                bound(0, 3, Some(2)),
                bound(0, 2, Some(1)),
                bound(0, 5, Some(4)),
            ],
            &[0, 1],
            &[0, 1],
        ),
        (
            [
                bound(0, 3, Some(2)),
                bound(0, 2, Some(1)),
                bound(0, 5, Some(4)),
            ],
            &[],
            &[],
        ),
        (
            [bound(0, 5, Some(4)), bound(0, 3, Some(2)), Kind::NoState],
            &[0],
            &[0],
        ),
        (
            [bound(0, 1, None), bound(0, 1, None), Kind::NoState],
            &[1],
            &[1],
        ),
        (
            [
                bound(0, 1, None),
                bound(0, 3, Some(1)),
                bound(0, 5, Some(4)),
            ],
            &[0, 1, 2],
            &[],
        ),
        // A stored state refuses each state above it of an earlier record.
        (
            [
                bound(0, 4, Some(3)),
                bound(0, 5, Some(4)),
                bound(0, 2, Some(1)),
            ],
            &[0, 1],
            &[0, 1],
        ),
        // A state that follows the states that are left stays.
        (
            [
                bound(0, 5, Some(4)),
                bound(0, 2, Some(1)),
                bound(0, 3, Some(2)),
            ],
            &[0, 1, 2],
            &[0, 1],
        ),
    ] {
        let (mut entries, _) = walk(&design, kinds.to_vec(), &stored);
        for &at in items {
            entries[at].item = Some(item(false));
        }
        let found = unplaced_items(&entries);
        assert!(found.values().all(|refusal| *refusal == Refusal::Order));
        let found = found.into_keys().collect::<Vec<_>>();
        assert_eq!(found, refused, "{items:?}");
    }
}

#[test]
fn the_entries_are_read_again_without_each_refused_state() {
    let design = design(&["a", "b", "c"], "c", Vec::new());
    let stored = [Stored {
        name: "BREP.x",
        states: &[1, 2, 3],
    }];
    let mut reads = Vec::new();
    let (entries, last) = without_unplaced(|refused| {
        reads.push(refused.clone());
        let kinds = [bound(0, 2, None), bound(0, 1, None), bound(0, 3, Some(2))]
            .into_iter()
            .enumerate()
            .map(|(at, kind)| {
                if refused.contains_key(&at) {
                    Kind::Tailless
                } else {
                    kind
                }
            })
            .collect();
        let (mut entries, _) = walk(&design, kinds, &stored);
        if !refused.contains_key(&1) {
            entries[1].item = Some(item(false));
        }
        Ok((entries, reads.len()))
    })
    .unwrap();
    assert_eq!(last, 2);
    assert_eq!(
        reads,
        [BTreeMap::new(), BTreeMap::from([(1, Refusal::Order)])]
    );
    assert_eq!(entries[0].kind, bound(0, 2, None));
    assert_eq!(entries[1].kind, Kind::Tailless);
}

#[test]
fn no_item_record_gives_a_state_where_the_second_reading_has_one_out_of_order() {
    let design = design(&["a", "b", "c"], "c", Vec::new());
    let stored = [Stored {
        name: "BREP.x",
        states: &[1, 2, 3, 4],
    }];
    let mut reads = Vec::new();
    let (entries, ()) = without_unplaced(|refused| {
        reads.push(refused.clone());
        // Without the state of `a`, the item `c` has another binding.
        let last = if refused.contains_key(&0) { 1 } else { 4 };
        let kinds = [
            bound(0, 3, None),
            bound(0, 2, None),
            bound(0, last, Some(last)),
        ]
        .into_iter()
        .enumerate()
        .map(|(at, kind)| {
            if refused.contains_key(&at) {
                Kind::Tailless
            } else {
                kind
            }
        })
        .collect();
        let (mut entries, _) = walk(&design, kinds, &stored);
        for at in [0, 2] {
            if !refused.contains_key(&at) {
                entries[at].item = Some(item(false));
            }
        }
        Ok((entries, ()))
    })
    .unwrap();
    assert_eq!(reads.len(), 3);
    assert_eq!(reads[1], BTreeMap::from([(0, Refusal::Order)]));
    assert_eq!(
        reads[2],
        BTreeMap::from([(0, Refusal::Order), (2, Refusal::Unsettled)])
    );
    assert_eq!(entries[1].kind, bound(0, 2, None));
}

#[test]
fn the_state_of_an_item_record_releases_no_binding_of_a_parameter_scope() {
    let design = design(&["a", "b"], "b", Vec::new());
    let histories = histories(&TWO);
    let kinds = vec![bound(0, 2, Some(1)), bound(0, 2, Some(1))];
    for (records, released) in [(&[][..], [true, true]), (&[1], [false, false])] {
        let (mut entries, _) = walk(&design, kinds.clone(), &TWO);
        for entry in &mut entries {
            entry.kind = bound(0, 2, Some(1));
        }
        for &at in records {
            entries[at].item = Some(item(true));
        }
        contest(&mut entries, &histories);
        let found = [0, 1].map(|at| matches!(entries[at].kind, Kind::Ambiguous { .. }));
        assert_eq!(found, released);
        let refused = unplaced_items(&entries).into_keys().collect::<Vec<_>>();
        assert_eq!(refused, records);
    }
}

#[test]
fn a_stored_state_that_the_walk_does_not_use_charges_a_loss() {
    let design = design(&["a", "b"], "b", Vec::new());
    let (mut entries, _) = walk(&design, vec![bound(0, 1, None), Kind::Tailless], &TWO[..1]);
    assert!(item_states_assumed(&design.scope.definition, &entries).is_empty());
    for (associated, refusal, text) in [
        (false, Refusal::NoResult, "flagged as no current result"),
        (false, Refusal::Unstored, "which no history stores"),
        (false, Refusal::Ambiguous, "which several histories store"),
        (false, Refusal::Order, "out of the order"),
        (true, Refusal::Unsettled, "is not settled"),
    ] {
        entries[1].unused = Some(Unused {
            state: 9,
            associated,
            refusal,
        });
        let [loss] = &item_states_assumed(&design.scope.definition, &entries)[..] else {
            panic!("one loss")
        };
        assert_eq!(loss.code, F3dLossCode::HistoryStateInferred.kind());
        assert!(
            loss.message.contains("gives the history state 9") && loss.message.contains("DR-4533"),
            "{loss:?}"
        );
        assert!(loss.message.contains(text), "{loss:?}");
        assert_eq!(loss.message.contains("the one scope"), associated);
    }
}

#[test]
fn an_assumed_state_of_an_item_record_charges_a_loss() {
    let design = design(&["a", "b"], "b", Vec::new());
    let messages = |associated, derives, moves| {
        let (mut entries, _) = walk(
            &design,
            vec![bound(0, 1, None), bound(0, 2, Some(1))],
            &TWO[..1],
        );
        entries[0].item = Some(item(associated));
        entries[0].derives = derives;
        entries[0].moves = moves;
        let losses = item_states_assumed(&design.scope.definition, &entries);
        assert!(losses
            .iter()
            .all(|loss| loss.code == F3dLossCode::HistoryStateInferred.kind()));
        losses
            .into_iter()
            .map(|loss| loss.message)
            .collect::<Vec<_>>()
    };
    assert!(messages(false, false, Moves::No).is_empty());
    assert!(messages(false, false, Moves::Holds).is_empty());
    assert!(messages(false, true, Moves::No).is_empty());
    let [owner] = <[String; 1]>::try_from(messages(true, false, Moves::No)).unwrap();
    assert!(
        owner.contains("the one scope with a history state"),
        "{owner}"
    );
    let [derive] = <[String; 1]>::try_from(messages(false, true, Moves::Holds)).unwrap();
    assert!(
        derive.contains("assumed to change no history") && derive.contains("DR-4533"),
        "{derive}"
    );
}

#[test]
fn a_derive_without_a_state_takes_the_one_gap_of_a_history_or_holds_it() {
    let design = design(&["a", "b"], "b", Vec::new());
    for (states, kind, moves, item_left) in [
        (&[1, 5, 7][..], bound(0, 7, Some(5)), Moves::Yes, false),
        (&[1, 5][..], Kind::NoState, Moves::Holds, true),
    ] {
        let stored = [Stored {
            name: "BREP.x",
            states,
        }];
        let histories = histories(&stored);
        let heads = [states.last().copied()];
        let (mut entries, _) = walk(
            &design,
            vec![bound(0, 5, Some(1)), bound(0, 5, Some(5))],
            &stored,
        );
        let derive = &mut entries[1];
        derive.kind = Kind::Tailless;
        derive.role = Role::Derive;
        derive.moves = Moves::Yes;
        derive.derives = true;
        derive.item = Some(item(false));
        let inferred = resolve_items(&mut entries, &heads, &histories);
        assert_eq!(entries[1].kind, kind);
        assert_eq!(entries[1].moves, moves);
        assert_eq!(entries[1].item.is_some(), item_left);
        assert_eq!(inferred.len(), usize::from(!item_left));
        assert!(inferred
            .iter()
            .all(|(_, why)| why.contains("a timeline item record that stores no state id")));
    }
}

#[test]
fn an_item_record_gives_a_derive_an_open_state_and_an_inert_item_none() {
    let mut design = design(&["a", "b"], "b", Vec::new());
    for (feature, kind) in design
        .ir
        .design
        .features
        .iter_mut()
        .zip(["ExternalDerived", "Ground"])
    {
        feature.definition.operation = FeatureOperation::Native {
            kind: cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("f3d"), kind)
                .unwrap(),
            marker: None,
            native_options: cadmpeg_ir::design::names::NativeOptions::new(),
            source_settings: cadmpeg_ir::design::names::NativeOptions::new(),
        };
    }
    let histories = histories(&TWO[..1]);
    let tails = Tails::from([
        ((STREAM, 10), tail(Some(item(false)), None, false)),
        ((STREAM, 11), tail(Some(item(true)), Some(2), false)),
    ]);
    let fidelity = no_fidelity();
    let pairs = std::collections::HashMap::new();
    let shared_ids = super::super::SharedDocumentIds::new(cadmpeg_ir::codec::Codec::native_token(
        &crate::F3dCodec,
    ));
    crate::test_support::with_decode_context(|ctx| {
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
            head_consumed: &mut std::collections::BTreeMap::new(),
        };
        let read = |position: usize| {
            let member = &design.scope.members[position];
            let entry = reader.entry(member, (position, None), &histories, None);
            let entry = entry.unwrap().unwrap();
            (entry.kind, entry.item, entry.stateless)
        };
        assert_eq!(read(0), (Kind::Tailless, Some(item(false)), false));
        assert_eq!(read(1), (Kind::NoState, None, true));
    });
}
