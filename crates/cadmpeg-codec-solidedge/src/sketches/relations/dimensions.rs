// SPDX-License-Identifier: Apache-2.0
//! Sketch dimension constraints (`CLSID_JDim`, `docs/formats/solidedge.md` §5.5).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DistanceAxis, Operand, PlanarCurve, RadialMeasure, SketchRelation,
};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::sketch_measure::{Shape, Straight, Tolerance};
use cadmpeg_ir::scalar::{Angle, Length};

use super::origin_proxy;
use super::{constraint_id, point_number_selector, MemberOutcome, PointKind, RelationCtx};
use crate::counted_span;
use crate::dimension::diameter as diameter_of;
use crate::layout::{
    sketch_dim_after_operands, sketch_dim_compact_operand, sketch_dim_header,
    sketch_dim_legacy_counts, sketch_dim_legacy_operand, sketch_dim_operand,
    sketch_dim_short_operand,
};
use crate::proxy::PROXY_CLASS;
use crate::psm::Object;
use crate::units::MM_PER_M;

const DIM_CLASS: &str = "CLSID_JDim";

/// Candidate offsets of the operand count across document releases (§5.5).
const OPERAND_BASES: [usize; 6] = [144, 140, 136, 124, 120, 104];
// resource-cap: MAX_OPERANDS = 1
const MAX_OPERANDS: usize = 4;

const KIND_LINEAR: u8 = 1;
const KIND_RADIUS: u8 = 2;
const KIND_ANGLE: u8 = 3;
const KIND_DIAMETER: u8 = 4;
const KIND_DIAMETER_ALT: u8 = 5;

const DIM_AXIS_MASK: u8 = 0x05;
const DIM_AXIS_HORIZ: u8 = 0x00;
const DIM_AXIS_ALIGNED: u8 = 0x01;
const DIM_AXIS_VERT: u8 = 0x04;
const DIM_RADIAL_DIFF_BIT: u8 = 0x80;

const EPS_DIM_MM: f64 = 1e-3;
const EPS_ANG_RAD: f64 = 1e-4;
const EPS_PARALLEL: f64 = 1e-5;

struct OperandEntry {
    entity: u32,
    selector: u32,
}

struct ParsedDim {
    kind: u8,
    orientation: u8,
    radial_flag: u8,
    operands: Vec<OperandEntry>,
    value: f64,
    driving: Option<bool>,
    reference_line: Option<u32>,
}

/// A dimension that does not read, with the operands of the last operand list
/// that parses.
struct UnreadDim {
    reason: &'static str,
    operands: Vec<u32>,
}

impl From<&'static str> for UnreadDim {
    fn from(reason: &'static str) -> Self {
        Self {
            reason,
            operands: Vec::new(),
        }
    }
}

/// The operands that the dimension `bytes` names.
pub(super) fn operand_ids(rctx: &RelationCtx<'_, '_>, class: &str, bytes: &[u8]) -> Vec<u32> {
    if class != DIM_CLASS {
        return Vec::new();
    }
    match parse_dim(rctx, bytes) {
        Ok(dim) => dim.operands.iter().map(|operand| operand.entity).collect(),
        Err(unread) => unread.operands,
    }
}

