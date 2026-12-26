// SPDX-License-Identifier: Apache-2.0
//! The change of one history into each state that the timeline's states
//! step it through, taken as the walk reads each state. A step holds the
//! records of its two states only; what the evaluations use of a state
//! after its step outlives its records.

use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_ir::topology_arenas;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::hash::BuildHasher;

use cadmpeg_ir::design::evaluation::StateDelta;
use cadmpeg_ir::design::refs::RecordRef;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::{BodyId, ProceduralCurveId, ProceduralSurfaceId};
use cadmpeg_ir::schema::ArenaRecord;
use cadmpeg_ir::unknown::UnknownRecord;

use crate::geometry_admission::Note;
use crate::history::stored_states::patch::{Candidates, DirtyArenas};
use crate::history::stored_states::{
    CompactStep, Revisions, Sink, Slots, StateRecords, StepCompactor as WalkStepCompactor,
    StepRevisions, Want,
};

#[derive(Default)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) struct Target {
    pub(super) bodies: Vec<BodyId>,
    pub(super) named: HashSet<String>,
    pub(super) source: Option<Source>,
}

#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) struct Source {
    pub(super) projected_ends: usize,
    pub(super) unknowns: Vec<UnknownRecord>,
    pub(super) notes: Vec<Note>,
    pub(super) helix_axes_assumed: usize,
}

pub(crate) type CompactStepPayload = (Box<StateDelta>, Target);

pub(crate) struct StepCompactor<'a> {
    head_sparse: &'a Topology,
    current_records: &'a Topology,
    versions: &'a Versions<'a>,
    names: &'a HashSet<&'a str>,
    compactable: FastSet<(&'a Want, &'a Want)>,
    keep_records: FastSet<&'a Want>,
    delta_bases: FastSet<&'a Want>,
}

impl WalkStepCompactor for StepCompactor<'_> {
    fn can_compact(&self, prev: &Want, curr: &Want) -> bool {
        self.compactable.contains(&(prev, curr))
    }

    fn must_keep_records(&self, want: &Want) -> bool {
        self.keep_records.contains(want)
    }

    fn can_delta_base(&self, prev: &Want) -> bool {
        self.delta_bases.contains(prev)
    }

    fn compact_step(
        &self,
        restored_prev: Option<&StateRecords>,
        prev_sequence: u64,
        curr: &mut StateRecords,
        revisions: StepRevisions<'_>,
    ) -> CompactStep {
        let prior = match (curr.prior.take(), &mut curr.dirty) {
            (Some(prior), Some(dirty)) if dirty.prior == prev_sequence => {
                rebase(&mut dirty.arenas, &prior);
                Some(prior)
            }
            _ => None,
        };
        let Some(before) = prior
            .as_ref()
            .or_else(|| restored_prev.map(|prev| &prev.records))
        else {
            return CompactStep {
                outcome: Err("the records of the state stepped from are not held".to_owned()),
                sequence: curr.sequence,
                records: None,
                count: curr.records.entity_count(),
            };
        };
        let dirty = prior.as_ref().and_then(|_| {
            curr.dirty.as_ref().map(|dirty| Dirty {
                arenas: &dirty.arenas,
                after_here: true,
                revised_included: dirty.revised_included,
            })
        });
        let StepRevisions::Delta {
            changed,
            after,
            active_count,
        } = revisions;
        let revisions = RevisionDiff::from_delta(changed, after, active_count);
        let mut delta = StateDelta::default();
        let stepped = step_with_revisions(
            before,
            &curr.records,
            Geometry {
                head: self.head_sparse,
                current: self.current_records,
            },
            self.versions,
            &revisions,
            dirty,
            &mut delta,
        );
        let outcome = match stepped {
            Ok(()) => {
                let source = Source {
                    projected_ends: curr.projected_ends,
                    unknowns: std::mem::take(&mut curr.unknowns),
                    notes: std::mem::take(&mut curr.notes),
                    helix_axes_assumed: curr.helix_axes_assumed,
                };
                let target = if self.names.is_empty() {
                    target_from(self.names, &curr.records, Some(source))
                } else {
                    Target {
                        bodies: curr
                            .records
                            .bodies
                            .iter()
                            .map(|body| body.id.clone())
                            .collect(),
                        named: HashSet::new(),
                        source: Some(source),
                    }
                };
                let payload: CompactStepPayload = (Box::new(delta), target);
                let boxed: Box<dyn std::any::Any + Send> = Box::new(payload);
                Ok(boxed)
            }
            Err(reason) => Err(reason),
        };
        CompactStep {
            outcome,
            sequence: curr.sequence,
            records: None,
            count: curr.records.entity_count(),
        }
    }
}

#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) enum Change {
    Stepped(Box<StateDelta>, Target),
    Failed(String),
}

#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) struct Steps {
    pub(crate) first: Target,
    pub(crate) changes: Vec<Change>,
    pub(crate) unnamed: bool,
    pub(crate) stops_at: Option<usize>,
}

enum Held {
    Empty,
    Head,
    State(Box<StateRecords>),
    Released(u64),
}

pub(crate) trait StepStop {
    fn stops(&mut self, change: &StateDelta, source: &Source) -> bool;
}

enum Stopping<'c> {
    Unchecked,
    Checked(Box<dyn StepStop + 'c>),
    Stopped,
}

pub(crate) struct Stepper<'c, 'r> {
    targets: Vec<Option<Want>>,
    unnamed: bool,
    settled: bool,
    current: &'c Current<'r>,
    names: &'c HashSet<&'c str>,
    uses: BTreeMap<Want, usize>,
    repeated: Vec<bool>,
    revisions: BTreeMap<i64, Revisions>,
    revision_work: std::rc::Rc<cadmpeg_core::decode::WorkBudget>,
    head_records: Option<Topology>,
    head_sparse: Topology,
    head_sequence: u64,
    empty: Topology,
    versions: Versions<'r>,
    differs: bool,
    space: &'c str,
    previous: (Option<Want>, Held),
    previous_named: Option<HashSet<String>>,
    pending: BTreeMap<Want, Result<StateRecords, String>>,
    kept: usize,
    first: Target,
    changes: Vec<Change>,
    stop: Stopping<'c>,
    reach: Option<(&'c std::sync::atomic::AtomicUsize, &'c [usize])>,
    pub(super) cancelled: std::cell::Cell<bool>,
    #[cfg(test)]
    released: Option<Topology>,
}

