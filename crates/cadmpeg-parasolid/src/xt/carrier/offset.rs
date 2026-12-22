// SPDX-License-Identifier: Apache-2.0
//! Certified offset-cache fit and offset-surface parameter inversion.

use super::blend::{
    blend_surface_parameter_grid_with_index_and_budget,
    blend_surface_parameters_for_fit_with_grid_and_budget, BlendParameterGrid,
};
use super::geometry_work::GeometryWorkBudget;
use super::nurbs_fit::fit_nurbs_surface_parameter;
use super::support_uv::{linear_knots, missing_support_parameter};
use crate::xt::node_kind::NodeKind;
use crate::xt::topology::{Graph, Node};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::model_surface_partials_by_id;
use cadmpeg_ir::eval::model_surface_point_by_id;
use cadmpeg_ir::eval::{
    analytic_surface_parameters, finite_or_refusal, nurbs_surface_closest_parameter_with_budget,
    nurbs_surface_partials,
};
use cadmpeg_ir::geometry::{
    intersection_curves::IntcurveSupportSide,
    nurbs::{NurbsPoleGrid, NurbsSurface},
    pcurve::PcurveGeometry,
    procedural_surfaces::ProceduralSurfaceDefinition,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::solve::least_squares_step;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{NonNegativeLength, PositiveLength};
use cadmpeg_ir::units::FinitePoint2;
use cadmpeg_ir::units::FiniteVector3;
use std::collections::{BTreeMap, BTreeSet, HashMap};

mod sample_count;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

use sample_count::CoarseSampleCount;

const EPS_OFFSET_OFFSET_SURFACE_PARAMETERS_WITH_TOLERANCE_WITH_INDEX_E12: f64 = 1.0e-12;
const EPS_OFFSET_REFINE_OFFSET_SURFACE_PARAMETERS_WITH_INDEX_E12: f64 = 1.0e-12;
const EPS_OFFSET_PARAMETER_DERIVATIVE_STEP_E6: f64 = 1.0e-6;
const EPS_OFFSET_CORRECT_INTERSECTION_PARAMETERS_E6: f64 = 1.0e-6;
const EPS_OFFSET_CORRECT_INTERSECTION_PARAMETERS_E11: f64 = 1.0e-11;
const EPS_OFFSET_INTERSECTION_PARAMETER_TANGENT_E8: f64 = 1.0e-8;
const EPS_OFFSET_SOLVE_DAMPED_LEAST_SQUARES_4X4_E12: f64 = 1.0e-12;
const OFFSET_NEWTON_ITERATIONS: usize = 32;
// resource-cap: MAX_OFFSET_FIT_CACHE_ENTRIES = N
const MAX_OFFSET_FIT_CACHE_ENTRIES: usize = 4096;

/// Collect the offset surfaces whose support is already emitted.
pub(crate) fn saved_offset_carriers(
    ir: &CadIr,
    graph: &Graph,
    offsets: &[crate::xt::topology::OffsetSurface],
    surfaces_by_xmt: &BTreeMap<u32, SurfaceId>,
    tolerance: PositiveLength,
    geometry_budget: &GeometryWorkBudget<'_>,
    solves: Option<&crate::xt::emitted::replay_solves::ReplaySolves>,
) -> Result<BTreeMap<u32, (SurfaceId, f64)>, CodecError> {
    use crate::xt::emitted::replay_solves::{CompactInputKey, SurfaceDigestScope};
    let _digest_scope = SurfaceDigestScope::for_surfaces(&ir.geometry.surfaces);
    let mut face_surfaces = BTreeSet::new();
    for xmt in graph
        .of_kind(NodeKind::Face)
        .filter_map(Node::face_fields)
        .filter_map(|face| face.surface.map(u32::from))
    {
        face_surfaces.insert(xmt);
    }
    let positions = first_surface_positions(&ir.geometry.surfaces, surfaces_by_xmt.values());
    let geometry_of = |id: &SurfaceId| {
        positions
            .get(id.as_str())
            .and_then(|&position| ir.geometry.surfaces.get(position))
            .map(|surface| &surface.geometry)
    };
    let mut candidates =
        BTreeMap::<OffsetParameterization, Vec<(&SurfaceId, &SurfaceGeometry)>>::new();
    for xmt in &face_surfaces {
        let candidate = surfaces_by_xmt.get(xmt).and_then(|id| {
            let geometry = geometry_of(id)?;
            Some((offset_parameterization(geometry)?, (id, geometry)))
        });
        if let Some((parameterization, candidate)) = candidate {
            candidates
                .entry(parameterization)
                .or_default()
                .push(candidate);
        }
    }

    let mut matches = BTreeMap::<u32, Vec<(&SurfaceId, f64)>>::new();
    let mut candidate_owners = BTreeMap::<&SurfaceId, Vec<u32>>::new();
    // A fit depends only on the support, candidate, distance, and tolerance;
    // cap the cache so a large offset roster cannot turn this optimization
    // into unbounded model-sized storage.
    let mut fit_cache = std::collections::HashMap::<
        (&SurfaceId, &SurfaceId, u64, u64),
        Option<f64>,
        cadmpeg_ir::index::FastBuildHasher,
    >::with_hasher(cadmpeg_ir::index::FastBuildHasher::default());
    let mut samples = OffsetSamples::default();
    for offset in offsets
        .iter()
        .filter(|offset| !face_surfaces.contains(&offset.xmt))
    {
        let Some(support_id) = surfaces_by_xmt.get(&offset.state.support()) else {
            continue;
        };
        let Some(support) = geometry_of(support_id) else {
            continue;
        };
        let Some(candidates) = offset_parameterization(support)
            .and_then(|parameterization| candidates.get(&parameterization))
        else {
            continue;
        };
        for (candidate_id, candidate) in candidates {
            if *candidate_id == support_id {
                continue;
            }
            let distance_bits = offset.state.distance().get().to_bits();
            let tolerance_bits = tolerance.get().to_bits();
            let key = (support_id, *candidate_id, distance_bits, tolerance_bits);
            let fit = if let Some(fit) = fit_cache.get(&key).copied() {
                fit
            } else {
                let shared_key = solves
                    .filter(|_| !geometry_budget.exhausted())
                    .and_then(|_| {
                        let mut shared_key = CompactInputKey::default();
                        shared_key.add([distance_bits, tolerance_bits].into_iter())?;
                        shared_key.surface_geometry(support)?;
                        shared_key.surface_geometry(candidate)?;
                        Some(shared_key)
                    });
                let shared_hit = solves
                    .zip(shared_key.as_ref())
                    .and_then(|(solves, k)| solves.offset_fit_get(k));
                let fit = if let Some(crate::xt::emitted::replay_solves::MemoHit(hit)) = shared_hit
                {
                    hit.map(f64::from_bits)
                } else {
                    let fit = certified_offset_cache_fit_with_budget(
                        (support_id, support),
                        (candidate_id, candidate),
                        offset.state.distance().get(),
                        NonNegativeLength::from(tolerance),
                        &mut samples,
                        geometry_budget,
                    )?;
                    if !geometry_budget.exhausted() {
                        if let (Some(solves), Some(k)) = (solves, shared_key) {
                            solves.offset_fit_insert(k, fit.map(f64::to_bits));
                        }
                    }
                    fit
                };
                if fit_cache.len() < MAX_OFFSET_FIT_CACHE_ENTRIES {
                    fit_cache.insert(key, fit);
                }
                fit
            };
            if let Some(fit) = fit {
                let group = matches.entry(offset.xmt).or_default();

                group.push((*candidate_id, fit));

                let owners = candidate_owners.entry(*candidate_id).or_default();

                owners.push(offset.xmt);
            }
        }
    }

    let mut result = BTreeMap::new();
    for (offset, candidates) in matches {
        let [(candidate, fit)] = candidates.as_slice() else {
            continue;
        };
        if candidate_owners.get(candidate).map(Vec::as_slice) == Some(&[offset][..]) {
            result.insert(offset, ((*candidate).clone(), *fit));
        }
    }
    Ok(result)
}

/// The parameterization that a support shares with its offset cache: the
/// periodic directions and the active domain bounds as bits.
type OffsetParameterization = ([bool; 2], [[u64; 2]; 2]);

/// The parameterization of a carrier that an offset fit can compare, or `None`
/// where the form, the active domain, or the weights admit no fit.
fn offset_parameterization(surface: &SurfaceGeometry) -> Option<OffsetParameterization> {
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) = surface else {
        return None;
    };
    let domain = nurbs_active_domain(surface)?;
    positive_weights(surface).then_some(([surface.u_periodic(), surface.v_periodic()], domain))
}

/// Certify the fit of a candidate that shares the support's
/// [`offset_parameterization`].
fn certified_offset_cache_fit_with_budget<'a>(
    (support_id, support): (&'a SurfaceId, &SurfaceGeometry),
    (candidate_id, candidate): (&'a SurfaceId, &SurfaceGeometry),
    distance: f64,
    tolerance: NonNegativeLength,
    samples: &mut OffsetSamples<'a>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
    (|| -> Option<Result<f64, cadmpeg_core::decode::ResourceLimit>> {
        let tolerance = tolerance.get();
        let (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(support)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(candidate)),
        ) = (support, candidate)
        else {
            return None;
        };
        if !distance.is_finite() {
            return None;
        }
        let same_basis = candidate.u_degree() == support.u_degree()
            && candidate.v_degree() == support.v_degree()
            && support.u_knots() == candidate.u_knots()
            && support.v_knots() == candidate.v_knots()
            && support.u_count() == candidate.u_count()
            && support.v_count() == candidate.v_count()
            && matching_weights(support, candidate);
        if same_basis {
            if let Some(normal) = translation_net_normal(support) {
                let translation = Vector3::new(
                    distance * normal.x,
                    distance * normal.y,
                    distance * normal.z,
                );
                let mut maximum_error = 0.0_f64;
                for u in 0..support.u_count() {
                    for v in 0..support.v_count() {
                        let support_point = support.pole(u, v)?;
                        let candidate_point = candidate.pole(u, v)?;
                        let expected = Point3::new(
                            support_point.x + translation.x,
                            support_point.y + translation.y,
                            support_point.z + translation.z,
                        );
                        let error = Point3::distance(expected, candidate_point.get());
                        if !error.is_finite() {
                            return None;
                        }
                        maximum_error = maximum_error.max(error);
                    }
                }
                return (maximum_error <= tolerance).then_some(Ok(maximum_error));
            }
        }
        if match offset_candidate_sample_error(
            (support_id, support),
            (candidate_id, candidate),
            distance,
            samples,
            geometry_budget,
        ) {
            Ok(error) => error,
            Err(limit) => return Some(Err(limit)),
        }
        .is_some_and(|error| error > tolerance)
        {
            return None;
        }
        match certified_curved_offset_cache_fit_with_budget(
            support,
            candidate,
            distance,
            tolerance,
            same_basis,
            geometry_budget,
        ) {
            Ok(fit) => fit.map(Ok),
            Err(limit) => Some(Err(limit)),
        }
    })()
    .transpose()
}

/// The midpoint of a support's active domain, with the support's point and
/// oriented normal there.
#[derive(Clone, Copy)]
struct SupportSample {
    u: f64,
    v: f64,
    point: Point3,
    normal: Vector3,
}

/// The samples that [`offset_candidate_sample_error`] reads, kept for one
/// offset roster. A support sample charges no work. A candidate point keeps
/// the work its evaluation charged; reusing it charges that work again, so
/// the budget is that of evaluating every pair.
#[derive(Default)]
pub(super) struct OffsetSamples<'a> {
    supports: BTreeMap<&'a SurfaceId, Option<SupportSample>>,
    candidates: BTreeMap<(&'a SurfaceId, [u64; 2]), CandidatePoint>,
}

/// A candidate's point at a support's midpoint parameters, with the work its
/// evaluation charged.
#[derive(Clone, Copy)]
struct CandidatePoint {
    point: Option<cadmpeg_ir::units::FinitePoint3>,
    work: usize,
}

