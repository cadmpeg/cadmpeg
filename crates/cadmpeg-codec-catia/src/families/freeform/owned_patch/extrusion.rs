// SPDX-License-Identifier: Apache-2.0
//! Offset directrices in allocation-owned extrusion result charts.

use crate::checked::ExactUnitVector3;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
#[cfg(test)]
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::UnitVector3;

use crate::families::consolidated::records::class25::{self, Class25SourceRelation};
use crate::wire::bytes::{allocation_reference, compact_int, AllocationReference};
use crate::wire::records::ConsolidatedFamily;

use super::super::rolling_ball_patch::fit_edge_with_error;
use super::near;

const DIRECTRIX_FIT_MM: f64 = 0.00015;
const TANGENT_STEP: f64 = 0.001;
const BOUND_AGREEMENT: f64 = 1.0e-9;

pub(super) struct Extrusion {
    pub(super) directrix: AllocationReference,
    direction: UnitVector3,
    bounds: [[f64; 2]; 2],
}

impl Extrusion {
    pub(super) fn read(bytes: &[u8], bounds: [[f64; 2]; 2]) -> Option<Self> {
        let mut at = 0;
        let directrix = allocation_reference(bytes, &mut at)?;
        let mut view = View::over_retained(bytes.get(at..)?);
        let direction = direction(&mut view)?;
        let linear = interval(&mut view)?;
        if !linear.into_iter().zip(bounds[1]).all(|(a, b)| near(a, b))
            || view.f64_le()? != 1.0
            || view.f64_le()? != 0.0
        {
            return None;
        }
        let limits = [view.f64_le()?, view.f64_le()?];
        let indices = view.take(2)?;
        if !limits.iter().all(|v| v.is_finite() && *v >= 0.0)
            || !indices.iter().all(|index| matches!(*index % 4, 1 | 3))
            || !view.is_empty()
        {
            return None;
        }
        Some(Self {
            directrix,
            direction,
            bounds,
        })
    }

    pub(super) fn offset(&self, bytes: &[u8]) -> Option<(AllocationReference, DirectrixOffset)> {
        let mut at = 0;
        let source = allocation_reference(bytes, &mut at)?;
        let mut view = View::over_retained(bytes.get(at..)?);
        let from = interval(&mut view)?;
        if view.u8()? != 0x05 {
            return None;
        }
        let distance = view.f64_le()?;
        let normal = direction(&mut view)?;
        let result = interval(&mut view)?;
        if !distance.is_finite()
            || distance == 0.0
            || !view.is_empty()
            || normal != self.direction
            || !result
                .into_iter()
                .zip(self.bounds[0])
                .all(|(a, b)| near(a, b))
            || result[1] - result[0] > from[1] - from[0] + 2.0 * BOUND_AGREEMENT
        {
            return None;
        }
        Some((
            source,
            DirectrixOffset {
                from,
                result,
                distance,
                identity_continuation: false,
            },
        ))
    }

    pub(super) fn expanded_to_include(&self, bounds: [[f64; 2]; 2]) -> Self {
        Self {
            directrix: self.directrix,
            direction: self.direction,
            bounds: std::array::from_fn(|axis| {
                [
                    self.bounds[axis][0].min(bounds[axis][0]),
                    self.bounds[axis][1].max(bounds[axis][1]),
                ]
            }),
        }
    }

    pub(super) fn extends_source(&self, offset: &DirectrixOffset) -> bool {
        let [lo, hi] = self.bounds[0].map(|t| offset.source_parameter(t));
        lo < offset.from[0] - BOUND_AGREEMENT || hi > offset.from[1] + BOUND_AGREEMENT
    }

