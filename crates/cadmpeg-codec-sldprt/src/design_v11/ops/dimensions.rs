// SPDX-License-Identifier: Apache-2.0
//! The dimensions that the sketch objects store with their operands.

use std::collections::HashMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId, SketchConstraintId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DefiningRole, DistanceAxis, Operand, Planar, PlanarCurve, RadialMeasure,
    SketchConstraint, SketchEntity, SketchRelation,
};
use cadmpeg_ir::design::stated_relation::Statement;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, Length};

use super::super::swept::Context;
use super::outside::{place_operand, Place, Stated};
use super::relation_groups::curve;
use super::sizes::{ANGLE, LENGTH};
use super::{Out, Reader};
use crate::design_read::relations::{ArrayKind, RowRelations};

/// The dimensions that size the relations of an offset, which hold their value.
const OFFSET_CLASSES: [&str; 2] = ["sgOffsetDim", "sgSkOffsetDim"];

const EPS_DIMENSION: f64 = 1.0e-6;
/// The relation codes of what a circle dimension measures.
const RADIUS: u32 = 3;
const DIAMETER: u32 = 15;

/// A dimension of a sketch of the feature `owner`.
#[derive(Debug, Clone)]
pub(in crate::design_v11) struct RowDimension {
    pub(in crate::design_v11) relation: SketchConstraintId,
    pub(in crate::design_v11) sketch: SketchId,
    pub(in crate::design_v11) owner: FeatureId,
    pub(in crate::design_v11) class: String,
    pub(in crate::design_v11) name: String,
    pub(in crate::design_v11) measure: Option<u32>,
    /// The operands, or none where a handle names nothing that the design states.
    pub(in crate::design_v11) operands: Option<Vec<(ArrayKind, Place)>>,
}

/// The dimensions that the design states.
#[derive(Debug, Default)]
pub(in crate::design_v11) struct Sized {
    pub(in crate::design_v11) added: Vec<SketchConstraint<Planar>>,
    /// The dimensions whose stored value the geometry does not have, or whose class the decoder
    /// does not state.
    pub(in crate::design_v11) unstated: Vec<SketchConstraintId>,
}

