// SPDX-License-Identifier: Apache-2.0
//! Carrier evaluation through the IR evaluator's decode admission.
//!
//! Every function spends the caller's [`DecodeContext`] and answers `None`
//! where the evaluator has no finite value, so a shared projection can
//! evaluate stored carriers without a host evaluator hook.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::units::FinitePoint3;

pub(crate) fn curve_point(
    ctx: &DecodeContext<'_>,
    curve: &CurveGeometry,
    parameter: f64,
) -> Result<Option<FinitePoint3>, CodecError> {
    Ok(cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::curve_point(ctx, curve, parameter),
    )?)
}

/// The derivative vector of a curve carrier at `parameter`, or `None` where
/// the evaluator has no finite value.
pub(crate) fn curve_tangent(
    ctx: &DecodeContext<'_>,
    curve: &CurveGeometry,
    parameter: f64,
) -> Result<Option<cadmpeg_ir::units::FiniteVector3>, CodecError> {
    Ok(cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::curve_tangent(ctx, curve, parameter),
    )?)
}

pub(crate) fn pcurve_uv(
    ctx: &DecodeContext<'_>,
    pcurve: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
    parameter: f64,
) -> Result<Option<cadmpeg_ir::units::FinitePoint2>, CodecError> {
    Ok(cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::pcurve_uv(ctx, pcurve, parameter),
    )?)
}

pub(crate) fn nurbs_curve_point(
    ctx: &DecodeContext<'_>,
    curve: &NurbsCurve,
    parameter: f64,
) -> Result<Option<FinitePoint3>, CodecError> {
    Ok(cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, curve, parameter),
    )?)
}

pub(crate) fn nurbs_surface_point(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    u: f64,
    v: f64,
) -> Result<Option<FinitePoint3>, CodecError> {
    Ok(cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::nurbs_surface_point(ctx, surface, u, v),
    )?)
}

fn surface_inverse_key(
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    point: cadmpeg_ir::math::Point3,
    seed: Option<cadmpeg_ir::math::Point2>,
) -> Option<super::replay_solves::CompactInputKey> {
    use super::replay_solves::{CompactInputKey, KeySink};
    let mut key = CompactInputKey::default();
    key.add([point.x.to_bits(), point.y.to_bits(), point.z.to_bits()].into_iter())?;
    match seed {
        Some(seed) => key.add([1, seed.u.to_bits(), seed.v.to_bits()].into_iter())?,
        None => key.add([0].into_iter())?,
    }
    key.nurbs_surface(surface)?;
    Some(key)
}

/// The parameters of the point of one B-spline surface nearest `point`, from
/// `seed` when one is supplied.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
pub fn nurbs_surface_parameter_near_point(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    point: cadmpeg_ir::math::Point3,
    seed: Option<cadmpeg_ir::math::Point2>,
) -> Result<Option<cadmpeg_ir::units::FinitePoint2>, CodecError> {
    super::inverse_cache::surface(
        || surface_inverse_key(surface, point, seed),
        || {
            Ok(cadmpeg_ir::eval::nurbs_surface_parameter_near_point(
                ctx, surface, point, seed,
            )?)
        },
    )
}

pub(crate) fn nurbs_surface_parameter_and_point_near_point(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    point: cadmpeg_ir::math::Point3,
    seed: Option<cadmpeg_ir::math::Point2>,
) -> Result<Option<(cadmpeg_ir::units::FinitePoint2, FinitePoint3)>, CodecError> {
    super::inverse_cache::surface_and_point(
        || surface_inverse_key(surface, point, seed),
        || {
            Ok(
                cadmpeg_ir::eval::nurbs_surface_parameter_and_point_near_point(
                    ctx, surface, point, seed,
                )?,
            )
        },
    )
}

/// The point and first partials of one B-spline surface at `(u, v)`.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
pub fn nurbs_surface_partials(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    u: f64,
    v: f64,
) -> Result<
    Option<cadmpeg_ir::eval::SurfacePartials<FinitePoint3, cadmpeg_ir::units::FiniteVector3>>,
    CodecError,
> {
    Ok(cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::nurbs_surface_partials(ctx, surface, u, v),
    )?)
}

/// Largest motion a first partial makes over its whole parameter domain, in
/// millimetres, where that parameter has collapsed: the surface is one point
/// along it, and the partial is rounding noise.
const COLLAPSED_PARTIAL_MM: f64 = 1.0e-9;
/// Share of the knot span next to a collapsed point that the normal there is
/// read inward from it.
const COLLAPSED_STEP_FRACTION: f64 = 1.0e-6;
/// Largest distance between two unit normals beside a collapsed point that
/// have the same limit there.
const LIMIT_NORMAL_TOLERANCE: f64 = 1.0e-4;

/// Which normal a foot at a collapsed point of a B-spline surface has.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CollapsedNormal {
    /// The limit that every value of the collapsed parameter shares, and none
    /// without one.
    Shared,
    /// The limit along the parameter line through the foot. A curve on the
    /// surface can end at a point without a shared limit, as at the apex of a
    /// cone. Only for a curve that is measured against the surface afterwards.
    AlongFoot,
}

/// The distinct knot spans of a B-spline parameter's domain, in order.
fn domain_spans(degree: u32, knots: &[f64], count: usize) -> Option<Vec<[f64; 2]>> {
    let domain = knots.get(usize::try_from(degree).ok()?..=count)?;
    let spans: Vec<[f64; 2]> = domain
        .windows(2)
        .filter(|pair| pair[0] < pair[1])
        .map(|pair| [pair[0], pair[1]])
        .collect();
    (!spans.is_empty()).then_some(spans)
}

