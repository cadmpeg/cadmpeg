// SPDX-License-Identifier: Apache-2.0
//! The structured names that each state of a part can hold (§5.7, Order).
//!
//! A stored face list can name a feature that the state with the face does not
//! depend on: a sheet-metal row of the feature tree, a flat pattern, or a
//! feature that the shared timeline puts after the state. A name that mentions
//! such a feature, at any depth, is not stated there, and the entry keeps the
//! source's own name. The list states no other maker: a single hop holds one
//! producer, and each list of a merged face is the identity of one of the
//! faces it merged.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use cadmpeg_check::validate::StateDependencies;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NamedCount;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::evaluation::{Evaluation, StateBase};
use cadmpeg_ir::design::ids::{EvaluationId, FeatureId};
use cadmpeg_ir::design::names::{NameEntry, NameTable, TopoName};
use cadmpeg_ir::design::refs::{EntityRef, Evaluated};
use cadmpeg_ir::document::{CadIr, Design};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::SldprtLossCode;

/// The features that a state depends on. `None` where the design does not
/// state them, and every name then stays.
type Depended<'a> = Option<Rc<HashSet<&'a str>>>;

pub(in crate::design_v11) fn entry_count(design: &Design) -> Option<usize> {
    let deltas = design
        .evaluations
        .iter()
        .filter_map(|evaluation| evaluation.content.as_ref())
        .try_fold(0_usize, |acc, content| {
            acc.checked_add(content.delta.names.len())
        })?;
    design.names.entries().len().checked_add(deltas)
}

/// Keeps in each name table of `design` the structured names that mention only
/// features their state depends on. Returns a loss for each configuration that
/// states a name as a native name only.
pub(in crate::design_v11) fn settle(
    ctx: &DecodeContext<'_>,
    design: &mut Design,
) -> Result<Vec<LossNote>, CodecError> {
    let mut losses = Vec::new();
    if entry_count(design) == Some(0) {
        return Ok(losses);
    }
    let mut table = std::mem::take(&mut design.names).into_entries();
    let mut evaluations = std::mem::take(&mut design.evaluations);
    let mut ir = CadIr::empty();
    ir.design = std::mem::take(design);
    let places = evaluations
        .iter()
        .map(|evaluation| evaluation.of.clone())
        .collect::<Vec<_>>();
    {
        let order = StateDependencies::new(ctx, &ir)?;
        let depended = places
            .iter()
            .map(|of| match of {
                Evaluated::State(at) => order.features(at),
                Evaluated::Tool(_) => None,
            })
            .collect::<Vec<_>>();
        let current = ir
            .design
            .scopes
            .iter()
            .flat_map(|scope| &scope.current)
            .next()
            .and_then(|current| order.features(&current.at));

        let mut on_current = Vec::new();
        let mut on_empty = Vec::new();
        let mut on_state = HashMap::<EvaluationId, Vec<usize>>::new();
        for (index, evaluation) in evaluations.iter().enumerate() {
            match evaluation.content.as_ref().map(|content| &content.base) {
                Some(StateBase::Current(_)) => on_current.push(index),
                Some(StateBase::Empty) => on_empty.push(index),
                Some(StateBase::Evaluation(base)) => {
                    on_state.entry(base.clone()).or_default().push(index);
                }
                None => {}
            }
        }

        let mut chains = Chains {
            evaluations: &mut evaluations,
            depended,
            on_state,
        };
        let mut withheld = BTreeSet::new();
        let held = on_current
            .into_iter()
            .map(|index| (index, Names::held(&table, current.clone())))
            .collect::<Vec<_>>();
        table.retain(|_, entry| withhold(entry, &current, &mut withheld));
        for (index, names) in held {
            chains.follow(index, names, &mut withheld);
        }
        losses.extend(note(
            "The current model and the stored states based on it",
            &withheld,
        ));
        for index in on_empty {
            let mut withheld = BTreeSet::new();
            chains.follow(index, Names::default(), &mut withheld);
            let of = match &chains.evaluations[index].configuration {
                Some(configuration) => {
                    format!("The stored states of configuration {configuration}")
                }
                None => "The stored states".to_owned(),
            };
            losses.extend(note(&of, &withheld));
        }
    }
    *design = ir.design;
    design.names = NameTable::from(table);
    design.evaluations = evaluations;
    Ok(losses)
}

fn note(states: &str, withheld: &BTreeSet<FeatureId>) -> Option<LossNote> {
    (!withheld.is_empty()).then(|| {
        SldprtLossCode::DesignStateNameNative.note(format!(
            "{states} keep only the native name of each entity whose name mentions a feature \
             that its state does not depend on: {}",
            NamedCount::of(withheld)
        ))
    })
}

struct Chains<'e, 'a> {
    evaluations: &'e mut [Evaluation],
    depended: Vec<Depended<'a>>,
    on_state: HashMap<EvaluationId, Vec<usize>>,
}

