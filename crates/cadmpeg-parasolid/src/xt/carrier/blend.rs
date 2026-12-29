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
use crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use crate::xt::emitted::replay_solves::ReplaySolves;
#[cfg(any(test, feature = "test-support"))]
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::canal::{canal_parameters, section_turn};
use cadmpeg_ir::eval::edge_range::parameter_in_closed_turn;
use cadmpeg_ir::eval::foot::{
    bounded_pcurve_foot, curve_foot, definitely_farther, surface_foot, Foot, FootAxis, FootJet,
    FootSearch, SecondOrderJet,
};
use cadmpeg_ir::eval::model_surface_partials_by_id;
use cadmpeg_ir::eval::model_surface_point_by_id;
use cadmpeg_ir::eval::pcurve_tangent;
use cadmpeg_ir::eval::swept::offset_base;
use cadmpeg_ir::eval::EvaluationFailure;
use cadmpeg_ir::geometry::nurbs::bezier::{
    homogeneous_spans, positive_controls, HomogeneousBezierSpan,
};
use cadmpeg_ir::geometry::{
    blends::BlendCrossSection, blends::BlendRadiusLaw, nurbs::NurbsCurve, pcurve::PcurveGeometry,
    procedural_curves::ProceduralCurveDefinition, procedural_surfaces::ProceduralSurfaceDefinition,
    ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::math::period::nearest_turn;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint2, FiniteVector3, UnitVector3};
use cadmpeg_ir::topology::owners::loops_from_faces;
use cadmpeg_ir::transform::Turn;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::{BuildHasher, Hash};
use std::sync::Arc;

#[cfg(test)]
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
const BLEND_SECTION_SOURCE_CONTINUATION_DOMAIN: [f64; 2] = [-1.0, 2.0];
const BLEND_SECTION_BOUNDARY_EPSILON: f64 = EPS_BLEND_EXACT_GEOMETRY;
const BLEND_INVERSE_MIN_SWEEP: f64 = EPS_BLEND_EXACT_GEOMETRY;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum BlendSectionDomain {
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

    /// The section parameter of `point` within the domain, on the turn nearest
    /// to `near`, else on that nearest to the arc.
    fn parameter(
        self,
        (center, tangent, first, second, _): BlendSurfaceFrame,
        point: Point3,
        near: Option<f64>,
    ) -> Option<f64> {
        let radial = FiniteVector3::new(point.vector_from(center))?.unit_nonzero()?;
        let alpha = signed_angle(first, second, tangent);
        if !(alpha.is_finite() && alpha.abs() > BLEND_INVERSE_MIN_SWEEP) {
            return None;
        }
        let theta = signed_angle(first, radial, tangent);
        near.into_iter()
            .chain([0.5])
            .find_map(|near| self.clamp_near_boundary(section_turn(theta, alpha, near)))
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

/// The parameter in the domain of `spine` at `u`. A parameter-space curve on a
/// blend can go on past the end of a closed spine that states no period.
fn parameter_on_spine(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    spine: &CurveId,
    u: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<f64, cadmpeg_core::decode::ResourceLimit> {
    let Some(spine) = index
        .curves(spine.as_str(), cadmpeg_ir::index::StandardIndex)
        .and_then(|spine| spine.geometry.solved())
    else {
        return Ok(u);
    };
    match cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
        .within_work_slice(geometry_budget, |admission| {
            parameter_in_closed_turn(admission, spine, u)
                .map_err(EvaluationFailure::<Point3>::ResourceLimit)
        }) {
        Ok(parameter) => Ok(parameter),
        Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit),
        Err(_) => Ok(u),
    }
}

pub(super) fn direct_surface_point_or<E: From<cadmpeg_core::decode::ResourceLimit>>(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    u: f64,
    v: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
    missing: impl FnOnce() -> Result<Option<Point3>, E>,
) -> Result<Option<Point3>, E> {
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

pub(crate) fn decoded_surface_point_with_geometry_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    geometry: &SurfaceGeometry,
    u: f64,
    v: f64,
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    direct_or_model_surface_point(index, surface, u, v, depth, geometry_budget, |admission| {
        cadmpeg_ir::eval::decode::surface_point(admission, geometry, u, v)
    })
}

pub(super) fn direct_or_model_surface_point(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    u: f64,
    v: f64,
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
    direct: impl for<'slice> FnOnce(
        cadmpeg_ir::eval::admission::EvaluationAdmission<'slice, 'slice>,
    ) -> Result<
        cadmpeg_ir::scalar::FinitePoint3,
        EvaluationFailure<Point3>,
    >,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    if depth >= 32 {
        return Ok(None);
    }
    let evaluated =
        match cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
            .within_work_slice(geometry_budget, direct)
        {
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

#[derive(Clone, Copy)]
pub(crate) enum BlendParameterGrid<'a> {
    #[cfg(test)]
    Build,
    Disabled,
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

/// Whether a point of `lane` lies past an end of the section of the blend
/// `surface`, or of the blend below its offsets.
pub(super) fn lane_leaves_blend_section(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    lane: &[Point2],
) -> bool {
    lane.iter()
        .any(|uv| !BlendSectionDomain::Canonical.contains(uv.v))
        && offset_base(index, surface)
            .is_some_and(|(base, _)| blend_surface_definition_with_index(index, &base.id).is_some())
}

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
    #[cfg(test)]
    let built;
    let grid = match grid {
        #[cfg(test)]
        BlendParameterGrid::Build => {
            built = blend_surface_parameter_grid_with_index_and_budget(
                index,
                surface,
                depth + 1,
                geometry_budget,
            )?;
            built.as_deref().unwrap_or_default()
        }
        BlendParameterGrid::Disabled => &[],
        BlendParameterGrid::Provided(grid) => grid,
    };
    let section = || {
        let Some(u) = closest_spine_parameter_with_index_and_budget(
            index,
            spine,
            point,
            seed.map(|seed| seed.u),
            geometry_budget,
        ) else {
            return Ok(None);
        };
        let frame = blend_surface_frame_with_index_and_budget(
            index,
            surface,
            u,
            depth + 1,
            geometry_budget,
        )?;
        Ok(frame.and_then(|frame| {
            let v = section_domain.parameter(frame, point, seed.map(|seed| seed.v))?;
            Some([u, v])
        }))
    };
    let seed_domain = spine_axis(index, spine).domain();
    let fitting = seed.zip(fit_tolerance).filter(|(seed, _)| {
        seed_domain.is_none_or(|[low, high]| (low..=high).contains(&seed.u))
            && section_domain.contains(seed.v)
    });
    if let Some((seed, tolerance)) = fitting {
        let place = blend_surface_point_inner_with_index_and_budget(
            index,
            surface,
            seed.u,
            seed.v,
            depth + 1,
            geometry_budget,
        )?;
        if place.is_some_and(|place| place.distance(point) <= tolerance) {
            return Ok(Some(seed));
        }
    }
    let found = canal_parameters(
        seed.filter(|_| fit_tolerance.is_some())
            .map(|seed| [seed.u, seed.v]),
        section,
        || Ok(blend_grid_starts(grid, point)),
        |start| {
            admitted_blend_parameters(
                index,
                surface,
                point,
                start,
                (fit_tolerance, section_domain),
                depth + 1,
                geometry_budget,
            )
        },
    )?;
    if let Some([u, v]) = found {
        return Ok(Some(Point2::new(u, v)));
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
    let nearest = cadmpeg_ir::eval::foot::nearest_starts(blend_grid_starts(&grid, point), 1);
    Ok(nearest.first().map(|&[u, v]| Point2::new(u, v)))
}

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
        let Some(u) =
            cadmpeg_ir::scalar::interpolate(domain[0], domain[1], f64::from(u_index) / 8.0)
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

fn blend_grid_starts(
    grid: &[(Point2, Point3)],
    point: Point3,
) -> impl Iterator<Item = (f64, [f64; 2])> + '_ {
    grid.iter()
        .map(move |(parameters, place)| (place.distance(point), [parameters.u, parameters.v]))
}

/// The foot of `point` that a search from the start finds, where it is within
/// the tolerance.
fn admitted_blend_parameters(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    [u, v]: [f64; 2],
    (fit_tolerance, section_domain): (Option<f64>, BlendSectionDomain),
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<[f64; 2]>, cadmpeg_core::decode::ResourceLimit> {
    let foot = blend_surface_foot(
        index,
        surface,
        point,
        Point2::new(u, v),
        depth,
        section_domain,
        geometry_budget,
    )?;
    Ok(foot
        .filter(|foot| fit_tolerance.is_none_or(|tolerance| foot.distance <= tolerance))
        .map(|foot| foot.parameters.map(cadmpeg_ir::scalar::FiniteReal::get))
        .filter(|&[_, v]| section_domain.contains(v)))
}

/// The spine parameters of a blend: the domain of a NURBS spine, any value on
/// another one.
fn spine_axis(index: &cadmpeg_ir::index::ModelIndex<'_>, spine: &CurveId) -> FootAxis {
    let curve = index.curves(spine.as_str(), cadmpeg_ir::index::StandardIndex);
    match curve.and_then(|curve| curve.geometry.solved()) {
        Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
            cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)
                .map_or(FootAxis::Free, |domain| {
                    FootAxis::over(domain.into(), nurbs.periodic())
                })
        }
        _ => FootAxis::Free,
    }
}

pub(super) fn blend_surface_parameters_from_grid_for_fit_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    fit_tolerance: f64,
    grid: &[(Point2, Point3)],
    section_domain: BlendSectionDomain,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let found = canal_parameters(
        None,
        || Ok(None),
        || Ok(blend_grid_starts(grid, point)),
        |start| {
            admitted_blend_parameters(
                index,
                surface,
                point,
                start,
                (Some(fit_tolerance), section_domain),
                0,
                geometry_budget,
            )
        },
    )?;
    Ok(found.map(|[u, v]| Point2::new(u, v)))
}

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
    let foot = blend_surface_foot(
        &index,
        surface,
        point,
        parameters,
        depth,
        BlendSectionDomain::Canonical,
        &geometry_budget,
    )?;
    Ok(foot.map(|foot| Point2::new(foot.parameters[0].get(), foot.parameters[1].get())))
}