fn parse_dim(rctx: &RelationCtx<'_, '_>, bytes: &[u8]) -> Result<ParsedDim, UnreadDim> {
    let (Some(&kind), Some(&orientation), Some(&radial_flag)) = (
        bytes.get(sketch_dim_header::KIND),
        bytes.get(sketch_dim_header::ORIENTATION),
        bytes.get(sketch_dim_header::RADIAL_FLAG),
    ) else {
        return Err("unexpected record length".into());
    };
    let mut missing = None;
    let layouts = OPERAND_BASES
        .into_iter()
        .map(|base| (base, sketch_dim_operand::LEN, false))
        .chain([
            (
                sketch_dim_legacy_counts::STANDARD,
                sketch_dim_legacy_operand::LEN,
                true,
            ),
            (
                sketch_dim_legacy_counts::COMPACT,
                sketch_dim_compact_operand::LEN,
                true,
            ),
            (
                sketch_dim_legacy_counts::SHORT,
                sketch_dim_short_operand::LEN,
                true,
            ),
        ]);
    for (base, width, legacy) in layouts {
        let Some((rows, end)) = counted_span(bytes, base, width) else {
            continue;
        };
        let Some(count) = rows.len().checked_div(width) else {
            continue;
        };
        if count == 0 || count > MAX_OPERANDS {
            continue;
        }
        let Some(val_off) = end.checked_add(sketch_dim_after_operands::VALUE) else {
            continue;
        };
        let Some(value) = View::f64_le_at(bytes, val_off).filter(|v| v.is_finite()) else {
            continue;
        };
        let mut operands = Vec::with_capacity(count);
        let mut ids = Vec::with_capacity(count);
        let mut all_exist = true;
        let mut in_sketch = 0usize;
        let mut proxy_count = 0usize;
        for row in rows.chunks_exact(width) {
            let selector_at = if legacy {
                sketch_dim_legacy_operand::POINT_INDEX
            } else {
                sketch_dim_operand::SELECTOR
            };
            let selector = if width == sketch_dim_operand::LEN {
                View::u32_le_at(row, selector_at)
            } else {
                Some(0)
            };
            let (Some(entity), Some(mut selector)) =
                (View::u32_le_at(row, sketch_dim_operand::ENTITY), selector)
            else {
                all_exist = false;
                break;
            };
            let Some(obj) = (entity != 0).then(|| rctx.cluster.object(entity)).flatten() else {
                all_exist = false;
                break;
            };
            if rctx.sketch.curves.contains_key(&entity) {
                in_sketch = in_sketch
                    .checked_add(1)
                    .ok_or("sketch dimension operand count overflows")?;
            } else if rctx.types.class_name(obj.form, obj.flags) == Some(PROXY_CLASS) {
                proxy_count = proxy_count
                    .checked_add(1)
                    .ok_or("sketch dimension operand count overflows")?;
            }
            if legacy && count == 2 {
                if width != sketch_dim_operand::LEN {
                    all_exist = false;
                    break;
                }
                let named = rctx
                    .sketch
                    .curves
                    .get(&entity)
                    .and_then(|(_, curve)| point_number_selector(curve, selector));
                let Some(named) = named else {
                    all_exist = false;
                    break;
                };
                selector = named;
            }
            ids.push(entity);
            operands.push(OperandEntry { entity, selector });
        }
        if !all_exist {
            continue;
        }
        if in_sketch == count
            || (kind == KIND_LINEAR && count == 2 && in_sketch == 1 && proxy_count == 1)
        {
            return Ok(ParsedDim {
                kind,
                orientation: if legacy && kind == KIND_LINEAR {
                    let axis = if bytes
                        .get(sketch_dim_header::MEASURE)
                        .is_some_and(|flags| flags & 1 != 0)
                    {
                        orientation & DIM_AXIS_VERT
                    } else {
                        DIM_AXIS_ALIGNED
                    };
                    (orientation & DIM_RADIAL_DIFF_BIT) | axis
                } else {
                    orientation
                },
                radial_flag,
                operands,
                value,
                reference_line: if legacy {
                    end.checked_add(sketch_dim_after_operands::REFERENCE_LINE)
                        .and_then(|at| View::u32_le_at(bytes, at))
                        .filter(|id| *id != 0)
                } else {
                    None
                },
                driving: if width == sketch_dim_operand::LEN {
                    bytes
                        .get(sketch_dim_header::STATE)
                        .map(|flags| flags & 1 != 0)
                } else {
                    None
                },
            });
        }
        missing = Some(UnreadDim {
            reason: rctx.missing_operand_reason(&ids),
            operands: ids,
        });
    }
    Err(missing.unwrap_or_else(|| "unsupported record layout".into()))
}