impl<'a> OffsetSamples<'a> {
    fn support(
        &mut self,
        (id, support): (&'a SurfaceId, &NurbsSurface),
        geometry_budget: &GeometryWorkBudget<'_>,
    ) -> Result<Option<SupportSample>, cadmpeg_core::decode::ResourceLimit> {
        if let Some(sample) = self.supports.get(id) {
            return Ok(*sample);
        }
        let sample = support_sample(support, geometry_budget)?;
        self.supports.insert(id, sample);
        Ok(sample)
    }

    fn candidate_point(
        &mut self,
        (id, candidate): (&'a SurfaceId, &NurbsSurface),
        [u, v]: [f64; 2],
        geometry_budget: &GeometryWorkBudget<'_>,
    ) -> Result<Option<cadmpeg_ir::units::FinitePoint3>, cadmpeg_core::decode::ResourceLimit> {
        let key = (id, [u.to_bits(), v.to_bits()]);
        if let Some(&CandidatePoint { point, work }) = self.candidates.get(&key) {
            if !geometry_budget.exhausted()
                && geometry_budget.remaining() >= work
                && geometry_budget.charge_by(work)
            {
                return Ok(point);
            }
        }
        let before = geometry_budget.consumed();
        let point = finite_or_refusal(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                .within_work_slice(geometry_budget, |admission| {
                    cadmpeg_ir::eval::decode::nurbs_surface_point(admission, candidate, u, v)
                }),
        )?;
        if !geometry_budget.exhausted() {
            self.candidates.insert(
                key,
                CandidatePoint {
                    point,
                    work: geometry_budget.consumed() - before,
                },
            );
        }
        Ok(point)
    }
}

/// The midpoint sample of `support`, or `None` where its active domain is
/// empty or its normal there does not orient.
fn support_sample(
    support: &NurbsSurface,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<SupportSample>, cadmpeg_core::decode::ResourceLimit> {
    (|| -> Option<Result<SupportSample, cadmpeg_core::decode::ResourceLimit>> {
        let u_degree = usize::try_from(support.u_degree()).ok()?;
        let v_degree = usize::try_from(support.v_degree()).ok()?;
        let u_count = support.u_count();
        let v_count = support.v_count();
        let [u0, u1] = [
            *support.u_knots().get(u_degree)?,
            *support.u_knots().get(u_count)?,
        ];
        let [v0, v1] = [
            *support.v_knots().get(v_degree)?,
            *support.v_knots().get(v_count)?,
        ];
        if !u0.is_finite()
            || !u1.is_finite()
            || !v0.is_finite()
            || !v1.is_finite()
            || u0 >= u1
            || v0 >= v1
        {
            return None;
        }
        let u = u0 + (u1 - u0) * 0.5;
        let v = v0 + (v1 - v0) * 0.5;
        let partials =
            match finite_or_refusal(nurbs_surface_partials(geometry_budget.ctx, support, u, v)) {
                Ok(Some(partials)) => partials,
                Ok(None) => return None,
                Err(limit) => return Some(Err(limit)),
            };
        let normal = oriented_nurbs_normal(support, partials.du.cross(partials.dv.get()))?;
        Some(Ok(SupportSample {
            u,
            v,
            point: partials.point.get(),
            normal,
        }))
    })()
    .transpose()
}

/// Return one certified lower bound for a same-parameter offset candidate.
///
/// A whole-patch offset relation must satisfy this pointwise relation at every
/// parameter. A sample that already exceeds the requested tolerance therefore
/// cannot be admitted and can be rejected before its derivative nets and
/// subdivision queue are built.
fn offset_candidate_sample_error<'a>(
    support: (&'a SurfaceId, &NurbsSurface),
    candidate: (&'a SurfaceId, &NurbsSurface),
    distance: f64,
    samples: &mut OffsetSamples<'a>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
    let Some(SupportSample {
        u,
        v,
        point,
        normal,
    }) = samples.support(support, geometry_budget)?
    else {
        return Ok(None);
    };
    let Some(candidate_point) = samples.candidate_point(candidate, [u, v], geometry_budget)? else {
        return Ok(None);
    };
    let expected = Point3::new(
        point.x + distance * normal.x,
        point.y + distance * normal.y,
        point.z + distance * normal.z,
    );
    Ok(Some(Point3::distance(expected, candidate_point.get())))
}

fn nurbs_active_domain(surface: &NurbsSurface) -> Option<[[u64; 2]; 2]> {
    let u_degree = usize::try_from(surface.u_degree()).ok()?;
    let v_degree = usize::try_from(surface.v_degree()).ok()?;
    let u_count = surface.u_count();
    let v_count = surface.v_count();
    Some([
        [
            surface.u_knots().get(u_degree)?.to_bits(),
            surface.u_knots().get(u_count)?.to_bits(),
        ],
        [
            surface.v_knots().get(v_degree)?.to_bits(),
            surface.v_knots().get(v_count)?.to_bits(),
        ],
    ])
}

struct HomogeneousSurfaceNet {
    u_degree: usize,
    v_degree: usize,
    u_knots: Vec<f64>,
    v_knots: Vec<f64>,
    u_count: usize,
    v_count: usize,
    controls: Vec<[f64; 4]>,
}

impl HomogeneousSurfaceNet {
    fn from_homogeneous_surface(surface: &NurbsSurface) -> Option<Self> {
        Self::from_components(surface, |point, weight| {
            [point.x * weight, point.y * weight, point.z * weight, weight]
        })
    }

    fn from_homogeneous_residual(support: &NurbsSurface, candidate: &NurbsSurface) -> Option<Self> {
        let mut net = Self::from_components(support, |point, weight| {
            [point.x * weight, point.y * weight, point.z * weight, weight]
        })?;
        for (index, control) in net.controls.iter_mut().enumerate() {
            let u = index / net.v_count;
            let v = index % net.v_count;
            let (Some(support_point), Some(candidate_point)) =
                (support.pole(u, v), candidate.pole(u, v))
            else {
                return None;
            };
            control[0] = (candidate_point.x - support_point.x) * control[3];
            control[1] = (candidate_point.y - support_point.y) * control[3];
            control[2] = (candidate_point.z - support_point.z) * control[3];
        }
        net.controls
            .iter()
            .flatten()
            .all(|component| component.is_finite())
            .then_some(net)
    }

    fn from_components(
        surface: &NurbsSurface,
        components: impl Fn(Point3, f64) -> [f64; 4],
    ) -> Option<Self> {
        let u_degree = usize::try_from(surface.u_degree()).ok()?;
        let v_degree = usize::try_from(surface.v_degree()).ok()?;
        let u_count = surface.u_count();
        let v_count = surface.v_count();
        if !positive_weights(surface) {
            return None;
        }
        let mut controls = Vec::new();
        for u in 0..u_count {
            for v in 0..v_count {
                let point = surface.pole(u, v)?;
                controls.push(components(
                    point.get(),
                    surface
                        .weight(u, v)
                        .map_or(1.0, cadmpeg_ir::scalar::NonZeroReal::get),
                ));
            }
        }
        if controls
            .iter()
            .flatten()
            .any(|component| !component.is_finite())
        {
            return None;
        }
        Some(Self {
            u_degree,
            v_degree,
            u_knots: surface.u_knots().to_vec(),
            v_knots: surface.v_knots().to_vec(),
            u_count,
            v_count,
            controls,
        })
    }

    fn derivative(&self, u_axis: bool) -> Option<Self> {
        let (degree, count, knots) = if u_axis {
            (self.u_degree, self.u_count, &self.u_knots)
        } else {
            (self.v_degree, self.v_count, &self.v_knots)
        };
        if degree == 0 || count < 2 {
            return None;
        }
        let next_u_count = self.u_count - usize::from(u_axis);
        let next_v_count = self.v_count - usize::from(!u_axis);
        let mut controls = Vec::new();
        for u in 0..next_u_count {
            for v in 0..next_v_count {
                let index = |u, v| u * self.v_count + v;
                let (first, second, derivative_index) = if u_axis {
                    (
                        self.controls[index(u, v)],
                        self.controls[index(u + 1, v)],
                        u,
                    )
                } else {
                    (
                        self.controls[index(u, v)],
                        self.controls[index(u, v + 1)],
                        v,
                    )
                };
                let denominator =
                    knots[derivative_index + degree + 1] - knots[derivative_index + 1];
                if !denominator.is_finite() || denominator < 0.0 {
                    return None;
                }
                if denominator == 0.0 {
                    controls.push([0.0; 4]);
                    continue;
                }
                let factor = cadmpeg_core::convert::f64_from_index(degree)? / denominator;
                controls.push(std::array::from_fn(|axis| {
                    factor * (second[axis] - first[axis])
                }));
            }
        }
        let u_knots = if u_axis {
            &self.u_knots[1..self.u_knots.len() - 1]
        } else {
            &self.u_knots
        };
        let v_knots = if u_axis {
            &self.v_knots
        } else {
            &self.v_knots[1..self.v_knots.len() - 1]
        };
        Some(Self {
            u_degree: self.u_degree - usize::from(u_axis),
            v_degree: self.v_degree - usize::from(!u_axis),
            u_knots: u_knots.to_vec(),
            v_knots: v_knots.to_vec(),
            u_count: next_u_count,
            v_count: next_v_count,
            controls,
        })
    }

    fn active_control_bounds(
        &self,
        u: f64,
        v: f64,
        origin: [f64; 3],
    ) -> Option<HomogeneousControlBounds> {
        let u_controls = active_spline_controls(&self.u_knots, self.u_degree, self.u_count, u)?;
        let v_controls = active_spline_controls(&self.v_knots, self.v_degree, self.v_count, v)?;
        let mut bounds = HomogeneousControlBounds {
            minimum_weight: f64::INFINITY,
            maximum_position_norm: 0.0,
            maximum_weight_magnitude: 0.0,
        };
        for u in u_controls {
            for v in v_controls.clone() {
                let control = self.controls[u * self.v_count + v];
                let position_norm = control[..3]
                    .iter()
                    .zip(origin)
                    .map(|(coordinate, origin)| coordinate - origin * control[3])
                    .fold(0.0_f64, f64::hypot);
                if !position_norm.is_finite() || !control[3].is_finite() {
                    return None;
                }
                bounds.minimum_weight = bounds.minimum_weight.min(control[3]);
                bounds.maximum_position_norm = bounds.maximum_position_norm.max(position_norm);
                bounds.maximum_weight_magnitude =
                    bounds.maximum_weight_magnitude.max(control[3].abs());
            }
        }
        Some(bounds)
    }
}

#[derive(Clone, Copy)]
struct HomogeneousControlBounds {
    minimum_weight: f64,
    maximum_position_norm: f64,
    maximum_weight_magnitude: f64,
}

fn active_spline_controls(
    knots: &[f64],
    degree: usize,
    count: usize,
    parameter: f64,
) -> Option<std::ops::RangeInclusive<usize>> {
    let lower = *knots.get(degree)?;
    let upper = *knots.get(count)?;
    if !parameter.is_finite() || parameter < lower || parameter > upper || lower >= upper {
        return None;
    }
    let span = if parameter == upper {
        count.checked_sub(1)?
    } else {
        knots
            .partition_point(|knot| *knot <= parameter)
            .checked_sub(1)?
    };
    (span >= degree && span < count).then_some(span - degree..=span)
}

/// Certify a curved offset-cache fit within the geometry budget.
pub fn certified_curved_offset_cache_fit_with_budget(
    support: &NurbsSurface,
    candidate: &NurbsSurface,
    distance: f64,
    tolerance: f64,
    same_basis: bool,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
    (|| -> Option<Result<f64, cadmpeg_core::decode::ResourceLimit>> {
        let support_net = HomogeneousSurfaceNet::from_homogeneous_surface(support)?;
        let candidate_net = HomogeneousSurfaceNet::from_homogeneous_surface(candidate)?;
        let residual_net = if same_basis {
            Some(HomogeneousSurfaceNet::from_homogeneous_residual(
                support, candidate,
            )?)
        } else {
            None
        };
        let support_derivatives = RationalSurfaceDerivativeNets::from_net(&support_net)?;
        let candidate_derivatives = RationalSurfaceDerivativeNets::from_net(&candidate_net)?;
        let residual_derivatives = match residual_net.as_ref() {
            Some(net) => Some(RationalSurfaceDerivativeNets::from_net(net)?),
            None => None,
        };

        let mut u_breaks = support_net.u_knots[support_net.u_degree..=support_net.u_count].to_vec();
        let candidate_u_breaks =
            &candidate_net.u_knots[candidate_net.u_degree..=candidate_net.u_count];
        u_breaks.extend(candidate_u_breaks);
        u_breaks.sort_by(f64::total_cmp);
        u_breaks.dedup();
        let mut v_breaks = support_net.v_knots[support_net.v_degree..=support_net.v_count].to_vec();
        let candidate_v_breaks =
            &candidate_net.v_knots[candidate_net.v_degree..=candidate_net.v_count];
        v_breaks.extend(candidate_v_breaks);
        v_breaks.sort_by(f64::total_cmp);
        v_breaks.dedup();
        let mut rectangles = Vec::new();
        for u in u_breaks.windows(2).filter(|span| span[0] < span[1]) {
            for v in v_breaks.windows(2).filter(|span| span[0] < span[1]) {
                rectangles.push([u[0], u[1], v[0], v[1]]);
            }
        }
        if rectangles.is_empty() {
            return None;
        }
        let mut certified_bound = 0.0_f64;
        while let Some([u0, u1, v0, v1]) = rectangles.pop() {
            if !geometry_budget.charge() {
                return None;
            }
            let u = u0 + (u1 - u0) * 0.5;
            let v = v0 + (v1 - v0) * 0.5;
            let support_bounds = rational_surface_derivative_bounds_with_nets(
                &support_net,
                &support_derivatives,
                u,
                v,
            )?;
            let (residual_u_bound, residual_v_bound) =
                if let (Some(residual_net), Some(derivatives)) =
                    (&residual_net, &residual_derivatives)
                {
                    let bounds = rational_surface_derivative_bounds_with_nets(
                        residual_net,
                        derivatives,
                        u,
                        v,
                    )?;
                    (bounds.u, bounds.v)
                } else {
                    let candidate_bounds = rational_surface_derivative_bounds_with_nets(
                        &candidate_net,
                        &candidate_derivatives,
                        u,
                        v,
                    )?;
                    (
                        support_bounds.u + candidate_bounds.u,
                        support_bounds.v + candidate_bounds.v,
                    )
                };
            let normal_u_numerator =
                support_bounds.uu * support_bounds.v + support_bounds.u * support_bounds.uv;
            let normal_v_numerator =
                support_bounds.uv * support_bounds.v + support_bounds.u * support_bounds.vv;
            if !normal_u_numerator.is_finite() || !normal_v_numerator.is_finite() {
                return None;
            }
            let support_point = match finite_or_refusal(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                    .within_work_slice(geometry_budget, |admission| {
                        cadmpeg_ir::eval::decode::nurbs_surface_point(admission, support, u, v)
                    }),
            ) {
                Ok(Some(point)) => point,
                Ok(None) => return None,
                Err(limit) => return Some(Err(limit)),
            };
            let candidate_point = match finite_or_refusal(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                    .within_work_slice(geometry_budget, |admission| {
                        cadmpeg_ir::eval::decode::nurbs_surface_point(admission, candidate, u, v)
                    }),
            ) {
                Ok(Some(point)) => point,
                Ok(None) => return None,
                Err(limit) => return Some(Err(limit)),
            };
            let partials =
                match finite_or_refusal(nurbs_surface_partials(geometry_budget.ctx, support, u, v))
                {
                    Ok(Some(partials)) => partials,
                    Ok(None) => return None,
                    Err(limit) => return Some(Err(limit)),
                };
            let normal_vector = partials.du.cross(partials.dv.get());
            let normal_size = normal_vector.norm();
            let half_u = (u1 - u0) * 0.5;
            let half_v = (v1 - v0) * 0.5;
            let minimum_normal =
                normal_size - normal_u_numerator * half_u - normal_v_numerator * half_v;
            if !minimum_normal.is_finite() || minimum_normal <= 0.0 {
                let split_u = normal_u_numerator * (u1 - u0) >= normal_v_numerator * (v1 - v0);
                if !subdivide_offset_rectangle(&mut rectangles, [u0, u1, v0, v1], [u, v], split_u) {
                    return None;
                }
                continue;
            }
            let normal = oriented_nurbs_normal(support, normal_vector)?;
            let u_lipschitz =
                residual_u_bound + distance.abs() * normal_u_numerator / minimum_normal;
            let v_lipschitz =
                residual_v_bound + distance.abs() * normal_v_numerator / minimum_normal;
            let expected = Point3::new(
                support_point.x + distance * normal.x,
                support_point.y + distance * normal.y,
                support_point.z + distance * normal.z,
            );
            let midpoint_error = Point3::distance(expected, candidate_point.get());
            let bound = midpoint_error + u_lipschitz * half_u + v_lipschitz * half_v;
            if !bound.is_finite() {
                return None;
            }
            if bound <= tolerance {
                certified_bound = certified_bound.max(bound);
                continue;
            }
            let split_u = u_lipschitz * (u1 - u0) >= v_lipschitz * (v1 - v0);
            if !subdivide_offset_rectangle(&mut rectangles, [u0, u1, v0, v1], [u, v], split_u) {
                return None;
            }
        }
        Some(Ok(certified_bound))
    })()
    .transpose()
}

#[derive(Clone, Copy)]
struct RationalSurfaceDerivativeBounds {
    u: f64,
    v: f64,
    uu: f64,
    uv: f64,
    vv: f64,
}

struct RationalSurfaceDerivativeNets {
    u: HomogeneousSurfaceNet,
    v: HomogeneousSurfaceNet,
    uv: HomogeneousSurfaceNet,
    uu: Option<HomogeneousSurfaceNet>,
    vv: Option<HomogeneousSurfaceNet>,
}

impl RationalSurfaceDerivativeNets {
    fn from_net(net: &HomogeneousSurfaceNet) -> Option<Self> {
        let u = net.derivative(true)?;
        let v = net.derivative(false)?;
        let uv = u.derivative(false)?;
        let uu = if u.u_degree == 0 {
            None
        } else {
            u.derivative(true)
        };
        let vv = if v.v_degree == 0 {
            None
        } else {
            v.derivative(false)
        };
        if (u.u_degree != 0 && uu.is_none()) || (v.v_degree != 0 && vv.is_none()) {
            return None;
        }
        Some(Self { u, v, uv, uu, vv })
    }
}

fn rational_surface_derivative_bounds_with_nets(
    net: &HomogeneousSurfaceNet,
    derivatives: &RationalSurfaceDerivativeNets,
    u: f64,
    v: f64,
) -> Option<RationalSurfaceDerivativeBounds> {
    let u_controls = active_spline_controls(&net.u_knots, net.u_degree, net.u_count, u)?;
    let v_controls = active_spline_controls(&net.v_knots, net.v_degree, net.v_count, v)?;
    let reference = net.controls[*u_controls.start() * net.v_count + *v_controls.start()];
    let origin = (reference[3] > 0.0).then(|| {
        [
            reference[0] / reference[3],
            reference[1] / reference[3],
            reference[2] / reference[3],
        ]
    })?;
    if origin.iter().any(|coordinate| !coordinate.is_finite()) {
        return None;
    }
    let base_bounds = net.active_control_bounds(u, v, origin)?;
    let weight_floor = (base_bounds.minimum_weight > 0.0).then_some(base_bounds.minimum_weight)?;
    let a = base_bounds.maximum_position_norm;
    let u_bounds = derivatives.u.active_control_bounds(u, v, origin)?;
    let v_bounds = derivatives.v.active_control_bounds(u, v, origin)?;
    let au = u_bounds.maximum_position_norm;
    let av = v_bounds.maximum_position_norm;
    let wu = u_bounds.maximum_weight_magnitude;
    let wv = v_bounds.maximum_weight_magnitude;
    let (auu, wuu) = derivatives.uu.as_ref().map_or(Some((0.0, 0.0)), |net| {
        let bounds = net.active_control_bounds(u, v, origin)?;
        Some((
            bounds.maximum_position_norm,
            bounds.maximum_weight_magnitude,
        ))
    })?;
    let (avv, wvv) = derivatives.vv.as_ref().map_or(Some((0.0, 0.0)), |net| {
        let bounds = net.active_control_bounds(u, v, origin)?;
        Some((
            bounds.maximum_position_norm,
            bounds.maximum_weight_magnitude,
        ))
    })?;
    let uv_bounds = derivatives.uv.active_control_bounds(u, v, origin)?;
    let auv = uv_bounds.maximum_position_norm;
    let wuv = uv_bounds.maximum_weight_magnitude;
    // Divide homogeneous bounds before combining them. A common weight
    // multiplier then cancels without overflowing reciprocal powers.
    let [a, au, av, auu, auv, avv, wu, wv, wuu, wuv, wvv] =
        [a, au, av, auu, auv, avv, wu, wv, wuu, wuv, wvv].map(|bound| bound / weight_floor);
    let u = au + a * wu;
    let v = av + a * wv;
    let uu = auu + a * wuu + 2.0 * au * wu + 2.0 * a * wu * wu;
    let uv = auv + au * wv + av * wu + a * wuv + 2.0 * a * wu * wv;
    let vv = avv + a * wvv + 2.0 * av * wv + 2.0 * a * wv * wv;
    [u, v, uu, uv, vv]
        .iter()
        .all(|bound| bound.is_finite())
        .then_some(RationalSurfaceDerivativeBounds { u, v, uu, uv, vv })
}

/// Subdivide one parameter rectangle at a sample it spans.
pub fn subdivide_offset_rectangle(
    rectangles: &mut Vec<[f64; 4]>,
    [u0, u1, v0, v1]: [f64; 4],
    [u, v]: [f64; 2],
    split_u: bool,
) -> bool {
    let u_divisible = u != u0 && u != u1;
    let v_divisible = v != v0 && v != v1;
    if u_divisible && (split_u || !v_divisible) {
        rectangles.extend([[u0, u, v0, v1], [u, u1, v0, v1]]);
        true
    } else if v_divisible {
        rectangles.extend([[u0, u1, v0, v], [u0, u1, v, v1]]);
        true
    } else {
        false
    }
}

/// Return the unit normal of a translation-net NURBS surface.
pub fn translation_net_normal(surface: &NurbsSurface) -> Option<Vector3> {
    let u_count = surface.u_count();
    let v_count = surface.v_count();
    let u_degree = usize::try_from(surface.u_degree()).ok()?;
    let v_degree = usize::try_from(surface.v_degree()).ok()?;
    if u_degree == 0 || v_degree == 0 {
        return None;
    }
    let grid = surface.control_grid();
    let point = |u: usize, v: usize| grid[u][v];
    let difference = |end: Point3, start: Point3| {
        Vector3::new(end.x - start.x, end.y - start.y, end.z - start.z)
    };
    let u_direction = difference(point(1, 0).get(), point(0, 0).get());
    let v_direction = difference(point(0, 1).get(), point(0, 0).get());
    let normal = oriented_nurbs_normal(surface, u_direction.cross(v_direction))?;

    let positive_collinear = |increment: Vector3, direction: Vector3| {
        increment.is_finite()
            && increment.cross(direction) == Vector3::new(0.0, 0.0, 0.0)
            && increment.dot(direction) > 0.0
    };
    for u in 0..u_count - 1 {
        let denominator = surface.u_knots()[u + u_degree + 1] - surface.u_knots()[u + 1];
        if !denominator.is_finite()
            || denominator <= 0.0
            || !positive_collinear(
                difference(point(u + 1, 0).get(), point(u, 0).get()),
                u_direction,
            )
        {
            return None;
        }
    }
    for v in 0..v_count - 1 {
        let denominator = surface.v_knots()[v + v_degree + 1] - surface.v_knots()[v + 1];
        if !denominator.is_finite()
            || denominator <= 0.0
            || !positive_collinear(
                difference(point(0, v + 1).get(), point(0, v).get()),
                v_direction,
            )
        {
            return None;
        }
    }
    let origin = point(0, 0);
    for u in 0..u_count {
        for v in 0..v_count {
            let v_displacement = difference(point(0, v).get(), origin.get());
            if difference(point(u, v).get(), point(u, 0).get()) != v_displacement {
                return None;
            }
        }
    }
    Some(normal)
}

fn oriented_nurbs_normal(surface: &NurbsSurface, normal: Vector3) -> Option<Vector3> {
    let normal = FiniteVector3::new(normal).and_then(FiniteVector3::unit_nonzero)?;
    Some(if surface.normal_reversed() {
        Vector3::new(-normal.x, -normal.y, -normal.z)
    } else {
        normal
    })
}

fn positive_weights(surface: &NurbsSurface) -> bool {
    match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { .. } => true,
        NurbsPoleGrid::Rational { rows } => {
            !rows.is_empty()
                && rows
                    .iter()
                    .all(|row| !row.is_empty() && row.iter().all(|pole| pole.weight.get() > 0.0))
        }
    }
}

fn matching_weights(first: &NurbsSurface, second: &NurbsSurface) -> bool {
    match (first.pole_grid(), second.pole_grid()) {
        (NurbsPoleGrid::Polynomial { .. }, NurbsPoleGrid::Polynomial { .. }) => true,
        (NurbsPoleGrid::Rational { rows: first }, NurbsPoleGrid::Rational { rows: second }) => {
            first.iter().zip(second).all(|(first, second)| {
                first
                    .iter()
                    .zip(second)
                    .all(|(first, second)| first.weight == second.weight)
            })
        }
        _ => false,
    }
}

fn offset_support_control_hull_excludes_point(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    mut allowance: f64,
) -> bool {
    let mut current = surface;
    for _ in &index.ir().geometry.surfaces {
        if !allowance.is_finite() || allowance < 0.0 {
            return false;
        }
        let Some(carrier) = index.surfaces(current.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            return false;
        };
        match &carrier.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs))
                if positive_weights(nurbs) =>
            {
                let (minimum, maximum) = (0..nurbs.u_count())
                    .flat_map(|u| (0..nurbs.v_count()).filter_map(move |v| nurbs.pole(u, v)))
                    .fold(
                        (
                            Point3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
                            Point3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
                        ),
                        |(minimum, maximum), control| {
                            (
                                Point3::new(
                                    minimum.x.min(control.x),
                                    minimum.y.min(control.y),
                                    minimum.z.min(control.z),
                                ),
                                Point3::new(
                                    maximum.x.max(control.x),
                                    maximum.y.max(control.y),
                                    maximum.z.max(control.z),
                                ),
                            )
                        },
                    );
                return point.x < minimum.x - allowance
                    || point.x > maximum.x + allowance
                    || point.y < minimum.y - allowance
                    || point.y > maximum.y + allowance
                    || point.z < minimum.z - allowance
                    || point.z > maximum.z + allowance;
            }
            SurfaceGeometry::Procedural { construction, .. } => {
                let Some(procedural) = index
                    .procedural_surfaces(construction.as_str(), cadmpeg_ir::index::StandardIndex)
                else {
                    return false;
                };
                let ProceduralSurfaceDefinition::Offset(definition) = procedural.definition()
                else {
                    return false;
                };
                if definition.linear_support_extension() == Some(true) {
                    return false;
                }
                allowance += definition.distance().get().abs();
                current = definition.support();
            }
            SurfaceGeometry::Solved(_) => return false,
        }
    }
    false
}

