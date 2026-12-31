// SPDX-License-Identifier: Apache-2.0
//! Spatial sketch statements from the members read with the sketch.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{SpatialSketchConstraintId, SpatialSketchEntityId, SpatialSketchId};
use cadmpeg_ir::design::ops::sketch::{
    BoundedCurve, DefiningRole, EntityDefinition, EntityRole, Operand, PlanarCurve,
    SketchConstraint, SketchEntity, SketchRelation, SketchSolve, Spatial, SpatialCurve,
    SpatialSketch,
};
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{Angle, FinitePoint2, FinitePoint3, PositiveLength, UnitVector2};
use cadmpeg_ir::CadIr;

use crate::feature::node::Nodes;
use crate::feature::{PmDcFeatureProperty, PmDcFeaturePropertyKind};
use crate::loss::InventorLossCode;
use crate::pmdc::PmDcReference;
use crate::sketch::spatial::{
    ConstraintKind, Inventory, LocatedArc, LocatedConstraint, LocatedCopiedCurve,
    LocatedEllipseArc, LocatedRoute, LocatedSpline, Record,
};
use crate::units::{point_mm, MM_PER_CM};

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
        reference: Vector3,
        radius: f64,
        start: f64,
        end: f64,
        start_point: Point3,
        end_point: Point3,
    },
    Nurbs {
        curve: Box<NurbsCurve>,
        start_point: Point3,
        end_point: Point3,
    },
    Ellipse {
        center: Point3,
        major_direction: Vector3,
        minor_direction: Vector3,
        major_radius: f64,
        minor_radius: f64,
        start: f64,
        end: f64,
        start_point: Point3,
        end_point: Point3,
    },
}

