// SPDX-License-Identifier: Apache-2.0
//! Procedural carriers: bounded supports, directly evaluated extrusions,
//! and solved caches with an admitted fit tolerance.

use cadmpeg_ir::eval::subset_curve_interval;
use cadmpeg_ir::eval::swept::MAX_OFFSET_DEPTH;
use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw};
use cadmpeg_ir::geometry::nurbs::{nurbs_curve_parameter_domain, NurbsCurve};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload;
use cadmpeg_ir::geometry::{
    CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{FiniteReal, IncreasingParameterInterval};

use super::curve::CurveChart;
use super::surface::canal::{CanalChart, CanalSupport, SupportChart};
use super::surface::procedural::{DirectrixMap, ProceduralChart, Sweep};
use super::surface::Chart;
use super::{Carrier, Shape};
use crate::cached_values::Placement;
use crate::failure::{Measure, MeasureFailure};
use crate::owners::Owners;
use crate::reason::UnavailableReason;
use crate::select::SurfaceKind;

impl<'ir> Carrier<'ir> {
    pub(crate) fn resolve_in(
        owners: &Owners<'_, 'ir>,
        surface: &'ir Surface,
        body: Placement,
    ) -> Measure<Self> {
        let carrier = Self::resolve_procedural(owners, surface, body, true)?;
        if matches!(carrier.shape, Shape::Unsupported { .. }) && !carrier.implicit_outer {
            if let Some(fit) = owners
                .sampled
                .and_then(|items| items.get(surface.id.as_str()))
            {
                let mut sampled = Self::resolve_geometry(surface, fit.geometry(), body)?;
                sampled.chain.insert(0, "procedural:sampled".to_owned());
                sampled.kind = SurfaceKind::Procedural;
                sampled.leaf = None;
                sampled.fit = fit.error();
                return Ok(sampled);
            }
        }
        Ok(carrier)
    }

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
                    nurbs.column_offset = Some(if net.normal_reversed() {
                        -distance
                    } else {
                        distance
                    });
                }
            }
            Chart::Procedural(procedural) => {
                procedural.surface = &surface.id;
                procedural.sweep = None;
            }
            _ => return Ok(None),
        }
        carrier.surface = surface;
        carrier.face_surface = surface;
        carrier.chain.insert(0, "procedural:offset".to_owned());
        carrier.kind = SurfaceKind::Procedural;
        carrier.leaf = None;
        Ok(Some(carrier))
    }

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
                        let edge = CurveChart::new(&owners.index, edge, body)
                            .map_err(|_| "a zero-radius blend support spine has no chart")?;
                        *slot = Some(CanalSupport::Edge(Box::new(edge)));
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
        let spine = CurveChart::new(&owners.index, spine, body)
            .map_err(|_| "the blend spine has no chart")?;
        Ok(CanalChart {
            blend: std::ptr::from_ref(blend).addr(),
            spine,
            supports: [first, second],
            radius: radius * body.scale,
            normal_reversed: false,
            placement: body,
        })
    }

    fn evaluated_chart(
        owners: &Owners<'_, 'ir>,
        surface: &'ir Surface,
        definition: Option<&'ir ProceduralSurfaceDefinition>,
        procedural: Option<&'ir ProceduralSurface>,
        body: Placement,
    ) -> Option<(&'static str, ProceduralChart<'ir>)> {
        let chart = |periods, seeds, seed_counts, clamps, linear_v, sweep| ProceduralChart {
            surface: &surface.id,
            placement: body,
            periods,
            seeds,
            seed_counts,
            clamps,
            linear_v,
            sweep,
        };
        let resolved_sweep = |directrix: &CurveId,
                              direction: Vector3,
                              period: Option<f64>,
                              seeds: [f64; 2],
                              clamp: Option<[f64; 2]>| {
            let Some(resolved) = borrowed_nurbs_directrix(owners, directrix) else {
                return (None, seeds, clamp);
            };
            if period.is_some() && resolved.subset.is_some() {
                return (None, seeds, clamp);
            }
            let (seeds, clamp, map) = match resolved.subset {
                Some(sub) => {
                    let [low, high] = match clamp {
                        Some([c0, c1]) => [c0.max(sub.domain[0]), c1.min(sub.domain[1])],
                        None => sub.domain,
                    };
                    if !(low.is_finite() && high.is_finite() && low < high) {
                        return (None, seeds, clamp);
                    }
                    (
                        [low, high],
                        Some([low, high]),
                        Some(sub.into_directrix_map()),
                    )
                }
                None => (seeds, clamp, None),
            };
            let sweep = sweeps_area(resolved.curve, direction)
                .then(|| Sweep::new(resolved.curve, direction, body, map).map(std::sync::Arc::new))
                .flatten();
            (sweep, seeds, clamp)
        };
        match definition? {
            ProceduralSurfaceDefinition::LinearSweep(sweep) => {
                let (period, seeds, clamp) = directrix_parameters(owners, sweep.directrix(), body)?;
                let (resolved, seeds, clamp) = resolved_sweep(
                    sweep.directrix(),
                    sweep.direction().get(),
                    period,
                    seeds,
                    clamp,
                );
                Some((
                    "linear_sweep",
                    chart(
                        [period, None],
                        [seeds, [0.0, 0.0]],
                        [DIRECTRIX_SEED_COUNT, 0],
                        [clamp, None],
                        true,
                        resolved,
                    ),
                ))
            }
            ProceduralSurfaceDefinition::Extrusion(extrusion)
                if extrusion.parameter_interval().is_none()
                    && procedural.is_some_and(|item| item.record_bounds().is_none())
                    && extrusion.revision_form().is_none() =>
            {
                let (period, seeds, clamp) =
                    directrix_parameters(owners, extrusion.directrix(), body)?;
                let (resolved, seeds, clamp) = resolved_sweep(
                    extrusion.directrix(),
                    extrusion.direction().get(),
                    period,
                    seeds,
                    clamp,
                );
                Some((
                    "extrusion",
                    chart(
                        [period, None],
                        [seeds, [0.0, 0.0]],
                        [DIRECTRIX_SEED_COUNT, 0],
                        [clamp, None],
                        true,
                        resolved,
                    ),
                ))
            }
            ProceduralSurfaceDefinition::Extrusion(extrusion) => {
                let procedural = procedural?;
                let cached = matches!(
                    &surface.geometry,
                    SurfaceGeometry::Procedural { cache: Some(cache), .. }
                        if !matches!(cache, SolvedSurfaceGeometry::Unknown { .. })
                );
                if cached && procedural.cache_fit_tolerance().is_some() {
                    return None;
                }
                let directrix = borrowed_nurbs_directrix(owners, extrusion.directrix())?;
                let direction = extrusion.direction().get();
                let [nurbs_low, nurbs_high] =
                    nurbs_curve_parameter_domain(directrix.curve)?.endpoints();
                let [lower, upper] = directrix
                    .subset
                    .map_or([nurbs_low, nurbs_high], |sub| sub.domain);
                let directrix_interval = extrusion
                    .parameter_interval()
                    .map(IncreasingParameterInterval::endpoints);
                let surface_interval = procedural
                    .directrix_carrier_interval()
                    .map(|interval| interval.map(FiniteReal::get));
                let reversed = extrusion
                    .revision_form()
                    .and_then(|form| form.flags.first())
                    .copied()
                    .unwrap_or(false);
                let increasing = |interval: [f64; 2]| {
                    interval[0] < interval[1] && (interval[1] - interval[0]).is_finite()
                };
                let identity_map = reversed.then_some(DirectrixMap {
                    carrier_start: 0.0,
                    directrix_start: 0.0,
                    derivative: 1.0,
                    reversed: true,
                });
                let (map, domain_stated, low, high) = match (directrix_interval, surface_interval) {
                    (Some(d), Some(s)) if increasing(d) && increasing(s) => {
                        let (map, domain_low, domain_high) = if d == s {
                            let (dl, dh) = if reversed {
                                (-upper, -lower)
                            } else {
                                (lower, upper)
                            };
                            (identity_map, dl, dh)
                        } else {
                            let derivative = (d[1] - d[0]) / (s[1] - s[0]);
                            if !(derivative.is_finite() && derivative > 0.0) {
                                return None;
                            }
                            let map = DirectrixMap {
                                carrier_start: s[0],
                                directrix_start: d[0],
                                derivative,
                                reversed,
                            };
                            let (kt0, kt1) = if reversed {
                                (-upper, -lower)
                            } else {
                                (lower, upper)
                            };
                            let d_width = d[1] - d[0];
                            let s_width = s[1] - s[0];
                            let back = |t: f64| s_width.mul_add((t - d[0]) / d_width, s[0]);
                            (Some(map), back(kt0), back(kt1))
                        };
                        let stated = if reversed { [-d[1], -d[0]] } else { d };
                        (
                            map,
                            Some(stated),
                            domain_low.max(s[0]),
                            domain_high.min(s[1]),
                        )
                    }
                    (Some(interval), None) | (None, Some(interval)) if increasing(interval) => {
                        let (dl, dh) = if reversed {
                            (-upper, -lower)
                        } else {
                            (lower, upper)
                        };
                        let stated = if reversed {
                            [-interval[1], -interval[0]]
                        } else {
                            interval
                        };
                        (
                            identity_map,
                            Some(stated),
                            dl.max(interval[0]),
                            dh.min(interval[1]),
                        )
                    }
                    (None, None) => {
                        let (dl, dh) = if reversed {
                            (-upper, -lower)
                        } else {
                            (lower, upper)
                        };
                        (identity_map, None, dl, dh)
                    }
                    _ => return None,
                };
                let slack = EPS_KNOT_DOMAIN * (nurbs_high - nurbs_low).max(1.0);
                let map = match (map, directrix.subset) {
                    (map, None) => {
                        if domain_stated.is_some_and(|[start, end]| {
                            start < lower - slack || end > upper + slack
                        }) {
                            return None;
                        }
                        map
                    }
                    (map, Some(sub)) => {
                        if let Some([start, end]) = domain_stated {
                            if start < lower || end > upper {
                                return None;
                            }
                            let mapped0 = sub.apply(start)?;
                            let mapped1 = sub.apply(end)?;
                            let (m_low, m_high) = (mapped0.min(mapped1), mapped0.max(mapped1));
                            if m_low < nurbs_low - slack || m_high > nurbs_high + slack {
                                return None;
                            }
                        }
                        Some(match map {
                            Some(outer) => outer.compose_subset(sub.offset, sub.reversed)?,
                            None => sub.into_directrix_map(),
                        })
                    }
                };
                if !sweeps_area(directrix.curve, direction)
                    || !low.is_finite()
                    || !high.is_finite()
                    || low >= high
                {
                    return None;
                }
                let sweep =
                    Sweep::new(directrix.curve, direction, body, map).map(std::sync::Arc::new);
                Some((
                    "extrusion",
                    chart(
                        [None, None],
                        [[low, high], [0.0, 0.0]],
                        [DIRECTRIX_SEED_COUNT, 0],
                        [Some([low, high]), None],
                        true,
                        sweep,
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
                        None,
                    ),
                ))
            }
            _ => None,
        }
    }
}

