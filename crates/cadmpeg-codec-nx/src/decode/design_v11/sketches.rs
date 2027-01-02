// SPDX-License-Identifier: Apache-2.0
//! NX sketches (§6.1): the sketch each `SKETCH` operation owns, with the
//! entities, constraints, and resolved plane frame the decoder reads.
//!
//! Solved planar entities from the `model` OM section state `Free` curves on
//! the resolved sketch plane frame (`SketchOrigin::Stored`). Fallback native
//! point records from `feature_history` state their native class in the `nx`
//! namespace with no solved curve.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{kinds, Construction};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::shared::Spacing;
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DefiningRole, DistanceAxis, EntityDefinition, EntityForm, EntityRole, Operand,
    Planar, RadialMeasure, Sketch, SketchConstraint, SketchEntity, SketchOffset, SketchOrigin,
    SketchPattern, SketchPatternAxis, SketchPatternDirection, SketchPatternInstance,
    SketchPatternLayout, SketchPlane, SketchRelation, SketchSolve,
};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::scalar::Length;

use super::operation::{resolved_construction, taken_frame};
use crate::native::operation::{
    SketchConstraintKind, SketchConstraintOperand, SketchEntityContent, SketchPatternLayoutRecord,
    SketchRecord,
};
use crate::om::sketch_constraints::{DistanceDirection, SketchVertexRole};

/// The plane of the sketch, from the coordinate system that places it.
fn plane(record: &SketchRecord) -> Construction<kinds::Frame> {
    let resolved = record.plane.clone();
    match &record.frame {
        Some(datum) => taken_frame(datum, resolved),
        None => resolved_construction(resolved),
    }
}

fn operand(op: &SketchConstraintOperand) -> Operand<Planar> {
    match op {
        SketchConstraintOperand::Entity(id) => Operand::Entity(id.clone()),
        SketchConstraintOperand::FrameOrigin => Operand::Frame(PrincipalEntity::Origin),
        SketchConstraintOperand::FrameXAxis => Operand::Frame(PrincipalEntity::XAxis),
        SketchConstraintOperand::FrameYAxis => Operand::Frame(PrincipalEntity::YAxis),
    }
}

pub(super) struct StatedSketch {
    pub(super) sketch: Sketch,
    pub(super) entities: Vec<SketchEntity<Planar>>,
    pub(super) constraints: Vec<SketchConstraint<Planar>>,
}

