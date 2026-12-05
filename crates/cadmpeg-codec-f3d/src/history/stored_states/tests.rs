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

use super::{Ambiguous, Blob, Budget, HeadBodies, Read, StateRecords, Want, MAX_STATE_WORK};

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
            id: format!("history:board#{state_id}"),
            parent: "history".into(),
            byte_offset: 0,
            owner_ref: 0,
            number: 0,
            changes: changes
                .into_iter()
                .map(|kind| AsmEntityChange {
                    id: String::new(),
                    parent: String::new(),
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
    budget: &Budget,
) -> Result<Result<Read, String>, CodecError> {
    super::read(
        ctx,
        &blob(bytes),
        &HeadBodies {
            current: &BTreeSet::new(),
            keys: &BTreeSet::new(),
            unnamed: false,
        },
        &BTreeSet::new(),
        &Tolerances::default(),
        budget,
        &mut Collected::default(),
    )
}

/// The wanted states that a read gives, in order.
#[derive(Default)]
struct Collected(Vec<(Want, Result<StateRecords, String>)>);

impl super::Sink for Collected {
    fn head(&mut self, _: cadmpeg_ir::document::Topology) {}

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
        let budget = Budget::new(MAX_STATE_WORK);
        let read = read_head(ctx, bytes, &budget).expect("no ceiling");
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
        let budget = Budget::new(MAX_STATE_WORK);
        assert!(read_head(ctx, &bytes, &budget).expect("no ceiling").is_ok());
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
        let budget = Budget::new(MAX_STATE_WORK);
        let mut states = Collected::default();
        let read = super::read(
            ctx,
            &blob,
            &HeadBodies {
                current: &BTreeSet::new(),
                keys: &BTreeSet::new(),
                unnamed: false,
            },
            &BTreeSet::from([want.clone()]),
            &Tolerances::default(),
            &budget,
            &mut states,
        )
        .expect("no ceiling")
        .expect("history read");
        assert_eq!(read.head, head);
        assert!(matches!(states.0.as_slice(), [(found, Ok(_))] if *found == want));
    });
}

#[test]
fn a_plain_want_of_the_head_state_is_read_only_where_the_states_keep_its_unnamed_bodies() {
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
            let budget = Budget::new(MAX_STATE_WORK);
            let mut states = Collected::default();
            let read = super::read(
                ctx,
                &blob,
                &HeadBodies {
                    current: &BTreeSet::new(),
                    keys: &BTreeSet::new(),
                    unnamed,
                },
                &BTreeSet::from([want.clone()]),
                &Tolerances::default(),
                &budget,
                &mut states,
            )
            .expect("no ceiling")
            .expect("history read");
            assert!(!read.head_unnamed.is_empty());
            assert_eq!(read.head_unread, None);
            if unnamed {
                let [(found, Ok(state))] = states.0.as_slice() else {
                    panic!("one read state");
                };
                assert_eq!(*found, want);
                assert!(read.head_unnamed.iter().all(|body| state
                    .records
                    .bodies
                    .iter()
                    .any(|kept| kept.id == *body)));
            } else {
                assert!(states.0.is_empty());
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
/// the unnamed bodies of its head, charged to `budget`, with the wanted
/// states it gives in order.
fn read_unnamed(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    wanted: &BTreeSet<Want>,
    budget: &Budget,
) -> Result<(Read, Collected), String> {
    let mut states = Collected::default();
    super::read(
        ctx,
        &blob(bytes),
        &HeadBodies {
            current: &BTreeSet::new(),
            keys: &BTreeSet::new(),
            unnamed: true,
        },
        wanted,
        &Tolerances::default(),
        budget,
        &mut states,
    )
    .expect("no ceiling")
    .map(|read| (read, states))
}

#[test]
fn a_plain_head_want_that_is_not_read_leaves_an_earlier_state_readable() {
    let bytes = crate::history::tests::budgets::geometry_history(true);
    let earlier = retained(|ctx| {
        let budget = Budget::new(MAX_STATE_WORK);
        assert!(read_unnamed(ctx, &bytes, &plain_wants(&[1]), &budget).is_ok());
    });
    let both = retained(|ctx| {
        let budget = Budget::new(MAX_STATE_WORK);
        assert!(read_unnamed(ctx, &bytes, &plain_wants(&[1, 2]), &budget).is_ok());
    });
    assert!(both > earlier);
    let mut policy = DecodePolicy::desktop();
    policy.limits.max_retained_bytes = earlier;
    crate::test_support::with_decode_policy(&policy, |ctx| {
        let budget = Budget::new(MAX_STATE_WORK);
        let (read, states) =
            read_unnamed(ctx, &bytes, &plain_wants(&[1, 2]), &budget).expect("history read");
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
        let budget = Budget::new(MAX_STATE_WORK);
        assert!(read_unnamed(ctx, &bytes, &plain_wants(&[1]), &budget).is_ok());
        spent = MAX_STATE_WORK - budget.0.remaining();
    });
    crate::test_support::with_decode_context(|ctx| {
        let budget = Budget::new(spent);
        let (_, states) =
            read_unnamed(ctx, &bytes, &plain_wants(&[1, 2]), &budget).expect("history read");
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