pub(super) fn project_member(
    rctx: &mut RelationCtx<'_, '_>,
    class: &str,
    object: &Object<'_>,
) -> Result<Option<MemberOutcome>, CodecError> {
    if class != DIM_CLASS {
        return Ok(None);
    }
    let dim = match parse_dim(rctx, object.bytes) {
        Ok(dim) => dim,
        Err(unread) => return Ok(Some(MemberOutcome::Unread(unread.reason))),
    };
    let outcome = match dim.kind {
        KIND_LINEAR => project_linear(rctx, object.id, &dim)?,
        KIND_RADIUS => project_radial(rctx, object, &dim, false)?,
        KIND_DIAMETER | KIND_DIAMETER_ALT => project_radial(rctx, object, &dim, true)?,
        KIND_ANGLE => project_angle(rctx, object.id, &dim)?,
        _ => MemberOutcome::Unread("unsupported dimension kind"),
    };
    if matches!(outcome, MemberOutcome::Emitted) {
        let driving = dim.driving.unwrap_or(true);
        if let Some(constraint) = rctx.out.constraints.last_mut() {
            constraint.native_options.insert(
                cadmpeg_ir::codec_name!("solidedge:dimension-driven"),
                NativeOption::Bool(Dimension::Literal(!driving)),
            );
        }
        if dim.driving.is_none() {
            rctx.out.assumed_dimensions =
                rctx.out.assumed_dimensions.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("assumed sketch dimension count overflows")
                })?;
        }
    }
    Ok(Some(outcome))
}

fn saved_line(curve: &PlanarCurve) -> Option<Straight> {
    match Shape::of_planar(curve)? {
        Shape::Line(line) if line.length > Some(EPS_DIM_MM) => Some(line),
        _ => None,
    }
}

pub(super) struct SavedGeometry;

impl Tolerance for SavedGeometry {
    fn length(&self, _: f64) -> f64 {
        EPS_DIM_MM
    }

    fn angle(&self, _: f64) -> f64 {
        EPS_ANG_RAD
    }
}

