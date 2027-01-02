// SPDX-License-Identifier: Apache-2.0
//! Compact `ConstraintDYS` records of an admitted compact sketch.
//!
//! The sketch owns the `ConstraintDYS` records of its roster. The named
//! payload fields `ftype`, `elts`, and `values` carry the type, the ordered
//! operands, and the value record (`catia.md` §7.3).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::curve_points::CurvePoints;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, AngleSector, DistanceAxis, Operand, Planar, PlanarCurve, RadialMeasure,
    SketchRelation,
};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::design::sketch_measure;
use cadmpeg_ir::design::stated_relation::{CurvePoint, EntityClass};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::units::Tolerances;

use super::geometry::projection_mode;
use super::SketchRecords;
use crate::classes::SKETCH_SUPPORTS;
use crate::design_feature::DesignFeatureTransfer;
use crate::ids::neutral_history_id;
use crate::math::degrees_to_radians;
use crate::native::feature_tree::NamedFields;
use crate::native::named_records::{NamedRecord, NamedRecords};
use crate::sketch_record::{ConstraintRecord, SketchRecord};
use crate::wire::stored_identity::StoredIdentity;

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
const ELLIPSE_SECOND_RADIUS: u32 = 52;
const ELLIPSE_FIRST_RADIUS: u32 = 53;

/// The document that defines the compact sketch constraint types.
const CONSTRAINT_DOCUMENT: [u8; 16] = [
    0x09, 0xdc, 0x64, 0x11, 0x00, 0x00, 0x01, 0x1e, 0x35, 0xdc, 0x47, 0xa1, 0x00, 0x00, 0x00, 0x01,
];
/// The prefix of the prefixed names that state compact sketch constraint types.
const CONSTRAINT_TYPE_PREFIX: [u8; 12] = [
    0x09, 0xdc, 0x64, 0x11, 0x00, 0x00, 0x01, 0x1e, 0x35, 0xdc, 0x47, 0xa9,
];
/// The prefix of the prefixed name that states a radial distance measured to a
/// sketch centerline (`DI-22`).
const RADIAL_DISTANCE_PREFIX: [u8; 12] = [
    0xac, 0x96, 0x17, 0xe5, 0x00, 0x00, 0x00, 0xdb, 0x38, 0x3b, 0xe9, 0xd3,
];
const RADIAL_DISTANCE_NUMBER: u32 = 20;
/// Fixed offset from the constraint type identity to its prefixed-name number.
const CONSTRAINT_TYPE_OFFSET: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConstraintKind {
    Standard(u32),
    /// Prefixed identity `RADIAL_DISTANCE_PREFIX` / `20`: un-doubled distance
    /// between a sketch centerline and a parallel line or a point.
    RadialDistance,
}

