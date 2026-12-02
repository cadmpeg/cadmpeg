// SPDX-License-Identifier: Apache-2.0
//! Offset directrices in allocation-owned extrusion result charts.

use crate::checked::ExactUnitVector3;
use cadmpeg_core::decode::View;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::UnitVector3;

use crate::families::consolidated::records::class25::{self, Class25SourceRelation};
use crate::wire::bytes::{allocation_reference, compact_int, AllocationReference};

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
            || !indices.iter().all(|index| *index % 4 == 1)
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
            || result[0] < from[0] - BOUND_AGREEMENT
            || result[1] > from[1] + BOUND_AGREEMENT
        {
            return None;
        }
        Some((source, DirectrixOffset { from, distance }))
    }

    pub(super) fn surface(
        &self,
        offset: &DirectrixOffset,
        point: impl Fn(f64) -> Option<Point3>,
    ) -> Option<NurbsSurface> {
        let axis = *self.direction.as_raw();
        let curve = fit_edge_with_error(
            self.bounds[0],
            |t| {
                let a = point((t - TANGENT_STEP).max(offset.from[0]))?;
                let b = point((t + TANGENT_STEP).min(offset.from[1]))?;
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

pub(super) struct DirectrixOffset {
    pub(super) from: [f64; 2],
    distance: f64,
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
        [map.source_operand, map.target_operand].map(|operand| AllocationReference {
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
            || first_arc != 1
            || last_arc == 0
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

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::math::Point2;

    #[test]
    fn direct_extrusion_reads_record_wrapper_and_builds_planar_nurbs() {
        let mut bytes = vec![0x05];
        for value in [0.0_f64, 0.0, 1.0, -10.0, 20.0, 1.0, 0.0, 0.0, 1.0] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(1_u32.to_le_bytes());
        let extrusion = DirectExtrusion::read(&bytes).expect("direct extrusion");

        let mut wrapper = vec![0x81, 0x09, 0x0f];
        wrapper.extend(0.0_f64.to_le_bytes());
        wrapper.extend(5.0_f64.to_le_bytes());
        let (pcurve_ref, range) = DirectExtrusion::wrapper_curve(&wrapper).expect("wrapper");
        assert_eq!(pcurve_ref.value, 2);
        assert_eq!(range, [0.0, 5.0]);

        let pcurve = PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 5.0, 5.0],
            vec![Point2::new(0.0, 0.0), Point2::new(5.0, 0.0)],
            None,
            false,
        )
        .expect("linear pcurve");
        let surface = extrusion
            .planar_nurbs_surface(&pcurve, |[u, v]| Some(Point3::new(u, v, 0.0)))
            .expect("extruded surface");
        let mid = cadmpeg_ir::eval::decode::surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(surface),
            ),
            2.5,
            5.0,
        )
        .expect("evaluated extruded point")
        .get();
        assert!(mid.distance(Point3::new(2.5, 0.0, 5.0)) < 1e-12);
    }

    #[test]
    fn direct_extrusion_compact_tail_and_3d_curve_with_explicit_multiplicities() {
        let mut ext_bytes = vec![0x05];
        for value in [0.0_f64, 0.0, 1.0, 0.0, 12.0, 1.0, 0.0, 0.0, 4.0] {
            ext_bytes.extend(value.to_le_bytes());
        }
        ext_bytes.extend([0x05, 0x09]); // compact first_arc=1, last_arc=2
        let ext = DirectExtrusion::read(&ext_bytes).expect("compact direct extrusion");

        // Degree-5 3D curve with 3 distinct knots [10.0, 12.0, 14.0] and explicit mults [6, 2, 6] => 8 poles.
        let mut curve_bytes = vec![0x15, 0x0d, 0x04];
        for knot in [10.0_f64, 12.0, 14.0] {
            curve_bytes.extend(knot.to_le_bytes());
        }
        curve_bytes.extend([0x19, 0x09, 0x19]);
        curve_bytes.push(0x01); // polynomial
        for i in 0..8_u32 {
            let x = f64::from(i);
            for coord in [x, 2.0, 0.0] {
                curve_bytes.extend(coord.to_le_bytes());
            }
        }
        curve_bytes.extend([0x05, 0x09]); // spans 1..=2
        for value in [0.0_f64, 2.0, 1.0, 0.0] {
            curve_bytes.extend(value.to_le_bytes());
        }
        curve_bytes.extend([0x00, 0x07]);
        let curve = compact_3d_curve(&curve_bytes).expect("explicit-mult 3D curve");
        let surface = ext
            .nurbs_curve_surface(&curve)
            .expect("extruded NURBS surface");
        let pt = cadmpeg_ir::eval::decode::surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(surface),
            ),
            10.0,
            6.0,
        )
        .expect("evaluated point")
        .get();
        assert!(pt.distance(Point3::new(0.0, 2.0, 6.0)) < 1e-12);
    }
}
