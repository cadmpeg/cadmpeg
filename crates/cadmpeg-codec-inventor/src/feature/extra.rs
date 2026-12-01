// SPDX-License-Identifier: Apache-2.0
//! The facts that a feature record holds beside its operation.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::features::FeatureId;

use super::operation::operands::EdgeRead;
use super::operation::Operations;

/// What a feature record names beside its operation.
#[derive(Debug, Default)]
pub(crate) struct Extra {
    /// The features that the record names, distinct.
    pub(crate) dependencies: Vec<FeatureId>,
    pub(crate) properties: BTreeMap<NonBlankString, String>,
    /// The stored values of a record whose operation does not read.
    pub(crate) parameters: BTreeMap<NonBlankString, String>,
}

/// The [`Extra`] of each feature, by its record.
#[derive(Debug, Default)]
pub(crate) struct Extras(BTreeMap<String, Extra>);

impl Extra {
    /// Makes the feature depend on `feature`.
    pub(crate) fn depend(&mut self, feature: FeatureId) {
        if !self.dependencies.contains(&feature) {
            self.dependencies.push(feature);
        }
    }
}

impl Extras {
    pub(crate) fn of(&mut self, record: &str) -> &mut Extra {
        self.0.entry(record.to_owned()).or_default()
    }

    pub(crate) fn get(&self, record: &str) -> Option<&Extra> {
        self.0.get(record)
    }

    /// Makes each feature depend on the datum planes of its operation.
    pub(crate) fn name_planes(&mut self, operations: &Operations) {
        for (record, operation) in operations {
            for plane in operation.plane_dependencies() {
                self.of(record).depend(plane);
            }
        }
    }

    /// Makes each feature depend on the features whose generated edges its
    /// operation selects.
    pub(crate) fn name_producers(&mut self, operations: &Operations) {
        for (record, operation) in operations {
            for operand in operation.edges() {
                if let EdgeRead::Generated { edges, .. } = operand {
                    for edge in edges {
                        self.of(record).depend(edge.feature.clone());
                    }
                }
            }
        }
    }
}
