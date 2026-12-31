// SPDX-License-Identifier: Apache-2.0
//! Removing a member from its container (§4).
//!
//! Removal deletes the member with what it owns: the members under a
//! container, the sketches, sheets, parameters, and programs their features
//! and containers own, and the overrides keyed by a deleted record. It
//! refuses where a record it keeps names a deleted record by id, and where a
//! deleted feature creates an occurrence. It marks
//! `Stale` the states that depend on the removal, deletes the evaluations
//! keyed by a deleted member, and rebases what was based on them. In an
//! ordered container every other position that names a deleted member
//! retargets to the position before the member; in an unordered container
//! the result only a deleted member produced is removed with the model-class
//! records that target only it.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::design::container::{Container, Rollback};
use crate::design::evaluation::{StateBase, StateContent, StateDelta};
use crate::design::feature::FeatureOperation;
use crate::design::ids::FeatureId;
use crate::design::ids::{ContainerId, EvaluationId};
use crate::design::ops::assembly::{creating_features, Namer};
use crate::design::refs::{Evaluated, Member, Position, StateRef};
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::nodes::Nodes;
use crate::presentation::PresentationLayer;
use crate::process::state::{ProcessBase, ProcessContent};
use crate::products::RepresentationContent;
use crate::queries::entities::{compose, ids};
use crate::queries::history::{currents, ContainerOrder, DependencyNode, Graph, History, Step};
use crate::queries::history::{visit_owned_by_features, MemberOwner};
use crate::queries::listed::ListedBodies;
use crate::queries::visits::{
    as_a, clear_resolved, ids_of, names_deleted, re_anchor, retarget, targets, Target,
};
use crate::queries::{malformed, EditError};
use crate::schema::ArenaRecord;
use crate::CadIr;

/// What a removal does with each arena of a document.
pub(crate) trait Arenas {
    fn arena<T: Nodes + ArenaRecord + Clone + serde::Serialize + serde::de::DeserializeOwned>(
        &mut self,
        home: &'static str,
        class: &'static str,
        records: &mut Vec<T>,
    );
}

macro_rules! visit_arenas {
    ($($field:ident: $ty:ty, $class:ident, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        pub(crate) fn each_arena(ir: &mut CadIr, visit: &mut impl Arenas) {
            $(visit.arena(stringify!($home), stringify!($class), &mut ir.$home.$field);)*
        }
    };
}
crate::document::classified_arena_registry!(visit_arenas);

/// Removes the model-class records whose every target is deleted, and the
/// deleted items of a presentation layer.
struct DeleteTargets<'a> {
    lost: &'a BTreeSet<String>,
    states: &'a HashSet<StateRef>,
    stored: &'a BTreeSet<String>,
    gone: BTreeSet<String>,
}

impl DeleteTargets<'_> {
    fn deleted(&self, target: &Target) -> bool {
        target.deleted(self.lost, self.states)
    }
}

impl Arenas for DeleteTargets<'_> {
    fn arena<T: Nodes + ArenaRecord + Clone + serde::Serialize + serde::de::DeserializeOwned>(
        &mut self,
        home: &'static str,
        class: &'static str,
        records: &mut Vec<T>,
    ) {
        if home != "model" || class != "model" {
            return;
        }
        records.retain_mut(|record| {
            if let Some(layer) = as_a::<PresentationLayer>(record) {
                layer
                    .items
                    .retain(|item| !targets(item).iter().any(|target| self.deleted(target)));
                return true;
            }
            let found = targets(record);
            let id = record.record_identity();
            let deleted = self.stored.contains(id)
                || (!found.is_empty() && found.iter().all(|target| self.deleted(target)));
            if deleted {
                self.gone.insert(id.to_owned());
            }
            !deleted
        });
    }
}

/// The records that name a deleted record: every record of the design and the
/// process, and the model-class records.
struct Referring<'a> {
    gone: &'a BTreeSet<String>,
    lost: &'a BTreeSet<String>,
    found: BTreeSet<String>,
}

