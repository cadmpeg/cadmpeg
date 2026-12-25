// SPDX-License-Identifier: Apache-2.0
//! Compact `ConstraintDYS` records of an admitted compact sketch.
//!
//! The sketch owns the `ConstraintDYS` records of its roster. The named
//! payload fields `ftype`, `elts`, and `values` carry the type, the ordered
//! operands, and the value record (`catia.md` §7.3).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::curve_points::CurvePoints;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DistanceAxis, EntityRole, Operand, Planar, PlanarCurve, RadialMeasure,
    SketchRelation,
};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::design::stated_relation::CurvePoint;
use cadmpeg_ir::ids::IdentityKeyTail;
use cadmpeg_ir::scalar::{Angle, Length};

use super::contours::POINT_MM;
use super::geometry::projection_mode;
use super::record::{ConstraintRecord, SketchRecord};
use super::SketchRecords;
use crate::design_feature::DesignFeatureTransfer;
use crate::design_v11::classes::SKETCH_SUPPORTS;
use crate::design_v11::dimensions::degrees_to_radians;
use crate::ids::neutral_history_id;
use crate::layout::sketch_constraint_type_name as type_name;
use crate::native::feature_tree::NamedFields;
use crate::native::named_records::{NamedRecord, NamedRecords};
use crate::wire::stored_identity::StoredIdentity;

/// A name that has no entity states this much more than the type.
const NAMED_TYPE_BASE: u32 = 3;

const FIXED: u32 = 32;
const DISTANCE: u32 = 33;
const COINCIDENT: u32 = 34;
const CONCENTRIC: u32 = 35;
const TANGENT: u32 = 36;
const LENGTH: u32 = 37;
const ANGLE: u32 = 38;
const PARALLEL: u32 = 40;
const PERPENDICULAR: u32 = 42;
const RADIUS: u32 = 44;
const SYMMETRIC: u32 = 45;
const EQUIDISTANT: u32 = 46;
const HORIZONTAL: u32 = 49;
const VERTICAL: u32 = 50;
const MIDPOINT: u32 = 51;