pub(super) fn offset_surface_parameters_with_tolerance_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
    fit_tolerance: Option<f64>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    if geometry_budget.exhausted() {
        return Ok(None);
    }
    let Some(carrier) = index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    let SurfaceGeometry::Procedural { construction, .. } = &carrier.geometry else {
        return Ok(None);
    };
    let Some(procedural) =
        index.procedural_surfaces(construction.as_str(), cadmpeg_ir::index::StandardIndex)
    else {
        return Ok(None);
    };
    let ProceduralSurfaceDefinition::Offset(definition_payload) = procedural.definition() else {
        return Ok(None);
    };
    let support = definition_payload.support();
    let distance = definition_payload.distance().get();
    let linear_extension = definition_payload.linear_support_extension() == Some(true);
    let domain = surface_parameter_domain_with_index(index, support, geometry_budget.ctx)?;
    let derivative_domain = (!linear_extension).then_some(domain).flatten();
    // The target lies on the offset carrier, so its distance from the base
    // carrier may be the full offset distance even for an exact fit. Enlarge
    // only the base-surface seed search; the iterations and final caller-side
    // evaluation still certify the requested tolerance on the offset itself.
    let support_fit_tolerance = fit_tolerance.and_then(|tolerance| {
        let tolerance = tolerance + distance.abs();
        tolerance.is_finite().then_some(tolerance)
    });
    if fit_tolerance.is_some_and(|tolerance| !tolerance.is_finite() || tolerance < 0.0) {
        return Ok(None);
    }
    if !linear_extension
        && match fit_tolerance {
            Some(tolerance) => offset_support_control_hull_excludes_point(
                index,
                support,
                point,
                tolerance + distance.abs(),
            ),
            None => false,
        }
    {
        return Ok(None);
    }
    let mut starts = Vec::new();
    let add_start = |starts: &mut Vec<Point2>, candidate: Option<Point2>| {
        let Some(mut candidate) = candidate else {
            return;
        };
        if !candidate.is_finite() {
            return;
        }
        if !linear_extension {
            clamp_surface_parameters(&mut candidate, domain);
        }
        if !starts.contains(&candidate) {
            starts.push(candidate);
        }
    };
    add_start(&mut starts, seed);

    let mut best = None;
    let mut process_start =
        |mut parameters: Point2| -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
            for _ in 0..OFFSET_NEWTON_ITERATIONS {
                if !geometry_budget.charge() {
                    return Ok(None);
                }
                let Some((position, du, dv)) = model_surface_point_and_derivatives(
                    index,
                    surface,
                    parameters,
                    derivative_domain,
                    geometry_budget,
                )?
                else {
                    break;
                };
                let residual = Vector3::new(
                    position.x - point.x,
                    position.y - point.y,
                    position.z - point.z,
                );
                if fit_tolerance.is_some_and(|tolerance| residual.norm() <= tolerance) {
                    return Ok(Some(parameters));
                }
                let Some((step_u, step_v)) = FiniteVector3::new(du)
                    .zip(FiniteVector3::new(dv))
                    .and_then(|(du, dv)| least_squares_step(du, dv, residual))
                else {
                    break;
                };
                let (step_u, step_v) = (step_u.get(), step_v.get());
                parameters.u -= step_u;
                parameters.v -= step_v;
                if !linear_extension {
                    clamp_surface_parameters(&mut parameters, domain);
                }
                if step_u.abs()
                    <= EPS_OFFSET_REFINE_OFFSET_SURFACE_PARAMETERS_WITH_INDEX_E12
                        * (1.0 + parameters.u.abs())
                    && step_v.abs()
                        <= EPS_OFFSET_REFINE_OFFSET_SURFACE_PARAMETERS_WITH_INDEX_E12
                            * (1.0 + parameters.v.abs())
                {
                    break;
                }
            }
            let Some(position) = finite_or_refusal(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                    .within_work_slice(geometry_budget, |admission| {
                        model_surface_point_by_id(
                            admission,
                            index,
                            surface,
                            parameters.u,
                            parameters.v,
                        )
                    }),
            )?
            else {
                return Ok(None);
            };
            let residual = Point3::distance(position.get(), point);
            if !residual.is_finite() {
                return Ok(None);
            }
            if fit_tolerance.is_some_and(|tolerance| residual <= tolerance) {
                return Ok(Some(parameters));
            }
            let replace = best.is_none_or(|(_, best_residual)| residual < best_residual);
            if replace {
                best = Some((parameters, residual));
            }
            Ok(None)
        };
    for parameters in starts.drain(..) {
        if let Some(parameters) = process_start(parameters)? {
            return Ok(Some(parameters));
        }
    }
    // The target-space coarse seed evaluates the offset carrier directly. Try
    // its certified Newton refinement before the more expensive support-wide
    // inverse, while retaining the global route for a missed branch.
    if fit_tolerance.is_some() {
        let coarse = if let Some(domain) = domain {
            coarse_model_surface_parameters(index, surface, point, domain, geometry_budget)?
        } else {
            None
        };
        add_start(&mut starts, coarse);
        for parameters in starts.drain(..) {
            if let Some(parameters) = process_start(parameters)? {
                return Ok(Some(parameters));
            }
        }
    }
    add_start(
        &mut starts,
        initial_surface_parameters_with_index_and_budget(
            index,
            support,
            point,
            None,
            support_fit_tolerance,
            geometry_budget,
        )?,
    );
    if fit_tolerance.is_none() {
        let coarse = if let Some(domain) = domain {
            coarse_model_surface_parameters(index, surface, point, domain, geometry_budget)?
        } else {
            None
        };
        add_start(&mut starts, coarse);
    }
    for parameters in starts {
        if let Some(parameters) = process_start(parameters)? {
            return Ok(Some(parameters));
        }
    }
    Ok(fit_tolerance
        .is_none()
        .then(|| best.map(|(parameters, _)| parameters))
        .flatten())
}

