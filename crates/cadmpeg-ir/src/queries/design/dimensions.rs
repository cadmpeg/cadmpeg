// SPDX-License-Identifier: Apache-2.0
//! The dimensions of a feature definition, by their places.

use std::any::Any;
use std::collections::BTreeMap;

use crate::design::feature::FeatureDefinition;
use crate::design::selection::Picked;
use crate::nodes::{Look, Nodes};

/// One dimension of a feature definition.
#[derive(Debug)]
pub struct DefinitionDimension {
    /// `Dimension:length`, `Dimension:angle`, `Dimension:real`, or
    /// `Dimension`, by what its literal measures.
    pub class: &'static str,
    /// `literal`, `parameter`, or `negated`.
    pub arm: &'static str,
    /// The arm's value.
    pub value: serde_json::Value,
}

#[derive(Default)]
struct Dimensions {
    at: Vec<String>,
    found: BTreeMap<Vec<String>, DefinitionDimension>,
}

impl Look for Dimensions {
    // A pick holds no dimension of the definition.
    fn node<T: Nodes>(&mut self, record: &T) -> bool {
        let record: &dyn Any = record;
        !record.is::<Picked>()
    }

    fn dimension(
        &mut self,
        class: &'static str,
        arm: &'static str,
        value: &dyn Fn() -> Option<serde_json::Value>,
    ) {
        if let Some(value) = value() {
            let dimension = DefinitionDimension { class, arm, value };
            self.found.insert(self.at.clone(), dimension);
        }
    }

    fn enter(&mut self, name: &dyn std::fmt::Display) {
        self.at.push(name.to_string());
    }

    fn leave(&mut self) {
        self.at.pop();
    }

    fn mark(&self) -> Vec<String> {
        self.at.clone()
    }

    fn resume(&mut self, way: Vec<String>) {
        self.at = way;
    }
}

/// The dimensions of `definition`, each by its place: the fields, variants,
/// map keys, and list indices that lead to it.
#[must_use]
pub fn definition_dimensions(
    definition: &FeatureDefinition,
) -> BTreeMap<Vec<String>, DefinitionDimension> {
    let mut visit = Dimensions::default();
    definition.look(&mut visit);
    visit.found
}