    pub(super) fn surface(
        &self,
        offset: &DirectrixOffset,
        knot_domain: [f64; 2],
        point: impl Fn(f64) -> Option<Point3>,
    ) -> Option<NurbsSurface> {
        let domain = if self.extends_source(offset) {
            knot_domain
        } else {
            offset.from
        };
        let source_bounds = self.bounds[0].map(|t| offset.source_parameter(t));
        if !source_bounds.iter().all(|t| t.is_finite())
            || source_bounds[0] < knot_domain[0] - BOUND_AGREEMENT
            || source_bounds[1] > knot_domain[1] + BOUND_AGREEMENT
            || source_bounds[0] < domain[0] - BOUND_AGREEMENT
            || source_bounds[1] > domain[1] + BOUND_AGREEMENT
        {
            return None;
        }
        let axis = *self.direction.as_raw();
        let curve = fit_edge_with_error(
            self.bounds[0],
            |t| {
                let t = offset.source_parameter(t).clamp(domain[0], domain[1]);
                let a = point((t - TANGENT_STEP).max(domain[0]))?;
                let b = point((t + TANGENT_STEP).min(domain[1]))?;
                let unit =
                    UnitVector3::normalized_by_largest_component(b.vector_from(a).cross(axis))?;
                let p = point(t)?.translated(*unit.as_raw(), offset.distance);
                Some([p.x, p.y, p.z])
            },
            DIRECTRIX_FIT_MM,
        )?;
        let [lo, hi] = self.bounds[1];
        let rows = curve
            .control_points()
            .iter()
            .map(|p| {
                let p = p.get();
                [lo, hi].map(|t| p.translated(axis, t)).to_vec()
            })
            .collect();
        NurbsSurface::new(
            NurbsSurfaceAxis::new(curve.degree(), curve.knots().clone(), false),
            NurbsSurfaceAxis::new(1, vec![lo, lo, hi, hi], false),
            NurbsPoleGrid::Polynomial { rows },
            false,
        )
        .ok()
    }
}

#[derive(Clone, Copy)]
pub(super) struct DirectrixOffset {
    pub(super) from: [f64; 2],
    pub(super) result: [f64; 2],
    distance: f64,
    identity_continuation: bool,
}

impl DirectrixOffset {
    pub(super) fn maps_result(&self) -> bool {
        !self.identity_continuation
            && (self.result[0] < self.from[0] - BOUND_AGREEMENT
                || self.result[1] > self.from[1] + BOUND_AGREEMENT)
    }

    pub(super) fn identity_continuation(&self) -> Self {
        Self {
            identity_continuation: true,
            ..*self
        }
    }

    fn source_parameter(&self, result_parameter: f64) -> f64 {
        if !self.maps_result() {
            return result_parameter;
        }
        let fraction = (result_parameter - self.result[0]) / (self.result[1] - self.result[0]);
        (self.from[1] - self.from[0]).mul_add(fraction, self.from[0])
    }
}

pub(super) fn identity_source(bytes: &[u8], from: [f64; 2]) -> Option<[AllocationReference; 2]> {
    let map = class25::parse(bytes)?;
    let Class25SourceRelation::Affine {
        range,
        scale,
        offset,
    } = map.source
    else {
        return None;
    };
    if scale.get() != 1.0
        || offset.get() != 0.0
        || range.lower() > from[0]
        || range.upper() < from[1]
    {
        return None;
    }
    Some(
        [map.target_operand, map.source_operand].map(|operand| AllocationReference {
            value: operand.value,
            encoding: operand.encoding,
        }),
    )
}

fn direction(view: &mut View<'_>) -> Option<UnitVector3> {
    let xyz = [view.f64_le()?, view.f64_le()?, view.f64_le()?];
    ExactUnitVector3::new(xyz).map(Into::into)
}

fn interval(view: &mut View<'_>) -> Option<[f64; 2]> {
    Some(IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?])?.endpoints())
}

pub(super) struct DirectExtrusion {
    pub(super) directrix: AllocationReference,
    direction: UnitVector3,
    v_range: [f64; 2],
}

