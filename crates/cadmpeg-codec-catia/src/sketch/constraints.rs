// SPDX-License-Identifier: Apache-2.0
//! Compact `ConstraintDYS` records of an admitted compact sketch.
//!
//! The sketch owns the `ConstraintDYS` records of its roster. The named
//! payload fields `ftype`, `elts`, and `values` carry the type, the ordered
//! operands, and the value record (`catia.md` §7.3).

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, AngleSector, DistanceAxis, Operand, Planar, PlanarCurve, RadialMeasure,
    SketchRelation,
};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::units::FinitePoint2;

use super::geometry::projection_mode;
use super::record::{ConstraintRecord, SketchCenter, SketchRecord};
use super::SketchRecords;
use crate::design_feature::DesignFeatureTransfer;
use crate::design_v11::classes::SKETCH_SUPPORTS;
use crate::design_v11::dimensions::degrees_to_radians;
use crate::ids::neutral_history_id;
use crate::native::feature_tree::NamedFields;
use crate::native::named_records::{NamedRecord, NamedRecords};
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
/// Fixed offset from the constraint type identity to its prefixed-name number.
const CONSTRAINT_TYPE_OFFSET: u32 = 3;

fn constraint_type(identity: &[u8]) -> Option<u32> {
    let identity = StoredIdentity::read(identity)?;
    if let Some(entity) = identity.entity() {
        return Some(entity);
    }
    (identity.document == CONSTRAINT_DOCUMENT).then_some(())?;
    let (prefix, number) = identity.prefixed_name()?;
    (prefix == CONSTRAINT_TYPE_PREFIX).then(|| number.checked_sub(CONSTRAINT_TYPE_OFFSET))?
}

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
    let mut unstated = Vec::with_capacity(sketches.len());
    let mut sketch_centers = Vec::with_capacity(sketches.len());
    for owned in &sketches {
        let mut leftover = false;
        let mut minted = BTreeMap::new();
        for member in owned.iter().flat_map(|owned| &owned.members) {
            let records = owned
                .as_ref()
                .filter(|_| owners.get(member.entity.id.as_str()) == Some(&1))
                .and_then(|owned| owned.record(member, &mut minted));
            match records {
                Some(records) => {
                    for record in records {
                        ctx.charge_entities(1, "admit CATIA sketch constraint")?;
                        transferred.push(record);
                    }
                }
                None => leftover = true,
            }
        }
        unstated.push(leftover);
        sketch_centers.push(minted.into_values().collect::<Vec<_>>());
    }
    feature_transfer.constraints.extend(transferred);
    for ((sketch, leftover), centers) in feature_transfer
        .sketches_mut()
        .zip(unstated)
        .zip(sketch_centers)
    {
        sketch.unstated_constraints = leftover;
        sketch.centers = centers;
    }
    Ok(())
}

/// One compact sketch, its `ConstraintDYS` records, and the operands its
/// constraints can name.
struct SketchConstraints<'n, 'a> {
    named: &'n NamedRecords<'a>,
    sketch: cadmpeg_ir::design::ids::SketchId,
    members: Vec<&'n NamedRecord<'a>>,
    /// The operand of each member entity identity.
    operands: HashMap<u32, Member>,
    /// The center target of each circular or elliptic member entity identity.
    centers: HashMap<u32, CenterTarget>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Point,
    Line,
    Circle,
    /// `true` when the stored first radius is strictly smaller than the second.
    Ellipse(bool),
}

enum CenterTarget {
    /// The curve's `Center` field selects a transferred point or the origin.
    Named(Operand<Planar>),
    /// The curve names no `Center` point record.
    Missing(SketchEntityId, FinitePoint2),
    /// The curve's `Center` field selects a record that did not transfer.
    Unread,
}

#[derive(Clone)]
enum Member {
    Curve(SketchEntityId, Shape),
    Frame(PrincipalEntity),
}