const DIRECTRIX_SEED_COUNT: u32 = 16;

const REVOLUTION_ANGLE_SEED_COUNT: u32 = 16;

const EPS_PARALLEL: f64 = 1.0e-12;

const EPS_KNOT_DOMAIN: f64 = 1.0e-9;

#[derive(Clone, Copy)]
struct SubsetMap {
    domain: [f64; 2],
    offset: f64,
    reversed: bool,
}

impl SubsetMap {
    fn apply(self, t: f64) -> Option<f64> {
        let leaf = if self.reversed {
            self.offset - t
        } else {
            self.offset + t
        };
        leaf.is_finite().then_some(leaf)
    }

    fn into_directrix_map(self) -> DirectrixMap {
        DirectrixMap::subset(self.offset, self.reversed)
    }
}

struct BorrowedDirectrix<'ir> {
    curve: &'ir NurbsCurve,
    subset: Option<SubsetMap>,
}

fn borrowed_nurbs_directrix<'ir>(
    owners: &Owners<'_, 'ir>,
    directrix: &CurveId,
) -> Option<BorrowedDirectrix<'ir>> {
    let mut current = directrix.as_str();
    let mut subset: Option<SubsetMap> = None;
    let mut seen = Vec::new();
    for depth in 0..=MAX_OFFSET_DEPTH {
        let curve = owners.curve(current)?;
        let procedural = owners
            .index
            .procedural_curves_for_curve(current, cadmpeg_ir::index::StandardIndex)
            .and_then(|constructions| constructions.first().copied());
        let Some(procedural) = procedural else {
            return match &curve.geometry {
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(spline)) if !spline.periodic() => {
                    Some(BorrowedDirectrix {
                        curve: spline,
                        subset,
                    })
                }
                _ => None,
            };
        };
        if depth == MAX_OFFSET_DEPTH {
            return None;
        }
        let ProceduralCurveDefinition::Subset(item) = procedural.definition() else {
            return None;
        };
        if depth > 0 {
            if seen.is_empty() {
                seen.push(directrix.as_str());
            }
            if seen.contains(&current) {
                return None;
            }
            seen.push(current);
        }
        let [[_, span], [start, _]] = subset_curve_interval(item)?;
        let sense = *item.sense();
        subset = Some(match subset {
            None => SubsetMap {
                domain: [0.0, span],
                offset: start,
                reversed: !sense,
            },
            Some(prev) => {
                let (low, high) = if prev.reversed {
                    (prev.offset - span, prev.offset)
                } else {
                    (-prev.offset, span - prev.offset)
                };
                if !(low.is_finite() && high.is_finite()) {
                    return None;
                }
                let domain = [prev.domain[0].max(low), prev.domain[1].min(high)];
                if !(domain[0].is_finite() && domain[1].is_finite() && domain[0] < domain[1]) {
                    return None;
                }
                let offset = if sense {
                    start + prev.offset
                } else {
                    start - prev.offset
                };
                if !offset.is_finite() {
                    return None;
                }
                SubsetMap {
                    domain,
                    offset,
                    reversed: if sense { prev.reversed } else { !prev.reversed },
                }
            }
        });
        current = item.source().as_str();
    }
    None
}

