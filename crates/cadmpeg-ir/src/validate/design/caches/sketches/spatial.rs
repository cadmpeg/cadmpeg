// SPDX-License-Identifier: Apache-2.0
//! Solved geometry of a current spatial sketch against its point and line
//! constraints (K2). A constraint whose geometry or value the stored points and
//! lines do not decide is left unchecked, and an inactive constraint is not
//! checked.

use std::collections::BTreeMap;

use super::{dimension_value, Measure};
use crate::design::configuration::DesignConfiguration;
use crate::design::evaluation::EvaluationStatus;
use crate::design::ops::sketch::{
    DistanceAxis, EntityDefinition, Operand, SketchRelation, Spatial, SpatialCurve,
};
use crate::geometry::InlineCurve;
use crate::math::{portable::Portable, Vector3};
use crate::report::check::Finding;
use crate::validate::design::records::{DesignRecords, MemberKey};

#[derive(Clone, Copy)]
enum Shape {
    Point(Vector3),
    Line(Vector3, Vector3, Option<f64>),
}

fn spread(shape: Shape) -> f64 {
    match shape {
        Shape::Line(_, _, Some(length)) => 2.0 / length,
        _ => 0.0,
    }
}

fn separation(first: Shape, second: Shape) -> Option<f64> {
    match (first, second) {
        (Shape::Point(first), Shape::Point(second)) => Some((first - second).norm()),
        (Shape::Point(point), Shape::Line(origin, direction, _))
        | (Shape::Line(origin, direction, _), Shape::Point(point)) => {
            Some((point - origin).cross(direction).norm())
        }
        (Shape::Line(origin, direction, _), Shape::Line(other, other_direction, _))
            if direction.cross(other_direction).norm() == 0.0 =>
        {
            Some((origin - other).cross(direction).norm())
        }
        _ => None,
    }
}

