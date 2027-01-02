// SPDX-License-Identifier: Apache-2.0
//! Curve decoding for JSON `SketchCurves.Data` and legacy typed curve tables.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EllipseAxes, EntityDefinition, EntityForm, EntityRole, InterpolatedSpline,
    Planar, PlanarCurve, SketchEntity, SplineHandle,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint2, UnitVector2};
use serde_json::Value;

use crate::history::value::METRES_TO_MM;

use super::ids;

pub(super) const EPS_LEN_MM: f64 = 1e-9;
const EPS_RADIUS_TOL_MM: f64 = 1e-3;
const EPS_UNIT_VEC: f64 = 1e-12;
// resource-cap: MAX_DEGREE = 1
const MAX_DEGREE: usize = 9;
// resource-cap: MAX_NURBS_ITEMS = 2
const MAX_NURBS_ITEMS: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CurveWarning {
    PeriodicUnrolled,
    PeriodicFlagUnreadable,
    EllipseUnverified,
    SplineMagnitudeOmitted(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CurveKind {
    Line,
    Arc,
    Circle,
    Nurbs,
    Interpolated,
    Ellipse { radii_swapped: bool },
}

#[derive(Debug, Clone)]
pub(super) struct DecodedCurve {
    pub(super) key: String,
    pub(super) entity_id: SketchEntityId,
    pub(super) kind: CurveKind,
    pub(super) entity: SketchEntity<Planar>,
    pub(super) points: Vec<PointRecord>,
    pub(super) fit_helpers: Vec<SketchEntity<Planar>>,
    pub(super) pre_emitted_helpers: Vec<(String, SketchEntityId)>,
    pub(super) warnings: Vec<CurveWarning>,
}

#[derive(Debug, Clone)]
pub(super) struct PointRecord {
    pub(super) key: String,
    pub(super) curve_entity: SketchEntityId,
    pub(super) role: DefiningRole,
    pub(super) pos_mm: FinitePoint2,
}

#[derive(Debug)]
pub(super) enum CurveDecodeError {
    Unreadable(String),
    Unsupported(String),
}

struct CurveBuildOut {
    points: Vec<PointRecord>,
    fit_helpers: Vec<SketchEntity<Planar>>,
    pre_emitted_helpers: Vec<(String, SketchEntityId)>,
    warnings: Vec<CurveWarning>,
}

pub(super) fn mm_from_m(value_m: f64) -> Option<f64> {
    let mm = value_m * METRES_TO_MM;
    mm.is_finite().then_some(mm)
}

pub(super) fn finite_point2_mm(value: &Value) -> Option<(Option<String>, FinitePoint2)> {
    let obj = value.as_object()?;
    let x = obj.get("x")?.as_f64().and_then(mm_from_m)?;
    let y = obj.get("y")?.as_f64().and_then(mm_from_m)?;
    let pt = FinitePoint2::new(Point2::new(x, y))?;
    let key = ids::field_id_key(obj, "id");
    Some((key, pt))
}

fn unit_vector2(dx: f64, dy: f64) -> Option<UnitVector2> {
    if !dx.is_finite() || !dy.is_finite() {
        return None;
    }
    let len = dx.hypot(dy);
    if !len.is_finite() || len <= EPS_UNIT_VEC {
        return None;
    }
    UnitVector2::new([dx / len, dy / len])
}

pub(super) fn decode_json_curve(
    controller_key: &str,
    sketch_id: &SketchId,
    curve_key: &str,
    json: &Value,
    construction: Option<bool>,
    missing_reference: bool,
) -> Result<DecodedCurve, CurveDecodeError> {
    let obj = json
        .as_object()
        .ok_or_else(|| CurveDecodeError::Unreadable("curve Data JSON is not an object".into()))?;
    let curve_type = obj
        .get("type")
        .and_then(Value::as_i64)
        .ok_or_else(|| CurveDecodeError::Unreadable("curve Data JSON lacks integer type".into()))?;

    let entity_id = ids::entity_id(controller_key, "c", curve_key);
    let mut out = CurveBuildOut {
        points: Vec::new(),
        fit_helpers: Vec::new(),
        pre_emitted_helpers: Vec::new(),
        warnings: Vec::new(),
    };

    let (kind, definition) = match curve_type {
        0 => decode_line(obj, &entity_id, &mut out.points)?,
        1 => decode_arc(obj, &entity_id, &mut out.points)?,
        2 => decode_circle(obj, &entity_id, &mut out.points)?,
        3 => decode_nurbs(obj, &entity_id, &mut out)?,
        4 => decode_fit_spline(
            controller_key,
            sketch_id,
            curve_key,
            obj,
            &entity_id,
            &mut out,
        )?,
        5 => {
            out.warnings.push(CurveWarning::EllipseUnverified);
            decode_ellipse(obj, &entity_id, &mut out.points)?
        }
        other => {
            return Err(CurveDecodeError::Unsupported(format!(
                "unsupported Shapr3D sketch curve type {other}"
            )));
        }
    };

    let mut native_options: NativeOptions = BTreeMap::new();
    if missing_reference {
        native_options.insert(
            cadmpeg_ir::codec_name!("shapr3d:missing_reference"),
            NativeOption::Bool(Dimension::Literal(true)),
        );
    }

    let entity = SketchEntity {
        construction,
        native_options,
        ..SketchEntity::new(entity_id.clone(), sketch_id.clone(), definition)
    };

    Ok(DecodedCurve {
        key: curve_key.to_owned(),
        entity_id,
        kind,
        entity,
        points: out.points,
        fit_helpers: out.fit_helpers,
        pre_emitted_helpers: out.pre_emitted_helpers,
        warnings: out.warnings,
    })
}

fn push_point(
    points: &mut Vec<PointRecord>,
    curve_entity: &SketchEntityId,
    role: DefiningRole,
    key: Option<String>,
    pos_mm: FinitePoint2,
) {
    if let Some(key) = key {
        points.push(PointRecord {
            key,
            curve_entity: curve_entity.clone(),
            role,
            pos_mm,
        });
    }
}

fn require_point(
    obj: &serde_json::Map<String, Value>,
    curve: &str,
    field: &str,
) -> Result<(Option<String>, FinitePoint2), CurveDecodeError> {
    obj.get(field).and_then(finite_point2_mm).ok_or_else(|| {
        CurveDecodeError::Unreadable(format!("{curve} missing finite {field} point"))
    })
}

fn decode_line(
    obj: &serde_json::Map<String, Value>,
    entity_id: &SketchEntityId,
    points: &mut Vec<PointRecord>,
) -> Result<(CurveKind, EntityDefinition<Planar>), CurveDecodeError> {
    let (sk, start) = require_point(obj, "line", "start")?;
    let (ek, end) = require_point(obj, "line", "end")?;
    let dx = end.get().u - start.get().u;
    let dy = end.get().v - start.get().v;
    if dx.hypot(dy) <= EPS_LEN_MM {
        return Err(CurveDecodeError::Unreadable("line has zero length".into()));
    }
    push_point(points, entity_id, DefiningRole::Start, sk, start);
    push_point(points, entity_id, DefiningRole::End, ek, end);
    Ok((
        CurveKind::Line,
        EntityDefinition::Free(PlanarCurve::Line { start, end }),
    ))
}

fn decode_arc(
    obj: &serde_json::Map<String, Value>,
    entity_id: &SketchEntityId,
    points: &mut Vec<PointRecord>,
) -> Result<(CurveKind, EntityDefinition<Planar>), CurveDecodeError> {
    let (ck, center) = require_point(obj, "arc", "center")?;
    let (sk, start_pt) = require_point(obj, "arc", "start")?;
    let (ek, end_pt) = require_point(obj, "arc", "end")?;
    let curve = make_arc_curve(center, start_pt, end_pt)?;
    push_point(points, entity_id, DefiningRole::Center, ck, center);
    push_point(points, entity_id, DefiningRole::Start, sk, start_pt);
    push_point(points, entity_id, DefiningRole::End, ek, end_pt);
    Ok((CurveKind::Arc, EntityDefinition::Free(curve)))
}

pub(super) fn make_arc_curve(
    center: FinitePoint2,
    start_pt: FinitePoint2,
    end_pt: FinitePoint2,
) -> Result<PlanarCurve, CurveDecodeError> {
    let c = center.get();
    let s = start_pt.get();
    let e = end_pt.get();
    let r_start = (s.u - c.u).hypot(s.v - c.v);
    let r_end = (e.u - c.u).hypot(e.v - c.v);
    if !r_start.is_finite() || !r_end.is_finite() || r_start <= EPS_LEN_MM {
        return Err(CurveDecodeError::Unreadable(
            "arc has non-positive or non-finite radius".into(),
        ));
    }
    if (r_start - r_end).abs() > EPS_RADIUS_TOL_MM.max(r_start * 1e-4) {
        return Err(CurveDecodeError::Unreadable(
            "arc start and end radii disagree".into(),
        ));
    }
    let radius = PositiveLength::new(r_start)
        .ok_or_else(|| CurveDecodeError::Unreadable("arc radius rejected".into()))?;
    let start = Angle::new((s.v - c.v).atan2(s.u - c.u))
        .ok_or_else(|| CurveDecodeError::Unreadable("arc start angle not finite".into()))?;
    let end = Angle::new((e.v - c.v).atan2(e.u - c.u))
        .ok_or_else(|| CurveDecodeError::Unreadable("arc end angle not finite".into()))?;
    Ok(PlanarCurve::Arc {
        center,
        radius,
        start,
        end,
    })
}

fn decode_circle(
    obj: &serde_json::Map<String, Value>,
    entity_id: &SketchEntityId,
    points: &mut Vec<PointRecord>,
) -> Result<(CurveKind, EntityDefinition<Planar>), CurveDecodeError> {
    let (ck, center) = require_point(obj, "circle", "center")?;
    let radius_mm = obj
        .get("radius")
        .and_then(Value::as_f64)
        .and_then(mm_from_m)
        .and_then(PositiveLength::new)
        .ok_or_else(|| {
            CurveDecodeError::Unreadable("circle missing positive finite radius".into())
        })?;
    push_point(points, entity_id, DefiningRole::Center, ck, center);
    Ok((
        CurveKind::Circle,
        EntityDefinition::Free(PlanarCurve::Circle {
            center,
            radius: radius_mm,
        }),
    ))
}

pub(super) type DecodedNurbs = (PcurveNurbs, Vec<(Option<String>, FinitePoint2)>, bool, bool);

pub(super) fn decode_nurbs_value(
    obj: &serde_json::Map<String, Value>,
    poles_field: &str,
) -> Result<DecodedNurbs, CurveDecodeError> {
    let raw_poles = obj
        .get(poles_field)
        .and_then(Value::as_array)
        .ok_or_else(|| CurveDecodeError::Unreadable("NURBS missing control points".into()))?;
    if raw_poles.len() > MAX_NURBS_ITEMS {
        return Err(CurveDecodeError::Unreadable(
            "NURBS control point count exceeds cap".into(),
        ));
    }
    let mut named_poles = Vec::with_capacity(raw_poles.len());
    for entry in raw_poles {
        named_poles.push(finite_point2_mm(entry).ok_or_else(|| {
            CurveDecodeError::Unreadable("NURBS control point is invalid".into())
        })?);
    }

    let degree_u64 = obj
        .get("degree")
        .and_then(Value::as_u64)
        .ok_or_else(|| CurveDecodeError::Unreadable("NURBS missing degree".into()))?;
    let degree = usize::try_from(degree_u64)
        .ok()
        .filter(|d| (1..=MAX_DEGREE).contains(d))
        .ok_or_else(|| CurveDecodeError::Unsupported("NURBS degree outside 1..=9".into()))?;
    let degree_u32 = u32::try_from(degree)
        .map_err(|_| CurveDecodeError::Unsupported("NURBS degree overflows u32".into()))?;

    let mut weights = parse_weights(obj.get("weights"), named_poles.len())?;
    let (distinct, mults) = parse_knots_and_mults(obj, degree)?;

    let (periodic, periodic_unreadable) = match obj.get("periodic") {
        None | Some(Value::Null) => (false, false),
        Some(raw) => match raw.as_bool() {
            Some(b) => (b, false),
            None => (false, true),
        },
    };
    let mut poles: Vec<FinitePoint2> = named_poles.iter().map(|(_, p)| *p).collect();
    let knots = if periodic {
        unroll_periodic(&mut poles, &mut weights, degree, &distinct, &mults)?
    } else {
        expand_knots(&distinct, &mults)?
    };

    let nurbs = PcurveNurbs::from_lanes(degree_u32, knots, poles, weights, false)
        .map_err(|err| CurveDecodeError::Unreadable(format!("invalid NURBS curve: {err}")))?;
    Ok((nurbs, named_poles, periodic, periodic_unreadable))
}

fn parse_weights(
    raw: Option<&Value>,
    pole_count: usize,
) -> Result<Option<Vec<f64>>, CurveDecodeError> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return Ok(None);
    };
    if arr.is_empty() {
        return Ok(None);
    }
    if arr.len() != pole_count {
        return Err(CurveDecodeError::Unreadable(
            "NURBS weight count does not match control point count".into(),
        ));
    }
    let mut out = Vec::with_capacity(arr.len());
    for entry in arr {
        let weight = entry
            .as_f64()
            .filter(|w| w.is_finite() && *w > 0.0)
            .ok_or_else(|| {
                CurveDecodeError::Unreadable("NURBS weight is not finite and positive".into())
            })?;
        out.push(weight);
    }
    Ok(Some(out))
}