impl DirectExtrusion {
    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let mut at = 0;
        let directrix = allocation_reference(bytes, &mut at)?;
        let mut view = View::over_retained(bytes.get(at..)?);
        let direction = direction(&mut view)?;
        let v_range = interval(&mut view)?;
        if view.f64_le()? != 1.0 || view.f64_le()? != 0.0 {
            return None;
        }
        let u_lo = view.f64_le()?;
        let u_hi = view.f64_le()?;
        let (first_arc, last_arc) = if view.remaining() == 8 {
            (view.u32_le()?, view.u32_le()?)
        } else {
            let tail = view.unread();
            let mut tail_at = 0;
            let first = compact_int(tail, &mut tail_at)?;
            let last = compact_int(tail, &mut tail_at)?;
            view.skip(tail_at)?;
            (first, last)
        };
        if !u_lo.is_finite()
            || !u_hi.is_finite()
            || u_lo < 0.0
            || u_hi < u_lo
            || first_arc == 0
            || last_arc < first_arc
            || !view.is_empty()
        {
            return None;
        }
        Some(Self {
            directrix,
            direction,
            v_range,
        })
    }

    pub(super) fn nurbs_curve_surface(&self, curve: &NurbsCurve) -> Option<NurbsSurface> {
        super::super::standard_carriers::extrude_nurbs_curve(curve, self.direction, self.v_range)
    }

    pub(super) fn wrapper_curve(bytes: &[u8]) -> Option<(AllocationReference, [f64; 2])> {
        if bytes.first() != Some(&0x81) {
            return None;
        }
        let mut at = 1;
        let pcurve = allocation_reference(bytes, &mut at)?;
        let mut view = View::over_retained(bytes.get(at..)?);
        if view.u8()? != 0x0f {
            return None;
        }
        let range = interval(&mut view)?;
        view.is_empty().then_some((pcurve, range))
    }

    pub(super) fn wrapper_curve_ref(
        family: ConsolidatedFamily,
        bytes: &[u8],
    ) -> Option<(AllocationReference, Option<[f64; 2]>)> {
        if let Some((pcurve, range)) = Self::wrapper_curve(bytes) {
            return Some((pcurve, Some(range)));
        }
        match bytes.first().copied()? {
            0x81 => {
                let mut at = 1;
                let pcurve = allocation_reference(bytes, &mut at)?;
                let mut view = View::over_retained(bytes.get(at..)?);
                if view.u8()? != 0x0f {
                    return None;
                }
                match view.u8()? {
                    0x84 => {
                        let range = interval(&mut view)?;
                        view.is_empty().then_some((pcurve, Some(range)))
                    }
                    0x85 | 0x86 => {
                        let bound = view.f64_le()?;
                        (bound.is_finite() && view.is_empty()).then_some((pcurve, None))
                    }
                    0x87 => view.is_empty().then_some((pcurve, None)),
                    _ => None,
                }
            }
            0x82 => {
                let map = match family {
                    ConsolidatedFamily::A => class25::parse_a(bytes)?,
                    ConsolidatedFamily::B => class25::parse(bytes)?,
                };
                let target = AllocationReference {
                    value: map.target_operand.value,
                    encoding: map.target_operand.encoding,
                };
                let range = match map.source {
                    Class25SourceRelation::Affine { .. } => Some(map.target_range.endpoints()),
                    Class25SourceRelation::Sampled { .. } | Class25SourceRelation::Absent => None,
                };
                Some((target, range))
            }
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn planar_nurbs_surface(
        &self,
        nurbs: &PcurveNurbs,
        evaluate_plane: impl Fn([f64; 2]) -> Option<Point3>,
    ) -> Option<NurbsSurface> {
        let axis = *self.direction.as_raw();
        let [v0, v1] = self.v_range;
        let rows = nurbs
            .control_points()
            .iter()
            .map(|p| {
                let pt = evaluate_plane([p.get().u, p.get().v])?;
                Some(vec![pt.translated(axis, v0), pt.translated(axis, v1)])
            })
            .collect::<Option<Vec<_>>>()?;
        NurbsSurface::new(
            NurbsSurfaceAxis::new(nurbs.degree(), nurbs.knots().clone(), false),
            NurbsSurfaceAxis::new(1, vec![v0, v0, v1, v1], false),
            NurbsPoleGrid::Polynomial { rows },
            false,
        )
        .ok()
    }
}

/// Decode a compact `A_16` / `B_16` 3D NURBS directrix curve, supporting both
/// uniform (`0x0c`) and explicit (`0x04`) knot multiplicities and polynomial
/// (`0x01`) or rational (`0x05`) poles.
pub(super) fn compact_3d_curve(bytes: &[u8]) -> Option<NurbsCurve> {
    const DOMAIN_REL_TOL: f64 = 1.0e-6;
    let mut at = 0usize;
    let degree = compact_int(bytes, &mut at)?;
    let knot_count = usize::try_from(compact_int(bytes, &mut at)?).ok()?;
    if !(1..=64).contains(&degree) || knot_count < 2 {
        return None;
    }
    let marker = *bytes.get(at)?;
    if !matches!(marker, 0x0c | 0x04) {
        return None;
    }
    at += 1;
    let deg_usize = usize::try_from(degree).ok()?;
    if at.checked_add(knot_count.checked_mul(8)?)? > bytes.len() {
        return None;
    }
    let mut distinct = Vec::with_capacity(knot_count);
    for _ in 0..knot_count {
        distinct.push(crate::wire::bytes::f64_le(bytes, at)?.get());
        at += 8;
    }
    if !cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&distinct) {
        return None;
    }
    let multiplicities: Vec<usize> = if marker == 0x04 {
        if at.checked_add(knot_count)? > bytes.len() {
            return None;
        }
        let mut mults = Vec::with_capacity(knot_count);
        for _ in 0..knot_count {
            mults.push(usize::try_from(compact_int(bytes, &mut at)?).ok()?);
        }
        if *mults.first()? != deg_usize + 1
            || *mults.last()? != deg_usize + 1
            || mults[1..knot_count - 1]
                .iter()
                .any(|&m| m == 0 || m > deg_usize)
        {
            return None;
        }
        mults
    } else {
        let interior = match degree {
            _ if knot_count == 2 => 1usize,
            1 | 3 => 1usize,
            5 => 3usize,
            _ => return None,
        };
        (0..knot_count)
            .map(|i| {
                if i == 0 || i + 1 == knot_count {
                    deg_usize + 1
                } else {
                    interior
                }
            })
            .collect()
    };
    let total_knots: usize = multiplicities
        .iter()
        .try_fold(0usize, |acc, &m| acc.checked_add(m))?;
    let control_count = total_knots.checked_sub(deg_usize.checked_add(1)?)?;
    let mode = *bytes.get(at)?;
    let rational = match mode {
        0x01 => false,
        0x05 => true,
        _ => return None,
    };
    at += 1;
    let pole_bytes = control_count.checked_mul(24)?;
    let weight_bytes = if rational {
        control_count.checked_mul(8)?
    } else {
        0
    };
    if at.checked_add(pole_bytes)?.checked_add(weight_bytes)? > bytes.len() {
        return None;
    }
    let mut control_points = Vec::with_capacity(control_count);
    for _ in 0..control_count {
        control_points.push(crate::wire::bytes::f64_point(bytes, at)?.get());
        at += 24;
    }
    let weights = if rational {
        let mut raw = Vec::with_capacity(control_count);
        for _ in 0..control_count {
            let w = crate::wire::bytes::f64_le(bytes, at)?.get();
            if w <= 0.0 {
                return None;
            }
            raw.push(w);
            at += 8;
        }
        Some(raw)
    } else {
        None
    };
    let start_span = compact_int(bytes, &mut at)?;
    let end_span = compact_int(bytes, &mut at)?;
    let span_count = u32::try_from(knot_count.checked_sub(1)?).ok()?;
    if start_span != 1 || end_span != span_count {
        return None;
    }
    let dom0 = crate::wire::bytes::f64_le(bytes, at)?.get();
    let dom1 = crate::wire::bytes::f64_le(bytes, at.checked_add(8)?)?.get();
    let scale = crate::wire::bytes::f64_le(bytes, at.checked_add(16)?)?.get();
    let offset = crate::wire::bytes::f64_le(bytes, at.checked_add(24)?)?.get();
    at = at.checked_add(32)?;
    if scale.to_bits() != 1.0_f64.to_bits()
        || offset.to_bits() != 0.0_f64.to_bits()
        || bytes.get(at..) != Some(&[0x00, 0x07])
    {
        return None;
    }
    let k_first = distinct[0];
    let k_last = distinct[knot_count - 1];
    let k_prev = distinct[knot_count - 2];
    let k_scale = 1.0_f64.max(k_first.abs()).max(k_last.abs());
    let domain_ok = (dom0.to_bits() == k_first.to_bits() && dom1.to_bits() == k_last.to_bits())
        || (dom0.to_bits() == 0.0_f64.to_bits()
            && ((dom1 - k_last).abs() <= DOMAIN_REL_TOL * k_scale
                || (dom1 - (k_last - k_first)).abs() <= DOMAIN_REL_TOL * k_scale
                || (dom1 - (k_last - k_prev)).abs() <= DOMAIN_REL_TOL * k_scale));
    if !domain_ok {
        return None;
    }
    let mut knots = Vec::with_capacity(total_knots);
    for (&knot, &mult) in distinct.iter().zip(&multiplicities) {
        knots.extend(std::iter::repeat_n(knot, mult));
    }
    NurbsCurve::from_lanes(degree, knots, control_points, weights, false).ok()
}