fn residual<'a>(
    index: &DesignRecords<'a>,
    chain: &[&'a DesignConfiguration],
    entities: &BTreeMap<&str, Shape>,
    relation: &SketchRelation<Spatial>,
) -> Option<(f64, Measure)> {
    let shape = |operand: &Operand<Spatial>| match operand {
        Operand::Entity(id) => entities.get(id.as_str()).copied(),
        _ => None,
    };
    match relation {
        SketchRelation::Coincident { a, b } => {
            let (a, b) = (shape(a)?, shape(b)?);
            if matches!((a, b), (Shape::Line(..), Shape::Line(..))) {
                return None;
            }
            Some((separation(a, b)?, Measure::Length))
        }
        SketchRelation::Parallel { a, b } | SketchRelation::Perpendicular { a, b } => {
            let (first, second) = (shape(a)?, shape(b)?);
            let (Shape::Line(_, direction, _), Shape::Line(_, other, _)) = (first, second) else {
                return None;
            };
            let angle = if matches!(relation, SketchRelation::Parallel { .. }) {
                direction.cross(other).norm()
            } else {
                direction.dot(other).abs()
            };
            Some((
                angle.min(1.0).portable_asin(),
                Measure::Angle(spread(first) + spread(second)),
            ))
        }
        SketchRelation::Distance {
            a,
            b,
            along: None | Some(DistanceAxis::Aligned),
            doubled,
            value: dimension,
        } => {
            let measured =
                separation(shape(a)?, shape(b)?)? * if *doubled == Some(true) { 2.0 } else { 1.0 };
            Some((
                (measured - dimension_value(index, chain, dimension)?.get().abs()).abs(),
                Measure::Length,
            ))
        }
        SketchRelation::Length {
            of,
            value: dimension,
        } => {
            let lengths = of
                .iter()
                .map(|id| match entities.get(id.as_str())? {
                    Shape::Line(_, _, Some(length)) => Some(*length),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            if lengths.is_empty() {
                return None;
            }
            let measured: f64 = lengths.into_iter().sum();
            Some((
                (measured - dimension_value(index, chain, dimension)?.get()).abs(),
                Measure::Length,
            ))
        }
        SketchRelation::Equal { members } => {
            let lengths = members
                .iter()
                .map(|member| match shape(member)? {
                    Shape::Line(_, _, Some(length)) => Some(length),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            if lengths.is_empty() {
                return None;
            }
            let (min, max) = lengths
                .into_iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), n| {
                    (min.min(n), max.max(n))
                });
            Some((max - min, Measure::Length))
        }
        _ => None,
    }
}

pub(super) fn check(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let design = &index.ir.design;
    let mut entities = BTreeMap::<&str, BTreeMap<&str, Shape>>::new();
    for entity in &design.spatial_sketch_entities {
        let EntityDefinition::Free(curve) = &entity.definition else {
            continue;
        };
        let shape = match curve {
            SpatialCurve::Point(point) => {
                let point = point.get();
                Shape::Point(Vector3::new(point.x, point.y, point.z))
            }
            SpatialCurve::Bounded(curve) => {
                let InlineCurve::Line(line) = &curve.carrier else {
                    continue;
                };
                let point = line.origin().get();
                Shape::Line(
                    Vector3::new(point.x, point.y, point.z),
                    Vector3::from(line.direction()),
                    curve.range.map(|range| range.upper() - range.lower()),
                )
            }
        };
        entities
            .entry(entity.sketch.as_str())
            .or_default()
            .insert(entity.id.as_str(), shape);
    }
    let mut constraints = BTreeMap::<&str, Vec<_>>::new();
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
        let Some(entities) = entities.get(sketch.id.as_str()) else {
            continue;
        };
        let scope = index.scope_of(MemberKey::Feature(sketch.owner.as_str()));
        let active = scope
            .and_then(|scope| index.scopes.get(scope))
            .and_then(|scope| scope.active_configuration.as_ref())
            .map(crate::features::ConfigurationId::as_str);
        let Some(chain) = index.configuration_chain(scope, active) else {
            continue;
        };
        for constraint in constraints
            .get(sketch.id.as_str())
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            if constraint
                .active
                .as_ref()
                .and_then(|active| dimension_value(index, &chain, active))
                == Some(false)
            {
                continue;
            }
            let Some((residual, measure)) = residual(index, &chain, entities, &constraint.relation)
            else {
                continue;
            };
            let linear = index.ir.tolerances.linear.get();
            let within = match measure {
                Measure::Length => linear,
                Measure::Angle(spread) => linear.mul_add(spread, index.ir.tolerances.angular.get()),
            };
            if residual > within {
                crate::validate::design::warning(
                    findings,
                    constraint.id.as_str(),
                    crate::rule!(
                        "design.solved-spatial-sketch-geometry-misses-constraint",
                        "the solved sketch geometry misses the constraint by {residual}"
                    ),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::dimension::Dimension;
    use crate::scalar::Length;
    use crate::validate::design::fixture::{document, id};

    #[test]
    fn point_and_line_relations_measure_their_residuals() {
        let ir = document();
        let index = DesignRecords::new(&ir);
        let on = |key| Operand::Entity(id("spatial-sketch-entity", key));
        let mut entities = BTreeMap::new();
        entities.insert(
            "test:design:spatial-sketch-entity#a",
            Shape::Point(Vector3::new(0.0, 0.0, 0.0)),
        );
        entities.insert(
            "test:design:spatial-sketch-entity#b",
            Shape::Point(Vector3::new(0.0, 3.0, 0.0)),
        );
        entities.insert(
            "test:design:spatial-sketch-entity#x",
            Shape::Line(
                Vector3::new(0.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Some(2.0),
            ),
        );
        entities.insert(
            "test:design:spatial-sketch-entity#y",
            Shape::Line(
                Vector3::new(0.0, 3.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Some(3.0),
            ),
        );
        let measured = |relation| residual(&index, &[], &entities, &relation).unwrap().0;
        assert_eq!(
            measured(SketchRelation::Coincident {
                a: on("a"),
                b: on("x")
            }),
            0.0
        );
        assert_eq!(
            measured(SketchRelation::Coincident {
                a: on("b"),
                b: on("x")
            }),
            3.0
        );
        assert!(
            measured(SketchRelation::Perpendicular {
                a: on("x"),
                b: on("y")
            }) < 1e-12
        );
        assert!(
            measured(SketchRelation::Parallel {
                a: on("x"),
                b: on("y")
            }) > 1.0
        );
        let distance = |n| SketchRelation::Distance {
            a: on("a"),
            b: on("b"),
            along: None,
            doubled: None,
            value: Dimension::Literal(Length::new(n).unwrap()),
        };
        assert_eq!(measured(distance(3.0)), 0.0);
        assert_eq!(measured(distance(2.0)), 1.0);
        let length = |n| SketchRelation::Length {
            of: vec![id("spatial-sketch-entity", "x")],
            value: Dimension::Literal(Length::new(n).unwrap()),
        };
        assert_eq!(measured(length(2.0)), 0.0);
        assert_eq!(measured(length(3.0)), 1.0);
        assert_eq!(
            measured(SketchRelation::Equal {
                members: vec![on("x"), on("x")]
            }),
            0.0
        );
        assert_eq!(
            measured(SketchRelation::Equal {
                members: vec![on("x"), on("y")]
            }),
            1.0
        );
    }
}
