// SPDX-License-Identifier: Apache-2.0
//! Blend-surface evaluation, spine inversion, and closest-pcurve search.

use super::geometry_work::GeometryWorkBudget;
#[cfg(any(test, feature = "test-support"))]
use super::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK;
use super::nurbs_fit::fit_nurbs_surface_parameter;
use super::offset::offset_surface_parameters_with_tolerance_with_index_and_budget;
use super::offset::{
    coarse_model_surface_parameters, parameter_derivative_step,
    refine_offset_surface_parameters_with_index_and_budget, surface_parameter_domain_with_index,
};
use super::support_uv::parameterization_equivalent_surfaces_with_index;
use crate::xt::emitted::replay_solves::ReplaySolves;
#[cfg(any(test, feature = "test-support"))]
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::model_surface_partials_by_id;
use cadmpeg_ir::eval::model_surface_point_by_id;
use cadmpeg_ir::eval::pcurve_tangent;
use cadmpeg_ir::eval::EvaluationFailure;
use cadmpeg_ir::geometry::nurbs::bezier::{
    homogeneous_spans, positive_controls, HomogeneousBezierSpan,
};
use cadmpeg_ir::geometry::{
    blends::BlendCrossSection, blends::BlendRadiusLaw, nurbs::NurbsCurve, pcurve::PcurveGeometry,
    procedural_curves::ProceduralCurveDefinition, procedural_surfaces::ProceduralSurfaceDefinition,
    ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::math::solve::least_squares_step;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint2, FiniteVector3};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::{BuildHasher, Hash};
use std::sync::Arc;

/// A service-policy decode context for the feature-gated host-facing helpers.
///
/// The shared crate has no `cadmpeg-test-support` dependency, so the helpers
/// that retained host tests call build the same context here.
#[cfg(any(test, feature = "test-support"))]
fn service_decode_context() -> cadmpeg_core::decode::DecodeContext<'static> {
    let arena = Box::leak(Box::new(cadmpeg_core::decode::DecodeArena::new()));
    cadmpeg_core::decode::DecodeContext::new(
        arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
        cadmpeg_core::decode::DecodeDepth::Design,
    )
}

/// Map a stated support offset to the stored surface normal.
pub fn stated_support_offset(range: f64, thumb_weight: f64, reversed_node: bool) -> Option<f64> {
    if !range.is_finite() || !thumb_weight.is_finite() {
        return None;
    }
    Some(if thumb_weight.is_sign_negative() ^ reversed_node {
        -range
    } else {
        range
    })
}

/// Bind the sign of a model offset to its support carrier.
pub fn support_from_offset(
    surface: SurfaceId,
    offset: f64,
) -> cadmpeg_ir::geometry::blends::BlendSupport {
    cadmpeg_ir::geometry::blends::BlendSupport {
        surface,
        reversed: offset.is_sign_negative(),
    }
}

const EPS_BLEND_EXACT_GEOMETRY: f64 = 1.0e-12;

const BLEND_SECTION_CANONICAL_DOMAIN: [f64; 2] = [0.0, 1.0];
// A source intersection chart can continue across either finite blend rail.
// Admit one additional section on each side, then require point reproduction
// before transferring the continuation back into the chart.
const BLEND_SECTION_SOURCE_CONTINUATION_DOMAIN: [f64; 2] = [-1.0, 2.0];
const BLEND_SECTION_BOUNDARY_EPSILON: f64 = EPS_BLEND_EXACT_GEOMETRY;
const BLEND_INVERSE_MIN_SWEEP: f64 = EPS_BLEND_EXACT_GEOMETRY;

#[derive(Clone, Copy)]
enum BlendSectionDomain {
    Canonical,
    SourceContinuation,
}

impl BlendSectionDomain {
    fn bounds(self) -> [f64; 2] {
        match self {
            Self::Canonical => BLEND_SECTION_CANONICAL_DOMAIN,
            Self::SourceContinuation => BLEND_SECTION_SOURCE_CONTINUATION_DOMAIN,
        }
    }

    fn contains(self, parameter: f64) -> bool {
        let [lower, upper] = self.bounds();
        (lower..=upper).contains(&parameter)
    }

    fn clamp_near_boundary(self, parameter: f64) -> Option<f64> {
        let [lower, upper] = self.bounds();
        (lower - BLEND_SECTION_BOUNDARY_EPSILON..=upper + BLEND_SECTION_BOUNDARY_EPSILON)
            .contains(&parameter)
            .then(|| parameter.clamp(lower, upper))
    }
}

pub(in crate::xt) fn decoded_surface_point_inner_with_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    u: f64,
    v: f64,
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    if depth >= 32 {
        return Ok(None);
    }
    direct_surface_point_or(index, surface, u, v, geometry_budget, || {
        blend_surface_point_inner_with_index_and_budget(
            index,
            surface,
            u,
            v,
            depth + 1,
            geometry_budget,
        )
    })
}

pub(super) fn direct_surface_point_or<E: From<cadmpeg_core::decode::ResourceLimit>>(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    u: f64,
    v: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
    missing: impl FnOnce() -> Result<Option<Point3>, E>,
) -> Result<Option<Point3>, E> {
    // A non-finite point is returned as the evaluation reached it; only an
    // evaluation with no value falls back to the blend construction.
    match cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
        .within_work_slice(geometry_budget, |admission| {
            model_surface_point_by_id(admission, index, surface, u, v)
        }) {
        Ok(point) => Ok(Some(point.get())),
        Err(EvaluationFailure::NonFinite(point)) => Ok(Some(point)),
        Err(EvaluationFailure::WorkExhausted) => Ok(None),
        Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit.into()),
        Err(EvaluationFailure::NoValue) => missing(),
    }
}

/// Evaluate the model-space point of one surface carrier at a parameter pair.
pub(crate) fn decoded_surface_point_with_geometry_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    geometry: &SurfaceGeometry,
    u: f64,
    v: f64,
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    if depth >= 32 {
        return Ok(None);
    }
    // A non-finite point is returned as the evaluation reached it; only an
    // evaluation with no value falls back to the next route.
    let evaluated =
        match cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
            .within_work_slice(geometry_budget, |admission| {
                cadmpeg_ir::eval::decode::surface_point(admission, geometry, u, v)
            }) {
            Err(EvaluationFailure::NoValue) => {
                cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                    .within_work_slice(geometry_budget, |admission| {
                        model_surface_point_by_id(admission, index, surface, u, v)
                    })
            }
            direct => direct,
        };
    match evaluated {
        Ok(point) => Ok(Some(point.get())),
        Err(EvaluationFailure::NonFinite(point)) => Ok(Some(point)),
        Err(EvaluationFailure::WorkExhausted) => Ok(None),
        Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit),
        Err(EvaluationFailure::NoValue) => blend_surface_point_inner_with_index_and_budget(
            index,
            surface,
            u,
            v,
            depth + 1,
            geometry_budget,
        ),
    }
}

/// Invert blend-surface parameters with a service decode context.
#[cfg(test)]
pub(crate) fn blend_surface_parameters(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    surface: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    blend_surface_parameters_inner(
        &index,
        surface,
        &BlendSurfaceFit {
            point,
            seed,
            fit_tolerance: None,
            grid: BlendParameterGrid::Build,
            section_domain: BlendSectionDomain::Canonical,
            depth: 0,
        },
        &geometry_budget,
    )
}

/// Invert one blend-surface parameter with a service decode context.
#[cfg(test)]
pub(crate) fn blend_surface_parameters_for_fit(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    surface: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
    fit_tolerance: f64,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    blend_surface_parameters_for_fit_with_grid(
        ctx,
        &index,
        surface,
        point,
        seed,
        fit_tolerance,
        BlendParameterGrid::Build,
    )
}

/// The blend-section parameter grid a caller supplies to one fit.
#[derive(Clone, Copy)]
pub(crate) enum BlendParameterGrid<'a> {
    /// Build the grid from the surface domain.
    #[cfg(test)]
    Build,
    /// Search without a stored grid.
    Disabled,
    /// Use the caller's grid samples.
    Provided(&'a [(Point2, Point3)]),
}

#[cfg(test)]
fn blend_surface_parameters_for_fit_with_grid(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
    fit_tolerance: f64,
    grid: BlendParameterGrid<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    blend_surface_parameters_for_fit_with_grid_and_budget(
        index,
        surface,
        point,
        seed,
        fit_tolerance,
        grid,
        &geometry_budget,
    )
}

pub(super) fn blend_surface_parameters_for_fit_with_grid_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
    fit_tolerance: f64,
    grid: BlendParameterGrid<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    blend_surface_parameters_for_fit_with_section_domain_and_budget(
        index,
        surface,
        &BlendSectionFit {
            point,
            seed,
            fit_tolerance,
            grid,
            section_domain: BlendSectionDomain::Canonical,
        },
        geometry_budget,
    )
}

/// Invert one blend-surface parameter, admitting the source continuation domain.
pub(crate) fn blend_surface_parameters_for_fit_with_source_continuation_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
    fit_tolerance: f64,
    grid: BlendParameterGrid<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    blend_surface_parameters_for_fit_with_section_domain_and_budget(
        index,
        surface,
        &BlendSectionFit {
            point,
            seed,
            fit_tolerance,
            grid,
            section_domain: BlendSectionDomain::SourceContinuation,
        },
        geometry_budget,
    )
}

// The explicit search inputs keep canonical and source-continuation policies
// visible at every recursive boundary instead of hiding them in mutable state.

struct BlendSectionFit<'inputs> {
    point: Point3,
    seed: Option<Point2>,
    fit_tolerance: f64,
    grid: BlendParameterGrid<'inputs>,
    section_domain: BlendSectionDomain,
}

fn blend_surface_parameters_for_fit_with_section_domain_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    inputs: &BlendSectionFit<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let &BlendSectionFit {
        point,
        seed,
        fit_tolerance,
        grid,
        section_domain,
    } = inputs;

    blend_surface_parameters_inner(
        index,
        surface,
        &BlendSurfaceFit {
            point,
            seed,
            fit_tolerance: Some(fit_tolerance),
            grid,
            section_domain,
            depth: 0,
        },
        geometry_budget,
    )
}

// The search state is explicit so every recursive evaluation shares the
// caller's model-wide work slice.

struct BlendSurfaceFit<'inputs> {
    point: Point3,
    seed: Option<Point2>,
    fit_tolerance: Option<f64>,
    grid: BlendParameterGrid<'inputs>,
    section_domain: BlendSectionDomain,
    depth: usize,
}

fn blend_surface_parameters_inner(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    blend_surface_fit: &BlendSurfaceFit<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let &BlendSurfaceFit {
        point,
        seed,
        fit_tolerance,
        grid,
        section_domain,
        depth,
    } = blend_surface_fit;

    if depth >= 32 {
        return Ok(None);
    }
    let Some(CircularBlendDefinition { spine, .. }) =
        blend_surface_definition_with_index(index, surface)
    else {
        return Ok(None);
    };
    if let (Some(seed), Some(fit_tolerance)) = (seed, fit_tolerance) {
        let seed_u_is_valid = index
            .curves(spine.as_str(), cadmpeg_ir::index::StandardIndex)
            .and_then(|curve| match curve.geometry.solved() {
                Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
                    let degree = usize::try_from(nurbs.degree()).ok()?;
                    let count = nurbs.pole_rows().count();
                    let lower = *nurbs.knots().get(degree)?;
                    let upper = *nurbs.knots().get(count)?;
                    Some(
                        lower.is_finite()
                            && upper.is_finite()
                            && lower < upper
                            && seed.u >= lower
                            && seed.u <= upper,
                    )
                }
                _ => Some(seed.u.is_finite()),
            })
            .unwrap_or(false);
        if seed_u_is_valid
            && section_domain.contains(seed.v)
            && blend_surface_point_inner_with_index_and_budget(
                index,
                surface,
                seed.u,
                seed.v,
                depth + 1,
                geometry_budget,
            )?
            .is_some_and(|candidate| Point3::distance(candidate, point) <= fit_tolerance)
        {
            return Ok(Some(seed));
        }
        if let Some(parameters) = refine_blend_surface_parameters_with_section_domain_and_budget(
            index,
            surface,
            point,
            seed,
            depth + 1,
            section_domain,
            geometry_budget,
        )? {
            if section_domain.contains(parameters.v)
                && blend_surface_point_inner_with_index_and_budget(
                    index,
                    surface,
                    parameters.u,
                    parameters.v,
                    depth + 1,
                    geometry_budget,
                )?
                .is_some_and(|candidate| Point3::distance(candidate, point) <= fit_tolerance)
            {
                return Ok(Some(parameters));
            }
        }
    }
    let angular_spine = closest_spine_parameter_with_index_and_budget(
        index,
        spine,
        point,
        seed.map(|seed| seed.u),
        geometry_budget,
    );
    let angular = if let Some(u) = angular_spine {
        if let Some((center, tangent, first, second, _)) =
            blend_surface_frame_with_index_and_budget(
                index,
                surface,
                u,
                depth + 1,
                geometry_budget,
            )?
        {
            if let Some(radial) = FiniteVector3::new(Vector3::new(
                point.x - center.x,
                point.y - center.y,
                point.z - center.z,
            ))
            .and_then(FiniteVector3::unit_nonzero)
            {
                let alpha = signed_angle(first, second, tangent);
                if alpha.is_finite() && alpha.abs() > EPS_BLEND_EXACT_GEOMETRY {
                    let theta = signed_angle(first, radial, tangent);
                    let mut candidates = [None; 5];
                    for (slot, turn) in (-2..=2).enumerate() {
                        let raw_v = (theta + f64::from(turn) * std::f64::consts::TAU) / alpha;
                        let Some(v) = section_domain.clamp_near_boundary(raw_v) else {
                            continue;
                        };
                        let Some(candidate) = blend_surface_point_inner_with_index_and_budget(
                            index,
                            surface,
                            u,
                            v,
                            depth + 1,
                            geometry_budget,
                        )?
                        else {
                            continue;
                        };
                        let branch_distance = seed.map_or(v.abs(), |seed| (v - seed.v).abs());
                        candidates[slot] = Some((
                            Point2::new(u, v),
                            Point3::distance(candidate, point),
                            branch_distance,
                        ));
                    }
                    candidates
                        .into_iter()
                        .flatten()
                        .min_by(|first, second| {
                            if (first.1 - second.1).abs() <= EPS_BLEND_EXACT_GEOMETRY {
                                first.2.total_cmp(&second.2)
                            } else {
                                first.1.total_cmp(&second.1)
                            }
                        })
                        .map(|(parameters, distance, _)| (parameters, distance))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };
    if let Some((initial, angular_distance)) = angular {
        // The angular candidate has already been evaluated against the query
        // point. A fit-qualified candidate is a complete inverse result; do
        // not spend the recursive Newton solve to rediscover the same proof.
        if section_domain.contains(initial.v)
            && fit_tolerance.is_some_and(|tolerance| angular_distance <= tolerance)
        {
            return Ok(Some(initial));
        }
        let parameters = refine_blend_surface_parameters_with_section_domain_and_budget(
            index,
            surface,
            point,
            initial,
            depth + 1,
            section_domain,
            geometry_budget,
        )?
        .unwrap_or(initial);
        if section_domain.contains(parameters.v) {
            if let Some(candidate) = blend_surface_point_inner_with_index_and_budget(
                index,
                surface,
                parameters.u,
                parameters.v,
                depth + 1,
                geometry_budget,
            )? {
                let distance = Point3::distance(candidate, point);
                if fit_tolerance.is_none_or(|tolerance| distance <= tolerance) {
                    return Ok(Some(parameters));
                }
            }
        }
    }
    let initial = match grid {
        #[cfg(test)]
        BlendParameterGrid::Build => coarse_blend_surface_parameters_with_index_and_budget(
            index,
            surface,
            point,
            depth + 1,
            geometry_budget,
        )?,
        BlendParameterGrid::Disabled => None,
        BlendParameterGrid::Provided(grid) => closest_blend_surface_grid_parameters(grid, point),
    };
    if let Some(initial) = initial {
        let parameters = refine_blend_surface_parameters_with_section_domain_and_budget(
            index,
            surface,
            point,
            initial,
            depth + 1,
            section_domain,
            geometry_budget,
        )?
        .unwrap_or(initial);
        if section_domain.contains(parameters.v) {
            let Some(candidate) = blend_surface_point_inner_with_index_and_budget(
                index,
                surface,
                parameters.u,
                parameters.v,
                depth + 1,
                geometry_budget,
            )?
            else {
                return Ok(None);
            };
            let distance = Point3::distance(candidate, point);
            if fit_tolerance.is_none_or(|tolerance| distance <= tolerance) {
                return Ok(Some(parameters));
            }
        }
    }
    if let Some(fit_tolerance) = fit_tolerance {
        let boundary_parameters = [
            blend_boundary_parameter_with_index_and_budget(
                index,
                &BlendBoundaryFit {
                    surface,
                    point,
                    boundary: 0,
                    seed: seed.map(|seed| seed.u),
                    fit_tolerance,
                    depth: depth + 1,
                },
                geometry_budget,
            )?,
            blend_boundary_parameter_with_index_and_budget(
                index,
                &BlendBoundaryFit {
                    surface,
                    point,
                    boundary: 1,
                    seed: seed.map(|seed| seed.u),
                    fit_tolerance,
                    depth: depth + 1,
                },
                geometry_budget,
            )?,
        ];
        if let Some((parameter, boundary)) = match boundary_parameters {
            [Some(parameter), None] => Some((parameter, 0usize)),
            [None, Some(parameter)] => Some((parameter, 1usize)),
            _ => None,
        } {
            return Ok(Some(Point2::new(parameter, {
                let Some(value) = cadmpeg_core::convert::f64_from_index(boundary) else {
                    return Ok(None);
                };
                value
            })));
        }
    }
    Ok(None)
}

/// Invert blend-surface parameters from the coarse grid.
#[cfg(test)]
pub(crate) fn coarse_blend_surface_parameters(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    surface: &SurfaceId,
    point: Point3,
    depth: usize,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    coarse_blend_surface_parameters_with_index_and_budget(
        &index,
        surface,
        point,
        depth,
        &geometry_budget,
    )
}

#[cfg(test)]
fn coarse_blend_surface_parameters_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let Some(grid) =
        blend_surface_parameter_grid_with_index_and_budget(index, surface, depth, geometry_budget)?
    else {
        return Ok(None);
    };
    Ok(closest_blend_surface_grid_parameters(&grid, point))
}

/// Sample the blend-section parameter grid within the geometry budget.
pub(crate) fn blend_surface_parameter_grid_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Vec<(Point2, Point3)>>, cadmpeg_core::decode::ResourceLimit> {
    if depth >= 32 {
        return Ok(None);
    }
    let Some(CircularBlendDefinition { spine, .. }) =
        blend_surface_definition_with_index(index, surface)
    else {
        return Ok(None);
    };
    let Some(curve) = index.curves(spine.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    let Some(SolvedCurveGeometry::Nurbs(nurbs)) = curve.geometry.solved() else {
        return Ok(None);
    };
    let Some(degree) = usize::try_from(nurbs.degree()).ok() else {
        return Ok(None);
    };
    let count = nurbs.pole_rows().count();
    let (Some(lower), Some(upper)) = (nurbs.knots().get(degree), nurbs.knots().get(count)) else {
        return Ok(None);
    };
    let domain = [*lower, *upper];
    if !domain.into_iter().all(f64::is_finite) || domain[0] >= domain[1] {
        return Ok(None);
    }
    let mut grid = Vec::new();
    for u_index in 0..=8 {
        let Some(u) = cadmpeg_ir::math::interpolate(domain[0], domain[1], f64::from(u_index) / 8.0)
        else {
            return Ok(None);
        };
        let u = u.get();
        let frame = blend_surface_frame_with_index_and_budget(
            index,
            surface,
            u,
            depth + 1,
            geometry_budget,
        )?;
        for v_index in 0..=4 {
            let parameters = Point2::new(u, f64::from(v_index) / 4.0);
            let point = match v_index {
                0 => blend_boundary_point_with_index_and_budget(
                    index,
                    surface,
                    u,
                    0,
                    depth + 1,
                    geometry_budget,
                )?,
                4 => blend_boundary_point_with_index_and_budget(
                    index,
                    surface,
                    u,
                    1,
                    depth + 1,
                    geometry_budget,
                )?,
                _ => frame.map(|frame| blend_surface_point_from_frame(frame, parameters.v)),
            };
            let Some(point) = point else {
                continue;
            };
            grid.push((parameters, point));
        }
    }
    Ok((!grid.is_empty()).then_some(grid))
}

fn closest_blend_surface_grid_parameters(
    grid: &[(Point2, Point3)],
    point: Point3,
) -> Option<Point2> {
    grid.iter()
        .min_by(|(_, first), (_, second)| {
            Point3::distance(*first, point).total_cmp(&Point3::distance(*second, point))
        })
        .map(|(parameters, _)| *parameters)
}

pub(super) fn blend_surface_parameters_from_grid_for_fit_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    fit_tolerance: f64,
    grid: &[(Point2, Point3)],
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    blend_surface_parameters_from_grid_for_fit_with_section_domain_and_budget(
        index,
        surface,
        point,
        fit_tolerance,
        grid,
        BlendSectionDomain::Canonical,
        geometry_budget,
    )
}

pub(super) fn blend_surface_parameters_from_grid_for_fit_with_source_continuation_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    fit_tolerance: f64,
    grid: &[(Point2, Point3)],
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    blend_surface_parameters_from_grid_for_fit_with_section_domain_and_budget(
        index,
        surface,
        point,
        fit_tolerance,
        grid,
        BlendSectionDomain::SourceContinuation,
        geometry_budget,
    )
}

fn blend_surface_parameters_from_grid_for_fit_with_section_domain_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    fit_tolerance: f64,
    grid: &[(Point2, Point3)],
    section_domain: BlendSectionDomain,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let Some(initial) = closest_blend_surface_grid_parameters(grid, point) else {
        return Ok(None);
    };
    let parameters = refine_blend_surface_parameters_with_section_domain_and_budget(
        index,
        surface,
        point,
        initial,
        0,
        section_domain,
        geometry_budget,
    )?
    .unwrap_or(initial);
    if !section_domain.contains(parameters.v) {
        return Ok(None);
    }
    let Some(candidate) = blend_surface_point_inner_with_index_and_budget(
        index,
        surface,
        parameters.u,
        parameters.v,
        0,
        geometry_budget,
    )?
    else {
        return Ok(None);
    };
    Ok((Point3::distance(candidate, point) <= fit_tolerance).then_some(parameters))
}

/// Refine a blend-surface parameter from a coarse seed.
#[cfg(test)]
pub(crate) fn refine_blend_surface_parameters(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    surface: &SurfaceId,
    point: Point3,
    parameters: Point2,
    depth: usize,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    refine_blend_surface_parameters_with_section_domain_and_budget(
        &index,
        surface,
        point,
        parameters,
        depth,
        BlendSectionDomain::Canonical,
        &geometry_budget,
    )
}

