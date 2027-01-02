// SPDX-License-Identifier: Apache-2.0
//! `SolveSpace` `.slvs` parametric group, parameter, sketch, feature-history,
//! and verified constraint lowering into neutral `cadmpeg-ir` design records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{Construction, FrameValue};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{
    ContainerId, FeatureId, ParameterId, SketchConstraintId, SketchEntityId, SketchId,
    SpatialSketchEntityId, SpatialSketchId,
};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::sketch::{
    BoundedCurve, EntityDefinition, Operand, PlanarCurve, Sketch, SketchConstraint, SketchEntity,
    SketchPlane, SketchRelation, SketchSolve, SpatialCurve, SpatialSketch,
};
use cadmpeg_ir::design::ops::swept::{Extrude, Revolve};
use cadmpeg_ir::design::options::{NativeOption, SolidOutput};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    Angle, FinitePoint2, FinitePoint3, FiniteReal, IncreasingParameterInterval, Length,
    PositiveLength, UnitVector3,
};
use cadmpeg_ir::CadIr;

use crate::loss::SlvsLossCode;
use crate::parser::{
    EntityRecord, ParsedSlvs, CONSTRAINT_PT_PT_DISTANCE, ENTITY_ARC, ENTITY_CIRCLE,
    ENTITY_LINE_SEGMENT, ENTITY_WORKPLANE, GROUP_EXTRUDE, GROUP_LATHE, GROUP_LINKED, GROUP_ROTATE,
    GROUP_SKETCH_3D, GROUP_SKETCH_IN_PLANE, GROUP_TRANSLATE,
};

const MIN_NORMAL_NORM: f64 = 1.0e-12;
const MIN_CURVE_EXTENT: f64 = 1.0e-12;
const ARC_RADIUS_REL_TOL: f64 = 1.0e-3;
const MIN_ARC_SWEEP_RAD: f64 = 1.0e-12;

/// Summary returned to `decode.rs` after lowering parametric design records.
#[derive(Debug, Default)]
pub(crate) struct DesignLoweringSummary {
    pub(crate) lowered_params: usize,
    pub(crate) lowered_sketches: usize,
    pub(crate) lowered_spatial_sketches: usize,
    pub(crate) lowered_sketch_entities: usize,
    pub(crate) lowered_features: usize,
    pub(crate) lowered_constraints: usize,
    pub(crate) pending_design_items: usize,
    pub(crate) pending_constraints: usize,
    pub(crate) transferred_any: bool,
    pub(crate) unlowered_curve_entities: usize,
}

#[derive(Debug, Clone)]
struct FrameBasis {
    origin: [f64; 3],
    x_axis: [f64; 3],
    y_axis: [f64; 3],
    z_axis: [f64; 3],
}

impl FrameBasis {
    fn project_2d(&self, pt: [f64; 3]) -> [f64; 2] {
        let d = [
            pt[0] - self.origin[0],
            pt[1] - self.origin[1],
            pt[2] - self.origin[2],
        ];
        [dot3(d, self.x_axis), dot3(d, self.y_axis)]
    }

    fn to_frame_value(&self) -> Option<FrameValue> {
        Some(FrameValue {
            origin: FinitePoint3::new(Point3::new(self.origin[0], self.origin[1], self.origin[2]))?,
            x_axis: UnitVector3::normalized(Vector3::new(
                self.x_axis[0],
                self.x_axis[1],
                self.x_axis[2],
            ))?,
            y_axis: UnitVector3::normalized(Vector3::new(
                self.y_axis[0],
                self.y_axis[1],
                self.y_axis[2],
            ))?,
            z_axis: UnitVector3::normalized(Vector3::new(
                self.z_axis[0],
                self.z_axis[1],
                self.z_axis[2],
            ))?,
        })
    }
}

