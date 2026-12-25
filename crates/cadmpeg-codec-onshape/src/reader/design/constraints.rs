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
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DefiningRole, DistanceAxis, EntityDefinition, EntityRole, Operand, Planar,
    PlanarCurve, RadialMeasure, SketchConstraint, SketchEntity, SketchRelation,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::units::FinitePoint2;

use super::super::sketch::{
    self, Aligned, Locus, LocusKind, Relation, SolvedRelation, SolvedSketch,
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
        minted: BTreeMap::new(),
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
    out.points = points.minted.into_values().collect();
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
    minted: BTreeMap<String, SketchEntity<Planar>>,
}

impl Points<'_> {
    /// The operand at `locus`: a whole entity, or the point entity at the
    /// start, end, or centre of a curve.
    fn operand(&mut self, locus: &Locus) -> Result<Operand<Planar>, &'static str> {
        self.entity(locus).map(Operand::Entity)
    }

    fn entity(&mut self, locus: &Locus) -> Result<SketchEntityId, &'static str> {
        let curve = locus.entity.as_str();
        let (role, suffix) = match locus.kind {
            LocusKind::Entity => return self.curve(&locus.entity),
            LocusKind::Start => (DefiningRole::Start, "start"),
            LocusKind::End => (DefiningRole::End, "end"),
            LocusKind::Center => (DefiningRole::Center, "center"),
        };
        let parent = *self
            .curves
            .get(curve)
            .ok_or("a constraint entity is not stated in the design")?;
        let key = format!("{curve}.{suffix}");
        if self.curves.contains_key(key.as_str()) {
            return Err("a curve's end point id repeats a sketch entity id");
        }
        if let Some(point) = self.minted.get(&key) {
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
        self.minted.insert(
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

    fn is_line_operand(&self, operand: &Operand<Planar>) -> bool {
        matches!(operand, Operand::Entity(id) if self.is_line(id))
    }

    fn is_point_operand(&self, operand: &Operand<Planar>) -> bool {
        match operand {
            Operand::Entity(id) => self
                .curves
                .get(id.as_str())
                .copied()
                .or_else(|| self.minted.get(id.as_str()))
                .is_some_and(|entity| {
                    matches!(
                        entity.definition,
                        EntityDefinition::Free(PlanarCurve::Point(_))
                    )
                }),
            Operand::Frame(PrincipalEntity::Origin) => true,
            _ => false,
        }
    }

    fn is_line(&self, id: &SketchEntityId) -> bool {
        self.curves.get(id.as_str()).is_some_and(|entity| {
            matches!(
                entity.definition,
                EntityDefinition::Free(PlanarCurve::Line { .. })
            )
        })
    }
}

/// The point at `role` of a free curve.
fn position(curve: &SketchEntity<Planar>, role: &DefiningRole) -> Option<FinitePoint2> {
    match &curve.definition {
        EntityDefinition::Free(curve) => curve.role_point(role),
        EntityDefinition::Defined { .. } => None,
    }
}

/// The operands of a Horizontal or Vertical relation: one line, or two points.
/// An operand that is not a point or line of that count stays native.
fn aligned(
    points: &mut Points<'_>,
    of: &Locus,
    with: Option<&Aligned>,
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
fn relation(
    stated: &Relation,
    points: &mut Points<'_>,
) -> Result<SketchRelation<Planar>, &'static str> {
    let entity = |points: &Points<'_>, id: &SketchEntityId| points.curve(id).map(Operand::Entity);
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
            let of = points.curve(of)?;
            let value = Dimension::Parameter(value.clone());
            if points.is_line(&of) {
                let end = |kind| Locus {
                    kind,
                    entity: of.clone(),
                };
                SketchRelation::Distance {
                    a: points.operand(&end(LocusKind::Start))?,
                    b: points.operand(&end(LocusKind::End))?,
                    along: None,
                    doubled: None,
                    value,
                }
            } else {
                SketchRelation::Length {
                    of: vec![of],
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
            if !points.curves.get(of.as_str()).is_some_and(|entity| {
                matches!(
                    entity.definition,
                    EntityDefinition::Free(PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. })
                )
            }) =>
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
