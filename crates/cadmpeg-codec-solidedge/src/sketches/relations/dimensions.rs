// SPDX-License-Identifier: Apache-2.0
//! Sketch dimension constraints (`CLSID_JDim`, `docs/formats/solidedge.md` §5.5).

use std::f64::consts::{PI, TAU};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DistanceAxis, Operand, PlanarCurve, RadialMeasure, SketchRelation,
};
use cadmpeg_ir::scalar::{Angle, Length};

use super::{constraint_id, make_constraint, MemberOutcome, PointKind, RelationCtx};
use crate::layout::{sketch_dim_header, sketch_dim_operand};
use crate::psm::Object;

const DIM_CLASS: &str = "CLSID_JDim";

/// Candidate offsets of the operand count across document releases (§5.5).
const OPERAND_BASES: [usize; 6] = [144, 140, 136, 124, 120, 104];
/// Maximum operand entries accepted in one profile dimension.
// resource-cap: MAX_OPERANDS = 1
const MAX_OPERANDS: usize = 4;
/// Bytes from the operand list header to the end of the block before the value.
const VALUE_HEADER_BYTES: usize = 20;
const MM_PER_M: f64 = 1000.0;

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

const TAIL_MARKER: [u8; 2] = [0x01, 0x00];
const TAIL_KIND_PLAIN: u8 = 0x01;
const TAIL_KIND_ALT: u8 = 0x0F;
const TAIL_STR_ORDER: [u8; 5] = [0x10, 0x04, 0x02, 0x01, 0x08];
const TAIL_KNOWN_BITS: u8 = 0x1F;
const TAIL_MIN_ZERO_LEN: usize = 36;
const TAIL_MAX_ZERO_LEN: usize = 74;
// resource-cap: MAX_DIM_BACKSCAN = 1
const MAX_DIM_BACKSCAN: usize = 300;
// resource-cap: MAX_DIM_STR_UNITS = 1
const MAX_DIM_STR_UNITS: usize = 128;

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
}

fn parse_dim(rctx: &RelationCtx<'_, '_>, bytes: &[u8]) -> Result<ParsedDim, &'static str> {
    let (Some(&kind), Some(&orientation), Some(&radial_flag)) = (
        bytes.get(sketch_dim_header::KIND),
        bytes.get(sketch_dim_header::ORIENTATION),
        bytes.get(sketch_dim_header::RADIAL_FLAG),
    ) else {
        return Err("unexpected record length");
    };
    let mut missing_reason = None;
    for base in OPERAND_BASES {
        let Some(raw_count) = View::u32_le_at(bytes, base) else {
            continue;
        };
        let Ok(count) = usize::try_from(raw_count) else {
            continue;
        };
        if count == 0 || count > MAX_OPERANDS {
            continue;
        }
        let Some(span) = count.checked_mul(sketch_dim_operand::LEN) else {
            continue;
        };
        let Some(val_off) = base
            .checked_add(VALUE_HEADER_BYTES)
            .and_then(|n| n.checked_add(span))
        else {
            continue;
        };
        let Some(value) = View::f64_le_at(bytes, val_off).filter(|v| v.is_finite()) else {
            continue;
        };
        let mut operands = Vec::with_capacity(count);
        let mut ids = Vec::with_capacity(count);
        let mut all_exist = true;
        let mut all_in_sketch = true;
        for index in 0..count {
            let entry_at = base + 4 + index * sketch_dim_operand::LEN;
            let (Some(entity), Some(selector)) = (
                View::u32_le_at(bytes, entry_at + sketch_dim_operand::ENTITY),
                View::u32_le_at(bytes, entry_at + sketch_dim_operand::SELECTOR),
            ) else {
                all_exist = false;
                break;
            };
            if entity == 0 || rctx.cluster.object(entity).is_none() {
                all_exist = false;
                break;
            }
            if !rctx.sketch.curves.contains_key(&entity) {
                all_in_sketch = false;
            }
            ids.push(entity);
            operands.push(OperandEntry { entity, selector });
        }
        if !all_exist {
            continue;
        }
        if all_in_sketch {
            return Ok(ParsedDim {
                kind,
                orientation,
                radial_flag,
                operands,
                value,
            });
        }
        missing_reason = Some(rctx.missing_operand_reason(&ids));
    }
    Err(missing_reason.unwrap_or("unsupported record layout"))
}

