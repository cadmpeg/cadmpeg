// SPDX-License-Identifier: Apache-2.0
//! Edge-layer transfer: curve-plan merging, support resolution, and the
//! edge/curve/procedural-curve emit pass.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::decode::{self, outer_refusal};
use cadmpeg_ir::eval::end_order::sense_at_vertices;
use cadmpeg_ir::eval::foot::{bounded_pcurve_foot, FootAxis, FootSearch};
use cadmpeg_ir::eval::{finite_or_refusal, surface_partials};
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, EdgeId, ProceduralCurveId, SurfaceId, VertexId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::{Edge, Sense};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use super::super::graph::{bounded_occurrence_range, B5Graph};
use super::{B5Support, CurvePlan, SurfacePlan, TransferPlan, POINT_TOLERANCE};
use crate::assemble::cgm_source;
use crate::math::distance;

fn point_on_analytic(p: Point3, analytic: &CurveGeometry) -> bool {
    match analytic {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) => {
            let offset = p.vector_from(line.origin().get());
            let along = offset.dot(*line.direction().as_raw());
            let perp = cadmpeg_ir::math::array::sub(
                offset.into(),
                line.direction().as_raw().scale(along).into(),
            );
            cadmpeg_ir::math::array::norm(perp) <= POINT_TOLERANCE
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => {
            let offset = p.vector_from(circle.center().get());
            let axial = offset.dot(*circle.frame().axis().as_raw());
            let radial = cadmpeg_ir::math::array::norm(cadmpeg_ir::math::array::sub(
                offset.into(),
                circle.frame().axis().as_raw().scale(axial).into(),
            ));
            axial.abs() <= POINT_TOLERANCE
                && (radial - circle.radius().get()).abs() <= POINT_TOLERANCE
        }
        _ => false,
    }
}

fn nurbs_lies_on_analytic(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    analytic: &CurveGeometry,
) -> Result<bool, cadmpeg_core::CodecError> {
    // resource-cap: MAX_SPAN_SAMPLES = 4
    const MAX_SPAN_SAMPLES: usize = 256;
    if matches!(
        analytic,
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
    ) && nurbs.weighted_poles().all(|(_, weight)| weight > 0.0)
    {
        return Ok(nurbs
            .weighted_poles()
            .all(|(point, _)| point_on_analytic(point, analytic)));
    }
    let Some(domain) = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs) else {
        return Ok(false);
    };
    let [dom_lo, dom_hi] = domain.endpoints();
    if !dom_lo.is_finite() || !dom_hi.is_finite() || dom_hi <= dom_lo {
        return Ok(false);
    }
    let steps_per_span = nurbs.degree().max(3).checked_add(1).unwrap_or(4);
    let mut checked = 0_usize;
    let knots = nurbs.knots().as_slice();
    for pair in knots.windows(2) {
        let (lo, hi) = (pair[0].max(dom_lo), pair[1].min(dom_hi));
        if !hi.is_finite() || !lo.is_finite() || hi <= lo {
            continue;
        }
        let span = hi - lo;
        for step in 0..=steps_per_span {
            if checked >= MAX_SPAN_SAMPLES {
                return Ok(false);
            }
            let t = lo + span * (f64::from(step) / f64::from(steps_per_span));
            let Some(point) = finite_or_refusal(decode::nurbs_curve_point_at(ctx, nurbs, t))?
            else {
                return Ok(false);
            };
            if !point_on_analytic(point.get(), analytic) {
                return Ok(false);
            }
            checked = checked.checked_add(1).unwrap_or(MAX_SPAN_SAMPLES);
        }
    }
    Ok(checked > 0)
}

