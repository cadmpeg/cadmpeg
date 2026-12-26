// SPDX-License-Identifier: Apache-2.0
//! What a walk of a history does at each state: the wants that it reads, the
//! read of one, and the reason that it reads no more.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_asm::history::{DeltaStateView, EntityChange};
use cadmpeg_asm::sab::Token;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::BodyId;

use super::row_snapshot::RequestedSnapshot;
use super::{
    state_task_snapshot, stored_id, task, wants_at, Ambiguous, Head, HeadBodies, Read, Sink,
    SlotVersions, StateDecoder, StepVersions, Want,
};

pub(super) struct PredecodedWaveStep<'a> {
    pub(super) output: &'a cadmpeg_asm::brep::incremental::AsmStepOutput,
    pub(super) checkpoint: &'a cadmpeg_asm::brep::incremental::AsmRewindCheckpoint,
    pub(super) accepted: &'a mut bool,
}

pub(super) struct HeadState<'h> {
    pub(super) held: &'h HeadBodies<'h>,
    pub(super) id: i64,
    pub(super) found: Head,
    key_lost: BTreeSet<BodyId>,
}

#[derive(Clone, Copy)]
pub(super) struct WantRead<'w> {
    pub(super) want: &'w Want,
    pub(super) role: RequestRole,
}

/// Which request a read of a wanted state serves: the plain head of a
/// projected history, or a state of the timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RequestRole {
    /// The plain head, read again because the head omits bodies.
    ProjectedHead,
    /// A state that the timeline wants.
    OrdinaryState,
}

impl RequestRole {
    pub(super) const fn of(projection: bool) -> Self {
        if projection {
            Self::ProjectedHead
        } else {
            Self::OrdinaryState
        }
    }

    pub(super) const fn is_projection(self) -> bool {
        matches!(self, Self::ProjectedHead)
    }
}

/// What the read of one wanted state leaves the walk with.
///
/// A projected head that does not read leaves the earlier states readable and
/// the initial head in place; any other state that does not read stops the
/// history. Resource and codec errors stay outside, in the `CodecError` of the
/// read.
pub(super) enum StepDisposition<T> {
    /// The state reads.
    Committed(T),
    /// The projected plain head does not read.
    ProjectedHeadUnread(String),
    /// A state does not read, and no later state is read.
    HistoryStopped(String),
}

impl<T> StepDisposition<T> {
    pub(super) fn of(outcome: Result<T, String>, role: RequestRole) -> Self {
        match (outcome, role) {
            (Ok(records), _) => Self::Committed(records),
            (Err(reason), RequestRole::ProjectedHead) => Self::ProjectedHeadUnread(reason),
            (Err(reason), RequestRole::OrdinaryState) => Self::HistoryStopped(reason),
        }
    }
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
                role: RequestRole::of(at_head && want.consumed.is_empty()),
            })
            .filter(move |read| omits || !read.role.is_projection())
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
    pub(super) fn note(&mut self, reason: &str, role: RequestRole) {
        match role {
            RequestRole::ProjectedHead => self.unread = Some(reason.to_owned()),
            RequestRole::OrdinaryState => {
                self.stopped = Some(format!("a later state is not read ({reason})"));
            }
        }
    }

    /// Notes what a read left and hands back its outcome.
    pub(super) fn settle<T>(&mut self, disposition: StepDisposition<T>) -> Result<T, String> {
        match disposition {
            StepDisposition::Committed(records) => Ok(records),
            StepDisposition::ProjectedHeadUnread(reason) => {
                self.note(&reason, RequestRole::ProjectedHead);
                Err(reason)
            }
            StepDisposition::HistoryStopped(reason) => {
                self.note(&reason, RequestRole::OrdinaryState);
                Err(reason)
            }
        }
    }

    pub(super) fn next(&mut self, ambiguous: &Ambiguous) -> Option<String> {
        if self.stopped.is_some() {
            return self.stopped.clone();
        }
        let (slot, by) = ambiguous.first()?;
        let reason = format!("slot {slot} is updated twice by state {}", stored_id(by));
        self.note(&reason, RequestRole::OrdinaryState);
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
            super::engine::StateArchive::Lease { lease, .. } => {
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
            super::engine::StateArchive::Legacy(archive) => {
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
                    .head_snapshot(ctx, versions, held)?
                    .map(|(head, snap)| (head, snap.rows.to_state_records(snap.sequence).stated())))
            });
            self.head_snapshot(ctx, versions, held)
        })?;
        Ok(head.map(|(found, snapshot)| {
            sink.head_snapshot(snapshot);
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
        (head, versions, read): (&HeadState<'_>, StepVersions<'_>, WantRead<'_>),
        prior: Option<RequestedSnapshot>,
        mut predecoded: Option<PredecodedWaveStep<'_>>,
    ) -> Result<Result<RequestedSnapshot, String>, CodecError> {
        let follows = prior.is_some();
        let WantRead { want, role } = read;
        #[cfg(test)]
        let has_predecoded = predecoded.is_some();
        let snapshot = state_task_snapshot(ctx, sink.kept(), |ctx| {
            #[cfg(test)]
            if !has_predecoded {
                self.check_state(ctx, |ctx| {
                    Ok(self
                        .state_snapshot(
                            ctx,
                            versions,
                            (head.held, &head.found, &want.consumed),
                            !role.is_projection(),
                            follows,
                            None,
                        )?
                        .map(|snap| snap.to_state_records().stated()))
                });
            }
            self.state_snapshot(
                ctx,
                versions,
                (head.held, &head.found, &want.consumed),
                !role.is_projection(),
                follows,
                predecoded.take(),
            )
        });
        if let Some(prior) = prior {
            sink.restore_snapshot(prior);
        }
        snapshot
    }

    pub(super) fn step(
        &self,
        ctx: &DecodeContext<'_>,
        sink: &mut dyn Sink,
        (head, (versions, ambiguous), read): (
            &HeadState<'_>,
            (StepVersions<'_>, &Ambiguous),
            WantRead<'_>,
        ),
        refusals: &mut Refusals,
        predecoded: Option<PredecodedWaveStep<'_>>,
    ) -> Result<Result<RequestedSnapshot, String>, CodecError> {
        if let Some(reason) = refusals.next(ambiguous) {
            return Ok(Err(reason));
        }
        let prior = sink.release_snapshot(read.want);
        let records = self.read_state(ctx, sink, (head, versions, read), prior, predecoded)?;
        Ok(refusals.settle(StepDisposition::of(records, read.role)))
    }
}
