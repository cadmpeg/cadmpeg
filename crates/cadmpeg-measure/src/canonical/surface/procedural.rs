// SPDX-License-Identifier: Apache-2.0
//! Procedural carriers evaluated by a face-scoped resolved construction tree
//! when every node resolves, falling back to the IR model-surface evaluator
//! otherwise. Points and first partials are computed in the construction's own
//! coordinates and mapped by the body placement.

use std::collections::HashSet;
use std::sync::Arc;

use cadmpeg_ir::eval::foot::{
    definitely_farther, nearest_starts, surface_foot, FastNormFootJet, FootAxis, FootJet,
    FootSearch, NoisyFootJet,
};
use cadmpeg_ir::eval::swept::{SweptSurface, MAX_OFFSET_DEPTH};
use cadmpeg_ir::eval::{
    nurbs_surface_partials, offset_surface_partials, NurbsSurfaceSpanPatch, SurfacePartials,
    SurfaceSecondPartials,
};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    ExtrusionSurfaceConstruction, RevolutionSurfaceConstruction, SubsetSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{
    FinitePoint3, FiniteReal, FiniteVector3, IncreasingParameterInterval, UnitVector3,
};
use cadmpeg_ir::transform::{Transform, Turn};

use super::{Chart, Partials};
use crate::cached_values::Placement;
use crate::canonical::curve::CurveChart;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::geom::offset;
use crate::reason::UnavailableReason;

// resource-cap: MAX_PROCEDURAL_INVERSION_STEPS = 4
const MAX_PROCEDURAL_INVERSION_STEPS: usize = 24;

const PROCEDURAL_INVERSION_TRIALS: usize = 8;

// resource-cap: MAX_PROCEDURAL_INVERSION_STARTS = 4
const MAX_PROCEDURAL_INVERSION_STARTS: usize = 4;

const OFFSET_REPLICA_DEVIATION: f64 = 1.0e-9;

#[derive(Debug, Clone)]
pub(crate) struct ProceduralChart<'ir> {
    pub(crate) surface: &'ir SurfaceId,
    pub(crate) placement: Placement,
    pub(crate) periods: [Option<f64>; 2],
    pub(crate) seeds: [[f64; 2]; 2],
    pub(crate) seed_counts: [u32; 2],
    pub(crate) clamps: [Option<[f64; 2]>; 2],
    pub(crate) linear_v: bool,
    pub(crate) resolved: Option<Arc<ResolvedProcedural<'ir>>>,
}

#[derive(Debug)]
pub(crate) struct ResolvedProcedural<'ir> {
    surface: Option<ResolvedSurface<'ir>>,
    swept: Option<SweptSurface<'ir>>,
}

impl<'ir> ResolvedProcedural<'ir> {
    pub(crate) fn resolve(index: &ModelIndex<'ir>, surface: &'ir SurfaceId) -> Option<Self> {
        let mut seen_surfaces = HashSet::new();
        let mut seen_curves = HashSet::new();
        let resolved_surface =
            ResolvedSurface::resolve(index, surface, 0, &mut seen_surfaces, &mut seen_curves);
        let swept = SweptSurface::of(index, surface);
        if resolved_surface.is_none() && swept.is_none() {
            return None;
        }
        Some(Self {
            surface: resolved_surface,
            swept,
        })
    }
}

#[derive(Debug)]
enum ResolvedCurve<'ir> {
    Solved(CurveChart<'ir>),
    Subset {
        source: Box<Self>,
        start: f64,
        end: f64,
        max_param: Option<f64>,
        sense: bool,
    },
    Replica {
        source: Box<Self>,
        transform: Transform,
    },
}

struct CurveEval {
    point: FinitePoint3,
    tangent: Measure<FiniteVector3>,
    acceleration: Measure<FiniteVector3>,
}

impl<'ir> ResolvedCurve<'ir> {
    fn resolve(
        index: &ModelIndex<'ir>,
        curve_id: &CurveId,
        depth: usize,
        seen: &mut HashSet<usize>,
    ) -> Option<Self> {
        if depth > MAX_OFFSET_DEPTH {
            return None;
        }
        let curve = index.curves(curve_id.as_str(), StandardIndex)?;
        let addr = std::ptr::from_ref(curve).addr();
        if !seen.insert(addr) {
            return None;
        }
        let resolved = (|| {
            let has_cache = curve
                .geometry
                .solved_cache()
                .is_some_and(|cache| !matches!(cache, SolvedCurveGeometry::Unknown { .. }));
            if let Some(procedural) = index
                .procedural_curves_for_curve(curve_id.as_str(), StandardIndex)
                .and_then(|items| items.first().copied())
            {
                match procedural.definition() {
                    ProceduralCurveDefinition::Replica { source, transform } => {
                        let inner = Self::resolve(index, source, depth + 1, seen)?;
                        return Some(Self::Replica {
                            source: Box::new(inner),
                            transform: *transform,
                        });
                    }
                    ProceduralCurveDefinition::Subset(subset) => {
                        let interval =
                            IncreasingParameterInterval::new(subset.parameter_range().endpoints())?;
                        let [start, end] = interval.endpoints();
                        let max_param = FiniteReal::new(end - start).map(FiniteReal::get);
                        let inner = Self::resolve(index, subset.source(), depth + 1, seen)?;
                        return Some(Self::Subset {
                            source: Box::new(inner),
                            start,
                            end,
                            max_param,
                            sense: *subset.sense(),
                        });
                    }
                    ProceduralCurveDefinition::Projection(_)
                    | ProceduralCurveDefinition::SurfaceCurve { .. }
                        if !has_cache =>
                    {
                        return None;
                    }
                    ProceduralCurveDefinition::Helix(_) => return None,
                    ProceduralCurveDefinition::TolerantIntersection {
                        parameterization: Some(_),
                        ..
                    } => return None,
                    definition if definition.plane_offset().is_some() && !has_cache => {
                        return None;
                    }
                    _ => {}
                }
            }
            if matches!(
                curve.geometry,
                CurveGeometry::Procedural { cache: None, .. }
            ) {
                return None;
            }
            let chart = CurveChart::new(index, curve, Placement::identity()).ok()?;
            if matches!(
                chart.shape,
                crate::canonical::curve::CurveShape::Unsupported(_)
            ) {
                return None;
            }
            Some(Self::Solved(chart))
        })();
        seen.remove(&addr);
        resolved
    }

