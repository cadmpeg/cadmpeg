// SPDX-License-Identifier: Apache-2.0
//! What the decode reads of a part's design: the codec's own records, from
//! which the design layer is stated.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::features::{ConfigurationId, ParameterId};

pub(crate) mod configurations;
pub(crate) mod nodes;
pub(crate) mod parameters;
pub(crate) mod relations;
pub(crate) mod sketches;
pub(crate) mod spatial_sketches;

use configurations::Configuration;
use nodes::Node;
use parameters::{Parameter, ParameterValue};
use relations::SketchConstraint;
use sketches::{Sketch, SketchEntity};
use spatial_sketches::{SpatialSketch, SpatialSketchConstraint, SpatialSketchEntity};

/// The parameter values that each configuration's own lane states.
pub(crate) type ConfigurationValues =
    HashMap<ConfigurationId, BTreeMap<ParameterId, ParameterValue>>;

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct DesignRead {
    pub(crate) nodes: Vec<Node>,
    /// The nodes of each configuration that its own lane enriches.
    pub(crate) configuration_nodes: HashMap<ConfigurationId, Vec<Node>>,
    pub(crate) configurations: Vec<Configuration>,
    pub(crate) parameters: Vec<Parameter>,
    pub(crate) values: ConfigurationValues,
    pub(crate) sketches: Vec<Sketch>,
    pub(crate) sketch_entities: Vec<SketchEntity>,
    pub(crate) sketch_constraints: Vec<SketchConstraint>,
    pub(crate) spatial_sketches: Vec<SpatialSketch>,
    pub(crate) spatial_sketch_entities: Vec<SpatialSketchEntity>,
    pub(crate) spatial_sketch_constraints: Vec<SpatialSketchConstraint>,
}