impl Sink for Stepper<'_, '_> {
    fn revisions(&mut self, state: i64, revisions: Revisions) {
        if !matches!(self.changes.last(), Some(Change::Failed(_))) {
            self.revisions.insert(state, revisions);
        }
    }

    fn accepts_delta(&self, want: &Want) -> bool {
        !self.stopped()
            && self.targets.first().and_then(Option::as_ref) != Some(want)
            && self
                .targets
                .get(self.changes.len() + 1)
                .and_then(Option::as_ref)
                == Some(want)
            && !self.pending.contains_key(want)
    }

    fn stands_at(&self) -> Option<i64> {
        self.previous.0.as_ref().map(|want| want.state)
    }

    fn must_save_revisions(&self, want: &Want) -> bool {
        if self.uses.get(want).copied().unwrap_or(0) != 1 {
            return true;
        }
        let head = self.targets.first().and_then(Option::as_ref);
        match self.targets.get(self.changes.len() + 2) {
            None => false,
            Some(Some(next)) => {
                head == Some(next)
                    || self.pending.contains_key(next)
                    || self.uses.get(next).copied().unwrap_or(0) != 1
                    || self
                        .targets
                        .iter()
                        .skip(1)
                        .flatten()
                        .filter(|other| other.state == next.state)
                        .count()
                        != 1
            }
            Some(None) => true,
        }
    }

    fn state_with_delta(
        &mut self,
        want: &Want,
        records: Result<StateRecords, String>,
        changed: &Slots,
        after: &cadmpeg_asm::history::SlotVersions,
        active_count: i64,
    ) {
        let head = self.targets.first().and_then(Option::as_ref);
        if head.map(|head| head.state) != Some(want.state) {
            self.settled = true;
        }
        if !self.uses.contains_key(want) || self.stopped() {
            return;
        }
        if self
            .targets
            .get(self.changes.len() + 1)
            .and_then(Option::as_ref)
            != Some(want)
            || self.pending.contains_key(want)
        {
            self.revisions(want.state, Revisions::from_slot_versions(after));
            self.state(want, records);
            return;
        }
        let revisions = RevisionDiff::from_delta(changed, after, active_count);
        let next = match records {
            Ok(state) => Held::State(Box::new(state)),
            Err(reason) => {
                self.changes.push(Change::Failed(reason));
                return;
            }
        };
        self.advance_one(Some(want.clone()), next, Some(&revisions));
        self.advance();
    }

    fn head(&mut self, records: Topology, sequence: u64) {
        self.head_records(StateRecords {
            records,
            projected_ends: 0,
            unknowns: Vec::new(),
            notes: Vec::new(),
            helix_axes_assumed: 0,
            sequence,
            dirty: None,
            prior: None,
        });
    }

    fn head_records(&mut self, records: StateRecords) {
        self.head_sequence = records.sequence;
        self.differs = !super::ids(&records.records)
            .into_iter()
            .eq(self.current.ids_in(self.space));
        let (versions, sparse) = Versions::new_sparse(&records.records, self.current);
        self.versions = versions;
        self.head_sparse = sparse;
        self.first = self.target(&records.records, None);
        self.previous_named = Some(self.first.named.clone());
        let head_reused_later = self
            .targets
            .first()
            .and_then(Option::as_ref)
            .is_some_and(|head| {
                self.targets
                    .iter()
                    .skip(1)
                    .flatten()
                    .any(|want| want == head)
            });
        if head_reused_later {
            self.head_records = Some(records.records);
            self.previous.1 = Held::Head;
        } else {
            self.head_records = None;
            self.previous.1 = Held::State(Box::new(records));
        }
    }

    fn done(&self) -> bool {
        if let Some((reach, items)) = self.reach {
            use std::sync::atomic::Ordering::Relaxed;
            if self.stopped() {
                if let Some(last) = self.changes.len().checked_sub(1) {
                    reach.fetch_min(items[last], Relaxed);
                }
            } else if items
                .get(self.changes.len())
                .is_some_and(|item| *item > reach.load(Relaxed))
            {
                self.cancelled.set(true);
                return true;
            }
        }
        self.stopped() || self.changes.len() + 1 >= self.targets.len()
    }

    fn state(&mut self, want: &Want, records: Result<StateRecords, String>) {
        let head = self.targets.first().and_then(Option::as_ref);
        if head.map(|head| head.state) != Some(want.state) {
            self.settled = true;
        }
        if self.uses.contains_key(want) {
            self.keep(want.clone(), records);
            self.advance();
        }
    }

    fn release(&mut self, want: &Want) -> Option<StateRecords> {
        if matches!(self.changes.last(), Some(Change::Failed(_)))
            || self.targets.first().and_then(Option::as_ref) == Some(want)
            || self
                .targets
                .get(self.changes.len() + 1)
                .and_then(Option::as_ref)
                != Some(want)
        {
            return None;
        }
        let (Some(previous), Held::State(state)) = &self.previous else {
            return None;
        };
        if self.uses.get(previous).is_some_and(|uses| *uses > 0) {
            return None;
        }
        let sequence = state.sequence;
        let Held::State(state) = std::mem::replace(&mut self.previous.1, Held::Released(sequence))
        else {
            return None;
        };
        #[cfg(test)]
        {
            self.released = Some(state.records.clone());
        }
        Some(*state)
    }

    fn kept(&self) -> usize {
        self.kept
    }

    fn restore(&mut self, records: StateRecords) {
        if matches!(self.previous.1, Held::Released(sequence) if sequence == records.sequence) {
            self.previous.1 = Held::State(Box::new(records));
            #[cfg(test)]
            {
                self.released = None;
            }
        }
    }

    fn supports_delta_patch(&self) -> bool {
        true
    }

    fn peek_previous(&self, prev_want: &Want) -> Option<&StateRecords> {
        match &self.previous {
            (Some(prev), Held::State(records)) if prev == prev_want => Some(records),
            _ => None,
        }
    }

    fn peek_buffered(&self, prev_want: &Want) -> Option<&StateRecords> {
        self.pending
            .get(prev_want)
            .and_then(|res| res.as_ref().ok())
    }

