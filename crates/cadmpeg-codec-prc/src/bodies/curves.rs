// SPDX-License-Identifier: Apache-2.0
//! Lowering of normalized PRC 3D curves and 2D pcurves into CADIR carriers.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::edge_range::{canonical_conic_range, seam_allowance};
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, DegenerateCurve, EllipseCurve, HyperbolaCurve, LineCurve, ParabolaCurve,
};
use cadmpeg_ir::geometry::curve_payloads::SpatialOffsetCurveConstruction;
use cadmpeg_ir::geometry::helix::{HelixCurveConstruction, HelixFrame};
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::legacy_cache::{FitTolerance, LegacyCache};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, EllipsePcurve, HyperbolaPcurve, LinePcurve, ParabolaPcurve, Pcurve,
    PcurveGeometry, PcurveMetadata, PcurveNurbs, PlacedPcurve,
};
use cadmpeg_ir::geometry::placement::placed_curve;
use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples, PolylineVertex};
use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
use cadmpeg_ir::geometry::{
    CompositeCurveSegment, CompositeCurveSegments, CompositeCurveTransition, Curve, CurveGeometry,
    PlacedCurve, ProceduralCurve, SolvedCurveGeometry,
};
use cadmpeg_ir::ids::{CurveId, PcurveId, ProceduralCurveId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::members::NonEmptyMembers;
use cadmpeg_ir::scalar::{IncreasingParameterInterval, ParameterInterval};

use crate::space::cross;

use super::input::{
    Affine2, Affine3, BodyLoss, CurveInput, CurveInputKind, CurveParam, PcurveInput,
    PcurveInputKind,
};
use super::math::{
    apply_affine2, apply_affine3_point, compose_affine2, index_sum, map_curve_interval, normalize3,
    on_carrier, scale_affine3_translation, scale_point3, to_ir_transform, to_ir_transform2,
    IDENTITY_AFFINE2,
};

// resource-cap: MAX_CARRIER_DEPTH = 1
pub(super) const MAX_CARRIER_DEPTH: usize = 32;
/// The range on its CADIR carrier that PRC trims curve `index` to with `trim`,
/// with the smaller parameter first. A circle or an ellipse starts within one
/// turn.
pub(crate) fn carrier_range(
    curves: &[CurveInput],
    index: usize,
    trim: Option<[f64; 2]>,
    scale: f64,
) -> Option<[f64; 2]> {
    let curve = curves.get(index)?;
    let (_, base) = on_carrier(curves, index, 0.0, scale)?;
    let Some(stated) = trim.or_else(|| curve.param.map(|p| p.interval)) else {
        let CurveInputKind::Nurbs { degree, knots, .. } = &base.kind else {
            return None;
        };
        let degree = usize::try_from(*degree).ok()?;
        let end = knots.len().checked_sub(degree.checked_add(1)?)?;
        return Some([*knots.get(degree)?, *knots.get(end)?]);
    };
    let [a, b] = stated.map(|t| on_carrier(curves, index, t, scale).map(|(carrier, _)| carrier));
    let (a, b) = (a?, b?);
    if !a.is_finite() || !b.is_finite() {
        return None;
    }
    let range = [a.min(b), a.max(b)];
    match base.kind {
        CurveInputKind::Circle { .. } | CurveInputKind::Ellipse { .. } => conic_range(range),
        _ => Some(range),
    }
}

/// `range` in the form that CADIR admits on a circle or an ellipse.
pub(crate) fn conic_range(range: [f64; 2]) -> Option<[f64; 2]> {
    canonical_conic_range(range, seam_allowance(IncreasingParameterInterval::TURN))
}

/// Whether the carrier of curve `index` runs from the end of the PRC curve to
/// its start.
pub(crate) fn carrier_is_reversed(curves: &[CurveInput], index: usize) -> bool {
    let at = |t| on_carrier(curves, index, t, 1.0).map(|(carrier, _)| carrier);
    matches!((at(0.0), at(1.0)), (Some(zero), Some(one)) if one < zero)
}

/// Arena sink for lowered curves, pcurves, and procedural curves.
pub(crate) struct CurveLowerer<'a> {
    pub(crate) stream_index: usize,
    pub(crate) fs_index: usize,
    pub(crate) ctx_index: usize,
    pub(crate) body_index: usize,
    pub(crate) id_prefix: &'a str,
    pub(crate) scale: f64,
    pub(crate) curves_in: &'a [CurveInput],
    pub(crate) pcurves_in: &'a [PcurveInput],
    pub(crate) surfaces_resolved: &'a [Option<SurfaceId>],
    pub(crate) surface_uv_maps: &'a [Option<Affine2>],
    pub(crate) curves_out: &'a mut Vec<Curve>,
    pub(crate) proc_curves_out: &'a mut Vec<ProceduralCurve>,
    pub(crate) pcurves_out: &'a mut Vec<Pcurve>,
    /// Where each pcurve of `pcurves_out` stands.
    pub(crate) pcurve_at: HashMap<PcurveId, usize>,
    pub(crate) curve_ids: Vec<Option<CurveId>>,
    pub(crate) pcurve_ids: Vec<Option<PcurveId>>,
    pub(crate) visiting_curves: HashSet<usize>,
    pub(crate) visiting_pcurves: HashSet<usize>,
    pub(crate) next_proc_idx: usize,
    pub(crate) losses: &'a mut Vec<BodyLoss>,
}