impl Arenas for Referring<'_> {
    fn arena<T: Nodes + ArenaRecord + Clone + serde::Serialize + serde::de::DeserializeOwned>(
        &mut self,
        home: &'static str,
        class: &'static str,
        records: &mut Vec<T>,
    ) {
        let none = BTreeSet::new();
        let lost = match home {
            "design" | "process" => &none,
            "model" if class == "model" => self.lost,
            _ => return,
        };
        for record in records {
            if names_deleted(record, self.gone, lost) {
                self.found.insert(record.record_identity().to_owned());
            }
        }
    }
}

struct Removal {
    features: BTreeSet<FeatureId>,
    records: BTreeSet<String>,
    positions: Vec<Position>,
}

impl Removal {
    fn names(&self, at: &Position) -> bool {
        self.positions.contains(at)
    }
}

impl CadIr {
    fn removal(&self, history: &History, member: &Member) -> Removal {
        let members: BTreeSet<Member> = history.members_under(member).into_iter().collect();
        let mut features = BTreeSet::new();
        let mut containers: BTreeSet<ContainerId> = BTreeSet::new();
        for member in &members {
            match member {
                Member::Feature(feature) => {
                    features.insert(feature.clone());
                }
                Member::Container(container) => {
                    containers.insert(container.clone());
                }
            }
        }
        let design = &self.design;
        let mut records: BTreeSet<String> = features
            .iter()
            .map(|feature| feature.as_str().to_owned())
            .chain(
                containers
                    .iter()
                    .map(|container| container.as_str().to_owned()),
            )
            .collect();
        visit_owned_by_features(design, |_, id, owner| {
            let owned = matches!(owner, Some(MemberOwner::Feature(feature)) if features.contains(feature))
                || matches!(owner, Some(MemberOwner::Container(container)) if containers.contains(container));
            if owned {
                records.insert(id.to_owned());
            }
        });
        let positions = members
            .iter()
            .map(|member| Position::After(member.clone()))
            .chain(
                containers
                    .iter()
                    .map(|container| Position::Start(container.clone())),
            )
            .collect();
        Removal {
            features,
            records,
            positions,
        }
    }

    /// Refuses a removal that deletes the creating feature of an occurrence
    /// (§6.7, Existence).
    fn refuse_created_occurrences(
        &self,
        history: &History,
        member: &Member,
        removal: &Removal,
    ) -> Result<(), EditError> {
        let not_before: BTreeSet<FeatureId> = history.features_from(member).into_iter().collect();
        let mut created: BTreeMap<&FeatureId, Vec<OccurrenceId>> = BTreeMap::new();
        for (occurrence, (namer, creating)) in creating_features(&self.design.features) {
            let kept_before = namer == Namer::Placement
                && creating
                    .iter()
                    .any(|feature| !not_before.contains(*feature));
            let deleted = creating
                .into_iter()
                .find(|feature| removal.features.contains(*feature));
            if let (Some(feature), false) = (deleted, kept_before) {
                created.entry(feature).or_default().push(occurrence.clone());
            }
        }
        match created.pop_first() {
            Some((feature, occurrences)) => Err(EditError::CreatesOccurrences {
                feature: feature.clone(),
                occurrences,
            }),
            None => Ok(()),
        }
    }

