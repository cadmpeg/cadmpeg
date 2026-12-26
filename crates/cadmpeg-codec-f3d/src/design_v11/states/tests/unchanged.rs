// SPDX-License-Identifier: Apache-2.0
//! The items whose stored state ids prove that they change no history.

use super::super::unchanged::{Evidence, Proof};
use super::*;
use crate::design_v11::records::Records;
use crate::history::stored_states::UNNUMBERED_HEAD;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

/// What the proof reads beside the items.
struct Facts<'a> {
    tails: Tails<'a>,
    inferred: Vec<(usize, String)>,
    bodiless_starts: BTreeSet<String>,
    /// The items whose history no stored data names.
    unnamed: BTreeSet<u64>,
}

impl<'a> Facts<'a> {
    fn new(tails: Tails<'a>, inferred: Vec<(usize, String)>, stored: &[Stored]) -> Self {
        Self {
            tails,
            inferred,
            bodiless_starts: histories(stored)
                .iter()
                .filter_map(|history| Some(history.states.first_key_value()?.1.clone()))
                .collect(),
            unnamed: BTreeSet::new(),
        }
    }

    /// The scope tail of the item `at`.
    fn tail(&mut self, at: u64) -> &mut Tail<'a> {
        self.tails
            .get_mut(&(STREAM, 10 + at))
            .expect("a scope tail")
    }

    /// The held-state loss of `planned`.
    fn loss(
        &self,
        design: &Design,
        entries: &[Entry<'_>],
        planned: &[Planned],
        stored: &[Stored],
    ) -> Option<LossNote> {
        let settled = self
            .tails
            .iter()
            .filter(|((_, record), tail)| tail.history.is_some() && !self.unnamed.contains(record))
            .map(|(item, _)| *item)
            .collect();
        let evidence = Evidence {
            settled,
            bodiless_starts: self.bodiless_starts.iter().map(String::as_str).collect(),
        };
        let histories = histories(stored);
        let proof = Proof::new(
            entries,
            &histories,
            &self.inferred,
            (&self.tails, &evidence),
        );
        holding(&design.scope.definition, entries, planned, &proof)
    }
}

/// The native ids of the ASM histories `stored`.
fn history_ids(stored: &[Stored]) -> Vec<String> {
    stored
        .iter()
        .map(|stored| format!("f3d:{}:asm-history#0", stored.name))
        .collect()
}

/// The scope tails that store the states `kinds` of the items of `design`,
/// where the scope of a bound item names one of the histories `ids`.
fn tails<'d>(design: &'d Design, kinds: &[Kind], ids: &'d [String]) -> Tails<'d> {
    let members = design.scope.members.iter().zip(kinds);
    members
        .filter_map(|(member, kind)| {
            let Member::Feature(feature) = member else {
                panic!("a feature member");
            };
            let Kind::Bound {
                history,
                state,
                previous,
            } = kind
            else {
                return None;
            };
            let (stream, record) = &design.scope.items[feature];
            let tail = scope_tail(Some(*state), *previous, Some(ids[*history].as_str()));
            Some(((stream.as_str(), *record), tail))
        })
        .collect()
}

/// The scope tail of a scope with the current state id `state` and the
/// preceding one `previous`, whose stored data names the history `history`.
fn scope_tail(state: Option<i64>, previous: Option<i64>, history: Option<&str>) -> Tail<'_> {
    Tail {
        state,
        previous,
        flags: None,
        history,
        linked: &[],
    }
}

/// The held-state loss of the items `names` of kinds `kinds` over the
/// histories `stored`, whose first states hold no body, after `alter` changes
/// the facts beside the items.
fn held_after(
    names: &[&str],
    kinds: Vec<Kind>,
    stored: &[Stored],
    alter: impl FnOnce(&mut Facts<'_>),
) -> Option<LossNote> {
    let design = design(names, names[names.len() - 1], Vec::new());
    let ids = history_ids(stored);
    let tails = tails(&design, &kinds, &ids);
    let (entries, inferred) = walk(&design, kinds, stored);
    let mut facts = Facts::new(tails, inferred, stored);
    alter(&mut facts);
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
    facts.loss(&design, &entries, &planned, stored)
}

fn held(names: &[&str], kinds: Vec<Kind>, stored: &[Stored]) -> Option<LossNote> {
    held_after(names, kinds, stored, |_| {})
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
        let loss = held_after(&["a", "joint", "c"], kinds, ONE_TWO, |facts| {
            facts.tail(2).previous = stored;
        });
        assert!(loss.is_some(), "{stored:?}");
    }
}

