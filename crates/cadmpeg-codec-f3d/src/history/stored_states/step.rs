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

pub(super) struct HeadState<'h> {
    pub(super) held: &'h HeadBodies<'h>,
    pub(super) id: i64,
    pub(super) found: Head,
    key_lost: BTreeSet<BodyId>,
}

#[derive(Clone, Copy)]
pub(super) struct WantRead<'w> {
    pub(super) want: &'w Want,
    pub(super) projection: bool,
}

impl HeadState<'_> {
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

#[derive(Default)]
pub(super) struct Refusals {
    pub(super) stopped: Option<String>,
    pub(super) unread: Option<String>,
}

impl Refusals {
    pub(super) fn note(&mut self, reason: &str, projection: bool) {
        if projection {
            self.unread = Some(reason.to_owned());
        } else {
            self.stopped = Some(format!("a later state is not read ({reason})"));
        }
    }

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
    fn keyed_earlier(
        &self,
        states: &[DeltaStateView<'_>],
        versions: &SlotVersions,
        working: &BTreeMap<BodyId, i64>,
    ) -> BTreeSet<BodyId> {
        match self.archive {
            super::table::StateArchive::Lease { lease, .. } => {
                let archive = lease.archive();
                working
                    .iter()
                    .filter(|(_, &slot)| {
                        versions
                            .get(slot)
                            .and_then(|rev| archive.record_key(rev))
                            .and_then(|key| archive.slot_of(key))
                            .map_or_else(
                                || {
                                    archive
                                        .slots_keyed_earlier()
                                        .iter()
                                        .any(|s| s.get() == slot)
                                },
                                |slot_id| archive.is_keyed_earlier(slot_id),
                            )
                    })
                    .map(|(body, _)| body.clone())
                    .collect()
            }
            super::table::StateArchive::Legacy(archive) => {
                let keyed = |revision| {
                    let key = archive.get(revision).and_then(|body| body.chunk(1));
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
        }
    }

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
                key_lost: self.keyed_earlier(states, versions, &found.working),
                found,
            }
        }))
    }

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
