// SPDX-License-Identifier: Apache-2.0
//! The bodies of a history head that store a null body key or no region.

use super::*;

fn null_body_keys(bytes: &mut [u8], null: impl Fn(usize) -> bool) {
    const NAME: &[u8] = b"\x0d\x04body\x0c";
    const KEY: usize = NAME.len() + size_of::<i64>() + 1;
    let records = bytes
        .windows(NAME.len())
        .enumerate()
        .filter(|(_, window)| *window == NAME)
        .map(|(at, _)| at + KEY)
        .collect::<Vec<_>>();
    assert!(records.len() > 1);
    for (_, key) in records.iter().enumerate().filter(|(at, _)| null(*at)) {
        bytes[*key..key + size_of::<i64>()].copy_from_slice(&(-1_i64).to_le_bytes());
    }
}

#[test]
fn a_body_without_a_key_beside_keyed_bodies_is_in_no_state() {
    let keyed = CHANGES.history_smbh();
    let (all, wanted) = head_bodies_and_states(&keyed);
    let mut bytes = keyed.clone();
    null_body_keys(&mut bytes, |at| at == 2);
    let (named, _) = head_bodies_and_states(&bytes);
    let working = all.difference(&named).cloned().collect::<BTreeSet<_>>();
    assert_eq!(working.len(), 1);
    for (bytes, null_keys, omitted) in [
        (&keyed, false, &BTreeSet::new()),
        (&bytes, false, &working),
        (&bytes, true, &BTreeSet::new()),
    ] {
        crate::test_support::with_decode_context(|ctx| {
            let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
            let mut states = Collected::default();
            let read = reader
                .read(
                    ctx,
                    &blob(bytes),
                    &HeadBodies {
                        prefix: "",
                        current: &BTreeSet::new(),
                        keys: &BTreeSet::new(),
                        ordinal_keys: false,
                        null_keys,
                        unnamed: true,
                        unconsumed: &BTreeSet::new(),
                    },
                    &wanted,
                    &mut states,
                )
                .expect("no ceiling")
                .expect("history read");
            assert_eq!(read.head_working, *omitted);
            let holds = states.0.iter().any(|(_, state)| {
                let state = state.as_ref().unwrap_or_else(|reason| panic!("{reason}"));
                let mut bodies = state.records.bodies.iter();
                bodies.any(|body| working.contains(&body.id))
            });
            assert_eq!(holds, omitted.is_empty());
        });
    }
}

#[test]
fn the_bodies_of_a_head_that_stores_no_key_stay_unnamed() {
    let keyed = CHANGES.history_smbh();
    let (all, _) = head_bodies_and_states(&keyed);
    let mut bytes = keyed;
    null_body_keys(&mut bytes, |_| true);
    assert_eq!(head_bodies_and_states(&bytes).0, all);
}

#[test]
fn a_body_that_stores_a_key_in_an_earlier_state_is_apart_from_the_working_bodies() {
    let keyed = crate::test_support::history_stream::one_body_update_smbh();
    let (all, _) = head_bodies_and_states(&keyed);
    for lost in [false, true] {
        let mut bytes = keyed.clone();
        null_body_keys(&mut bytes, |at| at == 0 || at == 2 && !lost);
        let read = crate::test_support::with_decode_context(|ctx| {
            let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
            let read = read_head(ctx, &bytes, &reader);
            read.expect("no ceiling").expect("history read")
        });
        let null = all.difference(&read.head_unnamed).cloned().collect();
        let (working, key_lost) = (read.head_working, read.head_key_lost);
        let (found, empty) = if lost {
            (key_lost, working)
        } else {
            (working, key_lost)
        };
        assert_eq!((found.len(), found), (1, null));
        assert!(empty.is_empty());
    }
}

#[test]
fn a_body_whose_faces_are_all_deleted_is_in_no_state() {
    use crate::test_support::tokens_fixture::{t_end, t_ident, t_long, t_ref};

    let mut bytes = crate::history::tests::budgets::geometry_history(true);
    let (filled, wanted) = head_bodies_and_states(&bytes);
    let mut empty = Vec::new();
    t_ident(&mut empty, "body");
    t_ref(&mut empty, -1);
    t_long(&mut empty, 2);
    for _ in 0..4 {
        t_ref(&mut empty, -1);
    }
    t_end(&mut empty);
    let mark = b"\x0d\x0bdelta_state";
    let history = bytes
        .windows(mark.len())
        .position(|window| window == mark)
        .expect("the history");
    bytes.splice(history..history, empty);
    assert_eq!(head_bodies_and_states(&bytes).0.len(), filled.len() + 1);
    crate::test_support::with_decode_context(|ctx| {
        let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
        let (_, states) = read_unnamed(ctx, &bytes, &wanted, &reader).expect("history read");
        let held = states
            .0
            .iter()
            .map(|(want, state)| {
                let state = state.as_ref().unwrap_or_else(|reason| panic!("{reason}"));
                let bodies = state.records.bodies.iter().map(|body| body.id.clone());
                (want.state, bodies.collect::<BTreeSet<_>>())
            })
            .collect::<Vec<_>>();
        assert_eq!(held, [(2, filled), (1, BTreeSet::new())]);
    });
}