fn constraint_type(identity: &[u8]) -> Option<ConstraintKind> {
    let identity = StoredIdentity::read(identity)?;
    if let Some(entity) = identity.entity() {
        return Some(ConstraintKind::Standard(entity));
    }
    (identity.document == CONSTRAINT_DOCUMENT).then_some(())?;
    let (prefix, number) = identity.prefixed_name()?;
    if prefix == CONSTRAINT_TYPE_PREFIX {
        return number
            .checked_sub(CONSTRAINT_TYPE_OFFSET)
            .map(ConstraintKind::Standard);
    }
    (prefix == RADIAL_DISTANCE_PREFIX && number == RADIAL_DISTANCE_NUMBER)
        .then_some(ConstraintKind::RadialDistance)
}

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
    let once_owned = cadmpeg_core::decode::unique_keys(
        sketches
            .iter()
            .flatten()
            .flat_map(|owned| &owned.members)
            .map(|member| member.entity.id.as_str()),
    );
    let mut transferred = Vec::new();
    let mut results = Vec::with_capacity(sketches.len());
    for (sketch, owned) in feature_transfer.sketches().zip(sketches) {
        let Some(mut owned) = owned else {
            results.push(None);
            continue;
        };
        let mut leftover = false;
        for member in std::mem::take(&mut owned.members) {
            let recorded = if once_owned.contains(member.entity.id.as_str()) {
                owned.record(ctx, member)?
            } else {
                Recorded::Unstated
            };
            match recorded {
                Recorded::Unstated => leftover = true,
                Recorded::Redundant => {}
                Recorded::One(record) => {
                    ctx.charge_entities(1, "admit CATIA sketch constraint")?;
                    transferred.push(record);
                }
                Recorded::Two(first, second) => {
                    ctx.charge_entities(2, "admit CATIA sketch constraint")?;
                    transferred.push(first);
                    transferred.push(second);
                }
            }
        }
        let curve_roles = sketch
            .curves
            .iter()
            .map(|curve| owned.points.roles(&curve.id))
            .collect::<Vec<_>>();
        let projection_roles = sketch
            .projections
            .iter()
            .map(|element| owned.points.roles(&element.id))
            .collect::<Vec<_>>();
        let minted_points = owned.points.minted(&owned.sketch).collect::<Vec<_>>();
        results.push(Some((
            leftover,
            minted_points,
            curve_roles,
            projection_roles,
        )));
    }
    feature_transfer.constraints.extend(transferred);
    for (sketch, result) in feature_transfer.sketches_mut().zip(results) {
        let Some((leftover, minted_points, curve_roles, projection_roles)) = result else {
            continue;
        };
        sketch.unstated_constraints = leftover;
        sketch.minted_points = minted_points;
        for (curve, roles) in sketch.curves.iter_mut().zip(curve_roles) {
            curve.roles = roles;
        }
        for (element, roles) in sketch.projections.iter_mut().zip(projection_roles) {
            element.roles = roles;
        }
    }
    Ok(())
}

enum Recorded {
    Unstated,
    Redundant,
    One(ConstraintRecord),
    Two(ConstraintRecord, ConstraintRecord),
}

struct SketchConstraints<'n, 'a> {
    named: &'n NamedRecords<'a>,
    sketch: SketchId,
    points: CurvePoints<'n>,
    /// Curves whose `Center` field names the sketch origin.
    origin_centers: HashSet<&'n SketchEntityId>,
    /// Curves marked as sketch centerlines (`MngFlgs` bit `01` or
    /// `CurrentCenterLine`).
    centerlines: HashSet<&'n SketchEntityId>,
    members: Vec<&'n NamedRecord<'a>>,
    operands: HashMap<u32, Member<'n>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Point,
    /// `true` when the second bound is smaller than the first (`sense == -1`).
    Line(bool),
    Circle,
    /// `true` when the stored first radius is strictly smaller than the second.
    Ellipse(bool),
    /// A projected element whose curve has no reading.
    Unread,
}