/// Lowers verified `SolveSpace` groups, parameters, sketch entities, feature
/// operations, and verified constraints into `CadIr.design`, emitting honest
/// pending losses for unsupported or unresolved records.
pub(crate) fn lower_design(
    parsed: &ParsedSlvs,
    root_def: &ProductDefinitionId,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<DesignLoweringSummary, CodecError> {
    let mut summary = DesignLoweringSummary::default();
    if parsed.groups.is_empty()
        && parsed.params.is_empty()
        && parsed.requests.is_empty()
        && parsed.constraints.is_empty()
    {
        return Ok(summary);
    }

    // 1. Lower Param records into DesignParameter records.
    for (idx, param) in parsed.params.iter().enumerate() {
        let Some(handle) = param.handle else {
            summary.pending_design_items = bump(summary.pending_design_items, "design counter")?;
            continue;
        };
        let pid = ParameterId::mint(format!("slvs:design:parameter#p{handle:08x}_{idx}"))
            .map_err(|e| CodecError::Malformed(format!("invalid parameter id: {e}")))?;
        let name = NonBlankString::new(format!("p{handle:08x}"));
        let (definition, value) = match param.value.and_then(FiniteReal::new) {
            Some(finite) => {
                let expr = Expression::Source {
                    dialect: ExpressionDialect::Native(cadmpeg_core::nonblank_const!("slvs")),
                    tokens: vec![ExpressionToken::Text(finite.get().to_string())],
                    unplaced: Vec::new(),
                };
                (
                    ParameterDefinition::Expression(expr),
                    Some(ParameterValue::Number(finite)),
                )
            }
            None => (ParameterDefinition::Unset, None),
        };
        ir.design.parameters.push(DesignParameter {
            position: u32::try_from(idx).ok(),
            name,
            value,
            ..DesignParameter::new(pid, root_def.clone(), definition)
        });
        summary.lowered_params = bump(summary.lowered_params, "param counter")?;
        summary.transferred_any = true;
    }

    // 2. Lower Groups in order into Features / Sketches / SpatialSketches.
    let mut members: Vec<Member> = Vec::new();
    let mut group_to_sketch: BTreeMap<u32, SketchId> = BTreeMap::new();
    let mut wp_to_sketch: BTreeMap<u32, (SketchId, FrameBasis)> = BTreeMap::new();
    let mut group_to_spatial: BTreeMap<u32, SpatialSketchId> = BTreeMap::new();
    let mut pending_reasons: Vec<String> = Vec::new();
    let mut unsupported_groups: usize = 0;

    for (g_idx, group) in parsed.groups.iter().enumerate() {
        let Some(gt) = group.group_type else {
            summary.pending_design_items = bump(summary.pending_design_items, "design counter")?;
            unsupported_groups = bump(unsupported_groups, "unsupported group counter")?;
            continue;
        };
        let handle = group
            .handle
            .unwrap_or_else(|| u32::try_from(g_idx).unwrap_or(0));
        let feat_id = FeatureId::mint(format!("slvs:design:feature#g{handle:08x}_{g_idx}"))
            .map_err(|e| CodecError::Malformed(format!("invalid feature id: {e}")))?;
        let suppressed = group.suppress.map(Dimension::Literal);

        match gt {
            GROUP_LINKED => {
                // Linked groups are already lowered as external Asset records.
            }
            GROUP_SKETCH_3D => {
                let s_id = SpatialSketchId::mint(format!(
                    "slvs:design:spatial-sketch#g{handle:08x}_{g_idx}"
                ))
                .map_err(|e| CodecError::Malformed(format!("invalid spatial sketch id: {e}")))?;
                ir.design.spatial_sketches.push(SpatialSketch::new(
                    s_id.clone(),
                    feat_id.clone(),
                    SketchSolve::new(EvaluationStatus::Current),
                ));
                ir.design.features.push(Feature {
                    name: group.name.clone(),
                    suppressed,
                    ..Feature::new(
                        feat_id.clone(),
                        FeatureDefinition::new(FeatureOperation::SpatialSketch(s_id.clone())),
                    )
                });
                members.push(Member::Feature(feat_id));
                group_to_spatial.insert(handle, s_id);
                summary.lowered_spatial_sketches =
                    bump(summary.lowered_spatial_sketches, "spatial sketch counter")?;
                summary.lowered_features = bump(summary.lowered_features, "feature counter")?;
                summary.transferred_any = true;
            }
            GROUP_SKETCH_IN_PLANE => {
                let s_id = SketchId::mint(format!("slvs:design:sketch#g{handle:08x}_{g_idx}"))
                    .map_err(|e| CodecError::Malformed(format!("invalid sketch id: {e}")))?;
                let frame_opt = group
                    .active_workplane
                    .and_then(|wp| resolve_workplane_frame(parsed, wp));
                let frame_value = frame_opt.as_ref().and_then(FrameBasis::to_frame_value);
                let Some(resolved) = frame_value else {
                    summary.pending_design_items =
                        bump(summary.pending_design_items, "design counter")?;
                    if pending_reasons.len() < 4 {
                        pending_reasons
                            .push(format!("sketch group {handle:08x} workplane unresolved"));
                    }
                    continue;
                };
                let plane = SketchPlane::Placed(Box::new(Construction {
                    resolved: Some(resolved),
                    ..Construction::default()
                }));
                ir.design.sketches.push(Sketch::new(
                    s_id.clone(),
                    feat_id.clone(),
                    plane,
                    SketchSolve::new(EvaluationStatus::Current),
                ));
                ir.design.features.push(Feature {
                    name: group.name.clone(),
                    suppressed,
                    ..Feature::new(
                        feat_id.clone(),
                        FeatureDefinition::new(FeatureOperation::Sketch(s_id.clone())),
                    )
                });
                members.push(Member::Feature(feat_id));
                group_to_sketch.insert(handle, s_id.clone());
                if let (Some(wp), Some(frame)) = (group.active_workplane, frame_opt) {
                    wp_to_sketch.insert(wp, (s_id, frame));
                }
                summary.lowered_sketches = bump(summary.lowered_sketches, "sketch counter")?;
                summary.lowered_features = bump(summary.lowered_features, "feature counter")?;
                summary.transferred_any = true;
            }
            GROUP_EXTRUDE => {
                if let Some(sketch_id) = group.op_a.and_then(|op| group_to_sketch.get(&op)) {
                    let profile = pick_sketch(sketch_id.clone())?;
                    let op = Extrude::new(profile, SolidOutput::new());
                    ir.design.features.push(Feature {
                        name: group.name.clone(),
                        suppressed,
                        ..Feature::new(
                            feat_id.clone(),
                            FeatureDefinition::new(FeatureOperation::Extrude(Box::new(op))),
                        )
                    });
                    members.push(Member::Feature(feat_id));
                    summary.lowered_features = bump(summary.lowered_features, "feature counter")?;
                    summary.transferred_any = true;
                    // Depth/boolean subtype semantics remain open in SL-5395.
                    summary.pending_design_items =
                        bump(summary.pending_design_items, "design counter")?;
                    if pending_reasons.len() < 4 {
                        pending_reasons.push(format!(
                            "extrude group {handle:08x} lowered without unverified depth/boolean fields"
                        ));
                    }
                } else {
                    summary.pending_design_items =
                        bump(summary.pending_design_items, "design counter")?;
                    unsupported_groups = bump(unsupported_groups, "unsupported group counter")?;
                    if pending_reasons.len() < 4 {
                        pending_reasons
                            .push(format!("extrude group {handle:08x} opA sketch unresolved"));
                    }
                }
            }
            GROUP_LATHE => {
                if let Some(sketch_id) = group.op_a.and_then(|op| group_to_sketch.get(&op)) {
                    let profile = pick_sketch(sketch_id.clone())?;
                    let op = Revolve::new(profile, SolidOutput::new());
                    ir.design.features.push(Feature {
                        name: group.name.clone(),
                        suppressed,
                        ..Feature::new(
                            feat_id.clone(),
                            FeatureDefinition::new(FeatureOperation::Revolve(Box::new(op))),
                        )
                    });
                    members.push(Member::Feature(feat_id));
                    summary.lowered_features = bump(summary.lowered_features, "feature counter")?;
                    summary.transferred_any = true;
                    // Axis/angle fields remain open in SL-5395.
                    summary.pending_design_items =
                        bump(summary.pending_design_items, "design counter")?;
                    if pending_reasons.len() < 4 {
                        pending_reasons.push(format!(
                            "lathe group {handle:08x} lowered without unverified axis/angle fields"
                        ));
                    }
                } else {
                    summary.pending_design_items =
                        bump(summary.pending_design_items, "design counter")?;
                    unsupported_groups = bump(unsupported_groups, "unsupported group counter")?;
                    if pending_reasons.len() < 4 {
                        pending_reasons
                            .push(format!("lathe group {handle:08x} opA sketch unresolved"));
                    }
                }
            }
            GROUP_ROTATE | GROUP_TRANSLATE => {
                // docs/formats/slvs.md documents 5200=rotate, 5201=translate,
                // without step count/spacing/axis field schemas yet.
                summary.pending_design_items =
                    bump(summary.pending_design_items, "design counter")?;
                unsupported_groups = bump(unsupported_groups, "unsupported group counter")?;
                if pending_reasons.len() < 4 {
                    pending_reasons.push(format!(
                        "step/repeat group {handle:08x} (type {gt}) lowering pending"
                    ));
                }
            }
            other => {
                summary.pending_design_items =
                    bump(summary.pending_design_items, "design counter")?;
                unsupported_groups = bump(unsupported_groups, "unsupported group counter")?;
                if pending_reasons.len() < 4 {
                    pending_reasons.push(format!("unsupported Group.type={other}"));
                }
            }
        }
    }

    // 3. Lower Entity records belonging to resolved planar or spatial sketches.
    let mut lowered_planar_entities: BTreeMap<(SketchId, u32), SketchEntityId> = BTreeMap::new();

    for (e_idx, ent) in parsed.entities.iter().enumerate() {
        let Some(handle) = ent.handle else {
            continue;
        };
        let Some(et) = ent.entity_type else {
            continue;
        };

        // Try planar sketch ownership via workplane first.
        let planar_owner = ent.workplane.and_then(|wp| wp_to_sketch.get(&wp).cloned());

        if let Some((sketch_id, frame)) = planar_owner {
            if let Some(curve) = build_planar_curve(parsed, ent, &frame) {
                let id = SketchEntityId::mint(format!(
                    "slvs:design:sketch-entity#e{handle:08x}_{e_idx}"
                ))
                .map_err(|e| CodecError::Malformed(format!("invalid sketch entity id: {e}")))?;
                ir.design.sketch_entities.push(SketchEntity {
                    construction: Some(ent.construction),
                    ..SketchEntity::new(
                        id.clone(),
                        sketch_id.clone(),
                        EntityDefinition::Free(curve),
                    )
                });
                lowered_planar_entities.insert((sketch_id, handle), id);
                summary.lowered_sketch_entities =
                    bump(summary.lowered_sketch_entities, "sketch entity counter")?;
                summary.transferred_any = true;
                continue;
            }
        }

        // Try spatial sketch ownership via Entity.group.v.
        if let Some(spatial_id) = ent.group.and_then(|gh| group_to_spatial.get(&gh).cloned()) {
            if let Some(curve) = build_spatial_curve(parsed, ent) {
                let id = SpatialSketchEntityId::mint(format!(
                    "slvs:design:spatial-sketch-entity#e{handle:08x}_{e_idx}"
                ))
                .map_err(|e| {
                    CodecError::Malformed(format!("invalid spatial sketch entity id: {e}"))
                })?;
                ir.design.spatial_sketch_entities.push(SketchEntity {
                    construction: Some(ent.construction),
                    ..SketchEntity::new(id, spatial_id, EntityDefinition::Free(curve))
                });
                summary.lowered_sketch_entities =
                    bump(summary.lowered_sketch_entities, "sketch entity counter")?;
                summary.transferred_any = true;
                continue;
            }
        }

        if !ent.construction && matches!(et, ENTITY_LINE_SEGMENT | ENTITY_CIRCLE | ENTITY_ARC) {
            summary.unlowered_curve_entities =
                bump(summary.unlowered_curve_entities, "unlowered curve counter")?;
        }
    }

    // 4. Lower verified Constraint records (Constraint.type=30 PT_PT_DISTANCE).
    let mut pending_constraint_reasons: Vec<String> = Vec::new();
    for (c_idx, con) in parsed.constraints.iter().enumerate() {
        let Some(ct) = con.constraint_type else {
            summary.pending_constraints =
                bump(summary.pending_constraints, "pending constraint counter")?;
            continue;
        };
        if ct != CONSTRAINT_PT_PT_DISTANCE {
            summary.pending_constraints =
                bump(summary.pending_constraints, "pending constraint counter")?;
            if pending_constraint_reasons.len() < 4 {
                pending_constraint_reasons.push(format!("unverified Constraint.type={ct}"));
            }
            continue;
        }
        let sketch_id = con
            .group
            .and_then(|gh| group_to_sketch.get(&gh).cloned())
            .or_else(|| {
                con.workplane
                    .and_then(|wp| wp_to_sketch.get(&wp).map(|(id, _)| id.clone()))
            });
        let (Some(sk_id), Some(pa_h), Some(pb_h), Some(val)) =
            (sketch_id, con.pt_a, con.pt_b, con.val_a)
        else {
            summary.pending_constraints =
                bump(summary.pending_constraints, "pending constraint counter")?;
            if pending_constraint_reasons.len() < 4 {
                pending_constraint_reasons
                    .push("type 30 constraint missing sketch/endpoints/value".to_owned());
            }
            continue;
        };
        let (Some(ea), Some(eb), Some(dist)) = (
            lowered_planar_entities.get(&(sk_id.clone(), pa_h)).cloned(),
            lowered_planar_entities.get(&(sk_id.clone(), pb_h)).cloned(),
            Length::new(val),
        ) else {
            summary.pending_constraints =
                bump(summary.pending_constraints, "pending constraint counter")?;
            if pending_constraint_reasons.len() < 4 {
                pending_constraint_reasons.push(format!(
                    "type 30 constraint could not resolve endpoints ({pa_h:08x}, {pb_h:08x})"
                ));
            }
            continue;
        };
        let cid = SketchConstraintId::mint(format!(
            "slvs:design:sketch-constraint#c{:08x}_{c_idx}",
            con.handle.unwrap_or(0)
        ))
        .map_err(|e| CodecError::Malformed(format!("invalid constraint id: {e}")))?;
        let mut source_settings = BTreeMap::new();
        if con.reference == Some(true) {
            if let Some(key) = CodecName::new(&cadmpeg_ir::codec_id!("slvs"), "reference") {
                source_settings.insert(key, NativeOption::Bool(Dimension::Literal(true)));
            }
        }
        ir.design.sketch_constraints.push(SketchConstraint {
            source_settings,
            ..SketchConstraint::new(
                cid,
                sk_id,
                SketchRelation::Distance {
                    a: Operand::Entity(ea),
                    b: Operand::Entity(eb),
                    along: None,
                    doubled: None,
                    sides: None,
                    value: Dimension::Literal(dist),
                },
            )
        });
        summary.lowered_constraints = bump(summary.lowered_constraints, "constraint counter")?;
        summary.transferred_any = true;
    }

    // 5. Attach DesignScope + Timeline Container when features were lowered.
    if !members.is_empty() {
        let timeline_id = ContainerId::mint("slvs:design:container#timeline")
            .map_err(|e| CodecError::Malformed(format!("invalid container id: {e}")))?;
        ir.design.containers.push(Container::Ordered {
            id: timeline_id.clone(),
            name: None,
            kind: OrderedKind::Timeline,
            members: members.clone(),
            folders: Vec::new(),
            rollback: Some(Rollback::End),
            placement: None,
        });
        let members_for_pos = members;
        ir.design.scopes.push(DesignScope {
            roots: vec![timeline_id.clone()],
            current: vec![CurrentState::new(
                cadmpeg_ir::design::refs::Position::after_members(&timeline_id, &members_for_pos),
                EvaluationStatus::Current,
            )],
            ..DesignScope::new(root_def.clone())
        });
    }

    // 6. Emit honest pending losses only for unlowered/unverified records.
    if !parsed.requests.is_empty() {
        summary.pending_design_items = bump(summary.pending_design_items, "design counter")?;
        if pending_reasons.len() < 4 {
            pending_reasons.push(format!(
                "{} Request record(s) use unverified Request.type semantics",
                parsed.requests.len()
            ));
        }
    }
    if summary.pending_design_items > 0 || unsupported_groups > 0 {
        let detail = if pending_reasons.is_empty() {
            String::new()
        } else {
            format!(" ({})", pending_reasons.join("; "))
        };
        losses.push(SlvsLossCode::DesignPending.note(format!(
            "{} design-history item(s) pending full lowering{detail}",
            summary.pending_design_items
        )));
    }
    if summary.pending_constraints > 0 {
        let detail = if pending_constraint_reasons.is_empty() {
            String::new()
        } else {
            format!(" ({})", pending_constraint_reasons.join("; "))
        };
        losses.push(SlvsLossCode::ConstraintsPending.note(format!(
            "{} constraint record(s) could not be lowered{detail}",
            summary.pending_constraints
        )));
    }

    Ok(summary)
}

fn bump(value: usize, label: &str) -> Result<usize, CodecError> {
    value
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed(format!("{label} overflow")))
}