/// Refine one caller-provided seed on an offset surface without starting a
/// global closest-point search.
///
/// A serialized intersection chart or a bounded carrier grid can provide a
/// local seed when the relation already proves which branch is required.  In
/// that case a global NURBS search is both unnecessary and unsafe for the
/// caller's work slice.  This helper therefore returns only a fit-certified
/// result and never falls back to global patch subdivision.
pub fn refine_offset_surface_parameters_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    seed: Point2,
    fit_tolerance: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    if !point.is_finite() || !fit_tolerance.is_finite() || fit_tolerance < 0.0 {
        return Ok(None);
    }
    let Some(carrier) = index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    let SurfaceGeometry::Procedural { construction, .. } = &carrier.geometry else {
        return Ok(None);
    };
    let Some(procedural) =
        index.procedural_surfaces(construction.as_str(), cadmpeg_ir::index::StandardIndex)
    else {
        return Ok(None);
    };
    let ProceduralSurfaceDefinition::Offset(definition_payload) = procedural.definition() else {
        return Ok(None);
    };
    let linear_extension = definition_payload.linear_support_extension() == Some(true);
    let domain = surface_parameter_domain_with_index(index, surface, geometry_budget.ctx)?;
    let derivative_domain = (!linear_extension).then_some(domain).flatten();
    let mut parameters = seed;
    if !parameters.is_finite() {
        return Ok(None);
    }
    if !linear_extension {
        clamp_surface_parameters(&mut parameters, domain);
    }

    let distance = |position: Point3| Point3::distance(position, point);
    for _ in 0..OFFSET_NEWTON_ITERATIONS {
        let Some((position, du, dv)) = model_surface_point_and_derivatives(
            index,
            surface,
            parameters,
            derivative_domain,
            geometry_budget,
        )?
        else {
            return Ok(None);
        };
        let current_distance = distance(position);
        let residual = Vector3::new(
            position.x - point.x,
            position.y - point.y,
            position.z - point.z,
        );
        let Some((step_u, step_v)) = FiniteVector3::new(du)
            .zip(FiniteVector3::new(dv))
            .and_then(|(du, dv)| least_squares_step(du, dv, residual))
        else {
            return Ok(None);
        };
        let (step_u, step_v) = (step_u.get(), step_v.get());
        let mut accepted = None;
        let mut scale = 1.0;
        for _ in 0..8 {
            if !geometry_budget.charge() {
                return Ok(None);
            }
            let mut candidate =
                Point2::new(parameters.u - scale * step_u, parameters.v - scale * step_v);
            if !linear_extension {
                clamp_surface_parameters(&mut candidate, domain);
            }
            // A non-finite candidate position is measured as a finite one is,
            // and its non-finite distance halves the step.
            let Some(candidate_position) =
                (match cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                    .within_work_slice(geometry_budget, |admission| {
                        model_surface_point_by_id(
                            admission,
                            index,
                            surface,
                            candidate.u,
                            candidate.v,
                        )
                    }) {
                    Ok(point) => Some(point.get()),
                    Err(failure) => failure.non_finite()?,
                })
            else {
                return Ok(None);
            };
            let candidate_distance = distance(candidate_position);
            if candidate_distance.is_finite() && candidate_distance <= current_distance {
                accepted = Some((candidate, candidate_distance));
                break;
            }
            scale *= 0.5;
        }
        let Some((candidate, _)) = accepted else {
            if current_distance <= fit_tolerance {
                break;
            }
            return Ok(None);
        };
        parameters = candidate;
        if scale * step_u.abs()
            <= EPS_OFFSET_OFFSET_SURFACE_PARAMETERS_WITH_TOLERANCE_WITH_INDEX_E12
                * (1.0 + parameters.u.abs())
            && scale * step_v.abs()
                <= EPS_OFFSET_OFFSET_SURFACE_PARAMETERS_WITH_TOLERANCE_WITH_INDEX_E12
                    * (1.0 + parameters.v.abs())
        {
            break;
        }
    }
    let Some(position) = finite_or_refusal(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
            .within_work_slice(geometry_budget, |admission| {
                model_surface_point_by_id(admission, index, surface, parameters.u, parameters.v)
            }),
    )?
    else {
        return Ok(None);
    };
    Ok((distance(position.get()) <= fit_tolerance).then_some(parameters))
}

pub(super) fn coarse_model_surface_parameters(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    domain: [[f64; 2]; 2],
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let [u_domain, v_domain] = domain;
    let [u_samples, v_samples] =
        coarse_surface_sample_counts(index, surface, 0, geometry_budget.ctx)?;
    let mut best = None;
    let mut best_distance = f64::INFINITY;
    for ui in 0..u_samples.get() {
        for vi in 0..v_samples.get() {
            let Some(u) = cadmpeg_ir::math::interpolate(
                u_domain[0],
                u_domain[1],
                {
                    let Some(value) = cadmpeg_core::convert::f64_from_index(ui) else {
                        return Ok(None);
                    };
                    value
                } / {
                    let Some(value) = cadmpeg_core::convert::f64_from_index(u_samples.intervals())
                    else {
                        return Ok(None);
                    };
                    value
                },
            ) else {
                return Ok(None);
            };
            let Some(v) = cadmpeg_ir::math::interpolate(
                v_domain[0],
                v_domain[1],
                {
                    let Some(value) = cadmpeg_core::convert::f64_from_index(vi) else {
                        return Ok(None);
                    };
                    value
                } / {
                    let Some(value) = cadmpeg_core::convert::f64_from_index(v_samples.intervals())
                    else {
                        return Ok(None);
                    };
                    value
                },
            ) else {
                return Ok(None);
            };
            let parameters = Point2::new(u.get(), v.get());
            let Some(candidate) = finite_or_refusal(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                    .within_work_slice(geometry_budget, |admission| {
                        model_surface_point_by_id(
                            admission,
                            index,
                            surface,
                            parameters.u,
                            parameters.v,
                        )
                    }),
            )?
            else {
                continue;
            };
            let distance = Point3::distance(candidate.get(), point);
            if distance < best_distance {
                best = Some(parameters);
                best_distance = distance;
            }
        }
    }
    Ok(best)
}

fn coarse_surface_sample_counts(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    depth: usize,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<[CoarseSampleCount; 2], cadmpeg_core::decode::ResourceLimit> {
    let _depth = ctx.enter_nested_limit("coarse surface sample depth")?;
    if depth >= 32 {
        return Ok([CoarseSampleCount::unknown(); 2]);
    }
    let Some(carrier) = index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok([CoarseSampleCount::unknown(); 2]);
    };
    Ok(match &carrier.geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => [
            CoarseSampleCount::for_control_points(nurbs.u_count()),
            CoarseSampleCount::for_control_points(nurbs.v_count()),
        ],
        SurfaceGeometry::Procedural { construction, .. } => {
            let Some(procedural) =
                index.procedural_surfaces(construction.as_str(), cadmpeg_ir::index::StandardIndex)
            else {
                return Ok([CoarseSampleCount::unknown(); 2]);
            };
            match procedural.definition() {
                ProceduralSurfaceDefinition::Offset(definition_payload) => {
                    coarse_surface_sample_counts(
                        index,
                        definition_payload.support(),
                        depth + 1,
                        ctx,
                    )?
                }
                _ => [CoarseSampleCount::unknown(); 2],
            }
        }
        SurfaceGeometry::Solved(_) => [CoarseSampleCount::unknown(); 2],
    })
}

fn initial_surface_parameters_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
    fit_tolerance: Option<f64>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let Some(carrier) = index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    match &carrier.geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => fit_tolerance.map_or_else(
            || {
                nurbs_surface_closest_parameter_with_budget(
                    geometry_budget.ctx,
                    nurbs,
                    point,
                    seed,
                    geometry_budget,
                )
                .map(|parameter| parameter.map(FinitePoint2::get))
            },
            |tolerance| {
                fit_nurbs_surface_parameter(
                    geometry_budget.ctx,
                    nurbs,
                    point,
                    seed,
                    tolerance,
                    geometry_budget,
                )
                .map(|parameter| parameter.map(FinitePoint2::get))
            },
        ),
        SurfaceGeometry::Procedural { construction, .. } => {
            let Some(procedural) =
                index.procedural_surfaces(construction.as_str(), cadmpeg_ir::index::StandardIndex)
            else {
                return Ok(None);
            };
            let ProceduralSurfaceDefinition::Offset(definition_payload) = procedural.definition()
            else {
                return Ok(None);
            };
            let support = definition_payload.support();
            let distance = definition_payload.distance().get();
            let support_fit_tolerance = fit_tolerance.and_then(|tolerance| {
                let tolerance = tolerance + distance.abs();
                tolerance.is_finite().then_some(tolerance)
            });
            initial_surface_parameters_with_index_and_budget(
                index,
                support,
                point,
                seed,
                support_fit_tolerance,
                geometry_budget,
            )
        }
        geometry @ SurfaceGeometry::Solved(_) => {
            Ok(analytic_surface_parameters(geometry, point).map(Point2::from))
        }
    }
}

pub(super) fn surface_parameter_domain_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<Option<[[f64; 2]; 2]>, cadmpeg_core::decode::ResourceLimit> {
    let _depth = ctx.enter_nested_limit("surface parameter domain depth")?;
    let Some(carrier) = index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    match &carrier.geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => Ok((|| {
            let u_degree = usize::try_from(nurbs.u_degree()).ok()?;
            let v_degree = usize::try_from(nurbs.v_degree()).ok()?;
            Some([
                [
                    *nurbs.u_knots().get(u_degree)?,
                    *nurbs.u_knots().get(nurbs.u_count())?,
                ],
                [
                    *nurbs.v_knots().get(v_degree)?,
                    *nurbs.v_knots().get(nurbs.v_count())?,
                ],
            ])
        })()),
        SurfaceGeometry::Procedural { construction, .. } => {
            let Some(procedural) =
                index.procedural_surfaces(construction.as_str(), cadmpeg_ir::index::StandardIndex)
            else {
                return Ok(None);
            };
            let ProceduralSurfaceDefinition::Offset(definition_payload) = procedural.definition()
            else {
                return Ok(None);
            };
            surface_parameter_domain_with_index(index, definition_payload.support(), ctx)
        }
        SurfaceGeometry::Solved(_) => Ok(None),
    }
}