/// Transfer compact sketch constraints whose type and operands close.
pub(super) fn transfer(
    ctx: &DecodeContext<'_>,
    records: &SketchRecords<'_, '_>,
    feature_transfer: &mut DesignFeatureTransfer,
) -> Result<(), CodecError> {
    let sketches = feature_transfer
        .sketches()
        .map(|sketch| {
            records
                .compact_sketch(sketch)
                .map(|record| SketchConstraints::new(ctx, record, sketch, records.named))
                .transpose()
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut owners = HashMap::<&str, usize>::new();
    for member in sketches.iter().flatten().flat_map(|owned| &owned.members) {
        *owners.entry(member.entity.id.as_str()).or_default() += 1;
    }
    let mut transferred = Vec::new();
    let mut results = Vec::with_capacity(sketches.len());
    for owned in sketches {
        let Some(mut owned) = owned else {
            results.push((false, Vec::new(), Vec::new()));
            continue;
        };
        let mut leftover = false;
        for member in std::mem::take(&mut owned.members) {
            let records = if owners.get(member.entity.id.as_str()) == Some(&1) {
                owned.records(ctx, member)?
            } else {
                None
            };
            match records {
                Some(records) => {
                    ctx.charge_entities(1, "admit CATIA sketch constraint")?;
                    transferred.extend(records);
                }
                None => leftover = true,
            }
        }
        let line_ends = owned.points.minted(&owned.sketch).collect();
        results.push((leftover, line_ends, owned.roles()));
    }
    feature_transfer.constraints.extend(transferred);
    for (sketch, (leftover, line_ends, roles)) in feature_transfer.sketches_mut().zip(results) {
        sketch.unstated_constraints = leftover;
        sketch.line_ends = line_ends;
        sketch.roles = roles;
    }
    Ok(())
}

/// One compact sketch, its `ConstraintDYS` records, and the operands its
/// constraints can name.
struct SketchConstraints<'n, 'a> {
    named: &'n NamedRecords<'a>,
    sketch: SketchId,
    points: CurvePoints<'n>,
    /// The elements that have a curve.
    drawn: Vec<&'n SketchEntityId>,
    members: Vec<&'n NamedRecord<'a>>,
    /// The operand of each member entity identity.
    operands: HashMap<u32, Member<'n>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Point,
    Line,
    Circle,
}

#[derive(Clone)]
enum Member<'n> {
    Curve(&'n SketchEntityId, Shape),
    Frame(PrincipalEntity),
}

impl<'n> Member<'n> {
    fn shape(&self) -> Shape {
        match self {
            Self::Curve(_, shape) => *shape,
            Self::Frame(PrincipalEntity::Origin) => Shape::Point,
            Self::Frame(_) => Shape::Line,
        }
    }

    fn operand(&self) -> Operand<Planar> {
        match self {
            Self::Curve(id, _) => Operand::Entity((*id).clone()),
            Self::Frame(principal) => Operand::Frame(*principal),
        }
    }

    fn curve(&self) -> Option<&'n SketchEntityId> {
        match self {
            Self::Curve(id, _) => Some(id),
            Self::Frame(_) => None,
        }
    }
}

impl<'n, 'a> SketchConstraints<'n, 'a> {
    fn new(
        ctx: &DecodeContext<'_>,
        record: &NamedRecord<'_>,
        sketch: &'n SketchRecord,
        named: &'n NamedRecords<'a>,
    ) -> Result<Self, CodecError> {
        let curves = sketch
            .drawn()
            .map(|(id, native_ref, curve)| {
                let shape = match curve {
                    PlanarCurve::Point(_) => Some(Shape::Point),
                    PlanarCurve::Line { .. } => Some(Shape::Line),
                    PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. } => Some(Shape::Circle),
                    _ => None,
                };
                (native_ref, (id, shape))
            })
            .collect::<HashMap<_, _>>();
        let mut seen = HashSet::new();
        let mut members = Vec::new();
        let mut operands = HashMap::new();
        let roster = named.members(ctx, record)?.into_iter().flatten();
        let mut drawn = Vec::new();
        for member in roster {
            if projection_mode(member.class()).is_some() {
                drawn.extend(named.members(ctx, member)?.into_iter().flatten());
            }
            let entity = member.entity;
            if !seen.insert(entity.entity_id) {
                continue;
            }
            match member.class() {
                "ConstraintDYS" => members.push(member),
                class if SKETCH_SUPPORTS.contains(&class) => operands.extend(
                    frame_members(ctx, member, named)?
                        .into_iter()
                        .map(|(id, principal)| (id, Member::Frame(principal))),
                ),
                _ => drawn.push(member),
            }
        }
        // The rank of each point at a place of a curve that a record gives it.
        let mut given = HashMap::new();
        for member in drawn {
            let entity = member.entity;
            let Some((id, shape)) = curves.get(entity.id.as_str()) else {
                continue;
            };
            if let Some(shape) = shape {
                operands.insert(entity.entity_id, Member::Curve(id, *shape));
            }
            for (field, places) in SELECTED_POINTS {
                let point = named.target(member, field);
                if let Some((point, _)) = point.and_then(|it| curves.get(it.entity.id.as_str())) {
                    for (rank, place) in places.iter().enumerate() {
                        given.entry((*id, *place, *point)).or_insert(rank);
                    }
                }
            }
        }
        let selected = given.len();
        for (order, member) in members.iter().enumerate() {
            let stored = StoredConstraint::read(member.fields());
            let Some(stored) = stored.filter(|stored| stored.kind == CONCENTRIC) else {
                continue;
            };
            let members = stored.operands.iter().map(|id| operands.get(id));
            if let Some((point, circle)) = members
                .collect::<Option<Vec<_>>>()
                .and_then(|members| point_and_circle(&members))
            {
                given
                    .entry((circle, CurvePoint::Center, point))
                    .or_insert(selected + order);
            }
        }
        let ids = sketch.drawn().map(|(id, ..)| id).collect::<Vec<_>>();
        let mut points = CurvePoints::new(
            sketch
                .drawn()
                .map(|(id, _, curve)| (id, Some(Cow::Borrowed(curve)))),
        );
        points.stand(ctx, POINT_MM, |curve, place, point| {
            given.get(&(ids[curve], place, ids[point])).copied()
        })?;
        Ok(Self {
            named,
            sketch: sketch.id.clone(),
            points,
            drawn: ids,
            members,
            operands,
        })
    }

    /// The roles of the points at the ends and the centers of the curves.
    fn roles(&self) -> Vec<(SketchEntityId, EntityRole<Planar>)> {
        let points = self.drawn.iter();
        points
            .flat_map(|id| {
                let roles = self.points.roles(id).into_iter();
                roles.map(|role| ((*id).clone(), role))
            })
            .collect()
    }

    /// What `constraint` states. The place of a point at a center is a role of
    /// the point and no relation.
    fn records(
        &mut self,
        ctx: &DecodeContext<'_>,
        constraint: &NamedRecord<'_>,
    ) -> Result<Option<Vec<ConstraintRecord>>, CodecError> {
        let entity = constraint.entity;
        let Some(stored) = StoredConstraint::read(constraint.fields()) else {
            return Ok(None);
        };
        let operands = stored.operands.iter().map(|id| self.operands.get(id));
        let Some(operands) = operands.collect::<Option<Vec<_>>>() else {
            return Ok(None);
        };
        let value = stored
            .value
            .and_then(|id| self.named.record(&entity.object_graph, id)?.value()?.real());
        let Ok(id) = neutral_history_id(
            &entity.id,
            &cadmpeg_ir::identity_component!("sketch-constraint"),
        ) else {
            return Ok(None);
        };
        let relations = match (stored.kind, operands.as_slice(), value) {
            (LENGTH, [Member::Curve(line, Shape::Line)], Some(value)) => {
                line_length(ctx, &mut self.points, line, DistanceAxis::Aligned, value)?
                    .map(|length| vec![length])
            }
            (LENGTH, [Member::Curve(line, Shape::Line), axis @ Member::Frame(_)], Some(value))
                if axis.shape() == Shape::Line =>
            {
                let along = DistanceAxis::Along(axis.operand());
                line_length(ctx, &mut self.points, line, along, value)?.map(|length| vec![length])
            }
            (CONCENTRIC, members, _) if point_and_circle(members).is_some() => {
                point_and_circle(members).and_then(|(point, circle)| {
                    let center = self.points.standing(circle, CurvePoint::Center)?;
                    Some(if center == point {
                        Vec::new()
                    } else {
                        vec![SketchRelation::Coincident {
                            a: Operand::Entity(point.clone()),
                            b: Operand::Entity(center.clone()),
                        }]
                    })
                })
            }
            (
                COINCIDENT,
                [a @ Member::Curve(_, Shape::Circle), b @ Member::Curve(_, Shape::Circle)],
                _,
            ) => {
                let (a, b) = (a.operand(), b.operand());
                let members = vec![a.clone(), b.clone()];
                Some(vec![
                    SketchRelation::Concentric { a, b },
                    SketchRelation::Equal { members },
                ])
            }
            _ => relation(stored.kind, &operands, value).map(|relation| vec![relation]),
        };
        Ok(relations.map(|relations| {
            let records = relations.into_iter().enumerate();
            records
                .map(|(index, relation)| {
                    let id = if index == 0 {
                        id.clone()
                    } else {
                        id.clone()
                            .with_key_tail(&IdentityKeyTail::percent_encode("/equal"))
                    };
                    ConstraintRecord {
                        id: SketchConstraintId::from(id),
                        sketch: self.sketch.clone(),
                        relation,
                        native_ref: Some(entity.id.clone()),
                    }
                })
                .collect()
        }))
    }
}

