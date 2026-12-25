// SPDX-License-Identifier: Apache-2.0
//! The constraints of a Part Studio sketch (§6.1).
//!
//! A constraint the reader decoded is a design constraint under its own id.
//! An operand at the start, end, or centre of a curve is a point entity with
//! that role of the curve (§6.1, Points are entities). Its id is the curve's
//! id and `.start`, `.end`, or `.center`, and a start or end point keeps the
//! point id Onshape stores on the curve as its native name. Every dimension
//! binds the parameter the reader built for it.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::curve_points::CurvePoints;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DefiningRole, DistanceAxis, EntityDefinition, EntityRole, Operand, Planar,
    PlanarCurve, RadialMeasure, SketchConstraint, SketchEntity, SketchRelation,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::design::stated_relation::CurvePoint;

use super::super::sketch::{
    self, Aligned, Locus, LocusKind, Relation, SolvedEntity, SolvedRelation, SolvedSketch,
};
use super::operation::picks;
use super::options;

/// The design constraints of one sketch, with the point entities they mint.
#[derive(Default)]
pub(super) struct Projected {
    pub(super) relations: Vec<SketchConstraint<Planar>>,
    pub(super) points: Vec<SketchEntity<Planar>>,
    /// The constraints the reader read that are stated `Native`, with the
    /// reason.
    pub(super) native: Vec<(SketchConstraintId, String)>,
}

/// The design constraints of `source`, whose design entities are `entities`.
///
/// # Errors
///
/// Returns the refusal of the session to evaluate a spline.
pub(super) fn project(
    ctx: &DecodeContext<'_>,
    source: &SolvedSketch,
    entities: &[SketchEntity<Planar>],
) -> Result<Projected, ResourceLimit> {
    let mut points = Points {
        ctx,
        curves: CurvePoints::new(entities.iter().map(|entity| {
            let curve = match &entity.definition {
                EntityDefinition::Free(curve) => Some(Cow::Borrowed(curve)),
                EntityDefinition::Defined { .. } => None,
            };
            (&entity.id, curve)
        }))
        .separated_by('.'),
        refused: None,
    };
    let mut out = Projected::default();
    for constraint in &source.relations {
        let stated = match &constraint.relation {
            Relation::Native => None,
            read => relation(read, &mut points)
                .map_err(|reason| out.native.push((constraint.id.clone(), reason.to_owned())))
                .ok(),
        };
        let (relation, native_options) = match stated {
            Some(relation) => (relation, BTreeMap::new()),
            None => native(constraint, &mut points),
        };
        out.relations.push(SketchConstraint {
            id: constraint.id.clone(),
            sketch: source.id.clone(),
            relation,
            name: None,
            active: None,
            native_options,
            source_settings: BTreeMap::new(),
            native_ref: None,
        });
    }
    if let Some(refused) = points.refused {
        return Err(refused);
    }
    let curves = source
        .all_entities()
        .map(|entity| (&entity.id, entity))
        .collect::<HashMap<_, _>>();
    out.points = points
        .curves
        .minted(&source.id)
        .map(|point| described(point, &curves))
        .collect();
    out.points.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// A minted point with the construction flag of its curve and, at a start or
/// an end, with the point id that Onshape stores there.
fn described(
    mut point: SketchEntity<Planar>,
    curves: &HashMap<&SketchEntityId, &SolvedEntity>,
) -> SketchEntity<Planar> {
    let Some((role, curve)) = point
        .roles
        .first()
        .and_then(|EntityRole { of, role }| Some((role, *curves.get(of)?)))
    else {
        return point;
    };
    let stored = match (role, curve.endpoint_refs.as_slice()) {
        (DefiningRole::Start, [start, _]) => Some(start),
        (DefiningRole::End, [_, end]) => Some(end),
        _ => None,
    };
    point.construction = Some(curve.construction);
    point.native = stored
        .and_then(|stored| NonBlankString::new(stored.as_str()))
        .map(|stored| NativeName {
            codec: cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT),
            value: NativeNameValue::Text(stored),
        });
    point
}