fn clamp_surface_parameters(parameters: &mut Point2, domain: Option<[[f64; 2]; 2]>) {
    if let Some([u_domain, v_domain]) = domain {
        parameters.u = parameters.u.clamp(u_domain[0], u_domain[1]);
        parameters.v = parameters.v.clamp(v_domain[0], v_domain[1]);
    }
}

pub(super) fn parameter_derivative_step(parameter: f64, domain: Option<[f64; 2]>) -> f64 {
    domain.map_or_else(
        || EPS_OFFSET_PARAMETER_DERIVATIVE_STEP_E6 * (1.0 + parameter.abs()),
        |domain| {
            let width = (domain[1] - domain[0]).abs();
            if width.is_finite() {
                EPS_OFFSET_PARAMETER_DERIVATIVE_STEP_E6 * width.max(1.0)
            } else {
                (EPS_OFFSET_PARAMETER_DERIVATIVE_STEP_E6
                    * (domain[1] * 0.5 - domain[0] * 0.5).abs())
                    * 2.0
            }
        },
    )
}

// Keep the parameter-space and finite-difference policy explicit while passing
// the caller-owned budget through every surface evaluation.

struct SurfaceDerivative {
    parameters: Point2,
    step: f64,
    along_u: bool,
    domain: Option<[[f64; 2]; 2]>,
    periods: [Option<f64>; 2],
}

/// The point and first partials of a surface that evaluates them, or `None`
/// where a caller differences points instead.
fn model_surface_partials(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    parameters: Point2,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<(Point3, Vector3, Vector3)>, cadmpeg_core::decode::ResourceLimit> {
    Ok(finite_or_refusal(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
            .within_work_slice(geometry_budget, |admission| {
                model_surface_partials_by_id(admission, index, surface, parameters.u, parameters.v)
            }),
    )?
    .map(|partials| {
        let partials = partials.into_raw();
        (partials.point, partials.du, partials.dv)
    }))
}

fn model_surface_difference(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    surface_derivative: &SurfaceDerivative,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Vector3>, cadmpeg_core::decode::ResourceLimit> {
    let &SurfaceDerivative {
        parameters,
        step,
        along_u,
        domain,
        periods,
    } = surface_derivative;

    let mut before = parameters;
    let mut after = parameters;
    if along_u {
        before.u -= step;
        after.u += step;
    } else {
        before.v -= step;
        after.v += step;
    }
    clamp_surface_parameters_with_periods(&mut before, domain, periods);
    clamp_surface_parameters_with_periods(&mut after, domain, periods);
    let width = if along_u {
        after.u - before.u
    } else {
        after.v - before.v
    };
    if !width.is_finite() || width == 0.0 {
        return Ok(None);
    }
    let Some(first) = finite_or_refusal(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
            .within_work_slice(geometry_budget, |admission| {
                model_surface_point_by_id(admission, index, surface, before.u, before.v)
            }),
    )?
    else {
        return Ok(None);
    };
    let Some(second) = finite_or_refusal(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
            .within_work_slice(geometry_budget, |admission| {
                model_surface_point_by_id(admission, index, surface, after.u, after.v)
            }),
    )?
    else {
        return Ok(None);
    };
    Ok(Some(Vector3::new(
        (second.x - first.x) / width,
        (second.y - first.y) / width,
        (second.z - first.z) / width,
    )))
}

fn model_surface_point_and_derivatives(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    parameters: Point2,
    domain: Option<[[f64; 2]; 2]>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<(Point3, Vector3, Vector3)>, cadmpeg_core::decode::ResourceLimit> {
    let before = geometry_budget.consumed();
    if let Some(partials) = model_surface_partials(index, surface, parameters, geometry_budget)? {
        return Ok(Some(partials));
    }
    let partials_work = geometry_budget.consumed() - before;
    let Some(position) = finite_or_refusal(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
            .within_work_slice(geometry_budget, |admission| {
                model_surface_point_by_id(admission, index, surface, parameters.u, parameters.v)
            }),
    )?
    else {
        return Ok(None);
    };
    // Each differenced direction charges the partials read it depends on.
    if !(geometry_budget.charge_by(partials_work) && geometry_budget.charge_by(partials_work)) {
        return Ok(None);
    }
    let u_step = parameter_derivative_step(parameters.u, domain.map(|domain| domain[0]));
    let v_step = parameter_derivative_step(parameters.v, domain.map(|domain| domain[1]));
    let Some(du) = model_surface_difference(
        index,
        surface,
        &SurfaceDerivative {
            parameters,
            step: u_step,
            along_u: true,
            domain,
            periods: [None, None],
        },
        geometry_budget,
    )?
    else {
        return Ok(None);
    };
    let Some(dv) = model_surface_difference(
        index,
        surface,
        &SurfaceDerivative {
            parameters,
            step: v_step,
            along_u: false,
            domain,
            periods: [None, None],
        },
        geometry_budget,
    )?
    else {
        return Ok(None);
    };
    Ok(Some((position.get(), du, dv)))
}

/// Continue one chart-selected surface-intersection branch in both support
/// parameter spaces. The chart seeds and orders the branch; corrected points
/// satisfy the two support surfaces rather than interpolating chart samples.
pub(super) fn continue_surface_intersection_parameters_with_index_and_seeds_and_budget_and_grid_cache(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surfaces: [&SurfaceId; 2],
    chart: &[Point3],
    fit_tolerance: f64,
    seeds: [Option<Point2>; 2],
    geometry_budget: &GeometryWorkBudget<'_>,
    blend_parameter_grids: &mut super::support_uv::LaneGrids<'_>,
) -> Result<Option<[Vec<Point2>; 2]>, cadmpeg_core::decode::ResourceLimit> {
    if chart.len() < 2
        || surfaces[0] == surfaces[1]
        || !fit_tolerance.is_finite()
        || fit_tolerance <= 0.0
    {
        return Ok(None);
    }
    let mut fit_parameters = |side: usize,
                              point: Point3,
                              seed: Option<Point2>|
     -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
        let surface = surfaces[side];
        let Some(carrier) = index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            return Ok(None);
        };
        let geometry = &carrier.geometry;
        match geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                fit_nurbs_surface_parameter(
                    geometry_budget.ctx,
                    nurbs,
                    point,
                    seed,
                    fit_tolerance,
                    geometry_budget,
                )
                .map(|parameter| parameter.map(FinitePoint2::get))
            }
            SurfaceGeometry::Procedural { .. } => {
                let revolution =
                    super::revolution::axis_revolution_surface_parameters_with_index_and_budget(
                        index,
                        surface,
                        point,
                        seed,
                        fit_tolerance,
                        geometry_budget,
                    )?;
                if revolution.is_some() {
                    return Ok(revolution);
                }
                let sweep = super::sweep::linear_sweep_surface_parameters_with_index_and_budget(
                    index,
                    surface,
                    point,
                    seed,
                    fit_tolerance,
                    geometry_budget,
                )?;
                if sweep.is_some() {
                    return Ok(sweep);
                }
                let offset = offset_surface_parameters_with_tolerance_with_index_and_budget(
                    index,
                    surface,
                    point,
                    seed,
                    Some(fit_tolerance),
                    geometry_budget,
                )?;
                if offset.is_some() {
                    return Ok(offset);
                }
                if !blend_parameter_grids.contains(surface) {
                    let grid = blend_surface_parameter_grid_with_index_and_budget(
                        index,
                        surface,
                        0,
                        geometry_budget,
                    )?;

                    blend_parameter_grids.insert(surface.clone(), grid);
                }
                let grid = blend_parameter_grids
                    .get(surface)
                    .map_or(BlendParameterGrid::Disabled, BlendParameterGrid::Provided);
                blend_surface_parameters_for_fit_with_grid_and_budget(
                    index,
                    surface,
                    point,
                    seed,
                    fit_tolerance,
                    grid,
                    geometry_budget,
                )
            }
            geometry @ SurfaceGeometry::Solved(_) => {
                Ok(analytic_surface_parameters(geometry, point).map(Point2::from))
            }
        }
    };
    let (Some(first0), Some(first1)) = (
        fit_parameters(0, chart[0], seeds[0])?,
        fit_parameters(1, chart[0], seeds[1])?,
    ) else {
        return Ok(None);
    };
    let first = [first0, first1];
    let space = IntersectionParameterSpace {
        domains: [
            surface_parameter_domain_with_index(index, surfaces[0], geometry_budget.ctx)?,
            surface_parameter_domain_with_index(index, surfaces[1], geometry_budget.ctx)?,
        ],
        periods: [
            surface_parameter_periods_with_index(index, surfaces[0]),
            surface_parameter_periods_with_index(index, surfaces[1]),
        ],
    };
    let seed = [first[0].u, first[0].v, first[1].u, first[1].v];
    let first_chord = Vector3::new(
        chart[1].x - chart[0].x,
        chart[1].y - chart[0].y,
        chart[1].z - chart[0].z,
    );
    let Some(seed_tangent) =
        intersection_parameter_jacobian(index, surfaces, seed, space, geometry_budget)?
            .and_then(|jacobian| intersection_parameter_tangent(jacobian, first_chord))
    else {
        return Ok(None);
    };
    let Some(mut current) = correct_intersection_parameters(
        index,
        &IntersectionCorrection {
            surfaces,
            predictor: seed,
            tangent: seed_tangent,
            space,
            fit_tolerance,
            scale: 1.0,
        },
        geometry_budget,
    )?
    else {
        return Ok(None);
    };
    let Some(first_point) = finite_or_refusal(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
            .within_work_slice(geometry_budget, |admission| {
                model_surface_point_by_id(admission, index, surfaces[0], current[0], current[1])
            }),
    )?
    else {
        return Ok(None);
    };
    if Point3::distance(first_point.get(), chart[0]) > fit_tolerance {
        return Ok(None);
    }
    let mut lanes = [Vec::new(), Vec::new()];
    lanes[0].push(Point2::new(current[0], current[1]));
    lanes[1].push(Point2::new(current[2], current[3]));

    for chart_pair in chart.windows(2) {
        let before = geometry_budget.consumed();
        let Some(jacobian) =
            intersection_parameter_jacobian(index, surfaces, current, space, geometry_budget)?
        else {
            return Ok(None);
        };
        let chord = Vector3::new(
            chart_pair[1].x - chart_pair[0].x,
            chart_pair[1].y - chart_pair[0].y,
            chart_pair[1].z - chart_pair[0].z,
        );
        // The spatial tangent and the parameter tangent each charge the
        // Jacobian that they share.
        if !geometry_budget.charge_by(geometry_budget.consumed() - before) {
            return Ok(None);
        }
        let Some(tangent) = intersection_parameter_tangent(jacobian, chord) else {
            return Ok(None);
        };
        let spatial_tangent = Vector3::new(
            jacobian[0][0] * tangent[0] + jacobian[0][1] * tangent[1],
            jacobian[1][0] * tangent[0] + jacobian[1][1] * tangent[1],
            jacobian[2][0] * tangent[0] + jacobian[2][1] * tangent[1],
        );
        let (Some(target0), Some(target1)) = (
            fit_parameters(0, chart_pair[1], Some(Point2::new(current[0], current[1])))?,
            fit_parameters(1, chart_pair[1], Some(Point2::new(current[2], current[3])))?,
        ) else {
            return Ok(None);
        };
        let target = [target0, target1];
        let mut predictor = [target[0].u, target[0].v, target[1].u, target[1].v];
        for (side, surface_periods) in space.periods.into_iter().enumerate() {
            for (coordinate, period) in surface_periods.into_iter().enumerate() {
                let index = side * 2 + coordinate;
                if let Some(period) = period {
                    predictor[index] =
                        lift_periodic_parameter(predictor[index], current[index], period);
                }
            }
        }
        let scale = (0..4)
            .map(|index| (predictor[index] - current[index]) * tangent[index])
            .sum::<f64>();
        if !scale.is_finite() || scale == 0.0 || spatial_tangent.dot(chord) * scale <= 0.0 {
            return Ok(None);
        }
        let Some(corrected) = correct_intersection_parameters(
            index,
            &IntersectionCorrection {
                surfaces,
                predictor,
                tangent,
                space,
                fit_tolerance,
                scale,
            },
            geometry_budget,
        )?
        else {
            return Ok(None);
        };
        let Some(point) = finite_or_refusal(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                .within_work_slice(geometry_budget, |admission| {
                    model_surface_point_by_id(
                        admission,
                        index,
                        surfaces[0],
                        corrected[0],
                        corrected[1],
                    )
                }),
        )?
        else {
            return Ok(None);
        };
        if Point3::distance(point.get(), chart_pair[1]) > fit_tolerance {
            return Ok(None);
        }
        current = corrected;
        lanes[0].push(Point2::new(current[0], current[1]));
        lanes[1].push(Point2::new(current[2], current[3]));
    }
    Ok(Some(lanes))
}

pub(crate) fn lift_periodic_parameter(value: f64, reference: f64, period: f64) -> f64 {
    let direct = value + ((reference - value) / period).round() * period;
    if direct.is_finite()
        || !value.is_finite()
        || !reference.is_finite()
        || !period.is_finite()
        || period <= 0.0
    {
        return direct;
    }
    let mut delta = value.rem_euclid(period) - reference.rem_euclid(period);
    let half = period * 0.5;
    if delta > half || (delta == half && reference < value) {
        delta -= period;
    } else if delta < -half || (delta == -half && reference > value) {
        delta += period;
    }
    let lifted = reference + delta;
    if lifted.is_finite() {
        lifted
    } else {
        (reference - period.copysign(delta)) + delta
    }
}

