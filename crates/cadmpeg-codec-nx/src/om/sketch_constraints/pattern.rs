// SPDX-License-Identifier: Apache-2.0
//! Parser and verifier for entity-list-free non-zero-pitch `(0x27, 0x2a)`
//! sketch pattern records and auxiliary `(0x28, 0x01)` pitch-parameter records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;
use std::f64::consts::TAU;

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::units::Tolerances;

use super::super::model_objects::{read_list_len, read_model_ref, read_om_scalar, ModelRef};
use super::mirror::{MIRROR_PREFIX_65, MIRROR_PREFIX_80D8};
use super::{
    parse_constraint_head, point_dist_2d, ConstraintHead, ConstraintOutcome, DecodeEnv,
    ResolvedConstraintKind, ResolvedConstraintOperand, ResolvedPatternInstance,
    ResolvedPatternLayout,
};

pub(super) const AUX_2801_MARKER: [u8; 7] = [0x28, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00];
pub(super) const AUX_2801_PREFIX_01: [u8; 4] = [0x00, 0x00, 0x01, 0x01];
const AUX_2801_PREFIX_03: [u8; 4] = [0x00, 0x00, 0x03, 0x01];
const AUX_2801_PREFIX_80D8: [u8; 9] = [0x04, 0x00, 0x80, 0xd8, 0x01, 0x00, 0x00, 0x01, 0x01];
const MIN_PATTERN_ROTATION_SIN: f64 = 1.0e-6;
const MIN_PATTERN_PITCH_RAD: f64 = 1.0e-6;

/// One decoded instance row inside a non-zero-pitch `(0x27, 0x2a)` record.
pub(super) struct PatternInstanceRaw {
    pub(super) entities: Vec<usize>,
    pub(super) idx_a: u8,
}

/// Parsed non-zero-pitch `(0x27, 0x2a)` pattern record.
pub(super) struct PatternConstraintRecord {
    pub(super) object_id: u32,
    pub(super) source_offset: u64,
    pub(super) pitch1: f64,
    pub(super) pitch2: f64,
    pub(super) seeds: Vec<usize>,
    pub(super) instances: Vec<PatternInstanceRaw>,
}

