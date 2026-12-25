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
use cadmpeg_ir::design::ids::{ParameterId, SketchConstraintId, SketchEntityId};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, DistanceAxis, EntityDefinition, EntityRole, Operand, Planar, PlanarCurve,
    RadialMeasure, SketchConstraint, SketchEntity, SketchRelation,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::design::stated_relation::{
    CurvePoint, EntityClass, Place, SketchPlaces, StatedRelation, Statement,
};
use cadmpeg_ir::design::units::Quantity;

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
        let (statement, native_options) = match stated {
            Some(statement) => (statement, BTreeMap::new()),
            None => {
                let (relation, rest) = native(constraint, &mut points);
                (Statement::Relations(relation, Vec::new()), rest)
            }
        };
        let id = constraint.id.clone();
        out.relations
            .extend(statement.constraints(id, &source.id, native_options, None));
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
        self.at(place(locus)).map(Operand::Entity)
    }

    /// The entity at `place`.
    fn at(&mut self, place: Place<'e, SketchEntityId>) -> Result<SketchEntityId, &'static str> {
        self.locate(&[place])?;
        let entity = match place {
            (entity, None) => Some(entity),
            (curve, Some(point)) => self.curves.at(curve, point).map(|(entity, _)| entity),
        };
        entity.cloned().ok_or(NO_POINT)
    }

    /// Finds the entities at `places`, or says why one has none.
    fn locate(&mut self, places: &[Place<'e, SketchEntityId>]) -> Result<(), &'static str> {
        if !places
            .iter()
            .all(|(entity, _)| self.curves.contains(entity))
        {
            return Err("a constraint entity is not stated in the design");
        }
        if let Err(refused) = self.curves.locate(self.ctx, places.iter().copied()) {
            self.refused.get_or_insert(refused);
        }
        if self.curves.unplaced(places) {
            return Err(NO_POINT);
        }
        Ok(())
    }
}

impl SketchPlaces<Planar> for Points<'_, '_> {
    fn entity(&self, entity: &SketchEntityId) -> Operand<Planar> {
        Operand::Entity(entity.clone())
    }

    fn point(&mut self, curve: &SketchEntityId, point: CurvePoint) -> Option<Operand<Planar>> {
        let (entity, _) = self.curves.at(curve, point)?;
        Some(Operand::Entity(entity.clone()))
    }

    fn position(&mut self, (entity, point): Place<'_, SketchEntityId>) -> Option<[f64; 2]> {
        let at = match (self.curves.curve(entity)?, point) {
            (PlanarCurve::Point(at), None) => *at,
            (_, Some(point)) => self.curves.at(entity, point)?.1,
            _ => return None,
        };
        Some([at.u, at.v])
    }

    fn class(&self, entity: &SketchEntityId) -> Option<EntityClass> {
        self.curves.curve(entity).map(EntityClass::from)
    }
}

/// Two whole entities as a relation names them.
fn whole<'a>(entities: [&'a SketchEntityId; 2]) -> [Place<'a, SketchEntityId>; 2] {
    entities.map(|entity| (entity, None))
}

/// `locus` as a relation names it.
fn place(locus: &Locus) -> Place<'_, SketchEntityId> {
    let point = match locus.kind {
        LocusKind::Entity => None,
        LocusKind::Start => Some(CurvePoint::Start),
        LocusKind::End => Some(CurvePoint::End),
        LocusKind::Center => Some(CurvePoint::Center),
    };
    (&locus.entity, point)
}

const ONE_LINE: &str = "a horizontal or vertical constraint on one entity needs a line";
const UNFIT: &str = "an operand is not of the class that the constraint takes";
const NO_POINT: &str = "the curve has no such point, or a sketch entity has its id";
const TWO_POINTS: &str = "a horizontal or vertical constraint on two entities needs two points";

/// The operand at `locus`, a point.
fn point<'e>(
    locus: &'e Locus,
    points: &mut Points<'e, '_>,
) -> Result<Operand<Planar>, &'static str> {
    let operand = points.operand(locus)?;
    let (entity, point) = place(locus);
    (point.is_some() || points.class(entity) == Some(EntityClass::Point))
        .then_some(operand)
        .ok_or(TWO_POINTS)
}