impl Member {
    fn shape(&self) -> Shape {
        match self {
            Self::Curve(_, shape) => *shape,
            Self::Frame(PrincipalEntity::Origin) => Shape::Point,
            Self::Frame(_) => Shape::Line,
        }
    }

    fn operand(&self) -> Operand<Planar> {
        match self {
            Self::Curve(id, _) => Operand::Entity(id.clone()),
            Self::Frame(principal) => Operand::Frame(*principal),
        }
    }

    fn curve(&self) -> Option<&SketchEntityId> {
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
        sketch: &SketchRecord,
        named: &'n NamedRecords<'a>,
    ) -> Result<Self, CodecError> {
        let curves = sketch
            .drawn()
            .filter_map(|(id, native_ref, curve)| {
                let (shape, center) = match curve {
                    PlanarCurve::Point(_) => (Shape::Point, None),
                    PlanarCurve::Line { .. } => (Shape::Line, None),
                    PlanarCurve::Circle { center, .. } | PlanarCurve::Arc { center, .. } => {
                        (Shape::Circle, Some(*center))
                    }
                    PlanarCurve::Ellipse { center, .. } => (Shape::Ellipse(false), Some(*center)),
                    _ => return None,
                };
                Some((native_ref, (id, shape, center)))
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
        let mut raw_centers = Vec::new();
        for member in drawn {
            let entity = member.entity;
            if let Some((id, shape, center)) = curves.get(entity.id.as_str()) {
                let shape = if matches!(shape, Shape::Ellipse(_)) {
                    let minor_first = member.properties().reals("DataBloc").is_some_and(
                        |reals| matches!(reals.as_slice(), [_, _, _, r0, r1, _, _, _] if r0 < r1),
                    );
                    Shape::Ellipse(minor_first)
                } else {
                    *shape
                };
                operands.insert(entity.entity_id, Member::Curve((*id).clone(), shape));
                if let Some(position) = center {
                    let named_center = named
                        .target(member, "Center")
                        .map(|target| target.entity.entity_id);
                    raw_centers.push((entity.entity_id, named_center, (*id).clone(), *position));
                }
            }
        }
        let centers = raw_centers
            .into_iter()
            .map(|(eid, named_center, id, position)| {
                let target = match named_center {
                    Some(center_eid) => match operands.get(&center_eid) {
                        Some(member) => CenterTarget::Named(member.operand()),
                        None => CenterTarget::Unread,
                    },
                    None => CenterTarget::Missing(id, position),
                };
                (eid, target)
            })
            .collect();
        Ok(Self {
            named,
            sketch: sketch.id.clone(),
            members,
            operands,
            centers,
        })
    }

    fn record(
        &self,
        constraint: &NamedRecord<'_>,
        minted: &mut BTreeMap<SketchEntityId, SketchCenter>,
    ) -> Option<Vec<ConstraintRecord>> {
        let entity = constraint.entity;
        let stored = StoredConstraint::read(constraint.fields())?;
        let operands = stored
            .operands
            .iter()
            .map(|id| self.operands.get(id))
            .collect::<Option<Vec<_>>>()?;
        if stored.kind == CONCENTRIC {
            let pair = match (operands.as_slice(), stored.operands.as_slice()) {
                ([point, curve], [_, curve_eid])
                    if point.shape() == Shape::Point
                        && matches!(curve.shape(), Shape::Circle | Shape::Ellipse(_)) =>
                {
                    Some((*point, *curve_eid))
                }
                ([curve, point], [curve_eid, _])
                    if point.shape() == Shape::Point
                        && matches!(curve.shape(), Shape::Circle | Shape::Ellipse(_)) =>
                {
                    Some((*point, *curve_eid))
                }
                _ => None,
            };
            if let Some((point, curve_eid)) = pair {
                let point_op = point.operand();
                let target = match self.centers.get(&curve_eid)? {
                    CenterTarget::Named(center_op) => {
                        if *center_op == point_op {
                            return Some(Vec::new());
                        }
                        center_op.clone()
                    }
                    CenterTarget::Missing(curve_id, position) => {
                        let id = match minted.get(curve_id) {
                            Some(center) => center.id.clone(),
                            None => {
                                let id =
                                    SketchEntityId::mint(format!("{}:center", curve_id.as_str()))
                                        .ok()?;
                                minted.insert(
                                    curve_id.clone(),
                                    SketchCenter {
                                        id: id.clone(),
                                        of: curve_id.clone(),
                                        position: *position,
                                    },
                                );
                                id
                            }
                        };
                        Operand::Entity(id)
                    }
                    CenterTarget::Unread => return None,
                };
                return Some(vec![constraint_record(
                    &entity.id,
                    self.sketch.clone(),
                    SketchRelation::Coincident {
                        a: point_op,
                        b: target,
                    },
                    &entity.id,
                    None,
                    false,
                )?]);
            }
        }
        let value_record = stored
            .value
            .and_then(|id| self.named.record(&entity.object_graph, id));
        let value = value_record.and_then(|record| record.value()?.real());
        let sector = if stored.kind == ANGLE {
            let attr = |name: &str| self.named.target(constraint, name)?.value()?.integer();
            match (attr("CstAttr_Orientation"), attr("CstAttr_Side")) {
                (Some(ori @ 0..=2), Some(side @ 0..=2)) => Some(AngleSector::Directed {
                    second_reversed: ori == 2,
                    clockwise: side == 2,
                }),
                _ => None,
            }
        } else {
            None
        };
        let relations = relations(stored.kind, &operands, value, sector);
        if relations.is_empty() {
            return None;
        }
        let driven = constraint.properties().integer("mode_integer") == Some(2);
        let value_ref = value_record.map(|record| record.entity.id.as_str());
        relations
            .into_iter()
            .enumerate()
            .map(|(index, relation)| {
                let id_source = if index == 0 {
                    entity.id.clone()
                } else {
                    format!("{}:equal", entity.id)
                };
                let dimensional = matches!(
                    &relation,
                    SketchRelation::Distance { .. }
                        | SketchRelation::Length { .. }
                        | SketchRelation::Angle { .. }
                        | SketchRelation::Radial { .. }
                );
                let bound_ref = if dimensional {
                    value_ref.map(str::to_owned)
                } else {
                    None
                };
                constraint_record(
                    &id_source,
                    self.sketch.clone(),
                    relation,
                    &entity.id,
                    bound_ref,
                    dimensional && driven,
                )
            })
            .collect()
    }
}

fn constraint_record(
    id_source: &str,
    sketch: cadmpeg_ir::design::ids::SketchId,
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
        sketch,
        relation,
        native_ref: Some(native_ref.to_owned()),
        value_ref,
        driven,
    })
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
            kind: constraint_type(fields.identity("ftype")?)?,
            operands: fields.list("elts")?.to_vec(),
            value,
        })
    }
}