/// What a dimension measures, before its value is known.
enum Form {
    Distance([Operand<Planar>; 2], DistanceAxis<Planar>),
    Angle([Operand<Planar>; 2]),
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
        let Some(relation) = reader.sized(row, read) else {
            sized.unstated.push(row.relation.clone());
            continue;
        };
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

/// The point or the line of an operand of a distance.
enum Locus {
    Point(Point2),
    Line([Point2; 2]),
}

fn locus(context: &Context<'_>, operand: &Operand<Planar>) -> Option<Locus> {
    let Operand::Entity(entity) = operand else {
        return None;
    };
    match curve(context, entity)? {
        PlanarCurve::Point(point) => Some(Locus::Point(point.get())),
        PlanarCurve::Line { start, end } => Some(Locus::Line([start.get(), end.get()])),
        _ => None,
    }
}

/// The one curve that a length dimension names, beside which it can name a point of the curve.
fn measured_curve(operands: Vec<(ArrayKind, Operand<Planar>)>) -> Option<Operand<Planar>> {
    let curves = operands.into_iter().filter(|(kind, _)| kind.is_curve());
    crate::sole::sole(curves).map(|(_, curve)| curve)
}

/// The center point of an arc or a circle of the sketch, from which a distance to it is measured.
fn center(entities: &[SketchEntity<Planar>], operand: Operand<Planar>) -> Option<Operand<Planar>> {
    let Operand::Entity(arc) = &operand else {
        return Some(operand);
    };
    let defines = |entity: &&SketchEntity<Planar>| {
        let mut roles = entity.roles.iter();
        roles.any(|held| &held.of == arc && held.role == DefiningRole::Center)
    };
    let point = crate::sole::sole(entities.iter().filter(defines))?;
    Some(Operand::Entity(point.id.clone()))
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

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= EPS_DIMENSION * a.abs().max(b.abs()).max(1.0)
}

impl Reader<'_> {
    /// The relation that the dimension `row` states, where the geometry of the sketch has its
    /// value or an operand lies outside the sketch.
    fn sized(&mut self, row: &RowDimension, read: &RowRelations) -> Option<SketchRelation<Planar>> {
        let form = self.measured(row, read)?;
        let context = self.context;
        match form {
            Form::Angle([a, b]) => {
                let turn = |operand: &Operand<Planar>| match locus(context, operand)? {
                    Locus::Line([start, end]) => Some((end.v - start.v).atan2(end.u - start.u)),
                    Locus::Point(_) => None,
                };
                let between = turn(&a).zip(turn(&b)).map(|(a, b)| b - a);
                let holds = |value: f64| {
                    let agrees = between.is_none_or(|between| {
                        let whole = std::f64::consts::PI;
                        let rest = |angle: f64| {
                            let rest = f64::rem_euclid(angle, whole);
                            rest.min(whole - rest)
                        };
                        near(rest(between), rest(value))
                    });
                    Angle::new(value).filter(|_| agrees)
                };
                let value = self.named_size(&row.name, &ANGLE, holds)?;
                Some(SketchRelation::Angle {
                    between: AngleOperands::Between([a, b]),
                    sector: None,
                    value,
                })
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
                let holds = |value| Length::new(value).filter(|_| near(value, size));
                let value = self.named_size(&row.name, &LENGTH, holds)?;
                Some(SketchRelation::Radial { of, measure, value })
            }
            Form::Length(of) => {
                let Operand::Entity(of) = of else {
                    return None;
                };
                let value = self.named_size(&row.name, &LENGTH, Length::new)?;
                Some(SketchRelation::Length {
                    of: vec![of],
                    value,
                })
            }
            Form::Distance([a, b], along) => {
                let loci = locus(context, &a).zip(locus(context, &b));
                let apart = loci.and_then(|(a, b)| distance(&a, &b, &along));
                let own = matches!((&a, &b), (Operand::Entity(_), Operand::Entity(_)));
                if own && apart.is_none() {
                    return None;
                }
                let mut doubled = false;
                let holds = |value: f64| {
                    let agrees = apart.is_none_or(|apart| near(value.abs(), apart.abs()));
                    Length::new(value).filter(|_| agrees)
                };
                let mut value = self.named_size(&row.name, &LENGTH, holds);
                if value.is_none() {
                    let twice = |value: f64| {
                        let agrees =
                            apart.is_some_and(|apart| near(value.abs(), 2.0 * apart.abs()));
                        Length::new(value).filter(|_| agrees)
                    };
                    value = self.named_size(&row.name, &LENGTH, twice);
                    doubled = value.is_some();
                }
                let (a, b) = if apart.is_some_and(|apart| apart < 0.0) {
                    (b, a)
                } else {
                    (a, b)
                };
                Some(SketchRelation::Distance {
                    a,
                    b,
                    along: Some(along),
                    doubled: doubled.then_some(true),
                    sides: None,
                    value: value?,
                })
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
            ("sgAnglDim", [Line, Line]) => Some(Form::Angle([operands.next()?, operands.next()?])),
            (class, [Point | Arc | Line, Point | Arc | Line]) => {
                let along = match class {
                    "sgPntPntDist" | "sgPntLineDist" | "sgLLDist" => DistanceAxis::Aligned,
                    "sgPntPntHorDist" | "sgPntPntHorzDist" => DistanceAxis::Horizontal,
                    "sgPntPntVerDist" | "sgPntPntVertDist" => DistanceAxis::Vertical,
                    _ => return None,
                };
                let [a, b] = [operands.next()?, operands.next()?];
                let ends = kinds.iter().zip([a, b]).map(|(kind, operand)| match kind {
                    Arc => center(self.context.entities, operand),
                    _ => Some(operand),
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
        let from = |name: &str| center(&points, Operand::Entity(id(name)));
        assert_eq!(from("arc"), Some(Operand::Entity(id("center"))));
        assert_eq!(from("other"), None);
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
