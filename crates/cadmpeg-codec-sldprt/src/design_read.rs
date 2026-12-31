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

pub(crate) type ConfigurationValues =
    HashMap<ConfigurationId, BTreeMap<ParameterId, ParameterValue>>;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SweepPath {
    Direct,
    Planar(Vec<SketchEntityId>),
    Spatial(Vec<SpatialSketchEntityId>),
    Unread,
    /// The records of the path do not give its curves. The clause says which records stay native.
    Retained(String),
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct DesignRead {
    pub(crate) nodes: Vec<Node>,
    pub(crate) configuration_nodes: HashMap<ConfigurationId, Vec<Node>>,
    pub(crate) sweep_paths: HashMap<String, SweepPath>,
    pub(crate) configuration_sweep_paths: HashMap<ConfigurationId, HashMap<String, SweepPath>>,
    pub(crate) configurations: Vec<Configuration>,
    pub(crate) parameters: Vec<Parameter>,
    pub(crate) values: ConfigurationValues,
    pub(crate) sketches: Vec<Sketch>,
    pub(crate) sketch_supports: HashMap<String, String>,
    pub(crate) sketch_entities: Vec<SketchEntity>,
    pub(crate) sketch_texts: Vec<SketchText>,
    pub(crate) sketch_constraints: Vec<SketchConstraint>,
    pub(crate) row_relations: relations::RowRelations,
    pub(crate) spatial_sketches: Vec<SpatialSketch>,
    pub(crate) spatial_sketch_entities: Vec<SpatialSketchEntity>,
    pub(crate) spatial_sketch_constraints: Vec<SpatialSketchConstraint>,
    pub(crate) flag_fields: HashMap<String, crate::carchive::WalkedFields>,
    pub(crate) walked_starts: crate::design_read::WalkedStartTags,
}

impl DesignRead {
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

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct WalkedStartTags {
    pub(crate) tags: std::collections::HashMap<String, Vec<u16>>,
    pub(crate) ends: std::collections::HashMap<String, Vec<crate::carchive::reader::WalkedEndSpec>>,
    pub(crate) starts: std::collections::HashMap<String, Vec<crate::carchive::reader::WalkedStart>>,
    pub(crate) types: std::collections::HashMap<String, Vec<(usize, u32)>>,
    /// The plane of each flat face of another document that an end names, by
    /// the lane and the offset of the marker of its reference.
    pub(crate) planes: std::collections::HashMap<
        String,
        std::collections::HashMap<usize, cadmpeg_ir::geometry::analytic::PlaneSurface>,
    >,
}