/// Lift each periodic parameter of a support lane by integral periods to the
/// representative nearest the preceding lane sample.
pub(super) fn unwrap_periodic_lane(periods: [Option<f64>; 2], uv: &mut [Point2]) {
    for index in 1..uv.len() {
        let previous = uv[index - 1];
        if let Some(period) = periods[0] {
            uv[index].u = lift_periodic_parameter(uv[index].u, previous.u, period);
        }
        if let Some(period) = periods[1] {
            uv[index].v = lift_periodic_parameter(uv[index].v, previous.v, period);
        }
    }
}

/// Return the parameter periods of one surface carrier.
pub(crate) fn surface_parameter_periods_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
) -> [std::option::Option<f64>; 2] {
    let mut current = surface;
    for _ in &index.ir().geometry.surfaces {
        let Some(carrier) = index.surfaces(current.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            return [None, None];
        };
        match period_step(&carrier.geometry, |construction| {
            index
                .procedural_surfaces(construction.as_str(), cadmpeg_ir::index::StandardIndex)
                .map(cadmpeg_ir::geometry::ProceduralSurface::definition)
        }) {
            PeriodStep::Periods(periods) => return periods,
            PeriodStep::Support(support) => current = support,
        }
    }
    [None, None]
}

/// One link of a parameter-period lookup: the periods of a surface that
/// states its own parameterization, or the support whose parameterization an
/// offset inherits.
enum PeriodStep<'a> {
    Periods([Option<f64>; 2]),
    Support(&'a SurfaceId),
}

fn period_step<'a>(
    geometry: &SurfaceGeometry,
    definition: impl FnOnce(
        &cadmpeg_ir::ids::ProceduralSurfaceId,
    ) -> Option<&'a ProceduralSurfaceDefinition>,
) -> PeriodStep<'a> {
    match geometry {
        SurfaceGeometry::Solved(solved) => PeriodStep::Periods(solved_surface_periods(solved)),
        SurfaceGeometry::Procedural {
            construction,
            cache,
        } => match definition(construction) {
            Some(ProceduralSurfaceDefinition::Offset(definition)) => {
                PeriodStep::Support(definition.support())
            }
            Some(ProceduralSurfaceDefinition::AxisRevolution(_)) => {
                PeriodStep::Periods([Some(std::f64::consts::TAU), None])
            }
            _ => PeriodStep::Periods(cache.as_ref().map_or([None, None], solved_surface_periods)),
        },
    }
}

pub(crate) fn solved_surface_periods(geometry: &SolvedSurfaceGeometry) -> [Option<f64>; 2] {
    let turn = Some(std::f64::consts::TAU);
    match geometry {
        SolvedSurfaceGeometry::Cylinder(_)
        | SolvedSurfaceGeometry::Cone(_)
        | SolvedSurfaceGeometry::Sphere(_) => [turn, None],
        SolvedSurfaceGeometry::Torus(_) => [turn, turn],
        SolvedSurfaceGeometry::Nurbs(nurbs) => nurbs_surface_periods(nurbs),
        SolvedSurfaceGeometry::Transformed(placed) => solved_surface_periods(placed.basis()),
        _ => [None, None],
    }
}

pub(crate) fn nurbs_surface_periods(
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
) -> [Option<f64>; 2] {
    let period = |periodic: bool, knots: &[f64], degree: u32, count: usize| {
        periodic.then(|| {
            let degree = usize::try_from(degree).ok()?;
            let period = knots.get(count)? - knots.get(degree)?;
            (period.is_finite() && period > 0.0).then_some(period)
        })?
    };
    [
        period(
            nurbs.u_periodic(),
            nurbs.u_knots(),
            nurbs.u_degree(),
            nurbs.u_count(),
        ),
        period(
            nurbs.v_periodic(),
            nurbs.v_knots(),
            nurbs.v_degree(),
            nurbs.v_count(),
        ),
    ]
}

// Newton correction carries its chart, scale, and shared work slice together
// so no nested solve can silently create an independent budget.

struct IntersectionCorrection<'inputs> {
    surfaces: [&'inputs SurfaceId; 2],
    predictor: [f64; 4],
    tangent: [f64; 4],
    space: IntersectionParameterSpace,
    fit_tolerance: f64,
    scale: f64,
}

fn correct_intersection_parameters(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    intersection_correction: &IntersectionCorrection<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<[f64; 4]>, cadmpeg_core::decode::ResourceLimit> {
    let &IntersectionCorrection {
        surfaces,
        predictor,
        tangent,
        space,
        fit_tolerance,
        scale,
    } = intersection_correction;

    let mut corrected = predictor;
    clamp_intersection_parameters(&mut corrected, space);
    for _ in 0..32 {
        let Some(first) = finite_or_refusal(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                .within_work_slice(geometry_budget, |admission| {
                    model_surface_point_by_id(
                        admission,
                        index,
                        surfaces[0],
                        corrected[0],
                        corrected[1],
                    )
                }),
        )?
        else {
            return Ok(None);
        };
        let Some(second) = finite_or_refusal(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                .within_work_slice(geometry_budget, |admission| {
                    model_surface_point_by_id(
                        admission,
                        index,
                        surfaces[1],
                        corrected[2],
                        corrected[3],
                    )
                }),
        )?
        else {
            return Ok(None);
        };
        let residual = [
            first.x - second.x,
            first.y - second.y,
            first.z - second.z,
            (0..4)
                .map(|index| (corrected[index] - predictor[index]) * tangent[index])
                .sum(),
        ];
        let equality_error = residual[..3].iter().copied().fold(0.0_f64, f64::hypot);
        if equality_error <= fit_tolerance * EPS_OFFSET_CORRECT_INTERSECTION_PARAMETERS_E6
            && residual[3].abs()
                <= EPS_OFFSET_CORRECT_INTERSECTION_PARAMETERS_E11 * (1.0 + scale.abs())
        {
            return Ok(Some(corrected));
        }
        let Some(jacobian) =
            intersection_parameter_jacobian(index, surfaces, corrected, space, geometry_budget)?
        else {
            return Ok(None);
        };
        let matrix = [jacobian[0], jacobian[1], jacobian[2], tangent];
        let rhs = residual.map(|value| -value);
        let Some(step) =
            solve_4x4(matrix, rhs).or_else(|| solve_damped_least_squares_4x4(matrix, rhs))
        else {
            return Ok(None);
        };
        for index in 0..4 {
            corrected[index] += step[index];
        }
        clamp_intersection_parameters(&mut corrected, space);
    }
    Ok(None)
}

#[derive(Clone, Copy)]
struct IntersectionParameterSpace {
    domains: [Option<[[f64; 2]; 2]>; 2],
    periods: [[Option<f64>; 2]; 2],
}

fn intersection_parameter_tangent(jacobian: [[f64; 4]; 3], chord: Vector3) -> Option<[f64; 4]> {
    if let Some(tangent) = null_vector_3x4(jacobian) {
        return Some(tangent);
    }
    let chord = FiniteVector3::new(chord).and_then(FiniteVector3::unit_nonzero)?;
    let derivatives = [
        [
            Vector3::new(jacobian[0][0], jacobian[1][0], jacobian[2][0]),
            Vector3::new(jacobian[0][1], jacobian[1][1], jacobian[2][1]),
        ],
        [
            Vector3::new(-jacobian[0][2], -jacobian[1][2], -jacobian[2][2]),
            Vector3::new(-jacobian[0][3], -jacobian[1][3], -jacobian[2][3]),
        ],
    ];
    let mut tangent = [0.0; 4];
    for side in 0..2 {
        let (u, v) = least_squares_step(
            FiniteVector3::new(derivatives[side][0])?,
            FiniteVector3::new(derivatives[side][1])?,
            chord,
        )?;
        let (u, v) = (u.get(), v.get());
        let mapped = FiniteVector3::new(Vector3::new(
            derivatives[side][0].x * u + derivatives[side][1].x * v,
            derivatives[side][0].y * u + derivatives[side][1].y * v,
            derivatives[side][0].z * u + derivatives[side][1].z * v,
        ))
        .and_then(FiniteVector3::unit_nonzero)?;
        if mapped.dot(chord) < 1.0 - EPS_OFFSET_INTERSECTION_PARAMETER_TANGENT_E8 {
            return None;
        }
        tangent[side * 2] = u;
        tangent[side * 2 + 1] = v;
    }
    let scale = tangent
        .iter()
        .fold(0.0_f64, |scale, value| scale.max(value.abs()));
    if !scale.is_finite() || scale == 0.0 {
        return None;
    }
    let tangent = tangent.map(|value| value / scale);
    let norm = tangent
        .iter()
        .fold(0.0_f64, |norm, value| norm.hypot(*value));
    Some(tangent.map(|value| value / norm))
}

fn intersection_parameter_jacobian(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surfaces: [&SurfaceId; 2],
    parameters: [f64; 4],
    space: IntersectionParameterSpace,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<[[f64; 4]; 3]>, cadmpeg_core::decode::ResourceLimit> {
    let pairs = [
        Point2::new(parameters[0], parameters[1]),
        Point2::new(parameters[2], parameters[3]),
    ];
    let mut derivatives = [[Vector3::new(0.0, 0.0, 0.0); 2]; 2];
    for side in 0..2 {
        let before = geometry_budget.consumed();
        let partials = model_surface_partials(index, surfaces[side], pairs[side], geometry_budget)?;
        // Each of the two directions charges the partials read they share.
        if !geometry_budget.charge_by(geometry_budget.consumed() - before) {
            return Ok(None);
        }
        if let Some((_, du, dv)) = partials {
            derivatives[side] = [du, dv];
            continue;
        }
        let u_step =
            parameter_derivative_step(pairs[side].u, space.domains[side].map(|value| value[0]));
        let v_step =
            parameter_derivative_step(pairs[side].v, space.domains[side].map(|value| value[1]));
        let Some(du) = model_surface_difference(
            index,
            surfaces[side],
            &SurfaceDerivative {
                parameters: pairs[side],
                step: u_step,
                along_u: true,
                domain: space.domains[side],
                periods: space.periods[side],
            },
            geometry_budget,
        )?
        else {
            return Ok(None);
        };
        let Some(dv) = model_surface_difference(
            index,
            surfaces[side],
            &SurfaceDerivative {
                parameters: pairs[side],
                step: v_step,
                along_u: false,
                domain: space.domains[side],
                periods: space.periods[side],
            },
            geometry_budget,
        )?
        else {
            return Ok(None);
        };
        derivatives[side] = [du, dv];
    }
    let [first, second] = derivatives;
    Ok(Some([
        [first[0].x, first[1].x, -second[0].x, -second[1].x],
        [first[0].y, first[1].y, -second[0].y, -second[1].y],
        [first[0].z, first[1].z, -second[0].z, -second[1].z],
    ]))
}

fn clamp_intersection_parameters(parameters: &mut [f64; 4], space: IntersectionParameterSpace) {
    for side in 0..2 {
        let mut pair = Point2::new(parameters[side * 2], parameters[side * 2 + 1]);
        clamp_surface_parameters_with_periods(&mut pair, space.domains[side], space.periods[side]);
        parameters[side * 2] = pair.u;
        parameters[side * 2 + 1] = pair.v;
    }
}

fn clamp_surface_parameters_with_periods(
    parameters: &mut Point2,
    domain: Option<[[f64; 2]; 2]>,
    periods: [Option<f64>; 2],
) {
    if let Some([u_domain, v_domain]) = domain {
        if periods[0].is_none() {
            parameters.u = parameters.u.clamp(u_domain[0], u_domain[1]);
        }
        if periods[1].is_none() {
            parameters.v = parameters.v.clamp(v_domain[0], v_domain[1]);
        }
    }
}

fn determinant_3x3(matrix: [[f64; 3]; 3]) -> f64 {
    matrix[0][0] * (matrix[1][1] * matrix[2][2] - matrix[1][2] * matrix[2][1])
        - matrix[0][1] * (matrix[1][0] * matrix[2][2] - matrix[1][2] * matrix[2][0])
        + matrix[0][2] * (matrix[1][0] * matrix[2][1] - matrix[1][1] * matrix[2][0])
}

fn null_vector_3x4(mut matrix: [[f64; 4]; 3]) -> Option<[f64; 4]> {
    for row in &mut matrix {
        if row.iter().any(|value| !value.is_finite()) {
            return None;
        }
        let scale = row
            .iter()
            .fold(0.0_f64, |scale, value| scale.max(value.abs()));
        if scale == 0.0 {
            return None;
        }
        for value in row {
            *value /= scale;
        }
    }
    let mut vector = [0.0; 4];
    for (omitted, component) in vector.iter_mut().enumerate() {
        let minor = std::array::from_fn(|row| {
            let mut column = 0;
            std::array::from_fn(|_| {
                while column == omitted {
                    column += 1;
                }
                let value = matrix[row][column];
                column += 1;
                value
            })
        });
        *component = if omitted % 2 == 0 { 1.0 } else { -1.0 } * determinant_3x3(minor);
    }
    let norm = vector
        .iter()
        .fold(0.0_f64, |norm, value| norm.hypot(*value));
    (norm.is_finite() && norm > 1.0e-14).then(|| vector.map(|value| value / norm))
}

fn solve_4x4(mut matrix: [[f64; 4]; 4], mut rhs: [f64; 4]) -> Option<[f64; 4]> {
    for pivot in 0..4 {
        let row = (pivot..4).max_by(|first, second| {
            matrix[*first][pivot]
                .abs()
                .total_cmp(&matrix[*second][pivot].abs())
        })?;
        if !matrix[row][pivot].is_finite() || matrix[row][pivot].abs() <= 1.0e-14 {
            return None;
        }
        matrix.swap(pivot, row);
        rhs.swap(pivot, row);
        let pivot_row = matrix[pivot];
        for row in pivot + 1..4 {
            let factor = matrix[row][pivot] / matrix[pivot][pivot];
            for (value, pivot_value) in matrix[row][pivot..].iter_mut().zip(&pivot_row[pivot..]) {
                *value -= factor * pivot_value;
            }
            rhs[row] -= factor * rhs[pivot];
        }
    }
    let mut solution = [0.0; 4];
    for row in (0..4).rev() {
        let known = (row + 1..4)
            .map(|column| matrix[row][column] * solution[column])
            .sum::<f64>();
        solution[row] = (rhs[row] - known) / matrix[row][row];
    }
    solution
        .iter()
        .all(|value| value.is_finite())
        .then_some(solution)
}

/// Return a finite correction for a consistent rank-deficient linearization.
///
/// Tangential surface intersections can lose one first-order direction even
/// though the chart-selected nonlinear branch remains well defined. The
/// column-scaled diagonal term selects a bounded minimum-norm correction
/// without making the result depend on unlike support parameter units. The
/// caller still requires the corrected nonlinear surfaces to agree and to
/// remain inside the source chart tolerance, so this fallback cannot qualify a
/// nearby branch.
pub(crate) fn solve_damped_least_squares_4x4(
    mut matrix: [[f64; 4]; 4],
    mut rhs: [f64; 4],
) -> Option<[f64; 4]> {
    if !matrix.iter().flatten().all(|value| value.is_finite())
        || !rhs.iter().all(|value| value.is_finite())
    {
        return None;
    }
    let matrix_scale = matrix
        .iter()
        .flatten()
        .map(|v| v.abs())
        .fold(0.0_f64, f64::max);
    // A zero matrix bounds no binade and states no direction to correct along.
    let matrix_exponent = cadmpeg_ir::math::power_of_two_bound(matrix_scale)?;
    let rhs_scale = rhs.iter().map(|v| v.abs()).fold(0.0_f64, f64::max);
    // A zero right-hand side is already solved.
    let Some(rhs_exponent) = cadmpeg_ir::math::power_of_two_bound(rhs_scale) else {
        return Some([0.0; 4]);
    };
    for row in &mut matrix {
        for value in row.iter_mut() {
            *value = cadmpeg_ir::math::scale_power_of_two(*value, -matrix_exponent)?.get();
        }
    }
    for value in &mut rhs {
        *value = cadmpeg_ir::math::scale_power_of_two(*value, -rhs_exponent)?.get();
    }
    let lengths: [f64; 4] =
        std::array::from_fn(|column| (0..4).fold(0.0_f64, |n, row| n.hypot(matrix[row][column])));
    let maximum = lengths.into_iter().fold(0.0_f64, f64::max);
    let column_scales =
        lengths.map(|length| length.max(maximum * EPS_OFFSET_SOLVE_DAMPED_LEAST_SQUARES_4X4_E12));
    let matrix = matrix
        .map(|row| std::array::from_fn::<_, 4, _>(|column| row[column] / column_scales[column]));
    let scaled_normal: [[f64; 4]; 4] = std::array::from_fn(|row| {
        std::array::from_fn(|column| {
            (0..4)
                .map(|index| matrix[index][row] * matrix[index][column])
                .sum()
        })
    });
    let scaled_rhs: [f64; 4] =
        std::array::from_fn(|column| (0..4).map(|index| matrix[index][column] * rhs[index]).sum());
    let initial_error = rhs.iter().fold(0.0_f64, |norm, value| norm.hypot(*value));
    for exponent in -12..=-3 {
        let damping = 10_f64.powi(exponent);
        let mut regularized = scaled_normal;
        for (index, row) in regularized.iter_mut().enumerate() {
            row[index] += damping;
        }
        let Some(scaled_step) = solve_4x4(regularized, scaled_rhs) else {
            continue;
        };
        let linear_error = (0..4)
            .map(|row| {
                (0..4)
                    .map(|column| matrix[row][column] * scaled_step[column])
                    .sum::<f64>()
                    - rhs[row]
            })
            .fold(0.0_f64, f64::hypot);
        if linear_error.is_finite() && linear_error < initial_error {
            let mut step = [0.0; 4];
            for (index, value) in step.iter_mut().enumerate() {
                *value = cadmpeg_ir::math::scale_power_of_two(
                    scaled_step[index] / column_scales[index],
                    rhs_exponent - matrix_exponent,
                )?
                .get();
            }
            return Some(step);
        }
    }
    None
}

/// Position of the first surface in `surfaces` with each of `ids`.
pub(crate) fn first_surface_positions<'ids>(
    surfaces: &[Surface],
    ids: impl IntoIterator<Item = &'ids SurfaceId>,
) -> HashMap<&'ids str, usize> {
    let mut wanted = ids
        .into_iter()
        .map(|id| (id.as_str(), None))
        .collect::<HashMap<_, Option<usize>>>();
    for (position, surface) in surfaces.iter().enumerate() {
        if let Some(slot @ None) = wanted.get_mut(surface.id.as_str()) {
            *slot = Some(position);
        }
    }
    wanted
        .into_iter()
        .filter_map(|(id, position)| Some((id, position?)))
        .collect()
}

