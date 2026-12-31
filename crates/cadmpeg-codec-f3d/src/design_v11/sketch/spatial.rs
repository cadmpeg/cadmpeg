// SPDX-License-Identifier: Apache-2.0
//! The spatial sketches (§6.1), in the coordinates of their definition.

use std::collections::HashMap;
use std::f64::consts::TAU;

use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SpatialSketchConstraintId;
use cadmpeg_ir::design::ids::SpatialSketchEntityId;
use cadmpeg_ir::design::ops::sketch::{
    BoundedCurve, DistanceAxis, EntityDefinition, EntityForm, Operand, SketchEntity,
    SketchRelation, SketchSolve, Spatial, SpatialCurve, SpatialSketch,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{
    Anchor, OrderedSelection, PickTarget, Picked, PrincipalEntity,
};
use cadmpeg_ir::design::stated_relation::{
    CurvePoint, EntityClass, Place, SketchPlaces, StatedRelation, Statement, StoredOperand,
};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve};
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{FinitePoint3, OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::scalar::{FiniteReal, Length, PositiveLength};
use cadmpeg_ir::topology::parallel;

use super::relations::{qualified, stored_options};
use super::{dimension, Scope, Sketches, SpatialRecords as Stored};
use crate::design::sketches::{
    SpatialSketchConstraintDefinition as Kind, SpatialSketchGeometry as Geometry,
};
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::unique_index;

/// The largest sine of the angle between a relation direction and the principal
/// axis that states it.
const AXIS_SINE: f64 = 1e-9;

pub(super) fn restate(
    owner: &FeatureId,
    stored: &Stored<'_>,
    scope: &Scope<'_>,
    at: &Anchor,
    out: &mut Sketches,
    losses: &mut Vec<LossNote>,
) {
    let record = stored.sketch;
    let mut derived = super::DerivedEntities::default();
    for entity in &stored.entities {
        let (definition, native) = match curve(&entity.geometry) {
            Ok(curve) => match scope.incidence.derivation(entity.native_ref.as_deref(), at) {
                Some(derivation) => {
                    derived.note(entity.id().to_string(), &derivation);
                    (
                        EntityDefinition::Defined {
                            form: Box::new(EntityForm::Derived(Box::new(derivation))),
                            solved: Some(curve),
                        },
                        false,
                    )
                }
                None => (EntityDefinition::Free(curve), false),
            },
            Err(kind) => (
                EntityDefinition::Defined {
                    form: Box::new(EntityForm::Native(qualified(kind))),
                    solved: None,
                },
                true,
            ),
        };
        if native {
            losses.push(F3dLossCode::DesignSketchEntityNative.note(format!(
                "spatial sketch entity {} has no spatial curve; it states its native kind",
                entity.id()
            )));
        }
        let construction = scope
            .incidence
            .construction(entity.native_ref.as_deref())
            .unwrap_or_else(|| {
                // No sketch point is construction geometry (f3d.md §3.1).
                if !matches!(entity.geometry, Geometry::Point { .. }) {
                    losses.push(F3dLossCode::SketchSpatialConstructionAssumed.note(format!(
                        "spatial sketch entity {} has no decoded construction flag; it is read as non-construction geometry",
                        entity.id()
                    )));
                }
                false
            });
        out.spatial_entities.push(SketchEntity {
            construction: Some(construction),
            native_options: scope.incidence.point_options(entity.native_ref.as_deref()),
            native_ref: entity.native_ref.clone().and_then(native_record_id),
            ..SketchEntity::new(entity.id().clone(), record.id.clone(), definition)
        });
    }
    derived.charge(&record.id.to_string(), losses);
    let mut places = Places {
        classes: stored
            .entities
            .iter()
            .filter_map(|entity| Some((entity.id(), class(&entity.geometry)?)))
            .collect(),
        bounded: stored
            .entities
            .iter()
            .filter_map(|entity| Some((entity.id(), geometry_bounded(&entity.geometry)?)))
            .collect(),
        records: unique_index(
            stored
                .entities
                .iter()
                .filter_map(|entity| Some((entity.native_ref.as_deref()?, entity.id()))),
        ),
        line_ends: line_ends(stored, scope),
    };
    let mut along_axes = Vec::new();
    for constraint in &stored.constraints {
        let kind = &constraint.definition;
        let (name, stated) = stated(kind);
        let id = SpatialSketchConstraintId::mint(constraint.id.as_str()).ok();
        let measured = id.as_ref().and_then(|_| {
            let parameter = kind.parameter()?;
            let quantity = match kind {
                Kind::Native { .. } => scope.native_quantity(parameter)?,
                _ => stated.quantity().unwrap_or(Quantity::LENGTH),
            };
            Some((parameter, quantity))
        });
        let reference = constraint.driving == Some(false);
        let (bound, value) = match measured {
            Some((parameter, quantity)) => {
                dimension(parameter, quantity, reference, owner, scope, out)
            }
            None => (kind.parameter().is_none(), None),
        };
        if id.is_some() && !bound {
            losses.push(F3dLossCode::DesignSketchDimensionUnbound.note(format!(
                "spatial sketch dimension {} binds no design parameter of its scope; it states the value its parameter record stores, or no value",
                constraint.id
            )));
        }
        let typed = id.as_ref().and_then(|_| match kind {
            Kind::ParallelToDirection { entity, direction } => {
                along_principal_axis(entity, *direction, at)
            }
            _ => stated.typed(&mut places, value.as_ref(), reference),
        });
        if typed.is_some() && matches!(kind, Kind::ParallelToDirection { .. }) {
            along_axes.push(constraint.id.as_str());
        }
        if typed.is_none() {
            losses.push(F3dLossCode::DesignSketchRelationNative.note(format!(
                "spatial sketch relation {} has no typed relation of its operands and value; it states its native kind",
                constraint.id
            )));
        }
        if typed == Some(Statement::OnePoint) {
            losses.push(F3dLossCode::DesignSketchRelationSinglePoint.note(format!(
                "spatial sketch relation {} names one point for all operands; the point states the coincidence, and the design holds no relation record for it",
                constraint.id
            )));
        }
        let Some(id) = id else {
            continue;
        };
        let statement = typed.unwrap_or_else(|| {
            let operands = places.stored(kind, at);
            let values = values(kind, value);
            let native = stated.native(qualified(name), operands, &mut places, values);
            Statement::Relations(native, Vec::new())
        });
        out.spatial_constraints.extend(
            statement.constraints(
                id,
                &record.id,
                options(kind),
                constraint
                    .native_ref
                    .clone()
                    .and_then(native_record_id)
                    .as_ref(),
            ),
        );
    }
    if let Some(first) = along_axes.first() {
        losses.push(F3dLossCode::SketchSpatialAxisAssumed.note(format!(
            "{} relations of spatial sketch {}, first {first}, hold a line along an axis of the sketch; they state the principal axis of that direction, and the link to the sketch plane is not stated",
            along_axes.len(),
            record.id
        )));
    }
    out.spatial.push(SpatialSketch {
        name: record.name.clone(),
        native_ref: record.native_ref.clone().and_then(native_record_id),
        ..SpatialSketch::new(
            record.id.clone(),
            owner.clone(),
            SketchSolve::new(EvaluationStatus::Current),
        )
    });
}

/// The relation that holds the line `entity` along `direction`, where that is
/// the direction of a principal axis. A spatial sketch has no axes of its own.
fn along_principal_axis(
    entity: &SpatialSketchEntityId,
    direction: UnitVector3,
    at: &Anchor,
) -> Option<Statement<Spatial>> {
    let axis = [
        (UnitVector3::X_AXIS, PrincipalEntity::XAxis),
        (UnitVector3::Y_AXIS, PrincipalEntity::YAxis),
        (UnitVector3::Z_AXIS, PrincipalEntity::ZAxis),
    ]
    .into_iter()
    .find_map(|(axis, entity)| parallel::directions(axis, direction, AXIS_SINE).map(|_| entity))?;
    let pick = Picked::new(PickTarget::Principal {
        entity: axis,
        container: None,
    });
    Some(Statement::Relations(
        SketchRelation::Parallel {
            a: Operand::Entity(entity.clone()),
            b: Operand::Model(Box::new(OrderedSelection::one(at.clone(), pick))),
        },
        Vec::new(),
    ))
}

fn curve(geometry: &Geometry) -> Result<SpatialCurve, &'static str> {
    let bounded = |carrier, range| {
        SpatialCurve::Bounded(BoundedCurve {
            range,
            ..BoundedCurve::new(carrier)
        })
    };
    let circle = |center: FinitePoint3,
                  normal: &UnitVector3,
                  reference: &UnitVector3,
                  radius: PositiveLength| {
        OrthonormalFrame3::from_units(*normal, *reference)
            .map(|frame| InlineCurve::Circle(CircleCurve::new(center, frame, radius)))
    };
    match geometry {
        Geometry::Point { position } => Ok(SpatialCurve::Point(*position)),
        Geometry::Line { start, end } => BoundedCurve::segment(*start, *end)
            .map(SpatialCurve::Bounded)
            .ok_or("line"),
        Geometry::Circle {
            center,
            normal,
            reference_direction,
            radius,
        } => circle(*center, normal, reference_direction, *radius)
            .map(|circle| bounded(circle, None))
            .ok_or("circle"),
        Geometry::Arc {
            center,
            normal,
            reference_direction,
            radius,
            start_angle,
            end_angle,
        } => {
            let (start, end) = (start_angle.get(), end_angle.get());
            let end = if end <= start { end + TAU } else { end };
            circle(*center, normal, reference_direction, *radius)
                .zip(IncreasingParameterInterval::new([start, end]))
                .map(|(circle, range)| bounded(circle, Some(range)))
                .ok_or("arc")
        }
        Geometry::Ellipse {
            center,
            normal,
            reference_direction,
            radii,
            range,
        } => {
            let ellipse = OrthonormalFrame3::from_units(*normal, *reference_direction)
                .map(|frame| InlineCurve::Ellipse(EllipseCurve::new(*center, frame, *radii)))
                .ok_or("ellipse")?;
            let Some([start, end]) = range else {
                return Ok(bounded(ellipse, None));
            };
            let (start, end) = (start.get(), end.get());
            let end = if end <= start { end + TAU } else { end };
            IncreasingParameterInterval::new([start, end])
                .map(|range| bounded(ellipse, Some(range)))
                .ok_or("ellipse")
        }
        Geometry::Nurbs { curve } => Ok(bounded(InlineCurve::Nurbs(curve.clone()), None)),
        Geometry::NurbsSurface { .. } => Err("nurbs_surface"),
        Geometry::Native { kind } => Err(*kind),
    }
}