    fn supports_compaction(&self) -> bool {
        !self.stopped() && !self.targets.is_empty()
    }

    fn step_compactor<'a>(
        &'a self,
        walk_wants: &[&'a Want],
    ) -> Option<Box<dyn WalkStepCompactor + 'a>> {
        self.step_compactor_after(walk_wants, None)
    }

    fn step_compactor_after<'a>(
        &'a self,
        walk_wants: &[&'a Want],
        prev_wave_want: Option<&'a Want>,
    ) -> Option<Box<dyn WalkStepCompactor + 'a>> {
        if self.stopped() || self.targets.is_empty() {
            return None;
        }
        let head_want = self.targets.first().and_then(Option::as_ref);
        // A want that two physical states of the wave store has no one walk
        // position: a worker steps from the physical state just before each,
        // while the steps may take either. No worker step crosses it.
        let mut walk_pos = FastMap::with_capacity_and_hasher(
            walk_wants.len(),
            std::hash::BuildHasherDefault::default(),
        );
        let mut repeated = FastSet::default();
        for (pos, &want) in walk_wants.iter().enumerate() {
            if walk_pos.insert(want, pos).is_some() {
                repeated.insert(want);
            }
        }
        let taken = |want: &Want| {
            Some(want) == head_want
                || self.pending.contains_key(want)
                || self.targets[..=self.changes.len()]
                    .iter()
                    .flatten()
                    .any(|target| target == want)
        };
        let mut compactable = FastSet::default();
        let mut keep_records = FastSet::default();
        // The walk position at which the steps reach the target before `t`;
        // `None` means `prev_wave_want` before the first item of this wave.
        let mut reached: Option<usize> = None;
        for t in (self.changes.len() + 1)..self.targets.len() {
            let Some(curr) = &self.targets[t] else {
                continue;
            };
            let position = walk_pos.get(curr).copied();
            if let (Some(prev), Some(at)) = (&self.targets[t - 1], position) {
                let prev_matches = match reached {
                    Some(r) => walk_pos.get(prev) == Some(&r) && at == r + 1,
                    None => prev_wave_want == Some(prev) && at == 0,
                };
                if prev_matches
                    && Some(prev) != head_want
                    && Some(curr) != head_want
                    && !repeated.contains(prev)
                    && !repeated.contains(curr)
                    && self.uses.get(prev).copied().unwrap_or(0) >= 1
                {
                    compactable.insert((prev, curr));
                    if self.uses.get(prev).copied().unwrap_or(0) >= 2 {
                        keep_records.insert(prev);
                    }
                }
            }
            if let Some(at) = position {
                reached = Some(reached.map_or(at, |r| r.max(at)));
            } else if !taken(curr) {
                // `curr` belongs to a later wave; earlier targets cannot
                // leapfrog it during commit, so stop scanning here.
                break;
            }
        }
        let mut delta_bases = FastSet::default();
        for (want, &count) in &self.uses {
            if count >= 2 {
                keep_records.insert(want);
            }
            if count >= 1 && (Some(want) != head_want || self.head_records.is_none()) {
                delta_bases.insert(want);
            }
        }
        Some(Box::new(StepCompactor {
            head_sparse: &self.head_sparse,
            current_records: self.current.records,
            versions: &self.versions,
            names: self.names,
            compactable,
            keep_records,
            delta_bases,
        }))
    }

    fn commit_compact_step(&mut self, want: &Want, step: CompactStep) {
        let head = self.targets.first().and_then(Option::as_ref);
        if head.map(|head| head.state) != Some(want.state) {
            self.settled = true;
        }
        if !self.uses.contains_key(want) || self.stopped() {
            return;
        }
        if self
            .targets
            .get(self.changes.len() + 1)
            .and_then(Option::as_ref)
            != Some(want)
        {
            self.state(
                want,
                Err("its change is not taken from the state stepped from".to_owned()),
            );
            return;
        }
        let change = match step.outcome {
            Ok(payload) => match payload.downcast::<CompactStepPayload>() {
                Ok(boxed) => {
                    let (delta, mut target) = *boxed;
                    if !self.names.is_empty() {
                        if let Some(prev_named) = self.previous_named.as_ref() {
                            target.named = apply_named_delta(prev_named, self.names, &delta);
                        }
                        self.previous_named = Some(target.named.clone());
                    }
                    if let Some(uses) = self.uses.get_mut(want) {
                        if let Some(left) = uses.checked_sub(1) {
                            *uses = left;
                        }
                    }
                    if let (
                        Stopping::Checked(stop),
                        Target {
                            source: Some(source),
                            ..
                        },
                    ) = (&mut self.stop, &target)
                    {
                        if stop.stops(&delta, source) {
                            self.stop = Stopping::Stopped;
                        }
                    }
                    Change::Stepped(delta, target)
                }
                Err(_) => Change::Failed("unexpected compact step payload type".to_owned()),
            },
            Err(reason) => Change::Failed(reason),
        };
        let failed = matches!(change, Change::Failed(_));
        self.changes.push(change);
        if !failed {
            let held = match step.records {
                Some(records) => Held::State(records),
                None => Held::Released(step.sequence),
            };
            let head_state = head.map(|head| head.state);
            let (left, left_records) =
                std::mem::replace(&mut self.previous, (Some(want.clone()), held));
            if let (Some(prev_want), Held::State(records)) = (left, left_records) {
                if self.uses.get(&prev_want).is_some_and(|uses| *uses > 0) {
                    self.keep(prev_want, Ok(*records));
                }
            }
            let previous = self.previous.0.as_ref().map(|want| want.state);
            let uses = &self.uses;
            self.revisions.retain(|state, _| {
                Some(*state) == head_state
                    || Some(*state) == previous
                    || uses
                        .iter()
                        .any(|(want, count)| want.state == *state && *count > 0)
            });
            self.advance();
        }
    }
}

fn record_count(state: &Result<StateRecords, String>) -> usize {
    state
        .as_ref()
        .map_or(0, |state| state.records.entity_count())
}