fn pick_sketch<O: MemberOrder>(sketch: SketchId) -> Result<Selection<O>, CodecError> {
    let members = Members::new(vec![Picked::new(PickTarget::Sketch(sketch))])
        .map_err(|_| CodecError::Malformed("duplicate sketch pick".to_owned()))?;
    Ok(Selection::new(Anchor::Input, Picks::Named(members)))
}

fn resolve_workplane_frame(parsed: &ParsedSlvs, wp_handle: u32) -> Option<FrameBasis> {
    let idx = *parsed.entity_index.get(&wp_handle)?;
    let wp = parsed.entities.get(idx)?;
    if wp.entity_type != Some(ENTITY_WORKPLANE) {
        return None;
    }
    let origin = lookup_point(parsed, wp.point_refs[0])?;
    let (x_axis, y_axis, z_axis) = lookup_normal_axes(parsed, wp.normal_ref)?;
    Some(FrameBasis {
        origin,
        x_axis,
        y_axis,
        z_axis,
    })
}

fn lookup_point(parsed: &ParsedSlvs, handle: Option<u32>) -> Option<[f64; 3]> {
    let idx = *parsed.entity_index.get(&handle?)?;
    let ent = parsed.entities.get(idx)?;
    let x = ent.act_point[0].unwrap_or(0.0);
    let y = ent.act_point[1].unwrap_or(0.0);
    let z = ent.act_point[2].unwrap_or(0.0);
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

fn lookup_normal_axes(
    parsed: &ParsedSlvs,
    handle: Option<u32>,
) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    let idx = *parsed.entity_index.get(&handle?)?;
    let ent = parsed.entities.get(idx)?;
    let qw = ent.act_normal[0].unwrap_or(0.0);
    let qx = ent.act_normal[1].unwrap_or(0.0);
    let qy = ent.act_normal[2].unwrap_or(0.0);
    let qz = ent.act_normal[3].unwrap_or(0.0);
    let norm = (qw * qw + qx * qx + qy * qy + qz * qz).sqrt();
    if !norm.is_finite() || norm <= MIN_NORMAL_NORM {
        return None;
    }
    let q = (qw / norm, qx / norm, qy / norm, qz / norm);
    let x_axis = quat_rotate(q, [1.0, 0.0, 0.0]);
    let y_axis = quat_rotate(q, [0.0, 1.0, 0.0]);
    let z_axis = quat_rotate(q, [0.0, 0.0, 1.0]);
    Some((x_axis, y_axis, z_axis))
}