/// The fields of a curve that select its points. An arc whose sense is
/// negative one exchanges its ends, so an end point can stand at either.
const SELECTED_POINTS: [(&str, &[CurvePoint]); 3] = [
    ("StartPoint", &[CurvePoint::Start, CurvePoint::End]),
    ("EndPoint", &[CurvePoint::End, CurvePoint::Start]),
    ("Center", &[CurvePoint::Center]),
];

/// The point and the circle of two operands that are one of each.
fn point_and_circle<'n>(
    operands: &[&Member<'n>],
) -> Option<(&'n SketchEntityId, &'n SketchEntityId)> {
    match operands {
        [Member::Curve(point, Shape::Point), Member::Curve(circle, Shape::Circle)]
        | [Member::Curve(circle, Shape::Circle), Member::Curve(point, Shape::Point)] => {
            Some((point, circle))
        }
        _ => None,
    }
}

/// The axis records that the support of a sketch lists, as the axes of the sketch.
fn frame_members(
    ctx: &DecodeContext<'_>,
    support: &NamedRecord<'_>,
    named: &NamedRecords<'_>,
) -> Result<Vec<(u32, PrincipalEntity)>, CodecError> {
    Ok(named
        .members(ctx, support)?
        .into_iter()
        .flatten()
        .filter_map(|member| {
            let principal = match member.class() {
                "2DAxis_Origin" | "Origin" => PrincipalEntity::Origin,
                "2DAxis_HDirection" | "HDirection" => PrincipalEntity::XAxis,
                "2DAxis_VDirection" | "VDirection" => PrincipalEntity::YAxis,
                _ => return None,
            };
            Some((member.entity.entity_id, principal))
        })
        .collect())
}