impl<'c, 'r> Stepper<'c, 'r> {
    pub(crate) fn new(
        targets: Vec<Option<Want>>,
        unnamed: bool,
        current: &'c Current<'r>,
        names: &'c HashSet<&'c str>,
        space: &'c str,
    ) -> Self {
        let mut uses = BTreeMap::<Want, usize>::new();
        let mut repeated = Vec::with_capacity(targets.len());
        for (at, target) in targets.iter().enumerate() {
            let earlier = match target {
                Some(want) if at > 0 => {
                    let uses = uses.entry(want.clone()).or_default();
                    *uses += 1;
                    *uses > 1
                }
                _ => false,
            };
            repeated.push(earlier);
        }
        let first = targets.first().cloned().flatten();
        Self {
            targets,
            unnamed,
            settled: false,
            current,
            names,
            uses,
            repeated,
            revisions: BTreeMap::new(),
            revision_work: std::rc::Rc::new(cadmpeg_core::decode::WorkBudget::new(usize::MAX)),
            head_records: None,
            head_sparse: Topology::default(),
            head_sequence: 0,
            empty: Topology::default(),
            versions: Versions::default(),
            differs: false,
            space,
            previous: (first, Held::Empty),
            previous_named: None,
            pending: BTreeMap::new(),
            kept: 0,
            first: Target::default(),
            changes: Vec::new(),
            stop: Stopping::Unchecked,
            reach: None,
            cancelled: std::cell::Cell::new(false),
            #[cfg(test)]
            released: None,
        }
    }

    fn stopped(&self) -> bool {
        matches!(self.stop, Stopping::Stopped)
            || matches!(self.changes.last(), Some(Change::Failed(_)))
    }

    pub(super) fn set_reach(
        &mut self,
        reach: &'c std::sync::atomic::AtomicUsize,
        items: &'c [usize],
    ) {
        self.reach = Some((reach, items));
    }

    pub(crate) fn set_stop(&mut self, stop: Box<dyn StepStop + 'c>) {
        self.stop = Stopping::Checked(stop);
    }

    pub(super) fn set_revision_budget(
        &mut self,
        budget: std::rc::Rc<cadmpeg_core::decode::WorkBudget>,
    ) {
        self.revision_work = budget;
    }

    pub(super) fn head_differs(&self) -> bool {
        self.differs
    }

    pub(crate) fn finish(mut self) -> Steps {
        self.settled = true;
        self.advance();
        let stops_at = if self.stopped() {
            self.changes.len().checked_sub(1)
        } else {
            Some(self.changes.len()).filter(|read| read + 1 < self.targets.len())
        };
        Steps {
            stops_at,
            unnamed: self
                .targets
                .get(1)
                .is_some_and(|target| target.is_some() && Some(target) == self.targets.first()),
            first: self.first,
            changes: self.changes,
        }
    }

    fn keep(&mut self, want: Want, records: Result<StateRecords, String>) {
        self.kept += record_count(&records);
        if let Some(replaced) = self.pending.insert(want, records) {
            self.kept -= record_count(&replaced);
        }
    }

    fn take(&mut self, want: &Want) -> Option<Result<StateRecords, String>> {
        let records = self.pending.remove(want)?;
        self.kept -= record_count(&records);
        Some(records)
    }

    fn advance(&mut self) {
        while let Some(target) = self.targets.get(self.changes.len() + 1) {
            if self.stopped() {
                return;
            }
            let target = target.clone();
            let next = match &target {
                None => Held::Empty,
                Some(want) if self.targets.first().and_then(Option::as_ref) == Some(want) => {
                    if self.unnamed {
                        match self.take(want) {
                            Some(Ok(records)) => Held::State(Box::new(records)),
                            Some(Err(_)) => Held::Head,
                            None if self.settled => Held::Head,
                            None => return,
                        }
                    } else {
                        Held::Head
                    }
                }
                Some(want) => match self.take(want) {
                    None => return,
                    Some(Err(reason)) => {
                        self.changes.push(Change::Failed(reason));
                        return;
                    }
                    Some(Ok(records)) => Held::State(Box::new(records)),
                },
            };
            self.advance_one(target, next, None);
        }
    }

