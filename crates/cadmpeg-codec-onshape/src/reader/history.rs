// SPDX-License-Identifier: Apache-2.0
//! What the features of a Part Studio state for the features after them.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::Model;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::scalar::Length;

use super::parameter::{Kind, Parameter};
use super::sketch::{SketchFrame, SolvedSketch};
use super::topology::{InputState, Inputs};
use super::{id, Mapping};

/// A plane at a distance from its support, along the support's normal.
#[derive(Debug, Clone, Copy)]
pub(super) struct OffsetPlane {
    pub(super) support: SketchFrame,
    pub(super) distance: Length,
}

/// The bodies a feature makes, by the identities of the stored states.
pub(super) struct ResultBodies {
    pub(super) feature: String,
    pub(super) bodies: Vec<String>,
}

/// The records of the features read so far.
#[derive(Default)]
pub(super) struct History {
    pub(super) parameters: Vec<Parameter>,
    /// The variables whose latest binding is not read.
    pub(super) unresolved: BTreeSet<String>,
    /// The stored states the features name.
    pub(super) states: Vec<InputState>,
    pub(super) results: Vec<ResultBodies>,
    /// The stated features, with the plane each one makes.
    pub(super) features: BTreeMap<String, Option<OffsetPlane>>,
}

impl History {
    /// The variables in force.
    pub(super) fn variables(&self) -> impl Iterator<Item = &Parameter> {
        self.parameters
            .iter()
            .filter(|parameter| parameter.owner.is_none())
    }

    /// Leaves every variable in force without a read binding.
    pub(super) fn obscure_variables(&mut self) {
        let names: Vec<_> = self.variables().map(|p| p.name.clone()).collect();
        self.unresolved.extend(names);
    }

    /// How many quantities `owner` has, or how many variables there are.
    pub(super) fn owned(&self, owner: Option<&FeatureId>) -> usize {
        self.parameters
            .iter()
            .filter(|parameter| parameter.owner.as_ref() == owner)
            .count()
    }

    /// The frame of the plane the feature `native` makes.
    pub(super) fn plane(&self, native: &str) -> Mapping<SketchFrame> {
        let plane = self
            .features
            .get(&id("feature", native))
            .ok_or("the selected datum plane is unresolved")?
            .ok_or("the selected feature has no resolved datum plane frame")?;
        Ok(plane.support.offset(plane.distance.get()))
    }

    pub(super) fn display_unit(parameter: &Parameter) -> Option<&str> {
        match &parameter.kind {
            Kind::Variable { display_unit, .. } => display_unit.as_deref(),
            Kind::Quantity(_) | Kind::SketchDimension => None,
        }
    }
}

/// The records of one feature. They join the history when the whole feature
/// is read.
#[derive(Default)]
pub(super) struct Staged {
    pub(super) parameters: Vec<Parameter>,
    pub(super) sketch: Option<SolvedSketch>,
    pub(super) state: Option<InputState>,
    pub(super) plane: Option<OffsetPlane>,
}

impl Staged {
    pub(super) fn parameter(&mut self, parameter: Parameter) -> Mapping<()> {
        parameter.arena()?;
        self.parameters.push(parameter);
        Ok(())
    }

    pub(super) fn state(&mut self, state: &InputState) -> Mapping<()> {
        state.arena()?;
        self.state = Some(state.clone());
        Ok(())
    }

    /// Joins the records to the history and their copies to the arenas, and
    /// gives the plane the feature makes.
    pub(super) fn commit(
        self,
        history: &mut History,
        inputs: &Inputs<'_>,
        model: &mut Model,
    ) -> Mapping<Option<OffsetPlane>> {
        let parameters = self
            .parameters
            .iter()
            .map(Parameter::arena)
            .collect::<Mapping<Vec<_>>>()?;
        let state = self.state.as_ref().map(InputState::arena).transpose()?;
        let sketch = self.sketch.as_ref().map(SolvedSketch::arena).transpose()?;
        model.parameters.extend(parameters);
        model.feature_input_topologies.extend(state);
        if let Some(sketch) = sketch {
            sketch.push(model);
        }
        history.parameters.extend(self.parameters);
        history.states.extend(self.state);
        inputs.sketches.borrow_mut().extend(self.sketch);
        Ok(self.plane)
    }

    /// How many quantities of `owner` the history and this feature state.
    pub(super) fn owned(&self, history: &History, owner: &FeatureId) -> usize {
        history.owned(Some(owner))
            + self
                .parameters
                .iter()
                .filter(|parameter| parameter.owner.as_ref() == Some(owner))
                .count()
    }
}
