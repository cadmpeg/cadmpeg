// SPDX-License-Identifier: Apache-2.0
//! Recover 3D curve carriers for procedural `intcurve` edges that store no
//! inline B-spline cache.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::count_kind;
use super::super::entity::{edge_tolerance, evaluated_vertex_tolerance};
use super::super::geometry::{collect_carrier, sense_at};
use super::super::stats::{Stats, INTERSECTION_WAY_ASSUMED};
use crate::nurbs::proc_curve::{
    analytic_surface_isoline_along, conic_edge_arc, exact_line_nurbs, nurbs_curve_parameter_domain,
    CachelessCurveSupports,
};
use crate::nurbs::proc_surface::{DecodedProceduralSurface, DecodedProceduralSurfaceDefinition};
use crate::sab::{Record, Token};
use crate::units::millimetres;
use crate::units::LEN_TO_MM;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::EvaluationFailure;
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, PlaneSurface, SphereSurface,
};
use cadmpeg_ir::geometry::blends::BlendCrossSection;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::section::{
    plane_cone, plane_cylinder, plane_plane, plane_sphere, CylinderSection, CylinderSectionLimits,
};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::Sense;

const EPS_ANALYTIC_PARALLEL: f64 = 1.0e-10;
const EPS_TANGENT_CONTACT: f64 = 1.0e-9;
const EPS_ARC_MATCH: f64 = 1.0e-3;
const EPS_DOMAIN_SLACK: f64 = 1.0e-7;
const EPS_CLOSED_LOOP: f64 = 1.0e-12;
const EPS_STEP_LEN_MIN: f64 = 1.0e-12;
const EPS_MARCH_RESIDUAL_MAX: f64 = 1.0e-2;
const MIN_ENDPOINT_TOL_MM: f64 = 1.0e-3;
const MARCH_MAX_STEPS: usize = 256;
/// Length of a march, in chords of its span, after which the step may grow.
const MARCH_EVEN_CHORDS: f64 = 4.0;
/// Turns of the tangent over one step below which the step grows and above
/// which it shrinks.
const MARCH_STEP_TURNS: [f64; 2] = [0.1, 0.2];
/// Distance from its start, in millimetres, at which a march has left the model.
const MARCH_REACH_MM: f64 = 1.0e5;
const PCURVE_FIT_SAMPLES: usize = 33;
// resource-cap: MAX_PCURVE_FIT_SAMPLES = 1
const MAX_PCURVE_FIT_SAMPLES: usize = 513;
const EPS_PARAM_MERGE: f64 = 1.0e-9;
const MARCH_REFINEMENTS: usize = 4;
const BLEND_CONTACT_SAMPLES: usize = 17;
const BLEND_CONTACT_SPANS: usize = BLEND_CONTACT_SAMPLES - 1;
const BLEND_CONTACT_FIT_TOL_MM: f64 = 1.0e-4;
const BLEND_CONTACT_MIN_TOL_MM: f64 = 1.0e-7;
const EPS_BLEND_RADIUS_AGREE: f64 = 1.0e-6;

pub(crate) struct EdgeUseContext {
    pub(crate) start: Option<Point3>,
    pub(crate) end: Option<Point3>,
    pub(crate) raw_range: Option<[f64; 2]>,
    pub(crate) sense: Sense,
    pub(crate) tolerance: f64,
    pub(crate) adjacent_surfaces: Vec<i64>,
    pub(crate) coedge_pcurves: Vec<(i64, PcurveNurbs)>,
}

impl EdgeUseContext {
    /// The use of an edge without its faces.
    pub(in crate::brep) fn of<'r>(
        edge: &Record,
        lookup: impl FnMut(i64) -> Option<&'r Record>,
    ) -> Self {
        let (start, end, tolerance) = edge_endpoints_and_tolerance(edge, lookup);
        Self {
            start,
            end,
            raw_range: edge_raw_range(edge),
            sense: sense_at(edge, 9),
            tolerance,
            adjacent_surfaces: Vec::new(),
            coedge_pcurves: Vec::new(),
        }
    }

    /// Add the surface of one coedge of the edge and its parameter curve.
    pub(in crate::brep) fn add_surface(&mut self, surface: i64, pcurve: Option<&PcurveNurbs>) {
        if !self.adjacent_surfaces.contains(&surface) {
            self.adjacent_surfaces.push(surface);
        }
        if let Some(pcurve) = pcurve {
            self.coedge_pcurves.push((surface, pcurve.clone()));
        }
    }
}

pub(crate) struct RecoveredCurve {
    pub(crate) curve: NurbsCurve,
    /// The largest distance of a fitted curve from the intersection.
    pub(crate) max_residual: Option<f64>,
    way: WayRound,
}

impl RecoveredCurve {
    fn exact((curve, way): (NurbsCurve, WayRound)) -> Self {
        Self {
            curve,
            max_residual: None,
            way,
        }
    }

    pub(crate) fn count_in(&self, stats: &mut Stats) {
        if let Some(next) = stats.nurbs_curves.checked_add(1) {
            stats.nurbs_curves = next;
        }
        if self.way == WayRound::Assumed {
            count_kind(&mut stats.other_record_kinds, INTERSECTION_WAY_ASSUMED);
        }
    }
}

/// Which of the two ways round a closed intersection an edge takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WayRound {
    /// The file tells, or there is only one way.
    Stated,
    /// The shorter way, because nothing tells.
    Assumed,
}

#[derive(Clone, Copy)]
struct CurveSpan {
    domain: [f64; 2],
    p_lo: Point3,
    p_hi: Point3,
    tol: f64,
}

impl CurveSpan {
    fn middle(&self) -> Point3 {
        Point3::new(
            self.p_lo.x.midpoint(self.p_hi.x),
            self.p_lo.y.midpoint(self.p_hi.y),
            self.p_lo.z.midpoint(self.p_hi.z),
        )
    }
}

#[derive(Clone, Copy)]
struct ConicBasis {
    center: Point3,
    major: Vector3,
    minor: Vector3,
}

impl ConicBasis {
    /// The ellipse in the plane with the unit `normal` that has `radii[0]`
    /// along the unit direction `major` and runs counterclockwise about `axis`.
    fn about(
        axis: Vector3,
        center: Point3,
        normal: Vector3,
        major: Vector3,
        radii: [f64; 2],
    ) -> Self {
        Self {
            center,
            major: major.scale(radii[0]),
            minor: normal
                .cross(major)
                .scale(radii[1].copysign(normal.dot(axis))),
        }
    }
}

pub(in crate::brep) fn edge_endpoints_and_tolerance<'r>(
    edge: &Record,
    mut lookup: impl FnMut(i64) -> Option<&'r Record>,
) -> (Option<Point3>, Option<Point3>, f64) {
    let mut tol = edge_tolerance(edge)
        .filter(|v| v.is_finite() && *v > 0.0)
        .map_or(MIN_ENDPOINT_TOL_MM, |v| v * LEN_TO_MM);
    let mut vertex_point = |slot: usize, tol: &mut f64| -> Option<Point3> {
        let vi = edge.ref_at(slot)?;
        let v = lookup(vi)?;
        if let Some(vt) = evaluated_vertex_tolerance(v).filter(|x| x.is_finite() && *x > 0.0) {
            *tol = (*tol).max(vt * LEN_TO_MM);
        }
        let pi = super::super::geometry::vertex_point_ref(v)?;
        let p = lookup(pi)?;
        let c = collect_carrier(p);
        c.first_position().map(millimetres)
    };
    let start = vertex_point(3, &mut tol);
    let end = vertex_point(5, &mut tol);
    (start, end, tol.max(MIN_ENDPOINT_TOL_MM))
}

pub(in crate::brep) fn edge_raw_range(edge: &Record) -> Option<[f64; 2]> {
    match (edge.chunk(4), edge.chunk(6)) {
        (Some(Token::Double(a)), Some(Token::Double(b)))
            if a.is_finite() && b.is_finite() && a != b =>
        {
            Some([*a, *b])
        }
        _ => None,
    }
}

/// Restartable deterministic iterator over surface pairs for 6-stage `intcurve`
/// recovery: embedded `[s0, s1]` first, then distinct adjacent surface pairs
/// `(i, j)` with `0 <= i < j < adj_surfaces.len()`, with zero `O(d²)` `Vec` allocation.
#[derive(Clone)]
struct SurfacePairIter<'a> {
    embedded: Option<[&'a SurfaceGeometry; 2]>,
    emitted_embedded: bool,
    adj: &'a [&'a SurfaceGeometry],
    i: usize,
    j: usize,
}

fn is_evaluable_surface(surface: &SurfaceGeometry) -> bool {
    surface
        .solved()
        .is_some_and(|solved| !matches!(solved, SolvedSurfaceGeometry::Unknown { .. }))
}