    fn advance_one(
        &mut self,
        target: Option<Want>,
        mut next: Held,
        direct_revisions: Option<&RevisionDiff<'_>>,
    ) {
        let head = self
            .targets
            .first()
            .and_then(Option::as_ref)
            .map(|want| want.state);
        {
            let prior = match (&self.previous.1, &mut next) {
                (Held::Released(sequence), Held::State(state)) => {
                    match (state.prior.take(), &mut state.dirty) {
                        (Some(prior), Some(dirty)) if dirty.prior == *sequence => {
                            rebase(&mut dirty.arenas, &prior);
                            Some(prior)
                        }
                        _ => None,
                    }
                }
                _ => None,
            };
            if matches!(self.previous.1, Held::Released(_)) && prior.is_none() {
                self.changes.push(Change::Failed(
                    "the records of the state stepped from are not held".to_owned(),
                ));
                return;
            }
            let before = prior
                .as_ref()
                .unwrap_or_else(|| self.records(&self.previous.1));
            let mut delta = StateDelta::default();
            let mut dirty = self.dirty(&self.previous.1, &next);
            if direct_revisions.is_none() {
                if let Some(dirty) = &mut dirty {
                    dirty.revised_included = false;
                }
            }
            let computed_revisions;
            let revisions = match direct_revisions {
                Some(revs) => Ok(revs),
                None => {
                    let revisions_of =
                        |want: &Option<Want>| self.revisions.get(&want.as_ref()?.state);
                    let after = revisions_of(&target);
                    let work = match after {
                        Some(after) if self.repeated[self.changes.len() + 1] => after.len(),
                        _ => 0,
                    };
                    if work > 0 && !self.revision_work.charge_by(work) {
                        Err("the state revision comparison work bound is reached".to_owned())
                    } else {
                        computed_revisions = RevisionDiff::from_revisions(
                            revisions_of(&self.previous.0),
                            after,
                            head.and_then(|head| self.revisions.get(&head)),
                        );
                        Ok(&computed_revisions)
                    }
                }
            };
            let stepped = revisions
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|&revisions| {
                    step_with_revisions(
                        before,
                        self.records(&next),
                        Geometry {
                            head: &self.head_sparse,
                            current: self.current.records,
                        },
                        &self.versions,
                        revisions,
                        dirty,
                        &mut delta,
                    )
                });
            #[cfg(test)]
            if dirty.is_some() {
                let mut full = StateDelta::default();
                let whole = revisions
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|&revisions| {
                        step_with_revisions(
                            self.released
                                .as_ref()
                                .filter(|_| prior.is_some())
                                .unwrap_or_else(|| self.records(&self.previous.1)),
                            self.records(&next),
                            Geometry {
                                head: &self.head_sparse,
                                current: self.current.records,
                            },
                            &self.versions,
                            revisions,
                            None,
                            &mut full,
                        )
                    });
                assert_eq!(
                    (&stepped, &delta),
                    (&whole, &full),
                    "a step over the dirty records differs from the step over all records"
                );
            }
            let change = match stepped {
                Ok(()) => {
                    let source = match (&target, &next) {
                        (Some(want), Held::State(state)) => Some(self.source(want, state)),
                        _ => None,
                    };
                    let target_out = if self.names.is_empty() {
                        Target {
                            bodies: self
                                .records(&next)
                                .bodies
                                .iter()
                                .map(|body| body.id.clone())
                                .collect(),
                            named: HashSet::new(),
                            source,
                        }
                    } else if let Some(prev_named) = self.previous_named.as_ref() {
                        let named = apply_named_delta(prev_named, self.names, &delta);
                        #[cfg(test)]
                        assert_eq!(
                            named,
                            target_from(self.names, self.records(&next), None).named,
                            "incremental Target.named differs from full scan"
                        );
                        self.previous_named = Some(named.clone());
                        Target {
                            bodies: self
                                .records(&next)
                                .bodies
                                .iter()
                                .map(|body| body.id.clone())
                                .collect(),
                            named,
                            source,
                        }
                    } else {
                        let out = self.target(self.records(&next), source);
                        self.previous_named = Some(out.named.clone());
                        out
                    };
                    Change::Stepped(Box::new(delta), target_out)
                }
                Err(reason) => Change::Failed(reason),
            };
            if let (
                Stopping::Checked(stop),
                Change::Stepped(
                    delta,
                    Target {
                        source: Some(source),
                        ..
                    },
                ),
            ) = (&mut self.stop, &change)
            {
                if stop.stops(delta, source) {
                    self.stop = Stopping::Stopped;
                }
            }
            self.changes.push(change);
            let (left, records) = std::mem::replace(&mut self.previous, (target, next));
            if let (Some(want), Held::State(records)) = (left, records) {
                if self.uses.get(&want).is_some_and(|uses| *uses > 0) {
                    self.keep(want, Ok(*records));
                }
            }
            let previous = self.previous.0.as_ref().map(|want| want.state);
            let uses = &self.uses;
            self.revisions.retain(|state, _| {
                Some(*state) == head
                    || Some(*state) == previous
                    || uses
                        .iter()
                        .any(|(want, count)| want.state == *state && *count > 0)
            });
        }
    }

    fn source(&mut self, want: &Want, state: &StateRecords) -> Source {
        if let Some(uses) = self.uses.get_mut(want) {
            if let Some(left) = uses.checked_sub(1) {
                *uses = left;
            }
        }
        Source {
            projected_ends: state.projected_ends,
            unknowns: state.unknowns.clone(),
            notes: state.notes.clone(),
            helix_axes_assumed: state.helix_axes_assumed,
        }
    }

    fn sequence(&self, held: &Held) -> Option<u64> {
        match held {
            Held::Empty => None,
            Held::Head => Some(self.head_sequence),
            Held::State(state) => Some(state.sequence),
            Held::Released(sequence) => Some(*sequence),
        }
    }

    fn dirty<'h>(&self, before: &'h Held, after: &'h Held) -> Option<Dirty<'h>> {
        if let Held::State(state) = after {
            if let Some(dirty) = &state.dirty {
                if Some(dirty.prior) == self.sequence(before) {
                    return Some(Dirty {
                        arenas: &dirty.arenas,
                        after_here: true,
                        revised_included: dirty.revised_included,
                    });
                }
            }
        }
        if let Held::State(state) = before {
            if let Some(dirty) = &state.dirty {
                if Some(dirty.prior) == self.sequence(after) {
                    return Some(Dirty {
                        arenas: &dirty.arenas,
                        after_here: false,
                        revised_included: false,
                    });
                }
            }
        }
        None
    }

    fn records<'h>(&'h self, held: &'h Held) -> &'h Topology {
        match held {
            Held::Empty | Held::Released(_) => &self.empty,
            Held::Head => self.head_records.as_ref().unwrap_or(&self.empty),
            Held::State(state) => &state.records,
        }
    }

    fn target(&self, records: &Topology, source: Option<Source>) -> Target {
        target_from(self.names, records, source)
    }
}

fn apply_named_delta(
    prev_named: &HashSet<String>,
    names: &HashSet<&str>,
    delta: &StateDelta,
) -> HashSet<String> {
    let mut named = prev_named.clone();
    for removed in &delta.removed {
        named.remove(removed.id());
    }
    macro_rules! insert_added {
        ($($field:ident $arm:ident),*) => {$(
            for record in &delta.records.$field {
                let id = record.record_identity();
                if names.contains(id) && !named.contains(id) {
                    named.insert(id.to_owned());
                }
            }
        )*};
    }
    topology_arenas!(insert_added);
    named
}

fn target_from(names: &HashSet<&str>, records: &Topology, source: Option<Source>) -> Target {
    let mut named = HashSet::new();
    if !names.is_empty() {
        macro_rules! collect {
            ($($field:ident $arm:ident),*) => {$(
                named.extend(
                    records.$field.iter()
                        .map(ArenaRecord::record_identity)
                        .filter(|id| names.contains(id))
                        .map(str::to_owned),
                );
            )*};
        }
        topology_arenas!(collect);
    }
    Target {
        bodies: records.bodies.iter().map(|body| body.id.clone()).collect(),
        named,
        source,
    }
}

#[derive(Clone, Copy)]
struct HeadMatch {
    current: usize,
    diff: usize,
}

#[derive(Clone, Copy)]
struct ArenaIdEntry {
    hash: u64,
    first: usize,
    last: usize,
}