    #[doc(hidden)]
    pub fn remove_member(&mut self, member: &Member) -> Result<(), EditError> {
        let history = History::new(&self.design);
        let step = history
            .path(member)
            .and_then(<[Step]>::last)
            .cloned()
            .ok_or_else(|| EditError::NotAMember(member.clone()))?;
        let unstated = history.members_under(member).into_iter().find_map(|under| {
            let Member::Container(container) = under else {
                return None;
            };
            let (order, _) = history.members(container.as_str())?;
            (*order == ContainerOrder::Unstated).then_some(container)
        });
        if let Some(container) = unstated {
            return Err(EditError::Unstated(container.as_str().to_owned()));
        }
        let removal = self.removal(&history, member);
        self.refuse_created_occurrences(&history, member, &removal)?;
        let held = self.held_listed_bodies();
        let stale = if step.order == ContainerOrder::Ordered {
            self.features_after_edit(&history, member)?
        } else {
            Graph::new(&self.design, &history)
                .dependents(
                    &history,
                    &currents(&self.design),
                    removal
                        .features
                        .iter()
                        .cloned()
                        .map(DependencyNode::Feature),
                )
                .features
        };
        self.mark_states_stale(&history, &stale);
        let before = if step.order == ContainerOrder::Ordered {
            Some(
                history
                    .entering(&step)
                    .ok_or_else(|| EditError::NotAMember(member.clone()))?,
            )
        } else {
            None
        };
        let own = match member {
            Member::Feature(_) => Some(Position::After(member.clone())),
            Member::Container(_) => None,
        };
        let doomed: Vec<(ProductDefinitionId, Position)> = self
            .design
            .scopes
            .iter()
            .flat_map(|scope| {
                scope
                    .current
                    .iter()
                    .map(move |current| (scope.definition.clone(), current.at.clone()))
            })
            .filter(|(_, at)| removal.names(at) && (before.is_none() || own.as_ref() != Some(at)))
            .collect();
        for (scope, at) in &doomed {
            self.rebase_off_current(scope, at)?;
        }
        let keyed: Vec<(EvaluationId, StateRef)> = self
            .design
            .evaluations
            .iter()
            .filter(|evaluation| match &evaluation.of {
                Evaluated::State(at) => removal.names(at),
                Evaluated::Tool(feature) => removal.features.contains(feature),
            })
            .map(|evaluation| {
                (
                    evaluation.id.clone(),
                    StateRef {
                        configuration: evaluation.configuration.clone(),
                        of: evaluation.of.clone(),
                    },
                )
            })
            .collect();
        let mut gone = removal.records.clone();
        let mut states = HashSet::new();
        for (id, state) in keyed {
            self.delete_evaluation(&id)?;
            gone.insert(id.as_str().to_owned());
            states.insert(state);
        }
        let lost = self.delete_current_states(&doomed)?;
        let from = &removal.positions;
        match &before {
            Some(before) => {
                retarget(&mut self.design, from, before)?;
                retarget(&mut self.process, from, before)?;
                retarget(&mut self.model, from, before)?;
            }
            None => {
                re_anchor(&mut self.design, from)?;
                re_anchor(&mut self.process, from)?;
            }
        }
        let stored: BTreeSet<String> = if step.order == ContainerOrder::Ordered {
            BTreeSet::new()
        } else {
            self.design
                .features
                .iter()
                .filter(|feature| removal.features.contains(&feature.id))
                .filter_map(|feature| match &feature.definition.operation {
                    FeatureOperation::Stored { tessellations, .. } => Some(tessellations),
                    _ => None,
                })
                .flatten()
                .map(|tessellation| tessellation.as_str().to_owned())
                .collect()
        };
        gone.extend(self.delete_model_targets(&lost, &states, &stored));
        let cleared: BTreeSet<String> = lost.union(&removal.records).cloned().collect();
        clear_resolved(&mut self.design, &cleared)?;
        clear_resolved(&mut self.process, &cleared)?;
        self.clean_names(&removal.records);
        self.delete_records(&removal);
        self.unlist_bodies(&held);
        self.leave_container(member, &step)?;
        let referring = self.referring(&gone, &lost);
        if !referring.is_empty() {
            return Err(EditError::Referenced(referring));
        }
        Ok(())
    }

    pub(super) fn rebase_off_current(
        &mut self,
        scope: &ProductDefinitionId,
        at: &Position,
    ) -> Result<(), EditError> {
        let Some(held) = self.design.design_scope(scope) else {
            return Ok(());
        };
        let place = held.current_place(at).map_err(|_| {
            malformed(format_args!(
                "scope {scope} holds two current states at {at:?}"
            ))
        })?;
        let Some(current) = place.map(|place| &held.current[place]) else {
            return Ok(());
        };
        let extent = self.extent(scope, current)?.delta();
        let based = StateBase::Current(at.clone());
        let empty = BTreeSet::new();
        for evaluation in &mut self.design.evaluations {
            if &evaluation.scope != scope {
                continue;
            }
            if let Some(StateContent { base, delta }) = &mut evaluation.content {
                if *base == based {
                    *delta = compose(&extent, delta, &empty);
                    *base = StateBase::Empty;
                }
            }
        }
        for state in &mut self.process.states {
            if let Some(ProcessContent { base, delta }) = &mut state.content {
                if *base == ProcessBase::Design(based.clone()) {
                    *delta = compose(&extent, delta, &empty);
                    *base = ProcessBase::Design(StateBase::Empty);
                }
            }
        }
        Ok(())
    }

