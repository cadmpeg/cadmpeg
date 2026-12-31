// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{EmbeddedBlendSurface, EmbeddedVariableBlend};
use crate::nurbs::proc_surface::DecodedProceduralSurfaceDefinition;
use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::eval::fraction_agreement::agree_at_fractions;
use cadmpeg_ir::eval::{decode, EvaluationFailure};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::revision_forms::VariableBlendCache;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::scalar::FinitePoint3;

const SUPPORT_CACHE_ROUNDOFF_MM: f64 = 1.0e-7;

fn evaluated<T, R>(value: Result<T, EvaluationFailure<R>>) -> Result<Option<T>, CodecError> {
    match value {
        Ok(value) => Ok(Some(value)),
        Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit.into()),
        Err(_) => Ok(None),
    }
}

pub(super) fn agrees(
    ctx: &DecodeContext<'_>,
    construction: &EmbeddedVariableBlend,
    cache: &NurbsSurface,
) -> Result<bool, CodecError> {
    let VariableBlendCache::Current { fit_tolerance, .. } = &construction.cache else {
        return Ok(false);
    };
    let tolerance = fit_tolerance.get().max(SUPPORT_CACHE_ROUNDOFF_MM);
    let Some((&lower, &upper)) = cache.v_knots().first().zip(cache.v_knots().last()) else {
        return Ok(false);
    };
    for (side, boundary) in construction.sides.iter().zip(construction.u_range) {
        let Some(support) = &side.surface else {
            return Ok(false);
        };
        let pcurve = side
            .pcurve
            .clone()
            .map(|nurbs| PcurveGeometry::Nurbs { nurbs });
        let parameter = |fraction: f64| (1.0 - fraction) * lower + fraction * upper;
        let cached_at = |fraction: f64| {
            let point = decode::nurbs_surface_point(ctx, cache, boundary, parameter(fraction));
            Ok::<_, CodecError>(evaluated(point)?.map(FinitePoint3::get))
        };
        let support_at = |fraction: f64| {
            let parameter = parameter(fraction);
            Ok(Some(match &support.surface {
                EmbeddedBlendSurface::Extrusion(extrusion) => {
                    let (
                        Some(pcurve),
                        DecodedProceduralSurfaceDefinition::Extrusion {
                            directrix,
                            direction,
                            revision_form: Some(form),
                            ..
                        },
                    ) = (&pcurve, extrusion.definition())
                    else {
                        return Ok(None);
                    };
                    let Some(uv) = evaluated(decode::pcurve_uv(ctx, pcurve, parameter))? else {
                        return Ok(None);
                    };
                    let uv = uv.get();
                    let Some(&reversed) = form.flags.first() else {
                        return Ok(None);
                    };
                    let Some(point) = evaluated(decode::nurbs_curve_point_at(
                        ctx,
                        directrix,
                        if reversed { -uv.u } else { uv.u },
                    ))?
                    else {
                        return Ok(None);
                    };
                    point.get().translated(*direction, uv.v)
                }
                EmbeddedBlendSurface::Solved(SurfaceGeometry::Solved(surface)) => {
                    if let Some(pcurve) = &pcurve {
                        let Some(uv) = evaluated(decode::pcurve_uv(ctx, pcurve, parameter))? else {
                            return Ok(None);
                        };
                        let uv = uv.get();
                        let Some(point) =
                            evaluated(decode::surface_point(ctx, surface, uv.u, uv.v))?
                        else {
                            return Ok(None);
                        };
                        point.get()
                    } else if let SolvedSurfaceGeometry::Plane(plane) = surface {
                        let Some(cached) = cached_at(fraction)? else {
                            return Ok(None);
                        };
                        let (uv, _) = plane.project(cached);
                        plane.point(uv)
                    } else {
                        return Ok(None);
                    }
                }
                EmbeddedBlendSurface::Solved(_) => return Ok(None),
            }))
        };
        if agree_at_fractions(cached_at, support_at, tolerance)? != Some(true) {
            return Ok(false);
        }
    }
    Ok(true)
}
