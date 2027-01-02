// SPDX-License-Identifier: Apache-2.0
//! Parser and verifier for `UGS::CS2_dim_constraint` records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DistanceAxis, Operand, Planar, PlanarCurve, RadialMeasure, SketchRelation,
};
use cadmpeg_ir::design::sketch_measure::{Residual, Shape};
use cadmpeg_ir::scalar::{Angle, Length, NonNegativeLength, PositiveLength};
use cadmpeg_ir::units::Tolerances;

use super::super::model_objects::{read_om_scalar, ModelObjectTable};
use super::super::number_token::read_short;
use super::{
    find_bytes, ref_line_axis, ConstraintOutcome, DecodeEnv, DistanceDirection, GeomEntityKind,
    RefAxis, ResolvedConstraintKind, ResolvedConstraintOperand,
};

const DIM_VALUE_PREFIX: [u8; 5] = [0x00, 0x00, 0x80, 0xd8, 0x01];
pub(super) const DIM_ALT_PREFIX_03: [u8; 4] = [0x00, 0x00, 0x03, 0x01];
pub(super) const DIM_ALT_PREFIX_65: [u8; 4] = [0x00, 0x00, 0x65, 0x01];
const DIM_ALT_PREFIX_04_65: [u8; 3] = [0x04, 0x00, 0x65];
pub(super) const DIM_OBJ_VALUE_MARKER: [u8; 10] =
    [0x01, 0x01, 0x00, 0x00, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00];

pub(super) struct DimPayload {
    pub(super) raw_value: f64,
    pub(super) code: (u8, u8),
    pub(super) tag0: Option<u8>,
    pub(super) verify_all: bool,
}

fn verify_and_make_distance(
    a: (ResolvedConstraintOperand, Shape),
    b: (ResolvedConstraintOperand, Shape),
    along: DistanceDirection,
    value: f64,
    allow_signed: bool,
    tolerances: &Tolerances,
) -> ConstraintOutcome {
    let (op_a, sa) = a;
    let (op_b, sb) = b;
    if !value.is_finite() {
        return ConstraintOutcome::Unread;
    }
    let unsigned = if allow_signed { value.abs() } else { value };
    let Some(length) = NonNegativeLength::new(unsigned) else {
        return ConstraintOutcome::Unread;
    };
    let axis = match along {
        DistanceDirection::Aligned => None,
        DistanceDirection::Horizontal => Some(DistanceAxis::<Planar>::Horizontal),
        DistanceDirection::Vertical => Some(DistanceAxis::<Planar>::Vertical),
    };
    let (Ok(id_a), Ok(id_b)) = (
        SketchEntityId::mint("nx:feature-history:sketch-entity#a"),
        SketchEntityId::mint("nx:feature-history:sketch-entity#b"),
    ) else {
        return ConstraintOutcome::Unread;
    };
    let relation = SketchRelation::<Planar>::Distance {
        a: Operand::Entity(id_a.clone()),
        b: Operand::Entity(id_b),
        along: axis,
        doubled: None,
        sides: None,
        value: Dimension::Literal(Length::from(length)),
    };
    let holds = relation
        .residual(
            |operand| match operand {
                Operand::Entity(id) if id == &id_a => Some(sa),
                Operand::Entity(_) => Some(sb),
                _ => None,
            },
            Some(length.get()),
            tolerances,
        )
        .is_some_and(Residual::holds);
    if holds {
        ConstraintOutcome::Decoded(ResolvedConstraintKind::Distance {
            a: op_a,
            b: op_b,
            along,
            value: length,
        })
    } else {
        ConstraintOutcome::Unread
    }
}

fn parse_dim_obj_value(bytes: &[u8]) -> Option<f64> {
    let first = find_bytes(bytes, &DIM_OBJ_VALUE_MARKER)?;
    let after_first = first.checked_add(DIM_OBJ_VALUE_MARKER.len())?;
    // Require the active-value marker to appear exactly once.
    if find_bytes(bytes.get(after_first..)?, &DIM_OBJ_VALUE_MARKER).is_some() {
        return None;
    }
    let mut at = after_first;
    read_om_scalar(bytes, &mut at).filter(|v| v.is_finite())
}