fn project_linear(
    rctx: &mut RelationCtx<'_, '_>,
    member: u32,
    dim: &ParsedDim,
) -> Result<MemberOutcome, CodecError> {
    let v_mm = dim.value * MM_PER_M;
    if !v_mm.is_finite() || v_mm < 0.0 {
        return Ok(MemberOutcome::Unread("invalid dimension value"));
    }
    let Some(length) = Length::new(v_mm) else {
        return Ok(MemberOutcome::Unread("invalid dimension value"));
    };
    let op0 = &dim.operands[0];
    let same_line = dim.operands.len() == 1
        || (dim.operands.len() == 2 && op0.entity == dim.operands[1].entity);
    if same_line {
        let Some((_, PlanarCurve::Line { start, end })) = rctx.sketch.curves.get(&op0.entity)
        else {
            return Ok(MemberOutcome::Unread("unsupported operand type"));
        };
        let (a, b) = (start.get(), end.get());
        if ((b.u - a.u).hypot(b.v - a.v) - v_mm).abs() > EPS_DIM_MM {
            return Ok(MemberOutcome::Disagrees(
                "stored length disagrees with line length",
            ));
        }
        let (Some(p0), Some(p1)) = (
            rctx.keypoints
                .plan_canonical(rctx.sketch, op0.entity, PointKind::Start),
            rctx.keypoints
                .plan_canonical(rctx.sketch, op0.entity, PointKind::End),
        ) else {
            return Ok(MemberOutcome::Unread("unsupported operand type"));
        };
        let a_id = rctx.keypoints.realize(rctx.ctx, p0, rctx.out)?;
        let b_id = rctx.keypoints.realize(rctx.ctx, p1, rctx.out)?;
        rctx.emit(
            constraint_id(rctx.source_profile, member),
            "project Solid Edge sketch linear dimension",
            SketchRelation::Distance {
                a: Operand::Entity(a_id),
                b: Operand::Entity(b_id),
                along: Some(DistanceAxis::Aligned),
                doubled: None,
                value: Dimension::Literal(length),
            },
        )?;
        return Ok(MemberOutcome::Emitted);
    }
    if dim.operands.len() != 2 {
        return Ok(MemberOutcome::Unread("unsupported operand count"));
    }
    if dim.radial_flag != 0 || (dim.orientation & DIM_RADIAL_DIFF_BIT) != 0 {
        return Ok(MemberOutcome::Unread("radial difference between curves"));
    }
    if let Some(reference) = dim.reference_line {
        let other = if reference == op0.entity {
            &dim.operands[1]
        } else if reference == dim.operands[1].entity {
            op0
        } else {
            return Ok(MemberOutcome::Unread("reference line is not an operand"));
        };
        let Some((line_id, line)) = rctx.sketch.curves.get(&reference) else {
            return Ok(MemberOutcome::Unread("reference line is not in sketch"));
        };
        if !matches!(line, PlanarCurve::Line { .. }) {
            return Ok(MemberOutcome::Unread("reference operand is not a line"));
        }
        let Some(plan) = rctx
            .keypoints
            .plan(rctx.sketch, other.entity, other.selector)
        else {
            return Ok(MemberOutcome::Unread("unsupported keypoint selector"));
        };
        let Some(point) = rctx.keypoints.coords(&plan) else {
            return Ok(MemberOutcome::Unread("unsupported operand type"));
        };
        let Some(distance) =
            Shape::of_planar(line).and_then(|line| line.distance(Shape::point([point.0, point.1])))
        else {
            return Ok(MemberOutcome::Unread("unsupported operand type"));
        };
        if (distance - v_mm).abs() > EPS_DIM_MM {
            return Ok(MemberOutcome::Disagrees(
                "stored distance disagrees with reference line",
            ));
        }
        let line_id = line_id.clone();
        let point_id = rctx.keypoints.realize(rctx.ctx, plan, rctx.out)?;
        rctx.emit(
            constraint_id(rctx.source_profile, member),
            "project Solid Edge sketch reference-line dimension",
            SketchRelation::Distance {
                a: Operand::Entity(line_id),
                b: Operand::Entity(point_id),
                along: Some(DistanceAxis::Aligned),
                doubled: None,
                value: Dimension::Literal(length),
            },
        )?;
        return Ok(MemberOutcome::Emitted);
    }
    let op1 = &dim.operands[1];
    let has_0 = rctx.sketch.curves.contains_key(&op0.entity);
    let has_1 = rctx.sketch.curves.contains_key(&op1.entity);
    if has_0 ^ has_1 {
        let (curve_op, proxy_op, proxy_first) = if has_0 {
            (op0, op1, false)
        } else {
            (op1, op0, true)
        };
        if let Some(line) = origin_proxy::resolve_ref_plane_line(
            rctx.cluster,
            rctx.types,
            rctx.listed_index,
            rctx.sketch.user_object,
            &rctx.sketch.frame,
            proxy_op.entity,
        )
        .or_else(|| {
            origin_proxy::resolve_projected_line(
                rctx.cluster,
                rctx.types,
                &rctx.sketch.frame,
                proxy_op.entity,
            )
        }) {
            if let Some((curve_id, PlanarCurve::Line { start, end })) =
                rctx.sketch.curves.get(&curve_op.entity)
            {
                let (p0, p1) = (start.get(), end.get());
                if line.line_parallel((p0.u, p0.v), (p1.u, p1.v))
                    && [p0, p1].iter().all(|p| {
                        (line.signed_distance((p.u, p.v)).abs() - v_mm).abs() <= EPS_DIM_MM
                    })
                {
                    let curve_operand = Operand::Entity(curve_id.clone());
                    let (a, b) = if proxy_first {
                        (line.operand, curve_operand)
                    } else {
                        (curve_operand, line.operand)
                    };
                    rctx.emit(
                        constraint_id(rctx.source_profile, member),
                        "project Solid Edge sketch parallel-line dimension",
                        SketchRelation::Distance {
                            a,
                            b,
                            along: Some(DistanceAxis::Aligned),
                            doubled: None,
                            value: Dimension::Literal(length),
                        },
                    )?;
                    return Ok(MemberOutcome::Emitted);
                }
            }
            if let Some(plan) = rctx
                .keypoints
                .plan(rctx.sketch, curve_op.entity, curve_op.selector)
            {
                if rctx
                    .keypoints
                    .coords(&plan)
                    .is_some_and(|pt| (line.signed_distance(pt).abs() - v_mm).abs() <= EPS_DIM_MM)
                {
                    let pt_id = rctx.keypoints.realize(rctx.ctx, plan, rctx.out)?;
                    let pt_operand = Operand::Entity(pt_id);
                    let (a, b) = if proxy_first {
                        (line.operand, pt_operand)
                    } else {
                        (pt_operand, line.operand)
                    };
                    rctx.emit(
                        constraint_id(rctx.source_profile, member),
                        "project Solid Edge sketch keypoint distance dimension",
                        SketchRelation::Distance {
                            a,
                            b,
                            along: Some(DistanceAxis::Aligned),
                            doubled: None,
                            value: Dimension::Literal(length),
                        },
                    )?;
                    return Ok(MemberOutcome::Emitted);
                }
            }
        }
        return Ok(MemberOutcome::Unread(
            rctx.missing_operand_reason(&[op0.entity, op1.entity]),
        ));
    }
    let (Some((id0, c0)), Some((id1, c1))) = (
        rctx.sketch.curves.get(&op0.entity),
        rctx.sketch.curves.get(&op1.entity),
    ) else {
        return Ok(MemberOutcome::Unread("operand not in sketch"));
    };
    if let (Some(l0), Some(l1)) = (saved_line(c0), saved_line(c1)) {
        let at_distance = |from: Straight, line: Straight| {
            line.end()
                .into_iter()
                .chain([line.through])
                .all(|point| (from.distance(point) - v_mm).abs() <= EPS_DIM_MM)
        };
        if l0.sine(l1) <= EPS_PARALLEL && at_distance(l0, l1) && at_distance(l1, l0) {
            let relation = SketchRelation::Distance {
                a: Operand::Entity(id0.clone()),
                b: Operand::Entity(id1.clone()),
                along: Some(DistanceAxis::Aligned),
                doubled: None,
                value: Dimension::Literal(length),
            };
            rctx.emit(
                constraint_id(rctx.source_profile, member),
                "project Solid Edge sketch parallel-line dimension",
                relation,
            )?;
            return Ok(MemberOutcome::Emitted);
        }
    }
    let (Some(plan0), Some(plan1)) = (
        rctx.keypoints.plan(rctx.sketch, op0.entity, op0.selector),
        rctx.keypoints.plan(rctx.sketch, op1.entity, op1.selector),
    ) else {
        return Ok(MemberOutcome::Unread("unsupported keypoint selector"));
    };
    let (Some(q0), Some(q1)) = (rctx.keypoints.coords(&plan0), rctx.keypoints.coords(&plan1))
    else {
        return Ok(MemberOutcome::Unread("unsupported operand type"));
    };
    let dx = q1.0 - q0.0;
    let dy = q1.1 - q0.1;
    let dist = dx.hypot(dy);
    let m_dist = (dist - v_mm).abs() <= EPS_DIM_MM;
    let m_dx = (dx.abs() - v_mm).abs() <= EPS_DIM_MM;
    let m_dy = (dy.abs() - v_mm).abs() <= EPS_DIM_MM;
    let (axis, swap) = match dim.orientation & DIM_AXIS_MASK {
        DIM_AXIS_HORIZ => {
            if !m_dx {
                return Ok(MemberOutcome::Disagrees(
                    "stored horizontal distance disagrees with saved geometry",
                ));
            }
            (DistanceAxis::Horizontal, dx < 0.0)
        }
        DIM_AXIS_VERT => {
            if !m_dy {
                return Ok(MemberOutcome::Disagrees(
                    "stored vertical distance disagrees with saved geometry",
                ));
            }
            (DistanceAxis::Vertical, dy < 0.0)
        }
        DIM_AXIS_ALIGNED => {
            if !m_dist {
                return Ok(MemberOutcome::Disagrees(
                    "stored aligned distance disagrees with saved geometry",
                ));
            }
            (DistanceAxis::Aligned, false)
        }
        _ => {
            if m_dist && !m_dx && !m_dy {
                (DistanceAxis::Aligned, false)
            } else if m_dx && !m_dy && !m_dist {
                (DistanceAxis::Horizontal, dx < 0.0)
            } else if m_dy && !m_dx && !m_dist {
                (DistanceAxis::Vertical, dy < 0.0)
            } else if m_dist || m_dx || m_dy {
                return Ok(MemberOutcome::Unread("ambiguous linear axis mode"));
            } else {
                return Ok(MemberOutcome::Disagrees(
                    "stored distance disagrees with saved geometry",
                ));
            }
        }
    };
    let e0 = rctx.keypoints.realize(rctx.ctx, plan0, rctx.out)?;
    let e1 = rctx.keypoints.realize(rctx.ctx, plan1, rctx.out)?;
    let (a_id, b_id) = if swap { (e1, e0) } else { (e0, e1) };
    rctx.emit(
        constraint_id(rctx.source_profile, member),
        "project Solid Edge sketch keypoint distance dimension",
        SketchRelation::Distance {
            a: Operand::Entity(a_id),
            b: Operand::Entity(b_id),
            along: Some(axis),
            doubled: None,
            value: Dimension::Literal(length),
        },
    )?;
    Ok(MemberOutcome::Emitted)
}

