// SPDX-License-Identifier: Apache-2.0
//! The dimensions that the sketch objects store with their operands.

use std::cell::Cell;
use std::collections::HashMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId, SketchConstraintId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, CircleSide, DefiningRole, DistanceAxis, Operand, Planar, PlanarCurve,
    RadialMeasure, SketchConstraint, SketchEntity, SketchRelation,
};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::design::stated_relation::Statement;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, Length};

use super::super::swept::Context;
use super::outside::{place_operand, Place, Stated};
use super::relation_groups::curve;
use super::sizes::{ANGLE, LENGTH};
use super::{Out, Reader};
use crate::design_read::relations::{ArrayKind, RowRelations};
use crate::stored::NATIVE_TO_IR;

/// The dimensions that size the relations of an offset, which hold their value.
const OFFSET_CLASSES: [&str; 2] = ["sgOffsetDim", "sgSkOffsetDim"];

const EPS_DIMENSION: f64 = 1.0e-6;
/// The relation codes of what a circle dimension measures.
const RADIUS: u32 = 3;
const DIAMETER: u32 = 15;
/// The relation code of a distance that is measured to both sides of a center line.
const DOUBLED: u32 = 41;
/// The relation code of an angle that is measured to both sides of a center line, which the design
/// does not state.
const DOUBLED_ANGLE: u32 = 84;
/// The numbers of the sides of an arc toward the other operand of a distance and away from it.
const NEAR: u16 = 2;
const FAR: u16 = 3;

/// A dimension of a sketch of the feature `owner`.
#[derive(Debug, Clone)]
pub(in crate::design_v11) struct RowDimension {
    pub(in crate::design_v11) relation: SketchConstraintId,
    pub(in crate::design_v11) sketch: SketchId,
    pub(in crate::design_v11) owner: FeatureId,
    pub(in crate::design_v11) class: String,
    pub(in crate::design_v11) name: String,
    /// The value that the sketch stores with the dimension, in metres or in radians: that of the
    /// configuration whose geometry the sketch has.
    pub(in crate::design_v11) value: Option<f64>,
    pub(in crate::design_v11) measure: Option<u32>,
    /// The operands, or none where a handle names nothing that the design states.
    pub(in crate::design_v11) operands: Option<Vec<(ArrayKind, Place)>>,
    /// The number of the side of each operand at which an arc is measured.
    pub(in crate::design_v11) sides: Option<[u16; 2]>,
    /// The direction in the sketch from which the angle of one line is measured.
    pub(in crate::design_v11) direction: Option<[f64; 3]>,
}

impl RowDimension {
    /// The value that the sketch stores, as a length of the design.
    fn length(&self) -> Option<f64> {
        self.value.map(|value| value * NATIVE_TO_IR)
    }
}

/// The dimensions that the design states.
#[derive(Debug, Default)]
pub(in crate::design_v11) struct Sized {
    pub(in crate::design_v11) added: Vec<SketchConstraint<Planar>>,
    /// The dimensions whose class or operands the decoder does not state.
    pub(in crate::design_v11) unstated: Vec<SketchConstraintId>,
    /// The dimensions whose value the stored geometry does not have.
    pub(in crate::design_v11) differing: Vec<SketchConstraintId>,
}

/// What a dimension measures, before its value is known.
enum Form {
    Distance([DistanceEnd; 2], DistanceAxis<Planar>),
    Angle(AngleOperands<Planar>),
    Radial(Operand<Planar>),
    Length(Operand<Planar>),
}