impl CurveLowerer<'_> {
    /// The pcurve lowered as `id`.
    pub(crate) fn lowered_pcurve(&self, id: &PcurveId) -> Option<&Pcurve> {
        self.pcurve_at
            .get(id)
            .and_then(|&at| self.pcurves_out.get(at))
    }

    pub(crate) fn mint_curve_id(&self, idx: usize) -> Result<CurveId, CodecError> {
        crate::ids::curve_id(
            self.stream_index,
            self.fs_index,
            self.ctx_index,
            &format!("b{}-crv{idx}", self.body_index),
        )
    }

    fn mint_proc_curve_id(&mut self) -> Result<ProceduralCurveId, CodecError> {
        let idx = self.next_proc_idx;
        self.next_proc_idx = index_sum(idx, 1)?;
        ProceduralCurveId::mint(format!(
            "prc:model:procedural-curve#{}-pcrv{idx}",
            self.id_prefix
        ))
        .map_err(|e| CodecError::malformed(format_args!("prc procedural curve id: {e}")))
    }

    pub(crate) fn mint_pcurve_id(&self, idx: usize, tag: &str) -> Result<PcurveId, CodecError> {
        crate::ids::pcurve_id(
            self.stream_index,
            self.fs_index,
            self.ctx_index,
            &format!("b{}-uv{idx}-{tag}", self.body_index),
        )
    }

    fn push_solved(
        &mut self,
        idx: usize,
        geometry: SolvedCurveGeometry,
        range: Option<IncreasingParameterInterval>,
    ) -> Result<CurveId, CodecError> {
        let id = self.mint_curve_id(idx)?;
        self.curves_out.push(Curve {
            parameter_range: range,
            ..Curve::new(id.clone(), CurveGeometry::Solved(geometry))
        });
        if let Some(slot) = self.curve_ids.get_mut(idx) {
            *slot = Some(id.clone());
        }
        Ok(id)
    }

    fn push_procedural(
        &mut self,
        idx: usize,
        def: ProceduralCurveDefinition,
        cache: Option<SolvedCurveGeometry>,
        range: Option<IncreasingParameterInterval>,
    ) -> Result<CurveId, CodecError> {
        let id = self.mint_curve_id(idx)?;
        let proc_id = self.mint_proc_curve_id()?;
        let proc_curve = ProceduralCurve::new(proc_id.clone(), def);
        self.proc_curves_out.push(proc_curve);
        self.curves_out.push(Curve {
            parameter_range: range,
            ..Curve::new(
                id.clone(),
                CurveGeometry::Procedural {
                    construction: proc_id,
                    cache,
                },
            )
        });
        if let Some(slot) = self.curve_ids.get_mut(idx) {
            *slot = Some(id.clone());
        }
        Ok(id)
    }

    fn wrap_transform(
        &mut self,
        base: SolvedCurveGeometry,
        affine: Option<Affine3>,
        label: &str,
    ) -> SolvedCurveGeometry {
        let Some(raw) = affine else {
            return base;
        };
        let scaled = scale_affine3_translation(raw, self.scale);
        let Some(tx) = to_ir_transform(scaled) else {
            self.losses.push(BodyLoss::CurveUnsupported(format!(
                "{label} transform contains non-finite coefficients"
            )));
            return base;
        };
        if let Some(folded) = placed_curve(tx, &base) {
            return folded;
        }
        match PlacedCurve::try_new(Box::new(base), tx) {
            Ok(placed) => SolvedCurveGeometry::Transformed(placed),
            Err(err) => {
                self.losses.push(BodyLoss::CurveUnsupported(format!(
                    "{label} placement exceeds nesting limit: {err}"
                )));
                SolvedCurveGeometry::Unknown { record: None }
            }
        }
    }

    /// A polyline through `points`, at `params` when those increase along it.
    /// Without them a sample's parameter is its index.
    fn make_polyline(
        points: &[[f64; 3]],
        params: Option<&[f64]>,
        chord_error: Option<f64>,
    ) -> Option<PolylineCurve> {
        let finite = |p: &[f64; 3]| {
            p.iter()
                .all(|c| c.is_finite())
                .then_some(Point3::new(p[0], p[1], p[2]))
        };
        let defl = chord_error
            .filter(|e| e.is_finite() && *e >= 0.0)
            .unwrap_or(0.0);
        let params = params.filter(|t| {
            t.len() == points.len()
                && t.iter().all(|t| t.is_finite())
                && t.windows(2).all(|w| w[0] < w[1])
        });
        let samples = match params {
            Some(params) => {
                let vertices: Vec<PolylineVertex> = points
                    .iter()
                    .zip(params)
                    .filter_map(|(p, &parameter)| {
                        finite(p).map(|point| PolylineVertex { parameter, point })
                    })
                    .collect();
                PolylineSamples::Parameterized {
                    vertices: NonEmptyMembers::try_from(vertices).ok()?,
                }
            }
            None => PolylineSamples::Unparameterized {
                points: NonEmptyMembers::try_from(
                    points.iter().filter_map(finite).collect::<Vec<_>>(),
                )
                .ok()?,
            },
        };
        PolylineCurve::new(samples, defl).ok()
    }

    /// Parameters that spread `count` samples evenly over `range`.
    fn even_parameters(range: Option<[f64; 2]>, count: usize) -> Option<Vec<f64>> {
        let [lo, hi] = range?;
        let last = u32::try_from(count.checked_sub(1)?).ok()?;
        if last == 0 {
            return None;
        }
        Some(
            (0..=last)
                .map(|i| lo + (hi - lo) * f64::from(i) / f64::from(last))
                .collect(),
        )
    }

    fn clip_crossings(
        crossings: &[[f64; 3]],
        crossing_params: &[f64],
        param: Option<CurveParam>,
        scale: f64,
    ) -> (Vec<[f64; 3]>, Vec<f64>) {
        let whole = || {
            (
                crossings.iter().map(|p| scale_point3(*p, scale)).collect(),
                crossing_params.to_vec(),
            )
        };
        if crossings.len() < 2 || crossings.len() != crossing_params.len() {
            return whole();
        }
        let Some([s_min, s_max]) = map_curve_interval(param, None) else {
            return whole();
        };
        let (Some(&first_p), Some(&last_p), Some(&first), Some(&last)) = (
            crossing_params.first(),
            crossing_params.last(),
            crossings.first(),
            crossings.last(),
        ) else {
            return whole();
        };
        if first_p.partial_cmp(&last_p) != Some(std::cmp::Ordering::Less) {
            return whole();
        }
        let interp = |t: f64| -> [f64; 3] {
            if t <= first_p {
                return scale_point3(first, scale);
            }
            for (at, to) in crossing_params.windows(2).zip(crossings.windows(2)) {
                let (t0, t1) = (at[0], at[1]);
                if t0 <= t && t <= t1 {
                    let s = if t1 > t0 { (t - t0) / (t1 - t0) } else { 0.0 };
                    let (a, b) = (to[0], to[1]);
                    return scale_point3(
                        [
                            a[0] + s * (b[0] - a[0]),
                            a[1] + s * (b[1] - a[1]),
                            a[2] + s * (b[2] - a[2]),
                        ],
                        scale,
                    );
                }
            }
            scale_point3(last, scale)
        };
        let lo = s_min.max(first_p);
        let hi = s_max.min(last_p);
        if lo.partial_cmp(&hi) != Some(std::cmp::Ordering::Less) {
            return whole();
        }
        let mut out = vec![interp(lo)];
        let mut params = vec![lo];
        for (pt, &tp) in crossings.iter().zip(crossing_params.iter()) {
            if tp > lo && tp < hi {
                out.push(scale_point3(*pt, scale));
                params.push(tp);
            }
        }
        out.push(interp(hi));
        params.push(hi);
        (out, params)
    }

    /// Lowers curve `idx` into CADIR once, returning its `CurveId` (or `None` if absent/invalid).
    pub(crate) fn lower_curve(
        &mut self,
        ctx: &DecodeContext<'_>,
        idx: usize,
        depth: usize,
    ) -> Result<Option<CurveId>, CodecError> {
        if depth > MAX_CARRIER_DEPTH {
            self.losses.push(BodyLoss::CurveUnsupported(format!(
                "curve #{idx} exceeds nesting limit {MAX_CARRIER_DEPTH}"
            )));
            return Ok(None);
        }
        if let Some(Some(existing)) = self.curve_ids.get(idx) {
            return Ok(Some(existing.clone()));
        }
        let Some(input) = self.curves_in.get(idx) else {
            return Ok(None);
        };
        if !self.visiting_curves.insert(idx) {
            self.losses.push(BodyLoss::CurveUnsupported(format!(
                "cyclic curve reference at #{idx}"
            )));
            return Ok(None);
        }
        ctx.charge_entities(1, "prc brep curve")?;
        let res = self.lower_curve_inner(ctx, idx, input, depth);
        self.visiting_curves.remove(&idx);
        res
    }

    fn lower_curve_inner(
        &mut self,
        ctx: &DecodeContext<'_>,
        idx: usize,
        input: &CurveInput,
        depth: usize,
    ) -> Result<Option<CurveId>, CodecError> {
        let s = self.scale;
        let range =
            carrier_range(self.curves_in, idx, None, s).and_then(IncreasingParameterInterval::new);
        let id = match &input.kind {
            CurveInputKind::Line => {
                let Ok(line) =
                    LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
                else {
                    return Ok(None);
                };
                let geom = self.wrap_transform(
                    SolvedCurveGeometry::Line(line),
                    input.transform,
                    "CRV_Line",
                );
                self.push_solved(idx, geom, range)?
            }
            CurveInputKind::Circle { radius } => {
                let r = *radius * s;
                match CircleCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    r,
                ) {
                    Ok(circle) => {
                        let geom = self.wrap_transform(
                            SolvedCurveGeometry::Circle(circle),
                            input.transform,
                            "CRV_Circle",
                        );
                        self.push_solved(idx, geom, range)?
                    }
                    Err(err) => {
                        self.losses.push(BodyLoss::CurveUnsupported(format!(
                            "CRV_Circle #{idx}: {err}"
                        )));
                        self.push_solved(idx, SolvedCurveGeometry::Unknown { record: None }, None)?
                    }
                }
            }
            CurveInputKind::Ellipse { rx, ry } => {
                let a = rx.abs() * s;
                let b = ry.abs() * s;
                let (major, minor, ref_dir) = if a >= b {
                    (a, b, Vector3::new(1.0, 0.0, 0.0))
                } else {
                    (b, a, Vector3::new(0.0, 1.0, 0.0))
                };
                match EllipseCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    ref_dir,
                    major,
                    minor,
                ) {
                    Ok(ellipse) => {
                        let geom = self.wrap_transform(
                            SolvedCurveGeometry::Ellipse(ellipse),
                            input.transform,
                            "CRV_Ellipse",
                        );
                        self.push_solved(idx, geom, range)?
                    }
                    Err(err) => {
                        self.losses.push(BodyLoss::CurveUnsupported(format!(
                            "CRV_Ellipse #{idx}: {err}"
                        )));
                        self.push_solved(idx, SolvedCurveGeometry::Unknown { record: None }, None)?
                    }
                }
            }
            CurveInputKind::Parabola {
                focal_length,
                parameterization_type,
            } => {
                if *parameterization_type == 0 {
                    self.losses.push(BodyLoss::CurveApproximated(format!(
                        "CRV_Parabola #{idx} uses arc-length parameterization type 0; locus preserved as exact conic"
                    )));
                }
                let f = focal_length.abs() * s;
                match ParabolaCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    f,
                ) {
                    Ok(parab) => {
                        let geom = self.wrap_transform(
                            SolvedCurveGeometry::Parabola(parab),
                            input.transform,
                            "CRV_Parabola",
                        );
                        self.push_solved(idx, geom, range)?
                    }
                    Err(err) => {
                        self.losses.push(BodyLoss::CurveUnsupported(format!(
                            "CRV_Parabola #{idx}: {err}"
                        )));
                        self.push_solved(idx, SolvedCurveGeometry::Unknown { record: None }, None)?
                    }
                }
            }
            CurveInputKind::Hyperbola {
                semi_axis,
                semi_image_axis,
                parameterization_type,
            } => {
                if *parameterization_type == 0 {
                    self.losses.push(BodyLoss::CurveApproximated(format!(
                        "CRV_Hyperbola #{idx} uses algebraic parameterization type 0; locus preserved as exact conic"
                    )));
                }
                let a = semi_axis.abs() * s;
                let b = semi_image_axis.abs() * s;
                match HyperbolaCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    a,
                    b,
                ) {
                    Ok(hyp) => {
                        let geom = self.wrap_transform(
                            SolvedCurveGeometry::Hyperbola(hyp),
                            input.transform,
                            "CRV_Hyperbola",
                        );
                        self.push_solved(idx, geom, range)?
                    }
                    Err(err) => {
                        self.losses.push(BodyLoss::CurveUnsupported(format!(
                            "CRV_Hyperbola #{idx}: {err}"
                        )));
                        self.push_solved(idx, SolvedCurveGeometry::Unknown { record: None }, None)?
                    }
                }
            }
            CurveInputKind::Nurbs {
                degree,
                knots,
                poles,
                weights,
                closed,
            } => {
                let pts: Vec<Point3> = poles
                    .iter()
                    .map(|p| Point3::new(p[0] * s, p[1] * s, p[2] * s))
                    .collect();
                match NurbsCurve::from_lanes(*degree, knots.clone(), pts, weights.clone(), *closed)
                {
                    Ok(nurbs) => {
                        let geom = self.wrap_transform(
                            SolvedCurveGeometry::Nurbs(nurbs),
                            input.transform,
                            "CRV_NURBS",
                        );
                        self.push_solved(idx, geom, range)?
                    }
                    Err(err) => {
                        self.losses.push(BodyLoss::CurveUnsupported(format!(
                            "CRV_NURBS #{idx}: {err}"
                        )));
                        self.push_solved(idx, SolvedCurveGeometry::Unknown { record: None }, None)?
                    }
                }
            }
            CurveInputKind::Polyline {
                points,
                chord_error,
            } => {
                let scaled_pts: Vec<[f64; 3]> = points
                    .iter()
                    .map(|p| {
                        let local = match input.transform {
                            Some(tx) => apply_affine3_point(tx, *p),
                            None => *p,
                        };
                        scale_point3(local, s)
                    })
                    .collect();
                match Self::make_polyline(&scaled_pts, None, chord_error.map(|e| e * s)) {
                    Some(poly) => {
                        self.push_solved(idx, SolvedCurveGeometry::Polyline(poly), range)?
                    }
                    None => {
                        self.losses.push(BodyLoss::CurveUnsupported(format!(
                            "CRV_PolyLine #{idx} has fewer than two finite points"
                        )));
                        self.push_solved(idx, SolvedCurveGeometry::Unknown { record: None }, None)?
                    }
                }
            }
            CurveInputKind::Composite { segments } => {
                let mut segs = Vec::with_capacity(segments.len());
                for &(sub_idx, same_sense) in segments {
                    let Some(sub_id) = self.lower_curve(ctx, sub_idx, index_sum(depth, 1)?)? else {
                        self.losses.push(BodyLoss::CurveUnsupported(format!(
                            "CRV_Composite #{idx} references missing subcurve #{sub_idx}"
                        )));
                        continue;
                    };
                    segs.push(CompositeCurveSegment {
                        curve: sub_id,
                        same_sense,
                        transition: CompositeCurveTransition::Continuous,
                    });
                }
                match CompositeCurveSegments::try_from(segs) {
                    Ok(segs) => {
                        let geom = self.wrap_transform(
                            SolvedCurveGeometry::Composite {
                                segments: segs,
                                self_intersect: None,
                            },
                            input.transform,
                            "CRV_Composite",
                        );
                        self.push_solved(idx, geom, range)?
                    }
                    Err(err) => {
                        self.losses.push(BodyLoss::CurveUnsupported(format!(
                            "CRV_Composite #{idx}: {err}"
                        )));
                        self.push_solved(idx, SolvedCurveGeometry::Unknown { record: None }, None)?
                    }
                }
            }
            CurveInputKind::HelixConst {
                origin,
                direction,
                start,
                pitch,
                radius_rate,
                right_handed,
            } => {
                if radius_rate.abs() > 1.0e-15 {
                    self.losses.push(BodyLoss::CurveUnsupported(format!(
                        "CRV_Helix #{idx} has nonzero radius rate ({radius_rate}); variable-radius spiral not mapped exactly"
                    )));
                    self.push_procedural(
                        idx,
                        ProceduralCurveDefinition::Unknown {
                            native_kind: Some("prc_helix_conical".to_string()),
                            record: None,
                            cache: None,
                        },
                        None,
                        range,
                    )?
                } else if let (Some(axis), Some([t0, t1])) = (
                    normalize3(*direction),
                    map_curve_interval(input.param, None),
                ) {
                    let orig = scale_point3(*origin, s);
                    let st = scale_point3(*start, s);
                    let rel = [st[0] - orig[0], st[1] - orig[1], st[2] - orig[2]];
                    let along = rel[0] * axis[0] + rel[1] * axis[1] + rel[2] * axis[2];
                    let center = [
                        orig[0] + along * axis[0],
                        orig[1] + along * axis[1],
                        orig[2] + along * axis[2],
                    ];
                    let major = [st[0] - center[0], st[1] - center[1], st[2] - center[2]];
                    let sign = if *right_handed { 1.0 } else { -1.0 };
                    let minor_raw = cross(axis, major);
                    let minor = [
                        minor_raw[0] * sign,
                        minor_raw[1] * sign,
                        minor_raw[2] * sign,
                    ];
                    let pitch_per_turn = *pitch * s * std::f64::consts::TAU;
                    let pitch_vec = [
                        axis[0] * pitch_per_turn,
                        axis[1] * pitch_per_turn,
                        axis[2] * pitch_per_turn,
                    ];
                    let tx_opt = input.transform.map(|t| scale_affine3_translation(t, s));
                    let (c_pt, maj_v, min_v, pit_v, ax_v) = match tx_opt {
                        Some(tx) => {
                            let c2 = apply_affine3_point(tx, center);
                            let zero = apply_affine3_point(tx, [0.0, 0.0, 0.0]);
                            let xform = |v: [f64; 3]| {
                                let p = apply_affine3_point(tx, v);
                                [p[0] - zero[0], p[1] - zero[1], p[2] - zero[2]]
                            };
                            (
                                c2,
                                xform(major),
                                xform(minor),
                                xform(pitch_vec),
                                xform(axis),
                            )
                        }
                        None => (center, major, minor, pitch_vec, axis),
                    };
                    match HelixCurveConstruction::try_new(
                        [t0, t1],
                        HelixFrame {
                            center: Point3::new(c_pt[0], c_pt[1], c_pt[2]),
                            major: Vector3::new(maj_v[0], maj_v[1], maj_v[2]),
                            minor: Vector3::new(min_v[0], min_v[1], min_v[2]),
                            pitch: Vector3::new(pit_v[0], pit_v[1], pit_v[2]),
                            axis: Vector3::new(ax_v[0], ax_v[1], ax_v[2]),
                        },
                        0.0,
                        None,
                    ) {
                        Ok(helix) => self.push_procedural(
                            idx,
                            ProceduralCurveDefinition::Helix(helix),
                            None,
                            range,
                        )?,
                        Err(err) => {
                            self.losses.push(BodyLoss::CurveUnsupported(format!(
                                "CRV_Helix #{idx}: {err}"
                            )));
                            self.push_solved(
                                idx,
                                SolvedCurveGeometry::Unknown { record: None },
                                None,
                            )?
                        }
                    }
                } else {
                    self.losses.push(BodyLoss::CurveUnsupported(format!(
                        "CRV_Helix #{idx} has degenerate axis or missing parameter interval"
                    )));
                    self.push_solved(idx, SolvedCurveGeometry::Unknown { record: None }, None)?
                }
            }
            CurveInputKind::Offset {
                base,
                plane_normal,
                distance,
            } => {
                if let Some(base_id) = self.lower_curve(ctx, *base, index_sum(depth, 1)?)? {
                    match SpatialOffsetCurveConstruction::try_new(
                        base_id,
                        *distance * s,
                        Vector3::new(plane_normal[0], plane_normal[1], plane_normal[2]),
                        None,
                    ) {
                        Ok(off) => self.push_procedural(
                            idx,
                            ProceduralCurveDefinition::SpatialOffset(off),
                            None,
                            range,
                        )?,
                        Err(err) => {
                            self.losses.push(BodyLoss::CurveUnsupported(format!(
                                "CRV_Offset #{idx}: {err}"
                            )));
                            self.push_solved(
                                idx,
                                SolvedCurveGeometry::Unknown { record: None },
                                None,
                            )?
                        }
                    }
                } else {
                    self.losses.push(BodyLoss::CurveUnsupported(format!(
                        "CRV_Offset #{idx} references missing base curve #{base}"
                    )));
                    self.push_solved(idx, SolvedCurveGeometry::Unknown { record: None }, None)?
                }
            }
            CurveInputKind::OnSurface {
                surface,
                pcurve,
                tolerance,
            } => {
                let surf_id = self.surfaces_resolved.get(*surface).and_then(Clone::clone);
                let map = self
                    .surface_uv_maps
                    .get(*surface)
                    .copied()
                    .unwrap_or(Some(IDENTITY_AFFINE2));
                let pc_id = match map {
                    Some(map) => {
                        let depth = index_sum(depth, 1)?;
                        self.lower_pcurve(ctx, *pcurve, map, "onsurf", depth)?
                    }
                    None => None,
                };
                let fit_tol = tolerance
                    .map(|t| t * s)
                    .filter(|t| t.is_finite() && *t > 0.0)
                    .and_then(|t| FitTolerance::try_new(t).ok());
                let pc_geom = pc_id
                    .and_then(|pid| self.lowered_pcurve(&pid))
                    .map(|p| p.geometry.clone());
                let interval = map_curve_interval(input.param, None).unwrap_or([0.0, 1.0]);
                let def = surf_id
                    .zip(pc_geom)
                    .and_then(|(sid, pc)| surface_curve(sid, pc, interval, fit_tol));
                if let Some(def) = def {
                    self.push_procedural(idx, def, None, range)?
                } else {
                    self.losses.push(BodyLoss::CurveUnsupported(format!(
                        "CRV_OnSurf #{idx} missing support surface, parameter curve, or interval"
                    )));
                    self.push_solved(idx, SolvedCurveGeometry::Unknown { record: None }, None)?
                }
            }
            CurveInputKind::Intersection {
                surface_1,
                surface_2,
                crossings,
                crossing_params,
                chord_error,
                ..
            } => {
                let s1 = self
                    .surfaces_resolved
                    .get(*surface_1)
                    .and_then(Clone::clone);
                let s2 = self
                    .surfaces_resolved
                    .get(*surface_2)
                    .and_then(Clone::clone);
                let (clipped, clipped_params) =
                    Self::clip_crossings(crossings, crossing_params, input.param, s);
                let transformed_pts: Vec<[f64; 3]> = match input.transform {
                    Some(tx) => {
                        let stx = scale_affine3_translation(tx, s);
                        clipped
                            .into_iter()
                            .map(|p| apply_affine3_point(stx, p))
                            .collect()
                    }
                    None => clipped,
                };
                let tol = chord_error
                    .map(|e| e * s)
                    .filter(|e| e.is_finite() && *e >= 0.0);
                let cache = Self::make_polyline(&transformed_pts, Some(&clipped_params), tol)
                    .map(SolvedCurveGeometry::Polyline);
                let fit_cache = tol
                    .filter(|t| *t > 0.0)
                    .and_then(|t| FitTolerance::try_new(t).ok())
                    .map(LegacyCache::new);
                let iv = map_curve_interval(input.param, None)
                    .or_else(|| {
                        let a = *crossing_params.first()?;
                        let b = *crossing_params.last()?;
                        (a.is_finite() && b.is_finite()).then_some(if a <= b {
                            [a, b]
                        } else {
                            [b, a]
                        })
                    })
                    .unwrap_or([0.0, 1.0]);
                if let Ok(sc) = IntcurveSupportContext::without_discontinuities(
                    [
                        IntcurveSupportSide {
                            surface: s1,
                            ..IntcurveSupportSide::new()
                        },
                        IntcurveSupportSide {
                            surface: s2,
                            ..IntcurveSupportSide::new()
                        },
                    ],
                    iv,
                ) {
                    if cache.is_some() {
                        self.losses.push(BodyLoss::CurveApproximated(format!(
                            "CRV_Intersection #{idx} retained with crossing-point polyline cache (tol={})",
                            tol.unwrap_or(0.0)
                        )));
                    } else {
                        self.losses.push(BodyLoss::CurveUnsupported(format!(
                            "CRV_Intersection #{idx} carries fewer than two crossing points"
                        )));
                    }
                    self.push_procedural(
                        idx,
                        ProceduralCurveDefinition::Intersection {
                            context: sc,
                            asm: None,
                            cache: fit_cache,
                        },
                        cache,
                        range,
                    )?
                } else if let Some(c) = cache {
                    self.losses.push(BodyLoss::CurveApproximated(format!(
                        "CRV_Intersection #{idx} stored as crossing-point polyline"
                    )));
                    self.push_solved(idx, c, range)?
                } else {
                    self.losses.push(BodyLoss::CurveUnsupported(format!(
                        "CRV_Intersection #{idx} could not construct support context"
                    )));
                    self.push_solved(idx, SolvedCurveGeometry::Unknown { record: None }, None)?
                }
            }
            CurveInputKind::Transformed {
                base,
                affine,
                nonlinear,
            } => {
                if *nonlinear {
                    self.losses.push(BodyLoss::CurveUnsupported(format!(
                        "CRV_Transform #{idx} uses nonlinear MATH_FCT_3D"
                    )));
                    self.push_procedural(
                        idx,
                        ProceduralCurveDefinition::Unknown {
                            native_kind: Some("prc_crv_transform_nonlinear".to_string()),
                            record: None,
                            cache: None,
                        },
                        None,
                        range,
                    )?
                } else if let Some(base_id) = self.lower_curve(ctx, *base, index_sum(depth, 1)?)? {
                    let scaled_math = scale_affine3_translation(*affine, s);
                    let composed = match input.transform {
                        Some(outer) => {
                            let outer_tx = scale_affine3_translation(outer, s);
                            match (to_ir_transform(outer_tx), to_ir_transform(scaled_math)) {
                                (Some(a), Some(b)) => a.compose(b).ok(),
                                _ => None,
                            }
                        }
                        None => to_ir_transform(scaled_math),
                    };
                    if let Some(tx) = composed {
                        self.push_procedural(
                            idx,
                            ProceduralCurveDefinition::Replica {
                                source: base_id,
                                transform: tx,
                            },
                            None,
                            range,
                        )?
                    } else {
                        self.losses.push(BodyLoss::CurveUnsupported(format!(
                            "CRV_Transform #{idx} produced non-finite matrix"
                        )));
                        self.push_solved(idx, SolvedCurveGeometry::Unknown { record: None }, None)?
                    }
                } else {
                    self.losses.push(BodyLoss::CurveUnsupported(format!(
                        "CRV_Transform #{idx} references missing base curve #{base}"
                    )));
                    self.push_solved(idx, SolvedCurveGeometry::Unknown { record: None }, None)?
                }
            }
            CurveInputKind::Blend02Boundary {
                surface,
                crossing_points,
                chord_error,
                ..
            } => {
                let blend_surf = self.surfaces_resolved.get(*surface).and_then(Clone::clone);
                let scaled_pts: Vec<[f64; 3]> = crossing_points
                    .iter()
                    .map(|p| {
                        let q = match input.transform {
                            Some(tx) => apply_affine3_point(tx, *p),
                            None => *p,
                        };
                        scale_point3(q, s)
                    })
                    .collect();
                let tol = chord_error
                    .map(|e| e * s)
                    .filter(|e| e.is_finite() && *e >= 0.0);
                let params = Self::even_parameters(
                    range.map(IncreasingParameterInterval::endpoints),
                    scaled_pts.len(),
                );
                let cache = Self::make_polyline(&scaled_pts, params.as_deref(), tol)
                    .map(SolvedCurveGeometry::Polyline);
                if cache.is_some() {
                    self.losses.push(BodyLoss::CurveApproximated(format!(
                        "CRV_Blend02Boundary #{idx} approximated from crossing points (tol={})",
                        tol.unwrap_or(0.0)
                    )));
                } else {
                    self.losses.push(BodyLoss::CurveUnsupported(format!(
                        "CRV_Blend02Boundary #{idx} has no crossing-point cache"
                    )));
                }
                self.push_procedural(
                    idx,
                    ProceduralCurveDefinition::BlendSpine {
                        blend_surface: blend_surf,
                    },
                    cache,
                    range,
                )?
            }
            CurveInputKind::Equation {
                detail,
                samples,
                tolerance,
            } => {
                let cache = samples.as_ref().and_then(|pts| {
                    let scaled: Vec<[f64; 3]> = pts.iter().map(|p| scale_point3(*p, s)).collect();
                    let params = Self::even_parameters(
                        range.map(IncreasingParameterInterval::endpoints),
                        scaled.len(),
                    );
                    Self::make_polyline(&scaled, params.as_deref(), tolerance.map(|e| e * s))
                        .map(SolvedCurveGeometry::Polyline)
                });
                if cache.is_some() {
                    self.losses.push(BodyLoss::CurveApproximated(format!(
                        "CRV_Equation #{idx} approximated by polyline ({detail})"
                    )));
                } else {
                    self.losses.push(BodyLoss::CurveUnsupported(format!(
                        "CRV_Equation #{idx} ({detail})"
                    )));
                }
                self.push_procedural(
                    idx,
                    ProceduralCurveDefinition::Unknown {
                        native_kind: Some("prc_crv_equation".to_string()),
                        record: None,
                        cache: None,
                    },
                    cache,
                    range,
                )?
            }
            CurveInputKind::HelixVariable { detail } => {
                self.losses.push(BodyLoss::CurveUnsupported(format!(
                    "CRV_Helix (type 1 variable) #{idx}: {detail}"
                )));
                self.push_procedural(
                    idx,
                    ProceduralCurveDefinition::Unknown {
                        native_kind: Some("prc_crv_helix_variable".to_string()),
                        record: None,
                        cache: None,
                    },
                    None,
                    range,
                )?
            }
            CurveInputKind::Degenerate { point } => {
                let p = scale_point3(*point, s);
                match DegenerateCurve::try_new(Point3::new(p[0], p[1], p[2])) {
                    Ok(deg) => self.push_solved(idx, SolvedCurveGeometry::Degenerate(deg), None)?,
                    Err(_) => {
                        self.losses.push(BodyLoss::CurveUnsupported(format!(
                            "degenerate curve #{idx} has non-finite point"
                        )));
                        self.push_solved(idx, SolvedCurveGeometry::Unknown { record: None }, None)?
                    }
                }
            }
            CurveInputKind::Sampled {
                points,
                tolerance,
                source_kind,
            } => {
                let scaled: Vec<[f64; 3]> = points.iter().map(|p| scale_point3(*p, s)).collect();
                let tol = (*tolerance * s).max(0.0);
                let params = Self::even_parameters(
                    range.map(IncreasingParameterInterval::endpoints),
                    scaled.len(),
                );
                match Self::make_polyline(&scaled, params.as_deref(), Some(tol)) {
                    Some(poly) => {
                        self.losses.push(BodyLoss::CurveApproximated(format!(
                            "{source_kind} #{idx} approximated by polyline (tol={tol})"
                        )));
                        self.push_solved(idx, SolvedCurveGeometry::Polyline(poly), range)?
                    }
                    None => {
                        self.losses.push(BodyLoss::CurveUnsupported(format!(
                            "{source_kind} #{idx} yielded fewer than two finite points"
                        )));
                        self.push_solved(idx, SolvedCurveGeometry::Unknown { record: None }, None)?
                    }
                }
            }
            CurveInputKind::Unsupported {
                source_kind,
                detail,
            } => {
                self.losses.push(BodyLoss::CurveUnsupported(format!(
                    "{source_kind} #{idx}: {detail}"
                )));
                self.push_solved(idx, SolvedCurveGeometry::Unknown { record: None }, None)?
            }
        };
        Ok(Some(id))
    }

    /// Adds a carrier that no PRC curve states: one derived for an edge from a
    /// parameter curve on a face.
    pub(crate) fn push_derived(
        &mut self,
        ordinal: usize,
        geometry: SolvedCurveGeometry,
    ) -> Result<CurveId, CodecError> {
        self.push_solved(index_sum(self.curves_in.len(), ordinal)?, geometry, None)
    }

    /// Adds the curve that `def` defines for an edge without a PRC curve.
    pub(crate) fn push_derived_procedural(
        &mut self,
        ordinal: usize,
        def: ProceduralCurveDefinition,
    ) -> Result<CurveId, CodecError> {
        self.push_procedural(index_sum(self.curves_in.len(), ordinal)?, def, None, None)
    }

    /// The geometry of parameter curve `idx` under `map`, without adding it.
    pub(crate) fn pcurve_geometry(
        &mut self,
        ctx: &DecodeContext<'_>,
        idx: usize,
        map: Affine2,
    ) -> Result<Option<PcurveGeometry>, CodecError> {
        let Some(input) = self.pcurves_in.get(idx) else {
            return Ok(None);
        };
        ctx.charge_entities(1, "prc brep pcurve")?;
        Ok(self.build_pcurve_geom(idx, input, map))
    }

    /// Lowers a 2D parameter-space curve, mapped by `map` onto the parameters
    /// of its face's carrier.
    pub(crate) fn lower_pcurve(
        &mut self,
        ctx: &DecodeContext<'_>,
        idx: usize,
        map: Affine2,
        tag: &str,
        depth: usize,
    ) -> Result<Option<PcurveId>, CodecError> {
        if depth > MAX_CARRIER_DEPTH {
            self.losses.push(BodyLoss::PcurveUnsupported(format!(
                "pcurve #{idx} exceeds nesting limit {MAX_CARRIER_DEPTH}"
            )));
            return Ok(None);
        }
        if map == IDENTITY_AFFINE2 {
            if let Some(Some(existing)) = self.pcurve_ids.get(idx) {
                return Ok(Some(existing.clone()));
            }
        }
        let Some(input) = self.pcurves_in.get(idx) else {
            return Ok(None);
        };
        if !self.visiting_pcurves.insert(idx) {
            self.losses.push(BodyLoss::PcurveUnsupported(format!(
                "cyclic pcurve reference at #{idx}"
            )));
            return Ok(None);
        }
        ctx.charge_entities(1, "prc brep pcurve")?;
        let geom = self.build_pcurve_geom(idx, input, map);
        self.visiting_pcurves.remove(&idx);
        let Some(geom) = geom else {
            return Ok(None);
        };
        let id = self.mint_pcurve_id(idx, tag)?;
        self.pcurve_at.insert(id.clone(), self.pcurves_out.len());
        self.pcurves_out.push(Pcurve {
            id: id.clone(),
            geometry: geom,
            metadata: PcurveMetadata::default(),
        });
        if map == IDENTITY_AFFINE2 {
            if let Some(slot) = self.pcurve_ids.get_mut(idx) {
                *slot = Some(id.clone());
            }
        }
        Ok(Some(id))
    }

    fn build_pcurve_geom(
        &mut self,
        idx: usize,
        input: &PcurveInput,
        map: Affine2,
    ) -> Option<PcurveGeometry> {
        // Splines take the whole map on their poles; a conic keeps it as a
        // placement.
        let total = compose_affine2(map, input.transform2d.unwrap_or(IDENTITY_AFFINE2));
        let spline = matches!(
            input.kind,
            PcurveInputKind::Nurbs { .. } | PcurveInputKind::Polyline { .. }
        );
        let base = match &input.kind {
            PcurveInputKind::Line => {
                LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0))
                    .ok()
                    .map(PcurveGeometry::Line)
            }
            PcurveInputKind::Circle { radius } => CirclePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(0.0, 1.0),
                *radius,
            )
            .ok()
            .map(PcurveGeometry::Circle),
            PcurveInputKind::Ellipse { rx, ry } => {
                let a = rx.abs();
                let b = ry.abs();
                let (x_ax, y_ax, maj, min) = if a >= b {
                    (Point2::new(1.0, 0.0), Point2::new(0.0, 1.0), a, b)
                } else {
                    (Point2::new(0.0, 1.0), Point2::new(-1.0, 0.0), b, a)
                };
                EllipsePcurve::try_new(Point2::new(0.0, 0.0), x_ax, y_ax, maj, min)
                    .ok()
                    .map(PcurveGeometry::Ellipse)
            }
            PcurveInputKind::Parabola { focal_length, .. } => ParabolaPcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(0.0, 1.0),
                focal_length.abs(),
            )
            .ok()
            .map(PcurveGeometry::Parabola),
            PcurveInputKind::Hyperbola {
                semi_axis,
                semi_image_axis,
                ..
            } => HyperbolaPcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(0.0, 1.0),
                semi_axis.abs(),
                semi_image_axis.abs(),
            )
            .ok()
            .map(PcurveGeometry::Hyperbola),
            PcurveInputKind::Nurbs {
                degree,
                knots,
                poles,
                weights,
                closed,
            } => {
                let mapped: Vec<Point2> = poles.iter().map(|p| apply_affine2(total, *p)).collect();
                match PcurveNurbs::from_lanes(
                    *degree,
                    knots.clone(),
                    mapped,
                    weights.clone(),
                    *closed,
                ) {
                    Ok(nurbs) => Some(PcurveGeometry::Nurbs { nurbs }),
                    Err(err) => {
                        self.losses.push(BodyLoss::PcurveUnsupported(format!(
                            "2D CRV_NURBS #{idx}: {err}"
                        )));
                        None
                    }
                }
            }
            PcurveInputKind::Polyline { points } => {
                let mapped: Vec<Point2> = points.iter().map(|p| apply_affine2(total, *p)).collect();
                // Degree one over the pole indices, each end knot doubled.
                let last = u32::try_from(mapped.len().checked_sub(1)?).ok()?;
                let knots: Vec<f64> = std::iter::once(0)
                    .chain(0..=last)
                    .chain(std::iter::once(last))
                    .map(f64::from)
                    .collect();
                PcurveNurbs::from_lanes(1, knots, mapped, None, false)
                    .ok()
                    .map(|nurbs| PcurveGeometry::Nurbs { nurbs })
            }
            PcurveInputKind::Composite => {
                self.losses.push(BodyLoss::PcurveUnsupported(format!(
                    "2D CRV_Composite #{idx} has no single pcurve counterpart"
                )));
                None
            }
            PcurveInputKind::Unsupported { source_kind } => {
                self.losses.push(BodyLoss::PcurveUnsupported(format!(
                    "2D {source_kind} #{idx}"
                )));
                None
            }
        }?;
        if spline || total == IDENTITY_AFFINE2 {
            return Some(base);
        }
        let Some(tx2) = to_ir_transform2(total) else {
            self.losses.push(BodyLoss::PcurveUnsupported(format!(
                "2D curve #{idx} has a non-finite placement"
            )));
            return None;
        };
        PlacedPcurve::try_new(Box::new(base), tx2)
            .ok()
            .map(PcurveGeometry::Transformed)
    }
}

/// The curve on the surface `surface` whose parameters `pcurve` states over
/// `interval`.
pub(crate) fn surface_curve(
    surface: SurfaceId,
    pcurve: PcurveGeometry,
    interval: [f64; 2],
    fit_tolerance: Option<FitTolerance>,
) -> Option<ProceduralCurveDefinition> {
    let interval = ParameterInterval::new(interval).ok()?;
    let side0 = IntcurveSupportSide {
        surface: Some(surface),
        pcurve: Some(SupportPcurve::new(pcurve, None)),
        ..IntcurveSupportSide::new()
    };
    let context = IntcurveSupportContext::without_discontinuities(
        [side0, IntcurveSupportSide::new()],
        interval.endpoints(),
    )
    .ok()?;
    Some(ProceduralCurveDefinition::SurfaceCurve {
        family: SurfaceCurveFamily::Parametric {
            context,
            tail: None,
        },
        fit_tolerance,
    })
}