fn refine_blend_surface_parameters_with_section_domain_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    mut parameters: Point2,
    depth: usize,
    section_domain: BlendSectionDomain,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    if depth >= 32 {
        return Ok(None);
    }
    let Some(CircularBlendDefinition { spine, .. }) =
        blend_surface_definition_with_index(index, surface)
    else {
        return Ok(None);
    };
    let u_domain = index
        .curves(spine.as_str(), cadmpeg_ir::index::StandardIndex)
        .and_then(|curve| match curve.geometry.solved() {
            Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
                let degree = usize::try_from(nurbs.degree()).ok()?;
                let count = nurbs.pole_rows().count();
                Some([*nurbs.knots().get(degree)?, *nurbs.knots().get(count)?])
            }
            _ => None,
        });
    if let Some(domain) = u_domain {
        parameters.u = parameters.u.clamp(domain[0], domain[1]);
    }
    let [section_lower, section_upper] = section_domain.bounds();
    parameters.v = parameters.v.clamp(section_lower, section_upper);
    let squared_distance = |candidate: Point3| {
        (candidate.x - point.x).powi(2)
            + (candidate.y - point.y).powi(2)
            + (candidate.z - point.z).powi(2)
    };
    for _ in 0..16 {
        let Some(position) = blend_surface_point_inner_with_index_and_budget(
            index,
            surface,
            parameters.u,
            parameters.v,
            depth + 1,
            geometry_budget,
        )?
        else {
            return Ok(None);
        };
        let residual = Vector3::new(
            position.x - point.x,
            position.y - point.y,
            position.z - point.z,
        );
        let current_distance = squared_distance(position);
        let u_step = parameter_derivative_step(parameters.u, u_domain);
        let derivative =
            |step: f64| -> Result<Option<Vector3>, cadmpeg_core::decode::ResourceLimit> {
                let mut before = parameters;
                let mut after = parameters;
                before.u -= step;
                after.u += step;
                if let Some(domain) = u_domain {
                    before.u = before.u.clamp(domain[0], domain[1]);
                    after.u = after.u.clamp(domain[0], domain[1]);
                }
                let width = after.u - before.u;
                if !width.is_finite() || width == 0.0 {
                    return Ok(None);
                }
                let Some(first) = blend_surface_point_inner_with_index_and_budget(
                    index,
                    surface,
                    before.u,
                    before.v,
                    depth + 1,
                    geometry_budget,
                )?
                else {
                    return Ok(None);
                };
                let Some(second) = blend_surface_point_inner_with_index_and_budget(
                    index,
                    surface,
                    after.u,
                    after.v,
                    depth + 1,
                    geometry_budget,
                )?
                else {
                    return Ok(None);
                };
                Ok(Some(Vector3::new(
                    (second.x - first.x) / width,
                    (second.y - first.y) / width,
                    (second.z - first.z) / width,
                )))
            };
        let du = blend_surface_u_derivative_with_index_and_budget(
            index,
            surface,
            parameters.u,
            parameters.v,
            depth + 1,
            geometry_budget,
        )?;
        let du = if du.is_some() {
            du
        } else {
            derivative(u_step)?
        };
        let Some(du) = du else {
            return Ok(None);
        };
        let Some((_, tangent, first, second, radius)) = blend_surface_frame_with_index_and_budget(
            index,
            surface,
            parameters.u,
            depth + 1,
            geometry_budget,
        )?
        else {
            return Ok(None);
        };
        let alpha = signed_angle(first, second, tangent);
        let radial = rodrigues_rotate(first, tangent, parameters.v * alpha);
        let section_tangent = tangent.cross(radial);
        let dv = Vector3::new(
            radius * alpha * section_tangent.x,
            radius * alpha * section_tangent.y,
            radius * alpha * section_tangent.z,
        );
        let Some((step_u, step_v)) = FiniteVector3::new(du)
            .zip(FiniteVector3::new(dv))
            .and_then(|(du, dv)| least_squares_step(du, dv, residual))
        else {
            break;
        };
        let (step_u, step_v) = (step_u.get(), step_v.get());
        let mut scale = 1.0;
        let mut accepted = None;
        for _ in 0..8 {
            let mut candidate =
                Point2::new(parameters.u - scale * step_u, parameters.v - scale * step_v);
            if let Some(domain) = u_domain {
                candidate.u = candidate.u.clamp(domain[0], domain[1]);
            }
            candidate.v = candidate.v.clamp(section_lower, section_upper);
            if let Some(position) = blend_surface_point_inner_with_index_and_budget(
                index,
                surface,
                candidate.u,
                candidate.v,
                depth + 1,
                geometry_budget,
            )? {
                if squared_distance(position) < current_distance {
                    accepted = Some(candidate);
                    break;
                }
            }
            scale *= 0.5;
        }
        let Some(candidate) = accepted else {
            break;
        };
        let converged = (candidate.u - parameters.u).abs()
            <= EPS_BLEND_EXACT_GEOMETRY * (1.0 + parameters.u.abs())
            && (candidate.v - parameters.v).abs()
                <= EPS_BLEND_EXACT_GEOMETRY * (1.0 + parameters.v.abs());
        parameters = candidate;
        if converged {
            break;
        }
    }
    Ok(Some(parameters))
}

/// Evaluate a decoded carrier through the shared procedural evaluator.
///
/// # Errors
/// Returns the decode policy's resource refusal.
pub fn decoded_surface_point(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &cadmpeg_ir::CadIr,
    surface: &SurfaceId,
    u: f64,
    v: f64,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let budget =
        GeometryWorkBudget::from_context(ctx, super::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK);
    decoded_surface_point_inner_with_budget(&index, surface, u, v, 0, &budget)
}

/// Evaluate the model-space point of one blend surface.
#[cfg(any(test, feature = "test-support"))]
pub fn blend_surface_point(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    surface: &SurfaceId,
    u: f64,
    v: f64,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    blend_surface_point_inner(ctx, ir, surface, u, v, 0)
}

#[cfg(any(test, feature = "test-support"))]
fn blend_surface_point_inner(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    surface: &SurfaceId,
    u: f64,
    v: f64,
    depth: usize,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    blend_surface_point_inner_with_index_and_budget(&index, surface, u, v, depth, &geometry_budget)
}

pub(super) fn blend_surface_point_inner_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    u: f64,
    v: f64,
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    if depth >= 32 {
        return Ok(None);
    }
    if v.to_bits() == 0.0f64.to_bits() {
        if let Some(point) = blend_boundary_point_with_index_and_budget(
            index,
            surface,
            u,
            0,
            depth + 1,
            geometry_budget,
        )? {
            return Ok(Some(point));
        }
    }
    if v.to_bits() == 1.0f64.to_bits() {
        if let Some(point) = blend_boundary_point_with_index_and_budget(
            index,
            surface,
            u,
            1,
            depth + 1,
            geometry_budget,
        )? {
            return Ok(Some(point));
        }
    }
    Ok(
        blend_surface_frame_with_index_and_budget(index, surface, u, depth + 1, geometry_budget)?
            .map(|frame| blend_surface_point_from_frame(frame, v)),
    )
}

/// Ball centre, unit spine tangent, unit contact directions at the `s = 0`
/// and `s = 1` rails, and radius.
type BlendSurfaceFrame = (Point3, Vector3, Vector3, Vector3, f64);

/// A section-ordered frame and the serialized ordinal of the support whose
/// contact is the `s = 0` rail.
type BlendSectionFrame = (BlendSurfaceFrame, usize);

// resource-cap: MAX_BLEND_SURFACE_FRAME_CACHE_ENTRIES = N
const MAX_BLEND_SURFACE_FRAME_CACHE_ENTRIES: usize = 512;
// resource-cap: MAX_BLEND_BOUNDARY_POINT_CACHE_ENTRIES = N
const MAX_BLEND_BOUNDARY_POINT_CACHE_ENTRIES: usize = 512;
// resource-cap: MAX_SURFACE_FIT_CACHE_ENTRIES = N
const MAX_SURFACE_FIT_CACHE_ENTRIES: usize = 4096;
// resource-cap: MAX_BLEND_SECTION_START_CACHE_ENTRIES = N
const MAX_BLEND_SECTION_START_CACHE_ENTRIES: usize = 512;

/// Bitwise equality on cached certificate values (preserving `-0.0 != +0.0`).
trait BitEq {
    fn bit_eq(&self, other: &Self) -> bool;
}

impl BitEq for usize {
    fn bit_eq(&self, other: &Self) -> bool {
        self == other
    }
}

impl BitEq for Point3 {
    fn bit_eq(&self, other: &Self) -> bool {
        self.x.to_bits() == other.x.to_bits()
            && self.y.to_bits() == other.y.to_bits()
            && self.z.to_bits() == other.z.to_bits()
    }
}

impl BitEq for Vector3 {
    fn bit_eq(&self, other: &Self) -> bool {
        self.x.to_bits() == other.x.to_bits()
            && self.y.to_bits() == other.y.to_bits()
            && self.z.to_bits() == other.z.to_bits()
    }
}

/// The parameter of a completed surface fit, or `None` where no parameter
/// fits.
#[derive(Clone, Copy)]
pub(super) struct SurfaceFit(pub(super) Option<FinitePoint2>);

impl BitEq for SurfaceFit {
    fn bit_eq(&self, other: &Self) -> bool {
        let bits = |value: &Self| value.0.map(|point| [point.u, point.v].map(f64::to_bits));
        bits(self) == bits(other)
    }
}

impl BitEq for BlendSectionFrame {
    fn bit_eq(&self, other: &Self) -> bool {
        let ((p, v1, v2, v3, r), ord) = self;
        let ((op, ov1, ov2, ov3, or), oord) = other;
        p.bit_eq(op)
            && v1.bit_eq(ov1)
            && v2.bit_eq(ov2)
            && v3.bit_eq(ov3)
            && r.to_bits() == or.to_bits()
            && ord == oord
    }
}

fn hash_cert_key<T: Hash + ?Sized>(key: &T) -> u64 {
    FastBuildHasher::default().hash_one(key)
}

/// Zero-allocation borrowed lookup key matching an owned certificate key `K`.
trait CertKeyRef<K> {
    fn key_hash(&self) -> u64;
    fn matches(&self, key: &K) -> bool;
    fn into_owned(self) -> K;
}

#[derive(Clone, Copy)]
struct FrameKeyRef<'a>(&'a str, u64, bool);

impl CertKeyRef<FrameKey> for FrameKeyRef<'_> {
    fn key_hash(&self) -> u64 {
        hash_cert_key(&(self.0, self.1, self.2))
    }

    fn matches(&self, key: &FrameKey) -> bool {
        key.0.as_ref() == self.0 && key.1 == self.1 && key.2 == self.2
    }

    fn into_owned(self) -> FrameKey {
        (Arc::from(self.0), self.1, self.2)
    }
}

#[derive(Clone, Copy)]
struct BoundaryPointKeyRef<'a>(&'a str, u64, usize);

impl CertKeyRef<BoundaryPointKey> for BoundaryPointKeyRef<'_> {
    fn key_hash(&self) -> u64 {
        hash_cert_key(&(self.0, self.1, self.2))
    }

    fn matches(&self, key: &BoundaryPointKey) -> bool {
        key.0.as_ref() == self.0 && key.1 == self.1 && key.2 == self.2
    }

    fn into_owned(self) -> BoundaryPointKey {
        (Arc::from(self.0), self.1, self.2)
    }
}

/// A fit of one point to one NURBS surface of the model.
#[derive(Clone, Copy)]
pub(super) struct SurfaceFitQuery<'a> {
    surface: &'a str,
    point: [u64; 3],
    seed: Option<[u64; 2]>,
    tolerance: u64,
}

impl<'a> SurfaceFitQuery<'a> {
    pub(super) fn new(
        surface: &'a SurfaceId,
        point: Point3,
        seed: Option<Point2>,
        tolerance: f64,
    ) -> Self {
        Self {
            surface: surface.as_str(),
            point: [point.x, point.y, point.z].map(f64::to_bits),
            seed: seed.map(|seed| [seed.u, seed.v].map(f64::to_bits)),
            tolerance: tolerance.to_bits(),
        }
    }
}

impl CertKeyRef<SurfaceFitKey> for SurfaceFitQuery<'_> {
    fn key_hash(&self) -> u64 {
        hash_cert_key(&(self.surface, self.point, self.seed, self.tolerance))
    }

    fn matches(&self, key: &SurfaceFitKey) -> bool {
        key.0.as_ref() == self.surface
            && key.1 == self.point
            && key.2 == self.seed
            && key.3 == self.tolerance
    }

    fn into_owned(self) -> SurfaceFitKey {
        (
            Arc::from(self.surface),
            self.point,
            self.seed,
            self.tolerance,
        )
    }
}

impl CertKeyRef<Arc<str>> for &str {
    fn key_hash(&self) -> u64 {
        hash_cert_key(self)
    }

    fn matches(&self, key: &Arc<str>) -> bool {
        key.as_ref() == *self
    }

    fn into_owned(self) -> Arc<str> {
        Arc::from(self)
    }
}

/// One certificate slot in a [`Certificates`] store.
#[derive(Clone)]
struct Slot<K, V> {
    key: K,
    key_hash: u64,
    value: V,
    /// The insertion that created the entry.
    seq: u64,
    /// The write that set the value.
    stamp: u64,
    /// Next slot index in the same hash bucket.
    next: Option<usize>,
}

/// One step of a fork store, in order: a lookup with the stamp of the entry
/// it found, or a write.
#[derive(Clone)]
enum Step<K, V> {
    Lookup(K, Option<u64>),
    Write(K, V),
}

/// Bounded certificates of one kind. The store keeps the `capacity` latest
/// insertions; a rewrite keeps the place of its entry.
///
/// A fork store starts empty over a frozen base. It holds what the fork
/// wrote and records its lookups and writes in order, so that the parent
/// can admit the fork only where the same steps find the same entries in
/// item order.
#[derive(Clone)]
struct Certificates<K, V> {
    capacity: u64,
    slots: Vec<Option<Slot<K, V>>>,
    fifo: VecDeque<usize>,
    buckets: HashMap<u64, usize, FastBuildHasher>,
    /// Insertions so far, the base's included.
    inserted: u64,
    /// Writes so far, the base's included.
    written: u64,
    steps: Vec<Step<K, V>>,
}

impl<K: Clone + Eq + Hash, V: Clone + BitEq> Certificates<K, V> {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: cadmpeg_core::decode::u64_from_index(capacity),
            slots: Vec::new(),
            fifo: VecDeque::new(),
            buckets: HashMap::with_hasher(FastBuildHasher::default()),
            inserted: 0,
            written: 0,
            steps: Vec::new(),
        }
    }

    /// An empty fork store over `base`.
    fn fork(base: &Self) -> Self {
        Self {
            capacity: base.capacity,
            slots: Vec::new(),
            fifo: VecDeque::new(),
            buckets: HashMap::with_hasher(FastBuildHasher::default()),
            inserted: base.inserted,
            written: base.written,
            steps: Vec::new(),
        }
    }

    /// Whether a store of `capacity` still holds the entry of insertion
    /// `seq` after `inserted` insertions.
    fn holds(capacity: u64, seq: u64, inserted: u64) -> bool {
        seq.checked_add(capacity)
            .is_none_or(|last_held| last_held >= inserted)
    }

    /// The entry matching `(key_hash, matches)` that the store holds after
    /// `inserted` insertions.
    fn find_slot_index(
        &self,
        inserted: u64,
        key_hash: u64,
        matches: impl Fn(&K) -> bool,
    ) -> Option<usize> {
        let mut current = self.buckets.get(&key_hash).copied();
        while let Some(idx) = current {
            let slot = self.slots[idx].as_ref()?;
            if slot.key_hash == key_hash
                && Self::holds(self.capacity, slot.seq, inserted)
                && matches(&slot.key)
            {
                return Some(idx);
            }
            current = slot.next;
        }
        None
    }

    fn find_slot(
        &self,
        inserted: u64,
        key_hash: u64,
        matches: impl Fn(&K) -> bool,
    ) -> Option<&Slot<K, V>> {
        let idx = self.find_slot_index(inserted, key_hash, matches)?;
        self.slots[idx].as_ref()
    }

    fn get<Q: CertKeyRef<K> + Copy>(&mut self, base: Option<&Self>, key: Q) -> Option<V> {
        let key_hash = key.key_hash();
        let found = self
            .find_slot(self.inserted, key_hash, |candidate| key.matches(candidate))
            .or_else(|| {
                base.and_then(|base| {
                    base.find_slot(self.inserted, key_hash, |candidate| key.matches(candidate))
                })
            })
            .map(|entry| (entry.stamp, entry.value.clone()));
        if base.is_some() {
            let stamp = found.as_ref().map(|(stamp, _)| *stamp);
            self.steps.push(Step::Lookup(key.into_owned(), stamp));
        }
        found.map(|(_, value)| value)
    }

    fn unlink_slot(&mut self, evict_idx: usize) {
        let Some(evict_slot) = self.slots[evict_idx].take() else {
            return;
        };
        let evict_hash = evict_slot.key_hash;
        let evict_next = evict_slot.next;
        let Some(&head) = self.buckets.get(&evict_hash) else {
            return;
        };
        if head == evict_idx {
            match evict_next {
                None => {
                    self.buckets.remove(&evict_hash);
                }
                Some(next_idx) => {
                    if let Some(bucket) = self.buckets.get_mut(&evict_hash) {
                        *bucket = next_idx;
                    }
                }
            }
            return;
        }
        let mut cur = head;
        while let Some(next) = self.slots[cur].as_ref().and_then(|slot| slot.next) {
            if next == evict_idx {
                if let Some(slot) = self.slots[cur].as_mut() {
                    slot.next = evict_next;
                }
                break;
            }
            cur = next;
        }
    }

    fn insert(&mut self, base: Option<&Self>, key: K, value: V) {
        let key_hash = hash_cert_key(&key);
        let inserted = self.inserted;
        if let Some(slot_idx) =
            self.find_slot_index(inserted, key_hash, |candidate| *candidate == key)
        {
            if self.slots[slot_idx]
                .as_ref()
                .is_some_and(|entry| entry.value.bit_eq(&value))
            {
                return;
            }
            self.written += 1;
            let stamp = self.written;
            if base.is_some() {
                self.steps.push(Step::Write(key, value.clone()));
            }
            if let Some(entry) = self.slots[slot_idx].as_mut() {
                entry.value = value;
                entry.stamp = stamp;
            }
            return;
        }
        let base_match = base
            .and_then(|base| base.find_slot(inserted, key_hash, |candidate| *candidate == key))
            .map(|entry| (entry.seq, entry.stamp, entry.value.bit_eq(&value)));
        if let Some((_, base_stamp, true)) = base_match {
            // Idempotent rewrite of a base entry: keep stamp and written
            // unchanged and record a read-only dependency on that base stamp
            // instead of a no-op write.
            self.steps.push(Step::Lookup(key, Some(base_stamp)));
            return;
        }
        self.written += 1;
        let stamp = self.written;
        if base.is_some() {
            self.steps.push(Step::Write(key.clone(), value.clone()));
        }
        let mut reused_idx = None;
        let seq = match base_match {
            Some((seq, _, _)) => seq,
            None => {
                if base.is_none()
                    && self.capacity > 0
                    && cadmpeg_core::decode::u64_from_index(self.fifo.len()) == self.capacity
                {
                    if let Some(evict_idx) = self.fifo.pop_front() {
                        self.unlink_slot(evict_idx);
                        reused_idx = Some(evict_idx);
                    }
                }
                self.inserted += 1;
                self.inserted - 1
            }
        };
        if self.capacity == 0 && base.is_none() {
            return;
        }
        let idx = match reused_idx {
            Some(idx) => idx,
            None => {
                let idx = self.slots.len();
                self.slots.push(None);
                idx
            }
        };
        let head = self.buckets.insert(key_hash, idx);
        self.slots[idx] = Some(Slot {
            key,
            key_hash,
            value,
            seq,
            stamp,
            next: head,
        });
        if base.is_none() {
            self.fifo.push_back(idx);
        }
    }

    /// Whether the steps of `fork`, a fork store over a base with
    /// `base_written` writes, find the same entries when they run on this
    /// store.
    fn admits(&self, fork: &Self, base_written: u64) -> bool {
        let mut inserted = self.inserted;
        let mut written = base_written;
        let mut fork_entries =
            HashMap::<&K, (u64, u64), FastBuildHasher>::with_hasher(FastBuildHasher::default());
        for step in &fork.steps {
            let (Step::Lookup(key, _) | Step::Write(key, _)) = step;
            let found = match fork_entries.get(key) {
                Some(&(seq, stamp)) => {
                    Self::holds(self.capacity, seq, inserted).then_some((seq, stamp))
                }
                None => self
                    .find_slot(inserted, hash_cert_key(key), |candidate| candidate == key)
                    .map(|entry| (entry.seq, entry.stamp)),
            };
            match step {
                Step::Lookup(_, seen) => {
                    if found.map(|(_, stamp)| stamp) != *seen {
                        return false;
                    }
                }
                Step::Write(..) => {
                    written += 1;
                    let seq = found.map_or_else(
                        || {
                            inserted += 1;
                            inserted - 1
                        },
                        |(seq, _)| seq,
                    );
                    fork_entries.insert(key, (seq, written));
                }
            }
        }
        true
    }

    /// Make the writes of an admitted fork store, in their order.
    fn absorb(&mut self, fork: Self) {
        for step in fork.steps {
            if let Step::Write(key, value) = step {
                self.insert(None, key, value);
            }
        }
    }

    fn clear(&mut self) {
        self.slots.clear();
        self.fifo.clear();
        self.buckets.clear();
    }

    fn has_writes(&self) -> bool {
        self.steps
            .iter()
            .any(|step| matches!(step, Step::Write(..)))
    }
}

/// A frame certificate key: blend, spine parameter bits, and contact policy.
type FrameKey = (Arc<str>, u64, bool);
/// A boundary point certificate key: blend, spine parameter bits, and
/// boundary.
type BoundaryPointKey = (Arc<str>, u64, usize);
/// A surface fit key: surface, point bits, seed bits, and tolerance bits.
type SurfaceFitKey = (Arc<str>, [u64; 3], Option<[u64; 2]>, u64);

/// The settled rail order of one blend.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SettledRailOrder {
    /// The serialized ordinal of the `s = 0` support.
    Read(usize),
    /// No section at the stations evaluates, or two sections disagree.
    Unread,
}

/// Bounded certificates for deterministic blend-geometry evaluations and
/// surface fits.
///
/// Entries belong to one [`GeometryWorkBudget`] and are valid only while its
/// model index is unchanged. Failed blend evaluations are not retained because
/// a later contact seed or route may produce a valid witness.
///
/// A fork cache reads a frozen cache and records its reads and writes; see
/// [`BlendSurfaceFrameCache::admits`].
pub(super) struct BlendSurfaceFrameCache {
    frames: Arc<Certificates<FrameKey, BlendSectionFrame>>,
    boundary_points: Arc<Certificates<BoundaryPointKey, Point3>>,
    /// The `s = 0` support ordinal of each blend at its last evaluated
    /// section. A blend keeps one rail order along its spine.
    section_starts: Arc<Certificates<Arc<str>, usize>>,
    surface_fits: Arc<Certificates<SurfaceFitKey, SurfaceFit>>,
    /// Blends whose rail order was read by assumption. Clearing the
    /// certificates keeps this record.
    section_orders_assumed: BTreeSet<String>,
    /// The rail orders each blend read from its sections, as serialized
    /// ordinals of the `s = 0` support. Clearing the certificates keeps this
    /// record.
    section_orders_read: BTreeMap<String, BTreeSet<usize>>,
    /// The settled rail order of each blend.
    settled_section_starts: Arc<BTreeMap<Arc<str>, SettledRailOrder>>,
    /// Blend surfaces with at least one cached certificate or settled rail order.
    warm_surfaces: Arc<HashSet<Arc<str>, FastBuildHasher>>,
    /// The frozen cache a fork cache reads.
    base: Option<Arc<BlendSurfaceFrameCache>>,
    /// The settled rail orders a fork cache read from its base.
    settled_reads: Vec<(Arc<str>, Option<SettledRailOrder>)>,
}

impl Default for BlendSurfaceFrameCache {
    fn default() -> Self {
        Self {
            frames: Arc::new(Certificates::new(MAX_BLEND_SURFACE_FRAME_CACHE_ENTRIES)),
            boundary_points: Arc::new(Certificates::new(MAX_BLEND_BOUNDARY_POINT_CACHE_ENTRIES)),
            section_starts: Arc::new(Certificates::new(MAX_BLEND_SECTION_START_CACHE_ENTRIES)),
            surface_fits: Arc::new(Certificates::new(MAX_SURFACE_FIT_CACHE_ENTRIES)),
            section_orders_assumed: BTreeSet::new(),
            section_orders_read: BTreeMap::new(),
            settled_section_starts: Arc::new(BTreeMap::new()),
            warm_surfaces: Arc::new(HashSet::with_hasher(FastBuildHasher::default())),
            base: None,
            settled_reads: Vec::new(),
        }
    }
}

impl BlendSurfaceFrameCache {
    /// The certificates of this cache for fork caches to read; `None` for a
    /// fork cache.
    pub(super) fn frozen(&self) -> Option<Arc<Self>> {
        self.base.is_none().then(|| {
            Arc::new(Self {
                frames: Arc::clone(&self.frames),
                boundary_points: Arc::clone(&self.boundary_points),
                section_starts: Arc::clone(&self.section_starts),
                surface_fits: Arc::clone(&self.surface_fits),
                section_orders_assumed: BTreeSet::new(),
                section_orders_read: BTreeMap::new(),
                settled_section_starts: Arc::clone(&self.settled_section_starts),
                warm_surfaces: Arc::clone(&self.warm_surfaces),
                base: None,
                settled_reads: Vec::new(),
            })
        })
    }

    /// An empty fork cache over `base`.
    pub(super) fn fork(base: &Arc<Self>) -> Self {
        Self {
            frames: Arc::new(Certificates::fork(&base.frames)),
            boundary_points: Arc::new(Certificates::fork(&base.boundary_points)),
            section_starts: Arc::new(Certificates::fork(&base.section_starts)),
            surface_fits: Arc::new(Certificates::fork(&base.surface_fits)),
            section_orders_assumed: BTreeSet::new(),
            section_orders_read: BTreeMap::new(),
            settled_section_starts: Arc::new(BTreeMap::new()),
            warm_surfaces: Arc::new(HashSet::with_hasher(FastBuildHasher::default())),
            base: Some(Arc::clone(base)),
            settled_reads: Vec::new(),
        }
    }