/// The native relation of `constraint`, with the stored parameters that are no
/// operand or value of it.
fn native<'e>(
    constraint: &'e SolvedRelation,
    points: &mut Points<'e, '_>,
) -> (SketchRelation<Planar>, NativeOptions) {
    let mut operands = Vec::new();
    let mut values = Vec::new();
    let mut rest = Vec::new();
    for operand in &constraint.operands {
        match operand {
            sketch::Operand::Locus { locus, row } => match points.operand(locus) {
                Ok(operand) => operands.push(operand),
                Err(_) => rest.extend(row),
            },
            sketch::Operand::Dimension { value, angular } => values.push(if *angular {
                ScalarDimension::Angle(Dimension::Parameter(value.clone()))
            } else {
                ScalarDimension::Length(Dimension::Parameter(value.clone()))
            }),
            sketch::Operand::Row(row) => rest.push(row),
        }
    }
    let relation = SketchRelation::Native {
        kind: NonBlankString::new(format!("onshape:{}", constraint.constraint_type))
            .unwrap_or_else(|| cadmpeg_core::nonblank_const!("onshape:constraint")),
        operands,
        values,
    };
    (relation, options::stored(rest))
}

struct Points<'e, 's> {
    ctx: &'e DecodeContext<'s>,
    curves: CurvePoints<'e>,
    /// The first refusal of the session to evaluate a spline.
    refused: Option<ResourceLimit>,
}

impl<'e> Points<'e, '_> {
    /// The operand at `locus`: a whole entity, or the point entity at the
    /// start, end, or centre of a curve.
    fn operand(&mut self, locus: &'e Locus) -> Result<Operand<Planar>, &'static str> {
        self.entity(locus).map(Operand::Entity)
    }

    fn entity(&mut self, locus: &'e Locus) -> Result<SketchEntityId, &'static str> {
        let point = match locus.kind {
            LocusKind::Entity => return self.curve(&locus.entity),
            LocusKind::Start => CurvePoint::Start,
            LocusKind::End => CurvePoint::End,
            LocusKind::Center => CurvePoint::Center,
        };
        self.point(&locus.entity, point)
    }

    fn point(
        &mut self,
        curve: &'e SketchEntityId,
        point: CurvePoint,
    ) -> Result<SketchEntityId, &'static str> {
        self.curve(curve)?;
        if let Err(refused) = self.curves.locate(self.ctx, [(curve, Some(point))]) {
            self.refused.get_or_insert(refused);
        }
        self.curves
            .at(curve, point)
            .map(|(entity, _)| entity.clone())
            .ok_or("the curve has no such point, or a sketch entity has its id")
    }

    fn curve(&self, curve: &SketchEntityId) -> Result<SketchEntityId, &'static str> {
        self.curves
            .contains(curve)
            .then(|| curve.clone())
            .ok_or("a constraint entity is not stated in the design")
    }

    fn is_line_operand(&self, operand: &Operand<Planar>) -> bool {
        matches!(operand, Operand::Entity(id) if self.is_line(id))
    }

    fn is_point_operand(&self, operand: &Operand<Planar>) -> bool {
        match operand {
            // An operand that the sketch does not state is a minted point.
            Operand::Entity(id) => {
                !self.curves.contains(id)
                    || matches!(self.curves.curve(id), Some(PlanarCurve::Point(_)))
            }
            Operand::Frame(PrincipalEntity::Origin) => true,
            _ => false,
        }
    }

    fn is_line(&self, id: &SketchEntityId) -> bool {
        matches!(self.curves.curve(id), Some(PlanarCurve::Line { .. }))
    }
}

/// The operands of a Horizontal or Vertical relation: one line, or two points.
/// An operand that is not a point or line of that count stays native.
fn aligned<'e>(
    points: &mut Points<'e, '_>,
    of: &'e Locus,
    with: Option<&'e Aligned>,
) -> Result<(Operand<Planar>, Option<Operand<Planar>>), &'static str> {
    let first = points.operand(of)?;
    let Some(with) = with else {
        return if points.is_line_operand(&first) {
            Ok((first, None))
        } else {
            Err("a horizontal or vertical constraint on one entity needs a line")
        };
    };
    let second = match with {
        Aligned::Locus(locus) => points.operand(locus)?,
        Aligned::Origin => Operand::Frame(PrincipalEntity::Origin),
    };
    if points.is_point_operand(&first) && points.is_point_operand(&second) {
        Ok((first, Some(second)))
    } else {
        Err("a horizontal or vertical constraint on two entities needs two points")
    }
}