/// Trailing displayed value stored before `0x01 0x00 <kind> <flags>` in a
/// `CLSID_JDim` record (§5.5).
fn trailing_dim_value(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Option<f64> {
    let len = bytes.len();
    if len >= 12 {
        let mpos = len - 4;
        if bytes[mpos..mpos + 2] == TAIL_MARKER
            && matches!(bytes[mpos + 2], TAIL_KIND_PLAIN | TAIL_KIND_ALT)
            && bytes[mpos + 3] == 0
        {
            if let Some(value) = View::f64_le_at(bytes, mpos - 8).filter(|v| v.is_finite()) {
                return Some(value);
            }
        }
    }
    for tlen in (TAIL_MIN_ZERO_LEN..=TAIL_MAX_ZERO_LEN).step_by(2) {
        let Some(end) = len.checked_sub(tlen) else {
            break;
        };
        if end < 20 {
            break;
        }
        if bytes[end] > 3
            || bytes[end + 1..end + 4] != [0, 0, 0]
            || bytes[end + 4..].iter().any(|&byte| byte != 0)
        {
            continue;
        }
        let mpos = end - 4;
        if bytes[mpos..mpos + 2] == TAIL_MARKER
            && matches!(bytes[mpos + 2], TAIL_KIND_PLAIN | TAIL_KIND_ALT)
            && bytes[mpos + 3] == 0
        {
            if let Some(value) = View::f64_le_at(bytes, mpos - 8).filter(|v| v.is_finite()) {
                return Some(value);
            }
        }
        let floor = end.checked_sub(MAX_DIM_BACKSCAN).unwrap_or(16).max(16);
        let Some(mut scan) = end.checked_sub(6) else {
            continue;
        };
        while scan >= floor {
            if bytes[scan..scan + 2] == TAIL_MARKER
                && matches!(bytes[scan + 2], TAIL_KIND_PLAIN | TAIL_KIND_ALT)
            {
                let flags = bytes[scan + 3];
                if flags != 0
                    && (flags & !TAIL_KNOWN_BITS) == 0
                    && trailing_strings_end_at(ctx, bytes, scan + 4, end, flags)
                {
                    if let Some(value) = View::f64_le_at(bytes, scan - 8).filter(|v| v.is_finite())
                    {
                        return Some(value);
                    }
                }
            }
            if scan == 0 {
                break;
            }
            scan -= 1;
        }
    }
    None
}

fn trailing_strings_end_at(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    mut at: usize,
    end: usize,
    flags: u8,
) -> bool {
    for bit in TAIL_STR_ORDER {
        if flags & bit == 0 {
            continue;
        }
        let Some(next) = at.checked_add(4) else {
            return false;
        };
        if next > end {
            return false;
        }
        let Some(units) = View::u32_le_at(bytes, at).and_then(|v| usize::try_from(v).ok()) else {
            return false;
        };
        at = next;
        if units == 0 || units > MAX_DIM_STR_UNITS {
            return false;
        }
        let Some(raw_end) = units.checked_mul(2).and_then(|width| at.checked_add(width)) else {
            return false;
        };
        let Some(raw) = bytes.get(at..raw_end) else {
            return false;
        };
        if raw_end > end
            || ctx
                .utf16le_text(raw, units, false, "Solid Edge dimension string")
                .is_err()
        {
            return false;
        }
        at = raw_end;
    }
    at == end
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
        Err(reason) => return Ok(Some(MemberOutcome::Unread(reason))),
    };
    let outcome = match dim.kind {
        KIND_LINEAR => project_linear(rctx, object.id, &dim)?,
        KIND_RADIUS => project_radial(rctx, object, &dim, false)?,
        KIND_DIAMETER | KIND_DIAMETER_ALT => project_radial(rctx, object, &dim, true)?,
        KIND_ANGLE => project_angle(rctx, object.id, &dim)?,
        _ => MemberOutcome::Unread("unsupported dimension kind"),
    };
    Ok(Some(outcome))
}

