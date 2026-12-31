// SPDX-License-Identifier: Apache-2.0
//! Carrier evaluation through the IR evaluator's decode admission.
//!
//! Every function spends the caller's [`DecodeContext`] and answers `None`
//! where the evaluator has no finite value, so a shared projection can
//! evaluate stored carriers without a host evaluator hook.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::foot::{
    definitely_farther, surface_foot, FootAxis, FootJet, FootSearch, SecondOrderJet,
};
use cadmpeg_ir::eval::NurbsSurfaceSpanPatch;
use cadmpeg_ir::scalar::FinitePoint3;

pub(crate) fn finite<T, R>(
    result: Result<T, cadmpeg_ir::eval::EvaluationFailure<R>>,
) -> Result<Option<T>, CodecError> {
    Ok(cadmpeg_ir::eval::finite_or_refusal(result)?)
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

fn cached_surface_inverse<V: super::inverse_cache::InverseSlot>(
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    point: cadmpeg_ir::math::Point3,
    seed: Option<cadmpeg_ir::math::Point2>,
    solve: impl FnOnce() -> Result<V, cadmpeg_core::decode::ResourceLimit>,
) -> Result<V, CodecError> {
    super::inverse_cache::reuse_slot(
        || surface_inverse_key(surface, point, seed),
        || Ok(solve()?),
    )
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
) -> Result<Option<cadmpeg_ir::scalar::FinitePoint2>, CodecError> {
    cached_surface_inverse(surface, point, seed, || {
        cadmpeg_ir::eval::nurbs_surface_parameter_and_point_near_point(ctx, surface, point, seed)
            .map(|found| found.map(|(uv, _)| uv))
    })
}

pub(crate) fn nurbs_surface_parameter_and_point_near_point(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    point: cadmpeg_ir::math::Point3,
    seed: Option<cadmpeg_ir::math::Point2>,
) -> Result<Option<(cadmpeg_ir::scalar::FinitePoint2, FinitePoint3)>, CodecError> {
    cached_surface_inverse(surface, point, seed, || {
        cadmpeg_ir::eval::nurbs_surface_parameter_and_point_near_point(ctx, surface, point, seed)
    })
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
    Option<cadmpeg_ir::eval::SurfacePartials<FinitePoint3, cadmpeg_ir::scalar::FiniteVector3>>,
    CodecError,
> {
    finite(cadmpeg_ir::eval::nurbs_surface_partials(
        ctx, surface, u, v, None,
    ))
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
const LOCAL_FOOT_TRIALS: usize = 8;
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
    let (Some(axes), Some(seed)) = (
        FootAxis::over_nurbs(nurbs),
        cadmpeg_ir::scalar::FinitePoint2::new(seed),
    ) else {
        return Ok(None);
    };
    let search = FootSearch {
        axes,
        steps: MAX_LOCAL_FOOT_STEPS,
        trials: LOCAL_FOOT_TRIALS,
        reach: 0.0,
    };
    let mut patch = NurbsSurfaceSpanPatch::new(nurbs);
    let mut second_order = start_with_hessian;
    let mut settling = false;
    let mut last: Option<(cadmpeg_ir::math::Point3, f64)> = None;
    let foot = surface_foot(&search, point, seed.coordinates(), |[u, v], _| {
        let mut jet = if second_order && !settling {
            local_foot_jet(ctx, nurbs, [u, v], span_hint, &mut patch)?
        } else {
            cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::nurbs_surface_partials_with_patch(
                    ctx,
                    &mut patch,
                    u.get(),
                    v.get(),
                    span_hint,
                ),
            )?
            .map(|partials| FootJet::from(partials).into())
        };
        let Some(SecondOrderJet {
            point: at,
            partials: Some(partials),
            second,
            ..
        }) = jet
        else {
            return Ok(jet);
        };
        let at = at.get();
        let arm = at.vector_from(point);
        let [du, dv] = partials.map(cadmpeg_ir::scalar::FiniteVector3::get);
        let slope = du.dot(arm).powi(2) + dv.dot(arm).powi(2);
        if second.is_none() {
            let off_surface =
                arm.dot(arm) > LOCAL_FOOT_OFF_SURFACE_RATIO_SQ * (du.dot(du) + dv.dot(dv));
            let stalled = last.is_some_and(|(_, known)| slope > 0.25 * known);
            second_order |= off_surface || stalled;
            if stalled || (off_surface && last.is_none()) {
                jet = local_foot_jet(ctx, nurbs, [u, v], span_hint, &mut patch)?;
            }
        }
        settling = last.is_some_and(|(known, _)| {
            !definitely_farther(at, known, LOCAL_FOOT_SETTLED_MOVE_MM)
                && at.distance(known) < LOCAL_FOOT_SETTLED_MOVE_MM
        });
        last = Some((at, slope));
        Ok::<_, CodecError>(jet)
    })?;
    let Some(foot) = foot.filter(|foot| foot.settled) else {
        return Ok(None);
    };
    let Some([du, dv]) = foot.partials else {
        return Ok(None);
    };
    let [u, v] = foot.parameters.map(cadmpeg_ir::scalar::FiniteReal::get);
    let normal = nurbs_surface_normal(ctx, nurbs, (u, v), du.get(), dv.get(), collapse)?;
    Ok(normal.map(|normal| {
        (
            foot.point.get(),
            normal,
            cadmpeg_ir::math::Point2::new(u, v),
        )
    }))
}

/// The point and partials of `nurbs`, with the fast second partials where they
/// are sound and the exact ones elsewhere.
fn local_foot_jet(
    ctx: &DecodeContext<'_>,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    [u, v]: [cadmpeg_ir::scalar::FiniteReal; 2],
    span_hint: &mut Option<[usize; 2]>,
    patch: &mut NurbsSurfaceSpanPatch<'_>,
) -> Result<Option<SecondOrderJet>, CodecError> {
    let (u, v) = (u.get(), v.get());
    let Some(fast) = cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::nurbs_surface_foot_jet_with_patch(ctx, patch, u, v, span_hint),
    )?
    else {
        return Ok(None);
    };
    let jet = SecondOrderJet {
        point: fast.point,
        partials: Some([fast.du, fast.dv]),
        second: fast.second,
        noise: 0.0,
    };
    if jet.second.is_some() {
        return Ok(Some(jet));
    }
    let exact = cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::nurbs_surface_second_partials(ctx, nurbs, u, v, Some(span_hint)),
    )?;
    Ok(Some(exact.map_or(jet, |exact| SecondOrderJet {
        point: exact.point,
        partials: Some([exact.du, exact.dv]),
        second: Some([exact.duu, exact.duv, exact.dvv]),
        noise: 0.0,
    })))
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
        if let Some(uv) = cadmpeg_ir::eval::nurbs_surface_parameter_and_point_near_point(
            ctx,
            nurbs,
            point,
            Some(seed),
        )
        .map(|found| found.map(|(uv, _)| uv))?
        {
            if let Some(found) = foot_at(uv.get())? {
                return Ok(Some(found));
            }
        }
    }
    let Some(uv) =
        cadmpeg_ir::eval::nurbs_surface_parameter_and_point_near_point(ctx, nurbs, point, None)
            .map(|found| found.map(|(uv, _)| uv))?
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
            cadmpeg_ir::scalar::wrap_parameter(value, start, end)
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
    Option<cadmpeg_ir::eval::SurfacePartials<FinitePoint3, cadmpeg_ir::scalar::FiniteVector3>>,
    cadmpeg_core::decode::ResourceLimit,
