// SPDX-License-Identifier: Apache-2.0
//! The spatial sketches (§6.1), in the coordinates of their definition.

use std::collections::{BTreeSet, HashMap};
use std::f64::consts::TAU;

use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SpatialSketchConstraintId;
use cadmpeg_ir::design::ids::SpatialSketchEntityId;
use cadmpeg_ir::design::ops::sketch::{
    BoundedCurve, DistanceAxis, EntityDefinition, EntityForm, Operand, SketchConstraint,
    SketchEntity, SketchRelation, SketchSolve, Spatial, SpatialCurve, SpatialSketch,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length, PositiveLength};
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::units::{OrthonormalFrame3, UnitVector3};

use super::relations::{native_operands, qualified, stored_options, Value};
use super::{Records, Scope, Sketches, SpatialRecords as Stored};
use crate::design::sketches::{
    SpatialSketchConstraintDefinition as Kind, SpatialSketchEntity,
    SpatialSketchGeometry as Geometry,
};
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::unique_index;

/// State `stored` as the sketch of `owner`, a selection of its records
/// anchored at `at`. A dimension binds the design parameter of the scope that
/// has its id and quantity.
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
            id: entity.id().clone(),
            sketch: record.id.clone(),
            definition,
            roles: Vec::new(),
            construction: Some(construction),
            centerline: None,
            native: None,
            native_options: scope.incidence.point_options(entity.native_ref.as_deref()),
            source_settings: NativeOptions::new(),
            native_ref: entity.native_ref.clone().and_then(native_record_id),
        });
    }
    derived.charge(&record.id.to_string(), losses);
    let states = unique_index(
        stored
            .entities
            .iter()
            .filter_map(|entity| Some((entity.native_ref.as_deref()?, *entity))),
    );
    for constraint in &stored.constraints {
        let kind = &constraint.definition;
        let typed = SpatialSketchConstraintId::mint(constraint.id.as_str())
            .ok()
            .map(|id| {
                let measured = measure(kind, scope.records);
                let value = measured.and_then(|(parameter, quantity)| {
                    let bound = scope.parameters.iter().any(|candidate| {
                        &candidate.id == parameter
                            && candidate.kind == Some(ValueKind::Quantity(quantity))
                    });
                    if bound {
                        return Some((quantity, Value::Parameter(parameter.clone())));
                    }
                    losses.push(F3dLossCode::DesignSketchDimensionUnbound.note(format!(
                        "spatial sketch dimension {} binds no design parameter of its scope; it states the value its parameter record stores, or no value",
                        constraint.id
                    )));
                    let stored = scope.records.stored_value(parameter, quantity)?;
                    Some((quantity, Value::Stored(stored)))
                });
                (id, value)
            });
        let relation = typed
            .as_ref()
            .and_then(|(_, value)| relation(kind, value.as_ref().map(|(_, value)| value)));
        if relation.is_none() {
            losses.push(F3dLossCode::DesignSketchRelationNative.note(format!(
                "spatial sketch relation {} has no typed relation of its operands and value; it states its native kind",
                constraint.id
            )));
        }
        let Some((id, value)) = typed else {
            continue;
        };
        out.spatial_constraints.push(SketchConstraint {
            id,
            sketch: record.id.clone(),
            relation: relation.unwrap_or_else(|| {
                let value = value.and_then(|(quantity, value)| value.scalar(quantity));
                native(kind, value, &states, at)
            }),
            name: None,
            active: None,
            native_options: options(kind),
            source_settings: NativeOptions::new(),
            native_ref: constraint.native_ref.clone().and_then(native_record_id),
        });
    }
    out.spatial.push(SpatialSketch {
        id: record.id.clone(),
        owner: owner.clone(),
        name: record.name.clone(),
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: record.native_ref.clone().and_then(native_record_id),
    });
}

/// The curve of `geometry`, else the name of a geometry that has no spatial
/// curve.
fn curve(geometry: &Geometry) -> Result<SpatialCurve, &'static str> {
    let bounded = |carrier, range| SpatialCurve::Bounded(BoundedCurve { carrier, range });
    let circle = |center: FinitePoint3,
                  normal: &UnitVector3,
                  reference: &UnitVector3,
                  radius: PositiveLength| {
        OrthonormalFrame3::from_units(*normal, *reference)
            .map(|frame| InlineCurve::Circle(CircleCurve::new(center, frame, radius)))
    };
    match geometry {
        Geometry::Point { position } => Ok(SpatialCurve::Point(*position)),
        Geometry::Line { start, end } => {
            let along = end.get().vector_from(start.get());
            FiniteVector3::new(along)
                .and_then(UnitVector3::normalized_nonzero)
                .zip(IncreasingParameterInterval::new([0.0, along.norm()]))
                .map(|(direction, range)| {
                    let line = InlineCurve::Line(LineCurve::new(*start, direction));
                    bounded(line, Some(range))
                })
                .ok_or("line")
        }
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

/// The parameter that the dimension `kind` binds and the quantity that it
/// measures. A native dimension measures the quantity of the value that its
/// parameter record stores.
fn measure<'k>(
    kind: &'k Kind,
    records: &Records<'_>,
) -> Option<(&'k cadmpeg_ir::design::ids::ParameterId, Quantity)> {
    let parameter = kind.parameter()?;
    let quantity = match kind {
        Kind::Native { .. } => records.stored_quantity(parameter)?,
        _ => Quantity::LENGTH,
    };
    Some((parameter, quantity))
}