impl Shape {
    const fn entity_class(self) -> Option<EntityClass> {
        match self {
            Self::Point => Some(EntityClass::Point),
            Self::Line(_) => Some(EntityClass::Line),
            Self::Circle => Some(EntityClass::Circle),
            Self::Ellipse(_) => Some(EntityClass::Ellipse),
            Self::Unread => None,
        }
    }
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
            Self::Frame(_) => Shape::Line(false),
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
        let drawn_entities = sketch.drawn().collect::<Vec<_>>();
        let entity_index = drawn_entities
            .iter()
            .enumerate()
            .map(|(index, (id, _, _))| (*id, index))
            .collect::<HashMap<_, _>>();
        let curves = drawn_entities
            .iter()
            .filter_map(|(id, native_ref, curve)| {
                let shape = match curve {
                    PlanarCurve::Point(_) => Shape::Point,
                    PlanarCurve::Line { .. } => Shape::Line(false),
                    PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. } => Shape::Circle,
                    PlanarCurve::Ellipse { .. } => Shape::Ellipse(false),
                    _ => return None,
                };
                Some((*native_ref, (*id, shape)))
            })
            .chain(sketch.projections.iter().filter_map(|element| {
                let unread = (&element.id, Shape::Unread);
                (element.curve.is_none()).then_some((element.native_ref.as_str(), unread))
            }))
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
        let mut matched_drawn = Vec::new();
        for member in drawn {
            let entity = member.entity;
            if let Some((id, shape)) = curves.get(entity.id.as_str()) {
                let shape = match shape {
                    Shape::Line(_) => {
                        let reversed = member.properties().reals("DataBloc").is_some_and(
                            |reals| matches!(reals.as_slice(), [_, _, _, _, b0, b1, _] if b1 < b0),
                        );
                        Shape::Line(reversed)
                    }
                    Shape::Ellipse(_) => {
                        let minor_first = member.properties().reals("DataBloc").is_some_and(
                            |reals| matches!(reals.as_slice(), [_, _, _, r0, r1, _, _, _] if r0 < r1),
                        );
                        Shape::Ellipse(minor_first)
                    }
                    other => *other,
                };
                operands.insert(entity.entity_id, Member::Curve(id, shape));
                matched_drawn.push((*id, shape, member));
            }
        }
        // Rank of each point at a place of a curve given by curve fields or by
        // type 35 constraints (strictly after field-selected ranks).
        let mut given = HashMap::<(usize, CurvePoint, usize), usize>::new();
        let mut origin_centers = HashSet::new();
        for (curve_id, shape, member) in matched_drawn {
            for (field, places) in SELECTED_POINTS {
                let Some(target) = named.target(member, field) else {
                    continue;
                };
                match operands.get(&target.entity.entity_id) {
                    Some(Member::Curve(point_id, Shape::Point)) => {
                        if let (Some(&curve_idx), Some(&point_idx)) =
                            (entity_index.get(curve_id), entity_index.get(point_id))
                        {
                            for (rank, &place) in places.iter().enumerate() {
                                given.entry((curve_idx, place, point_idx)).or_insert(rank);
                            }
                        }
                    }
                    Some(Member::Frame(PrincipalEntity::Origin))
                        if field == "Center"
                            && matches!(shape, Shape::Circle | Shape::Ellipse(_)) =>
                    {
                        origin_centers.insert(curve_id);
                    }
                    _ => {}
                }
            }
        }
        let selected_ranks = SELECTED_POINTS
            .iter()
            .map(|(_, places)| places.len())
            .max()
            .unwrap_or(0);
        for (order, member) in members.iter().enumerate() {
            let Some(stored) = StoredConstraint::read(member.fields())
                .filter(|stored| stored.kind == ConstraintKind::Standard(CONCENTRIC))
            else {
                continue;
            };
            let Some(operands) = stored
                .operands
                .iter()
                .map(|id| operands.get(id))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            if let Some((Member::Curve(point_id, Shape::Point), curve_id)) =
                point_and_center_curve(&operands)
            {
                if origin_centers.contains(curve_id) {
                    continue;
                }
                if let (Some(&curve_idx), Some(&point_idx)) =
                    (entity_index.get(curve_id), entity_index.get(point_id))
                {
                    let rank = selected_ranks.checked_add(order).ok_or_else(|| {
                        CodecError::malformed("CATIA sketch constraint rank overflow")
                    })?;
                    given
                        .entry((curve_idx, CurvePoint::Center, point_idx))
                        .or_insert(rank);
                }
            }
        }
        let mut points = CurvePoints::new(
            drawn_entities
                .into_iter()
                .map(|(id, _, curve)| (id, Some(Cow::Borrowed(curve)))),
        );
        let linear = Tolerances::default().linear.get();
        points.stand(ctx, linear, |curve, place, point| {
            given.get(&(curve, place, point)).copied()
        })?;
        let centerlines = sketch
            .curves
            .iter()
            .filter(|curve| curve.centerline == Some(true))
            .map(|curve| &curve.id)
            .chain(
                sketch
                    .projections
                    .iter()
                    .filter(|element| element.centerline == Some(true))
                    .map(|element| &element.id),
            )
            .collect::<HashSet<_>>();
        Ok(Self {
            named,
            sketch: sketch.id.clone(),
            points,
            origin_centers,
            centerlines,
            members,
            operands,
        })
    }

    fn record(
        &mut self,
        ctx: &DecodeContext<'_>,
        constraint: &NamedRecord<'_>,
    ) -> Result<Recorded, CodecError> {
        let entity = constraint.entity;
        let Some(stored) = StoredConstraint::read(constraint.fields()) else {
            return Ok(Recorded::Unstated);
        };
        let operands = stored.operands.iter().map(|id| self.operands.get(id));
        let Some(operands) = operands.collect::<Option<Vec<_>>>() else {
            return Ok(Recorded::Unstated);
        };
        if stored.kind == ConstraintKind::Standard(CONCENTRIC) {
            if let Some((point, curve_id)) = point_and_center_curve(&operands) {
                return Ok(
                    match point_at_center(
                        ctx,
                        &mut self.points,
                        &self.origin_centers,
                        point.operand(),
                        curve_id,
                    )? {
                        CenterRelation::Coincident(relation) => constraint_record(
                            &entity.id,
                            &self.sketch,
                            relation,
                            &entity.id,
                            None,
                            false,
                        )
                        .map_or(Recorded::Unstated, Recorded::One),
                        CenterRelation::Redundant => Recorded::Redundant,
                        CenterRelation::Unstated => Recorded::Unstated,
                    },
                );
            }
        }
        if let (ConstraintKind::Standard(COINCIDENT), [first, second]) =
            (stored.kind, operands.as_slice())
        {
            if first
                .shape()
                .entity_class()
                .is_some_and(EntityClass::suits_circle)
                && second
                    .shape()
                    .entity_class()
                    .is_some_and(EntityClass::suits_circle)
            {
                let (a, b) = (first.operand(), second.operand());
                let equal_id = format!("{}/equal", entity.id);
                let first_rec = constraint_record(
                    &entity.id,
                    &self.sketch,
                    SketchRelation::Concentric {
                        a: a.clone(),
                        b: b.clone(),
                    },
                    &entity.id,
                    None,
                    false,
                );
                let second_rec = constraint_record(
                    &equal_id,
                    &self.sketch,
                    SketchRelation::Equal {
                        members: vec![a, b],
                    },
                    &entity.id,
                    None,
                    false,
                );
                return Ok(first_rec
                    .zip(second_rec)
                    .map_or(Recorded::Unstated, |(first, second)| {
                        Recorded::Two(first, second)
                    }));
            }
        }
        let value_record = stored
            .value
            .and_then(|id| self.named.record(&entity.object_graph, id));
        let value = value_record.and_then(|record| record.value()?.real());
        let sector = if stored.kind == ConstraintKind::Standard(ANGLE) {
            let attr = |name: &str| self.named.target(constraint, name)?.value()?.integer();
            let reversed =
                |member: &Member<'_>| matches!(member, Member::Curve(_, Shape::Line(true)));
            let flip = match operands.as_slice() {
                [first, second] => reversed(first) ^ reversed(second),
                _ => false,
            };
            match (attr("CstAttr_Orientation"), attr("CstAttr_Side")) {
                (Some(ori @ 0..=2), Some(side @ 0..=2)) => Some(AngleSector::Directed {
                    second_reversed: (ori == 2) ^ flip,
                    clockwise: side == 2,
                }),
                _ => None,
            }
        } else {
            None
        };
        let relation = match (stored.kind, operands.as_slice(), value) {
            (ConstraintKind::RadialDistance, [first, second], Some(value)) => {
                self.radial_distance([first, second], value)
            }
            (
                ConstraintKind::Standard(LENGTH),
                [Member::Curve(line, Shape::Line(_))],
                Some(value),
            ) => line_length(ctx, &mut self.points, line, DistanceAxis::Aligned, value)?,
            (
                ConstraintKind::Standard(LENGTH),
                [Member::Curve(line, Shape::Line(_)), axis @ Member::Frame(_)],
                Some(value),
            ) if matches!(axis.shape(), Shape::Line(_)) => {
                let along = DistanceAxis::Along(axis.operand());
                line_length(ctx, &mut self.points, line, along, value)?
            }
            (ConstraintKind::Standard(DISTANCE), [first, second], Some(value))
                if [first, second]
                    .map(|it| it.shape())
                    .contains(&Shape::Circle) =>
            {
                self.circle_distance([first, second], value)
            }
            (ConstraintKind::Standard(kind), _, _) => relation(kind, &operands, value, sector),
            (ConstraintKind::RadialDistance, _, _) => None,
        };
        let Some(relation) = relation else {
            return Ok(Recorded::Unstated);
        };
        let dimensional = matches!(
            &relation,
            SketchRelation::Distance { .. }
                | SketchRelation::Angle { .. }
                | SketchRelation::Radial { .. }
        );
        let value_ref = dimensional
            .then_some(value_record)
            .flatten()
            .map(|record| record.entity.id.clone());
        let driven = dimensional && constraint.properties().integer("mode_integer") == Some(2);
        Ok(constraint_record(
            &entity.id,
            &self.sketch,
            relation,
            &entity.id,
            value_ref,
            driven,
        )
        .map_or(Recorded::Unstated, Recorded::One))
    }

    /// The un-doubled radial distance between a sketch centerline and a
    /// parallel line or a point (`RADIAL_DISTANCE_PREFIX` / `20`, `DI-22`).
    fn radial_distance(
        &self,
        operands: [&Member<'_>; 2],
        value: f64,
    ) -> Option<SketchRelation<Planar>> {
        let [first, second] = operands;
        let is_centerline = |member: &Member<'_>| matches!(member, Member::Curve(id, Shape::Line(_)) if self.centerlines.contains(id));
        if !(is_centerline(first) ^ is_centerline(second)) {
            return None;
        }
        if !matches!(
            (first.shape(), second.shape()),
            (Shape::Line(_) | Shape::Point, Shape::Line(_)) | (Shape::Line(_), Shape::Point)
        ) {
            return None;
        }
        let [a, b] = operands.map(Member::operand);
        let relation = SketchRelation::Distance {
            a,
            b,
            along: Some(DistanceAxis::Aligned),
            doubled: Some(false),
            sides: None,
            value: Dimension::Literal(Length::new(value)?),
        };
        let shape_of = |op: &Operand<Planar>| match op {
            Operand::Entity(id) => sketch_measure::Shape::of_planar(self.points.curve(id)?),
            Operand::Frame(_) | Operand::Model(_) => None,
        };
        let residual = relation.residual(shape_of, Some(value), &Tolerances::default())?;
        residual.holds().then_some(relation)
    }

    /// The distance of two operands of which one or both are circles. The value
    /// can also reach the far side of a circle, which an aligned distance does
    /// not state, so it transfers only where it is the shortest distance.
    fn circle_distance(
        &self,
        operands: [&Member<'_>; 2],
        value: f64,
    ) -> Option<SketchRelation<Planar>> {
        let [first, second] = operands.map(|operand| match operand {
            Member::Curve(id, _) => sketch_measure::Shape::of_planar(self.points.curve(id)?),
            Member::Frame(principal) => sketch_measure::Shape::of_frame(*principal),
        });
        let shortest = shortest_distance(first?, second?)?;
        let linear = Tolerances::default().linear.get();
        ((shortest - value).abs() <= linear).then_some(())?;
        let [a, b] = operands.map(Member::operand);
        Some(SketchRelation::Distance {
            a,
            b,
            along: Some(DistanceAxis::Aligned),
            doubled: None,
            sides: None,
            value: Dimension::Literal(Length::new(value)?),
        })
    }
}

/// The shortest distance between two complete circles, or between a complete
/// circle and a point or an unbounded line.
fn shortest_distance(first: sketch_measure::Shape, second: sketch_measure::Shape) -> Option<f64> {
    use sketch_measure::Shape::{Circle, Line, Point};
    Some(match (first, second) {
        (Point(point), Circle { center, radius, .. })
        | (Circle { center, radius, .. }, Point(point)) => {
            let offset = Vector3::new(point.x - center.x, point.y - center.y, point.z - center.z);
            (offset.norm() - radius).abs()
        }
        (Line(line), Circle { center, radius, .. })
        | (Circle { center, radius, .. }, Line(line)) => (line.distance(center) - radius).max(0.0),
        (
            Circle {
                center: first,
                radius: first_radius,
                ..
            },
            Circle {
                center: second,
                radius: second_radius,
                ..
            },
        ) => {
            let apart =
                Vector3::new(first.x - second.x, first.y - second.y, first.z - second.z).norm();
            let outside = apart - (first_radius + second_radius);
            let inside = (first_radius - second_radius).abs() - apart;
            outside.max(inside).max(0.0)
        }
        _ => return None,
    })
}

/// The fields of a curve that select its points. An arc whose sense is
/// negative one exchanges its ends, so an end point can stand at either.
const SELECTED_POINTS: [(&str, &[CurvePoint]); 3] = [
    ("StartPoint", &[CurvePoint::Start, CurvePoint::End]),
    ("EndPoint", &[CurvePoint::End, CurvePoint::Start]),
    ("Center", &[CurvePoint::Center]),
];

/// The point operand and circle or ellipse of two operands that pair one of each.
fn point_and_center_curve<'a, 'n>(
    operands: &[&'a Member<'n>],
) -> Option<(&'a Member<'n>, &'n SketchEntityId)> {
    match operands {
        [point, Member::Curve(curve, Shape::Circle | Shape::Ellipse(_))]
        | [Member::Curve(curve, Shape::Circle | Shape::Ellipse(_)), point]
            if point.shape() == Shape::Point =>
        {
            Some((point, *curve))
        }
        _ => None,
    }
}

enum CenterRelation {
    Unstated,
    Redundant,
    Coincident(SketchRelation<Planar>),
}

fn point_at_center<'n>(
    ctx: &DecodeContext<'_>,
    points: &mut CurvePoints<'n>,
    origin_centers: &HashSet<&'n SketchEntityId>,
    point_op: Operand<Planar>,
    curve_id: &'n SketchEntityId,
) -> Result<CenterRelation, CodecError> {
    let target = if origin_centers.contains(curve_id) {
        Operand::Frame(PrincipalEntity::Origin)
    } else {
        points.locate(ctx, [(curve_id, Some(CurvePoint::Center))])?;
        let Some((center_id, _)) = points.at(curve_id, CurvePoint::Center) else {
            return Ok(CenterRelation::Unstated);
        };
        Operand::Entity(center_id.clone())
    };
    if point_op == target {
        return Ok(CenterRelation::Redundant);
    }
    Ok(CenterRelation::Coincident(SketchRelation::Coincident {
        a: point_op,
        b: target,
    }))
}

