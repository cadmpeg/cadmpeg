// SPDX-License-Identifier: Apache-2.0
//! Geometry of the exact edge revisions selected by matching attributes.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::HashMap;

use cadmpeg_asm::{
    brep::geometry::record_reversed,
    nurbs::{
        proc_curve::{procedural_curve_resolving_refs, ProceduralCurveConstruction},
        toks::SubtypeTable,
    },
    sab::{Record, Token},
};
use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::eval::decode::{curve_tangent, nurbs_curve_point_at};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::UnitVector3;

use super::historical::EdgeKey;
use super::{EdgeName, Selector};
use crate::units::{point_mm, MM_PER_CM};

use crate::units::{EPS_COARSE, EPS_EXACT, EPS_POINT_MM};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EdgeGeometry {
    pub(crate) start: FinitePoint3,
    pub(crate) end: FinitePoint3,
    pub(crate) interior: FinitePoint3,
    pub(crate) tangent: UnitVector3,
}

impl EdgeGeometry {
    pub(in crate::feature) fn same_as(&self, other: &Self) -> bool {
        let near =
            |a: FinitePoint3, b: FinitePoint3| a.as_raw().distance(*b.as_raw()) <= EPS_POINT_MM;
        let (a, b) = (self.tangent.as_raw(), other.tangent.as_raw());
        near(self.start, other.start)
            && near(self.end, other.end)
            && near(self.interior, other.interior)
            && (a.x - b.x).abs() <= EPS_COARSE
            && (a.y - b.y).abs() <= EPS_COARSE
            && (a.z - b.z).abs() <= EPS_COARSE
    }
}

fn position(record: &Record) -> Option<FinitePoint3> {
    if crate::feature::naming_attribute::record_head(record) != "point" {
        return None;
    }
    let Token::Position([x, y, z]) = record.chunk(3)? else {
        return None;
    };
    FinitePoint3::new(point_mm(&[*x, *y, *z]))
}

fn endpoints(
    edge: &Record,
    records: &HashMap<i64, &Record>,
) -> Option<(FinitePoint3, FinitePoint3)> {
    if !super::is_edge(edge) {
        return None;
    }
    let endpoint = |slot| {
        let vertex = records.get(&edge.ref_at(slot)?)?;
        if !matches!(
            crate::feature::naming_attribute::record_head(vertex),
            "vertex" | "tvertex"
        ) {
            return None;
        }
        position(records.get(&vertex.ref_at(5)?)?)
    };
    Some((endpoint(3)?, endpoint(5)?))
}

fn vertex_tolerance(edge: &Record, records: &HashMap<i64, &Record>, slot: usize) -> f64 {
    let stored = (|| {
        let vertex = records.get(&edge.ref_at(slot)?)?;
        if crate::feature::naming_attribute::record_head(vertex) != "tvertex" {
            return None;
        }
        let Token::Double(tolerance) = vertex.chunk(8)? else {
            return None;
        };
        (tolerance.is_finite() && *tolerance > 0.0).then_some(tolerance * MM_PER_CM)
    })();
    stored.map_or(EPS_POINT_MM, |tolerance| tolerance.max(EPS_POINT_MM))
}

pub(super) fn revision(
    ctx: &DecodeContext<'_>,
    edge: &Record,
    records: &HashMap<i64, &Record>,
    subtypes: &SubtypeTable,
) -> Result<Option<(EdgeGeometry, bool)>, CodecError> {
    let Some(carrier) = edge.ref_at(8).and_then(|index| records.get(&index)) else {
        return Ok(None);
    };
    Ok(
        match crate::feature::naming_attribute::record_head(carrier) {
            "straight" => line(edge, records).map(|geometry| (geometry, false)),
            "ellipse" => ellipse(edge, records).map(|geometry| (geometry, false)),
            "intcurve" => spline(ctx, edge, records, subtypes)?,
            _ => None,
        },
    )
}

fn ellipse_range(curve: &Record) -> Option<(Option<f64>, Option<f64>)> {
    let mut slot: usize = 7;
    let mut ends = [None, None];
    if curve.chunk_len() == slot {
        return Some((None, None));
    }
    for end in &mut ends {
        match curve.chunk(slot)? {
            Token::False => slot = slot.checked_add(1)?,
            Token::True => {
                let Token::Double(value) = curve.chunk(slot.checked_add(1)?)? else {
                    return None;
                };
                if !value.is_finite() {
                    return None;
                }
                *end = Some(*value);
                slot = slot.checked_add(2)?;
            }
            _ => return None,
        }
    }
    if slot != curve.chunk_len() || matches!(ends, [Some(low), Some(high)] if low > high) {
        return None;
    }
    Some((ends[0], ends[1]))
}

