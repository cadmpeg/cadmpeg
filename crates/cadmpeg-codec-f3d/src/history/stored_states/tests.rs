// SPDX-License-Identifier: Apache-2.0
//! The slots whose revision the walk of a history does not fix, and the
//! budget of the stored states of one decode.

use std::collections::BTreeSet;

use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_core::decode::{DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::units::Tolerances;

use cadmpeg_asm::history::{DeltaStateView, EntityChange};

use super::{Ambiguous, Blob, HeadBodies, Read, StateReader, StateRecords, Want, MAX_STATE_WORK};

fn state(state_id: i64, changes: Vec<EntityChange>) -> DeltaStateView<'static> {
    DeltaStateView {
        state_id,
        node_index: 1,
        previous_ref: None,
        next_ref: None,
        changes,
        records: Vec::new(),
    }
}

#[test]
fn a_slot_that_a_later_board_updates_twice_stays_ambiguous_until_an_earlier_board_changes_it() {
    let mut ambiguous = Ambiguous::default();
    ambiguous.undo(&state(
        9,
        vec![
            EntityChange::Update { old: 1, new: 5 },
            EntityChange::Update { old: 2, new: 5 },
            EntityChange::Update { old: 3, new: 6 },
        ],
    ));
    assert_eq!(ambiguous.first(), Some((5, 9)));
    ambiguous.undo(&state(8, vec![EntityChange::Update { old: 4, new: 6 }]));
    assert_eq!(ambiguous.first(), Some((5, 9)));
    ambiguous.undo(&state(7, vec![EntityChange::Insert { new: 5 }]));
    assert_eq!(ambiguous.first(), None);
}

#[test]
fn a_board_that_updates_each_slot_once_leaves_no_slot_ambiguous() {
    let mut ambiguous = Ambiguous::default();
    ambiguous.undo(&state(
        9,
        vec![
            EntityChange::Update { old: 1, new: 5 },
            EntityChange::Update { old: 3, new: 6 },
            EntityChange::Delete { old: 7 },
        ],
    ));
    assert_eq!(ambiguous.first(), None);
}

fn blob(bytes: &[u8]) -> Blob<'_> {
    Blob {
        bytes,
        stream: "history",
        width: RefWidth::Eight,
        namespace: None,
        history_boundary: 0,
    }
}

#[test]
fn a_head_keeps_the_geometry_of_a_state_whose_records_differ_from_it_in_attribute_pointers_alone() {
    use crate::test_support::history_stream::one_edge_update_smbh;

    let same = |bytes: &[u8], state| {
        crate::test_support::with_decode_policy(&DecodePolicy::desktop(), |ctx| {
            super::same_geometry_since(ctx, &blob(bytes), state).expect("no ceiling")
        })
    };
    let equal = one_edge_update_smbh(|_| {});
    let pointer = one_edge_update_smbh(|edge| edge.attribute = 0);
    let geometry = one_edge_update_smbh(|edge| edge.parameter_end = 0.5);
    assert!(same(&equal, 3));
    assert!(same(&pointer, 3));
    assert!(!same(&geometry, 3));
    assert!(same(&geometry, 4));
    // The model follows state 2 in no later change but the edge.
    assert!(same(&pointer, 2));
    assert!(!same(&pointer, 1), "the history stores no state 1");
    assert!(!same(b"no history", 3));
}

/// The read of the head of the history `bytes`, charged to `budget`.
fn read_head(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    reader: &StateReader,
) -> Result<Result<Read, String>, CodecError> {
    reader.read(
        ctx,
        &blob(bytes),
        &super::HeadBodies {
            prefix: "",
            current: &BTreeSet::new(),
            keys: &BTreeSet::new(),
            ordinal_keys: false,
            null_keys: false,
            unnamed: false,
            unconsumed: &BTreeSet::new(),
        },
        &BTreeSet::new(),
        &mut Collected::default(),
    )
}

/// The wanted states that a read gives, in order.
#[derive(Default)]
struct Collected(Vec<(Want, Result<StateRecords, String>)>);

impl super::Sink for Collected {
    fn head(&mut self, _: cadmpeg_ir::document::Topology, _: u64) {}

    fn state(&mut self, want: &Want, records: Result<StateRecords, String>) {
        self.0.push((want.clone(), records));
    }
}

/// The entities that `work` charges under the desktop policy.
fn entities(work: impl FnOnce(&DecodeContext<'_>)) -> u64 {
    crate::test_support::with_decode_policy(&DecodePolicy::desktop(), |ctx| {
        work(ctx);
        ctx.usage().entities
    })
}

/// The read of the head of the history `bytes` under an allowance of `limit`
/// entities, which leaves the decode unrefused.
fn read_within(bytes: &[u8], limit: u64) -> Result<Read, String> {
    let mut policy = DecodePolicy::desktop();
    policy.limits.max_entities = limit;
    crate::test_support::with_decode_policy(&policy, |ctx| {
        let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
        let read = read_head(ctx, bytes, &reader).expect("no ceiling");
        assert_eq!(ctx.resource_refusal(), None);
        read
    })
}

#[test]
fn a_task_past_the_decode_limits_gives_up_and_leaves_the_decode_unrefused() {
    crate::test_support::with_decode_policy(&DecodePolicy::desktop(), |ctx| {
        let left = ctx.retained_bytes_available();
        let over = super::task(ctx, "the history and its record archive", |ctx| {
            ctx.retain_bytes(left + 1, "test charge")?;
            Ok(Ok(()))
        })
        .expect("no error");
        assert_eq!(
            over.err().as_deref(),
            Some(
                "the history and its record archive does not fit the decode's resource limits left"
            )
        );
        assert_eq!(ctx.resource_refusal(), None);
        assert_eq!(ctx.retained_bytes_available(), left);
        let within = super::task(ctx, "its head", |ctx| {
            ctx.retain_bytes(left, "test charge")?;
            Ok(Ok(()))
        })
        .expect("no error");
        assert!(within.is_ok());
        assert_eq!(ctx.retained_bytes_available(), 0);
    });
}

#[test]
fn a_head_past_the_entity_allowance_left_is_not_read_and_the_decode_goes_on() {
    let bytes = crate::history::tests::budgets::geometry_history(true);
    let total = entities(|ctx| {
        let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
        assert!(read_head(ctx, &bytes, &reader).expect("no ceiling").is_ok());
    });
    assert!(total > 0);
    let short = read_within(&bytes, total - 1).err().unwrap_or_default();
    assert!(
        short.ends_with("does not fit the decode's resource limits left"),
        "{short}"
    );
    assert!(read_within(&bytes, total).is_ok());
}

#[test]
fn a_want_of_the_head_state_that_keeps_consumed_bodies_is_read() {
    let bytes = crate::history::tests::budgets::geometry_history(true);
    let blob = blob(&bytes);
    let head = *super::state_ids(&blob)
        .expect("state headers")
        .keys()
        .next_back()
        .expect("head state");
    let want = Want {
        state: head,
        consumed: BTreeSet::from([1]),
    };
    crate::test_support::with_decode_context(|ctx| {
        let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
        let mut states = Collected::default();
        let read = reader
            .read(
                ctx,
                &blob,
                &super::HeadBodies {
                    prefix: "",
                    current: &BTreeSet::new(),
                    keys: &BTreeSet::new(),
                    ordinal_keys: false,
                    null_keys: false,
                    unnamed: false,
                    unconsumed: &BTreeSet::new(),
                },
                &BTreeSet::from([want.clone()]),
                &mut states,
            )
            .expect("no ceiling")
            .expect("history read");
        assert_eq!(read.head, head);
        assert!(matches!(states.0.as_slice(), [(found, Ok(_))] if *found == want));
    });
}

#[test]
fn a_head_that_stores_the_identity_zero_is_above_the_states_before_it() {
    use crate::test_support::history_stream::{one_edge_update_smbh, unnumber_head};

    let numbered = one_edge_update_smbh(|edge| edge.parameter_end = 0.5);
    let mut bytes = numbered.clone();
    unnumber_head(&mut bytes);
    let states = |bytes: &[u8]| {
        super::state_ids(&blob(bytes))
            .expect("state headers")
            .into_keys()
            .collect::<Vec<_>>()
    };
    assert_eq!(states(&numbered), [2, 3, 4]);
    assert_eq!(states(&bytes), [2, 3, super::UNNUMBERED_HEAD]);
    let read = |bytes: &[u8]| {
        let want = Want {
            state: 3,
            consumed: BTreeSet::new(),
        };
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
                        null_keys: false,
                        unnamed: true,
                        unconsumed: &BTreeSet::new(),
                    },
                    &BTreeSet::from([want]),
                    &mut states,
                )
                .expect("no ceiling")
                .expect("history read");
            let [(_, Ok(records))] = states.0.as_slice() else {
                panic!("the state before the head: {:#?}", states.0);
            };
            (read.head, records.records.clone())
        })
    };
    let (head, before) = read(&bytes);
    assert_eq!(head, super::UNNUMBERED_HEAD);
    assert_eq!(super::stored_id(head), 0);
    let (numbered_head, numbered_before) = read(&numbered);
    assert_eq!(numbered_head, 4);
    assert!(!before.edges.is_empty());
    assert_eq!(before, numbered_before);
}