/// Decode an uncompressed `A_16` / `B_16` degree-5 3D NURBS directrix curve.
pub(super) fn uncompressed_3d_curve(bytes: &[u8]) -> Option<NurbsCurve> {
    const DOMAIN_REL_TOL: f64 = 1.0e-6;
    let mut view = View::over_retained(bytes);
    let degree = view.u32_le()?;
    let knot_count = usize::try_from(view.u32_le()?).ok()?;
    if degree != 5 || knot_count < 2 {
        return None;
    }
    match view.u8()? {
        0x04 => {}
        0x00 => {
            view.u32_le()?;
        }
        _ => return None,
    }
    view.counted(u64_from_index(knot_count), 8)?;
    let mut distinct = Vec::with_capacity(knot_count);
    for _ in 0..knot_count {
        let knot = view.f64_le()?;
        if !knot.is_finite() {
            return None;
        }
        distinct.push(knot);
    }
    if !cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&distinct) {
        return None;
    }
    let deg_usize = 5_usize;
    let multiplicities: Vec<usize> = match view.u8()? {
        0x01 => (0..knot_count)
            .map(|i| {
                if i == 0 || i + 1 == knot_count {
                    deg_usize + 1
                } else {
                    3
                }
            })
            .collect(),
        0x00 => {
            view.counted(u64_from_index(knot_count), 4)?;
            let mut mults = Vec::with_capacity(knot_count);
            for i in 0..knot_count {
                let m = usize::try_from(view.u32_le()?).ok()?;
                let valid = if i == 0 || i + 1 == knot_count {
                    m == deg_usize + 1
                } else {
                    (1..=deg_usize).contains(&m)
                };
                if !valid {
                    return None;
                }
                mults.push(m);
            }
            mults
        }
        _ => return None,
    };
    let total_knots: usize = multiplicities
        .iter()
        .try_fold(0_usize, |acc, &m| acc.checked_add(m))?;
    let control_count = total_knots.checked_sub(deg_usize + 1)?;
    if view.u16_le()? != 0 {
        return None;
    }
    view.counted(u64_from_index(control_count), 24)?;
    let mut control_points = Vec::with_capacity(control_count);
    for _ in 0..control_count {
        let x = view.f64_le()?;
        let y = view.f64_le()?;
        let z = view.f64_le()?;
        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
            return None;
        }
        control_points.push(Point3::new(x, y, z));
    }
    let start_span = view.u16_le()?;
    let end_span = view.u16_le()?;
    let span_count = u16::try_from(knot_count.checked_sub(1)?).ok()?;
    let dom0 = view.f64_le()?;
    let dom1 = view.f64_le()?;
    let scale = view.f64_le()?;
    let offset = view.f64_le()?;
    let tail = view.take(3)?;
    let k_first = distinct[0];
    let k_last = distinct[knot_count - 1];
    let k_scale = 1.0_f64.max(k_first.abs()).max(k_last.abs());
    let domain_ok = dom0.is_finite()
        && dom1.is_finite()
        && dom0 < dom1
        && dom0 >= k_first - DOMAIN_REL_TOL * k_scale
        && dom1 <= k_last + DOMAIN_REL_TOL * k_scale;
    if start_span != 1
        || end_span != span_count
        || scale.to_bits() != 1.0_f64.to_bits()
        || offset.to_bits() != 0.0_f64.to_bits()
        || tail != [0x00, 0xfe, 0xff]
        || !view.is_empty()
        || !domain_ok
    {
        return None;
    }
    let mut knots = Vec::with_capacity(total_knots);
    for (&knot, &mult) in distinct.iter().zip(&multiplicities) {
        knots.extend(std::iter::repeat_n(knot, mult));
    }
    NurbsCurve::from_lanes(degree, knots, control_points, None, false).ok()
}