/// The unit normal of `nurbs` at `uv`, where its first partials are `du` and
/// `dv`, or `None` where the surface has none.
///
/// Where one parameter has collapsed, `du × dv` has the direction of rounding
/// noise. At an end of the other parameter's domain the normal is then the
/// surface's own normal a short way inward along that parameter, its limit at
/// the collapsed point. Where that limit changes along the collapsed parameter,
/// as at the apex of a cone, `collapse` says whether the point has the one at
/// `uv` or none. It has none between the ends or where the other parameter is
/// periodic either: the two sides of the point can have different limits.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
fn nurbs_surface_normal(
    ctx: &DecodeContext<'_>,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    uv: (f64, f64),
    du: cadmpeg_ir::math::Vector3,
    dv: cadmpeg_ir::math::Vector3,
    collapse: CollapsedNormal,
) -> Result<Option<cadmpeg_ir::math::Vector3>, CodecError> {
    let unit = |normal: cadmpeg_ir::math::Vector3| {
        let length = normal.norm();
        (length > 0.0 && length.is_finite()).then(|| {
            cadmpeg_ir::math::Vector3::new(normal.x / length, normal.y / length, normal.z / length)
        })
    };
    let (Some(u_spans), Some(v_spans)) = (
        domain_spans(
            nurbs.u_degree(),
            nurbs.u_knots().as_slice(),
            nurbs.u_count(),
        ),
        domain_spans(
            nurbs.v_degree(),
            nurbs.v_knots().as_slice(),
            nurbs.v_count(),
        ),
    ) else {
        return Ok(None);
    };
    let collapsed = |partial: cadmpeg_ir::math::Vector3, spans: &[[f64; 2]]| {
        let length = spans[spans.len() - 1][1] - spans[0][0];
        partial.norm() * length <= COLLAPSED_PARTIAL_MM
    };
    // The step stays in the knot span at that end: the next span is another
    // polynomial piece, with a normal of its own.
    let inward = |periodic: bool, value: f64, spans: &[[f64; 2]]| {
        let ([start, next], [previous, end]) = (spans[0], spans[spans.len() - 1]);
        let (first, last) = (
            (next - start) * COLLAPSED_STEP_FRACTION,
            (end - previous) * COLLAPSED_STEP_FRACTION,
        );
        if periodic {
            None
        } else if value - start <= first {
            Some(start + first)
        } else if end - value <= last {
            Some(end - last)
        } else {
            None
        }
    };
    let (inner, along_u) = match (collapsed(du, &u_spans), collapsed(dv, &v_spans)) {
        (false, false) => return Ok(unit(du.cross(dv))),
        (true, false) => (inward(nurbs.v_periodic(), uv.1, &v_spans), true),
        (false, true) => (inward(nurbs.u_periodic(), uv.0, &u_spans), false),
        (true, true) => (None, false),
    };
    let Some(inner) = inner else {
        return Ok(None);
    };
    let normal_at = |along: f64| -> Result<Option<cadmpeg_ir::math::Vector3>, CodecError> {
        let (u, v) = if along_u {
            (along, inner)
        } else {
            (inner, along)
        };
        let Some(partials) = nurbs_surface_partials(ctx, nurbs, u, v)? else {
            return Ok(None);
        };
        let (du, dv) = (partials.du.get(), partials.dv.get());
        if collapsed(du, &u_spans) || collapsed(dv, &v_spans) {
            return Ok(None);
        }
        Ok(unit(du.cross(dv)))
    };
    let (at, degree, spans) = if along_u {
        (uv.0, nurbs.u_degree(), &u_spans)
    } else {
        (uv.1, nurbs.v_degree(), &v_spans)
    };
    let Some(normal) = normal_at(at)? else {
        return Ok(None);
    };
    if collapse == CollapsedNormal::AlongFoot {
        return Ok(Some(normal));
    }
    for [start, end] in spans {
        for step in 0..=degree {
            let along = start + (end - start) * f64::from(step) / f64::from(degree.max(1));
            // A position that has no normal states no other limit.
            if normal_at(along)?
                .is_some_and(|other| (other - normal).norm() > LIMIT_NORMAL_TOLERANCE)
            {
                return Ok(None);
            }
        }
    }
    Ok(Some(normal))
}

// resource-cap: MAX_LOCAL_FOOT_STEPS = 4
const MAX_LOCAL_FOOT_STEPS: usize = 16;
const LOCAL_FOOT_STEP_TOLERANCE_MM: f64 = 1.0e-13;
/// Squared residual-to-tangent-scale ratio above which seeded NURBS surface
/// foot projection switches to Hessian steps.
const LOCAL_FOOT_OFF_SURFACE_RATIO_SQ: f64 = 1.0e-8;
const LOCAL_FOOT_SETTLED_MOVE_MM: f64 = 1.0e-4;

pub(super) fn local_nurbs_surface_foot(
    ctx: &DecodeContext<'_>,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    point: cadmpeg_ir::math::Point3,
    seed: cadmpeg_ir::math::Point2,
    span_hint: &mut Option<[usize; 2]>,
    start_with_hessian: bool,
    collapse: CollapsedNormal,
) -> Result<
    Option<(
        cadmpeg_ir::math::Point3,
        cadmpeg_ir::math::Vector3,
        cadmpeg_ir::math::Point2,
    )>,
    CodecError,