impl<'a> SurfacePairIter<'a> {
    fn new(embedded: Option<&'a CachelessCurveSupports>, adj: &'a [&'a SurfaceGeometry]) -> Self {
        let embedded = embedded.and_then(|emb| match [&emb.surfaces[0], &emb.surfaces[1]] {
            [Some(s0), Some(s1)] if is_evaluable_surface(s0) && is_evaluable_surface(s1) => {
                Some([s0, s1])
            }
            _ => None,
        });
        Self {
            embedded,
            emitted_embedded: false,
            adj,
            i: 0,
            j: 1,
        }
    }

    fn first_pair(&self) -> Option<[&'a SurfaceGeometry; 2]> {
        let mut copy = self.clone();
        copy.emitted_embedded = false;
        copy.i = 0;
        copy.j = 1;
        copy.next()
    }
}

impl<'a> Iterator for SurfacePairIter<'a> {
    type Item = [&'a SurfaceGeometry; 2];

    fn next(&mut self) -> Option<Self::Item> {
        if !self.emitted_embedded {
            self.emitted_embedded = true;
            if let Some(pair) = self.embedded {
                return Some(pair);
            }
        }
        while self.i < self.adj.len() {
            if self.j < self.adj.len() {
                let pair = [self.adj[self.i], self.adj[self.j]];
                self.j = self.j.checked_add(1)?;
                return Some(pair);
            }
            self.i = self.i.checked_add(1)?;
            self.j = self.i.checked_add(1)?;
        }
        None
    }
}

#[cfg(test)]
pub(in crate::brep) fn recover_cacheless_intcurve<'e, 's: 'e>(
    ctx: &DecodeContext<'_>,
    record_reversed: bool,
    embedded: Option<&'e CachelessCurveSupports>,
    surface_lookup: impl Fn(i64) -> Option<&'s SurfaceGeometry>,
    uses: &[EdgeUseContext],
) -> Result<Option<RecoveredCurve>, CodecError> {
    recover_cacheless_intcurve_with_blends(
        ctx,
        record_reversed,
        embedded,
        surface_lookup,
        |_| None,
        uses,
    )
}

pub(in crate::brep) fn recover_cacheless_intcurve_with_blends<'e, 's: 'e, 'b: 'e>(
    ctx: &DecodeContext<'_>,
    record_reversed: bool,
    embedded: Option<&'e CachelessCurveSupports>,
    surface_lookup: impl Fn(i64) -> Option<&'s SurfaceGeometry>,
    blend_lookup: impl Fn(i64) -> Option<&'b DecodedProceduralSurface>,
    uses: &[EdgeUseContext],
) -> Result<Option<RecoveredCurve>, CodecError> {
    let Some(primary) = uses.first() else {
        return Ok(None);
    };
    let Some(range) = primary
        .raw_range
        .or_else(|| embedded.and_then(|e| e.parameter_range))
    else {
        return Ok(None);
    };
    let (Some(start), Some(end)) = (primary.start, primary.end) else {
        return Ok(None);
    };
    let (forward_domain, p_lo, p_hi) =
        forward_domain_and_endpoints(range, primary.sense, start, end);
    let Some((forward_domain, p_lo, p_hi)) = Some((forward_domain, p_lo, p_hi))
        .filter(|(d, _, _)| d[0].is_finite() && d[1].is_finite() && d[0] < d[1])
    else {
        return Ok(None);
    };

    let adj_surfaces: Vec<&'e SurfaceGeometry> = primary
        .adjacent_surfaces
        .iter()
        .filter_map(|&si| surface_lookup(si))
        .filter(|surface| is_evaluable_surface(surface))
        .collect();
    let pairs = SurfacePairIter::new(embedded, &adj_surfaces);

    let mut pcurve_sources: Vec<(&'e SurfaceGeometry, &PcurveNurbs, bool)> = Vec::new();
    if let Some(emb) = embedded {
        for slot in 0..2 {
            if let (Some(s), Some(pc)) = (&emb.surfaces[slot], &emb.pcurves[slot]) {
                pcurve_sources.push((s, pc, true));
            }
        }
    }
    for (fi, pc) in &primary.coedge_pcurves {
        if let Some(s) = surface_lookup(*fi) {
            pcurve_sources.push((s, pc, false));
        }
    }

    for &(surf, pcurve, from_intcurve) in &pcurve_sources {
        if let SurfaceGeometry::Solved(solved) = surf {
            if let Some(base_curve) = analytic_surface_isoline_along(solved, pcurve) {
                for negate in pcurve_negations(from_intcurve, record_reversed, primary.sense) {
                    let mut curve = base_curve.clone();
                    if negate {
                        curve.reverse_parameterization();
                    }
                    if verify_candidate(ctx, &curve, uses, &[], [primary.tolerance; 2])? {
                        return Ok(Some(RecoveredCurve::exact((curve, WayRound::Stated))));
                    }
                }
            }
        }
    }

    let span = CurveSpan {
        domain: forward_domain,
        p_lo,
        p_hi,
        tol: primary.tolerance,
    };
    let mid_hint = midpoint_hint(ctx, &pcurve_sources, span, record_reversed, primary.sense)?;

    for [s0, s1] in pairs.clone() {
        if let Some(found) = exact_analytic_ssi(s0, s1, span, mid_hint) {
            if verify_candidate(ctx, &found.0, uses, &[s0, s1], [primary.tolerance; 2])? {
                return Ok(Some(RecoveredCurve::exact(found)));
            }
        }
    }

    let first_pair = pairs.first_pair();
    for &(surf, pcurve, from_intcurve) in &pcurve_sources {
        for negate in pcurve_negations(from_intcurve, record_reversed, primary.sense) {
            if let Some((curve, residual)) =
                fit_from_pcurve(ctx, surf, pcurve, negate, first_pair, span)?
            {
                if verify_candidate(
                    ctx,
                    &curve,
                    uses,
                    first_pair.as_ref().map_or(&[][..], |p| &p[..]),
                    [primary.tolerance, primary.tolerance.max(residual)],
                )? {
                    return Ok(Some(RecoveredCurve {
                        curve,
                        max_residual: Some(residual),
                        way: WayRound::Stated,
                    }));
                }
            }
        }
    }

    for [s0, s1] in pairs {
        if let Some((curve, residual, way)) =
            march_surface_intersection(ctx, [s0, s1], span, mid_hint)?
        {
            if verify_candidate(
                ctx,
                &curve,
                uses,
                &[s0, s1],
                [primary.tolerance, primary.tolerance.max(residual)],
            )? {
                return Ok(Some(RecoveredCurve {
                    curve,
                    max_residual: Some(residual),
                    way,
                }));
            }
        }
    }

    if let Some(found) = recover_blend_contact_curve(
        ctx,
        record_reversed,
        &surface_lookup,
        &blend_lookup,
        uses,
        span,
    )? {
        return Ok(Some(found));
    }

    Ok(None)
}

/// Recover a cacheless rolling-ball blend contact curve (spring curve) by
/// projecting the blend's solved spine onto the bordering analytic support
/// surface via [`SolvedSurfaceGeometry::nearest_point`].
fn recover_blend_contact_curve<'s, 'b>(
    ctx: &DecodeContext<'_>,
    record_reversed: bool,
    surface_lookup: &impl Fn(i64) -> Option<&'s SurfaceGeometry>,
    blend_lookup: &impl Fn(i64) -> Option<&'b DecodedProceduralSurface>,
    uses: &[EdgeUseContext],
    span: CurveSpan,
) -> Result<Option<RecoveredCurve>, CodecError> {
    let Some(primary) = uses.first() else {
        return Ok(None);
    };
    let [lo, hi] = span.domain;
    let range = hi - lo;
    let primary_sign = if record_reversed { -1.0 } else { 1.0 };
    let signs = [primary_sign, -primary_sign];
    let target_tol = span
        .tol
        .clamp(BLEND_CONTACT_MIN_TOL_MM, BLEND_CONTACT_FIT_TOL_MM);

    for &blend_id in &primary.adjacent_surfaces {
        let Some(decoded) = blend_lookup(blend_id) else {
            continue;
        };
        let DecodedProceduralSurfaceDefinition::Blend {
            spine: Some(spine),
            radius_offsets: [r0, r1],
            cross_section: BlendCrossSection::Circular,
            ..
        } = decoded.definition()
        else {
            continue;
        };
        if !(r0.is_finite() && r1.is_finite()) {
            continue;
        }
        let radius = r0.abs();
        if radius <= 0.0 || (radius - r1.abs()).abs() > EPS_BLEND_RADIUS_AGREE * radius.max(1.0) {
            continue;
        }
        let Some([sd0, sd1]) = nurbs_curve_parameter_domain(spine) else {
            continue;
        };
        let slack = EPS_DOMAIN_SLACK * (sd1 - sd0).abs().max(1.0);
        let spine_solved = SolvedCurveGeometry::Nurbs(spine.clone());

        for &support_id in &primary.adjacent_surfaces {
            if support_id == blend_id {
                continue;
            }
            let Some(support_geo) = surface_lookup(support_id) else {
                continue;
            };
            let Some(support) = support_geo.solved() else {
                continue;
            };
            if matches!(
                support,
                SolvedSurfaceGeometry::Nurbs(_) | SolvedSurfaceGeometry::Unknown { .. }
            ) {
                continue;
            }
            for sign in signs {
                let (t_a, t_b) = if sign > 0.0 { (lo, hi) } else { (-hi, -lo) };
                if t_a < sd0 - slack || t_b > sd1 + slack {
                    continue;
                }
                let foot_at = |t: f64| -> Result<Option<(Point3, Point3)>, CodecError> {
                    let s_t = (sign * t).clamp(sd0, sd1);
                    let spine_pt = cadmpeg_ir::eval::decode::curve_point(ctx, &spine_solved, s_t);
                    let Some(spine_pt) = settled(spine_pt)? else {
                        return Ok(None);
                    };
                    let sp = spine_pt.get();
                    Ok(support.nearest_point(sp).map(|fp| (sp, fp.get())))
                };
                let (Some((_, f0)), Some((_, f1))) = (foot_at(lo)?, foot_at(hi)?) else {
                    continue;
                };
                if f0.distance(span.p_lo) > span.tol || f1.distance(span.p_hi) > span.tol {
                    continue;
                }
                let denom = f64::from(u32::try_from(BLEND_CONTACT_SPANS).unwrap_or(1));
                let mut params = Vec::with_capacity(BLEND_CONTACT_SAMPLES);
                for i in 0..BLEND_CONTACT_SAMPLES {
                    let frac = f64::from(u32::try_from(i).unwrap_or(0)) / denom;
                    params.push(lo + range * frac);
                }
                if let Some(last) = params.last_mut() {
                    *last = hi;
                }
                let mut valid = true;
                let mut points = Vec::with_capacity(params.len());
                for &t in &params {
                    let Some((_, fp)) = foot_at(t)? else {
                        valid = false;
                        break;
                    };
                    points.push(fp);
                }
                if !valid || points.len() < 2 {
                    continue;
                }
                points[0] = span.p_lo;
                if let Some(last) = points.last_mut() {
                    *last = span.p_hi;
                }
                for refinement in 0..=MARCH_REFINEMENTS {
                    let tangents = vec![None; points.len()];
                    let Some(curve) = build_cubic_hermite_nurbs(&params, &points, &tangents) else {
                        break;
                    };
                    let Some(residuals) = span_residuals(ctx, &curve, &params, |t, pt| {
                        Ok(foot_at(t)?.map(|(_, fp)| pt.distance(fp)))
                    })?
                    else {
                        break;
                    };
                    let need_split = residuals.iter().any(|&r| r > target_tol);
                    if refinement == MARCH_REFINEMENTS
                        || !need_split
                        || params.len() >= MAX_PCURVE_FIT_SAMPLES
                    {
                        let residual = worst(&residuals);
                        if !residual.is_finite() {
                            break;
                        }
                        if verify_candidate(
                            ctx,
                            &curve,
                            uses,
                            &[support_geo],
                            [span.tol, span.tol.max(residual)],
                        )? {
                            let is_exact = matches!(support, SolvedSurfaceGeometry::Plane(_))
                                && spine.degree() == 1
                                && spine.pole_count() == 2;
                            return Ok(Some(RecoveredCurve {
                                curve,
                                max_residual: (!is_exact).then_some(residual),
                                way: WayRound::Stated,
                            }));
                        }
                        break;
                    }
                    let mut budget = MAX_PCURVE_FIT_SAMPLES
                        .checked_sub(params.len())
                        .ok_or_else(|| {
                            CodecError::malformed("blend contact refinement sample overflow")
                        })?;
                    let grown = params.len().checked_add(budget).ok_or_else(|| {
                        CodecError::malformed("blend contact refinement capacity overflow")
                    })?;
                    let mut next_params = Vec::with_capacity(grown);
                    let mut next_points = Vec::with_capacity(grown);
                    for (idx, &r) in residuals.iter().enumerate() {
                        next_params.push(params[idx]);
                        next_points.push(points[idx]);
                        let next_idx = idx.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("blend contact refinement index overflow")
                        })?;
                        if r > target_tol && budget > 0 {
                            let mid_t = params[idx].midpoint(params[next_idx]);
                            if let Some((_, fp)) = foot_at(mid_t)? {
                                next_params.push(mid_t);
                                next_points.push(fp);
                                budget = budget.checked_sub(1).ok_or_else(|| {
                                    CodecError::malformed(
                                        "blend contact refinement budget underflow",
                                    )
                                })?;
                            }
                        }
                    }
                    if let (Some(&last_t), Some(&last_p)) = (params.last(), points.last()) {
                        next_params.push(last_t);
                        next_points.push(last_p);
                    }
                    if next_params.len() == params.len() {
                        let residual = worst(&residuals);
                        if residual.is_finite()
                            && verify_candidate(
                                ctx,
                                &curve,
                                uses,
                                &[support_geo],
                                [span.tol, span.tol.max(residual)],
                            )?
                        {
                            return Ok(Some(RecoveredCurve {
                                curve,
                                max_residual: Some(residual),
                                way: WayRound::Stated,
                            }));
                        }
                        break;
                    }
                    params = next_params;
                    points = next_points;
                }
            }
        }
    }
    Ok(None)
}