    fn mark_warm(&mut self, surface: &Arc<str>) {
        if !self.warm_surfaces.contains(surface.as_ref()) {
            Arc::make_mut(&mut self.warm_surfaces).insert(Arc::clone(surface));
        }
    }

    /// Whether every read of the fork cache `fork` gives the same answer
    /// from this cache, when this cache stands where the fork's base stood
    /// in item order. The base of `fork` must be frozen from this cache.
    pub(super) fn admits(&self, fork: &Self) -> bool {
        let Some(base) = fork.base.as_deref() else {
            return false;
        };
        self.frames.admits(&fork.frames, base.frames.written)
            && self
                .boundary_points
                .admits(&fork.boundary_points, base.boundary_points.written)
            && self
                .section_starts
                .admits(&fork.section_starts, base.section_starts.written)
            && self
                .surface_fits
                .admits(&fork.surface_fits, base.surface_fits.written)
            && fork.settled_reads.iter().all(|(surface, seen)| {
                self.settled_section_starts.get(surface.as_ref()).copied() == *seen
            })
    }

    /// Make the writes of an admitted fork cache.
    pub(super) fn absorb(&mut self, fork: Self) {
        if fork.frames.has_writes() {
            for step in &fork.frames.steps {
                if let Step::Write((surface, ..), _) = step {
                    self.mark_warm(surface);
                }
            }
            let frames = Arc::try_unwrap(fork.frames).unwrap_or_else(|arc| (*arc).clone());
            Arc::make_mut(&mut self.frames).absorb(frames);
        }
        if fork.boundary_points.has_writes() {
            for step in &fork.boundary_points.steps {
                if let Step::Write((surface, ..), _) = step {
                    self.mark_warm(surface);
                }
            }
            let boundary_points =
                Arc::try_unwrap(fork.boundary_points).unwrap_or_else(|arc| (*arc).clone());
            Arc::make_mut(&mut self.boundary_points).absorb(boundary_points);
        }
        if fork.section_starts.has_writes() {
            for step in &fork.section_starts.steps {
                if let Step::Write(surface, _) = step {
                    self.mark_warm(surface);
                }
            }
            let section_starts =
                Arc::try_unwrap(fork.section_starts).unwrap_or_else(|arc| (*arc).clone());
            Arc::make_mut(&mut self.section_starts).absorb(section_starts);
        }
        if fork.surface_fits.has_writes() {
            let surface_fits =
                Arc::try_unwrap(fork.surface_fits).unwrap_or_else(|arc| (*arc).clone());
            Arc::make_mut(&mut self.surface_fits).absorb(surface_fits);
        }
        if !fork.settled_section_starts.is_empty() {
            for surface in fork.settled_section_starts.keys() {
                self.mark_warm(surface);
            }
            let settled =
                Arc::try_unwrap(fork.settled_section_starts).unwrap_or_else(|arc| (*arc).clone());
            Arc::make_mut(&mut self.settled_section_starts).extend(settled);
        }
        self.section_orders_assumed
            .extend(fork.section_orders_assumed);
        self.extend_section_orders_read(fork.section_orders_read);
    }

    fn get(
        &mut self,
        surface: &SurfaceId,
        parameter: f64,
        allow_offset_contact: bool,
    ) -> Option<BlendSectionFrame> {
        let base = self.base.as_deref().map(|base| base.frames.as_ref());
        let bits = parameter.to_bits();
        Arc::make_mut(&mut self.frames).get(
            base,
            FrameKeyRef(surface.as_str(), bits, allow_offset_contact),
        )
    }

    fn remember(
        &mut self,
        surface: &SurfaceId,
        parameter: f64,
        allow_offset_contact: bool,
        frame: BlendSectionFrame,
    ) {
        let key: Arc<str> = Arc::from(surface.as_str());
        if self.base.is_none() {
            self.mark_warm(&key);
        }
        let base = self.base.as_deref().map(|base| base.frames.as_ref());
        Arc::make_mut(&mut self.frames).insert(
            base,
            (key, parameter.to_bits(), allow_offset_contact),
            frame,
        );
    }

    fn get_boundary_point(
        &mut self,
        surface: &SurfaceId,
        parameter: f64,
        boundary: usize,
    ) -> Option<Point3> {
        let base = self
            .base
            .as_deref()
            .map(|base| base.boundary_points.as_ref());
        let bits = parameter.to_bits();
        Arc::make_mut(&mut self.boundary_points)
            .get(base, BoundaryPointKeyRef(surface.as_str(), bits, boundary))
    }

    fn remember_boundary_point(
        &mut self,
        surface: &SurfaceId,
        parameter: f64,
        boundary: usize,
        point: Point3,
    ) {
        let key: Arc<str> = Arc::from(surface.as_str());
        if self.base.is_none() {
            self.mark_warm(&key);
        }
        let base = self
            .base
            .as_deref()
            .map(|base| base.boundary_points.as_ref());
        Arc::make_mut(&mut self.boundary_points).insert(
            base,
            (key, parameter.to_bits(), boundary),
            point,
        );
    }

    pub(super) fn surface_fit(&mut self, query: SurfaceFitQuery<'_>) -> Option<SurfaceFit> {
        let base = self.base.as_deref().map(|base| base.surface_fits.as_ref());
        Arc::make_mut(&mut self.surface_fits).get(base, query)
    }

    pub(super) fn remember_surface_fit(&mut self, query: SurfaceFitQuery<'_>, fit: SurfaceFit) {
        let base = self.base.as_deref().map(|base| base.surface_fits.as_ref());
        Arc::make_mut(&mut self.surface_fits).insert(base, query.into_owned(), fit);
    }

    fn section_start(&mut self, surface: &SurfaceId) -> Option<usize> {
        let base = self
            .base
            .as_deref()
            .map(|base| base.section_starts.as_ref());
        Arc::make_mut(&mut self.section_starts).get(base, surface.as_str())
    }

    pub(super) fn has_surface_warm(&self, surface: &SurfaceId) -> bool {
        self.warm_surfaces.contains(surface.as_str())
    }

    fn remember_section_start(&mut self, surface: &SurfaceId, start: usize) {
        self.note_section_order_read(surface, start);
        let key: Arc<str> = Arc::from(surface.as_str());
        if self.base.is_none() {
            self.mark_warm(&key);
        }
        let base = self
            .base
            .as_deref()
            .map(|base| base.section_starts.as_ref());
        Arc::make_mut(&mut self.section_starts).insert(base, key, start);
    }

    pub(super) fn settled_section_start(
        &mut self,
        surface: &SurfaceId,
    ) -> Option<SettledRailOrder> {
        if let Some(settled) = self.settled_section_starts.get(surface.as_str()) {
            return Some(*settled);
        }
        let base = self.base.as_deref()?;
        let settled = base.settled_section_starts.get(surface.as_str()).copied();
        self.settled_reads
            .push((Arc::from(surface.as_str()), settled));
        settled
    }

    pub(super) fn settle_section_start(&mut self, surface: &SurfaceId, settled: SettledRailOrder) {
        let key: Arc<str> = Arc::from(surface.as_str());
        if self.base.is_none() {
            self.mark_warm(&key);
        }
        Arc::make_mut(&mut self.settled_section_starts).insert(key, settled);
    }

    fn note_section_order_read(&mut self, surface: &SurfaceId, start: usize) {
        self.section_orders_read
            .entry(surface.as_str().to_owned())
            .or_default()
            .insert(start);
    }

    /// Take the rail orders each blend read from its sections.
    pub(super) fn take_section_orders_read(&mut self) -> BTreeMap<String, BTreeSet<usize>> {
        std::mem::take(&mut self.section_orders_read)
    }

    /// Record the rail orders another cache read.
    pub(super) fn extend_section_orders_read(&mut self, read: BTreeMap<String, BTreeSet<usize>>) {
        for (surface, starts) in read {
            self.section_orders_read
                .entry(surface)
                .or_default()
                .extend(starts);
        }
    }

    /// Take the blends whose rail order was read by assumption.
    pub(super) fn take_section_orders_assumed(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.section_orders_assumed)
    }

    /// Record the blends whose rail order another cache read by assumption.
    pub(super) fn extend_section_orders_assumed(&mut self, assumed: BTreeSet<String>) {
        self.section_orders_assumed.extend(assumed);
    }

    pub(super) fn clear(&mut self) {
        Arc::make_mut(&mut self.frames).clear();
        Arc::make_mut(&mut self.boundary_points).clear();
        Arc::make_mut(&mut self.section_starts).clear();
        Arc::make_mut(&mut self.surface_fits).clear();
        Arc::make_mut(&mut self.settled_section_starts).clear();
        Arc::make_mut(&mut self.warm_surfaces).clear();
    }
}

// resource-cap: MAX_BLEND_CONTACT_SEEDS = N
const MAX_BLEND_CONTACT_SEEDS: usize = 8;

struct BlendContactSeed {
    support: String,
    spine: String,
    parameter: f64,
    offset_surface: String,
    parameters: Point2,
}

/// Bounded chart seeds for one continuous pcurve transfer.
///
/// Seeds are scoped by the target support, its spine, and the offset carrier.
/// Keeping a small nearest-parameter set makes adaptive endpoint and midpoint
/// sampling local without allowing a model-wide cache to select a branch from
/// an unrelated intersection.
#[derive(Default)]
pub(crate) struct BlendContactSeedCache {
    entries: Vec<BlendContactSeed>,
}

impl BlendContactSeedCache {
    fn seed_for(
        &self,
        support: &SurfaceId,
        spine: &CurveId,
        parameter: f64,
        offset_surface: &SurfaceId,
    ) -> Option<Point2> {
        self.entries
            .iter()
            .filter(|seed| {
                seed.support == support.as_str()
                    && seed.spine == spine.as_str()
                    && seed.offset_surface == offset_surface.as_str()
                    && seed.parameter.is_finite()
            })
            .min_by(|first, second| {
                (first.parameter - parameter)
                    .abs()
                    .total_cmp(&(second.parameter - parameter).abs())
            })
            .map(|seed| seed.parameters)
    }

    fn remember(&mut self, seed: BlendContactSeed) {
        if let Some(existing) = self.entries.iter_mut().find(|existing| {
            existing.support == seed.support
                && existing.spine == seed.spine
                && existing.offset_surface == seed.offset_surface
                && existing.parameter.to_bits() == seed.parameter.to_bits()
        }) {
            *existing = seed;
            return;
        }
        if self.entries.len() < MAX_BLEND_CONTACT_SEEDS {
            self.entries.push(seed);
            return;
        }
        let Some(replacement) = self
            .entries
            .iter()
            .enumerate()
            .max_by(|(_, first), (_, second)| {
                (first.parameter - seed.parameter)
                    .abs()
                    .total_cmp(&(second.parameter - seed.parameter).abs())
            })
            .map(|(index, _)| index)
        else {
            return;
        };
        self.entries[replacement] = seed;
    }
}

fn blend_surface_point_from_frame(
    (center, tangent, first, second, radius): BlendSurfaceFrame,
    v: f64,
) -> Point3 {
    let alpha = signed_angle(first, second, tangent);
    let radial = rodrigues_rotate(first, tangent, v * alpha);
    Point3::new(
        center.x + radius * radial.x,
        center.y + radius * radial.y,
        center.z + radius * radial.z,
    )
}

/// Evaluate the u derivative of one blend surface.
#[cfg(test)]
pub(crate) fn blend_surface_u_derivative(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    surface: &SurfaceId,
    u: f64,
    v: f64,
    depth: usize,
) -> Result<Option<Vector3>, cadmpeg_core::decode::ResourceLimit> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    blend_surface_u_derivative_with_index_and_budget(&index, surface, u, v, depth, &geometry_budget)
}

fn blend_surface_u_derivative_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    u: f64,
    v: f64,
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Vector3>, cadmpeg_core::decode::ResourceLimit> {
    if depth >= 32 {
        return Ok(None);
    }
    let Some(CircularBlendDefinition {
        supports,
        spine,
        radius,
        ..
    }) = blend_surface_definition_with_index(index, surface)
    else {
        return Ok(None);
    };
    let Some(carrier) = index.curves(spine.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    let Some(center) = cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
            .within_work_slice(geometry_budget, |admission| {
                cadmpeg_ir::eval::decode::curve_point(admission, &carrier.geometry, u)
            }),
    )?
    else {
        return Ok(None);
    };
    let Some(velocity) = cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
            .within_work_slice(geometry_budget, |admission| {
                cadmpeg_ir::eval::decode::curve_tangent(admission, &carrier.geometry, u)
            }),
    )?
    else {
        return Ok(None);
    };
    let Some(acceleration) = cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
            .within_work_slice(geometry_budget, |admission| {
                cadmpeg_ir::eval::curve_second_derivative(admission, &carrier.geometry, u)
            }),
    )?
    else {
        return Ok(None);
    };
    let speed = velocity.norm();
    if !speed.is_finite() || speed == 0.0 {
        return Ok(None);
    }
    let tangent = Vector3::new(velocity.x / speed, velocity.y / speed, velocity.z / speed);
    let tangential_acceleration = tangent.dot(acceleration.get());
    let tangent_derivative = Vector3::new(
        (acceleration.x - tangential_acceleration * tangent.x) / speed,
        (acceleration.y - tangential_acceleration * tangent.y) / speed,
        (acceleration.z - tangential_acceleration * tangent.z) / speed,
    );
    let contact_context = BlendContactDerivativeContext {
        index,
        spine,
        parameter: u,
        center: center.get(),
        center_derivative: velocity.get(),
        radius,
        depth: depth + 1,
    };
    let Some((first, first_derivative)) =
        contact_context.direction_derivative(supports[0], geometry_budget)?
    else {
        return Ok(None);
    };
    let Some((second, second_derivative)) =
        contact_context.direction_derivative(supports[1], geometry_budget)?
    else {
        return Ok(None);
    };
    let ((first, first_derivative), (second, second_derivative)) =
        if section_start_support(first, second, tangent) == 0 {
            ((first, first_derivative), (second, second_derivative))
        } else {
            ((second, second_derivative), (first, first_derivative))
        };

    let cross = first.cross(second);
    let cosine = first.dot(second);
    let sine = cross.dot(tangent);
    let cosine_derivative = first_derivative.dot(second) + first.dot(second_derivative);
    let cross_derivative = first_derivative.cross(second) + first.cross(second_derivative);
    let sine_derivative = cross_derivative.dot(tangent) + cross.dot(tangent_derivative);
    let angle_denominator = cosine * cosine + sine * sine;
    if !angle_denominator.is_finite() || angle_denominator == 0.0 {
        return Ok(None);
    }
    let alpha = sine.atan2(cosine);
    let alpha_derivative =
        (cosine * sine_derivative - sine * cosine_derivative) / angle_denominator;
    let theta = v * alpha;
    let theta_derivative = v * alpha_derivative;
    let theta_cosine = theta.cos();
    let theta_sine = theta.sin();
    let tangent_cross_first = tangent.cross(first);
    let tangent_cross_first_derivative =
        tangent_derivative.cross(first) + tangent.cross(first_derivative);
    let tangent_dot_first = tangent.dot(first);
    let tangent_dot_first_derivative =
        tangent_derivative.dot(first) + tangent.dot(first_derivative);
    let radial_component = |first: f64,
                            first_derivative: f64,
                            tangent_cross_first: f64,
                            tangent_cross_first_derivative: f64,
                            tangent: f64,
                            tangent_derivative: f64| {
        first_derivative * theta_cosine - first * theta_sine * theta_derivative
            + tangent_cross_first_derivative * theta_sine
            + tangent_cross_first * theta_cosine * theta_derivative
            + tangent_derivative * tangent_dot_first * (1.0 - theta_cosine)
            + tangent * tangent_dot_first_derivative * (1.0 - theta_cosine)
            + tangent * tangent_dot_first * theta_sine * theta_derivative
    };
    let radial_derivative = Vector3::new(
        radial_component(
            first.x,
            first_derivative.x,
            tangent_cross_first.x,
            tangent_cross_first_derivative.x,
            tangent.x,
            tangent_derivative.x,
        ),
        radial_component(
            first.y,
            first_derivative.y,
            tangent_cross_first.y,
            tangent_cross_first_derivative.y,
            tangent.y,
            tangent_derivative.y,
        ),
        radial_component(
            first.z,
            first_derivative.z,
            tangent_cross_first.z,
            tangent_cross_first_derivative.z,
            tangent.z,
            tangent_derivative.z,
        ),
    );
    Ok(Some(Vector3::new(
        velocity.x + radius * radial_derivative.x,
        velocity.y + radius * radial_derivative.y,
        velocity.z + radius * radial_derivative.z,
    )))
}

struct BlendContactDerivativeContext<'index, 'a> {
    index: &'index cadmpeg_ir::index::ModelIndex<'a>,
    spine: &'index CurveId,
    parameter: f64,
    center: Point3,
    center_derivative: Vector3,
    radius: f64,
    depth: usize,
}

impl BlendContactDerivativeContext<'_, '_> {
    fn direction_derivative(
        &self,
        support: &SurfaceId,
        geometry_budget: &GeometryWorkBudget<'_>,
    ) -> Result<Option<(Vector3, Vector3)>, cadmpeg_core::decode::ResourceLimit> {
        if self.depth >= 32 {
            return Ok(None);
        }
        let Some(pcurve) = spine_contact_pcurve_with_index(
            self.index,
            support,
            self.spine,
            self.radius,
            self.depth + 1,
            geometry_budget.ctx,
        )?
        else {
            return Ok(None);
        };
        let Some(uv) = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
            geometry_budget.ctx,
            pcurve,
            self.parameter,
        ))?
        else {
            return Ok(None);
        };
        let Some(uv_derivative) = cadmpeg_ir::eval::finite_or_refusal(pcurve_tangent(
            geometry_budget.ctx,
            pcurve,
            self.parameter,
        ))?
        else {
            return Ok(None);
        };
        let Some(support) = cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                .within_work_slice(geometry_budget, |admission| {
                    model_surface_partials_by_id(admission, self.index, support, uv.u, uv.v)
                }),
        )?
        else {
            return Ok(None);
        };
        let support = support.into_raw();
        let contact_derivative = Vector3::new(
            support.du.x * uv_derivative.u + support.dv.x * uv_derivative.v,
            support.du.y * uv_derivative.u + support.dv.y * uv_derivative.v,
            support.du.z * uv_derivative.u + support.dv.z * uv_derivative.v,
        );
        let offset = Vector3::new(
            support.point.x - self.center.x,
            support.point.y - self.center.y,
            support.point.z - self.center.z,
        );
        let magnitude = offset.norm();
        if !magnitude.is_finite() || magnitude == 0.0 {
            return Ok(None);
        }
        let direction = Vector3::new(
            offset.x / magnitude,
            offset.y / magnitude,
            offset.z / magnitude,
        );
        let offset_derivative = Vector3::new(
            contact_derivative.x - self.center_derivative.x,
            contact_derivative.y - self.center_derivative.y,
            contact_derivative.z - self.center_derivative.z,
        );
        let radial_derivative = direction.dot(offset_derivative);
        let direction_derivative = Vector3::new(
            (offset_derivative.x - radial_derivative * direction.x) / magnitude,
            (offset_derivative.y - radial_derivative * direction.y) / magnitude,
            (offset_derivative.z - radial_derivative * direction.z) / magnitude,
        );
        Ok(Some((direction, direction_derivative)))
    }
}

fn blend_surface_frame_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    u: f64,
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<BlendSurfaceFrame>, cadmpeg_core::decode::ResourceLimit> {
    let mut contact_seeds = BlendContactSeedCache::default();
    blend_surface_frame_with_index_and_budget_and_options(
        index,
        surface,
        u,
        depth,
        false,
        &mut contact_seeds,
        geometry_budget,
    )
}

fn blend_surface_frame_with_index_and_budget_and_options(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    u: f64,
    depth: usize,
    allow_offset_contact: bool,
    contact_seeds: &mut BlendContactSeedCache,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<BlendSurfaceFrame>, cadmpeg_core::decode::ResourceLimit> {
    Ok(blend_section_frame_with_index_and_budget_and_options(
        index,
        surface,
        u,
        depth,
        allow_offset_contact,
        contact_seeds,
        geometry_budget,
    )?
    .map(|(frame, _)| frame))
}

/// The serialized ordinal of the support whose contact is the `s = 0` rail
/// at spine parameter `u`. Where a contact does not evaluate at `u`, the
/// blend takes its settled rail order ([`settled_blend_rail_start`]), else
/// the rail order of its last evaluated section, so that every lane of one
/// blend takes one rail order. A blend with no evaluated section takes the
/// rail on its first serialized support, and the cache records that
/// assumption.
fn blend_section_start_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    u: f64,
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<usize, cadmpeg_core::decode::ResourceLimit> {
    let mut contact_seeds = BlendContactSeedCache::default();
    for allow_offset_contact in [false, true] {
        if let Some((_, start)) = blend_section_frame_with_index_and_budget_and_options(
            index,
            surface,
            u,
            depth,
            allow_offset_contact,
            &mut contact_seeds,
            geometry_budget,
        )? {
            return Ok(start);
        }
    }
    let settled = geometry_budget
        .blend_frame_cache()
        .borrow_mut()
        .settled_section_start(surface);
    let settled = match settled {
        Some(SettledRailOrder::Read(start)) => Some(start),
        Some(SettledRailOrder::Unread) => None,
        None => {
            let settled = settled_blend_rail_start(index, surface, depth + 1, geometry_budget.ctx)?;
            geometry_budget
                .blend_frame_cache()
                .borrow_mut()
                .settle_section_start(
                    surface,
                    settled.map_or(SettledRailOrder::Unread, SettledRailOrder::Read),
                );
            settled
        }
    };
    let mut cache = geometry_budget.blend_frame_cache().borrow_mut();
    if let Some(start) = settled {
        cache.note_section_order_read(surface, start);
    }
    Ok(settled
        .or_else(|| cache.section_start(surface))
        .unwrap_or_else(|| {
            cache
                .section_orders_assumed
                .insert(surface.as_str().to_owned());
            0
        }))
}

/// The section boundary `s` of the rail on the support with serialized
/// `ordinal` at spine parameter `u`.
pub(super) fn blend_support_section_boundary_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    ordinal: usize,
    u: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<f64, cadmpeg_core::decode::ResourceLimit> {
    let start = blend_section_start_with_index_and_budget(index, surface, u, 0, geometry_budget)?;
    Ok(if ordinal == start { 0.0 } else { 1.0 })
}

/// The serialized ordinal of the support whose contact is the `s = 0` rail.
/// The section arc from that contact to the other one turns against the
/// spine tangent, so `Pu × Pv` points away from the ball centre.
fn section_start_support(first: Vector3, second: Vector3, tangent: Vector3) -> usize {
    usize::from(first.cross(second).dot(tangent) > 0.0)
}

fn blend_section_frame_with_index_and_budget_and_options(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    u: f64,
    depth: usize,
    allow_offset_contact: bool,
    contact_seeds: &mut BlendContactSeedCache,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<BlendSectionFrame>, cadmpeg_core::decode::ResourceLimit> {
    if depth >= 32 {
        return Ok(None);
    }
    if !allow_offset_contact {
        let cached =
            geometry_budget
                .blend_frame_cache()
                .borrow_mut()
                .get(surface, u, allow_offset_contact);
        if cached.is_some() {
            return Ok(cached);
        }
    }
    let frame = (|| -> Result<Option<BlendSectionFrame>, cadmpeg_core::decode::ResourceLimit> {
        let Some(CircularBlendDefinition {
            supports,
            spine,
            radius,
            ..
        }) = blend_surface_definition_with_index(index, surface)
        else {
            return Ok(None);
        };
        let Some(center) =
            model_curve_point_with_index_and_budget(index, spine, u, geometry_budget)?
        else {
            return Ok(None);
        };
        let Some(tangent) =
            model_curve_tangent_with_index_and_budget(index, spine, u, geometry_budget)?
        else {
            return Ok(None);
        };
        let mut directions = [None, None];
        for (ordinal, direction) in directions.iter_mut().enumerate() {
            let Some(unit) = section_contact_direction_with_index_and_budget(
                index,
                &BallContactQuery {
                    support: supports[ordinal],
                    spine,
                    parameter: u,
                    center,
                    radius,
                },
                depth + 1,
                allow_offset_contact,
                contact_seeds,
                geometry_budget,
            )?
            else {
                return Ok(None);
            };
            *direction = Some(unit);
        }
        let [Some(first), Some(second)] = directions else {
            return Ok(None);
        };
        let start = section_start_support(first, second, tangent);
        let (first, second) = if start == 0 {
            (first, second)
        } else {
            (second, first)
        };
        Ok(Some(((center, tangent, first, second, radius), start)))
    })()?;
    if let Some((_, start)) = frame {
        geometry_budget
            .blend_frame_cache()
            .borrow_mut()
            .remember_section_start(surface, start);
    }
    if !allow_offset_contact {
        if let Some(frame) = frame {
            geometry_budget.blend_frame_cache().borrow_mut().remember(
                surface,
                u,
                allow_offset_contact,
                frame,
            );
        }
    }
    Ok(frame)
}

// Keep the frame inputs, recursion depth, contact policy, seed cache, and
// caller-owned work slice explicit at this geometry boundary.

struct SpineContactLocation<'inputs> {
    support: &'inputs SurfaceId,
    spine: &'inputs CurveId,
    parameter: f64,
    radius: f64,
}

/// One support of a rolling-ball section at spine parameter `parameter`:
/// the ball centre `C` and the ball radius.
struct BallContactQuery<'inputs> {
    support: &'inputs SurfaceId,
    spine: &'inputs CurveId,
    parameter: f64,
    center: Point3,
    radius: f64,
}

