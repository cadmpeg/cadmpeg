// SPDX-License-Identifier: Apache-2.0
//! What the features of a Part Studio state for the features after them.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::scalar::Length;

use super::parameter::{Kind, Parameter};
use super::sketch::{SketchFrame, SolvedSketch};
use super::topology::Inputs;
use super::{id, Mapping};

#[derive(Debug, Clone, Copy)]
pub(super) struct OffsetPlane {
    pub(super) support: SketchFrame,
    pub(super) distance: Length,
    pub(super) axis_assumed: bool,
}

pub(super) struct ResultBodies {
    pub(super) feature: String,
    pub(super) bodies: Vec<String>,
}

#[derive(Default)]
pub(super) struct History {
    pub(super) parameters: Vec<Parameter>,
    pub(super) unresolved: BTreeSet<String>,
    pub(super) tabled: BTreeMap<String, (super::expression::Dimension, f64)>,
    pub(super) results: Vec<ResultBodies>,
    pub(super) features: BTreeMap<String, Option<OffsetPlane>>,
}

impl History {
    pub(super) fn variables(&self) -> impl Iterator<Item = &Parameter> {
        let mut names = BTreeSet::new();
        self.parameters
            .iter()
            .rev()
            .filter(|parameter| parameter.is_active_variable())
            .filter(move |parameter| names.insert(parameter.name.as_str()))
    }

    pub(super) fn tabled(
        &self,
        name: &str,
        dimension: super::expression::Dimension,
    ) -> Option<f64> {
        self.tabled
            .get(name)
            .filter(|(actual, _)| *actual == dimension)
            .map(|(_, value)| *value)
    }

    pub(super) fn obscure_variables(&mut self) {
        let names: Vec<_> = self.variables().map(|p| p.name.clone()).collect();
        self.unresolved.extend(names);
    }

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

#[derive(Default)]
pub(super) struct Staged {
    pub(super) parameters: Vec<Parameter>,
    pub(super) sketch: Option<SolvedSketch>,
    pub(super) plane: Option<OffsetPlane>,
}

impl Staged {
    pub(super) fn commit(self, history: &mut History, inputs: &Inputs<'_>) -> Option<OffsetPlane> {
        history.parameters.extend(self.parameters);
        inputs.sketches.borrow_mut().extend(self.sketch);
        self.plane
    }
}