#[derive(Default)]
struct ArenaIdIndex {
    slots: Vec<usize>,
    entries: Vec<ArenaIdEntry>,
    hasher: cadmpeg_ir::index::FastBuildHasher,
}

impl ArenaIdIndex {
    fn new<R: ArenaRecord>(arena: &[R]) -> Self {
        if arena.is_empty() {
            return Self::default();
        }
        let cap = arena
            .len()
            .checked_mul(2)
            .and_then(usize::checked_next_power_of_two)
            .map_or(16, |n| n.max(16));
        let mut slots: Vec<usize> = (0..cap).map(|_| 0_usize).collect();
        let mut entries = Vec::with_capacity(arena.len());
        let mask = cap - 1;
        let hasher = cadmpeg_ir::index::FastBuildHasher::default();
        for (at, record) in arena.iter().enumerate() {
            let id = record.record_identity();
            let hash = hasher.hash_one(id.as_bytes());
            let Some(mut slot) = Self::slot_index(hash, mask) else {
                continue;
            };
            loop {
                let stored = slots[slot];
                if stored == 0 {
                    let entry_idx = entries.len();
                    entries.push(ArenaIdEntry {
                        hash,
                        first: at,
                        last: at,
                    });
                    slots[slot] = entry_idx + 1;
                    break;
                }
                let entry = &mut entries[stored - 1];
                if entry.hash == hash && arena[entry.first].record_identity() == id {
                    entry.last = at;
                    break;
                }
                slot = (slot + 1) & mask;
            }
        }
        Self {
            slots,
            entries,
            hasher,
        }
    }

    fn slot_index(hash: u64, mask: usize) -> Option<usize> {
        let masked = hash & u64::try_from(mask).ok()?;
        usize::try_from(masked).ok()
    }

    fn get<R: ArenaRecord>(&self, arena: &[R], key: &str) -> Option<ArenaIdEntry> {
        let mask = self.slots.len().checked_sub(1)?;
        let hash = self.hasher.hash_one(key.as_bytes());
        let mut slot = Self::slot_index(hash, mask)?;
        loop {
            let stored = self.slots[slot];
            if stored == 0 {
                return None;
            }
            let entry = self.entries[stored - 1];
            if entry.hash == hash && arena[entry.first].record_identity() == key {
                return Some(entry);
            }
            slot = (slot + 1) & mask;
        }
    }

    fn first<'a, R: ArenaRecord>(&self, arena: &'a [R], key: &str) -> Option<(&'a str, usize)> {
        let entry = self.get(arena, key)?;
        Some((arena[entry.first].record_identity(), entry.first))
    }

    fn last<'a, R: ArenaRecord>(&self, arena: &'a [R], key: &str) -> Option<&'a R> {
        let entry = self.get(arena, key)?;
        Some(&arena[entry.last])
    }
}

macro_rules! versions {
    ($($field:ident $arm:ident),*) => {
        #[derive(Default)]
        pub(super) struct Versions<'c> {
            $($field: FastMap<&'c str, HeadMatch>,)*
        }

        #[derive(Clone, Copy)]
        enum ArenaKind {
            $($arm,)*
        }

        #[derive(Clone, Copy)]
        struct SortedRecordRef {
            arena: ArenaKind,
            index: usize,
        }

        impl SortedRecordRef {
            fn id(self, records: &Topology) -> &str {
                match self.arena {
                    $(ArenaKind::$arm => records.$field[self.index].record_identity(),)*
                }
            }
        }

        #[derive(Default)]
        struct ArenaIndices {
            $($field: ArenaIdIndex,)*
        }

        /// Immutable, `'static` current-geometry index shared across Pass 1,
        /// Pass 2, and all owned-state retries of one scope.
        ///
        /// Tracks both `first` (for `version()`) and `last` (for `O(1)`
        /// `stated()`) matches per arena in a single pass, plus a lazily
        /// initialized sorted ID table.
        pub(crate) struct CurrentIndex {
            arenas: ArenaIndices,
            sorted: std::sync::OnceLock<Vec<SortedRecordRef>>,
        }

        impl CurrentIndex {
            pub(crate) fn new(records: &Topology) -> Self {
                Self {
                    arenas: ArenaIndices {
                        $($field: ArenaIdIndex::new(&records.$field),)*
                    },
                    sorted: std::sync::OnceLock::new(),
                }
            }

            fn sorted(&self, records: &Topology) -> &[SortedRecordRef] {
                self.sorted.get_or_init(|| {
                    let total = 0_usize $(+ self.arenas.$field.entries.len())*;
                    let mut refs = Vec::with_capacity(total);
                    $(
                        for entry in &self.arenas.$field.entries {
                            refs.push(SortedRecordRef {
                                arena: ArenaKind::$arm,
                                index: entry.first,
                            });
                        }
                    )*
                    refs.sort_unstable_by(|left, right| {
                        left.id(records).cmp(right.id(records))
                    });
                    refs.dedup_by(|left, right| left.id(records) == right.id(records));
                    refs
                })
            }
        }

        impl<'c> Versions<'c> {
            #[cfg(test)]
            pub(super) fn new(head: &Topology, current: &Current<'c>) -> Self {
                Self::new_sparse(head, current).0
            }

            pub(super) fn new_sparse(head: &Topology, current: &Current<'c>) -> (Self, Topology) {
                let mut versions = Self::default();
                let mut sparse = Topology::default();
                let index = current.index();
                $(
                    for record in &head.$field {
                        if let Some((id, found)) = index
                            .arenas
                            .$field
                            .first(&current.records.$field, record.record_identity())
                        {
                            let entry = versions.$field.entry(id);
                            if matches!(entry, std::collections::hash_map::Entry::Vacant(_)) {
                                let diff = if current.records.$field[found] == *record {
                                    usize::MAX
                                } else {
                                    let idx = sparse.$field.len();
                                    sparse.$field.push(record.clone());
                                    idx
                                };
                                entry.or_insert(HeadMatch {
                                    current: found,
                                    diff,
                                });
                            }
                        }
                    }
                )*
                (versions, sparse)
            }
        }

        impl<'c> Current<'c> {
            #[cfg(test)]
            pub(crate) fn new(records: &'c Topology) -> Self {
                Self {
                    records,
                    index: CurrentIndexRef::Owned(Box::new(CurrentIndex::new(records))),
                }
            }

            pub(crate) fn from_index(records: &'c Topology, index: &'c CurrentIndex) -> Self {
                Self {
                    records,
                    index: CurrentIndexRef::Borrowed(index),
                }
            }

            /// Returns each record identity in `delta` that is present in `noted`
            /// and differs from the **last** matching record in `self` (`Current::lasts`).
            pub(crate) fn stated<'t>(
                &self,
                delta: &'t Topology,
                noted: &HashSet<&str>,
            ) -> HashSet<&'t str> {
                let mut out = HashSet::new();
                let index = self.index();
                $(
                    for record in &delta.$field {
                        let id = record.record_identity();
                        if noted.contains(id)
                            && index.arenas.$field.last(&self.records.$field, id) != Some(record)
                        {
                            out.insert(id);
                        }
                    }
                )*
                out
            }

            fn sorted(&self) -> &[SortedRecordRef] {
                self.index().sorted(self.records)
            }
        }
    };
}
topology_arenas!(versions);

