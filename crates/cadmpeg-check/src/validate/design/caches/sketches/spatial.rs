// SPDX-License-Identifier: Apache-2.0
//! Solved geometry of a current spatial sketch against its constraints (K2).
//! Only the stored points and lines are read, and an inactive constraint is
//! not checked.

use std::collections::BTreeMap;

use super::{active_chain, missed};
use crate::validate::design::warning;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, Operand, SketchConstraint, Spatial};
use cadmpeg_ir::design::sketch_measure::Shape;
use cadmpeg_ir::queries::design::DesignRecords;
use cadmpeg_ir::report::check::Finding;

pub(super) fn check(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let design = &index.ir.design;
    let mut shapes = BTreeMap::<&str, BTreeMap<&str, Shape>>::new();
    for entity in &design.spatial_sketch_entities {
        let EntityDefinition::Free(curve) = &entity.definition else {
            continue;
        };
        let Some(shape) = Shape::of_spatial(curve) else {
            continue;
        };
        shapes
            .entry(entity.sketch.as_str())
            .or_default()
            .insert(entity.id.as_str(), shape);
    }
    let mut constraints = BTreeMap::<&str, Vec<&SketchConstraint<Spatial>>>::new();
    for constraint in &design.spatial_sketch_constraints {
        constraints
            .entry(constraint.sketch.as_str())
            .or_default()
            .push(constraint);
    }
    for sketch in &design.spatial_sketches {
        if sketch.solve.status != EvaluationStatus::Current {
            continue;
        }
        let id = sketch.id.as_str();
        let (Some(shapes), Some(constraints)) = (shapes.get(id), constraints.get(id)) else {
            continue;
        };
        let Some(chain) = active_chain(index, sketch.owner.as_str()) else {
            continue;
        };
        let shape = |operand: &Operand<Spatial>| match operand {
            Operand::Entity(entity) => shapes.get(entity.as_str()).copied(),
            Operand::Frame(_) | Operand::Model(_) => None,
        };
        for (constraint, residual) in missed(index, &chain, constraints, shape) {
            warning(
                findings,
                constraint.id.as_str(),
                cadmpeg_ir::rule!(
                    "design.solved-spatial-sketch-geometry-misses-constraint",
                    "the solved sketch geometry misses the constraint by {residual}"
                ),
            );
        }
    }
}