fn forward_domain_and_endpoints(
    range: [f64; 2],
    sense: Sense,
    start: Point3,
    end: Point3,
) -> ([f64; 2], Point3, Point3) {
    let [a, b] = match sense {
        Sense::Forward => range,
        Sense::Reversed => [-range[0], -range[1]],
    };
    if a <= b {
        ([a, b], start, end)
    } else {
        ([b, a], end, start)
    }
}

fn pcurve_negations(
    from_intcurve: bool,
    record_reversed: bool,
    edge_sense: Sense,
) -> impl Iterator<Item = bool> {
    let primary = if from_intcurve {
        record_reversed
    } else {
        edge_sense == Sense::Reversed
    };
    let alt = (!from_intcurve && record_reversed != primary).then_some(record_reversed);
    std::iter::once(primary).chain(alt)
}

fn midpoint_hint(
    ctx: &DecodeContext<'_>,
    pcurve_sources: &[(&SurfaceGeometry, &PcurveNurbs, bool)],
    span: CurveSpan,
    record_reversed: bool,
    edge_sense: Sense,
) -> Result<Option<Point3>, CodecError> {
    let [lo, hi] = span.domain;
    for &(surface, pcurve, from_intcurve) in pcurve_sources {
        for negate in pcurve_negations(from_intcurve, record_reversed, edge_sense) {
            let Some(lifted) = LiftedPcurve::over(surface, pcurve, negate, span.domain) else {
                continue;
            };
            let (Some(q0), Some(q1), Some(qm)) = (
                lifted.at(ctx, lo)?,
                lifted.at(ctx, hi)?,
                lifted.at(ctx, lo.midpoint(hi))?,
            ) else {
                continue;
            };
            if q0.distance(span.p_lo) <= span.tol && q1.distance(span.p_hi) <= span.tol {
                return Ok(Some(qm));
            }
        }
    }
    Ok(None)
}

/// The result of an evaluation, or `None` where the geometry has no value. A
/// resource refusal stays an error.
fn settled<T, R>(result: Result<T, EvaluationFailure<R>>) -> Result<Option<T>, CodecError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit.into()),
        Err(_) => Ok(None),
    }
}

/// A pcurve on its support, over the parameter of a carrier curve.
struct LiftedPcurve<'a> {
    surface: &'a SurfaceGeometry,
    geometry: PcurveGeometry,
    knots: [f64; 2],
    negate: bool,
}

impl<'a> LiftedPcurve<'a> {
    /// `None` where the pcurve does not cover the carrier `domain`.
    fn over(
        surface: &'a SurfaceGeometry,
        pcurve: &PcurveNurbs,
        negate: bool,
        domain: [f64; 2],
    ) -> Option<Self> {
        let knots = cadmpeg_ir::geometry::nurbs::nurbs_pcurve_parameter_domain(
            pcurve.degree(),
            pcurve.knots(),
            pcurve.pole_rows().count(),
        )?
        .endpoints();
        let [k0, k1] = knots;
        let [lo, hi] = if negate {
            [-domain[1], -domain[0]]
        } else {
            domain
        };
        let slack = EPS_DOMAIN_SLACK * (k1 - k0).abs().max(1.0);
        (lo >= k0 - slack && hi <= k1 + slack).then(|| Self {
            surface,
            geometry: PcurveGeometry::Nurbs {
                nurbs: pcurve.clone(),
            },
            knots,
            negate,
        })
    }

    fn at(&self, ctx: &DecodeContext<'_>, t: f64) -> Result<Option<Point3>, CodecError> {
        let sign = if self.negate { -1.0 } else { 1.0 };
        let u = (sign * t).clamp(self.knots[0], self.knots[1]);
        crate::brep::line_pcurves::eval_pcurve_on_surface(ctx, &self.geometry, self.surface, u)
    }
}

fn exact_analytic_ssi(
    s0: &SurfaceGeometry,
    s1: &SurfaceGeometry,
    span: CurveSpan,
    mid_hint: Option<Point3>,
) -> Option<(NurbsCurve, WayRound)> {
    let (SurfaceGeometry::Solved(g0), SurfaceGeometry::Solved(g1)) = (s0, s1) else {
        return None;
    };
    match (g0, g1) {
        (SolvedSurfaceGeometry::Plane(a), SolvedSurfaceGeometry::Plane(b)) => {
            Some((plane_plane_intersection(a, b, span)?, WayRound::Stated))
        }
        (SolvedSurfaceGeometry::Plane(p), SolvedSurfaceGeometry::Cylinder(c))
        | (SolvedSurfaceGeometry::Cylinder(c), SolvedSurfaceGeometry::Plane(p)) => {
            plane_cylinder_intersection(p, c, span, mid_hint)
        }
        (SolvedSurfaceGeometry::Plane(p), SolvedSurfaceGeometry::Sphere(s))
        | (SolvedSurfaceGeometry::Sphere(s), SolvedSurfaceGeometry::Plane(p)) => {
            plane_sphere_intersection(p, s, span, mid_hint)
        }
        (SolvedSurfaceGeometry::Plane(p), SolvedSurfaceGeometry::Cone(c))
        | (SolvedSurfaceGeometry::Cone(c), SolvedSurfaceGeometry::Plane(p)) => {
            plane_cone_intersection(p, c, span, mid_hint)
        }
        _ => None,
    }
}

fn plane_plane_intersection(
    a: &PlaneSurface,
    b: &PlaneSurface,
    span: CurveSpan,
) -> Option<NurbsCurve> {
    // From the start of the span, where the line of two almost parallel planes
    // is best known.
    let from_start = |plane: &PlaneSurface| {
        let origin = plane.origin().get().vector_from(span.p_lo);
        (
            Point3::new(origin.x, origin.y, origin.z),
            *plane.frame().axis(),
        )
    };
    let line = plane_plane(from_start(a), from_start(b), EPS_ANALYTIC_PARALLEL)?;
    let origin = line.origin().get();
    line_over_span(
        Point3::new(
            span.p_lo.x + origin.x,
            span.p_lo.y + origin.y,
            span.p_lo.z + origin.z,
        ),
        *line.direction().as_raw(),
        span,
    )
}

/// The segment of the line through `base` along the unit `direction` between
/// the feet of the ends of `span`; `None` where an end is off the line.
fn line_over_span(base: Point3, direction: Vector3, span: CurveSpan) -> Option<NurbsCurve> {
    let [start, end] = [span.p_lo, span.p_hi]
        .map(|point| base.translated(direction, point.vector_from(base).dot(direction)));
    (start.distance(span.p_lo) <= span.tol && end.distance(span.p_hi) <= span.tol)
        .then(|| exact_line_nurbs(start, end, span.domain))
        .flatten()
}

fn plane_cylinder_intersection(
    plane: &PlaneSurface,
    cyl: &CylinderSurface,
    span: CurveSpan,
    mid_hint: Option<Point3>,
) -> Option<(NurbsCurve, WayRound)> {
    let normal = *plane.frame().axis();
    let axis = *cyl.frame().axis();
    let radius = cyl.radius().get();
    let limits = CylinderSectionLimits {
        parallel: EPS_ANALYTIC_PARALLEL,
        perpendicular: EPS_ANALYTIC_PARALLEL,
        // A stored radius that is rounded by less than the edge tolerance
        // does not remove the line of contact.
        contact: EPS_TANGENT_CONTACT.max(span.tol / radius),
    };
    let section = plane_cylinder(
        (plane.origin().get(), normal),
        (cyl.origin().get(), axis),
        radius,
        limits,
    )?;
    if let CylinderSection::Rulings { middle, across } = section {
        // The middle line is on the cylinder too where it is that close.
        let touching = radius - middle.vector_from(cyl.origin().get()).norm() <= span.tol;
        let sides = [1.0, -1.0].map(|side| middle.translated(across, side));
        return sides
            .into_iter()
            .chain(touching.then_some(middle))
            .find_map(|base| line_over_span(base, *axis.as_raw(), span))
            .map(|line| (line, WayRound::Stated));
    }
    let curve = section.conic(*normal.as_raw(), *cyl.frame().reference().as_raw(), radius)?;
    conic_arc_about(*axis.as_raw(), &curve, span, mid_hint)
}

fn plane_sphere_intersection(
    plane: &PlaneSurface,
    sphere: &SphereSurface,
    span: CurveSpan,
    mid_hint: Option<Point3>,
) -> Option<(NurbsCurve, WayRound)> {
    let normal = *plane.frame().axis();
    let (center, radius) = plane_sphere(
        (plane.origin().get(), normal),
        sphere.center().get(),
        sphere.radius().get(),
    )?;
    let curve = CircleCurve::try_new(
        center,
        *normal.as_raw(),
        *normal.derived_reference().as_raw(),
        radius,
    )
    .ok()?;
    conic_arc_about(
        *normal.as_raw(),
        &SolvedCurveGeometry::Circle(curve),
        span,
        mid_hint,
    )
}

fn plane_cone_intersection(
    plane: &PlaneSurface,
    cone: &ConeSurface,
    span: CurveSpan,
    mid_hint: Option<Point3>,
) -> Option<(NurbsCurve, WayRound)> {
    let section = plane_cone(
        (plane.origin().get(), *plane.frame().axis()),
        cone,
        EPS_ANALYTIC_PARALLEL,
    )?;
    conic_arc_about(*cone.frame().axis().as_raw(), &section, span, mid_hint)
}