fn spline(
    ctx: &DecodeContext<'_>,
    edge: &Record,
    records: &HashMap<i64, &Record>,
    subtypes: &SubtypeTable,
) -> Result<Option<(EdgeGeometry, bool)>, CodecError> {
    let Some(((start, end), carrier)) =
        endpoints(edge, records).zip(edge.ref_at(8).and_then(|index| records.get(&index)))
    else {
        return Ok(None);
    };
    let near = |a: FinitePoint3, b: FinitePoint3, tolerance: f64| {
        a.as_raw().distance(*b.as_raw()) <= tolerance
    };
    if near(start, end, EPS_POINT_MM)
        || crate::feature::naming_attribute::record_head(carrier) != "intcurve"
    {
        return Ok(None);
    }
    let decoded = match procedural_curve_resolving_refs(ctx, &carrier.tokens, subtypes) {
        Some(Ok(decoded)) => decoded,
        Some(Err(error @ CodecError::ResourceLimit(_))) => return Err(error),
        Some(Err(_)) | None => return Ok(None),
    };
    let exact = matches!(decoded.construction, ProceduralCurveConstruction::Exact);
    let fit = match decoded.cache_fit_tolerance {
        Some(fit) if exact && fit == 0.0 => 0.0,
        Some(fit) if !exact && fit.is_finite() && fit > 0.0 => fit,
        _ => return Ok(None),
    };
    let edge_reversed = match edge.chunk(9) {
        Some(Token::False) => false,
        Some(Token::True) => true,
        _ => return Ok(None),
    };
    let sign = if record_reversed(carrier) == edge_reversed {
        1.0
    } else {
        -1.0
    };
    let (Some(Token::Double(first)), Some(Token::Double(last))) = (edge.chunk(4), edge.chunk(6))
    else {
        return Ok(None);
    };
    if !(first.is_finite() && last.is_finite() && first < last) {
        return Ok(None);
    }
    let Some([low, high]) = nurbs_curve_parameter_domain(&decoded.curve)
        .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
    else {
        return Ok(None);
    };
    let within = |u: f64| (low..=high).contains(&u);
    let (u_first, u_last) = (sign * first, sign * last);
    if !(within(u_first) && within(u_last))
        || (decoded.curve.periodic() && last - first >= high - low)
    {
        return Ok(None);
    }
    let at = |u: f64| finite_or_refusal(nurbs_curve_point_at(ctx, &decoded.curve, u));
    let (Some(first_point), Some(last_point)) = (at(u_first)?, at(u_last)?) else {
        return Ok(None);
    };
    if !near(
        start,
        first_point,
        vertex_tolerance(edge, records, 3).max(fit),
    ) || !near(end, last_point, vertex_tolerance(edge, records, 5).max(fit))
    {
        return Ok(None);
    }
    let u_middle = sign * first.midpoint(*last);
    let carrier_geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(decoded.curve.clone()));
    let (Some(interior), Some(tangent)) = (
        at(u_middle)?,
        finite_or_refusal(curve_tangent(ctx, &carrier_geometry, u_middle))?,
    ) else {
        return Ok(None);
    };
    let direction = tangent.as_raw();
    Ok(UnitVector3::normalized(Vector3::new(
        sign * direction.x,
        sign * direction.y,
        sign * direction.z,
    ))
    .map(|tangent| {
        (
            EdgeGeometry {
                start,
                end,
                interior,
                tangent,
            },
            !exact,
        )
    }))
}

