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

use super::{
    constraint_id, make_constraint, Keypoints, PointKind, ProjectedRelations, SketchContext,
};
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

const EPS_DIM_MM: f64 = 1e-3;
const EPS_ANG_RAD: f64 = 1e-4;
const EPS_PARALLEL: f64 = 1e-5;

struct OperandEntry {
    entity: u32,
    selector: u32,
}

struct ParsedDim {
    kind: u8,
    operands: Vec<OperandEntry>,
    value: f64,
}

fn parse_dim(bytes: &[u8], sketch: &SketchContext) -> Option<ParsedDim> {
    let kind = *bytes.get(sketch_dim_header::KIND)?;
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
        let mut all_valid = true;
        for index in 0..count {
            let entry_at = base + 4 + index * sketch_dim_operand::LEN;
            let (Some(entity), Some(selector)) = (
                View::u32_le_at(bytes, entry_at + sketch_dim_operand::ENTITY),
                View::u32_le_at(bytes, entry_at + sketch_dim_operand::SELECTOR),
            ) else {
                all_valid = false;
                break;
            };
            if entity == 0 || !sketch.curves.contains_key(&entity) {
                all_valid = false;
                break;
            }
            operands.push(OperandEntry { entity, selector });
        }
        if all_valid {
            return Some(ParsedDim {
                kind,
                operands,
                value,
            });
        }
    }
    None
}

pub(super) fn project_member(
    ctx: &DecodeContext<'_>,
    sketch: &SketchContext,
    keypoints: &mut Keypoints,
    class: &str,
    object: &Object<'_>,
    out: &mut ProjectedRelations,
) -> Result<Option<bool>, CodecError> {
    if class != DIM_CLASS {
        return Ok(None);
    }
    let Some(dim) = parse_dim(object.bytes, sketch) else {
        return Ok(Some(false));
    };
    let ok = match dim.kind {
        KIND_LINEAR => project_linear(ctx, sketch, keypoints, object.id, &dim, out)?,
        KIND_RADIUS => project_radial(ctx, sketch, object.id, &dim, false, out)?,
        KIND_DIAMETER | KIND_DIAMETER_ALT => {
            project_radial(ctx, sketch, object.id, &dim, true, out)?
        }
        KIND_ANGLE => project_angle(ctx, sketch, object.id, &dim, out)?,
        _ => false,
    };
    Ok(Some(ok))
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
    ctx: &DecodeContext<'_>,
    sketch: &SketchContext,
    keypoints: &mut Keypoints,
    member: u32,
    dim: &ParsedDim,
    out: &mut ProjectedRelations,
) -> Result<bool, CodecError> {
    let v_mm = dim.value * MM_PER_M;
    if !v_mm.is_finite() || v_mm < 0.0 {
        return Ok(false);
    }
    let Some(length) = Length::new(v_mm) else {
        return Ok(false);
    };
    let op0 = &dim.operands[0];
    let same_line = dim.operands.len() == 1
        || (dim.operands.len() == 2 && op0.entity == dim.operands[1].entity);
    if same_line {
        let Some((_, PlanarCurve::Line { start, end })) = sketch.curves.get(&op0.entity) else {
            return Ok(false);
        };
        let (a, b) = (start.get(), end.get());
        if ((b.u - a.u).hypot(b.v - a.v) - v_mm).abs() > EPS_DIM_MM {
            return Ok(false);
        }
        let (Some(p0), Some(p1)) = (
            keypoints.plan_canonical(sketch, op0.entity, PointKind::Start),
            keypoints.plan_canonical(sketch, op0.entity, PointKind::End),
        ) else {
            return Ok(false);
        };
        let a_id = keypoints.realize(ctx, p0, out)?;
        let b_id = keypoints.realize(ctx, p1, out)?;
        ctx.charge_entities(1, "project Solid Edge sketch linear dimension")?;
        out.constraints.push(make_constraint(
            constraint_id(sketch.profile, member),
            sketch.sketch.clone(),
            SketchRelation::Distance {
                a: Operand::Entity(a_id),
                b: Operand::Entity(b_id),
                along: Some(DistanceAxis::Aligned),
                doubled: None,
                value: Dimension::Literal(length),
            },
        ));
        return Ok(true);
    }
    if dim.operands.len() != 2 {
        return Ok(false);
    }
    let op1 = &dim.operands[1];
    let (Some((id0, c0)), Some((id1, c1))) = (
        sketch.curves.get(&op0.entity),
        sketch.curves.get(&op1.entity),
    ) else {
        return Ok(false);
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
                ctx.charge_entities(1, "project Solid Edge sketch parallel-line dimension")?;
                out.constraints.push(make_constraint(
                    constraint_id(sketch.profile, member),
                    sketch.sketch.clone(),
                    SketchRelation::Distance {
                        a: Operand::Entity(id0.clone()),
                        b: Operand::Entity(id1.clone()),
                        along: Some(DistanceAxis::Aligned),
                        doubled: None,
                        value: Dimension::Literal(length),
                    },
                ));
                return Ok(true);
            }
        }
    }
    let (Some(plan0), Some(plan1)) = (
        keypoints.plan(sketch, op0.entity, op0.selector),
        keypoints.plan(sketch, op1.entity, op1.selector),
    ) else {
        return Ok(false);
    };
    let (Some(q0), Some(q1)) = (
        keypoints.coords(sketch, &plan0),
        keypoints.coords(sketch, &plan1),
    ) else {
        return Ok(false);
    };
    let dx = q1.0 - q0.0;
    let dy = q1.1 - q0.1;
    let dist = dx.hypot(dy);
    let m_dist = (dist - v_mm).abs() <= EPS_DIM_MM;
    let m_dx = (dx.abs() - v_mm).abs() <= EPS_DIM_MM;
    let m_dy = (dy.abs() - v_mm).abs() <= EPS_DIM_MM;
    let (axis, swap) = if m_dist {
        (DistanceAxis::Aligned, false)
    } else if m_dx && !m_dy {
        (DistanceAxis::Horizontal, dx < 0.0)
    } else if m_dy && !m_dx {
        (DistanceAxis::Vertical, dy < 0.0)
    } else {
        return Ok(false);
    };
    let e0 = keypoints.realize(ctx, plan0, out)?;
    let e1 = keypoints.realize(ctx, plan1, out)?;
    let (a_id, b_id) = if swap { (e1, e0) } else { (e0, e1) };
    ctx.charge_entities(1, "project Solid Edge sketch keypoint distance dimension")?;
    out.constraints.push(make_constraint(
        constraint_id(sketch.profile, member),
        sketch.sketch.clone(),
        SketchRelation::Distance {
            a: Operand::Entity(a_id),
            b: Operand::Entity(b_id),
            along: Some(axis),
            doubled: None,
            value: Dimension::Literal(length),
        },
    ));
    Ok(true)
}