fn arcs_match_endpoints(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    nurbs_range: Option<[f64; 2]>,
    analytic: &CurveGeometry,
    analytic_range: Option<[f64; 2]>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let Some(nurbs_domain) = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)
    else {
        return Ok(false);
    };
    let [n0, n1] = nurbs_range.unwrap_or_else(|| nurbs_domain.endpoints());
    let (Some(np0), Some(np1)) = (
        finite_or_refusal(decode::nurbs_curve_point_at(ctx, nurbs, n0))?,
        finite_or_refusal(decode::nurbs_curve_point_at(ctx, nurbs, n1))?,
    ) else {
        return Ok(false);
    };
    let Some([a0, a1]) = analytic_range else {
        return Ok(false);
    };
    let eval_analytic = |t: f64| -> Option<Point3> {
        match analytic {
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) => {
                Some(Point3::from(cadmpeg_ir::math::array::add(
                    line.origin().get().into(),
                    line.direction().as_raw().scale(t).into(),
                )))
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => {
                let (sin_t, cos_t) = t.sin_cos();
                let ref_x = circle.frame().reference().as_raw();
                let ref_y = circle.frame().axis().as_raw().cross(*ref_x);
                let radius = circle.radius().get();
                let radial = cadmpeg_ir::math::array::add(
                    ref_x.scale(radius * cos_t).into(),
                    ref_y.scale(radius * sin_t).into(),
                );
                Some(Point3::from(cadmpeg_ir::math::array::add(
                    circle.center().get().into(),
                    radial,
                )))
            }
            _ => None,
        }
    };
    let (Some(ap0), Some(ap1)) = (eval_analytic(a0), eval_analytic(a1)) else {
        return Ok(false);
    };
    let (np0, np1) = (np0.get(), np1.get());
    let fwd = np0.distance(ap0) <= POINT_TOLERANCE && np1.distance(ap1) <= POINT_TOLERANCE;
    let rev = np0.distance(ap1) <= POINT_TOLERANCE && np1.distance(ap0) <= POINT_TOLERANCE;
    if !(fwd || rev) {
        return Ok(false);
    }
    if let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = analytic {
        let span = (a1 - a0).abs();
        let radius = circle.radius().get();
        let ang_tol = if radius > 0.0 {
            POINT_TOLERANCE / radius
        } else {
            0.0
        };
        if span < std::f64::consts::TAU - ang_tol {
            let start = a0.min(a1);
            let ref_x = circle.frame().reference().as_raw();
            let ref_y = circle.frame().axis().as_raw().cross(*ref_x);
            let center = circle.center().get();
            for fraction in [0.25_f64, 0.5, 0.75] {
                let Some(sample) = finite_or_refusal(decode::nurbs_curve_point_at(
                    ctx,
                    nurbs,
                    n0 + (n1 - n0) * fraction,
                ))?
                else {
                    return Ok(false);
                };
                let delta = cadmpeg_ir::math::array::sub(sample.get().into(), center.into());
                let angle = cadmpeg_ir::math::array::dot(delta, ref_y.into())
                    .atan2(cadmpeg_ir::math::array::dot(delta, (*ref_x).into()));
                let offset = (angle - start).rem_euclid(std::f64::consts::TAU);
                if offset > span + ang_tol && offset < std::f64::consts::TAU - ang_tol {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

pub(super) fn merge_curve_plan(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    plans: &mut HashMap<u32, CurvePlan>,
    conflicts: &mut HashSet<u32>,
    edge: u32,
    candidate: CurvePlan,
) -> Result<(), cadmpeg_core::CodecError> {
    if conflicts.contains(&edge) {
        return Ok(());
    }
    let Some(existing) = plans.get_mut(&edge) else {
        plans.insert(edge, candidate);
        return Ok(());
    };
    let range_conflict = existing
        .parameter_range
        .zip(candidate.parameter_range)
        .is_some_and(|(left, right)| left != right);
    let cache_tolerance_conflict = existing
        .cache_fit_tolerance
        .zip(candidate.cache_fit_tolerance)
        .is_some_and(|(left, right)| left != right);
    if cache_tolerance_conflict {
        conflicts.insert(edge);
        plans.remove(&edge);
        return Ok(());
    }
    if existing.geometry != candidate.geometry || range_conflict {
        let is_exact = |geom: &CurveGeometry| {
            matches!(
                geom,
                CurveGeometry::Solved(
                    SolvedCurveGeometry::Line(_) | SolvedCurveGeometry::Circle(_)
                )
            )
        };
        match (&existing.geometry, &candidate.geometry) {
            (CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)), analytic)
                if is_exact(analytic)
                    && nurbs_lies_on_analytic(ctx, nurbs, analytic)?
                    && (!range_conflict
                        || arcs_match_endpoints(
                            ctx,
                            nurbs,
                            existing.parameter_range,
                            analytic,
                            candidate.parameter_range,
                        )?) =>
            {
                *existing = candidate;
                return Ok(());
            }
            (analytic, CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)))
                if is_exact(analytic)
                    && nurbs_lies_on_analytic(ctx, nurbs, analytic)?
                    && (!range_conflict
                        || arcs_match_endpoints(
                            ctx,
                            nurbs,
                            candidate.parameter_range,
                            analytic,
                            existing.parameter_range,
                        )?) =>
            {
                return Ok(());
            }
            _ => {}
        }
        conflicts.insert(edge);
        plans.remove(&edge);
        return Ok(());
    }
    if existing.parameter_range.is_none() {
        existing.parameter_range = candidate.parameter_range;
    }
    if existing.cache_fit_tolerance.is_none() {
        existing.cache_fit_tolerance = candidate.cache_fit_tolerance;
    }
    Ok(())
}