#[test]
fn a_plain_want_of_the_head_state_holds_its_unnamed_bodies_only_where_the_states_keep_them() {
    let bytes = crate::history::tests::budgets::geometry_history(true);
    let blob = blob(&bytes);
    let head = *super::state_ids(&blob)
        .expect("state headers")
        .keys()
        .next_back()
        .expect("head state");
    let want = Want {
        state: head,
        consumed: BTreeSet::new(),
    };
    for unnamed in [false, true] {
        crate::test_support::with_decode_context(|ctx| {
            let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
            let mut states = Collected::default();
            let read = reader
                .read(
                    ctx,
                    &blob,
                    &HeadBodies {
                        prefix: "",
                        current: &BTreeSet::new(),
                        keys: &BTreeSet::new(),
                        ordinal_keys: false,
                        null_keys: false,
                        unnamed,
                        unconsumed: &BTreeSet::new(),
                    },
                    &BTreeSet::from([want.clone()]),
                    &mut states,
                )
                .expect("no ceiling")
                .expect("history read");
            assert!(!read.head_unnamed.is_empty());
            assert_eq!(read.head_unread, None);
            let [(found, Ok(state))] = states.0.as_slice() else {
                panic!("one read state");
            };
            assert_eq!(*found, want);
            let held = |body: &cadmpeg_ir::ids::BodyId| {
                state.records.bodies.iter().any(|kept| kept.id == *body)
            };
            if unnamed {
                assert!(read.head_unnamed.iter().all(held));
            } else {
                assert!(!read.head_unnamed.iter().any(held));
            }
        });
    }
}

/// The wants of the states `states` that keep no consumed body.
fn plain_wants(states: &[i64]) -> BTreeSet<Want> {
    states
        .iter()
        .map(|state| Want {
            state: *state,
            consumed: BTreeSet::new(),
        })
        .collect()
}

/// The read of the wants `wanted` of the history `bytes`, whose states keep
/// the unnamed bodies of its head, by `reader`, with the wanted states it
/// gives in order.
fn read_unnamed(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    wanted: &BTreeSet<Want>,
    reader: &StateReader,
) -> Result<(Read, Collected), String> {
    let mut states = Collected::default();
    reader
        .read(
            ctx,
            &blob(bytes),
            &HeadBodies {
                prefix: "",
                current: &BTreeSet::new(),
                keys: &BTreeSet::new(),
                ordinal_keys: false,
                null_keys: false,
                unnamed: true,
                unconsumed: &BTreeSet::new(),
            },
            wanted,
            &mut states,
        )
        .expect("no ceiling")
        .map(|read| (read, states))
}

#[test]
fn a_plain_head_want_that_is_not_read_leaves_an_earlier_state_readable() {
    let bytes = crate::history::tests::budgets::geometry_history(true);
    let head = entities(|ctx| {
        let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
        assert!(read_unnamed(ctx, &bytes, &BTreeSet::new(), &reader).is_ok());
    });
    let mut policy = DecodePolicy::desktop();
    // The state before the head holds no entity.
    policy.limits.max_entities = head;
    crate::test_support::with_decode_policy(&policy, |ctx| {
        let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
        let (read, states) =
            read_unnamed(ctx, &bytes, &plain_wants(&[1, 2]), &reader).expect("history read");
        assert!(!read.head_unnamed.is_empty());
        let [(head, Err(reason)), (earlier, Ok(_))] = states.0.as_slice() else {
            panic!("an unread head want and a read earlier want");
        };
        assert_eq!([head.state, earlier.state], [2, 1]);
        assert!(
            reason.ends_with("does not fit the decode's resource limits left"),
            "{reason}"
        );
        assert_eq!(read.head_unread.as_ref(), Some(reason));
    });
}

#[test]
fn a_plain_head_want_takes_no_work_beyond_that_of_the_head() {
    let bytes = crate::history::tests::budgets::geometry_history(true);
    let mut spent = 0;
    crate::test_support::with_decode_context(|ctx| {
        let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
        assert!(read_unnamed(ctx, &bytes, &plain_wants(&[1]), &reader).is_ok());
        spent = MAX_STATE_WORK - reader.work.remaining();
    });
    crate::test_support::with_decode_context(|ctx| {
        let reader = StateReader::new(Tolerances::default(), spent);
        let (_, states) =
            read_unnamed(ctx, &bytes, &plain_wants(&[1, 2]), &reader).expect("history read");
        let [(head, Ok(_)), (earlier, Ok(_))] = states.0.as_slice() else {
            panic!(
                "two read wants: {:?}",
                states
                    .0
                    .iter()
                    .map(|(_, state)| state.as_ref().err())
                    .collect::<Vec<_>>()
            );
        };
        assert_eq!([head.state, earlier.state], [2, 1]);
    });
}

/// A history whose states insert bodies, update edges of earlier bodies, and
/// insert and delete a tool body.
const CHANGES: crate::test_support::history_stream::DesignScale =
    crate::test_support::history_stream::DesignScale {
        states: 6,
        bodies: 6,
        faces_per_body: 2,
        updates_per_state: 2,
    };

/// The bodies of the head of the history `bytes` and each of its states.
fn head_bodies_and_states(bytes: &[u8]) -> (BTreeSet<cadmpeg_ir::ids::BodyId>, BTreeSet<Want>) {
    let wanted = super::state_ids(&blob(bytes))
        .expect("state headers")
        .into_keys()
        .map(|state| Want {
            state,
            consumed: BTreeSet::new(),
        })
        .collect::<BTreeSet<_>>();
    let current = crate::test_support::with_decode_context(|ctx| {
        let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
        read_head(ctx, bytes, &reader)
            .expect("no ceiling")
            .expect("history read")
            .head_unnamed
    });
    assert!(!current.is_empty());
    (current, wanted)
}