fn line_dir(curve: &PlanarCurve) -> Option<(f64, f64)> {
    let PlanarCurve::Line { start, end } = curve else {
        return None;
    };
    let (a, b) = (start.get(), end.get());
    let (dx, dy) = (b.u - a.u, b.v - a.v);
    let len = dx.hypot(dy);
    (len > EPS_DIM_MM).then_some((dx / len, dy / len))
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
        rctx.ctx
            .charge_entities(1, "project Solid Edge sketch linear dimension")?;
        rctx.out.constraints.push(make_constraint(
            constraint_id(rctx.sketch.profile, member),
            rctx.sketch.sketch.clone(),
            SketchRelation::Distance {
                a: Operand::Entity(a_id),
                b: Operand::Entity(b_id),
                along: Some(DistanceAxis::Aligned),
                doubled: None,
                value: Dimension::Literal(length),
            },
        ));
        return Ok(MemberOutcome::Emitted);
    }
    if dim.operands.len() != 2 {
        return Ok(MemberOutcome::Unread("unsupported operand count"));
    }
    if dim.radial_flag != 0 || (dim.orientation & DIM_RADIAL_DIFF_BIT) != 0 {
        return Ok(MemberOutcome::Unread("radial difference between curves"));
    }
    let op1 = &dim.operands[1];
    let (Some((id0, c0)), Some((id1, c1))) = (
        rctx.sketch.curves.get(&op0.entity),
        rctx.sketch.curves.get(&op1.entity),
    ) else {
        return Ok(MemberOutcome::Unread("operand not in sketch"));
    };
    if let (
        PlanarCurve::Line { start: s0, .. },
        PlanarCurve::Line { start: s1, .. },
        Some(d0),
        Some(d1),
    ) = (c0, c1, line_dir(c0), line_dir(c1))
    {
        if (d0.0 * d1.1 - d0.1 * d1.0).abs() <= EPS_PARALLEL {
            let (p0, p1) = (s0.get(), s1.get());
            let perp = ((p1.u - p0.u) * -d0.1 + (p1.v - p0.v) * d0.0).abs();
            if (perp - v_mm).abs() <= EPS_DIM_MM {
                let (id0, id1) = (id0.clone(), id1.clone());
                rctx.ctx
                    .charge_entities(1, "project Solid Edge sketch parallel-line dimension")?;
                rctx.out.constraints.push(make_constraint(
                    constraint_id(rctx.sketch.profile, member),
                    rctx.sketch.sketch.clone(),
                    SketchRelation::Distance {
                        a: Operand::Entity(id0),
                        b: Operand::Entity(id1),
                        along: Some(DistanceAxis::Aligned),
                        doubled: None,
                        value: Dimension::Literal(length),
                    },
                ));
                return Ok(MemberOutcome::Emitted);
            }
        }
    }
    let (Some(plan0), Some(plan1)) = (
        rctx.keypoints.plan(rctx.sketch, op0.entity, op0.selector),
        rctx.keypoints.plan(rctx.sketch, op1.entity, op1.selector),
    ) else {
        return Ok(MemberOutcome::Unread("unsupported keypoint selector"));
    };
    let (Some(q0), Some(q1)) = (
        rctx.keypoints.coords(rctx.sketch, &plan0),
        rctx.keypoints.coords(rctx.sketch, &plan1),
    ) else {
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
    rctx.ctx
        .charge_entities(1, "project Solid Edge sketch keypoint distance dimension")?;
    rctx.out.constraints.push(make_constraint(
        constraint_id(rctx.sketch.profile, member),
        rctx.sketch.sketch.clone(),
        SketchRelation::Distance {
            a: Operand::Entity(a_id),
            b: Operand::Entity(b_id),
            along: Some(axis),
            doubled: None,
            value: Dimension::Literal(length),
        },
    ));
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
        let diam_mm = if let Some(tail) = trailing_dim_value(rctx.ctx, object.bytes) {
            if !tail.is_finite() || tail <= 0.0 {
                return Ok(MemberOutcome::Unread("invalid dimension value"));
            }
            tail * MM_PER_M
        } else {
            let stored_mm = dim.value * MM_PER_M;
            if (stored_mm - radius).abs() > EPS_DIM_MM {
                return Ok(MemberOutcome::Disagrees(
                    "stored diameter disagrees with circle radius",
                ));
            }
            2.0 * stored_mm
        };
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
    rctx.ctx
        .charge_entities(1, "project Solid Edge sketch radial dimension")?;
    rctx.out.constraints.push(make_constraint(
        constraint_id(rctx.sketch.profile, object.id),
        rctx.sketch.sketch.clone(),
        SketchRelation::Radial {
            of: id,
            measure,
            value: Dimension::Literal(length),
        },
    ));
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
    let (Some(d0), Some(d1)) = (line_dir(c0), line_dir(c1)) else {
        return Ok(MemberOutcome::Unread("unsupported operand type"));
    };
    let dot = (d0.0 * d1.0 + d0.1 * d1.1).clamp(-1.0, 1.0);
    let ang = dot.acos();
    let matches = [ang, PI - ang, TAU - ang, PI + ang]
        .into_iter()
        .any(|candidate| (dim.value - candidate).abs() <= EPS_ANG_RAD);
    if !matches {
        return Ok(MemberOutcome::Disagrees(
            "stored angle disagrees with line angle",
        ));
    }
    let Some(angle) = Angle::new(dim.value) else {
        return Ok(MemberOutcome::Unread("invalid dimension value"));
    };
    let (id0, id1) = (id0.clone(), id1.clone());
    rctx.ctx
        .charge_entities(1, "project Solid Edge sketch angular dimension")?;
    rctx.out.constraints.push(make_constraint(
        constraint_id(rctx.sketch.profile, member),
        rctx.sketch.sketch.clone(),
        SketchRelation::Angle {
            between: AngleOperands::Between([Operand::Entity(id0), Operand::Entity(id1)]),
            sector: None,
            value: Dimension::Literal(angle),
        },
    ));
    Ok(MemberOutcome::Emitted)
}