fn curve_plan_parameter_range(plan: &CurvePlan) -> Option<[f64; 2]> {
    plan.parameter_range.or_else(|| {
        let Some(SolvedCurveGeometry::Nurbs(curve)) = plan.geometry.solved() else {
            return None;
        };
        let degree = usize::try_from(curve.degree()).ok()?;
        Some([
            *curve.knots().get(degree)?,
            *curve
                .knots()
                .len()
                .checked_sub(degree.checked_add(1)?)
                .and_then(|index| curve.knots().get(index))?,
        ])
    })
}

pub(super) fn ordered_subrange(
    parameters: [FiniteReal; 2],
    domain: [FiniteReal; 2],
) -> Option<[FiniteReal; 2]> {
    let parameters = bounded_occurrence_range(parameters, domain)?;
    Some(if parameters[0] < parameters[1] {
        parameters
    } else {
        [parameters[1], parameters[0]]
    })
}

pub(super) fn b5_edge_support_definition(
    supports: &[B5Support],
    surface_ids: &HashMap<u32, SurfaceId>,
    pcurves: &BTreeMap<u32, (PcurveGeometry, bool, [FiniteReal; 2])>,
    solved_parameter_range: Option<[f64; 2]>,
) -> Option<(
    cadmpeg_ir::ids::IdentityNamespace,
    ProceduralCurveDefinition,
)> {
    let ([first] | [first, _]) = supports else {
        return None;
    };
    if supports.iter().any(|(_, pcurve, range)| {
        pcurves
            .get(pcurve)
            .is_none_or(|(_, _, domain)| bounded_occurrence_range(*range, *domain).is_none())
    }) {
        return None;
    }
    let parameter_range = solved_parameter_range.unwrap_or_else(|| {
        if first.2[0] < first.2[1] && supports.iter().skip(1).all(|support| support.2 == first.2) {
            first.2.map(FiniteReal::get)
        } else {
            [0.0, 1.0]
        }
    });
    let mut sides = std::array::from_fn(|_| IntcurveSupportSide::new());
    for (side, (surface, pcurve, support_range)) in sides.iter_mut().zip(supports) {
        let surface_id = surface_ids.get(surface)?;
        side.surface = Some(surface_id.clone());
        let support_range = support_range.map(FiniteReal::get);
        let mapped_range = (support_range != parameter_range)
            .then(|| DirectedParameterRange::new(support_range).ok())
            .flatten();
        let (geometry, _, _) = pcurves.get(pcurve)?;
        side.pcurve = Some(SupportPcurve::new(geometry.clone(), mapped_range));
    }
    let context = IntcurveSupportContext::without_discontinuities(sides, parameter_range).ok();
    let context = context?;
    if supports.len() == 2 && supports[0].0 != supports[1].0 {
        Some((
            cadmpeg_ir::identity_namespace!("catia", "b5", "intersection"),
            ProceduralCurveDefinition::Intersection {
                context,
                asm: None,
                cache: None,
            },
        ))
    } else {
        Some((
            cadmpeg_ir::identity_namespace!("catia", "b5", "surface-curve"),
            ProceduralCurveDefinition::SurfaceCurve {
                family: SurfaceCurveFamily::Parametric {
                    context,
                    tail: None,
                },

                fit_tolerance: None,
            },
        ))
    }
}