pub(super) fn state(owner: &FeatureId, record: &SketchRecord) -> Result<StatedSketch, CodecError> {
    let sketch = Sketch {
        name: record.name.clone(),
        origin: record.plane.as_ref().map(|_| SketchOrigin::Stored),
        native_ref: native_record_id(record.native_ref.clone()),
        ..Sketch::new(
            record.id.clone(),
            owner.clone(),
            SketchPlane::Placed(Box::new(plane(record))),
            SketchSolve::new(EvaluationStatus::Current),
        )
    };
    let entities = record
        .entities
        .iter()
        .map(|entity| {
            let definition = match &entity.content {
                SketchEntityContent::Solved(curve) => EntityDefinition::Free(curve.clone()),
                SketchEntityContent::Native(kind) => {
                    let kind = NonBlankString::new(format!("nx:{}", kind.name()))
                        .ok_or_else(|| CodecError::malformed("NX sketch entity kind is blank"))?;
                    EntityDefinition::Defined {
                        form: Box::new(EntityForm::Native(kind)),
                        solved: None,
                    }
                }
            };
            let roles = entity
                .roles
                .iter()
                .map(|(owner_id, role)| EntityRole {
                    of: owner_id.clone(),
                    role: match role {
                        SketchVertexRole::Start => DefiningRole::Start,
                        SketchVertexRole::End => DefiningRole::End,
                        SketchVertexRole::Center => DefiningRole::Center,
                    },
                })
                .collect();
            Ok(SketchEntity::<Planar> {
                roles,
                native_ref: entity.native_ref.clone().and_then(native_record_id),
                ..SketchEntity::<Planar>::new(entity.id.clone(), record.id.clone(), definition)
            })
        })
        .collect::<Result<Vec<_>, CodecError>>()?;
    let constraints = record
        .constraints
        .iter()
        .map(|constraint| {
            let relation = match &constraint.kind {
                SketchConstraintKind::Coincident(a, b) => SketchRelation::Coincident {
                    a: operand(a),
                    b: operand(b),
                },
                SketchConstraintKind::Concentric(a, b) => SketchRelation::Concentric {
                    a: Operand::Entity(a.clone()),
                    b: Operand::Entity(b.clone()),
                },
                SketchConstraintKind::Horizontal(id) => SketchRelation::Horizontal {
                    a: Operand::Entity(id.clone()),
                    b: None,
                },
                SketchConstraintKind::Vertical(id) => SketchRelation::Vertical {
                    a: Operand::Entity(id.clone()),
                    b: None,
                },
                SketchConstraintKind::Parallel(a, b) => SketchRelation::Parallel {
                    a: Operand::Entity(a.clone()),
                    b: Operand::Entity(b.clone()),
                },
                SketchConstraintKind::Perpendicular(a, b) => SketchRelation::Perpendicular {
                    a: Operand::Entity(a.clone()),
                    b: Operand::Entity(b.clone()),
                },
                SketchConstraintKind::Collinear(a, b) => SketchRelation::Collinear {
                    a: Operand::Entity(a.clone()),
                    b: Operand::Entity(b.clone()),
                },
                SketchConstraintKind::Tangent(a, b) => SketchRelation::Tangent {
                    a: Operand::Entity(a.clone()),
                    b: Operand::Entity(b.clone()),
                    contact: None,
                },
                SketchConstraintKind::Equal(a, b) => SketchRelation::Equal {
                    members: vec![Operand::Entity(a.clone()), Operand::Entity(b.clone())],
                },
                SketchConstraintKind::EqualDistance { first, second } => {
                    SketchRelation::EqualDistance {
                        first: [operand(&first[0]), operand(&first[1])],
                        second: [operand(&second[0]), operand(&second[1])],
                    }
                }
                SketchConstraintKind::Symmetric { a, b, about } => SketchRelation::Symmetric {
                    a: operand(a),
                    b: operand(b),
                    about: operand(about),
                },
                SketchConstraintKind::Fixed(id) => SketchRelation::Fixed {
                    of: Operand::Entity(id.clone()),
                },
                SketchConstraintKind::Distance { a, b, along, value } => SketchRelation::Distance {
                    a: operand(a),
                    b: operand(b),
                    along: match along {
                        DistanceDirection::Aligned => None,
                        DistanceDirection::Horizontal => Some(DistanceAxis::Horizontal),
                        DistanceDirection::Vertical => Some(DistanceAxis::Vertical),
                    },
                    doubled: None,
                    sides: None,
                    value: Dimension::Literal(Length::from(*value)),
                },
                SketchConstraintKind::Radial {
                    entity,
                    diameter,
                    value,
                } => SketchRelation::Radial {
                    of: entity.clone(),
                    measure: if *diameter {
                        RadialMeasure::Diameter
                    } else {
                        RadialMeasure::Radius
                    },
                    value: Dimension::Literal(Length::from(*value)),
                },
                SketchConstraintKind::Angle { a, b, value } => SketchRelation::Angle {
                    between: AngleOperands::Between([operand(a), operand(b)]),
                    sector: None,
                    value: Dimension::Literal(*value),
                },
                SketchConstraintKind::Offset { pairs, distance } => {
                    SketchRelation::Offset(SketchOffset {
                        pairs: pairs.clone(),
                        ..SketchOffset::new(Dimension::Literal(*distance))
                    })
                }
                SketchConstraintKind::Pattern {
                    seeds,
                    layout,
                    instances,
                } => {
                    let layout = match layout {
                        SketchPatternLayoutRecord::Linear {
                            angle,
                            pitch,
                            count,
                        } => SketchPatternLayout::Linear {
                            directions: vec![SketchPatternAxis {
                                direction: Some(SketchPatternDirection::Angle(Dimension::Literal(
                                    *angle,
                                ))),
                                ..SketchPatternAxis::new(Spacing::Pitch {
                                    count: Some(Dimension::Literal(*count)),
                                    pitch: Some(Dimension::Literal(Length::from(*pitch))),
                                })
                            }],
                        },
                        SketchPatternLayoutRecord::Circular {
                            center,
                            pitch,
                            count,
                        } => SketchPatternLayout::Circular {
                            center: operand(center),
                            spacing: Spacing::Pitch {
                                count: Some(Dimension::Literal(*count)),
                                pitch: Some(Dimension::Literal(*pitch)),
                            },
                            sides: None,
                        },
                    };
                    SketchRelation::Pattern(Box::new(SketchPattern {
                        seeds: seeds.clone(),
                        instances: instances
                            .iter()
                            .map(|inst| SketchPatternInstance {
                                entities: inst.entities.clone(),
                                suppressed: None,
                                ..SketchPatternInstance::new(InstanceIndex(vec![inst.index]))
                            })
                            .collect(),
                        ..SketchPattern::new(layout)
                    }))
                }
            };
            SketchConstraint::<Planar>::new(constraint.id.clone(), record.id.clone(), relation)
        })
        .collect();
    Ok(StatedSketch {
        sketch,
        entities,
        constraints,
    })
}

#[cfg(test)]
mod tests;