/// The relation(s) of one constraint type over its operands. A dimension
/// without a stored value, and an operand list that `catia.md` §7.3 does not
/// state for the type, return an empty list.
fn relations(
    kind: u32,
    operands: &[&Member],
    value: Option<f64>,
    sector: Option<AngleSector>,
) -> Vec<SketchRelation<Planar>> {
    use Shape::{Circle, Ellipse, Line, Point};
    let shapes = operands
        .iter()
        .map(|member| member.shape())
        .collect::<Vec<_>>();
    let length = || value.and_then(Length::new).map(Dimension::Literal);
    if let [only] = operands {
        if kind == FIXED {
            return vec![SketchRelation::Fixed { of: only.operand() }];
        }
        let Some(of) = only.curve().cloned() else {
            return Vec::new();
        };
        let one = match (kind, shapes.as_slice()) {
            (LENGTH, [Line]) => length().map(|value| SketchRelation::Length {
                of: vec![of],
                value,
            }),
            (RADIUS, [Circle]) => length().map(|value| SketchRelation::Radial {
                of,
                measure: RadialMeasure::Radius,
                value,
            }),
            (ELLIPSE_SECOND_RADIUS, [Ellipse(minor_first)]) => {
                length().map(|value| SketchRelation::Radial {
                    of,
                    measure: if *minor_first {
                        RadialMeasure::MajorRadius
                    } else {
                        RadialMeasure::MinorRadius
                    },
                    value,
                })
            }
            (ELLIPSE_FIRST_RADIUS, [Ellipse(minor_first)]) => {
                length().map(|value| SketchRelation::Radial {
                    of,
                    measure: if *minor_first {
                        RadialMeasure::MinorRadius
                    } else {
                        RadialMeasure::MajorRadius
                    },
                    value,
                })
            }
            _ => None,
        };
        return one.into_iter().collect();
    }
    let (Some(first), Some(second)) = (operands.first(), operands.get(1)) else {
        return Vec::new();
    };
    let (a, b) = (first.operand(), second.operand());
    if let (COINCIDENT, [Circle, Circle]) = (kind, shapes.as_slice()) {
        return vec![
            SketchRelation::Concentric {
                a: a.clone(),
                b: b.clone(),
            },
            SketchRelation::Equal {
                members: vec![a, b],
            },
        ];
    }
    let one = match (kind, shapes.as_slice()) {
        (COINCIDENT, [Point, _] | [_, Point]) => Some(SketchRelation::Coincident { a, b }),
        (COINCIDENT, [Line, Line]) => Some(SketchRelation::Collinear { a, b }),
        (CONCENTRIC, [Circle, Circle]) => Some(SketchRelation::Concentric { a, b }),
        (TANGENT, [Circle, Circle | Line] | [Line, Circle | Ellipse(_)] | [Ellipse(_), Line]) => {
            Some(SketchRelation::Tangent {
                a,
                b,
                contact: None,
            })
        }
        (PARALLEL, [Line, Line]) => Some(SketchRelation::Parallel { a, b }),
        (PERPENDICULAR, [Line, Line]) => Some(SketchRelation::Perpendicular { a, b }),
        (HORIZONTAL, [Line, Line]) => beside(operands, PrincipalEntity::XAxis)
            .map(|a| SketchRelation::Horizontal { a, b: None }),
        (VERTICAL, [Line, Line]) => beside(operands, PrincipalEntity::YAxis)
            .map(|a| SketchRelation::Vertical { a, b: None }),
        (MIDPOINT, [Point, Line]) => midpoint(first, second),
        (MIDPOINT, [Line, Point]) => midpoint(second, first),
        (ANGLE, [Line, Line]) => value
            .and_then(|value| Angle::new(degrees_to_radians(value)))
            .map(|angle| SketchRelation::Angle {
                between: AngleOperands::Between([a, b]),
                sector,
                value: Dimension::Literal(angle),
            }),
        (DISTANCE, [Point | Line, Point | Line]) => {
            length().map(|value| SketchRelation::Distance {
                a,
                b,
                along: None,
                doubled: None,
                value,
            })
        }
        (DISTANCE, [Point, Point, Line]) => operands.get(2).and_then(|axis| {
            length().map(|value| SketchRelation::Distance {
                a,
                b,
                along: Some(DistanceAxis::Along(axis.operand())),
                doubled: None,
                value,
            })
        }),
        (SYMMETRIC, [Point, Point, Line] | [Line, Line, Line] | [Circle, Circle, Line]) => {
            operands.get(2).map(|about| SketchRelation::Symmetric {
                a,
                b,
                about: about.operand(),
            })
        }
        (EQUIDISTANT, [Point, Point, Point] | [Line, Line, Point]) => operands.get(2).map(|from| {
            let from = from.operand();
            SketchRelation::EqualDistance {
                first: [a, from.clone()],
                second: [b, from],
            }
        }),
        _ => None,
    };
    one.into_iter().collect()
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