type LiftedEndpoints = HashMap<(u32, u32, [u64; 2]), Option<[[f64; 3]; 2]>>;

pub(super) struct SupportLifts<'a, 'ctx> {
    ctx: &'a cadmpeg_core::decode::DecodeContext<'ctx>,
    surfaces: &'a BTreeMap<u32, SurfacePlan>,
    pcurves: &'a BTreeMap<u32, (PcurveGeometry, bool, [FiniteReal; 2])>,
    lifted: std::cell::RefCell<LiftedEndpoints>,
}

impl<'a, 'ctx> SupportLifts<'a, 'ctx> {
    pub(super) fn new(
        ctx: &'a cadmpeg_core::decode::DecodeContext<'ctx>,
        surfaces: &'a BTreeMap<u32, SurfacePlan>,
        pcurves: &'a BTreeMap<u32, (PcurveGeometry, bool, [FiniteReal; 2])>,
    ) -> Self {
        Self {
            ctx,
            surfaces,
            pcurves,
            lifted: std::cell::RefCell::default(),
        }
    }

    pub(super) fn endpoints(
        &self,
        support: &B5Support,
    ) -> Result<Option<[[f64; 3]; 2]>, cadmpeg_core::CodecError> {
        let (surface, pcurve, range) = *support;
        let [start, end] = range.map(|parameter| parameter.get().to_bits());
        if let Some(lifted) = self.lifted.borrow().get(&(surface, pcurve, [start, end])) {
            return Ok(*lifted);
        }
        if let Some(lifted) = self.lifted.borrow().get(&(surface, pcurve, [end, start])) {
            return Ok(lifted.map(|[first, last]| [last, first]));
        }
        let mut lifted = None;
        if self
            .pcurves
            .get(&pcurve)
            .is_some_and(|(_, _, domain)| bounded_occurrence_range(range, *domain).is_some())
        {
            let [first, last] = range.map(|parameter| self.point(support, parameter.get()));
            lifted = first?
                .zip(last?)
                .map(|(first, last)| [first.into(), last.into()]);
        }
        self.lifted
            .borrow_mut()
            .insert((surface, pcurve, [start, end]), lifted);
        Ok(lifted)
    }

    fn point(
        &self,
        &(surface, pcurve, _): &B5Support,
        parameter: f64,
    ) -> Result<Option<Point3>, cadmpeg_core::CodecError> {
        let (Some(surface), Some((pcurve, _, _))) =
            (self.surfaces.get(&surface), self.pcurves.get(&pcurve))
        else {
            return Ok(None);
        };
        let uv = finite_or_refusal(outer_refusal(decode::pcurve_uv(
            self.ctx, pcurve, parameter,
        ))?)?;
        let Some(uv) = uv else {
            return Ok(None);
        };
        Ok(
            match outer_refusal(decode::surface_point(
                self.ctx,
                &surface.geometry,
                uv.u,
                uv.v,
            ))? {
                Ok(point) => Some(point.get()),
                Err(failure) => failure.non_finite()?,
            },
        )
    }

