// SPDX-License-Identifier: Apache-2.0
//! Solved planar sketch geometry against its constraints (part 10, Caches),
//! where the sketch's status is `Current`: the residual of each constraint
//! that incidence and arithmetic on points, lines, circles, and arcs decide,
//! and a point's position against the end or center of each curve it bounds.
//! Lengths agree within the linear tolerance, and directions within the
//! angular tolerance and what the linear tolerance of a segment's ends
//! leaves of its direction; each disagreement is a Warning.
//!
//! An entity is read where it is `Free`, or a `Frame` point: a spline, a
//! conic, and a derived or instanced curve are not checked. A dimension
//! bound to a parameter reads the parameter's cache in the scope's active
//! configuration. Spatial sketches are checked in [`spatial`].

use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use super::super::dimensions::{from_cache, Bound};
use super::super::parameters::cache_in;
use super::super::records::{DesignRecords, MemberKey};
use super::super::warning;
use crate::design::configuration::DesignConfiguration;
use crate::design::dimension::Dimension;
use crate::design::evaluation::EvaluationStatus;
use crate::design::ops::sketch::{
    AngleOperands, BlockInstance, DefiningRole, DistanceAxis, EntityDefinition, EntityForm,
    Operand, Planar, PlanarCurve, RadialMeasure, SketchConstraint, SketchEntity, SketchRelation,
};
use crate::design::selection::PrincipalEntity;
use crate::math::{portable::Portable, Vector3};
use crate::report::check::Finding;
use crate::units::Tolerances;

/// A point, a line, or a circle of the sketch plane.
#[derive(Clone, Copy)]
enum Shape {
    Point([f64; 2]),
    /// A point on the line, its unit direction, and its length where it is a
    /// segment.
    Line([f64; 2], [f64; 2], Option<f64>),
    /// The center and the radius; an arc is read on its circle.
    Circle([f64; 2], f64),
}

/// What a residual measures.
#[derive(Clone, Copy)]
enum Measure {
    Length,
    /// An angle between directions that segments give, with the sum over
    /// those segments of 2 / length: each end of a segment is known within
    /// the linear tolerance, so its direction within that many times it.
    Angle(f64),
}

struct Sketch<'a, 'v> {
    index: &'v DesignRecords<'a>,
    chain: Vec<&'a DesignConfiguration>,
    curves: BTreeMap<&'a str, &'a PlanarCurve>,
}