pub(super) fn parse_dim_payload(
    after: &[u8],
    table: &ModelObjectTable<'_>,
    dim_ref_idx: Option<usize>,
) -> Option<DimPayload> {
    let (rest, use_dim_obj) = if let Some(rest) = after.strip_prefix(&DIM_VALUE_PREFIX) {
        (rest, false)
    } else if let Some(rest) = after
        .strip_prefix(&DIM_ALT_PREFIX_03)
        .or_else(|| after.strip_prefix(&DIM_ALT_PREFIX_65))
    {
        (rest, true)
    } else {
        let tail = after.strip_prefix(&DIM_ALT_PREFIX_04_65)?;
        let mut at = 0_usize;
        read_short(tail, &mut at)?;
        (tail.get(at..)?, true)
    };
    let mut at = 0_usize;
    let inline_value = read_om_scalar(rest, &mut at)?;
    let tail_end = at.checked_add(4)?;
    let tail = rest.get(at..tail_end)?;
    let code = (tail[2], tail[3]);
    let tag0 = rest.get(tail_end).copied();
    let raw_value = if use_dim_obj {
        let (dim_bytes, _) = table.object(dim_ref_idx?)?;
        parse_dim_obj_value(dim_bytes)?
    } else {
        inline_value
    };
    Some(DimPayload {
        raw_value,
        code,
        tag0,
        verify_all: use_dim_obj,
    })
}

fn verify_radial(
    curve: &PlanarCurve,
    diameter: bool,
    value: PositiveLength,
    tolerances: &Tolerances,
) -> bool {
    let Some(shape) = Shape::of_planar(curve) else {
        return false;
    };
    let measure = if diameter {
        RadialMeasure::Diameter
    } else {
        RadialMeasure::Radius
    };
    let Ok(id) = SketchEntityId::mint("nx:feature-history:sketch-entity#r") else {
        return false;
    };
    let relation = SketchRelation::<Planar>::Radial {
        of: id,
        measure,
        value: Dimension::Literal(Length::from(value)),
    };
    relation
        .residual(|_| Some(shape), Some(value.get()), tolerances)
        .is_some_and(Residual::holds)
}

fn verify_angle(sa: Shape, sb: Shape, value: Angle, tolerances: &Tolerances) -> bool {
    let (Ok(id_a), Ok(id_b)) = (
        SketchEntityId::mint("nx:feature-history:sketch-entity#a"),
        SketchEntityId::mint("nx:feature-history:sketch-entity#b"),
    ) else {
        return false;
    };
    let relation = SketchRelation::<Planar>::Angle {
        between: AngleOperands::Between([Operand::Entity(id_a.clone()), Operand::Entity(id_b)]),
        sector: None,
        value: Dimension::Literal(value),
    };
    relation
        .residual(
            |operand| match operand {
                Operand::Entity(id) if id == &id_a => Some(sa),
                Operand::Entity(_) => Some(sb),
                _ => None,
            },
            Some(value.get()),
            tolerances,
        )
        .is_some_and(Residual::holds)
}

