// SPDX-License-Identifier: Apache-2.0
//! Parser and verifier for `(0x23, 0x26)` sketch offset constraint records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::units::Tolerances;

use super::super::model_objects::{read_list_len, read_model_ref, read_om_scalar, ModelRef};
use super::{
    parse_constraint_head, point_dist_2d, ConstraintHead, ConstraintOutcome, DecodeEnv,
    GeomEntityKind, ResolvedConstraintKind,
};

pub(super) const OFFSET_PREFIX_80D8: [u8; 5] = [0x04, 0x00, 0x80, 0xd8, 0x02];
pub(super) const OFFSET_TAG_80D8: [u8; 10] =
    [0x00, 0x01, 0x01, 0x23, 0x26, 0x00, 0x00, 0x00, 0x01, 0x00];
const OFFSET_PREFIX_65: [u8; 4] = [0x04, 0x00, 0x65, 0x02];
const OFFSET_TAG_65: [u8; 9] = [0x00, 0x01, 0x23, 0x26, 0x00, 0x00, 0x00, 0x01, 0x00];
const OFFSET_SCALAR_REL_TOL: f64 = 1.0e-9;

pub(super) struct OffsetConstraintRecord {
    pub(super) object_id: u32,
    pub(super) source_offset: u64,
    pub(super) distance: f64,
    /// `(source_idx, result_idx)` pairs in record order.
    pub(super) pairs: Vec<(usize, usize)>,
}

fn skip_ref_list(bytes: &[u8], at: &mut usize, self_idx: usize) -> Option<usize> {
    if bytes.get(*at) != Some(&0x01) {
        return None;
    }
    *at = at.checked_add(1)?;
    let count = read_list_len(bytes, at)?;
    for _ in 0..count {
        match read_model_ref(bytes, at, self_idx)? {
            ModelRef::Index(_) | ModelRef::Null => {}
        }
    }
    Some(count)
}

fn read_source_chain(bytes: &[u8], at: &mut usize, self_idx: usize) -> Option<BTreeSet<usize>> {
    let _side_count = skip_ref_list(bytes, at, self_idx)?;
    if bytes.get(*at) != Some(&0x01) {
        return None;
    }
    *at = at.checked_add(1)?;
    let count = read_list_len(bytes, at)?;
    let mut sources = BTreeSet::new();
    for _ in 0..count {
        // Class tag ref, start/end params, entity ref, flag byte.
        let _cls = read_model_ref(bytes, at, self_idx)?;
        let _t0 = read_om_scalar(bytes, at)?;
        let _t1 = read_om_scalar(bytes, at)?;
        let ModelRef::Index(src_idx) = read_model_ref(bytes, at, self_idx)? else {
            return None;
        };
        let _flag = *bytes.get(*at)?;
        *at = at.checked_add(1)?;
        sources.insert(src_idx);
    }
    Some(sources)
}

fn read_result_chain(bytes: &[u8], at: &mut usize, self_idx: usize) -> Option<Vec<(usize, usize)>> {
    let _side_count = skip_ref_list(bytes, at, self_idx)?;
    if bytes.get(*at) != Some(&0x01) {
        return None;
    }
    *at = at.checked_add(1)?;
    let count = read_list_len(bytes, at)?;
    let mut pairs = Vec::with_capacity(count);
    for _ in 0..count {
        // Class tag ref, start/end params, result ref, flag, explicit source ref, 3 trailing bytes.
        let _cls = read_model_ref(bytes, at, self_idx)?;
        let _t0 = read_om_scalar(bytes, at)?;
        let _t1 = read_om_scalar(bytes, at)?;
        let ModelRef::Index(dst_idx) = read_model_ref(bytes, at, self_idx)? else {
            return None;
        };
        let _flag1 = *bytes.get(*at)?;
        *at = at.checked_add(1)?;
        let ModelRef::Index(src_idx) = read_model_ref(bytes, at, self_idx)? else {
            return None;
        };
        // Skip the trailing per-item flag triple (`flag2, flag3, flag4`).
        let tail_end = at.checked_add(3)?;
        if tail_end > bytes.len() {
            return None;
        }
        *at = tail_end;
        pairs.push((src_idx, dst_idx));
    }
    Some(pairs)
}

pub(super) fn parse_offset_constraint_record(
    bytes: &[u8],
    self_idx: usize,
    object_id: u32,
    source_offset: u64,
) -> Option<OffsetConstraintRecord> {
    let ConstraintHead { is_dim, after, .. } = parse_constraint_head(bytes, self_idx)?;
    if is_dim {
        return None;
    }
    let (rest, tag, require_equal) = if let Some(rest) = after.strip_prefix(&OFFSET_PREFIX_80D8) {
        (rest, OFFSET_TAG_80D8.as_slice(), true)
    } else {
        let rest = after.strip_prefix(&OFFSET_PREFIX_65)?;
        (rest, OFFSET_TAG_65.as_slice(), true)
    };
    let mut at = 0_usize;
    let s1 = read_om_scalar(rest, &mut at)?;
    let tag_end = at.checked_add(tag.len())?;
    if rest.get(at..tag_end) != Some(tag) {
        return None;
    }
    at = tag_end;
    let s2 = read_om_scalar(rest, &mut at)?;
    let _tol = read_om_scalar(rest, &mut at)?;
    if !s1.is_finite() || !s2.is_finite() || s1 == 0.0 || s2 == 0.0 {
        return None;
    }
    if require_equal && (s1 - s2).abs() > OFFSET_SCALAR_REL_TOL * s1.abs().max(1.0) {
        return None;
    }
    let sources = read_source_chain(rest, &mut at, self_idx)?;
    // Separator between source and result chains: `01 01 <byte>`.
    let sep_end = at.checked_add(3)?;
    let sep = rest.get(at..sep_end)?;
    if sep[0] != 0x01 || sep[1] != 0x01 {
        return None;
    }
    at = sep_end;
    let pairs = read_result_chain(rest, &mut at, self_idx)?;
    if pairs.is_empty() || pairs.iter().any(|(src, _)| !sources.contains(src)) {
        return None;
    }
    Some(OffsetConstraintRecord {
        object_id,
        source_offset,
        distance: s1,
        pairs,
    })
}