/// The stored type, operand identities, and value identity of a constraint.
#[derive(Debug, PartialEq, Eq)]
struct StoredConstraint {
    kind: u32,
    operands: Vec<u32>,
    value: Option<u32>,
}

impl StoredConstraint {
    /// `None` where a byte of the payload belongs to no field, or a field
    /// repeats.
    fn read(fields: &NamedFields<'_>) -> Option<Self> {
        fields.is_complete().then_some(())?;
        let value = if fields.contains("values") {
            let [value] = fields.list("values")? else {
                return None;
            };
            Some(*value)
        } else {
            None
        };
        Some(Self {
            kind: type_number(fields.identity("ftype")?)?,
            operands: fields.list("elts")?.to_vec(),
            value,
        })
    }
}

/// The number of the constraint type that a stored identity names.
fn type_number(identity: &[u8]) -> Option<u32> {
    let identity = StoredIdentity::read(identity)?;
    identity.entity().or_else(|| {
        let name: &[u8; type_name::LEN] = identity.name()?.try_into().ok()?;
        name.starts_with(&type_name::PREFIX_VALUE).then_some(())?;
        View::u32_be_at(name, type_name::NUMBER)?.checked_sub(NAMED_TYPE_BASE)
    })
}

/// The length of a line, as the distance of its ends along `along`.
fn line_length<'n>(
    ctx: &DecodeContext<'_>,
    points: &mut CurvePoints<'n>,
    line: &'n SketchEntityId,
    along: DistanceAxis<Planar>,
    value: f64,
) -> Result<Option<SketchRelation<Planar>>, CodecError> {
    let ends = [CurvePoint::Start, CurvePoint::End];
    points.locate(ctx, ends.map(|end| (line, Some(end))))?;
    let end = |end| Some(Operand::Entity(points.at(line, end)?.0.clone()));
    let [start, end] = ends.map(end);
    Ok(start
        .zip(end)
        .zip(Length::new(value))
        .map(|((a, b), value)| SketchRelation::Distance {
            a,
            b,
            along: Some(along),
            doubled: None,
            value: Dimension::Literal(value),
        }))
}