/// The unit direction from the ball centre to the contact on one blend
/// support. A complete spine lane gives the contact, and otherwise the
/// certified support projection of the centre. Where the projection has
/// no certificate, its parameters seed the exact contact solve.
fn section_contact_direction_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    query: &BallContactQuery<'_>,
    depth: usize,
    allow_offset_contact: bool,
    contact_seeds: &mut BlendContactSeedCache,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Vector3>, cadmpeg_core::decode::ResourceLimit> {
    let unit = |point: Point3| {
        FiniteVector3::new(Vector3::new(
            point.x - query.center.x,
            point.y - query.center.y,
            point.z - query.center.z,
        ))
        .and_then(FiniteVector3::unit_nonzero)
    };
    let spine_lane = spine_contact_point_with_index_and_budget_and_options(
        index,
        &SpineContactLocation {
            support: query.support,
            spine: query.spine,
            parameter: query.parameter,
            radius: query.radius,
        },
        depth + 1,
        allow_offset_contact,
        contact_seeds,
        geometry_budget,
    )?;
    if let Some(point) = spine_lane {
        return Ok(unit(point));
    }
    if let Some(edge) = support_pair_edge_with_index(index, query.support) {
        return Ok(support_pair_edge_contact_with_index_and_budget(
            index,
            query,
            edge,
            geometry_budget,
        )?
        .and_then(unit));
    }
    if let Some(direction) = surface_contact_direction_with_index_and_budget(
        index,
        query.support,
        query.center,
        query.radius,
        depth + 1,
        geometry_budget,
    )? {
        return Ok(Some(direction));
    }
    if blend_surface_definition_with_index(index, query.support).is_some() {
        return Ok(None);
    }
    let Some(seed) = projected_contact_parameters_with_index_and_budget(
        index,
        query.support,
        query.center,
        query.radius,
        depth + 1,
        geometry_budget,
    )?
    else {
        return Ok(None);
    };
    Ok(
        exact_ball_contact_with_index_and_budget(index, query, seed, geometry_budget)?
            .and_then(unit),
    )
}

/// The common edge of the support pair `surface`: the spine of a circular
/// `BLEND_SURF` with zero radius (`parasolid.md` §6.5).
fn support_pair_edge_with_index<'a>(
    index: &'a cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
) -> Option<&'a CurveId> {
    let procedural =
        index.procedural_surface_for_surface(surface.as_str(), cadmpeg_ir::index::StandardIndex)?;
    let ProceduralSurfaceDefinition::Blend(payload) = procedural.definition() else {
        return None;
    };
    match (
        payload.supports(),
        payload.spine(),
        payload.radius(),
        payload.cross_section(),
    ) {
        (
            [Some(_), Some(_)],
            Some(spine),
            BlendRadiusLaw::Constant { signed_radius },
            BlendCrossSection::Circular,
        ) if signed_radius.get() == 0.0 => Some(spine),
        _ => None,
    }
}

/// The cache fit tolerance of the intersection chart that carries `curve`,
/// zero for an exact curve.
fn curve_fit_tolerance_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    curve: &CurveId,
) -> f64 {
    index
        .procedural_curves_for_curve(curve.as_str(), cadmpeg_ir::index::StandardIndex)
        .and_then(|procedurals| procedurals.first().copied())
        .and_then(cadmpeg_ir::geometry::ProceduralCurve::cache_fit_tolerance)
        .map_or(0.0, cadmpeg_ir::geometry::legacy_cache::FitTolerance::get)
}

/// The contact of a rolling ball on the common edge `edge` of a support pair:
/// the point of the edge nearest the ball centre, where the centre is at the
/// ball radius from it within the linear tolerance and the fit tolerance of
/// the edge. As for a contact on a surface support, the fit tolerance of the
/// ball's spine does not widen this radius certificate.
fn support_pair_edge_contact_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    query: &BallContactQuery<'_>,
    edge: &CurveId,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    let Some(parameter) = closest_spine_parameter_with_index_and_budget(
        index,
        edge,
        query.center,
        None,
        geometry_budget,
    ) else {
        return Ok(None);
    };
    let Some(point) =
        model_curve_point_with_index_and_budget(index, edge, parameter, geometry_budget)?
    else {
        return Ok(None);
    };
    let tolerance =
        index.ir().tolerances.linear.get() + curve_fit_tolerance_with_index(index, edge);
    Ok(
        ((Point3::distance(point, query.center) - query.radius).abs() <= tolerance)
            .then_some(point),
    )
}

/// Newton steps of the closest-point solve from one seed.
// resource-cap: MAX_BALL_CONTACT_ITERATIONS = 4
const MAX_BALL_CONTACT_ITERATIONS: usize = 32;
/// Step halvings before a closest-point step is rejected.
// resource-cap: MAX_BALL_CONTACT_STEP_HALVINGS = 4
const MAX_BALL_CONTACT_STEP_HALVINGS: usize = 16;
/// Parameter step, relative to the parameter magnitude, at which the
/// closest-point solve has converged.
const EPS_BALL_CONTACT_PARAMETER_STEP: f64 = 1.0e-14;

/// The exact rolling-ball contact on a support from the seed `seed`: the
/// support point `Q` closest to the ball centre `C`, where `|Q - C| = r`
/// within the linear tolerance, the certificate of a projected contact. A
/// closest point at another distance is a different root, and the solve
/// returns no contact. Newton steps on the squared distance use
/// difference-quotient second partials and fall back to the Gauss-Newton
/// step where that Hessian is not positive definite.
fn exact_ball_contact_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    query: &BallContactQuery<'_>,
    seed: Point2,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    let center = query.center;
    if !seed.is_finite() || !center.is_finite() || !query.radius.is_finite() {
        return Ok(None);
    }
    let linear = index.ir().tolerances.linear.get();
    let domain = match index
        .surfaces(query.support.as_str(), cadmpeg_ir::index::StandardIndex)
        .map(|carrier| &carrier.geometry)
    {
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))) => {
            surface_parameter_domain_with_index(index, query.support, geometry_budget.ctx)?
        }
        _ => None,
    };
    let clamp = |mut parameters: Point2| {
        if let Some([u_domain, v_domain]) = domain {
            parameters.u = parameters.u.clamp(u_domain[0], u_domain[1]);
            parameters.v = parameters.v.clamp(v_domain[0], v_domain[1]);
        }
        parameters
    };
    let partials = |parameters: Point2| {
        cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                .within_work_slice(geometry_budget, |admission| {
                    model_surface_partials_by_id(
                        admission,
                        index,
                        query.support,
                        parameters.u,
                        parameters.v,
                    )
                }),
        )
        .map(|partials| partials.map(cadmpeg_ir::eval::SurfacePartials::into_raw))
    };
    let offset =
        |point: Point3| Vector3::new(point.x - center.x, point.y - center.y, point.z - center.z);
    let mut parameters = clamp(seed);
    let Some(mut current) = partials(parameters)? else {
        return Ok(None);
    };
    for _ in 0..MAX_BALL_CONTACT_ITERATIONS {
        let residual = offset(current.point);
        if tangential_offset(residual, current.du, current.dv)
            .is_some_and(|tangential| tangential <= linear)
        {
            break;
        }
        let distance = residual.norm();
        let Some(step) = ball_contact_newton_step(
            &BallContactPoint {
                parameters,
                residual,
                du: current.du,
                dv: current.dv,
            },
            domain,
            &partials,
        )?
        else {
            return Ok(None);
        };
        if step.u.abs() <= EPS_BALL_CONTACT_PARAMETER_STEP * (1.0 + parameters.u.abs())
            && step.v.abs() <= EPS_BALL_CONTACT_PARAMETER_STEP * (1.0 + parameters.v.abs())
        {
            break;
        }
        let mut scale = 1.0;
        let mut accepted = None;
        for _ in 0..MAX_BALL_CONTACT_STEP_HALVINGS {
            let candidate = clamp(Point2::new(
                parameters.u - scale * step.u,
                parameters.v - scale * step.v,
            ));
            if let Some(next) = partials(candidate)? {
                if offset(next.point).norm() <= distance {
                    accepted = Some((candidate, next));
                    break;
                }
            }
            scale *= 0.5;
        }
        let Some((candidate, next)) = accepted else {
            break;
        };
        let moved = candidate.u.to_bits() != parameters.u.to_bits()
            || candidate.v.to_bits() != parameters.v.to_bits();
        parameters = candidate;
        current = next;
        if !moved {
            break;
        }
    }
    let residual = offset(current.point);
    let Some(tangential) = tangential_offset(residual, current.du, current.dv) else {
        return Ok(None);
    };
    let at_radius = (residual.norm() - query.radius).abs() <= linear;
    let closest = tangential <= linear;
    Ok((at_radius && closest).then_some(current.point))
}

/// The length of the component of `offset` in the tangent plane that the
/// partials `du` and `dv` span.
fn tangential_offset(offset: Vector3, du: Vector3, dv: Vector3) -> Option<f64> {
    let normal = FiniteVector3::new(du.cross(dv)).and_then(FiniteVector3::unit_nonzero)?;
    let normal_distance = offset.dot(normal);
    Some(
        Vector3::new(
            offset.x - normal_distance * normal.x,
            offset.y - normal_distance * normal.y,
            offset.z - normal_distance * normal.z,
        )
        .norm(),
    )
}

/// A support point of the closest-point solve and its first partials.
struct BallContactPoint {
    parameters: Point2,
    residual: Vector3,
    du: Vector3,
    dv: Vector3,
}

/// The parameter step `H⁻¹ g` of the squared distance `½|S - C|²` at
/// `point`, with `g = (r·Su, r·Sv)` and the Hessian
/// `H = JᵀJ + (r·Suu, r·Suv; r·Suv, r·Svv)`. The second partials are the
/// difference quotients of the first partials. Where `H` is not positive
/// definite, the step is the Gauss-Newton step.
fn ball_contact_newton_step(
    point: &BallContactPoint,
    domain: Option<[[f64; 2]; 2]>,
    partials: &impl Fn(
        Point2,
    ) -> Result<
        Option<cadmpeg_ir::eval::SurfacePartials<Point3, Vector3>>,
        cadmpeg_core::decode::ResourceLimit,
    >,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let BallContactPoint {
        parameters,
        residual,
        du,
        dv,
    } = *point;
    let gauss_newton = || {
        FiniteVector3::new(du)
            .zip(FiniteVector3::new(dv))
            .and_then(|(du, dv)| least_squares_step(du, dv, residual))
            .map(|(u, v)| Point2::new(u.get(), v.get()))
    };
    let shifted =
        |along_u: bool| -> Result<Option<(Vector3, Vector3)>, cadmpeg_core::decode::ResourceLimit> {
            let (value, axis) = if along_u {
                (parameters.u, domain.map(|domain| domain[0]))
            } else {
                (parameters.v, domain.map(|domain| domain[1]))
            };
            let step = parameter_derivative_step(value, axis);
            for signed in [step, -step] {
                let at = if along_u {
                    Point2::new(parameters.u + signed, parameters.v)
                } else {
                    Point2::new(parameters.u, parameters.v + signed)
                };
                if axis.is_some_and(|axis| !(axis[0]..=axis[1]).contains(&(value + signed))) {
                    continue;
                }
                if let Some(next) = partials(at)? {
                    let quotient = |after: Vector3, before: Vector3| {
                        Vector3::new(
                            (after.x - before.x) / signed,
                            (after.y - before.y) / signed,
                            (after.z - before.z) / signed,
                        )
                    };
                    return Ok(Some((quotient(next.du, du), quotient(next.dv, dv))));
                }
            }
            Ok(None)
        };
    let (Some((duu, duv)), Some((_, dvv))) = (shifted(true)?, shifted(false)?) else {
        return Ok(gauss_newton());
    };
    let h_uu = du.dot(du) + residual.dot(duu);
    let h_uv = du.dot(dv) + residual.dot(duv);
    let h_vv = dv.dot(dv) + residual.dot(dvv);
    let g_u = residual.dot(du);
    let g_v = residual.dot(dv);
    let determinant = h_uu * h_vv - h_uv * h_uv;
    if !(h_uu > 0.0 && determinant > 0.0 && determinant.is_finite()) {
        return Ok(gauss_newton());
    }
    let step = Point2::new(
        (h_vv * g_u - h_uv * g_v) / determinant,
        (h_uu * g_v - h_uv * g_u) / determinant,
    );
    Ok(if step.is_finite() {
        Some(step)
    } else {
        gauss_newton()
    })
}

fn blend_boundary_point_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    parameter: f64,
    boundary: usize,
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    if depth >= 32 {
        return Ok(None);
    }
    let cached = geometry_budget
        .blend_frame_cache()
        .borrow_mut()
        .get_boundary_point(surface, parameter, boundary);
    if cached.is_some() {
        return Ok(cached);
    }
    let Some(CircularBlendDefinition {
        supports,
        spine,
        radius,
        ..
    }) = blend_surface_definition_with_index(index, surface)
    else {
        return Ok(None);
    };
    let start = blend_section_start_with_index_and_budget(
        index,
        surface,
        parameter,
        depth + 1,
        geometry_budget,
    )?;
    let Some(support) = supports.get(boundary ^ start) else {
        return Ok(None);
    };
    let point = spine_contact_point_with_index_and_budget(
        index,
        support,
        spine,
        parameter,
        radius,
        depth + 1,
        geometry_budget,
    )?;
    if let Some(point) = point {
        geometry_budget
            .blend_frame_cache()
            .borrow_mut()
            .remember_boundary_point(surface, parameter, boundary, point);
    }
    Ok(point)
}

// Boundary inversion carries the geometric query state and the shared work
// slice explicitly so nested certification cannot allocate a private budget.

struct BlendBoundaryFit<'inputs> {
    surface: &'inputs SurfaceId,
    point: Point3,
    boundary: usize,
    seed: Option<f64>,
    fit_tolerance: f64,
    depth: usize,
}

fn blend_boundary_parameter_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    blend_boundary_fit: &BlendBoundaryFit<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
    let &BlendBoundaryFit {
        surface,
        point,
        boundary,
        seed,
        fit_tolerance,
        depth,
    } = blend_boundary_fit;

    if depth >= 32 {
        return Ok(None);
    }
    let Some(CircularBlendDefinition { spine, .. }) =
        blend_surface_definition_with_index(index, surface)
    else {
        return Ok(None);
    };
    // A circular blend's u parameter is its spine parameter. Invert that
    // defining carrier directly, then certify the requested boundary point.
    let Some(parameter) =
        closest_spine_parameter_with_index_and_budget(index, spine, point, seed, geometry_budget)
    else {
        return Ok(None);
    };
    Ok(blend_boundary_point_with_index_and_budget(
        index,
        surface,
        parameter,
        boundary,
        depth + 1,
        geometry_budget,
    )?
    .filter(|candidate| Point3::distance(*candidate, point) <= fit_tolerance)
    .map(|_| parameter))
}

/// The point, seed, and tolerance one boundary inversion must reproduce.
#[derive(Clone, Copy)]
pub(crate) struct BoundaryInverseTarget {
    /// Model-space target point in millimetres.
    pub(crate) point: Point3,
    /// Optional parameter seed.
    pub(crate) seed: Option<Point2>,
    /// Fit tolerance in millimetres.
    pub(crate) tolerance: f64,
}

pub(super) fn blend_boundary_parameter_from_support_pcurve_with_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    blend: &SurfaceId,
    support: &SurfaceId,
    support_pcurve: &PcurveGeometry,
    curve_parameter: f64,
    target: BoundaryInverseTarget,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let Some(carrier) = index.surfaces(support.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    let support_geometry = &carrier.geometry;
    blend_boundary_parameter_from_support_pcurve_with_geometry_and_budget(
        index,
        blend,
        &SupportCurveSample {
            support,
            support_geometry,
            support_pcurve,
            curve_parameter,
        },
        target,
        geometry_budget,
    )
}

struct SupportCurveSample<'inputs> {
    support: &'inputs SurfaceId,
    support_geometry: &'inputs SurfaceGeometry,
    support_pcurve: &'inputs PcurveGeometry,
    curve_parameter: f64,
}

fn blend_boundary_parameter_from_support_pcurve_with_geometry_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    blend: &SurfaceId,
    support_curve_sample: &SupportCurveSample<'_>,
    target: BoundaryInverseTarget,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let &SupportCurveSample {
        support,
        support_geometry,
        support_pcurve,
        curve_parameter,
    } = support_curve_sample;

    let Some(CircularBlendDefinition {
        supports,
        spine,
        radius,
        ..
    }) = blend_surface_definition_with_index(index, blend)
    else {
        return Ok(None);
    };
    let mut selected = None;
    for (ordinal, candidate) in supports.into_iter().enumerate() {
        if parameterization_equivalent_surfaces_with_index(index, candidate, support)?
            && selected.replace(ordinal).is_some()
        {
            return Ok(None);
        }
    }
    let Some(support_ordinal) = selected else {
        return Ok(None);
    };
    let Some(contact_pcurve) =
        spine_contact_pcurve_with_index(index, support, spine, radius, 0, geometry_budget.ctx)?
    else {
        return Ok(None);
    };
    blend_boundary_parameter_from_contact_pcurve(
        index,
        &ContactCurveSample {
            support,
            support_geometry,
            contact_pcurve,
            blend,
            support_ordinal,
            support_pcurve,
            curve_parameter,
        },
        target,
        geometry_budget,
    )
}

pub(super) struct ContactCurveSample<'inputs> {
    pub(super) support: &'inputs SurfaceId,
    pub(super) support_geometry: &'inputs SurfaceGeometry,
    pub(super) contact_pcurve: &'inputs PcurveGeometry,
    pub(super) blend: &'inputs SurfaceId,
    pub(super) support_ordinal: usize,
    pub(super) support_pcurve: &'inputs PcurveGeometry,
    pub(super) curve_parameter: f64,
}

pub(super) fn blend_boundary_parameter_from_contact_pcurve(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    contact_curve_sample: &ContactCurveSample<'_>,
    target: BoundaryInverseTarget,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let &ContactCurveSample {
        support,
        support_geometry,
        contact_pcurve,
        blend,
        support_ordinal,
        support_pcurve,
        curve_parameter,
    } = contact_curve_sample;

    let Some(support_uv) = cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::pcurve_uv(geometry_budget.ctx, support_pcurve, curve_parameter),
    )?
    else {
        return Ok(None);
    };
    let seeded = match target.seed {
        Some(seed) => closest_pcurve_parameter_from_seed(
            geometry_budget.ctx,
            contact_pcurve,
            support_uv.get(),
            seed.u,
        )?,
        None => None,
    };
    let parameter = match seeded {
        Some(parameter) => Some(parameter),
        None => closest_pcurve_parameter_from_coarse_grid(
            geometry_budget.ctx,
            contact_pcurve,
            support_uv.get(),
        )?,
    };
    let Some(parameter) = parameter else {
        return Ok(None);
    };
    let Some(uv) = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
        geometry_budget.ctx,
        contact_pcurve,
        parameter,
    ))?
    else {
        return Ok(None);
    };
    let Some(candidate) = decoded_surface_point_with_geometry_and_budget(
        index,
        support,
        support_geometry,
        uv.u,
        uv.v,
        0,
        geometry_budget,
    )?
    else {
        return Ok(None);
    };
    if Point3::distance(candidate, target.point) > target.tolerance {
        return Ok(None);
    }
    let boundary = blend_support_section_boundary_with_index_and_budget(
        index,
        blend,
        support_ordinal,
        parameter,
        geometry_budget,
    )?;
    Ok(Some(Point2::new(parameter, boundary)))
}

/// One source-chart sample carried from a blend boundary onto a support chart.
pub(crate) struct SourcePcurveSample<'inputs> {
    /// Blend surface the sample was taken on.
    pub(crate) blend: &'inputs SurfaceId,
    /// Support surface the sample transfers onto.
    pub(crate) support: &'inputs SurfaceId,
    /// Serialized source pcurve.
    pub(crate) source_pcurve: &'inputs PcurveGeometry,
    /// Parameter of the sample on the source pcurve.
    pub(crate) curve_parameter: f64,
}

/// Transfer a source-chart sample from a blend boundary onto its declared
/// support chart.
///
/// Nested blend supports are inverted from the source sample directly.  For
/// analytic and offset supports, the serialized spine contact chart remains
/// the fast path, with a bounded 3D closest-point fallback.  Every result is
/// certified by reproducing the source sample on the target support.
pub(crate) fn blend_support_parameter_from_source_pcurve(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    source_pcurve_sample: &SourcePcurveSample<'_>,
    target: BoundaryInverseTarget,
    contact_seeds: &mut BlendContactSeedCache,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let &SourcePcurveSample {
        blend,
        support,
        source_pcurve,
        curve_parameter,
    } = source_pcurve_sample;

    let Some(CircularBlendDefinition { supports, .. }) =
        blend_surface_definition_with_index(index, blend)
    else {
        return Ok(None);
    };
    let mut matches = 0;
    for candidate in supports {
        if parameterization_equivalent_surfaces_with_index(index, candidate, support)? {
            matches += 1;
        }
    }
    if matches != 1 {
        return Ok(None);
    }
    let Some(source_uv) = cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::pcurve_uv(geometry_budget.ctx, source_pcurve, curve_parameter),
    )?
    else {
        return Ok(None);
    };
    if !target.point.is_finite() || !target.tolerance.is_finite() || target.tolerance < 0.0 {
        return Ok(None);
    }

    // A nested blend support does not use the source blend's spine contact
    // chart.  Its completed boundary lane is a separate intersection whose
    // pcurve is carried by the source blend.  Invert the already evaluated
    // source sample on the declared support and require point reproduction;
    // the support declaration is the relation proof and the fit is the
    // geometric certificate.
    if blend_surface_definition_with_index(index, support).is_some() {
        if let Some(parameters) = blend_surface_parameters_from_point_with_index_and_budget(
            index,
            support,
            target.point,
            target.seed,
            target.tolerance,
            contact_seeds,
            geometry_budget,
        )? {
            return Ok(Some(parameters));
        }
    }

    let Some(CircularBlendDefinition { spine, radius, .. }) =
        blend_surface_definition_with_index(index, blend)
    else {
        return Ok(None);
    };
    let Some(contact_pcurve) =
        spine_contact_pcurve_with_index(index, support, spine, radius, 0, geometry_budget.ctx)?
    else {
        return Ok(None);
    };
    let certify =
        |parameter: f64| -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
            let Some(uv) = cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::decode::pcurve_uv(geometry_budget.ctx, contact_pcurve, parameter),
            )?
            else {
                return Ok(None);
            };
            let Some(candidate) = decoded_surface_point_inner_with_budget(
                index,
                support,
                uv.u,
                uv.v,
                0,
                geometry_budget,
            )?
            else {
                return Ok(None);
            };
            Ok((Point3::distance(candidate, target.point) <= target.tolerance).then_some(uv.get()))
        };
    if let Some(uv) = certify(source_uv.u)? {
        return Ok(Some(uv));
    }
    let Some(parameter) = closest_contact_pcurve_parameter_with_geometry_and_budget(
        index,
        support,
        contact_pcurve,
        target.point,
        Some(source_uv.u),
        geometry_budget,
    )?
    else {
        return Ok(None);
    };
    certify(parameter)
}

