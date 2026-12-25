// SPDX-License-Identifier: Apache-2.0
//! Procedural carriers: bounded supports, directly evaluated extrusions,
//! and solved caches with an admitted fit tolerance.

use cadmpeg_ir::codec::write::approximation::linear_sweep_directrix;
use cadmpeg_ir::eval::nurbs_curve_parameter_domain;
use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload;
use cadmpeg_ir::geometry::{
    CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::units::FiniteVector;

use super::curve::CurveChart;
use super::placement::Placement;
use super::surface::canal::{CanalChart, CanalSupport, SupportChart};
use super::surface::procedural::ProceduralChart;
use super::surface::Chart;
use super::{Carrier, Shape};
use crate::failure::{Measure, MeasureFailure};
use crate::owners::Owners;
use crate::reason::UnavailableReason;
use crate::select::SurfaceKind;

impl<'ir> Carrier<'ir> {
    /// The carrier of `surface` placed by `body`, with procedural
    /// constructions resolved through `owners`.
    pub(crate) fn resolve_in(
        owners: &Owners<'_, 'ir>,
        surface: &'ir Surface,
        body: Placement,
    ) -> Measure<Self> {
        let carrier = Self::resolve_procedural(owners, surface, body, true)?;
        // A sampled patch takes its domain from the stored pcurves, which bound
        // the holes of an implicit-outer construction, not its patch.
        if matches!(carrier.shape, Shape::Unsupported { .. }) && !carrier.implicit_outer {
            if let Some((geometry, fit)) = owners
                .sampled
                .and_then(|items| items.get(surface.id.as_str()))
            {
                let mut sampled = Self::resolve_geometry(surface, geometry, body)?;
                sampled.chain.insert(0, "procedural:sampled".to_owned());
                sampled.kind = SurfaceKind::Procedural;
                sampled.leaf = None;
                sampled.fit = *fit;
                return Ok(sampled);
            }
        }
        Ok(carrier)
    }

    /// `resolve_in`; a curve-bounded construction is followed to its support
    /// only when `follow_support` is set, so a support chain stops after one
    /// step.
    fn resolve_procedural(
        owners: &Owners<'_, 'ir>,
        surface: &'ir Surface,
        body: Placement,
        follow_support: bool,
    ) -> Measure<Self> {
        let SurfaceGeometry::Procedural {
            construction,
            cache,
        } = &surface.geometry
        else {
            return Self::resolve(surface, body);
        };
        let procedural = owners.procedural_surface(construction.as_str());
        let definition = procedural.map(ProceduralSurface::definition);
        if let Some(ProceduralSurfaceDefinition::CurveBounded {
            support,
            implicit_outer,
            ..
        }) = definition
        {
            if !follow_support {
                return Self::resolve(surface, body);
            }
            let Some(support_surface) = owners.surface(support.as_str()) else {
                return Err(MeasureFailure::unavailable(
                    UnavailableReason::CarrierUnresolved,
                    Some(support.as_str()),
                    "the curve-bounded construction's support does not resolve",
                ));
            };
            let mut carrier = Self::resolve_procedural(owners, support_surface, body, false)?;
            carrier
                .chain
                .insert(0, "procedural:curve_bounded".to_owned());
            carrier.face_surface = surface;
            carrier.implicit_outer = *implicit_outer;
            return Ok(carrier);
        }
        if let Some(ProceduralSurfaceDefinition::DegenerateTorus { select_outer }) = definition {
            if let Some(cache) = cache {
                let mut carrier = Self::resolve_geometry(surface, cache, body)?;
                if let Shape::Charted(chart) = &mut carrier.shape {
                    if let Chart::Torus(torus) = chart.as_mut() {
                        torus.sheet = Some(*select_outer);
                        if torus.sheet_domain().is_some() {
                            return Ok(carrier);
                        }
                    }
                }
            }
        }
        if definition.is_some_and(|definition| definition.uniform_offset().is_some()) {
            if let Some(carrier) = Self::resolve_offset(owners, surface, body)? {
                return Ok(carrier);
            }
        }
        if let Some(ProceduralSurfaceDefinition::Blend(blend)) = definition {
            if blend.native().is_none() {
                let mut carrier = Self::resolve(surface, body)?;
                carrier.chain.push("blend".to_owned());
                carrier.shape = match Self::canal_chart(owners, blend, body) {
                    Ok(chart) => Shape::Charted(Box::new(Chart::Canal(std::sync::Arc::new(chart)))),
                    Err(message) => Shape::Unsupported {
                        reason: UnavailableReason::CarrierProceduralUnevaluated,
                        message: message.to_owned(),
                    },
                };
                return Ok(carrier);
            }
        }
        if let Some(chart) = Self::evaluated_chart(owners, surface, definition, procedural, body) {
            let mut carrier = Self::resolve(surface, body)?;
            carrier.chain.push(chart.0.to_owned());
            carrier.shape = Shape::Charted(Box::new(Chart::Procedural(chart.1)));
            return Ok(carrier);
        }
        let fit = match definition {
            Some(ProceduralSurfaceDefinition::Exact(_)) => Some(0.0),
            _ => procedural
                .and_then(ProceduralSurface::cache_fit_tolerance)
                .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
        };
        let (Some(cache), Some(fit)) = (cache, fit) else {
            return Self::resolve(surface, body);
        };
        let mut carrier = Self::resolve_geometry(surface, cache, body)?;
        let leaf = carrier.chain.last().cloned().unwrap_or_default();
        carrier.chain = vec!["procedural".to_owned(), format!("cache:{leaf}")];
        carrier.kind = SurfaceKind::Procedural;
        carrier.leaf = None;
        carrier.fit = fit;
        Ok(carrier)
    }
    fn resolve_offset(
        owners: &Owners<'_, 'ir>,
        surface: &'ir Surface,
        body: Placement,
    ) -> Measure<Option<Self>> {
        let mut support = surface;
        let mut seen = std::collections::HashSet::new();
        let mut reach = 0.0_f64;
        let mut distance = 0.0;
        loop {
            if !seen.insert(support.id.as_str()) {
                return Ok(None);
            }
            let SurfaceGeometry::Procedural { construction, .. } = &support.geometry else {
                break;
            };
            let Some((offset_support, offset_distance)) = owners
                .procedural_surface(construction.as_str())
                .and_then(|procedural| procedural.definition().uniform_offset())
            else {
                break;
            };
            distance = offset_distance.get();
            reach += distance.abs() * body.scale;
            if !reach.is_finite() {
                return Ok(None);
            }
            let Some(next) = owners.surface(offset_support.as_str()) else {
                return Ok(None);
            };
            support = next;
        }
        let mut carrier = Self::resolve_procedural(owners, support, body, false)?;
        let Shape::Charted(chart) = &mut carrier.shape else {
            return Ok(None);
        };
        match chart.as_mut() {
            Chart::Nurbs(nurbs) => {
                nurbs.evaluation = Some(&surface.id);
                nurbs.offset_reach = reach;
                if let (2, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(net))) =
                    (seen.len(), &support.geometry)
                {
                    // The column offsets along the cross product of the
                    // support's partials, the construction along its oriented
                    // normal.
                    nurbs.column_offset = Some(if net.normal_reversed() {
                        -distance
                    } else {
                        distance
                    });
                }
            }
            Chart::Procedural(procedural) => procedural.surface = &surface.id,
            _ => return Ok(None),
        }
        carrier.surface = surface;
        carrier.face_surface = surface;
        carrier.chain.insert(0, "procedural:offset".to_owned());
        carrier.kind = SurfaceKind::Procedural;
        carrier.leaf = None;
        Ok(Some(carrier))
    }

    /// The canal of a constant-radius circular blend with a spine and two
    /// supports, or why it has none. A support that is a zero-radius blend
    /// is its spine curve.
    fn canal_chart(
        owners: &Owners<'_, 'ir>,
        blend: &'ir BlendSurfacePayload,
        body: Placement,
    ) -> Result<CanalChart<'ir>, &'static str> {
        let radius =
            constant_radius(blend).ok_or("the blend is not a constant-radius circular blend")?;
        if radius == 0.0 {
            return Err("a zero-radius blend is its edge curve and bounds no area");
        }
        let spine = blend
            .spine()
            .as_ref()
            .and_then(|spine| owners.curve(spine.as_str()))
            .ok_or("the blend spine does not resolve")?;
        let mut supports = [None, None];
        for (slot, support) in supports.iter_mut().zip(blend.supports()) {
            let support = support.as_ref().ok_or("a blend support is absent")?;
            let surface = owners
                .surface(support.surface.as_str())
                .ok_or("a blend support does not resolve")?;
            if let SurfaceGeometry::Procedural { construction, .. } = &surface.geometry {
                if let Some(ProceduralSurfaceDefinition::Blend(inner)) = owners
                    .procedural_surface(construction.as_str())
                    .map(ProceduralSurface::definition)
                {
                    if constant_radius(inner) == Some(0.0) {
                        let edge = inner
                            .spine()
                            .as_ref()
                            .and_then(|spine| owners.curve(spine.as_str()))
                            .ok_or("the spine of a zero-radius blend support does not resolve")?;
                        *slot = Some(CanalSupport::Edge(edge));
                        continue;
                    }
                    return Err("a blend support is a blend of nonzero radius");
                }
            }
            if offsets_a_blend(owners, surface) {
                return Err("a blend support is an offset of a blend");
            }
            let carrier = Self::resolve_procedural(owners, surface, body, true)
                .map_err(|_| "a blend support has no carrier")?;
            let Shape::Charted(chart) = &carrier.shape else {
                return Err("a blend support has no chart");
            };
            let chart =
                SupportChart::of(chart).ok_or("a blend support is a blend of nonzero radius")?;
            *slot = Some(CanalSupport::Surface(Box::new(chart)));
        }
        let [Some(first), Some(second)] = supports else {
            return Err("a blend support is absent");
        };
        Ok(CanalChart {
            blend: std::ptr::from_ref(blend).addr(),
            spine,
            supports: [first, second],
            radius: radius * body.scale,
            normal_reversed: false,
            placement: body,
        })
    }

    /// The chart of a construction the IR evaluates directly, with its chain
    /// leaf: an extrusion or a linear sweep of a directrix, and a revolution
    /// of a directrix about an axis.
    fn evaluated_chart(
        owners: &Owners<'_, 'ir>,
        surface: &'ir Surface,
        definition: Option<&'ir ProceduralSurfaceDefinition>,
        procedural: Option<&'ir ProceduralSurface>,
        body: Placement,
    ) -> Option<(&'static str, ProceduralChart<'ir>)> {
        let chart = |periods, seeds, seed_counts, clamps, linear_v| ProceduralChart {
            surface: &surface.id,
            placement: body,
            periods,
            seeds,
            seed_counts,
            clamps,
            linear_v,
        };
        match definition? {
            ProceduralSurfaceDefinition::LinearSweep(sweep) => {
                let (period, seeds, clamp) = directrix_parameters(owners, sweep.directrix(), body)?;
                Some((
                    "linear_sweep",
                    chart(
                        [period, None],
                        [seeds, [0.0, 0.0]],
                        [DIRECTRIX_SEED_COUNT, 0],
                        [clamp, None],
                        true,
                    ),
                ))
            }
            ProceduralSurfaceDefinition::Extrusion(extrusion)
                if extrusion.parameter_interval().is_none()
                    && procedural.is_some_and(|item| item.record_bounds().is_none())
                    && extrusion.revision_form().is_none() =>
            {
                let curve = owners.curve(extrusion.directrix().as_str())?;
                let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_)) = &curve.geometry else {
                    return None;
                };
                let (period, seeds, clamp) =
                    directrix_parameters(owners, extrusion.directrix(), body)?;
                Some((
                    "extrusion",
                    chart(
                        [period, None],
                        [seeds, [0.0, 0.0]],
                        [DIRECTRIX_SEED_COUNT, 0],
                        [clamp, None],
                        true,
                    ),
                ))
            }
            ProceduralSurfaceDefinition::Extrusion(extrusion) => {
                // The interval, record bounds or reversal of the construction
                // map `u` onto the directrix. The moved directrix states its
                // spline in `u`, and the evaluator has no point outside the
                // stated `u` interval. A solved cache with its fit tolerance
                // stays the carrier: it states its own period and tolerance.
                let procedural = procedural?;
                let cached = matches!(
                    &surface.geometry,
                    SurfaceGeometry::Procedural { cache: Some(cache), .. }
                        if !matches!(cache, SolvedSurfaceGeometry::Unknown { .. })
                );
                if cached && procedural.cache_fit_tolerance().is_some() {
                    return None;
                }
                let moved = linear_sweep_directrix(&owners.index, procedural)?;
                let [mut low, mut high] = nurbs_curve_parameter_domain(&moved)?.endpoints();
                let stated = procedural.directrix_carrier_interval().or_else(|| {
                    extrusion
                        .parameter_interval()
                        .map(FiniteVector::finite_components)
                });
                if let Some([start, end]) = stated {
                    low = low.max(start.get());
                    high = high.min(end.get());
                }
                if low >= high {
                    return None;
                }
                Some((
                    "extrusion",
                    chart(
                        [None, None],
                        [[low, high], [0.0, 0.0]],
                        [DIRECTRIX_SEED_COUNT, 0],
                        [Some([low, high]), None],
                        true,
                    ),
                ))
            }
            ProceduralSurfaceDefinition::AxisRevolution(revolution) => {
                let (period, seeds, clamp) =
                    directrix_parameters(owners, revolution.directrix(), body)?;
                Some((
                    "axis_revolution",
                    chart(
                        [Some(std::f64::consts::TAU), period],
                        [[0.0, std::f64::consts::TAU], seeds],
                        [REVOLUTION_ANGLE_SEED_COUNT, DIRECTRIX_SEED_COUNT],
                        [None, clamp],
                        false,
                    ),
                ))
            }
            _ => None,
        }
    }
}