const fn class(geometry: &Geometry) -> Option<EntityClass> {
    match geometry {
        Geometry::Point { .. } => Some(EntityClass::Point),
        Geometry::Line { .. } => Some(EntityClass::Line),
        Geometry::Circle { .. } | Geometry::Arc { .. } => Some(EntityClass::Circle),
        Geometry::Ellipse { .. } => Some(EntityClass::Ellipse),
        Geometry::Nurbs { .. } => Some(EntityClass::Curve),
        Geometry::NurbsSurface { .. } | Geometry::Native { .. } => None,
    }
}

const fn geometry_bounded(geometry: &Geometry) -> Option<bool> {
    match geometry {
        Geometry::Point { .. } | Geometry::Circle { .. } => Some(false),
        Geometry::Line { .. } | Geometry::Arc { .. } | Geometry::Nurbs { .. } => Some(true),
        Geometry::Ellipse { range, .. } => Some(range.is_some()),
        Geometry::NurbsSurface { .. } | Geometry::Native { .. } => None,
    }
}

fn line_ends<'a>(
    stored: &Stored<'a>,
    scope: &Scope<'_>,
) -> HashMap<(&'a SpatialSketchEntityId, CurvePoint), &'a SpatialSketchEntityId> {
    let mut points = HashMap::<_, Vec<_>>::new();
    for entity in &stored.entities {
        let Geometry::Point { position } = &entity.geometry else {
            continue;
        };
        let curves = entity
            .native_ref
            .as_ref()
            .and_then(|record| scope.incidence.curves.get(record));
        for curve in curves.into_iter().flatten() {
            points
                .entry(curve.as_str())
                .or_default()
                .push((entity.id(), position.get()));
        }
    }
    let mut ends = HashMap::new();
    for line in &stored.entities {
        let Geometry::Line { start, end } = &line.geometry else {
            continue;
        };
        let Some(points) = line.native_ref.as_deref().and_then(|line| points.get(line)) else {
            continue;
        };
        for (end, at) in [(CurvePoint::Start, start), (CurvePoint::End, end)] {
            let mut standing = points
                .iter()
                .filter(|(_, position)| position.vector_from(at.get()).norm() <= scope.linear);
            if let (Some((point, _)), None) = (standing.next(), standing.next()) {
                ends.insert((line.id(), end), *point);
            }
        }
    }
    ends
}

struct Places<'a> {
    classes: HashMap<&'a SpatialSketchEntityId, EntityClass>,
    bounded: HashMap<&'a SpatialSketchEntityId, bool>,
    line_ends: HashMap<(&'a SpatialSketchEntityId, CurvePoint), &'a SpatialSketchEntityId>,
    records: HashMap<&'a str, Option<&'a SpatialSketchEntityId>>,
}

impl Places<'_> {
    fn stored(&self, kind: &Kind, at: &Anchor) -> Vec<Operand<Spatial>> {
        let Kind::Native { operands, .. } = kind else {
            return Vec::new();
        };
        let operands = operands.iter().map(StoredOperand::from);
        StoredOperand::operands(&cadmpeg_ir::codec_id!("f3d"), at, operands, |operand| {
            let entity = self.records.get(operand.record?).copied().flatten()?;
            Some(Operand::Entity(entity.clone()))
        })
    }
}