/// The statement of `relation` in the design, or why it has none.
fn relation<'e>(
    relation: &'e Relation,
    points: &mut Points<'e, '_>,
) -> Result<Statement<Planar>, &'static str> {
    use StatedRelation as Stated;
    let origin = Operand::Frame(PrincipalEntity::Origin);
    let stated = |relation| Ok(Statement::Relations(relation, Vec::new()));
    let length = |value: &ParameterId| ScalarDimension::bound(value.clone(), Quantity::LENGTH);
    let (stated, value, misfit) = match relation {
        Relation::Horizontal {
            of,
            with: Some(Aligned::Origin),
        } => {
            return stated(SketchRelation::Horizontal {
                a: point(of, points)?,
                b: Some(origin),
            })
        }
        Relation::Vertical {
            of,
            with: Some(Aligned::Origin),
        } => {
            return stated(SketchRelation::Vertical {
                a: point(of, points)?,
                b: Some(origin),
            })
        }
        Relation::OnOrigin { origin, .. } if *origin != [0.0; 2] => {
            return Err("the point lies off the sketch origin")
        }
        Relation::OnOrigin { point, .. } => {
            return stated(SketchRelation::Coincident {
                a: points.operand(point)?,
                b: origin,
            })
        }
        Relation::OnModelVertex {
            point,
            vertex,
            maker,
        } => {
            return stated(SketchRelation::Coincident {
                a: points.operand(point)?,
                b: Operand::Model(Box::new(picks::model_vertex(vertex, maker.as_ref())?)),
            })
        }
        Relation::AtModelMidpoint { point, edge, maker } => {
            return stated(SketchRelation::Midpoint {
                point: points.at(place(point))?,
                of: Operand::Model(Box::new(picks::model_edge(edge, maker.as_ref())?)),
            })
        }
        Relation::CenteredOnOrigin { line } => {
            let mut end = |end| points.at((line, Some(end))).map(Operand::Entity);
            return stated(SketchRelation::Symmetric {
                a: end(CurvePoint::Start)?,
                b: end(CurvePoint::End)?,
                about: origin,
            });
        }
        Relation::UnsupportedDistance => {
            return Err("the distance carrier or direction has no exact design relation")
        }
        Relation::Native => return Err("the constraint has no design relation"),
        Relation::Horizontal { of, with: None } => {
            (Stated::Horizontal(place(of), None), None, ONE_LINE)
        }
        Relation::Horizontal {
            of,
            with: Some(Aligned::Locus(with)),
        } => (
            Stated::Horizontal(place(of), Some(place(with))),
            None,
            TWO_POINTS,
        ),
        Relation::Vertical { of, with: None } => {
            (Stated::Vertical(place(of), None), None, ONE_LINE)
        }
        Relation::Vertical {
            of,
            with: Some(Aligned::Locus(with)),
        } => (
            Stated::Vertical(place(of), Some(place(with))),
            None,
            TWO_POINTS,
        ),
        Relation::Fixed { of } => (Stated::Fixed((of, None)), None, UNFIT),
        Relation::Parallel { first, second } => {
            (Stated::Parallel(whole([first, second])), None, UNFIT)
        }
        Relation::Perpendicular { first, second } => {
            (Stated::Perpendicular(whole([first, second])), None, UNFIT)
        }
        Relation::Tangent { first, second } => {
            (Stated::Tangent(whole([first, second])), None, UNFIT)
        }
        Relation::Equal { first, second } => (Stated::Equal(whole([first, second])), None, UNFIT),
        Relation::Concentric { first, second } => {
            (Stated::Concentric(whole([first, second])), None, UNFIT)
        }
        Relation::Coincident { first, second } => (
            Stated::Coincident(vec![place(first), place(second)]),
            None,
            UNFIT,
        ),
        Relation::Midpoint { point, carrier } => (
            Stated::Midpoint {
                point: place(point),
                of: carrier,
            },
            None,
            UNFIT,
        ),
        Relation::Symmetric {
            first,
            second,
            axis,
        } => {
            points.locate(&[(axis, None)])?;
            if points.class(axis) != Some(EntityClass::Line) {
                return Err("the mirror of a sketch constraint must be a line");
            }
            let members = [place(first), place(second)];
            let about = (axis, None);
            (Stated::Symmetric { members, about }, None, UNFIT)
        }
        Relation::Length { of, value } => (Stated::Length(of), length(value), UNFIT),
        Relation::Distance {
            axis,
            first,
            second,
            value,
        } => (
            Stated::Distance {
                between: [place(first), place(second)],
                along: match axis {
                    None => DistanceAxis::Aligned,
                    Some(true) => DistanceAxis::Horizontal,
                    Some(false) => DistanceAxis::Vertical,
                },
                doubled: false,
                signed: false,
            },
            length(value),
            UNFIT,
        ),
        Relation::Angle {
            first,
            second,
            value,
        } => (
            Stated::Angle(whole([first, second])),
            ScalarDimension::bound(value.clone(), Quantity::ANGLE),
            UNFIT,
        ),
        Relation::Radius { of, .. } | Relation::Diameter { of, .. }
            if points.class(of) != Some(EntityClass::Circle) =>
        {
            return Err("a radial measure requires a circular curve")
        }
        Relation::Radius { of, value } | Relation::Diameter { of, value } => (
            Stated::Radial {
                of: vec![of],
                measure: if matches!(relation, Relation::Radius { .. }) {
                    RadialMeasure::Radius
                } else {
                    RadialMeasure::Diameter
                },
            },
            length(value),
            UNFIT,
        ),
    };
    points.locate(&stated.places())?;
    if let Stated::Length(line) = stated {
        if points.class(line) == Some(EntityClass::Line) {
            let ends = [CurvePoint::Start, CurvePoint::End];
            points.locate(&ends.map(|end| (line, Some(end))))?;
        }
    }
    stated.typed(points, value.as_ref(), false).ok_or(misfit)
}