/// The map from the serialized to the model parameters of a support and the
/// model parameter periods of that support.
pub(crate) type SupportParameterization = (SupportParameterMap, [Option<f64>; 2]);

/// Classify one intersection support side from its surface carrier and serialized lanes.
///
/// `support` holds the side's surface identity and, when that surface has a
/// carrier, the map from its serialized to its model parameters and the
/// model parameter periods of the surface. Each periodic model parameter of
/// the lane takes the representative nearest the preceding lane parameter.
pub(crate) fn intersection_side(
    support: Option<(&SurfaceId, Option<SupportParameterization>)>,
    uv: Option<(&[cadmpeg_ir::units::FiniteVector<2>], &[f64])>,
) -> Result<IntcurveSupportSide, cadmpeg_core::CodecError> {
    let surface = support.map(|(id, _)| id.clone());
    let lanes = match (support, uv) {
        (Some((_, Some((map, periods)))), Some((uv, parameters)))
            if !uv
                .iter()
                .flat_map(|pair| pair.iter())
                .any(|value| missing_support_parameter(*value)) =>
        {
            let mut model = uv
                .iter()
                .map(|pair| {
                    let [u, v] = map.model(**pair);
                    Point2::new(u, v)
                })
                .collect::<Vec<_>>();
            unwrap_periodic_lane(periods, &mut model);
            model
                .into_iter()
                .map(|point| FinitePoint2::new(point).map(FinitePoint2::get))
                .collect::<Option<Vec<_>>>()
                .map(|control_points| (control_points, linear_knots(parameters)))
        }
        _ => None,
    };
    let pcurve = match lanes {
        Some((control_points, knots)) => Some(PcurveGeometry::Nurbs {
            nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                1,
                knots,
                control_points,
                None,
                false,
            )
            .map_err(cadmpeg_core::CodecError::malformed)?,
        }),
        None => None,
    };
    Ok(IntcurveSupportSide {
        surface,
        pcurve: pcurve.map(Into::into),
    })
}

/// Convert serialized support parameters to model parameters: planar
/// parameters and the axial parameter of a cylinder or cone are lengths in
/// metres, the others are unchanged. A scaled parameter is finite only when
/// the serialized one is, so the one admission states both.
pub(super) fn surface_parameters(surface: &SurfaceGeometry, uv: [f64; 2]) -> Option<FinitePoint2> {
    let [u, v] = match surface {
        SurfaceGeometry::Procedural { .. } => uv,
        SurfaceGeometry::Solved(surface) => solved_parameter_map(surface).model(uv),
    };
    FinitePoint2::new(Point2::new(u, v))
}

/// The serialized-to-model parameter map of a solved support.
fn solved_parameter_map(mut surface: &SolvedSurfaceGeometry) -> SupportParameterMap {
    loop {
        let scales = match surface {
            SolvedSurfaceGeometry::Plane(_) => [1000.0, 1000.0],
            SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_) => [1.0, 1000.0],
            SolvedSurfaceGeometry::Sphere(_)
            | SolvedSurfaceGeometry::Torus(_)
            | SolvedSurfaceGeometry::Nurbs(_)
            | SolvedSurfaceGeometry::Polygonal(_)
            | SolvedSurfaceGeometry::Unknown { .. } => [1.0, 1.0],
            SolvedSurfaceGeometry::Transformed(placed) => {
                surface = placed.basis();
                continue;
            }
        };
        return SupportParameterMap {
            transposed: false,
            scales,
        };
    }
}

/// Normalize serialized pcurve parameters into the surface parameter domain.
pub(crate) fn normalize_pcurve_parameters(
    pcurve: &mut PcurveGeometry,
    surface: &SurfaceGeometry,
) -> Option<()> {
    normalize_pcurve_parameters_with(pcurve, |uv| surface_parameters(surface, uv))
}

/// Normalize serialized pcurve parameters by the parameter map of a support
/// surface.
pub(crate) fn normalize_pcurve_parameters_by(
    pcurve: &mut PcurveGeometry,
    map: SupportParameterMap,
) -> Option<()> {
    normalize_pcurve_parameters_with(pcurve, |uv| {
        let [u, v] = map.model(uv);
        FinitePoint2::new(Point2::new(u, v))
    })
}

fn normalize_pcurve_parameters_with(
    pcurve: &mut PcurveGeometry,
    convert: impl Fn([f64; 2]) -> Option<FinitePoint2>,
) -> Option<()> {
    match pcurve {
        PcurveGeometry::Line(line_pcurve) => {
            let origin = line_pcurve.origin().as_raw();
            let direction = line_pcurve.direction().as_raw();
            let end = Point2::new(origin.u + direction.u, origin.v + direction.v);
            let converted_origin = convert([origin.u, origin.v])?;
            let converted_end = convert([end.u, end.v])?;
            let converted_direction = cadmpeg_ir::units::NonzeroPoint2::new(Point2::new(
                converted_end.u - converted_origin.u,
                converted_end.v - converted_origin.v,
            ))?;
            *line_pcurve = cadmpeg_ir::geometry::pcurve::LinePcurve::new(
                converted_origin,
                converted_direction,
            );
        }
        PcurveGeometry::Nurbs { nurbs } => {
            let mut converted = Vec::new();
            let count = nurbs.pole_rows().count();
            for ordinal in 0..count {
                let point = nurbs.pole_rows().point_at(ordinal)?;
                let position = convert([point.u, point.v])?;
                converted.push(position);
            }
            if !nurbs.replace_admitted_control_points(&converted) {
                return None;
            }
        }
        _ => {}
    }
    Some(())
}

/// The map from the serialized parameters of a pcurve on a procedural
/// support to the model parameters of that support.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SupportParameterMap {
    /// Model `u` is serialized `v`, and model `v` is serialized `u`.
    pub(crate) transposed: bool,
    /// The factor from each serialized parameter, in model order, to the
    /// model parameter.
    pub(crate) scales: [f64; 2],
}

impl SupportParameterMap {
    /// The map of a support whose model parameters are its serialized
    /// parameters.
    pub(crate) const IDENTITY: Self = Self {
        transposed: false,
        scales: [1.0, 1.0],
    };

    /// The model parameters of the serialized parameters `uv`.
    #[must_use]
    pub(crate) fn model(self, uv: [f64; 2]) -> [f64; 2] {
        let [u, v] = if self.transposed { [uv[1], uv[0]] } else { uv };
        [u * self.scales[0], v * self.scales[1]]
    }

    /// The serialized parameters of the model parameters `uv`, or `None`
    /// when a scale is zero.
    #[must_use]
    pub(crate) fn serialized(self, uv: [f64; 2]) -> Option<[f64; 2]> {
        if self.scales.contains(&0.0) {
            return None;
        }
        let [u, v] = [uv[0] / self.scales[0], uv[1] / self.scales[1]];
        Some(if self.transposed { [v, u] } else { [u, v] })
    }
}

const fn line_geometry(geometry: &cadmpeg_ir::geometry::CurveGeometry) -> bool {
    matches!(
        geometry,
        cadmpeg_ir::geometry::CurveGeometry::Solved(
            cadmpeg_ir::geometry::SolvedCurveGeometry::Line(_)
        )
    )
}

/// Offset links followed from an offset support to the surface whose
/// parameterization it inherits.
// resource-cap: MAX_OFFSET_SUPPORT_DEPTH = 2
const MAX_OFFSET_SUPPORT_DEPTH: usize = 8;

/// The factor from the serialized `OFFSET_SURF` distance over `support` to
/// the model offset distance along `∂u × ∂v` of the model parameters.
///
/// The serialized distance follows the sense-oriented normal of the support.
/// A `B_SURFACE` support states its sense in its model carrier. An analytic,
/// swept, or spun support states it only in the record header, which
/// `reversed` carries. A spun support's model parameters transpose its
/// serialized parameters, which reverses `∂u × ∂v`.
/// Convert a serialized offset sign to the neutral support normal.
pub fn offset_distance_factor(ir: &CadIr, support: &SurfaceId, reversed: bool) -> f64 {
    let definition = |construction: &cadmpeg_ir::ids::ProceduralSurfaceId| {
        ir.geometry
            .procedural_surfaces
            .iter()
            .find(|procedural| &procedural.id == construction)
            .map(cadmpeg_ir::geometry::ProceduralSurface::definition)
    };
    let surface_of = |id: &SurfaceId| {
        ir.geometry
            .surfaces
            .iter()
            .find(|surface| &surface.id == id)
            .map(|surface| &surface.geometry)
    };
    let Some(terminal) = surface_of(support)
        .and_then(|surface| parameterization_support(surface, &definition, &surface_of))
    else {
        return 1.0;
    };
    let (headed, transposed) = match terminal {
        SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Plane(_)
            | SolvedSurfaceGeometry::Cylinder(_)
            | SolvedSurfaceGeometry::Cone(_)
            | SolvedSurfaceGeometry::Sphere(_)
            | SolvedSurfaceGeometry::Torus(_),
        ) => (true, false),
        SurfaceGeometry::Procedural { construction, .. } => match definition(construction) {
            Some(ProceduralSurfaceDefinition::LinearSweep(_)) => (true, false),
            Some(ProceduralSurfaceDefinition::AxisRevolution(_)) => (true, true),
            _ => (false, false),
        },
        SurfaceGeometry::Solved(_) => (false, false),
    };
    if (headed && reversed) ^ transposed {
        -1.0
    } else {
        1.0
    }
}

