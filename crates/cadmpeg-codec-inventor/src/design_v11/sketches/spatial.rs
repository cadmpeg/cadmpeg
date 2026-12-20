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
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3, UnitVector3};
use cadmpeg_ir::CadIr;

use crate::feature::node::Nodes;
use crate::feature::{PmDcFeatureProperty, PmDcFeaturePropertyKind};
use crate::loss::InventorLossCode;
use crate::sketch::spatial::{
    ConstraintKind, Inventory, LocatedArc, LocatedConstraint, LocatedCopiedCurve,
    LocatedEllipseArc, LocatedRoute, LocatedSpline, Record,
};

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
        /// The unit direction of angle 0, square to the normal.
        reference: Vector3,
        radius: f64,
        /// The start and end angles in radians.
        start: f64,
        end: f64,
        start_point: Point3,
        end_point: Point3,
    },
    Nurbs {
        start_point: Point3,
        end_point: Point3,
    },
    Ellipse {
        center: Point3,
        major_direction: Vector3,
        minor_direction: Vector3,
        major_radius: f64,
        minor_radius: f64,
        /// The start and end angles in radians.
        start: f64,
        end: f64,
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

/// The member records of the spatial sketches, indexed by segment token and
/// record ordinal for the projection.
struct MemberIndex<'m> {
    properties: HashMap<(String, u32), &'m PmDcFeatureProperty>,
    arcs: HashMap<(String, u32), &'m LocatedArc>,
    constraints: HashMap<(String, u32), &'m LocatedConstraint>,
    splines: HashMap<(String, u32), &'m LocatedSpline>,
    routes: HashMap<(String, u32), &'m LocatedRoute>,
    ellipse_arcs: HashMap<(String, u32), &'m LocatedEllipseArc>,
    copied_curves: HashMap<(String, u32), &'m LocatedCopiedCurve>,
}

impl<'m> MemberIndex<'m> {
    fn new(spatial: &'m Inventory, features: &'m crate::feature::FeatureInventory) -> Self {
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
        let splines = spatial
            .splines
            .iter()
            .map(|spline| {
                (
                    (
                        spline.identity.segment_token.as_str().to_owned(),
                        spline.identity.record_ordinal,
                    ),
                    spline,
                )
            })
            .collect::<HashMap<_, _>>();
        let routes = spatial
            .routes
            .iter()
            .map(|route| {
                (
                    (
                        route.identity.segment_token.as_str().to_owned(),
                        route.identity.record_ordinal,
                    ),
                    route,
                )
            })
            .collect::<HashMap<_, _>>();
        let ellipse_arcs = spatial
            .ellipse_arcs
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
        let copied_curves = spatial
            .copied_curves
            .iter()
            .map(|curve| {
                (
                    (
                        curve.identity.segment_token.as_str().to_owned(),
                        curve.identity.record_ordinal,
                    ),
                    curve,
                )
            })
            .collect::<HashMap<_, _>>();
        Self {
            properties,
            arcs,
            constraints,
            splines,
            routes,
            ellipse_arcs,
            copied_curves,
        }
    }
}

/// The entities one spatial sketch transferred, with the roles and relations
/// still to resolve against them.
struct TransferredSketch<'r, 'm> {
    token: &'r str,
    sketch: SpatialSketchId,
    entities: Vec<SketchEntity<Spatial>>,
    entity_ids: HashMap<(String, u32), SpatialSketchEntityId>,
    curves: HashMap<(String, u32), CurveShape>,
    pending_roles: Vec<PendingRole>,
    pending_constraints: Vec<&'m LocatedConstraint>,
}

/// Counts of the members and relations that stayed native, for the loss notes.
#[derive(Default)]
struct NativeCounts {
    unemitted: usize,
    disagreeing_roles: usize,
    relations: usize,
    /// Point-on-curve relations whose curve is a spline the reader does not
    /// evaluate and whose point agrees with neither stored end pole.
    unevaluated_curves: usize,
}

/// The entity id of a member record of the sketch with the given token.
fn mint_entity_id(token: &str, ordinal: u32) -> Option<SpatialSketchEntityId> {
    SpatialSketchEntityId::mint(format!(
        "inventor:design:spatial-sketch-entity#{token}-{ordinal}"
    ))
    .ok()
}

/// The constraint id of a relation record of the sketch with the given token.
fn mint_constraint_id(token: &str, ordinal: u32) -> Option<SpatialSketchConstraintId> {
    SpatialSketchConstraintId::mint(format!(
        "inventor:design:spatial-sketch-constraint#{token}-{ordinal}"
    ))
    .ok()
}

