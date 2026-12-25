// SPDX-License-Identifier: Apache-2.0
//! The constraints of a Part Studio sketch (§6.1).
//!
//! A constraint the reader decoded is a design constraint under its own id.
//! An operand at the start, end, or centre of a curve is a point entity with
//! that role of the curve (§6.1, Points are entities). Its id is the curve's
//! id and `.start`, `.end`, or `.center`, and a start or end point keeps the
//! point id Onshape stores on the curve as its native name. Every dimension
//! binds the parameter the reader built for it.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{ParameterId, SketchConstraintId, SketchEntityId, SketchId};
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
use cadmpeg_ir::units::FinitePoint2;

use super::super::sketch::{
    self, Aligned, Locus, LocusKind, Relation, SolvedRelation, SolvedSketch,
};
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
pub(super) fn project(source: &SolvedSketch, entities: &[SketchEntity<Planar>]) -> Projected {
    let mut points = Points {
        sketch: &source.id,
        ends: source
            .entities
            .iter()
            .map(|entity| (entity.id.as_str(), entity.endpoint_refs.as_slice()))
            .collect(),
        curves: entities
            .iter()
            .map(|entity| (entity.id.as_str(), entity))
            .collect(),
        points: BTreeMap::new(),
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
    out.points = points.points.into_values().collect();
    out
}

/// The native relation of `constraint`, with the stored parameters that are no
/// operand or value of it.
fn native(
    constraint: &SolvedRelation,
    points: &mut Points<'_>,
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

struct Points<'e> {
    sketch: &'e SketchId,
    /// The point ids Onshape stores at the start and end of each curve.
    ends: BTreeMap<&'e str, &'e [String]>,
    curves: BTreeMap<&'e str, &'e SketchEntity<Planar>>,
    /// The minted point entities.
    points: BTreeMap<String, SketchEntity<Planar>>,
    /// Why a curve has no point entity that a relation names.
    refused: Option<&'static str>,
}

impl Points<'_> {
    /// The operand at `locus`: a whole entity, or the point entity at the
    /// start, end, or centre of a curve.
    fn operand(&mut self, locus: &Locus) -> Result<Operand<Planar>, &'static str> {
        let entity = match place(locus) {
            (entity, None) => self.curve(entity)?,
            (curve, Some(point)) => self.minted(curve, point)?,
        };
        Ok(Operand::Entity(entity))
    }

    /// The point entity at `point` of `curve`.
    fn minted(
        &mut self,
        curve: &SketchEntityId,
        point: CurvePoint,
    ) -> Result<SketchEntityId, &'static str> {
        let (role, suffix) = (point.role(), point.name());
        let curve = curve.as_str();
        let parent = *self
            .curves
            .get(curve)
            .ok_or("a constraint entity is not stated in the design")?;
        let key = format!("{curve}.{suffix}");
        if self.curves.contains_key(key.as_str()) {
            return Err("a curve's end point id repeats a sketch entity id");
        }
        if let Some(point) = self.points.get(&key) {
            return Ok(point.id.clone());
        }
        let position = position(parent, &role).ok_or("the curve has no such point")?;
        let id = SketchEntityId::mint(key.clone()).map_err(|_| "the point id is not an id")?;
        let stored = match (&role, self.ends.get(curve)) {
            (DefiningRole::Start, Some([start, _])) => Some(start),
            (DefiningRole::End, Some([_, end])) => Some(end),
            _ => None,
        };
        let native = stored
            .map(|stored| -> Result<_, &'static str> {
                Ok(cadmpeg_ir::design::names::NativeName {
                    codec: cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT),
                    value: cadmpeg_ir::design::names::NativeNameValue::Text(
                        NonBlankString::new(stored.as_str()).ok_or("a stored point id is blank")?,
                    ),
                })
            })
            .transpose()?;
        self.points.insert(
            key,
            SketchEntity {
                id: id.clone(),
                sketch: self.sketch.clone(),
                definition: EntityDefinition::Free(PlanarCurve::Point(position)),
                roles: vec![EntityRole {
                    of: parent.id.clone(),
                    role,
                }],
                construction: parent.construction,
                centerline: None,
                native,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
                native_ref: None,
            },
        );
        Ok(id)
    }

    fn curve(&self, curve: &SketchEntityId) -> Result<SketchEntityId, &'static str> {
        self.curves
            .get(curve.as_str())
            .map(|entity| entity.id.clone())
            .ok_or("a constraint entity is not stated in the design")
    }
}