pub(super) fn decode_dim_constraint(
    env: &DecodeEnv<'_, '_>,
    refs: &[usize],
    dim_ref_idx: Option<usize>,
    after: &[u8],
) -> ConstraintOutcome {
    let Some(DimPayload {
        raw_value,
        code,
        tag0,
        verify_all,
    }) = parse_dim_payload(after, env.table, dim_ref_idx)
    else {
        return ConstraintOutcome::Unread;
    };
    let scaled = raw_value * env.length_scale;
    let allow_signed = !verify_all;
    match (code, refs) {
        ((0x01, 0x08) | (0x08, 0x12), [r]) => {
            let Some(ent) = env
                .geom_entities
                .get(r)
                .filter(|e| e.kind == GeomEntityKind::Circular)
            else {
                return ConstraintOutcome::Unread;
            };
            let Some(value) = PositiveLength::new(scaled) else {
                return ConstraintOutcome::Unread;
            };
            if verify_all && !verify_radial(ent.curve, false, value, env.tolerances) {
                return ConstraintOutcome::Unread;
            }
            ConstraintOutcome::Decoded(ResolvedConstraintKind::Radial {
                object_id: ent.object_id,
                diameter: false,
                value,
            })
        }
        ((0x01, 0x09) | (0x09, 0x13), [r]) => {
            let Some(ent) = env
                .geom_entities
                .get(r)
                .filter(|e| e.kind == GeomEntityKind::Circular)
            else {
                return ConstraintOutcome::Unread;
            };
            let Some(value) = PositiveLength::new(scaled) else {
                return ConstraintOutcome::Unread;
            };
            if verify_all && !verify_radial(ent.curve, true, value, env.tolerances) {
                return ConstraintOutcome::Unread;
            }
            ConstraintOutcome::Decoded(ResolvedConstraintKind::Radial {
                object_id: ent.object_id,
                diameter: true,
                value,
            })
        }
        ((0x01, 0x04) | (0x04, 0x18), [a, b]) if a != b => {
            let Some((op_a, sa)) = env.line_operand(*a) else {
                return ConstraintOutcome::Unread;
            };
            let Some((op_b, sb)) = env.line_operand(*b) else {
                return ConstraintOutcome::Unread;
            };
            if matches!(
                (op_a, op_b),
                (
                    ResolvedConstraintOperand::FrameXAxis | ResolvedConstraintOperand::FrameYAxis,
                    ResolvedConstraintOperand::FrameXAxis | ResolvedConstraintOperand::FrameYAxis
                )
            ) {
                return ConstraintOutcome::Unread;
            }
            let Some(value) = Angle::new(raw_value.to_radians()) else {
                return ConstraintOutcome::Unread;
            };
            if verify_all && !verify_angle(sa, sb, value, env.tolerances) {
                return ConstraintOutcome::Unread;
            }
            ConstraintOutcome::Decoded(ResolvedConstraintKind::Angle {
                a: op_a,
                b: op_b,
                value,
            })
        }
        ((0x01, 0x16 | 0x01), [a, b]) if a != b && (code.1 == 0x16 || tag0 == Some(0x16)) => {
            let (Some(pa), Some(pb)) = (
                env.point_operand(*a)
                    .or_else(|| env.frame_origin_operand(*a)),
                env.point_operand(*b)
                    .or_else(|| env.frame_origin_operand(*b)),
            ) else {
                return ConstraintOutcome::Unread;
            };
            if matches!(
                (pa.0, pb.0),
                (
                    ResolvedConstraintOperand::FrameOrigin,
                    ResolvedConstraintOperand::FrameOrigin
                )
            ) {
                return ConstraintOutcome::Unread;
            }
            verify_and_make_distance(
                pa,
                pb,
                DistanceDirection::Aligned,
                scaled,
                allow_signed,
                env.tolerances,
            )
        }
        ((0x01, 0x17 | 0x01), [a, b]) if a != b && (code.1 == 0x17 || tag0 == Some(0x17)) => {
            let Some(pa) = env.line_operand(*a) else {
                return ConstraintOutcome::Unread;
            };
            let Some(pb) = env
                .entity_shape(*b)
                .or_else(|| env.frame_origin_operand(*b))
            else {
                return ConstraintOutcome::Unread;
            };
            verify_and_make_distance(
                pa,
                pb,
                DistanceDirection::Aligned,
                scaled,
                allow_signed,
                env.tolerances,
            )
        }
        ((0x03, 0x14 | 0x15) | (0x01, 0x03), [a, b, r]) if a != b => {
            let along = match (code, tag0) {
                ((0x03, 0x14), _) | ((0x01, 0x03), Some(0x14)) => DistanceDirection::Horizontal,
                ((0x03, 0x15), _) | ((0x01, 0x03), Some(0x15)) => DistanceDirection::Vertical,
                _ => return ConstraintOutcome::Unread,
            };
            if !env.ref_entities.contains(r) {
                return ConstraintOutcome::Unread;
            }
            match (
                along,
                ref_line_axis(env.table, *r, env.basis, env.length_scale),
            ) {
                (DistanceDirection::Horizontal, Some(RefAxis::X))
                | (DistanceDirection::Vertical, Some(RefAxis::Y)) => {}
                _ => return ConstraintOutcome::Unread,
            }
            let (Some(pa), Some(pb)) = (
                env.point_operand(*a)
                    .or_else(|| env.frame_origin_operand(*a)),
                env.point_operand(*b)
                    .or_else(|| env.frame_origin_operand(*b)),
            ) else {
                return ConstraintOutcome::Unread;
            };
            if matches!(
                (pa.0, pb.0),
                (
                    ResolvedConstraintOperand::FrameOrigin,
                    ResolvedConstraintOperand::FrameOrigin
                )
            ) {
                return ConstraintOutcome::Unread;
            }
            verify_and_make_distance(pa, pb, along, scaled, allow_signed, env.tolerances)
        }
        _ => ConstraintOutcome::Unread,
    }
}