fn constraint_record(
    id_source: &str,
    sketch: &SketchId,
    relation: SketchRelation<Planar>,
    native_ref: &str,
    value_ref: Option<String>,
    driven: bool,
) -> Option<ConstraintRecord> {
    let id = neutral_history_id(
        id_source,
        &cadmpeg_ir::identity_component!("sketch-constraint"),
    )
    .map(SketchConstraintId::from)
    .ok()?;
    Some(ConstraintRecord {
        id,
        sketch: sketch.clone(),
        relation,
        native_ref: Some(native_ref.to_owned()),
        value_ref,
        driven,
    })
}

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

#[derive(Debug, PartialEq, Eq)]
struct StoredConstraint {
    kind: ConstraintKind,
    operands: Vec<u32>,
    value: Option<u32>,
}

impl StoredConstraint {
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
            kind: constraint_type(fields.identity("ftype")?)?,
            operands: fields.list("elts")?.to_vec(),
            value,
        })
    }
}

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
            sides: None,
            value: Dimension::Literal(value),
        }))
}

/// The relation of one constraint type other than a line length, a
/// point-at-center, or two coincident circles over its operands. A dimension
/// without a stored value, and an operand list that `catia.md` §7.3 does not
/// state for the type, have none.
fn relation(
    kind: u32,
    operands: &[&Member],
    value: Option<f64>,
    sector: Option<AngleSector>,
) -> Option<SketchRelation<Planar>> {
    use Shape::{Circle, Ellipse, Line, Point};
    let shapes = operands
        .iter()
        .map(|member| member.shape())
        .collect::<Vec<_>>();
    let length = || value.and_then(Length::new).map(Dimension::Literal);
    if let [only] = operands {
        if kind == FIXED {
            return value
                .is_none()
                .then(|| SketchRelation::Fixed { of: only.operand() });
        }
        let of = only.curve()?.clone();
        return match (kind, shapes.as_slice()) {
            (RADIUS, [Circle]) => Some(SketchRelation::Radial {
                of,
                measure: RadialMeasure::Radius,
                value: length()?,
            }),
            (ELLIPSE_SECOND_RADIUS, [Ellipse(minor_first)]) => Some(SketchRelation::Radial {
                of,
                measure: if *minor_first {
                    RadialMeasure::MajorRadius
                } else {
                    RadialMeasure::MinorRadius
                },
                value: length()?,
            }),
            (ELLIPSE_FIRST_RADIUS, [Ellipse(minor_first)]) => Some(SketchRelation::Radial {
                of,
                measure: if *minor_first {
                    RadialMeasure::MinorRadius
                } else {
                    RadialMeasure::MajorRadius
                },
                value: length()?,
            }),
            _ => None,
        };
    }
    let (first, second) = (operands.first()?, operands.get(1)?);
    let (a, b) = (first.operand(), second.operand());
    Some(match (kind, shapes.as_slice()) {
        (COINCIDENT, [Point, _] | [_, Point]) => SketchRelation::Coincident { a, b },
        (COINCIDENT, [Line(_), Line(_)]) => SketchRelation::Collinear { a, b },
        (CONCENTRIC, [left, right])
            if left
                .entity_class()
                .is_some_and(EntityClass::suits_concentric)
                && right
                    .entity_class()
                    .is_some_and(EntityClass::suits_concentric) =>
        {
            SketchRelation::Concentric { a, b }
        }
        (TANGENT, [left, right])
            if left.entity_class().is_some_and(EntityClass::suits_curve)
                && right.entity_class().is_some_and(EntityClass::suits_curve) =>
        {
            SketchRelation::Tangent {
                a,
                b,
                contact: None,
            }
        }
        (PARALLEL, [Line(_), Line(_)]) => SketchRelation::Parallel { a, b },
        (PERPENDICULAR, [Line(_), Line(_)]) => SketchRelation::Perpendicular { a, b },
        // CATIA emits HORIZONTAL/VERTICAL on a pair of lines (beside X/Y axis)
        // and MIDPOINT on a point and a line (narrower than `suits_midpoint`).
        (HORIZONTAL, [Line(_), Line(_)]) => SketchRelation::Horizontal {
            a: beside(operands, PrincipalEntity::XAxis)?,
            b: None,
        },
        (VERTICAL, [Line(_), Line(_)]) => SketchRelation::Vertical {
            a: beside(operands, PrincipalEntity::YAxis)?,
            b: None,
        },
        (MIDPOINT, [Point, Line(_)]) => midpoint(first, second)?,
        (MIDPOINT, [Line(_), Point]) => midpoint(second, first)?,
        (ANGLE, [Line(_), Line(_)]) => SketchRelation::Angle {
            between: AngleOperands::Between([a, b]),
            sector,
            value: Dimension::Literal(Angle::new(degrees_to_radians(value?))?),
        },
        (DISTANCE, [Point | Line(_), Point | Line(_)]) => SketchRelation::Distance {
            a,
            b,
            along: Some(DistanceAxis::Aligned),
            doubled: None,
            sides: None,
            value: length()?,
        },
        (DISTANCE, [Point, Point, Line(_)]) => SketchRelation::Distance {
            a,
            b,
            along: Some(DistanceAxis::Along(operands.get(2)?.operand())),
            doubled: None,
            sides: None,
            value: length()?,
        },
        (
            SYMMETRIC,
            [Point, Point, Line(_)] | [Line(_), Line(_), Line(_)] | [Circle, Circle, Line(_)],
        ) => SketchRelation::Symmetric {
            a,
            b,
            about: operands.get(2)?.operand(),
        },
        (EQUIDISTANT, [Point, Point, Point] | [Line(_), Line(_), Point]) => {
            let from = operands.get(2)?.operand();
            SketchRelation::EqualDistance {
                first: [a, from.clone()],
                second: [b, from],
            }
        }
        _ => return None,
    })
}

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