/// Whether the recursive support of the `OFFSET_SURF` record `offset` in
/// `graph` is a `SPUN_SURF`.
pub(crate) fn spun_offset_lineage(graph: &Graph, offset: &Node) -> bool {
    let mut current = offset;
    for _ in 0..=MAX_OFFSET_SUPPORT_DEPTH {
        let Some(support) = current.offset_support() else {
            return false;
        };
        if graph.get(NodeKind::SpunSurface, support).is_some() {
            return true;
        }
        let Some(next) = graph.get(NodeKind::OffsetSurface, support) else {
            return false;
        };
        current = next;
    }
    false
}

/// The surfaces whose model normal `∂u × ∂v` is opposite the normal of
/// their serialized parameters: an axis revolution, whose model parameters
/// transpose the `SPUN_SURF` parameters, and an offset whose recursive
/// support is one.
pub(crate) fn transposed_surfaces(ir: &CadIr) -> BTreeSet<SurfaceId> {
    surfaces_with_terminal(ir, |terminal, definition| {
        matches!(
            terminal,
            SurfaceGeometry::Procedural { construction, .. }
                if matches!(
                    definition(construction),
                    Some(ProceduralSurfaceDefinition::AxisRevolution(_))
                )
        )
    })
    .into_iter()
    .map(|(id, _)| id)
    .collect()
}

/// The offsets whose recursive support is a NURBS surface with a reversed
/// normal. Their `OFFSET_SURF` header repeats the `-` sense of that
/// `B_SURFACE`, and their model normal `∂u × ∂v` is opposite that sense.
pub(crate) fn reversed_nurbs_offsets(ir: &CadIr) -> BTreeSet<SurfaceId> {
    surfaces_with_terminal(ir, |terminal, _| {
        matches!(
            terminal,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) if nurbs.normal_reversed()
        )
    })
    .into_iter()
    .filter_map(|(id, offset)| offset.then_some(id))
    .collect()
}

/// The surfaces of `ir` whose parameterization support satisfies `select`,
/// each with whether it is an offset of that support.
fn surfaces_with_terminal<'a>(
    ir: &'a CadIr,
    select: impl Fn(
        &'a SurfaceGeometry,
        &dyn Fn(&cadmpeg_ir::ids::ProceduralSurfaceId) -> Option<&'a ProceduralSurfaceDefinition>,
    ) -> bool,
) -> Vec<(SurfaceId, bool)> {
    let definitions: HashMap<&cadmpeg_ir::ids::ProceduralSurfaceId, &ProceduralSurfaceDefinition> =
        ir.geometry
            .procedural_surfaces
            .iter()
            .map(|procedural| (&procedural.id, procedural.definition()))
            .collect();
    let surfaces: HashMap<&SurfaceId, &SurfaceGeometry> = ir
        .geometry
        .surfaces
        .iter()
        .map(|surface| (&surface.id, &surface.geometry))
        .collect();
    let definition = |construction: &cadmpeg_ir::ids::ProceduralSurfaceId| {
        definitions.get(construction).copied()
    };
    let surface_of = |id: &SurfaceId| surfaces.get(id).copied();
    ir.geometry
        .surfaces
        .iter()
        .filter_map(|surface| {
            let terminal = parameterization_support(&surface.geometry, &definition, &surface_of)?;
            let offset = matches!(
                &surface.geometry,
                SurfaceGeometry::Procedural { construction, .. }
                    if matches!(
                        definition(construction),
                        Some(ProceduralSurfaceDefinition::Offset(_))
                    )
            );
            select(terminal, &definition).then(|| (surface.id.clone(), offset))
        })
        .collect()
}

/// The factor from the model offset distance over `support` to the
/// serialized `OFFSET_SURF` distance of a record whose header and support
/// header state the forward sense.
pub(crate) fn serialized_offset_distance_factor(ir: &CadIr, support: &SurfaceId) -> f64 {
    offset_distance_factor(ir, support, false)
}

/// [`support_parameter_map`] of the support `surface` in the model that
/// `index` reads.
pub(super) fn support_parameter_map_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceGeometry,
) -> Option<SupportParameterMap> {
    parameter_map_with(
        surface,
        &|construction| {
            index
                .procedural_surfaces(construction.as_str(), cadmpeg_ir::index::StandardIndex)
                .map(cadmpeg_ir::geometry::ProceduralSurface::definition)
        },
        &|id| {
            index
                .surfaces(id.as_str(), cadmpeg_ir::index::StandardIndex)
                .map(|surface| &surface.geometry)
        },
        &|id| {
            index
                .curves(id.as_str(), cadmpeg_ir::index::StandardIndex)
                .is_some_and(|curve| line_geometry(&curve.geometry))
        },
    )
}

/// The model parameters of the serialized parameters `uv` on the surface
/// `surface` of the model that `index` reads. Absent when the support has no
/// established parameter map, such as a blend.
pub fn model_support_parameters(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    uv: [f64; 2],
) -> Option<FinitePoint2> {
    let surface = index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex)?;
    let [u, v] = support_parameter_map_with_index(index, &surface.geometry)?.model(uv);
    FinitePoint2::new(Point2::new(u, v))
}

/// Convert serialized parameters on the support `surface` to its model
/// parameters through [`support_parameter_map_with_index`]. A support with no
/// map keeps the serialized parameters.
pub(super) fn support_surface_parameters(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceGeometry,
    uv: [f64; 2],
) -> Option<FinitePoint2> {
    let [u, v] = support_parameter_map_with_index(index, surface).map_or(uv, |map| map.model(uv));
    FinitePoint2::new(Point2::new(u, v))
}

/// The surface whose parameterization the support `surface` states: the
/// recursive support of an offset, or `surface` itself. Returns `None` when
/// the offset chain does not resolve within [`MAX_OFFSET_SUPPORT_DEPTH`]
/// links.
pub(crate) fn parameterization_support<'a>(
    surface: &'a SurfaceGeometry,
    definition: &dyn Fn(
        &cadmpeg_ir::ids::ProceduralSurfaceId,
    ) -> Option<&'a ProceduralSurfaceDefinition>,
    surface_of: &dyn Fn(&SurfaceId) -> Option<&'a SurfaceGeometry>,
) -> Option<&'a SurfaceGeometry> {
    let mut current = surface;
    for _ in 0..=MAX_OFFSET_SUPPORT_DEPTH {
        let SurfaceGeometry::Procedural { construction, .. } = current else {
            return Some(current);
        };
        let ProceduralSurfaceDefinition::Offset(offset) = definition(construction)? else {
            return Some(current);
        };
        current = surface_of(offset.support())?;
    }
    None
}

fn parameter_map_with<'a>(
    surface: &'a SurfaceGeometry,
    definition: &dyn Fn(
        &cadmpeg_ir::ids::ProceduralSurfaceId,
    ) -> Option<&'a ProceduralSurfaceDefinition>,
    surface_of: &dyn Fn(&SurfaceId) -> Option<&'a SurfaceGeometry>,
    line: &dyn Fn(&cadmpeg_ir::ids::CurveId) -> bool,
) -> Option<SupportParameterMap> {
    match parameterization_support(surface, definition, surface_of)? {
        SurfaceGeometry::Solved(solved) => Some(solved_parameter_map(solved)),
        SurfaceGeometry::Procedural { construction, .. } => {
            terminal_parameter_map(definition(construction)?, line)
        }
    }
}

/// The parameter map of a procedural support that states its own
/// parameterization.
fn terminal_parameter_map(
    definition: &ProceduralSurfaceDefinition,
    line: &dyn Fn(&cadmpeg_ir::ids::CurveId) -> bool,
) -> Option<SupportParameterMap> {
    match definition {
        ProceduralSurfaceDefinition::LinearSweep(sweep) => {
            Some(linear_sweep_map(line(sweep.directrix())))
        }
        ProceduralSurfaceDefinition::AxisRevolution(revolution) => {
            Some(axis_revolution_map(line(revolution.directrix())))
        }
        _ => None,
    }
}

const fn linear_sweep_map(line: bool) -> SupportParameterMap {
    SupportParameterMap {
        transposed: false,
        scales: [if line { 1000.0 } else { 1.0 }, 1000.0],
    }
}

/// The model parameters of an axis revolution are the angle and then the
/// profile parameter.
const fn axis_revolution_map(line: bool) -> SupportParameterMap {
    SupportParameterMap {
        transposed: true,
        scales: [1.0, if line { 1000.0 } else { 1.0 }],
    }
}

/// [`support_parameter_map`] and the model parameter periods of every
/// procedural surface of one model, keyed by construction identity and read
/// on the first lookup of a procedural support.
#[derive(Default)]
pub(crate) struct SupportParameterMaps(
    std::cell::OnceCell<HashMap<String, ProceduralParameterization>>,
);

/// The parameter map and the model parameter periods of one procedural
/// surface.
#[derive(Clone, Copy)]
struct ProceduralParameterization {
    map: Option<SupportParameterMap>,
    periods: [Option<f64>; 2],
}

impl SupportParameterMaps {
    fn read(ir: &CadIr) -> HashMap<String, ProceduralParameterization> {
        let mut curves: HashMap<&str, &cadmpeg_ir::geometry::Curve> = HashMap::new();
        for curve in &ir.geometry.curves {
            curves.entry(curve.id.as_str()).or_insert(curve);
        }
        let mut surfaces: HashMap<&str, &SurfaceGeometry> = HashMap::new();
        for surface in &ir.geometry.surfaces {
            surfaces
                .entry(surface.id.as_str())
                .or_insert(&surface.geometry);
        }
        let mut definitions: HashMap<&str, &ProceduralSurfaceDefinition> = HashMap::new();
        for procedural in &ir.geometry.procedural_surfaces {
            definitions
                .entry(procedural.id.as_str())
                .or_insert(procedural.definition());
        }
        let line = |id: &cadmpeg_ir::ids::CurveId| {
            curves
                .get(id.as_str())
                .is_some_and(|curve| line_geometry(&curve.geometry))
        };
        let definition =
            |id: &cadmpeg_ir::ids::ProceduralSurfaceId| definitions.get(id.as_str()).copied();
        let surface_of = |id: &SurfaceId| surfaces.get(id.as_str()).copied();
        let periods_of = |surface: &SurfaceGeometry| {
            let mut current = surface;
            for _ in 0..=MAX_OFFSET_SUPPORT_DEPTH {
                match period_step(current, definition) {
                    PeriodStep::Periods(periods) => return periods,
                    PeriodStep::Support(support) => match surface_of(support) {
                        Some(next) => current = next,
                        None => return [None, None],
                    },
                }
            }
            [None, None]
        };
        let mut maps = HashMap::new();
        for procedural in &ir.geometry.procedural_surfaces {
            maps.entry(procedural.id.as_str().to_owned())
                .or_insert_with(|| ProceduralParameterization {
                    map: match procedural.definition() {
                        ProceduralSurfaceDefinition::Offset(offset) => surface_of(offset.support())
                            .and_then(|support| {
                                parameter_map_with(support, &definition, &surface_of, &line)
                            }),
                        terminal => terminal_parameter_map(terminal, &line),
                    },
                    periods: match procedural.definition() {
                        ProceduralSurfaceDefinition::Offset(offset) => {
                            surface_of(offset.support()).map_or([None, None], periods_of)
                        }
                        ProceduralSurfaceDefinition::AxisRevolution(_) => {
                            [Some(std::f64::consts::TAU), None]
                        }
                        _ => [None, None],
                    },
                });
        }
        maps
    }

    /// The map of `surface` in `ir`: [`support_parameter_map`] of a
    /// procedural support from the table, which holds the procedural surfaces,
    /// surfaces, and curves of `ir` at the first lookup.
    pub(crate) fn get(&self, ir: &CadIr, surface: &SurfaceGeometry) -> Option<SupportParameterMap> {
        match surface {
            SurfaceGeometry::Solved(solved) => Some(solved_parameter_map(solved)),
            SurfaceGeometry::Procedural { construction, .. } => self
                .0
                .get_or_init(|| Self::read(ir))
                .get(construction.as_str())
                .and_then(|parameterization| parameterization.map),
        }
    }

    /// The model parameter periods of `surface` in `ir`, read from the same
    /// table as [`Self::get`].
    pub(crate) fn periods(&self, ir: &CadIr, surface: &SurfaceGeometry) -> [Option<f64>; 2] {
        match surface {
            SurfaceGeometry::Solved(_) => match period_step(surface, |_| None) {
                PeriodStep::Periods(periods) => periods,
                PeriodStep::Support(_) => [None, None],
            },
            SurfaceGeometry::Procedural { construction, .. } => self
                .0
                .get_or_init(|| Self::read(ir))
                .get(construction.as_str())
                .map_or([None, None], |parameterization| parameterization.periods),
        }
    }
}

#[cfg(test)]
mod tests;
