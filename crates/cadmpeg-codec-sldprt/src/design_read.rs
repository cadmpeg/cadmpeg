// SPDX-License-Identifier: Apache-2.0
//! What the decode reads of a part's design: the codec's own records, from
//! which the design layer is stated.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::design::ids::{ConfigurationId, ParameterId};
use cadmpeg_ir::design::ids::{SketchEntityId, SpatialSketchEntityId};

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
use sketches::{Sketch, SketchEntity, SketchText};
use spatial_sketches::{SpatialSketch, SpatialSketchConstraint, SpatialSketchEntity};

/// The parameter values that each configuration's own lane states.
pub(crate) type ConfigurationValues =
    HashMap<ConfigurationId, BTreeMap<ParameterId, ParameterValue>>;

/// The exact selection read from a sweep's path record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SweepPath {
    Direct,
    Planar(Vec<SketchEntityId>),
    Spatial(Vec<SpatialSketchEntityId>),
    Unread,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct DesignRead {
    pub(crate) nodes: Vec<Node>,
    /// The nodes of each configuration that its own lane enriches.
    pub(crate) configuration_nodes: HashMap<ConfigurationId, Vec<Node>>,
    pub(crate) sweep_paths: HashMap<String, SweepPath>,
    pub(crate) configuration_sweep_paths: HashMap<ConfigurationId, HashMap<String, SweepPath>>,
    pub(crate) configurations: Vec<Configuration>,
    pub(crate) parameters: Vec<Parameter>,
    pub(crate) values: ConfigurationValues,
    pub(crate) sketches: Vec<Sketch>,
    pub(crate) sketch_entities: Vec<SketchEntity>,
    pub(crate) sketch_texts: Vec<SketchText>,
    pub(crate) sketch_constraints: Vec<SketchConstraint>,
    pub(crate) spatial_sketches: Vec<SpatialSketch>,
    pub(crate) spatial_sketch_entities: Vec<SpatialSketchEntity>,
    pub(crate) spatial_sketch_constraints: Vec<SpatialSketchConstraint>,
    /// The suppression flag fields that the archive walk of each lane read,
    /// by lane id.
    pub(crate) flag_fields: HashMap<String, crate::resolved_features::suppression::WalkedFields>,
    /// The start class tags and the end specs that the archive walk of each lane read.
    pub(crate) walked_starts: crate::resolved_features::extrusion_start::WalkedStartTags,
}

impl DesignRead {
    /// The ids of the sketch records that the design read made.
    pub(crate) fn sketch_record_ids(&self) -> HashSet<&str> {
        self.sketches
            .iter()
            .map(|sketch| sketch.id.as_str())
            .chain(
                self.sketch_entities
                    .iter()
                    .map(|entity| entity.id().as_str()),
            )
            .chain(
                self.sketch_constraints
                    .iter()
                    .map(|constraint| constraint.id.as_str()),
            )
            .chain(
                self.spatial_sketches
                    .iter()
                    .map(|sketch| sketch.id.as_str()),
            )
            .chain(
                self.spatial_sketch_entities
                    .iter()
                    .map(|entity| entity.id().as_str()),
            )
            .chain(
                self.spatial_sketch_constraints
                    .iter()
                    .map(|constraint| constraint.id.as_str()),
            )
            .collect()
    }
}