fn parse_knots_and_mults(
    obj: &serde_json::Map<String, Value>,
    degree: usize,
) -> Result<(Vec<f64>, Vec<usize>), CurveDecodeError> {
    let raw_knots = obj
        .get("knots")
        .and_then(Value::as_array)
        .ok_or_else(|| CurveDecodeError::Unreadable("NURBS missing knots".into()))?;
    let raw_mults = obj
        .get("multiplicities")
        .and_then(Value::as_array)
        .ok_or_else(|| CurveDecodeError::Unreadable("NURBS missing multiplicities".into()))?;
    if raw_knots.is_empty()
        || raw_knots.len() != raw_mults.len()
        || raw_knots.len() > MAX_NURBS_ITEMS
    {
        return Err(CurveDecodeError::Unreadable(
            "NURBS knots/multiplicities length mismatch or cap exceeded".into(),
        ));
    }
    let max_mult = degree
        .checked_add(1)
        .ok_or_else(|| CurveDecodeError::Unreadable("NURBS degree overflow".into()))?;
    let mut distinct = Vec::with_capacity(raw_knots.len());
    let mut mults = Vec::with_capacity(raw_mults.len());
    for (k, m) in raw_knots.iter().zip(raw_mults) {
        let kv = k
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or_else(|| CurveDecodeError::Unreadable("NURBS knot is not finite".into()))?;
        let mv = m
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .filter(|&v| v > 0 && v <= max_mult)
            .ok_or_else(|| {
                CurveDecodeError::Unreadable("NURBS multiplicity outside 1..=degree+1".into())
            })?;
        if let Some(&prev) = distinct.last() {
            if kv <= prev {
                return Err(CurveDecodeError::Unreadable(
                    "NURBS distinct knots are not strictly increasing".into(),
                ));
            }
        }
        distinct.push(kv);
        mults.push(mv);
    }
    Ok((distinct, mults))
}