/// The one relation of a constraint over its operands, other than a line length
/// or the place of a point. A dimension without a stored value, and an operand
/// list that `catia.md` §7.3 does not state for the type, have none.
fn relation(kind: u32, operands: &[&Member], value: Option<f64>) -> Option<SketchRelation<Planar>> {
    use Shape::{Circle, Line, Point};
    let shapes = operands
        .iter()
        .map(|member| member.shape())
        .collect::<Vec<_>>();
    let length = || value.and_then(Length::new).map(Dimension::Literal);
    if let [only] = operands {
        let of = only.curve()?.clone();
        return match (kind, shapes.as_slice()) {
            (FIXED, [_]) if value.is_none() => Some(SketchRelation::Fixed {
                of: Operand::Entity(of),
            }),
            (RADIUS, [Circle]) => Some(SketchRelation::Radial {
                of,
                measure: RadialMeasure::Radius,
                value: length()?,
            }),
            _ => None,
        };
    }
    let (first, second) = (operands.first()?, operands.get(1)?);
    let (a, b) = (first.operand(), second.operand());
    Some(match (kind, shapes.as_slice()) {
        (COINCIDENT, [Point, _] | [_, Point]) => SketchRelation::Coincident { a, b },
        (COINCIDENT, [Line, Line]) => SketchRelation::Collinear { a, b },
        (CONCENTRIC, [Circle, Circle]) => SketchRelation::Concentric { a, b },
        (TANGENT, [Circle, Circle | Line] | [Line, Circle]) => SketchRelation::Tangent {
            a,
            b,
            contact: None,
        },
        (PARALLEL, [Line, Line]) => SketchRelation::Parallel { a, b },
        (PERPENDICULAR, [Line, Line]) => SketchRelation::Perpendicular { a, b },
        (HORIZONTAL, [Line, Line]) => SketchRelation::Horizontal {
            a: beside(operands, PrincipalEntity::XAxis)?,
            b: None,
        },
        (VERTICAL, [Line, Line]) => SketchRelation::Vertical {
            a: beside(operands, PrincipalEntity::YAxis)?,
            b: None,
        },
        (MIDPOINT, [Point, Line]) => midpoint(first, second)?,
        (MIDPOINT, [Line, Point]) => midpoint(second, first)?,
        (ANGLE, [Line, Line]) => SketchRelation::Angle {
            between: AngleOperands::Between([a, b]),
            sector: None,
            value: Dimension::Literal(Angle::new(degrees_to_radians(value?))?),
        },
        (DISTANCE, [Point | Line, Point | Line]) => SketchRelation::Distance {
            a,
            b,
            along: Some(DistanceAxis::Aligned),
            doubled: None,
            value: length()?,
        },
        (DISTANCE, [Point, Point, Line]) => SketchRelation::Distance {
            a,
            b,
            along: Some(DistanceAxis::Along(operands.get(2)?.operand())),
            doubled: None,
            value: length()?,
        },
        (SYMMETRIC, [Point, Point, Line] | [Line, Line, Line] | [Circle, Circle, Line]) => {
            SketchRelation::Symmetric {
                a,
                b,
                about: operands.get(2)?.operand(),
            }
        }
        (EQUIDISTANT, [Point, Point, Point] | [Line, Line, Point]) => {
            let from = operands.get(2)?.operand();
            SketchRelation::EqualDistance {
                first: [a, from.clone()],
                second: [b, from],
            }
        }
        _ => return None,
    })
}

/// The curve of an operand pair whose other operand is `axis`.
fn beside(operands: &[&Member], axis: PrincipalEntity) -> Option<Operand<Planar>> {
    match operands {
        [curve @ Member::Curve(..), Member::Frame(frame)]
        | [Member::Frame(frame), curve @ Member::Curve(..)]
            if *frame == axis =>
        {
            Some(curve.operand())
        }
        _ => None,
    }
}

fn midpoint(point: &Member, line: &Member) -> Option<SketchRelation<Planar>> {
    Some(SketchRelation::Midpoint {
        point: point.curve()?.clone(),
        of: Operand::Entity(line.curve()?.clone()),
    })
}

#[cfg(test)]
mod tests;