/// The place of a foot on a blend, and its distance from the point.
#[derive(Clone, Copy)]
struct BlendFoot {
    parameters: [cadmpeg_ir::scalar::FiniteReal; 2],
    distance: f64,
}

fn blend_surface_foot(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    parameters: Point2,
    depth: usize,
    section_domain: BlendSectionDomain,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<BlendFoot>, cadmpeg_core::decode::ResourceLimit> {
    if depth >= 32 {
        return Ok(None);
    }
    let query = BlendFootQuery {
        surface: surface.as_str(),
        point: [point.x, point.y, point.z].map(f64::to_bits),
        start: [parameters.u, parameters.v].map(f64::to_bits),
        section_domain,
    };
    let cache = geometry_budget.blend_frame_cache();
    let known = cache.borrow_mut().blend_foot(query);
    if let Some(KnownFoot(foot)) = known {
        return Ok(foot);
    }
    let foot = search_blend_surface_foot(
        index,
        surface,
        point,
        parameters,
        depth,
        section_domain,
        geometry_budget,
    )?;
    // The place where the work ran out is not a foot.
    if geometry_budget.exhausted() || geometry_budget.ctx.resource_refusal().is_some() {
        return Ok(None);
    }
    let foot = foot
        .filter(|foot| foot.partials.is_some())
        .map(|foot| BlendFoot {
            parameters: foot.parameters,
            distance: foot.distance,
        });
    cache
        .borrow_mut()
        .remember_blend_foot(query, KnownFoot(foot));
    Ok(foot)
}

fn search_blend_surface_foot(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    parameters: Point2,
    depth: usize,
    section_domain: BlendSectionDomain,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Foot<2>>, cadmpeg_core::decode::ResourceLimit> {
    let Some(CircularBlendDefinition { spine, .. }) =
        blend_surface_definition_with_index(index, surface)
    else {
        return Ok(None);
    };
    let u_axis = spine_axis(index, spine);
    let v_axis = FootAxis::between(section_domain.bounds());
    let (Some(seed_u), Some(seed_v)) = (
        cadmpeg_ir::scalar::FiniteReal::new(parameters.u),
        cadmpeg_ir::scalar::FiniteReal::new(parameters.v),
    ) else {
        return Ok(None);
    };
    let search = FootSearch {
        axes: [u_axis, v_axis],
        steps: 24,
        trials: 8,
        reach: 0.0,
    };
    let u_domain = u_axis.domain();
    let point_at = |u: f64, v: f64| {
        blend_surface_point_inner_with_index_and_budget(
            index,
            surface,
            u,
            v,
            depth + 1,
            geometry_budget,
        )
    };
    surface_foot(&search, point, [seed_u, seed_v], |[u, v], limit| {
        let (u, v) = (u.get(), v.get());
        let Some(position) = point_at(u, v)?
            .filter(|position| !definitely_farther(*position, point, limit))
            .and_then(cadmpeg_ir::scalar::FinitePoint3::new)
        else {
            return Ok(None);
        };
        let exact = blend_surface_u_derivative_with_index_and_budget(
            index,
            surface,
            u,
            v,
            depth + 1,
            geometry_budget,
        )?;
        let du = if exact.is_some() {
            exact
        } else {
            let step = parameter_derivative_step(u, u_domain);
            let [before, after] = [u - step, u + step]
                .map(|u| u_domain.map_or(u, |[lower, upper]| u.clamp(lower, upper)));
            let width = after - before;
            if width.is_finite() && width != 0.0 {
                point_at(before, v)?
                    .zip(point_at(after, v)?)
                    .map(|(first, second)| {
                        Vector3::new(
                            (second.x - first.x) / width,
                            (second.y - first.y) / width,
                            (second.z - first.z) / width,
                        )
                    })
            } else {
                None
            }
        };
        let dv = blend_surface_frame_with_index_and_budget(
            index,
            surface,
            u,
            depth + 1,
            geometry_budget,
        )?
        .map(|(_, tangent, first, second, radius)| {
            let alpha = signed_angle(first, second, tangent);
            let radial = Turn::new(tangent, v * alpha).vector(first);
            let section_tangent = tangent.as_raw().cross(radial);
            Vector3::new(
                radius * alpha * section_tangent.x,
                radius * alpha * section_tangent.y,
                radius * alpha * section_tangent.z,
            )
        });
        Ok(Some(FootJet {
            partials: du
                .and_then(FiniteVector3::new)
                .zip(dv.and_then(FiniteVector3::new))
                .map(|(du, dv)| [du, dv]),
            ..FootJet::new(position)
        }))
    })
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

type BlendSurfaceFrame = (Point3, UnitVector3, Vector3, Vector3, f64);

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

#[derive(Clone, Copy)]
pub(super) struct SurfaceFit(pub(super) Option<FinitePoint2>);

impl BitEq for SurfaceFit {
    fn bit_eq(&self, other: &Self) -> bool {
        let bits = |value: &Self| value.0.map(|point| [point.u, point.v].map(f64::to_bits));
        bits(self) == bits(other)
    }
}

/// What a search on a blend found.
#[derive(Clone, Copy)]
struct KnownFoot(Option<BlendFoot>);

impl BitEq for KnownFoot {
    fn bit_eq(&self, other: &Self) -> bool {
        let bits = |foot: &Self| {
            foot.0.map(|foot| {
                let [u, v] = foot.parameters;
                [u.get(), v.get(), foot.distance].map(f64::to_bits)
            })
        };
        bits(self) == bits(other)
    }
}

impl BitEq for UnitVector3 {
    fn bit_eq(&self, other: &Self) -> bool {
        self.as_raw().bit_eq(other.as_raw())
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

/// What decides the foot that a search on a blend finds. A tolerance decides
/// only whether the foot is admitted.
#[derive(Clone, Copy)]
struct BlendFootQuery<'a> {
    surface: &'a str,
    point: [u64; 3],
    start: [u64; 2],
    section_domain: BlendSectionDomain,
}

impl CertKeyRef<BlendFootKey> for BlendFootQuery<'_> {
    fn key_hash(&self) -> u64 {
        hash_cert_key(&(self.surface, self.point, self.start, self.section_domain))
    }

    fn matches(&self, key: &BlendFootKey) -> bool {
        key.0.as_ref() == self.surface
            && key.1 == self.point
            && key.2 == self.start
            && key.3 == self.section_domain
    }

    fn into_owned(self) -> BlendFootKey {
        (
            Arc::from(self.surface),
            self.point,
            self.start,
            self.section_domain,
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

#[derive(Clone)]
struct Slot<K, V> {
    key: K,
    key_hash: u64,
    value: V,
    seq: u64,
    stamp: u64,
    next: Option<usize>,
}

#[derive(Clone)]
enum Step<K, V> {
    Lookup(K, Option<u64>),
    Write(K, V),
}

#[derive(Clone)]
struct Certificates<K, V> {
    capacity: u64,
    slots: Vec<Option<Slot<K, V>>>,
    fifo: VecDeque<usize>,
    buckets: HashMap<u64, usize, FastBuildHasher>,
    inserted: u64,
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

    fn holds(capacity: u64, seq: u64, inserted: u64) -> bool {
        seq.checked_add(capacity)
            .is_none_or(|last_held| last_held >= inserted)
    }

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

type FrameKey = (Arc<str>, u64, bool);
type BoundaryPointKey = (Arc<str>, u64, usize);
type SurfaceFitKey = (Arc<str>, [u64; 3], Option<[u64; 2]>, u64);
type BlendFootKey = (Arc<str>, [u64; 3], [u64; 2], BlendSectionDomain);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SettledRailOrder {
    Read(usize),
    Unread,
}

pub(super) struct BlendSurfaceFrameCache {
    frames: Arc<Certificates<FrameKey, BlendSectionFrame>>,
    boundary_points: Arc<Certificates<BoundaryPointKey, Point3>>,
    section_starts: Arc<Certificates<Arc<str>, usize>>,
    surface_fits: Arc<Certificates<SurfaceFitKey, SurfaceFit>>,
    blend_feet: Arc<Certificates<BlendFootKey, KnownFoot>>,
    section_orders_assumed: BTreeSet<String>,
    section_orders_read: BTreeMap<String, BTreeSet<usize>>,
    settled_section_starts: Arc<BTreeMap<Arc<str>, SettledRailOrder>>,
    warm_surfaces: Arc<HashSet<Arc<str>, FastBuildHasher>>,
    base: Option<Arc<BlendSurfaceFrameCache>>,
    settled_reads: Vec<(Arc<str>, Option<SettledRailOrder>)>,
}

impl Default for BlendSurfaceFrameCache {
    fn default() -> Self {
        Self {
            frames: Arc::new(Certificates::new(MAX_BLEND_SURFACE_FRAME_CACHE_ENTRIES)),
            boundary_points: Arc::new(Certificates::new(MAX_BLEND_BOUNDARY_POINT_CACHE_ENTRIES)),
            section_starts: Arc::new(Certificates::new(MAX_BLEND_SECTION_START_CACHE_ENTRIES)),
            surface_fits: Arc::new(Certificates::new(MAX_SURFACE_FIT_CACHE_ENTRIES)),
            blend_feet: Arc::new(Certificates::new(MAX_SURFACE_FIT_CACHE_ENTRIES)),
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
    pub(super) fn frozen(&self) -> Option<Arc<Self>> {
        self.base.is_none().then(|| {
            Arc::new(Self {
                frames: Arc::clone(&self.frames),
                boundary_points: Arc::clone(&self.boundary_points),
                section_starts: Arc::clone(&self.section_starts),
                surface_fits: Arc::clone(&self.surface_fits),
                blend_feet: Arc::clone(&self.blend_feet),
                section_orders_assumed: BTreeSet::new(),
                section_orders_read: BTreeMap::new(),
                settled_section_starts: Arc::clone(&self.settled_section_starts),
                warm_surfaces: Arc::clone(&self.warm_surfaces),
                base: None,
                settled_reads: Vec::new(),
            })
        })
    }

    pub(super) fn fork(base: &Arc<Self>) -> Self {
        Self {
            frames: Arc::new(Certificates::fork(&base.frames)),
            boundary_points: Arc::new(Certificates::fork(&base.boundary_points)),
            section_starts: Arc::new(Certificates::fork(&base.section_starts)),
            surface_fits: Arc::new(Certificates::fork(&base.surface_fits)),
            blend_feet: Arc::new(Certificates::fork(&base.blend_feet)),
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
            && self
                .blend_feet
                .admits(&fork.blend_feet, base.blend_feet.written)
            && fork.settled_reads.iter().all(|(surface, seen)| {
                self.settled_section_starts.get(surface.as_ref()).copied() == *seen
            })
    }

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
        if fork.blend_feet.has_writes() {
            let blend_feet = Arc::try_unwrap(fork.blend_feet).unwrap_or_else(|arc| (*arc).clone());
            Arc::make_mut(&mut self.blend_feet).absorb(blend_feet);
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

    fn blend_foot(&mut self, query: BlendFootQuery<'_>) -> Option<KnownFoot> {
        let base = self.base.as_deref().map(|base| base.blend_feet.as_ref());
        Arc::make_mut(&mut self.blend_feet).get(base, query)
    }

    fn remember_blend_foot(&mut self, query: BlendFootQuery<'_>, foot: KnownFoot) {
        let base = self.base.as_deref().map(|base| base.blend_feet.as_ref());
        Arc::make_mut(&mut self.blend_feet).insert(base, query.into_owned(), foot);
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

    pub(super) fn take_section_orders_read(&mut self) -> BTreeMap<String, BTreeSet<usize>> {
        std::mem::take(&mut self.section_orders_read)
    }

    pub(super) fn extend_section_orders_read(&mut self, read: BTreeMap<String, BTreeSet<usize>>) {
        for (surface, starts) in read {
            self.section_orders_read
                .entry(surface)
                .or_default()
                .extend(starts);
        }
    }

    pub(super) fn take_section_orders_assumed(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.section_orders_assumed)
    }

    pub(super) fn extend_section_orders_assumed(&mut self, assumed: BTreeSet<String>) {
        self.section_orders_assumed.extend(assumed);
    }

    pub(super) fn clear(&mut self) {
        Arc::make_mut(&mut self.frames).clear();
        Arc::make_mut(&mut self.boundary_points).clear();
        Arc::make_mut(&mut self.section_starts).clear();
        Arc::make_mut(&mut self.surface_fits).clear();
        Arc::make_mut(&mut self.blend_feet).clear();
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
    let radial = Turn::new(tangent, v * alpha).vector(first);
    Point3::new(
        center.x + radius * radial.x,
        center.y + radius * radial.y,
        center.z + radius * radial.z,
    )
}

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
    let u = parameter_on_spine(index, spine, u, geometry_budget)?;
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
        let u = parameter_on_spine(index, spine, u, geometry_budget)?;
        let Some(center) =
            model_curve_point_with_index_and_budget(index, spine, u, geometry_budget)?
        else {
            return Ok(None);
        };
        let Some(tangent) =
            model_curve_tangent_with_index_and_budget(index, spine, u, geometry_budget)?
                .and_then(UnitVector3::new)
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
        let start = section_start_support(first, second, *tangent.as_raw());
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

struct SpineContactLocation<'inputs> {
    support: &'inputs SurfaceId,
    spine: &'inputs CurveId,
    parameter: f64,
    radius: f64,
}

struct BallContactQuery<'inputs> {
    support: &'inputs SurfaceId,
    spine: &'inputs CurveId,
    parameter: f64,
    center: Point3,
    radius: f64,
}

fn section_contact_direction_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    query: &BallContactQuery<'_>,
    depth: usize,
    allow_offset_contact: bool,
    contact_seeds: &mut BlendContactSeedCache,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Vector3>, cadmpeg_core::decode::ResourceLimit> {
    let unit = |point: Point3| {
        FiniteVector3::new(point.vector_from(query.center)).and_then(FiniteVector3::unit_nonzero)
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
        if touches_ball(index, query.spine, (query.center, query.radius), point) {
            return Ok(unit(point));
        }
    }
    let solved =
        solved_contact_direction_with_index_and_budget(index, query, depth, geometry_budget)?;
    Ok(solved.or_else(|| spine_lane.and_then(unit)))
}

/// Whether `contact` lies one radius from the ball centre, within the tolerance
/// of the spine. A row of a coarse spine can name another point of the support.
fn touches_ball(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    spine: &CurveId,
    (center, radius): (Point3, f64),
    contact: Point3,
) -> bool {
    let tolerance = index
        .ir()
        .tolerances
        .linear
        .get()
        .max(curve_fit_tolerance_with_index(index, spine));
    (Point3::distance(contact, center) - radius).abs() <= tolerance
}

/// The direction from the ball centre to its contact, from the support alone.
fn solved_contact_direction_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    query: &BallContactQuery<'_>,
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Vector3>, cadmpeg_core::decode::ResourceLimit> {
    let unit = |point: Point3| {
        FiniteVector3::new(point.vector_from(query.center)).and_then(FiniteVector3::unit_nonzero)
    };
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

/// The fit tolerance that the source states for the cache of `curve`, below any
/// raise that a completed lane gave it.
fn stated_curve_fit_tolerance(index: &cadmpeg_ir::index::ModelIndex<'_>, curve: &CurveId) -> f64 {
    index
        .procedural_curves_for_curve(curve.as_str(), cadmpeg_ir::index::StandardIndex)
        .and_then(|procedurals| procedurals.first().copied())
        .and_then(|procedural| {
            procedural
                .stated_cache_fit_tolerance()
                .or_else(|| procedural.cache_fit_tolerance())
        })
        .map_or(0.0, cadmpeg_ir::geometry::legacy_cache::FitTolerance::get)
}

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

// resource-cap: MAX_BALL_CONTACT_ITERATIONS = 4
const MAX_BALL_CONTACT_ITERATIONS: usize = 32;
// resource-cap: MAX_BALL_CONTACT_STEP_HALVINGS = 4
const MAX_BALL_CONTACT_STEP_HALVINGS: usize = 16;

/// The exact rolling-ball contact on a support from the seed `seed`: the
/// support point `Q` closest to the ball centre `C`, where `|Q - C| = r`
/// within the linear tolerance, the certificate of a projected contact. A
/// closest point at another distance is a different root, and the solve
/// returns no contact.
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
    let (Some(seed_u), Some(seed_v)) = (
        cadmpeg_ir::scalar::FiniteReal::new(seed.u),
        cadmpeg_ir::scalar::FiniteReal::new(seed.v),
    ) else {
        return Ok(None);
    };
    let linear = index.ir().tolerances.linear.get();
    let axes = match index
        .surfaces(query.support.as_str(), cadmpeg_ir::index::StandardIndex)
        .map(|carrier| &carrier.geometry)
    {
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs))) => {
            FootAxis::over_nurbs(nurbs)
        }
        _ => None,
    }
    .unwrap_or([FootAxis::Free; 2]);
    let partials_at = |[u, v]: [f64; 2]| {
        cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                .within_work_slice(geometry_budget, |admission| {
                    model_surface_partials_by_id(admission, index, query.support, u, v)
                }),
        )
    };
    let search = FootSearch {
        axes,
        steps: MAX_BALL_CONTACT_ITERATIONS,
        trials: MAX_BALL_CONTACT_STEP_HALVINGS,
        reach: 0.0,
    };
    let closest = std::cell::Cell::new(None);
    surface_foot(&search, center, [seed_u, seed_v], |parameters, limit| {
        let parameters = parameters.map(cadmpeg_ir::scalar::FiniteReal::get);
        let Some(here) = partials_at(parameters)?.filter(|here| {
            !definitely_farther(here.point.get(), center, limit)
                && here.point.get().distance(center) <= limit
        }) else {
            return Ok(None);
        };
        let offset = here.point.get().vector_from(center);
        if tangential_offset(offset, here.du.get(), here.dv.get())
            .is_some_and(|tangential| tangential <= linear)
        {
            closest.set(Some(here.point.get()));
            return Ok(Some(SecondOrderJet {
                point: here.point,
                partials: None,
                second: None,
                noise: 0.0,
            }));
        }
        let quotients = |axis: usize| {
            let domain = axes[axis].domain();
            let step = parameter_derivative_step(parameters[axis], domain);
            for step in [step, -step] {
                let mut beside = parameters;
                beside[axis] += step;
                if domain.is_some_and(|[low, high]| !(low..=high).contains(&beside[axis])) {
                    continue;
                }
                if let Some(beside) = partials_at(beside)? {
                    let quotient = |after: FiniteVector3, before: FiniteVector3| {
                        FiniteVector3::new(Vector3::new(
                            (after.x - before.x) / step,
                            (after.y - before.y) / step,
                            (after.z - before.z) / step,
                        ))
                    };
                    return Ok(quotient(beside.du, here.du).zip(quotient(beside.dv, here.dv)));
                }
            }
            Ok(None)
        };
        let second = quotients(0)?
            .zip(quotients(1)?)
            .map(|((duu, duv), (_, dvv))| [duu, duv, dvv]);
        Ok(Some(SecondOrderJet {
            point: here.point,
            partials: Some([here.du, here.dv]),
            second,
            noise: 0.0,
        }))
    })?;
    Ok(closest
        .get()
        .filter(|place| (place.distance(center) - query.radius).abs() <= linear))
}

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
    let on_spine = parameter_on_spine(index, spine, parameter, geometry_budget)?;
    let point = spine_contact_point_with_index_and_budget(
        index,
        support,
        spine,
        on_spine,
        radius,
        depth + 1,
        geometry_budget,
    )?;
    let Some(point) = point else {
        return Ok(None);
    };
    let center = model_curve_point_with_index_and_budget(index, spine, on_spine, geometry_budget)?;
    if center.is_some_and(|center| !touches_ball(index, spine, (center, radius), point)) {
        return Ok(None);
    }
    geometry_budget
        .blend_frame_cache()
        .borrow_mut()
        .remember_boundary_point(surface, parameter, boundary, point);
    Ok(Some(point))
}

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

#[derive(Clone, Copy)]
pub(crate) struct BoundaryInverseTarget {
    pub(crate) point: Point3,
    pub(crate) seed: Option<Point2>,
    pub(crate) tolerance: f64,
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
    let surface_point = |uv: FinitePoint2| {
        decoded_surface_point_with_geometry_and_budget(
            index,
            support,
            support_geometry,
            uv.u,
            uv.v,
            0,
            geometry_budget,
        )
    };
    let reaching =
        |parameter: f64, from: Point3, tolerance: f64| {
            let Some(uv) = cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::decode::pcurve_uv(geometry_budget.ctx, contact_pcurve, parameter),
            )?
            else {
                return Ok(false);
            };
            let at = surface_point(uv)?;
            Ok::<_, cadmpeg_core::decode::ResourceLimit>(
                at.is_some_and(|at| at.distance(from) <= tolerance),
            )
        };
    let whole = || {
        closest_pcurve_parameter_from_coarse_grid(
            geometry_budget.ctx,
            contact_pcurve,
            support_uv.get(),
        )
    };
    let mut found = seeded;
    if found.is_none() {
        found = whole()?;
    }
    let Some(mut parameter) = found else {
        return Ok(None);
    };
    if !reaching(parameter, target.point, target.tolerance)? {
        // The foot from the seed can lie on another part of the pcurve. The
        // foot on the whole pcurve counts only for a point of the rail itself:
        // a wide tolerance would move a curve beside the rail onto it.
        if seeded.is_none() {
            return Ok(None);
        }
        let (Some(whole), Some(on_support)) = (whole()?, surface_point(support_uv)?) else {
            return Ok(None);
        };
        if !reaching(
            whole,
            on_support,
            target.tolerance.min(LINEAR_RESOLUTION_MM),
        )? || on_support.distance(target.point) > target.tolerance
        {
            return Ok(None);
        }
        parameter = whole;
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

pub(crate) struct SourcePcurveSample<'inputs> {
    pub(crate) blend: &'inputs SurfaceId,
    pub(crate) support: &'inputs SurfaceId,
    pub(crate) source_pcurve: &'inputs PcurveGeometry,
    pub(crate) curve_parameter: f64,
}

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

pub(crate) fn blend_surface_parameters_from_point_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
    fit_tolerance: f64,
    contact_seeds: &mut BlendContactSeedCache,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let Some(CircularBlendDefinition { spine, .. }) =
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
    let frame = blend_surface_frame_with_index_and_budget_and_options(
        index,
        surface,
        parameter,
        0,
        true,
        contact_seeds,
        geometry_budget,
    )?;
    Ok(frame.and_then(|frame| {
        let v = BlendSectionDomain::SourceContinuation.parameter(
            frame,
            point,
            seed.map(|seed| seed.v),
        )?;
        let place = blend_surface_point_from_frame(frame, v);
        (place.distance(point) <= fit_tolerance).then_some(Point2::new(parameter, v))
    }))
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
    let Ok(interval) = cadmpeg_ir::scalar::ParameterInterval::new(domain) else {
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
        let Some(parameter) = cadmpeg_ir::scalar::interpolate(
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
    let Some((seed, _)) = best else {
        return Ok(None);
    };
    let Some(seed) = cadmpeg_ir::scalar::FiniteReal::new(seed) else {
        return Ok(None);
    };
    let search = FootSearch {
        axes: [FootAxis::over(interval, periodic)],
        steps: LOCAL_CONTACT_PCURVE_SEARCH_STEPS,
        trials: 13,
        reach: 0.0,
    };
    let foot = bounded_pcurve_foot(
        geometry_budget.ctx,
        contact_pcurve,
        &search,
        point,
        seed,
        |uv| {
            let Some(point) = decoded_surface_point_inner_with_budget(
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
            Ok(cadmpeg_ir::scalar::FinitePoint3::new(point))
        },
        |uv| {
            cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                    .within_work_slice(geometry_budget, |admission| {
                        model_surface_partials_by_id(admission, index, support, uv.u, uv.v)
                    }),
            )
        },
    )?;
    Ok(foot.map(|foot| foot.parameters[0].get()))
}

const LOCAL_PCURVE_SEARCH_STEPS: usize = 32;
const COARSE_PCURVE_SEARCH_INTERVALS: usize = 16;
const LOCAL_CONTACT_PCURVE_SEARCH_STEPS: usize = 32;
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
        let Some(parameter) = cadmpeg_ir::scalar::interpolate(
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
    let Ok(interval) = cadmpeg_ir::scalar::ParameterInterval::new(domain) else {
        return Ok(None);
    };
    let Some(seed) = cadmpeg_ir::scalar::FiniteReal::new(seed) else {
        return Ok(None);
    };
    let search = FootSearch {
        axes: [FootAxis::over(interval, periodic)],
        steps: LOCAL_PCURVE_SEARCH_STEPS,
        trials: 13,
        reach: 0.0,
    };
    let target = Point3::new(point.u, point.v, 0.0);
    let foot = curve_foot(&search, target, seed, |parameter| {
        let lifted = cadmpeg_ir::eval::pcurve_point_and_tangent(ctx, pcurve, parameter.get());
        let Some(uv) = cadmpeg_ir::eval::finite_or_refusal(lifted.point)? else {
            return Ok(None);
        };
        let tangent = cadmpeg_ir::eval::finite_or_refusal(lifted.tangent)?;
        let Some(point) = cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(uv.u, uv.v, 0.0))
        else {
            return Ok(None);
        };
        let partials = tangent
            .and_then(|tangent| FiniteVector3::new(Vector3::new(tangent.u, tangent.v, 0.0)))
            .map(|tangent| [tangent]);
        Ok(Some(FootJet {
            partials,
            ..FootJet::new(point)
        }))
    })?;
    Ok(foot.map(|foot| foot.parameters[0].get()))
}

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
    let exponent = cadmpeg_ir::scalar::power_of_two_bound(scale)?;
    let mut normalized_controls = Vec::new();
    normalized_controls.try_reserve_exact(controls.len()).ok()?;
    for control in controls {
        let mut normalized = *control;
        for value in &mut normalized {
            let scaled = cadmpeg_ir::scalar::scale_power_of_two(*value, -exponent)?;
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
            Some(accumulated) => zip_bernstein_polynomials(accumulated, squared, |a, b| a + b),
            None => Some(squared),
        };
        residual_derivative = match residual_derivative {
            Some(accumulated) => {
                zip_bernstein_polynomials(accumulated, differentiated, |a, b| a + b)
            }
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
    zip_bernstein_polynomials(first, second, |a, b| a - b)
}

fn difference_controls(values: &[f64]) -> Vec<f64> {
    values.windows(2).map(|pair| pair[1] - pair[0]).collect()
}

const BINOMIAL_TABLE_MAX: usize = 24;

const BINOMIAL_TABLE: [[f64; BINOMIAL_TABLE_MAX + 1]; BINOMIAL_TABLE_MAX + 1] = {
    let mut table = [[0.0_f64; BINOMIAL_TABLE_MAX + 1]; BINOMIAL_TABLE_MAX + 1];
    let mut n = 0;
    while n <= BINOMIAL_TABLE_MAX {
        table[n][0] = 1.0;
        let mut k = 1;
        while k <= n {
            table[n][k] = table[n - 1][k - 1] + table[n - 1][k];
            k += 1;
        }
        n += 1;
    }
    table
};

fn bernstein_product_with_rows(
    first: &[f64],
    second: &[f64],
    first_row: &[f64],
    second_row: &[f64],
    row: &[f64],
) -> Option<Vec<f64>> {
    let first_degree = first.len().checked_sub(1)?;
    let second_degree = second.len().checked_sub(1)?;
    let mut out = Vec::new();
    out.try_reserve_exact(row.len()).ok()?;
    for (index, &denominator) in row.iter().enumerate() {
        let lower = index - index.min(second_degree);
        let upper = index.min(first_degree);
        let mut value = 0.0;
        for first_index in lower..=upper {
            let second_index = index - first_index;
            value += first[first_index]
                * second[second_index]
                * first_row[first_index]
                * second_row[second_index]
                / denominator;
        }
        if !value.is_finite() {
            return None;
        }
        out.push(value);
    }
    Some(out)
}

fn bernstein_product(first: &[f64], second: &[f64]) -> Option<Vec<f64>> {
    let first_degree = first.len().checked_sub(1)?;
    let second_degree = second.len().checked_sub(1)?;
    let degree = first_degree.checked_add(second_degree)?;
    if degree <= BINOMIAL_TABLE_MAX {
        return bernstein_product_with_rows(
            first,
            second,
            &BINOMIAL_TABLE[first_degree][..=first_degree],
            &BINOMIAL_TABLE[second_degree][..=second_degree],
            &BINOMIAL_TABLE[degree][..=degree],
        );
    }
    let first_row = binomial_row(first_degree)?;
    let second_row = binomial_row(second_degree)?;
    let row = binomial_row(degree)?;
    bernstein_product_with_rows(first, second, &first_row, &second_row, &row)
}

fn binomial_row(degree: usize) -> Option<Vec<f64>> {
    (0..=degree)
        .map(|index| binomial_coefficient(degree, index))
        .collect()
}

fn binomial_coefficient(n: usize, k: usize) -> Option<f64> {
    let k = k.min(n.checked_sub(k)?);
    (1..=k).try_fold(1.0, |value, index| {
        let next = value * cadmpeg_core::convert::f64_from_index(n - k + index)?
            / cadmpeg_core::convert::f64_from_index(index)?;
        next.is_finite().then_some(next)
    })
}

fn zip_bernstein_polynomials(
    first: Vec<f64>,
    second: Vec<f64>,
    combine: impl Fn(f64, f64) -> f64,
) -> Option<Vec<f64>> {
    (first.len() == second.len()).then_some(())?;
    let mut result = first;
    for (value, other) in result.iter_mut().zip(second) {
        *value = combine(*value, other);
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

const STACK_SCALAR_BEZIER_CONTROLS: usize = 16;

enum SpanControls {
    Stack {
        values: [f64; STACK_SCALAR_BEZIER_CONTROLS],
        len: usize,
    },
    Heap(Vec<f64>),
}

impl SpanControls {
    fn from_vec(values: Vec<f64>) -> Self {
        if values.len() <= STACK_SCALAR_BEZIER_CONTROLS {
            let mut buf = [0.0_f64; STACK_SCALAR_BEZIER_CONTROLS];
            buf[..values.len()].copy_from_slice(&values);
            Self::Stack {
                values: buf,
                len: values.len(),
            }
        } else {
            Self::Heap(values)
        }
    }

    fn as_slice(&self) -> &[f64] {
        match self {
            Self::Stack { values, len } => &values[..*len],
            Self::Heap(values) => values.as_slice(),
        }
    }

    fn split(self, domain: [f64; 2], middle: f64) -> (([f64; 2], Self), ([f64; 2], Self)) {
        match self {
            Self::Stack { mut values, len } => {
                let mut first = [0.0_f64; STACK_SCALAR_BEZIER_CONTROLS];
                for (level, slot) in first.iter_mut().enumerate().take(len) {
                    *slot = values[0];
                    for index in 0..len - level - 1 {
                        values[index] = values[index].midpoint(values[index + 1]);
                    }
                }
                (
                    ([domain[0], middle], Self::Stack { values: first, len }),
                    ([middle, domain[1]], Self::Stack { values, len }),
                )
            }
            Self::Heap(controls) => {
                let (first, second) =
                    subdivide_scalar_bezier_span(ScalarBezierSpan { domain, controls }, middle);
                (
                    (first.domain, Self::Heap(first.controls)),
                    (second.domain, Self::Heap(second.controls)),
                )
            }
        }
    }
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
    let mut intervals = vec![(span.domain, SpanControls::from_vec(span.controls))];
    while let Some((span_domain, controls)) = intervals.pop() {
        if !geometry_budget.charge() {
            return None;
        }
        let slice = controls.as_slice();
        if !scalar_bernstein_has_sign_variation(slice) {
            continue;
        }
        let middle = cadmpeg_ir::scalar::interpolate(span_domain[0], span_domain[1], 0.5)?;
        let middle = middle.get();
        if middle == span_domain[0] || middle == span_domain[1] {
            let first_value = scalar_bezier_value(slice, span_domain[0], span_domain).abs();
            let second_value = scalar_bezier_value(slice, span_domain[1], span_domain).abs();
            let (parameter, value) = if first_value.total_cmp(&second_value).is_le() {
                (span_domain[0], first_value)
            } else {
                (span_domain[1], second_value)
            };
            if value <= tolerance {
                parameters.push(parameter);
            }
            continue;
        }
        let (first, second) = controls.split(span_domain, middle);
        if first.1.as_slice().last().is_some_and(|value| *value == 0.0) {
            parameters.push(middle);
        }
        intervals.push(second);
        intervals.push(first);
    }
    parameters.sort_by(f64::total_cmp);
    parameters.dedup_by(|first, second| {
        let first = cadmpeg_ir::scalar::parameter_fraction(*first, domain[0], domain[1]);
        let second = cadmpeg_ir::scalar::parameter_fraction(*second, domain[0], domain[1]);
        first.zip(second).is_some_and(|(first, second)| {
            (first.get() - second.get()).abs() <= 64.0 * f64::EPSILON
        })
    });
    Some(ScalarBezierRoots::Isolated(parameters))
}

fn scalar_bernstein_has_sign_variation(controls: &[f64]) -> bool {
    let mut previous = None;
    for &value in controls {
        if value == 0.0 {
            continue;
        }
        let positive = value.is_sign_positive();
        if previous.is_some_and(|prev| prev != positive) {
            return true;
        }
        previous = Some(positive);
    }
    false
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
    let [value] = bezier_control(controls.as_chunks::<1>().0, parameter, domain);
    value
}

pub(crate) fn homogeneous_residual_distance<const DIMENSION: usize>(
    controls: &[[f64; DIMENSION]],
    parameter: f64,
    domain: [f64; 2],
) -> f64 {
    let value = bezier_control(controls, parameter, domain);
    value[..DIMENSION - 1]
        .iter()
        .map(|coordinate| coordinate / value[DIMENSION - 1])
        .fold(0.0, f64::hypot)
}

fn bezier_control<const DIMENSION: usize>(
    controls: &[[f64; DIMENSION]],
    parameter: f64,
    domain: [f64; 2],
) -> [f64; DIMENSION] {
    let fraction = cadmpeg_ir::scalar::parameter_fraction(parameter, domain[0], domain[1])
        .map_or(f64::NAN, cadmpeg_ir::scalar::FiniteReal::get);
    cadmpeg_ir::geometry::nurbs::bezier::value(controls, fraction)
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
    cadmpeg_ir::scalar::wrap_parameter(parameter, domain[0], domain[1])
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
            nearest_turn(*parameter, seed, period)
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
        let support_carrier = offset_base(index, support).map(|(base, _)| base);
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
                } else if let Some(domain) =
                    surface_parameter_domain_with_index(index, offset_surface)
                {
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
    let Some(((support_base, support_offset), (offset_base, offset_distance))) =
        offset_base(index, support).zip(offset_base(index, offset_surface))
    else {
        return Ok(None);
    };
    if support_base.id == offset_base.id {
        return Ok(Some(offset_distance - support_offset));
    }
    let analytic = match (&support_base.geometry, &offset_base.geometry) {
        (SurfaceGeometry::Solved(support), SurfaceGeometry::Solved(offset)) => {
            support.analytic_offset_distance(offset)
        }
        _ => None,
    };
    let base_offset = match analytic {
        Some(offset) => Some(offset),
        None => blend_surface_offset_with_index(
            index,
            &support_base.id,
            &offset_base.id,
            depth + 1,
            ctx,
        )?
        .map(|offset| offset.distance),
    };
    Ok(base_offset.map(|base_offset| base_offset + offset_distance - support_offset))
}

/// How one blend is the offset of another on the same spine.
#[derive(Clone, Copy)]
struct BlendOffset {
    distance: f64,
    /// Whether the two blends list their supports in opposite order.
    crossed: bool,
}

fn blend_surface_offset_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    support: &SurfaceId,
    offset: &SurfaceId,
    depth: usize,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<Option<BlendOffset>, cadmpeg_core::decode::ResourceLimit> {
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
    let mut order = None;
    for (permutation, crossed) in [([0usize, 1usize], false), ([1usize, 0usize], true)] {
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
        if matched && order.replace(crossed).is_some() {
            return Ok(None);
        }
    }
    Ok(order.map(|crossed| BlendOffset { distance, crossed }))
}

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
        .map(cadmpeg_ir::scalar::FinitePoint2::get),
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
    let candidate = if BlendSectionDomain::Canonical.contains(section_turn(angle, sweep, 0.5)) {
        ball_point(frame, radial)
    } else {
        let tangent = *frame.1.as_raw();
        let along = radial.dot(tangent);
        let across = Vector3::new(
            radial.x - along * tangent.x,
            radial.y - along * tangent.y,
            radial.z - along * tangent.z,
        )
        .norm();
        let boundary_point = |v: f64| {
            let boundary = blend_surface_point_from_frame(frame, v);
            FiniteVector3::new(Vector3::new(
                along * tangent.x + across * (boundary.x - frame.0.x) / frame.4,
                along * tangent.y + across * (boundary.y - frame.0.y) / frame.4,
                along * tangent.z + across * (boundary.z - frame.0.z) / frame.4,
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
    .map(|point| point.map(cadmpeg_ir::scalar::FinitePoint3::get))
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
    .map(|tangent| tangent.and_then(cadmpeg_ir::scalar::FiniteVector3::unit_nonzero))
}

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
        nearest_turn(phase, seed, std::f64::consts::TAU)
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
        .map(|parameter| nearest_turn(parameter, anchor, std::f64::consts::TAU));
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

fn signed_angle(first: Vector3, second: Vector3, axis: UnitVector3) -> f64 {
    first
        .cross(second)
        .dot(*axis.as_raw())
        .atan2(first.dot(second))
}

#[cfg(test)]
mod tests;

const RAIL_ORDER_STATIONS: usize = 8;
/// Two contacts belong to one section when their stations are nearer than this
/// share of the spine between the outermost contacts.
const RAIL_SECTION_SHARE: f64 = 1.0 / 16.0;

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

/// The support on the `s = 0` rail, read from the curves in which the blend meets
/// its supports: they are its rails. The two contacts of one section count where
/// they lie on the ball and turn farthest from parallel, and where they are
/// farther apart than the stated tolerance of the spine. Nearer contacts do not
/// show on which side of each other they lie.
fn blend_rail_start_on_curves(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    candidate: &RailCandidate<'_>,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<Option<usize>, cadmpeg_core::decode::ResourceLimit> {
    let RailCandidate { spine, radius, .. } = *candidate;
    if candidate.rails.iter().any(Vec::is_empty) {
        return Ok(None);
    }
    let budget =
        GeometryWorkBudget::from_context(ctx, super::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK);
    let tolerance = index
        .ir()
        .tolerances
        .linear
        .get()
        .max(stated_curve_fit_tolerance(index, spine));
    let mut contacts = [Vec::new(), Vec::new()];
    for (rail, contacts) in candidate.rails.iter().zip(&mut contacts) {
        for &(curve, [first, last]) in rail {
            for sample in 0..=RAIL_ORDER_STATIONS {
                let share = cadmpeg_core::convert::f64_from_index(sample).unwrap_or(0.0)
                    / cadmpeg_core::convert::f64_from_index(RAIL_ORDER_STATIONS).unwrap_or(1.0);
                let at = first + share * (last - first);
                let Some(contact) =
                    model_curve_point_with_index_and_budget(index, curve, at, &budget)?
                else {
                    continue;
                };
                let Some(station) = closest_spine_parameter_with_index_and_budget(
                    index, spine, contact, None, &budget,
                ) else {
                    continue;
                };
                let Some(center) =
                    model_curve_point_with_index_and_budget(index, spine, station, &budget)?
                else {
                    continue;
                };
                let arm = contact.vector_from(center);
                if (arm.norm() - radius).abs() <= tolerance {
                    contacts.push((station, arm));
                }
            }
        }
    }
    let stations = || contacts.iter().flatten().map(|(station, _)| *station);
    let reach = (stations().fold(f64::NEG_INFINITY, f64::max)
        - stations().fold(f64::INFINITY, f64::min))
        * RAIL_SECTION_SHARE;
    let [first, second] = &contacts;
    let mut widest = 0.0_f64;
    for &(station, arm) in first {
        let Some(tangent) =
            model_curve_tangent_with_index_and_budget(index, spine, station, &budget)?
                .and_then(UnitVector3::new)
        else {
            continue;
        };
        for (_, opposite) in second
            .iter()
            .filter(|(other, _)| (other - station).abs() <= reach)
        {
            let turn = arm.cross(*opposite).dot(*tangent.as_raw()) / radius;
            if turn.abs() > widest.abs() {
                widest = turn;
            }
        }
    }
    Ok((widest.abs() > tolerance).then_some(usize::from(widest > 0.0)))
}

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

/// What [`state_blend_supports_in_rail_order`] changed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RailOrders {
    /// The blends reordered.
    pub reordered: usize,
    /// The completed pcurves on them that no measurement in the new order
    /// places within the bound of their completion.
    pub unconfirmed_pcurves: usize,
    /// The raised cache tolerances of the intersection curves.
    pub cache_raises: super::pcurves::CacheRaises,
}

type DerivedLane = (cadmpeg_ir::ids::ProceduralCurveId, usize, PcurveGeometry);

/// A derived lane whose rail its support gives.
pub(super) struct RailLane {
    pub(super) geometry: PcurveGeometry,
    /// Whether the lane named the other rail before.
    pub(super) moved: bool,
}

pub(super) type RailLanes = BTreeMap<SurfaceId, Vec<RailLane>>;

/// The rail orders in which pcurve completion stated its lanes on blends,
/// which [`state_blend_supports_in_rail_order`] reads.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct CompletedRailOrders {
    serialized: BTreeSet<String>,
    assumed: BTreeMap<SurfaceId, Vec<DerivedLane>>,
    /// The derived lanes of one section parameter: the curve lies on a rail.
    rails: Vec<(cadmpeg_ir::ids::ProceduralCurveId, usize)>,
    departures: Vec<(
        cadmpeg_ir::ids::PcurveId,
        super::support_uv::DepartureStatement,
    )>,
    cache_checks: Vec<super::pcurves::CacheCheck>,
}

impl CompletedRailOrders {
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
                let assumed =
                    assumed.contains(surface.as_str()) && !read.contains_key(surface.as_str());
                let rail = constant_section_parameter(&pcurve.geometry).is_some();
                if stated_before.contains(&(index, side))
                    || !matches!(pcurve.geometry, PcurveGeometry::Nurbs { .. })
                    || !(assumed || rail)
                    || ir
                        .geometry
                        .pcurves
                        .iter()
                        .take(stored_pcurves)
                        .any(|stored| stored.geometry == pcurve.geometry)
                {
                    continue;
                }
                if rail {
                    self.rails.push((procedural.id.clone(), side));
                }
                if assumed {
                    self.assumed.entry(surface.clone()).or_default().push((
                        procedural.id.clone(),
                        side,
                        pcurve.geometry.clone(),
                    ));
                }
            }
        }
    }

    pub(crate) fn hold_departures(
        &mut self,
        departures: Vec<(
            cadmpeg_ir::ids::PcurveId,
            super::support_uv::DepartureStatement,
        )>,
    ) {
        self.departures = departures;
    }

    pub(crate) fn hold_cache_checks(&mut self, checks: Vec<super::pcurves::CacheCheck>) {
        self.cache_checks = checks;
    }

    fn restate_swapped(&self, ir: &mut cadmpeg_ir::document::CadIr, swapped: &[SurfaceId]) {
        let lanes = swapped
            .iter()
            .filter_map(|surface| Some((surface, self.assumed.get(surface)?)))
            .collect();
        reverse_lanes(ir, &lanes);
    }

    /// Puts each derived lane of one section parameter on the rail of the
    /// support that its curve lies on: the start of the section for the first
    /// support, its end for the second. The surface on the other side of the
    /// curve names that support, so that no distance decides it: on a coarse
    /// spine the measured distances of both rails can be alike. Returns the
    /// lanes with a known rail by their blend.
    fn state_rails(&self, ir: &mut cadmpeg_ir::document::CadIr) -> RailLanes {
        let mut settled = RailLanes::new();
        let mut reversed = BTreeMap::<SurfaceId, Vec<DerivedLane>>::new();
        if self.rails.is_empty() {
            return settled;
        }
        {
            let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
            for (id, side) in &self.rails {
                let Some(ProceduralCurveDefinition::Intersection { context, .. }) = index
                    .procedural_curves(id.as_str(), cadmpeg_ir::index::StandardIndex)
                    .map(cadmpeg_ir::geometry::ProceduralCurve::definition)
                else {
                    continue;
                };
                let [first, second] = context.sides();
                let (lane, opposite) = if *side == 0 {
                    (first, second)
                } else {
                    (second, first)
                };
                let (Some(surface), Some(pcurve), Some(opposite)) =
                    (&lane.surface, &lane.pcurve, &opposite.surface)
                else {
                    continue;
                };
                let Some((_, blend)) = index
                    .surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex)
                    .and_then(|surface| blend_without_a_solved_form(&index, surface))
                else {
                    continue;
                };
                let on_second = match blend.supports.map(|support| support == opposite) {
                    [true, false] => false,
                    [false, true] => true,
                    _ => continue,
                };
                let Some(section) = constant_section_parameter(&pcurve.geometry) else {
                    continue;
                };
                let moved = (section > 0.5) != on_second;
                if moved && pcurve.parameter_range.is_some() {
                    continue;
                }
                let mut geometry = pcurve.geometry.clone();
                if moved {
                    let Some(flipped) = section_parameter_flipped(&geometry) else {
                        continue;
                    };
                    reversed.entry(surface.clone()).or_default().push((
                        id.clone(),
                        *side,
                        std::mem::replace(&mut geometry, flipped),
                    ));
                }
                settled
                    .entry(surface.clone())
                    .or_default()
                    .push(RailLane { geometry, moved });
            }
        }
        reverse_lanes(ir, &reversed.iter().collect());
        settled
    }
}

/// Reverses the section parameter of each of `lanes`, by their blend, that is
/// still as it was derived, and of the coedge pcurves that copy it.
fn reverse_lanes(
    ir: &mut cadmpeg_ir::document::CadIr,
    lanes: &BTreeMap<&SurfaceId, &Vec<DerivedLane>>,
) {
    let mut curves = BTreeMap::new();
    let mut uses = BTreeMap::new();
    for (surface, lanes) in lanes {
        uses.insert(*surface, (*lanes, BTreeSet::new()));
        for (id, side, derived) in *lanes {
            curves
                .entry(id)
                .or_insert_with(Vec::new)
                .push((side, derived));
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
    let faces: HashMap<_, _, FastBuildHasher> = ir
        .geometry
        .faces
        .iter()
        .filter(|face| uses.contains_key(&face.surface))
        .map(|face| (&face.id, &face.surface))
        .collect();
    let loops = loops_from_faces(&faces, &ir.geometry.loops);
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
    for (lanes, used) in uses.values() {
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

/// The section parameter that every control point of a lane has.
fn constant_section_parameter(geometry: &PcurveGeometry) -> Option<f64> {
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return None;
    };
    let points = nurbs.control_points();
    let mut points = points.iter().map(|point| point.get().v);
    let section = points.next()?;
    points.all(|v| v == section).then_some(section)
}

pub(super) fn section_parameter_flipped(geometry: &PcurveGeometry) -> Option<PcurveGeometry> {
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return None;
    };
    let mut nurbs = nurbs.clone();
    nurbs
        .try_map_control_points(|_, point| {
            let Point2 { u, v } = point.get();
            cadmpeg_ir::scalar::FinitePoint2::new(Point2::new(u, 1.0 - v)).ok_or(())
        })
        .ok()?;
    Some(PcurveGeometry::Nurbs { nurbs })
}

/// The lane `geometry` on the other rail of the blend `surface`. A curve whose
/// other side is `opposite`, one support of the blend, has its lane put on the
/// rail of that support once the rail order is known, so either rail is
/// admissible before.
pub(super) fn lane_on_the_other_rail(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    opposite: &SurfaceId,
    geometry: &PcurveGeometry,
) -> Option<PcurveGeometry> {
    let surface = index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex)?;
    let (_, blend) = blend_without_a_solved_form(index, surface)?;
    let [first, second] = blend.supports.map(|support| support == opposite);
    (first != second).then_some(())?;
    constant_section_parameter(geometry)?;
    section_parameter_flipped(geometry)
}

/// State each constant-radius circular blend that no solved cache carries
/// with its supports in rail order: the support whose contact is the `s = 0`
/// rail of the stored `(t, s)` parameterization (`parasolid.md` §6.5) comes
/// first, so that the construction's `v` runs from its first support and the
/// FIN and intersection pcurves on the blend keep their stored parameters.
/// The curves in which the blend meets its two supports give the rail order
/// where they are farther apart than the stated tolerance of the spine. Else it
/// is read at the spine parameters nearest the vertices of the blend's faces; a
/// blend whose sections there do not evaluate, or disagree, keeps its
/// serialized order. Each blend reads its rail order under a work
/// slice of its own. A blend whose lanes `completed` states in the serialized
/// order, read from its sections, keeps that order. A reordered blend whose
/// lanes completion derived under an assumed order takes those lanes, and the
/// coedge pcurves that copy them, in its new order. The fit tolerance of each
/// completed pcurve on it is measured again, and a pcurve that is nearer to its
/// edge in the new order when reversed is reversed. The check that raised the
/// cache tolerance of a curve on it is repeated.
///
/// # Errors
///
/// Returns the budget refusal of a section evaluation.
pub fn state_blend_supports_in_rail_order(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut cadmpeg_ir::document::CadIr,
    completed: &CompletedRailOrders,
) -> Result<RailOrders, cadmpeg_core::decode::ResourceLimit> {
    state_blend_supports_in_rail_order_with_solves(ctx, ir, completed, None)
}

/// Exchanges the supports of a blend of constant radius.
pub(crate) fn swap_blend_supports(procedural: &mut ProceduralSurface) -> bool {
    let mut swapped = false;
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
            swapped = true;
        }
    });
    swapped
}

/// States the supports of the blends from surface `surface_start` on in rail
/// order where both supports are solved. The section order of such a blend can
/// be read before any lane on it is derived. The model evaluator takes `v` from
/// the first listed support, so that a lane which is measured before the
/// reorder would be measured on the other rail. A spine row on the offset of a
/// blend also places the contact on the blend itself, so that a blend and its
/// offsets change their order together. Each comparison of two blends on one
/// spine takes a unit of `geometry_budget`.
pub(crate) fn state_solved_blend_supports_in_rail_order(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut cadmpeg_ir::document::CadIr,
    surface_start: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<(), cadmpeg_core::decode::ResourceLimit> {
    if !ir
        .geometry
        .surfaces
        .iter()
        .skip(surface_start)
        .any(|surface| matches!(surface.geometry, SurfaceGeometry::Procedural { .. }))
    {
        return Ok(());
    }
    let mut others = CompletedRailOrders::default();
    let mut first_supports = BTreeMap::new();
    let mut new_blends = Vec::new();
    {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let solved = |support: &SurfaceId| {
            index
                .surfaces(support.as_str(), cadmpeg_ir::index::StandardIndex)
                .is_some_and(|surface| surface.geometry.solved().is_some())
        };
        for (position, surface) in ir.geometry.surfaces.iter().enumerate() {
            let Some((_, blend)) = blend_without_a_solved_form(&index, surface) else {
                continue;
            };
            if position >= surface_start {
                new_blends.push(surface.id.clone());
            }
            if position >= surface_start && blend.supports.into_iter().all(solved) {
                first_supports.insert(surface.id.clone(), blend.supports[0].clone());
            } else {
                others.serialized.insert(surface.id.as_str().to_owned());
            }
        }
    }
    if first_supports.is_empty()
        || state_blend_supports_in_rail_order(ctx, ir, &others)?.reordered == 0
    {
        return Ok(());
    }
    let offsets = {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let mut reordered = BTreeSet::new();
        let mut reordered_on = BTreeMap::<_, Vec<_>>::new();
        for (surface, first) in &first_supports {
            let Some(blend) = blend_surface_definition_with_index(&index, surface) else {
                continue;
            };
            if blend.supports[0] != first {
                reordered.insert(surface);
                reordered_on.entry(blend.spine).or_default().push(surface);
            }
        }
        let mut offsets = BTreeSet::new();
        'blends: for other in new_blends.iter().filter(|other| !reordered.contains(other)) {
            let Some(blends) = blend_surface_definition_with_index(&index, other)
                .and_then(|blend| reordered_on.get(blend.spine))
            else {
                continue;
            };
            for surface in blends {
                if !geometry_budget.charge() {
                    break 'blends;
                }
                if blend_surface_offset_with_index(&index, surface, other, 0, ctx)?
                    .is_some_and(|offset| offset.crossed)
                {
                    offsets.extend(
                        index
                            .procedural_surface_for_surface(
                                other.as_str(),
                                cadmpeg_ir::index::StandardIndex,
                            )
                            .map(|procedural| procedural.id.clone()),
                    );
                    break;
                }
            }
        }
        offsets
    };
    for procedural in &mut ir.geometry.procedural_surfaces {
        if offsets.contains(&procedural.id) {
            swap_blend_supports(procedural);
        }
    }
    Ok(())
}

/// The blend that `surface` states, where nothing but its construction gives its
/// points. A solved cache or a native form has its own parameters, so that the
/// supports of such a blend do not change their order.
fn blend_without_a_solved_form<'a>(
    index: &'a cadmpeg_ir::index::ModelIndex<'_>,
    surface: &cadmpeg_ir::geometry::Surface,
) -> Option<(&'a ProceduralSurface, CircularBlendDefinition<'a>)> {
    let SurfaceGeometry::Procedural {
        construction,
        cache: None,
    } = &surface.geometry
    else {
        return None;
    };
    let procedural = index
        .procedural_surface_for_surface(surface.id.as_str(), cadmpeg_ir::index::StandardIndex)?;
    let ProceduralSurfaceDefinition::Blend(payload) = procedural.definition() else {
        return None;
    };
    if procedural.id != *construction || payload.native().is_some() {
        return None;
    }
    blend_surface_definition_from_procedural(procedural).map(|blend| (procedural, blend))
}

struct RailCandidate<'a> {
    surface: &'a SurfaceId,
    procedural: &'a cadmpeg_ir::ids::ProceduralSurfaceId,
    spine: &'a CurveId,
    radius: f64,
    points: &'a [Point3],
    /// The curves in which the blend meets each of its supports, with their
    /// parameter ranges.
    rails: [Vec<(&'a CurveId, [f64; 2])>; 2],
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
) -> Result<RailOrders, cadmpeg_core::decode::ResourceLimit> {
    let reordered = 'reordered: {
        type Lookup<K, V> =
            std::collections::HashMap<K, V, cadmpeg_ir::identity_hash::FastBuildHasher>;
        type Membership<K> =
            std::collections::HashSet<K, cadmpeg_ir::identity_hash::FastBuildHasher>;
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
            break 'reordered BTreeMap::new();
        }
        let faces: Lookup<_, _> = ir
            .geometry
            .faces
            .iter()
            .filter(|face| proc_surfaces.contains(face.surface.as_str()))
            .map(|face| (&face.id, (&face.id, &face.surface)))
            .collect();
        if faces.is_empty() {
            break 'reordered BTreeMap::new();
        }
        let loop_faces = loops_from_faces(&faces, &ir.geometry.loops);
        let mut needed_edges: Membership<&str> = Membership::default();
        for coedge in &ir.geometry.coedges {
            if loop_faces.contains_key(&coedge.owner_loop) {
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
        let mut settled = rail_inputs::Samples::default();
        let mut face_points = Lookup::<_, Vec<Point3>>::default();
        for coedge in &ir.geometry.coedges {
            let (Some(&(face, surface)), Some(&ends)) = (
                loop_faces.get(&coedge.owner_loop),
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
                let ordered = settled.entry(surface).or_default();
                if !ordered.contains(&point) {
                    ordered.push(point);
                }
            }
        }
        let mut surface_points = Lookup::<&SurfaceId, Vec<Point3>>::default();
        for face in &ir.geometry.faces {
            if let Some(points) = face_points.get(&face.id) {
                let known = surface_points.entry(&face.surface).or_default();
                for point in points {
                    if !known.contains(point) {
                        known.push(*point);
                    }
                }
            }
        }
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        if cadmpeg_core::parallelism() > 1 {
            index.warm_procedural();
        }
        let mut candidates = Vec::new();
        let mut slots = Lookup::default();
        for surface in &ir.geometry.surfaces {
            if completed.serialized.contains(surface.id.as_str()) {
                continue;
            }
            let Some((procedural, blend)) = blend_without_a_solved_form(&index, surface) else {
                continue;
            };
            let Some(points) = surface_points.get(&surface.id) else {
                continue;
            };
            slots.insert(&surface.id, (candidates.len(), blend.supports));
            candidates.push(RailCandidate {
                surface: &surface.id,
                procedural: &procedural.id,
                spine: blend.spine,
                radius: blend.radius,
                points,
                rails: [Vec::new(), Vec::new()],
            });
        }
        if candidates.is_empty() {
            break 'reordered BTreeMap::new();
        }
        let owners = ir.geometry.procedural_curve_owners();
        for procedural in &ir.geometry.procedural_curves {
            let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
            else {
                continue;
            };
            let [Some(first), Some(second)] =
                context.sides().each_ref().map(|side| side.surface.as_ref())
            else {
                continue;
            };
            for (surface, opposite) in [(first, second), (second, first)] {
                let Some((slot, supports)) = slots.get(surface) else {
                    continue;
                };
                let rail = match supports.map(|support| support == opposite) {
                    [true, false] => 0,
                    [false, true] => 1,
                    _ => continue,
                };
                if let Some(curve) = owners.get(procedural.id.as_str()) {
                    candidates[*slot].rails[rail]
                        .push((curve, context.parameter_range().endpoints()));
                }
            }
        }
        let version = solves.and_then(ReplaySolves::version);
        let starts = ReplaySolves::rail_starts(
            solves,
            ctx,
            cadmpeg_core::parallelism(),
            &candidates,
            |ctx, candidate| {
                if let Some(start) = blend_rail_start_on_curves(&index, candidate, ctx)? {
                    return Ok(Some(start));
                }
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
        if swap_blend_supports(procedural) {
            swapped.push(surface.clone());
        }
    }
    completed.restate_swapped(ir, &swapped);
    let rails = completed.state_rails(ir);
    let unconfirmed_pcurves =
        super::support_uv::restate_departures(ctx, ir, &completed.departures, (&swapped, &rails))?;
    let blends = rails
        .iter()
        .filter(|(_, lanes)| lanes.iter().any(|lane| lane.moved))
        .map(|(surface, _)| surface)
        .chain(&swapped)
        .collect();
    let mut checks = completed.cache_checks.clone();
    super::pcurves::repeat_cache_checks(ctx, ir, &mut checks, &blends)?;
    Ok(RailOrders {
        reordered: reordered.len(),
        unconfirmed_pcurves,
        cache_raises: super::pcurves::CacheRaises::of(&checks),
    })
}