    fn eval(&self, eval: &Eval<'_, '_>, t: f64, need_second: bool) -> Measure<CurveEval> {
        if !t.is_finite() {
            return Err(no_value("the curve parameter is not finite"));
        }
        match self {
            Self::Solved(chart) => {
                let (point, tangent) = chart.point_and_tangent(eval, t)?;
                let point = admit_point(point)?;
                let tangent = admit_vector(tangent);
                if let Err(err) = &tangent {
                    if !skipped(err) {
                        return Err(err.clone());
                    }
                }
                let acceleration = if need_second {
                    match chart.second_derivative(eval, t)? {
                        Some(accel) => admit_vector(accel),
                        None => Err(no_value("the curve has no second derivative")),
                    }
                } else {
                    Err(no_value("second derivative not requested"))
                };
                if let Err(err) = &acceleration {
                    if !skipped(err) {
                        return Err(err.clone());
                    }
                }
                Ok(CurveEval {
                    point,
                    tangent,
                    acceleration,
                })
            }
            Self::Subset {
                source,
                start,
                end,
                max_param,
                sense,
            } => {
                if t < 0.0 || max_param.is_some_and(|span| t > span) {
                    return Err(no_value("the subset curve parameter is outside its range"));
                }
                let source_t = if *sense { start + t } else { end - t };
                let inner = source.eval(eval, source_t, need_second)?;
                let tangent = inner
                    .tangent
                    .map(|vec| if *sense { vec } else { vec.negated() });
                Ok(CurveEval {
                    point: inner.point,
                    tangent,
                    acceleration: inner.acceleration,
                })
            }
            Self::Replica { source, transform } => {
                let inner = source.eval(eval, t, need_second)?;
                let point = transform
                    .apply_point(inner.point.get())
                    .ok_or_else(|| non_finite("the curve point is not finite"))?;
                let map_vec = |vec: Measure<FiniteVector3>| match vec {
                    Ok(vec) => transform
                        .apply_vector(vec.get())
                        .ok_or_else(|| non_finite("the curve derivative is not finite")),
                    Err(err) => Err(err),
                };
                Ok(CurveEval {
                    point,
                    tangent: map_vec(inner.tangent),
                    acceleration: map_vec(inner.acceleration),
                })
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct CarrierParamMap {
    surface_interval: Option<[f64; 2]>,
    carrier_interval: Option<[f64; 2]>,
    line_interval: Option<[f64; 2]>,
    reversed: bool,
}

impl CarrierParamMap {
    fn resolve(
        index: &ModelIndex<'_>,
        directrix: &CurveId,
        surface_interval: Option<IncreasingParameterInterval>,
        carrier_interval: Option<[FiniteReal; 2]>,
        reversed: bool,
    ) -> Option<Option<Self>> {
        let surface_interval = surface_interval.map(|interval| interval.endpoints());
        let carrier_interval = carrier_interval.map(|interval| interval.map(FiniteReal::get));
        if surface_interval.is_none() && carrier_interval.is_none() && !reversed {
            return Some(None);
        }
        let is_line = index
            .curves(directrix.as_str(), StandardIndex)?
            .geometry
            .solved()
            .is_some_and(|solved| matches!(solved.unplaced(), SolvedCurveGeometry::Line(_)));
        let line_interval = if surface_interval.is_some() && is_line {
            Some(carrier_interval?)
        } else {
            None
        };
        Some(Some(Self {
            surface_interval,
            carrier_interval,
            line_interval,
            reversed,
        }))
    }

    fn map(&self, parameter: f64) -> Measure<(f64, Measure<FiniteReal>)> {
        let positive_width = |start: f64, end: f64| -> Measure<f64> {
            let width = end - start;
            if !width.is_finite() {
                return Err(non_finite("the parameter interval width is not finite"));
            }
            if width > 0.0 {
                Ok(width)
            } else {
                Err(no_value("the parameter interval is empty"))
            }
        };
        if !parameter.is_finite() {
            return Err(no_value("the construction parameter is not finite"));
        }
        let (mapped, surface_derivative, surface_width) =
            match (self.surface_interval, self.carrier_interval) {
                (Some([s0, s1]), Some([c0, c1])) => {
                    let s_width = positive_width(s0, s1)?;
                    let c_width = c1 - c0;
                    if c_width <= 0.0 || parameter < c0 || parameter > c1 {
                        return Err(no_value("the construction parameter is outside its range"));
                    }
                    if !c_width.is_finite() {
                        return Err(non_finite("the carrier interval width is not finite"));
                    }
                    let deriv = s_width / c_width;
                    if !deriv.is_finite() {
                        return Err(non_finite("the parameter scale is not finite"));
                    }
                    let src = (parameter - c0).mul_add(deriv, s0);
                    if !src.is_finite() {
                        return Err(non_finite("the mapped parameter is not finite"));
                    }
                    (src, deriv, Some(s_width))
                }
                (Some([s0, s1]), None) => {
                    let s_width = positive_width(s0, s1)?;
                    if parameter < s0 || parameter > s1 {
                        return Err(no_value("the construction parameter is outside its range"));
                    }
                    (parameter, 1.0, Some(s_width))
                }
                (None, Some([c0, c1])) => {
                    if c0 >= c1 || parameter < c0 || parameter > c1 {
                        return Err(no_value("the construction parameter is outside its range"));
                    }
                    (parameter, 1.0, None)
                }
                (None, None) => (parameter, 1.0, None),
            };
        let (Some([s0, s1]), Some(s_width), Some([l0, l1])) =
            (self.surface_interval, surface_width, self.line_interval)
        else {
            let (out_param, out_deriv) = if self.reversed {
                (-mapped, -surface_derivative)
            } else {
                (mapped, surface_derivative)
            };
            let deriv = FiniteReal::new(out_deriv)
                .ok_or_else(|| non_finite("the parameter derivative is not finite"));
            return Ok((out_param, deriv));
        };
        let curve_width = positive_width(l0, l1)?;
        let deriv = (curve_width / s_width) * surface_derivative;
        let deriv = if self.reversed { -deriv } else { deriv };
        let deriv = FiniteReal::new(deriv)
            .ok_or_else(|| non_finite("the parameter derivative is not finite"));
        let fraction = if self.reversed {
            (s1 - mapped) / s_width
        } else {
            (mapped - s0) / s_width
        };
        let out_param = l0 + fraction * curve_width;
        if !out_param.is_finite() {
            return Err(non_finite("the line carrier parameter is not finite"));
        }
        Ok((out_param, deriv))
    }
}

#[derive(Debug, Clone, Copy)]
struct SubsetAxis {
    start: f64,
    span: f64,
    reversed: bool,
}

impl SubsetAxis {
    fn from_range(range: cadmpeg_ir::scalar::DirectedParameterRange, sense: Option<bool>) -> Self {
        let [start, end] = range.finite_endpoints().map(FiniteReal::get);
        let span = (end - start).abs();
        let agrees = sense.unwrap_or(end >= start);
        Self {
            start,
            span,
            reversed: !agrees,
        }
    }

    fn map(self, parameter: f64) -> Measure<f64> {
        if !parameter.is_finite() || parameter < 0.0 || parameter > self.span {
            return Err(no_value(
                "the subset surface parameter is outside its range",
            ));
        }
        Ok(if self.reversed {
            self.start - parameter
        } else {
            self.start + parameter
        })
    }
}

#[derive(Debug)]
enum ResolvedSurface<'ir> {
    LinearSweep {
        directrix: ResolvedCurve<'ir>,
        direction: FiniteVector3,
    },
    Extrusion {
        directrix: ResolvedCurve<'ir>,
        direction: FiniteVector3,
        param_map: Option<CarrierParamMap>,
    },
    AxisRevolution {
        directrix: ResolvedCurve<'ir>,
        axis_origin: Point3,
        axis_direction: UnitVector3,
    },
    Revolution {
        directrix: ResolvedCurve<'ir>,
        axis_origin: Point3,
        axis_direction: UnitVector3,
        transposed: bool,
        angular_parameter: Option<IncreasingParameterInterval>,
        angular_interval: IncreasingParameterInterval,
        param_map: Option<CarrierParamMap>,
    },
    Ruled {
        first: ResolvedCurve<'ir>,
        second: ResolvedCurve<'ir>,
    },
    Sum {
        first: ResolvedCurve<'ir>,
        second: ResolvedCurve<'ir>,
        basepoint: Vector3,
    },
    Nurbs {
        surface: &'ir NurbsSurface,
        normal_reversed: bool,
    },
    Subset {
        support: Box<Self>,
        axes: [SubsetAxis; 2],
    },
    Replica {
        source: Box<Self>,
        transform: Transform,
        similarity: Option<f64>,
    },
    Offset {
        support: Box<Self>,
        distance: f64,
    },
}

struct SurfaceJetLocal {
    point: FinitePoint3,
    first: Measure<[FiniteVector3; 2]>,
    second: Measure<[FiniteVector3; 3]>,
}

struct SurfaceMappingLocal {
    base: SurfaceJetLocal,
    offset_distance: f64,
    reversed: [bool; 2],
    normal_reversed: bool,
}

impl SurfaceMappingLocal {
    fn direct(base: SurfaceJetLocal) -> Self {
        Self {
            base,
            offset_distance: 0.0,
            reversed: [false, false],
            normal_reversed: false,
        }
    }

    fn offset(self, distance: f64) -> Self {
        let distance = if self.normal_reversed {
            -distance
        } else {
            distance
        };
        Self {
            offset_distance: self.offset_distance + distance,
            ..self
        }
    }

    fn offset_base(self, eval: &Eval<'_, '_>) -> Measure<SurfaceJetLocal> {
        if self.offset_distance == 0.0 {
            return Ok(self.base);
        }
        let [du, dv] = self.base.first?;
        let [duu, duv, dvv] = self.base.second?;
        let support = SurfaceSecondPartials {
            point: self.base.point,
            du,
            dv,
            duu,
            duv,
            dvv,
        };
        let result = apply_offset_partials(eval, support, self.offset_distance)?;
        Ok(SurfaceJetLocal {
            point: result.point,
            first: Ok([result.du, result.dv]),
            second: Err(no_value("offset surface has no second partials")),
        })
    }

    fn partials(
        self,
        eval: &Eval<'_, '_>,
    ) -> Measure<SurfacePartials<FinitePoint3, FiniteVector3>> {
        let reversed = self.reversed;
        let jet = self.offset_base(eval)?;
        let [du, dv] = jet.first?;
        Ok(SurfacePartials {
            point: jet.point,
            du: if reversed[0] { du.negated() } else { du },
            dv: if reversed[1] { dv.negated() } else { dv },
        })
    }
}

impl<'ir> ResolvedSurface<'ir> {
    fn resolve(
        index: &ModelIndex<'ir>,
        surface_id: &SurfaceId,
        depth: usize,
        seen_surfaces: &mut HashSet<usize>,
        seen_curves: &mut HashSet<usize>,
    ) -> Option<Self> {
        if depth > MAX_OFFSET_DEPTH {
            return None;
        }
        let surface = index.surfaces(surface_id.as_str(), StandardIndex)?;
        let addr = std::ptr::from_ref(surface).addr();
        if !seen_surfaces.insert(addr) {
            return None;
        }
        let result = (|| {
            let Some(procedural) =
                index.procedural_surface_for_surface(surface_id.as_str(), StandardIndex)
            else {
                return match surface
                    .geometry
                    .solved()
                    .map(SolvedSurfaceGeometry::unplaced)
                {
                    Some(SolvedSurfaceGeometry::Nurbs(nurbs))
                        if matches!(
                            surface.geometry,
                            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
                        ) =>
                    {
                        Some(Self::Nurbs {
                            surface: nurbs,
                            normal_reversed: nurbs.normal_reversed(),
                        })
                    }
                    _ => None,
                };
            };
            let carrier_interval = procedural.directrix_carrier_interval();
            match procedural.definition() {
                ProceduralSurfaceDefinition::LinearSweep(payload) => {
                    let directrix =
                        ResolvedCurve::resolve(index, payload.directrix(), 0, seen_curves)?;
                    Some(Self::LinearSweep {
                        directrix,
                        direction: *payload.direction().finite(),
                    })
                }
                ProceduralSurfaceDefinition::Extrusion(payload) => {
                    Self::resolve_extrusion(index, payload, carrier_interval, seen_curves)
                }
                ProceduralSurfaceDefinition::AxisRevolution(payload) => {
                    let directrix =
                        ResolvedCurve::resolve(index, payload.directrix(), 0, seen_curves)?;
                    Some(Self::AxisRevolution {
                        directrix,
                        axis_origin: payload.axis_origin().get(),
                        axis_direction: payload.axis_direction(),
                    })
                }
                ProceduralSurfaceDefinition::Revolution(payload) => {
                    Self::resolve_revolution(index, payload, carrier_interval, seen_curves)
                }
                ProceduralSurfaceDefinition::Ruled { first, second, .. } => {
                    let first = ResolvedCurve::resolve(index, first, 0, seen_curves)?;
                    let second = ResolvedCurve::resolve(index, second, 0, seen_curves)?;
                    Some(Self::Ruled { first, second })
                }
                ProceduralSurfaceDefinition::Sum(payload) => {
                    let first = ResolvedCurve::resolve(index, payload.first(), 0, seen_curves)?;
                    let second = ResolvedCurve::resolve(index, payload.second(), 0, seen_curves)?;
                    Some(Self::Sum {
                        first,
                        second,
                        basepoint: payload.basepoint().get(),
                    })
                }
                ProceduralSurfaceDefinition::CurveBounded { support, .. } => {
                    Self::resolve(index, support, depth + 1, seen_surfaces, seen_curves)
                }
                ProceduralSurfaceDefinition::Replica { source, transform } => {
                    let inner =
                        Self::resolve(index, source, depth + 1, seen_surfaces, seen_curves)?;
                    let similarity = transform
                        .similarity(OFFSET_REPLICA_DEVIATION)
                        .map(|map| if map.mirrored { -1.0 } else { 1.0 } * map.scale.get());
                    Some(Self::Replica {
                        source: Box::new(inner),
                        transform: *transform,
                        similarity,
                    })
                }
                ProceduralSurfaceDefinition::Subset(payload) => {
                    Self::resolve_subset(index, payload, depth, seen_surfaces, seen_curves)
                }
                definition => {
                    let (support, distance) = definition.uniform_offset()?;
                    let distance = distance.get();
                    let inner =
                        Self::resolve(index, support, depth + 1, seen_surfaces, seen_curves)?;
                    if distance == 0.0 {
                        Some(inner)
                    } else {
                        Some(Self::Offset {
                            support: Box::new(inner),
                            distance,
                        })
                    }
                }
            }
        })();
        seen_surfaces.remove(&addr);
        result
    }

    fn resolve_extrusion(
        index: &ModelIndex<'ir>,
        payload: &ExtrusionSurfaceConstruction,
        carrier_interval: Option<[FiniteReal; 2]>,
        seen_curves: &mut HashSet<usize>,
    ) -> Option<Self> {
        let reversed = payload
            .revision_form()
            .and_then(|form| form.flags.first())
            .copied()
            .unwrap_or(false);
        let param_map = CarrierParamMap::resolve(
            index,
            payload.directrix(),
            payload.parameter_interval(),
            carrier_interval,
            reversed,
        )?;
        let directrix = ResolvedCurve::resolve(index, payload.directrix(), 0, seen_curves)?;
        Some(Self::Extrusion {
            directrix,
            direction: *payload.direction(),
            param_map,
        })
    }

    fn resolve_revolution(
        index: &ModelIndex<'ir>,
        payload: &RevolutionSurfaceConstruction,
        carrier_interval: Option<[FiniteReal; 2]>,
        seen_curves: &mut HashSet<usize>,
    ) -> Option<Self> {
        let param_map = CarrierParamMap::resolve(
            index,
            payload.directrix(),
            payload.parameter_interval(),
            carrier_interval,
            false,
        )?;
        let directrix = ResolvedCurve::resolve(index, payload.directrix(), 0, seen_curves)?;
        Some(Self::Revolution {
            directrix,
            axis_origin: payload.axis_origin().get(),
            axis_direction: payload.axis_direction(),
            transposed: *payload.transposed(),
            angular_parameter: payload.angular_parameter_interval(),
            angular_interval: payload.angular_interval(),
            param_map,
        })
    }

    fn resolve_subset(
        index: &ModelIndex<'ir>,
        payload: &SubsetSurfaceConstruction,
        depth: usize,
        seen_surfaces: &mut HashSet<usize>,
        seen_curves: &mut HashSet<usize>,
    ) -> Option<Self> {
        let support = Self::resolve(
            index,
            payload.support(),
            depth + 1,
            seen_surfaces,
            seen_curves,
        )?;
        let [u_range, v_range] = payload.parameter_ranges();
        Some(Self::Subset {
            support: Box::new(support),
            axes: [
                SubsetAxis::from_range(u_range, *payload.u_sense()),
                SubsetAxis::from_range(v_range, *payload.v_sense()),
            ],
        })
    }

    fn eval_partials(
        &self,
        eval: &Eval<'_, '_>,
        uv: [f64; 2],
    ) -> Measure<SurfacePartials<FinitePoint3, FiniteVector3>> {
        self.eval_mapping(eval, uv, false)?.partials(eval)
    }

    fn eval_mapping(
        &self,
        eval: &Eval<'_, '_>,
        [u, v]: [f64; 2],
        need_second: bool,
    ) -> Measure<SurfaceMappingLocal> {
        match self {
            Self::LinearSweep {
                directrix,
                direction,
            } => {
                if !v.is_finite() {
                    return Err(no_value("the sweep parameter is not finite"));
                }
                let curve = directrix.eval(eval, u, need_second)?;
                let point = admit_point(offset(curve.point.get(), direction.get().scale(v)))?;
                let first = curve.tangent.map(|tangent| [tangent, *direction]);
                let second = curve
                    .acceleration
                    .map(|accel| [accel, FiniteVector3::ZERO, FiniteVector3::ZERO]);
                Ok(SurfaceMappingLocal::direct(SurfaceJetLocal {
                    point,
                    first,
                    second,
                }))
            }
            Self::Extrusion {
                directrix,
                direction,
                param_map,
            } => {
                if !v.is_finite() {
                    return Err(no_value("the extrusion parameter is not finite"));
                }
                let (source_u, deriv) = match param_map {
                    None => (u, Ok(FiniteReal::ONE)),
                    Some(map) => map.map(u)?,
                };
                let curve = directrix.eval(eval, source_u, need_second)?;
                let point = admit_point(offset(curve.point.get(), direction.get().scale(v)))?;
                let (first, second) = match deriv {
                    Ok(deriv) if deriv.get() == 1.0 => (
                        curve.tangent.map(|tangent| [tangent, *direction]),
                        curve
                            .acceleration
                            .map(|accel| [accel, FiniteVector3::ZERO, FiniteVector3::ZERO]),
                    ),
                    Ok(deriv) => {
                        let d = deriv.get();
                        let first = curve.tangent.and_then(|tangent| {
                            Ok([admit_vector(tangent.get().scale(d))?, *direction])
                        });
                        let second = if need_second {
                            let d2 = d * d;
                            curve.acceleration.and_then(|accel| {
                                Ok([
                                    admit_vector(accel.get().scale(d2))?,
                                    FiniteVector3::ZERO,
                                    FiniteVector3::ZERO,
                                ])
                            })
                        } else {
                            Err(no_value("second partials not requested"))
                        };
                        (first, second)
                    }
                    Err(err) => (Err(err.clone()), Err(err)),
                };
                Ok(SurfaceMappingLocal::direct(SurfaceJetLocal {
                    point,
                    first,
                    second,
                }))
            }
            Self::AxisRevolution {
                directrix,
                axis_origin,
                axis_direction,
            } => eval_axis_revolution(
                eval,
                directrix,
                *axis_origin,
                *axis_direction,
                u,
                v,
                need_second,
            )
            .map(SurfaceMappingLocal::direct),
            Self::Revolution {
                directrix,
                axis_origin,
                axis_direction,
                transposed,
                angular_parameter,
                angular_interval,
                param_map,
            } => {
                let (directrix_param, angular_param) = if *transposed { (v, u) } else { (u, v) };
                let angular_param = FiniteReal::new(angular_param)
                    .ok_or_else(|| no_value("the revolution angle parameter is not finite"))?;
                let (source_param, deriv) = match param_map {
                    None => (directrix_param, Ok(FiniteReal::ONE)),
                    Some(map) => map.map(directrix_param)?,
                };
                let (angle, angular_deriv) = match angular_parameter {
                    None => (angular_param.get(), 1.0),
                    Some(param_interval) => {
                        let angle = angular_interval
                            .map_from(*param_interval, angular_param, false)
                            .map_err(|_| non_finite("the revolution angle is not finite"))?
                            .get();
                        let deriv = angular_interval
                            .scaled_span()
                            .quotient(param_interval.scaled_span())
                            .map_or_else(|overflow| overflow, FiniteReal::get);
                        (angle, deriv)
                    }
                };
                let jet = eval_axis_revolution(
                    eval,
                    directrix,
                    *axis_origin,
                    *axis_direction,
                    angle,
                    source_param,
                    need_second,
                )?;
                let (first, second) = match deriv {
                    Ok(deriv) => {
                        let d = deriv.get();
                        let first = jet.first.and_then(|[du, dv]| {
                            let scaled_u = admit_vector(du.get().scale(angular_deriv))?;
                            let scaled_v = admit_vector(dv.get().scale(d))?;
                            Ok(if *transposed {
                                [scaled_u, scaled_v]
                            } else {
                                [scaled_v, scaled_u]
                            })
                        });
                        let second = if need_second {
                            jet.second.and_then(|[duu, duv, dvv]| {
                                let scaled_uu =
                                    admit_vector(duu.get().scale(angular_deriv * angular_deriv))?;
                                let scaled_uv = admit_vector(duv.get().scale(d * angular_deriv))?;
                                let scaled_vv = admit_vector(dvv.get().scale(d * d))?;
                                Ok(if *transposed {
                                    [scaled_uu, scaled_uv, scaled_vv]
                                } else {
                                    [scaled_vv, scaled_uv, scaled_uu]
                                })
                            })
                        } else {
                            Err(no_value("second partials not requested"))
                        };
                        (first, second)
                    }
                    Err(err) => (Err(err.clone()), Err(err)),
                };
                Ok(SurfaceMappingLocal::direct(SurfaceJetLocal {
                    point: jet.point,
                    first,
                    second,
                }))
            }
            Self::Ruled { first, second } => {
                if !v.is_finite() {
                    return Err(no_value("the ruled surface parameter is not finite"));
                }
                let c0 = first.eval(eval, u, need_second)?;
                let c1 = second.eval(eval, u, need_second)?;
                let chord = c1.point.get().vector_from(c0.point.get());
                let point = admit_point(offset(c0.point.get(), chord.scale(v)))?;
                let first_res = match (&c0.tangent, &c1.tangent) {
                    (Ok(t0), Ok(t1)) => admit_vector(t0.get().scale(1.0 - v) + t1.get().scale(v))
                        .and_then(|du| Ok([du, admit_vector(chord)?])),
                    (Err(err), _) | (_, Err(err)) => Err(err.clone()),
                };
                let second_res = if need_second {
                    match (&c0.tangent, &c1.tangent, &c0.acceleration, &c1.acceleration) {
                        (Ok(t0), Ok(t1), Ok(a0), Ok(a1)) => admit_vector(
                            a0.get().scale(1.0 - v) + a1.get().scale(v),
                        )
                        .and_then(|duu| {
                            Ok([duu, admit_vector(t1.get() - t0.get())?, FiniteVector3::ZERO])
                        }),
                        (Err(err), _, _, _)
                        | (_, Err(err), _, _)
                        | (_, _, Err(err), _)
                        | (_, _, _, Err(err)) => Err(err.clone()),
                    }
                } else {
                    Err(no_value("second partials not requested"))
                };
                Ok(SurfaceMappingLocal::direct(SurfaceJetLocal {
                    point,
                    first: first_res,
                    second: second_res,
                }))
            }
            Self::Sum {
                first,
                second,
                basepoint,
            } => {
                let c0 = first.eval(eval, u, need_second)?;
                let c1 = second.eval(eval, v, need_second)?;
                let p0 = c0.point.get();
                let p1 = c1.point.get();
                let point = admit_point(Point3::new(
                    p0.x + p1.x - basepoint.x,
                    p0.y + p1.y - basepoint.y,
                    p0.z + p1.z - basepoint.z,
                ))?;
                let first_res = c0.tangent.and_then(|t0| Ok([t0, c1.tangent?]));
                let second_res = if need_second {
                    c0.acceleration
                        .and_then(|a0| Ok([a0, FiniteVector3::ZERO, c1.acceleration?]))
                } else {
                    Err(no_value("second partials not requested"))
                };
                Ok(SurfaceMappingLocal::direct(SurfaceJetLocal {
                    point,
                    first: first_res,
                    second: second_res,
                }))
            }
            Self::Nurbs {
                surface,
                normal_reversed,
            } => {
                let base = if need_second {
                    let second = nurbs_second_partials(eval, surface, u, v)?;
                    SurfaceJetLocal {
                        point: second.point,
                        first: Ok([second.du, second.dv]),
                        second: Ok([second.duu, second.duv, second.dvv]),
                    }
                } else {
                    let first = eval.work.evaluate(eval.ctx, |admission| {
                        nurbs_surface_partials(admission, surface, u, v, None)
                    })?;
                    SurfaceJetLocal {
                        point: first.point,
                        first: Ok([first.du, first.dv]),
                        second: Err(no_value("second partials not requested")),
                    }
                };
                Ok(SurfaceMappingLocal {
                    normal_reversed: *normal_reversed,
                    ..SurfaceMappingLocal::direct(base)
                })
            }
            Self::Subset { support, axes } => {
                let support_u = axes[0].map(u)?;
                let support_v = axes[1].map(v)?;
                let inner = support.eval_mapping(eval, [support_u, support_v], need_second)?;
                Ok(SurfaceMappingLocal {
                    reversed: [
                        inner.reversed[0] != axes[0].reversed,
                        inner.reversed[1] != axes[1].reversed,
                    ],
                    normal_reversed: inner.normal_reversed
                        != (axes[0].reversed != axes[1].reversed),
                    ..inner
                })
            }
            Self::Replica {
                source,
                transform,
                similarity,
            } => {
                let inner = source.eval_mapping(eval, [u, v], need_second)?;
                let (base, offset_distance) = if let Some(scale) = similarity {
                    (
                        place_jet(*transform, inner.base)?,
                        scale * inner.offset_distance,
                    )
                } else {
                    let reversed = inner.reversed;
                    let normal_reversed = inner.normal_reversed;
                    let applied = inner.offset_base(eval)?;
                    let placed = place_jet(*transform, applied)?;
                    return Ok(SurfaceMappingLocal {
                        base: placed,
                        offset_distance: 0.0,
                        reversed,
                        normal_reversed,
                    });
                };
                Ok(SurfaceMappingLocal {
                    base,
                    offset_distance,
                    ..inner
                })
            }
            Self::Offset { support, distance } => {
                let inner = support.eval_mapping(eval, [u, v], true)?;
                Ok(inner.offset(*distance))
            }
        }
    }
}

fn eval_axis_revolution(
    eval: &Eval<'_, '_>,
    directrix: &ResolvedCurve<'_>,
    axis_origin: Point3,
    axis_direction: UnitVector3,
    angle: f64,
    parameter: f64,
    need_second: bool,
) -> Measure<SurfaceJetLocal> {
    if !angle.is_finite() {
        return Err(no_value("the revolution angle is not finite"));
    }
    let turn = Turn::new(axis_direction, angle);
    let axis = turn.axis();
    let curve = directrix.eval(eval, parameter, need_second)?;
    let rotated = turn.vector(curve.point.get().vector_from(axis_origin));
    let point = admit_point(offset(axis_origin, rotated))?;
    let du = axis.cross(rotated);
    let rotated_tangent = curve.tangent.map(|tangent| turn.vector(tangent.get()));
    let first = match &rotated_tangent {
        Ok(tangent) => admit_vector(du).and_then(|du| Ok([du, admit_vector(*tangent)?])),
        Err(err) => Err(err.clone()),
    };
    let second = if need_second {
        match (&rotated_tangent, &curve.acceleration) {
            (Ok(tangent), Ok(accel)) => admit_vector(axis.cross(du)).and_then(|duu| {
                Ok([
                    duu,
                    admit_vector(axis.cross(*tangent))?,
                    admit_vector(turn.vector(accel.get()))?,
                ])
            }),
            (Err(err), _) | (_, Err(err)) => Err(err.clone()),
        }
    } else {
        Err(no_value("second partials not requested"))
    };
    Ok(SurfaceJetLocal {
        point,
        first,
        second,
    })
}

fn place_jet(transform: Transform, jet: SurfaceJetLocal) -> Measure<SurfaceJetLocal> {
    let point = transform
        .apply_point(jet.point.get())
        .ok_or_else(|| non_finite("the surface point is not finite"))?;
    let place_vec = |vec: FiniteVector3| {
        transform
            .apply_vector(vec.get())
            .ok_or_else(|| non_finite("the surface derivative is not finite"))
    };
    let first = jet
        .first
        .and_then(|[du, dv]| Ok([place_vec(du)?, place_vec(dv)?]));
    let second = jet
        .second
        .and_then(|[duu, duv, dvv]| Ok([place_vec(duu)?, place_vec(duv)?, place_vec(dvv)?]));
    Ok(SurfaceJetLocal {
        point,
        first,
        second,
    })
}

pub(super) fn nurbs_second_partials(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    u: f64,
    v: f64,
) -> Measure<SurfaceSecondPartials<FinitePoint3, FiniteVector3>> {
    let local = if let Some(fast) = crate::canonical::column::nurbs_surface_second_partials_fast(
        eval,
        surface,
        u,
        v,
        &Placement::identity(),
    )? {
        fast
    } else {
        let mut patch = NurbsSurfaceSpanPatch::new(surface);
        let mut no_hint = None;
        let jet = eval.work.evaluate(eval.ctx, |admission| {
            patch.second_partials(admission, u, v, &mut no_hint)
        })?;
        return Ok(jet);
    };
    Ok(SurfaceSecondPartials {
        point: admit_point(local.first.point)?,
        du: admit_vector(local.first.du)?,
        dv: admit_vector(local.first.dv)?,
        duu: admit_vector(local.second[0])?,
        duv: admit_vector(local.second[1])?,
        dvv: admit_vector(local.second[2])?,
    })
}

pub(super) fn apply_offset_partials(
    eval: &Eval<'_, '_>,
    support: SurfaceSecondPartials<FinitePoint3, FiniteVector3>,
    distance: f64,
) -> Measure<SurfacePartials<FinitePoint3, FiniteVector3>> {
    match offset_surface_partials(support, distance) {
        Ok(partials) => Ok(partials),
        Err(cadmpeg_ir::eval::EvaluationFailure::ResourceLimit(limit)) => Err(limit.into()),
        Err(cadmpeg_ir::eval::EvaluationFailure::WorkExhausted) => Err(eval.work.exhaustion()),
        Err(cadmpeg_ir::eval::EvaluationFailure::NoValue) => {
            Err(no_value("the offset surface has no value"))
        }
        Err(cadmpeg_ir::eval::EvaluationFailure::NonFinite(_)) => {
            Err(non_finite("the offset surface is not finite"))
        }
    }
}

fn no_value(message: &str) -> MeasureFailure {
    MeasureFailure::unavailable(
        UnavailableReason::EvaluationNoValue,
        None,
        message.to_owned(),
    )
}

fn non_finite(message: &str) -> MeasureFailure {
    MeasureFailure::unavailable(
        UnavailableReason::EvaluationNonFinite,
        None,
        message.to_owned(),
    )
}

fn admit_point(point: Point3) -> Measure<FinitePoint3> {
    FinitePoint3::new(point).ok_or_else(|| non_finite("the evaluated point is not finite"))
}

fn admit_vector(vector: Vector3) -> Measure<FiniteVector3> {
    FiniteVector3::new(vector).ok_or_else(|| non_finite("the evaluated derivative is not finite"))
}

pub(super) fn skipped(failure: &MeasureFailure) -> bool {
    matches!(
        failure,
        MeasureFailure::Unavailable {
            reason: UnavailableReason::EvaluationNoValue | UnavailableReason::EvaluationNonFinite,
            ..
        }
    )
}

impl ProceduralChart<'_> {
    pub(crate) fn partials(&self, eval: &Eval<'_, '_>, u: f64, v: f64) -> Measure<Partials> {
        eval.charge(1)?;
        if let Some(surface) = self.resolved.as_deref().and_then(|r| r.surface.as_ref()) {
            let local = surface.eval_partials(eval, [u, v])?;
            return Ok(self.placement.partials(local.point, local.du, local.dv));
        }
        super::eval_placed_partials(eval, &self.placement, |admission| {
            cadmpeg_ir::eval::model_surface_partials_by_id_plain(
                admission,
                eval.index,
                self.surface,
                u,
                v,
            )
        })
    }

    fn axes(&self) -> [FootAxis; 2] {
        std::array::from_fn(|axis| {
            if let Some(period) = self.periods[axis] {
                let low = self.seeds[axis][0];
                FootAxis::around([low, low + period])
            } else {
                self.clamps[axis].map_or(FootAxis::Free, FootAxis::between)
            }
        })
    }

    fn refine_with_chart(
        &self,
        chart: &Chart<'_>,
        eval: &Eval<'_, '_>,
        point: Point3,
        start: [f64; 2],
        tolerance: f64,
    ) -> Measure<Option<[f64; 2]>> {
        let mut cache = RefineCache::default();
        let found = refine(chart, eval, point, start, self.axes(), 0.0, &mut cache)?;
        Ok(found.and_then(|(uv, reached)| (reached.distance(point) <= tolerance).then_some(uv)))
    }

    pub(crate) fn invert(
        &self,
        eval: &Eval<'_, '_>,
        chart: &Chart<'_>,
        point: Point3,
        seed: Option<[f64; 2]>,
        tolerance: f64,
    ) -> Measure<Option<[f64; 2]>> {
        if let Some(seed) = seed {
            if let Some(uv) = self.refine_with_chart(chart, eval, point, seed, tolerance)? {
                return Ok(Some(uv));
            }
        }
        let swept = match self.resolved.as_deref() {
            Some(resolved) => resolved.swept,
            None => SweptSurface::of(eval.index, self.surface),
        };
        if let Some((swept, local)) = swept.zip(self.placement.inverse_point(point)) {
            let start = eval.work.evaluate(eval.ctx, |admission| {
                swept.seed(admission, eval.index, self.surface, local)
            })?;
            if let Some(start) = start {
                if let Some(uv) = self.refine_with_chart(chart, eval, point, start, tolerance)? {
                    return Ok(Some(uv));
                }
            }
        }
        let mut starts = Vec::new();
        let mut span_hint: Option<(usize, usize)> = None;
        for i in 0..=self.seed_counts[0] {
            for j in 0..=self.seed_counts[1] {
                let uv = [(0, i), (1, j)].map(|(axis, index)| {
                    let [low, high] = self.seeds[axis];
                    let count = self.seed_counts[axis];
                    if count == 0 || index == 0 {
                        low
                    } else if index == count {
                        high
                    } else {
                        (low + (high - low) * f64::from(index) / f64::from(count)).clamp(low, high)
                    }
                });
                match chart.point_with_hint(eval, uv[0], uv[1], &mut span_hint) {
                    Ok(reached) => starts.push((reached.distance(point), uv)),
                    Err(failure) if skipped(&failure) => {}
                    Err(failure) => return Err(failure),
                }
            }
        }
        for start in nearest_starts(starts, MAX_PROCEDURAL_INVERSION_STARTS) {
            if let Some(uv) = self.refine_with_chart(chart, eval, point, start, tolerance)? {
                return Ok(Some(uv));
            }
        }
        Ok(None)
    }
}

#[derive(Default)]
pub(super) struct RefineCache<'a> {
    pub(super) span_hint: Option<(usize, usize)>,
    pub(super) patch: Option<Box<crate::canonical::column::LocalSurfacePatch<'a>>>,
    pub(super) ir_patch: Option<Box<cadmpeg_ir::eval::NurbsSurfaceSpanPatch<'a>>>,
}

/// The foot of `point` on `chart` from `start`, whose points are exact to
/// `noise`: its parameters and its surface point. `None` when the chart has no
/// value at `start`.
pub(super) fn refine<'a>(
    chart: &Chart<'a>,
    eval: &Eval<'_, '_>,
    point: Point3,
    start: [f64; 2],
    axes: [FootAxis; 2],
    noise: f64,
    cache: &mut RefineCache<'a>,
) -> Measure<Option<([f64; 2], Point3)>> {
    if let Chart::Nurbs(nurbs) = chart {
        return refine_nurbs(nurbs, eval, point, start, axes, noise, cache);
    }
    let RefineCache { span_hint, .. } = cache;
    let [Some(u), Some(v)] = start.map(FiniteReal::new) else {
        return Ok(None);
    };
    let search = FootSearch {
        axes,
        steps: MAX_PROCEDURAL_INVERSION_STEPS,
        trials: PROCEDURAL_INVERSION_TRIALS,
        reach: 0.0,
    };
    let mut eval_first = |[u, v]: [FiniteReal; 2], limit: f64| -> Measure<Option<FootJet<2>>> {
        let (u, v) = (u.get(), v.get());
        let found = chart.partials_unless_with_hint(eval, u, v, span_hint, |reached| {
            definitely_farther(reached, point, limit)
        });
        let partials = match found {
            Ok(Some(partials)) => partials,
            Ok(None) => return Ok(None),
            Err(failure) if skipped(&failure) => return Ok(None),
            Err(failure) => return Err(failure),
        };
        Ok(FinitePoint3::new(partials.point).map(|point| FootJet {
            partials: FiniteVector3::new(partials.du)
                .zip(FiniteVector3::new(partials.dv))
                .map(|(du, dv)| [du, dv]),
            ..FootJet::new(point)
        }))
    };
    let foot = if noise == 0.0 {
        surface_foot(&search, point, [u, v], eval_first)?
    } else {
        surface_foot(&search, point, [u, v], |uv, limit| {
            Ok::<_, MeasureFailure>(eval_first(uv, limit)?.map(|first| NoisyFootJet {
                point: first.point,
                partials: first.partials,
                noise,
            }))
        })?
    };
    Ok(foot.map(|foot| (foot.parameters.map(FiniteReal::get), foot.point.get())))
}