/// The arc of a circle or ellipse that joins the span ends, running
/// counterclockwise about `axis`.
fn conic_arc_about(
    axis: Vector3,
    curve: &SolvedCurveGeometry,
    span: CurveSpan,
    mid_hint: Option<Point3>,
) -> Option<(NurbsCurve, WayRound)> {
    let (center, frame, radii) = match curve {
        SolvedCurveGeometry::Circle(circle) => {
            (circle.center(), circle.frame(), [circle.radius().get(); 2])
        }
        SolvedCurveGeometry::Ellipse(ellipse) => (
            ellipse.center(),
            ellipse.frame(),
            [ellipse.major_radius(), ellipse.minor_radius()].map(PositiveLength::get),
        ),
        _ => return None,
    };
    let basis = ConicBasis::about(
        axis,
        center.get(),
        *frame.axis().as_raw(),
        *frame.reference().as_raw(),
        radii,
    );
    conic_arc_from_endpoints(basis, span, mid_hint)
}

fn conic_arc_from_endpoints(
    basis: ConicBasis,
    span: CurveSpan,
    mid_hint: Option<Point3>,
) -> Option<(NurbsCurve, WayRound)> {
    let ConicBasis {
        center,
        major,
        minor,
    } = basis;
    let major_sq = major.dot(major);
    let minor_sq = minor.dot(minor);
    if major_sq <= 1.0e-24 || minor_sq <= 1.0e-24 {
        return None;
    }
    let angle_of = |p: Point3| -> Option<f64> {
        let rel = Vector3::new(p.x - center.x, p.y - center.y, p.z - center.z);
        let x = rel.dot(major) / major_sq;
        let y = rel.dot(minor) / minor_sq;
        let eval_pt = Point3::new(
            center.x + x * major.x + y * minor.x,
            center.y + x * major.y + y * minor.y,
            center.z + x * major.z + y * minor.z,
        );
        if eval_pt.distance(p) > span.tol {
            return None;
        }
        let r = x.hypot(y);
        if (r - 1.0).abs() * major_sq.sqrt().max(minor_sq.sqrt()) > span.tol {
            return None;
        }
        Some(y.atan2(x))
    };
    let theta0 = angle_of(span.p_lo)?;
    let theta1_raw = angle_of(span.p_hi)?;
    let mut delta_pos = f64::rem_euclid(theta1_raw - theta0, std::f64::consts::TAU);
    if delta_pos < EPS_CLOSED_LOOP {
        delta_pos = std::f64::consts::TAU;
    }
    let delta_neg = delta_pos - std::f64::consts::TAU;
    let mut way = WayRound::Stated;
    let delta = if (delta_pos - std::f64::consts::TAU).abs() < EPS_CLOSED_LOOP {
        if let Some(mid) = mid_hint {
            let tm = angle_of(mid)?;
            let dm = f64::rem_euclid(tm - theta0, std::f64::consts::TAU);
            if dm > std::f64::consts::PI {
                -std::f64::consts::TAU
            } else {
                std::f64::consts::TAU
            }
        } else {
            way = WayRound::Assumed;
            std::f64::consts::TAU
        }
    } else if let Some(mid) = mid_hint {
        let eval_mid = |d: f64| {
            let a = theta0 + 0.5 * d;
            let (s, c) = a.sin_cos();
            Point3::new(
                center.x + c * major.x + s * minor.x,
                center.y + c * major.y + s * minor.y,
                center.z + c * major.z + s * minor.z,
            )
        };
        if eval_mid(delta_pos).distance(mid) <= eval_mid(delta_neg).distance(mid) {
            delta_pos
        } else {
            delta_neg
        }
    } else {
        let span_len = (span.domain[1] - span.domain[0]).abs();
        if (delta_pos - span_len).abs() <= EPS_ARC_MATCH
            && (delta_neg.abs() - span_len).abs() > EPS_ARC_MATCH
        {
            delta_pos
        } else if (delta_neg.abs() - span_len).abs() <= EPS_ARC_MATCH
            && (delta_pos - span_len).abs() > EPS_ARC_MATCH
        {
            delta_neg
        } else {
            way = WayRound::Assumed;
            if delta_pos <= std::f64::consts::PI {
                delta_pos
            } else {
                delta_neg
            }
        }
    };
    let arc = conic_edge_arc([theta0, theta0 + delta], span.domain)?;
    Some((arc.curve(center, major, minor).ok()?, way))
}

/// Uniform sample parameters across `forward_domain`, enriched with the
/// pcurve's own interior knots (mapped into curve parameter space) so
/// clustered C⁰/C¹ joints are not aliased by uniform sampling.
fn pcurve_fit_params(
    pcurve: &PcurveNurbs,
    negate_parameter: bool,
    forward_domain: [f64; 2],
) -> Vec<f64> {
    const PCURVE_FIT_SPANS: usize = PCURVE_FIT_SAMPLES - 1;
    // resource-cap: MAX_EXTRA_KNOTS = 1
    const MAX_EXTRA_KNOTS: usize = MAX_PCURVE_FIT_SAMPLES - PCURVE_FIT_SAMPLES;
    let [lo, hi] = forward_domain;
    let span = hi - lo;
    let merge_eps = EPS_PARAM_MERGE * span.abs().max(1.0);
    let mut params = Vec::with_capacity(PCURVE_FIT_SAMPLES);
    let denom = f64::from(u32::try_from(PCURVE_FIT_SPANS).unwrap_or(1));
    for i in 0..PCURVE_FIT_SAMPLES {
        let frac = f64::from(u32::try_from(i).unwrap_or(0)) / denom;
        params.push(lo + span * frac);
    }
    let sign = if negate_parameter { -1.0 } else { 1.0 };
    let mut knot_count = 0_usize;
    let mut prev_knot: Option<f64> = None;
    for &knot in pcurve.knots() {
        if prev_knot.is_some_and(|prev| (knot - prev).abs() <= merge_eps) {
            continue;
        }
        prev_knot = Some(knot);
        if knot_count >= MAX_EXTRA_KNOTS {
            break;
        }
        let t = sign * knot;
        if t.is_finite() && t > lo + merge_eps && t < hi - merge_eps {
            params.push(t);
            let Some(next) = knot_count.checked_add(1) else {
                break;
            };
            knot_count = next;
        }
    }
    params.sort_by(f64::total_cmp);
    let mut deduped: Vec<f64> = Vec::with_capacity(params.len());
    for t in params {
        if deduped.last().is_none_or(|&prev| (t - prev) > merge_eps) {
            deduped.push(t);
        }
    }
    if let Some(last) = deduped.last_mut() {
        *last = hi;
    }
    deduped
}

fn fit_from_pcurve(
    ctx: &DecodeContext<'_>,
    surf: &SurfaceGeometry,
    pcurve: &PcurveNurbs,
    negate_parameter: bool,
    pair: Option<[&SurfaceGeometry; 2]>,
    span: CurveSpan,
) -> Result<Option<(NurbsCurve, f64)>, CodecError> {
    let beside = span.middle();
    let CurveSpan {
        domain: forward_domain,
        p_lo,
        p_hi,
        tol,
    } = span;
    let Some(lifted) = LiftedPcurve::over(surf, pcurve, negate_parameter, forward_domain) else {
        return Ok(None);
    };
    let params = pcurve_fit_params(pcurve, negate_parameter, forward_domain);
    let mut points = Vec::with_capacity(params.len());
    let mut tangents: Vec<Option<Vector3>> = Vec::with_capacity(params.len());
    for &t in &params {
        let Some(mut pt) = lifted.at(ctx, t)? else {
            return Ok(None);
        };
        let mut tan = None;
        if let Some(supports) = pair {
            if let Some((refined, along)) = intersection_near(ctx, supports, pt, beside)? {
                pt = refined;
                tan = Some(along);
            }
        }
        points.push(pt);
        tangents.push(tan);
    }
    if points[0].distance(p_lo) > tol || points.last().is_none_or(|last| last.distance(p_hi) > tol)
    {
        return Ok(None);
    }
    points[0] = p_lo;
    if let Some(last) = points.last_mut() {
        *last = p_hi;
    }
    let Some(curve) = build_cubic_hermite_nurbs(&params, &points, &tangents) else {
        return Ok(None);
    };
    let residuals = span_residuals(ctx, &curve, &params, |t, pt| {
        let aside = lifted.at(ctx, t)?.map(|expected| pt.distance(expected));
        let Some(supports) = pair else {
            return Ok(aside);
        };
        if let Some((nearest, _)) = intersection_near(ctx, supports, pt, beside)? {
            return Ok(Some(pt.distance(nearest)));
        }
        let off = farthest_support_distance(ctx, pt, supports)?;
        Ok(aside.zip(off).map(|(aside, off)| aside.max(off)))
    })?;
    Ok(residuals
        .map(|errors| (curve, worst(&errors)))
        .filter(|(_, residual)| residual.is_finite()))
}

fn worst(residuals: &[f64]) -> f64 {
    residuals.iter().copied().fold(0.0, f64::max)
}

/// The point and unit tangent on the intersection of `supports` nearest `seed`.
fn intersection_near(
    ctx: &DecodeContext<'_>,
    supports: [&SurfaceGeometry; 2],
    seed: Point3,
    beside: Point3,
) -> Result<Option<(Point3, Vector3)>, CodecError> {
    let found =
        cadmpeg_ir::eval::surface_intersection_point_near(ctx.into(), supports, seed, beside);
    Ok(settled(found)?.flatten())
}

/// The points of a march along an intersection, with the arc length to each.
#[derive(Clone)]
struct Way {
    points: Vec<Point3>,
    tangents: Vec<Vector3>,
    lengths: Vec<f64>,
    at: (Point3, Vector3),
    length: f64,
    turn: f64,
}

impl Way {
    fn from_start(at: (Point3, Vector3)) -> Self {
        Self {
            points: vec![at.0],
            tangents: vec![at.1],
            lengths: vec![0.0],
            at,
            length: 0.0,
            turn: 0.0,
        }
    }

    fn extend(&mut self, (point, tangent): (Point3, Vector3)) {
        let (from, along) = self.at;
        let along_next = tangent.scale(1.0_f64.copysign(tangent.dot(along)));
        let turn = along.cross(along_next).norm().atan2(along.dot(along_next));
        self.turn += turn;
        self.length += from.distance(point) * (1.0 + turn * turn / 24.0);
        self.at = (point, along_next);
        self.points.push(point);
        self.tangents.push(along_next);
        self.lengths.push(self.length);
    }