    fn delete_evaluation(&mut self, id: &EvaluationId) -> Result<(), EditError> {
        let Some(at) = self
            .design
            .evaluations
            .iter()
            .position(|evaluation| &evaluation.id == id)
        else {
            return Ok(());
        };
        let removed = self.design.evaluations.remove(at);
        let Some(content) = removed.content else {
            return Ok(());
        };
        let base_ids = ids(&self.base_state(&removed.scope, &content.base)?.records);
        let based = StateBase::Evaluation(id.clone());
        for evaluation in &mut self.design.evaluations {
            let Some(StateContent { base, delta }) = &mut evaluation.content else {
                continue;
            };
            if *base == based {
                *delta = compose(&content.delta, delta, &base_ids);
                base.clone_from(&content.base);
            }
        }
        for state in &mut self.process.states {
            let Some(ProcessContent { base, delta }) = &mut state.content else {
                continue;
            };
            if *base == ProcessBase::Design(based.clone()) {
                *delta = compose(&content.delta, delta, &base_ids);
                *base = ProcessBase::Design(content.base.clone());
            }
        }
        Ok(())
    }

    fn delete_current_states(
        &mut self,
        doomed: &[(ProductDefinitionId, Position)],
    ) -> Result<BTreeSet<String>, EditError> {
        if doomed.is_empty() {
            return Ok(BTreeSet::new());
        }
        let mut leaving_bodies: BTreeSet<BodyId> = BTreeSet::new();
        for scope in &mut self.design.scopes {
            scope.current.retain(|current| {
                let deleted = doomed
                    .iter()
                    .any(|(definition, at)| *definition == scope.definition && *at == current.at);
                if deleted {
                    leaving_bodies.extend(current.bodies.iter().cloned());
                }
                !deleted
            });
        }
        let leaving = self.reached_only_by(&leaving_bodies)?;
        self.drop_current_records(&leaving);
        Ok(leaving)
    }

    fn delete_model_targets(
        &mut self,
        lost: &BTreeSet<String>,
        states: &HashSet<StateRef>,
        stored: &BTreeSet<String>,
    ) -> BTreeSet<String> {
        let mut visit = DeleteTargets {
            lost,
            states,
            stored,
            gone: BTreeSet::new(),
        };
        if !(lost.is_empty() && states.is_empty() && stored.is_empty()) {
            each_arena(self, &mut visit);
        }
        visit.gone
    }

    /// In the current geometry's table and in every kept state's table, a
    /// name entry whose name mentions a deleted record loses the name and
    /// keeps its `native`; an entry left with neither is removed (§5.7).
    fn clean_names(&mut self, records: &BTreeSet<String>) {
        let none = BTreeSet::new();
        let mut table = BTreeMap::new();
        for (entity, entry) in self.design.names.entries() {
            let mut entry = entry.clone();
            if let Some(name) = &entry.name {
                if names_deleted(name, records, &none) {
                    entry.name = None;
                }
            }
            if entry.name.is_some() || entry.native.is_some() {
                table.insert(entity.clone(), entry);
            }
        }
        self.design.names = table.into();
        let deltas =
            self.design
                .evaluations
                .iter_mut()
                .filter_map(|evaluation| {
                    evaluation
                        .content
                        .as_mut()
                        .map(|content| &mut content.delta)
                })
                .chain(
                    self.process.states.iter_mut().filter_map(|state| {
                        state.content.as_mut().map(|content| &mut content.delta)
                    }),
                );
        for delta in deltas {
            clean_delta_names(delta, records);
        }
    }

    fn unlist_bodies(&mut self, held: &ListedBodies) {
        let kept = self.held_listed_bodies();
        for definition in &mut self.model.product_definitions {
            let id = &definition.id;
            for representation in definition.representations.iter_mut().flatten() {
                if let Some(RepresentationContent::Listed(listed)) = &mut representation.content {
                    listed.bodies.retain(|body| {
                        let entry = (id.clone(), body.clone());
                        kept.contains(&entry) || !held.contains(&entry)
                    });
                }
            }
        }
    }