pub(in crate::design_v11) fn state(
    features: &[Feature],
    context: &Context<'_>,
    (dimensions, read): (&[RowDimension], &RowRelations),
    constraints: &[SketchConstraint<Planar>],
    out: &mut Out,
    stated: &mut Stated,
) -> Sized {
    let mut sized = Sized::default();
    let mut bound = HashMap::<(&SketchId, ParameterId), (&SketchConstraintId, bool)>::new();
    for constraint in constraints {
        if let Some(parameter) = parameter(&constraint.relation) {
            let native = matches!(constraint.relation, SketchRelation::Native { .. });
            let key = (&constraint.sketch, parameter.clone());
            bound.entry(key).or_insert((&constraint.id, native));
        }
    }
    let mut seen = std::collections::HashSet::new();
    let geometry_hole_profiles = HashMap::new();
    for row in dimensions {
        if OFFSET_CLASSES.contains(&row.class.as_str()) {
            continue;
        }
        let feature = context.sketch_feature(features, &row.owner);
        let Some((feature, record)) =
            feature.and_then(|feature| Some((feature, context.read.record(feature)?)))
        else {
            continue;
        };
        let Some(parameter) = context.entries.owned(&feature.id, &row.name) else {
            sized.unstated.push(row.relation.clone());
            continue;
        };
        if !seen.insert((&row.sketch, parameter)) {
            continue;
        }
        let known = bound.get(&(&row.sketch, parameter.clone())).copied();
        if known.is_some_and(|(_, native)| !native) {
            continue;
        }
        let mut reader = Reader {
            feature,
            record,
            context,
            geometry_hole_profiles: &geometry_hole_profiles,
            body: true,
            out,
        };
        let Some((relation, held)) = reader.sized(row, read) else {
            sized.unstated.push(row.relation.clone());
            continue;
        };
        if !held {
            sized.differing.push(row.relation.clone());
        }
        match known {
            Some((native, _)) => {
                let statement = Statement::Relations(relation, Vec::new());
                stated.relations.push((native.clone(), statement));
            }
            None => sized.added.push(SketchConstraint::new(
                row.relation.clone(),
                row.sketch.clone(),
                relation,
            )),
        }
    }
    sized
}

/// An operand of a distance.
struct DistanceEnd {
    operand: Operand<Planar>,
    /// The place of an arc or a circle that the distance is measured at.
    side: Option<CircleSide>,
}

/// The parameter that the value of `relation` is bound to.
fn parameter(relation: &SketchRelation<Planar>) -> Option<&ParameterId> {
    use cadmpeg_ir::design::construction::ScalarDimension;
    fn of<T>(value: &Dimension<T>) -> Option<&ParameterId> {
        match value {
            Dimension::Parameter(parameter) | Dimension::Negated(parameter) => Some(parameter),
            Dimension::Literal(_) => None,
        }
    }
    match relation {
        SketchRelation::Distance { value, .. }
        | SketchRelation::Radial { value, .. }
        | SketchRelation::Length { value, .. } => of(value),
        SketchRelation::Angle { value, .. } => of(value),
        SketchRelation::Native { values, .. } => match values.as_slice() {
            [ScalarDimension::Length(value)] => of(value),
            [ScalarDimension::Angle(value)] => of(value),
            _ => None,
        },
        _ => None,
    }
}

/// The point or the line of an operand of a distance. An arc has its center and its radius.
enum Locus {
    Point(Point2),
    Line([Point2; 2]),
    Arc(Point2, f64),
}

fn locus(context: &Context<'_>, operand: &Operand<Planar>) -> Option<Locus> {
    let Operand::Entity(entity) = operand else {
        return None;
    };
    match curve(context, entity)? {
        PlanarCurve::Point(point) => Some(Locus::Point(point.get())),
        PlanarCurve::Line { start, end } => Some(Locus::Line([start.get(), end.get()])),
        PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. } => {
            Some(Locus::Arc(center.get(), radius.get()))
        }
        _ => None,
    }
}

/// The one curve that a length dimension names, beside which it can name a point of the curve.
fn measured_curve(operands: Vec<(ArrayKind, Operand<Planar>)>) -> Option<Operand<Planar>> {
    let curves = operands.into_iter().filter(|(kind, _)| kind.is_curve());
    crate::sole::sole(curves).map(|(_, curve)| curve)
}

/// The center point of an arc or a circle of the sketch, from which a distance to it is measured.
/// `None` where the sketch states no such point, or the operand lies outside the sketch.
fn center(entities: &[SketchEntity<Planar>], operand: &Operand<Planar>) -> Option<DistanceEnd> {
    let Operand::Entity(arc) = operand else {
        return None;
    };
    let defines = |entity: &&SketchEntity<Planar>| {
        let mut roles = entity.roles.iter();
        roles.any(|held| &held.of == arc && held.role == DefiningRole::Center)
    };
    let point = crate::sole::sole(entities.iter().filter(defines))?;
    Some(DistanceEnd {
        operand: Operand::Entity(point.id.clone()),
        side: None,
    })
}

