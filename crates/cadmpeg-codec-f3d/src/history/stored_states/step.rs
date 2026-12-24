// SPDX-License-Identifier: Apache-2.0
//! What a walk of a history does at each state: the wants that it reads, the
//! read of one, and the reason that it reads no more.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_asm::history::{DeltaStateView, EntityChange};
use cadmpeg_asm::sab::Token;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::BodyId;

use super::{
    state_task, stored_id, task, wants_at, Ambiguous, Head, HeadBodies, Read, Sink, SlotVersions,
    StateDecoder, StateRecords, Want,
};

/// The head of a walked history, and the bodies of it that the read keeps.
pub(super) struct HeadState<'h> {
    pub(super) held: &'h HeadBodies<'h>,
    pub(super) id: i64,
    pub(super) found: Head,
    /// The working bodies of `found` that store a key in an earlier state.
    key_lost: BTreeSet<BodyId>,
}

/// A want of a state that the walk reads.
#[derive(Clone, Copy)]
pub(super) struct WantRead<'w> {
    pub(super) want: &'w Want,
    /// The want is the projection of the head. A failure to read it leaves
    /// the earlier states readable, and its table is charged with the head.
    pub(super) projection: bool,
}

impl HeadState<'_> {
    /// The wants of `state` that the walk reads. The projection of a head
    /// whose records omit no body of it is not read.
    pub(super) fn wants<'w>(
        &self,
        wanted: &'w BTreeSet<Want>,
        state: i64,
    ) -> impl Iterator<Item = WantRead<'w>> {
        let at_head = self.held.projected() && state == self.id;
        let omits = self.held.unnamed && !self.found.unnamed.is_empty()
            || self
                .held
                .unconsumed
                .iter()
                .any(|key| self.found.consumed.contains_key(key));
        wants_at(wanted, state)
            .map(move |want| WantRead {
                want,
                projection: at_head && want.consumed.is_empty(),
            })
            .filter(move |read| omits || !read.projection)
    }

    /// What the walk read of the head.
    pub(super) fn into_read(self, refusals: Refusals) -> Read {
        let key_lost = self.key_lost;
        let mut working = self.found.working;
        working.retain(|body, _| !key_lost.contains(body));
        Read {
            head: self.id,
            head_consumed: self.found.consumed,
            head_unnamed: self.found.unnamed,
            head_working: working.into_keys().collect(),
            head_key_lost: key_lost,
            head_unread: refusals.unread,
        }
    }
}

/// The states that a walk has refused.
#[derive(Default)]
pub(super) struct Refusals {
    /// Why the walk reads no earlier state.
    pub(super) stopped: Option<String>,
    /// Why the projection of the head is not read.
    pub(super) unread: Option<String>,
}

impl Refusals {
    /// Notes that a state is not read for `reason`.
    pub(super) fn note(&mut self, reason: &str, projection: bool) {
        if projection {
            self.unread = Some(reason.to_owned());
        } else {
            self.stopped = Some(format!("a later state is not read ({reason})"));
        }
    }

    /// Why the walk does not read its next state: it has stopped, or the
    /// boards of the later states do not fix the state.
    pub(super) fn next(&mut self, ambiguous: &Ambiguous) -> Option<String> {
        if self.stopped.is_some() {
            return self.stopped.clone();
        }
        let (slot, by) = ambiguous.first()?;
        let reason = format!("slot {slot} is updated twice by state {}", stored_id(by));
        self.note(&reason, false);
        Some(reason)
    }
}

impl StateDecoder<'_> {
    /// The bodies of `working`, each with its slot, of which `states` hold an
    /// earlier revision that stores a key.
    fn keyed_earlier(
        &self,
        states: &[DeltaStateView<'_>],
        working: &BTreeMap<BodyId, i64>,
    ) -> BTreeSet<BodyId> {
        let keyed = |revision| {
            let key = self.archive.get(revision).and_then(|body| body.chunk(1));
            matches!(key, Some(Token::Long(key)) if *key >= 0)
        };
        working
            .iter()
            .filter(|(_, slot)| {
                states
                    .iter()
                    .flat_map(|state| &state.changes)
                    .any(|change| {
                        matches!(change, EntityChange::Update { old, new }
                            if new == *slot && keyed(*old))
                    })
            })
            .map(|(body, _)| body.clone())
            .collect()
    }

    /// Reads the head of the history of `states`, whose slots hold
    /// `versions`, into `sink`.
    pub(super) fn read_head<'h>(
        &self,
        ctx: &DecodeContext<'_>,
        sink: &mut dyn Sink,
        states: &[DeltaStateView<'_>],
        (id, versions): (i64, &SlotVersions),
        held: &'h HeadBodies<'h>,
    ) -> Result<Result<HeadState<'h>, String>, CodecError> {
        let head = task(ctx, "its head", |ctx| {
            #[cfg(test)]
            self.check_state(ctx, |ctx| {
                Ok(self
                    .head(ctx, versions, held)?
                    .map(|(head, records)| (head, records.stated())))
            });
            self.head(ctx, versions, held)
        })?;
        Ok(head.map(|(found, records)| {
            sink.head_records(records);
            HeadState {
                held,
                id,
                key_lost: self.keyed_earlier(states, &found.working),
                found,
            }
        }))
    }

    /// The records of `read`, whose slots hold `versions`, beside the states
    /// that `sink` keeps. `prior` is the last state, where the sink released
    /// it. It goes back to the sink where the records do not take it.
    pub(super) fn read_state(
        &self,
        ctx: &DecodeContext<'_>,
        sink: &mut dyn Sink,
        head: &HeadState<'_>,
        versions: &SlotVersions,
        read: WantRead<'_>,
        prior: Option<StateRecords>,
    ) -> Result<Result<StateRecords, String>, CodecError> {
        *self.prior.borrow_mut() = prior;
        let WantRead { want, projection } = read;
        let state = |ctx: &DecodeContext<'_>| {
            self.state(
                ctx,
                versions,
                head.held,
                &head.found,
                &want.consumed,
                !projection,
            )
        };
        let records = state_task(ctx, sink.kept(), |ctx| {
            #[cfg(test)]
            self.check_state(ctx, |ctx| Ok(state(ctx)?.map(StateRecords::stated)));
            state(ctx)
        });
        if let Some(prior) = self.prior.take() {
            sink.restore(prior);
        }
        records
    }

    /// The records of `read` as the next state of a serial walk, or why the
    /// walk does not read it, which `refusals` takes.
    pub(super) fn step(
        &self,
        ctx: &DecodeContext<'_>,
        sink: &mut dyn Sink,
        head: &HeadState<'_>,
        (versions, ambiguous): (&SlotVersions, &Ambiguous),
        read: WantRead<'_>,
        refusals: &mut Refusals,
    ) -> Result<Result<StateRecords, String>, CodecError> {
        if let Some(reason) = refusals.next(ambiguous) {
            return Ok(Err(reason));
        }
        let prior = sink.release(read.want);
        let records = self.read_state(ctx, sink, head, versions, read, prior)?;
        if let Err(reason) = &records {
            refusals.note(reason, read.projection);
        }
        Ok(records)
    }
}
