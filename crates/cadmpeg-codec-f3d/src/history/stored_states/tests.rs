// SPDX-License-Identifier: Apache-2.0
//! The slots whose revision the walk of a history does not fix, and the
//! budget of the stored states of one decode.

use std::collections::BTreeSet;

use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_core::decode::{DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::units::Tolerances;

use crate::history_records::{
    AsmBulletinBoard, AsmDeltaState, AsmEntityChange, AsmEntityChangeKind,
};

use super::{Ambiguous, Blob, HeadBodies, Read, StateReader, StateRecords, Want, MAX_STATE_WORK};

fn state(state_id: i64, changes: Vec<AsmEntityChangeKind>) -> AsmDeltaState {
    AsmDeltaState {
        id: format!("history:state#{state_id}"),
        parent: "history".into(),
        byte_offset: 0,
        state_id,
        version_flag: 1,
        state_flag: 0,
        previous_ref: None,
        next_ref: None,
        node_index: state_id,
        partner_ref: None,
        owner_ref: 0,
        bulletin_boards: vec![AsmBulletinBoard {
            id: format!("history:board#{state_id}").into(),
            parent: "history".into(),
            byte_offset: 0,
            owner_ref: 0,
            number: 0,
            changes: changes
                .into_iter()
                .map(|kind| AsmEntityChange {
                    id: String::new().into(),
                    parent: String::new().into(),
                    byte_offset: 0,
                    kind,
                })
                .collect(),
        }],
        records: Vec::new(),
        transition: None,
    }
}

#[test]
fn a_slot_that_a_later_board_updates_twice_stays_ambiguous_until_an_earlier_board_changes_it() {
    let mut ambiguous = Ambiguous::default();
    ambiguous.undo(&state(
        9,
        vec![
            AsmEntityChangeKind::Update { old: 1, new: 5 },
            AsmEntityChangeKind::Update { old: 2, new: 5 },
            AsmEntityChangeKind::Update { old: 3, new: 6 },
        ],
    ));
    assert_eq!(ambiguous.first(), Some((5, 9)));
    ambiguous.undo(&state(
        8,
        vec![AsmEntityChangeKind::Update { old: 4, new: 6 }],
    ));
    assert_eq!(ambiguous.first(), Some((5, 9)));
    ambiguous.undo(&state(7, vec![AsmEntityChangeKind::Insert { new: 5 }]));
    assert_eq!(ambiguous.first(), None);
}

#[test]
fn a_board_that_updates_each_slot_once_leaves_no_slot_ambiguous() {
    let mut ambiguous = Ambiguous::default();
    ambiguous.undo(&state(
        9,
        vec![
            AsmEntityChangeKind::Update { old: 1, new: 5 },
            AsmEntityChangeKind::Update { old: 3, new: 6 },
            AsmEntityChangeKind::Delete { old: 7 },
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
    }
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
            unnamed: false,
            unconsumed: &BTreeSet::new(),
        },
        &BTreeSet::new(),
        &mut Collected::default(),
        None,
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

/// The retained bytes that `work` charges under the desktop policy.
fn retained(work: impl FnOnce(&DecodeContext<'_>)) -> u64 {
    crate::test_support::with_decode_policy(&DecodePolicy::desktop(), |ctx| {
        let before = ctx.retained_bytes_available();
        work(ctx);
        before - ctx.retained_bytes_available()
    })
}

/// The read of the head of the history `bytes` under a retained-byte
/// allowance of `limit`, which leaves the decode unrefused.
fn read_within(bytes: &[u8], limit: u64) -> Result<Read, String> {
    let mut policy = DecodePolicy::desktop();
    policy.limits.max_retained_bytes = limit;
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
fn a_head_past_the_retained_allowance_left_is_not_read_and_the_decode_goes_on() {
    let bytes = crate::history::tests::budgets::geometry_history(true);
    let total = retained(|ctx| {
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
                    unnamed: false,
                    unconsumed: &BTreeSet::new(),
                },
                &BTreeSet::from([want.clone()]),
                &mut states,
                None,
            )
            .expect("no ceiling")
            .expect("history read");
        assert_eq!(read.head, head);
        assert!(matches!(states.0.as_slice(), [(found, Ok(_))] if *found == want));
    });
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
                        unnamed,
                        unconsumed: &BTreeSet::new(),
                    },
                    &BTreeSet::from([want.clone()]),
                    &mut states,
                    None,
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
                unnamed: true,
                unconsumed: &BTreeSet::new(),
            },
            wanted,
            &mut states,
            None,
        )
        .expect("no ceiling")
        .map(|read| (read, states))
}

