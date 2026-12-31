// SPDX-License-Identifier: Apache-2.0
//! Parser and verifier for entity-list-free `(0x27, 0x2a)` mirror sketch
//! constraints and shared symmetry verification for `(0x0c, 0x1d)`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{Operand, Planar, SketchRelation};
use cadmpeg_ir::design::sketch_measure::{Residual, Shape};
use cadmpeg_ir::units::Tolerances;

use super::super::model_objects::{read_list_len, read_model_ref, read_om_scalar, ModelRef};
use super::{
    parse_constraint_head, ConstraintHead, ConstraintOutcome, DecodeEnv, ResolvedConstraintKind,
    ResolvedConstraintOperand,
};

pub(super) const MIRROR_PREFIX_80D8: [u8; 16] = [
    0x04, 0x00, 0x80, 0xd8, 0x02, 0x00, 0x00, 0x01, 0x01, 0x27, 0x2a, 0x00, 0x00, 0x00, 0x01, 0x00,
];
pub(super) const MIRROR_PREFIX_65: [u8; 14] = [
    0x04, 0x00, 0x65, 0x02, 0x00, 0x00, 0x01, 0x27, 0x2a, 0x00, 0x00, 0x00, 0x01, 0x00,
];
pub(super) const MIRROR_AXIS_FORM_A: [u8; 11] = [
    0x01, 0x01, 0xff, 0xff, 0x00, 0x00, 0xff, 0x00, 0xff, 0x00, 0xff,
];
pub(super) const MIRROR_AXIS_FORM_B: [u8; 9] =
    [0x01, 0x01, 0xff, 0xff, 0x00, 0xff, 0x00, 0xff, 0xff];

pub(super) struct MirrorConstraintRecord {
    pub(super) object_id: u32,
    pub(super) source_offset: u64,
    pub(super) first: Vec<usize>,
    pub(super) second: Vec<usize>,
    pub(super) axis: usize,
}

pub(super) fn verify_and_make_symmetric(
    a: (ResolvedConstraintOperand, Shape),
    b: (ResolvedConstraintOperand, Shape),
    about: (ResolvedConstraintOperand, Shape),
    tolerances: &Tolerances,
) -> Option<ResolvedConstraintKind> {
    let (Ok(id_a), Ok(id_b), Ok(id_axis)) = (
        SketchEntityId::mint("nx:feature-history:sketch-entity#a"),
        SketchEntityId::mint("nx:feature-history:sketch-entity#b"),
        SketchEntityId::mint("nx:feature-history:sketch-entity#axis"),
    ) else {
        return None;
    };
    let relation = SketchRelation::<Planar>::Symmetric {
        a: Operand::Entity(id_a.clone()),
        b: Operand::Entity(id_b.clone()),
        about: Operand::Entity(id_axis),
    };
    let holds = relation
        .residual(
            |operand| match operand {
                Operand::Entity(id) if id == &id_a => Some(a.1),
                Operand::Entity(id) if id == &id_b => Some(b.1),
                Operand::Entity(_) => Some(about.1),
                _ => None,
            },
            None,
            tolerances,
        )
        .is_some_and(Residual::holds);
    holds.then_some(ResolvedConstraintKind::Symmetric {
        a: a.0,
        b: b.0,
        about: about.0,
    })
}

fn read_mirror_ref_list(bytes: &[u8], at: &mut usize, self_idx: usize) -> Option<Vec<usize>> {
    if bytes.get(*at) != Some(&0x01) {
        return None;
    }
    *at = at.checked_add(1)?;
    let count = read_list_len(bytes, at)?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        match read_model_ref(bytes, at, self_idx)? {
            ModelRef::Index(idx) => out.push(idx),
            ModelRef::Null => return None,
        }
    }
    Some(out)
}

pub(super) fn parse_mirror_constraint_record(
    bytes: &[u8],
    self_idx: usize,
    object_id: u32,
    source_offset: u64,
) -> Option<MirrorConstraintRecord> {
    let ConstraintHead { is_dim, after, .. } = parse_constraint_head(bytes, self_idx)?;
    if is_dim {
        return None;
    }
    let rest = after
        .strip_prefix(&MIRROR_PREFIX_80D8)
        .or_else(|| after.strip_prefix(&MIRROR_PREFIX_65))?;
    let mut at = 0_usize;
    let s1 = read_om_scalar(rest, &mut at)?;
    let s2 = read_om_scalar(rest, &mut at)?;
    if s1 != 0.0 || s2 != 0.0 {
        return None;
    }
    let first = read_mirror_ref_list(rest, &mut at, self_idx)?;
    let sep_end = at.checked_add(2)?;
    if rest.get(at..sep_end) != Some(&[0x01, 0x02]) {
        return None;
    }
    at = sep_end;
    match read_model_ref(rest, &mut at, self_idx)? {
        ModelRef::Index(_) => {}
        ModelRef::Null => return None,
    }
    let second = read_mirror_ref_list(rest, &mut at, self_idx)?;
    if second.len() != first.len() {
        return None;
    }
    if rest.get(at) != Some(&0x01) {
        return None;
    }
    at = at.checked_add(1)?;
    let flag_count = read_list_len(rest, &mut at)?;
    if flag_count != first.len() {
        return None;
    }
    let flags_end = at.checked_add(flag_count)?;
    let flags = rest.get(at..flags_end)?;
    if flags.iter().any(|&f| f > 1) {
        return None;
    }
    at = flags_end;
    let axis_tail = rest.get(at..)?;
    let after_hdr = axis_tail
        .strip_prefix(&MIRROR_AXIS_FORM_A)
        .or_else(|| axis_tail.strip_prefix(&MIRROR_AXIS_FORM_B))?;
    let mut axis_at = 0_usize;
    let ModelRef::Index(axis) = read_model_ref(after_hdr, &mut axis_at, self_idx)? else {
        return None;
    };
    if !after_hdr.get(axis_at..)?.starts_with(&[0x03, 0x02]) {
        return None;
    }
    Some(MirrorConstraintRecord {
        object_id,
        source_offset,
        first,
        second,
        axis,
    })
}

pub(super) fn decode_mirror_constraint(
    env: &DecodeEnv<'_, '_>,
    first: &[usize],
    second: &[usize],
    axis: usize,
) -> ConstraintOutcome {
    if first.len() != second.len() || first.is_empty() {
        return ConstraintOutcome::Unread;
    }
    let Some(about) = env.line_operand(axis) else {
        return ConstraintOutcome::Unread;
    };
    let mut decoded = Vec::new();
    for (&a_idx, &b_idx) in first.iter().zip(second.iter()) {
        let (Some(sa), Some(sb)) = (env.entity_shape(a_idx), env.entity_shape(b_idx)) else {
            return ConstraintOutcome::Unread;
        };
        let Some(kind) = verify_and_make_symmetric(sa, sb, about, env.tolerances) else {
            return ConstraintOutcome::Unread;
        };
        if sa.0 != sb.0 {
            decoded.push(kind);
        }
    }
    if decoded.is_empty() {
        ConstraintOutcome::Unread
    } else {
        ConstraintOutcome::DecodedMany(decoded)
    }
}