    /// This way with a further point in each span whose residual is above `tol`,
    /// or `None` where the intersection gives none.
    fn refined(
        &self,
        near: impl Fn(Point3) -> Result<Option<(Point3, Vector3)>, CodecError>,
        residuals: &[f64],
        tol: f64,
    ) -> Result<Option<Self>, CodecError> {
        let mut finer = Self::from_start((self.points[0], self.tangents[0]));
        for (span, residual) in residuals.iter().enumerate() {
            let next_span = span
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("curve refinement span overflow"))?;
            let ends = [self.points[span], self.points[next_span]];
            if *residual > tol {
                let middle = near(ends[0].translated(ends[1].vector_from(ends[0]), 0.5))?;
                if let Some(middle) = middle.filter(|(point, _)| {
                    ends.iter()
                        .all(|end| point.distance(*end) > EPS_STEP_LEN_MIN)
                }) {
                    finer.extend(middle);
                }
            }
            finer.extend((ends[1], self.tangents[next_span]));
        }
        Ok((finer.points.len() > self.points.len()).then_some(finer))
    }

    fn passes(&self, sample: Point3) -> bool {
        self.points.windows(2).any(|pair| {
            pair[0].distance(sample) + sample.distance(pair[1]) <= 1.25 * pair[0].distance(pair[1])
        })
    }

    /// Whether a parameter interval of the length `range` is the arc length in
    /// native units or the angle of this way.
    fn spans(&self, range: f64) -> bool {
        (self.length / LEN_TO_MM - range).abs() <= EPS_ARC_MATCH * range
            || (self.turn - range).abs() <= EPS_ARC_MATCH
    }
}

enum March {
    Arrived(Way),
    /// The intersection stops before the end of the span.
    Ended,
    Undecided,
}

/// Follow the intersection from `start` along its tangent until `end`.
fn march_way(
    near: impl Fn(Point3) -> Result<Option<(Point3, Vector3)>, CodecError>,
    start: (Point3, Vector3),
    end: (Point3, Vector3),
    tol: f64,
) -> Result<March, CodecError> {
    let chord = start.0.distance(end.0);
    let even_step = (chord / 24.0).max(tol * 2.0);
    let mut step = even_step;
    let mut way = Way::from_start(start);
    for _ in 0..MARCH_MAX_STEPS {
        let (point, tangent) = way.at;
        let to_end = end.0.vector_from(point);
        let rem = to_end.norm();
        if rem <= step * 1.25 && (to_end.dot(tangent) > 0.0 || (rem <= tol && way.points.len() > 1))
        {
            if rem > step * 0.5 {
                if let Some(middle) = near(point.translated(to_end, 0.5))? {
                    way.extend(middle);
                }
            }
            way.extend(end);
            return Ok(March::Arrived(way));
        }
        let ahead = point.translated(tangent, step.min(rem * 0.5).max(tol));
        let next = near(ahead)?.filter(|next| point.distance(next.0) > EPS_STEP_LEN_MIN);
        let Some(next) = next else {
            if step <= even_step {
                return Ok(March::Ended);
            }
            step = (step * 0.5).max(even_step);
            continue;
        };
        let turned = way.turn;
        way.extend(next);
        if next.0.distance(start.0) > MARCH_REACH_MM {
            return Ok(March::Ended);
        }
        if way.length > chord * MARCH_EVEN_CHORDS {
            let turned = way.turn - turned;
            if turned < MARCH_STEP_TURNS[0] {
                step *= 1.5;
            } else if turned > MARCH_STEP_TURNS[1] {
                step = (step * 0.5).max(even_step);
            }
        }
    }
    Ok(March::Undecided)
}

/// The curve of the intersection of `supports` over `span`. A closed
/// intersection leads from one end to the other in two ways: `mid_hint`, or else
/// the length of the parameter interval, tells which one the edge has. Where
/// neither does, the edge has the shorter one.
fn march_surface_intersection(
    ctx: &DecodeContext<'_>,
    supports: [&SurfaceGeometry; 2],
    span: CurveSpan,
    mid_hint: Option<Point3>,
) -> Result<Option<(NurbsCurve, f64, WayRound)>, CodecError> {
    let CurveSpan {
        domain,
        p_lo,
        p_hi,
        tol,
    } = span;
    let near = |seed| intersection_near(ctx, supports, seed, span.middle());
    let (Some(start), Some(end)) = (near(p_lo)?, near(p_hi)?) else {
        return Ok(None);
    };
    let chord = end.0.vector_from(start.0);
    if start.0.distance(p_lo) > tol
        || end.0.distance(p_hi) > tol
        || !chord.norm().is_finite()
        || chord.norm() <= EPS_STEP_LEN_MIN
    {
        return Ok(None);
    }
    let toward_end = start.1.scale(1.0_f64.copysign(chord.dot(start.1)));
    let mut arrived = Vec::with_capacity(2);
    let mut other_ways_end = true;
    for along in [toward_end, toward_end.scale(-1.0)] {
        match march_way(near, (start.0, along), end, tol)? {
            March::Arrived(way) => {
                arrived.push(way);
                if mid_hint
                    .is_some_and(|sample| arrived.last().is_some_and(|way| way.passes(sample)))
                {
                    break;
                }
            }
            March::Ended => {}
            March::Undecided => other_ways_end = false,
        }
    }
    let range = domain[1] - domain[0];
    let stated = |way: &Way| mid_hint.map_or_else(|| way.spans(range), |sample| way.passes(sample));
    let is_only_way = arrived.len() == 1 && other_ways_end && mid_hint.is_none();
    let mut stated_ways = arrived.iter().filter(|way| stated(way));
    let (way, round) = if let (Some(way), None) = (stated_ways.next(), stated_ways.next()) {
        (way, WayRound::Stated)
    } else {
        let shorter = arrived
            .iter()
            .min_by(|first, second| first.length.total_cmp(&second.length));
        let Some(way) = shorter else {
            return Ok(None);
        };
        let round = if is_only_way {
            WayRound::Stated
        } else {
            WayRound::Assumed
        };
        (way, round)
    };
    let mut way = way.clone();
    for refinement in 0..=MARCH_REFINEMENTS {
        let params: Vec<f64> = way
            .lengths
            .iter()
            .map(|&length| domain[0] + range * (length / way.length))
            .collect();
        let tangents: Vec<_> = way.tangents.iter().copied().map(Some).collect();
        let Some(curve) = build_cubic_hermite_nurbs(&params, &way.points, &tangents) else {
            return Ok(None);
        };
        let Some(residuals) = span_residuals(ctx, &curve, &params, |_, point| {
            Ok(near(point)?.map(|(nearest, _)| point.distance(nearest)))
        })?
        else {
            return Ok(None);
        };
        let finer = if refinement < MARCH_REFINEMENTS {
            way.refined(near, &residuals, tol)?
        } else {
            None
        };
        let Some(finer) = finer else {
            let residual = worst(&residuals);
            return Ok(
                (residual <= tol.max(EPS_MARCH_RESIDUAL_MAX)).then_some((curve, residual, round))
            );
        };
        way = finer;
    }
    Ok(None)
}

/// The cubic through `points`. A tangent gives a line: its sign follows the
/// polygon.
fn build_cubic_hermite_nurbs(
    params: &[f64],
    points: &[Point3],
    tangents: &[Option<Vector3>],
) -> Option<NurbsCurve> {
    let n = points.len();
    if n < 2 || params.len() != n || tangents.len() != n {
        return None;
    }
    if n == 2 {
        return exact_line_nurbs(points[0], points[1], [params[0], params[1]]);
    }
    let m = n.checked_sub(1)?;
    let mut spans = Vec::with_capacity(m);
    for (points, params) in points.windows(2).zip(params.windows(2)) {
        let width = params[1] - params[0];
        if !width.is_finite() || width <= 0.0 {
            return None;
        }
        spans.push((width, points[1].vector_from(points[0]).scale(1.0 / width)));
    }
    let mut derivs = Vec::with_capacity(n);
    for i in 0..n {
        let next_i = i.checked_add(1)?;
        // The slope at a point of the parabola through three points.
        let ((h0, d0), (h1, d1), sign) = if i == 0 {
            (spans[0], spans[1], -1.0)
        } else if next_i == n {
            (spans[n.checked_sub(2)?], spans[n.checked_sub(3)?], -1.0)
        } else {
            (spans[i.checked_sub(1)?], spans[i], 1.0)
        };
        let weight = sign * h0 / (h0 + h1);
        let s0 = d0.scale(1.0 - weight);
        let s1 = d1.scale(weight);
        let raw = Vector3::new(s0.x + s1.x, s0.y + s1.y, s0.z + s1.z);
        let d = if let Some(unit_tan) = tangents[i] {
            let along = raw.dot(unit_tan);
            let speed = along.abs().max(raw.norm() * 0.5);
            unit_tan.scale(speed.copysign(along))
        } else {
            raw
        };
        derivs.push(d);
    }
    let three_m = 3_usize.checked_mul(m)?;
    let mut poles = Vec::with_capacity(three_m.checked_add(1)?);
    let mut knots = Vec::with_capacity(three_m.checked_add(5)?);
    knots.extend_from_slice(&[params[0], params[0], params[0], params[0]]);
    poles.push(points[0]);
    for (i, (width, _)) in spans.into_iter().enumerate() {
        let next_i = i.checked_add(1)?;
        poles.push(points[i].translated(derivs[i], width / 3.0));
        poles.push(points[next_i].translated(derivs[next_i], -width / 3.0));
        poles.push(points[next_i]);
        let mult = if next_i == m { 4 } else { 3 };
        for _ in 0..mult {
            knots.push(params[next_i]);
        }
    }
    NurbsCurve::new(3, knots, NurbsPoles3::Polynomial { points: poles }, false).ok()
}

/// The largest `distance` of `curve` at three parameters of each span.
fn span_residuals(
    ctx: &DecodeContext<'_>,
    curve: &NurbsCurve,
    params: &[f64],
    distance: impl Fn(f64, Point3) -> Result<Option<f64>, CodecError>,
) -> Result<Option<Vec<f64>>, CodecError> {
    let solved = SolvedCurveGeometry::Nurbs(curve.clone());
    let mut residuals = Vec::with_capacity(params.len());
    for pair in params.windows(2) {
        let mut residual = 0.0_f64;
        for fraction in [0.25, 0.5, 0.75] {
            let t = pair[0] + (pair[1] - pair[0]) * fraction;
            let point = cadmpeg_ir::eval::decode::curve_point(ctx, &solved, t);
            let Some(point) = settled(point)? else {
                return Ok(None);
            };
            let Some(at) = distance(t, point.get())? else {
                return Ok(None);
            };
            residual = residual.max(at);
        }
        residuals.push(residual);
    }
    Ok(Some(residuals))
}

fn farthest_support_distance(
    ctx: &DecodeContext<'_>,
    point: Point3,
    supports: [&SurfaceGeometry; 2],
) -> Result<Option<f64>, CodecError> {
    let mut farthest = 0.0_f64;
    for surface in supports {
        let Some(d) = point_surface_distance(ctx, point, surface)? else {
            return Ok(None);
        };
        farthest = farthest.max(d);
    }
    Ok(Some(farthest))
}

