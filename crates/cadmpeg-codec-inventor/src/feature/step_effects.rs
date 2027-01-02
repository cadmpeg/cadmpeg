// SPDX-License-Identifier: Apache-2.0
//! The effect of a feature's history step on the part solids
//! ([spec §13.10](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md#1310-feature-history-states)).
//!
//! A feature that stays native keeps an editable history only when the
//! importer knows what dropping it did to the part solids. The reader
//! classifies the step of each joined feature from the records the step
//! touched: the bulletin-board entries of the `state_after` state, read
//! forward from `state_before`. The class is stated on the native feature
//! as an option; a step the reader cannot read states no option.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_asm::history::content::{changes_attributes_only, same_content};
use cadmpeg_asm::history::EntityChange;
use cadmpeg_asm::sab::{Record, Token};
use cadmpeg_core::decode::{work_units, DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::identity_hash::FastBuildHasher;

use super::history_states::{Binding, Closed, Cut, FeatureHistoryState, StateReader, Walked};
use super::PmDcKernelEntityLink;
use crate::kernel::ActiveCarrier;

// resource-cap: MAX_STEP_EFFECT_WORK = 4
pub(crate) const MAX_STEP_EFFECT_WORK: usize = 1 << 22;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepEffect {
    AttributesOnly,
    MakesOrRemovesPartSolid,
    NoPartSolidTouched,
    ChangesSolid,
}

impl StepEffect {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::AttributesOnly => "attributes-only",
            Self::MakesOrRemovesPartSolid => "makes-or-removes-part-solid",
            Self::NoPartSolidTouched => "no-part-solid-touched",
            Self::ChangesSolid => "changes-solid",
        }
    }
}

/// The keys of the part solids: the entity identifiers of the kernel-entity
/// links that state kind 0 for the active carrier (spec §5.1).
pub(crate) fn part_solid_keys(
    links: &[PmDcKernelEntityLink],
    carrier: &ActiveCarrier,
) -> HashSet<i64> {
    let mut keys = HashSet::new();
    for link in links {
        if link.state != 0
            || !link.targets_carrier(carrier.segment_token.as_str(), carrier.record_ordinal)
        {
            continue;
        }
        keys.insert(i64::from(link.entity_id));
    }
    keys
}

fn body_key(record: &Record) -> Option<i64> {
    match record.chunk(1) {
        Some(Token::Long(key)) if *key >= 0 => Some(*key),
        _ => None,
    }
}

struct StepChange<'a> {
    change: EntityChange,
    slot: i64,
    before: Option<&'a Record>,
    after: Option<&'a Record>,
}

impl StepChange<'_> {
    fn changes_payload(&self) -> bool {
        self.before
            .zip(self.after)
            .is_none_or(|(before, after)| !same_content(before, after))
    }

    fn changes_attributes_only(&self) -> bool {
        self.before.is_some() == self.change.old_ref().is_some()
            && self.after.is_some() == self.change.new_ref().is_some()
            && changes_attributes_only(self.before, self.after)
    }
}

fn decide_record_level(steps: &[StepChange], part_keys: &HashSet<i64>) -> Option<StepEffect> {
    if steps.is_empty() {
        return None;
    }
    if steps.iter().all(StepChange::changes_attributes_only) {
        return Some(StepEffect::AttributesOnly);
    }
    for step in steps {
        let record = match step.change {
            EntityChange::Insert { .. } => step.after,
            EntityChange::Delete { .. } => step.before,
            EntityChange::Update { .. } => continue,
        };
        if let Some(record) = record {
            if super::naming_attribute::record_head(record) == "body"
                && body_key(record).is_some_and(|key| part_keys.contains(&key))
            {
                return Some(StepEffect::MakesOrRemovesPartSolid);
            }
        }
    }
    None
}

fn is_part_solid_body(
    revision: i64,
    archive: &HashMap<i64, Record>,
    part_keys: &HashSet<i64>,
) -> bool {
    archive.get(&revision).is_some_and(|record| {
        super::naming_attribute::record_head(record) == "body"
            && body_key(record).is_some_and(|key| part_keys.contains(&key))
    })
}