/// The point of a circle carrier at the angle `t`: the center plus the radius
/// times (cos `t` along the reference direction plus sin `t` along the side).
fn point_at(carrier: &CircleCurve, t: f64) -> Point3 {
    let frame = carrier.frame();
    let axis = Vector3::from(*frame.axis());
    let reference = Vector3::from(*frame.reference());
    let side = axis.cross(reference);
    let center = carrier.center().get();
    let radius = carrier.radius().get();
    let (cos, sin) = (t.cos(), t.sin());
    Point3::new(
        center.x + radius * (cos * reference.x + sin * side.x),
        center.y + radius * (cos * reference.y + sin * side.y),
        center.z + radius * (cos * reference.z + sin * side.z),
    )
}

/// Whether an angle lies on the interval from `start` to `end`, counted
/// counter-clockwise from `start` within one turn. `start_slack` and
/// `end_slack` are the angular allowances at those ends.
fn angle_within(angle: f64, start: f64, end: f64, start_slack: f64, end_slack: f64) -> bool {
    let turn = 2.0 * std::f64::consts::PI;
    if end - start >= turn {
        return true;
    }
    let mut angle = angle;
    while angle < start {
        angle += turn;
    }
    while angle >= start + turn {
        angle -= turn;
    }
    angle <= end + end_slack || start + turn - angle <= start_slack
}

/// Whether a transferred point lies on a transferred curve within the linear
/// tolerance.
fn point_on_curve_agrees(point: &CurveShape, curve: &CurveShape, tolerance: f64) -> bool {
    match (point, curve) {
        (
            CurveShape::Point(point),
            CurveShape::Line {
                origin,
                direction,
                length,
            },
        ) => {
            let rel = displacement(*point, *origin);
            let along = rel.dot(*direction);
            rel.cross(*direction).norm() <= tolerance
                && along >= -tolerance
                && along <= length + tolerance
        }
        (
            CurveShape::Point(point),
            CurveShape::Arc {
                center,
                normal,
                reference,
                radius,
                start,
                end,
                ..
            },
        ) => {
            if *radius <= 0.0 {
                return false;
            }
            let rel = displacement(*point, *center);
            let norm = normal.norm();
            if norm == 0.0 || (rel.norm() - *radius).abs() > tolerance {
                return false;
            }
            if (rel.dot(*normal) / norm).abs() > tolerance {
                return false;
            }
            let side = normal.cross(*reference);
            let angle = rel.dot(side).atan2(rel.dot(*reference));
            let slack = tolerance / *radius;
            angle_within(angle, *start, *end, slack, slack)
        }
        (
            CurveShape::Point(point),
            CurveShape::Ellipse {
                center,
                major_direction,
                minor_direction,
                major_radius,
                minor_radius,
                start,
                end,
                ..
            },
        ) => {
            if *major_radius <= 0.0 || *minor_radius <= 0.0 {
                return false;
            }
            let rel = displacement(*point, *center);
            let normal = major_direction.cross(*minor_direction);
            let norm = normal.norm();
            if norm == 0.0 {
                return false;
            }
            if (rel.dot(normal) / norm).abs() > tolerance {
                return false;
            }
            let along_major = rel.dot(*major_direction) / *major_radius;
            let along_minor = rel.dot(*minor_direction) / *minor_radius;
            let radial = ((along_major * along_major + along_minor * along_minor).sqrt() - 1.0)
                .abs()
                * *major_radius;
            if radial > tolerance {
                return false;
            }
            // Speed at angle θ is hypot(major sin θ, minor cos θ). The slack
            // at each end is the linear tolerance divided by that speed.
            let speed =
                |theta: f64| (*major_radius * theta.sin()).hypot(*minor_radius * theta.cos());
            let angle = along_minor.atan2(along_major);
            angle_within(
                angle,
                *start,
                *end,
                tolerance / speed(*start),
                tolerance / speed(*end),
            )
        }
        (
            CurveShape::Point(point),
            CurveShape::Nurbs {
                start_point,
                end_point,
            },
        ) => {
            // The reader does not evaluate a spline curve; only a point at a
            // stored end pole agrees.
            displacement(*point, *start_point).norm() <= tolerance
                || displacement(*point, *end_point).norm() <= tolerance
        }
        _ => false,
    }
}