fn expand_knots(distinct: &[f64], mults: &[usize]) -> Result<Vec<f64>, CurveDecodeError> {
    let mut total = 0_usize;
    for &m in mults {
        total = total
            .checked_add(m)
            .ok_or_else(|| CurveDecodeError::Unreadable("NURBS knot count overflow".into()))?;
        if total > MAX_NURBS_ITEMS {
            return Err(CurveDecodeError::Unreadable(
                "NURBS expanded knot vector exceeds cap".into(),
            ));
        }
    }
    let mut knots = Vec::with_capacity(total);
    for (&k, &m) in distinct.iter().zip(mults) {
        knots.extend(std::iter::repeat_n(k, m));
    }
    Ok(knots)
}

fn unroll_periodic(
    poles: &mut Vec<FinitePoint2>,
    weights: &mut Option<Vec<f64>>,
    degree: usize,
    distinct: &[f64],
    mults: &[usize],
) -> Result<Vec<f64>, CurveDecodeError> {
    let (Some(&first), Some(&last)) = (distinct.first(), distinct.last()) else {
        return Err(CurveDecodeError::Unsupported(
            "periodic NURBS has empty knots".into(),
        ));
    };
    let period = last - first;
    if !period.is_finite() || period <= 0.0 {
        return Err(CurveDecodeError::Unsupported(
            "periodic NURBS has non-positive period".into(),
        ));
    }
    let flat = expand_knots(distinct, mults)?;
    let (Some(&first_m), Some(&last_m)) = (mults.first(), mults.last()) else {
        return Err(CurveDecodeError::Unsupported(
            "periodic NURBS has empty multiplicities".into(),
        ));
    };
    let end = flat
        .len()
        .checked_sub(last_m)
        .filter(|&e| e >= first_m)
        .ok_or_else(|| {
            CurveDecodeError::Unsupported("periodic NURBS multiplicity exceeds knots".into())
        })?;
    let mut base: Vec<f64> = std::iter::repeat_n(first, first_m)
        .chain(flat[first_m..end].iter().copied())
        .collect();
    if base.len() != poles.len() || base.is_empty() {
        return Err(CurveDecodeError::Unsupported(
            "periodic NURBS base knot count does not match pole count".into(),
        ));
    }
    let n = base.len();
    let cap = degree
        .checked_mul(2)
        .and_then(|d| n.checked_add(d))
        .and_then(|d| d.checked_add(1))
        .ok_or_else(|| CurveDecodeError::Unsupported("periodic NURBS knot cap overflow".into()))?;
    let mut extended = Vec::with_capacity(cap);
    for k in (1..=degree).rev() {
        let rem = k
            .checked_rem(n)
            .ok_or_else(|| CurveDecodeError::Unsupported("periodic NURBS wrap overflow".into()))?;
        let idx = if rem == 0 {
            0
        } else {
            n.checked_sub(rem).ok_or_else(|| {
                CurveDecodeError::Unsupported("periodic NURBS wrap overflow".into())
            })?
        };
        let km1 = k
            .checked_sub(1)
            .ok_or_else(|| CurveDecodeError::Unsupported("periodic NURBS wrap underflow".into()))?;
        let wraps_idx = km1
            .checked_div(n)
            .and_then(|q| q.checked_add(1))
            .ok_or_else(|| CurveDecodeError::Unsupported("periodic NURBS wrap overflow".into()))?;
        let wraps =
            f64::from(u32::try_from(wraps_idx).map_err(|_| {
                CurveDecodeError::Unsupported("periodic NURBS wrap overflow".into())
            })?);
        let base_knot = *base.get(idx).ok_or_else(|| {
            CurveDecodeError::Unsupported("periodic NURBS base index invalid".into())
        })?;
        extended.push(base_knot - period * wraps);
    }
    extended.append(&mut base);
    for k in 0..=degree {
        let wraps_idx = k
            .checked_div(n)
            .and_then(|q| q.checked_add(1))
            .ok_or_else(|| CurveDecodeError::Unsupported("periodic NURBS wrap overflow".into()))?;
        let wraps =
            f64::from(u32::try_from(wraps_idx).map_err(|_| {
                CurveDecodeError::Unsupported("periodic NURBS wrap overflow".into())
            })?);
        let rem = k
            .checked_rem(n)
            .ok_or_else(|| CurveDecodeError::Unsupported("periodic NURBS wrap overflow".into()))?;
        let slot = degree
            .checked_add(rem)
            .ok_or_else(|| CurveDecodeError::Unsupported("periodic NURBS wrap overflow".into()))?;
        let knot = *extended.get(slot).ok_or_else(|| {
            CurveDecodeError::Unsupported("periodic NURBS extended index invalid".into())
        })?;
        extended.push(knot + period * wraps);
    }
    let repeat = degree.min(poles.len());
    poles.extend_from_within(..repeat);
    if let Some(w) = weights.as_mut() {
        w.extend_from_within(..repeat.min(w.len()));
    }
    Ok(extended)
}