/// The typed relation that states `kind` with `value`.
fn relation(kind: &Kind, value: Option<&Value>) -> Option<SketchRelation<Spatial>> {
    let entity = |id: &SpatialSketchEntityId| Operand::Entity(id.clone());
    let distance = |a, b| {
        Some(SketchRelation::Distance {
            a: entity(a),
            b: entity(b),
            along: Some(DistanceAxis::Aligned),
            doubled: None,
            value: value?.length()?,
        })
    };
    match kind {
        Kind::Coincident {
            first: a,
            second: b,
        }
        | Kind::PointOnSurface {
            point: a,
            surface: b,
        } => Some(SketchRelation::Coincident {
            a: entity(a),
            b: entity(b),
        }),
        Kind::Concentric {
            first: a,
            second: b,
        } => Some(SketchRelation::Concentric {
            a: entity(a),
            b: entity(b),
        }),
        Kind::Symmetric {
            first,
            second,
            axis,
        } => Some(SketchRelation::Symmetric {
            a: entity(first),
            b: entity(second),
            about: entity(axis),
        }),
        Kind::Fixed { entity: of } => Some(SketchRelation::Fixed { of: entity(of) }),
        Kind::Midpoint { point, entity: of } => Some(SketchRelation::Midpoint {
            point: point.clone(),
            of: entity(of),
        }),
        Kind::Tangent { first, second } => Some(SketchRelation::Tangent {
            a: entity(first),
            b: entity(second),
            contact: None,
        }),
        Kind::PointDistance {
            first: a,
            second: b,
            ..
        }
        | Kind::ParallelLineDistance {
            first: a,
            second: b,
            ..
        }
        | Kind::PointLineDistance {
            point: a, line: b, ..
        } => distance(a, b),
        Kind::LineLength { entity: of, .. } => Some(SketchRelation::Length {
            of: vec![of.clone()],
            value: value?.length()?,
        }),
        Kind::Radial {
            entity: of,
            measure,
            ..
        } => Some(SketchRelation::Radial {
            of: of.clone(),
            measure: *measure,
            value: value?.length()?,
        }),
        _ => None,
    }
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

/// The relation that states `kind` by its name, on the entities that it names
/// and with `value` and the values that it stores. `states` gives the one
/// entity that each record states.
fn native(
    kind: &Kind,
    value: Option<ScalarDimension>,
    states: &HashMap<&str, Option<&SpatialSketchEntity>>,
    at: &Anchor,
) -> SketchRelation<Spatial> {
    let mut values = value.into_iter().collect::<Vec<_>>();
    let (name, entities): (&str, Vec<&SpatialSketchEntityId>) = match kind {
        Kind::Native {
            native_kind,
            operands,
            ..
        } => {
            return SketchRelation::Native {
                kind: qualified(native_kind.as_str()),
                operands: native_operands(operands, at, |native| {
                    let entity = states.get(native).copied().flatten()?;
                    Some(Operand::Entity(entity.id().clone()))
                }),
                values,
            }
        }
        Kind::Fixed { entity } => ("fixed", vec![entity]),
        Kind::Coincident { first, second } => ("coincident", vec![first, second]),
        Kind::Concentric { first, second } => ("concentric", vec![first, second]),
        Kind::Symmetric {
            first,
            second,
            axis,
        } => ("symmetric", vec![first, second, axis]),
        Kind::PointOnSurface { point, surface } => ("point_on_surface", vec![point, surface]),
        Kind::Midpoint { point, entity } => ("midpoint", vec![point, entity]),
        Kind::Tangent { first, second } => ("tangent", vec![first, second]),
        Kind::PointDistance { first, second, .. } => ("point_distance", vec![first, second]),
        Kind::PointLineDistance { point, line, .. } => ("point_line_distance", vec![point, line]),
        Kind::LineLength { entity, .. } => ("line_length", vec![entity]),
        Kind::Radial { entity, .. } => ("radial", vec![entity]),
        Kind::RepeatedLineLength { entities, .. } => {
            ("repeated_line_length", entities.iter().collect())
        }
        Kind::ParallelLineDistance { first, second, .. } => {
            ("parallel_line_distance", vec![first, second])
        }
        Kind::RepeatedParallelLineDistance { pairs, .. } => (
            "repeated_parallel_line_distance",
            pairs
                .iter()
                .flat_map(|pair| [&pair.first, &pair.second])
                .collect(),
        ),
        Kind::ParallelLineSetDistance { first, second, .. } => (
            "parallel_line_set_distance",
            first.iter().chain(second).collect(),
        ),
        Kind::Offset {
            sources,
            results,
            normal,
            distance,
            parameter,
        } => {
            if parameter.is_none() {
                values.push(ScalarDimension::Length(Dimension::Literal(Length::from(
                    *distance,
                ))));
            }
            values.extend(components(normal));
            ("offset", sources.iter().chain(results).collect())
        }
        Kind::ParallelToDirection { entity, direction } => {
            values.extend(components(direction));
            ("parallel_to_direction", vec![entity])
        }
        Kind::SplineGroup { entities } => ("spline_group", entities.iter().collect()),
    };
    let mut named = BTreeSet::new();
    SketchRelation::Native {
        kind: qualified(name),
        operands: entities
            .into_iter()
            .filter(|entity| named.insert(*entity))
            .map(|entity| Operand::Entity(entity.clone()))
            .collect(),
        values,
    }
}

/// The components of `direction`.
fn components(direction: &UnitVector3) -> Option<ScalarDimension> {
    let raw = direction.as_raw();
    let literal = |value| FiniteReal::new(value).map(Dimension::Literal);
    Some(ScalarDimension::Components {
        x: literal(raw.x)?,
        y: literal(raw.y)?,
        z: literal(raw.z)?,
    })
}