/// The axis of the sketch that lies along `direction`.
fn sketch_axis(direction: [f64; 3]) -> Option<PrincipalEntity> {
    match direction.map(|component| near(component.abs(), 1.0)) {
        [true, false, false] => Some(PrincipalEntity::XAxis),
        [false, true, false] => Some(PrincipalEntity::YAxis),
        _ => None,
    }
}

/// The angle from `a` to `b` at `vertex`.
fn angle_at(vertex: Point2, [a, b]: [Point2; 2]) -> f64 {
    let turn = |to: Point2| (to.v - vertex.v).atan2(to.u - vertex.u);
    turn(b) - turn(a)
}

/// The angle that the geometry of the sketch has between `operands`, and the turn after which it
/// repeats: half a turn between two lines, whose directions are free, and a whole one at a point.
fn turned(context: &Context<'_>, operands: &AngleOperands<Planar>) -> Option<(f64, f64)> {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    match operands {
        AngleOperands::Between([a, b]) => {
            let turn = |operand: &Operand<Planar>| match operand {
                Operand::Frame(PrincipalEntity::XAxis) => Some(0.0),
                Operand::Frame(PrincipalEntity::YAxis) => Some(FRAC_PI_2),
                _ => match locus(context, operand)? {
                    Locus::Line([start, end]) => Some((end.v - start.v).atan2(end.u - start.u)),
                    Locus::Point(_) | Locus::Arc(..) => None,
                },
            };
            Some((turn(b)? - turn(a)?, PI))
        }
        AngleOperands::Points(points) => {
            let [a, vertex, b] = points.each_ref().map(|point| match curve(context, point)? {
                PlanarCurve::Point(point) => Some(point.get()),
                _ => None,
            });
            Some((angle_at(vertex?, [a?, b?]), TAU))
        }
        AngleOperands::Sweep(_) => None,
    }
}

/// The place on an arc that the stored `number` of a side names.
fn side(number: u16) -> CircleSide {
    match number {
        NEAR => CircleSide::Near,
        FAR => CircleSide::Far,
        _ => CircleSide::Center,
    }
}

/// The distance of `point` from the line through `line`.
fn off_line(point: Point2, line: [Point2; 2]) -> f64 {
    let [start, end] = line;
    let (u, v) = (end.u - start.u, end.v - start.v);
    (((point.v - start.v) * u - (point.u - start.u) * v) / u.hypot(v)).abs()
}

fn distance(a: &Locus, b: &Locus, along: &DistanceAxis<Planar>) -> Option<f64> {
    match (a, b, along) {
        (Locus::Point(a), Locus::Point(b), DistanceAxis::Aligned) => {
            Some((b.u - a.u).hypot(b.v - a.v))
        }
        (Locus::Point(a), Locus::Point(b), DistanceAxis::Horizontal) => Some(b.u - a.u),
        (Locus::Point(a), Locus::Point(b), DistanceAxis::Vertical) => Some(b.v - a.v),
        (Locus::Point(point), Locus::Line(line), DistanceAxis::Aligned)
        | (Locus::Line(line), Locus::Point(point), DistanceAxis::Aligned) => {
            Some(off_line(*point, *line))
        }
        (Locus::Line(a), Locus::Line(b), DistanceAxis::Aligned) => Some(off_line(a[0], *b)),
        _ => None,
    }
}

/// The distance of two operands, each arc measured at its side. Where two arcs have one center, both
/// places lie on one ray from it.
fn measured_distance(
    a: (&Locus, Option<CircleSide>),
    b: (&Locus, Option<CircleSide>),
    along: &DistanceAxis<Planar>,
) -> Option<f64> {
    let middle = |(locus, side): (&Locus, Option<CircleSide>)| match *locus {
        Locus::Arc(center, radius) => Some((Locus::Point(center), side?.reach(radius))),
        Locus::Point(point) => Some((Locus::Point(point), 0.0)),
        Locus::Line(line) => Some((Locus::Line(line), 0.0)),
    };
    let ((a, first), (b, second)) = (middle(a)?, middle(b)?);
    let apart = distance(&a, &b, along)?;
    if first == 0.0 && second == 0.0 {
        return Some(apart);
    }
    let measured = if near(apart, 0.0) {
        first.abs() - second.abs()
    } else {
        apart.abs() + first + second
    };
    Some(measured.abs().copysign(apart))
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= EPS_DIMENSION * a.abs().max(b.abs()).max(1.0)
}

