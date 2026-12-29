// SPDX-License-Identifier: Apache-2.0
//! The records of the read that the sketches of the part look up.

use std::collections::HashMap;
use std::hash::Hash;

use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchId, SpatialSketchId};

use crate::design_read::nodes::Node;
use crate::design_read::parameters::Parameter;
use crate::design_read::relations::{RowDimension, RowRelation, SketchConstraint};
use crate::design_read::sketches::{Sketch, SketchEntity, SketchText};
use crate::design_read::spatial_sketches::{
    SpatialSketch, SpatialSketchConstraint, SpatialSketchEntity,
};
use crate::design_read::DesignRead;

pub(in crate::design_v11) struct Records<'a> {
    pub(super) read: &'a DesignRead,
    nodes: HashMap<&'a FeatureId, &'a Node>,
    parameters: HashMap<&'a ParameterId, &'a Parameter>,
    planar: HashMap<&'a SketchId, Planar<'a>>,
    spatial: HashMap<&'a SpatialSketchId, Spatial<'a>>,
}

#[derive(Default)]
pub(super) struct Planar<'a> {
    pub(super) record: Option<&'a Sketch>,
    pub(super) owner: Option<(&'a Node, bool)>,
    pub(super) entities: Vec<&'a SketchEntity>,
    pub(super) constraints: Vec<&'a SketchConstraint>,
    pub(super) texts: Vec<&'a SketchText>,
}

#[derive(Default)]
pub(super) struct Spatial<'a> {
    pub(super) record: Option<&'a SpatialSketch>,
    pub(super) owner: Option<&'a Node>,
    pub(super) entities: Vec<&'a SpatialSketchEntity>,
    pub(super) constraints: Vec<&'a SpatialSketchConstraint>,
}

impl<'a> Records<'a> {
    pub(in crate::design_v11) fn of(read: &'a DesignRead) -> Self {
        let mut planar = HashMap::<_, Planar<'_>>::new();
        for record in &read.sketches {
            let sketch = planar.entry(&record.id).or_default();
            sketch.record.get_or_insert(record);
        }
        for entity in &read.sketch_entities {
            let sketch = planar.entry(&entity.sketch).or_default();
            sketch.entities.push(entity);
        }
        for constraint in &read.sketch_constraints {
            let sketch = planar.entry(&constraint.sketch).or_default();
            sketch.constraints.push(constraint);
        }
        for text in &read.sketch_texts {
            let sketch = planar.entry(&text.sketch).or_default();
            sketch.texts.push(text);
        }
        let mut spatial = HashMap::<_, Spatial<'_>>::new();
        for record in &read.spatial_sketches {
            let sketch = spatial.entry(&record.id).or_default();
            sketch.record.get_or_insert(record);
        }
        for entity in &read.spatial_sketch_entities {
            let sketch = spatial.entry(&entity.sketch).or_default();
            sketch.entities.push(entity);
        }
        for constraint in &read.spatial_sketch_constraints {
            let sketch = spatial.entry(&constraint.sketch).or_default();
            sketch.constraints.push(constraint);
        }
        for node in &read.nodes {
            if let Some((sketch, block)) = node.owned_sketch() {
                let sketch = planar.entry(sketch).or_default();
                sketch.owner.get_or_insert((node, block));
            }
            if let Some(sketch) = node.spatial_sketch() {
                let sketch = spatial.entry(sketch).or_default();
                sketch.owner.get_or_insert(node);
            }
        }
        Self {
            read,
            nodes: first(read.nodes.iter().map(|node| (&node.id, node))),
            parameters: first(read.parameters.iter().map(|record| (&record.id, record))),
            planar,
            spatial,
        }
    }

    /// The row of a relation table that the relation `id` states.
    pub(super) fn row(&self, id: &SketchConstraintId) -> Option<&'a RowRelation> {
        self.read.row_relations.rows.get(id)
    }

    /// Whether `relation` is a dimension that its sketch does not apply.
    pub(super) fn unapplied(&self, relation: &SketchConstraint) -> bool {
        let unapplied = &self.read.row_relations.unapplied;
        let native = relation.native_ref.as_deref();
        native.is_some_and(|native| unapplied.contains(native))
    }

    /// The dimensions that the object of the sketch `id` stores.
    pub(super) fn dimensions<'s>(
        &'s self,
        id: &'s SketchId,
    ) -> impl Iterator<Item = &'a RowDimension> + 's {
        let dimensions = self.read.row_relations.dimensions.iter();
        dimensions.filter(move |dimension| &dimension.sketch == id)
    }

    pub(super) fn node(&self, id: &FeatureId) -> Option<&'a Node> {
        self.nodes.get(id).copied()
    }

    pub(super) fn parameter(&self, id: &ParameterId) -> Option<&'a Parameter> {
        self.parameters.get(id).copied()
    }

    pub(super) fn planar(&self, id: &SketchId) -> Option<&Planar<'a>> {
        self.planar.get(id)
    }

    pub(super) fn spatial(&self, id: &SpatialSketchId) -> Option<&Spatial<'a>> {
        self.spatial.get(id)
    }
}

pub(super) fn first<K: Eq + Hash, V>(pairs: impl Iterator<Item = (K, V)>) -> HashMap<K, V> {
    let mut values = HashMap::new();
    for (key, value) in pairs {
        values.entry(key).or_insert(value);
    }
    values
}