/// Project every spatial sketch into the neutral design.
pub(in crate::design_v11) fn project(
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
    let members = MemberIndex::new(spatial, features);
    let tolerance = ir.tolerances.linear.get();
    let mut counts = NativeCounts::default();
    for record in &spatial.records {
        project_record(ctx, ir, record, &members, nodes, tolerance, &mut counts)?;
    }
    if !spatial.unread_members.is_empty() || counts.unemitted != 0 || counts.disagreeing_roles != 0
    {
        let kinds = spatial
            .unread_members
            .iter()
            .map(|(kind, count)| format!("{kind}: {count}"))
            .collect::<Vec<_>>()
            .join(", ");
        losses.push(InventorLossCode::SketchSpatialMemberNative.note(format!(
            "Retained spatial sketch members natively: records whose kind is not read or did not parse exactly ({kinds}); {} member(s) resolved to no transferable curve; {} role(s) not transferred, their point resolving to no transferred entity or disagreeing with its curve.",
            counts.unemitted, counts.disagreeing_roles
        )));
    }
    if counts.relations != 0 {
        losses.push(InventorLossCode::SketchSpatialConstraintNative.note(format!(
            "Retained {} spatial sketch constraint(s) natively: their operands resolved to no transferred entity, or their stored geometry disagrees with the transferred curves.",
            counts.relations
        )));
    }
    if counts.unevaluated_curves != 0 {
        losses.push(
            InventorLossCode::SketchSpatialConstraintCurveUnevaluated.note(format!(
                "Retained {} spatial sketch point-on-curve relation(s) natively: the curve is a spline the reader does not evaluate, and the point agrees with neither stored end pole within the linear tolerance.",
                counts.unevaluated_curves
            )),
        );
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

/// Project one spatial sketch record with its members, roles, and relations.
fn project_record(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    record: &Record,
    members: &MemberIndex<'_>,
    nodes: Nodes<'_>,
    tolerance: f64,
    counts: &mut NativeCounts,
) -> Result<(), CodecError> {
    let token = record.identity.segment_token.as_str();
    let ordinal = record.identity.record_ordinal;
    let Ok(owner) = crate::feature::history_feature_id(&record.identity) else {
        counts.unemitted += 1;
        return Ok(());
    };
    let Some(node) = nodes.nodes.iter().find(|node| node.id == owner) else {
        counts.unemitted += 1;
        return Ok(());
    };
    let Some(id) =
        SpatialSketchId::mint(format!("inventor:design:spatial-sketch#{token}-{ordinal}")).ok()
    else {
        counts.unemitted += 1;
        return Ok(());
    };
    if !ir.design.features.iter().any(|feature| feature.id == owner) {
        counts.unemitted += 1;
        return Ok(());
    }
    ctx.charge_entities(1, "project Inventor v11 spatial sketch")?;
    let mut transferred = transfer_members(ctx, record, members, &id, tolerance, counts)?;
    resolve_roles(&mut transferred, tolerance, counts);
    emit_relations(
        ctx,
        &mut ir.design.spatial_sketch_constraints,
        &transferred,
        tolerance,
        counts,
    )?;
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
    if let Some(target) = ir
        .design
        .features
        .iter_mut()
        .find(|feature| feature.id == owner)
    {
        target.definition.operation = FeatureOperation::SpatialSketch(id);
    }
    ir.design
        .spatial_sketch_entities
        .extend(transferred.entities);
    Ok(())
}

/// Transfer the members a spatial sketch lists into entities, collecting the
/// roles and relations still to resolve.
fn transfer_members<'r, 'm>(
    ctx: &DecodeContext<'_>,
    record: &'r Record,
    members: &'m MemberIndex<'m>,
    sketch: &SpatialSketchId,
    tolerance: f64,
    counts: &mut NativeCounts,
) -> Result<TransferredSketch<'r, 'm>, CodecError> {
    let token = record.identity.segment_token.as_str();
    let mut transferred = TransferredSketch {
        token,
        sketch: sketch.clone(),
        entities: Vec::new(),
        entity_ids: HashMap::new(),
        curves: HashMap::new(),
        pending_roles: Vec::new(),
        pending_constraints: Vec::new(),
    };
    for reference in record.entities.references() {
        let Some(member_ordinal) = reference.record_ordinal() else {
            counts.unemitted += 1;
            continue;
        };
        let key = (token.to_owned(), member_ordinal);
        if let Some(property) = members.properties.get(&key) {
            match &property.kind {
                PmDcFeaturePropertyKind::WorkPoint { .. } => {
                    emit_point(ctx, property, &key, &mut transferred, counts)?;
                }
                PmDcFeaturePropertyKind::WorkAxis { .. } => {
                    emit_line(ctx, property, &key, &mut transferred, counts)?;
                }
                _ => counts.unemitted += 1,
            }
            continue;
        }
        if let Some(arc) = members.arcs.get(&key) {
            emit_arc(ctx, arc, &key, &mut transferred, counts)?;
            continue;
        }
        if let Some(spline) = members.splines.get(&key) {
            emit_spline(
                ctx,
                spline,
                members,
                &key,
                &mut transferred,
                tolerance,
                counts,
            )?;
            continue;
        }
        if let Some(route) = members.routes.get(&key) {
            emit_route(
                ctx,
                route,
                members,
                &key,
                &mut transferred,
                tolerance,
                counts,
            )?;
            continue;
        }
        if let Some(ellipse_arc) = members.ellipse_arcs.get(&key) {
            emit_ellipse_arc(
                ctx,
                ellipse_arc,
                members,
                &key,
                &mut transferred,
                tolerance,
                counts,
            )?;
            continue;
        }
        if members.copied_curves.contains_key(&key) {
            // A copied curve stores no geometry of its own.
            counts.unemitted += 1;
            continue;
        }
        if let Some(constraint) = members.constraints.get(&key) {
            transferred.pending_constraints.push(constraint);
        } else {
            counts.unemitted += 1;
        }
    }
    Ok(transferred)
}

/// Transfer a work-point member as a free point entity.
fn emit_point(
    ctx: &DecodeContext<'_>,
    property: &PmDcFeatureProperty,
    key: &(String, u32),
    transferred: &mut TransferredSketch<'_, '_>,
    counts: &mut NativeCounts,
) -> Result<(), CodecError> {
    let PmDcFeaturePropertyKind::WorkPoint { origin, .. } = &property.kind else {
        counts.unemitted += 1;
        return Ok(());
    };
    let point = Point3::new(
        origin[0].get() * CM_TO_MM,
        origin[1].get() * CM_TO_MM,
        origin[2].get() * CM_TO_MM,
    );
    let (Some(point), Some(entity_id)) = (
        FinitePoint3::new(point),
        mint_entity_id(transferred.token, key.1),
    ) else {
        counts.unemitted += 1;
        return Ok(());
    };
    ctx.charge_entities(1, "project Inventor v11 spatial sketch entity")?;
    transferred
        .entity_ids
        .insert(key.clone(), entity_id.clone());
    transferred
        .curves
        .insert(key.clone(), CurveShape::Point(point.get()));
    transferred.entities.push(SketchEntity {
        id: entity_id,
        sketch: transferred.sketch.clone(),
        definition: EntityDefinition::Free(SpatialCurve::Point(point)),
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
        native_ref: native_record_id(property.id()),
    });
    Ok(())
}

/// Transfer a work-axis member as a bounded line entity, collecting the roles
/// of its two point references.
fn emit_line(
    ctx: &DecodeContext<'_>,
    property: &PmDcFeatureProperty,
    key: &(String, u32),
    transferred: &mut TransferredSketch<'_, '_>,
    counts: &mut NativeCounts,
) -> Result<(), CodecError> {
    let PmDcFeaturePropertyKind::WorkAxis {
        origin,
        span,
        references,
        ..
    } = &property.kind
    else {
        counts.unemitted += 1;
        return Ok(());
    };
    let origin = Point3::new(
        origin[0].get() * CM_TO_MM,
        origin[1].get() * CM_TO_MM,
        origin[2].get() * CM_TO_MM,
    );
    let span = Vector3::new(span[0].get(), span[1].get(), span[2].get());
    let length = span.norm() * CM_TO_MM;
    let direction = FiniteVector3::new(span).and_then(UnitVector3::normalized_nonzero);
    let (Some(origin), Some(direction), Some(range), Some(entity_id)) = (
        FinitePoint3::new(origin),
        direction,
        IncreasingParameterInterval::new([0.0, length]),
        mint_entity_id(transferred.token, key.1),
    ) else {
        counts.unemitted += 1;
        return Ok(());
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
            transferred.pending_roles.push(PendingRole {
                point: (transferred.token.to_owned(), point),
                of: entity_id.clone(),
                role,
            });
        }
    }
    transferred
        .entity_ids
        .insert(key.clone(), entity_id.clone());
    transferred.curves.insert(
        key.clone(),
        CurveShape::Line {
            origin: origin.get(),
            direction: Vector3::from(direction),
            length,
        },
    );
    transferred.entities.push(SketchEntity {
        id: entity_id,
        sketch: transferred.sketch.clone(),
        definition: EntityDefinition::Free(SpatialCurve::Bounded(BoundedCurve {
            carrier: InlineCurve::Line(LineCurve::new(origin, direction)),
            range: Some(range),
        })),
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
        native_ref: native_record_id(property.id()),
    });
    Ok(())
}

/// Transfer an arc member as a bounded circle entity, collecting the roles of
/// its end points and center point.
fn emit_arc(
    ctx: &DecodeContext<'_>,
    arc: &LocatedArc,
    key: &(String, u32),
    transferred: &mut TransferredSketch<'_, '_>,
    counts: &mut NativeCounts,
) -> Result<(), CodecError> {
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
    let (Ok(carrier), Some(range), Some(entity_id)) =
        (carrier, range, mint_entity_id(transferred.token, key.1))
    else {
        counts.unemitted += 1;
        return Ok(());
    };
    let start_point = point_at(&carrier, arc.start.get());
    let end_point = point_at(&carrier, arc.end.get());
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
            transferred.pending_roles.push(PendingRole {
                point: (transferred.token.to_owned(), point),
                of: entity_id.clone(),
                role,
            });
        }
    }
    if let Some(center_ordinal) = arc.center_point.record_ordinal() {
        transferred.pending_roles.push(PendingRole {
            point: (transferred.token.to_owned(), center_ordinal),
            of: entity_id.clone(),
            role: DefiningRole::Center,
        });
    }
    transferred
        .entity_ids
        .insert(key.clone(), entity_id.clone());
    transferred.curves.insert(
        key.clone(),
        CurveShape::Arc {
            center,
            normal,
            reference: direction,
            radius,
            start: arc.start.get(),
            end: arc.end.get(),
            start_point,
            end_point,
        },
    );
    transferred.entities.push(SketchEntity {
        id: entity_id,
        sketch: transferred.sketch.clone(),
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
    Ok(())
}

/// The position of a listed work point in millimetres, where the point record
/// is read with the work geometry of the same segment.
fn work_point_position(members: &MemberIndex<'_>, token: &str, ordinal: u32) -> Option<Point3> {
    let property = members.properties.get(&(token.to_owned(), ordinal))?;
    let PmDcFeaturePropertyKind::WorkPoint { origin, .. } = &property.kind else {
        return None;
    };
    Some(Point3::new(
        origin[0].get() * CM_TO_MM,
        origin[1].get() * CM_TO_MM,
        origin[2].get() * CM_TO_MM,
    ))
}

/// Transfer a spline member as a bounded polynomial NURBS entity, only where
/// the stored block is a clamped curve whose end poles agree with the listed
/// end points, and collecting the roles of its two end points.
fn emit_spline(
    ctx: &DecodeContext<'_>,
    spline: &LocatedSpline,
    members: &MemberIndex<'_>,
    key: &(String, u32),
    transferred: &mut TransferredSketch<'_, '_>,
    tolerance: f64,
    counts: &mut NativeCounts,
) -> Result<(), CodecError> {
    let curve = &spline.curve;
    let pole_count = curve.poles.len();
    let knot_count = curve.knots.len();
    let settled = match (
        usize::try_from(curve.degree),
        usize::try_from(curve.knot_value),
        usize::try_from(curve.pole_value),
    ) {
        (Ok(degree), Ok(knot_value), Ok(pole_value)) => {
            curve.form == 0
                && degree > 0
                && pole_count >= 2
                && knot_count == pole_count + degree + 1
                && knot_value == knot_count
                && pole_value == pole_count
                && curve.weight_value == 0
                && curve.weights.is_empty()
                && curve.values == [1, 1]
                && curve.knots[0] == curve.knots[degree]
                && curve.knots[knot_count - 1] == curve.knots[pole_count]
                && curve.interval[0] == curve.knots[degree]
                && curve.interval[1] == curve.knots[pole_count]
        }
        _ => false,
    };
    if !settled {
        counts.unemitted += 1;
        return Ok(());
    }
    let references = spline.points.references();
    let position = |index: usize| {
        references
            .get(index)
            .and_then(|reference| reference.record_ordinal())
            .and_then(|ordinal| work_point_position(members, transferred.token, ordinal))
    };
    let (Some(start_point), Some(end_point)) = (position(0), position(1)) else {
        counts.unemitted += 1;
        return Ok(());
    };
    let pole = |index: usize| {
        let pole = curve.poles[index];
        Point3::new(
            pole[0].get() * CM_TO_MM,
            pole[1].get() * CM_TO_MM,
            pole[2].get() * CM_TO_MM,
        )
    };
    let first_pole = pole(0);
    let last_pole = pole(pole_count - 1);
    if displacement(start_point, first_pole).norm() > tolerance
        || displacement(end_point, last_pole).norm() > tolerance
    {
        counts.unemitted += 1;
        return Ok(());
    }
    let knots = curve
        .knots
        .iter()
        .map(|knot| knot.get())
        .collect::<Vec<_>>();
    let Some(poles) = curve
        .poles
        .iter()
        .map(|pole| {
            FinitePoint3::new(Point3::new(
                pole[0].get() * CM_TO_MM,
                pole[1].get() * CM_TO_MM,
                pole[2].get() * CM_TO_MM,
            ))
        })
        .collect::<Option<Vec<_>>>()
    else {
        counts.unemitted += 1;
        return Ok(());
    };
    let (Ok(carrier), Some(range), Some(entity_id)) = (
        NurbsCurve::new(
            curve.degree,
            knots,
            NurbsPoles3::Polynomial { points: poles },
            false,
        ),
        IncreasingParameterInterval::new([curve.interval[0].get(), curve.interval[1].get()]),
        mint_entity_id(transferred.token, key.1),
    ) else {
        counts.unemitted += 1;
        return Ok(());
    };
    ctx.charge_entities(1, "project Inventor v11 spatial sketch entity")?;
    for (index, role) in [DefiningRole::Start, DefiningRole::End]
        .into_iter()
        .enumerate()
    {
        if let Some(point) = references
            .get(index)
            .and_then(|reference| reference.record_ordinal())
        {
            transferred.pending_roles.push(PendingRole {
                point: (transferred.token.to_owned(), point),
                of: entity_id.clone(),
                role,
            });
        }
    }
    transferred
        .entity_ids
        .insert(key.clone(), entity_id.clone());
    transferred.curves.insert(
        key.clone(),
        CurveShape::Nurbs {
            start_point: first_pole,
            end_point: last_pole,
        },
    );
    transferred.entities.push(SketchEntity {
        id: entity_id,
        sketch: transferred.sketch.clone(),
        definition: EntityDefinition::Free(SpatialCurve::Bounded(BoundedCurve {
            carrier: InlineCurve::Nurbs(carrier),
            range: Some(range),
        })),
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
        native_ref: native_record_id(spline.id()),
    });
    Ok(())
}

/// Transfer a route line member as a bounded line entity, only where its
/// three listed points agree with the stored origin and span, and collecting
/// the roles of its two end points.
fn emit_route(
    ctx: &DecodeContext<'_>,
    route: &LocatedRoute,
    members: &MemberIndex<'_>,
    key: &(String, u32),
    transferred: &mut TransferredSketch<'_, '_>,
    tolerance: f64,
    counts: &mut NativeCounts,
) -> Result<(), CodecError> {
    let references = route.points.references();
    if references.len() != 3 {
        counts.unemitted += 1;
        return Ok(());
    }
    let position = |index: usize| {
        references[index]
            .record_ordinal()
            .and_then(|ordinal| work_point_position(members, transferred.token, ordinal))
    };
    let (Some(start_point), Some(end_point), Some(middle_point)) =
        (position(0), position(1), position(2))
    else {
        counts.unemitted += 1;
        return Ok(());
    };
    let origin = Point3::new(
        route.origin[0].get() * CM_TO_MM,
        route.origin[1].get() * CM_TO_MM,
        route.origin[2].get() * CM_TO_MM,
    );
    let span = Vector3::new(
        route.span[0].get() * CM_TO_MM,
        route.span[1].get() * CM_TO_MM,
        route.span[2].get() * CM_TO_MM,
    );
    let stored_end = Point3::new(origin.x + span.x, origin.y + span.y, origin.z + span.z);
    let stored_middle = Point3::new(
        origin.x + span.x / 2.0,
        origin.y + span.y / 2.0,
        origin.z + span.z / 2.0,
    );
    if displacement(start_point, origin).norm() > tolerance
        || displacement(end_point, stored_end).norm() > tolerance
        || displacement(middle_point, stored_middle).norm() > tolerance
    {
        counts.unemitted += 1;
        return Ok(());
    }
    let length = span.norm();
    let direction = FiniteVector3::new(span).and_then(UnitVector3::normalized_nonzero);
    let (Some(origin), Some(direction), Some(range), Some(entity_id)) = (
        FinitePoint3::new(origin),
        direction,
        IncreasingParameterInterval::new([0.0, length]),
        mint_entity_id(transferred.token, key.1),
    ) else {
        counts.unemitted += 1;
        return Ok(());
    };
    ctx.charge_entities(1, "project Inventor v11 spatial sketch entity")?;
    for (index, role) in [DefiningRole::Start, DefiningRole::End]
        .into_iter()
        .enumerate()
    {
        if let Some(point) = references
            .get(index)
            .and_then(|reference| reference.record_ordinal())
        {
            transferred.pending_roles.push(PendingRole {
                point: (transferred.token.to_owned(), point),
                of: entity_id.clone(),
                role,
            });
        }
    }
    transferred
        .entity_ids
        .insert(key.clone(), entity_id.clone());
    transferred.curves.insert(
        key.clone(),
        CurveShape::Line {
            origin: origin.get(),
            direction: Vector3::from(direction),
            length,
        },
    );
    transferred.entities.push(SketchEntity {
        id: entity_id,
        sketch: transferred.sketch.clone(),
        definition: EntityDefinition::Free(SpatialCurve::Bounded(BoundedCurve {
            carrier: InlineCurve::Line(LineCurve::new(origin, direction)),
            range: Some(range),
        })),
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
        native_ref: native_record_id(route.id()),
    });
    Ok(())
}

/// Transfer an ellipse arc member as a bounded ellipse entity, only where the
/// listed end points agree with the stored frame, radii, and angles, and
/// collecting the roles of its two end points.
fn emit_ellipse_arc(
    ctx: &DecodeContext<'_>,
    arc: &LocatedEllipseArc,
    members: &MemberIndex<'_>,
    key: &(String, u32),
    transferred: &mut TransferredSketch<'_, '_>,
    tolerance: f64,
    counts: &mut NativeCounts,
) -> Result<(), CodecError> {
    let references = arc.points.references();
    let position = |index: usize| {
        references
            .get(index)
            .and_then(|reference| reference.record_ordinal())
            .and_then(|ordinal| work_point_position(members, transferred.token, ordinal))
    };
    let (Some(start_point), Some(end_point)) = (position(0), position(1)) else {
        counts.unemitted += 1;
        return Ok(());
    };
    let center = Point3::new(
        arc.center[0].get() * CM_TO_MM,
        arc.center[1].get() * CM_TO_MM,
        arc.center[2].get() * CM_TO_MM,
    );
    let major_direction = Vector3::new(
        arc.major_direction[0].get(),
        arc.major_direction[1].get(),
        arc.major_direction[2].get(),
    );
    let minor_direction = Vector3::new(
        arc.minor_direction[0].get(),
        arc.minor_direction[1].get(),
        arc.minor_direction[2].get(),
    );
    let major_radius = arc.major_radius.get() * CM_TO_MM;
    let minor_radius = arc.minor_radius.get() * CM_TO_MM;
    let start = arc.start.get();
    let end = arc.end.get();
    let at = |angle: f64| {
        let (cos, sin) = (angle.cos(), angle.sin());
        Point3::new(
            center.x
                + major_radius * cos * major_direction.x
                + minor_radius * sin * minor_direction.x,
            center.y
                + major_radius * cos * major_direction.y
                + minor_radius * sin * minor_direction.y,
            center.z
                + major_radius * cos * major_direction.z
                + minor_radius * sin * minor_direction.z,
        )
    };
    let stored_start = at(start);
    let stored_end = at(end);
    if displacement(start_point, stored_start).norm() > tolerance
        || displacement(end_point, stored_end).norm() > tolerance
    {
        counts.unemitted += 1;
        return Ok(());
    }
    let axis = major_direction.cross(minor_direction);
    let (Ok(carrier), Some(range), Some(entity_id)) = (
        EllipseCurve::try_new(center, axis, major_direction, major_radius, minor_radius),
        IncreasingParameterInterval::new([start, end]),
        mint_entity_id(transferred.token, key.1),
    ) else {
        counts.unemitted += 1;
        return Ok(());
    };
    ctx.charge_entities(1, "project Inventor v11 spatial sketch entity")?;
    for (index, role) in [DefiningRole::Start, DefiningRole::End]
        .into_iter()
        .enumerate()
    {
        if let Some(point) = references
            .get(index)
            .and_then(|reference| reference.record_ordinal())
        {
            transferred.pending_roles.push(PendingRole {
                point: (transferred.token.to_owned(), point),
                of: entity_id.clone(),
                role,
            });
        }
    }
    transferred
        .entity_ids
        .insert(key.clone(), entity_id.clone());
    transferred.curves.insert(
        key.clone(),
        CurveShape::Ellipse {
            center,
            major_direction,
            minor_direction,
            major_radius,
            minor_radius,
            start,
            end,
            start_point: stored_start,
            end_point: stored_end,
        },
    );
    transferred.entities.push(SketchEntity {
        id: entity_id,
        sketch: transferred.sketch.clone(),
        definition: EntityDefinition::Free(SpatialCurve::Bounded(BoundedCurve {
            carrier: InlineCurve::Ellipse(carrier),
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
    Ok(())
}

/// Land the collected roles on the point entities, only where the point is a
/// transferred entity of the sketch and its position agrees with the curve.
fn resolve_roles(
    transferred: &mut TransferredSketch<'_, '_>,
    tolerance: f64,
    counts: &mut NativeCounts,
) {
    let keys_by_id = transferred
        .entity_ids
        .iter()
        .map(|(key, id)| (id.clone(), key.clone()))
        .collect::<HashMap<_, _>>();
    for pending in std::mem::take(&mut transferred.pending_roles) {
        let Some(point_id) = transferred.entity_ids.get(&pending.point) else {
            counts.disagreeing_roles += 1;
            continue;
        };
        let agrees = match (
            keys_by_id
                .get(&pending.of)
                .and_then(|key| transferred.curves.get(key)),
            transferred.curves.get(&pending.point),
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
            (
                Some(CurveShape::Nurbs { start_point, .. }),
                Some(CurveShape::Point(point)),
                DefiningRole::Start,
            ) => displacement(*point, *start_point).norm() <= tolerance,
            (
                Some(CurveShape::Nurbs { end_point, .. }),
                Some(CurveShape::Point(point)),
                DefiningRole::End,
            ) => displacement(*point, *end_point).norm() <= tolerance,
            (
                Some(CurveShape::Ellipse { start_point, .. }),
                Some(CurveShape::Point(point)),
                DefiningRole::Start,
            ) => displacement(*point, *start_point).norm() <= tolerance,
            (
                Some(CurveShape::Ellipse { end_point, .. }),
                Some(CurveShape::Point(point)),
                DefiningRole::End,
            ) => displacement(*point, *end_point).norm() <= tolerance,
            _ => false,
        };
        if !agrees {
            counts.disagreeing_roles += 1;
            continue;
        }
        let Some(entity) = transferred
            .entities
            .iter_mut()
            .find(|entity| entity.id == *point_id)
        else {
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
}

/// Emit the collected plain relations into the constraint arena, each only
/// where its operands resolve to transferred entities and, for a point on a
/// curve, the transferred geometry agrees within the linear tolerance.
fn emit_relations(
    ctx: &DecodeContext<'_>,
    arena: &mut Vec<SketchConstraint<Spatial>>,
    transferred: &TransferredSketch<'_, '_>,
    tolerance: f64,
    counts: &mut NativeCounts,
) -> Result<(), CodecError> {
    for constraint in &transferred.pending_constraints {
        let member_ordinal = constraint.identity.record_ordinal;
        let Some(constraint_id) = mint_constraint_id(transferred.token, member_ordinal) else {
            counts.relations += 1;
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
                .and_then(|ordinal| {
                    transferred
                        .entity_ids
                        .get(&(transferred.token.to_owned(), ordinal))
                })
                .map(|id| Operand::<Spatial>::Entity(id.clone()))
        };
        let relation = match constraint.kind {
            ConstraintKind::PointOnCurve => {
                let (Some(Operand::Entity(point)), Some(Operand::Entity(curve))) =
                    (operand(0), operand(1))
                else {
                    counts.relations += 1;
                    continue;
                };
                let point_key = operands
                    .first()
                    .copied()
                    .flatten()
                    .map(|ordinal| (transferred.token.to_owned(), ordinal));
                let curve_key = operands
                    .get(1)
                    .copied()
                    .flatten()
                    .map(|ordinal| (transferred.token.to_owned(), ordinal));
                let shapes = (
                    point_key.and_then(|key| transferred.curves.get(&key)),
                    curve_key.and_then(|key| transferred.curves.get(&key)),
                );
                let agrees = match shapes {
                    (Some(point), Some(curve)) => point_on_curve_agrees(point, curve, tolerance),
                    _ => false,
                };
                if !agrees {
                    if matches!(
                        shapes,
                        (Some(CurveShape::Point(_)), Some(CurveShape::Nurbs { .. }))
                    ) {
                        // The reader does not evaluate a spline curve; only a
                        // point at a stored end pole agrees.
                        counts.unevaluated_curves += 1;
                    } else {
                        counts.relations += 1;
                    }
                    continue;
                }
                SketchRelation::Coincident {
                    a: Operand::Entity(point),
                    b: Operand::Entity(curve),
                }
            }
            ConstraintKind::Fixed => {
                let Some(Operand::Entity(entity)) = operand(0) else {
                    counts.relations += 1;
                    continue;
                };
                if operands.len() != 1 {
                    counts.relations += 1;
                    continue;
                }
                SketchRelation::Fixed {
                    of: Operand::Entity(entity),
                }
            }
        };
        ctx.charge_entities(1, "project Inventor v11 spatial sketch constraint")?;
        arena.push(SketchConstraint {
            id: constraint_id,
            sketch: transferred.sketch.clone(),
            relation,
            name: None,
            active: None,
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
            native_ref: native_record_id(constraint.id()),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
