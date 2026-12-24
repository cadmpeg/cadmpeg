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

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use cadmpeg_asm::history::content::{changes_attributes_only, same_content};
use cadmpeg_asm::history::EntityChange;
use cadmpeg_asm::sab::{Record, Token};
use cadmpeg_core::decode::{work_units, DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;

use super::history_states::{Binding, Closed, Cut, FeatureHistoryState};
use super::PmDcKernelEntityLink;
use crate::kernel::ActiveCarrier;

/// Cap of work units the reach sets of one part's step effects inspect.
// resource-cap: MAX_STEP_EFFECT_WORK = 4
pub(crate) const MAX_STEP_EFFECT_WORK: usize = 1 << 22;

/// The classified effect of a feature's step on the part solids.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepEffect {
    /// Every record the step inserted or deleted is an attribute record, and
    /// every record it updated is an attribute record or equals its earlier
    /// revision in name and all payload fields but the attribute reference.
    AttributesOnly,
    /// The step inserted or deleted the `body` record of a part solid.
    MakesOrRemovesPartSolid,
    /// No record the step made, changed, or deleted belongs to the records a
    /// part solid reaches.
    NoPartSolidTouched,
    /// The step touched the records of a part solid in any other way. The
    /// reader does not separate a step that only divides faces from a step
    /// that changes the shape.
    ChangesSolid,
}

impl StepEffect {
    /// The option value that states the class on a native feature.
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
        if link.identity.segment_token.as_str() != carrier.segment_token.as_str()
            || link.header_value != 0
            || link.state != 0
            || !link.body.qualified()
            || link.body.record_ordinal() != Some(carrier.record_ordinal)
        {
            continue;
        }
        keys.insert(i64::from(link.entity_id));
    }
    keys
}

/// The body key of a `body` record: the nonnegative integer at payload
/// position 1.
fn body_key(record: &Record) -> Option<i64> {
    match record.chunk(1) {
        Some(Token::Long(key)) if *key >= 0 => Some(*key),
        _ => None,
    }
}

/// One change of a step with the records it reads.
struct StepChange<'a> {
    change: EntityChange,
    slot: i64,
    before: Option<&'a Record>,
    after: Option<&'a Record>,
}

impl StepChange<'_> {
    /// Whether an update changes any payload field but the attribute reference.
    fn changes_payload(&self) -> bool {
        self.before
            .zip(self.after)
            .is_none_or(|(before, after)| !same_content(before, after))
    }

    /// Whether the archive holds each revision that the change names, and the
    /// change is one of attribute data.
    fn changes_attributes_only(&self) -> bool {
        self.before.is_some() == self.change.old_ref().is_some()
            && self.after.is_some() == self.change.new_ref().is_some()
            && changes_attributes_only(self.before, self.after)
    }
}

/// The record-level classes: attribute-only steps and steps that make or
/// remove the body record of a part solid. `None` where the step needs the
/// reach sets of the part solids.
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
            if record.head() == "body"
                && body_key(record).is_some_and(|key| part_keys.contains(&key))
            {
                return Some(StepEffect::MakesOrRemovesPartSolid);
            }
        }
    }
    None
}

/// The reach of the part solids in one state: every slot a part-solid `body`
/// record leads to through references other than the first field. `None`
/// where the state holds no part-solid body record.
fn part_solid_reach(
    versions: &BTreeMap<i64, i64>,
    archive: &HashMap<i64, Record>,
    part_keys: &HashSet<i64>,
) -> Option<HashSet<i64>> {
    let mut seen = HashSet::new();
    let mut queue = VecDeque::new();
    for (&slot, &revision) in versions {
        let Some(record) = archive.get(&revision) else {
            continue;
        };
        if record.head() == "body"
            && body_key(record).is_some_and(|key| part_keys.contains(&key))
            && seen.insert(slot)
        {
            queue.push_back(slot);
        }
    }
    if seen.is_empty() {
        return None;
    }
    while let Some(slot) = queue.pop_front() {
        let Some(&revision) = versions.get(&slot) else {
            continue;
        };
        let Some(record) = archive.get(&revision) else {
            continue;
        };
        for token in record.chunks().skip(1) {
            if let Token::Ref(reference) = token {
                if *reference >= 0 && versions.contains_key(reference) && seen.insert(*reference) {
                    queue.push_back(*reference);
                }
            }
        }
    }
    Some(seen)
}