fn verify_candidate(
    ctx: &DecodeContext<'_>,
    curve: &NurbsCurve,
    uses: &[EdgeUseContext],
    surfaces: &[&SurfaceGeometry],
    [endpoint_tol, support_tol]: [f64; 2],
) -> Result<bool, CodecError> {
    let mut reversed = curve.clone();
    reversed.reverse_parameterization();
    let solved_fwd = SolvedCurveGeometry::Nurbs(curve.clone());
    let solved_rev = SolvedCurveGeometry::Nurbs(reversed);
    for u in uses {
        let (Some(range), Some(start), Some(end)) = (u.raw_range, u.start, u.end) else {
            return Ok(false);
        };
        let solved = match u.sense {
            Sense::Forward => &solved_fwd,
            Sense::Reversed => &solved_rev,
        };
        let eval_pt = |t: f64| -> Result<Option<Point3>, CodecError> {
            let point = cadmpeg_ir::eval::decode::curve_point(ctx, solved, t);
            Ok(settled(point)?.map(cadmpeg_ir::scalar::FinitePoint3::get))
        };
        let (Some(at_start), Some(at_end)) = (eval_pt(range[0])?, eval_pt(range[1])?) else {
            return Ok(false);
        };
        if at_start.distance(start) > endpoint_tol || at_end.distance(end) > endpoint_tol {
            return Ok(false);
        }
        if !surfaces.is_empty() {
            for frac in [0.25, 0.5, 0.75] {
                let t = range[0] + (range[1] - range[0]) * frac;
                let Some(mid) = eval_pt(t)? else {
                    return Ok(false);
                };
                for &surf in surfaces {
                    let Some(d) = point_surface_distance(ctx, mid, surf)? else {
                        return Ok(false);
                    };
                    if d > support_tol {
                        return Ok(false);
                    }
                }
            }
        }
    }
    Ok(true)
}

fn point_surface_distance(
    ctx: &DecodeContext<'_>,
    point: Point3,
    surface: &SurfaceGeometry,
) -> Result<Option<f64>, CodecError> {
    let Some(solved) = surface.solved() else {
        return Ok(None);
    };
    let SolvedSurfaceGeometry::Nurbs(nurbs) = solved else {
        return Ok(solved.signed_distance(point).map(f64::abs));
    };
    let foot =
        cadmpeg_ir::eval::nurbs_surface_parameter_and_point_near_point(ctx, nurbs, point, None)?;
    Ok(foot.map(|(_, foot)| foot.get().distance(point)))
}

#[cfg(test)]
mod tests {
    use super::{
        build_cubic_hermite_nurbs, farthest_support_distance, fit_from_pcurve, intersection_near,
        march_surface_intersection, plane_cylinder_intersection, plane_plane_intersection,
        plane_sphere_intersection, recover_cacheless_intcurve, CurveSpan, EdgeUseContext, Sense,
        WayRound,
    };
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_ir::geometry::analytic::{
        CylinderSurface, PlaneSurface, SphereSurface, TorusSurface,
    };
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
    use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    /// Planes a few arc seconds apart still have an exact line, here far from
    /// the origin of the coordinates.
    #[test]
    fn two_planes_that_are_almost_parallel_give_their_line() {
        let at = |y| Point3::new(400.0, y, 7.0);
        let plane = |tilt: f64| {
            let normal = Vector3::new(tilt.sin(), 0.0, tilt.cos());
            PlaneSurface::try_new(at(-50.0), normal, Vector3::new(0.0, 1.0, 0.0)).unwrap()
        };
        let span = CurveSpan {
            domain: [0.0, 1.0],
            p_lo: at(2.0),
            p_hi: at(9.0),
            tol: 1.0e-3,
        };
        let line = plane_plane_intersection(&plane(0.0), &plane(5.0e-6), span).unwrap();
        for (pole, y) in line.control_points().into_iter().zip([2.0, 9.0]) {
            assert!(pole.get().distance(at(y)) < 1.0e-6);
        }
        assert!(plane_plane_intersection(&plane(0.0), &plane(0.0), span).is_none());
    }

    #[test]
    fn a_rounded_radius_keeps_the_line_on_which_a_plane_touches_a_cylinder() {
        let plane = PlaneSurface::try_new(
            Point3::new(10.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .expect("plane");
        let span = CurveSpan {
            domain: [0.0, 10.0],
            p_lo: Point3::new(10.0, 0.0, 0.0),
            p_hi: Point3::new(10.0, 0.0, 10.0),
            tol: 1.0e-3,
        };
        for radius in [10.0 - 1.0e-6, 10.0 + 1.0e-6] {
            let cylinder = CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .expect("cylinder");
            assert!(
                plane_cylinder_intersection(&plane, &cylinder, span, None).is_some(),
                "radius {radius}"
            );
        }
    }

    fn cylinder(axis: Vector3, radius: f64) -> SurfaceGeometry {
        let reference = Vector3::new(axis.y, axis.z, axis.x);
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(Point3::new(0.0, 0.0, 0.0), axis, reference, radius).unwrap(),
        ))
    }

    /// The point at `angle` on the smaller of two crossing cylinders, on the
    /// branch that lies on the larger one.
    fn crossing(angle: f64, [small, large]: [f64; 2]) -> Point3 {
        let (sin, cos) = angle.sin_cos();
        let y = small * sin;
        Point3::new(small * cos, y, (large * large - y * y).sqrt())
    }

    /// The largest distance of `curve` from the two crossing cylinders at the
    /// given fractions of each span, span by span.
    fn span_errors(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        curve: &NurbsCurve,
        [small, large]: [f64; 2],
        fractions: &[f64],
    ) -> Vec<f64> {
        let mut knots = curve.knots().to_vec();
        knots.dedup();
        let solved = SolvedCurveGeometry::Nurbs(curve.clone());
        knots
            .windows(2)
            .map(|span| {
                fractions.iter().fold(0.0_f64, |worst, fraction| {
                    let at = span[0] + (span[1] - span[0]) * fraction;
                    let p = cadmpeg_ir::eval::decode::curve_point(ctx, &solved, at)
                        .unwrap()
                        .get();
                    worst
                        .max((p.x.hypot(p.y) - small).abs())
                        .max((p.y.hypot(p.z) - large).abs())
                })
            })
            .collect()
    }

    #[test]
    fn a_marched_curve_leaves_its_supports_at_the_far_end_no_more_than_at_the_near_end() {
        let radii = [10.0, 10.5];
        let supports = [
            cylinder(Vector3::new(0.0, 0.0, 1.0), radii[0]),
            cylinder(Vector3::new(1.0, 0.0, 0.0), radii[1]),
        ];
        let span = CurveSpan {
            domain: [0.0, 1.0],
            p_lo: crossing(0.2, radii),
            p_hi: crossing(1.4, radii),
            tol: 1.0e-3,
        };
        crate::test_support::with_service_context(&[], |ctx| {
            let (curve, ..) =
                march_surface_intersection(ctx, [&supports[0], &supports[1]], span, None)
                    .unwrap()
                    .expect("the march reaches the far end");
            let errors = span_errors(ctx, &curve, radii, &[0.25, 1.0 / 3.0, 0.5, 0.75]);
            let [.., before_last, last] = errors.as_slice() else {
                panic!("more than one span")
            };
            assert!(
                *last <= 4.0 * before_last,
                "the last span bows by {last}, the one before by {before_last}"
            );
        })
        .unwrap();
    }

    #[test]
    fn the_residual_of_a_marched_curve_holds_between_the_middles_of_its_spans() {
        let radii = [10.0, 10.05];
        let supports = [
            cylinder(Vector3::new(0.0, 0.0, 1.0), radii[0]),
            cylinder(Vector3::new(1.0, 0.0, 0.0), radii[1]),
        ];
        crate::test_support::with_service_context(&[], |ctx| {
            for [from, to] in [[0.2, 1.4], [1.0, 1.56], [0.1, 1.3]] {
                let span = CurveSpan {
                    domain: [0.0, 1.0],
                    p_lo: crossing(from, radii),
                    p_hi: crossing(to, radii),
                    tol: 1.0e-3,
                };
                let (curve, residual, _) =
                    march_surface_intersection(ctx, [&supports[0], &supports[1]], span, None)
                        .unwrap()
                        .expect("the march reaches the far end");
                let worst = span_errors(ctx, &curve, radii, &[0.25, 0.5, 0.75])
                    .into_iter()
                    .fold(0.0_f64, f64::max);
                assert!(
                    worst <= residual * (1.0 + 1.0e-6) + 1.0e-12,
                    "[{from}, {to}]: the curve leaves its supports by {worst}, not {residual}"
                );
            }
        })
        .unwrap();
    }