fn ellipse(edge: &Record, records: &HashMap<i64, &Record>) -> Option<EdgeGeometry> {
    let (start, end) = endpoints(edge, records)?;
    let curve = records.get(&edge.ref_at(8)?)?;
    let (Token::Position([cx, cy, cz]), Token::Vector3([nx, ny, nz]), Token::Vector3([ax, ay, az])) =
        (curve.chunk(3)?, curve.chunk(4)?, curve.chunk(5)?)
    else {
        return None;
    };
    let Token::Double(ratio) = curve.chunk(6)? else {
        return None;
    };
    let (low, high) = ellipse_range(curve)?;
    let center = Vector3::new(*cx, *cy, *cz);
    let normal = Vector3::new(*nx, *ny, *nz);
    let major = Vector3::new(*ax, *ay, *az);
    let major_length = major.norm();
    if !ratio.is_finite()
        || *ratio == 0.0
        || !major_length.is_finite()
        || major_length <= 0.0
        || !normal.is_unit_within(EPS_COARSE)
        || (normal.dot(major) / major_length).abs() > EPS_COARSE
    {
        return None;
    }
    let minor = normal.cross(major).scale(*ratio);
    let sign = match edge.chunk(9)? {
        Token::False => 1.0,
        Token::True => -1.0,
        _ => return None,
    };
    let (Token::Double(first), Token::Double(last)) = (edge.chunk(4)?, edge.chunk(6)?) else {
        return None;
    };
    let span = last - first;
    if !(first.is_finite() && last.is_finite())
        || span <= 0.0
        || span > std::f64::consts::TAU + EPS_COARSE
    {
        return None;
    }
    let (u_low, u_high) = if sign < 0.0 {
        (-last, -first)
    } else {
        (*first, *last)
    };
    if low.is_some_and(|low| u_low < low - EPS_EXACT)
        || high.is_some_and(|high| u_high > high + EPS_EXACT)
    {
        return None;
    }
    let at = |t: f64| {
        let u = sign * t;
        let major_part = major.scale(u.cos());
        let minor_part = minor.scale(u.sin());
        let offset = Vector3::new(
            major_part.x + minor_part.x,
            major_part.y + minor_part.y,
            major_part.z + minor_part.z,
        );
        FinitePoint3::new(point_mm(&[
            center.x + offset.x,
            center.y + offset.y,
            center.z + offset.z,
        ]))
    };
    let near = |a: FinitePoint3, b: FinitePoint3, tolerance: f64| {
        a.as_raw().distance(*b.as_raw()) <= tolerance
    };
    if !near(start, at(*first)?, vertex_tolerance(edge, records, 3))
        || !near(end, at(*last)?, vertex_tolerance(edge, records, 5))
    {
        return None;
    }
    let middle = first.midpoint(*last);
    let u = sign * middle;
    let major_part = major.scale(-u.sin());
    let minor_part = minor.scale(u.cos());
    let tangent = Vector3::new(
        major_part.x + minor_part.x,
        major_part.y + minor_part.y,
        major_part.z + minor_part.z,
    )
    .scale(sign);
    Some(EdgeGeometry {
        start,
        end,
        interior: at(middle)?,
        tangent: UnitVector3::normalized(tangent)?,
    })
}

pub(super) fn line(edge: &Record, records: &HashMap<i64, &Record>) -> Option<EdgeGeometry> {
    let (start, end) = endpoints(edge, records)?;
    let curve = records.get(&edge.ref_at(8)?)?;
    if crate::feature::naming_attribute::record_head(curve) != "straight" {
        return None;
    }
    let Token::Position([x, y, z]) = curve.chunk(3)? else {
        return None;
    };
    let Token::Vector3([dx, dy, dz]) = curve.chunk(4)? else {
        return None;
    };
    let direction = Vector3::new(*dx, *dy, *dz);
    let sign = match edge.chunk(9)? {
        Token::False => 1.0,
        Token::True => -1.0,
        _ => return None,
    };
    let (Token::Double(first), Token::Double(last)) = (edge.chunk(4)?, edge.chunk(6)?) else {
        return None;
    };
    if !(first.is_finite() && last.is_finite() && first != last) {
        return None;
    }
    let at = |t: f64| {
        FinitePoint3::new(point_mm(&[
            x + sign * t * dx,
            y + sign * t * dy,
            z + sign * t * dz,
        ]))
    };
    let near = |a: FinitePoint3, b: FinitePoint3, tolerance: f64| {
        a.as_raw().distance(*b.as_raw()) <= tolerance
    };
    if !near(start, at(*first)?, vertex_tolerance(edge, records, 3))
        || !near(end, at(*last)?, vertex_tolerance(edge, records, 5))
    {
        return None;
    }
    Some(EdgeGeometry {
        start,
        end,
        interior: at(first.midpoint(*last))?,
        tangent: UnitVector3::normalized(direction.scale(sign))?,
    })
}

pub(super) fn selected(
    ctx: &DecodeContext<'_>,
    by_index: &HashMap<i64, &Record>,
    matches: &super::MatchedOwners,
    subtypes: &SubtypeTable,
    selectors: &[Selector],
    names: &HashMap<EdgeKey, Option<EdgeName>>,
) -> Result<HashMap<EdgeKey, (EdgeGeometry, bool)>, CodecError> {
    let mut out = HashMap::new();
    for selector in selectors {
        if !matches!(names.get(&selector.edge), Some(Some(_))) {
            continue;
        }
        let Some(owners) = matches.get(selector.edge.source, selector.key) else {
            continue;
        };
        let mut owners = owners.keys().copied().collect::<Vec<_>>();
        owners.sort_unstable();
        let mut samples = Vec::new();
        let mut fitted = false;
        let mut complete = true;
        for owner in &owners {
            let Some(edge) = by_index.get(owner) else {
                complete = false;
                break;
            };
            let Some((geometry, approximation)) = revision(ctx, edge, by_index, subtypes)? else {
                complete = false;
                break;
            };
            fitted |= approximation;
            samples.push(geometry);
        }
        if !complete {
            continue;
        }
        if let Some(first) = samples.first() {
            if samples.iter().all(|sample| first.same_as(sample)) {
                out.insert(selector.edge, (first.clone(), fitted));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
pub(super) mod tests;
