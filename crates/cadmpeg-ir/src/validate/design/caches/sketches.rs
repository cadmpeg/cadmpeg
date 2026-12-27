// SPDX-License-Identifier: Apache-2.0
//! Solved planar sketch geometry against its constraints (part 10, Caches),
//! where the sketch's status is `Current`: the residual of each constraint
//! that [`crate::design::sketch_measure`] decides, and a point's position
//! against the end or center of each curve it bounds. Each disagreement is a
//! Warning.
//!
//! A constraint reads an entity that is `Free`, or a `Frame` point: a
//! constraint on a derived or instanced curve is not checked. A point is checked
//! against each solved curve. A dimension bound to a parameter reads the
//! parameter's cache in the scope's active configuration. Spatial sketches are
//! checked in [`spatial`].

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};

use super::super::warning;
use super::dimension_value;
use crate::design::configuration::DesignConfiguration;
use crate::design::evaluation::EvaluationStatus;
use crate::design::ops::sketch::{
    BlockInstance, DefiningRole, EntityDefinition, EntityForm, Operand, Planar, PlanarCurve,
    SketchConstraint, SketchEntity, SketchRelation, SketchSpace,
};
use crate::design::sketch_measure::Shape;
use crate::design::stated_relation::CurvePoint;
use crate::math::portable::Portable;
use crate::queries::design::{DesignRecords, MemberKey};
use crate::report::check::Finding;

fn active_chain<'a>(
    index: &DesignRecords<'a>,
    owner: &'a str,
) -> Option<Vec<&'a DesignConfiguration>> {
    let scope = index.scope_of(MemberKey::Feature(owner));
    let active = scope
        .and_then(|scope| index.scopes.get(scope))
        .and_then(|scope| scope.active_configuration.as_ref())
        .map(crate::design::ids::ConfigurationId::as_str);
    index.configuration_chain(scope, active)
}

fn stated_value<'a, S: SketchSpace>(
    index: &DesignRecords<'a>,
    chain: &[&'a DesignConfiguration],
    relation: &SketchRelation<S>,
) -> Option<f64> {
    match relation {
        SketchRelation::Distance { value, .. }
        | SketchRelation::Length { value, .. }
        | SketchRelation::Radial { value, .. } => {
            dimension_value(index, chain, value).map(crate::scalar::Length::get)
        }
        SketchRelation::Angle { value, .. } => {
            dimension_value(index, chain, value).map(crate::scalar::Angle::get)
        }
        _ => None,
    }
}

