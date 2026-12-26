// SPDX-License-Identifier: Apache-2.0
//! Offset directrices in allocation-owned extrusion result charts.

use crate::checked::ExactUnitVector3;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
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
const TANGENT_DOMAIN_PART: f64 = 0.001;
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
        let step = TANGENT_STEP.min((domain[1] - domain[0]) * TANGENT_DOMAIN_PART);
        let curve = fit_edge_with_error(
            self.bounds[0],
            |t| {
                let t = offset.source_parameter(t).clamp(domain[0], domain[1]);
                let a = point((t - step).max(domain[0]))?;
                let b = point((t + step).min(domain[1]))?;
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
        NurbsSurface::extruded(curve, *self.direction.as_raw(), self.v_range).ok()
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
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_directrix_is_offset_along_its_own_normal() {
        use crate::wire::bytes::AllocationReferenceEncoding;
        let end = 0.001;
        let radius = 0.001;
        let extrusion = Extrusion {
            directrix: AllocationReference {
                value: 0,
                encoding: AllocationReferenceEncoding::OwnedChild,
            },
            direction: UnitVector3::Z_AXIS,
            bounds: [[0.0, end], [0.0, 1.0]],
        };
        let offset = DirectrixOffset {
            from: [0.0, end],
            result: [0.0, end],
            distance: 0.1,
            identity_continuation: false,
        };
        let arc = |t: f64| {
            Some(Point3::new(
                radius * (t / radius).cos(),
                radius * (t / radius).sin(),
                0.0,
            ))
        };
        let surface = extrusion
            .surface(&offset, [0.0, end], arc)
            .expect("offset arc");
        for row in [0, surface.u_count() - 1] {
            let point = surface.pole(row, 0).expect("pole").get();
            let distance = point.x.hypot(point.y);
            assert!((distance - (radius + 0.1)).abs() < 1.0e-6, "{distance}");
        }
        let angle = end / radius;
        let last = surface.pole(surface.u_count() - 1, 0).expect("pole").get();
        assert!((last.y.atan2(last.x) - angle).abs() < 1.0e-3, "{last:?}");
    }
}