/// The class of a step whose record-level classes did not apply, from the
/// reach sets of the part solids before and after the step.
fn decide_with_reach(
    steps: &[StepChange],
    reach_after: &HashSet<i64>,
    reach_before: &HashSet<i64>,
) -> StepEffect {
    let touched_after = steps.iter().any(|step| match step.change {
        EntityChange::Insert { .. } => reach_after.contains(&step.slot),
        EntityChange::Update { .. } => step.changes_payload() && reach_after.contains(&step.slot),
        EntityChange::Delete { .. } => false,
    });
    let deleted_before = steps.iter().any(|step| {
        matches!(step.change, EntityChange::Delete { .. }) && reach_before.contains(&step.slot)
    });
    if !touched_after && !deleted_before {
        StepEffect::NoPartSolidTouched
    } else {
        StepEffect::ChangesSolid
    }
}

/// Classify the step of every joined feature. The map holds one entry per
/// feature whose step is read and classified, keyed by the feature's native
/// record id; a feature whose step is not read has no entry.
/// `work_cap` bounds the work units each walk charges.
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

    // First walk: the changes of each candidate state and the revision each
    // slot they touch holds in that state.
    let work = WorkBudget::new(work_cap);
    let mut stepped: HashMap<u32, (&[EntityChange], Vec<Option<i64>>)> = HashMap::new();
    closed.walk_back_to(oldest, |state| {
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

    // Record-level classes, then the reach sets of the remaining steps.
    let mut residual: Vec<(usize, u32, Vec<StepChange>)> = Vec::new();
    for (index, ordinal) in &candidates {
        let Some((changes, revs)) = stepped.get(ordinal) else {
            continue;
        };
        let steps: Vec<StepChange> = changes
            .iter()
            .zip(revs.iter())
            .map(|(change, &after_revision)| {
                let slot = change.new_ref().or_else(|| change.old_ref()).unwrap_or(-1);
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
    let Some(oldest) = residual.iter().map(|&(_, ordinal, _)| ordinal - 1).min() else {
        return Ok(out);
    };

    // Second walk: the reach of the part solids in the states the remaining
    // steps read.
    let mut needed: HashSet<u32> = HashSet::new();
    for &(_, ordinal, _) in &residual {
        needed.insert(ordinal);
        needed.insert(ordinal - 1);
    }
    let work = WorkBudget::new(work_cap);
    let mut reach: HashMap<u32, HashSet<i64>> = HashMap::new();
    closed.walk_back_to(oldest, |state| {
        if !needed.contains(&state.ordinal) {
            return Ok(());
        }
        if !work.charge_by(work_units(state.versions.len())) {
            return Err(Cut::Bounded);
        }
        if let Some(reached) = part_solid_reach(state.versions, archive, part_keys) {
            if !work.charge_by(work_units(reached.len())) {
                return Err(Cut::Bounded);
            }
            reach.insert(state.ordinal, reached);
        }
        Ok(())
    })?;

    for (index, ordinal, steps) in residual {
        let (Some(reach_after), Some(reach_before)) =
            (reach.get(&ordinal), reach.get(&(ordinal - 1)))
        else {
            continue;
        };
        out.insert(
            records[index].feature.clone(),
            decide_with_reach(&steps, reach_after, reach_before),
        );
    }
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(out.len()),
        "classify Inventor feature step effects",
    )?;
    Ok(out)
}

#[cfg(test)]
mod tests;