impl Reader<'_> {
    /// The relation that the dimension `row` states, and whether the geometry of the sketch has its
    /// value, or the one that the sketch stores for its own configuration. An operand outside the
    /// sketch has no geometry to compare.
    fn sized(
        &mut self,
        row: &RowDimension,
        read: &RowRelations,
    ) -> Option<(SketchRelation<Planar>, bool)> {
        let form = self.measured(row, read)?;
        let context = self.context;
        match form {
            Form::Angle(between) => {
                let turned = turned(context, &between);
                let held = Cell::new(true);
                let agrees = |value: f64| {
                    turned.is_none_or(|(turned, whole)| {
                        let rest = |angle: f64| {
                            let rest = f64::rem_euclid(angle, whole);
                            rest.min(whole - rest)
                        };
                        near(rest(turned), rest(value))
                    })
                };
                let holds = |value: f64| {
                    held.set(agrees(value) || row.value.is_some_and(agrees));
                    Angle::new(value)
                };
                let value = self.named_size(&row.name, &ANGLE, holds)?;
                let sector = None;
                let relation = SketchRelation::Angle {
                    between,
                    sector,
                    value,
                };
                Some((relation, held.get()))
            }
            Form::Radial(of) => {
                let Operand::Entity(of) = of else {
                    return None;
                };
                let radius = match curve(context, &of)? {
                    PlanarCurve::Circle { radius, .. } | PlanarCurve::Arc { radius, .. } => {
                        radius.get()
                    }
                    _ => return None,
                };
                let (measure, size) = match row.measure? {
                    RADIUS => (RadialMeasure::Radius, radius),
                    DIAMETER => (RadialMeasure::Diameter, 2.0 * radius),
                    _ => return None,
                };
                let held = Cell::new(true);
                let holds = |value| {
                    held.set(near(value, size) || row.length().is_some_and(|own| near(own, size)));
                    Length::new(value)
                };
                let value = self.named_size(&row.name, &LENGTH, holds)?;
                Some((SketchRelation::Radial { of, measure, value }, held.get()))
            }
            Form::Length(of) => {
                let Operand::Entity(of) = of else {
                    return None;
                };
                let value = self.named_size(&row.name, &LENGTH, Length::new)?;
                let of = vec![of];
                Some((SketchRelation::Length { of, value }, true))
            }
            Form::Distance([a, b], along) => {
                let loci = locus(context, &a.operand).zip(locus(context, &b.operand));
                let apart = loci.and_then(|(first, second)| {
                    measured_distance((&first, a.side), (&second, b.side), &along)
                });
                let own = matches!(
                    (&a.operand, &b.operand),
                    (Operand::Entity(_), Operand::Entity(_))
                );
                let sided = a.side.is_some() || b.side.is_some();
                if own && apart.is_none() {
                    return None;
                }
                let doubled = row.measure == Some(DOUBLED);
                let held = Cell::new(true);
                let agrees = |value: f64| {
                    let whole = |apart: f64| if doubled { 2.0 * apart } else { apart }.abs();
                    apart.is_none_or(|apart| near(value.abs(), whole(apart)))
                };
                let holds = |value: f64| {
                    held.set(agrees(value) || row.length().is_some_and(agrees));
                    Length::new(value)
                };
                let value = self.named_size(&row.name, &LENGTH, holds)?;
                let (a, b) = if apart.is_some_and(|apart| apart < 0.0) {
                    (b, a)
                } else {
                    (a, b)
                };
                let sides = [a.side, b.side].map(|side| side.unwrap_or(CircleSide::Center));
                let relation = SketchRelation::Distance {
                    a: a.operand,
                    b: b.operand,
                    along: Some(along),
                    doubled: doubled.then_some(true),
                    sides: sided.then_some(sides),
                    value,
                };
                Some((relation, held.get()))
            }
        }
    }

    fn measured(&mut self, row: &RowDimension, read: &RowRelations) -> Option<Form> {
        use ArrayKind::{Arc, Line, Point};
        let at = self.context.sketch_anchor(&row.owner);
        let operands = row.operands.as_ref()?.iter();
        let operands =
            operands.map(|(kind, place)| Some((*kind, place_operand(self, place, read, &at)?)));
        let operands = operands.collect::<Option<Vec<_>>>()?;
        if ["sgArcLenDim", "sgSplineLengthDim", "sgLoopLengthDim"].contains(&row.class.as_str()) {
            return measured_curve(operands).map(Form::Length);
        }
        let kinds = operands.iter().map(|(kind, _)| *kind).collect::<Vec<_>>();
        let mut operands = operands.into_iter().map(|(_, operand)| operand);
        match (row.class.as_str(), kinds.as_slice()) {
            ("sgCircleDim" | "sgSameCircleDim", [Arc]) => Some(Form::Radial(operands.next()?)),
            ("sgAnglDim", [Line, Line]) if row.measure != Some(DOUBLED_ANGLE) => {
                let between = [operands.next()?, operands.next()?];
                Some(Form::Angle(AngleOperands::Between(between)))
            }
            ("sgOneEntAnglDim", [Line, Point] | [Point, Line]) => {
                let axis = Operand::Frame(sketch_axis(row.direction?)?);
                let line = operands.nth(kinds.iter().position(|kind| *kind == Line)?)?;
                Some(Form::Angle(AngleOperands::Between([axis, line])))
            }
            ("sgValG3Dim", [Point, Point, Point]) => {
                let points = operands.map(|operand| match operand {
                    Operand::Entity(point) => Some(point),
                    Operand::Frame(_) | Operand::Model(_) => None,
                });
                let points = points.collect::<Option<Vec<_>>>()?;
                let [vertex, first, second] = points.try_into().ok()?;
                let points = [first, vertex, second];
                Some(Form::Angle(AngleOperands::Points(points)))
            }
            (class, [Point | Arc | Line, Point | Arc | Line]) => {
                let along = match class {
                    "sgPntPntDist" | "sgPntLineDist" | "sgLLDist" => DistanceAxis::Aligned,
                    "sgPntPntHorDist" | "sgPntPntHorzDist" => DistanceAxis::Horizontal,
                    "sgPntPntVerDist" | "sgPntPntVertDist" => DistanceAxis::Vertical,
                    _ => return None,
                };
                let sides = row
                    .sides
                    .map_or([CircleSide::Center; 2], |sides| sides.map(side));
                let ends = kinds.iter().zip(operands).zip(sides);
                let ends = ends.map(|((kind, operand), side)| {
                    if *kind != Arc {
                        let side = None;
                        return Some(DistanceEnd { operand, side });
                    }
                    let entities = self.context.entities;
                    let at_center = side == CircleSide::Center;
                    let point = at_center.then(|| center(entities, &operand)).flatten();
                    Some(point.unwrap_or(DistanceEnd {
                        operand,
                        side: Some(side),
                    }))
                });
                let ends = ends.collect::<Option<Vec<_>>>()?;
                Some(Form::Distance(ends.try_into().ok()?, along))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_dimension_measures_the_one_curve_that_it_names() {
        let own = |name: &str| {
            let id = format!("sldprt:model:sketch-entity#test:{name}");
            Operand::Entity(cadmpeg_test_support::ids::mint(&id))
        };
        let point = || (ArrayKind::Point, own("point"));
        let spline = || (ArrayKind::Spline, own("spline"));
        assert_eq!(measured_curve(vec![point(), spline()]), Some(own("spline")));
        assert_eq!(measured_curve(vec![spline()]), Some(own("spline")));
        assert_eq!(measured_curve(vec![point()]), None);
    }

    #[test]
    fn a_distance_to_an_arc_is_measured_from_its_center() {
        use cadmpeg_ir::design::ids::SketchEntityId;
        use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityRole};
        use cadmpeg_ir::scalar::FinitePoint2;
        use cadmpeg_test_support::ids::mint;

        let id =
            |name: &str| mint::<SketchEntityId>(&format!("sldprt:model:sketch-entity#test:{name}"));
        let point = |name: &str, role| {
            let place = PlanarCurve::Point(FinitePoint2::ZERO);
            let sketch = mint("sldprt:model:sketch#test");
            SketchEntity {
                roles: vec![EntityRole {
                    of: id("arc"),
                    role,
                }],
                ..SketchEntity::new(id(name), sketch, EntityDefinition::Free(place))
            }
        };
        let points = [
            point("end", DefiningRole::End),
            point("center", DefiningRole::Center),
        ];
        let from = |name: &str| {
            let end = center(&points, &Operand::Entity(id(name)));
            end.map(|end| (end.operand, end.side))
        };
        let stated = (Operand::Entity(id("center")), None);
        assert_eq!(from("arc"), Some(stated));
        assert_eq!(from("other"), None);
    }

    #[test]
    fn the_angle_of_one_line_is_measured_from_an_axis_of_the_sketch() {
        let (half, none) = (std::f64::consts::FRAC_1_SQRT_2, 0.0);
        for (direction, axis) in [
            ([-1.0, none, none], Some(PrincipalEntity::XAxis)),
            ([-none, -1.0, -none], Some(PrincipalEntity::YAxis)),
            ([none, none, 1.0], None),
            ([half, half, none], None),
        ] {
            assert_eq!(sketch_axis(direction), axis, "{direction:?}");
        }
    }

    #[test]
    fn the_angle_of_three_points_lies_at_its_vertex() {
        let vertex = Point2::new(1.0, 1.0);
        let ends = [Point2::new(3.0, 1.0), Point2::new(1.0, 4.0)];
        assert!(near(angle_at(vertex, ends), std::f64::consts::FRAC_PI_2));
    }

    #[test]
    fn a_distance_is_measured_at_the_stored_side_of_each_arc() {
        let arc = |u, v, radius| Locus::Arc(Point2::new(u, v), radius);
        let (large, small) = (arc(0.0, 0.0, 5.0), arc(-6.0, 8.0, 2.0));
        let inner = arc(0.0, 0.0, 2.0);
        let point = Locus::Point(Point2::new(-6.0, 8.0));
        let line = Locus::Line([Point2::new(0.0, 8.0), Point2::new(4.0, 8.0)]);
        let (aligned, across) = (DistanceAxis::Aligned, DistanceAxis::Horizontal);
        for (a, b, sides, along, expected) in [
            (&large, &small, [1, 1], &aligned, 10.0),
            (&large, &small, [2, 2], &aligned, 3.0),
            (&large, &small, [3, 2], &aligned, 13.0),
            (&large, &small, [3, 3], &aligned, 17.0),
            (&large, &small, [3, 3], &across, -13.0),
            (&large, &point, [2, 2], &aligned, 5.0),
            (&line, &large, [3, 2], &aligned, 3.0),
            (&large, &inner, [3, 3], &aligned, 3.0),
            (&large, &inner, [2, 3], &aligned, 3.0),
        ] {
            let [first, second] = sides.map(side);
            let value = measured_distance((a, Some(first)), (b, Some(second)), along);
            assert!(near(value.unwrap(), expected), "{sides:?} {value:?}");
        }
        assert_eq!(
            measured_distance((&large, None), (&point, None), &aligned),
            None
        );
    }

    #[test]
    fn a_distance_is_signed_along_an_axis_and_measured_square_to_a_line() {
        let point = |u, v| Locus::Point(Point2::new(u, v));
        let line = || Locus::Line([Point2::new(0.0, 1.0), Point2::new(4.0, 1.0)]);
        let between = |a: &Locus, b: &Locus, along| distance(a, b, &along);
        let (low, high) = (point(0.0, 0.0), point(3.0, 4.0));
        assert_eq!(between(&low, &high, DistanceAxis::Aligned), Some(5.0));
        assert_eq!(between(&high, &low, DistanceAxis::Horizontal), Some(-3.0));
        assert_eq!(between(&low, &high, DistanceAxis::Vertical), Some(4.0));
        assert_eq!(between(&high, &line(), DistanceAxis::Aligned), Some(3.0));
        assert_eq!(between(&line(), &high, DistanceAxis::Vertical), None);
    }
}
