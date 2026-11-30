// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{Construction, FrameValue};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, EntityForm, Planar, PlanarCurve, Sketch, SketchEntity, SketchPlane,
    SketchSolve,
};
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::sketches::SketchGeometryDefinition as Geometry;
use cadmpeg_ir::units::{UnitVector2, UnitVector3};
use cadmpeg_ir::CadIr;

use super::super::sketch::{self, SolvedGeometry, SolvedSketch};
use super::super::topology;

/// What the sketch projection leaves to the notes.
#[derive(Default)]
pub(super) struct Outcome {
    /// The sketch features whose sketch the design does not state, with the
    /// reason.
    pub(super) failures: BTreeMap<FeatureId, String>,
    /// The constraints stated `Native`, with the reason.
    pub(super) native: Vec<(cadmpeg_ir::sketches::SketchConstraintId, String)>,
}

/// Project every sketch of `ir` whose frame and curves the design states,
/// with its constraints.
pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    inputs: &topology::Inputs<'_>,
) -> Result<Outcome, CodecError> {
    let mut outcome = Outcome::default();
    {
        let mut solved = inputs.sketches.borrow_mut();
        sketch::admit_model_sketches(&ir.model, &mut solved);
    }
    let solved = inputs.sketches.borrow();
    for source in solved.iter() {
        let Some(feature) = ir
            .model
            .features
            .iter()
            .find(|feature| feature.id.as_str() == source.owner)
        else {
            continue;
        };
        match sketch_records(source, feature) {
            Ok((sketch, entities)) => {
                let ends: BTreeMap<&str, &[String]> = source
                    .entities
                    .iter()
                    .map(|entity| (entity.id.as_str(), entity.endpoint_refs.as_slice()))
                    .collect();
                let constraints =
                    super::constraints::project(&sketch.id, &entities, &source.relations, &ends);
                ctx.charge_entities(
                    cadmpeg_core::decode::u64_from_index(
                        entities.len() + constraints.points.len() + constraints.relations.len(),
                    ) + 1,
                    "Onshape design sketch",
                )?;
                reserve(&mut ir.design.sketches, 1)?;
                reserve(
                    &mut ir.design.sketch_entities,
                    entities.len() + constraints.points.len(),
                )?;
                reserve(
                    &mut ir.design.sketch_constraints,
                    constraints.relations.len(),
                )?;
                ir.design.sketches.push(sketch);
                ir.design.sketch_entities.extend(entities);
                ir.design.sketch_entities.extend(constraints.points);
                ir.design.sketch_constraints.extend(constraints.relations);
                outcome.native.extend(constraints.native);
            }
            Err(reason) => {
                outcome.failures.insert(feature.id.clone(), reason);
            }
        }
    }
    Ok(outcome)
}

fn reserve<T>(rows: &mut Vec<T>, count: usize) -> Result<(), CodecError> {
    rows.try_reserve(count)
        .map_err(|_| CodecError::malformed("Onshape design allocation failed"))
}

/// The design sketch of `source`, owned by `feature`, and its entities.
fn sketch_records(
    source: &SolvedSketch,
    feature: &cadmpeg_ir::features::Feature,
) -> Result<(Sketch, Vec<SketchEntity<Planar>>), String> {
    let frame = source.frame.ok_or("the sketch frame is unresolved")?;
    let origin = cadmpeg_ir::features::geometry::FinitePoint3::new(frame.origin.into())
        .ok_or("the sketch frame is unresolved")?;
    let axis = |value: [f64; 3]| {
        let vector = cadmpeg_ir::features::geometry::FiniteVector3::new(value.into())
            .ok_or("the sketch axis is degenerate")?;
        UnitVector3::normalized_nonzero(vector).ok_or("the sketch axis is degenerate")
    };
    let x_axis = axis(frame.u_axis)?;
    let z_axis = axis(frame.normal)?;
    let y_axis = UnitVector3::normalized(z_axis.as_raw().cross(*x_axis.as_raw()))
        .ok_or("the sketch frame is degenerate")?;
    let sketch = Sketch {
        id: source.id.clone(),
        owner: feature.id.clone(),
        name: source.name.clone(),
        plane: SketchPlane::Placed(Box::new(Construction {
            resolved: Some(FrameValue {
                origin,
                x_axis,
                y_axis,
                z_axis,
            }),
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved_in: BTreeMap::new(),
        })),
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    };
    let entities = source
        .entities
        .iter()
        .map(|entity| {
            Ok(SketchEntity {
                id: entity.id.clone(),
                sketch: source.id.clone(),
                definition: definition(&entity.geometry)?,
                roles: Vec::new(),
                construction: Some(entity.construction),
                centerline: None,
                native: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
                native_ref: None,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok((sketch, entities))
}

fn definition(geometry: &SolvedGeometry) -> Result<EntityDefinition<Planar>, String> {
    let geometry = geometry.arena()?;
    Ok(EntityDefinition::Free(match geometry.definition() {
        Geometry::Point { position } => PlanarCurve::Point(*position),
        Geometry::Line { start, end } => PlanarCurve::Line {
            start: *start,
            end: *end,
        },
        Geometry::Circle { center, radius } => PlanarCurve::Circle {
            center: *center,
            radius: *radius,
        },
        Geometry::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => PlanarCurve::Arc {
            center: *center,
            radius: *radius,
            start: *start_angle,
            end: *end_angle,
        },
        Geometry::Ellipse {
            center,
            major_angle,
            radii,
            bounds,
        } => {
            let (sin, cos) = major_angle.get().portable_sin_cos();
            PlanarCurve::Ellipse {
                center: *center,
                major: UnitVector2::new([cos, sin])
                    .ok_or("the sketch ellipse axis is degenerate")?,
                radii: [radii.major(), radii.minor()],
                range: *bounds,
            }
        }
        Geometry::Nurbs { curve } => PlanarCurve::Nurbs(curve.clone()),
        Geometry::Native { native_kind } => {
            return Ok(EntityDefinition::Defined {
                form: Box::new(EntityForm::Native(
                    NonBlankString::new(format!("onshape:{}", native_kind.as_str()))
                        .ok_or("the sketch native curve kind is blank")?,
                )),
                solved: None,
            });
        }
        _ => return Err("the sketch curve kind has no design form".into()),
    }))
}