    /// Whether `support` has the ends of `path` and passes its interior.
    /// `path` gives the point at a share of the way from its start to its end.
    fn follows(
        &self,
        support: &B5Support,
        path: impl Fn(f64) -> Result<Option<Point3>, cadmpeg_core::CodecError>,
    ) -> Result<bool, cadmpeg_core::CodecError> {
        const EPS_SUPPORT_ENDPOINT: f64 = 1.0e-6;
        const INTERIOR_SHARES: [f64; 3] = [0.25, 0.5, 0.75];

        let Some(ends) = self.endpoints(support)? else {
            return Ok(false);
        };
        for (share, end) in [0.0, 1.0].into_iter().zip(ends) {
            let end = Point3::from(end);
            if !path(share)?.is_some_and(|point| point.distance(end) <= EPS_SUPPORT_ENDPOINT) {
                return Ok(false);
            }
        }
        let (Some(surface), Some((pcurve, _, _))) =
            (self.surfaces.get(&support.0), self.pcurves.get(&support.1))
        else {
            return Ok(false);
        };
        let [first, last] = support.2.map(FiniteReal::get);
        let search = FootSearch {
            axes: [FootAxis::between([first.min(last), first.max(last)])],
            steps: 32,
            trials: 13,
            reach: POINT_TOLERANCE,
        };
        for share in INTERIOR_SHARES {
            let (Some(target), Some(seed)) = (
                path(share)?,
                FiniteReal::new(first + (last - first) * share),
            ) else {
                return Ok(false);
            };
            let foot = bounded_pcurve_foot(
                self.ctx,
                pcurve,
                &search,
                target,
                seed,
                |uv| {
                    finite_or_refusal(decode::surface_point(
                        self.ctx,
                        &surface.geometry,
                        uv.u,
                        uv.v,
                    ))
                },
                |uv| finite_or_refusal(surface_partials(self.ctx, &surface.geometry, uv.u, uv.v)),
            )?;
            if !foot.is_some_and(|foot| foot.distance <= POINT_TOLERANCE) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

pub(super) fn b5_supports_follow_edge(
    lifts: &SupportLifts<'_, '_>,
    supports: &[B5Support],
    endpoints: [[f64; 3]; 2],
    tolerances: [f64; 2],
) -> Result<bool, cadmpeg_core::CodecError> {
    for support in supports {
        let Some([start, end]) = lifts.endpoints(support)? else {
            return Ok(false);
        };
        if !(distance(start, endpoints[0]) <= tolerances[0]
            && distance(end, endpoints[1]) <= tolerances[1])
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn orient_b5_supports_to_edge(
    lifts: &SupportLifts<'_, '_>,
    supports: &mut [B5Support],
    endpoints: [[f64; 3]; 2],
    tolerances: [f64; 2],
) -> Result<(), cadmpeg_core::CodecError> {
    let ends = endpoints.map(Point3::from);
    for support in supports {
        let Some(images) = lifts.endpoints(support)? else {
            continue;
        };
        let sense = sense_at_vertices(images.map(Point3::from), ends, |image, end| {
            image.distance(ends[end]) <= tolerances[end]
        });
        if sense == Some(Sense::Reversed) {
            support.2.swap(0, 1);
        }
    }
    Ok(())
}

pub(super) fn b5_supports_agree(
    lifts: &SupportLifts<'_, '_>,
    supports: &[B5Support],
) -> Result<bool, cadmpeg_core::CodecError> {
    let Some((first, others)) = supports.split_first() else {
        return Ok(false);
    };
    let [start, end] = first.2.map(FiniteReal::get);
    for support in others {
        if !lifts.follows(support, |share| {
            lifts.point(first, start + (end - start) * share)
        })? {
            return Ok(false);
        }
    }
    Ok(lifts.endpoints(first)?.is_some())
}

pub(super) fn b5_supports_follow_curve(
    lifts: &SupportLifts<'_, '_>,
    supports: &[B5Support],
    curve: &CurvePlan,
) -> Result<bool, cadmpeg_core::CodecError> {
    let Some([start, end]) = curve_plan_parameter_range(curve) else {
        return Ok(false);
    };
    for support in supports {
        if !lifts.follows(support, |share| {
            let point = finite_or_refusal(outer_refusal(decode::curve_point(
                lifts.ctx,
                &curve.geometry,
                start + (end - start) * share,
            ))?)?;
            Ok(point.map(cadmpeg_ir::scalar::FinitePoint3::get))
        })? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn emit_edges(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    graph: &B5Graph,
    payload: &cadmpeg_ir::ids::UnknownId,
    plan: &mut TransferPlan,
    surface_ids: &HashMap<u32, SurfaceId>,
    admission: &mut crate::admission::FamilyEntityAdmission<'_, '_>,
) -> Result<HashMap<u32, EdgeId>, cadmpeg_core::CodecError> {
    let mut edge_id_map = HashMap::new();
    let edge_ids = std::mem::take(&mut plan.edge_ids);
    let mut procedural_admission = cadmpeg_ir::brep::procedural::ProceduralIndex::new(&ir.geometry);
    for edge_id in edge_ids {
        let index = cadmpeg_core::decode::index_from_u32(edge_id);
        let id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "edge"),
            index,
            EdgeId::mint,
        )?;
        let curve_id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "curve"),
            index,
            CurveId::mint,
        )?;
        let [start_vertex, end_vertex] = graph.vertices.edges()[&edge_id];
        let raw_count = graph.vertices.raw_points().len();
        let endpoints = [
            start_vertex.combined_index(raw_count).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("vertex table count overflow")
            })?,
            end_vertex.combined_index(raw_count).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("vertex table count overflow")
            })?,
        ];
        let curve_plan = if let Some(plan) = plan.edge_curve_plan.remove(&edge_id) {
            plan
        } else {
            CurvePlan {
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                    record: Some(payload.clone()),
                }),
                parameter_range: None,
                cache_fit_tolerance: None,
            }
        };

        let helix = plan.edge_helix_plan.remove(&edge_id);
        let edge_range = curve_plan.parameter_range;
        let support_curve_range = curve_plan_parameter_range(&curve_plan);
        let cache_fit_tolerance = curve_plan.cache_fit_tolerance;
        let geometry = curve_plan.geometry;
        annotations.exactness(
            &curve_id,
            if matches!(
                geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
            ) {
                Exactness::Unknown
            } else {
                Exactness::Derived
            },
        );
        if !matches!(
            geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
        ) {
            annotations.derived(&curve_id, "geometry")?;
        }
        let model_curve_id = curve_id.clone();
        admission.charge()?;
        ir.geometry.curves.push(Curve {
            source_object: Some(cgm_source("edge", edge_id)?),
            ..Curve::new(model_curve_id, geometry)
        });
        let procedural = if let Some(helix) = helix {
            Some((
                cadmpeg_ir::identity_namespace!("catia", "b5", "helix"),
                helix.definition,
            ))
        } else if plan.exact_support_edges.contains(&edge_id)
            && plan.exact_support_curves.contains(&edge_id)
        {
            if let Some(supports) = plan.edge_support_plan.get(&edge_id) {
                b5_edge_support_definition(
                    supports,
                    surface_ids,
                    &plan.pcurve_plan,
                    support_curve_range,
                )
            } else {
                None
            }
        } else {
            None
        };
        if let Some((namespace, definition)) = procedural {
            let procedural_id =
                crate::resource::compose_index_id(&namespace, index, ProceduralCurveId::mint)?;
            annotations.exactness(&procedural_id, Exactness::Derived);
            annotations.derived(&procedural_id, "definition")?;
            let mut definition = definition;
            if let Some(tolerance) = cache_fit_tolerance {
                definition
                    .set_legacy_cache(cadmpeg_ir::geometry::legacy_cache::LegacyCache::new(
                        tolerance,
                    ))
                    .map_err(cadmpeg_core::CodecError::malformed)?;
            }
            let procedural = ProceduralCurve::new(procedural_id, definition);

            let owner = curve_id.clone();
            admission.charge()?;
            let _attached = procedural_admission.add(&mut ir.geometry, &owner, procedural)?;
        }
        annotations.exactness(&id, Exactness::ByteExact);
        for field in ["ends.start", "ends.end"] {
            annotations.derived(&id, field)?;
        }
        if edge_range.is_some() {
            annotations.derived(&id, "carrier.param_range")?;
        }
        let map_id = id.clone();
        edge_id_map.insert(edge_id, map_id);
        let start = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "vertex"),
            endpoints[0],
            VertexId::mint,
        )?;
        let end = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "vertex"),
            endpoints[1],
            VertexId::mint,
        )?;
        admission.charge()?;
        ir.geometry.edges.push(Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(start, end)),
            ..Edge::new(
                id,
                cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id), edge_range)
                    .map_err(cadmpeg_core::CodecError::malformed)?,
            )
        });
    }
    Ok(edge_id_map)
}