> {
    let Some(u_degree) = usize::try_from(nurbs.u_degree()).ok() else {
        return Ok(None);
    };
    let Some(v_degree) = usize::try_from(nurbs.v_degree()).ok() else {
        return Ok(None);
    };
    let (Some(&u_start), Some(&u_end)) = (
        nurbs.u_knots().get(u_degree),
        nurbs.u_knots().get(nurbs.u_count()),
    ) else {
        return Ok(None);
    };
    let (Some(&v_start), Some(&v_end)) = (
        nurbs.v_knots().get(v_degree),
        nurbs.v_knots().get(nurbs.v_count()),
    ) else {
        return Ok(None);
    };
    if !(u_start < u_end
        && v_start < v_end
        && u_start.is_finite()
        && u_end.is_finite()
        && v_start.is_finite()
        && v_end.is_finite())
    {
        return Ok(None);
    }
    let u_periodic = nurbs.u_periodic();
    let v_periodic = nurbs.v_periodic();
    let project_axis = |periodic: bool, start: f64, end: f64, value: f64| {
        if periodic {
            cadmpeg_ir::math::wrap_parameter(value, start, end).map_or_else(
                || value.clamp(start, end),
                cadmpeg_ir::scalar::FiniteReal::get,
            )
        } else {
            value.clamp(start, end)
        }
    };
    let project_uv = |u: f64, v: f64| {
        (
            project_axis(u_periodic, u_start, u_end, u),
            project_axis(v_periodic, v_start, v_end, v),
        )
    };
    let mut patch = cadmpeg_ir::eval::NurbsSurfaceSpanPatch::new(nurbs);
    let fetch_jet = |uv: (f64, f64),
                     span_hint: &mut Option<[usize; 2]>,
                     patch: &mut cadmpeg_ir::eval::NurbsSurfaceSpanPatch<'_>| {
        let Some(jet) = cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::nurbs_surface_foot_jet_with_patch(ctx, patch, uv.0, uv.1, span_hint),
        )?
        else {
            return Ok::<_, CodecError>(None);
        };
        if let Some(second) = jet.second {
            return Ok(Some((
                jet.point.get(),
                jet.du.get(),
                jet.dv.get(),
                Some(second.map(cadmpeg_ir::units::FiniteVector3::get)),
            )));
        }
        let Some(exact) = cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::nurbs_surface_second_partials_with_hint(
                ctx, nurbs, uv.0, uv.1, span_hint,
            ),
        )?
        else {
            return Ok(Some((jet.point.get(), jet.du.get(), jet.dv.get(), None)));
        };
        Ok(Some((
            exact.point.get(),
            exact.du.get(),
            exact.dv.get(),
            Some([exact.duu.get(), exact.duv.get(), exact.dvv.get()]),
        )))
    };
    let mut uv = project_uv(seed.u, seed.v);
    let mut prev_dist_sq = f64::INFINITY;
    let mut prev_grad_sq = f64::INFINITY;
    let mut use_second = start_with_hessian;
    let mut force_second = false;
    let mut prev_move_norm = f64::INFINITY;
    let mut prev_uv: Option<(f64, f64)> = None;
    let mut prev_step = (0.0_f64, 0.0_f64);
    let mut backtracks = 0_u8;
    for iter in 0..MAX_LOCAL_FOOT_STEPS {
        let near_settled = prev_move_norm < LOCAL_FOOT_SETTLED_MOVE_MM;
        let want_second = use_second && (!near_settled || force_second);
        force_second = false;
        let (mut p, mut du, mut dv, mut second) = if want_second {
            let Some(jet) = fetch_jet(uv, span_hint, &mut patch)? else {
                return Ok(None);
            };
            jet
        } else {
            let Some(partials) = cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::nurbs_surface_partials_with_patch(
                    ctx, &mut patch, uv.0, uv.1, span_hint,
                ),
            )?
            else {
                return Ok(None);
            };
            (
                partials.point.get(),
                partials.du.get(),
                partials.dv.get(),
                None,
            )
        };
        let mut r = p.vector_from(point);
        let mut dist_sq = r.dot(r);
        let mut gu = du.dot(r);
        let mut gv = dv.dot(r);
        let mut grad_sq = gu * gu + gv * gv;
        if iter > 0 && dist_sq > prev_dist_sq * 1.01 + 1.0e-18 && grad_sq > prev_grad_sq * 16.0 {
            if let Some(base_uv) = prev_uv {
                if backtracks < 2 {
                    backtracks += 1;
                    let factor = if backtracks == 1 { 0.5 } else { 0.25 };
                    uv = project_uv(
                        base_uv.0 + prev_step.0 * factor,
                        base_uv.1 + prev_step.1 * factor,
                    );
                    continue;
                }
            }
            return Ok(None);
        }
        backtracks = 0;
        let mut juu = du.dot(du);
        let mut juv = du.dot(dv);
        let mut jvv = dv.dot(dv);
        let off_surface = dist_sq > LOCAL_FOOT_OFF_SURFACE_RATIO_SQ * (juu + jvv);
        let gn_stalled = iter > 0 && !want_second && grad_sq > 0.25 * prev_grad_sq;
        if !want_second && (off_surface || gn_stalled) {
            use_second = true;
            if iter == 0 || gn_stalled {
                let Some((jp, jdu, jdv, jsecond)) = fetch_jet(uv, span_hint, &mut patch)? else {
                    return Ok(None);
                };
                p = jp;
                du = jdu;
                dv = jdv;
                second = jsecond;
                r = p.vector_from(point);
                dist_sq = r.dot(r);
                gu = du.dot(r);
                gv = dv.dot(r);
                grad_sq = gu * gu + gv * gv;
                juu = du.dot(du);
                juv = du.dot(dv);
                jvv = dv.dot(dv);
                force_second = gn_stalled;
            }
        }
        prev_dist_sq = prev_dist_sq.min(dist_sq);
        prev_grad_sq = grad_sq;
        let (huu, huv, hvv) = match second {
            Some([duu, duv, dvv]) => (juu + r.dot(duu), juv + r.dot(duv), jvv + r.dot(dvv)),
            None => (juu, juv, jvv),
        };
        let h_det = huu * hvv - huv * huv;
        let (mut step_u, mut step_v) = if second.is_some()
            && huu > 0.0
            && hvv > 0.0
            && h_det.is_finite()
            && h_det > 1.0e-24 * (huu * hvv)
        {
            (
                -(hvv * gu - huv * gv) / h_det,
                -(huu * gv - huv * gu) / h_det,
            )
        } else {
            let j_det = juu * jvv - juv * juv;
            if !(j_det > 0.0 && j_det.is_finite()) {
                return Ok(None);
            }
            (
                -(jvv * gu - juv * gv) / j_det,
                -(juu * gv - juv * gu) / j_det,
            )
        };
        if !(step_u.is_finite() && step_v.is_finite()) {
            return Ok(None);
        }
        let clamped_u = !nurbs.u_periodic()
            && ((uv.0 <= u_start && step_u < 0.0) || (uv.0 >= u_end && step_u > 0.0));
        let clamped_v = !nurbs.v_periodic()
            && ((uv.1 <= v_start && step_v < 0.0) || (uv.1 >= v_end && step_v > 0.0));
        if clamped_u && clamped_v {
            step_u = 0.0;
            step_v = 0.0;
        } else if clamped_u {
            step_u = 0.0;
            let denom = if hvv > 0.0 { hvv } else { jvv };
            step_v = if denom > 0.0 && denom.is_finite() {
                -gv / denom
            } else {
                0.0
            };
        } else if clamped_v {
            step_v = 0.0;
            let denom = if huu > 0.0 { huu } else { juu };
            step_u = if denom > 0.0 && denom.is_finite() {
                -gu / denom
            } else {
                0.0
            };
        }
        if !(step_u.is_finite() && step_v.is_finite()) {
            return Ok(None);
        }
        let move_x = du.x * step_u + dv.x * step_v;
        let move_y = du.y * step_u + dv.y * step_v;
        let move_z = du.z * step_u + dv.z * step_v;
        let move_norm = (move_x * move_x + move_y * move_y + move_z * move_z).sqrt();
        let next = project_uv(uv.0 + step_u, uv.1 + step_v);
        if move_norm <= LOCAL_FOOT_STEP_TOLERANCE_MM || (next.0 == uv.0 && next.1 == uv.1) {
            let uv_point = cadmpeg_ir::math::Point2::new(uv.0, uv.1);
            return Ok(nurbs_surface_normal(ctx, nurbs, uv, du, dv, collapse)?
                .map(|normal| (p, normal, uv_point)));
        }
        prev_move_norm = move_norm;
        prev_uv = Some(uv);
        prev_step = (step_u, step_v);
        uv = next;
    }
    Ok(None)
}

pub(crate) fn nurbs_surface_foot_seeded_hinted(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::SurfaceGeometry,
    point: cadmpeg_ir::math::Point3,
    seed: Option<cadmpeg_ir::math::Point2>,
    span_hint: &mut Option<[usize; 2]>,
    collapse: CollapsedNormal,
) -> Result<
    Option<(
        cadmpeg_ir::math::Point3,
        cadmpeg_ir::math::Vector3,
        cadmpeg_ir::math::Point2,
    )>,
    CodecError,
> {
    nurbs_surface_foot_seeded_hinted_mode(ctx, surface, point, seed, span_hint, false, collapse)
}

/// [`nurbs_surface_foot_seeded_hinted`] selecting whether to start with
/// second-order Hessian steps (for off-surface ball centers).
pub(crate) fn nurbs_surface_foot_seeded_hinted_mode(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::SurfaceGeometry,
    point: cadmpeg_ir::math::Point3,
    seed: Option<cadmpeg_ir::math::Point2>,
    span_hint: &mut Option<[usize; 2]>,
    start_with_hessian: bool,
    collapse: CollapsedNormal,
) -> Result<
    Option<(
        cadmpeg_ir::math::Point3,
        cadmpeg_ir::math::Vector3,
        cadmpeg_ir::math::Point2,
    )>,
    CodecError,