fn missed<'c, 'a, S: SketchSpace>(
    index: &'c DesignRecords<'a>,
    chain: &'c [&'a DesignConfiguration],
    constraints: &'c [&'a SketchConstraint<S>],
    shape: impl Fn(&Operand<S>) -> Option<Shape> + 'c,
) -> impl Iterator<Item = (&'a SketchConstraint<S>, f64)> + 'c {
    constraints.iter().filter_map(move |constraint| {
        let active = constraint.active.as_ref();
        if active.and_then(|active| dimension_value(index, chain, active)) == Some(false) {
            return None;
        }
        let value = stated_value(index, chain, &constraint.relation);
        let tolerances = &index.ir.tolerances;
        let residual = constraint.relation.residual(&shape, value, tolerances)?;
        (!residual.holds()).then_some((*constraint, residual.off()))
    })
}

pub(super) fn check_sketches(
    ctx: &DecodeContext<'_>,
    index: &DesignRecords<'_>,
    findings: &mut Vec<Finding>,
) -> Result<(), ResourceLimit> {
    spatial::check(index, findings);
    let design = &index.ir.design;
    let tolerances = index.ir.tolerances;
    let (linear, angular) = (tolerances.linear.get(), tolerances.angular.get());
    let mut entities: BTreeMap<&str, Vec<&SketchEntity<Planar>>> = BTreeMap::new();
    for entity in &design.sketch_entities {
        entities
            .entry(entity.sketch.as_str())
            .or_default()
            .push(entity);
    }
    let mut constraints: BTreeMap<&str, Vec<&SketchConstraint<Planar>>> = BTreeMap::new();
    for constraint in &design.sketch_constraints {
        constraints
            .entry(constraint.sketch.as_str())
            .or_default()
            .push(constraint);
    }
    for record in &design.sketches {
        if record.solve.status != EvaluationStatus::Current {
            continue;
        }
        let id = record.id.as_str();
        let Some(chain) = active_chain(index, record.owner.as_str()) else {
            continue;
        };
        let held = entities.get(id).map(Vec::as_slice).unwrap_or_default();
        let block_instances: BTreeMap<&str, &BlockInstance> = held
            .iter()
            .filter_map(|entity| match &entity.definition {
                EntityDefinition::Defined { form, .. } => match &**form {
                    EntityForm::BlockInstance(block) => Some((entity.id.as_str(), block)),
                    _ => None,
                },
                EntityDefinition::Free(_) => None,
            })
            .collect();
        let curves: BTreeMap<&str, &PlanarCurve> = held
            .iter()
            .filter_map(|entity| Some((entity.id.as_str(), entity.definition.solved_curve()?)))
            .collect();
        let derived: BTreeSet<&str> = held
            .iter()
            .filter(|entity| match &entity.definition {
                EntityDefinition::Defined { form, .. } => !matches!(**form, EntityForm::Frame),
                EntityDefinition::Free(_) => false,
            })
            .map(|entity| entity.id.as_str())
            .collect();
        let shape = |operand: &Operand<Planar>| match operand {
            Operand::Entity(entity) if derived.contains(entity.as_str()) => None,
            Operand::Entity(entity) => Shape::of_planar(curves.get(entity.as_str())?),
            Operand::Frame(entity) => Shape::of_frame(*entity),
            Operand::Model(_) => None,
        };
        let constraints = constraints.get(id).map(Vec::as_slice).unwrap_or_default();
        for (constraint, residual) in missed(index, &chain, constraints, shape) {
            warning(
                findings,
                constraint.id.as_str(),
                crate::rule!(
                    "design.solved-sketch-geometry-misses-constraint",
                    "the solved sketch geometry misses the constraint by {residual}"
                ),
            );
        }
        for entity in held {
            let Some(PlanarCurve::Point(point)) = curves.get(entity.id.as_str()) else {
                continue;
            };
            let point = coordinates(*point);
            for role in &entity.roles {
                let expected = match (&role.role, curves.get(role.of.as_str())) {
                    (_, Some(curve)) => {
                        match CurvePoint::ALL
                            .into_iter()
                            .find(|at| at.role() == role.role)
                        {
                            Some(at) => curve.evaluated_point(ctx, at)?.map(coordinates),
                            None => None,
                        }
                    }
                    (DefiningRole::Insertion, None) => block_instances
                        .get(role.of.as_str())
                        .and_then(|block| block.placement)
                        .map(|placement| {
                            let rows = placement.affine_rows();
                            [rows[0][2], rows[1][2]]
                        }),
                    (_, None) => None,
                };
                let Some(expected) = expected else {
                    continue;
                };
                let distance = (point[0] - expected[0]).portable_hypot(point[1] - expected[1]);
                if distance > linear {
                    warning(
                        findings,
                        entity.id.as_str(),
                        crate::rule!(
                            "design.point-entity",
                            "the point is {distance} from the {:?} of entity {}",
                            role.role,
                            role.of.as_str()
                        ),
                    );
                }
            }
        }
        for (instance_id, block) in &block_instances {
            let Some(placement) = block.placement else {
                continue;
            };
            let (Some(angle), Some(scale)) = (
                block
                    .angle
                    .as_ref()
                    .and_then(|angle| dimension_value(index, &chain, angle)),
                block
                    .scale
                    .as_ref()
                    .and_then(|scale| dimension_value(index, &chain, scale)),
            ) else {
                continue;
            };
            let (sin, cos) = angle.get().portable_sin_cos();
            let scale = scale.get();
            let rows = placement.affine_rows();
            let actual_x = [rows[0][0], rows[1][0]];
            let actual_y = [rows[0][1], rows[1][1]];
            let expected_x = [scale * cos, scale * sin];
            let expected_y = [-scale * sin, scale * cos];
            let bound = angular * scale.abs();
            if between(actual_x, expected_x) > bound || between(actual_y, expected_y) > bound {
                warning(
                    findings,
                    instance_id,
                    crate::rule!(
                        "design.blockinstance-placement-not-angle-scale",
                        "a BlockInstance's placement linear part does not agree with its angle and scale"
                    ),
                );
            }
        }
    }
    Ok(())
}

fn coordinates(point: crate::units::FinitePoint2) -> [f64; 2] {
    let point = point.get();
    [point.u, point.v]
}

fn between(first: [f64; 2], second: [f64; 2]) -> f64 {
    (first[0] - second[0]).portable_hypot(first[1] - second[1])
}

#[cfg(test)]
mod tests;

mod spatial;