fn refine_nurbs<'a>(
    nurbs: &super::NurbsChart<'a>,
    eval: &Eval<'_, '_>,
    point: Point3,
    start: [f64; 2],
    axes: [FootAxis; 2],
    noise: f64,
    cache: &mut RefineCache<'a>,
) -> Measure<Option<([f64; 2], Point3)>> {
    let RefineCache {
        span_hint, patch, ..
    } = cache;
    let [Some(u), Some(v)] = start.map(FiniteReal::new) else {
        return Ok(None);
    };
    let search = FootSearch {
        axes,
        steps: MAX_PROCEDURAL_INVERSION_STEPS,
        trials: PROCEDURAL_INVERSION_TRIALS,
        reach: 0.0,
    };
    let mut failure_slot: Option<MeasureFailure> = None;
    let direct_eval = nurbs.evaluation.is_none();
    let has_period = nurbs.periods[0].is_some() || nurbs.periods[1].is_some();
    let foot = if noise == 0.0 {
        let found = surface_foot(&search, point, [u, v], |[u, v], _| {
            let res = if direct_eval {
                let uv = if has_period {
                    std::array::from_fn(|axis| {
                        let [low, high] = nurbs.domain[axis];
                        let val = if axis == 0 { u.get() } else { v.get() };
                        match nurbs.periods[axis] {
                            Some(period) if val < low || val > high => {
                                low + (val - low).rem_euclid(period)
                            }
                            _ => val,
                        }
                    })
                } else {
                    [u.get(), v.get()]
                };
                match crate::canonical::column::nurbs_surface_partials_fast_in_domain_patched(
                    eval,
                    nurbs.surface,
                    uv,
                    nurbs.domain,
                    &nurbs.placement,
                    span_hint,
                    patch,
                ) {
                    Ok(Some(partials)) => Ok(partials),
                    Ok(None) => nurbs.evaluated_partials(eval, uv[0], uv[1]),
                    Err(failure) => Err(failure),
                }
            } else {
                nurbs.partials_with_patch(eval, u.get(), v.get(), span_hint, patch)
            };
            let partials = match res {
                Ok(partials) => partials,
                Err(failure) if skipped(&failure) => return Ok(None),
                Err(failure) => {
                    failure_slot = Some(failure);
                    return Err(());
                }
            };
            Ok(FinitePoint3::new(partials.point).map(|point| {
                FastNormFootJet(FootJet {
                    partials: FiniteVector3::new(partials.du)
                        .zip(FiniteVector3::new(partials.dv))
                        .map(|(du, dv)| [du, dv]),
                    ..FootJet::new(point)
                })
            }))
        });
        match found {
            Ok(foot) => foot,
            Err(()) => {
                if let Some(failure) = failure_slot {
                    return Err(failure);
                }
                None
            }
        }
    } else {
        let found = surface_foot(&search, point, [u, v], |[u, v], _| {
            let partials = match nurbs.partials_with_patch(eval, u.get(), v.get(), span_hint, patch)
            {
                Ok(partials) => partials,
                Err(failure) if skipped(&failure) => return Ok(None),
                Err(failure) => {
                    failure_slot = Some(failure);
                    return Err(());
                }
            };
            Ok::<_, ()>(FinitePoint3::new(partials.point).map(|point| {
                NoisyFootJet {
                    point,
                    partials: FiniteVector3::new(partials.du)
                        .zip(FiniteVector3::new(partials.dv))
                        .map(|(du, dv)| [du, dv]),
                    noise,
                }
            }))
        });
        match found {
            Ok(foot) => foot,
            Err(()) => {
                if let Some(failure) = failure_slot {
                    return Err(failure);
                }
                None
            }
        }
    };
    Ok(foot.map(|foot| (foot.parameters.map(FiniteReal::get), foot.point.get())))
}

#[cfg(test)]
mod tests;