/// The relation `stated` in the design.
fn relation<'e>(
    stated: &'e Relation,
    points: &mut Points<'e, '_>,
) -> Result<SketchRelation<Planar>, &'static str> {
    let entity =
        |points: &Points<'_, '_>, id: &SketchEntityId| points.curve(id).map(Operand::Entity);
    Ok(match stated {
        Relation::Fixed { of } => SketchRelation::Fixed {
            of: entity(points, of)?,
        },
        Relation::Horizontal { of, with } => {
            let (a, b) = aligned(points, of, with.as_ref())?;
            SketchRelation::Horizontal { a, b }
        }
        Relation::Vertical { of, with } => {
            let (a, b) = aligned(points, of, with.as_ref())?;
            SketchRelation::Vertical { a, b }
        }
        Relation::Parallel { first, second } => SketchRelation::Parallel {
            a: entity(points, first)?,
            b: entity(points, second)?,
        },
        Relation::Perpendicular { first, second } => SketchRelation::Perpendicular {
            a: entity(points, first)?,
            b: entity(points, second)?,
        },
        Relation::Tangent { first, second } => SketchRelation::Tangent {
            a: entity(points, first)?,
            b: entity(points, second)?,
            contact: None,
        },
        Relation::Equal { first, second } => SketchRelation::Equal {
            members: vec![entity(points, first)?, entity(points, second)?],
        },
        Relation::Concentric { first, second } => SketchRelation::Concentric {
            a: entity(points, first)?,
            b: entity(points, second)?,
        },
        Relation::Coincident { first, second } => SketchRelation::Coincident {
            a: points.operand(first)?,
            b: points.operand(second)?,
        },
        Relation::OnOrigin { point, origin } => {
            if *origin != [0.0; 2] {
                return Err("the point lies off the sketch origin");
            }
            SketchRelation::Coincident {
                a: points.operand(point)?,
                b: Operand::Frame(PrincipalEntity::Origin),
            }
        }
        Relation::Midpoint { point, carrier } => SketchRelation::Midpoint {
            point: points.entity(point)?,
            of: entity(points, carrier)?,
        },
        Relation::OnModelVertex {
            point,
            vertex,
            maker,
        } => SketchRelation::Coincident {
            a: points.operand(point)?,
            b: Operand::Model(Box::new(picks::model_vertex(vertex, maker.as_ref())?)),
        },
        Relation::AtModelMidpoint { point, edge, maker } => SketchRelation::Midpoint {
            point: points.entity(point)?,
            of: Operand::Model(Box::new(picks::model_edge(edge, maker.as_ref())?)),
        },
        Relation::CenteredOnOrigin { line } => {
            let end = |kind| Locus {
                kind,
                entity: line.clone(),
            };
            SketchRelation::Symmetric {
                a: points.operand(&end(LocusKind::Start))?,
                b: points.operand(&end(LocusKind::End))?,
                about: Operand::Frame(PrincipalEntity::Origin),
            }
        }
        Relation::Symmetric {
            first,
            second,
            axis,
        } => {
            let about = entity(points, axis)?;
            if !points.is_line_operand(&about) {
                return Err("the mirror of a sketch constraint must be a line");
            }
            SketchRelation::Symmetric {
                a: points.operand(first)?,
                b: points.operand(second)?,
                about,
            }
        }
        Relation::Length { of, value } => {
            let value = Dimension::Parameter(value.clone());
            if points.is_line(of) {
                SketchRelation::Distance {
                    a: Operand::Entity(points.point(of, CurvePoint::Start)?),
                    b: Operand::Entity(points.point(of, CurvePoint::End)?),
                    along: None,
                    doubled: None,
                    value,
                }
            } else {
                SketchRelation::Length {
                    of: vec![points.curve(of)?],
                    value,
                }
            }
        }
        Relation::UnsupportedDistance => {
            return Err("the distance carrier or direction has no exact design relation")
        }
        Relation::Distance {
            axis,
            first,
            second,
            value,
        } => SketchRelation::Distance {
            a: points.operand(first)?,
            b: points.operand(second)?,
            along: axis.map(|horizontal| {
                if horizontal {
                    DistanceAxis::Horizontal
                } else {
                    DistanceAxis::Vertical
                }
            }),
            doubled: None,
            value: Dimension::Parameter(value.clone()),
        },
        Relation::Angle {
            first,
            second,
            value,
        } => SketchRelation::Angle {
            between: AngleOperands::Between([entity(points, first)?, entity(points, second)?]),
            sector: None,
            value: Dimension::Parameter(value.clone()),
        },
        Relation::Radius { of, .. } | Relation::Diameter { of, .. }
            if !matches!(
                points.curves.curve(of),
                Some(PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. })
            ) =>
        {
            return Err("a radial measure requires a circular curve")
        }
        Relation::Radius { of, value } => SketchRelation::Radial {
            of: points.curve(of)?,
            measure: RadialMeasure::Radius,
            value: Dimension::Parameter(value.clone()),
        },
        Relation::Diameter { of, value } => SketchRelation::Radial {
            of: points.curve(of)?,
            measure: RadialMeasure::Diameter,
            value: Dimension::Parameter(value.clone()),
        },
        Relation::Native => return Err("the constraint has no design relation"),
    })
}