/// Invert blend-surface parameters from one model-space point.
pub(crate) fn blend_surface_parameters_from_point_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
    fit_tolerance: f64,
    contact_seeds: &mut BlendContactSeedCache,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    // A circular blend sample can lie on the finite continuation of either
    // rail.  Keep both chart domains bounded and require point reproduction
    // before admitting the recovered section parameter.
    let Some(CircularBlendDefinition { spine, radius, .. }) =
        blend_surface_definition_with_index(index, surface)
    else {
        return Ok(None);
    };
    let Some(parameter) = closest_spine_parameter_with_index_and_budget(
        index,
        spine,
        point,
        seed.map(|seed| seed.u),
        geometry_budget,
    ) else {
        return Ok(None);
    };
    let Some((center, tangent, first, second, _)) =
        blend_surface_frame_with_index_and_budget_and_options(
            index,
            surface,
            parameter,
            0,
            true,
            contact_seeds,
            geometry_budget,
        )?
    else {
        return Ok(None);
    };
    let Some(radial) = FiniteVector3::new(Vector3::new(
        point.x - center.x,
        point.y - center.y,
        point.z - center.z,
    ))
    .and_then(FiniteVector3::unit_nonzero) else {
        return Ok(None);
    };
    let alpha = signed_angle(first, second, tangent);
    if !alpha.is_finite() || alpha.abs() <= BLEND_INVERSE_MIN_SWEEP {
        return Ok(None);
    }
    let theta = signed_angle(first, radial, tangent);
    let mut candidates = Vec::new();
    for section_domain in [
        BlendSectionDomain::Canonical,
        BlendSectionDomain::SourceContinuation,
    ] {
        for turn in -2..=2 {
            let raw_v = (theta + f64::from(turn) * std::f64::consts::TAU) / alpha;
            let Some(v) = section_domain.clamp_near_boundary(raw_v) else {
                continue;
            };
            let candidate =
                blend_surface_point_from_frame((center, tangent, first, second, radius), v);
            let distance = Point3::distance(candidate, point);
            if distance.is_finite() && distance <= fit_tolerance {
                candidates.push((
                    Point2::new(parameter, v),
                    seed.map_or(v.abs(), |seed| (v - seed.v).abs()),
                    distance,
                ));
            }
        }
    }
    Ok(candidates
        .into_iter()
        .min_by(|first, second| {
            first
                .2
                .total_cmp(&second.2)
                .then_with(|| first.1.total_cmp(&second.1))
        })
        .map(|(parameters, _, _)| parameters))
}

fn closest_contact_pcurve_parameter_with_geometry_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    support: &SurfaceId,
    contact_pcurve: &PcurveGeometry,
    point: Point3,
    seed: Option<f64>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
    let Some((domain, periodic)) = pcurve_domain(contact_pcurve) else {
        return Ok(None);
    };
    let normalize = |parameter: f64| {
        if periodic {
            canonical_periodic_parameter(domain, true, parameter)
        } else {
            parameter.clamp(domain[0], domain[1])
        }
    };
    let distance =
        |parameter: f64| -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
            let Some(uv) = cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::decode::pcurve_uv(geometry_budget.ctx, contact_pcurve, parameter),
            )?
            else {
                return Ok(None);
            };
            let Some(candidate) = decoded_surface_point_inner_with_budget(
                index,
                support,
                uv.u,
                uv.v,
                0,
                geometry_budget,
            )?
            else {
                return Ok(None);
            };
            let distance = candidate.distance(point);
            Ok(distance.is_finite().then_some(distance))
        };
    let mut best = None;
    for index in 0..=COARSE_CONTACT_PCURVE_SEARCH_INTERVALS {
        let Some(parameter) = cadmpeg_ir::math::interpolate(
            domain[0],
            domain[1],
            {
                let Some(value) = cadmpeg_core::convert::f64_from_index(index) else {
                    return Ok(None);
                };
                value
            } / {
                let Some(value) =
                    cadmpeg_core::convert::f64_from_index(COARSE_CONTACT_PCURVE_SEARCH_INTERVALS)
                else {
                    return Ok(None);
                };
                value
            },
        ) else {
            continue;
        };
        let parameter = parameter.get();
        if let Some(candidate_distance) = distance(parameter)? {
            if best.is_none_or(|(_, best_distance)| candidate_distance <= best_distance) {
                best = Some((parameter, candidate_distance));
            }
        }
    }
    if let Some(seed) = seed.filter(|seed| seed.is_finite()) {
        let parameter = normalize(seed);
        if let Some(candidate_distance) = distance(parameter)? {
            if best.is_none_or(|(_, best_distance)| candidate_distance <= best_distance) {
                best = Some((parameter, candidate_distance));
            }
        }
    }
    let Some((mut parameter, mut best_distance)) = best else {
        return Ok(None);
    };
    for _ in 0..LOCAL_CONTACT_PCURVE_SEARCH_STEPS {
        let Some(uv) = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
            geometry_budget.ctx,
            contact_pcurve,
            parameter,
        ))?
        else {
            return Ok(None);
        };
        let Some(uv_tangent) = cadmpeg_ir::eval::finite_or_refusal(pcurve_tangent(
            geometry_budget.ctx,
            contact_pcurve,
            parameter,
        ))?
        else {
            return Ok(None);
        };
        let Some(partials) = cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                .within_work_slice(geometry_budget, |admission| {
                    model_surface_partials_by_id(admission, index, support, uv.u, uv.v)
                }),
        )?
        else {
            return Ok(None);
        };
        let tangent = Vector3::new(
            partials.du.x * uv_tangent.u + partials.dv.x * uv_tangent.v,
            partials.du.y * uv_tangent.u + partials.dv.y * uv_tangent.v,
            partials.du.z * uv_tangent.u + partials.dv.z * uv_tangent.v,
        );
        let Some(unit) = FiniteVector3::new(tangent).and_then(FiniteVector3::unit_nonzero) else {
            break;
        };
        let scale = tangent.x.abs().max(tangent.y.abs()).max(tangent.z.abs());
        let scaled_length = (tangent.x / scale)
            .hypot(tangent.y / scale)
            .hypot(tangent.z / scale);
        let difference = Vector3::new(
            partials.point.x - point.x,
            partials.point.y - point.y,
            partials.point.z - point.z,
        );
        let residual_scale = difference
            .x
            .abs()
            .max(difference.y.abs())
            .max(difference.z.abs());
        if residual_scale == 0.0 {
            break;
        }
        let projection = Vector3::new(
            difference.x / residual_scale,
            difference.y / residual_scale,
            difference.z / residual_scale,
        )
        .dot(unit);
        let Some(step) = cadmpeg_ir::math::product_quotient(
            [residual_scale, projection],
            [scale, scaled_length],
        )
        .map(cadmpeg_ir::scalar::FiniteReal::get) else {
            break;
        };
        let previous = parameter;
        let next = normalize(parameter - step);
        let Some(distance) = distance(next)? else {
            break;
        };
        if distance >= best_distance {
            break;
        }
        best_distance = distance;
        parameter = next;
        if (next - previous).abs()
            <= (64.0 * f64::EPSILON * domain[1] - 64.0 * f64::EPSILON * domain[0]).abs()
        {
            break;
        }
    }
    Ok(Some(parameter))
}

const LOCAL_PCURVE_SEARCH_STEPS: usize = 12;
const COARSE_PCURVE_SEARCH_INTERVALS: usize = 16;
const LOCAL_CONTACT_PCURVE_SEARCH_STEPS: usize = 12;
const COARSE_CONTACT_PCURVE_SEARCH_INTERVALS: usize = 16;

fn pcurve_domain(pcurve: &PcurveGeometry) -> Option<([f64; 2], bool)> {
    let PcurveGeometry::Nurbs { nurbs } = pcurve else {
        return None;
    };
    let degree = usize::try_from(nurbs.degree()).ok()?;
    let count = nurbs.pole_rows().count();
    let domain = [*nurbs.knots().get(degree)?, *nurbs.knots().get(count)?];
    (domain[0].is_finite() && domain[1].is_finite() && domain[0] < domain[1])
        .then_some((domain, nurbs.periodic()))
}

fn closest_pcurve_parameter_from_coarse_grid(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &PcurveGeometry,
    point: Point2,
) -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
    let Some((domain, _)) = pcurve_domain(pcurve) else {
        return Ok(None);
    };
    let mut closest = None;
    for index in 0..=COARSE_PCURVE_SEARCH_INTERVALS {
        let Some(parameter) = cadmpeg_ir::math::interpolate(
            domain[0],
            domain[1],
            {
                let Some(value) = cadmpeg_core::convert::f64_from_index(index) else {
                    return Ok(None);
                };
                value
            } / {
                let Some(value) =
                    cadmpeg_core::convert::f64_from_index(COARSE_PCURVE_SEARCH_INTERVALS)
                else {
                    return Ok(None);
                };
                value
            },
        ) else {
            return Ok(None);
        };
        let parameter = parameter.get();
        let Some(candidate) =
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
                pcurve,
                parameter,
            ))?
        else {
            return Ok(None);
        };
        let distance = (candidate.u - point.u).hypot(candidate.v - point.v);
        if !distance.is_finite() {
            continue;
        }
        if closest.is_none_or(|(_, current)| distance < current) {
            closest = Some((parameter, distance));
        }
    }
    let Some((parameter, _)) = closest else {
        return Ok(None);
    };
    closest_pcurve_parameter_from_seed(ctx, pcurve, point, parameter)
}

fn closest_pcurve_parameter_from_seed(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &PcurveGeometry,
    point: Point2,
    seed: f64,
) -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
    let Some((domain, periodic)) = pcurve_domain(pcurve) else {
        return Ok(None);
    };
    let mut parameter = if periodic {
        canonical_periodic_parameter(domain, true, seed)
    } else {
        seed.clamp(domain[0], domain[1])
    };
    for _ in 0..LOCAL_PCURVE_SEARCH_STEPS {
        let Some(candidate) =
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
                pcurve,
                parameter,
            ))?
        else {
            return Ok(None);
        };
        let Some(tangent) =
            cadmpeg_ir::eval::finite_or_refusal(pcurve_tangent(ctx, pcurve, parameter))?
        else {
            return Ok(None);
        };
        let tangent_scale = tangent.u.abs().max(tangent.v.abs());
        if tangent_scale == 0.0 {
            return Ok(None);
        }
        let tangent = Point2::new(tangent.u / tangent_scale, tangent.v / tangent_scale);
        let speed_squared = tangent.u * tangent.u + tangent.v * tangent.v;
        let gradient = (candidate.u - point.u) * tangent.u + (candidate.v - point.v) * tangent.v;
        let Some(step) =
            cadmpeg_ir::math::product_quotient([gradient], [speed_squared, tangent_scale])
        else {
            return Ok(None);
        };
        let step = step.get();
        let next = if periodic {
            canonical_periodic_parameter(domain, true, parameter - step)
        } else {
            (parameter - step).clamp(domain[0], domain[1])
        };
        if next == parameter {
            return Ok(Some(next));
        }
        let next_fraction = cadmpeg_ir::math::parameter_fraction(next, domain[0], domain[1]);
        let current_fraction =
            cadmpeg_ir::math::parameter_fraction(parameter, domain[0], domain[1]);
        let (Some(next_fraction), Some(current_fraction)) = (next_fraction, current_fraction)
        else {
            return Ok(None);
        };
        if (next_fraction.get() - current_fraction.get()).abs() <= 64.0 * f64::EPSILON {
            return Ok(Some(next));
        }
        parameter = next;
    }
    Ok(Some(parameter))
}

/// Return the closest parameters of one NURBS pcurve.
#[cfg(test)]
pub(crate) fn closest_pcurve_parameters(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &PcurveGeometry,
    point: Point2,
    seed: Option<f64>,
) -> Result<Option<Vec<f64>>, cadmpeg_core::CodecError> {
    let PcurveGeometry::Nurbs { nurbs } = pcurve else {
        return Ok(None);
    };
    let Ok(degree) = usize::try_from(nurbs.degree()) else {
        return Ok(None);
    };
    let count = nurbs.pole_rows().count();
    let (Some(lower), Some(upper)) = (nurbs.knots().get(degree), nurbs.knots().get(count)) else {
        return Ok(None);
    };
    let domain = [*lower, *upper];
    if !domain[0].is_finite() || !domain[1].is_finite() || domain[0] >= domain[1] {
        return Ok(None);
    }
    if seed.is_some_and(|seed| !seed.is_finite()) {
        return Ok(None);
    }
    let search_seed = seed.map(|seed| canonical_periodic_parameter(domain, nurbs.periodic(), seed));
    let lanes =
        cadmpeg_ir::geometry::pcurve::evaluator::PcurveEvaluatorLanes::new(nurbs.pole_rows());
    let Some(homogeneous) = homogeneous_pcurve_spans(
        ctx,
        degree,
        nurbs.knots(),
        lanes.points(),
        lanes.weights(),
        point,
    )?
    else {
        return Ok(None);
    };
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    let candidates = if degree != 1 || nurbs.weights().is_some() {
        let Some(candidates) =
            stationary_rational_distance_candidates(&homogeneous, search_seed, &geometry_budget)
        else {
            return Ok(None);
        };
        closest_parameter_candidates(candidates, search_seed)
    } else {
        let candidates = nurbs
            .control_points()
            .windows(2)
            .enumerate()
            .filter_map(|(index, segment)| {
                let start = segment[0];
                let end = segment[1];
                let direction = Point2::new(end.u - start.u, end.v - start.v);
                let squared_length = direction.u * direction.u + direction.v * direction.v;
                if !squared_length.is_finite() || squared_length == 0.0 {
                    return None;
                }
                let fraction = (((point.u - start.u) * direction.u
                    + (point.v - start.v) * direction.v)
                    / squared_length)
                    .clamp(0.0, 1.0);
                let span_start = *nurbs.knots().get(index + 1)?;
                let span_end = *nurbs.knots().get(index + 2)?;
                if !span_start.is_finite() || !span_end.is_finite() || span_start >= span_end {
                    return None;
                }
                let projected = Point2::new(
                    start.u + fraction * direction.u,
                    start.v + fraction * direction.v,
                );
                let squared_distance =
                    (projected.u - point.u).powi(2) + (projected.v - point.v).powi(2);
                Some((
                    span_start + fraction * (span_end - span_start),
                    squared_distance,
                ))
            })
            .collect::<Vec<_>>();
        closest_parameter_candidates(candidates, search_seed)
    };
    Ok(candidates
        .map(|candidates| lift_periodic_parameters(candidates, domain, nurbs.periodic(), seed)))
}

struct HomogeneousCurveSpans<const DIMENSION: usize> {
    extraction: Vec<HomogeneousBezierSpan<DIMENSION>>,
    coordinate_tolerance: f64,
}

#[cfg(test)]
fn homogeneous_pcurve_spans(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    degree: usize,
    knots: &[f64],
    control_points: &[Point2],
    weights: Option<&[f64]>,
    point: Point2,
) -> Result<Option<HomogeneousCurveSpans<3>>, cadmpeg_core::CodecError> {
    let count = control_points.len();
    let Some(expected_knots) = count
        .checked_add(degree)
        .and_then(|length| length.checked_add(1))
    else {
        return Ok(None);
    };
    if degree == 0
        || count <= degree
        || knots.len() != expected_knots
        || knots.iter().any(|knot| !knot.is_finite())
        || !knots.windows(2).all(|pair| pair[0] <= pair[1])
        || control_points.iter().any(|control| !control.is_finite())
        || !point.is_finite()
    {
        return Ok(None);
    }
    if weights.is_some_and(|weights| {
        weights.len() != count
            || weights
                .iter()
                .any(|weight| !weight.is_finite() || *weight <= 0.0)
    }) {
        return Ok(None);
    }
    let coordinate_scale = control_points
        .iter()
        .flat_map(|control| [control.u, control.v])
        .chain([point.u, point.v])
        .fold(1.0_f64, |scale, value| scale.max(value.abs()));
    let mut controls = ctx.alloc_filled(count, [0.0; 3], "nx blend pcurve controls")?;
    for (index, control) in control_points.iter().enumerate() {
        let weight = weights.map_or(1.0, |weights| weights[index]);
        controls[index] = [
            weight * (control.u - point.u),
            weight * (control.v - point.v),
            weight,
        ];
    }
    if controls.iter().flatten().any(|value| !value.is_finite()) {
        return Ok(None);
    }
    let Some(spans) = homogeneous_spans(degree, knots, &controls) else {
        return Ok(None);
    };
    Ok(Some(HomogeneousCurveSpans {
        extraction: spans,
        coordinate_tolerance: 64.0 * f64::EPSILON * coordinate_scale,
    }))
}