> {
    let cadmpeg_ir::geometry::SurfaceGeometry::Solved(
        cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(nurbs),
    ) = surface
    else {
        return Ok(None);
    };
    let foot_at = |uv: cadmpeg_ir::math::Point2| -> Result<
        Option<(
            cadmpeg_ir::math::Point3,
            cadmpeg_ir::math::Vector3,
            cadmpeg_ir::math::Point2,
        )>,
        CodecError,
    > {
        let Some(partials) = nurbs_surface_partials(ctx, nurbs, uv.u, uv.v)? else {
            return Ok(None);
        };
        let normal = nurbs_surface_normal(
            ctx,
            nurbs,
            (uv.u, uv.v),
            partials.du.get(),
            partials.dv.get(),
            collapse,
        )?;
        Ok(normal.map(|normal| (partials.point.get(), normal, uv)))
    };
    if let Some(seed) = seed {
        if let Some(found) = local_nurbs_surface_foot(
            ctx,
            nurbs,
            point,
            seed,
            span_hint,
            start_with_hessian,
            collapse,
        )? {
            return Ok(Some(found));
        }
        if let Some(uv) =
            cadmpeg_ir::eval::nurbs_surface_parameter_near_point(ctx, nurbs, point, Some(seed))?
        {
            if let Some(found) = foot_at(uv.get())? {
                return Ok(Some(found));
            }
        }
    }
    let Some(uv) = cadmpeg_ir::eval::nurbs_surface_parameter_near_point(ctx, nurbs, point, None)?
    else {
        return Ok(None);
    };
    foot_at(uv.get())
}

fn wrap_periodic_surface_uv(
    surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    mut u: f64,
    mut v: f64,
) -> (f64, f64) {
    if let cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(nurbs) = surface.unplaced() {
        let wrap = |periodic: bool, knots: &[f64], degree: u32, count: usize, value: f64| {
            if !periodic {
                return value;
            }
            let Some(degree) = usize::try_from(degree).ok() else {
                return value;
            };
            let (Some(&start), Some(&end)) = (knots.get(degree), knots.get(count)) else {
                return value;
            };
            cadmpeg_ir::math::wrap_parameter(value, start, end)
                .map_or(value, cadmpeg_ir::scalar::FiniteReal::get)
        };
        u = wrap(
            nurbs.u_periodic(),
            nurbs.u_knots(),
            nurbs.u_degree(),
            nurbs.u_count(),
            u,
        );
        v = wrap(
            nurbs.v_periodic(),
            nurbs.v_knots(),
            nurbs.v_degree(),
            nurbs.v_count(),
            v,
        );
    }
    (u, v)
}

pub(crate) fn solved_surface_partials(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    u: f64,
    v: f64,
) -> Result<
    Option<cadmpeg_ir::eval::SurfacePartials<FinitePoint3, cadmpeg_ir::units::FiniteVector3>>,
    cadmpeg_core::decode::ResourceLimit,
> {
    let (u, v) = wrap_periodic_surface_uv(surface, u, v);
    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::surface_partials_solved(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
        surface,
        u,
        v,
    ))
}

#[cfg(test)]
fn analytic_first_partials(
    surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    u: f64,
    v: f64,
) -> Option<cadmpeg_ir::eval::SurfacePartials<FinitePoint3, cadmpeg_ir::units::FiniteVector3>> {
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry as S;
    use cadmpeg_ir::math::{Point3, Vector3};
    let combine = |terms: &[(f64, Vector3)]| {
        terms
            .iter()
            .fold(Vector3::new(0.0, 0.0, 0.0), |sum, (factor, vector)| {
                Vector3::new(
                    factor * vector.x + sum.x,
                    factor * vector.y + sum.y,
                    factor * vector.z + sum.z,
                )
            })
    };
    let (base, point, du, dv): (Point3, Vector3, Vector3, Vector3) = match surface {
        S::Plane(plane) => {
            let normal = *plane.frame().axis().as_raw();
            let u_axis = *plane.frame().reference().as_raw();
            let v_axis = normal.cross(u_axis);
            (
                plane.origin().get(),
                combine(&[(u, u_axis), (v, v_axis)]),
                u_axis,
                v_axis,
            )
        }
        S::Cylinder(cylinder) => {
            let axis = *cylinder.frame().axis().as_raw();
            let reference = *cylinder.frame().reference().as_raw();
            let transverse = axis.cross(reference);
            let radius = cylinder.radius().get();
            let (sine, cosine) = u.sin_cos();
            (
                cylinder.origin().get(),
                combine(&[
                    (radius * cosine, reference),
                    (radius * sine, transverse),
                    (v, axis),
                ]),
                combine(&[(-radius * sine, reference), (radius * cosine, transverse)]),
                axis,
            )
        }
        S::Cone(cone) => {
            let axis = *cone.frame().axis().as_raw();
            let reference = *cone.frame().reference().as_raw();
            let transverse = axis.cross(reference);
            let ratio = cone.ratio().get();
            let slope = cone.half_angle().get().tan();
            let local = slope * v + cone.radius().get();
            let (sine, cosine) = u.sin_cos();
            (
                cone.origin().get(),
                combine(&[
                    (local * cosine, reference),
                    (local * ratio * sine, transverse),
                    (v, axis),
                ]),
                combine(&[
                    (-local * sine, reference),
                    (local * ratio * cosine, transverse),
                ]),
                combine(&[
                    (slope * cosine, reference),
                    (slope * ratio * sine, transverse),
                    (1.0, axis),
                ]),
            )
        }
        S::Sphere(sphere) => {
            let axis = *sphere.frame().axis().as_raw();
            let reference = *sphere.frame().reference().as_raw();
            let transverse = axis.cross(reference);
            let radius = sphere.radius().get();
            let (u_sine, u_cosine) = u.sin_cos();
            let (v_sine, v_cosine) = v.sin_cos();
            (
                sphere.center().get(),
                combine(&[
                    (radius * v_cosine * u_cosine, reference),
                    (radius * v_cosine * u_sine, transverse),
                    (radius * v_sine, axis),
                ]),
                combine(&[
                    (-radius * v_cosine * u_sine, reference),
                    (radius * v_cosine * u_cosine, transverse),
                ]),
                combine(&[
                    (-radius * v_sine * u_cosine, reference),
                    (-radius * v_sine * u_sine, transverse),
                    (radius * v_cosine, axis),
                ]),
            )
        }
        S::Torus(torus) => {
            let axis = *torus.frame().axis().as_raw();
            let reference = *torus.frame().reference().as_raw();
            let transverse = axis.cross(reference);
            let minor = torus.minor_radius().get();
            let (u, v, direction) = if torus.parameter_frame_reversed() {
                (u + std::f64::consts::PI, std::f64::consts::PI - v, -1.0)
            } else {
                (u, v, 1.0)
            };
            let (u_sine, u_cosine) = u.sin_cos();
            let (v_sine, v_cosine) = v.sin_cos();
            let ring = minor * v_cosine + torus.major_radius().get();
            (
                torus.center().get(),
                combine(&[
                    (ring * u_cosine, reference),
                    (ring * u_sine, transverse),
                    (minor * v_sine, axis),
                ]),
                combine(&[(-ring * u_sine, reference), (ring * u_cosine, transverse)]),
                combine(&[
                    (-direction * minor * v_sine * u_cosine, reference),
                    (-direction * minor * v_sine * u_sine, transverse),
                    (direction * minor * v_cosine, axis),
                ]),
            )
        }
        _ => return None,
    };
    let point = Point3::new(base.x + point.x, base.y + point.y, base.z + point.z);
    Some(cadmpeg_ir::eval::SurfacePartials {
        point: FinitePoint3::new(point)?,
        du: cadmpeg_ir::units::FiniteVector3::new(du)?,
        dv: cadmpeg_ir::units::FiniteVector3::new(dv)?,
    })
}