/// Inversion grid intervals along a directrix.
const DIRECTRIX_SEED_COUNT: u32 = 16;

/// Inversion grid intervals of a revolution angle.
const REVOLUTION_ANGLE_SEED_COUNT: u32 = 16;

/// A directrix's period, inversion grid interval and clamp interval.
type DirectrixParameters = (Option<f64>, [f64; 2], Option<[f64; 2]>);

/// A directrix's period, the parameter interval an inversion grid spans,
/// and the interval a non-periodic parameter stays in. `None` when the
/// directrix does not resolve or has no parameterization.
fn directrix_parameters(
    owners: &Owners<'_, '_>,
    directrix: &CurveId,
    body: Placement,
) -> Option<DirectrixParameters> {
    let curve = owners.curve(directrix.as_str())?;
    let chart = CurveChart::new(curve, body).ok()?;
    if let Some(period) = chart.period() {
        let low = chart.domain().map_or(0.0, |[low, _]| low);
        return Some((Some(period), [low, low + period], None));
    }
    Some(match chart.domain() {
        Some(domain) => (None, domain, Some(domain)),
        None => (None, [0.0, 0.0], None),
    })
}

/// The absolute radius of a circular blend with a constant radius law.
fn constant_radius(blend: &BlendSurfacePayload) -> Option<f64> {
    match (blend.radius(), blend.cross_section()) {
        (BlendRadiusLaw::Constant { signed_radius }, BlendCrossSection::Circular) => {
            Some(signed_radius.get().abs())
        }
        _ => None,
    }
}