fn displacement(a: Point3, b: Point3) -> Vector3 {
    Vector3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

struct PendingRole {
    point: (String, u32),
    of: SpatialSketchEntityId,
    role: DefiningRole,
}

struct MemberIndex<'m> {
    properties: HashMap<(&'m str, u32), Option<&'m PmDcFeatureProperty>>,
    arcs: HashMap<(&'m str, u32), Option<&'m LocatedArc>>,
    constraints: HashMap<(&'m str, u32), Option<&'m LocatedConstraint>>,
    splines: HashMap<(&'m str, u32), Option<&'m LocatedSpline>>,
    routes: HashMap<(&'m str, u32), Option<&'m LocatedRoute>>,
    ellipse_arcs: HashMap<(&'m str, u32), Option<&'m LocatedEllipseArc>>,
    copied_curves: HashMap<(&'m str, u32), Option<&'m LocatedCopiedCurve>>,
}

impl<'m> MemberIndex<'m> {
    fn new(spatial: &'m Inventory, features: &'m crate::feature::FeatureInventory) -> Self {
        use crate::record_identity::record_index;
        Self {
            properties: record_index(&features.properties),
            arcs: record_index(&spatial.arcs),
            constraints: record_index(&spatial.constraints),
            splines: record_index(&spatial.splines),
            routes: record_index(&spatial.routes),
            ellipse_arcs: record_index(&spatial.ellipse_arcs),
            copied_curves: record_index(&spatial.copied_curves),
        }
    }
}

struct TransferredSketch<'r, 'm> {
    token: &'r str,
    sketch: SpatialSketchId,
    entities: Vec<SketchEntity<Spatial>>,
    entity_ids: HashMap<(String, u32), SpatialSketchEntityId>,
    curves: HashMap<(String, u32), CurveShape>,
    pending_roles: Vec<PendingRole>,
    pending_constraints: Vec<&'m LocatedConstraint>,
}

impl TransferredSketch<'_, '_> {
    fn queue_end_roles(&mut self, of: &SpatialSketchEntityId, points: &[PmDcReference]) {
        for (reference, role) in points.iter().zip([DefiningRole::Start, DefiningRole::End]) {
            if let Some(point) = reference.record_ordinal() {
                self.pending_roles.push(PendingRole {
                    point: (self.token.to_owned(), point),
                    of: of.clone(),
                    role,
                });
            }
        }
    }

    fn push_member(
        &mut self,
        key: &(String, u32),
        id: SpatialSketchEntityId,
        shape: CurveShape,
        geometry: SpatialCurve,
        native_ref: Option<Identity>,
    ) {
        self.entity_ids.insert(key.clone(), id.clone());
        self.curves.insert(key.clone(), shape);
        self.entities.push(SketchEntity {
            native_ref,
            ..SketchEntity::new(id, self.sketch.clone(), EntityDefinition::Free(geometry))
        });
    }
}

#[derive(Default)]
struct NativeCounts {
    unemitted: usize,
    disagreeing_roles: usize,
    relations: usize,
    unevaluated_curves: usize,
}

impl NativeCounts {
    fn add_unemitted(&mut self) -> Result<(), CodecError> {
        bump_count(&mut self.unemitted, "unemitted member")
    }

    fn add_disagreeing_role(&mut self) -> Result<(), CodecError> {
        bump_count(&mut self.disagreeing_roles, "disagreeing role")
    }

    fn add_relation(&mut self) -> Result<(), CodecError> {
        bump_count(&mut self.relations, "native relation")
    }

    fn add_unevaluated_curve(&mut self) -> Result<(), CodecError> {
        bump_count(&mut self.unevaluated_curves, "unevaluated curve relation")
    }
}

fn bump_count(count: &mut usize, what: &str) -> Result<(), CodecError> {
    *count = count.checked_add(1).ok_or_else(|| {
        CodecError::malformed(format!("Inventor spatial sketch {what} count overflow"))
    })?;
    Ok(())
}

fn mint_entity_id(token: &str, ordinal: u32) -> Option<SpatialSketchEntityId> {
    SpatialSketchEntityId::mint(format!(
        "inventor:design:spatial-sketch-entity#{token}-{ordinal}"
    ))
    .ok()
}

fn mint_constraint_id(token: &str, ordinal: u32) -> Option<SpatialSketchConstraintId> {
    SpatialSketchConstraintId::mint(format!(
        "inventor:design:spatial-sketch-constraint#{token}-{ordinal}"
    ))
    .ok()
}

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

/// Whether the point at `relative` from the center of a conic of the plane of
/// `axes` lies on `conic`, the curve in the coordinates of those axes.
fn conic_passes_through(
    conic: &PlanarCurve,
    relative: Vector3,
    axes: [Vector3; 2],
    tolerance: f64,
) -> bool {
    let [first, second] = axes;
    let normal = first.cross(second);
    let norm = normal.norm();
    norm != 0.0
        && (relative.dot(normal) / norm).abs() <= tolerance
        && conic.passes_through(
            Point2::new(relative.dot(first), relative.dot(second)),
            tolerance,
        )
}

fn point_on_curve_agrees(
    ctx: &DecodeContext<'_>,
    point: &CurveShape,
    curve: &CurveShape,
    tolerance: f64,
) -> Result<bool, CodecError> {
    let agrees = match (point, curve) {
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
            let arc = PositiveLength::new(*radius)
                .zip(FinitePoint2::new(Point2::new(0.0, 0.0)))
                .zip(Angle::new(*start).zip(Angle::new(*end)))
                .map(|((radius, center), (start, end))| PlanarCurve::Arc {
                    center,
                    radius,
                    start,
                    end,
                });
            let axes = [*reference, normal.cross(*reference)];
            arc.is_some_and(|arc| {
                conic_passes_through(&arc, displacement(*point, *center), axes, tolerance)
            })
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
            let ellipse = PositiveLength::new(*major_radius)
                .zip(PositiveLength::new(*minor_radius))
                .zip(FinitePoint2::new(Point2::new(0.0, 0.0)))
                .zip(UnitVector2::new([1.0, 0.0]))
                .zip(Angle::new(*start).zip(Angle::new(*end)))
                .map(
                    |((((first, second), center), major), (start, end))| PlanarCurve::Ellipse {
                        center,
                        major,
                        radii: [first, second],
                        range: Some([start, end]),
                    },
                );
            let axes = [*major_direction, *minor_direction];
            ellipse.is_some_and(|ellipse| {
                conic_passes_through(&ellipse, displacement(*point, *center), axes, tolerance)
            })
        }
        (
            CurveShape::Point(point),
            CurveShape::Nurbs {
                curve,
                start_point,
                end_point,
            },
        ) => {
            if displacement(*point, *start_point).norm() <= tolerance
                || displacement(*point, *end_point).norm() <= tolerance
            {
                true
            } else {
                let Some(domain) = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(curve)
                else {
                    return Ok(false);
                };
                let seed = domain.lower().midpoint(domain.upper());
                cadmpeg_ir::eval::nurbs_curve_witness_near_point(
                    ctx, curve, *point, tolerance, seed,
                )?
                .is_some()
            }
        }
        _ => false,
    };
    Ok(agrees)
}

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
    losses.extend(InventorLossCode::SketchSpatialConstraintNative.counted(counts.relations, |count| format!("Retained {count} spatial sketch constraint(s) natively: their operands resolved to no transferred entity, or their stored geometry disagrees with the transferred curves.")));
    losses.extend(InventorLossCode::SketchSpatialConstraintCurveUnevaluated.counted(counts.unevaluated_curves, |count| format!("Retained {count} spatial sketch point-on-curve relation(s) natively: the curve is a spline the reader does not evaluate, and the point agrees with neither stored end pole within the linear tolerance.")));
    ir.design.spatial_sketches.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design
        .spatial_sketch_entities
        .sort_by(|a, b| a.id.cmp(&b.id));
    ir.design
        .spatial_sketch_constraints
        .sort_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}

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
    let Ok(owner) = crate::record_identity::history_feature_id(&record.identity) else {
        counts.add_unemitted()?;
        return Ok(());
    };
    let Some(node) = nodes.nodes.iter().find(|node| node.id == owner) else {
        counts.add_unemitted()?;
        return Ok(());
    };
    let Some(id) =
        SpatialSketchId::mint(format!("inventor:design:spatial-sketch#{token}-{ordinal}")).ok()
    else {
        counts.add_unemitted()?;
        return Ok(());
    };
    if !ir.design.features.iter().any(|feature| feature.id == owner) {
        counts.add_unemitted()?;
        return Ok(());
    }
    ctx.charge_entities(1, "project Inventor v11 spatial sketch")?;
    let mut transferred = transfer_members(ctx, record, members, &id, tolerance, counts)?;
    resolve_roles(&mut transferred, tolerance, counts)?;
    emit_relations(
        ctx,
        &mut ir.design.spatial_sketch_constraints,
        &mut transferred,
        tolerance,
        counts,
    )?;
    ir.design.spatial_sketches.push(SpatialSketch {
        name: node.name.clone(),
        native_ref: native_record_id(record.id()),
        ..SpatialSketch::new(
            id.clone(),
            owner.clone(),
            SketchSolve::new(EvaluationStatus::Current),
        )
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
            counts.add_unemitted()?;
            continue;
        };
        let lookup = (token, member_ordinal);
        let key = (token.to_owned(), member_ordinal);
        if let Some(entry) = members.properties.get(&lookup) {
            match entry {
                Some(property) => match &property.kind {
                    PmDcFeaturePropertyKind::WorkPoint { .. } => {
                        emit_point(ctx, property, &key, &mut transferred, counts)?;
                    }
                    PmDcFeaturePropertyKind::WorkAxis { .. } => {
                        emit_line(ctx, property, &key, &mut transferred, counts)?;
                    }
                    _ => counts.add_unemitted()?,
                },
                None => counts.add_unemitted()?,
            }
            continue;
        }
        if let Some(entry) = members.arcs.get(&lookup) {
            match entry {
                Some(arc) => emit_arc(ctx, arc, &key, &mut transferred, counts)?,
                None => counts.add_unemitted()?,
            }
            continue;
        }
        if let Some(entry) = members.splines.get(&lookup) {
            match entry {
                Some(spline) => emit_spline(
                    ctx,
                    spline,
                    members,
                    &key,
                    &mut transferred,
                    tolerance,
                    counts,
                )?,
                None => counts.add_unemitted()?,
            }
            continue;
        }
        if let Some(entry) = members.routes.get(&lookup) {
            match entry {
                Some(route) => emit_route(
                    ctx,
                    route,
                    members,
                    &key,
                    &mut transferred,
                    tolerance,
                    counts,
                )?,
                None => counts.add_unemitted()?,
            }
            continue;
        }
        if let Some(entry) = members.ellipse_arcs.get(&lookup) {
            match entry {
                Some(ellipse_arc) => emit_ellipse_arc(
                    ctx,
                    ellipse_arc,
                    members,
                    &key,
                    &mut transferred,
                    tolerance,
                    counts,
                )?,
                None => counts.add_unemitted()?,
            }
            continue;
        }
        if members.copied_curves.contains_key(&lookup) {
            counts.add_unemitted()?;
            continue;
        }
        if let Some(Some(constraint)) = members.constraints.get(&lookup) {
            transferred.pending_constraints.push(constraint);
        } else {
            counts.add_unemitted()?;
        }
    }
    Ok(transferred)
}

fn emit_point(
    ctx: &DecodeContext<'_>,
    property: &PmDcFeatureProperty,
    key: &(String, u32),
    transferred: &mut TransferredSketch<'_, '_>,
    counts: &mut NativeCounts,
) -> Result<(), CodecError> {
    let PmDcFeaturePropertyKind::WorkPoint { origin, .. } = &property.kind else {
        counts.add_unemitted()?;
        return Ok(());
    };
    let point = point_mm(origin);
    let (Some(point), Some(entity_id)) = (
        FinitePoint3::new(point),
        mint_entity_id(transferred.token, key.1),
    ) else {
        counts.add_unemitted()?;
        return Ok(());
    };
    ctx.charge_entities(1, "project Inventor v11 spatial sketch entity")?;
    transferred.push_member(
        key,
        entity_id,
        CurveShape::Point(point.get()),
        SpatialCurve::Point(point),
        native_record_id(property.id()),
    );
    Ok(())
}

fn emit_bounded_line(
    ctx: &DecodeContext<'_>,
    segment: (Point3, Vector3),
    references: &[PmDcReference],
    record_id: String,
    key: &(String, u32),
    transferred: &mut TransferredSketch<'_, '_>,
    counts: &mut NativeCounts,
) -> Result<(), CodecError> {
    let (origin, span_mm) = segment;
    let length = span_mm.norm();
    let line = FinitePoint3::new(origin).and_then(|origin| BoundedCurve::along(origin, span_mm));
    let (Some(line), Some(entity_id)) = (line, mint_entity_id(transferred.token, key.1)) else {
        counts.add_unemitted()?;
        return Ok(());
    };
    ctx.charge_entities(1, "project Inventor v11 spatial sketch entity")?;
    transferred.queue_end_roles(&entity_id, references);
    transferred.push_member(
        key,
        entity_id,
        CurveShape::Line {
            origin,
            direction: span_mm.scale(length.recip()),
            length,
        },
        SpatialCurve::Bounded(line),
        native_record_id(record_id),
    );
    Ok(())
}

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
        counts.add_unemitted()?;
        return Ok(());
    };
    let span_mm = point_mm(span);
    emit_bounded_line(
        ctx,
        (
            point_mm(origin),
            Vector3::new(span_mm.x, span_mm.y, span_mm.z),
        ),
        references.references(),
        property.id(),
        key,
        transferred,
        counts,
    )
}

fn emit_arc(
    ctx: &DecodeContext<'_>,
    arc: &LocatedArc,
    key: &(String, u32),
    transferred: &mut TransferredSketch<'_, '_>,
    counts: &mut NativeCounts,
) -> Result<(), CodecError> {
    let center = point_mm(&arc.center);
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
    let radius = arc.radius.get() * MM_PER_CM;
    let carrier = CircleCurve::try_new(center, normal, direction, radius);
    let range = IncreasingParameterInterval::new([arc.start.get(), arc.end.get()]);
    let (Ok(carrier), Some(range), Some(entity_id)) =
        (carrier, range, mint_entity_id(transferred.token, key.1))
    else {
        counts.add_unemitted()?;
        return Ok(());
    };
    let start_point = point_at(&carrier, arc.start.get());
    let end_point = point_at(&carrier, arc.end.get());
    ctx.charge_entities(1, "project Inventor v11 spatial sketch entity")?;
    transferred.queue_end_roles(&entity_id, arc.points.references());
    if let Some(center_ordinal) = arc.center_point.record_ordinal() {
        transferred.pending_roles.push(PendingRole {
            point: (transferred.token.to_owned(), center_ordinal),
            of: entity_id.clone(),
            role: DefiningRole::Center,
        });
    }
    transferred.push_member(
        key,
        entity_id,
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
        SpatialCurve::Bounded(BoundedCurve {
            range: Some(range),
            ..BoundedCurve::new(InlineCurve::Circle(carrier))
        }),
        native_record_id(arc.id()),
    );
    Ok(())
}

fn work_point_position(members: &MemberIndex<'_>, token: &str, ordinal: u32) -> Option<Point3> {
    let property = members.properties.get(&(token, ordinal))?.as_ref()?;
    let PmDcFeaturePropertyKind::WorkPoint { origin, .. } = &property.kind else {
        return None;
    };
    Some(point_mm(origin))
}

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
    let settled = curve.form == 0
        && pole_count >= 2
        && usize::try_from(curve.knot_value) == Ok(curve.knots.len())
        && usize::try_from(curve.pole_value) == Ok(pole_count)
        && curve.values == [1, 1]
        && curve.clamped_domain() == Some(curve.interval);
    if !settled {
        counts.add_unemitted()?;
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
        counts.add_unemitted()?;
        return Ok(());
    };
    let pole = |index: usize| {
        let pole = curve.poles[index];
        point_mm(&pole)
    };
    let first_pole = pole(0);
    let Some(last_pole_index) = pole_count.checked_sub(1) else {
        counts.add_unemitted()?;
        return Ok(());
    };
    let last_pole = pole(last_pole_index);
    if displacement(start_point, first_pole).norm() > tolerance
        || displacement(end_point, last_pole).norm() > tolerance
    {
        counts.add_unemitted()?;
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
        .map(|pole| FinitePoint3::new(point_mm(pole)))
        .collect::<Option<Vec<_>>>()
    else {
        counts.add_unemitted()?;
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
        counts.add_unemitted()?;
        return Ok(());
    };
    ctx.charge_entities(1, "project Inventor v11 spatial sketch entity")?;
    transferred.queue_end_roles(&entity_id, references);
    transferred.push_member(
        key,
        entity_id,
        CurveShape::Nurbs {
            curve: Box::new(carrier.clone()),
            start_point: first_pole,
            end_point: last_pole,
        },
        SpatialCurve::Bounded(BoundedCurve {
            range: Some(range),
            ..BoundedCurve::new(InlineCurve::Nurbs(carrier))
        }),
        native_record_id(spline.id()),
    );
    Ok(())
}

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
        counts.add_unemitted()?;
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
        counts.add_unemitted()?;
        return Ok(());
    };
    let origin = point_mm(&route.origin);
    let span_pt = point_mm(&route.span);
    let span = Vector3::new(span_pt.x, span_pt.y, span_pt.z);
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
        counts.add_unemitted()?;
        return Ok(());
    }
    emit_bounded_line(
        ctx,
        (origin, span),
        references,
        route.id(),
        key,
        transferred,
        counts,
    )
}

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
        counts.add_unemitted()?;
        return Ok(());
    };
    let center = point_mm(&arc.center);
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
    let major_radius = arc.major_radius.get() * MM_PER_CM;
    let minor_radius = arc.minor_radius.get() * MM_PER_CM;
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
        counts.add_unemitted()?;
        return Ok(());
    }
    let axis = major_direction.cross(minor_direction);
    let (Ok(carrier), Some(range), Some(entity_id)) = (
        EllipseCurve::try_new(center, axis, major_direction, major_radius, minor_radius),
        IncreasingParameterInterval::new([start, end]),
        mint_entity_id(transferred.token, key.1),
    ) else {
        counts.add_unemitted()?;
        return Ok(());
    };
    ctx.charge_entities(1, "project Inventor v11 spatial sketch entity")?;
    transferred.queue_end_roles(&entity_id, references);
    transferred.push_member(
        key,
        entity_id,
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
        SpatialCurve::Bounded(BoundedCurve {
            range: Some(range),
            ..BoundedCurve::new(InlineCurve::Ellipse(carrier))
        }),
        native_record_id(arc.id()),
    );
    Ok(())
}