fn refresh_part_body(
    slot: i64,
    live: &mut HashSet<i64>,
    versions: &BTreeMap<i64, i64>,
    archive: &HashMap<i64, Record>,
    part_keys: &HashSet<i64>,
) -> bool {
    if versions
        .get(&slot)
        .is_some_and(|&revision| is_part_solid_body(revision, archive, part_keys))
    {
        live.insert(slot)
    } else {
        live.remove(&slot)
    }
}

struct PartReach {
    dense_mark: Vec<u32>,
    generation: u32,
    overflow: HashSet<i64, FastBuildHasher>,
    dangling: HashSet<i64, FastBuildHasher>,
    stack: Vec<i64>,
    len: usize,
    valid: bool,
}

impl PartReach {
    fn new(dense_len: usize) -> Self {
        Self {
            dense_mark: vec![0; dense_len],
            generation: 0,
            overflow: HashSet::default(),
            dangling: HashSet::default(),
            stack: Vec::new(),
            len: 0,
            valid: false,
        }
    }

    #[inline]
    fn contains(&self, slot: i64) -> bool {
        if let Ok(index) = usize::try_from(slot) {
            if let Some(&mark) = self.dense_mark.get(index) {
                return mark == self.generation;
            }
        }
        self.overflow.contains(&slot)
    }

    #[inline]
    fn insert(&mut self, slot: i64) -> bool {
        let inserted = if let Ok(index) = usize::try_from(slot) {
            if let Some(mark) = self.dense_mark.get_mut(index) {
                if *mark == self.generation {
                    false
                } else {
                    *mark = self.generation;
                    true
                }
            } else {
                self.overflow.insert(slot)
            }
        } else {
            self.overflow.insert(slot)
        };
        if inserted {
            self.len = self.len.saturating_add(1);
        }
        inserted
    }

    fn invalidate_for_undo(&mut self, changes: &[EntityChange], roots_changed: bool) {
        if !self.valid {
            return;
        }
        if roots_changed {
            self.valid = false;
            return;
        }
        for &change in changes {
            let dirty = match change {
                EntityChange::Insert { new } | EntityChange::Update { new, .. } => {
                    self.contains(new)
                }
                EntityChange::Delete { old } => self.dangling.contains(&old),
            };
            if dirty {
                self.valid = false;
                return;
            }
        }
    }

    fn rebuild(
        &mut self,
        roots: &HashSet<i64>,
        versions: &BTreeMap<i64, i64>,
        archive: &HashMap<i64, Record>,
    ) {
        match self.generation.checked_add(1) {
            Some(next) => self.generation = next,
            None => {
                self.dense_mark.fill(0);
                self.generation = 1;
            }
        }
        self.overflow.clear();
        self.dangling.clear();
        self.stack.clear();
        self.len = 0;
        for &root in roots {
            if self.insert(root) {
                self.stack.push(root);
            }
        }
        while let Some(slot) = self.stack.pop() {
            let Some(&revision) = versions.get(&slot) else {
                continue;
            };
            let Some(record) = archive.get(&revision) else {
                continue;
            };
            for token in record.chunks().skip(1) {
                if let Token::Ref(reference) = token {
                    let target = *reference;
                    if target < 0 {
                        continue;
                    }
                    if versions.contains_key(&target) {
                        if self.insert(target) {
                            self.stack.push(target);
                        }
                    } else {
                        self.dangling.insert(target);
                    }
                }
            }
        }
        self.valid = true;
    }
}

fn step_touches_after(steps: &[StepChange], in_reach: impl Fn(i64) -> bool) -> bool {
    steps.iter().any(|step| match step.change {
        EntityChange::Insert { .. } => in_reach(step.slot),
        EntityChange::Update { .. } => step.changes_payload() && in_reach(step.slot),
        EntityChange::Delete { .. } => false,
    })
}

fn step_deletes_before(steps: &[StepChange], in_reach: impl Fn(i64) -> bool) -> bool {
    steps
        .iter()
        .any(|step| matches!(step.change, EntityChange::Delete { .. }) && in_reach(step.slot))
}

