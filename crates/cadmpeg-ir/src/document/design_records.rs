// SPDX-License-Identifier: Apache-2.0
//! The configurations, parameters, features, and sketches a reference can
//! name.

use std::collections::BTreeSet;

use super::CadIr;
use crate::design::ids::SketchId;
use crate::design::ids::{ConfigurationId, FeatureId, ParameterId};

/// The ids of the configurations, parameters, features, and sketches a
/// document's design holds.
pub(crate) struct DesignRecords<'a> {
    configurations: BTreeSet<&'a str>,
    parameters: BTreeSet<&'a str>,
    features: BTreeSet<&'a str>,
    sketches: BTreeSet<&'a str>,
}

impl<'a> DesignRecords<'a> {
    pub(crate) fn of(ir: &'a CadIr) -> Self {
        let design = &ir.design;
        Self {
            configurations: design
                .configurations
                .iter()
                .map(|record| record.id.as_str())
                .collect(),
            parameters: design
                .parameters
                .iter()
                .map(|record| record.id.as_str())
                .collect(),
            features: design
                .features
                .iter()
                .map(|record| record.id.as_str())
                .collect(),
            sketches: design
                .sketches
                .iter()
                .map(|record| record.id.as_str())
                .collect(),
        }
    }

    pub(crate) fn holds_configuration(&self, id: &ConfigurationId) -> bool {
        self.configurations.contains(id.as_str())
    }

    pub(crate) fn holds_parameter(&self, id: &ParameterId) -> bool {
        self.parameters.contains(id.as_str())
    }

    pub(crate) fn holds_feature(&self, id: &FeatureId) -> bool {
        self.features.contains(id.as_str())
    }

    pub(crate) fn holds_sketch(&self, id: &SketchId) -> bool {
        self.sketches.contains(id.as_str())
    }
}
