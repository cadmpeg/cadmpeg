// SPDX-License-Identifier: Apache-2.0
//! Where stored geometry stands in for the features that a target cannot state
//! (docs/cadir-v11.md §3.4; docs/architecture.md, Parametric compilation model).
//!
//! A writer that meets a feature without a form in its target freezes the
//! timeline up to a boundary: it writes the geometry stored there and builds
//! the later features on it. A [`Timeline`] finds the boundaries that a document
//! can support, the smallest first, and a [`Boundary`] states what the freeze
//! holds and what stays live. The writer decides only whether its target can
//! build on stored geometry, and whether it can write what follows a boundary.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::decode::{ResourceLimit, ResourceLimits};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::queries::state_view::{
    evaluation_holds, is_usable_root, CurrentResult, ResolvedState,
};

/// What a feature does to the bodies of its timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// It can change them.
    Builds,
    /// It cannot: it is suppressed, or its operation makes no body.
    Keeps,
    /// It can, and the file states it in an editable form beside the stored
    /// geometry.
    Stated,
    /// It stands after the timeline marker.
    RolledBack,
}

impl Effect {
    /// The effect of the feature `id` of `ir` before the timeline marker, in
    /// `configuration`: a feature that is suppressed there, that makes no body
    /// or that places occurrences changes no body.
    #[must_use]
    pub fn of(ir: &CadIr, id: &FeatureId, configuration: Option<&ConfigurationId>) -> Self {
        let places = ir
            .design
            .features
            .iter()
            .find(|feature| feature.id == *id)
            .is_some_and(|feature| feature.definition.operation.places_occurrences());
        if places || ir.is_stateless(id, configuration).unwrap_or(false) {
            Self::Keeps
        } else {
            Self::Builds
        }
    }
}

/// One feature of a timeline.
#[derive(Debug, Clone, Copy)]
pub struct Step<'a> {
    /// The feature.
    pub feature: &'a FeatureId,
    /// What it does to the bodies.
    pub effect: Effect,
}

/// The features of one scope in the order in which they build it.
#[derive(Debug, Clone)]
pub struct Timeline<'a> {
    ir: &'a CadIr,
    scope: &'a ProductDefinitionId,
    configuration: Option<&'a ConfigurationId>,
    steps: Vec<Step<'a>>,
}

/// A place in a timeline where stored geometry replaces every feature before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Boundary {
    pub(crate) trigger: FeatureId,
    pub(crate) end: usize,
    pub(crate) frozen: Vec<FeatureId>,
    pub(crate) downstream: Vec<FeatureId>,
}

/// The geometry that a document stores for a boundary.
#[derive(Debug)]
pub enum Stored<'a> {
    /// The state of an evaluation.
    State(Box<ResolvedState>),
    /// The current geometry of the document.
    Current(&'a Topology),
}

/// Stored geometry that a file holds in place of features.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreezeCut {
    pub(crate) targets: Vec<NonBlankString>,
    pub(crate) boundary: Boundary,
}

impl Stored<'_> {
    /// The records of the geometry.
    #[must_use]
    pub fn topology(&self) -> &Topology {
        match self {
            Self::State(state) => state.records(),
            Self::Current(topology) => topology,
        }
    }
}

impl<'a> Timeline<'a> {
    /// The timeline `steps` of `scope` in `configuration`.
    #[must_use]
    pub fn new(
        ir: &'a CadIr,
        scope: &'a ProductDefinitionId,
        configuration: Option<&'a ConfigurationId>,
        steps: Vec<Step<'a>>,
    ) -> Self {
        Self {
            ir,
            scope,
            configuration,
            steps,
        }
    }

    /// The boundary behind the last feature before the timeline marker, for a
    /// target that builds no feature on stored geometry. `None` where the
    /// geometry is the result of no feature without an editable form.
    #[must_use]
    pub fn at_end(&self, refused: Option<usize>) -> Option<Boundary> {
        let end = self
            .steps
            .iter()
            .position(|step| step.effect == Effect::RolledBack)
            .unwrap_or(self.steps.len());
        self.boundary(refused, end)
    }