fn lookup_distance(parsed: &ParsedSlvs, handle: Option<u32>) -> Option<f64> {
    let idx = *parsed.entity_index.get(&handle?)?;
    let ent = parsed.entities.get(idx)?;
    let dist = ent.act_distance?;
    (dist.is_finite() && dist > 0.0).then_some(dist)
}

fn quat_rotate(q: (f64, f64, f64, f64), v: [f64; 3]) -> [f64; 3] {
    let (qw, qx, qy, qz) = q;
    let tx = 2.0 * (qy * v[2] - qz * v[1]);
    let ty = 2.0 * (qz * v[0] - qx * v[2]);
    let tz = 2.0 * (qx * v[1] - qy * v[0]);
    [
        v[0] + qw * tx + (qy * tz - qz * ty),
        v[1] + qw * ty + (qz * tx - qx * tz),
        v[2] + qw * tz + (qx * ty - qy * tx),
    ]
}

fn build_planar_curve(
    parsed: &ParsedSlvs,
    ent: &EntityRecord,
    frame: &FrameBasis,
) -> Option<PlanarCurve> {
    match ent.entity_type? {
        2_000..=2_999 => {
            let p = frame.project_2d(lookup_point(parsed, ent.handle)?);
            Some(PlanarCurve::Point(FinitePoint2::new(Point2::new(
                p[0], p[1],
            ))?))
        }
        ENTITY_LINE_SEGMENT => {
            let p0 = frame.project_2d(lookup_point(parsed, ent.point_refs[0])?);
            let p1 = frame.project_2d(lookup_point(parsed, ent.point_refs[1])?);
            let len = ((p1[0] - p0[0]).powi(2) + (p1[1] - p0[1]).powi(2)).sqrt();
            if !len.is_finite() || len <= MIN_CURVE_EXTENT {
                return None;
            }
            Some(PlanarCurve::Line {
                start: FinitePoint2::new(Point2::new(p0[0], p0[1]))?,
                end: FinitePoint2::new(Point2::new(p1[0], p1[1]))?,
            })
        }
        ENTITY_CIRCLE => {
            let c = frame.project_2d(lookup_point(parsed, ent.point_refs[0])?);
            let r = lookup_distance(parsed, ent.distance_ref)?;
            Some(PlanarCurve::Circle {
                center: FinitePoint2::new(Point2::new(c[0], c[1]))?,
                radius: PositiveLength::new(r)?,
            })
        }
        ENTITY_ARC => {
            let c = frame.project_2d(lookup_point(parsed, ent.point_refs[0])?);
            let s = frame.project_2d(lookup_point(parsed, ent.point_refs[1])?);
            let e = frame.project_2d(lookup_point(parsed, ent.point_refs[2])?);
            let ds = [s[0] - c[0], s[1] - c[1]];
            let de = [e[0] - c[0], e[1] - c[1]];
            let r_s = (ds[0] * ds[0] + ds[1] * ds[1]).sqrt();
            let r_e = (de[0] * de[0] + de[1] * de[1]).sqrt();
            if !r_s.is_finite()
                || r_s <= MIN_CURVE_EXTENT
                || !r_e.is_finite()
                || r_e <= MIN_CURVE_EXTENT
                || (r_s - r_e).abs() > ARC_RADIUS_REL_TOL * r_s.max(1.0)
            {
                return None;
            }
            let a0 = ds[1].atan2(ds[0]);
            let mut a1 = de[1].atan2(de[0]);
            while a1 - a0 <= MIN_ARC_SWEEP_RAD {
                a1 += TAU;
            }
            Some(PlanarCurve::Arc {
                center: FinitePoint2::new(Point2::new(c[0], c[1]))?,
                radius: PositiveLength::new(r_s)?,
                start: Angle::new(a0)?,
                end: Angle::new(a1)?,
            })
        }
        _ => None,
    }
}