fn decode_nurbs(
    obj: &serde_json::Map<String, Value>,
    entity_id: &SketchEntityId,
    out: &mut CurveBuildOut,
) -> Result<(CurveKind, EntityDefinition<Planar>), CurveDecodeError> {
    let (nurbs, named_poles, periodic, periodic_unreadable) =
        decode_nurbs_value(obj, "controlPoints")?;
    if periodic_unreadable {
        out.warnings.push(CurveWarning::PeriodicFlagUnreadable);
    }
    if periodic {
        out.warnings.push(CurveWarning::PeriodicUnrolled);
    }
    for (idx, (pk, pos)) in named_poles.into_iter().enumerate() {
        let role_idx = u32::try_from(idx)
            .map_err(|_| CurveDecodeError::Unreadable("NURBS pole index overflows u32".into()))?;
        push_point(
            &mut out.points,
            entity_id,
            DefiningRole::Pole(role_idx),
            pk,
            pos,
        );
    }
    Ok((
        CurveKind::Nurbs,
        EntityDefinition::Free(PlanarCurve::Nurbs(nurbs)),
    ))
}

fn decode_fit_spline(
    controller_key: &str,
    sketch_id: &SketchId,
    curve_key: &str,
    obj: &serde_json::Map<String, Value>,
    entity_id: &SketchEntityId,
    out: &mut CurveBuildOut,
) -> Result<(CurveKind, EntityDefinition<Planar>), CurveDecodeError> {
    let raw_fit = obj
        .get("interpolatingPoints")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            CurveDecodeError::Unreadable("fit spline missing interpolatingPoints".into())
        })?;
    if raw_fit.len() < 2 || raw_fit.len() > MAX_NURBS_ITEMS {
        return Err(CurveDecodeError::Unreadable(
            "fit spline interpolatingPoints count invalid".into(),
        ));
    }
    let (nurbs, _, periodic, periodic_unreadable) =
        decode_nurbs_value(obj, "controlPointPositions")?;
    if periodic_unreadable {
        out.warnings.push(CurveWarning::PeriodicFlagUnreadable);
    }
    if periodic {
        out.warnings.push(CurveWarning::PeriodicUnrolled);
    }
    let degree = NonZeroU32::new(nurbs.degree());
    let closed = obj.get("periodic").and_then(Value::as_bool);

    let mut handles = BTreeMap::new();
    let mut omitted_magnitudes = 0_usize;
    if let Some(dvs) = obj.get("derivativeVectors").and_then(Value::as_array) {
        for (idx, dv) in dvs.iter().enumerate() {
            let Some(dobj) = dv.as_object() else {
                continue;
            };
            if dobj.get("forced").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let (Some(dx), Some(dy)) = (
                dobj.get("x").and_then(Value::as_f64),
                dobj.get("y").and_then(Value::as_f64),
            ) else {
                continue;
            };
            if let (Some(idx_u32), Some(dir)) = (u32::try_from(idx).ok(), unit_vector2(dx, dy)) {
                omitted_magnitudes = omitted_magnitudes.checked_add(1).ok_or_else(|| {
                    CurveDecodeError::Unreadable("fit spline handle count overflows usize".into())
                })?;
                handles.insert(
                    idx_u32,
                    SplineHandle {
                        direction: Some(dir),
                        ..SplineHandle::new()
                    },
                );
            }
        }
    }
    if omitted_magnitudes > 0 {
        out.warnings
            .push(CurveWarning::SplineMagnitudeOmitted(omitted_magnitudes));
    }

    for (idx, entry) in raw_fit.iter().enumerate() {
        let (pk, pos) = finite_point2_mm(entry).ok_or_else(|| {
            CurveDecodeError::Unreadable("fit spline interpolating point invalid".into())
        })?;
        let idx_u32 = u32::try_from(idx).map_err(|_| {
            CurveDecodeError::Unreadable("fit spline point index overflows u32".into())
        })?;
        let helper_key = pk
            .clone()
            .unwrap_or_else(|| format!("{curve_key}-fit-{idx_u32}"));
        let helper_id = ids::entity_id(controller_key, "fp", &helper_key);
        out.fit_helpers.push(SketchEntity {
            roles: vec![EntityRole {
                of: entity_id.clone(),
                role: DefiningRole::Fit(idx_u32),
            }],
            ..SketchEntity::new(
                helper_id.clone(),
                sketch_id.clone(),
                EntityDefinition::Free(PlanarCurve::Point(pos)),
            )
        });
        if let Some(ref pk_val) = pk {
            out.pre_emitted_helpers.push((pk_val.clone(), helper_id));
        }
        push_point(
            &mut out.points,
            entity_id,
            DefiningRole::Fit(idx_u32),
            pk,
            pos,
        );
    }

    Ok((
        CurveKind::Interpolated,
        EntityDefinition::Defined {
            form: Box::new(EntityForm::Interpolated(InterpolatedSpline {
                degree,
                closed,
                handles,
                ..InterpolatedSpline::new()
            })),
            solved: Some(PlanarCurve::Nurbs(nurbs)),
        },
    ))
}