// resource-cap: MAX_FOOT_STEPS = 4
const MAX_FOOT_STEPS: usize = 16;
const FOOT_STEP_TOLERANCE_MM: f64 = 1.0e-12;
/// Step, relative to the point's largest coordinate, at which a plain
/// floating-point solve has reached rounding.
const ROUNDING_RELATIVE: f64 = 16.0 * f64::EPSILON;

/// The point of an analytic surface nearest `point` and the unit natural
/// normal there: the surface's own parameter inverse refined by Gauss-Newton
/// steps on the squared distance, or `None` where the surface has no
/// inverse or the steps do not converge.
///
/// A surface whose parameters are large, such as a plane or cylinder whose
/// origin lies far from the model, places its points no finer than the
/// rounding of those parameters. Steps there stop shrinking above the fixed
/// tolerance, so once the steps run out, a final step within that rounding
/// still converges.
pub(crate) enum HoistedFoot {
    Plane {
        base: cadmpeg_ir::math::Point3,
        u_axis: cadmpeg_ir::math::Vector3,
        v_axis: cadmpeg_ir::math::Vector3,
        uu: f64,
        uv: f64,
        vv: f64,
        determinant: f64,
        unit_normal: cadmpeg_ir::math::Vector3,
        orthonormal: bool,
    },
    Cylinder {
        base: cadmpeg_ir::math::Point3,
        axis: cadmpeg_ir::math::Vector3,
        reference: cadmpeg_ir::math::Vector3,
        transverse: cadmpeg_ir::math::Vector3,
        radius: f64,
        orthonormal: bool,
    },
    Cone {
        base: cadmpeg_ir::math::Point3,
        axis: cadmpeg_ir::math::Vector3,
        reference: cadmpeg_ir::math::Vector3,
        transverse: cadmpeg_ir::math::Vector3,
        radius: f64,
        ratio: f64,
        slope: f64,
        init_tan: f64,
        cos_alpha: f64,
        sin_alpha: f64,
        orthonormal: bool,
    },
    Sphere {
        base: cadmpeg_ir::math::Point3,
        axis: cadmpeg_ir::math::Vector3,
        reference: cadmpeg_ir::math::Vector3,
        transverse: cadmpeg_ir::math::Vector3,
        radius: f64,
        orthonormal: bool,
    },
    Torus {
        base: cadmpeg_ir::math::Point3,
        axis: cadmpeg_ir::math::Vector3,
        reference: cadmpeg_ir::math::Vector3,
        transverse: cadmpeg_ir::math::Vector3,
        major: f64,
        minor: f64,
        reversed: bool,
        orthonormal: bool,
    },
}

fn is_orthonormal(
    axis: cadmpeg_ir::math::Vector3,
    reference: cadmpeg_ir::math::Vector3,
    transverse: cadmpeg_ir::math::Vector3,
) -> bool {
    (axis.dot(axis) - 1.0).abs() <= 1.0e-13
        && (reference.dot(reference) - 1.0).abs() <= 1.0e-13
        && (transverse.dot(transverse) - 1.0).abs() <= 1.0e-13
        && axis.dot(reference).abs() <= 1.0e-13
}

