// SPDX-License-Identifier: Apache-2.0
//! Spatial sketch statements from the members read with the sketch.

use std::collections::BTreeMap;
use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{SpatialSketchConstraintId, SpatialSketchEntityId, SpatialSketchId};
use cadmpeg_ir::design::ops::sketch::{
    BoundedCurve, DefiningRole, EntityDefinition, EntityRole, Operand, SketchConstraint,
    SketchEntity, SketchRelation, SketchSolve, Spatial, SpatialCurve, SpatialSketch,
};
use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3, UnitVector3};
use cadmpeg_ir::CadIr;

use crate::feature::node::Nodes;
use crate::feature::PmDcFeaturePropertyKind;
use crate::loss::InventorLossCode;
use crate::sketch::spatial::{ConstraintKind, Inventory};

/// Internal centimetres to neutral millimetres.
const CM_TO_MM: f64 = 10.0;

/// The solved shape of a transferred curve, for the constraint check.
enum CurveShape {
    Point(Point3),
    Line {
        origin: Point3,
        direction: Vector3,
        length: f64,
    },
    Arc {
        center: Point3,
        normal: Vector3,
        radius: f64,
        start_point: Point3,
        end_point: Point3,
    },
}

fn displacement(a: Point3, b: Point3) -> Vector3 {
    Vector3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

/// A member reference that takes a role in a curve, resolved once every
/// entity of the sketch has an id.
struct PendingRole {
    point: (String, u32),
    of: SpatialSketchEntityId,
    role: DefiningRole,
}

#[allow(clippy::too_many_lines)]
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    spatial: &Inventory,
    features: &crate::feature::FeatureInventory,
    nodes: Nodes<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if spatial.records.is_empty() {
        return Ok(());
    }
    let properties = features
        .properties
        .iter()
        .map(|property| {
            (
                (
                    property.identity.segment_token.as_str().to_owned(),
                    property.identity.record_ordinal,
                ),
                property,
            )
        })
        .collect::<HashMap<_, _>>();
    let arcs = spatial
        .arcs
        .iter()
        .map(|arc| {
            (
                (
                    arc.identity.segment_token.as_str().to_owned(),
                    arc.identity.record_ordinal,
                ),
                arc,
            )
        })
        .collect::<HashMap<_, _>>();
    let constraints = spatial
        .constraints
        .iter()
        .map(|constraint| {
            (
                (
                    constraint.identity.segment_token.as_str().to_owned(),
                    constraint.identity.record_ordinal,
                ),
                constraint,
            )
        })
        .collect::<HashMap<_, _>>();
    let tolerance = ir.tolerances.linear.get();
    let mut unemitted = 0_usize;
    let mut native_constraints = 0_usize;
    let mut disagreeing_roles = 0_usize;
    for record in &spatial.records {
        let token = record.identity.segment_token.as_str();
        let ordinal = record.identity.record_ordinal;
        let Ok(owner) = crate::feature::history_feature_id(&record.identity) else {
            unemitted += 1;
            continue;
        };
        let Some(node) = nodes.nodes.iter().find(|node| node.id == owner) else {
            unemitted += 1;
            continue;
        };
        let Some(id) =
            SpatialSketchId::mint(format!("inventor:design:spatial-sketch#{token}-{ordinal}")).ok()
        else {
            unemitted += 1;
            continue;
        };
        let Some(target) = ir
            .design
            .features
            .iter_mut()
            .find(|feature| feature.id == owner)
        else {
            unemitted += 1;
            continue;
        };
        ctx.charge_entities(1, "project Inventor v11 spatial sketch")?;
        let mut entities: Vec<SketchEntity<Spatial>> = Vec::new();
        let mut pending_roles: Vec<PendingRole> = Vec::new();
        let mut entity_ids: HashMap<(String, u32), SpatialSketchEntityId> = HashMap::new();
        let mut curves: HashMap<(String, u32), CurveShape> = HashMap::new();
        let mut pending_constraints = Vec::new();
        for reference in record.entities.references() {
            let Some(member_ordinal) = reference.record_ordinal() else {
                continue;
            };
            let key = (token.to_owned(), member_ordinal);
            let entity_id = || {
                SpatialSketchEntityId::mint(format!(
                    "inventor:design:spatial-sketch-entity#{token}-{member_ordinal}"
                ))
                .ok()
            };
            if let Some(property) = properties.get(&key) {
                match &property.kind {
                    PmDcFeaturePropertyKind::WorkPoint { origin, .. } => {
                        let point = Point3::new(
                            origin[0].get() * CM_TO_MM,
                            origin[1].get() * CM_TO_MM,
                            origin[2].get() * CM_TO_MM,
                        );
                        let (Some(point), Some(entity_id)) =
                            (FinitePoint3::new(point), entity_id())
                        else {
                            unemitted += 1;
                            continue;
                        };
                        ctx.charge_entities(1, "project Inventor v11 spatial sketch entity")?;
                        entity_ids.insert(key.clone(), entity_id.clone());
                        curves.insert(key.clone(), CurveShape::Point(point.get()));
                        entities.push(SketchEntity {
                            id: entity_id,
                            sketch: id.clone(),
                            definition: EntityDefinition::Free(SpatialCurve::Point(point)),
                            roles: Vec::new(),
                            construction: None,
                            centerline: None,
                            native: None,
                            native_options: BTreeMap::default(),
                            source_settings: BTreeMap::default(),
                            native_ref: native_record_id(property.id()),
                        });
                    }
                    PmDcFeaturePropertyKind::WorkAxis {
                        origin,
                        span,
                        references,
                        ..
                    } => {
                        let origin = Point3::new(
                            origin[0].get() * CM_TO_MM,
                            origin[1].get() * CM_TO_MM,
                            origin[2].get() * CM_TO_MM,
                        );
                        let span = Vector3::new(span[0].get(), span[1].get(), span[2].get());
                        let length = span.norm() * CM_TO_MM;
                        let direction =
                            FiniteVector3::new(span).and_then(UnitVector3::normalized_nonzero);
                        let (Some(origin), Some(direction), Some(range), Some(entity_id)) = (
                            FinitePoint3::new(origin),
                            direction,
                            IncreasingParameterInterval::new([0.0, length]),
                            entity_id(),
                        ) else {
                            unemitted += 1;
                            continue;
                        };
                        ctx.charge_entities(1, "project Inventor v11 spatial sketch entity")?;
                        for (index, role) in [DefiningRole::Start, DefiningRole::End]
                            .into_iter()
                            .enumerate()
                        {
                            if let Some(point) = references
                                .references()
                                .get(index)
                                .and_then(|reference| reference.record_ordinal())
                            {
                                pending_roles.push(PendingRole {
                                    point: (token.to_owned(), point),
                                    of: entity_id.clone(),
                                    role,
                                });
                            }
                        }
                        entity_ids.insert(key.clone(), entity_id.clone());
                        curves.insert(
                            key.clone(),
                            CurveShape::Line {
                                origin: origin.get(),
                                direction: Vector3::from(direction),
                                length,
                            },
                        );
                        entities.push(SketchEntity {
                            id: entity_id,
                            sketch: id.clone(),
                            definition: EntityDefinition::Free(SpatialCurve::Bounded(
                                BoundedCurve {
                                    carrier: InlineCurve::Line(LineCurve::new(origin, direction)),
                                    range: Some(range),
                                },
                            )),
                            roles: Vec::new(),
                            construction: None,
                            centerline: None,
                            native: None,
                            native_options: BTreeMap::default(),
                            source_settings: BTreeMap::default(),
                            native_ref: native_record_id(property.id()),
                        });
                    }
                    _ => unemitted += 1,
                }
                continue;
            }
            if let Some(arc) = arcs.get(&key) {
                let center = Point3::new(
                    arc.center[0].get() * CM_TO_MM,
                    arc.center[1].get() * CM_TO_MM,
                    arc.center[2].get() * CM_TO_MM,
                );
                let normal = Vector3::new(
                    arc.normal[0].get(),
                    arc.normal[1].get(),
                    arc.normal[2].get(),
                );
                let direction = Vector3::new(
                    arc.direction[0].get(),
                    arc.direction[1].get(),
                    arc.direction[2].get(),
                );
                let radius = arc.radius.get() * CM_TO_MM;
                let carrier = CircleCurve::try_new(center, normal, direction, radius);
                let range = IncreasingParameterInterval::new([arc.start.get(), arc.end.get()]);
                let (Ok(carrier), Some(range), Some(entity_id)) = (carrier, range, entity_id())
                else {
                    unemitted += 1;
                    continue;
                };
                let frame = carrier.frame();
                let axis = Vector3::from(*frame.axis());
                let reference = Vector3::from(*frame.reference());
                let side = axis.cross(reference);
                let carrier_center = carrier.center().get();
                let carrier_radius = carrier.radius().get();
                let point_at = |t: f64| {
                    let (cos, sin) = (t.cos(), t.sin());
                    Point3::new(
                        carrier_center.x + carrier_radius * (cos * reference.x + sin * side.x),
                        carrier_center.y + carrier_radius * (cos * reference.y + sin * side.y),
                        carrier_center.z + carrier_radius * (cos * reference.z + sin * side.z),
                    )
                };
                let start_point = point_at(arc.start.get());
                let end_point = point_at(arc.end.get());
                ctx.charge_entities(1, "project Inventor v11 spatial sketch entity")?;
                for (index, role) in [DefiningRole::Start, DefiningRole::End]
                    .into_iter()
                    .enumerate()
                {
                    if let Some(point) = arc
                        .points
                        .references()
                        .get(index)
                        .and_then(|reference| reference.record_ordinal())
                    {
                        pending_roles.push(PendingRole {
                            point: (token.to_owned(), point),
                            of: entity_id.clone(),
                            role,
                        });
                    }
                }
                if let Some(center_ordinal) = arc.center_point.record_ordinal() {
                    pending_roles.push(PendingRole {
                        point: (token.to_owned(), center_ordinal),
                        of: entity_id.clone(),
                        role: DefiningRole::Center,
                    });
                }
                entity_ids.insert(key.clone(), entity_id.clone());
                curves.insert(
                    key.clone(),
                    CurveShape::Arc {
                        center,
                        normal,
                        radius,
                        start_point,
                        end_point,
                    },
                );
                entities.push(SketchEntity {
                    id: entity_id,
                    sketch: id.clone(),
                    definition: EntityDefinition::Free(SpatialCurve::Bounded(BoundedCurve {
                        carrier: InlineCurve::Circle(carrier),
                        range: Some(range),
                    })),
                    roles: Vec::new(),
                    construction: None,
                    centerline: None,
                    native: None,
                    native_options: BTreeMap::default(),
                    source_settings: BTreeMap::default(),
                    native_ref: native_record_id(arc.id()),
                });
                continue;
            }
            if let Some(constraint) = constraints.get(&key) {
                pending_constraints.push(constraint);
            }
        }
        // Roles land on the point entities, once every entity has its id, and
        // only where the point position agrees with the curve it bounds.
        let keys_by_id = entity_ids
            .iter()
            .map(|(key, id)| (id.clone(), key.clone()))
            .collect::<HashMap<_, _>>();
        for pending in pending_roles {
            let Some(point_id) = entity_ids.get(&pending.point) else {
                disagreeing_roles += 1;
                continue;
            };
            let agrees = match (
                keys_by_id.get(&pending.of).and_then(|key| curves.get(key)),
                curves.get(&pending.point),
                &pending.role,
            ) {
                (
                    Some(CurveShape::Line { origin, .. }),
                    Some(CurveShape::Point(point)),
                    DefiningRole::Start,
                ) => displacement(*point, *origin).norm() <= tolerance,
                (
                    Some(CurveShape::Line {
                        origin,
                        direction,
                        length,
                    }),
                    Some(CurveShape::Point(point)),
                    DefiningRole::End,
                ) => {
                    let end = Point3::new(
                        origin.x + direction.x * length,
                        origin.y + direction.y * length,
                        origin.z + direction.z * length,
                    );
                    displacement(*point, end).norm() <= tolerance
                }
                (
                    Some(CurveShape::Arc { start_point, .. }),
                    Some(CurveShape::Point(point)),
                    DefiningRole::Start,
                ) => displacement(*point, *start_point).norm() <= tolerance,
                (
                    Some(CurveShape::Arc { end_point, .. }),
                    Some(CurveShape::Point(point)),
                    DefiningRole::End,
                ) => displacement(*point, *end_point).norm() <= tolerance,
                (
                    Some(CurveShape::Arc { center, .. }),
                    Some(CurveShape::Point(point)),
                    DefiningRole::Center,
                ) => displacement(*point, *center).norm() <= tolerance,
                _ => false,
            };
            if !agrees {
                disagreeing_roles += 1;
                continue;
            }
            let Some(entity) = entities.iter_mut().find(|entity| entity.id == *point_id) else {
                continue;
            };
            let role = EntityRole {
                of: pending.of,
                role: pending.role,
            };
            if !entity.roles.contains(&role) {
                entity.roles.push(role);
            }
        }
        for constraint in pending_constraints {
            let member_ordinal = constraint.identity.record_ordinal;
            let Some(constraint_id) = SpatialSketchConstraintId::mint(format!(
                "inventor:design:spatial-sketch-constraint#{token}-{member_ordinal}"
            ))
            .ok() else {
                native_constraints += 1;
                continue;
            };
            let operands = constraint
                .entities
                .references()
                .iter()
                .map(|reference| reference.record_ordinal())
                .collect::<Vec<_>>();
            let operand = |index: usize| {
                operands
                    .get(index)
                    .copied()
                    .flatten()
                    .and_then(|ordinal| entity_ids.get(&(token.to_owned(), ordinal)))
                    .map(|id| Operand::<Spatial>::Entity(id.clone()))
            };
            let relation = match constraint.kind {
                ConstraintKind::PointOnCurve => {
                    let (Some(Operand::Entity(point)), Some(Operand::Entity(curve))) =
                        (operand(0), operand(1))
                    else {
                        native_constraints += 1;
                        continue;
                    };
                    let point_key = operands
                        .first()
                        .copied()
                        .flatten()
                        .map(|ordinal| (token.to_owned(), ordinal));
                    let curve_key = operands
                        .get(1)
                        .copied()
                        .flatten()
                        .map(|ordinal| (token.to_owned(), ordinal));
                    let agrees = match (
                        point_key.and_then(|key| curves.get(&key)),
                        curve_key.and_then(|key| curves.get(&key)),
                    ) {
                        (
                            Some(CurveShape::Point(point)),
                            Some(CurveShape::Line {
                                origin,
                                direction,
                                length,
                            }),
                        ) => {
                            let rel = displacement(*point, *origin);
                            let along = rel.dot(*direction);
                            rel.cross(*direction).norm() <= tolerance
                                && along >= -tolerance
                                && along <= length + tolerance
                        }
                        (
                            Some(CurveShape::Point(point)),
                            Some(CurveShape::Arc {
                                center,
                                normal,
                                radius,
                                ..
                            }),
                        ) => {
                            let rel = displacement(*point, *center);
                            let norm = normal.norm();
                            norm > 0.0
                                && (rel.norm() - radius).abs() <= tolerance
                                && (rel.dot(*normal) / norm).abs() <= tolerance
                        }
                        _ => false,
                    };
                    if !agrees {
                        native_constraints += 1;
                        continue;
                    }
                    SketchRelation::Coincident {
                        a: Operand::Entity(point),
                        b: Operand::Entity(curve),
                    }
                }
                ConstraintKind::Fixed => {
                    let Some(Operand::Entity(entity)) = operand(0) else {
                        native_constraints += 1;
                        continue;
                    };
                    if operands.len() != 1 {
                        native_constraints += 1;
                        continue;
                    }
                    SketchRelation::Fixed {
                        of: Operand::Entity(entity),
                    }
                }
            };
            ctx.charge_entities(1, "project Inventor v11 spatial sketch constraint")?;
            ir.design.spatial_sketch_constraints.push(SketchConstraint {
                id: constraint_id,
                sketch: id.clone(),
                relation,
                name: None,
                active: None,
                native_options: BTreeMap::default(),
                source_settings: BTreeMap::default(),
                native_ref: native_record_id(constraint.id()),
            });
        }
        ir.design.spatial_sketches.push(SpatialSketch {
            id: id.clone(),
            owner: owner.clone(),
            name: node.name.clone(),
            solve: SketchSolve {
                state: None,
                status: EvaluationStatus::Current,
            },
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
            native_ref: native_record_id(record.id()),
        });
        target.definition.operation = FeatureOperation::SpatialSketch(id);
        ir.design.spatial_sketch_entities.extend(entities);
    }
    if !spatial.unread_members.is_empty() || unemitted != 0 || disagreeing_roles != 0 {
        let kinds = spatial
            .unread_members
            .iter()
            .map(|(kind, count)| format!("{kind}: {count}"))
            .collect::<Vec<_>>()
            .join(", ");
        losses.push(InventorLossCode::SketchSpatialMemberNative.note(format!(
            "Retained spatial sketch members natively: records whose kind is not read or did not parse exactly ({kinds}); {unemitted} point, line, or arc member(s) resolved to no transferable curve; {disagreeing_roles} role(s) not transferred, their point resolving to no transferred entity or disagreeing with its curve."
        )));
    }
    if native_constraints != 0 {
        losses.push(InventorLossCode::SketchSpatialConstraintNative.note(format!(
            "Retained {native_constraints} spatial sketch constraint(s) natively: their operands resolved to no transferred entity, or their stored geometry disagrees with the transferred curves."
        )));
    }
    ir.design.spatial_sketches.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design
        .spatial_sketch_entities
        .sort_by(|a, b| a.id.cmp(&b.id));
    ir.design
        .spatial_sketch_constraints
        .sort_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}
