// SPDX-License-Identifier: Apache-2.0
//! What the decode reads of a part's design: the codec's own records, from
//! which the design layer is stated.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::features::{ConfigurationId, ParameterId};

pub(crate) mod parameters;

use parameters::{Parameter, ParameterValue};

/// The parameter values that each configuration's own lane states.
pub(crate) type ConfigurationValues =
    HashMap<ConfigurationId, BTreeMap<ParameterId, ParameterValue>>;

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct DesignRead {
    pub(crate) parameters: Vec<Parameter>,
    pub(crate) values: ConfigurationValues,
}