#[cfg(test)]
fn decide_with_reach(
    steps: &[StepChange],
    reach_after: &HashSet<i64>,
    reach_before: &HashSet<i64>,
) -> StepEffect {
    if !step_touches_after(steps, |slot| reach_after.contains(&slot))
        && !step_deletes_before(steps, |slot| reach_before.contains(&slot))
    {
        StepEffect::NoPartSolidTouched
    } else {
        StepEffect::ChangesSolid
    }
}

pub(crate) fn classify(
    ctx: &DecodeContext<'_>,
    closed: &Closed<'_>,
    records: &[FeatureHistoryState],
    part_keys: &HashSet<i64>,
    work_cap: usize,
) -> Result<BTreeMap<String, StepEffect>, CodecError> {
    let mut out: BTreeMap<String, StepEffect> = BTreeMap::new();
    if part_keys.is_empty() {
        return Ok(out);
    }
    let candidates: Vec<(usize, u32)> = records
        .iter()
        .enumerate()
        .filter_map(
            |(index, record)| match (record.binding, record.state_after) {
                (Binding::Bound, Some(after)) if after.ordinal >= 1 => Some((index, after.ordinal)),
                _ => None,
            },
        )
        .collect();
    let Some(oldest) = candidates.iter().map(|&(_, ordinal)| ordinal).min() else {
        return Ok(out);
    };
    let Some(archive) = closed.archive() else {
        return Ok(out);
    };
    let wanted: HashSet<u32> = candidates.iter().map(|&(_, ordinal)| ordinal).collect();

    let work = WorkBudget::new(work_cap);
    let mut stepped: HashMap<u32, (&[EntityChange], Vec<Option<i64>>)> = HashMap::new();
    let walked = closed.walk_back_to(oldest, |state| {
        if !wanted.contains(&state.ordinal) {
            return Ok(());
        }
        let changes = &state.view.changes;
        if !work.charge_by(work_units(changes.len().max(1))) {
            return Err(Cut::Bounded);
        }
        let after = changes
            .iter()
            .map(|change| match change {
                EntityChange::Delete { .. } => None,
                _ => change
                    .new_ref()
                    .and_then(|slot| state.versions.get(&slot).copied()),
            })
            .collect();
        stepped.insert(state.ordinal, (changes, after));
        Ok(())
    })?;
    if walked == Walked::Bounded {
        let unread = candidates
            .iter()
            .filter(|(_, ordinal)| !stepped.contains_key(ordinal));
        closed.note_cut(StateReader::StepEffects, unread.count());
    }

    let mut residual: Vec<(usize, u32, Vec<StepChange>)> = Vec::new();
    for (index, ordinal) in &candidates {
        let Some((changes, revs)) = stepped.get(ordinal) else {
            continue;
        };
        let steps: Vec<StepChange> = changes
            .iter()
            .zip(revs.iter())
            .map(|(change, &after_revision)| {
                let slot = change.slot();
                let before = match change {
                    EntityChange::Insert { .. } => None,
                    _ => change.old_ref().and_then(|revision| archive.get(&revision)),
                };
                let after = after_revision.and_then(|revision| archive.get(&revision));
                StepChange {
                    change: *change,
                    slot,
                    before,
                    after,
                }
            })
            .collect();
        if let Some(effect) = decide_record_level(&steps, part_keys) {
            out.insert(records[*index].feature.clone(), effect);
        } else {
            residual.push((*index, *ordinal, steps));
        }
    }
    let mut oldest = None::<u32>;
    for &(_, ordinal, _) in &residual {
        let before = ordinal
            .checked_sub(1)
            .ok_or_else(|| CodecError::malformed("Inventor step-effect state ordinal underflow"))?;
        oldest = Some(oldest.map_or(before, |current| current.min(before)));
    }
    let Some(oldest) = oldest else {
        return Ok(out);
    };

    let mut by_after: HashMap<u32, Vec<usize>> = HashMap::new();
    let mut by_before: HashMap<u32, Vec<usize>> = HashMap::new();
    let mut has_after_candidate = Vec::new();
    let mut has_delete = Vec::new();
    for (pos, &(_, ordinal, ref steps)) in residual.iter().enumerate() {
        let before = ordinal
            .checked_sub(1)
            .ok_or_else(|| CodecError::malformed("Inventor step-effect state ordinal underflow"))?;
        by_after.entry(ordinal).or_default().push(pos);
        by_before.entry(before).or_default().push(pos);
        has_after_candidate.push(steps.iter().any(|step| match step.change {
            EntityChange::Insert { .. } => true,
            EntityChange::Update { .. } => step.changes_payload(),
            EntityChange::Delete { .. } => false,
        }));
        has_delete.push(
            steps
                .iter()
                .any(|step| matches!(step.change, EntityChange::Delete { .. })),
        );
    }

    let work = WorkBudget::new(work_cap);
    let mut after_touched: Vec<Option<bool>> = (0..residual.len()).map(|_| None).collect();
    let mut decided: Vec<bool> = (0..residual.len()).map(|_| false).collect();
    let mut live_part_bodies: Option<HashSet<i64>> = None;
    let mut previous_changes: Option<&[EntityChange]> = None;
    let mut reach = PartReach::new(usize::try_from(closed.active_count).unwrap_or(0));

    let walked = closed.walk_back_to(oldest, |state| {
        let roots = match (&mut live_part_bodies, previous_changes) {
            (None, _) => {
                if !work.charge_by(work_units(state.versions.len())) {
                    return Err(Cut::Bounded);
                }
                let initial = state
                    .versions
                    .iter()
                    .filter(|(_, &revision)| is_part_solid_body(revision, archive, part_keys))
                    .map(|(&slot, _)| slot)
                    .collect();
                reach.valid = false;
                live_part_bodies.insert(initial)
            }
            (Some(live), Some(changes)) => {
                if !work.charge_by(work_units(changes.len())) {
                    return Err(Cut::Bounded);
                }
                let mut roots_changed = false;
                for change in changes {
                    roots_changed |=
                        refresh_part_body(change.slot(), live, state.versions, archive, part_keys);
                }
                reach.invalidate_for_undo(changes, roots_changed);
                live
            }
            (Some(live), None) => live,
        };
        previous_changes = Some(&state.view.changes);

        let after_list = by_after.get(&state.ordinal).map_or(&[][..], Vec::as_slice);
        let before_list = by_before.get(&state.ordinal).map_or(&[][..], Vec::as_slice);
        if after_list.is_empty() && before_list.is_empty() {
            return Ok(());
        }
        if roots.is_empty() {
            reach.valid = false;
            return Ok(());
        }

        let need_reach = after_list.iter().any(|&pos| has_after_candidate[pos])
            || before_list
                .iter()
                .any(|&pos| after_touched[pos] == Some(false) && has_delete[pos]);
        if need_reach {
            if !reach.valid {
                reach.rebuild(roots, state.versions, archive);
            }
            if !work.charge_by(work_units(reach.len)) {
                return Err(Cut::Bounded);
            }
        }

        for &pos in after_list {
            let touched = if need_reach && has_after_candidate[pos] {
                step_touches_after(&residual[pos].2, |slot| reach.contains(slot))
            } else {
                false
            };
            after_touched[pos] = Some(touched);
        }

        for &pos in before_list {
            let Some(touched) = after_touched[pos] else {
                continue;
            };
            let effect = if touched {
                StepEffect::ChangesSolid
            } else if need_reach && has_delete[pos] {
                if step_deletes_before(&residual[pos].2, |slot| reach.contains(slot)) {
                    StepEffect::ChangesSolid
                } else {
                    StepEffect::NoPartSolidTouched
                }
            } else {
                StepEffect::NoPartSolidTouched
            };
            out.insert(records[residual[pos].0].feature.clone(), effect);
            decided[pos] = true;
        }
        Ok(())
    })?;
    if walked == Walked::Bounded {
        let unread = decided.iter().filter(|&&done| !done).count();
        closed.note_cut(StateReader::StepEffects, unread);
    }

    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(out.len()),
        "classify Inventor feature step effects",
    )?;
    Ok(out)
}

#[cfg(test)]
mod tests;