impl SketchPlaces<Spatial> for Places<'_> {
    fn entity(&self, entity: &SpatialSketchEntityId) -> Operand<Spatial> {
        Operand::Entity(entity.clone())
    }

    fn point(
        &mut self,
        curve: &SpatialSketchEntityId,
        point: CurvePoint,
    ) -> Option<Operand<Spatial>> {
        let entity = self.line_ends.get(&(curve, point))?;
        Some(Operand::Entity((*entity).clone()))
    }

    fn position(&mut self, _: Place<'_, SpatialSketchEntityId>) -> Option<[f64; 2]> {
        None
    }

    fn class(&self, entity: &SpatialSketchEntityId) -> Option<EntityClass> {
        self.classes.get(entity).copied()
    }

    fn bounded(&self, entity: &SpatialSketchEntityId) -> Option<bool> {
        self.bounded.get(entity).copied()
    }
}

fn stated(kind: &Kind) -> (&str, StatedRelation<'_, Spatial>) {
    use StatedRelation as Stated;
    let distance = |first, second| Stated::Distance {
        between: [(first, None), (second, None)],
        along: DistanceAxis::Aligned,
        doubled: false,
        signed: false,
    };
    let other = |entities: Vec<_>| {
        Stated::Other(entities.into_iter().map(|entity| (entity, None)).collect())
    };
    match kind {
        Kind::Native { native_kind, .. } => (native_kind.as_str(), other(Vec::new())),
        Kind::Fixed { entity } => ("fixed", Stated::Fixed((entity, None))),
        Kind::Coincident { first, second } => (
            "coincident",
            Stated::Coincident(vec![(first, None), (second, None)]),
        ),
        Kind::PointOnSurface { point, surface } => (
            "point_on_surface",
            Stated::Coincident(vec![(point, None), (surface, None)]),
        ),
        Kind::Concentric { first, second } => (
            "concentric",
            Stated::Concentric([(first, None), (second, None)]),
        ),
        Kind::Symmetric {
            first,
            second,
            axis,
        } => (
            "symmetric",
            Stated::Symmetric {
                members: [(first, None), (second, None)],
                about: (axis, None),
            },
        ),
        Kind::Midpoint { point, entity } => (
            "midpoint",
            Stated::Midpoint {
                point: (point, None),
                of: entity,
            },
        ),
        Kind::Tangent { first, second } => {
            ("tangent", Stated::Tangent([(first, None), (second, None)]))
        }
        Kind::PointDistance { first, second, .. } => ("point_distance", distance(first, second)),
        Kind::PointLineDistance { point, line, .. } => {
            ("point_line_distance", distance(point, line))
        }
        Kind::ParallelLineDistance { first, second, .. } => {
            ("parallel_line_distance", distance(first, second))
        }
        Kind::LineLength { entity, .. } => ("line_length", Stated::Length(entity)),
        Kind::RepeatedLineLength { entities, .. } => {
            ("repeated_line_length", other(entities.iter().collect()))
        }
        Kind::Radial {
            entity, measure, ..
        } => (
            "radial",
            Stated::Radial {
                of: vec![entity],
                measure: *measure,
            },
        ),
        Kind::RepeatedParallelLineDistance { pairs, .. } => (
            "repeated_parallel_line_distance",
            other(
                pairs
                    .iter()
                    .flat_map(|pair| [&pair.first, &pair.second])
                    .collect(),
            ),
        ),
        Kind::ParallelLineSetDistance { first, second, .. } => (
            "parallel_line_set_distance",
            other(first.iter().chain(second).collect()),
        ),
        Kind::Offset {
            sources, results, ..
        } => ("offset", other(sources.iter().chain(results).collect())),
        Kind::ParallelToDirection { entity, .. } => ("parallel_to_direction", other(vec![entity])),
        Kind::SplineGroup { entities } => ("spline_group", other(entities.iter().collect())),
    }
}

fn values(kind: &Kind, value: Option<ScalarDimension>) -> Vec<ScalarDimension> {
    let mut values = value.into_iter().collect::<Vec<_>>();
    match kind {
        Kind::Offset {
            normal,
            distance,
            parameter,
            ..
        } => {
            if parameter.is_none() {
                values.push(ScalarDimension::Length(Dimension::Literal(Length::from(
                    *distance,
                ))));
            }
            values.extend(components(normal));
        }
        Kind::ParallelToDirection { direction, .. } => values.extend(components(direction)),
        _ => {}
    }
    values
}

fn options(kind: &Kind) -> NativeOptions {
    let mut options = NativeOptions::new();
    if let Kind::Native {
        native_state,
        operands,
        ..
    } = kind
    {
        stored_options(*native_state, operands, &mut options);
    }
    options
}

fn components(direction: &UnitVector3) -> Option<ScalarDimension> {
    let raw = direction.as_raw();
    let literal = |value| FiniteReal::new(value).map(Dimension::Literal);
    Some(ScalarDimension::Components {
        x: literal(raw.x)?,
        y: literal(raw.y)?,
        z: literal(raw.z)?,
    })
}