fn verify_signed_offset(
    src: &PlanarCurve,
    dst: &PlanarCurve,
    tolerances: &Tolerances,
) -> Option<f64> {
    let lin = tolerances.linear.get();
    match (src, dst) {
        (PlanarCurve::Line { start: s1, end: e1 }, PlanarCurve::Line { start: s2, end: e2 }) => {
            let p1 = s1.get();
            let q1 = e1.get();
            let p2 = s2.get();
            let q2 = e2.get();
            let dx = q1.u - p1.u;
            let dy = q1.v - p1.v;
            let len1 = dx.hypot(dy);
            let ux = q2.u - p2.u;
            let uy = q2.v - p2.v;
            let len2 = ux.hypot(uy);
            if len1 <= lin || len2 <= lin {
                return None;
            }
            let (tx, ty) = (dx / len1, dy / len1);
            // Parallel check.
            let cross = (tx * uy - ty * ux).abs() / len2;
            if cross > tolerances.angular.get().max(1.0e-4) {
                return None;
            }
            // Left normal is (-ty, tx).
            let (nx, ny) = (-ty, tx);
            let d1 = (p2.u - p1.u) * nx + (p2.v - p1.v) * ny;
            let d2 = (q2.u - p1.u) * nx + (q2.v - p1.v) * ny;
            if (d1 - d2).abs() > lin * 2.0 {
                return None;
            }
            Some(0.5 * (d1 + d2))
        }
        (
            PlanarCurve::Circle {
                center: c1,
                radius: r1,
            }
            | PlanarCurve::Arc {
                center: c1,
                radius: r1,
                ..
            },
            PlanarCurve::Circle {
                center: c2,
                radius: r2,
            }
            | PlanarCurve::Arc {
                center: c2,
                radius: r2,
                ..
            },
        ) => {
            let p1: Point2 = c1.get();
            let p2: Point2 = c2.get();
            if point_dist_2d(p1, p2) > lin {
                return None;
            }
            // Left normal of a CCW circle/arc points inward toward the center.
            Some(r1.get() - r2.get())
        }
        _ => None,
    }
}

pub(super) fn decode_offset_constraint(
    env: &DecodeEnv<'_, '_>,
    distance: f64,
    pairs: &[(usize, usize)],
) -> ConstraintOutcome {
    let expected = distance.abs() * env.length_scale;
    if !expected.is_finite() || expected <= 0.0 {
        return ConstraintOutcome::Unread;
    }
    let tol = env.tolerances.linear.get();
    let mut pos_pairs = Vec::new();
    let mut neg_pairs = Vec::new();
    let mut seen_results = BTreeSet::new();
    let mut sources = BTreeSet::new();
    for &(src_idx, dst_idx) in pairs {
        let (Some(src_ent), Some(dst_ent)) = (
            env.geom_entities.get(&src_idx),
            env.geom_entities.get(&dst_idx),
        ) else {
            return ConstraintOutcome::Unread;
        };
        if matches!(src_ent.kind, GeomEntityKind::Point)
            || matches!(dst_ent.kind, GeomEntityKind::Point)
        {
            return ConstraintOutcome::Unread;
        }
        if !seen_results.insert(dst_ent.object_id) || src_ent.object_id == dst_ent.object_id {
            return ConstraintOutcome::Unread;
        }
        sources.insert(src_ent.object_id);
        let Some(signed) = verify_signed_offset(src_ent.curve, dst_ent.curve, env.tolerances)
        else {
            return ConstraintOutcome::Unread;
        };
        if (signed.abs() - expected).abs() > tol {
            return ConstraintOutcome::Unread;
        }
        if signed < 0.0 {
            neg_pairs.push([src_ent.object_id, dst_ent.object_id]);
        } else {
            pos_pairs.push([src_ent.object_id, dst_ent.object_id]);
        }
    }
    if seen_results.iter().any(|r| sources.contains(r))
        || (pos_pairs.is_empty() && neg_pairs.is_empty())
    {
        return ConstraintOutcome::Unread;
    }
    let mut out = Vec::with_capacity(2);
    if !pos_pairs.is_empty() {
        let Some(len) = Length::new(expected) else {
            return ConstraintOutcome::Unread;
        };
        out.push(ResolvedConstraintKind::Offset {
            pairs: pos_pairs,
            distance: len,
        });
    }
    if !neg_pairs.is_empty() {
        let Some(len) = Length::new(-expected) else {
            return ConstraintOutcome::Unread;
        };
        out.push(ResolvedConstraintKind::Offset {
            pairs: neg_pairs,
            distance: len,
        });
    }
    match out.len() {
        1 => out
            .into_iter()
            .next()
            .map_or(ConstraintOutcome::Unread, ConstraintOutcome::Decoded),
        _ => ConstraintOutcome::DecodedMany(out),
    }
}