fn read_ref_list(bytes: &[u8], at: &mut usize, self_idx: usize) -> Option<Vec<usize>> {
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

pub(super) fn parse_pattern_constraint_record(
    bytes: &[u8],
    self_idx: usize,
    object_id: u32,
    source_offset: u64,
) -> Option<PatternConstraintRecord> {
    let ConstraintHead { is_dim, after, .. } = parse_constraint_head(bytes, self_idx)?;
    if is_dim {
        return None;
    }
    let (rest, is_80d8) = if let Some(rest) = after.strip_prefix(&MIRROR_PREFIX_80D8) {
        (rest, true)
    } else {
        let rest = after.strip_prefix(&MIRROR_PREFIX_65)?;
        (rest, false)
    };
    let mut at = 0_usize;
    let pitch1 = read_om_scalar(rest, &mut at)?;
    let pitch2 = read_om_scalar(rest, &mut at)?;
    if !pitch1.is_finite() || !pitch2.is_finite() || (pitch1 == 0.0 && pitch2 == 0.0) {
        return None;
    }
    let seeds = read_ref_list(rest, &mut at, self_idx)?;
    if seeds.is_empty() || rest.get(at) != Some(&0x01) {
        return None;
    }
    at = at.checked_add(1)?;
    let inst_count = read_list_len(rest, &mut at)?;
    let mut instances = Vec::with_capacity(inst_count);
    for _ in 0..inst_count {
        // Metadata ref preceding the instance entity list.
        match read_model_ref(rest, &mut at, self_idx)? {
            ModelRef::Index(_) => {}
            ModelRef::Null => return None,
        }
        let entities = read_ref_list(rest, &mut at, self_idx)?;
        if entities.len() != seeds.len() {
            return None;
        }
        if rest.get(at) != Some(&0x01) {
            return None;
        }
        at = at.checked_add(1)?;
        let flag_count = read_list_len(rest, &mut at)?;
        if flag_count != seeds.len() {
            return None;
        }
        let flags_end = at.checked_add(flag_count)?;
        let flags = rest.get(at..flags_end)?;
        if flags.iter().any(|&f| f > 1) {
            return None;
        }
        at = flags_end;
        let idx_a = *rest.get(at)?;
        let _idx_b = *rest.get(at.checked_add(1)?)?;
        at = at.checked_add(2)?;
        let sep_len = if is_80d8 { 4_usize } else { 3_usize };
        let sep_end = at.checked_add(sep_len)?;
        let sep = rest.get(at..sep_end)?;
        if sep[0] != 0xff || sep[1] != 0xff || sep[2] != 0x00 || (is_80d8 && sep[3] != 0x00) {
            return None;
        }
        at = sep_end;
        instances.push(PatternInstanceRaw { entities, idx_a });
    }
    Some(PatternConstraintRecord {
        object_id,
        source_offset,
        pitch1,
        pitch2,
        seeds,
        instances,
    })
}

/// Recognizes an auxiliary `(0x28, 0x01)` pitch-parameter record paired with
/// a `(0x27, 0x2a)` pattern record in the same sketch.
pub(super) fn parse_aux_pattern_pitch(bytes: &[u8], self_idx: usize) -> Option<f64> {
    let ConstraintHead { is_dim, after, .. } = parse_constraint_head(bytes, self_idx)?;
    if is_dim {
        return None;
    }
    let rest = after
        .strip_prefix(&AUX_2801_PREFIX_01)
        .or_else(|| after.strip_prefix(&AUX_2801_PREFIX_03))
        .or_else(|| after.strip_prefix(&AUX_2801_PREFIX_80D8))?;
    let mut at = 0_usize;
    let scalar = read_om_scalar(rest, &mut at)?;
    if !scalar.is_finite() {
        return None;
    }
    // Expect `00 01 [01] 28 01 00 00 01 00 00 <model_ref>`.
    let rem = rest.get(at..)?;
    let after_lead = rem
        .strip_prefix(&[0x00, 0x01, 0x01])
        .or_else(|| rem.strip_prefix(&[0x00, 0x01]))?;
    let after_tag = after_lead.strip_prefix(&AUX_2801_MARKER)?;
    let mut ref_at = 0_usize;
    match read_model_ref(after_tag, &mut ref_at, self_idx)? {
        ModelRef::Index(_) => Some(scalar),
        ModelRef::Null => None,
    }
}

fn ang_diff(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(TAU);
    d.min(TAU - d)
}

pub(super) fn curve_anchor(curve: &PlanarCurve) -> Option<Point2> {
    match curve {
        PlanarCurve::Point(p) => Some(p.get()),
        PlanarCurve::Line { start, end } => {
            let (s, e) = (start.get(), end.get());
            Some(Point2 {
                u: 0.5 * (s.u + e.u),
                v: 0.5 * (s.v + e.v),
            })
        }
        PlanarCurve::Circle { center, .. } | PlanarCurve::Arc { center, .. } => Some(center.get()),
        _ => None,
    }
}

pub(super) fn matches_transformed(
    src: &PlanarCurve,
    dst: &PlanarCurve,
    map_pt: impl Fn(Point2) -> Point2,
    rot_angle: f64,
    tolerances: &Tolerances,
) -> bool {
    let lin = tolerances.linear.get();
    let ang = tolerances.angular.get().max(1.0e-4);
    match (src, dst) {
        (PlanarCurve::Point(p), PlanarCurve::Point(q)) => {
            point_dist_2d(map_pt(p.get()), q.get()) <= lin
        }
        (PlanarCurve::Line { start: s1, end: e1 }, PlanarCurve::Line { start: s2, end: e2 }) => {
            let (ms, me) = (map_pt(s1.get()), map_pt(e1.get()));
            let (ds, de) = (s2.get(), e2.get());
            (point_dist_2d(ms, ds) <= lin && point_dist_2d(me, de) <= lin)
                || (point_dist_2d(ms, de) <= lin && point_dist_2d(me, ds) <= lin)
        }
        (
            PlanarCurve::Circle {
                center: c1,
                radius: r1,
            },
            PlanarCurve::Circle {
                center: c2,
                radius: r2,
            },
        ) => point_dist_2d(map_pt(c1.get()), c2.get()) <= lin && (r1.get() - r2.get()).abs() <= lin,
        (
            PlanarCurve::Arc {
                center: c1,
                radius: r1,
                start: a1,
                end: b1,
            },
            PlanarCurve::Arc {
                center: c2,
                radius: r2,
                start: a2,
                end: b2,
            },
        ) => {
            point_dist_2d(map_pt(c1.get()), c2.get()) <= lin
                && (r1.get() - r2.get()).abs() <= lin
                && ang_diff(a1.get() + rot_angle, a2.get()) <= ang
                && ang_diff(b1.get() + rot_angle, b2.get()) <= ang
        }
        _ => false,
    }
}

pub(super) fn infer_rotation_center(p: Point2, q: Point2, theta: f64, tol: f64) -> Option<Point2> {
    let half = 0.5 * theta;
    let s = half.sin();
    if s.abs() < MIN_PATTERN_ROTATION_SIN {
        return None;
    }
    let dx = q.u - p.u;
    let dy = q.v - p.v;
    if dx.hypot(dy) <= tol {
        return None;
    }
    let cot = half.cos() / s;
    let center = Point2 {
        u: 0.5 * (p.u + q.u) - 0.5 * cot * dy,
        v: 0.5 * (p.v + q.v) + 0.5 * cot * dx,
    };
    (center.u.is_finite() && center.v.is_finite()).then_some(center)
}

pub(super) fn rotate_about(p: Point2, center: Point2, theta: f64) -> Point2 {
    let (s, c) = theta.sin_cos();
    let dx = p.u - center.u;
    let dy = p.v - center.v;
    Point2 {
        u: center.u + c * dx - s * dy,
        v: center.v + s * dx + c * dy,
    }
}

fn resolve_entity_curve(
    env: &DecodeEnv<'_, '_>,
    idx: usize,
) -> Option<(ResolvedConstraintOperand, PlanarCurve)> {
    if let Some(ent) = env.geom_entities.get(&idx) {
        return Some((
            ResolvedConstraintOperand::Entity(ent.object_id),
            ent.curve.clone(),
        ));
    }
    if let Some(ent) = env.resolve_point_entity(idx) {
        return Some((
            ResolvedConstraintOperand::Entity(ent.object_id),
            ent.curve.clone(),
        ));
    }
    if let Some(v) = env.vertices.get(&idx) {
        return Some((
            ResolvedConstraintOperand::Vertex(v.object_id),
            PlanarCurve::Point(v.point),
        ));
    }
    None
}

fn find_center_operand(
    env: &DecodeEnv<'_, '_>,
    center: Point2,
    tol: f64,
) -> Option<ResolvedConstraintOperand> {
    if point_dist_2d(center, Point2 { u: 0.0, v: 0.0 }) <= tol {
        return Some(ResolvedConstraintOperand::FrameOrigin);
    }
    for ent in env.geom_entities.values() {
        match ent.curve {
            PlanarCurve::Point(p) if point_dist_2d(center, p.get()) <= tol => {
                return Some(ResolvedConstraintOperand::Entity(ent.object_id));
            }
            _ => {}
        }
    }
    for v in env.vertices.values() {
        if point_dist_2d(center, v.point.get()) <= tol {
            return Some(ResolvedConstraintOperand::Vertex(v.object_id));
        }
    }
    None
}

fn verify_circular_1d(
    env: &DecodeEnv<'_, '_>,
    seed_curves: &[(ResolvedConstraintOperand, PlanarCurve)],
    inst_curves: &[(i32, Vec<(ResolvedConstraintOperand, PlanarCurve)>)],
    pitch1: f64,
) -> Option<(ResolvedConstraintOperand, Angle)> {
    let tol = env.tolerances.linear.get();
    if pitch1.abs() <= MIN_PATTERN_PITCH_RAD || pitch1.abs() >= TAU {
        return None;
    }
    let (first_step, first_inst) = inst_curves.first()?;
    for sign in [1.0_f64, -1.0_f64] {
        let theta = pitch1 * sign;
        let step_theta = theta * f64::from(*first_step);
        let mut center_opt = None;
        for ((_, sc), (_, ic)) in seed_curves.iter().zip(first_inst.iter()) {
            let (Some(p), Some(q)) = (curve_anchor(sc), curve_anchor(ic)) else {
                continue;
            };
            if let Some(c) = infer_rotation_center(p, q, step_theta, tol) {
                center_opt = Some(c);
                break;
            }
        }
        let Some(center) = center_opt else {
            continue;
        };
        let Some(center_op) = find_center_operand(env, center, tol) else {
            continue;
        };
        let ok = inst_curves.iter().all(|(step, ic_list)| {
            let ang = theta * f64::from(*step);
            seed_curves
                .iter()
                .zip(ic_list.iter())
                .all(|((_, sc), (_, ic))| {
                    matches_transformed(
                        sc,
                        ic,
                        |pt| rotate_about(pt, center, ang),
                        ang,
                        env.tolerances,
                    )
                })
        });
        if ok {
            if let Some(angle) = Angle::new(theta) {
                return Some((center_op, angle));
            }
        }
    }
    None
}

fn verify_linear_1d(
    env: &DecodeEnv<'_, '_>,
    seed_curves: &[(ResolvedConstraintOperand, PlanarCurve)],
    inst_curves: &[(i32, Vec<(ResolvedConstraintOperand, PlanarCurve)>)],
    pitch1: f64,
) -> Option<(Angle, PositiveLength)> {
    let tol = env.tolerances.linear.get();
    let expected = pitch1.abs() * env.length_scale;
    if !expected.is_finite() || expected <= tol {
        return None;
    }
    let (first_step, first_inst) = inst_curves.first()?;
    let mut step_vec = None;
    for ((_, sc), (_, ic)) in seed_curves.iter().zip(first_inst.iter()) {
        let (Some(p), Some(q)) = (curve_anchor(sc), curve_anchor(ic)) else {
            continue;
        };
        let du = (q.u - p.u) / f64::from(*first_step);
        let dv = (q.v - p.v) / f64::from(*first_step);
        let mag = du.hypot(dv);
        if (mag - expected).abs() <= tol {
            step_vec = Some((du, dv));
            break;
        }
    }
    let (du, dv) = step_vec?;
    let ok = inst_curves.iter().all(|(step, ic_list)| {
        let su = du * f64::from(*step);
        let sv = dv * f64::from(*step);
        seed_curves
            .iter()
            .zip(ic_list.iter())
            .all(|((_, sc), (_, ic))| {
                matches_transformed(
                    sc,
                    ic,
                    |pt| Point2 {
                        u: pt.u + su,
                        v: pt.v + sv,
                    },
                    0.0,
                    env.tolerances,
                )
            })
    });
    if !ok {
        return None;
    }
    let angle = Angle::new(dv.atan2(du))?;
    let pitch = PositiveLength::new(expected)?;
    Some((angle, pitch))
}

pub(super) fn decode_pattern_constraint(
    env: &DecodeEnv<'_, '_>,
    rec: &PatternConstraintRecord,
) -> ConstraintOutcome {
    if rec.pitch2 != 0.0 || rec.seeds.is_empty() || rec.instances.is_empty() {
        return ConstraintOutcome::Unread;
    }
    let mut seed_curves = Vec::with_capacity(rec.seeds.len());
    let mut used = BTreeSet::new();
    for &idx in &rec.seeds {
        let Some(entry) = resolve_entity_curve(env, idx) else {
            return ConstraintOutcome::Unread;
        };
        if !used.insert(entry.0) {
            return ConstraintOutcome::Unread;
        }
        seed_curves.push(entry);
    }
    let mut inst_curves = Vec::with_capacity(rec.instances.len());
    let mut seen_steps = BTreeSet::new();
    for inst in &rec.instances {
        let step = i32::from(inst.idx_a);
        if step <= 0 || !seen_steps.insert(step) || inst.entities.len() != seed_curves.len() {
            return ConstraintOutcome::Unread;
        }
        let mut ents = Vec::with_capacity(inst.entities.len());
        for &idx in &inst.entities {
            let Some(entry) = resolve_entity_curve(env, idx) else {
                return ConstraintOutcome::Unread;
            };
            if !used.insert(entry.0) {
                return ConstraintOutcome::Unread;
            }
            ents.push(entry);
        }
        inst_curves.push((step, ents));
    }
    let Some(total) = rec.instances.len().checked_add(1) else {
        return ConstraintOutcome::Unread;
    };
    let Ok(count) = u32::try_from(total) else {
        return ConstraintOutcome::Unread;
    };
    let Some(max_step) = inst_curves.iter().map(|(s, _)| *s).max() else {
        return ConstraintOutcome::Unread;
    };
    let Some(expected_count) = max_step.checked_add(1) else {
        return ConstraintOutcome::Unread;
    };
    if max_step <= 0 || u32::try_from(expected_count).ok() != Some(count) {
        return ConstraintOutcome::Unread;
    }
    let layout = if let Some((center, pitch)) =
        verify_circular_1d(env, &seed_curves, &inst_curves, rec.pitch1)
    {
        ResolvedPatternLayout::Circular {
            center,
            pitch,
            count,
        }
    } else if let Some((angle, pitch)) =
        verify_linear_1d(env, &seed_curves, &inst_curves, rec.pitch1)
    {
        ResolvedPatternLayout::Linear {
            angle,
            pitch,
            count,
        }
    } else {
        return ConstraintOutcome::Unread;
    };
    let seeds = seed_curves.into_iter().map(|(op, _)| op).collect();
    let instances = inst_curves
        .into_iter()
        .map(|(index, ents)| ResolvedPatternInstance {
            index,
            entities: ents.into_iter().map(|(op, _)| op).collect(),
        })
        .collect();
    ConstraintOutcome::Decoded(ResolvedConstraintKind::Pattern {
        seeds,
        layout,
        instances,
    })
}