impl HoistedFoot {
    #[must_use]
    pub(crate) fn new(surface: &cadmpeg_ir::geometry::SurfaceGeometry) -> Option<Self> {
        use cadmpeg_ir::geometry::SolvedSurfaceGeometry as S;
        use cadmpeg_ir::math::portable::Portable;
        use cadmpeg_ir::math::Vector3;
        let cadmpeg_ir::geometry::SurfaceGeometry::Solved(solved) = surface else {
            return None;
        };
        match solved {
            S::Plane(plane) => {
                let normal = *plane.frame().axis().as_raw();
                let u_axis = *plane.frame().reference().as_raw();
                let v_axis = normal.cross(u_axis);
                let u_axis = cadmpeg_ir::units::FiniteVector3::new(u_axis)?.get();
                let v_axis = cadmpeg_ir::units::FiniteVector3::new(v_axis)?.get();
                let base = plane.origin().get();
                let (uu, uv, vv) = (u_axis.dot(u_axis), u_axis.dot(v_axis), v_axis.dot(v_axis));
                let determinant = uu * vv - uv * uv;
                let cross_normal = u_axis.cross(v_axis);
                let length = cross_normal.norm();
                if !(determinant > 0.0
                    && determinant.is_finite()
                    && length > 0.0
                    && length.is_finite())
                {
                    return None;
                }
                let unit_normal = Vector3::new(
                    cross_normal.x / length,
                    cross_normal.y / length,
                    cross_normal.z / length,
                );
                let orthonormal = is_orthonormal(unit_normal, u_axis, v_axis);
                Some(Self::Plane {
                    base,
                    u_axis,
                    v_axis,
                    uu,
                    uv,
                    vv,
                    determinant,
                    unit_normal,
                    orthonormal,
                })
            }
            S::Cylinder(cylinder) => {
                let axis = *cylinder.frame().axis().as_raw();
                let reference = *cylinder.frame().reference().as_raw();
                let transverse = axis.cross(reference);
                let orthonormal = is_orthonormal(axis, reference, transverse);
                Some(Self::Cylinder {
                    base: cylinder.origin().get(),
                    axis,
                    reference,
                    transverse,
                    radius: cylinder.radius().get(),
                    orthonormal,
                })
            }
            S::Cone(cone) => {
                let axis = *cone.frame().axis().as_raw();
                let reference = *cone.frame().reference().as_raw();
                let transverse = axis.cross(reference);
                let half_angle = cone.half_angle().get();
                let (sin_alpha, cos_alpha) = half_angle.sin_cos();
                let orthonormal = is_orthonormal(axis, reference, transverse);
                Some(Self::Cone {
                    base: cone.origin().get(),
                    axis,
                    reference,
                    transverse,
                    radius: cone.radius().get(),
                    ratio: cone.ratio().get(),
                    slope: half_angle.tan(),
                    init_tan: half_angle.portable_tan(),
                    cos_alpha,
                    sin_alpha,
                    orthonormal,
                })
            }
            S::Sphere(sphere) => {
                let axis = *sphere.frame().axis().as_raw();
                let reference = *sphere.frame().reference().as_raw();
                let transverse = axis.cross(reference);
                let orthonormal = is_orthonormal(axis, reference, transverse);
                Some(Self::Sphere {
                    base: sphere.center().get(),
                    axis,
                    reference,
                    transverse,
                    radius: sphere.radius().get(),
                    orthonormal,
                })
            }
            S::Torus(torus) => {
                let axis = *torus.frame().axis().as_raw();
                let reference = *torus.frame().reference().as_raw();
                let transverse = axis.cross(reference);
                let orthonormal = is_orthonormal(axis, reference, transverse);
                Some(Self::Torus {
                    base: torus.center().get(),
                    axis,
                    reference,
                    transverse,
                    major: torus.major_radius().get(),
                    minor: torus.minor_radius().get(),
                    reversed: torus.parameter_frame_reversed(),
                    orthonormal,
                })
            }
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn foot(
        &self,
        surface: &cadmpeg_ir::geometry::SurfaceGeometry,
        point: cadmpeg_ir::math::Point3,
    ) -> Option<(cadmpeg_ir::math::Point3, cadmpeg_ir::math::Vector3)> {
        use cadmpeg_ir::math::portable::Portable;
        use cadmpeg_ir::math::{Point3, Vector3};
        #[inline]
        fn plain_dot6(origin: Point3, direction: Vector3, point: Point3) -> Option<f64> {
            let a = [point.x, point.y, point.z, -origin.x, -origin.y, -origin.z];
            let b = [
                direction.x,
                direction.y,
                direction.z,
                direction.x,
                direction.y,
                direction.z,
            ];
            let mut sum = 0.0_f64;
            let mut scale = 0.0_f64;
            for i in 0..6 {
                let p = a[i] * b[i];
                let abs = p.abs();
                if abs < f64::MIN_POSITIVE && a[i] != 0.0 && b[i] != 0.0 {
                    return None;
                }
                scale = scale.max(abs);
                sum += p;
            }
            (sum.is_finite() && sum.abs() >= scale * f64::EPSILON).then_some(sum)
        }
        let validate_foot = |foot: Point3, normal: Vector3| -> Option<(Point3, Vector3)> {
            let foot = FinitePoint3::new(foot)?.get();
            let normal = cadmpeg_ir::units::FiniteVector3::new(normal)?.get();
            Some((foot, normal))
        };
        match *self {
            Self::Plane {
                base,
                unit_normal,
                orthonormal: true,
                ..
            } => {
                let rel = point.vector_from(base);
                let d = rel.dot(unit_normal);
                let foot = Point3::new(
                    point.x - d * unit_normal.x,
                    point.y - d * unit_normal.y,
                    point.z - d * unit_normal.z,
                );
                if let Some(valid) = validate_foot(foot, unit_normal) {
                    return Some(valid);
                }
            }
            Self::Cylinder {
                base,
                axis,
                radius,
                orthonormal: true,
                ..
            } if radius > 0.0 => {
                let rel = point.vector_from(base);
                let v = rel.dot(axis);
                let radial =
                    Vector3::new(rel.x - v * axis.x, rel.y - v * axis.y, rel.z - v * axis.z);
                let r_sq = radial.dot(radial);
                if r_sq.is_normal() {
                    let r_len = r_sq.sqrt();
                    let n = Vector3::new(radial.x / r_len, radial.y / r_len, radial.z / r_len);
                    let delta = radius - r_len;
                    let foot = Point3::new(
                        point.x + delta * n.x,
                        point.y + delta * n.y,
                        point.z + delta * n.z,
                    );
                    if let Some(valid) = validate_foot(foot, n) {
                        return Some(valid);
                    }
                }
            }
            Self::Sphere {
                base,
                radius,
                orthonormal: true,
                ..
            } if radius > 0.0 => {
                let rel = point.vector_from(base);
                let d_sq = rel.dot(rel);
                if d_sq.is_normal() {
                    let d = d_sq.sqrt();
                    let n = Vector3::new(rel.x / d, rel.y / d, rel.z / d);
                    let delta = radius - d;
                    let foot = Point3::new(
                        point.x + delta * n.x,
                        point.y + delta * n.y,
                        point.z + delta * n.z,
                    );
                    if let Some(valid) = validate_foot(foot, n) {
                        return Some(valid);
                    }
                }
            }
            Self::Torus {
                base,
                axis,
                major,
                minor,
                reversed: false,
                orthonormal: true,
                ..
            } if major >= minor.abs() && minor > 0.0 => {
                let rel = point.vector_from(base);
                let z = rel.dot(axis);
                let radial =
                    Vector3::new(rel.x - z * axis.x, rel.y - z * axis.y, rel.z - z * axis.z);
                let r_sq = radial.dot(radial);
                if r_sq.is_normal() {
                    let r = r_sq.sqrt();
                    let scale = major / r;
                    let tube_center = Point3::new(
                        base.x + scale * radial.x,
                        base.y + scale * radial.y,
                        base.z + scale * radial.z,
                    );
                    let to_p = point.vector_from(tube_center);
                    let d_sq = to_p.dot(to_p);
                    if d_sq.is_normal() {
                        let d = d_sq.sqrt();
                        let n = Vector3::new(to_p.x / d, to_p.y / d, to_p.z / d);
                        let delta = minor - d;
                        let foot = Point3::new(
                            point.x + delta * n.x,
                            point.y + delta * n.y,
                            point.z + delta * n.z,
                        );
                        if let Some(valid) = validate_foot(foot, n) {
                            return Some(valid);
                        }
                    }
                }
            }
            Self::Cone {
                base,
                axis,
                radius,
                ratio,
                cos_alpha,
                sin_alpha,
                orthonormal: true,
                ..
            } if ratio == 1.0 && cos_alpha > 0.0 => {
                let rel = point.vector_from(base);
                let axial = rel.dot(axis);
                let radial = Vector3::new(
                    rel.x - axial * axis.x,
                    rel.y - axial * axis.y,
                    rel.z - axial * axis.z,
                );
                let r_sq = radial.dot(radial);
                if r_sq.is_normal() {
                    let radius_len = r_sq.sqrt();
                    let e_r = Vector3::new(
                        radial.x / radius_len,
                        radial.y / radius_len,
                        radial.z / radius_len,
                    );
                    let dr = radius_len - radius;
                    let along = dr * sin_alpha + axial * cos_alpha;
                    let local = radius + along * sin_alpha;
                    if local > 0.0 && local.is_finite() {
                        let signed_dist = dr * cos_alpha - axial * sin_alpha;
                        let normal = Vector3::new(
                            e_r.x * cos_alpha - axis.x * sin_alpha,
                            e_r.y * cos_alpha - axis.y * sin_alpha,
                            e_r.z * cos_alpha - axis.z * sin_alpha,
                        );
                        let foot = Point3::new(
                            point.x - signed_dist * normal.x,
                            point.y - signed_dist * normal.y,
                            point.z - signed_dist * normal.z,
                        );
                        if let Some(valid) = validate_foot(foot, normal) {
                            return Some(valid);
                        }
                    }
                }
            }
            _ => {}
        }
        let tolerance = FOOT_STEP_TOLERANCE_MM.max(rounding_scale(point));
        let combine2 = |f0: f64, v0: Vector3, f1: f64, v1: Vector3| {
            Vector3::new(
                f0 * v0.x + f1 * v1.x,
                f0 * v0.y + f1 * v1.y,
                f0 * v0.z + f1 * v1.z,
            )
        };
        let combine3 = |f0: f64, v0: Vector3, f1: f64, v1: Vector3, f2: f64, v2: Vector3| {
            Vector3::new(
                f0 * v0.x + f1 * v1.x + f2 * v2.x,
                f0 * v0.y + f1 * v1.y + f2 * v2.y,
                f0 * v0.z + f1 * v1.z + f2 * v2.z,
            )
        };
        let (mut u, mut v) = match *self {
            Self::Plane {
                base,
                u_axis,
                v_axis,
                uu,
                uv,
                vv,
                determinant,
                unit_normal,
                ..
            } => {
                let (mut u, mut v) = if let (Some(u), Some(v)) = (
                    plain_dot6(base, u_axis, point),
                    plain_dot6(base, v_axis, point),
                ) {
                    (u, v)
                } else {
                    let p = cadmpeg_ir::eval::analytic_surface_parameters(surface, point)?.get();
                    (p.u, p.v)
                };
                let mut last = None;
                for step in 0..MAX_FOOT_STEPS {
                    let offset = combine2(u, u_axis, v, v_axis);
                    let at = Point3::new(base.x + offset.x, base.y + offset.y, base.z + offset.z);
                    FinitePoint3::new(at)?;
                    let (u_before, v_before) = (u, v);
                    let residual = point.vector_from(at);
                    let (ru, rv) = (u_axis.dot(residual), v_axis.dot(residual));
                    let step_u = (ru * vv - rv * uv) / determinant;
                    let step_v = (rv * uu - ru * uv) / determinant;
                    u += step_u;
                    v += step_v;
                    let dx = u_axis.x * step_u + v_axis.x * step_v;
                    let dy = u_axis.y * step_u + v_axis.y * step_v;
                    let dz = u_axis.z * step_u + v_axis.z * step_v;
                    if step + 1 < MAX_FOOT_STEPS && dx.abs().max(dy.abs()).max(dz.abs()) > tolerance
                    {
                        continue;
                    }
                    let moved = dx.hypot(dy).hypot(dz);
                    let foot = (at, unit_normal);
                    if moved <= tolerance {
                        return Some(foot);
                    }
                    let parameter_rounding = ROUNDING_RELATIVE
                        * (u_before.abs() * max_norm(u_axis))
                            .max(v_before.abs() * max_norm(v_axis));
                    last = (moved <= rounding_scale(at).max(parameter_rounding)).then_some(foot);
                }
                return last;
            }
            Self::Cylinder {
                base,
                axis,
                reference,
                transverse,
                radius,
                ..
            } => {
                if let (Some(x), Some(y), Some(v)) = (
                    plain_dot6(base, reference, point),
                    plain_dot6(base, transverse, point),
                    plain_dot6(base, axis, point),
                ) {
                    let xr = x / radius;
                    let yr = y / radius;
                    if xr.is_finite() && yr.is_finite() {
                        (yr.portable_atan2(xr), v)
                    } else {
                        let p =
                            cadmpeg_ir::eval::analytic_surface_parameters(surface, point)?.get();
                        (p.u, p.v)
                    }
                } else {
                    let p = cadmpeg_ir::eval::analytic_surface_parameters(surface, point)?.get();
                    (p.u, p.v)
                }
            }
            Self::Cone {
                base,
                axis,
                reference,
                transverse,
                radius,
                ratio,
                init_tan,
                ..
            } => {
                if let (Some(x), Some(y), Some(v)) = (
                    plain_dot6(base, reference, point),
                    plain_dot6(base, transverse, point),
                    plain_dot6(base, axis, point),
                ) {
                    let local_radius = radius + v * init_tan;
                    if local_radius == 0.0 {
                        return None;
                    }
                    let angle = (y / (local_radius * ratio)).portable_atan2(x / local_radius);
                    if angle.is_finite() {
                        (angle, v)
                    } else {
                        return None;
                    }
                } else {
                    let p = cadmpeg_ir::eval::analytic_surface_parameters(surface, point)?.get();
                    (p.u, p.v)
                }
            }
            Self::Sphere {
                base,
                axis,
                reference,
                transverse,
                radius,
                ..
            } => {
                if let (Some(x), Some(y), Some(z)) = (
                    plain_dot6(base, reference, point),
                    plain_dot6(base, transverse, point),
                    plain_dot6(base, axis, point),
                ) {
                    let side = 1.0_f64.copysign(radius);
                    let r_xy = x.portable_hypot(y);
                    let u = (side * y).portable_atan2(side * x);
                    let v = (side * z).portable_atan2(r_xy);
                    if u.is_finite() && v.is_finite() && r_xy.is_finite() {
                        (u, v)
                    } else {
                        let p =
                            cadmpeg_ir::eval::analytic_surface_parameters(surface, point)?.get();
                        (p.u, p.v)
                    }
                } else {
                    let p = cadmpeg_ir::eval::analytic_surface_parameters(surface, point)?.get();
                    (p.u, p.v)
                }
            }
            Self::Torus {
                base,
                axis,
                reference,
                transverse,
                major,
                minor,
                reversed,
                ..
            } => {
                if !reversed && major >= minor.abs() {
                    if let (Some(x), Some(y), Some(z)) = (
                        plain_dot6(base, reference, point),
                        plain_dot6(base, transverse, point),
                        plain_dot6(base, axis, point),
                    ) {
                        let radial = x.portable_hypot(y);
                        if radial.is_finite() {
                            let u = y.portable_atan2(x);
                            let v = (z / minor).portable_atan2((radial - major) / minor);
                            if u.is_finite() && v.is_finite() {
                                (u, v)
                            } else {
                                let p =
                                    cadmpeg_ir::eval::analytic_surface_parameters(surface, point)?
                                        .get();
                                (p.u, p.v)
                            }
                        } else {
                            let p = cadmpeg_ir::eval::analytic_surface_parameters(surface, point)?
                                .get();
                            (p.u, p.v)
                        }
                    } else {
                        let p =
                            cadmpeg_ir::eval::analytic_surface_parameters(surface, point)?.get();
                        (p.u, p.v)
                    }
                } else {
                    let p = cadmpeg_ir::eval::analytic_surface_parameters(surface, point)?.get();
                    (p.u, p.v)
                }
            }
        };

        let mut last = None;
        for step in 0..MAX_FOOT_STEPS {
            let (base, point_offset, du, dv) = match *self {
                Self::Plane { .. } => return None,
                Self::Cylinder {
                    base,
                    axis,
                    reference,
                    transverse,
                    radius,
                    ..
                } => {
                    let (sine, cosine) = u.sin_cos();
                    (
                        base,
                        combine3(
                            radius * cosine,
                            reference,
                            radius * sine,
                            transverse,
                            v,
                            axis,
                        ),
                        combine2(-radius * sine, reference, radius * cosine, transverse),
                        axis,
                    )
                }
                Self::Cone {
                    base,
                    axis,
                    reference,
                    transverse,
                    radius,
                    ratio,
                    slope,
                    ..
                } => {
                    let local = slope * v + radius;
                    let (sine, cosine) = u.sin_cos();
                    (
                        base,
                        combine3(
                            local * cosine,
                            reference,
                            local * ratio * sine,
                            transverse,
                            v,
                            axis,
                        ),
                        combine2(-local * sine, reference, local * ratio * cosine, transverse),
                        combine3(
                            slope * cosine,
                            reference,
                            slope * ratio * sine,
                            transverse,
                            1.0,
                            axis,
                        ),
                    )
                }
                Self::Sphere {
                    base,
                    axis,
                    reference,
                    transverse,
                    radius,
                    ..
                } => {
                    let (u_sine, u_cosine) = u.sin_cos();
                    let (v_sine, v_cosine) = v.sin_cos();
                    (
                        base,
                        combine3(
                            radius * v_cosine * u_cosine,
                            reference,
                            radius * v_cosine * u_sine,
                            transverse,
                            radius * v_sine,
                            axis,
                        ),
                        combine2(
                            -radius * v_cosine * u_sine,
                            reference,
                            radius * v_cosine * u_cosine,
                            transverse,
                        ),
                        combine3(
                            -radius * v_sine * u_cosine,
                            reference,
                            -radius * v_sine * u_sine,
                            transverse,
                            radius * v_cosine,
                            axis,
                        ),
                    )
                }
                Self::Torus {
                    base,
                    axis,
                    reference,
                    transverse,
                    major,
                    minor,
                    reversed,
                    ..
                } => {
                    let (tu, tv, direction) = if reversed {
                        (u + std::f64::consts::PI, std::f64::consts::PI - v, -1.0)
                    } else {
                        (u, v, 1.0)
                    };
                    let (u_sine, u_cosine) = tu.sin_cos();
                    let (v_sine, v_cosine) = tv.sin_cos();
                    let ring = minor * v_cosine + major;
                    (
                        base,
                        combine3(
                            ring * u_cosine,
                            reference,
                            ring * u_sine,
                            transverse,
                            minor * v_sine,
                            axis,
                        ),
                        combine2(-ring * u_sine, reference, ring * u_cosine, transverse),
                        combine3(
                            -direction * minor * v_sine * u_cosine,
                            reference,
                            -direction * minor * v_sine * u_sine,
                            transverse,
                            direction * minor * v_cosine,
                            axis,
                        ),
                    )
                }
            };
            let at = Point3::new(
                base.x + point_offset.x,
                base.y + point_offset.y,
                base.z + point_offset.z,
            );
            let at = FinitePoint3::new(at)?.get();
            let du = cadmpeg_ir::units::FiniteVector3::new(du)?.get();
            let dv = cadmpeg_ir::units::FiniteVector3::new(dv)?.get();
            let (u_before, v_before) = (u, v);
            let residual = point.vector_from(at);
            let (uu, uv, vv) = (du.dot(du), du.dot(dv), dv.dot(dv));
            let determinant = uu * vv - uv * uv;
            let normal = du.cross(dv);
            let length = normal.norm();
            if !(determinant > 0.0 && determinant.is_finite() && length > 0.0 && length.is_finite())
            {
                return None;
            }
            let (ru, rv) = (du.dot(residual), dv.dot(residual));
            let step_u = (ru * vv - rv * uv) / determinant;
            let step_v = (rv * uu - ru * uv) / determinant;
            u += step_u;
            v += step_v;
            let dx = du.x * step_u + dv.x * step_v;
            let dy = du.y * step_u + dv.y * step_v;
            let dz = du.z * step_u + dv.z * step_v;
            if step + 1 < MAX_FOOT_STEPS && dx.abs().max(dy.abs()).max(dz.abs()) > tolerance {
                continue;
            }
            let moved = dx.hypot(dy).hypot(dz);
            let foot = (
                at,
                Vector3::new(normal.x / length, normal.y / length, normal.z / length),
            );
            if moved <= tolerance {
                return Some(foot);
            }
            let parameter_rounding = ROUNDING_RELATIVE
                * (u_before.abs() * max_norm(du)).max(v_before.abs() * max_norm(dv));
            last = (moved <= rounding_scale(at).max(parameter_rounding)).then_some(foot);
        }
        last
    }
}

#[must_use]
pub(crate) fn analytic_surface_foot(
    surface: &cadmpeg_ir::geometry::SurfaceGeometry,
    point: cadmpeg_ir::math::Point3,
) -> Option<(cadmpeg_ir::math::Point3, cadmpeg_ir::math::Vector3)> {
    HoistedFoot::new(surface)?.foot(surface, point)
}

fn max_norm(vector: cadmpeg_ir::math::Vector3) -> f64 {
    vector.x.abs().max(vector.y.abs()).max(vector.z.abs())
}

/// The rounding of a plain floating-point step near `point`.
#[must_use]
pub(crate) fn rounding_scale(point: cadmpeg_ir::math::Point3) -> f64 {
    ROUNDING_RELATIVE * point.x.abs().max(point.y.abs()).max(point.z.abs())
}

pub(crate) fn surface_point(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::SurfaceGeometry,
    u: f64,
    v: f64,
) -> Result<Option<FinitePoint3>, CodecError> {
    Ok(cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::surface_point(ctx, surface, u, v),
    )?)
}

pub(crate) fn solved_surface_point(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    u: f64,
    v: f64,
) -> Result<Option<FinitePoint3>, CodecError> {
    let (u, v) = wrap_periodic_surface_uv(surface, u, v);
    Ok(cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::surface_point_solved(ctx, surface, u, v),
    )?)
}

/// Work one NURBS surface solve may spend before its pcurve is skipped.
pub const SURFACE_SOLVER_LOCAL_WORK: usize = 1_000_000;

#[cfg(test)]
mod tests;