fn decode_ellipse(
    obj: &serde_json::Map<String, Value>,
    entity_id: &SketchEntityId,
    points: &mut Vec<PointRecord>,
) -> Result<(CurveKind, EntityDefinition<Planar>), CurveDecodeError> {
    let (ck, center) = require_point(obj, "ellipse", "center")?;
    let dir_obj = obj
        .get("direction")
        .and_then(Value::as_object)
        .ok_or_else(|| CurveDecodeError::Unreadable("ellipse missing direction".into()))?;
    let dx = dir_obj
        .get("x")
        .and_then(Value::as_f64)
        .ok_or_else(|| CurveDecodeError::Unreadable("ellipse missing direction.x".into()))?;
    let dy = dir_obj
        .get("y")
        .and_then(Value::as_f64)
        .ok_or_else(|| CurveDecodeError::Unreadable("ellipse missing direction.y".into()))?;
    let first_dir = unit_vector2(dx, dy)
        .ok_or_else(|| CurveDecodeError::Unreadable("ellipse direction is degenerate".into()))?;
    let r1_mm = obj
        .get("majorRadius")
        .and_then(Value::as_f64)
        .and_then(mm_from_m)
        .filter(|r| *r > EPS_LEN_MM)
        .ok_or_else(|| CurveDecodeError::Unreadable("ellipse majorRadius invalid".into()))?;
    let r2_mm = obj
        .get("minorRadius")
        .and_then(Value::as_f64)
        .and_then(mm_from_m)
        .filter(|r| *r > EPS_LEN_MM)
        .ok_or_else(|| CurveDecodeError::Unreadable("ellipse minorRadius invalid".into()))?;

    let axes = EllipseAxes::new(dy.atan2(dx), [r1_mm, r2_mm]);
    let radii_swapped = axes.is_minor_first();
    let ordered = axes.major_first();
    let major = axes.major_direction(first_dir);
    let major_len = PositiveLength::new(ordered.radii[0])
        .ok_or_else(|| CurveDecodeError::Unreadable("ellipse major radius rejected".into()))?;
    let minor_len = PositiveLength::new(ordered.radii[1])
        .ok_or_else(|| CurveDecodeError::Unreadable("ellipse minor radius rejected".into()))?;

    push_point(points, entity_id, DefiningRole::Center, ck, center);
    Ok((
        CurveKind::Ellipse { radii_swapped },
        EntityDefinition::Free(PlanarCurve::Ellipse {
            center,
            major,
            radii: [major_len, minor_len],
            range: None,
        }),
    ))
}

pub(super) fn ccw_sweep(from: f64, to: f64) -> f64 {
    f64::rem_euclid(to - from, std::f64::consts::TAU)
}

pub(super) fn orient_legacy_arc_ccw(
    center: FinitePoint2,
    start: FinitePoint2,
    mid: FinitePoint2,
    end: FinitePoint2,
) -> (FinitePoint2, FinitePoint2) {
    let angle = |p: FinitePoint2| (p.get().v - center.get().v).atan2(p.get().u - center.get().u);
    let a0 = angle(start);
    let am = angle(mid);
    let a1 = angle(end);
    if ccw_sweep(a0, am) <= ccw_sweep(a0, a1) {
        (start, end)
    } else {
        (end, start)
    }
}