    fn delete_records(&mut self, removal: &Removal) {
        let gone = |id: &str| removal.records.contains(id);
        let design = &mut self.design;
        design
            .containers
            .retain(|container| !gone(container.id().as_str()));
        design.features.retain(|feature| !gone(feature.id.as_str()));
        for definition in &mut self.model.product_definitions {
            for representation in definition.representations.iter_mut().flatten() {
                if let Some(RepresentationContent::Listed(listed)) = &mut representation.content {
                    listed.features.retain(|feature| !gone(feature.as_str()));
                }
            }
        }
        design.sketches.retain(|sketch| !gone(sketch.id.as_str()));
        design
            .sketch_entities
            .retain(|entity| !gone(entity.id.as_str()));
        design
            .sketch_constraints
            .retain(|constraint| !gone(constraint.id.as_str()));
        design
            .spatial_sketches
            .retain(|sketch| !gone(sketch.id.as_str()));
        design
            .spatial_sketch_entities
            .retain(|entity| !gone(entity.id.as_str()));
        design
            .spatial_sketch_constraints
            .retain(|constraint| !gone(constraint.id.as_str()));
        design
            .parameters
            .retain(|parameter| !gone(parameter.id.as_str()));
        design.spreadsheets.retain(|sheet| !gone(sheet.id.as_str()));
        design.programs.retain(|program| !gone(program.id.as_str()));
        let overrides = design
            .configurations
            .iter_mut()
            .map(|configuration| &mut configuration.overrides)
            .chain(
                design
                    .arrangements
                    .iter_mut()
                    .map(|arrangement| &mut arrangement.overrides),
            );
        for overrides in overrides {
            overrides
                .parameters
                .retain(|parameter, _| !gone(parameter.as_str()));
            overrides
                .features
                .retain(|feature, _| !gone(feature.as_str()));
        }
        for scope in &mut design.scopes {
            for occurrence in scope.occurrences.values_mut() {
                occurrence
                    .parameters
                    .retain(|parameter, _| !gone(parameter.as_str()));
            }
        }
    }

    fn leave_container(&mut self, member: &Member, step: &Step) -> Result<(), EditError> {
        let record = self
            .design
            .containers
            .iter_mut()
            .find(|candidate| candidate.id() == &step.container)
            .ok_or_else(|| EditError::NotAMember(member.clone()))?;
        match record {
            Container::Ordered {
                members,
                folders,
                rollback,
                ..
            } => {
                if *rollback == Some(Rollback::Before(member.clone())) {
                    *rollback = Some(match members.get(step.index + 1) {
                        Some(next) => Rollback::Before(next.clone()),
                        None => Rollback::End,
                    });
                }
                members.remove(step.index);
                let at = u32::try_from(step.index).map_err(malformed)?;
                folders.retain_mut(|folder| folder.remove_member(at));
            }
            Container::Unordered { members, .. } => {
                members.remove(member);
            }
            Container::Unstated { id, .. } => {
                return Err(EditError::Unstated(id.as_str().to_owned()));
            }
        }
        Ok(())
    }

    fn referring(&mut self, gone: &BTreeSet<String>, lost: &BTreeSet<String>) -> Vec<String> {
        let mut visit = Referring {
            gone,
            lost,
            found: BTreeSet::new(),
        };
        each_arena(self, &mut visit);
        let none = BTreeSet::new();
        for (entity, entry) in self.design.names.entries() {
            let mut named = (entity.clone(), entry.clone());
            if names_deleted(&named, gone, &none) {
                visit.found.extend(ids_of(&mut named.0).pop());
            }
        }
        visit.found.into_iter().collect()
    }
}

fn clean_delta_names(delta: &mut StateDelta, records: &BTreeSet<String>) {
    let none = BTreeSet::new();
    for entry in delta.names.values_mut() {
        let Some(set) = entry else {
            continue;
        };
        if let Some(name) = &set.name {
            if names_deleted(name, records, &none) {
                set.name = None;
            }
        }
        if set.name.is_none() && set.native.is_none() {
            *entry = None;
        }
    }
}