fn stationary_rational_distance_candidates<const DIMENSION: usize>(
    homogeneous: &HomogeneousCurveSpans<DIMENSION>,
    seed: Option<f64>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Option<Vec<(f64, f64)>> {
    let mut candidates = Vec::new();
    for span in &homogeneous.extraction {
        let derivative = rational_squared_distance_derivative(&span.controls)?;
        let roots = scalar_bezier_roots_with_budget(
            ScalarBezierSpan {
                domain: span.domain,
                controls: derivative,
            },
            geometry_budget,
        )?;
        let (roots, constant_seed) = match roots {
            ScalarBezierRoots::Constant => (
                Vec::new(),
                seed.filter(|seed| (span.domain[0]..=span.domain[1]).contains(seed)),
            ),
            ScalarBezierRoots::Isolated(roots) => (roots, None),
        };
        for parameter in [span.domain[0], span.domain[1]]
            .into_iter()
            .chain(roots)
            .chain(constant_seed)
        {
            let distance = homogeneous_residual_distance(&span.controls, parameter, span.domain);
            candidates.push((
                parameter,
                if distance <= homogeneous.coordinate_tolerance {
                    0.0
                } else {
                    distance * distance
                },
            ));
        }
    }
    Some(candidates)
}

fn rational_squared_distance_derivative<const DIMENSION: usize>(
    controls: &[[f64; DIMENSION]],
) -> Option<Vec<f64>> {
    // For residual R/W, half the squared-distance derivative has numerator
    // ((R·R')W - (R·R)W'). Positive weights make its roots exactly the finite
    // stationary parameters of the rational span.
    // A common homogeneous factor cannot change stationary parameters.
    let scale = controls
        .iter()
        .flatten()
        .try_fold(0.0_f64, |scale, value| {
            value.is_finite().then_some(scale.max(value.abs()))
        })?;
    let exponent = cadmpeg_ir::math::power_of_two_bound(scale)?;
    let mut normalized_controls = Vec::new();
    normalized_controls.try_reserve_exact(controls.len()).ok()?;
    for control in controls {
        let mut normalized = *control;
        for value in &mut normalized {
            let scaled = cadmpeg_ir::math::scale_power_of_two(*value, -exponent)?;
            *value = scaled.get();
        }
        normalized_controls.push(normalized);
    }
    let weight: Vec<f64> = normalized_controls
        .iter()
        .map(|control| control[DIMENSION - 1])
        .collect();
    let weight_derivative = difference_controls(&weight);
    let mut residual_squared = None;
    let mut residual_derivative = None;
    for axis in 0..DIMENSION - 1 {
        let residual: Vec<f64> = normalized_controls
            .iter()
            .map(|control| control[axis])
            .collect();
        let derivative = difference_controls(&residual);
        let squared = bernstein_product(&residual, &residual)?;
        let differentiated = bernstein_product(&residual, &derivative)?;
        residual_squared = match residual_squared {
            Some(accumulated) => add_bernstein_polynomials(accumulated, squared),
            None => Some(squared),
        };
        residual_derivative = match residual_derivative {
            Some(accumulated) => add_bernstein_polynomials(accumulated, differentiated),
            None => Some(differentiated),
        };
        if residual_squared.is_none() || residual_derivative.is_none() {
            return None;
        }
    }
    let (Some(residual_squared), Some(residual_derivative)) =
        (residual_squared, residual_derivative)
    else {
        return None;
    };
    let first = bernstein_product(&residual_derivative, &weight)?;
    let second = bernstein_product(&residual_squared, &weight_derivative)?;
    subtract_bernstein_polynomials(first, second)
}

fn difference_controls(values: &[f64]) -> Vec<f64> {
    values.windows(2).map(|pair| pair[1] - pair[0]).collect()
}

fn bernstein_product(first: &[f64], second: &[f64]) -> Option<Vec<f64>> {
    let first_degree = first.len().checked_sub(1)?;
    let second_degree = second.len().checked_sub(1)?;
    let degree = first_degree.checked_add(second_degree)?;
    let mut product = Vec::new();
    product.try_reserve_exact(degree + 1).ok()?;
    for index in 0..=degree {
        let value = (|| {
            let denominator = binomial_coefficient(degree, index)?;
            let lower = index - index.min(second_degree);
            let upper = index.min(first_degree);
            (lower..=upper)
                .map(|first_index| {
                    let second_index = index - first_index;
                    Some(
                        first[first_index]
                            * second[second_index]
                            * binomial_coefficient(first_degree, first_index)?
                            * binomial_coefficient(second_degree, second_index)?
                            / denominator,
                    )
                })
                .sum::<Option<f64>>()
                .filter(|value| value.is_finite())
        })();
        product.push(value?);
    }
    Some(product)
}

fn binomial_coefficient(n: usize, k: usize) -> Option<f64> {
    let k = k.min(n.checked_sub(k)?);
    (1..=k).try_fold(1.0, |value, index| {
        let next = value * cadmpeg_core::convert::f64_from_index(n - k + index)?
            / cadmpeg_core::convert::f64_from_index(index)?;
        next.is_finite().then_some(next)
    })
}

fn add_bernstein_polynomials(first: Vec<f64>, second: Vec<f64>) -> Option<Vec<f64>> {
    (first.len() == second.len()).then_some(())?;
    let mut result = first;
    for (value, addend) in result.iter_mut().zip(second) {
        *value += addend;
    }
    result
        .iter()
        .all(|value| value.is_finite())
        .then_some(result)
}

fn subtract_bernstein_polynomials(first: Vec<f64>, second: Vec<f64>) -> Option<Vec<f64>> {
    (first.len() == second.len()).then_some(())?;
    let mut result = first;
    for (value, subtrahend) in result.iter_mut().zip(second) {
        *value -= subtrahend;
    }
    result
        .iter()
        .all(|value| value.is_finite())
        .then_some(result)
}

/// The roots of one scalar Bezier span inside a certified search.
pub enum ScalarBezierRoots {
    /// The span is identically zero over its domain.
    Constant,
    /// Isolated roots of the span, in parameter order.
    Isolated(Vec<f64>),
}

/// One scalar Bezier span expressed over a parameter domain.
#[derive(Clone)]
pub struct ScalarBezierSpan {
    /// Parameter domain of the span.
    pub domain: [f64; 2],
    /// Bernstein controls of the scalar span.
    pub controls: Vec<f64>,
}

/// Return the isolated roots of one scalar Bezier span within the geometry budget.
pub fn scalar_bezier_roots_with_budget(
    span: ScalarBezierSpan,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Option<ScalarBezierRoots> {
    let scale = span
        .controls
        .iter()
        .fold(1.0_f64, |scale, value| scale.max(value.abs()));
    let tolerance = 64.0 * f64::EPSILON * scale;
    let constant = span.controls.iter().all(|value| *value == 0.0);
    if constant {
        return Some(ScalarBezierRoots::Constant);
    }
    let mut parameters = Vec::new();
    if span
        .controls
        .first()
        .is_some_and(|value| value.abs() <= tolerance)
    {
        parameters.push(span.domain[0]);
    }
    if span
        .controls
        .last()
        .is_some_and(|value| value.abs() <= tolerance)
    {
        parameters.push(span.domain[1]);
    }
    let domain = span.domain;
    let mut intervals = Vec::new();
    intervals.push(span);
    while let Some(span) = intervals.pop() {
        if !geometry_budget.charge() {
            return None;
        }
        if scalar_bernstein_sign_variations(&span.controls) == 0 {
            continue;
        }
        let middle = cadmpeg_ir::math::interpolate(span.domain[0], span.domain[1], 0.5)?;
        let middle = middle.get();
        if middle == span.domain[0] || middle == span.domain[1] {
            let first_value =
                scalar_bezier_value(&span.controls, span.domain[0], span.domain).abs();
            let second_value =
                scalar_bezier_value(&span.controls, span.domain[1], span.domain).abs();
            let (parameter, value) = if first_value.total_cmp(&second_value).is_le() {
                (span.domain[0], first_value)
            } else {
                (span.domain[1], second_value)
            };
            if value <= tolerance {
                parameters.push(parameter);
            }
            continue;
        }
        let (first, second) = subdivide_scalar_bezier_span(span, middle);
        if first.controls.last().is_some_and(|value| *value == 0.0) {
            parameters.push(middle);
        }
        intervals.push(second);
        intervals.push(first);
    }
    parameters.sort_by(f64::total_cmp);
    parameters.dedup_by(|first, second| {
        let first = cadmpeg_ir::math::parameter_fraction(*first, domain[0], domain[1]);
        let second = cadmpeg_ir::math::parameter_fraction(*second, domain[0], domain[1]);
        first.zip(second).is_some_and(|(first, second)| {
            (first.get() - second.get()).abs() <= 64.0 * f64::EPSILON
        })
    });
    Some(ScalarBezierRoots::Isolated(parameters))
}

fn scalar_bernstein_sign_variations(controls: &[f64]) -> usize {
    // Bernstein-form Descartes variation bounds the roots in the open span.
    // Exact zero controls do not contribute a sign.
    controls
        .iter()
        .copied()
        .filter(|value| *value != 0.0)
        .map(f64::is_sign_positive)
        .fold((None, 0), |(previous, variations), positive| {
            (
                Some(positive),
                variations + usize::from(previous.is_some_and(|previous| previous != positive)),
            )
        })
        .1
}

fn subdivide_scalar_bezier_span(
    span: ScalarBezierSpan,
    middle: f64,
) -> (ScalarBezierSpan, ScalarBezierSpan) {
    let count = span.controls.len();
    let mut levels = span.controls;
    let first: Vec<f64> = (0..count)
        .map(|level| {
            let control = levels[0];
            for index in 0..count - level - 1 {
                levels[index] = levels[index].midpoint(levels[index + 1]);
            }
            control
        })
        .collect();
    // The final levels are the controls of the second half.
    (
        ScalarBezierSpan {
            domain: [span.domain[0], middle],
            controls: first,
        },
        ScalarBezierSpan {
            domain: [middle, span.domain[1]],
            controls: levels,
        },
    )
}

fn scalar_bezier_value(controls: &[f64], parameter: f64, domain: [f64; 2]) -> f64 {
    let fraction = cadmpeg_ir::math::parameter_fraction(parameter, domain[0], domain[1])
        .map_or(f64::NAN, cadmpeg_ir::scalar::FiniteReal::get);
    let mut inline = [0.0_f64; INLINE_BEZIER_CONTROLS];
    let mut spilled;
    let values: &mut [f64] = match inline.get_mut(..controls.len()) {
        Some(values) => {
            values.copy_from_slice(controls);
            values
        }
        None => {
            spilled = controls.to_vec();
            &mut spilled
        }
    };
    for level in 1..values.len() {
        for index in 0..values.len() - level {
            values[index] = (1.0 - fraction) * values[index] + fraction * values[index + 1];
        }
    }
    values[0]
}

/// The control count up to which a Bezier evaluation runs in a stack buffer.
const INLINE_BEZIER_CONTROLS: usize = 16;

/// Return the residual distance of homogeneous control values to a parameter on the same span.
pub(crate) fn homogeneous_residual_distance<const DIMENSION: usize>(
    controls: &[[f64; DIMENSION]],
    parameter: f64,
    domain: [f64; 2],
) -> f64 {
    let fraction = cadmpeg_ir::math::parameter_fraction(parameter, domain[0], domain[1])
        .map_or(f64::NAN, cadmpeg_ir::scalar::FiniteReal::get);
    let mut inline = [[0.0_f64; DIMENSION]; INLINE_BEZIER_CONTROLS];
    let mut spilled;
    let values: &mut [[f64; DIMENSION]] = match inline.get_mut(..controls.len()) {
        Some(values) => {
            values.copy_from_slice(controls);
            values
        }
        None => {
            spilled = controls.to_vec();
            &mut spilled
        }
    };
    for level in 1..values.len() {
        for index in 0..values.len() - level {
            values[index] = std::array::from_fn(|axis| {
                (1.0 - fraction) * values[index][axis] + fraction * values[index + 1][axis]
            });
        }
    }
    values[0][..DIMENSION - 1]
        .iter()
        .map(|value| value / values[0][DIMENSION - 1])
        .fold(0.0, f64::hypot)
}

fn closest_parameter_candidates(
    candidates: impl IntoIterator<Item = (f64, f64)>,
    seed: Option<f64>,
) -> Option<Vec<f64>> {
    let candidates_copy = candidates.into_iter().collect::<Vec<_>>();
    let minimum_distance = candidates_copy
        .iter()
        .map(|candidate| candidate.1)
        .min_by(f64::total_cmp)?;
    let mut nearest = Vec::new();
    for candidate in candidates_copy {
        let scale = candidate
            .1
            .abs()
            .max(minimum_distance.abs())
            .max(f64::MIN_POSITIVE);
        if (candidate.1 - minimum_distance).abs() <= 128.0 * f64::EPSILON * scale {
            nearest.push(candidate.0);
        }
    }
    nearest.sort_by(|first, second| {
        seed.map_or_else(
            || first.total_cmp(second),
            |seed| {
                (first - seed)
                    .abs()
                    .total_cmp(&(second - seed).abs())
                    .then_with(|| first.total_cmp(second))
            },
        )
    });
    nearest.dedup_by(|first, second| first.to_bits() == second.to_bits());
    (!nearest.is_empty()).then_some(nearest)
}

fn canonical_periodic_parameter(domain: [f64; 2], periodic: bool, parameter: f64) -> f64 {
    if !periodic {
        return parameter;
    }
    cadmpeg_ir::math::wrap_parameter(parameter, domain[0], domain[1])
        .map_or(f64::NAN, cadmpeg_ir::scalar::FiniteReal::get)
}

fn lift_periodic_parameters(
    mut parameters: Vec<f64>,
    domain: [f64; 2],
    periodic: bool,
    seed: Option<f64>,
) -> Vec<f64> {
    let Some(seed) = seed.filter(|_| periodic) else {
        return parameters;
    };
    let period = domain[1] - domain[0];
    for parameter in &mut parameters {
        *parameter = if period.is_finite() {
            super::offset::lift_periodic_parameter(*parameter, seed, period)
        } else {
            let half_period = domain[1] * 0.5 - domain[0] * 0.5;
            let shifted = [
                *parameter,
                (*parameter + half_period) + half_period,
                (*parameter - half_period) - half_period,
            ];
            match shifted
                .into_iter()
                .filter(|candidate| candidate.is_finite())
                .min_by(|left, right| {
                    (left * 0.5 - seed * 0.5)
                        .abs()
                        .total_cmp(&(right * 0.5 - seed * 0.5).abs())
                }) {
                Some(best) => best,
                None => *parameter,
            }
        };
    }
    parameters.sort_by(|first, second| {
        if period.is_finite() {
            (first - seed)
                .abs()
                .total_cmp(&(second - seed).abs())
                .then_with(|| first.total_cmp(second))
        } else {
            (first * 0.5 - seed * 0.5)
                .abs()
                .total_cmp(&(second * 0.5 - seed * 0.5).abs())
                .then_with(|| first.total_cmp(second))
        }
    });
    parameters.dedup_by(|first, second| first.to_bits() == second.to_bits());
    parameters
}

fn spine_contact_point_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    support: &SurfaceId,
    spine: &CurveId,
    parameter: f64,
    radius: f64,
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    let mut contact_seeds = BlendContactSeedCache::default();
    spine_contact_point_with_index_and_budget_and_options(
        index,
        &SpineContactLocation {
            support,
            spine,
            parameter,
            radius,
        },
        depth,
        false,
        &mut contact_seeds,
        geometry_budget,
    )
}

// Keep the support relation, recursion policy, bounded seed cache, and work
// slice together so nested contact evaluation cannot hide an allocation.
fn spine_contact_point_with_index_and_budget_and_options(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    spine_contact_location: &SpineContactLocation<'_>,
    depth: usize,
    allow_offset_contact: bool,
    contact_seeds: &mut BlendContactSeedCache,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    let &SpineContactLocation {
        support,
        spine,
        parameter,
        radius,
    } = spine_contact_location;

    (|| -> Option<Result<Point3, cadmpeg_core::decode::ResourceLimit>> {
        (depth < 32).then_some(())?;
        if let Some(pcurve) = match spine_contact_pcurve_with_index(
            index,
            support,
            spine,
            radius,
            depth + 1,
            geometry_budget.ctx,
        ) {
            Ok(value) => value,
            Err(limit) => return Some(Err(limit)),
        } {
            let uv =
                match cadmpeg_ir::eval::decode::pcurve_uv(geometry_budget.ctx, pcurve, parameter) {
                    Ok(uv) => uv,
                    Err(EvaluationFailure::ResourceLimit(limit)) => return Some(Err(limit)),
                    Err(_) => return None,
                };
            return decoded_surface_point_inner_with_budget(
                index,
                support,
                uv.u,
                uv.v,
                depth + 1,
                geometry_budget,
            )
            .transpose();
        }
        if !allow_offset_contact {
            return None;
        }
        let lineage =
            match surface_offset_lineage_with_index(index, support, depth + 1, geometry_budget.ctx)
            {
                Ok(value) => value,
                Err(limit) => return Some(Err(limit)),
            };
        let support_carrier = if let Some((base, _)) = lineage {
            index.surfaces(base.as_str(), cadmpeg_ir::index::StandardIndex)
        } else {
            None
        };
        let support_has_nurbs_parameterization = support_carrier.is_some_and(|surface| {
            matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
            )
        });
        if !support_has_nurbs_parameterization {
            return None;
        }
        spine_contact_point_from_offset_side_with_index_and_budget(
            index,
            &SpineContactLocation {
                support,
                spine,
                parameter,
                radius,
            },
            depth + 1,
            contact_seeds,
            geometry_budget,
        )
        .transpose()
    })()
    .transpose()
}

fn spine_contact_point_from_offset_side_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    spine_contact_location: &SpineContactLocation<'_>,
    depth: usize,
    contact_seeds: &mut BlendContactSeedCache,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    let &SpineContactLocation {
        support,
        spine,
        parameter,
        radius,
    } = spine_contact_location;

    (|| -> Option<Result<Point3, cadmpeg_core::decode::ResourceLimit>> {
        (depth < 32).then_some(())?;
        let tolerance = index.ir().tolerances.linear.get();
        if !radius.is_finite() || radius <= 0.0 {
            return None;
        }
        let center =
            match model_curve_point_with_index_and_budget(index, spine, parameter, geometry_budget)
            {
                Ok(Some(center)) => center,
                Ok(None) => return None,
                Err(limit) => return Some(Err(limit)),
            };
        let tangent = match model_curve_tangent_with_index_and_budget(
            index,
            spine,
            parameter,
            geometry_budget,
        ) {
            Ok(Some(tangent)) => tangent,
            Ok(None) => return None,
            Err(limit) => return Some(Err(limit)),
        };
        let procedurals =
            index.procedural_curves_for_curve(spine.as_str(), cadmpeg_ir::index::StandardIndex)?;
        let mut selected = None;
        for candidate in procedurals {
            if let ProceduralCurveDefinition::Intersection { context, .. } = candidate.definition()
            {
                selected = Some((*candidate, context));
                break;
            }
        }
        let (procedural, context) = selected?;
        let contact_fit_tolerance = procedural
            .cache_fit_tolerance()
            .filter(|fit| fit.get() > 0.0)
            .map_or(tolerance, |fit| tolerance.max(fit.get()));
        let mut offset_surfaces = [None, None];
        for (slot, side) in offset_surfaces.iter_mut().zip(context.sides()) {
            let Some(surface) = side.surface.as_ref() else {
                continue;
            };
            // A contact chart can belong to a neighboring offset of the same support.
            let distance = match constant_surface_offset_between_with_index(
                index,
                support,
                surface,
                depth + 1,
                geometry_budget.ctx,
            ) {
                Ok(Some(distance)) => distance,
                Ok(None) => continue,
                Err(limit) => return Some(Err(limit)),
            };
            if blend_contact_offset_matches(0.0, distance, radius) {
                *slot = Some((surface, distance.abs()));
            }
        }
        let mut candidates = Vec::new();
        for side in context.sides() {
            let (Some(side_surface), Some(pcurve)) = (&side.surface, &side.pcurve) else {
                continue;
            };
            let side_uv = match cadmpeg_ir::eval::decode::pcurve_uv(
                geometry_budget.ctx,
                &pcurve.geometry,
                parameter,
            ) {
                Ok(side_uv) => side_uv,
                Err(EvaluationFailure::ResourceLimit(limit)) => return Some(Err(limit)),
                Err(_) => continue,
            };
            let side_point = match decoded_surface_point_inner_with_budget(
                index,
                side_surface,
                side_uv.u,
                side_uv.v,
                depth + 1,
                geometry_budget,
            ) {
                Ok(Some(point)) => point,
                Ok(None) => continue,
                Err(limit) => return Some(Err(limit)),
            };
            for (offset_surface, offset_distance) in offset_surfaces.iter().flatten() {
                let cached_seed = contact_seeds.seed_for(support, spine, parameter, offset_surface);
                let inverse_seed = if cached_seed.is_some() {
                    cached_seed
                } else if let Some(domain) = match surface_parameter_domain_with_index(
                    index,
                    offset_surface,
                    geometry_budget.ctx,
                ) {
                    Ok(value) => value,
                    Err(limit) => return Some(Err(limit)),
                } {
                    match coarse_model_surface_parameters(
                        index,
                        offset_surface,
                        side_point,
                        domain,
                        geometry_budget,
                    ) {
                        Ok(seed) => seed,
                        Err(limit) => return Some(Err(limit)),
                    }
                } else {
                    None
                };
                let Some(inverse_seed) = inverse_seed else {
                    continue;
                };
                let parameters = match refine_offset_surface_parameters_with_index_and_budget(
                    index,
                    offset_surface,
                    side_point,
                    inverse_seed,
                    contact_fit_tolerance,
                    geometry_budget,
                ) {
                    Ok(parameters) => parameters,
                    Err(limit) => return Some(Err(limit)),
                };
                let Some(parameters) = parameters else {
                    continue;
                };
                let offset_point = match decoded_surface_point_inner_with_budget(
                    index,
                    offset_surface,
                    parameters.u,
                    parameters.v,
                    depth + 1,
                    geometry_budget,
                ) {
                    Ok(Some(point)) => point,
                    Ok(None) => continue,
                    Err(limit) => return Some(Err(limit)),
                };
                let offset_fit = Point3::distance(offset_point, side_point);
                if offset_fit > contact_fit_tolerance {
                    continue;
                }
                let reproduced = match decoded_surface_point_inner_with_budget(
                    index,
                    support,
                    parameters.u,
                    parameters.v,
                    depth + 1,
                    geometry_budget,
                ) {
                    Ok(Some(point)) => point,
                    Ok(None) => continue,
                    Err(limit) => return Some(Err(limit)),
                };
                let offset_error =
                    (Point3::distance(side_point, reproduced) - offset_distance).abs();
                if offset_error > contact_fit_tolerance {
                    continue;
                }
                let Some(radial) = FiniteVector3::new(Vector3::new(
                    reproduced.x - center.x,
                    reproduced.y - center.y,
                    reproduced.z - center.z,
                )) else {
                    continue;
                };
                let radial_length = radial.norm();
                if !radial_length.is_finite()
                    || (radial_length - radius).abs() > contact_fit_tolerance
                {
                    continue;
                }
                let Some(radial) = radial.unit_nonzero() else {
                    continue;
                };
                // The gate is the stated fit tolerance over the stated radius. A
                // floor under it would admit a contact the source's own tolerance
                // rejects, so a large radius states a strict gate and keeps it.
                let angular_tolerance = contact_fit_tolerance / radius;
                if radial.dot(tangent).abs() > angular_tolerance {
                    continue;
                }
                candidates.push((reproduced, (*offset_surface, parameters)));
            }
        }
        let [(candidate, (offset_surface, parameters))] = candidates.as_slice() else {
            return None;
        };
        let contact_seed = BlendContactSeed {
            support: support.as_str().to_owned(),
            spine: spine.as_str().to_owned(),
            parameter,
            offset_surface: offset_surface.as_str().to_owned(),
            parameters: *parameters,
        };
        contact_seeds.remember(contact_seed);
        Some(Ok(*candidate))
    })()
    .transpose()
}

pub(super) fn spine_contact_pcurve_with_index<'a>(
    index: &cadmpeg_ir::index::ModelIndex<'a>,
    support: &SurfaceId,
    spine: &CurveId,
    radius: f64,
    depth: usize,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<Option<&'a PcurveGeometry>, cadmpeg_core::decode::ResourceLimit> {
    let _depth = ctx.enter_nested_limit("spine contact lookup depth")?;
    if depth >= 32 {
        return Ok(None);
    }
    let Some(procedural) =
        index.procedural_curves_for_curve(spine.as_str(), cadmpeg_ir::index::StandardIndex)
    else {
        return Ok(None);
    };
    let mut context = None;
    for candidate in procedural {
        if let ProceduralCurveDefinition::Intersection {
            context: candidate, ..
        } = candidate.definition()
        {
            context = Some(candidate);
            break;
        }
    }
    let Some(context) = context else {
        return Ok(None);
    };
    let mut selected = None;
    for side in context.sides() {
        let (Some(side_surface), Some(pcurve)) = (&side.surface, &side.pcurve) else {
            continue;
        };
        let Some(offset) = constant_surface_offset_between_with_index(
            index,
            support,
            side_surface,
            depth + 1,
            ctx,
        )?
        else {
            continue;
        };
        if blend_contact_offset_matches(0.0, offset, radius)
            && selected.replace(&pcurve.geometry).is_some()
        {
            return Ok(None);
        }
    }
    Ok(selected)
}

/// Return the constant offset distance between two model surfaces.
#[cfg(test)]
pub(crate) fn constant_surface_offset_between(
    ir: &CadIr,
    support: &SurfaceId,
    offset_surface: &SurfaceId,
    depth: usize,
) -> Option<f64> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    constant_surface_offset_between_with_index(
        &index,
        support,
        offset_surface,
        depth,
        &service_decode_context(),
    )
    .unwrap_or_else(|error| panic!("the service context admits the offset query: {error:?}"))
}

fn constant_surface_offset_between_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    support: &SurfaceId,
    offset_surface: &SurfaceId,
    depth: usize,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
    let _depth = ctx.enter_nested_limit("constant surface offset depth")?;
    let Some((support_base, support_offset)) =
        surface_offset_lineage_with_index(index, support, depth + 1, ctx)?
    else {
        return Ok(None);
    };
    let Some((offset_base, offset_distance)) =
        surface_offset_lineage_with_index(index, offset_surface, depth + 1, ctx)?
    else {
        return Ok(None);
    };
    if support_base == offset_base {
        return Ok(Some(offset_distance - support_offset));
    }
    let Some(support_carrier) =
        index.surfaces(support_base.as_str(), cadmpeg_ir::index::StandardIndex)
    else {
        return Ok(None);
    };
    let Some(offset_carrier) =
        index.surfaces(offset_base.as_str(), cadmpeg_ir::index::StandardIndex)
    else {
        return Ok(None);
    };
    let base_offset =
        match analytic_surface_offset(&support_carrier.geometry, &offset_carrier.geometry) {
            Some(offset) => Some(offset),
            None => {
                blend_surface_offset_with_index(index, support_base, offset_base, depth + 1, ctx)?
            }
        };
    Ok(base_offset.map(|base_offset| base_offset + offset_distance - support_offset))
}

fn blend_surface_offset_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    support: &SurfaceId,
    offset: &SurfaceId,
    depth: usize,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
    let _depth = ctx.enter_nested_limit("blend surface offset depth")?;
    if depth >= 32 {
        return Ok(None);
    }
    let Some(CircularBlendDefinition {
        supports: support_carriers,
        spine: support_spine,
        radius: support_radius,
        reversed: support_reversed,
    }) = blend_surface_definition_with_index(index, support)
    else {
        return Ok(None);
    };
    let Some(CircularBlendDefinition {
        supports: offset_carriers,
        spine: offset_spine,
        radius: offset_radius,
        reversed: offset_reversed,
    }) = blend_surface_definition_with_index(index, offset)
    else {
        return Ok(None);
    };
    if support_spine != offset_spine {
        return Ok(None);
    }
    let distance = offset_radius - support_radius;
    let magnitude = distance.abs();
    let mut matches = 0;
    for permutation in [[0usize, 1usize], [1usize, 0usize]] {
        let mut matched = true;
        for (support_index, offset_index) in permutation.into_iter().enumerate() {
            if support_reversed[support_index] != offset_reversed[offset_index] {
                matched = false;
                break;
            }
            let distance = constant_surface_offset_between_with_index(
                index,
                support_carriers[support_index],
                offset_carriers[offset_index],
                depth + 1,
                ctx,
            )?;
            if !distance
                .is_some_and(|distance| blend_contact_offset_matches(0.0, distance, magnitude))
            {
                matched = false;
                break;
            }
        }
        matches += usize::from(matched);
    }
    Ok((matches == 1).then_some(distance))
}

/// Return the constant offset distance between two analytic carriers, when one offsets the other.
pub fn analytic_surface_offset(support: &SurfaceGeometry, offset: &SurfaceGeometry) -> Option<f64> {
    match (support, offset) {
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface_2)),
        ) if {
            let support_normal = plane_surface.frame().axis().as_raw();
            let support_u = plane_surface.frame().reference().as_raw();
            let offset_normal = plane_surface_2.frame().axis().as_raw();
            let offset_u = plane_surface_2.frame().reference().as_raw();
            support_normal == offset_normal && support_u == offset_u
        } =>
        {
            let support_origin = plane_surface.origin();
            let support_normal = plane_surface.frame().axis().as_raw();
            let offset_origin = plane_surface_2.origin();
            let delta = Vector3::new(
                offset_origin.x - support_origin.x,
                offset_origin.y - support_origin.y,
                offset_origin.z - support_origin.z,
            );
            let distance = delta.dot(*support_normal);
            let residual = Vector3::new(
                delta.x - distance * support_normal.x,
                delta.y - distance * support_normal.y,
                delta.z - distance * support_normal.z,
            );
            let scale = [
                support_origin.x,
                support_origin.y,
                support_origin.z,
                offset_origin.x,
                offset_origin.y,
                offset_origin.z,
                distance,
            ]
            .into_iter()
            .fold(1.0_f64, |scale, value| scale.max(value.abs()));
            let tolerance = 64.0 * f64::EPSILON * scale;
            (residual.dot(residual) <= tolerance * tolerance).then_some(distance)
        }
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface_2)),
        ) if {
            let support_origin = cylinder_surface.origin();
            let support_axis = cylinder_surface.frame().axis().as_raw();
            let support_ref = cylinder_surface.frame().reference().as_raw();
            let offset_origin = cylinder_surface_2.origin();
            let offset_axis = cylinder_surface_2.frame().axis().as_raw();
            let offset_ref = cylinder_surface_2.frame().reference().as_raw();
            support_origin == offset_origin
                && support_axis == offset_axis
                && support_ref == offset_ref
        } =>
        {
            let support_radius = cylinder_surface.radius().get();
            let offset_radius = cylinder_surface_2.radius().get();
            Some(offset_radius - support_radius)
        }
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface_2)),
        ) if {
            let support_axis = cone_surface.frame().axis().as_raw();
            let support_ref = cone_surface.frame().reference().as_raw();
            let support_ratio = cone_surface.ratio().get();
            let support_angle = cone_surface.half_angle().get();
            let offset_axis = cone_surface_2.frame().axis().as_raw();
            let offset_ref = cone_surface_2.frame().reference().as_raw();
            let offset_ratio = cone_surface_2.ratio().get();
            let offset_angle = cone_surface_2.half_angle().get();
            support_axis == offset_axis
                && support_ref == offset_ref
                && support_ratio.to_bits() == 1.0_f64.to_bits()
                && offset_ratio.to_bits() == 1.0_f64.to_bits()
                && support_angle.to_bits() == offset_angle.to_bits()
        } =>
        {
            let support_origin = cone_surface.origin();
            let support_axis = cone_surface.frame().axis().as_raw();
            let support_radius = cone_surface.radius().get();
            let support_angle = cone_surface.half_angle().get();
            let offset_origin = cone_surface_2.origin();
            let offset_radius = cone_surface_2.radius().get();
            let delta = Vector3::new(
                offset_origin.x - support_origin.x,
                offset_origin.y - support_origin.y,
                offset_origin.z - support_origin.z,
            );
            let axial_delta = delta.dot(*support_axis);
            let residual = Vector3::new(
                delta.x - axial_delta * support_axis.x,
                delta.y - axial_delta * support_axis.y,
                delta.z - axial_delta * support_axis.z,
            );
            let radial_delta = offset_radius - support_radius;
            let distance = radial_delta * support_angle.cos() - axial_delta * support_angle.sin();
            let tangent_residual =
                radial_delta * support_angle.sin() + axial_delta * support_angle.cos();
            let scale = [
                support_origin.x,
                support_origin.y,
                support_origin.z,
                offset_origin.x,
                offset_origin.y,
                offset_origin.z,
                support_radius,
                offset_radius,
                axial_delta,
                distance,
                tangent_residual,
            ]
            .into_iter()
            .fold(1.0_f64, |scale, value| scale.max(value.abs()));
            let tolerance = 64.0 * f64::EPSILON * scale;
            (distance.is_finite()
                && residual.dot(residual) <= tolerance * tolerance
                && tangent_residual.abs() <= tolerance)
                .then_some(distance)
        }
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface_2)),
        ) if {
            let support_center = sphere_surface.center();
            let support_axis = sphere_surface.frame().axis().as_raw();
            let support_ref = sphere_surface.frame().reference().as_raw();
            let support_radius = sphere_surface.radius().get();
            let offset_center = sphere_surface_2.center();
            let offset_axis = sphere_surface_2.frame().axis().as_raw();
            let offset_ref = sphere_surface_2.frame().reference().as_raw();
            let offset_radius = sphere_surface_2.radius().get();
            support_center == offset_center
                && support_axis == offset_axis
                && support_ref == offset_ref
                && support_radius.signum().to_bits() == offset_radius.signum().to_bits()
        } =>
        {
            let support_radius = sphere_surface.radius().get();
            let offset_radius = sphere_surface_2.radius().get();
            Some((offset_radius - support_radius) * support_radius.signum())
        }
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface_2)),
        ) if {
            let support_center = torus_surface.center();
            let support_axis = torus_surface.frame().axis().as_raw();
            let support_ref = torus_surface.frame().reference().as_raw();
            let support_major = torus_surface.major_radius().get();
            let support_minor = torus_surface.minor_radius().get();
            let offset_center = torus_surface_2.center();
            let offset_axis = torus_surface_2.frame().axis().as_raw();
            let offset_ref = torus_surface_2.frame().reference().as_raw();
            let offset_major = torus_surface_2.major_radius().get();
            let offset_minor = torus_surface_2.minor_radius().get();
            support_center == offset_center
                && support_axis == offset_axis
                && support_ref == offset_ref
                && support_major.to_bits() == offset_major.to_bits()
                && support_minor.signum().to_bits() == offset_minor.signum().to_bits()
                && support_major > support_minor.abs()
                && offset_major > offset_minor.abs()
        } =>
        {
            let support_minor = torus_surface.minor_radius().get();
            let offset_minor = torus_surface_2.minor_radius().get();
            Some((offset_minor - support_minor) * support_minor.signum())
        }
        _ => None,
    }
}

