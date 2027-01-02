// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{EmbeddedBlendSurface, EmbeddedVariableBlend};
use crate::nurbs::proc_surface::DecodedProceduralSurfaceDefinition;
use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::eval::{decode, EvaluationFailure};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::revision_forms::VariableBlendCache;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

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
        // The distance between the cache and the support, where both have a point.
        let distance = |parameter| -> Result<Option<f64>, CodecError> {
            let Some(cached) =
                evaluated(decode::nurbs_surface_point(ctx, cache, boundary, parameter))?
            else {
                return Ok(None);
            };
            let expected = match &support.surface {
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
                        let (uv, _) = plane.project(cached.get());
                        plane.point(uv)
                    } else {
                        return Ok(None);
                    }
                }
                EmbeddedBlendSurface::Solved(_) => return Ok(None),
            };
            Ok(expected
                .is_finite()
                .then(|| expected.distance(cached.get())))
        };
        let corners = pcurve
            .iter()
            .flat_map(|pcurve| pcurve.breaks_between(lower, upper))
            .map(|parameter| (parameter, true));
        for (parameter, corner) in [0.0, 0.25, 0.5, 0.75, 1.0]
            .map(|fraction| ((1.0 - fraction) * lower + fraction * upper, false))
            .into_iter()
            .chain(corners)
        {
            match distance(parameter)? {
                Some(distance) if distance > tolerance => return Ok(false),
                // A corner that cannot be measured leaves the other samples standing.
                None if !corner => return Ok(false),
                _ => {}
            }
        }
    }
    Ok(true)
}