fn project_radial(
    ctx: &DecodeContext<'_>,
    sketch: &SketchContext,
    member: u32,
    dim: &ParsedDim,
    diameter: bool,
    out: &mut ProjectedRelations,
) -> Result<bool, CodecError> {
    if dim.operands.len() != 1 || dim.value <= 0.0 {
        return Ok(false);
    }
    let op = &dim.operands[0];
    let Some((id, curve)) = sketch.curves.get(&op.entity) else {
        return Ok(false);
    };
    let radius = match curve {
        PlanarCurve::Circle { radius, .. } | PlanarCurve::Arc { radius, .. } => radius.get(),
        _ => return Ok(false),
    };
    let stored_mm = dim.value * MM_PER_M;
    if (stored_mm - radius).abs() > EPS_DIM_MM {
        return Ok(false);
    }
    let (measure, target_mm) = if diameter {
        (RadialMeasure::Diameter, 2.0 * stored_mm)
    } else {
        (RadialMeasure::Radius, stored_mm)
    };
    let Some(length) = Length::new(target_mm) else {
        return Ok(false);
    };
    ctx.charge_entities(1, "project Solid Edge sketch radial dimension")?;
    out.constraints.push(make_constraint(
        constraint_id(sketch.profile, member),
        sketch.sketch.clone(),
        SketchRelation::Radial {
            of: id.clone(),
            measure,
            value: Dimension::Literal(length),
        },
    ));
    Ok(true)
}

fn project_angle(
    ctx: &DecodeContext<'_>,
    sketch: &SketchContext,
    member: u32,
    dim: &ParsedDim,
    out: &mut ProjectedRelations,
) -> Result<bool, CodecError> {
    if dim.operands.len() != 2 || dim.value <= 0.0 || dim.value >= TAU {
        return Ok(false);
    }
    let (op0, op1) = (&dim.operands[0], &dim.operands[1]);
    if op0.entity == op1.entity {
        return Ok(false);
    }
    let (Some((id0, c0)), Some((id1, c1))) = (
        sketch.curves.get(&op0.entity),
        sketch.curves.get(&op1.entity),
    ) else {
        return Ok(false);
    };
    let (Some(d0), Some(d1)) = (line_dir(c0), line_dir(c1)) else {
        return Ok(false);
    };
    let dot = (d0.0 * d1.0 + d0.1 * d1.1).clamp(-1.0, 1.0);
    let ang = dot.acos();
    let matches = [ang, PI - ang, TAU - ang, PI + ang]
        .into_iter()
        .any(|candidate| (dim.value - candidate).abs() <= EPS_ANG_RAD);
    if !matches {
        return Ok(false);
    }
    let Some(angle) = Angle::new(dim.value) else {
        return Ok(false);
    };
    ctx.charge_entities(1, "project Solid Edge sketch angular dimension")?;
    out.constraints.push(make_constraint(
        constraint_id(sketch.profile, member),
        sketch.sketch.clone(),
        SketchRelation::Angle {
            between: AngleOperands::Between([
                Operand::Entity(id0.clone()),
                Operand::Entity(id1.clone()),
            ]),
            sector: None,
            value: Dimension::Literal(angle),
        },
    ));
    Ok(true)
}