pub(super) fn check_sketches(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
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
        let scope = index.scope_of(MemberKey::Feature(record.owner.as_str()));
        let active = scope
            .and_then(|scope| index.scopes.get(scope))
            .and_then(|scope| scope.active_configuration.as_ref())
            .map(crate::design::ids::ConfigurationId::as_str);
        let Some(chain) = index.configuration_chain(scope, active) else {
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
        let sketch = Sketch {
            index,
            chain,
            curves: held
                .iter()
                .filter_map(|entity| Some((entity.id.as_str(), solved(entity)?)))
                .collect(),
        };
        for constraint in constraints.get(id).map(Vec::as_slice).unwrap_or_default() {
            if constraint
                .active
                .as_ref()
                .and_then(|active| dimension_value(index, &sketch.chain, active))
                == Some(false)
            {
                continue;
            }
            let Some((residual, measure)) = sketch.residual(&constraint.relation) else {
                continue;
            };
            let within = match measure {
                Measure::Length => linear,
                Measure::Angle(spread) => linear.mul_add(spread, angular),
            };
            if residual > within {
                warning(
                    findings,
                    constraint.id.as_str(),
                    crate::rule!(
                        "design.solved-sketch-geometry-misses-constraint",
                        "the solved sketch geometry misses the constraint by {residual}"
                    ),
                );
            }
        }
        for entity in held {
            let Some(PlanarCurve::Point(point)) = sketch.curves.get(entity.id.as_str()) else {
                continue;
            };
            let point = coordinates(*point);
            for role in &entity.roles {
                let expected = match (&role.role, sketch.curves.get(role.of.as_str())) {
                    (_, Some(curve)) => role_position(curve, &role.role),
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
                    .and_then(|angle| dimension_value(index, &sketch.chain, angle)),
                block
                    .scale
                    .as_ref()
                    .and_then(|scale| dimension_value(index, &sketch.chain, scale)),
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
}

/// An entity's solved curve, where the entity is `Free` or a `Frame` point.
fn solved(entity: &SketchEntity<Planar>) -> Option<&PlanarCurve> {
    match &entity.definition {
        EntityDefinition::Free(curve) => Some(curve),
        EntityDefinition::Defined { form, solved } => match **form {
            EntityForm::Frame => solved.as_ref(),
            _ => None,
        },
    }
}

fn coordinates(point: crate::units::FinitePoint2) -> [f64; 2] {
    let point = point.get();
    [point.u, point.v]
}

/// The position of `role` on `curve`: a segment's or an arc's ends, and a
/// circle's or an arc's center.
fn role_position(curve: &PlanarCurve, role: &DefiningRole) -> Option<[f64; 2]> {
    match (curve, role) {
        (PlanarCurve::Line { start, .. }, DefiningRole::Start) => Some(coordinates(*start)),
        (PlanarCurve::Line { end, .. }, DefiningRole::End) => Some(coordinates(*end)),
        (
            PlanarCurve::Circle { center, .. } | PlanarCurve::Arc { center, .. },
            DefiningRole::Center,
        ) => Some(coordinates(*center)),
        (
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            },
            DefiningRole::Start | DefiningRole::End,
        ) => {
            let angle = if matches!(role, DefiningRole::Start) {
                start.get()
            } else {
                end.get()
            };
            let [x, y] = coordinates(*center);
            Some([
                radius.get().mul_add(angle.portable_cos(), x),
                radius.get().mul_add(angle.portable_sin(), y),
            ])
        }
        _ => None,
    }
}

fn dimension_value<'a, T: Bound + Clone>(
    index: &DesignRecords<'a>,
    chain: &[&'a DesignConfiguration],
    dimension: &Dimension<T>,
) -> Option<T> {
    let (parameter, negated) = match dimension {
        Dimension::Literal(value) => return Some(value.clone()),
        Dimension::Parameter(parameter) => (parameter, false),
        Dimension::Negated(parameter) => (parameter, true),
    };
    from_cache(cache_in(index, chain, parameter)?, negated)
}

impl Sketch<'_, '_> {
    fn shape(&self, operand: &Operand<Planar>) -> Option<Shape> {
        match operand {
            Operand::Entity(entity) => shape(self.curves.get(entity.as_str())?),
            Operand::Frame(PrincipalEntity::Origin) => Some(Shape::Point([0.0, 0.0])),
            Operand::Frame(PrincipalEntity::XAxis) => {
                Some(Shape::Line([0.0, 0.0], [1.0, 0.0], None))
            }
            Operand::Frame(PrincipalEntity::YAxis) => {
                Some(Shape::Line([0.0, 0.0], [0.0, 1.0], None))
            }
            Operand::Frame(_) | Operand::Model(_) => None,
        }
    }

    /// The constraint's residual and what it measures, where incidence and
    /// arithmetic decide it.
    fn residual(&self, relation: &SketchRelation<Planar>) -> Option<(f64, Measure)> {
        let length = |residual: f64| Some((residual, Measure::Length));
        let angle = |residual: f64, spread: f64| Some((residual, Measure::Angle(spread)));
        match relation {
            SketchRelation::Coincident { a, b } => {
                length(incidence(self.shape(a)?, self.shape(b)?)?)
            }
            SketchRelation::Horizontal { a, b } => match (self.shape(a)?, b) {
                (line @ Shape::Line(_, direction, _), None) => {
                    angle(direction[1].abs().portable_asin(), spread(line))
                }
                (Shape::Point(first), Some(b)) => {
                    let Shape::Point(second) = self.shape(b)? else {
                        return None;
                    };
                    length((first[1] - second[1]).abs())
                }
                _ => None,
            },
            SketchRelation::Vertical { a, b } => match (self.shape(a)?, b) {
                (line @ Shape::Line(_, direction, _), None) => {
                    angle(direction[0].abs().portable_asin(), spread(line))
                }
                (Shape::Point(first), Some(b)) => {
                    let Shape::Point(second) = self.shape(b)? else {
                        return None;
                    };
                    length((first[0] - second[0]).abs())
                }
                _ => None,
            },
            SketchRelation::Parallel { a, b } => {
                let (a, b) = (self.shape(a)?, self.shape(b)?);
                let (first, second) = (direction(a)?, direction(b)?);
                angle(
                    cross(first, second).abs().min(1.0).portable_asin(),
                    spread(a) + spread(b),
                )
            }
            SketchRelation::Perpendicular { a, b } => {
                let (a, b) = (self.shape(a)?, self.shape(b)?);
                let (first, second) = (direction(a)?, direction(b)?);
                angle(
                    dot(first, second).abs().min(1.0).portable_asin(),
                    spread(a) + spread(b),
                )
            }
            SketchRelation::Tangent { a, b, .. } => {
                length(tangency(self.shape(a)?, self.shape(b)?)?)
            }
            SketchRelation::Distance {
                a,
                b,
                along,
                doubled,
                value,
            } => {
                let expected = dimension_value(self.index, &self.chain, value)?.get().abs();
                let (first, second) = (self.shape(a)?, self.shape(b)?);
                let measured = match along {
                    None | Some(DistanceAxis::Aligned) => {
                        separation(self.index.ir.tolerances, first, second)?
                    }
                    Some(DistanceAxis::Horizontal) => [axis_separation(first, second, 0)?; 2],
                    Some(DistanceAxis::Vertical) => [axis_separation(first, second, 1)?; 2],
                    Some(DistanceAxis::Along(_)) => return None,
                };
                let factor = if *doubled == Some(true) { 2.0 } else { 1.0 };
                length(outside(measured.map(|end| end * factor), expected))
            }
            SketchRelation::Length { of, value } => {
                let lengths = of
                    .iter()
                    .map(|id| match shape(self.curves.get(id.as_str())?)? {
                        Shape::Line(_, _, length) => length,
                        Shape::Point(_) | Shape::Circle(..) => None,
                    });
                length(total_length(
                    lengths,
                    dimension_value(self.index, &self.chain, value)?.get(),
                )?)
            }
            SketchRelation::Angle {
                between: AngleOperands::Between([a, b]),
                value,
                ..
            } => {
                let expected = dimension_value(self.index, &self.chain, value)?
                    .get()
                    .rem_euclid(TAU);
                let (a, b) = (self.shape(a)?, self.shape(b)?);
                let (first, second) = (direction(a)?, direction(b)?);
                let between = dot(first, second).clamp(-1.0, 1.0).portable_acos();
                let candidates = [between, PI - between, PI + between, TAU - between];
                angle(
                    candidates
                        .into_iter()
                        .map(|candidate| {
                            let difference = (expected - candidate).rem_euclid(TAU);
                            difference.min(TAU - difference)
                        })
                        .fold(f64::INFINITY, f64::min),
                    spread(a) + spread(b),
                )
            }
            SketchRelation::Radial {
                of, measure, value, ..
            } => {
                let Shape::Circle(_, radius) = shape(self.curves.get(of.as_str())?)? else {
                    return None;
                };
                let measured = match measure {
                    RadialMeasure::Radius => radius,
                    RadialMeasure::Diameter => 2.0 * radius,
                    _ => return None,
                };
                length((measured - dimension_value(self.index, &self.chain, value)?.get()).abs())
            }
            SketchRelation::Equal { members } => {
                let sizes = members
                    .iter()
                    .map(|member| match self.shape(member)? {
                        Shape::Line(_, _, Some(length)) => Some((false, length)),
                        Shape::Circle(_, radius) => Some((true, radius)),
                        Shape::Line(_, _, None) | Shape::Point(_) => None,
                    })
                    .collect::<Option<Vec<_>>>()?;
                let circles = sizes.first()?.0;
                if sizes.iter().any(|(circle, _)| *circle != circles) {
                    return None;
                }
                let (low, high) = sizes.iter().fold(
                    (f64::INFINITY, f64::NEG_INFINITY),
                    |(low, high), (_, size)| (low.min(*size), high.max(*size)),
                );
                length(high - low)
            }
            _ => None,
        }
    }
}

fn shape(curve: &PlanarCurve) -> Option<Shape> {
    match curve {
        PlanarCurve::Point(point) => Some(Shape::Point(coordinates(*point))),
        PlanarCurve::Line { start, end } => {
            let (start, end) = (coordinates(*start), coordinates(*end));
            let length = (end[0] - start[0]).portable_hypot(end[1] - start[1]);
            (length > 0.0).then(|| {
                Shape::Line(
                    start,
                    [(end[0] - start[0]) / length, (end[1] - start[1]) / length],
                    Some(length),
                )
            })
        }
        PlanarCurve::InfiniteLine { through, direction } => {
            Some(Shape::Line(coordinates(*through), direction.get(), None))
        }
        PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. } => {
            Some(Shape::Circle(coordinates(*center), radius.get()))
        }
        _ => None,
    }
}

fn dot(first: [f64; 2], second: [f64; 2]) -> f64 {
    first[0].mul_add(second[0], first[1] * second[1])
}

fn cross(first: [f64; 2], second: [f64; 2]) -> f64 {
    first[0].mul_add(second[1], -(first[1] * second[0]))
}

/// 2 / length of a segment; an unbounded line gives its direction exactly.
fn spread(shape: Shape) -> f64 {
    match shape {
        Shape::Line(_, _, Some(length)) => 2.0 / length,
        Shape::Line(_, _, None) | Shape::Point(_) | Shape::Circle(..) => 0.0,
    }
}

fn direction(shape: Shape) -> Option<[f64; 2]> {
    match shape {
        Shape::Line(_, direction, _) => Some(direction),
        Shape::Point(_) | Shape::Circle(..) => None,
    }
}

/// The distance from `point` to the line through `through` along `direction`.
fn to_line(point: [f64; 2], through: [f64; 2], direction: [f64; 2]) -> f64 {
    cross(direction, [point[0] - through[0], point[1] - through[1]]).abs()
}

fn between(first: [f64; 2], second: [f64; 2]) -> f64 {
    (first[0] - second[0]).portable_hypot(first[1] - second[1])
}

/// How far a point lies from the other operand, a point, a line, or a circle.
fn incidence(first: Shape, second: Shape) -> Option<f64> {
    match (first, second) {
        (Shape::Point(first), Shape::Point(second)) => Some(between(first, second)),
        (Shape::Point(point), Shape::Line(through, direction, _))
        | (Shape::Line(through, direction, _), Shape::Point(point)) => {
            Some(to_line(point, through, direction))
        }
        (Shape::Point(point), Shape::Circle(center, radius))
        | (Shape::Circle(center, radius), Shape::Point(point)) => {
            Some((between(point, center) - radius).abs())
        }
        _ => None,
    }
}

/// How far a line and a circle, or two circles, are from touching.
fn tangency(first: Shape, second: Shape) -> Option<f64> {
    match (first, second) {
        (Shape::Line(through, direction, _), Shape::Circle(center, radius))
        | (Shape::Circle(center, radius), Shape::Line(through, direction, _)) => {
            Some((to_line(center, through, direction) - radius).abs())
        }
        (Shape::Circle(first, first_radius), Shape::Circle(second, second_radius)) => {
            let distance = between(first, second);
            Some(
                (distance - (first_radius + second_radius))
                    .abs()
                    .min((distance - (first_radius - second_radius).abs()).abs()),
            )
        }
        _ => None,
    }
}

/// The distance between two points, a point and a line, or two parallel
/// lines, from its least to its greatest value.
fn separation(tolerances: Tolerances, first: Shape, second: Shape) -> Option<[f64; 2]> {
    match (first, second) {
        (Shape::Line(through, direction, length), Shape::Line(other, along, other_length)) => {
            let space = |[x, y]: [f64; 2]| Vector3::new(x, y, 0.0);
            Straight {
                through: space(through),
                direction: space(direction),
                length,
            }
            .apart(
                Straight {
                    through: space(other),
                    direction: space(along),
                    length: other_length,
                },
                tolerances,
            )
        }
        (Shape::Point(_), Shape::Point(_) | Shape::Line(..))
        | (Shape::Line(..), Shape::Point(_)) => incidence(first, second).map(|at| [at; 2]),
        _ => None,
    }
}

/// How far `expected` lies outside the closed interval.
fn outside([low, high]: [f64; 2], expected: f64) -> f64 {
    (low - expected).max(expected - high).max(0.0)
}

/// How far the lengths of one or more segments sum from `expected`.
fn total_length(lengths: impl Iterator<Item = Option<f64>>, expected: f64) -> Option<f64> {
    let lengths = lengths.collect::<Option<Vec<_>>>()?;
    (!lengths.is_empty()).then(|| (lengths.iter().sum::<f64>() - expected).abs())
}

/// A line of space, bounded from `through` along `direction` where it has a
/// length.
#[derive(Clone, Copy)]
struct Straight {
    through: Vector3,
    direction: Vector3,
    length: Option<f64>,
}

impl Straight {
    fn spread(self) -> f64 {
        self.length.map_or(0.0, |length| 2.0 / length)
    }

    fn ends(self) -> impl Iterator<Item = Vector3> {
        std::iter::once(self.through).chain(
            self.length
                .map(|length| self.through + self.direction.scale(length)),
        )
    }

    /// The least and the greatest distance to `other`, a line parallel to
    /// this one within the angular tolerance and what the linear tolerance of
    /// the segments' ends leaves of their directions: the distance from each
    /// end of each segment to the other line, with what the linear tolerance
    /// leaves of a segment's line beyond its ends.
    fn apart(self, other: Self, tolerances: Tolerances) -> Option<[f64; 2]> {
        let linear = tolerances.linear.get();
        let angle = self.direction.cross(other.direction).norm().min(1.0);
        let spread = self.spread() + other.spread();
        if angle.portable_asin() > linear.mul_add(spread, tolerances.angular.get()) {
            return None;
        }
        let unbounded = self.length.is_none() && other.length.is_none();
        let mut range = [f64::INFINITY, f64::NEG_INFINITY];
        for (ends, line) in [(self, other), (other, self)] {
            if ends.length.is_none() && !unbounded {
                continue;
            }
            for end in ends.ends() {
                let offset = end - line.through;
                let along = offset.dot(line.direction);
                let beyond = line
                    .length
                    .map_or(0.0, |length| (along - length).max(-along).max(0.0));
                let slack = linear * line.spread() * beyond;
                let distance = offset.cross(line.direction).norm();
                range = [
                    range[0].min(distance - slack),
                    range[1].max(distance + slack),
                ];
            }
        }
        Some(range)
    }
}

/// The distance between two points along the sketch's x or y axis.
fn axis_separation(first: Shape, second: Shape, axis: usize) -> Option<f64> {
    let (Shape::Point(first), Shape::Point(second)) = (first, second) else {
        return None;
    };
    Some((first[axis] - second[axis]).abs())
}

#[cfg(test)]
mod tests;

mod spatial;