    /// The direction of the tangent that the intersection gives depends on the
    /// order of the two supports; the fitted curve must not.
    #[test]
    fn a_pcurve_fit_does_not_depend_on_the_order_of_the_supports() {
        let radii = [10.0, 14.0];
        let supports = [
            cylinder(Vector3::new(0.0, 0.0, 1.0), radii[0]),
            cylinder(Vector3::new(1.0, 0.0, 0.0), radii[1]),
        ];
        let angles: Vec<f64> = (0..=16).map(|i| 0.2 + 0.05 * f64::from(i)).collect();
        // The reference of the first cylinder is +y: its angle runs from there.
        let points = angles
            .iter()
            .map(|&angle| {
                let p = crossing(angle, radii);
                let u = (-p.x).atan2(p.y);
                cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(u, p.z))
                    .unwrap()
            })
            .collect::<Vec<_>>();
        let mut knots = vec![angles[0]];
        knots.extend(&angles);
        knots.push(angles[16]);
        let pcurve = PcurveNurbs::new(1, knots, PcurveNurbsPoles::Polynomial { points }, false)
            .expect("a polyline pcurve");
        let span = CurveSpan {
            domain: [angles[0], angles[16]],
            p_lo: crossing(angles[0], radii),
            p_hi: crossing(angles[16], radii),
            tol: 1.0e-2,
        };
        crate::test_support::with_service_context(&[], |ctx| {
            let residual = |pair: [&SurfaceGeometry; 2]| {
                fit_from_pcurve(ctx, &supports[0], &pcurve, false, Some(pair), span)
                    .unwrap()
                    .expect("the pcurve gives a fit")
                    .1
            };
            let [one, other] = [
                residual([&supports[0], &supports[1]]),
                residual([&supports[1], &supports[0]]),
            ];
            assert!(one.max(other) < 1.0e-3, "residuals {one} and {other}");
        })
        .unwrap();
    }

    #[test]
    fn a_fitted_curve_does_not_depend_on_the_side_of_the_tangents() {
        let params = [0.0, 0.5, 1.0, 1.5];
        let points = params.map(|t: f64| Point3::new(t.cos(), t.sin(), 0.0));
        let along = params.map(|t| Some(Vector3::new(-t.sin(), t.cos(), 0.0)));
        let against = along.map(|tangent| tangent.map(|tangent| tangent.scale(-1.0)));
        let forward = build_cubic_hermite_nurbs(&params, &points, &along).expect("fitted curve");
        let backward = build_cubic_hermite_nurbs(&params, &points, &against).expect("fitted curve");
        assert_eq!(forward, backward);
    }

    fn with_context<T>(body: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        body(&DecodeContext::new(&arena, &policy, DecodeDepth::Design))
    }

    /// A ring with the radii 10 and 2 on the plane `z = 0`.
    fn ring() -> SurfaceGeometry {
        let up = Vector3::new(0.0, 0.0, 1.0);
        let along = Vector3::new(1.0, 0.0, 0.0);
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(Point3::new(0.0, 0.0, 2.0), up, along, 10.0, 2.0).unwrap(),
        ))
    }

    fn floor(height: f64) -> SurfaceGeometry {
        let up = Vector3::new(0.0, 0.0, 1.0);
        let along = Vector3::new(1.0, 0.0, 0.0);
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(Point3::new(0.0, 0.0, height), up, along).unwrap(),
        ))
    }

    /// A flat patch over `x` and over `y` from -20 to 20.
    fn patch(x: [f64; 2], height: f64) -> SurfaceGeometry {
        let y = [-20.0, 20.0];
        let axis = |over: [f64; 2]| {
            NurbsSurfaceAxis::new(1, vec![over[0], over[0], over[1], over[1]], false)
        };
        let rows = x.map(|x| y.map(|y| Point3::new(x, y, height)).to_vec());
        let poles = NurbsPoleGrid::Polynomial {
            rows: rows.to_vec(),
        };
        let patch = NurbsSurface::new(axis(x), axis(y), poles, false).unwrap();
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(patch))
    }

    /// Radius of the outer circle in which the ring meets the plane at `height`.
    fn circle_radius(height: f64) -> f64 {
        10.0 + (4.0 - (height - 2.0).powi(2)).sqrt()
    }

    /// Marches from `ends[0]` to `ends[1]` on that circle. Gives the angle of the
    /// middle of the curve, after a check of the curve against the circle, and
    /// what tells the way.
    fn marched_middle(
        base: &SurfaceGeometry,
        height: f64,
        ends: [f64; 2],
        range: f64,
        middle: Option<f64>,
    ) -> (f64, WayRound) {
        let radius = circle_radius(height);
        let on = |angle: f64| Point3::new(radius * angle.cos(), radius * angle.sin(), height);
        let span = CurveSpan {
            domain: [0.0, range],
            p_lo: on(ends[0]),
            p_hi: on(ends[1]),
            tol: 1.0e-3,
        };
        with_context(|ctx| {
            let supports = [base, &ring()];
            let marched = march_surface_intersection(ctx, supports, span, middle.map(on)).unwrap();
            let (curve, residual, way) = marched.unwrap();
            let solved = SolvedCurveGeometry::Nurbs(curve);
            let at = |step: u32| {
                let parameter = range * f64::from(step) / 400.0;
                cadmpeg_ir::eval::decode::curve_point(ctx, &solved, parameter)
                    .unwrap()
                    .get()
            };
            let aside = (0..=400)
                .map(|step| (at(step).x.hypot(at(step).y) - radius).abs())
                .fold(0.0, f64::max);
            assert!(
                aside <= residual + 1.0e-4,
                "{aside} mm off, {residual} stated"
            );
            let middle = at(200).y.atan2(at(200).x).rem_euclid(TAU);
            (middle, way)
        })
    }

    const TOUCHING: f64 = 0.0;
    const CROSSING: f64 = 1.0;

    fn assert_middle(found: (f64, WayRound), middle: f64, way: WayRound) {
        assert!(
            (found.0 - middle).abs() < 1.0e-3,
            "{} is not {middle}",
            found.0
        );
        assert_eq!(found.1, way);
    }

    #[test]
    fn a_march_round_a_closed_intersection_takes_the_way_of_the_middle_sample() {
        for height in [TOUCHING, CROSSING] {
            for turn in [FRAC_PI_2, PI, 1.5 * PI] {
                let middle = 0.5 * turn;
                let found = marched_middle(&floor(height), height, [0.0, turn], 1.0, Some(middle));
                assert_middle(found, middle, WayRound::Stated);
            }
        }
    }

    #[test]
    fn a_march_round_a_closed_intersection_takes_the_way_of_the_parameter_interval() {
        for height in [TOUCHING, CROSSING] {
            for turn in [FRAC_PI_2, 1.5 * PI] {
                let centimetres = turn * circle_radius(height) / 10.0;
                for range in [turn, centimetres] {
                    let found = marched_middle(&floor(height), height, [0.0, turn], range, None);
                    assert_middle(found, 0.5 * turn, WayRound::Stated);
                }
            }
        }
    }

    #[test]
    fn a_march_round_a_closed_intersection_assumes_the_shorter_way_where_nothing_tells() {
        for height in [TOUCHING, CROSSING] {
            for (turn, range, middle) in [
                (0.02, 5.0, 0.01),
                (FRAC_PI_2, 1.0, 0.25 * PI),
                (1.5 * PI, 1.0, 1.75 * PI),
            ] {
                let found = marched_middle(&floor(height), height, [0.0, turn], range, None);
                assert_middle(found, middle, WayRound::Assumed);
            }
            let (_, way) = marched_middle(&floor(height), height, [0.0, PI], PI, None);
            assert_eq!(way, WayRound::Assumed);
            let elsewhere = Some(0.75 * PI);
            let found = marched_middle(
                &patch([-1.0, 20.0], height),
                height,
                [0.0, 1.0],
                9.0,
                elsewhere,
            );
            assert_middle(found, 0.5, WayRound::Assumed);
        }
    }

    #[test]
    fn a_march_takes_the_only_way_that_stays_on_both_surfaces() {
        let third = PI / 3.0;
        for height in [TOUCHING, CROSSING] {
            let left = patch([-20.0, 7.0], height);
            let far = marched_middle(&left, height, [third, 5.0 * third], 1.0, None);
            assert_middle(far, PI, WayRound::Stated);
            let right = patch([-7.0, 20.0], height);
            let near = marched_middle(&right, height, [0.0, third], 1.0, None);
            assert_middle(near, 0.5 * third, WayRound::Stated);
        }
    }

    #[test]
    fn a_circular_section_assumes_the_shorter_arc_where_nothing_tells() {
        let up = Vector3::new(0.0, 0.0, 1.0);
        let along = Vector3::new(1.0, 0.0, 0.0);
        let center = Point3::new(0.0, 0.0, 0.0);
        let plane = PlaneSurface::try_new(center, up, along).unwrap();
        let sphere = SphereSurface::try_new(center, up, along, 10.0).unwrap();
        let on = |angle: f64| Point3::new(10.0 * angle.cos(), 10.0 * angle.sin(), 0.0);
        for (turn, range, sample, middle, way) in [
            (1.5 * PI, 1.5 * PI, None, 0.75 * PI, WayRound::Stated),
            (1.5 * PI, 1.0, Some(0.75 * PI), 0.75 * PI, WayRound::Stated),
            (1.5 * PI, 1.0, None, 1.75 * PI, WayRound::Assumed),
            (FRAC_PI_2, 1.0, None, 0.25 * PI, WayRound::Assumed),
            (TAU, TAU, None, PI, WayRound::Assumed),
        ] {
            let span = CurveSpan {
                domain: [0.0, range],
                p_lo: on(0.0),
                p_hi: if turn == TAU { on(0.0) } else { on(turn) },
                tol: 1.0e-3,
            };
            let (curve, found) =
                plane_sphere_intersection(&plane, &sphere, span, sample.map(on)).unwrap();
            assert_eq!(found, way, "{turn} {range}");
            let solved = SolvedCurveGeometry::Nurbs(curve);
            let at = with_context(|ctx| {
                cadmpeg_ir::eval::decode::curve_point(ctx, &solved, 0.5 * range)
                    .unwrap()
                    .get()
            });
            assert!(at.distance(on(middle)) < 1.0e-6, "{turn} {range}: {at:?}");
        }
    }

    #[test]
    fn a_point_beside_a_contact_is_as_far_from_it_as_it_is_aside() {
        let supports = [&floor(0.0), &ring()];
        let beside = Point3::new(10.02, 0.0, 0.0);
        with_context(|ctx| {
            let (contact, _) = intersection_near(ctx, supports, beside, beside)
                .unwrap()
                .unwrap();
            assert!((contact.distance(beside) - 0.02).abs() < 1.0e-4);
            let off = farthest_support_distance(ctx, beside, supports)
                .unwrap()
                .unwrap();
            assert!(off < 2.0e-4);
        });
    }

    #[test]
    fn a_pcurve_fit_with_a_large_residual_is_kept_but_does_not_widen_endpoint_checks() {
        use cadmpeg_ir::math::Point2;
        use cadmpeg_ir::scalar::FinitePoint2;

        let cyl_solved = SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(0.0, 1.0, 0.0),
                10.0,
            )
            .unwrap(),
        );
        let cyl = SurfaceGeometry::Solved(cyl_solved.clone());
        let pcurve = PcurveNurbs::new(
            1,
            vec![0.0, 0.0, 0.5, 1.0, 1.0],
            PcurveNurbsPoles::Polynomial {
                points: vec![
                    FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
                    FinitePoint2::new(Point2::new(0.5, 50.0)).unwrap(),
                    FinitePoint2::new(Point2::new(1.0, 0.0)).unwrap(),
                ],
            },
            false,
        )
        .expect("a polyline pcurve with a sharp corner");
        let (kept, rejected) = with_context(|ctx| {
            let start = cadmpeg_ir::eval::decode::surface_point(ctx, &cyl_solved, 0.0, 0.0)
                .unwrap()
                .get();
            let end = cadmpeg_ir::eval::decode::surface_point(ctx, &cyl_solved, 1.0, 0.0)
                .unwrap()
                .get();
            let primary = EdgeUseContext {
                start: Some(start),
                end: Some(end),
                raw_range: Some([0.0, 1.0]),
                sense: Sense::Forward,
                tolerance: 1.0e-3,
                adjacent_surfaces: vec![1],
                coedge_pcurves: vec![(1, pcurve)],
            };
            let kept = recover_cacheless_intcurve(
                ctx,
                false,
                None,
                |id| (id == 1).then_some(&cyl),
                std::slice::from_ref(&primary),
            )
            .unwrap();
            let mismatched_use = EdgeUseContext {
                start: Some(Point3::new(start.x, start.y, start.z + 0.1)),
                end: Some(end),
                raw_range: Some([0.0, 1.0]),
                sense: Sense::Forward,
                tolerance: 1.0e-3,
                adjacent_surfaces: Vec::new(),
                coedge_pcurves: Vec::new(),
            };
            let rejected = recover_cacheless_intcurve(
                ctx,
                false,
                None,
                |id| (id == 1).then_some(&cyl),
                &[primary, mismatched_use],
            )
            .unwrap();
            (kept, rejected)
        });
        let kept = kept.expect("a fitted curve with exact endpoints is kept with its residual");
        let residual = kept.max_residual.expect("residual reported in loss");
        assert!(residual > 0.1, "expected large residual, got {residual}");
        assert!(
            rejected.is_none(),
            "endpoint check must use primary.tolerance instead of widening to residual {residual}"
        );
    }

    #[test]
    fn point_surface_distance_finds_true_foot_on_tightly_folded_surface() {
        use super::point_surface_distance;

        let u_count = 33usize;
        let mut u_knots = vec![0.0; 4];
        for i in 1..=(u_count - 4) {
            u_knots.push(
                f64::from(u32::try_from(i).unwrap())
                    / f64::from(u32::try_from(u_count - 3).unwrap()),
            );
        }
        u_knots.extend([1.0; 4]);
        let u_axis = NurbsSurfaceAxis::new(3, u_knots, false);
        let v_axis = NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
        let denom = f64::from(u32::try_from(u_count - 1).unwrap());
        let rows: Vec<Vec<Point3>> = (0..u_count)
            .map(|i| {
                let u = f64::from(u32::try_from(i).unwrap()) / denom;
                let x = 100.0 * u;
                let z = 20.0 * (TAU * 8.0 * u).sin();
                vec![Point3::new(x, -10.0, z), Point3::new(x, 10.0, z)]
            })
            .collect();
        let nurbs =
            NurbsSurface::new(u_axis, v_axis, NurbsPoleGrid::Polynomial { rows }, false).unwrap();
        let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs.clone()));
        let on_peak = with_context(|ctx| {
            let point = cadmpeg_ir::eval::decode::surface_point(
                ctx,
                &SolvedSurfaceGeometry::Nurbs(nurbs),
                1.0 / 32.0,
                0.5,
            )
            .unwrap()
            .get();
            let dist = point_surface_distance(ctx, point, &surface)
                .unwrap()
                .expect("distance to folded surface");
            (point, dist)
        });
        assert!(
            on_peak.1 < 1.0e-3,
            "point {:?} on the surface reported distance {} mm",
            on_peak.0,
            on_peak.1
        );
    }

    #[test]
    fn a_coedge_pcurve_recovers_a_reversed_intcurve_on_a_forward_edge() {
        let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ));
        // Coedge pcurve parameterized in the un-reversed curve domain [10, 20]:
        // t = 10 -> (10, 0), t = 20 -> (20, 0).
        let pcurve = PcurveNurbs::new(
            1,
            vec![10.0, 10.0, 20.0, 20.0],
            PcurveNurbsPoles::Polynomial {
                points: vec![
                    cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(10.0, 0.0))
                        .unwrap(),
                    cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(20.0, 0.0))
                        .unwrap(),
                ],
            },
            false,
        )
        .unwrap();
        // Forward edge using a reversed intcurve spans t in [-20, -10] from (20, 0, 0) to (10, 0, 0).
        let uses = [EdgeUseContext {
            start: Some(Point3::new(20.0, 0.0, 0.0)),
            end: Some(Point3::new(10.0, 0.0, 0.0)),
            raw_range: Some([-20.0, -10.0]),
            sense: Sense::Forward,
            tolerance: 1.0e-3,
            adjacent_surfaces: vec![0],
            coedge_pcurves: vec![(0, pcurve)],
        }];
        let recovered = with_context(|ctx| {
            recover_cacheless_intcurve(ctx, true, None, |id| (id == 0).then_some(&plane), &uses)
                .unwrap()
                .expect("reversed intcurve should recover from un-reversed coedge pcurve")
        });
        let solved = SolvedCurveGeometry::Nurbs(recovered.curve);
        with_context(|ctx| {
            let p_start = cadmpeg_ir::eval::decode::curve_point(ctx, &solved, -20.0)
                .unwrap()
                .get();
            let p_end = cadmpeg_ir::eval::decode::curve_point(ctx, &solved, -10.0)
                .unwrap()
                .get();
            assert!(p_start.distance(Point3::new(20.0, 0.0, 0.0)) < 1.0e-6);
            assert!(p_end.distance(Point3::new(10.0, 0.0, 0.0)) < 1.0e-6);
        });
    }

    #[test]
    fn a_coedge_pcurve_recovers_an_intcurve_beside_an_unknown_surface() {
        let unknown = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
        let cyl = cylinder(Vector3::new(0.0, 0.0, 1.0), 10.0);
        // Non-isoline quadratic pcurve on a cylinder so recovery goes through
        // `fit_from_pcurve` rather than `analytic_surface_isoline_along`.
        let pcurve = PcurveNurbs::new(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            PcurveNurbsPoles::Polynomial {
                points: vec![
                    cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(0.0, 0.0))
                        .unwrap(),
                    cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(0.5, 5.0))
                        .unwrap(),
                    cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(1.0, 10.0))
                        .unwrap(),
                ],
            },
            false,
        )
        .unwrap();
        let on_cyl = |u: f64, v: f64| {
            // `cylinder(axis = +Z)` uses reference `(0, 1, 0)` and `axis × ref = (-1, 0, 0)`.
            Point3::new(-10.0 * u.sin(), 10.0 * u.cos(), v)
        };
        let uses = [EdgeUseContext {
            start: Some(on_cyl(0.0, 0.0)),
            end: Some(on_cyl(1.0, 10.0)),
            raw_range: Some([0.0, 1.0]),
            sense: Sense::Forward,
            tolerance: 1.0e-3,
            adjacent_surfaces: vec![0, 1],
            coedge_pcurves: vec![(1, pcurve)],
        }];
        let lookup = |id| match id {
            0 => Some(&unknown),
            1 => Some(&cyl),
            _ => None,
        };
        let recovered = with_context(|ctx| {
            recover_cacheless_intcurve(ctx, false, None, lookup, &uses)
                .unwrap()
                .expect("curved coedge pcurve should still fit beside an unknown adjacent surface")
        });
        assert!(recovered.max_residual.is_some());
        let solved = SolvedCurveGeometry::Nurbs(recovered.curve);
        with_context(|ctx| {
            for (t, u, v) in [(0.0, 0.0, 0.0), (0.5, 0.5, 5.0), (1.0, 1.0, 10.0)] {
                let p = cadmpeg_ir::eval::decode::curve_point(ctx, &solved, t)
                    .unwrap()
                    .get();
                assert!(p.distance(on_cyl(u, v)) < 1.0e-3, "at t={t}: {p:?}");
            }
        });
    }

    #[test]
    fn pcurve_fit_includes_clustered_interior_knots() {
        use cadmpeg_ir::math::Point2;
        use cadmpeg_ir::scalar::FinitePoint2;

        // Place a tight cluster of interior knots inside a single 1/32 uniform bin.
        let pcurve = PcurveNurbs::new(
            1,
            vec![0.0, 0.0, 0.010, 0.012, 0.014, 1.0, 1.0],
            PcurveNurbsPoles::Polynomial {
                points: vec![
                    FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
                    FinitePoint2::new(Point2::new(0.0, 1.0)).unwrap(),
                    FinitePoint2::new(Point2::new(0.0, 5.0)).unwrap(),
                    FinitePoint2::new(Point2::new(0.0, 1.0)).unwrap(),
                    FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
                ],
            },
            false,
        )
        .unwrap();
        let params = super::pcurve_fit_params(&pcurve, false, [0.0, 1.0]);
        for expected in [0.010, 0.012, 0.014] {
            assert!(
                params.iter().any(|&t| (t - expected).abs() < 1.0e-9),
                "missing clustered knot {expected} in {params:?}"
            );
        }
        let rev_params = super::pcurve_fit_params(&pcurve, true, [-1.0, 0.0]);
        for expected in [-0.014, -0.012, -0.010] {
            assert!(
                rev_params.iter().any(|&t| (t - expected).abs() < 1.0e-9),
                "missing negated clustered knot {expected} in {rev_params:?}"
            );
        }
    }

    #[test]
    fn blend_contact_recovery_projects_spine_onto_adjacent_analytic_support() {
        use crate::nurbs::proc_surface::{
            DecodedProceduralSurface, DecodedProceduralSurfaceDefinition,
        };
        use cadmpeg_ir::geometry::blends::BlendCrossSection;
        use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
        use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

        // Plane z = 0 with a circular rolling-ball blend (r = 2) whose spine runs along
        // (t, 5, 2) for t in [0, 10]. Contact track on the plane is (t, 5, 0).
        let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ));
        let blend_surf = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
        let spine = NurbsCurve::new(
            1,
            vec![0.0, 0.0, 10.0, 10.0],
            NurbsPoles3::Polynomial {
                points: vec![Point3::new(0.0, 5.0, 2.0), Point3::new(10.0, 5.0, 2.0)],
            },
            false,
        )
        .unwrap();
        let blend = DecodedProceduralSurface::legacy(
            DecodedProceduralSurfaceDefinition::Blend {
                supports: Box::new([Some(plane.clone()), None]),
                spine: Some(spine),
                radius_offsets: [2.0, 2.0],
                cross_section: BlendCrossSection::Circular,
                native: None,
            },
            None,
        );
        let uses = [EdgeUseContext {
            start: Some(Point3::new(2.0, 5.0, 0.0)),
            end: Some(Point3::new(8.0, 5.0, 0.0)),
            raw_range: Some([2.0, 8.0]),
            sense: Sense::Forward,
            tolerance: 1.0e-3,
            adjacent_surfaces: vec![0, 1],
            coedge_pcurves: Vec::new(),
        }];
        with_context(|ctx| {
            let recovered = super::recover_cacheless_intcurve_with_blends(
                ctx,
                false,
                None,
                |id| match id {
                    0 => Some(&plane),
                    1 => Some(&blend_surf),
                    _ => None,
                },
                |id| (id == 1).then_some(&blend),
                &uses,
            )
            .unwrap()
            .expect("blend contact curve should recover");
            let solved = SolvedCurveGeometry::Nurbs(recovered.curve);
            for t in [2.0, 5.0, 8.0] {
                let p = cadmpeg_ir::eval::decode::curve_point(ctx, &solved, t)
                    .unwrap()
                    .get();
                assert!(
                    p.distance(Point3::new(t, 5.0, 0.0)) < 1.0e-6,
                    "at t={t}: {p:?}"
                );
            }
            // Mismatched vertex off the contact track must be rejected.
            let bad_uses = [EdgeUseContext {
                start: Some(Point3::new(2.0, 9.0, 0.0)),
                end: Some(Point3::new(8.0, 5.0, 0.0)),
                raw_range: Some([2.0, 8.0]),
                sense: Sense::Forward,
                tolerance: 1.0e-3,
                adjacent_surfaces: vec![0, 1],
                coedge_pcurves: Vec::new(),
            }];
            let rejected = super::recover_cacheless_intcurve_with_blends(
                ctx,
                false,
                None,
                |id| match id {
                    0 => Some(&plane),
                    1 => Some(&blend_surf),
                    _ => None,
                },
                |id| (id == 1).then_some(&blend),
                &bad_uses,
            )
            .unwrap();
            assert!(rejected.is_none());
        });
    }
}
