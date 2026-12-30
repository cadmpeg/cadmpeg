// SPDX-License-Identifier: Apache-2.0
//! A construction's `resolved`, and each `resolved_in` value, against each
//! input that arithmetic on its reference's stored values decides (part 10,
//! Caches): a point, line, plane, or frame reference under `Coincident`,
//! `Parallel`, `Perpendicular`, `Offset`, `Angle`, `Midway` between two
//! points, or `Coordinates`, and `Center` or `AxisOf` of a circle or arc.
//! Lengths agree within the linear tolerance and directions within the
//! angular tolerance; each disagreement is a Warning.
//!
//! A reference is read from a nested construction's value in the same
//! configuration, from a principal entity of the definition, and, for
//! `resolved` alone, from
//! a pick anchored in the current state that resolves to a vertex, a
//! straight or circular edge, or a planar or cylindrical face of the current
//! geometry. A principal entity and a picked entity are read in the frame
//! the construction states its values in (§5.2), through rigid maps only:
//! the bodies' placement of the entity, then the inverse of that frame. A
//! construction whose `after` holds a step other than `Flip`
//! states a value its inputs do not fix, and is not checked.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::OnceCell;
use std::f64::consts::PI;

use super::super::frames::{self, held_by, relative, Placement};
use super::super::matching::StateTopology;
use super::super::warning;
use super::dimension_value;
use cadmpeg_ir::design::configuration::DesignConfiguration;
use cadmpeg_ir::design::construction::{
    AnyConstruction, AxisValue, ConstructionInput, ConstructionView, CurveValue, FrameValue,
    InputReference, PlaneValue, PostStep, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::{Bound, Dimension};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::design::sketch_measure::Straight;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::queries::design::DesignRecords;
use cadmpeg_ir::report::check::Finding;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::UnitVector3;

#[derive(Clone, Copy)]
enum Locus {
    Point(Vector3),
    Direction(Vector3),
    Line(Vector3, Vector3),
    Plane(Vector3, Vector3),
    Round(Vector3, Vector3),
    Axis(Vector3, Vector3),
    Frame(Vector3, [Vector3; 3]),
}

#[derive(Clone, Copy)]
enum Measure {
    Length,
    Angle,
}

type Residuals = Vec<(f64, Measure)>;

struct Reader<'a, 'v> {
    index: &'v DesignRecords<'a>,
    chain: Vec<&'a DesignConfiguration>,
    configuration: Option<&'a str>,
    frame: Option<Placement>,
    current: &'v OnceCell<StateTopology<'a>>,
}

pub(in crate::validate::design) fn check_construction<'a>(
    index: &DesignRecords<'a>,
    construction: ConstructionView<'a>,
    scope: Option<&str>,
    frame: &dyn Fn(Option<&str>) -> Option<Placement>,
    current: &OnceCell<StateTopology<'a>>,
    at: &str,
    findings: &mut Vec<Finding>,
) {
    if matches!(construction, ConstructionView::Curve(_)) {
        return;
    }
    let after = construction.after();
    if after.iter().any(|step| !matches!(step, PostStep::Flip(_))) {
        return;
    }
    let tolerances = index.ir.tolerances;
    let (linear, angular) = (tolerances.linear.get(), tolerances.angular.get());
    let active = scope
        .and_then(|scope| index.scopes.get(scope))
        .and_then(|scope| scope.active_configuration.as_ref())
        .map(cadmpeg_ir::design::ids::ConfigurationId::as_str);
    let mut values: Vec<(Option<&'a str>, Value)> = Vec::new();
    if let Some(value) = value_of(construction, None) {
        values.push((None, value));
    }
    for configuration in configurations(construction) {
        if let Some(value) = value_of(construction, Some(configuration)) {
            values.push((Some(configuration), value));
        }
    }
    let inputs = construction.inputs();
    for (configuration, value) in values {
        let Some(chain) = index.configuration_chain(scope, configuration.or(active)) else {
            continue;
        };
        let reader = Reader {
            index,
            chain,
            configuration,
            frame: frame(configuration.filter(|configuration| Some(*configuration) != active)),
            current,
        };
        for input in inputs {
            let residuals = reader.residual(value, input).unwrap_or_default();
            let Some(residual) = residuals
                .into_iter()
                .filter(|(residual, measure)| {
                    *residual
                        > match measure {
                            Measure::Length => linear,
                            Measure::Angle => angular,
                        }
                })
                .map(|(residual, _)| residual)
                .reduce(f64::max)
            else {
                continue;
            };
            {
                let which = configuration.map_or_else(
                    || "resolved".to_owned(),
                    |configuration| format!("resolved_in {configuration}"),
                );
                warning(
                    findings,
                    at,
                    cadmpeg_ir::rule!(
                        "design.construction-misses-input",
                        "a construction's {which} misses its {:?} input by {residual}",
                        input.role.as_ref().map(|role| &role.relation)
                    ),
                );
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Value {
    Point(Vector3),
    Direction(Vector3),
    Axis(Vector3, Vector3),
    Plane(Vector3, Vector3, Vector3),
    Frame(Vector3, [Vector3; 3]),
}

fn point(value: FinitePoint3) -> Vector3 {
    let point = value.get();
    Vector3::new(point.x, point.y, point.z)
}

fn placed(placement: Placement, locus: Locus) -> Option<Locus> {
    let at = |at: Vector3| {
        let moved = frames::point(placement, Point3::new(at.x, at.y, at.z))?;
        Some(Vector3::new(moved.x, moved.y, moved.z))
    };
    let along = |along: Vector3| frames::vector(placement, along);
    Some(match locus {
        Locus::Point(origin) => Locus::Point(at(origin)?),
        Locus::Direction(direction) => Locus::Direction(along(direction)?),
        Locus::Line(origin, direction) => Locus::Line(at(origin)?, along(direction)?),
        Locus::Plane(origin, normal) => Locus::Plane(at(origin)?, along(normal)?),
        Locus::Round(center, axis) => Locus::Round(at(center)?, along(axis)?),
        Locus::Axis(origin, axis) => Locus::Axis(at(origin)?, along(axis)?),
        Locus::Frame(origin, [x, y, z]) => {
            Locus::Frame(at(origin)?, [along(x)?, along(y)?, along(z)?])
        }
    })
}

fn unit(value: UnitVector3) -> Vector3 {
    Vector3::from(value)
}

fn axis_value(value: &AxisValue) -> Value {
    Value::Axis(point(value.origin), unit(value.direction))
}

fn plane_value(value: &PlaneValue) -> Value {
    Value::Plane(point(value.origin), unit(value.normal), unit(value.x_axis))
}

fn frame_value(value: &FrameValue) -> Value {
    Value::Frame(
        point(value.origin),
        [unit(value.x_axis), unit(value.y_axis), unit(value.z_axis)],
    )
}

fn value_of(construction: ConstructionView<'_>, configuration: Option<&str>) -> Option<Value> {
    macro_rules! read {
        ($c:expr, $map:expr) => {
            match configuration {
                None => $c.resolved.as_ref().map($map),
                Some(configuration) => $c
                    .resolved_in
                    .iter()
                    .find(|(id, _)| id.as_str() == configuration)
                    .map(|(_, value)| $map(value)),
            }
        };
    }
    match construction {
        ConstructionView::Point(c) => read!(c, |value: &FinitePoint3| Value::Point(point(*value))),
        ConstructionView::Direction(c) => {
            read!(c, |value: &UnitVector3| Value::Direction(unit(*value)))
        }
        ConstructionView::Axis(c) => read!(c, axis_value),
        ConstructionView::Plane(c) => read!(c, plane_value),
        ConstructionView::Frame(c) => read!(c, frame_value),
        ConstructionView::Curve(_) => None,
    }
}

fn configurations(construction: ConstructionView<'_>) -> Vec<&str> {
    construction
        .resolved_in()
        .into_iter()
        .map(cadmpeg_ir::design::ids::ConfigurationId::as_str)
        .collect()
}

fn subject(value: Value, subject: Subject) -> Option<Locus> {
    match (value, subject) {
        (Value::Point(point), Subject::Whole) => Some(Locus::Point(point)),
        (Value::Direction(direction), Subject::Whole) => Some(Locus::Direction(direction)),
        (Value::Axis(origin, direction), Subject::Whole) => Some(Locus::Line(origin, direction)),
        (Value::Plane(origin, normal, _), Subject::Whole) => Some(Locus::Plane(origin, normal)),
        (Value::Plane(origin, ..) | Value::Frame(origin, _), Subject::Origin) => {
            Some(Locus::Point(origin))
        }
        (Value::Plane(origin, _, x), Subject::XAxis) => Some(Locus::Line(origin, x)),
        (Value::Plane(origin, normal, x), Subject::YAxis) => {
            Some(Locus::Line(origin, normal.cross(x)))
        }
        (Value::Frame(origin, axes), Subject::Whole) => Some(Locus::Plane(origin, axes[2])),
        (Value::Frame(origin, axes), Subject::XAxis) => Some(Locus::Line(origin, axes[0])),
        (Value::Frame(origin, axes), Subject::YAxis) => Some(Locus::Line(origin, axes[1])),
        (Value::Frame(origin, axes), Subject::ZAxis) => Some(Locus::Line(origin, axes[2])),
        _ => None,
    }
}

fn direction(locus: Locus) -> Option<Vector3> {
    match locus {
        Locus::Direction(direction)
        | Locus::Line(_, direction)
        | Locus::Plane(_, direction)
        | Locus::Round(_, direction)
        | Locus::Axis(_, direction) => Some(direction),
        Locus::Frame(_, axes) => Some(axes[2]),
        Locus::Point(_) => None,
    }
}

fn skew(first: Vector3, second: Vector3) -> f64 {
    let zero = Vector3::new(0.0, 0.0, 0.0);
    Straight::new(zero, first)
        .sine(Straight::new(zero, second))
        .portable_asin()
}

fn to_line(point: Vector3, origin: Vector3, direction: Vector3) -> f64 {
    Straight::new(origin, direction).distance(point)
}

fn add_vec(a: Vector3, b: Vector3) -> Vector3 {
    Vector3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

fn sub_vec(a: Vector3, b: Vector3) -> Vector3 {
    Vector3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

fn to_plane(point: Vector3, origin: Vector3, normal: Vector3) -> f64 {
    Straight::new(origin, normal).along(point)
}

fn incidence(subject: Locus, reference: Locus) -> Option<Residuals> {
    let length = |residual: f64| Some(vec![(residual, Measure::Length)]);
    match (subject, reference) {
        (Locus::Point(first), Locus::Point(second)) => length(sub_vec(first, second).norm()),
        (Locus::Point(point), Locus::Line(origin, direction))
        | (Locus::Line(origin, direction), Locus::Point(point)) => {
            length(to_line(point, origin, direction))
        }
        (
            Locus::Point(point),
            Locus::Plane(origin, normal) | Locus::Frame(origin, [_, _, normal]),
        )
        | (Locus::Plane(origin, normal), Locus::Point(point)) => {
            length(to_plane(point, origin, normal).abs())
        }
        (Locus::Line(origin, direction), Locus::Plane(at, normal))
        | (Locus::Plane(at, normal), Locus::Line(origin, direction)) => Some(vec![
            (
                direction.dot(normal).abs().min(1.0).portable_asin(),
                Measure::Angle,
            ),
            (to_plane(origin, at, normal).abs(), Measure::Length),
        ]),
        (Locus::Line(origin, direction), Locus::Line(other, other_direction)) => Some(vec![
            (skew(direction, other_direction), Measure::Angle),
            (to_line(origin, other, other_direction), Measure::Length),
        ]),
        (Locus::Plane(origin, normal), Locus::Plane(other, other_normal)) => Some(vec![
            (skew(normal, other_normal), Measure::Angle),
            (to_plane(origin, other, other_normal).abs(), Measure::Length),
        ]),
        _ => None,
    }
}

impl Reader<'_, '_> {
    fn value<T: Bound + Clone>(&self, dimension: &Dimension<T>) -> Option<T> {
        dimension_value(self.index, &self.chain, dimension)
    }

    fn references(&self, input: &ConstructionInput) -> Option<Vec<Locus>> {
        match input.reference.as_ref()? {
            InputReference::Built(built) => Some(vec![self.built(built)?]),
            InputReference::Picks(selection) => {
                let Picks::Named(picks) = &selection.picks else {
                    return None;
                };
                picks
                    .as_slice()
                    .iter()
                    .map(|pick| match &pick.target {
                        PickTarget::Principal {
                            entity,
                            container: None,
                        } if pick.context.is_none() => {
                            placed(relative(self.frame?, None)?, principal_locus(*entity))
                        }
                        _ if self.configuration.is_none()
                            && matches!(selection.at, Anchor::Current) =>
                        {
                            match pick.resolved.as_deref()? {
                                [entity] => self.entity(entity),
                                _ => None,
                            }
                        }
                        _ => None,
                    })
                    .collect()
            }
        }
    }

    fn built(&self, built: &AnyConstruction) -> Option<Locus> {
        let view = match built.view() {
            ConstructionView::Curve(c) => {
                let value = match self.configuration {
                    None => c.resolved.as_ref(),
                    Some(configuration) => c
                        .resolved_in
                        .iter()
                        .find(|(id, _)| id.as_str() == configuration)
                        .map(|(_, value)| value),
                }?;
                return match value {
                    CurveValue::Segment { start, end } => {
                        let (start, end) = (point(*start), point(*end));
                        Some(Locus::Line(start, sub_vec(end, start).unit()?))
                    }
                    CurveValue::Arc { center, normal, .. }
                    | CurveValue::Circle { center, normal, .. } => {
                        Some(Locus::Round(point(*center), unit(*normal)))
                    }
                };
            }
            view => view,
        };
        Some(match value_of(view, self.configuration)? {
            Value::Point(point) => Locus::Point(point),
            Value::Direction(direction) => Locus::Direction(direction),
            Value::Axis(origin, direction) => Locus::Line(origin, direction),
            Value::Plane(origin, normal, _) => Locus::Plane(origin, normal),
            Value::Frame(origin, axes) => Locus::Frame(origin, axes),
        })
    }

    fn entity(&self, entity: &EntityRef) -> Option<Locus> {
        let topology = self
            .current
            .get_or_init(|| StateTopology::of_geometry(&self.index.ir.geometry));
        let (locus, bodies) = match entity {
            EntityRef::Vertex(id) => {
                let vertex = topology.vertices.get(id.as_str())?;
                let at = topology.points.get(vertex.point.as_str())?;
                let locus = Locus::Point(point(at.position()));
                (locus, topology.vertex_bodies(id.as_str()))
            }
            EntityRef::Edge(id) => {
                let curve = topology.edges.get(id.as_str())?.curve()?;
                let locus = match &topology.curves.get(curve.as_str())?.geometry {
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) => {
                        Locus::Line(point(line.origin()), unit(line.direction()))
                    }
                    CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => {
                        Locus::Round(point(circle.center()), unit(*circle.frame().axis()))
                    }
                    _ => return None,
                };
                (locus, topology.edge_bodies(id.as_str()))
            }
            EntityRef::Face(id) => {
                let face = topology.faces.get(id.as_str())?;
                let locus = match &topology.surfaces.get(face.surface.as_str())?.geometry {
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => {
                        Locus::Plane(point(plane.origin()), unit(*plane.frame().axis()))
                    }
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => {
                        Locus::Round(point(cylinder.origin()), unit(*cylinder.frame().axis()))
                    }
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) => {
                        Locus::Axis(point(cone.origin()), unit(*cone.frame().axis()))
                    }
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)) => {
                        Locus::Round(point(torus.center()), unit(*torus.frame().axis()))
                    }
                    _ => return None,
                };
                let body = topology.face_body(id.as_str()).map(|body| body.id.as_str());
                (locus, body.into_iter().collect())
            }
            _ => return None,
        };
        let held = held_by(
            bodies
                .iter()
                .filter_map(|body| topology.bodies.get(body).copied()),
        )?;
        placed(relative(self.frame?, held)?, locus)
    }

    fn residual(&self, value: Value, input: &ConstructionInput) -> Option<Residuals> {
        let role = input.role.as_ref()?;
        let subject = subject(value, role.subject)?;
        let angle = |residual: f64| Some(vec![(residual, Measure::Angle)]);
        let length = |residual: f64| Some(vec![(residual, Measure::Length)]);
        match &role.relation {
            Relation::Coincident => {
                let [reference] = self.references(input)?[..] else {
                    return None;
                };
                incidence(subject, reference)
            }
            Relation::Parallel => {
                let [reference] = self.references(input)?[..] else {
                    return None;
                };
                angle(skew(direction(subject)?, direction(reference)?))
            }
            Relation::Perpendicular => {
                let [reference] = self.references(input)?[..] else {
                    return None;
                };
                let (first, second) = (direction(subject)?, direction(reference)?);
                let planar = |locus: Locus| matches!(locus, Locus::Plane(..) | Locus::Frame(..));
                let linear = |locus: Locus| matches!(locus, Locus::Line(..) | Locus::Direction(_));
                if (planar(subject) && linear(reference)) || (linear(subject) && planar(reference))
                {
                    return angle(skew(first, second));
                }
                angle(first.dot(second).abs().min(1.0).portable_asin())
            }
            Relation::Offset => {
                let [reference] = self.references(input)?[..] else {
                    return None;
                };
                let Some(ScalarDimension::Length(distance)) = &input.value else {
                    return None;
                };
                let distance = self.value(distance)?.get().abs();
                match (subject, reference) {
                    (Locus::Point(first), Locus::Point(second)) => {
                        length((sub_vec(first, second).norm() - distance).abs())
                    }
                    (Locus::Point(point), Locus::Plane(origin, normal))
                    | (Locus::Plane(origin, normal), Locus::Point(point)) => {
                        length((to_plane(point, origin, normal).abs() - distance).abs())
                    }
                    (Locus::Plane(origin, normal), Locus::Plane(other, other_normal)) => {
                        Some(vec![
                            (skew(normal, other_normal), Measure::Angle),
                            (
                                (to_plane(origin, other, other_normal).abs() - distance).abs(),
                                Measure::Length,
                            ),
                        ])
                    }
                    _ => None,
                }
            }
            Relation::Angle => {
                let [reference] = self.references(input)?[..] else {
                    return None;
                };
                let Some(ScalarDimension::Angle(expected)) = &input.value else {
                    return None;
                };
                let expected = f64::rem_euclid(self.value(expected)?.get().abs(), PI);
                let (first, second) = (direction(subject)?, direction(reference)?);
                let between = first.dot(second).clamp(-1.0, 1.0).portable_acos();
                let difference = (expected - between).abs();
                angle(difference.min((PI - expected - between).abs()))
            }
            Relation::Midway => {
                if input.value.is_some() {
                    return None;
                }
                match (&self.references(input)?[..], subject) {
                    ([Locus::Point(first), Locus::Point(second)], Locus::Point(at)) => {
                        length(sub_vec(at, add_vec(*first, *second).scale(0.5)).norm())
                    }
                    (
                        [Locus::Plane(first, first_normal), Locus::Plane(second, second_normal)],
                        Locus::Plane(origin, normal),
                    ) => {
                        let angular = self.index.ir.tolerances.angular.get();
                        if skew(*first_normal, *second_normal) > angular {
                            return None;
                        }
                        let same_side = if first_normal.dot(*second_normal) >= 0.0 {
                            1.0
                        } else {
                            -1.0
                        };
                        let first_distance = to_plane(origin, *first, *first_normal);
                        let second_distance = to_plane(origin, *second, *second_normal);
                        Some(vec![
                            (skew(normal, *first_normal), Measure::Angle),
                            (skew(normal, *second_normal), Measure::Angle),
                            (
                                (first_distance + same_side * second_distance).abs() * 0.5,
                                Measure::Length,
                            ),
                        ])
                    }
                    _ => None,
                }
            }
            Relation::Coordinates => self.coordinates(subject, input),
            Relation::Center => {
                let [Locus::Round(center, _)] = self.references(input)?[..] else {
                    return None;
                };
                let Locus::Point(at) = subject else {
                    return None;
                };
                length(sub_vec(at, center).norm())
            }
            Relation::AxisOf => {
                let [Locus::Round(center, axis) | Locus::Axis(center, axis)] =
                    self.references(input)?[..]
                else {
                    return None;
                };
                let Locus::Line(origin, direction) = subject else {
                    return None;
                };
                Some(vec![
                    (skew(direction, axis), Measure::Angle),
                    (to_line(origin, center, axis), Measure::Length),
                ])
            }
            _ => None,
        }
    }

    fn coordinates(&self, subject: Locus, input: &ConstructionInput) -> Option<Residuals> {
        let (origin, axes) = match &input.reference {
            None => (
                Vector3::new(0.0, 0.0, 0.0),
                [
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                ],
            ),
            Some(_) => match self.references(input)?[..] {
                [Locus::Frame(origin, axes)] => (origin, axes),
                _ => return None,
            },
        };
        let in_frame = |[x, y, z]: [f64; 3]| {
            add_vec(
                add_vec(axes[0].scale(x), axes[1].scale(y)),
                axes[2].scale(z),
            )
        };
        match (subject, input.value.as_ref()?) {
            (Locus::Point(at), ScalarDimension::Position { x, y, z }) => {
                let expected = add_vec(
                    origin,
                    in_frame([
                        self.value(x)?.get(),
                        self.value(y)?.get(),
                        self.value(z)?.get(),
                    ]),
                );
                Some(vec![(sub_vec(at, expected).norm(), Measure::Length)])
            }
            (
                Locus::Direction(direction) | Locus::Line(_, direction),
                ScalarDimension::Components { x, y, z },
            ) => {
                let expected = in_frame([
                    self.value(x)?.get(),
                    self.value(y)?.get(),
                    self.value(z)?.get(),
                ])
                .unit()?;
                Some(vec![(skew(direction, expected), Measure::Angle)])
            }
            (Locus::Plane(at, normal), ScalarDimension::PlaneEquation { a, b, c, d }) => {
                if input.reference.is_some() {
                    return None;
                }
                let coefficients = Vector3::new(
                    self.value(a)?.get(),
                    self.value(b)?.get(),
                    self.value(c)?.get(),
                );
                let magnitude = coefficients.norm();
                let unit_normal = coefficients.unit()?;
                Some(vec![
                    (skew(normal, unit_normal), Measure::Angle),
                    (
                        (coefficients.dot(at) - self.value(d)?.get()).abs() / magnitude,
                        Measure::Length,
                    ),
                ])
            }
            _ => None,
        }
    }
}

fn principal_locus(principal: PrincipalEntity) -> Locus {
    let origin = Vector3::new(0.0, 0.0, 0.0);
    let [x, y, z] = [
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    ];
    if let Some(normal) = principal.plane_normal() {
        return Locus::Plane(origin, normal.into());
    }
    match principal {
        PrincipalEntity::Origin => Locus::Point(origin),
        PrincipalEntity::XAxis => Locus::Line(origin, x),
        PrincipalEntity::YAxis => Locus::Line(origin, y),
        PrincipalEntity::ZAxis => Locus::Line(origin, z),
        _ => Locus::Frame(origin, [x, y, z]),
    }
}

#[cfg(test)]
mod tests;