/// Return whether a contact offset and a spine-side offset equal the blend radius.
pub(crate) fn blend_contact_offset_matches(
    support_offset: f64,
    spine_side_offset: f64,
    radius: f64,
) -> bool {
    let actual = (spine_side_offset - support_offset).abs();
    let expected = radius.abs();
    let scale = actual.max(expected).max(1.0);
    actual.is_finite()
        && expected.is_finite()
        && (actual - expected).abs() <= 64.0 * f64::EPSILON * scale
}

fn surface_offset_lineage_with_index<'a>(
    index: &'a cadmpeg_ir::index::ModelIndex<'_>,
    surface: &'a SurfaceId,
    depth: usize,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<Option<(&'a SurfaceId, f64)>, cadmpeg_core::decode::ResourceLimit> {
    let _depth = ctx.enter_nested_limit("surface offset lineage depth")?;
    if depth >= 32 {
        return Ok(None);
    }
    if index
        .surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex)
        .is_none()
    {
        return Ok(None);
    }
    let Some(procedural) =
        index.procedural_surface_for_surface(surface.as_str(), cadmpeg_ir::index::StandardIndex)
    else {
        return Ok(Some((surface, 0.0)));
    };
    let ProceduralSurfaceDefinition::Offset(definition_payload) = procedural.definition() else {
        return Ok(Some((surface, 0.0)));
    };
    let support = definition_payload.support();
    let distance = definition_payload.distance().get();
    Ok(
        surface_offset_lineage_with_index(index, support, depth + 1, ctx)?
            .map(|(base, accumulated)| (base, accumulated + distance)),
    )
}

pub(super) struct CircularBlendDefinition<'a> {
    pub(super) supports: [&'a SurfaceId; 2],
    pub(super) spine: &'a CurveId,
    pub(super) radius: f64,
    pub(super) reversed: [bool; 2],
}

pub(super) fn blend_surface_definition_with_index<'a>(
    index: &'a cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
) -> Option<CircularBlendDefinition<'a>> {
    let procedural =
        index.procedural_surface_for_surface(surface.as_str(), cadmpeg_ir::index::StandardIndex)?;
    blend_surface_definition_from_procedural(procedural)
}

fn blend_surface_definition_from_procedural(
    procedural: &ProceduralSurface,
) -> Option<CircularBlendDefinition<'_>> {
    let ProceduralSurfaceDefinition::Blend(definition_payload) = procedural.definition() else {
        return None;
    };
    let (
        [Some(first), Some(second)],
        Some(spine),
        BlendRadiusLaw::Constant { signed_radius },
        BlendCrossSection::Circular,
    ) = (
        definition_payload.supports(),
        definition_payload.spine(),
        definition_payload.radius(),
        definition_payload.cross_section(),
    )
    else {
        return None;
    };

    let radius = signed_radius.get().abs();
    (radius > 0.0).then_some(CircularBlendDefinition {
        supports: [&first.surface, &second.surface],
        spine,
        radius,
        reversed: [first.reversed, second.reversed],
    })
}

/// Return the contact direction of one circular blend surface.
#[cfg(any(test, feature = "test-support"))]
pub fn surface_contact_direction(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    surface: &SurfaceId,
    center: Point3,
    radius: f64,
    depth: usize,
) -> Result<Option<Vector3>, cadmpeg_core::decode::ResourceLimit> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    surface_contact_direction_with_index(ctx, &index, surface, center, radius, depth)
}

#[cfg(any(test, feature = "test-support"))]
fn surface_contact_direction_with_index(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    center: Point3,
    radius: f64,
    depth: usize,
) -> Result<Option<Vector3>, cadmpeg_core::decode::ResourceLimit> {
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    surface_contact_direction_with_index_and_budget(
        index,
        surface,
        center,
        radius,
        depth,
        &geometry_budget,
    )
}

fn surface_contact_direction_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    center: Point3,
    radius: f64,
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Vector3>, cadmpeg_core::decode::ResourceLimit> {
    if depth >= 32 {
        return Ok(None);
    }
    let ir = index.ir();
    if let Some(direction) = blend_surface_contact_direction_with_budget(
        index,
        surface,
        center,
        depth + 1,
        geometry_budget,
    )? {
        return Ok(Some(direction));
    }
    let Some(carrier) = index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    let tolerance = ir.tolerances.linear.get();
    let requires_radius_certificate = matches!(
        &carrier.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
            | SurfaceGeometry::Procedural { .. }
    );
    let Some(parameters) = projected_contact_parameters_with_index_and_budget(
        index,
        surface,
        center,
        radius,
        depth,
        geometry_budget,
    )?
    else {
        return Ok(None);
    };
    let Some(contact) = decoded_surface_point_inner_with_budget(
        index,
        surface,
        parameters.u,
        parameters.v,
        depth + 1,
        geometry_budget,
    )?
    else {
        return Ok(None);
    };
    let offset = Vector3::new(
        contact.x - center.x,
        contact.y - center.y,
        contact.z - center.z,
    );
    Ok(
        (!requires_radius_certificate || (offset.norm() - radius).abs() <= tolerance)
            .then(|| FiniteVector3::new(offset).and_then(FiniteVector3::unit_nonzero))
            .flatten(),
    )
}

/// The support parameters that the projection of the ball centre gives:
/// the B-spline or offset inversion within `r` plus the linear tolerance,
/// the blend inversion, the generator foot on a cone, or the analytic
/// parameters of the centre on another analytic surface.
fn projected_contact_parameters_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    center: Point3,
    radius: f64,
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    if depth >= 32 || !radius.is_finite() || radius <= 0.0 {
        return Ok(None);
    }
    let Some(carrier) = index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    let tolerance = index.ir().tolerances.linear.get();
    Ok(match carrier.geometry.solved() {
        Some(SolvedSurfaceGeometry::Nurbs(nurbs)) => fit_nurbs_surface_parameter(
            surface,
            nurbs,
            center,
            None,
            radius + tolerance,
            geometry_budget,
        )?
        .map(cadmpeg_ir::units::FinitePoint2::get),
        None => {
            let offset = offset_surface_parameters_with_tolerance_with_index_and_budget(
                index,
                surface,
                center,
                None,
                Some(radius + tolerance),
                geometry_budget,
            )?;
            if offset.is_some() {
                offset
            } else {
                blend_surface_parameters_inner(
                    index,
                    surface,
                    &BlendSurfaceFit {
                        point: center,
                        seed: None,
                        fit_tolerance: None,
                        grid: BlendParameterGrid::Disabled,
                        section_domain: BlendSectionDomain::Canonical,
                        depth: depth + 1,
                    },
                    geometry_budget,
                )?
            }
        }
        Some(SolvedSurfaceGeometry::Cone(cone)) => cone_generator_foot_parameters(cone, center),
        geometry => geometry
            .and_then(|geometry| {
                cadmpeg_ir::eval::analytic_surface_parameters_solved(geometry, center)
            })
            .map(Point2::from),
    })
}

/// The parameters of the point closest to `point` on the cone generator in
/// the meridian half-plane of `point`. In axial and radial coordinates
/// `(h, ρ)` the generator is `(v, R + v·tan α)`, and its foot is
/// `v = h·cos²α + (ρ - R)·sin α·cos α`.
fn cone_generator_foot_parameters(
    cone: &cadmpeg_ir::geometry::analytic::ConeSurface,
    point: Point3,
) -> Option<Point2> {
    use cadmpeg_ir::math::portable::Portable;

    let origin = cone.origin().get();
    let axis = *cone.frame().axis().as_raw();
    let reference = *cone.frame().reference().as_raw();
    let transverse = axis.cross(reference);
    let offset = Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
    let (x, y, height) = (
        offset.dot(reference),
        offset.dot(transverse),
        offset.dot(axis),
    );
    let ratio = cone.ratio().get();
    let angle = (y / ratio).portable_atan2(x);
    let radial = x.hypot(y / ratio);
    let (sine, cosine) = cone.half_angle().get().portable_sin_cos();
    let along = height * cosine * cosine + (radial - cone.radius().get()) * sine * cosine;
    let parameters = Point2::new(angle, along);
    parameters.is_finite().then_some(parameters)
}

fn blend_surface_contact_direction_with_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Vector3>, cadmpeg_core::decode::ResourceLimit> {
    if depth >= 32 {
        return Ok(None);
    }
    let Some(CircularBlendDefinition { spine, .. }) =
        blend_surface_definition_with_index(index, surface)
    else {
        return Ok(None);
    };
    let Some(u) =
        closest_spine_parameter_with_index_and_budget(index, spine, point, None, geometry_budget)
    else {
        return Ok(None);
    };
    let Some(frame) =
        blend_surface_frame_with_index_and_budget(index, surface, u, depth + 1, geometry_budget)?
    else {
        return Ok(None);
    };
    let Some(radial) = FiniteVector3::new(Vector3::new(
        point.x - frame.0.x,
        point.y - frame.0.y,
        point.z - frame.0.z,
    ))
    .and_then(FiniteVector3::unit_nonzero) else {
        return Ok(None);
    };
    let sweep = signed_angle(frame.2, frame.3, frame.1);
    if !sweep.is_finite() || sweep.abs() <= EPS_BLEND_EXACT_GEOMETRY {
        return Ok(None);
    }
    let angle = signed_angle(frame.2, radial, frame.1);
    let within_section = (-2..=2)
        .map(|turn| (angle + f64::from(turn) * std::f64::consts::TAU) / sweep)
        .any(|v| BlendSectionDomain::Canonical.contains(v));
    // The section angle selects the contact direction within the section
    // plane. The radial component along the spine tangent stays, so a
    // station whose radial is not normal to the tangent, such as a vertex of
    // a polyline spine, keeps the contact on the station ball toward `point`.
    let candidate = if within_section {
        ball_point(frame, radial)
    } else {
        let along = radial.dot(frame.1);
        let across = Vector3::new(
            radial.x - along * frame.1.x,
            radial.y - along * frame.1.y,
            radial.z - along * frame.1.z,
        )
        .norm();
        let boundary_point = |v: f64| {
            let boundary = blend_surface_point_from_frame(frame, v);
            FiniteVector3::new(Vector3::new(
                along * frame.1.x + across * (boundary.x - frame.0.x) / frame.4,
                along * frame.1.y + across * (boundary.y - frame.0.y) / frame.4,
                along * frame.1.z + across * (boundary.z - frame.0.z) / frame.4,
            ))
            .and_then(FiniteVector3::unit_nonzero)
            .map(|direction| ball_point(frame, direction))
        };
        let (Some(first), Some(last)) = (boundary_point(0.0), boundary_point(1.0)) else {
            return Ok(None);
        };
        if Point3::distance(first, point) <= Point3::distance(last, point) {
            first
        } else {
            last
        }
    };
    Ok(FiniteVector3::new(Vector3::new(
        candidate.x - point.x,
        candidate.y - point.y,
        candidate.z - point.z,
    ))
    .and_then(FiniteVector3::unit_nonzero))
}

/// The point of the ball of `frame` in the unit `direction` from its centre.
fn ball_point(frame: BlendSurfaceFrame, direction: Vector3) -> Point3 {
    Point3::new(
        frame.0.x + frame.4 * direction.x,
        frame.0.y + frame.4 * direction.y,
        frame.0.z + frame.4 * direction.z,
    )
}

pub(super) fn model_curve_point_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    curve: &CurveId,
    parameter: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    let Some(carrier) = index.curves(curve.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
            .within_work_slice(geometry_budget, |admission| {
                cadmpeg_ir::eval::decode::curve_point(admission, &carrier.geometry, parameter)
            }),
    )
    .map(|point| point.map(cadmpeg_ir::units::FinitePoint3::get))
}

fn model_curve_tangent_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    curve: &CurveId,
    parameter: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Vector3>, cadmpeg_core::decode::ResourceLimit> {
    let Some(carrier) = index.curves(curve.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
            .within_work_slice(geometry_budget, |admission| {
                cadmpeg_ir::eval::decode::curve_tangent(admission, &carrier.geometry, parameter)
            }),
    )
    .map(|tangent| tangent.and_then(cadmpeg_ir::units::FiniteVector3::unit_nonzero))
}

/// Return the closest spine parameter to one model point.
#[cfg(test)]
pub(crate) fn closest_spine_parameter(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    curve: &CurveId,
    point: Point3,
    seed: Option<f64>,
) -> Option<f64> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    closest_spine_parameter_with_index_and_budget(&index, curve, point, seed, &geometry_budget)
}

pub(super) fn closest_spine_parameter_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    curve: &CurveId,
    point: Point3,
    seed: Option<f64>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Option<f64> {
    let carrier = index.curves(curve.as_str(), cadmpeg_ir::index::StandardIndex)?;
    match carrier.geometry.solved() {
        Some(SolvedCurveGeometry::Line(line_curve)) => {
            let origin = line_curve.origin().get();
            let direction = *line_curve.direction().as_raw();
            Some(
                (point.x - origin.x) * direction.x
                    + (point.y - origin.y) * direction.y
                    + (point.z - origin.z) * direction.z,
            )
        }
        Some(geometry @ (SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_))) => {
            closest_periodic_analytic_curve_parameter_with_budget(
                geometry,
                point,
                seed,
                geometry_budget,
            )
        }
        Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
            closest_nurbs_curve_parameter_with_budget(nurbs, point, seed, geometry_budget)
        }
        _ => None,
    }
}

