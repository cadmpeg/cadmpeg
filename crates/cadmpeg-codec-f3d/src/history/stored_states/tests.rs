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
    assert!(wanted.len() >= 16);

    let run = |workers: usize, max_recursion_depth: u64| {
        let mut policy = DecodePolicy::default();
        policy.limits.max_recursion_depth = max_recursion_depth;
        crate::test_support::with_decode_policy(&policy, |ctx| {
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let blob = blob(&bytes);
            let header = cadmpeg_asm::asm_header::parse(blob.bytes).unwrap();
            let (states, cached) =
                super::super::decode_unbound(ctx, blob.bytes, blob.stream, blob.width)
                    .unwrap()
                    .unwrap();
            let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
            let decoder = super::StateDecoder {
                prefix: "",
                blob: &blob,
                header: &header.metadata,
                carriers: cadmpeg_asm::brep::carriers::StreamCarriers::new(&cached.subtypes),
                archive: &cached.archive,
                tolerances: &reader.tolerances,
                budget: &reader.work,
                table: std::cell::RefCell::default(),
                patch: std::cell::RefCell::default(),
                prior: std::cell::RefCell::default(),
                sequence: std::cell::Cell::new(0),
                last: std::cell::RefCell::default(),
                shadow: std::cell::Cell::new(None),
            };
            let held = HeadBodies {
                prefix: "",
                current: &current,
                keys: &BTreeSet::new(),
                unnamed: false,
                unconsumed: &BTreeSet::new(),
            };
            let _ = arena;
            let mut sink = Releasing::default();
            if workers > 1 {
                reader
                    .read_parallel(
                        ctx,
                        &super::ParallelInput {
                            states: &states,
                            active_count: cached.active_count,
                            archived_ids: &cached.archived_ids,
                            subtypes: &cached.subtypes,
                        },
                        (&decoder, &held, &wanted),
                        &mut sink,
                        workers,
                    )
                    .expect("no ceiling")
                    .expect("parallel read ok");
            } else {
                reader
                    .read(ctx, &blob, &held, &wanted, &mut sink)
                    .expect("no ceiling")
                    .expect("serial read ok");
            }
            let _ = decoder;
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
                       max_retained_bytes: u64,
                       max_recursion_depth: u64,
                       stop_after: Option<usize>|
     -> (Result<Steps, String>, usize, Option<String>) {
        let mut policy = DecodePolicy::default();
        policy.limits.max_retained_bytes = max_retained_bytes;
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
        default_policy.limits.max_retained_bytes,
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
                default_policy.limits.max_retained_bytes,
                default_policy.limits.max_recursion_depth,
                None,
            ),
            baseline
        );
        assert_eq!(
            run_stepper(
                workers,
                MAX_STATE_WORK,
                default_policy.limits.max_retained_bytes,
                default_policy.limits.max_recursion_depth,
                Some(12),
            ),
            run_stepper(
                1,
                MAX_STATE_WORK,
                default_policy.limits.max_retained_bytes,
                default_policy.limits.max_recursion_depth,
                Some(12),
            )
        );
        for budget in [spent, spent.saturating_sub(1), 0] {
            assert_eq!(
                run_stepper(
                    workers,
                    budget,
                    default_policy.limits.max_retained_bytes,
                    default_policy.limits.max_recursion_depth,
                    None,
                ),
                run_stepper(
                    1,
                    budget,
                    default_policy.limits.max_retained_bytes,
                    default_policy.limits.max_recursion_depth,
                    None,
                )
            );
        }
        assert_eq!(
            run_stepper(
                workers,
                MAX_STATE_WORK,
                default_policy.limits.max_retained_bytes,
                18,
                None,
            ),
            run_stepper(
                1,
                MAX_STATE_WORK,
                default_policy.limits.max_retained_bytes,
                18,
                None,
            )
        );
    }

    let retained_bytes = retained(|ctx| {
        let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
        let mut stepper = Stepper::new(targets.clone(), false, &current, &names, "");
        drop(reader.read_with_workers(
            ctx,
            &blob(&bytes),
            &HeadBodies {
                prefix: "",
                current: &current_bodies,
                keys: &BTreeSet::new(),
                unnamed: false,
                unconsumed: &BTreeSet::new(),
            },
            &wanted,
            &mut stepper,
            1,
        ));
    });
    for limit in [retained_bytes, retained_bytes.saturating_sub(1), 0] {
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

#[test]
fn wave_streaming_parallel_matches_serial_under_mid_wave_budget_and_duplicate_wants() {
    use crate::design_v11::states::steps::{Current, Stepper};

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

    let current_topology = cadmpeg_ir::document::Topology::default();
    let current = Current::new(&current_topology);
    let names = std::collections::HashSet::new();

    let run = |workers: usize, work_limit: usize| {
        let policy = DecodePolicy::default();
        crate::test_support::with_decode_policy(&policy, |ctx| {
            let reader = StateReader::new(Tolerances::default(), work_limit);
            let mut stepper = Stepper::new(targets.clone(), false, &current, &names, "");
            let held = HeadBodies {
                prefix: "",
                current: &current_bodies,
                keys: &BTreeSet::new(),
                unnamed: false,
                unconsumed: &BTreeSet::new(),
            };
            let result = reader
                .read_with_workers(ctx, &blob(&bytes), &held, &wanted, &mut stepper, workers)
                .unwrap();
            (
                result.map(|_| stepper.finish()),
                reader.work.consumed(),
                ctx.resource_refusal(),
            )
        })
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