fn project_radial(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    dim: &ParsedDim,
    diameter: bool,
) -> Result<MemberOutcome, CodecError> {
    if dim.operands.len() != 1 || dim.value <= 0.0 {
        return Ok(MemberOutcome::Unread("unsupported operand count"));
    }
    let op = &dim.operands[0];
    let Some((id, curve)) = rctx.sketch.curves.get(&op.entity) else {
        return Ok(MemberOutcome::Unread("operand not in sketch"));
    };
    let radius = match curve {
        PlanarCurve::Circle { radius, .. } | PlanarCurve::Arc { radius, .. } => radius.get(),
        PlanarCurve::Point(_) if diameter => {
            return Ok(MemberOutcome::Unread("hole diameter operand"));
        }
        _ => return Ok(MemberOutcome::Unread("unsupported operand type")),
    };
    let id = id.clone();
    let (measure, target_mm) = if diameter {
        let tail = crate::dimension::parse_jdim_tail(rctx.ctx, object.bytes).map(|(tail, _)| tail);
        let circle = 2.0 * radius / MM_PER_M;
        let Some((stated, _)) = diameter_of(object.bytes, Some(dim.value), tail, Some(circle))
        else {
            return Ok(MemberOutcome::Unread("unexpected record length"));
        };
        if stated <= 0.0 {
            return Ok(MemberOutcome::Unread("invalid dimension value"));
        }
        let diam_mm = stated * MM_PER_M;
        if (diam_mm - 2.0 * radius).abs() > EPS_DIM_MM {
            return Ok(MemberOutcome::Disagrees(
                "stored diameter disagrees with circle radius",
            ));
        }
        (RadialMeasure::Diameter, diam_mm)
    } else {
        let stored_mm = dim.value * MM_PER_M;
        if (stored_mm - radius).abs() > EPS_DIM_MM {
            return Ok(MemberOutcome::Disagrees(
                "stored radius disagrees with circle radius",
            ));
        }
        (RadialMeasure::Radius, stored_mm)
    };
    let Some(length) = Length::new(target_mm) else {
        return Ok(MemberOutcome::Unread("invalid dimension value"));
    };
    rctx.emit(
        constraint_id(rctx.source_profile, object.id),
        "project Solid Edge sketch radial dimension",
        SketchRelation::Radial {
            of: id,
            measure,
            value: Dimension::Literal(length),
        },
    )?;
    Ok(MemberOutcome::Emitted)
}