enum CurrentIndexRef<'c> {
    #[cfg(test)]
    Owned(Box<CurrentIndex>),
    Borrowed(&'c CurrentIndex),
}

pub(crate) struct Current<'c> {
    pub(super) records: &'c Topology,
    index: CurrentIndexRef<'c>,
}

impl<'c> Current<'c> {
    fn index(&self) -> &CurrentIndex {
        match &self.index {
            #[cfg(test)]
            CurrentIndexRef::Owned(index) => index,
            CurrentIndexRef::Borrowed(index) => index,
        }
    }

    pub(crate) fn sorted_ids(&self) -> impl Iterator<Item = &'c str> + '_ {
        self.sorted().iter().map(|entry| entry.id(self.records))
    }

    fn ids_in<'s>(&'s self, space: &'s str) -> impl Iterator<Item = &'c str> + 's {
        let sorted = self.sorted();
        let start = sorted.partition_point(|entry| entry.id(self.records) < space);
        sorted[start..]
            .iter()
            .map(|entry| entry.id(self.records))
            .take_while(move |id| id.starts_with(space))
    }
}

fn version<'t, R: ArenaRecord + PartialEq>(
    record: &'t R,
    positions: &FastMap<&str, HeadMatch>,
    head: &[R],
    current: &'t [R],
    revisions: &RevisionDiff<'_>,
) -> &'t R {
    if revisions.is_historical(record.record_identity()) {
        return record;
    }
    match positions.get(record.record_identity()) {
        Some(&HeadMatch {
            current: found,
            diff: usize::MAX,
        }) if current[found] == *record => &current[found],
        Some(&HeadMatch {
            current: found,
            diff,
        }) if diff != usize::MAX && head[diff] == *record => &current[found],
        _ => record,
    }
}

#[derive(Clone, Copy)]
pub(super) struct Dirty<'d> {
    pub(super) arenas: &'d DirtyArenas,
    pub(super) after_here: bool,
    pub(super) revised_included: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Geometry<'g> {
    pub(super) head: &'g Topology,
    pub(super) current: &'g Topology,
}

fn at<'r, R>(arena: &'r [R], at: Option<&[usize]>) -> Vec<&'r R> {
    match at {
        Some(at) => at.iter().map(|&at| &arena[at]).collect(),
        None => arena.iter().collect(),
    }
}

fn revised<'p, R: ArenaRecord>(
    arena: &[R],
    candidates: &'p [usize],
    changed: &Slots,
) -> Cow<'p, [usize]> {
    if changed.is_empty() {
        return Cow::Borrowed(candidates);
    }
    let mut positions = candidates.to_vec();
    positions.extend(
        arena
            .iter()
            .enumerate()
            .filter(|(_, record)| RevisionDiff::contains(changed, record.record_identity()))
            .map(|(at, _)| at),
    );
    positions.sort_unstable();
    positions.dedup();
    Cow::Owned(positions)
}

fn rebase(arenas: &mut DirtyArenas, prior: &Topology) {
    macro_rules! rebase {
        ($($field:ident $arm:ident),*) => {$(
            arenas.$field.there = (0..prior.$field.len()).collect();
        )*};
    }
    topology_arenas!(rebase);
}

fn sides(candidates: &Candidates, after_here: bool) -> (&[usize], &[usize]) {
    if after_here {
        (&candidates.there, &candidates.here)
    } else {
        (&candidates.here, &candidates.there)
    }
}

pub(super) fn step_with_revisions(
    before: &Topology,
    after: &Topology,
    geometry: Geometry<'_>,
    versions: &Versions<'_>,
    revisions: &RevisionDiff<'_>,
    dirty: Option<Dirty<'_>>,
    delta: &mut StateDelta,
) -> Result<(), String> {
    let Geometry { head, current } = geometry;
    macro_rules! diff {
        ($($field:ident $arm:ident),*) => {$({
            let (from, into) = match dirty {
                Some(dirty) => {
                    let (from, into) = sides(&dirty.arenas.$field, dirty.after_here);
                    let into = if dirty.after_here && dirty.revised_included {
                        Cow::Borrowed(into)
                    } else {
                        revised(&after.$field, into, revisions.changed())
                    };
                    (Some(Cow::Borrowed(from)), Some(into))
                }
                None => (None, None),
            };
            let before_records = at(&before.$field, from.as_deref());
            let after_records = at(&after.$field, into.as_deref());
            if before_records.is_empty() {
                for record in after_records {
                    let value = version(record, &versions.$field, &head.$field, &current.$field, revisions);
                    delta.records.$field.push(value.clone());
                }
            } else {
                let earlier = before_records
                    .iter()
                    .map(|record| (record.record_identity(), *record))
                    .collect::<FastMap<_, _>>();
                let mut kept = FastSet::default();
                for record in after_records {
                    let id = record.record_identity();
                    kept.insert(id);
                    if earlier.get(id) == Some(&record) && !RevisionDiff::contains(revisions.changed(), id) {
                        continue;
                    }
                    let value = version(record, &versions.$field, &head.$field, &current.$field, revisions);
                    delta.records.$field.push(value.clone());
                }
                for record in before_records {
                    if !kept.contains(record.record_identity()) {
                        delta.removed.push(RecordRef::$arm(record.id.clone()));
                    }
                }
            }
        })*};
    }
    topology_arenas!(diff);
    carry_owners(after, geometry, versions, revisions, delta)
}