/// Stores a null key on each body record of `bytes` that `null` selects by
/// its position among them.
fn null_body_keys(bytes: &mut [u8], null: impl Fn(usize) -> bool) {
    /// A body record's name, attribute reference, and key tag.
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
        // The third record is the revision of the first before the head.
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

/// The states `wanted` of the history `bytes` whose head bodies `current`
/// are current, read on `ctx`.
fn read_states(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    current: &BTreeSet<cadmpeg_ir::ids::BodyId>,
    wanted: &BTreeSet<Want>,
) -> Vec<(Want, Result<super::StateRecords, String>)> {
    let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
    let mut states = Collected::default();
    let read = reader
        .read(
            ctx,
            &blob(bytes),
            &super::HeadBodies {
                prefix: "",
                current,
                keys: &BTreeSet::new(),
                ordinal_keys: false,
                null_keys: false,
                unnamed: false,
                unconsumed: &BTreeSet::new(),
            },
            wanted,
            &mut states,
        )
        .expect("no ceiling");
    assert!(read.is_ok(), "{:?}", read.err());
    states.0
}

#[test]
fn each_stored_state_decodes_as_the_model_decode_does() {
    let bytes = CHANGES.history_smbh();
    let (current, wanted) = head_bodies_and_states(&bytes);
    let states =
        crate::test_support::with_decode_context(|ctx| read_states(ctx, &bytes, &current, &wanted));
    assert_eq!(states.len(), CHANGES.states);
    for (want, records) in &states {
        let records = records.as_ref().unwrap_or_else(|reason| panic!("{reason}"));
        assert!(
            !records.records.faces.is_empty(),
            "state {} has no faces",
            want.state
        );
    }
}

/// A sink that uses no state after the first `left` states it takes.
struct Taking {
    left: usize,
    taken: Vec<Want>,
}

impl super::Sink for Taking {
    fn head(&mut self, _: cadmpeg_ir::document::Topology, _: u64) {}

    fn state(&mut self, want: &Want, _: Result<StateRecords, String>) {
        self.taken.push(want.clone());
        self.left = self.left.saturating_sub(1);
    }

    fn done(&self) -> bool {
        self.left == 0
    }
}

#[test]
fn a_walk_decodes_no_state_after_its_sink_uses_no_more() {
    let bytes = CHANGES.history_smbh();
    let (current, wanted) = head_bodies_and_states(&bytes);
    let all =
        crate::test_support::with_decode_context(|ctx| read_states(ctx, &bytes, &current, &wanted));
    assert!(all.len() > 1);
    let mut sink = Taking {
        left: 1,
        taken: Vec::new(),
    };
    let read = crate::test_support::with_decode_context(|ctx| {
        StateReader::new(Tolerances::default(), MAX_STATE_WORK)
            .read(
                ctx,
                &blob(&bytes),
                &super::HeadBodies {
                    prefix: "",
                    current: &current,
                    keys: &BTreeSet::new(),
                    ordinal_keys: false,
                    null_keys: false,
                    unnamed: false,
                    unconsumed: &BTreeSet::new(),
                },
                &wanted,
                &mut sink,
            )
            .expect("no ceiling")
    });
    assert!(read.is_ok(), "{:?}", read.err());
    assert_eq!(sink.taken, [all[0].0.clone()]);
}

#[test]
fn each_stored_state_of_a_namespaced_blob_decodes_as_the_model_decode_does() {
    let bytes = CHANGES.history_smbh();
    let (current, wanted) = head_bodies_and_states(&bytes);
    let current = current
        .iter()
        .map(|body| crate::brep::Brep::qualified_body(crate::ids::ID_FORMAT, "source", body))
        .collect::<Result<BTreeSet<_>, _>>()
        .expect("qualified body ids");
    let states = crate::test_support::with_decode_context(|ctx| {
        let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
        let mut states = Collected::default();
        let read = reader
            .read(
                ctx,
                &Blob {
                    namespace: Some("source"),
                    ..blob(&bytes)
                },
                &super::HeadBodies {
                    prefix: "",
                    current: &current,
                    keys: &BTreeSet::new(),
                    ordinal_keys: false,
                    null_keys: false,
                    unnamed: false,
                    unconsumed: &BTreeSet::new(),
                },
                &wanted,
                &mut states,
            )
            .expect("no ceiling");
        assert!(read.is_ok(), "{:?}", read.err());
        states.0
    });
    assert_eq!(states.len(), CHANGES.states);
    for (want, records) in &states {
        let records = records.as_ref().unwrap_or_else(|reason| panic!("{reason}"));
        assert!(
            records
                .records
                .faces
                .iter()
                .all(|face| face.id.as_str().starts_with("f3d:brep/source/")),
            "state {} holds an unqualified face",
            want.state
        );
        assert!(records.dirty.is_some() || records.sequence == 1);
    }
}

#[test]
fn each_stored_state_that_does_not_fit_is_refused_as_the_model_decode_refuses_it() {
    let bytes = CHANGES.history_smbh();
    let (current, wanted) = head_bodies_and_states(&bytes);
    let head = entities(|ctx| {
        read_states(ctx, &bytes, &current, &BTreeSet::new());
    });
    let read_within = |limit| {
        let mut policy = DecodePolicy::desktop();
        policy.limits.max_entities = limit;
        crate::test_support::with_decode_policy(&policy, |ctx| {
            read_states(ctx, &bytes, &current, &wanted)
        })
    };
    let refused = read_within(head);
    assert_eq!(refused.len(), CHANGES.states);
    assert!(refused.iter().all(|(_, records)| records.is_err()));
    // The records of one state at a time need room, however many are read.
    let read = read_within(2 * head);
    assert_eq!(read.len(), CHANGES.states);
    assert!(read.iter().all(|(_, records)| records.is_ok()));
}

#[test]
fn the_decode_gets_back_the_charges_of_the_stored_states() {
    let bytes = CHANGES.history_smbh();
    let (current, wanted) = head_bodies_and_states(&bytes);
    let head = entities(|ctx| {
        read_states(ctx, &bytes, &current, &BTreeSet::new());
    });
    let all = entities(|ctx| {
        read_states(ctx, &bytes, &current, &wanted);
    });
    assert_eq!(all, head);
}

#[test]
fn the_states_kept_for_later_steps_fit_the_entity_limit_together() {
    use crate::design_v11::states::steps::{Change, Current, Stepper};

    let scale = crate::test_support::history_stream::DesignScale {
        states: 28,
        bodies: 28,
        faces_per_body: 2,
        updates_per_state: 2,
    };
    let bytes = scale.history_smbh();
    let (current_bodies, wanted) = head_bodies_and_states(&bytes);
    // Enough states for the parallel walk.
    assert!(wanted.len() >= 24);
    let head = entities(|ctx| {
        read_states(ctx, &bytes, &current_bodies, &BTreeSet::new());
    });
    let current_topology = cadmpeg_ir::document::Topology::default();
    let current = Current::new(&current_topology);
    let names = std::collections::HashSet::new();
    let in_walk_order: Vec<Option<Want>> = wanted.iter().rev().cloned().map(Some).collect();
    let mut against_walk_order = in_walk_order.clone();
    against_walk_order[1..].reverse();
    let mut one_state_again = in_walk_order.clone();
    one_state_again.push(in_walk_order[in_walk_order.len() / 2].clone());

    let steps = |targets: &[Option<Want>], workers: usize, limit: u64| {
        let mut policy = DecodePolicy::desktop();
        policy.limits.max_entities = limit;
        crate::test_support::with_decode_policy(&policy, |ctx| {
            let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
            let mut stepper = Stepper::new(targets.to_vec(), false, &current, &names, "");
            let held = HeadBodies {
                prefix: "",
                current: &current_bodies,
                keys: &BTreeSet::new(),
                ordinal_keys: false,
                null_keys: false,
                unnamed: false,
                unconsumed: &BTreeSet::new(),
            };
            let read = reader
                .read_with_workers(ctx, &blob(&bytes), &held, &wanted, &mut stepper, workers)
                .unwrap();
            assert!(read.is_ok());
            assert_eq!(ctx.resource_refusal(), None);
            assert_eq!(ctx.usage().entities, head);
            stepper.finish()
        })
    };
    let complete = |steps: &crate::design_v11::states::steps::Steps| {
        steps
            .changes
            .iter()
            .all(|change| !matches!(change, Change::Failed(_)))
    };

    // Room for the head and a few states of the size of the head.
    let few = 5 * head;
    let all = DecodePolicy::desktop().limits.max_entities;
    assert!(complete(&steps(&in_walk_order, 1, few)));
    assert!(!complete(&steps(&against_walk_order, 1, few)));
    assert!(complete(&steps(&against_walk_order, 1, all)));
    let limits = [2 * head, 5 * head / 2];
    for targets in [&in_walk_order, &against_walk_order, &one_state_again] {
        for limit in limits.into_iter().chain([few, all]) {
            let serial = steps(targets, 1, limit);
            for workers in [2, 8] {
                assert!(
                    steps(targets, workers, limit) == serial,
                    "{workers} workers with a limit of {limit} entities"
                );
            }
        }
    }
}

#[test]
fn a_stored_state_names_as_dirty_only_the_records_of_the_bodies_it_changes() {
    let bytes = CHANGES.history_smbh();
    let (current, wanted) = head_bodies_and_states(&bytes);
    let states =
        crate::test_support::with_decode_context(|ctx| read_states(ctx, &bytes, &current, &wanted));
    // Each state updates edges of earlier bodies or inserts or deletes a
    // tool body; the face rows of a body whose edges change stay equal.
    let narrowed = states
        .iter()
        .filter_map(|(_, records)| records.as_ref().ok())
        .filter(|records| {
            records
                .dirty
                .as_ref()
                .is_some_and(|dirty| dirty.arenas.faces.here.len() < records.records.faces.len())
        })
        .count();
    assert_eq!(narrowed, CHANGES.states);
}

/// The wanted states that a read gives, in order, where the sink releases
/// the records of each state it takes for the state read next.
#[derive(Default)]
struct Releasing {
    states: Vec<(Want, Result<StateRecords, String>)>,
    last: Option<StateRecords>,
    /// The number of states built from the records of the state before.
    built: usize,
}

impl super::Sink for Releasing {
    fn head(&mut self, _: cadmpeg_ir::document::Topology, _: u64) {}

    fn state(&mut self, want: &Want, records: Result<StateRecords, String>) {
        let copy = records
            .as_ref()
            .map_err(Clone::clone)
            .map(|records| StateRecords {
                records: records.records.clone(),
                projected_ends: records.projected_ends,
                unknowns: records.unknowns.clone(),
                notes: records.notes.clone(),
                helix_axes_assumed: records.helix_axes_assumed,
                sequence: records.sequence,
                dirty: None,
                prior: None,
            });
        if let Ok(mut records) = records {
            self.built += usize::from(records.prior.take().is_some());
            self.last = Some(records);
        }
        self.states.push((want.clone(), copy));
    }

    fn release(&mut self, _: &Want) -> Option<StateRecords> {
        self.last.take()
    }

    fn restore(&mut self, records: StateRecords) {
        self.last = Some(records);
    }
}

#[test]
fn each_stored_state_built_from_the_state_before_states_what_its_rows_state() {
    let bytes = CHANGES.history_smbh();
    let (current, wanted) = head_bodies_and_states(&bytes);
    for namespace in [None, Some("source")] {
        let current = current
            .iter()
            .map(|body| match namespace {
                Some(namespace) => {
                    crate::brep::Brep::qualified_body(crate::ids::ID_FORMAT, namespace, body)
                }
                None => Ok(body.clone()),
            })
            .collect::<Result<BTreeSet<_>, _>>()
            .expect("qualified body ids")
            .into_iter()
            .map(|body| {
                cadmpeg_ir::ids::BodyId::mint(super::prefixed("member/", body.as_str()))
                    .expect("prefixed body id")
            })
            .collect::<BTreeSet<_>>();
        let read = |sink: &mut dyn super::Sink| {
            crate::test_support::with_decode_context(|ctx| {
                let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
                reader
                    .read(
                        ctx,
                        &Blob {
                            namespace,
                            ..blob(&bytes)
                        },
                        &super::HeadBodies {
                            prefix: "member/",
                            current: &current,
                            keys: &BTreeSet::new(),
                            ordinal_keys: false,
                            null_keys: false,
                            unnamed: false,
                            unconsumed: &BTreeSet::new(),
                        },
                        &wanted,
                        sink,
                    )
                    .expect("no ceiling")
                    .map(drop)
            })
        };
        let mut built = Releasing::default();
        assert_eq!(read(&mut built), Ok(()));
        let mut decoded = Collected::default();
        assert_eq!(read(&mut decoded), Ok(()));
        assert!(built.built > 0);
        let stated = |states: Vec<(Want, Result<StateRecords, String>)>| {
            states
                .into_iter()
                .map(|(want, records)| (want, records.map(StateRecords::stated)))
                .collect::<Vec<_>>()
        };
        assert_eq!(stated(built.states), stated(decoded.0));
    }
}

#[test]
fn within_headroom_fast_path_matches_fallback_across_multiple_states() {
    let scale = crate::test_support::history_stream::DesignScale {
        states: 16,
        bodies: 16,
        faces_per_body: 2,
        updates_per_state: 2,
    };
    let bytes = scale.history_smbh();
    let (current, wanted) = head_bodies_and_states(&bytes);
    let stated = |states: Vec<(Want, Result<StateRecords, String>)>| {
        states
            .into_iter()
            .map(|(want, records)| (want, records.map(StateRecords::stated)))
            .collect::<Vec<_>>()
    };

    let run = |policy: &DecodePolicy| {
        crate::test_support::with_decode_policy(policy, |ctx| {
            let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
            let mut releasing = Releasing::default();
            reader
                .read(
                    ctx,
                    &blob(&bytes),
                    &HeadBodies {
                        prefix: "",
                        current: &current,
                        keys: &BTreeSet::new(),
                        ordinal_keys: false,
                        null_keys: false,
                        unnamed: false,
                        unconsumed: &BTreeSet::new(),
                    },
                    &wanted,
                    &mut releasing,
                )
                .expect("no ceiling")
                .expect("history read ok");
            stated(releasing.states)
        })
    };

    let unconstrained = run(&DecodePolicy::default());
    let mut fallback_policy = DecodePolicy::default();
    fallback_policy.limits.max_recursion_depth = 18;
    let constrained = run(&fallback_policy);
    assert_eq!(unconstrained, constrained);
}

#[test]
fn segment_parallel_stored_states_matches_serial_with_live_patch_and_fallback() {
    let scale = crate::test_support::history_stream::DesignScale {
        states: 36,
        bodies: 36,
        faces_per_body: 2,
        updates_per_state: 2,
    };
    let bytes = scale.history_smbh();
    let (current, wanted) = head_bodies_and_states(&bytes);
    // Enough states for the parallel walk.
    assert!(wanted.len() >= 24);

    let run = |workers: usize, max_recursion_depth: u64| {
        let mut policy = DecodePolicy::default();
        policy.limits.max_recursion_depth = max_recursion_depth;
        crate::test_support::with_decode_policy(&policy, |ctx| {
            let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
            let held = HeadBodies {
                prefix: "",
                current: &current,
                keys: &BTreeSet::new(),
                ordinal_keys: false,
                null_keys: false,
                unnamed: false,
                unconsumed: &BTreeSet::new(),
            };
            let mut sink = Releasing::default();
            reader
                .read_with_workers(ctx, &blob(&bytes), &held, &wanted, &mut sink, workers)
                .expect("no ceiling")
                .expect("history read");
            sink.states
                .into_iter()
                .map(|(want, records)| (want, records.map(StateRecords::stated)))
                .collect::<Vec<_>>()
        })
    };

    let serial = run(1, DecodePolicy::default().limits.max_recursion_depth);
    let parallel = run(4, DecodePolicy::default().limits.max_recursion_depth);
    let constrained = run(4, 18);
    assert_eq!(parallel, serial);
    assert_eq!(constrained, serial);
}

#[test]
fn streaming_parallel_matches_serial_above_24mib_and_reproduces_refusals() {
    use crate::design_v11::states::steps::{Current, Source, StepStop, Stepper, Steps};

    struct StopAt(usize);
    impl StepStop for StopAt {
        fn stops(&mut self, _: &cadmpeg_ir::design::evaluation::StateDelta, _: &Source) -> bool {
            if self.0 == 0 {
                return true;
            }
            self.0 -= 1;
            false
        }
    }

    let scale = crate::test_support::history_stream::DesignScale {
        states: 40,
        bodies: 40,
        faces_per_body: 2,
        updates_per_state: 2,
    };
    let bytes = scale.history_smbh();
    let (current_bodies, wanted) = head_bodies_and_states(&bytes);
    let wants_desc: Vec<Want> = wanted.iter().rev().cloned().collect();
    let mut targets: Vec<Option<Want>> = wants_desc.iter().cloned().map(Some).collect();
    if let Some(repeated) = wants_desc.get(3).cloned() {
        targets.push(Some(repeated));
    }

    let current_topology = cadmpeg_ir::document::Topology::default();
    let current = Current::new(&current_topology);
    let names = std::collections::HashSet::new();

    let run_stepper = |workers: usize,
                       work_limit: usize,
                       max_entities: u64,
                       max_recursion_depth: u64,
                       stop_after: Option<usize>|
     -> (Result<Steps, String>, usize, Option<String>) {
        let mut policy = DecodePolicy::default();
        policy.limits.max_entities = max_entities;
        policy.limits.max_recursion_depth = max_recursion_depth;
        crate::test_support::with_decode_policy(&policy, |ctx| {
            let reader = StateReader::new(Tolerances::default(), work_limit);
            let mut stepper = Stepper::new(targets.clone(), false, &current, &names, "");
            if let Some(limit) = stop_after {
                stepper.set_stop(Box::new(StopAt(limit)));
            }
            let read = reader
                .read_with_workers(
                    ctx,
                    &blob(&bytes),
                    &HeadBodies {
                        prefix: "",
                        current: &current_bodies,
                        keys: &BTreeSet::new(),
                        ordinal_keys: false,
                        null_keys: false,
                        unnamed: false,
                        unconsumed: &BTreeSet::new(),
                    },
                    &wanted,
                    &mut stepper,
                    workers,
                )
                .expect("no ceiling");
            let steps = read.map(|_| stepper.finish());
            let remaining = reader.work.remaining();
            let refusal = ctx.resource_refusal().map(|r| format!("{r:?}"));
            (steps, remaining, refusal)
        })
    };

    let default_policy = DecodePolicy::default();
    let baseline = run_stepper(
        1,
        MAX_STATE_WORK,
        default_policy.limits.max_entities,
        default_policy.limits.max_recursion_depth,
        None,
    );
    let spent = MAX_STATE_WORK - baseline.1;
    assert!(spent > 0);
    for workers in [2, 4, 8] {
        assert_eq!(
            run_stepper(
                workers,
                MAX_STATE_WORK,
                default_policy.limits.max_entities,
                default_policy.limits.max_recursion_depth,
                None,
            ),
            baseline
        );
        assert_eq!(
            run_stepper(
                workers,
                MAX_STATE_WORK,
                default_policy.limits.max_entities,
                default_policy.limits.max_recursion_depth,
                Some(12),
            ),
            run_stepper(
                1,
                MAX_STATE_WORK,
                default_policy.limits.max_entities,
                default_policy.limits.max_recursion_depth,
                Some(12),
            )
        );
        for budget in [spent, spent.saturating_sub(1), 0] {
            assert_eq!(
                run_stepper(
                    workers,
                    budget,
                    default_policy.limits.max_entities,
                    default_policy.limits.max_recursion_depth,
                    None,
                ),
                run_stepper(
                    1,
                    budget,
                    default_policy.limits.max_entities,
                    default_policy.limits.max_recursion_depth,
                    None,
                )
            );
        }
        assert_eq!(
            run_stepper(
                workers,
                MAX_STATE_WORK,
                default_policy.limits.max_entities,
                18,
                None,
            ),
            run_stepper(
                1,
                MAX_STATE_WORK,
                default_policy.limits.max_entities,
                18,
                None,
            )
        );
    }

    let charged = entities(|ctx| {
        let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
        let mut stepper = Stepper::new(targets.clone(), false, &current, &names, "");
        drop(reader.read_with_workers(
            ctx,
            &blob(&bytes),
            &HeadBodies {
                prefix: "",
                current: &current_bodies,
                keys: &BTreeSet::new(),
                ordinal_keys: false,
                null_keys: false,
                unnamed: false,
                unconsumed: &BTreeSet::new(),
            },
            &wanted,
            &mut stepper,
            1,
        ));
    });
    assert!(charged > 0);
    for limit in [2 * charged, charged + charged / 2, charged, charged - 1, 0] {
        let serial_refusal = run_stepper(
            1,
            MAX_STATE_WORK,
            limit,
            default_policy.limits.max_recursion_depth,
            None,
        );
        for workers in [2, 4, 8] {
            assert_eq!(
                run_stepper(
                    workers,
                    MAX_STATE_WORK,
                    limit,
                    default_policy.limits.max_recursion_depth,
                    None,
                ),
                serial_refusal
            );
        }
    }
}

/// One read of `targets` by `workers` workers under `work_limit`: the steps it
/// settles, the work it consumes and its refusal.
fn read_targets(
    bytes: &[u8],
    current_bodies: &BTreeSet<cadmpeg_ir::ids::BodyId>,
    wanted: &BTreeSet<Want>,
    targets: &[Option<Want>],
    workers: usize,
    work_limit: usize,
) -> (
    Result<crate::design_v11::states::steps::Steps, String>,
    usize,
    Option<cadmpeg_core::decode::ResourceLimit>,
) {
    use crate::design_v11::states::steps::{Current, Stepper};

    let current_topology = cadmpeg_ir::document::Topology::default();
    let current = Current::new(&current_topology);
    let names = std::collections::HashSet::new();
    crate::test_support::with_decode_policy(&DecodePolicy::default(), |ctx| {
        let reader = StateReader::new(Tolerances::default(), work_limit);
        let mut stepper = Stepper::new(targets.to_vec(), false, &current, &names, "");
        let held = HeadBodies {
            prefix: "",
            current: current_bodies,
            keys: &BTreeSet::new(),
            ordinal_keys: false,
            null_keys: false,
            unnamed: false,
            unconsumed: &BTreeSet::new(),
        };
        let result = reader
            .read_with_workers(ctx, &blob(bytes), &held, wanted, &mut stepper, workers)
            .unwrap();
        (
            result.map(|_| stepper.finish()),
            reader.work.consumed(),
            ctx.resource_refusal(),
        )
    })
}

#[test]
fn wave_streaming_parallel_matches_serial_under_mid_wave_budget_and_duplicate_wants() {
    let scale = crate::test_support::history_stream::DesignScale {
        states: 48,
        bodies: 48,
        faces_per_body: 2,
        updates_per_state: 2,
    };
    let bytes = scale.history_smbh();
    let (current_bodies, wanted) = head_bodies_and_states(&bytes);
    assert!(wanted.len() >= 18);

    // Repeat several wanted states and include both ascending/descending pairs to exercise
    // multi_use boundary materialization alongside interior O(delta) compaction.
    let mut targets: Vec<Option<Want>> = wanted.iter().rev().cloned().map(Some).collect();
    if let (Some(a), Some(b)) = (wanted.iter().nth(4), wanted.iter().nth(12)) {
        targets.push(Some(a.clone()));
        targets.push(Some(b.clone()));
        targets.push(Some(a.clone()));
    }

    let run = |workers: usize, work_limit: usize| {
        read_targets(
            &bytes,
            &current_bodies,
            &wanted,
            &targets,
            workers,
            work_limit,
        )
    };

    let serial_full = run(1, MAX_STATE_WORK);
    let full_consumed = serial_full.1;
    assert!(full_consumed > 0);
    for workers in [2, 4, 8] {
        assert_eq!(run(workers, MAX_STATE_WORK), serial_full);
    }

    // Tight budgets forcing mid-wave work exhaustion must remain identical across [1, 2, 4, 8].
    for budget in [full_consumed / 2, full_consumed / 3, 64] {
        let expected = run(1, budget);
        for workers in [2, 4, 8] {
            assert_eq!(run(workers, budget), expected);
        }
    }
}

#[test]
fn each_state_after_a_refused_head_state_gives_the_same_reason() {
    let scale = crate::test_support::history_stream::DesignScale {
        states: 36,
        bodies: 36,
        faces_per_body: 2,
        updates_per_state: 2,
    };
    let bytes = scale.history_smbh();
    let (current, wanted) = head_bodies_and_states(&bytes);
    // Enough states for the parallel walk.
    assert!(wanted.len() >= 24);
    let read = |wanted: &BTreeSet<Want>, workers: usize, work: usize| {
        crate::test_support::with_decode_context(|ctx| {
            let reader = StateReader::new(Tolerances::default(), work);
            let held = HeadBodies {
                prefix: "",
                current: &current,
                keys: &BTreeSet::new(),
                ordinal_keys: false,
                null_keys: false,
                unnamed: false,
                unconsumed: &BTreeSet::new(),
            };
            let mut sink = Collected::default();
            reader
                .read_with_workers(ctx, &blob(&bytes), &held, wanted, &mut sink, workers)
                .expect("no ceiling")
                .expect("history read");
            let reasons = sink
                .0
                .into_iter()
                .map(|(_, records)| records.err())
                .collect::<Vec<_>>();
            (reasons, reader.work.consumed())
        })
    };
    // Work for the table of the head, and none for the states.
    let (_, head) = read(&BTreeSet::new(), 1, MAX_STATE_WORK);
    for workers in [1, 4] {
        let (reasons, _) = read(&wanted, workers, head);
        assert_eq!(reasons.len(), wanted.len());
        assert_eq!(
            reasons[0].as_deref(),
            Some("the state work bound is reached")
        );
        for reason in &reasons[1..] {
            assert_eq!(
                reason.as_deref(),
                Some("a later state is not read (the state work bound is reached)")
            );
        }
    }
}

#[test]
fn a_step_past_walked_states_restates_an_equal_record_with_another_revision() {
    use crate::design_v11::states::steps::Change;

    // The head and the states before it hold equal edges in two revisions.
    let bytes =
        crate::test_support::history_stream::one_edge_update_after_idle_states_smbh(40, |_| {});
    let (current_bodies, wanted) = head_bodies_and_states(&bytes);
    // The steps go from the head to the oldest state, then to the others.
    let mut targets: Vec<Option<Want>> = wanted.iter().rev().cloned().map(Some).collect();
    targets[1..].rotate_right(1);
    let run = |workers: usize| {
        read_targets(
            &bytes,
            &current_bodies,
            &wanted,
            &targets,
            workers,
            MAX_STATE_WORK,
        )
    };
    let serial = run(1);
    let steps = serial.0.as_ref().expect("history read");
    assert_eq!(steps.changes.len(), targets.len() - 1);
    let Change::Stepped(delta, _) = &steps.changes[0] else {
        panic!("the step into the oldest state fails");
    };
    assert_eq!(delta.records.edges.len(), 1);
    assert!(delta.removed.is_empty());
    for workers in [2, 4, 8] {
        assert_eq!(run(workers), serial);
    }
}

#[test]
fn a_step_from_the_head_that_the_steps_go_back_to_restates_an_equal_record() {
    use crate::design_v11::states::steps::Change;

    // The head and the states before it hold equal edges in two revisions.
    let bytes =
        crate::test_support::history_stream::one_edge_update_after_idle_states_smbh(40, |_| {});
    let (current_bodies, mut wanted) = head_bodies_and_states(&bytes);
    let head = wanted.pop_last().expect("the head state");
    // The steps go from the head to the state before it, back to the head,
    // and then to the others.
    let mut targets = vec![Some(head.clone())];
    targets.extend(wanted.iter().rev().cloned().map(Some));
    targets.insert(2, Some(head));
    let run = |workers: usize| {
        read_targets(
            &bytes,
            &current_bodies,
            &wanted,
            &targets,
            workers,
            MAX_STATE_WORK,
        )
    };
    let serial = run(1);
    let steps = serial.0.as_ref().expect("history read");
    assert_eq!(steps.changes.len(), targets.len() - 1);
    for change in &steps.changes[..3] {
        let Change::Stepped(delta, _) = change else {
            panic!("a step from or into the head fails");
        };
        assert_eq!(delta.records.edges.len(), 1);
        assert!(delta.removed.is_empty());
    }
    for workers in [2, 4, 8] {
        assert_eq!(run(workers), serial);
    }
}

#[test]
fn a_timeline_that_returns_to_a_state_steps_alike_with_any_number_of_workers() {
    let scale = crate::test_support::history_stream::DesignScale {
        states: 40,
        bodies: 40,
        faces_per_body: 2,
        updates_per_state: 2,
    };
    let bytes = scale.history_smbh();
    let (current_bodies, wanted) = head_bodies_and_states(&bytes);
    // The states A, C, B, C for the stored order A, B, C.
    let mut targets: Vec<Option<Want>> = wanted.iter().rev().cloned().map(Some).collect();
    let again = targets[12].clone();
    targets.insert(11, again);
    let run = |workers: usize| {
        read_targets(
            &bytes,
            &current_bodies,
            &wanted,
            &targets,
            workers,
            MAX_STATE_WORK,
        )
    };
    let serial = run(1);
    let steps = serial.0.as_ref().expect("history read");
    assert_eq!(steps.changes.len(), targets.len() - 1);
    for workers in [2, 4, 8] {
        assert_eq!(run(workers), serial);
    }
}

#[test]
fn each_want_of_one_state_is_stepped_into_in_any_order_of_its_consumed_bodies() {
    use crate::design_v11::states::steps::Change;

    const KEYS: [u64; 3] = [3, 4, 5];
    let scale = crate::test_support::history_stream::DesignScale {
        states: 40,
        bodies: 40,
        faces_per_body: 2,
        updates_per_state: 2,
    };
    let bytes = scale.history_smbh();
    let keys = BTreeSet::from(KEYS);
    let read = |current: &BTreeSet<cadmpeg_ir::ids::BodyId>,
                wanted: &BTreeSet<Want>,
                sink: &mut dyn super::Sink,
                workers: usize| {
        crate::test_support::with_decode_policy(&DecodePolicy::default(), |ctx| {
            StateReader::new(Tolerances::default(), MAX_STATE_WORK)
                .read_with_workers(
                    ctx,
                    &blob(&bytes),
                    &HeadBodies {
                        prefix: "",
                        current,
                        keys: &keys,
                        ordinal_keys: true,
                        null_keys: true,
                        unnamed: false,
                        unconsumed: &BTreeSet::new(),
                    },
                    wanted,
                    sink,
                    workers,
                )
                .expect("no ceiling")
                .expect("history read")
        })
    };
    let head = read(
        &BTreeSet::new(),
        &BTreeSet::new(),
        &mut Collected::default(),
        1,
    );
    assert_eq!(head.head_consumed.len(), KEYS.len());
    let states = super::state_ids(&blob(&bytes))
        .expect("state headers")
        .into_keys()
        .rev()
        .collect::<Vec<_>>();
    // Each consumed body is older than this state.
    let shared = states[states.len() / 2];
    let current_topology = cadmpeg_ir::document::Topology::default();
    let current = crate::design_v11::states::steps::Current::new(&current_topology);
    let names = std::collections::HashSet::new();

    for order in [
        [3, 4, 5],
        [3, 5, 4],
        [4, 3, 5],
        [4, 5, 3],
        [5, 3, 4],
        [5, 4, 3],
    ] {
        let targets = states
            .iter()
            .flat_map(|&state| {
                let kept = match state.cmp(&shared) {
                    std::cmp::Ordering::Greater => 0..=0,
                    std::cmp::Ordering::Equal => 1..=KEYS.len(),
                    std::cmp::Ordering::Less => KEYS.len()..=KEYS.len(),
                };
                kept.map(move |kept| Want {
                    state,
                    consumed: order[..kept].iter().copied().collect(),
                })
            })
            .collect::<Vec<_>>();
        let wanted = targets.iter().skip(1).cloned().collect::<BTreeSet<_>>();
        let steps = |workers: usize| {
            let mut stepper = crate::design_v11::states::steps::Stepper::new(
                targets.iter().cloned().map(Some).collect(),
                false,
                &current,
                &names,
                "",
            );
            read(&head.head_unnamed, &wanted, &mut stepper, workers);
            stepper.finish()
        };
        let serial = steps(1);
        assert_eq!(serial.changes.len(), targets.len() - 1);
        let first = targets
            .iter()
            .position(|target| target.state == shared)
            .expect("the shared state");
        for (at, key) in order.iter().enumerate().skip(1) {
            let Change::Stepped(delta, _) = &serial.changes[first + at - 1] else {
                panic!("a step into the shared state fails");
            };
            assert!(delta.removed.is_empty());
            let added = delta.records.bodies.iter().map(|body| &body.id);
            assert!(added.eq([&head.head_consumed[key]]));
        }
        for workers in [2, 4, 8] {
            assert!(
                steps(workers) == serial,
                "{workers} workers, consumed bodies {order:?}"
            );
        }
    }
}

#[test]
fn read_with_workers_matches_serial_across_multi_segment_parallel_threshold() {
    let scale = crate::test_support::history_stream::DesignScale {
        states: 64,
        bodies: 64,
        faces_per_body: 2,
        updates_per_state: 2,
    };
    let bytes = scale.history_smbh();
    let (current_bodies, wanted) = head_bodies_and_states(&bytes);
    assert!(wanted.len() >= 24);
    let targets: Vec<Option<Want>> = wanted.iter().rev().cloned().map(Some).collect();
    let run = |workers: usize, work_limit: usize| {
        read_targets(
            &bytes,
            &current_bodies,
            &wanted,
            &targets,
            workers,
            work_limit,
        )
    };

    let serial = run(1, MAX_STATE_WORK);
    let full_consumed = serial.1;
    for workers in [2, 4, 8] {
        assert_eq!(run(workers, MAX_STATE_WORK), serial);
    }
    let tight = run(1, full_consumed / 2);
    for workers in [2, 4, 8] {
        assert_eq!(run(workers, full_consumed / 2), tight);
    }
}

#[test]
fn patch_incremental_admits_and_unique_match_full_on_procedural_churn() {
    use cadmpeg_asm::brep::units::{ArenaOrigins, Origins, TailSegment, NEW};
    use cadmpeg_asm::brep::AsmBrep;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{
        BodyId, CurveId, EdgeId, FaceId, ProceduralCurveId, ProceduralSurfaceId, RegionId, ShellId,
        SurfaceId,
    };
    use cadmpeg_ir::topology::{
        Body, BodyKind, Edge, EdgeCarrier, Face, FaceLoops, Region, Sense, Shell,
    };

    let make_brep = |items: &[(usize, bool)]| -> AsmBrep {
        let body_id = BodyId::mint("f3d:brep:body#1").unwrap();
        let region_id = RegionId::mint("f3d:brep:region#2").unwrap();
        let shell_id = ShellId::mint("f3d:brep:shell#3").unwrap();
        let mut wire_edges = Vec::new();
        let mut faces = Vec::new();
        let mut edges = Vec::new();
        let mut surfaces = Vec::new();
        let mut curves = Vec::new();
        let mut procedural_surfaces = Vec::new();
        let mut procedural_curves = Vec::new();

        for &(idx, alt_def) in items {
            let edge_id = EdgeId::mint(format!("f3d:brep:edge#{idx}")).unwrap();
            let curve_id = CurveId::mint(format!("f3d:brep:curve#{idx}")).unwrap();
            let proc_curve_id =
                ProceduralCurveId::mint(format!("f3d:brep:procedural_curve#{idx}")).unwrap();
            let face_id = FaceId::mint(format!("f3d:brep:face#{idx}")).unwrap();
            let surface_id = SurfaceId::mint(format!("f3d:brep:surface#{idx}")).unwrap();
            let proc_surface_id =
                ProceduralSurfaceId::mint(format!("f3d:brep:procedural_surface#{idx}")).unwrap();

            wire_edges.push(edge_id.clone());
            edges.push(Edge {
                id: edge_id,
                carrier: EdgeCarrier::Curve(curve_id.clone()),
                ends: None,
                tolerance: None,
            });
            curves.push(Curve {
                id: curve_id.clone(),
                geometry: CurveGeometry::Procedural {
                    construction: proc_curve_id.clone(),
                    cache: None,
                },
                parameter_range: None,
                source_object: None,
            });
            let c_def = if alt_def {
                ProceduralCurveDefinition::Unknown {
                    native_kind: Some("intcurve".to_owned()),
                    record: None,
                    cache: None,
                }
            } else {
                ProceduralCurveDefinition::Exact { cache: None }
            };
            procedural_curves.push((curve_id, ProceduralCurve::new(proc_curve_id, c_def)));

            faces.push(Face {
                id: face_id,
                shell: shell_id.clone(),
                surface: surface_id.clone(),
                sense: Sense::Forward,
                loops: FaceLoops::Unspecified { loops: Vec::new() },
                name: None,
                color: None,
                tolerance: None,
            });
            surfaces.push(Surface {
                id: surface_id.clone(),
                geometry: SurfaceGeometry::Procedural {
                    construction: proc_surface_id.clone(),
                    cache: None,
                },
                source_object: None,
            });
            let s_def = ProceduralSurfaceDefinition::Unknown {
                record: None,
                cache: None,
            };
            procedural_surfaces.push((
                surface_id,
                ProceduralSurface::new(proc_surface_id, s_def, None),
            ));
        }

        AsmBrep {
            bodies: vec![Body {
                id: body_id.clone(),
                kind: BodyKind::Solid,
                transform: None,
                name: None,
                color: None,
                visible: None,
                unstated: None,
            }],
            regions: vec![Region::new(
                region_id.clone(),
                body_id,
                vec![shell_id.clone()],
            )],
            shells: vec![Shell::with_members(
                shell_id,
                region_id,
                wire_edges,
                Vec::new(),
            )],
            faces,
            edges,
            surfaces,
            curves,
            procedural_surfaces,
            procedural_curves,
            ..AsmBrep::default()
        }
    };

    let full_origins = |asm: &AsmBrep| -> Origins {
        Origins {
            bodies: ArenaOrigins::Full(vec![NEW; asm.bodies.len()]),
            regions: ArenaOrigins::Full(vec![NEW; asm.regions.len()]),
            shells: ArenaOrigins::Full(vec![NEW; asm.shells.len()]),
            faces: ArenaOrigins::Full(vec![NEW; asm.faces.len()]),
            edges: ArenaOrigins::Full(vec![NEW; asm.edges.len()]),
            surfaces: ArenaOrigins::Full(vec![NEW; asm.surfaces.len()]),
            curves: ArenaOrigins::Full(vec![NEW; asm.curves.len()]),
            procedural_surfaces: ArenaOrigins::Full(vec![NEW; asm.procedural_surfaces.len()]),
            procedural_curves: ArenaOrigins::Full(vec![NEW; asm.procedural_curves.len()]),
            ..Origins::default()
        }
    };

    let prefix_origins = |old_count: usize, new_count: usize, prefix_len: usize| -> ArenaOrigins {
        let tail_len = new_count - prefix_len;
        let removed_tail = (prefix_len..old_count)
            .map(|i| u32::try_from(i).unwrap())
            .collect();
        let segments = if tail_len == 0 {
            Vec::new()
        } else {
            vec![TailSegment::Rows(vec![NEW; tail_len])]
        };
        ArenaOrigins::PrefixIdentity {
            prefix_len: u32::try_from(prefix_len).unwrap(),
            segments,
            removed_tail,
        }
    };

    crate::test_support::with_decode_context(|ctx| {
        let empty_subtypes = cadmpeg_asm::nurbs::toks::SubtypeTable::from_records(&[]);
        let header = cadmpeg_asm::kernel_header::KernelHeader {
            save_format_version: None,
            entity_count: None,
            flags: None,
            product_family: None,
            product_version: None,
            save_date: None,
            scale: None,
            linear: None,
            angular: None,
        };
        let archive = crate::history_records::archive::HistoricalRecordArchive::new();
        let budget = cadmpeg_core::decode::WorkBudget::new(MAX_STATE_WORK);
        let tolerances = Tolerances::default();
        let b = blob(&[]);
        let decoder = super::StateDecoder {
            prefix: "p/",
            blob: &b,
            header: &header,
            carriers: cadmpeg_asm::brep::carriers::StreamCarriers::new(&empty_subtypes),
            archive: &archive,
            tolerances: &tolerances,
            budget: &budget,
            table: std::cell::RefCell::default(),
            patch: std::cell::RefCell::default(),
            prior: std::cell::RefCell::default(),
            sequence: std::cell::Cell::new(0),
            unit_workers: 1,
            last: std::cell::RefCell::default(),
            shadow: std::cell::Cell::new(None),
        };
        let selected = [BodyId::mint("f3d:brep:body#1").unwrap()];
        let mut patch = super::patch::Patch::default();

        // Step 0: full decode with items 10, 20.
        let asm0 = make_brep(&[(10, false), (20, false)]);
        let orig0 = full_origins(&asm0);
        let p0 = patch
            .records(ctx, &decoder, &asm0, Some(&orig0), &selected, 0)
            .unwrap();
        let r0 = patch.commit(asm0, p0);
        assert_eq!(r0.records.procedural_curves.len(), 2);
        let before0 = r0.records.clone();

        // Step 1: add item 30 (prefix 2 on procedural_curves/surfaces/curves/surfaces).
        *decoder.prior.borrow_mut() = Some(r0);
        let asm1 = make_brep(&[(10, false), (20, false), (30, false)]);
        let orig1 = Origins {
            bodies: ArenaOrigins::Identity(1),
            regions: ArenaOrigins::Identity(1),
            shells: prefix_origins(1, 1, 0),
            faces: prefix_origins(2, 3, 2),
            edges: prefix_origins(2, 3, 2),
            surfaces: prefix_origins(2, 3, 2),
            curves: prefix_origins(2, 3, 2),
            procedural_surfaces: prefix_origins(2, 3, 2),
            procedural_curves: prefix_origins(2, 3, 2),
            ..Origins::default()
        };
        let p1 = patch
            .records(ctx, &decoder, &asm1, Some(&orig1), &selected, 1)
            .unwrap();
        let r1 = patch.commit(asm1, p1);
        assert_eq!(r1.records.procedural_curves.len(), 3);
        let dirty1 = r1.dirty.as_ref().expect("dirty1");
        super::patch::verify(dirty1, &before0, &r1.records);
        let before1 = r1.records.clone();

        // Step 2: replace item 20 and drop item 30 (eviction + replacement).
        *decoder.prior.borrow_mut() = Some(r1);
        let asm2 = make_brep(&[(10, false), (20, true)]);
        let orig2 = Origins {
            bodies: ArenaOrigins::Identity(1),
            regions: ArenaOrigins::Identity(1),
            shells: prefix_origins(1, 1, 0),
            faces: prefix_origins(3, 2, 1),
            edges: prefix_origins(3, 2, 1),
            surfaces: prefix_origins(3, 2, 1),
            curves: prefix_origins(3, 2, 1),
            procedural_surfaces: prefix_origins(3, 2, 1),
            procedural_curves: prefix_origins(3, 2, 1),
            ..Origins::default()
        };
        let p2 = patch
            .records(ctx, &decoder, &asm2, Some(&orig2), &selected, 2)
            .unwrap();
        let r2 = patch.commit(asm2, p2);
        assert_eq!(r2.records.procedural_curves.len(), 2);
        let dirty2 = r2.dirty.as_ref().expect("dirty2");
        super::patch::verify(dirty2, &before1, &r2.records);

        // Step 3: duplicate edge key (unique == false) triggers full fallback, then
        // Step 4 restores unique == true and re-enters incremental mode cleanly.
        *decoder.prior.borrow_mut() = Some(r2);
        let mut asm3 = make_brep(&[(10, false), (20, true)]);
        let dup_edge = asm3.edges[0].clone();
        asm3.edges.push(dup_edge);
        let orig3 = Origins {
            bodies: ArenaOrigins::Identity(1),
            regions: ArenaOrigins::Identity(1),
            shells: ArenaOrigins::Identity(1),
            faces: ArenaOrigins::Identity(2),
            edges: prefix_origins(2, 3, 2),
            surfaces: ArenaOrigins::Identity(2),
            curves: ArenaOrigins::Identity(2),
            procedural_surfaces: ArenaOrigins::Identity(2),
            procedural_curves: ArenaOrigins::Identity(2),
            ..Origins::default()
        };
        let p3 = patch
            .records(ctx, &decoder, &asm3, Some(&orig3), &selected, 3)
            .unwrap();
        let r3 = patch.commit(asm3, p3);
        assert!(
            r3.dirty.is_none(),
            "duplicate entity key must disable dirty mode"
        );

        // Step 4 restores unique == true (still decoded full because prior state was non-unique).
        *decoder.prior.borrow_mut() = Some(r3);
        let asm4 = make_brep(&[(10, false), (20, true), (40, false)]);
        let orig4 = Origins {
            bodies: ArenaOrigins::Identity(1),
            regions: ArenaOrigins::Identity(1),
            shells: prefix_origins(1, 1, 0),
            faces: prefix_origins(2, 3, 2),
            edges: prefix_origins(3, 3, 2),
            surfaces: prefix_origins(2, 3, 2),
            curves: prefix_origins(2, 3, 2),
            procedural_surfaces: prefix_origins(2, 3, 2),
            procedural_curves: prefix_origins(2, 3, 2),
            ..Origins::default()
        };
        let p4 = patch
            .records(ctx, &decoder, &asm4, Some(&orig4), &selected, 4)
            .unwrap();
        let r4 = patch.commit(asm4, p4);
        assert!(
            r4.dirty.is_none(),
            "first unique state after non-unique decodes full"
        );
        let before4 = r4.records.clone();

        // Step 5 re-enters incremental mode cleanly with dirty = Some.
        *decoder.prior.borrow_mut() = Some(r4);
        let asm5 = make_brep(&[(10, false), (20, true), (40, true)]);
        let orig5 = Origins {
            bodies: ArenaOrigins::Identity(1),
            regions: ArenaOrigins::Identity(1),
            shells: ArenaOrigins::Identity(1),
            faces: ArenaOrigins::Identity(3),
            edges: ArenaOrigins::Identity(3),
            surfaces: ArenaOrigins::Identity(3),
            curves: prefix_origins(3, 3, 2),
            procedural_surfaces: ArenaOrigins::Identity(3),
            procedural_curves: prefix_origins(3, 3, 2),
            ..Origins::default()
        };
        let p5 = patch
            .records(ctx, &decoder, &asm5, Some(&orig5), &selected, 5)
            .unwrap();
        let r5 = patch.commit(asm5, p5);
        let dirty5 = r5
            .dirty
            .as_ref()
            .expect("unique restored for incremental build");
        super::patch::verify(dirty5, &before4, &r5.records);
    });
}

#[test]
fn head_keys_select_by_ordinal_when_the_blob_reads_ordinals() {
    let body_keys =
        [(0, 1), (1, 5), (2, 9)].map(|(ordinal, key)| cadmpeg_asm::brep::records::BodyNativeKey {
            source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                crate::ids::ID_FORMAT,
            ),
            body: cadmpeg_ir::ids::BodyId::mint(format!("f3d:brep:entity#{ordinal}"))
                .expect("identity grammar"),
            record_index: ordinal,
            body_ordinal: ordinal,
            source_brep: None,
            asm_body_key: Some(key),
        });
    let keys = BTreeSet::from([1]);
    let selected = |ordinal_keys| {
        let held = HeadBodies {
            prefix: "",
            current: &BTreeSet::new(),
            keys: &keys,
            ordinal_keys,
            null_keys: false,
            unnamed: false,
            unconsumed: &BTreeSet::new(),
        };
        held.key_bodies(&body_keys)
            .expect("each key selects one body")
            .get(&1)
            .map(|body| body.as_str().to_owned())
    };
    assert_eq!(selected(false).as_deref(), Some("f3d:brep:entity#0"));
    assert_eq!(selected(true).as_deref(), Some("f3d:brep:entity#1"));
}