fn project_angle(
    rctx: &mut RelationCtx<'_, '_>,
    member: u32,
    dim: &ParsedDim,
) -> Result<MemberOutcome, CodecError> {
    if dim.operands.len() != 2 || dim.value <= 0.0 || dim.value >= TAU {
        return Ok(MemberOutcome::Unread("unsupported operand count"));
    }
    let (op0, op1) = (&dim.operands[0], &dim.operands[1]);
    if op0.entity == op1.entity {
        return Ok(MemberOutcome::Unread("self-referencing angle"));
    }
    let (Some((id0, c0)), Some((id1, c1))) = (
        rctx.sketch.curves.get(&op0.entity),
        rctx.sketch.curves.get(&op1.entity),
    ) else {
        return Ok(MemberOutcome::Unread("operand not in sketch"));
    };
    let (Some(l0), Some(l1)) = (saved_line(c0), saved_line(c1)) else {
        return Ok(MemberOutcome::Unread("unsupported operand type"));
    };
    if !l0.at_angle(l1, dim.value, &SavedGeometry).holds() {
        return Ok(MemberOutcome::Disagrees(
            "stored angle disagrees with line angle",
        ));
    }
    let Some(angle) = Angle::new(dim.value) else {
        return Ok(MemberOutcome::Unread("invalid dimension value"));
    };
    let (id0, id1) = (id0.clone(), id1.clone());
    rctx.emit(
        constraint_id(rctx.source_profile, member),
        "project Solid Edge sketch angular dimension",
        SketchRelation::Angle {
            between: AngleOperands::Between([Operand::Entity(id0), Operand::Entity(id1)]),
            sector: None,
            value: Dimension::Literal(angle),
        },
    )?;
    Ok(MemberOutcome::Emitted)
}