fn carry_owners(
    after: &Topology,
    geometry: Geometry<'_>,
    versions: &Versions<'_>,
    revisions: &RevisionDiff<'_>,
    delta: &mut StateDelta,
) -> Result<(), String> {
    let Geometry { head, current } = geometry;
    let surfaces = owners_of(
        &delta.records.procedural_surfaces,
        &delta.records.surfaces,
        &after.surfaces,
        |surface| {
            surface
                .geometry
                .procedural_construction()
                .map(ProceduralSurfaceId::as_str)
        },
    )
    .map_err(|(procedural, owner)| match owner {
        None => format!("the procedural surface {procedural} has no unique owning surface"),
        Some(owner) => format!(
            "the surface {owner} of the change does not own its procedural surface {procedural}"
        ),
    })?
    .into_iter()
    .map(|owner| {
        version(
            owner,
            &versions.surfaces,
            &head.surfaces,
            &current.surfaces,
            revisions,
        )
        .clone()
    })
    .collect::<Vec<_>>();
    let curves = owners_of(
        &delta.records.procedural_curves,
        &delta.records.curves,
        &after.curves,
        |curve| {
            curve
                .geometry
                .procedural_construction()
                .map(ProceduralCurveId::as_str)
        },
    )
    .map_err(|(procedural, owner)| match owner {
        None => format!("the procedural curve {procedural} has no unique owning curve"),
        Some(owner) => format!(
            "the curve {owner} of the change does not own its procedural curve {procedural}"
        ),
    })?
    .into_iter()
    .map(|owner| {
        version(
            owner,
            &versions.curves,
            &head.curves,
            &current.curves,
            revisions,
        )
        .clone()
    })
    .collect::<Vec<_>>();
    delta.records.surfaces.extend(surfaces);
    delta.records.curves.extend(curves);
    Ok(())
}

fn owners_of<'t, P: ArenaRecord, R: ArenaRecord>(
    procedurals: &[P],
    held: &[R],
    after: &'t [R],
    construction: impl Fn(&R) -> Option<&str>,
) -> Result<Vec<&'t R>, (String, Option<String>)> {
    if procedurals.is_empty() {
        return Ok(Vec::new());
    }
    let stated = {
        let mut owners = FastMap::<&str, bool>::default();
        for record in held {
            if let Some(construction) = construction(record) {
                owners
                    .entry(construction)
                    .and_modify(|unique| *unique = false)
                    .or_insert(true);
            }
        }
        owners
    };
    if procedurals
        .iter()
        .all(|procedural| stated.get(procedural.record_identity()) == Some(&true))
    {
        return Ok(Vec::new());
    }
    let mut owners = FastMap::<&str, Option<&'t R>>::default();
    for record in after {
        if let Some(construction) = construction(record) {
            owners
                .entry(construction)
                .and_modify(|owner| *owner = None)
                .or_insert(Some(record));
        }
    }
    let ids = held
        .iter()
        .map(ArenaRecord::record_identity)
        .collect::<FastSet<_>>();
    let mut out = Vec::new();
    for procedural in procedurals {
        let id = procedural.record_identity();
        if stated.get(id).copied().unwrap_or(false) {
            continue;
        }
        let Some(owner) = owners.get(id).copied().flatten() else {
            return Err((id.to_owned(), None));
        };
        if ids.contains(owner.record_identity()) {
            return Err((id.to_owned(), Some(owner.record_identity().to_owned())));
        }
        out.push(owner);
    }
    Ok(out)
}

enum HistoricalDiff<'a> {
    Slots(Slots),
    IdentityHead {
        active_count: i64,
        versions: &'a cadmpeg_asm::history::SlotVersions,
    },
}

pub(super) struct RevisionDiff<'a> {
    changed: Cow<'a, Slots>,
    historical: HistoricalDiff<'a>,
}

impl Default for RevisionDiff<'_> {
    fn default() -> Self {
        Self {
            changed: Cow::Owned(Slots::default()),
            historical: HistoricalDiff::Slots(Slots::default()),
        }
    }
}

impl<'a> RevisionDiff<'a> {
    pub(super) fn from_revisions(
        before: Option<&Revisions>,
        after: Option<&Revisions>,
        head: Option<&Revisions>,
    ) -> Self {
        let Some(after) = after else {
            return Self::default();
        };
        let (changed, historical) = after.changes(before, head);
        Self {
            changed: Cow::Owned(changed),
            historical: HistoricalDiff::Slots(historical),
        }
    }

    pub(super) fn from_delta(
        changed: &'a Slots,
        after: &'a cadmpeg_asm::history::SlotVersions,
        active_count: i64,
    ) -> Self {
        Self {
            changed: Cow::Borrowed(changed),
            historical: HistoricalDiff::IdentityHead {
                active_count,
                versions: after,
            },
        }
    }

    fn changed(&self) -> &Slots {
        self.changed.as_ref()
    }

    fn is_historical(&self, id: &str) -> bool {
        match &self.historical {
            HistoricalDiff::Slots(slots) => Self::contains(slots, id),
            HistoricalDiff::IdentityHead {
                active_count,
                versions,
            } => crate::history::body_closures::stable_ref(id).is_some_and(|slot| {
                versions
                    .get(slot)
                    .is_some_and(|rev| rev != slot || slot < 0 || slot >= *active_count)
            }),
        }
    }

    fn contains(slots: &Slots, id: &str) -> bool {
        crate::history::body_closures::stable_ref(id).is_some_and(|slot| slots.contains(slot))
    }
}

#[cfg(test)]
pub(super) fn step(
    before: &Topology,
    after: &Topology,
    head: &Topology,
    current: &Topology,
    _versions: &Versions<'_>,
    dirty: Option<Dirty<'_>>,
    delta: &mut StateDelta,
) -> Result<(), String> {
    let current_index = Current::new(current);
    let (versions, sparse) = Versions::new_sparse(head, &current_index);
    step_with_revisions(
        before,
        after,
        Geometry {
            head: &sparse,
            current,
        },
        &versions,
        &RevisionDiff::default(),
        dirty,
        delta,
    )
}