> {
    let (u, v) = wrap_periodic_surface_uv(surface, u, v);
    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::surface_partials(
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
) -> Option<cadmpeg_ir::eval::SurfacePartials<FinitePoint3, cadmpeg_ir::scalar::FiniteVector3>> {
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
        du: cadmpeg_ir::scalar::FiniteVector3::new(du)?,
        dv: cadmpeg_ir::scalar::FiniteVector3::new(dv)?,
    })
}

/// Step, relative to the point's largest coordinate, at which a plain
/// floating-point solve has reached rounding.
const ROUNDING_RELATIVE: f64 = 16.0 * f64::EPSILON;

/// The feet of one search on an analytic surface, with the unit normal of its
/// parameters there. A cone keeps the nappe of the first point, so that the
/// search does not jump past the apex.
pub(crate) struct HoistedFoot {
    nappe: std::cell::Cell<Option<cadmpeg_ir::geometry::analytic::Nappe>>,
}

impl HoistedFoot {
    #[must_use]
    pub(crate) fn new(surface: &cadmpeg_ir::geometry::SurfaceGeometry) -> Option<Self> {
        Self::new_solved(surface.solved()?)
    }

    #[must_use]
    pub(crate) fn new_solved(solved: &cadmpeg_ir::geometry::SolvedSurfaceGeometry) -> Option<Self> {
        use cadmpeg_ir::geometry::SolvedSurfaceGeometry as S;
        match solved {
            S::Plane(_) | S::Cylinder(_) | S::Cone(_) | S::Sphere(_) | S::Torus(_) => Some(Self {
                nappe: std::cell::Cell::new(None),
            }),
            S::Transformed(placed) if placed.transform().is_proper_rigid() => {
                Self::new_solved(placed.basis())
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
        self.foot_solved(surface.solved()?, point)
    }

    #[inline]
    pub(crate) fn foot_solved(
        &self,
        solved: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
        point: cadmpeg_ir::math::Point3,
    ) -> Option<(cadmpeg_ir::math::Point3, cadmpeg_ir::math::Vector3)> {
        let nappe = self.nappe.get().or_else(|| solved.nappe_at(point));
        self.nappe.set(nappe);
        let (foot, normal) = solved.foot_and_normal(point, nappe)?;
        Some((foot.get(), *normal.as_raw()))
    }
}

#[must_use]
pub(crate) fn analytic_surface_foot(
    surface: &cadmpeg_ir::geometry::SurfaceGeometry,
    point: cadmpeg_ir::math::Point3,
) -> Option<(cadmpeg_ir::math::Point3, cadmpeg_ir::math::Vector3)> {
    analytic_surface_foot_solved(surface.solved()?, point)
}

#[must_use]
pub(crate) fn analytic_surface_foot_solved(
    solved: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    point: cadmpeg_ir::math::Point3,
) -> Option<(cadmpeg_ir::math::Point3, cadmpeg_ir::math::Vector3)> {
    let (foot, normal) = solved.foot_and_normal(point, None)?;
    Some((foot.get(), *normal.as_raw()))
}

/// The rounding of a plain floating-point step near `point`.
#[must_use]
pub(crate) fn rounding_scale(point: cadmpeg_ir::math::Point3) -> f64 {
    ROUNDING_RELATIVE * point.x.abs().max(point.y.abs()).max(point.z.abs())
}

pub(crate) fn solved_surface_point(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    u: f64,
    v: f64,
) -> Result<Option<FinitePoint3>, CodecError> {
    let (u, v) = wrap_periodic_surface_uv(surface, u, v);
    finite(cadmpeg_ir::eval::decode::surface_point(ctx, surface, u, v))
}

/// Work one NURBS surface solve may spend before its pcurve is skipped.
pub const SURFACE_SOLVER_LOCAL_WORK: usize = 1_000_000;

#[cfg(test)]
mod tests;