    /// The places at which a freeze can hold the feature at `refused` and the
    /// document has geometry on record, from the smallest. Reading them loads
    /// no stored state: a writer asks [`Self::stored`] only for a place behind
    /// which it can write the rest of the timeline, and gets nothing where the
    /// recorded state does not resolve.
    pub fn positions(&self, refused: usize) -> impl Iterator<Item = Boundary> + '_ {
        (refused..self.steps.len())
            .take_while(|&at| self.steps[at].effect != Effect::RolledBack)
            .filter(|&at| self.records_geometry(at))
            .filter_map(move |at| self.boundary(Some(refused), at.checked_add(1)?))
    }

    /// The geometry that the document stores for `boundary`, which
    /// [`Self::positions`] gave: the state after its last feature or after one
    /// that follows and changes no body, then the current geometry where that
    /// shows the same result.
    ///
    /// # Errors
    ///
    /// Yields the refusal of a chain of states past
    /// [`ResourceLimits::max_state_chain_depth`].
    pub fn stored(
        &self,
        boundary: &Boundary,
        limits: &ResourceLimits,
    ) -> Result<Vec<Stored<'a>>, ResourceLimit> {
        match boundary.end.checked_sub(1) {
            Some(at) => self.stored_after(at, limits),
            None => Ok(Vec::new()),
        }
    }

    /// Each of [`Self::positions`] with each geometry that
    /// [`Self::stored`] gives for it.
    ///
    /// # Errors
    ///
    /// As [`Self::stored`].
    pub fn boundaries<'s>(
        &'s self,
        refused: usize,
        limits: &'s ResourceLimits,
    ) -> impl Iterator<Item = Result<(Boundary, Stored<'a>), ResourceLimit>> + 's {
        self.positions(refused)
            .flat_map(move |boundary| match self.stored(&boundary, limits) {
                Ok(stored) => stored
                    .into_iter()
                    .map(|stored| Ok((boundary.clone(), stored)))
                    .collect(),
                Err(limit) => vec![Err(limit)],
            })
    }

    fn boundary(&self, refused: Option<usize>, end: usize) -> Option<Boundary> {
        let frozen = self.steps[..end]
            .iter()
            .filter(|step| step.effect == Effect::Builds)
            .map(|step| step.feature.clone())
            .collect::<Vec<_>>();
        let first = frozen.first()?;
        let trigger = refused
            .and_then(|at| self.steps.get(at))
            .map_or(first, |step| step.feature)
            .clone();
        Some(Boundary {
            trigger,
            end,
            frozen,
            downstream: self.steps[end..]
                .iter()
                .map(|step| step.feature.clone())
                .collect(),
        })
    }

    /// The positions after the feature at `at` and after each feature behind
    /// it that changes no body, which all hold one geometry.
    fn same_geometry(&self, at: usize) -> Vec<Position> {
        let same = at
            .checked_add(1)
            .and_then(|start| self.steps.get(start..))
            .into_iter()
            .flatten()
            .take_while(|step| step.effect == Effect::Keeps);
        std::iter::once(&self.steps[at])
            .chain(same)
            .map(|step| Position::After(Member::Feature(step.feature.clone())))
            .collect()
    }

    /// Whether the current geometry is the result at `positions`, those of
    /// [`Self::same_geometry`] of `at`.
    fn current_holds(&self, at: usize, positions: &[Position]) -> bool {
        at.checked_add(positions.len()) == Some(self.steps.len())
            && positions
                .last()
                .is_some_and(|last| current_is_after(self.ir, self.scope, self.configuration, last))
    }

    /// Whether the document has an evaluation of one of the positions behind
    /// the feature at `at`, or its current geometry is their result.
    fn records_geometry(&self, at: usize) -> bool {
        let positions = self.same_geometry(at);
        self.ir.design.evaluations.iter().any(|evaluation| {
            evaluation_holds(self.scope, self.configuration, evaluation)
                && matches!(&evaluation.of, Evaluated::State(of) if positions.contains(of))
        }) || self.current_holds(at, &positions)
    }

    /// The geometry stored after the feature at `at`, and after each feature
    /// behind it that changes no body.
    fn stored_after(
        &self,
        at: usize,
        limits: &ResourceLimits,
    ) -> Result<Vec<Stored<'a>>, ResourceLimit> {
        let positions = self.same_geometry(at);
        let state = self
            .ir
            .usable_state_at(self.scope, self.configuration, &positions, limits)?
            .map(|(_, state)| state)
            .filter(|state| {
                !state.records().bodies.is_empty()
                    && state.poses().is_empty()
                    && state.instance_bodies().is_empty()
            });
        let current = self.current_holds(at, &positions);
        Ok(state
            .map(|state| Stored::State(Box::new(state)))
            .into_iter()
            .chain(current.then_some(Stored::Current(&self.ir.geometry)))
            .collect())
    }
}

/// Whether the current geometry of the document is the unmoved result of
/// `scope` in `configuration` at `position`, and nothing else.
#[must_use]
pub fn current_is_after(
    ir: &CadIr,
    scope: &ProductDefinitionId,
    configuration: Option<&ConfigurationId>,
    position: &Position,
) -> bool {
    let Some(scope) = ir.design.scopes.iter().find(|held| {
        held.definition == *scope && held.active_configuration.as_ref() == configuration
    }) else {
        return false;
    };
    let bodies = &ir.geometry.bodies;
    ir.current_results_at(scope, std::slice::from_ref(position))
        .any(|result| {
            let CurrentResult::Stated(current) = result else {
                return false;
            };
            let mut held = current.bodies.iter().collect::<BTreeSet<_>>();
            is_usable_root(&ir.design, &scope.definition, configuration, current)
                && current.poses.is_empty()
                && !bodies.is_empty()
                && current.bodies.len() == bodies.len()
                && bodies.iter().all(|body| held.remove(&body.id))
        })
}

impl Boundary {
    /// The boundary around the features `frozen`, in whose results no other
    /// feature takes part.
    #[must_use]
    pub fn around(trigger: &FeatureId, frozen: Vec<FeatureId>) -> Self {
        Self {
            trigger: trigger.clone(),
            end: 0,
            frozen,
            downstream: Vec::new(),
        }
    }

    /// The feature that has no editable form in the file.
    #[must_use]
    pub fn trigger(&self) -> &FeatureId {
        &self.trigger
    }

    /// The number of steps of the timeline that the stored geometry replaces.
    #[must_use]
    pub fn end(&self) -> usize {
        self.end
    }

    /// The features whose result the stored geometry is, in timeline order.
    #[must_use]
    pub fn frozen(&self) -> &[FeatureId] {
        &self.frozen
    }

    /// The freeze that writes the geometry of this boundary as the target
    /// features `targets`.
    #[must_use]
    pub fn written_as(self, targets: Vec<NonBlankString>) -> FreezeCut {
        FreezeCut {
            targets,
            boundary: self,
        }
    }
}

impl FreezeCut {
    /// The features whose result the stored geometry is, in timeline order.
    #[must_use]
    pub fn frozen(&self) -> &[FeatureId] {
        &self.boundary.frozen
    }
}

#[cfg(test)]
mod tests;