fn build_spatial_curve(parsed: &ParsedSlvs, ent: &EntityRecord) -> Option<SpatialCurve> {
    match ent.entity_type? {
        2_000..=2_999 => {
            let p = lookup_point(parsed, ent.handle)?;
            Some(SpatialCurve::Point(FinitePoint3::new(Point3::new(
                p[0], p[1], p[2],
            ))?))
        }
        ENTITY_LINE_SEGMENT => {
            let p0 = lookup_point(parsed, ent.point_refs[0])?;
            let p1 = lookup_point(parsed, ent.point_refs[1])?;
            let seg = BoundedCurve::segment(
                FinitePoint3::new(Point3::new(p0[0], p0[1], p0[2]))?,
                FinitePoint3::new(Point3::new(p1[0], p1[1], p1[2]))?,
            )?;
            Some(SpatialCurve::Bounded(seg))
        }
        ENTITY_CIRCLE => {
            let c = lookup_point(parsed, ent.point_refs[0])?;
            let (u_axis, _, z_axis) = lookup_normal_axes(parsed, ent.normal_ref)?;
            let radius = lookup_distance(parsed, ent.distance_ref)?;
            let circle = CircleCurve::try_new(
                Point3::new(c[0], c[1], c[2]),
                Vector3::new(z_axis[0], z_axis[1], z_axis[2]),
                Vector3::new(u_axis[0], u_axis[1], u_axis[2]),
                radius,
            )
            .ok()?;
            Some(SpatialCurve::Bounded(BoundedCurve {
                range: Some(IncreasingParameterInterval::TURN),
                ..BoundedCurve::new(InlineCurve::Circle(circle))
            }))
        }
        ENTITY_ARC => {
            let c = lookup_point(parsed, ent.point_refs[0])?;
            let s = lookup_point(parsed, ent.point_refs[1])?;
            let e = lookup_point(parsed, ent.point_refs[2])?;
            let (_, _, z_axis) = lookup_normal_axes(parsed, ent.normal_ref)?;
            let rs = [s[0] - c[0], s[1] - c[1], s[2] - c[2]];
            let re = [e[0] - c[0], e[1] - c[1], e[2] - c[2]];
            let r_s = norm3(rs);
            let r_e = norm3(re);
            if r_s <= MIN_CURVE_EXTENT
                || r_e <= MIN_CURVE_EXTENT
                || (r_s - r_e).abs() > ARC_RADIUS_REL_TOL * r_s.max(1.0)
            {
                return None;
            }
            let axis = Vector3::new(z_axis[0], z_axis[1], z_axis[2]);
            let u_axis = Vector3::new(rs[0] / r_s, rs[1] / r_s, rs[2] / r_s);
            let v_axis = axis.cross(u_axis);
            let re_v = Vector3::new(re[0], re[1], re[2]);
            let mut sweep = re_v.dot(v_axis).atan2(re_v.dot(u_axis));
            if sweep <= MIN_ARC_SWEEP_RAD {
                sweep += TAU;
            }
            let circle =
                CircleCurve::try_new(Point3::new(c[0], c[1], c[2]), axis, u_axis, r_s).ok()?;
            Some(SpatialCurve::Bounded(BoundedCurve {
                range: IncreasingParameterInterval::new([0.0, sweep]),
                ..BoundedCurve::new(InlineCurve::Circle(circle))
            }))
        }
        _ => None,
    }
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm3(v: [f64; 3]) -> f64 {
    dot3(v, v).sqrt()
}