fn sweeps_area(directrix: &NurbsCurve, direction: Vector3) -> bool {
    let points = directrix.control_points();
    let Some(first) = points.first().map(|point| point.get()) else {
        return false;
    };
    let length = direction.norm();
    points.iter().any(|point| {
        let point = point.get();
        let chord = Vector3::new(point.x - first.x, point.y - first.y, point.z - first.z);
        chord.cross(direction).norm() > EPS_PARALLEL * chord.norm() * length
    })
}

type DirectrixParameters = (Option<f64>, [f64; 2], Option<[f64; 2]>);

fn directrix_parameters(
    owners: &Owners<'_, '_>,
    directrix: &CurveId,
    body: Placement,
) -> Option<DirectrixParameters> {
    let curve = owners.curve(directrix.as_str())?;
    let chart = CurveChart::new(&owners.index, curve, body).ok()?;
    if matches!(chart.shape, super::curve::CurveShape::Unsupported(_)) {
        return None;
    }
    if let Some(period) = chart.period() {
        let low = chart.domain().map_or(0.0, |[low, _]| low);
        return Some((Some(period), [low, low + period], None));
    }
    Some(match chart.domain() {
        Some(domain) => (None, domain, Some(domain)),
        None => (None, [0.0, 0.0], None),
    })
}

fn constant_radius(blend: &BlendSurfacePayload) -> Option<f64> {
    match (blend.radius(), blend.cross_section()) {
        (BlendRadiusLaw::Constant { signed_radius }, BlendCrossSection::Circular) => {
            Some(signed_radius.get().abs())
        }
        _ => None,
    }
}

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
    let (Some([u_low, u_high]), Some([v_low, v_high])) = (
        cadmpeg_ir::geometry::nurbs::nurbs_domain_knots(
            fit.u_degree(),
            fit.u_knots().as_slice(),
            fit.u_count(),
        ),
        cadmpeg_ir::geometry::nurbs::nurbs_domain_knots(
            fit.v_degree(),
            fit.v_knots().as_slice(),
            fit.v_count(),
        ),
    ) else {
        return Ok(geometry);
    };
    let u = u_low.midpoint(u_high);
    let mut partials = Vec::with_capacity(3);
    for v in [v_low, v_low.midpoint(v_high), v_high] {
        let Some(at) = cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::nurbs_surface_partials(ctx, fit, u, v, None),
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