impl<'a> Chains<'_, 'a> {
    /// Settles the evaluation `index`, whose base holds `names`, and each
    /// evaluation that rests on it.
    fn follow(&mut self, index: usize, names: Names<'a>, withheld: &mut BTreeSet<FeatureId>) {
        let mut open = vec![(index, names)];
        while let Some((index, mut names)) = open.pop() {
            let evaluation = &mut self.evaluations[index];
            if let Some(content) = &mut evaluation.content {
                names.advance(
                    self.depended[index].clone(),
                    &mut content.delta.names,
                    withheld,
                );
            }
            let mut next = self.on_state.remove(&evaluation.id).unwrap_or_default();
            if let Some(last) = next.pop() {
                open.extend(next.into_iter().map(|index| (index, names.clone())));
                open.push((last, names));
            }
        }
    }
}

/// The names of one state as the source lists give them, before those that the
/// state cannot hold are withheld.
#[derive(Clone, Default)]
struct Names<'a> {
    listed: BTreeMap<EntityRef, NameEntry>,
    by_feature: HashMap<FeatureId, BTreeSet<EntityRef>>,
    depended: Depended<'a>,
}

impl<'a> Names<'a> {
    fn held(table: &BTreeMap<EntityRef, NameEntry>, depended: Depended<'a>) -> Self {
        let mut names = Self {
            depended,
            ..Self::default()
        };
        for (entity, entry) in table {
            names.list(entity, Some(entry.clone()));
        }
        names
    }

    /// Replaces the entry of `entity`, and returns the one before.
    fn list(&mut self, entity: &EntityRef, next: Option<NameEntry>) -> Option<NameEntry> {
        let previous = self.listed.remove(entity);
        for feature in mentioned(previous.as_ref()) {
            if let Some(entities) = self.by_feature.get_mut(feature) {
                entities.remove(entity);
            }
        }
        for feature in mentioned(next.as_ref()) {
            self.by_feature
                .entry(feature.clone())
                .or_default()
                .insert(entity.clone());
        }
        if let Some(next) = next {
            self.listed.insert(entity.clone(), next);
        }
        previous
    }

    /// Goes to the state that `delta` gives and that depends on `depended`.
    /// `delta` then also restates each inherited entry whose name only one of
    /// the two states can hold.
    fn advance(
        &mut self,
        depended: Depended<'a>,
        delta: &mut BTreeMap<EntityRef, Option<NameEntry>>,
        withheld: &mut BTreeSet<FeatureId>,
    ) {
        let changes = std::mem::take(delta);
        let base = std::mem::replace(&mut self.depended, depended);
        let mut unseen = BTreeSet::new();
        let crossed = self
            .by_feature
            .iter()
            .filter(|(feature, _)| depends(&base, feature) != depends(&self.depended, feature))
            .flat_map(|(_, entities)| entities)
            .filter(|entity| !changes.contains_key(*entity))
            .collect::<BTreeSet<_>>();
        for entity in crossed {
            let entry = self.listed.get(entity);
            let before = settled(entry, &base, &mut unseen);
            let after = settled(entry, &self.depended, withheld);
            if before != after {
                delta.insert(entity.clone(), after);
            }
        }
        for (entity, next) in changes {
            let after = settled(next.as_ref(), &self.depended, withheld);
            let previous = self.list(&entity, next);
            let before = settled(previous.as_ref(), &base, &mut unseen);
            if before != after {
                delta.insert(entity, after);
            }
        }
    }
}

fn mentioned(entry: Option<&NameEntry>) -> impl Iterator<Item = &FeatureId> {
    entry
        .and_then(|entry| entry.name.as_ref())
        .into_iter()
        .flat_map(TopoName::features)
}

fn depends(depended: &Depended<'_>, feature: &FeatureId) -> bool {
    depended
        .as_ref()
        .is_none_or(|features| features.contains(feature.as_str()))
}

fn settled(
    entry: Option<&NameEntry>,
    depended: &Depended<'_>,
    withheld: &mut BTreeSet<FeatureId>,
) -> Option<NameEntry> {
    let mut entry = entry?.clone();
    withhold(&mut entry, depended, withheld).then_some(entry)
}

/// Takes the name from `entry` where it mentions a feature outside `depended`,
/// and adds each such feature to `withheld`. Returns whether the entry still
/// holds a name or a native name.
fn withhold(
    entry: &mut NameEntry,
    depended: &Depended<'_>,
    withheld: &mut BTreeSet<FeatureId>,
) -> bool {
    let outside = mentioned(Some(&*entry))
        .filter(|feature| !depends(depended, feature))
        .cloned()
        .collect::<Vec<_>>();
    if !outside.is_empty() {
        entry.name = None;
        withheld.extend(outside);
    }
    entry.name.is_some() || entry.native.is_some()
}

#[cfg(test)]
mod tests;