fn resolve_roles(
    transferred: &mut TransferredSketch<'_, '_>,
    tolerance: f64,
    counts: &mut NativeCounts,
) -> Result<(), CodecError> {
    let keys_by_id = transferred
        .entity_ids
        .iter()
        .map(|(key, id)| (id.clone(), key.clone()))
        .collect::<HashMap<_, _>>();
    for pending in std::mem::take(&mut transferred.pending_roles) {
        let Some(point_id) = transferred.entity_ids.get(&pending.point) else {
            counts.add_disagreeing_role()?;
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
            counts.add_disagreeing_role()?;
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
    Ok(())
}

fn emit_relations(
    ctx: &DecodeContext<'_>,
    arena: &mut Vec<SketchConstraint<Spatial>>,
    transferred: &mut TransferredSketch<'_, '_>,
    tolerance: f64,
    counts: &mut NativeCounts,
) -> Result<(), CodecError> {
    let pending = std::mem::take(&mut transferred.pending_constraints);
    for constraint in pending {
        let member_ordinal = constraint.identity.record_ordinal;
        let Some(constraint_id) = mint_constraint_id(transferred.token, member_ordinal) else {
            counts.add_relation()?;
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
                    counts.add_relation()?;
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
                    (Some(point), Some(curve)) => {
                        point_on_curve_agrees(ctx, point, curve, tolerance)?
                    }
                    _ => false,
                };
                if !agrees {
                    if matches!(
                        shapes,
                        (Some(CurveShape::Point(_)), Some(CurveShape::Nurbs { .. }))
                    ) {
                        counts.add_unevaluated_curve()?;
                    } else {
                        counts.add_relation()?;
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
                    counts.add_relation()?;
                    continue;
                };
                if operands.len() != 1 {
                    counts.add_relation()?;
                    continue;
                }
                SketchRelation::Fixed {
                    of: Operand::Entity(entity),
                }
            }
            ConstraintKind::CenterPoint => {
                if operands.len() != 2 {
                    counts.add_relation()?;
                    continue;
                }
                let (Some(Operand::Entity(point_id)), Some(Operand::Entity(curve_id))) =
                    (operand(0), operand(1))
                else {
                    counts.add_relation()?;
                    continue;
                };
                let point_key = operands[0].map(|ordinal| (transferred.token.to_owned(), ordinal));
                let curve_key = operands[1].map(|ordinal| (transferred.token.to_owned(), ordinal));
                let agrees = match (
                    point_key.and_then(|key| transferred.curves.get(&key)),
                    curve_key.and_then(|key| transferred.curves.get(&key)),
                ) {
                    (
                        Some(CurveShape::Point(point)),
                        Some(CurveShape::Arc { center, .. } | CurveShape::Ellipse { center, .. }),
                    ) => displacement(*point, *center).norm() <= tolerance,
                    _ => false,
                };
                if !agrees {
                    counts.add_relation()?;
                    continue;
                }
                if let Some(entity) = transferred
                    .entities
                    .iter_mut()
                    .find(|entity| entity.id == point_id)
                {
                    let role = EntityRole {
                        of: curve_id,
                        role: DefiningRole::Center,
                    };
                    if !entity.roles.contains(&role) {
                        entity.roles.push(role);
                    }
                }
                continue;
            }
        };
        ctx.charge_entities(1, "project Inventor v11 spatial sketch constraint")?;
        arena.push(SketchConstraint {
            native_ref: native_record_id(constraint.id()),
            ..SketchConstraint::new(constraint_id, transferred.sketch.clone(), relation)
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