fn closest_periodic_analytic_curve_parameter_with_budget(
    geometry: &SolvedCurveGeometry,
    point: Point3,
    seed: Option<f64>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Option<f64> {
    if seed.is_some_and(|seed| !seed.is_finite()) {
        return None;
    }
    let (center, axis, reference, ellipse) = match geometry {
        SolvedCurveGeometry::Circle(circle_curve) => {
            let center = circle_curve.center().get();
            let axis = circle_curve.frame().axis().as_raw();
            let ref_direction = circle_curve.frame().reference().as_raw();
            (center, *axis, *ref_direction, None)
        }
        SolvedCurveGeometry::Ellipse(ellipse_curve) => {
            let center = ellipse_curve.center().get();
            let axis = ellipse_curve.frame().axis().as_raw();
            let major_direction = ellipse_curve.frame().reference().as_raw();
            (center, *axis, *major_direction, Some(ellipse_curve))
        }
        _ => return None,
    };
    let transverse = axis.cross(reference);
    let delta = Vector3::new(point.x - center.x, point.y - center.y, point.z - center.z);
    let phase = delta.dot(transverse).atan2(delta.dot(reference));
    if !phase.is_finite() {
        return None;
    }
    let circle_parameter = seed.map_or(phase, |seed| {
        phase + ((seed - phase) / std::f64::consts::TAU).round() * std::f64::consts::TAU
    });
    if !circle_parameter.is_finite() {
        return None;
    }
    let Some(ellipse_curve) = ellipse else {
        return Some(circle_parameter);
    };
    let anchor = seed.unwrap_or(phase);
    let major_radius = ellipse_curve.major_radius().get();
    let minor_radius = ellipse_curve.minor_radius().get();
    let x = delta.dot(reference);
    let y = delta.dot(transverse);
    // The normal offset is constant over the ellipse. Normalize its planar
    // objective before forming products or ranking candidate parameters.
    let scale = major_radius.max(minor_radius).max(x.abs()).max(y.abs());
    let (major_radius, minor_radius, x, y) = (
        major_radius / scale,
        minor_radius / scale,
        x / scale,
        y / scale,
    );
    let difference = minor_radius * minor_radius - major_radius * major_radius;
    let coefficients = [
        -minor_radius * y,
        2.0 * (difference + major_radius * x),
        0.0,
        2.0 * (major_radius * x - difference),
        minor_radius * y,
    ];
    let constant_distance = coefficients.iter().all(|coefficient| *coefficient == 0.0);
    let roots = real_polynomial_roots(&coefficients)?;
    let parameters = roots
        .into_iter()
        .map(|root| 2.0 * root.atan())
        .chain([0.0, std::f64::consts::PI])
        .chain(constant_distance.then_some(anchor))
        .map(|parameter| {
            parameter
                + ((anchor - parameter) / std::f64::consts::TAU).round() * std::f64::consts::TAU
        });
    let mut candidates = Vec::new();
    for parameter in parameters {
        if !geometry_budget.charge() {
            return None;
        }
        candidates.push((
            parameter,
            (major_radius * parameter.cos() - x).hypot(minor_radius * parameter.sin() - y),
        ));
    }
    closest_parameter_candidates(candidates, Some(anchor))
        .and_then(|parameters| parameters.into_iter().next())
}

/// Return the real roots of one polynomial given in coefficient order.
pub(crate) fn real_polynomial_roots(coefficients: &[f64]) -> Option<Vec<f64>> {
    if coefficients
        .iter()
        .any(|coefficient| !coefficient.is_finite())
    {
        return None;
    }
    let mut roots = polynomial_roots_in_unit_interval(coefficients)?;
    let reversed = coefficients.iter().rev().copied().collect::<Vec<_>>();
    let reversed_roots = polynomial_roots_in_unit_interval(&reversed)?;
    roots.extend(
        reversed_roots
            .into_iter()
            .filter(|root| *root != 0.0)
            .map(f64::recip),
    );
    roots.sort_by(f64::total_cmp);
    roots.dedup_by(|first, second| {
        (*first - *second).abs() <= 256.0 * f64::EPSILON * first.abs().max(second.abs()).max(1.0)
    });
    Some(roots)
}

fn polynomial_roots_in_unit_interval(coefficients: &[f64]) -> Option<Vec<f64>> {
    fn solve_small(coeffs: &[f64], out: &mut [f64], out_len: &mut usize) -> Option<()> {
        let mut push_root = |r: f64| {
            let slot = out.get_mut(*out_len)?;
            *slot = r;
            *out_len += 1;
            Some(())
        };
        let mut len = coeffs.len();
        while len > 0 && coeffs[len - 1] == 0.0 {
            len -= 1;
        }
        if len <= 1 {
            return Some(());
        }
        let degree = len - 1;
        let scale = coeffs[..len]
            .iter()
            .fold(0.0_f64, |scale, c| scale.max(c.abs()));
        if !scale.is_finite() || scale == 0.0 {
            return Some(());
        }
        let mut norm = [0.0_f64; 16];
        for (dst, &src) in norm[..len].iter_mut().zip(&coeffs[..len]) {
            *dst = src / scale;
        }
        if degree == 1 {
            let root = -norm[0] / norm[1];
            if !root.is_finite() {
                return None;
            }
            if (-1.0..=1.0).contains(&root) {
                push_root(root)?;
            }
            return Some(());
        }
        let mut deriv = [0.0_f64; 15];
        for (i, (dst, &c)) in deriv[..degree].iter_mut().zip(&norm[1..len]).enumerate() {
            *dst = c * cadmpeg_core::convert::f64_from_index(i + 1)?;
        }
        let mut crit_buf = [0.0_f64; 32];
        let mut crit_len = 0usize;
        solve_small(&deriv[..degree], &mut crit_buf, &mut crit_len)?;
        let critical = &mut crit_buf[..crit_len];
        critical.sort_by(f64::total_cmp);
        let mut dedup_len = 0usize;
        for i in 0..crit_len {
            if dedup_len == 0
                || (critical[dedup_len - 1] - critical[i]).abs()
                    > 64.0
                        * f64::EPSILON
                        * critical[dedup_len - 1]
                            .abs()
                            .max(critical[i].abs())
                            .max(1.0)
            {
                critical[dedup_len] = critical[i];
                dedup_len += 1;
            }
        }
        let critical = &critical[..dedup_len];
        let norm_slice = &norm[..len];
        let value = |parameter| polynomial_value(norm_slice, parameter);
        let tolerance = |parameter: f64| {
            256.0
                * f64::EPSILON
                * norm_slice.iter().rev().fold(0.0, |bound, coefficient| {
                    bound * parameter.abs() + coefficient.abs()
                })
        };
        for &root in critical {
            if value(root).abs() <= tolerance(root) {
                push_root(root)?;
            }
        }
        let mut part = [0.0_f64; 34];
        part[0] = -1.0;
        part[1..=dedup_len].copy_from_slice(critical);
        part[dedup_len + 1] = 1.0;
        for pair in part[..dedup_len + 2].windows(2) {
            let mut lower = pair[0];
            let mut upper = pair[1];
            let mut lower_value = value(lower);
            let upper_value = value(upper);
            if lower_value.abs() <= tolerance(lower) {
                push_root(lower)?;
                continue;
            }
            if upper_value.abs() <= tolerance(upper) {
                push_root(upper)?;
                continue;
            }
            if lower_value.is_sign_positive() == upper_value.is_sign_positive() {
                continue;
            }
            for _ in 0..128 {
                let middle = lower + (upper - lower) * 0.5;
                if middle == lower || middle == upper {
                    break;
                }
                let middle_value = value(middle);
                if middle_value.abs() <= tolerance(middle) {
                    lower = middle;
                    upper = middle;
                    break;
                }
                if middle_value.is_sign_positive() == lower_value.is_sign_positive() {
                    lower = middle;
                    lower_value = middle_value;
                } else {
                    upper = middle;
                }
            }
            push_root(lower + (upper - lower) * 0.5)?;
        }
        Some(())
    }

    if coefficients.len() <= 16 {
        let mut buf = [0.0_f64; 32];
        let mut len = 0usize;
        if solve_small(coefficients, &mut buf, &mut len).is_some() {
            return Some(buf[..len].to_vec());
        }
    }
    let mut coefficients = coefficients.to_vec();
    while coefficients
        .last()
        .is_some_and(|coefficient| *coefficient == 0.0)
    {
        coefficients.pop();
    }
    if coefficients.is_empty() {
        return Some(Vec::new());
    }
    let degree = coefficients.len().checked_sub(1)?;
    if degree == 0 {
        return Some(Vec::new());
    }
    let scale = coefficients
        .iter()
        .fold(0.0_f64, |scale, coefficient| scale.max(coefficient.abs()));
    if !scale.is_finite() || scale == 0.0 {
        return Some(Vec::new());
    }
    for coefficient in &mut coefficients {
        *coefficient /= scale;
    }
    if degree == 1 {
        let root = -coefficients[0] / coefficients[1];
        return root.is_finite().then(|| {
            if (-1.0..=1.0).contains(&root) {
                vec![root]
            } else {
                Vec::new()
            }
        });
    }
    let derivative = coefficients
        .iter()
        .enumerate()
        .skip(1)
        .map(|(degree, coefficient)| {
            Some(*coefficient * cadmpeg_core::convert::f64_from_index(degree)?)
        })
        .collect::<Option<Vec<_>>>()?;
    let mut critical = polynomial_roots_in_unit_interval(&derivative)?;
    critical.sort_by(f64::total_cmp);
    critical.dedup_by(|first, second| {
        (*first - *second).abs() <= 64.0 * f64::EPSILON * first.abs().max(second.abs()).max(1.0)
    });
    let value = |parameter| polynomial_value(&coefficients, parameter);
    let tolerance = |parameter: f64| {
        256.0
            * f64::EPSILON
            * coefficients.iter().rev().fold(0.0, |bound, coefficient| {
                bound * parameter.abs() + coefficient.abs()
            })
    };
    let mut roots = critical
        .iter()
        .copied()
        .filter(|root| value(*root).abs() <= tolerance(*root))
        .collect::<Vec<_>>();
    let partitions = std::iter::once(-1.0)
        .chain(critical)
        .chain(std::iter::once(1.0))
        .collect::<Vec<_>>();
    for pair in partitions.windows(2) {
        let mut lower = pair[0];
        let mut upper = pair[1];
        let mut lower_value = value(lower);
        let upper_value = value(upper);
        if lower_value.abs() <= tolerance(lower) {
            roots.push(lower);
            continue;
        }
        if upper_value.abs() <= tolerance(upper) {
            roots.push(upper);
            continue;
        }
        if lower_value.is_sign_positive() == upper_value.is_sign_positive() {
            continue;
        }
        for _ in 0..128 {
            let middle = lower + (upper - lower) * 0.5;
            if middle == lower || middle == upper {
                break;
            }
            let middle_value = value(middle);
            if middle_value.abs() <= tolerance(middle) {
                lower = middle;
                upper = middle;
                break;
            }
            if middle_value.is_sign_positive() == lower_value.is_sign_positive() {
                lower = middle;
                lower_value = middle_value;
            } else {
                upper = middle;
            }
        }
        roots.push(lower + (upper - lower) * 0.5);
    }
    roots.sort_by(f64::total_cmp);
    roots.dedup_by(|first, second| {
        (*first - *second).abs() <= 256.0 * f64::EPSILON * first.abs().max(second.abs()).max(1.0)
    });
    Some(roots)
}

fn polynomial_value(coefficients: &[f64], parameter: f64) -> f64 {
    coefficients
        .iter()
        .rev()
        .fold(0.0, |value, coefficient| value * parameter + coefficient)
}

/// Return the closest parameter on a model NURBS curve within the geometry budget.
pub(crate) fn closest_nurbs_curve_parameter_with_budget(
    curve: &NurbsCurve,
    point: Point3,
    seed: Option<f64>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Option<f64> {
    let Ok(degree) = usize::try_from(curve.degree()) else {
        return None;
    };
    let count = curve.pole_rows().count();
    if !point.is_finite() {
        return None;
    }
    let (Some(lower), Some(upper)) = (curve.knots().get(degree), curve.knots().get(count)) else {
        return None;
    };
    let domain = [*lower, *upper];
    if domain[0] >= domain[1] || seed.is_some_and(|seed| !seed.is_finite()) {
        return None;
    }
    let search_seed = seed.map(|seed| canonical_periodic_parameter(domain, curve.periodic(), seed));
    let mut weights = Vec::new();
    if curve.pole_rows().weight_at(0).is_some() {
        weights.try_reserve_exact(count).ok()?;
        for index in 0..count {
            let weight = curve.pole_rows().weight_at(index)?;
            weights.push(weight);
        }
        if weights.iter().any(|weight| *weight <= 0.0) {
            return None;
        }
    }
    let coordinate_scale = curve
        .control_points()
        .iter()
        .flat_map(|control| [control.x, control.y, control.z])
        .chain([point.x, point.y, point.z])
        .fold(1.0_f64, |scale, value| scale.max(value.abs()));
    let residuals: Vec<Point3> = curve
        .control_points()
        .iter()
        .map(|control| {
            Point3::new(
                control.x - point.x,
                control.y - point.y,
                control.z - point.z,
            )
        })
        .collect();
    let controls = positive_controls(
        &residuals,
        (!weights.is_empty()).then_some(weights.as_slice()),
    )?;
    let spans = homogeneous_spans(degree, curve.knots(), &controls)?;
    let homogeneous = HomogeneousCurveSpans {
        extraction: spans,
        coordinate_tolerance: 64.0 * f64::EPSILON * coordinate_scale,
    };
    let candidates =
        stationary_rational_distance_candidates(&homogeneous, search_seed, geometry_budget)?;
    let parameters = closest_parameter_candidates(candidates, search_seed)?;
    let parameters = lift_periodic_parameters(parameters, domain, curve.periodic(), seed);
    parameters.into_iter().next()
}

fn signed_angle(first: Vector3, second: Vector3, axis: Vector3) -> f64 {
    first.cross(second).dot(axis).atan2(first.dot(second))
}

fn rodrigues_rotate(vector: Vector3, axis: Vector3, angle: f64) -> Vector3 {
    let cross = axis.cross(vector);
    let dot = axis.dot(vector);
    Vector3::new(
        vector.x * angle.cos() + cross.x * angle.sin() + axis.x * dot * (1.0 - angle.cos()),
        vector.y * angle.cos() + cross.y * angle.sin() + axis.y * dot * (1.0 - angle.cos()),
        vector.z * angle.cos() + cross.z * angle.sin() + axis.z * dot * (1.0 - angle.cos()),
    )
}

/// Return the base carrier and accumulated distance of an offset lineage.
#[cfg(any(test, feature = "test-support"))]
pub fn surface_offset_lineage(
    ir: &CadIr,
    surface: &SurfaceId,
    depth: usize,
) -> Result<Option<(SurfaceId, f64)>, cadmpeg_core::decode::ResourceLimit> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    Ok(
        surface_offset_lineage_with_index(&index, surface, depth, &service_decode_context())?
            .map(|(base, distance)| (base.clone(), distance)),
    )
}

#[cfg(test)]
mod tests;

/// Face vertices of one blend at whose nearest spine parameters its rail
/// order is read.
const RAIL_ORDER_STATIONS: usize = 8;

/// The serialized ordinal of the support whose contact is the `s = 0` rail of
/// the blend `surface` at each spine parameter in `stations` whose section
/// evaluates. `None` when no section evaluates or two sections disagree.
fn blend_rail_start_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    stations: &[f64],
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<usize>, cadmpeg_core::decode::ResourceLimit> {
    let mut rail_start = None;
    let mut contact_seeds = BlendContactSeedCache::default();
    for station in stations {
        let mut found = None;
        for allow_offset_contact in [false, true] {
            if let Some((_, start)) = blend_section_frame_with_index_and_budget_and_options(
                index,
                surface,
                *station,
                depth,
                allow_offset_contact,
                &mut contact_seeds,
                geometry_budget,
            )? {
                found = Some(start);
                break;
            }
        }
        let Some(found) = found else {
            continue;
        };
        if rail_start.is_some_and(|start| start != found) {
            return Ok(None);
        }
        rail_start = Some(found);
    }
    Ok(rail_start)
}

/// The rail order of the blend `surface` on `spine`, read at the spine
/// parameters nearest at most [`RAIL_ORDER_STATIONS`] of `points` under a
/// work slice of its own: the serialized ordinal of its `s = 0` support, or
/// `None` when no section there evaluates or two sections disagree.
fn blend_rail_start_at_points(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    spine: &CurveId,
    points: &[Point3],
    depth: usize,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<Option<usize>, cadmpeg_core::decode::ResourceLimit> {
    let geometry_budget =
        GeometryWorkBudget::from_context(ctx, super::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK);
    let stride = points.len().div_ceil(RAIL_ORDER_STATIONS).max(1);
    let mut stations = Vec::new();
    for point in points.iter().step_by(stride) {
        if let Some(station) = closest_spine_parameter_with_index_and_budget(
            index,
            spine,
            *point,
            None,
            &geometry_budget,
        ) {
            stations.push(station);
        }
    }
    blend_rail_start_with_index_and_budget(index, surface, &stations, depth, &geometry_budget)
}

/// The rail order that every section of the blend `surface` takes where it
/// does not evaluate: its rail order at the vertices of its faces
/// ([`blend_rail_start_at_points`]).
fn settled_blend_rail_start(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    depth: usize,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<Option<usize>, cadmpeg_core::decode::ResourceLimit> {
    let Some(CircularBlendDefinition { spine, .. }) =
        blend_surface_definition_with_index(index, surface)
    else {
        return Ok(None);
    };
    let ir = index.ir();
    let faces: BTreeSet<&cadmpeg_ir::ids::FaceId> = ir
        .geometry
        .faces
        .iter()
        .filter(|face| face.surface == *surface)
        .map(|face| &face.id)
        .collect();
    if faces.is_empty() {
        return Ok(None);
    }
    let loops: BTreeSet<&cadmpeg_ir::ids::LoopId> = ir
        .geometry
        .loops
        .iter()
        .filter(|loop_| faces.contains(&loop_.face))
        .map(|loop_| &loop_.id)
        .collect();
    let mut points = Vec::new();
    for coedge in &ir.geometry.coedges {
        if !loops.contains(&coedge.owner_loop) {
            continue;
        }
        let Some(edge) = index.edges(coedge.edge.as_str(), cadmpeg_ir::index::StandardIndex) else {
            continue;
        };
        for vertex in [edge.start(), edge.end()].into_iter().flatten() {
            let Some(point) = index
                .vertices(vertex.as_str(), cadmpeg_ir::index::StandardIndex)
                .and_then(|vertex| {
                    index.points(vertex.point.as_str(), cadmpeg_ir::index::StandardIndex)
                })
                .map(|point| point.position().get())
            else {
                continue;
            };
            if !points.contains(&point) {
                points.push(point);
            }
        }
    }
    blend_rail_start_at_points(index, surface, spine, &points, depth, ctx)
}

/// A support lane that pcurve completion derived on a blend: the
/// intersection construction, its side, and the geometry the lane had.
type DerivedLane = (cadmpeg_ir::ids::ProceduralCurveId, usize, PcurveGeometry);

/// The rail orders in which pcurve completion stated its lanes on blends,
/// which [`state_blend_supports_in_rail_order`] reads.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct CompletedRailOrders {
    /// The blends whose rail order completion read from their sections only
    /// as the serialized order.
    serialized: BTreeSet<String>,
    /// The NURBS lanes that completion derived on each blend whose rail order
    /// it assumed and did not read from a section.
    assumed: BTreeMap<SurfaceId, Vec<DerivedLane>>,
}

impl CompletedRailOrders {
    /// The sides of the intersection constructions from `procedural_start`
    /// that state a support pcurve.
    pub(crate) fn stated_lanes(
        ir: &cadmpeg_ir::document::CadIr,
        procedural_start: usize,
    ) -> BTreeSet<(usize, usize)> {
        let mut stated = BTreeSet::new();
        for (index, procedural) in ir
            .geometry
            .procedural_curves
            .iter()
            .enumerate()
            .skip(procedural_start)
        {
            let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
            else {
                continue;
            };
            for (side, support) in context.sides().iter().enumerate() {
                if support.pcurve.is_some() {
                    stated.insert((index, side));
                }
            }
        }
        stated
    }

    /// Record the rail orders of one completion: `read` holds the orders
    /// each blend read from its sections, and `assumed` the blends whose
    /// order it assumed. The lanes it derived are the lanes from
    /// `procedural_start` that are not in `stated_before` and do not copy one
    /// of the first `stored_pcurves` pcurve carriers, which the source
    /// stores.
    pub(crate) fn record(
        &mut self,
        ir: &cadmpeg_ir::document::CadIr,
        (procedural_start, stated_before, stored_pcurves): (
            usize,
            &BTreeSet<(usize, usize)>,
            usize,
        ),
        assumed: &BTreeSet<String>,
        read: &BTreeMap<String, BTreeSet<usize>>,
    ) {
        for (surface, starts) in read {
            if starts.len() == 1 && starts.contains(&0) {
                self.serialized.insert(surface.clone());
            }
        }
        for (index, procedural) in ir
            .geometry
            .procedural_curves
            .iter()
            .enumerate()
            .skip(procedural_start)
        {
            let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
            else {
                continue;
            };
            for (side, support) in context.sides().iter().enumerate() {
                let (Some(surface), Some(pcurve)) = (&support.surface, &support.pcurve) else {
                    continue;
                };
                if stated_before.contains(&(index, side))
                    || !matches!(pcurve.geometry, PcurveGeometry::Nurbs { .. })
                    || !assumed.contains(surface.as_str())
                    || read.contains_key(surface.as_str())
                    || ir
                        .geometry
                        .pcurves
                        .iter()
                        .take(stored_pcurves)
                        .any(|stored| stored.geometry == pcurve.geometry)
                {
                    continue;
                }
                self.assumed.entry(surface.clone()).or_default().push((
                    procedural.id.clone(),
                    side,
                    pcurve.geometry.clone(),
                ));
            }
        }
    }

    /// Restate in the swapped rail order of the blend `surface` the lanes
    /// that completion derived on it under an assumed order, and the coedge
    /// pcurves of its faces that copy them: `s` becomes `1 - s`.
    fn restate_swapped(&self, ir: &mut cadmpeg_ir::document::CadIr, swapped: &[SurfaceId]) {
        let mut curves = BTreeMap::new();
        let mut uses = BTreeMap::new();
        for surface in swapped {
            if let Some(lanes) = self.assumed.get(surface) {
                uses.insert(surface, (lanes, BTreeSet::new()));
                for (id, side, derived) in lanes {
                    curves
                        .entry(id)
                        .or_insert_with(Vec::new)
                        .push((side, derived));
                }
            }
        }
        if uses.is_empty() {
            return;
        }
        for procedural in &mut ir.geometry.procedural_curves {
            let Some(lanes) = curves.get(&procedural.id) else {
                continue;
            };
            for &(side, derived) in lanes {
                procedural.edit_definition(|definition| {
                    let ProceduralCurveDefinition::Intersection { context, .. } = definition else {
                        return;
                    };
                    let flipped = context.sides()[*side]
                        .pcurve
                        .as_ref()
                        .filter(|pcurve| {
                            pcurve.parameter_range.is_none() && pcurve.geometry == *derived
                        })
                        .and_then(|_| section_parameter_flipped(derived));
                    if let Some(flipped) = flipped {
                        context.set_unmapped_pcurve(*side, Some(flipped));
                    }
                });
            }
        }
        let faces: BTreeMap<_, _> = ir
            .geometry
            .faces
            .iter()
            .filter(|face| uses.contains_key(&face.surface))
            .map(|face| (&face.id, &face.surface))
            .collect();
        let loops: BTreeMap<_, _> = ir
            .geometry
            .loops
            .iter()
            .filter_map(|item| Some((&item.id, *faces.get(&item.face)?)))
            .collect();
        for coedge in &ir.geometry.coedges {
            if let Some((_, used)) = loops
                .get(&coedge.owner_loop)
                .and_then(|surface| uses.get_mut(*surface))
            {
                used.extend(coedge.pcurves.iter().map(|item| &item.pcurve));
            }
        }
        let positions: BTreeMap<_, _> = ir
            .geometry
            .pcurves
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id.clone(), i))
            .collect();
        for surface in swapped {
            let Some((lanes, used)) = uses.get(surface) else {
                continue;
            };
            for id in used {
                let Some(&position) = positions.get(*id) else {
                    continue;
                };
                let pcurve = &mut ir.geometry.pcurves[position];
                if !lanes
                    .iter()
                    .any(|(_, _, derived)| pcurve.geometry == *derived)
                {
                    continue;
                }
                if let Some(flipped) = section_parameter_flipped(&pcurve.geometry) {
                    pcurve.geometry = flipped;
                }
            }
        }
    }
}

/// The NURBS pcurve `geometry` on a blend with its section parameter `s`
/// reversed to `1 - s`.
fn section_parameter_flipped(geometry: &PcurveGeometry) -> Option<PcurveGeometry> {
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return None;
    };
    let mut nurbs = nurbs.clone();
    nurbs
        .try_map_control_points(|_, point| {
            let Point2 { u, v } = point.get();
            cadmpeg_ir::units::FinitePoint2::new(Point2::new(u, 1.0 - v)).ok_or(())
        })
        .ok()?;
    Some(PcurveGeometry::Nurbs { nurbs })
}

/// State each constant-radius circular blend that no solved cache carries
/// with its supports in rail order: the support whose contact is the `s = 0`
/// rail of the stored `(t, s)` parameterization (`parasolid.md` §6.5) comes
/// first, so that the construction's `v` runs from its first support and the
/// FIN and intersection pcurves on the blend keep their stored parameters.
/// The rail order is read at the spine parameters nearest the vertices of the
/// blend's faces; a blend whose sections there do not evaluate, or disagree,
/// keeps its serialized order. Each blend reads its rail order under a work
/// slice of its own. A blend whose lanes `completed` states in the serialized
/// order, read from its sections, keeps that order. A reordered blend whose
/// lanes completion derived under an assumed order takes those lanes, and the
/// coedge pcurves that copy them, in its new order. Returns the number of
/// blends reordered.
///
/// # Errors
///
/// Returns the budget refusal of a section evaluation.
pub fn state_blend_supports_in_rail_order(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut cadmpeg_ir::document::CadIr,
    completed: &CompletedRailOrders,
) -> Result<usize, cadmpeg_core::decode::ResourceLimit> {
    state_blend_supports_in_rail_order_with_solves(ctx, ir, completed, None)
}

/// One blend whose rail order [`state_blend_supports_in_rail_order`] reads.
struct RailCandidate<'a> {
    surface: &'a SurfaceId,
    procedural: &'a cadmpeg_ir::ids::ProceduralSurfaceId,
    spine: &'a CurveId,
    points: &'a [Point3],
}

pub(crate) mod rail_inputs;

/// [`state_blend_supports_in_rail_order`], with the rail orders read as
/// [`ReplaySolves::rail_starts`] states.
///
/// # Errors
///
/// Returns the budget refusal of a section evaluation.
pub fn state_blend_supports_in_rail_order_with_solves(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut cadmpeg_ir::document::CadIr,
    completed: &CompletedRailOrders,
    solves: Option<&ReplaySolves>,
) -> Result<usize, cadmpeg_core::decode::ResourceLimit> {
    let reordered = {
        type Lookup<K, V> = std::collections::HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;
        type Membership<K> = std::collections::HashSet<K, cadmpeg_ir::index::FastBuildHasher>;
        let proc_surfaces: Membership<&str> = ir
            .geometry
            .surfaces
            .iter()
            .filter_map(|surface| {
                matches!(surface.geometry, SurfaceGeometry::Procedural { .. })
                    .then_some(surface.id.as_str())
            })
            .collect();
        if proc_surfaces.is_empty() {
            return Ok(0);
        }
        let faces: Lookup<&str, &SurfaceId> = ir
            .geometry
            .faces
            .iter()
            .filter(|face| proc_surfaces.contains(face.surface.as_str()))
            .map(|face| (face.id.as_str(), &face.surface))
            .collect();
        if faces.is_empty() {
            return Ok(0);
        }
        let mut loop_faces: Lookup<&str, &str> = Lookup::default();
        for loop_ in &ir.geometry.loops {
            if faces.contains_key(loop_.face.as_str()) {
                loop_faces.insert(loop_.id.as_str(), loop_.face.as_str());
            }
        }
        let mut needed_edges: Membership<&str> = Membership::default();
        for coedge in &ir.geometry.coedges {
            if loop_faces.contains_key(coedge.owner_loop.as_str()) {
                needed_edges.insert(coedge.edge.as_str());
            }
        }
        let mut edge_ends: Lookup<&str, [Option<&str>; 2]> = Lookup::default();
        let mut needed_vertices: Membership<&str> = Membership::default();
        for edge in &ir.geometry.edges {
            if needed_edges.contains(edge.id.as_str()) {
                let ends = [
                    edge.start().map(cadmpeg_ir::ids::VertexId::as_str),
                    edge.end().map(cadmpeg_ir::ids::VertexId::as_str),
                ];
                for v in ends.into_iter().flatten() {
                    needed_vertices.insert(v);
                }
                edge_ends.insert(edge.id.as_str(), ends);
            }
        }
        let mut vertex_points: Lookup<&str, &str> = Lookup::default();
        let mut needed_points: Membership<&str> = Membership::default();
        for vertex in &ir.geometry.vertices {
            if needed_vertices.contains(vertex.id.as_str()) {
                vertex_points.insert(vertex.id.as_str(), vertex.point.as_str());
                needed_points.insert(vertex.point.as_str());
            }
        }
        let points_by_id: Lookup<&str, Point3> = ir
            .geometry
            .points
            .iter()
            .filter(|point| needed_points.contains(point.id.as_str()))
            .map(|point| (point.id.as_str(), point.position().get()))
            .collect();
        // The fallback order on a nested support samples vertices in
        // coedge order, while the outer solve groups them by face.
        let mut settled = rail_inputs::Samples::default();
        let mut face_points = Lookup::<&str, Vec<Point3>>::default();
        for coedge in &ir.geometry.coedges {
            let (Some(&face), Some(&ends)) = (
                loop_faces.get(coedge.owner_loop.as_str()),
                edge_ends.get(coedge.edge.as_str()),
            ) else {
                continue;
            };
            let points = face_points.entry(face).or_default();
            for point in ends
                .into_iter()
                .flatten()
                .filter_map(|vertex| vertex_points.get(vertex).copied())
                .filter_map(|point_id| points_by_id.get(point_id).copied())
            {
                points.push(point);
                if let Some(&surface) = faces.get(face) {
                    let ordered = settled.entry(surface).or_default();
                    if !ordered.contains(&point) {
                        ordered.push(point);
                    }
                }
            }
        }
        let mut surface_points = Lookup::<&SurfaceId, Vec<Point3>>::default();
        for face in &ir.geometry.faces {
            if let Some(points) = face_points.get(face.id.as_str()) {
                let known = surface_points.entry(&face.surface).or_default();
                for point in points {
                    if !known.contains(point) {
                        known.push(*point);
                    }
                }
            }
        }
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let mut candidates = Vec::new();
        for surface in &ir.geometry.surfaces {
            let SurfaceGeometry::Procedural {
                construction,
                cache: None,
            } = &surface.geometry
            else {
                continue;
            };
            if completed.serialized.contains(surface.id.as_str()) {
                continue;
            }
            let Some(procedural) = index.procedural_surface_for_surface(
                surface.id.as_str(),
                cadmpeg_ir::index::StandardIndex,
            ) else {
                continue;
            };
            if procedural.id.as_str() != construction.as_str() {
                continue;
            }
            let ProceduralSurfaceDefinition::Blend(payload) = procedural.definition() else {
                continue;
            };
            if payload.native().is_some() {
                continue;
            }
            let Some(CircularBlendDefinition { spine, .. }) =
                blend_surface_definition_from_procedural(procedural)
            else {
                continue;
            };
            let Some(points) = surface_points.get(&surface.id) else {
                continue;
            };
            candidates.push(RailCandidate {
                surface: &surface.id,
                procedural: &procedural.id,
                spine,
                points,
            });
        }
        if candidates.is_empty() {
            return Ok(0);
        }
        let version = solves.and_then(ReplaySolves::version);
        let starts = ReplaySolves::rail_starts(
            solves,
            ctx,
            cadmpeg_core::parallelism(),
            &candidates,
            |ctx, candidate| {
                let run = || {
                    blend_rail_start_at_points(
                        &index,
                        candidate.surface,
                        candidate.spine,
                        candidate.points,
                        0,
                        ctx,
                    )
                };
                match solves {
                    None => run(),
                    Some(shared) => {
                        let key = version
                            .as_ref()
                            .and_then(|state| candidate.key(&index, state, &settled));
                        shared.rail_order(ctx, key, run)
                    }
                }
            },
        )?;
        candidates
            .iter()
            .zip(starts)
            .filter(|(_, start)| *start == Some(1))
            .map(|(candidate, _)| (candidate.procedural.clone(), candidate.surface.clone()))
            .collect::<BTreeMap<_, _>>()
    };
    let mut swapped = Vec::new();
    for procedural in &mut ir.geometry.procedural_surfaces {
        let Some(surface) = reordered.get(&procedural.id) else {
            continue;
        };
        procedural.edit_definition(|definition| {
            let ProceduralSurfaceDefinition::Blend(payload) = definition else {
                return;
            };
            let [first, second] = payload.supports().clone();
            let radius = match payload.radius() {
                BlendRadiusLaw::Constant { signed_radius } => {
                    let magnitude = signed_radius.get().abs();
                    let signed = if second.as_ref().is_some_and(|support| support.reversed) {
                        -magnitude
                    } else {
                        magnitude
                    };
                    BlendRadiusLaw::constant(signed).ok()
                }
                _ => None,
            };
            if let Some(radius) = radius {
                payload.set_supports([second, first]);
                payload.set_radius(radius);
                swapped.push(surface.clone());
            }
        });
    }
    completed.restate_swapped(ir, &swapped);
    Ok(reordered.len())
}