#[cfg(test)]
mod endpoint_admission_tests {
    use super::SupportLifts;
    use crate::families::b5::transfer::SurfacePlan;
    use crate::test_support::test_geometry::{line_pcurve, xy_plane};
    use cadmpeg_ir::math::{Point2, Point3};
    use std::collections::BTreeMap;

    #[test]
    fn b5_support_endpoints_propagate_caller_depth_refusal() {
        let surfaces = BTreeMap::from([(
            10,
            SurfacePlan {
                geometry: xy_plane(Point3::new(0.0, 0.0, 0.0)),
                procedure: None,
            },
        )]);
        let range = crate::test_support::test_b5::finite_pair([0.0, 1.0]);
        let pcurves = BTreeMap::from([(
            20,
            (
                line_pcurve(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)),
                false,
                range,
            ),
        )]);
        crate::test_support::with_depth_limit(0, |ctx| {
            let error = SupportLifts::new(ctx, &surfaces, &pcurves)
                .endpoints(&(10, 20, range))
                .expect_err("caller depth refuses surface evaluation");
            let cadmpeg_core::CodecError::ResourceLimit(limit) = error else {
                panic!("resource refusal required")
            };
            assert_eq!(
                limit.dimension,
                cadmpeg_core::decode::ResourceDimension::RecursionDepth
            );
            assert_eq!(ctx.resource_refusal(), Some(limit));
        });
    }

    #[test]
    fn merge_curve_plan_keeps_exact_circle_over_matching_nurbs() {
        use super::{merge_curve_plan, CurvePlan};
        use cadmpeg_ir::geometry::nurbs::NurbsCurve;
        use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
        use cadmpeg_ir::math::Vector3;
        use std::collections::{HashMap, HashSet};

        let half = std::f64::consts::FRAC_1_SQRT_2;
        let circle = crate::test_support::test_geometry::circle_curve(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        );
        let nurbs = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(1.0, 1.0, 0.0),
                    Point3::new(0.0, 1.0, 0.0),
                ],
                Some(vec![1.0, half, 1.0]),
                false,
            )
            .expect("quarter circle nurbs"),
        ));
        let mut plans = HashMap::new();
        let mut conflicts = HashSet::new();
        crate::test_support::with_service_context(|ctx| {
            merge_curve_plan(
                ctx,
                &mut plans,
                &mut conflicts,
                7,
                CurvePlan {
                    geometry: nurbs,
                    parameter_range: Some([0.0, 1.0]),
                    cache_fit_tolerance: None,
                },
            )
            .expect("merge nurbs");
            merge_curve_plan(
                ctx,
                &mut plans,
                &mut conflicts,
                7,
                CurvePlan {
                    geometry: circle.clone(),
                    parameter_range: Some([0.0, std::f64::consts::FRAC_PI_2]),
                    cache_fit_tolerance: None,
                },
            )
            .expect("merge circle");
        });
        assert!(
            !conflicts.contains(&7),
            "matching circle and NURBS rim must not conflict"
        );
        assert_eq!(plans.get(&7).map(|p| &p.geometry), Some(&circle));

        // Conflicting cache fit tolerances must conflict instead of replacing.
        let mut tol_plans = HashMap::new();
        let mut tol_conflicts = HashSet::new();
        let nurbs2 = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(1.0, 1.0, 0.0),
                    Point3::new(0.0, 1.0, 0.0),
                ],
                Some(vec![1.0, half, 1.0]),
                false,
            )
            .expect("quarter circle nurbs"),
        ));
        crate::test_support::with_service_context(|ctx| {
            let tol =
                |v: f64| cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(v).expect("tol");
            merge_curve_plan(
                ctx,
                &mut tol_plans,
                &mut tol_conflicts,
                8,
                CurvePlan {
                    geometry: nurbs2,
                    parameter_range: Some([0.0, 1.0]),
                    cache_fit_tolerance: Some(tol(1.0e-5)),
                },
            )
            .expect("merge nurbs");
            merge_curve_plan(
                ctx,
                &mut tol_plans,
                &mut tol_conflicts,
                8,
                CurvePlan {
                    geometry: circle,
                    parameter_range: Some([0.0, std::f64::consts::FRAC_PI_2]),
                    cache_fit_tolerance: Some(tol(2.0e-5)),
                },
            )
            .expect("merge circle");
        });
        assert!(tol_conflicts.contains(&8));
        assert!(!tol_plans.contains_key(&8));

        // Different arc span on the same circle must conflict.
        let mut arc_plans = HashMap::new();
        let mut arc_conflicts = HashSet::new();
        let nurbs3 = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(1.0, 1.0, 0.0),
                    Point3::new(0.0, 1.0, 0.0),
                ],
                Some(vec![1.0, half, 1.0]),
                false,
            )
            .expect("quarter circle nurbs"),
        ));
        let circle_arc = crate::test_support::test_geometry::circle_curve(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        );
        crate::test_support::with_service_context(|ctx| {
            merge_curve_plan(
                ctx,
                &mut arc_plans,
                &mut arc_conflicts,
                9,
                CurvePlan {
                    geometry: nurbs3,
                    parameter_range: Some([0.0, 1.0]),
                    cache_fit_tolerance: None,
                },
            )
            .expect("merge nurbs");
            merge_curve_plan(
                ctx,
                &mut arc_plans,
                &mut arc_conflicts,
                9,
                CurvePlan {
                    geometry: circle_arc,
                    parameter_range: Some([0.0, std::f64::consts::PI]),
                    cache_fit_tolerance: None,
                },
            )
            .expect("merge half circle");
        });
        assert!(arc_conflicts.contains(&9));
        assert!(!arc_plans.contains_key(&9));

        // Same endpoints on opposite arcs (quarter circle NURBS vs three-quarter circle) must conflict.
        let mut opp_plans = HashMap::new();
        let mut opp_conflicts = HashSet::new();
        let nurbs4 = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(1.0, 1.0, 0.0),
                    Point3::new(0.0, 1.0, 0.0),
                ],
                Some(vec![1.0, half, 1.0]),
                false,
            )
            .expect("quarter circle nurbs"),
        ));
        let three_quarter = crate::test_support::test_geometry::circle_curve(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        );
        crate::test_support::with_service_context(|ctx| {
            merge_curve_plan(
                ctx,
                &mut opp_plans,
                &mut opp_conflicts,
                10,
                CurvePlan {
                    geometry: nurbs4,
                    parameter_range: Some([0.0, 1.0]),
                    cache_fit_tolerance: None,
                },
            )
            .expect("merge nurbs");
            merge_curve_plan(
                ctx,
                &mut opp_plans,
                &mut opp_conflicts,
                10,
                CurvePlan {
                    geometry: three_quarter,
                    parameter_range: Some([std::f64::consts::FRAC_PI_2, std::f64::consts::TAU]),
                    cache_fit_tolerance: None,
                },
            )
            .expect("merge three-quarter circle");
        });
        assert!(opp_conflicts.contains(&10));
        assert!(!opp_plans.contains_key(&10));
    }
}