impl SketchPlaces<Planar> for Points<'_> {
    fn entity(&self, entity: &SketchEntityId) -> Operand<Planar> {
        Operand::Entity(entity.clone())
    }

    fn point(&mut self, curve: &SketchEntityId, point: CurvePoint) -> Option<Operand<Planar>> {
        match self.minted(curve, point) {
            Ok(point) => Some(Operand::Entity(point)),
            Err(reason) => {
                self.refused = Some(reason);
                None
            }
        }
    }

    fn position(&mut self, (entity, point): Place<'_, SketchEntityId>) -> Option<[f64; 2]> {
        let entity = self.curves.get(entity.as_str())?;
        let at = match (&entity.definition, point) {
            (EntityDefinition::Free(PlanarCurve::Point(at)), None) => *at,
            (_, Some(point)) => position(entity, &point.role())?,
            _ => return None,
        };
        Some([at.u, at.v])
    }

    fn class(&self, entity: &SketchEntityId) -> Option<EntityClass> {
        match &self.curves.get(entity.as_str())?.definition {
            EntityDefinition::Free(curve) => Some(curve.into()),
            EntityDefinition::Defined { .. } => None,
        }
    }
}

/// The point at `role` of a free curve.
fn position(curve: &SketchEntity<Planar>, role: &DefiningRole) -> Option<FinitePoint2> {
    match &curve.definition {
        EntityDefinition::Free(curve) => curve.role_point(role),
        EntityDefinition::Defined { .. } => None,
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
const TWO_POINTS: &str = "a horizontal or vertical constraint on two entities needs two points";

/// The statement of `relation` in the design, or why it has none.
fn relation(
    relation: &Relation,
    points: &mut Points<'_>,
) -> Result<Statement<Planar>, &'static str> {
    use StatedRelation as Stated;
    let origin = Operand::Frame(PrincipalEntity::Origin);
    let on_origin = |relation| Ok(Statement::Relations(relation, Vec::new()));
    let level = |locus: &Locus, points: &mut Points<'_>| {
        let of = points.operand(locus)?;
        let (entity, point) = place(locus);
        (point.is_some() || points.class(entity) == Some(EntityClass::Point))
            .then_some(of)
            .ok_or(TWO_POINTS)
    };
    let length = |value: &ParameterId| ScalarDimension::bound(value.clone(), Quantity::LENGTH);
    let (stated, value, misfit) = match relation {
        Relation::Horizontal {
            of,
            with: Some(Aligned::Origin),
        } => {
            return on_origin(SketchRelation::Horizontal {
                a: level(of, points)?,
                b: Some(origin),
            })
        }
        Relation::Vertical {
            of,
            with: Some(Aligned::Origin),
        } => {
            return on_origin(SketchRelation::Vertical {
                a: level(of, points)?,
                b: Some(origin),
            })
        }
        Relation::OnOrigin { origin, .. } if *origin != [0.0; 2] => {
            return Err("the point lies off the sketch origin")
        }
        Relation::OnOrigin { point, .. } => {
            return on_origin(SketchRelation::Coincident {
                a: points.operand(point)?,
                b: origin,
            })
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
    for (entity, _) in stated.places() {
        points.curve(entity)?;
    }
    points.refused = None;
    stated
        .typed(points, value.as_ref(), false)
        .ok_or(points.refused.unwrap_or(misfit))
}