/// Decode an uncompressed `A_15` / `B_15` degree-5 3D C2 Hermite jet directrix
/// curve into an exact quintic B-spline.
pub(super) fn uncompressed_3d_jet(bytes: &[u8]) -> Option<NurbsCurve> {
    const DOMAIN_REL_TOL: f64 = 1.0e-6;
    let mut view = View::over_retained(bytes);
    let degree = view.u32_le()?;
    let count = usize::try_from(view.u32_le()?).ok()?;
    if degree != 5 || count < 2 {
        return None;
    }
    let extrap = match view.u8()? {
        0x04 => 0_u32,
        0x00 => view.u32_le()?,
        _ => return None,
    };
    view.counted(u64_from_index(count), 8)?;
    let mut knots = Vec::with_capacity(count);
    for _ in 0..count {
        let knot = view.f64_le()?;
        if !knot.is_finite() {
            return None;
        }
        knots.push(knot);
    }
    if !cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&knots) {
        return None;
    }
    if view.u8()? != 0x01
        || usize::from(view.u16_le()?) != count
        || u32::from(view.u16_le()?) != extrap
    {
        return None;
    }
    view.counted(u64_from_index(count), 9 * 8)?;
    let mut read_lane = || -> Option<Vec<f64>> {
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            let v = view.f64_le()?;
            if !v.is_finite() {
                return None;
            }
            out.push(v);
        }
        Some(out)
    };
    let xs = read_lane()?;
    let ys = read_lane()?;
    let zs = read_lane()?;
    let dxs = read_lane()?;
    let dys = read_lane()?;
    let dzs = read_lane()?;
    let d2xs = read_lane()?;
    let d2ys = read_lane()?;
    let d2zs = read_lane()?;
    let lo = view.f64_le()?;
    let hi = view.f64_le()?;
    let k_first = knots[0];
    let k_last = knots[count - 1];
    let k_scale = 1.0_f64.max(k_first.abs()).max(k_last.abs());
    if !lo.is_finite()
        || !hi.is_finite()
        || lo >= hi
        || lo < k_first - DOMAIN_REL_TOL * k_scale
        || hi > k_last + DOMAIN_REL_TOL * k_scale
        || view.take(2)? != [0xfe, 0xff]
        || !view.is_empty()
    {
        return None;
    }
    let points: Vec<[f64; 3]> = (0..count).map(|i| [xs[i], ys[i], zs[i]]).collect();
    let first: Vec<[f64; 3]> = (0..count).map(|i| [dxs[i], dys[i], dzs[i]]).collect();
    let second: Vec<[f64; 3]> = (0..count).map(|i| [d2xs[i], d2ys[i], d2zs[i]]).collect();
    let (full_knots, controls) =
        crate::nurbs::quintic_jet_bspline(degree, &knots, &points, &first, &second)?;
    let control_points = controls
        .into_iter()
        .map(|p| {
            let [x, y, z] = p.get();
            Point3::new(x, y, z)
        })
        .collect();
    NurbsCurve::from_lanes(degree, full_knots, control_points, None, false).ok()
}

#[cfg(test)]
mod tests;