#[test]
fn a_neighbour_whose_state_is_inferred_keeps_the_loss() {
    for neighbour in [0, 2] {
        let kinds = vec![bound(0, 1, None), Kind::NoState, bound(0, 2, Some(1))];
        let loss = held_after(&["a", "joint", "c"], kinds, ONE_TWO, |facts| {
            facts.inferred.push((neighbour, String::new()));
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
fn a_head_of_identity_zero_after_the_last_item_of_a_history_keeps_the_loss() {
    assert!(held_after_the_last_item_of(&[1, UNNUMBERED_HEAD]).is_some());
}

#[test]
fn a_held_item_before_the_first_item_of_a_history_takes_no_loss_at_its_start() {
    let kinds = vec![Kind::NoState, bound(0, 2, Some(1)), bound(0, 3, Some(2))];
    assert_eq!(held(&["joint", "a", "c"], kinds, ONE_TWO_THREE), None);
}

/// The state before the first item is derived from the stored states where
/// its scope tail stores none, so the item with no scope tail can have made it.
#[test]
fn a_first_item_that_stores_no_preceding_identity_keeps_the_loss() {
    let kinds = || vec![Kind::Tailless, Kind::NoState, bound(0, 2, Some(1))];
    let names = ["b", "joint", "c"];
    assert_eq!(held(&names, kinds(), ONE_TWO), None);
    for bodiless in [true, false] {
        let loss = held_after(&names, kinds(), ONE_TWO, |facts| {
            facts.tail(2).previous = None;
            facts.bodiless_starts.retain(|_| bodiless);
        });
        assert!(loss.is_some(), "{bodiless}");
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
            |facts| facts.tail(1).previous = stored,
        );
        assert!(loss.is_some(), "{stored:?}");
    }
}

#[test]
fn a_history_that_no_item_selects_keeps_the_loss() {
    for bodiless in [true, false] {
        let kinds = vec![bound(0, 1, None), Kind::NoState, bound(0, 2, Some(1))];
        let loss = held_after(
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
            |facts| facts.bodiless_starts.retain(|_| bodiless),
        );
        assert!(loss.is_some(), "{bodiless}");
    }
}

/// Whether the joint of the items `names`, of which "b" has two scopes and
/// stores no state of its own, takes the held-state loss. The scope 100
/// changes the first history from the state 1 to 2, and the scope 101 from 2
/// to 3; they store the preceding state ids `first` and `last`. `alter`
/// changes the facts beside the items.
fn held_beside_an_item_of_scopes(
    (names, kinds): (&[&str], Vec<Kind>),
    stored: &[Stored],
    (first, last): (Option<i64>, Option<i64>),
    alter: impl FnOnce(&mut Facts<'_>),
) -> bool {
    let design = design(names, names[names.len() - 1], Vec::new());
    let ids = history_ids(stored);
    let mut tails = tails(&design, &kinds, &ids);
    let scopes = [(100, 2, first), (101, 3, last)];
    for (record, state, previous) in scopes {
        let tail = scope_tail(Some(state), previous, Some(&ids[0]));
        tails.insert((STREAM, record), tail);
    }
    let (items, inferred) = walk(&design, kinds, stored);
    let linked = scopes.map(|(record, state, _)| (record, bound(0, state, Some(state - 1))));
    let mut entries = Vec::new();
    for (item, name) in items.into_iter().zip(names) {
        if *name == "b" {
            entries.extend(parts(item, linked.to_vec()));
        } else {
            entries.push(item);
        }
    }
    let joint = entries
        .iter()
        .position(|entry| entry.moves == Moves::Holds)
        .expect("the joint");
    let planned = [Planned {
        entry: joint,
        targets: Vec::new(),
    }];
    let mut facts = Facts::new(tails, inferred, stored);
    alter(&mut facts);
    facts.loss(&design, &entries, &planned, stored).is_some()
}

#[test]
fn a_held_item_before_an_item_of_scopes_reads_the_scope_of_the_lowest_state() {
    let held = |previous| {
        let kinds = vec![bound(0, 1, None), Kind::NoState, Kind::NoState];
        let items = (&["a", "joint", "b"][..], kinds);
        held_beside_an_item_of_scopes(items, ONE_TWO_THREE, previous, |_| {})
    };
    assert!(!held((Some(1), None)));
    assert!(held((None, Some(1))));
}

/// The scope 101 gives the state that the next item continues, and the item
/// after its scopes repeats it.
#[test]
fn a_held_item_after_an_item_of_scopes_reads_the_scope_of_the_highest_state() {
    let held = |alter: &dyn Fn(&mut Facts<'_>)| {
        let kinds = vec![Kind::NoState, Kind::NoState, bound(0, 4, Some(3))];
        let items = (&["b", "joint", "c"][..], kinds);
        let stored = [Stored {
            name: "BREP.x",
            states: &[1, 2, 3, 4],
        }];
        held_beside_an_item_of_scopes(items, &stored, (Some(1), Some(2)), alter)
    };
    let unsettled = |record: u64| {
        held(&|facts| {
            facts.unnamed.insert(record);
        })
    };
    assert!(!held(&|_| {}));
    assert!(!unsettled(100));
    assert!(unsettled(101));
}

/// The items "a" and "c" of one history and "b" and "d" of another around a
/// held item, after `alter` changes the facts beside them.
fn held_between_two_histories(alter: impl FnOnce(&mut Facts<'_>)) -> Option<LossNote> {
    held_after(
        &["a", "b", "joint", "c", "d"],
        vec![
            bound(0, 1, None),
            bound(1, 1, None),
            Kind::NoState,
            bound(0, 2, Some(1)),
            bound(1, 2, Some(1)),
        ],
        &[
            ONE_TWO[0],
            Stored {
                name: "BREP.y",
                states: &[1, 2],
            },
        ],
        alter,
    )
}

#[test]
fn a_neighbour_whose_history_no_stored_data_names_keeps_the_loss() {
    for neighbour in [0, 1, 3, 4] {
        assert_eq!(held_between_two_histories(|_| {}), None);
        let loss = held_between_two_histories(|facts| {
            facts.unnamed.insert(10 + neighbour);
        });
        assert!(loss.is_some(), "{neighbour}");
    }
}

/// The states of two histories can have one number, and the walk places an
/// item only among the histories that it reads.
#[test]
fn a_neighbour_whose_scope_names_another_history_keeps_the_loss() {
    for neighbour in [0, 1, 3, 4] {
        let loss = held_between_two_histories(|facts| {
            facts.tail(neighbour).history = Some("f3d:BREP.z:asm-history#0");
        });
        assert!(loss.is_some(), "{neighbour}");
    }
}

#[test]
fn a_first_state_that_is_not_known_to_hold_no_body_keeps_the_loss() {
    let held = |bodiless: &[i64]| {
        let kinds = vec![Kind::NoState, bound(0, 2, Some(1)), bound(0, 3, Some(2))];
        held_after(&["joint", "a", "c"], kinds, ONE_TWO_THREE, |facts| {
            let ids = bodiless.iter();
            facts.bodiless_starts = ids.map(|id| format!("f3d:asm:state#{id}")).collect();
        })
    };
    assert_eq!(held(&[1]), None);
    assert!(held(&[]).is_some());
    assert!(held(&[2]).is_some());
}

#[test]
fn a_held_item_that_follows_a_state_of_no_history_keeps_the_loss() {
    let held = |previous: Option<i64>| {
        held_after(
            &["a", "b", "joint", "c"],
            vec![
                bound(0, 1, None),
                bound(1, 7, None),
                Kind::NoState,
                bound(0, 2, Some(1)),
            ],
            &[
                ONE_TWO[0],
                Stored {
                    name: "BREP.y",
                    states: &[7],
                },
            ],
            |facts| {
                facts
                    .tails
                    .insert((STREAM, 12), scope_tail(None, previous, None));
            },
        )
    };
    for stored in [None, Some(1), Some(7)] {
        assert_eq!(held(stored), None, "{stored:?}");
    }
    assert!(held(Some(2)).is_some());
}

/// The tail of an item settles it only with the history that the stored data
/// of its scope names, and with a state that a scope stores in that history.
#[test]
fn the_stored_data_settles_an_item_by_the_history_and_the_state_of_a_scope() {
    let history = |name: &str, chain: [i64; 3]| {
        let id = format!("f3d:Breps.BlobParts/BREP.{name}:asm-history#0");
        let linked = |at: usize| {
            let older = at.checked_sub(1).map(|older| chain[older]);
            crate::test_support::history::linked_state(chain[at], older)
        };
        let states = (0..chain.len()).rev().map(linked).collect();
        crate::test_support::history::history(id, 0, None, false, states)
    };
    let scope = |record: u32, previous: i64, state: i64| {
        let id = format!("{STREAM}:design-parameter-scope#{record}");
        let mut scope =
            DesignParameterScope::try_empty(&id, DesignFeatureKind::Extrude, record).unwrap();
        scope
            .try_edit(|draft| {
                draft.previous_history_state_id = Some(previous);
                draft.history_state_id = Some(state);
                draft.layout_fixture_tail();
            })
            .unwrap();
        scope
    };
    let histories = vec![history("a", [1, 2, 3]), history("b", [1, 4, 5])];
    let [a, b] = [0, 1].map(|at: usize| histories[at].id.clone());
    let records = Records::from(F3dNative {
        design_parameter_scopes: vec![scope(10, 1, 2), scope(11, 2, 3), scope(12, 1, 4)],
        asm_histories: histories,
        ..F3dNative::default()
    });
    for (record, state, history, settled) in [
        (10, Some(2), Some(&a), true),
        // The state of the scope 11, which continues the scope 10.
        (10, Some(3), Some(&a), true),
        (10, Some(4), Some(&b), false),
        (12, Some(5), Some(&b), false),
        (10, None, Some(&a), false),
        (10, Some(2), None, false),
        (13, Some(2), Some(&a), false),
    ] {
        let tail = scope_tail(state, None, history.map(String::as_str));
        let tails = Tails::from([((STREAM, record), tail)]);
        let found = Evidence::new(&records, &tails).settled;
        assert_eq!(
            found.contains(&(STREAM, record)),
            settled,
            "{record} {state:?} {history:?}"
        );
    }
}