#[test]
fn a_plain_head_want_that_is_not_read_leaves_an_earlier_state_readable() {
    let bytes = crate::history::tests::budgets::geometry_history(true);
    let earlier = retained(|ctx| {
        let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
        assert!(read_unnamed(ctx, &bytes, &plain_wants(&[1]), &reader).is_ok());
    });
    let both = retained(|ctx| {
        let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
        assert!(read_unnamed(ctx, &bytes, &plain_wants(&[1, 2]), &reader).is_ok());
    });
    assert!(both > earlier);
    let mut policy = DecodePolicy::desktop();
    policy.limits.max_retained_bytes = earlier;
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
                unnamed: false,
                unconsumed: &BTreeSet::new(),
            },
            wanted,
            &mut states,
            None,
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
                    unnamed: false,
                    unconsumed: &BTreeSet::new(),
                },
                &wanted,
                &mut sink,
                None,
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
                    unnamed: false,
                    unconsumed: &BTreeSet::new(),
                },
                &wanted,
                &mut states,
                None,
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
    let head = retained(|ctx| {
        read_states(ctx, &bytes, &current, &BTreeSet::new());
    });
    let all = retained(|ctx| {
        read_states(ctx, &bytes, &current, &wanted);
    });
    assert!(all > head);
    let mut policy = DecodePolicy::desktop();
    policy.limits.max_retained_bytes = head + (all - head) / 2;
    let states = crate::test_support::with_decode_policy(&policy, |ctx| {
        read_states(ctx, &bytes, &current, &wanted)
    });
    assert!(states.iter().any(|(_, records)| records.is_ok()));
    assert!(states.iter().any(|(_, records)| records.is_err()));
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
                            unnamed: false,
                            unconsumed: &BTreeSet::new(),
                        },
                        &wanted,
                        sink,
                        None,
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

/// The states `wanted` of the history `bytes` whose head bodies `current`
/// are current, read on `ctx` with what [`super::prefetch`] decodes on
/// `checkpoint`, and whether the prefetch decoded the head.
fn read_prefetched(
    ctx: &DecodeContext<'_>,
    checkpoint: &cadmpeg_core::decode::DecodeCheckpoint,
    bytes: &[u8],
    current: &BTreeSet<cadmpeg_ir::ids::BodyId>,
    wanted: &BTreeSet<Want>,
) -> (Result<Read, String>, Collected) {
    let blob = blob(bytes);
    let held = super::HeadBodies {
        prefix: "",
        current,
        keys: &BTreeSet::new(),
        unnamed: false,
        unconsumed: &BTreeSet::new(),
    };
    let prefetched = super::prefetch(checkpoint, &Tolerances::default(), &blob, &held)
        .expect("the history and its head decode ahead");
    assert!(prefetched.head.is_some());
    let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
    let mut states = Collected::default();
    let read = reader
        .read(ctx, &blob, &held, wanted, &mut states, Some(prefetched))
        .expect("no ceiling");
    (read, states)
}

#[test]
fn a_read_that_takes_its_prefetched_head_reads_and_charges_what_it_reads_without() {
    let bytes = CHANGES.history_smbh();
    let (current, wanted) = head_bodies_and_states(&bytes);
    let stated = |states: Vec<(Want, Result<StateRecords, String>)>| {
        states
            .into_iter()
            .map(|(want, records)| (want, records.map(StateRecords::stated)))
            .collect::<Vec<_>>()
    };
    let plain = crate::test_support::with_decode_context(|ctx| {
        let states = read_states(ctx, &bytes, &current, &wanted);
        (stated(states), ctx.usage())
    });
    let prefetched = crate::test_support::with_decode_context(|ctx| {
        let checkpoint = ctx.checkpoint();
        let (read, states) = read_prefetched(ctx, &checkpoint, &bytes, &current, &wanted);
        assert!(read.is_ok(), "{:?}", read.err());
        (stated(states.0), ctx.usage())
    });
    assert_eq!(plain.0.len(), CHANGES.states);
    assert_eq!(prefetched, plain);
}

#[test]
fn a_prefetched_head_that_no_longer_fits_is_decoded_again_and_refused_as_without() {
    let bytes = crate::history::tests::budgets::geometry_history(true);
    let total = retained(|ctx| {
        let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
        assert!(read_head(ctx, &bytes, &reader).expect("no ceiling").is_ok());
    });
    let mut policy = DecodePolicy::desktop();
    policy.limits.max_retained_bytes = total;
    // The prefetch decodes where the allowance holds the whole read, and
    // the read runs after a charge leaves one byte less.
    let read = |prefetch: bool| {
        crate::test_support::with_decode_policy(&policy, |ctx| {
            let checkpoint = ctx.checkpoint();
            ctx.retain_bytes(1, "test charge").expect("one byte fits");
            let read = if prefetch {
                read_prefetched(ctx, &checkpoint, &bytes, &BTreeSet::new(), &BTreeSet::new()).0
            } else {
                let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
                read_head(ctx, &bytes, &reader).expect("no ceiling")
            };
            assert_eq!(ctx.resource_refusal(), None);
            (read.map(|read| read.head), ctx.retained_bytes_available())
        })
    };
    let without = read(false);
    assert!(
        without
            .0
            .as_ref()
            .is_err_and(|reason| reason.ends_with("does not fit the decode's resource limits left")),
        "{without:?}"
    );
    assert_eq!(read(true), without);
}