/// Whether `surface` is an offset whose chain of offset supports reaches a
/// blend or does not end.
fn offsets_a_blend(owners: &Owners<'_, '_>, surface: &Surface) -> bool {
    let mut current = surface;
    let mut seen = std::collections::HashSet::new();
    loop {
        if !seen.insert(current.id.as_str()) {
            return true;
        }
        let SurfaceGeometry::Procedural { construction, .. } = &current.geometry else {
            return false;
        };
        let Some(definition) = owners
            .procedural_surface(construction.as_str())
            .map(ProceduralSurface::definition)
        else {
            return false;
        };
        if matches!(definition, ProceduralSurfaceDefinition::Blend(_)) {
            return seen.len() > 1;
        }
        let Some(next) = definition
            .uniform_offset()
            .and_then(|(support, _)| owners.surface(support.as_str()))
        else {
            return false;
        };
        current = next;
    }
}

/// The sampled fit `geometry` of `surface`, its oriented normal turned away
/// from the ball centre where `surface` is a constant-radius circular blend
/// with no native construction, as the canal chart of such a blend states
/// it. A sampled section is an arc shorter than a half circle: its middle
/// lies away from the centre beyond the chord between its ends.
pub(crate) fn sampled_blend_facing_away(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    owners: &Owners<'_, '_>,
    surface: &Surface,
    geometry: SolvedSurfaceGeometry,
) -> Result<SolvedSurfaceGeometry, cadmpeg_core::decode::ResourceLimit> {
    let SolvedSurfaceGeometry::Nurbs(fit) = &geometry else {
        return Ok(geometry);
    };
    let SurfaceGeometry::Procedural { construction, .. } = &surface.geometry else {
        return Ok(geometry);
    };
    let Some(ProceduralSurfaceDefinition::Blend(blend)) = owners
        .procedural_surface(construction.as_str())
        .map(ProceduralSurface::definition)
    else {
        return Ok(geometry);
    };
    if blend.native().is_some() || constant_radius(blend).is_none_or(|radius| radius == 0.0) {
        return Ok(geometry);
    }
    let domain = |knots: &[f64], degree: u32, count: usize| -> Option<[f64; 2]> {
        let degree = usize::try_from(degree).ok()?;
        Some([*knots.get(degree)?, *knots.get(count)?])
    };
    let (Some([u_low, u_high]), Some([v_low, v_high])) = (
        domain(fit.u_knots().as_slice(), fit.u_degree(), fit.u_count()),
        domain(fit.v_knots().as_slice(), fit.v_degree(), fit.v_count()),
    ) else {
        return Ok(geometry);
    };
    let u = u_low.midpoint(u_high);
    let mut partials = Vec::with_capacity(3);
    for v in [v_low, v_low.midpoint(v_high), v_high] {
        let Some(at) = cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::nurbs_surface_partials(ctx, fit, u, v),
        )?
        else {
            return Ok(geometry);
        };
        partials.push(at.into_raw());
    }
    let [first, middle, last] = [&partials[0], &partials[1], &partials[2]];
    let chord = cadmpeg_ir::math::Point3::new(
        first.point.x.midpoint(last.point.x),
        first.point.y.midpoint(last.point.y),
        first.point.z.midpoint(last.point.z),
    );
    let side = middle
        .du
        .cross(middle.dv)
        .dot(middle.point.vector_from(chord));
    let toward = (side != 0.0 && side.is_finite()).then_some(side < 0.0);
    let Some(toward) = toward else {
        return Ok(geometry);
    };
    if toward == fit.normal_reversed() {
        return Ok(geometry);
    }
    Ok(cadmpeg_ir::geometry::nurbs::NurbsSurface::new(
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
            fit.u_degree(),
            fit.u_knots().as_slice().to_vec(),
            fit.u_periodic(),
        ),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
            fit.v_degree(),
            fit.v_knots().as_slice().to_vec(),
            fit.v_periodic(),
        ),
        fit.pole_grid().clone(),
        toward,
    )
    .map_or(geometry.clone(), SolvedSurfaceGeometry::Nurbs))
}

#[cfg(test)]
mod tests;
