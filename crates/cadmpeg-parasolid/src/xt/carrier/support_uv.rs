// SPDX-License-Identifier: Apache-2.0
//! EXT11 support-UV assignment, completion, and equivalent-parameter transfer.

use super::blend::{
    blend_boundary_parameter_from_contact_pcurve, blend_support_parameter_from_source_pcurve,
    blend_surface_definition_with_index, blend_surface_parameter_grid_with_index_and_budget,
    blend_surface_parameters_for_fit_with_grid_and_budget,
    blend_surface_parameters_for_fit_with_source_continuation_and_budget,
    blend_surface_parameters_from_grid_for_fit_and_budget,
    blend_surface_parameters_from_point_with_index_and_budget,
    decoded_surface_point_with_geometry_and_budget, lane_leaves_blend_section,
    spine_contact_pcurve_with_index, BlendContactSeedCache, BlendParameterGrid, BlendSectionDomain,
    BoundaryInverseTarget, CircularBlendDefinition, ContactCurveSample, SourcePcurveSample,
};
use super::geometry_work::GeometryWorkBudget;
use super::intersection::chart_samples::ChartSamples;
use super::intersection::{SupportUv, SupportUvLane};
use super::nurbs_fit::{fit_nurbs_surface_parameter, fit_nurbs_surface_parameter_locally};
use super::offset::{
    coarse_model_surface_parameters,
    continue_surface_intersection_parameters_with_index_and_seeds_and_budget_and_grid_cache,
    offset_surface_parameters_with_tolerance_with_index_and_budget,
    refine_offset_surface_parameters_with_index_and_budget, support_parameter_map_with_index,
    support_surface_parameters, surface_parameter_domain_with_index,
};
use super::pcurves::{
    blend_boundary_parameter_from_support_spine_with_index_and_budget,
    blend_boundary_parameter_on_section_circle_with_index_and_budget,
    linear_nurbs_curve_endpoint_witness_with_index, pcurve_edge_endpoint_contract_with_index,
    pcurve_matches_edge_endpoint_contract, pcurve_surface_endpoints_with_index_and_budget,
    surface_parameters_for_fit_with_index_and_budget, CacheCheck, EndpointWitnesses,
};
use crate::xmt::NonNullXmt;
use crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use crate::xt::identity::XtIdScope;
use crate::xt::node_kind::NodeKind;
use crate::xt::topology::Graph;
use cadmpeg_core::decode::{work_units, DecodeContext, Forked, ResourceLimit, WorkBudget};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::foot::{curve_foot, FootAxis, FootJet, FootSearch};
use cadmpeg_ir::eval::swept::model_surface_periods;
use cadmpeg_ir::eval::{analytic_surface_parameters, finite_or_refusal};
use cadmpeg_ir::geometry::{
    pcurve::{Pcurve, PcurveGeometry, PcurveNurbs},
    periods::unwrap_lane,
    procedural_curves::ProceduralCurveDefinition,
    procedural_surfaces::ProceduralSurfaceDefinition,
    SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{CurveId, PcurveId, ProceduralCurveId, SurfaceId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, FiniteVector3};
use cadmpeg_ir::AnnotationBuilder;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
#[cfg(test)]
use std::ops::ControlFlow;

/// Maximum serialized support-UV lane length admitted by one model record.
// resource-cap: MAX_SUPPORT_UV_SAMPLES = 2
pub const MAX_SUPPORT_UV_SAMPLES: usize = 1_024;

const MIN_SUPPORT_UV_COMPLETION_SAMPLES: usize = 1_024;

const SUPPORT_UV_COMPLETION_FITS_PER_CHART_SAMPLE: usize = 4;

// resource-cap: MAX_SUPPORT_UV_COMPLETION_SAMPLES = 4
const MAX_SUPPORT_UV_COMPLETION_SAMPLES: usize = 1 << 20;

// resource-cap: MAX_SUPPORT_UV_LANE_GEOMETRY_WORK = 4
const MAX_SUPPORT_UV_LANE_GEOMETRY_WORK: usize = 262_144;

const EFFECTIVE_TOLERANCE_PASS_RESERVE_WORK: usize = MAX_SUPPORT_UV_LANE_GEOMETRY_WORK / 16;

pub(crate) fn support_uv_completion_budget_limit(chart_samples: usize) -> usize {
    chart_samples
        .checked_mul(SUPPORT_UV_COMPLETION_FITS_PER_CHART_SAMPLE)
        .map_or(MAX_SUPPORT_UV_COMPLETION_SAMPLES, |samples| {
            samples.clamp(
                MIN_SUPPORT_UV_COMPLETION_SAMPLES,
                MAX_SUPPORT_UV_COMPLETION_SAMPLES,
            )
        })
}

pub(crate) fn support_uv_budget_exhausted(budget: &WorkBudget) -> bool {
    budget.exhausted() || budget.remaining() == 0
}

/// The geometry slice of one support-UV lane attempt.
///
/// An attempt takes its whole slice from the phase budget or does not run, so
/// the result of a lane does not depend on the work other lanes consumed, on
/// the order the lanes run in, or on how the model splits into streams.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SupportUvLaneWork {
    slice: usize,
}

impl Default for SupportUvLaneWork {
    fn default() -> Self {
        Self {
            slice: MAX_SUPPORT_UV_LANE_GEOMETRY_WORK,
        }
    }
}

impl SupportUvLaneWork {
    #[cfg(test)]
    #[must_use]
    pub(crate) const fn new(slice: usize) -> Self {
        Self { slice }
    }

    fn admit<'b>(self, parent: &'b GeometryWorkBudget<'_>) -> Option<GeometryWorkBudget<'b>> {
        parent.lane_slice(self.slice)
    }
}

/// The effective fit tolerances of the completed intersection lanes and the
/// outcome of every lane completion attempt of one decode.
///
/// A lane completed against a blend support admits its spine's fit tolerance
/// as well; that effective tolerance is recorded here and stated on the coedge
/// pcurves the lane completes. Every completion phase reads the serialized
/// cache tolerances, so a lane's tolerance does not depend on which lanes
/// completed before it. After the last phase, a cache takes the effective
/// tolerance only when a completed pcurve end misses the curve end by more
/// than the serialized tolerance.
#[derive(Debug, Default)]
pub struct CompletionLedger {
    raises: std::cell::RefCell<
        BTreeMap<ProceduralCurveId, cadmpeg_ir::geometry::legacy_cache::FitTolerance>,
    >,
    attempts: std::cell::RefCell<LaneAttemptLog>,
    chart_completed: std::cell::RefCell<BTreeSet<(ProceduralCurveId, usize)>>,
    transferred: std::cell::RefCell<BTreeSet<(ProceduralCurveId, usize)>>,
    off_edge_boundaries: std::cell::RefCell<BTreeSet<(ProceduralCurveId, usize)>>,
    departures: std::cell::RefCell<Vec<(PcurveId, DepartureStatement)>>,
    cache_checks: std::cell::RefCell<Vec<CacheCheck>>,
}

/// Where one lane completion attempt stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LaneAttemptStop {
    /// A work bound stopped the attempt before it certified or refuted the lane.
    Budget,
    /// The attempt ran to its end without a certified lane.
    Geometry(crate::xt::issue::LaneGeometryFailure),
    /// The completion ended without an attempt on the lane.
    Unreached,
}

/// The attempt outcomes of every intersection lane side, keyed by procedural
/// curve and side. A budget stop outranks a geometric failure.
pub type LaneAttemptLog = BTreeMap<(ProceduralCurveId, usize), LaneAttemptStop>;

impl CompletionLedger {
    pub(super) fn require(
        &self,
        procedural: &ProceduralCurveId,
        value: cadmpeg_ir::geometry::legacy_cache::FitTolerance,
    ) {
        let mut raises = self.raises.borrow_mut();
        match raises.entry(procedural.clone()) {
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                if value.get() > entry.get().get() {
                    entry.insert(value);
                }
            }
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(value);
            }
        }
    }

    pub(super) fn effective(
        &self,
        procedural: &cadmpeg_ir::geometry::ProceduralCurve,
    ) -> Option<cadmpeg_ir::geometry::legacy_cache::FitTolerance> {
        let raised = self.raises.borrow().get(&procedural.id).copied();
        match (procedural.cache_fit_tolerance(), raised) {
            (Some(cache), Some(raised)) => Some(if raised.get() > cache.get() {
                raised
            } else {
                cache
            }),
            (cache, raised) => cache.or(raised),
        }
    }

    pub(super) fn note_attempt(
        &self,
        procedural: &ProceduralCurveId,
        side: usize,
        stop: LaneAttemptStop,
    ) {
        let mut attempts = self.attempts.borrow_mut();
        let entry = attempts.entry((procedural.clone(), side)).or_insert(stop);
        if stop == LaneAttemptStop::Budget {
            *entry = stop;
        }
    }

    pub(super) fn note_chart_completed(&self, procedural: &ProceduralCurveId, side: usize) {
        self.chart_completed
            .borrow_mut()
            .insert((procedural.clone(), side));
    }

    pub(crate) fn chart_completed(&self, procedural: &ProceduralCurveId, side: usize) -> bool {
        self.chart_completed
            .borrow()
            .contains(&(procedural.clone(), side))
    }

    fn forget_chart_completed(&self, procedural: &ProceduralCurveId, side: usize) {
        self.chart_completed
            .borrow_mut()
            .remove(&(procedural.clone(), side));
    }

    pub(super) fn note_transferred(&self, procedural: &ProceduralCurveId, side: usize) {
        self.transferred
            .borrow_mut()
            .insert((procedural.clone(), side));
    }

    /// The lane sides that the opposite-chart transfer completed.
    #[must_use]
    pub fn transferred_lanes(&self) -> BTreeSet<(ProceduralCurveId, usize)> {
        self.transferred.borrow().clone()
    }

    pub(crate) fn take_departures(&self) -> Vec<(PcurveId, DepartureStatement)> {
        self.departures.take()
    }

    pub(super) fn hold_cache_checks(&self, checks: Vec<CacheCheck>) {
        self.cache_checks.borrow_mut().extend(checks);
    }

    pub(crate) fn take_cache_checks(&self) -> Vec<CacheCheck> {
        self.cache_checks.take()
    }

    pub(super) fn note_off_edge_boundary(&self, procedural: &ProceduralCurveId, side: usize) {
        self.off_edge_boundaries
            .borrow_mut()
            .insert((procedural.clone(), side));
    }

    #[must_use]
    pub(crate) fn off_edge_boundary_lanes(&self, ir: &CadIr) -> usize {
        let lanes = self.off_edge_boundaries.borrow();
        crate::xt::issue::intersection_lanes(ir)
            .filter(|(id, side, support)| {
                lanes.contains(&((*id).clone(), *side)) && support.pcurve.is_some()
            })
            .count()
    }

    pub(super) fn raised(
        &self,
    ) -> BTreeMap<ProceduralCurveId, cadmpeg_ir::geometry::legacy_cache::FitTolerance> {
        self.raises.borrow().clone()
    }

    #[must_use]
    pub(crate) fn into_attempts(self, ir: &CadIr, derives: bool) -> LaneAttemptLog {
        let mut attempts = self.attempts.into_inner();
        if derives {
            for (procedural, side, _) in crate::xt::issue::open_intersection_lanes(ir) {
                attempts
                    .entry((procedural.clone(), side))
                    .or_insert(LaneAttemptStop::Unreached);
            }
        }
        attempts
    }
}

type SideLane = (Vec<Point2>, [Option<f64>; 2]);

fn linear_pcurve_geometry(
    parameters: &[f64],
    controls: &[Point2],
    periods: [Option<f64>; 2],
) -> Result<PcurveGeometry, cadmpeg_core::CodecError> {
    let mut controls = controls.to_vec();
    unwrap_lane(periods, &mut controls);
    let points = controls
        .into_iter()
        .map(|control| {
            FinitePoint2::new(control).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("control_points contains a non-finite point")
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let knots = cadmpeg_ir::geometry::nurbs::linear_knots(parameters.iter().copied());
    let knots = cadmpeg_ir::geometry::nurbs::KnotVector::new(knots)?;
    let nurbs = cadmpeg_ir::geometry::pcurve::PcurveNurbs::new(
        1,
        knots,
        cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Polynomial { points },
        false,
    )?;
    Ok(PcurveGeometry::Nurbs { nurbs })
}

pub(crate) struct SerializedSupportUvFit<'inputs> {
    pub(crate) surfaces_by_xmt: &'inputs BTreeMap<u32, SurfaceId>,
    pub(crate) supports: [Option<NonNullXmt>; 2],
    pub(crate) points: &'inputs [Point3],
    pub(crate) fit_tolerance: f64,
    pub(crate) lanes: &'inputs SupportUv,
}

pub(crate) fn assign_ext11_support_uv_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    serialized_support_uv: &SerializedSupportUvFit<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<SupportUv>, cadmpeg_core::CodecError> {
    let &SerializedSupportUvFit {
        surfaces_by_xmt,
        supports,
        points,
        fit_tolerance,
        lanes,
    } = serialized_support_uv;

    let [first, second] = supports.map(|support| {
        support
            .and_then(|support| surfaces_by_xmt.get(&u32::from(support)))
            .cloned()
    });
    let surface_ids = [first, second];
    let [Some(first_surface), Some(second_surface)] = surface_ids else {
        return Ok(None);
    };
    assign_ext11_support_uv_to_surfaces_with_index(
        index,
        [&first_surface, &second_surface],
        points,
        fit_tolerance,
        lanes,
        geometry_budget,
    )
}

pub(crate) fn validate_serialized_support_uv_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    serialized_support_uv: &SerializedSupportUvFit<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<SupportUv, cadmpeg_core::CodecError> {
    let &SerializedSupportUvFit {
        surfaces_by_xmt,
        supports,
        points,
        fit_tolerance,
        lanes,
    } = serialized_support_uv;

    let mut admitted = [None, None];
    for side in 0..2 {
        let Some(surface) =
            supports[side].and_then(|support| surfaces_by_xmt.get(&u32::from(support)))
        else {
            continue;
        };
        let Some(values) = lanes[side].as_ref() else {
            continue;
        };
        let tolerance = blend_spine_cache_fit_tolerance_with_index(index, surface, fit_tolerance);
        if support_uv_lane_matches_surface_with_budget(
            index,
            surface,
            points,
            tolerance,
            Some(values),
            geometry_budget,
        )? {
            admitted[side] = Some(
                SupportUvLane::from_checked(values.as_slice().to_vec(), values.as_slice().len())
                    .ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("copied support-UV lane count")
                    })?,
            );
        }
    }
    Ok(admitted)
}

fn support_uv_spans_chart<T: PartialEq>(values: &[T], points: &[Point3]) -> bool {
    values.len() == points.len()
        && !values.is_empty()
        && (points.windows(2).all(|pair| pair[0] == pair[1])
            || values.windows(2).any(|pair| pair[0] != pair[1]))
}

fn constant_pcurve_contradicts_chart(pcurve: &PcurveGeometry, points: &[Point3]) -> bool {
    if points.windows(2).all(|pair| pair[0] == pair[1]) {
        return false;
    }
    let PcurveGeometry::Nurbs { nurbs } = pcurve else {
        return false;
    };
    let controls = nurbs.control_points();
    !controls.is_empty() && controls.windows(2).all(|pair| pair[0] == pair[1])
}

fn validated_serialized_values_lane_with_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    points: &[Point3],
    fit_tolerance: f64,
    values: Option<&SupportUvLane>,
    (geometry_budget, support_budget): (&GeometryWorkBudget<'_>, &WorkBudget),
) -> Result<Option<Vec<Point2>>, cadmpeg_core::decode::ResourceLimit> {
    let Some(values) = values else {
        return Ok(None);
    };
    if values.len() > MAX_SUPPORT_UV_SAMPLES
        || !support_uv_spans_chart(values.as_slice(), points)
        || !support_budget.charge_by(points.len())
    {
        return Ok(None);
    }
    if !support_uv_lane_matches_surface_with_budget(
        index,
        surface,
        points,
        fit_tolerance,
        Some(values),
        geometry_budget,
    )? {
        return Ok(None);
    }
    let Some(geometry) = index
        .surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex)
        .map(|surface| &surface.geometry)
    else {
        return Ok(None);
    };
    Ok(values
        .iter()
        .map(|uv| support_surface_parameters(index, geometry, **uv).map(FinitePoint2::get))
        .collect())
}

fn support_uv_lane_matches_surface_with_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    points: &[Point3],
    fit_tolerance: f64,
    values: Option<&SupportUvLane>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let Some(values) = values else {
        return Ok(false);
    };
    if values.len() > MAX_SUPPORT_UV_SAMPLES || !support_uv_spans_chart(values.as_slice(), points) {
        return Ok(false);
    }
    let Some(geometry) = index
        .surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex)
        .map(|surface| &surface.geometry)
    else {
        return Ok(false);
    };
    lane_lies_on_chart(
        index,
        (surface, geometry),
        points,
        values.iter().map(|uv| {
            if uv.iter().any(|value| missing_support_parameter(*value)) {
                return None;
            }
            support_surface_parameters(index, geometry, **uv).map(FinitePoint2::get)
        }),
        fit_tolerance,
        geometry_budget,
    )
}

fn lane_lies_on_chart(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    (surface, geometry): (&SurfaceId, &SurfaceGeometry),
    points: &[Point3],
    lane: impl Iterator<Item = Option<Point2>>,
    tolerance: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    for (uv, point) in lane.zip(points) {
        if geometry_budget.exhausted() {
            return Ok(false);
        }
        let Some(uv) = uv else {
            return Ok(false);
        };
        let Some(candidate) = decoded_surface_point_with_geometry_and_budget(
            index,
            surface,
            geometry,
            uv.u,
            uv.v,
            0,
            geometry_budget,
        )?
        else {
            return Ok(false);
        };
        if Point3::distance(candidate, *point) > tolerance {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether the solved lane takes the place of the stored lane, which misses the
/// chart `points` by more than `tolerance`. Both distances hold the error of a
/// coarse blend spine, which the choice of a lane does not change. So a solved
/// lane within `tolerance` takes the place only when it gains more than remains.
/// A solved lane that leaves the section of a blend is not on the blend: it only
/// makes up for that error.
/// A lane that is solved in one part and stored in another can leave the chart
/// between two points that it meets, so the distances count there too. The
/// stored lane stays where the work ends before both are measured.
fn solved_lane_is_nearer(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    (surface, geometry): (&SurfaceId, &SurfaceGeometry),
    points: &[Point3],
    (solved, stored): (&[Point2], &[Point2]),
    tolerance: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    if lane_leaves_blend_section(index, surface, solved) {
        return Ok(false);
    }
    let miss = |uv: Point2, point: Point3| {
        let at = decoded_surface_point_with_geometry_and_budget(
            index,
            surface,
            geometry,
            uv.u,
            uv.v,
            0,
            geometry_budget,
        )?;
        Ok::<_, cadmpeg_core::decode::ResourceLimit>(at.map(|at| Point3::distance(at, point)))
    };
    let farthest = |lane: &[Point2], row_limit: f64| {
        let mut farthest = 0.0_f64;
        for (row, (&uv, &point)) in lane.iter().zip(points).enumerate() {
            let Some(at_row) = miss(uv, point)?.filter(|miss| *miss <= row_limit) else {
                return Ok(None);
            };
            farthest = farthest.max(at_row);
            let (Some(next), Some(&next_point)) = (lane.get(row + 1), points.get(row + 1)) else {
                break;
            };
            for share in [0.25, 0.5, 0.75] {
                let between = Point2::new(
                    uv.u + share * (next.u - uv.u),
                    uv.v + share * (next.v - uv.v),
                );
                let chord = point.translated(next_point.vector_from(point), share);
                let Some(between) = miss(between, chord)? else {
                    return Ok(None);
                };
                farthest = farthest.max(between);
            }
        }
        Ok::<_, cadmpeg_core::decode::ResourceLimit>(Some(farthest))
    };
    let Some(solved) = farthest(solved, tolerance)? else {
        return Ok(false);
    };
    let stored = farthest(stored, f64::INFINITY)?;
    Ok(!geometry_budget.exhausted() && stored.is_none_or(|stored| stored - solved > solved))
}

/// Whether a serialized support lane that states `lane`, in model
/// parameters, for the chart `points` with chordal error `chordal_error`
/// transfers to `surface` when a reader decodes the model of `index`: every
/// lane pair evaluates within the transfer tolerance of its chart point. The
/// transfer tolerance is the chordal error plus the stated cache fit
/// tolerances of the blend spines below `surface`.
///
/// # Errors
///
/// Returns [`cadmpeg_core::decode::ResourceLimit`] when an evaluation refuses
/// to continue.
pub(crate) fn serialized_lane_transfers(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    points: &[Point3],
    lane: &[Point2],
    chordal_error: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    if lane.len() > MAX_SUPPORT_UV_SAMPLES || !support_uv_spans_chart(lane, points) {
        return Ok(false);
    }
    let Some(geometry) = index
        .surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex)
        .map(|surface| &surface.geometry)
    else {
        return Ok(false);
    };
    let tolerance =
        with_blend_spine_tolerance(index, surface, chordal_error, SpineTolerance::Stated);
    lane_lies_on_chart(
        index,
        (surface, geometry),
        points,
        lane.iter().copied().map(Some),
        tolerance,
        geometry_budget,
    )
}

fn assign_ext11_support_uv_to_surfaces_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surfaces: [&SurfaceId; 2],
    points: &[Point3],
    fit_tolerance: f64,
    lanes: &SupportUv,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<SupportUv>, cadmpeg_core::CodecError> {
    let lane_matches_surface = |surface: &SurfaceId, lane: usize| {
        support_uv_lane_matches_surface_with_budget(
            index,
            surface,
            points,
            fit_tolerance,
            lanes[lane].as_ref(),
            geometry_budget,
        )
    };
    let matches = [
        [
            lane_matches_surface(surfaces[0], 0)?,
            lane_matches_surface(surfaces[0], 1)?,
        ],
        [
            lane_matches_surface(surfaces[1], 0)?,
            lane_matches_surface(surfaces[1], 1)?,
        ],
    ];
    let mut assigned = [None, None];
    let mut assigned_lanes = [None, None];
    for lane in 0..2 {
        let support_matches = [matches[0][lane], matches[1][lane]];
        let Some(support) = support_matches
            .iter()
            .position(|matches| *matches)
            .filter(|_| support_matches.iter().filter(|matches| **matches).count() == 1)
        else {
            continue;
        };
        if assigned[support].is_some() {
            return Ok(None);
        }
        assigned[support] = lanes[lane]
            .as_ref()
            .map(|lane| {
                SupportUvLane::from_checked(lane.as_slice().to_vec(), lane.as_slice().len())
                    .ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("copied support-UV lane count")
                    })
            })
            .transpose()?;
        assigned_lanes[support] = Some(lane);
    }
    if surfaces[0] != surfaces[1] && assigned.iter().filter(|lane| lane.is_some()).count() == 1 {
        let Some(assigned_support) = assigned.iter().position(Option::is_some) else {
            return Ok(None);
        };
        let Some(assigned_lane) = assigned_lanes[assigned_support] else {
            return Ok(None);
        };
        let other_support = 1 - assigned_support;
        let other_lane = 1 - assigned_lane;
        if lane_matches_surface(surfaces[other_support], other_lane)? {
            assigned[other_support] = lanes[other_lane]
                .as_ref()
                .map(|lane| {
                    SupportUvLane::from_checked(lane.as_slice().to_vec(), lane.as_slice().len())
                        .ok_or_else(|| {
                            cadmpeg_core::CodecError::malformed("copied support-UV lane count")
                        })
                })
                .transpose()?;
        }
    }
    Ok(assigned.iter().any(Option::is_some).then_some(assigned))
}

/// Serialized support-UV lanes retained with one charted intersection.
///
/// The values-array lanes and EXT11 chart lanes have different admission
/// rules. Values-array lanes are ordered by support side; EXT11 lanes remain
/// in their serialized order until their surface identity is proven. Both
/// sources are useful as seeds for coupled completion, but only EXT11 lanes
/// participate in EXT11 assignment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SerializedSupportUv {
    pub(crate) values: SupportUv,
    pub(crate) ext11: SupportUv,
}

#[cfg(any(test, feature = "test-support"))]
impl SerializedSupportUv {
    #[cfg(any(test, feature = "test-support"))]
    /// Build a lane assignment from EXT11 samples.
    pub fn from_ext11(ext11: [Option<Vec<[f64; 2]>>; 2]) -> Self {
        let ext11 = ext11.map(|lane| {
            lane.and_then(|values| {
                let count = values.len();
                SupportUvLane::new(values, count)
            })
        });
        Self {
            values: [None, None],
            ext11,
        }
    }

    /// Build a lane assignment from values-array samples.
    pub fn from_values(values: [Option<Vec<[f64; 2]>>; 2]) -> Self {
        let values = values.map(|lane| {
            lane.and_then(|values| {
                let count = values.len();
                SupportUvLane::new(values, count)
            })
        });
        Self {
            values,
            ext11: [None, None],
        }
    }
}

pub(crate) type PendingExt11SupportUv = (ProceduralCurveId, ChartSamples, f64, SerializedSupportUv);

/// Return endpoint witnesses already certified by serialized support-UV lanes.
/// The lane samples and the intersection parameter range use the same ordered
/// parameter domain, so its first and last model-space samples are the
/// pcurve's endpoint witnesses.
pub fn validated_support_uv_endpoint_witnesses(
    ir: &CadIr,
    pending: &[PendingExt11SupportUv],
    validated_lanes: &BTreeSet<(ProceduralCurveId, usize)>,
) -> EndpointWitnesses {
    let records = TopologyRecords::new(&ir.geometry);
    let owners = ir.geometry.procedural_curve_owners();
    let mut witnesses: EndpointWitnesses = BTreeMap::new();
    for (procedural_id, samples, _, _) in pending {
        let Some(procedural) = records.procedural_curves(procedural_id.as_str()) else {
            continue;
        };
        let Some(owner) = owners.get(procedural.id.as_str()) else {
            continue;
        };
        let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
        else {
            continue;
        };
        let expected_range = samples.parameter_range();
        if context.parameter_range().endpoints() != expected_range {
            continue;
        }
        for (side, support) in context.sides().iter().enumerate() {
            if !validated_lanes.contains(&(procedural_id.clone(), side)) || support.pcurve.is_none()
            {
                continue;
            }
            let Some(surface) = &support.surface else {
                continue;
            };
            let Some(pcurve) = &support.pcurve else {
                continue;
            };
            let key = (owner.clone(), surface.clone());

            let entries = match witnesses.entry(key) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => entry.insert(Vec::new()),
            };

            entries.push((
                pcurve.geometry.clone(),
                context.parameter_range().endpoints(),
                samples.endpoints(),
            ));
        }
    }
    witnesses
}

pub(super) fn missing_support_parameter(value: f64) -> bool {
    value.to_bits() == crate::xt::driver::MISSING_TOLERANCE.to_bits()
}

pub(crate) fn pcurve_holds_null_parameter(pcurve: &PcurveGeometry) -> bool {
    match pcurve {
        PcurveGeometry::Nurbs { nurbs } => nurbs
            .control_points()
            .iter()
            .any(|point| missing_support_parameter(point.u) || missing_support_parameter(point.v)),
        _ => false,
    }
}

fn pcurve_control_point_seed(pcurve: Option<&PcurveGeometry>, index: usize) -> Option<Point2> {
    let PcurveGeometry::Nurbs { nurbs } = pcurve? else {
        return None;
    };
    nurbs
        .control_points()
        .get(index)
        .map(|point| point.get())
        .filter(|point| !missing_support_parameter(point.u) && !missing_support_parameter(point.v))
}

fn serialized_support_uv_seed_candidates(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    geometry: &SurfaceGeometry,
    serialized: &SerializedSupportUv,
    side: usize,
    point_index: usize,
) -> [Option<Point2>; 4] {
    let lane_order = [side, 1 - side];
    let mut candidates = [None; 4];
    for (candidate, output) in candidates.iter_mut().enumerate() {
        let lanes = if candidate < 2 {
            &serialized.values
        } else {
            &serialized.ext11
        };
        let lane = lane_order[candidate % 2];
        let Some(uv) = lanes[lane]
            .as_deref()
            .and_then(|lane| lane.get(point_index))
        else {
            continue;
        };
        let [u, v] = **uv;
        if !missing_support_parameter(u) && !missing_support_parameter(v) {
            *output = support_surface_parameters(index, geometry, [u, v]).map(FinitePoint2::get);
        }
    }
    candidates
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SeedOrigin {
    Serialized,
    Decoded,
}

fn opposite_lane_seed(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    (target, opposite): (&SurfaceGeometry, &SurfaceGeometry),
    opposite_pcurve: &PcurveGeometry,
    (point_index, samples): (usize, usize),
) -> Option<Point2> {
    let PcurveGeometry::Nurbs { nurbs } = opposite_pcurve else {
        return None;
    };
    if nurbs.control_points().len() != samples {
        return None;
    }
    let point = pcurve_control_point_seed(Some(opposite_pcurve), point_index)?;
    let raw = support_parameter_map_with_index(index, opposite)
        .map_or(Some([point.u, point.v]), |map| {
            map.serialized([point.u, point.v])
        })?;
    support_surface_parameters(index, target, raw).map(FinitePoint2::get)
}

fn ordered_support_uv_seed_candidates(
    serialized: [Option<Point2>; 4],
    opposite_lane: Option<Point2>,
    retained_pcurve: Option<Point2>,
    continuation: Option<Point2>,
    linear_offset_surface: bool,
) -> [(Option<Point2>, SeedOrigin); 7] {
    let [first, mut second, third, fourth] = serialized.map(|seed| (seed, SeedOrigin::Serialized));
    if second.0.is_none() {
        second.0 = opposite_lane;
    }
    let retained_pcurve = (retained_pcurve, SeedOrigin::Decoded);
    let continuation = (continuation, SeedOrigin::Decoded);
    let unseeded = (None, SeedOrigin::Decoded);
    if linear_offset_surface && continuation.0.is_some() {
        [
            continuation,
            first,
            second,
            third,
            fourth,
            retained_pcurve,
            unseeded,
        ]
    } else {
        [
            first,
            second,
            third,
            fourth,
            retained_pcurve,
            continuation,
            unseeded,
        ]
    }
}

fn unseeded_nurbs_surface_parameters_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface_id: &SurfaceId,
    surface: &SurfaceGeometry,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    point: Point3,
    fit_tolerance: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let coarse = if let Some(domain) = surface_parameter_domain_with_index(index, surface_id) {
        coarse_model_surface_parameters(index, surface_id, point, domain, geometry_budget)?
    } else {
        None
    };
    if let Some(parameters) = coarse {
        if decoded_surface_point_with_geometry_and_budget(
            index,
            surface_id,
            surface,
            parameters.u,
            parameters.v,
            0,
            geometry_budget,
        )?
        .is_some_and(|candidate| Point3::distance(candidate, point) <= fit_tolerance)
        {
            return Ok(Some(parameters));
        }
    }
    fit_nurbs_surface_parameter(
        surface_id,
        nurbs,
        point,
        coarse,
        fit_tolerance,
        geometry_budget,
    )
    .map(|parameter| parameter.map(FinitePoint2::get))
}

fn serialized_support_uv_seed_for_side(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    geometry: &SurfaceGeometry,
    serialized: &SerializedSupportUv,
    side: usize,
) -> Option<Point2> {
    let lane_order = [side, 1 - side];
    for (lanes, lane) in [
        (&serialized.values, lane_order[0]),
        (&serialized.ext11, lane_order[0]),
        (&serialized.ext11, lane_order[1]),
        (&serialized.values, lane_order[1]),
    ] {
        let Some(uv) = lanes[lane].as_deref().and_then(|lane| lane.first()) else {
            continue;
        };
        let [u, v] = **uv;
        if !missing_support_parameter(u) && !missing_support_parameter(v) {
            if let Some(point) = support_surface_parameters(index, geometry, [u, v]) {
                return Some(point.get());
            }
        }
    }
    None
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn complete_ext11_support_uv_with_budget(
    ir: &mut CadIr,
    pending: &[PendingExt11SupportUv],
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    complete_ext11_support_uv_with_budget_and_workers(
        ir,
        pending,
        geometry_budget,
        cadmpeg_core::parallelism(),
    )
}

pub(crate) fn complete_ext11_support_uv_with_budget_and_workers(
    ir: &mut CadIr,
    pending: &[PendingExt11SupportUv],
    geometry_budget: &GeometryWorkBudget<'_>,
    workers: usize,
) -> Result<(), cadmpeg_core::CodecError> {
    struct Ext11Task<'a> {
        procedural_id: &'a ProceduralCurveId,
        points: Vec<Point3>,
        parameters: Vec<f64>,
        fit_tolerance: f64,
        ext11: &'a SupportUv,
        surfaces: [&'a SurfaceId; 2],
        missing: [bool; 2],
    }
    if pending.is_empty() {
        return Ok(());
    }
    let model_index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    if workers > 1 && pending.len() >= 4 {
        model_index.warm_procedural();
    }
    let mut tasks = Vec::new();
    for (procedural_id, samples, fit_tolerance, serialized) in pending {
        let fit_tolerance = fit_tolerance.max(LINEAR_RESOLUTION_MM);
        let Some(procedural) =
            model_index.procedural_curves(procedural_id.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            continue;
        };
        let (surfaces, missing) = match procedural.definition() {
            ProceduralCurveDefinition::Intersection { context, .. } => {
                let [Some(first), Some(second)] =
                    context.sides().each_ref().map(|side| side.surface.as_ref())
                else {
                    continue;
                };
                (
                    [first, second],
                    context.sides().each_ref().map(|side| side.pcurve.is_none()),
                )
            }
            _ => continue,
        };
        if !missing.into_iter().any(|missing| missing) {
            continue;
        }
        tasks.push(Ext11Task {
            procedural_id,
            points: samples.points(),
            parameters: samples.parameters(),
            fit_tolerance,
            ext11: &serialized.ext11,
            surfaces,
            missing,
        });
    }
    let assigned_list = evaluate_in_order(
        (&tasks, if tasks.len() >= 4 { workers } else { 1 }),
        geometry_budget,
        |task| {
            task.surfaces
                .map(|surface| is_blend_surface(&model_index, surface).then_some(surface))
        },
        |task, budget| {
            assign_ext11_support_uv_to_surfaces_with_index(
                &model_index,
                task.surfaces,
                &task.points,
                task.fit_tolerance,
                task.ext11,
                budget,
            )
        },
    )?;
    let mut replacements = Vec::new();
    for (task, assigned) in tasks.into_iter().zip(assigned_list) {
        let Some(assigned) = assigned else {
            continue;
        };
        let mut side_lanes: [Option<SideLane>; 2] = [None, None];
        for side in 0..2 {
            if !task.missing[side] {
                continue;
            }
            let Some(surface_geometry) = model_index
                .surfaces(
                    task.surfaces[side].as_str(),
                    cadmpeg_ir::index::StandardIndex,
                )
                .map(|surface| &surface.geometry)
            else {
                continue;
            };
            let Some(values) = assigned[side].as_ref() else {
                continue;
            };
            if values
                .iter()
                .flat_map(|pair| pair.iter())
                .any(|value| missing_support_parameter(*value))
            {
                continue;
            }
            let mut controls = Vec::new();

            let mut valid = true;
            for uv in values.iter() {
                if let Some(point) =
                    support_surface_parameters(&model_index, surface_geometry, **uv)
                {
                    controls.push(point.get());
                } else {
                    valid = false;
                    break;
                }
            }
            if valid {
                side_lanes[side] = Some((
                    controls,
                    model_surface_periods(&model_index, task.surfaces[side]),
                ));
            }
        }
        for (side, lane) in side_lanes.into_iter().enumerate() {
            let Some((control_points, periods)) = lane else {
                continue;
            };
            let replacement = linear_pcurve_geometry(&task.parameters, &control_points, periods)?;

            replacements.push((task.procedural_id.clone(), side, replacement));
        }
    }
    drop(model_index);
    let mut procedural_indices = HashMap::with_hasher(FastBuildHasher::default());
    if !replacements.is_empty() {
        for (index, curve) in ir.geometry.procedural_curves.iter().enumerate() {
            procedural_indices.entry(curve.id.clone()).or_insert(index);
        }
    }
    for (procedural_id, side, replacement) in replacements {
        let Some(&index) = procedural_indices.get(&procedural_id) else {
            continue;
        };
        let procedural = &mut ir.geometry.procedural_curves[index];
        let Some(context) = procedural.intersection_context_mut() else {
            continue;
        };

        context.set_unmapped_pcurve(side, Some(replacement));
    }
    Ok(())
}

pub(crate) struct SupportUvCompletionScope<'a> {
    pub(crate) raises: &'a CompletionLedger,
    pub(crate) endpoint_witnesses: &'a mut EndpointWitnesses,
    pub(crate) lane_work: SupportUvLaneWork,
    pub(crate) workers: usize,
}

pub(crate) fn complete_support_uv_with_budget_and_endpoint_witnesses(
    ir: &mut CadIr,
    pending: &[PendingExt11SupportUv],
    direct_budgets: (&WorkBudget, &GeometryWorkBudget<'_>),
    coupled_budgets: (&WorkBudget, &GeometryWorkBudget<'_>),
    scope: SupportUvCompletionScope<'_>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let (support_budget, geometry_budget) = direct_budgets;
    let (coupled_support_budget, coupled_geometry_budget) = coupled_budgets;
    let SupportUvCompletionScope {
        raises,
        endpoint_witnesses,
        lane_work,
        workers,
    } = scope;
    let mut failed_attempts = BTreeMap::<(ProceduralCurveId, usize), FailedLaneAttempt>::new();
    let mut failed_coupled_attempts = BTreeMap::<
        ProceduralCurveId,
        [Option<cadmpeg_ir::geometry::procedural_curves::SupportPcurve>; 2],
    >::new();
    let blend_dependency_curves = collect_blend_dependency_curves(ir);
    let mut blend_tracker = BlendFrameDependencyTracker {
        curves: blend_dependency_curves.as_ref(),
        geometry_dirty: true,
        coupled_dirty: true,
    };
    let mut lane_geometry_exhausted = false;
    let mut first_wave = true;
    let mut deferred = false;
    let stored_lanes = loose_lanes(ir, (pending, raises), geometry_budget, workers)?;
    let stored_lanes = if support_uv_budget_exhausted(support_budget) {
        Vec::new()
    } else {
        stored_lanes
    };
    edit_support_lanes(ir, stored_lanes.iter().cloned(), |context, side, _| {
        context.set_unmapped_pcurve(side, None);
    });
    loop {
        let before = pending_support_lanes_requiring_completion(ir, pending);
        if before == 0 || support_uv_budget_exhausted(support_budget) {
            break;
        }
        blend_tracker.flush_geometry(geometry_budget);
        blend_tracker.flush_coupled(coupled_geometry_budget);
        let wave_work = before.checked_mul(lane_work.slice);
        let wave_budgets = wave_work.map(|limit| {
            (
                geometry_budget.phase(limit),
                coupled_geometry_budget.phase(limit),
            )
        });
        let (geometry_budget, coupled_geometry_budget) = wave_budgets.as_ref().map_or(
            (geometry_budget, coupled_geometry_budget),
            |(direct, coupled)| (direct, coupled),
        );
        lane_geometry_exhausted |= complete_support_uv_wave(
            ir,
            SupportUvAttempts {
                pending,
                failed_attempts: &mut failed_attempts,
                failed_coupled_attempts: &mut failed_coupled_attempts,
                endpoint_witnesses,
                raises,
                blend_tracker: &mut blend_tracker,
                lane_work: (lane_work, lane_work),
                read_opposite_lane: !first_wave,
                deferred: &mut deferred,
                workers,
            },
            support_budget,
            geometry_budget,
            coupled_support_budget,
            coupled_geometry_budget,
        )?;
        let remaining = pending_sides_requiring_completion(ir, pending);
        let after = remaining.len();
        let opposite_available = || {
            !cadmpeg_core::decode::unique_keys(remaining.iter().map(|((id, _), _)| id)).is_empty()
        };
        if (after >= before && (!first_wave || !(deferred || opposite_available())))
            || support_uv_budget_exhausted(support_budget)
        {
            break;
        }
        first_wave = false;
    }
    restore_lanes_without_a_better_one(
        ir,
        (pending, raises),
        stored_lanes,
        geometry_budget,
        workers,
    )?;
    Ok(lane_geometry_exhausted)
}

type StatedLane = (ProceduralCurveId, usize, PcurveGeometry);

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChartCheck {
    Reproduced,
    Missed,
    /// The work budget ended before the check did.
    Open,
}

/// A lane on a blend whose spine adds a tolerance to that of the chart.
struct SpineLane<'a> {
    procedural_id: &'a ProceduralCurveId,
    side: usize,
    surface: &'a cadmpeg_ir::geometry::Surface,
    pcurve: &'a PcurveGeometry,
    rows: &'a PcurveNurbs,
    points: Vec<Point3>,
    fit_tolerance: f64,
    widened_tolerance: f64,
}

/// The lanes of `ir` that reproduce their chart only within the tolerance that
/// the blend spine below their surface adds. Such a lane, and one that the
/// budget leaves open, raises the tolerance of its curve.
fn loose_lanes(
    ir: &CadIr,
    (pending, raises): (&[PendingExt11SupportUv], &CompletionLedger),
    geometry_budget: &GeometryWorkBudget<'_>,
    workers: usize,
) -> Result<Vec<StatedLane>, cadmpeg_core::CodecError> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let lanes = spine_lanes(&index, pending, |_| true);
    let checks = evaluate_in_order(
        (&lanes, if lanes.len() >= 4 { workers } else { 1 }),
        geometry_budget,
        |lane| [Some(&lane.surface.id), None],
        |lane, budget| {
            let reproduced = lane_lies_on_chart(
                &index,
                (&lane.surface.id, &lane.surface.geometry),
                &lane.points,
                lane.rows
                    .control_points()
                    .iter()
                    .map(|point| Some(point.get())),
                lane.fit_tolerance,
                budget,
            )?;
            Ok(match reproduced {
                true => ChartCheck::Reproduced,
                false if budget.exhausted() => ChartCheck::Open,
                false => ChartCheck::Missed,
            })
        },
    )?;
    if checks.iter().all(|check| *check == ChartCheck::Reproduced) {
        return Ok(Vec::new());
    }
    let cache_backed_constructions = cache_backed_constructions(ir);
    let mut loose = Vec::new();
    for (lane, check) in lanes.into_iter().zip(checks) {
        if check == ChartCheck::Reproduced {
            continue;
        }
        if cache_backed_constructions.contains(lane.procedural_id) {
            if let Ok(widened) =
                cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(lane.widened_tolerance)
            {
                raises.require(lane.procedural_id, widened);
            }
        }
        if check == ChartCheck::Missed {
            loose.push((lane.procedural_id.clone(), lane.side, lane.pcurve.clone()));
        }
    }
    Ok(loose)
}

/// Puts the lanes `stored` back where the completion found no lane that
/// [`solved_lane_is_nearer`] to the chart.
fn restore_lanes_without_a_better_one(
    ir: &mut CadIr,
    (pending, raises): (&[PendingExt11SupportUv], &CompletionLedger),
    mut stored: Vec<StatedLane>,
    geometry_budget: &GeometryWorkBudget<'_>,
    workers: usize,
) -> Result<(), cadmpeg_core::CodecError> {
    if stored.is_empty() {
        return Ok(());
    }
    if !geometry_budget.exhausted() {
        let sides: BTreeMap<(&ProceduralCurveId, usize), Vec<Point2>> = stored
            .iter()
            .filter_map(|(id, side, lane)| match lane {
                PcurveGeometry::Nurbs { nurbs } => Some(((id, *side), nurbs_rows(nurbs))),
                _ => None,
            })
            .collect();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let mut lanes = spine_lanes(&index, pending, |lane| sides.contains_key(&lane));
        let nearer = evaluate_in_order(
            (&lanes, if lanes.len() >= 4 { workers } else { 1 }),
            geometry_budget,
            |lane| [Some(&lane.surface.id), None],
            |lane, budget| {
                Ok(solved_lane_is_nearer(
                    &index,
                    (&lane.surface.id, &lane.surface.geometry),
                    &lane.points,
                    (
                        &nurbs_rows(lane.rows),
                        &sides[&(lane.procedural_id, lane.side)],
                    ),
                    lane.fit_tolerance,
                    budget,
                )?)
            },
        )?;
        let mut nearer = nearer.into_iter();
        lanes.retain(|_| nearer.next().unwrap_or(false));
        let better: BTreeSet<(ProceduralCurveId, usize)> = lanes
            .into_iter()
            .map(|lane| (lane.procedural_id.clone(), lane.side))
            .collect();
        stored.retain(|(id, side, _)| !better.contains(&(id.clone(), *side)));
    }
    for (procedural_id, side, _) in &stored {
        raises.forget_chart_completed(procedural_id, *side);
    }
    edit_support_lanes(ir, stored, |context, side, lane| {
        context.set_unmapped_pcurve(side, Some(lane));
    });
    Ok(())
}

fn nurbs_rows(nurbs: &PcurveNurbs) -> Vec<Point2> {
    nurbs
        .control_points()
        .iter()
        .map(|point| point.get())
        .collect()
}

/// The lanes on spine blends that `selected` names.
fn spine_lanes<'a>(
    index: &'a cadmpeg_ir::index::ModelIndex<'_>,
    pending: &'a [PendingExt11SupportUv],
    selected: impl Fn((&ProceduralCurveId, usize)) -> bool,
) -> Vec<SpineLane<'a>> {
    let mut lanes = Vec::new();
    for (procedural_id, samples, fit_tolerance, _) in pending {
        let fit_tolerance = fit_tolerance.max(LINEAR_RESOLUTION_MM);
        let Some(ProceduralCurveDefinition::Intersection { context, .. }) = index
            .procedural_curves(procedural_id.as_str(), cadmpeg_ir::index::StandardIndex)
            .map(cadmpeg_ir::geometry::ProceduralCurve::definition)
        else {
            continue;
        };
        for (side, support) in context.sides().iter().enumerate() {
            let (Some(surface), Some(pcurve)) = (&support.surface, &support.pcurve) else {
                continue;
            };
            let PcurveGeometry::Nurbs { nurbs: rows } = &pcurve.geometry else {
                continue;
            };
            if rows.control_points().len() != samples.len() || !selected((procedural_id, side)) {
                continue;
            }
            let widened_tolerance =
                blend_spine_cache_fit_tolerance_with_index(index, surface, fit_tolerance);
            if widened_tolerance <= fit_tolerance {
                continue;
            }
            let Some(surface) = index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex)
            else {
                continue;
            };
            lanes.push(SpineLane {
                procedural_id,
                side,
                surface,
                pcurve: &pcurve.geometry,
                rows,
                points: samples.points(),
                fit_tolerance,
                widened_tolerance,
            });
        }
    }
    lanes
}

fn edit_support_lanes(
    ir: &mut CadIr,
    lanes: impl IntoIterator<Item = StatedLane>,
    edit: impl Fn(
        &mut cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext,
        usize,
        PcurveGeometry,
    ),
) {
    let mut by_construction = BTreeMap::<ProceduralCurveId, Vec<(usize, PcurveGeometry)>>::new();
    for (procedural_id, side, lane) in lanes {
        by_construction
            .entry(procedural_id)
            .or_default()
            .push((side, lane));
    }
    if by_construction.is_empty() {
        return;
    }
    for procedural in &mut ir.geometry.procedural_curves {
        let Some(lanes) = by_construction.remove(&procedural.id) else {
            continue;
        };
        if let Some(context) = procedural.intersection_context_mut() {
            for (side, lane) in lanes {
                edit(context, side, lane);
            }
        }
    }
}

/// Invalidate support lanes that disagree with their surface and retain
/// endpoint witnesses only for lanes whose complete sample set was evaluated.
/// The surviving endpoint witnesses and work status of one lane-validation pass.
pub struct SupportUvValidationResult {
    /// Endpoint witnesses certified by the lanes that validated.
    pub endpoint_witnesses: EndpointWitnesses,
    /// Whether a lane stopped at its geometry work cap.
    pub lane_geometry_exhausted: bool,
}

/// Invalidate support lanes that disagree with their surface.
pub fn invalidate_inconsistent_support_uv_with_validated_lanes_and_status(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    pending: &[PendingExt11SupportUv],
    validated_lanes: &BTreeSet<(ProceduralCurveId, usize)>,
    support_budget: &WorkBudget,
    geometry_budget: &GeometryWorkBudget<'_>,
    lane_work: Option<SupportUvLaneWork>,
) -> Result<SupportUvValidationResult, cadmpeg_core::CodecError> {
    invalidate_inconsistent_support_uv_with_validated_lanes_and_status_with_workers(
        ctx,
        ir,
        pending,
        validated_lanes,
        support_budget,
        geometry_budget,
        (lane_work, cadmpeg_core::parallelism()),
    )
}

pub(crate) fn invalidate_inconsistent_support_uv_with_validated_lanes_and_status_with_workers(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    pending: &[PendingExt11SupportUv],
    validated_lanes: &BTreeSet<(ProceduralCurveId, usize)>,
    support_budget: &WorkBudget,
    geometry_budget: &GeometryWorkBudget<'_>,
    (lane_work, workers): (Option<SupportUvLaneWork>, usize),
) -> Result<SupportUvValidationResult, cadmpeg_core::CodecError> {
    if pending.is_empty() {
        return Ok(SupportUvValidationResult {
            endpoint_witnesses: BTreeMap::new(),
            lane_geometry_exhausted: false,
        });
    }
    let (invalid, endpoint_witnesses, lane_geometry_exhausted) = {
        struct InvalidateTask<'a> {
            procedural_id: &'a ProceduralCurveId,
            side: usize,
            owner: &'a CurveId,
            surface: &'a SurfaceId,
            geometry: &'a SurfaceGeometry,
            pcurve: &'a cadmpeg_ir::geometry::procedural_curves::SupportPcurve,
            parameter_range: [f64; 2],
            points: Vec<Point3>,
            parameters: Vec<f64>,
            tolerance: f64,
        }
        enum InvalidateOutcome {
            Invalid,
            Witness([Point3; 2]),
            Neither,
        }
        struct SpeculativeInvalidation {
            outcome: InvalidateOutcome,
            geometry_work: usize,
            geometry_exhausted: bool,
            geometry_allowance: usize,
            support_work: usize,
            support_exhausted: bool,
            blend_frames: super::blend::BlendSurfaceFrameCache,
        }
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        if workers > 1 && pending.len() >= 4 {
            index.warm_procedural();
        }
        let owners = ir.geometry.procedural_curve_owners();
        let mut invalid = Vec::new();
        let mut endpoint_witnesses: EndpointWitnesses = BTreeMap::new();
        let mut lane_geometry_exhausted = false;
        let validate_samples = |eval_ctx: &DecodeContext<'_>,
                                task: &InvalidateTask<'_>,
                                support_budget: &WorkBudget,
                                geometry_budget: &GeometryWorkBudget<'_>|
         -> Result<InvalidateOutcome, cadmpeg_core::CodecError> {
            let mut inconsistent = false;
            let mut fully_validated = true;
            let mut endpoints = [None, None];
            for (sample_index, (parameter, point)) in
                task.parameters.iter().zip(&task.points).enumerate()
            {
                if geometry_budget.exhausted() {
                    fully_validated = false;
                    break;
                }
                if !support_budget.charge() {
                    fully_validated = false;
                    break;
                }
                let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::pcurve_uv(
                        eval_ctx,
                        &task.pcurve.geometry,
                        *parameter,
                    ),
                )?)?
                else {
                    fully_validated = false;
                    continue;
                };
                let Some(actual) = decoded_surface_point_with_geometry_and_budget(
                    &index,
                    task.surface,
                    task.geometry,
                    uv.u,
                    uv.v,
                    0,
                    geometry_budget,
                )?
                else {
                    fully_validated = false;
                    break;
                };
                if sample_index == 0 {
                    endpoints[0] = Some(actual);
                }
                if sample_index + 1 == task.parameters.len() {
                    endpoints[1] = Some(actual);
                }
                if Point3::distance(actual, *point) > task.tolerance {
                    inconsistent = true;
                    fully_validated = false;
                    break;
                }
            }
            if inconsistent {
                Ok(InvalidateOutcome::Invalid)
            } else if fully_validated {
                if let [Some(first), Some(last)] = endpoints {
                    Ok(InvalidateOutcome::Witness([first, last]))
                } else {
                    Ok(InvalidateOutcome::Neither)
                }
            } else {
                Ok(InvalidateOutcome::Neither)
            }
        };
        let mut tasks = Vec::new();
        for (procedural_id, samples, fit_tolerance, _) in pending {
            let points = samples.points();
            let parameters = samples.parameters();
            let Some(procedural) =
                index.procedural_curves(procedural_id.as_str(), cadmpeg_ir::index::StandardIndex)
            else {
                continue;
            };
            let Some(owner) = owners.get(procedural.id.as_str()) else {
                continue;
            };
            let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
            else {
                continue;
            };
            for (side, support) in context.sides().iter().enumerate() {
                let (Some(surface), Some(pcurve)) = (&support.surface, &support.pcurve) else {
                    continue;
                };
                if constant_pcurve_contradicts_chart(&pcurve.geometry, &points) {
                    invalid.push((procedural_id.clone(), side));
                    continue;
                }
                if validated_lanes.contains(&(procedural_id.clone(), side)) {
                    continue;
                }
                let Some(geometry) = index
                    .surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex)
                    .map(|surface| &surface.geometry)
                else {
                    continue;
                };
                let tolerance =
                    blend_spine_cache_fit_tolerance_with_index(&index, surface, *fit_tolerance);
                tasks.push(InvalidateTask {
                    procedural_id,
                    side,
                    owner,
                    surface,
                    geometry,
                    pcurve,
                    parameter_range: context.parameter_range().endpoints(),
                    points: points.clone(),
                    parameters: parameters.clone(),
                    tolerance,
                });
            }
        }
        let mut record_outcome =
            |task: &InvalidateTask<'_>, outcome: InvalidateOutcome| match outcome {
                InvalidateOutcome::Invalid => {
                    invalid.push((task.procedural_id.clone(), task.side));
                }
                InvalidateOutcome::Witness(endpoints) => {
                    let key = (task.owner.clone(), task.surface.clone());
                    endpoint_witnesses.entry(key).or_default().push((
                        task.pcurve.geometry.clone(),
                        task.parameter_range,
                        endpoints,
                    ));
                }
                InvalidateOutcome::Neither => {}
            };
        let run_serial = |task: &InvalidateTask<'_>,
                          lane_geometry_exhausted: &mut bool|
         -> Result<InvalidateOutcome, cadmpeg_core::CodecError> {
            let parent_geometry_budget = geometry_budget;
            let lane_geometry_budget = match lane_work {
                Some(lane_work) => {
                    let Some(slice) = lane_work.admit(parent_geometry_budget) else {
                        *lane_geometry_exhausted = true;
                        return Ok(InvalidateOutcome::Neither);
                    };
                    Some(slice)
                }
                None => None,
            };
            let active_budget = lane_geometry_budget
                .as_ref()
                .unwrap_or(parent_geometry_budget);
            let outcome = validate_samples(ctx, task, support_budget, active_budget)?;
            if let Some(lane_geometry_budget) = &lane_geometry_budget {
                let parent_exhausted = parent_geometry_budget
                    .consume_child(lane_geometry_budget)
                    .is_err();
                let child_exhausted = lane_geometry_budget.exhausted();
                *lane_geometry_exhausted |= child_exhausted || parent_exhausted;
            }
            Ok(outcome)
        };
        let workers = workers.max(1);
        if tasks.len() >= 4 && workers > 1 {
            attempt_in_order_conflict_aware(
                (ctx, workers),
                &tasks,
                &mut BlendGrids::new(),
                || {
                    if geometry_budget.exhausted() || support_uv_budget_exhausted(support_budget) {
                        return None;
                    }
                    let geom_allowance = match lane_work {
                        Some(lw) => {
                            let slice = geometry_budget.slice_limit(lw.slice);
                            if geometry_budget.remaining() < slice {
                                return None;
                            }
                            slice
                        }
                        None => geometry_budget.remaining(),
                    };
                    geometry_budget
                        .frozen_blend_frame_cache()
                        .map(|frozen| (frozen, geom_allowance, support_budget.remaining()))
                },
                (
                    |task: &InvalidateTask<'_>| {
                        [
                            is_blend_surface_geometry(&index, task.geometry)
                                .then_some(task.surface),
                            None,
                        ]
                    },
                    |_: &BlendGrids, surface: &SurfaceId| {
                        geometry_budget
                            .blend_frame_cache()
                            .borrow()
                            .has_surface_warm(surface)
                    },
                ),
                |fork_ctx, (frozen, geom_allowance, support_allowance), _, task| {
                    let fork_geom = GeometryWorkBudget::forked(fork_ctx, *geom_allowance, frozen);
                    let fork_support = WorkBudget::new(*support_allowance);
                    let outcome =
                        validate_samples(fork_ctx, task, &fork_support, &fork_geom).ok()?;
                    Some(SpeculativeInvalidation {
                        outcome,
                        geometry_work: fork_geom.consumed(),
                        geometry_exhausted: fork_geom.exhausted(),
                        geometry_allowance: *geom_allowance,
                        support_work: fork_support.consumed(),
                        support_exhausted: fork_support.exhausted(),
                        blend_frames: fork_geom.into_blend_frame_fork()?,
                    })
                },
                |_, task, fork| {
                    if geometry_budget.exhausted() || support_uv_budget_exhausted(support_budget) {
                        return Ok(TakeOutcome::Committed);
                    }
                    let slice_limit = lane_work.map(|lw| geometry_budget.slice_limit(lw.slice));
                    let admitted = fork.filter(|fork| {
                        let spec = &fork.value;
                        !spec.support_exhausted
                            && support_budget.remaining() >= spec.support_work
                            && match slice_limit {
                                Some(slice) => {
                                    spec.geometry_allowance == slice
                                        && geometry_budget.remaining() >= slice
                                        && spec.geometry_work <= slice
                                }
                                None => {
                                    !spec.geometry_exhausted
                                        && geometry_budget.remaining() >= spec.geometry_work
                                }
                            }
                            && geometry_budget.admits_blend_frame_fork(&spec.blend_frames)
                            && ctx.commit_fork(fork)
                    });
                    match admitted {
                        Some(fork) => {
                            let spec = fork.value;
                            if spec.support_work > 0 {
                                let charged = support_budget.charge_by(spec.support_work);
                                debug_assert!(charged);
                            }
                            geometry_budget.absorb_blend_frame_fork(spec.blend_frames);
                            let parent_exhausted =
                                geometry_budget.consume_work(spec.geometry_work).is_err();
                            if slice_limit.is_some() {
                                lane_geometry_exhausted |=
                                    spec.geometry_exhausted || parent_exhausted;
                            }
                            record_outcome(task, spec.outcome);
                            Ok(TakeOutcome::Committed)
                        }
                        None => {
                            let outcome = run_serial(task, &mut lane_geometry_exhausted)?;
                            record_outcome(task, outcome);
                            Ok(TakeOutcome::ReplayedSerial)
                        }
                    }
                },
            )?;
        } else {
            for task in &tasks {
                if geometry_budget.exhausted() || support_uv_budget_exhausted(support_budget) {
                    continue;
                }
                let outcome = run_serial(task, &mut lane_geometry_exhausted)?;
                record_outcome(task, outcome);
            }
        }
        (invalid, endpoint_witnesses, lane_geometry_exhausted)
    };
    let mut positions = HashMap::with_capacity_and_hasher(
        ir.geometry.procedural_curves.len(),
        FastBuildHasher::default(),
    );
    if !invalid.is_empty() {
        for (position, procedural) in ir.geometry.procedural_curves.iter().enumerate() {
            positions
                .entry(procedural.id.as_str().to_owned())
                .or_insert(position);
        }
    }
    for (procedural_id, side) in invalid {
        let Some(procedural) = positions
            .get(procedural_id.as_str())
            .and_then(|&position| ir.geometry.procedural_curves.get_mut(position))
        else {
            continue;
        };
        let Some(context) = procedural.intersection_context_mut() else {
            continue;
        };

        context.set_unmapped_pcurve(side, None);
    }
    Ok(SupportUvValidationResult {
        endpoint_witnesses,
        lane_geometry_exhausted,
    })
}

fn pending_support_lanes_requiring_completion(
    ir: &CadIr,
    pending: &[PendingExt11SupportUv],
) -> usize {
    pending_sides_requiring_completion(ir, pending).len()
}

fn pending_sides_requiring_completion(
    ir: &CadIr,
    pending: &[PendingExt11SupportUv],
) -> Vec<((ProceduralCurveId, usize), usize)> {
    if pending.is_empty() {
        return Vec::new();
    }
    let samples: HashMap<&str, usize> = pending
        .iter()
        .map(|(procedural_id, samples, ..)| (procedural_id.as_str(), samples.len()))
        .collect();
    let mut sides = Vec::new();
    for procedural in &ir.geometry.procedural_curves {
        let Some(sample_count) = samples.get(procedural.id.as_str()) else {
            continue;
        };
        let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
        else {
            continue;
        };
        for (side, support) in context.sides().iter().enumerate() {
            if support.pcurve.is_none() {
                sides.push(((procedural.id.clone(), side), *sample_count));
            }
        }
    }
    sides
}

struct BlendFrameDependencyTracker<'d> {
    curves: Option<&'d HashSet<ProceduralCurveId, FastBuildHasher>>,
    geometry_dirty: bool,
    coupled_dirty: bool,
}

impl BlendFrameDependencyTracker<'_> {
    fn note_completed(&mut self, procedural_id: &ProceduralCurveId) {
        if self
            .curves
            .is_none_or(|curves| curves.contains(procedural_id))
        {
            self.geometry_dirty = true;
            self.coupled_dirty = true;
        }
    }

    fn flush_geometry(&mut self, budget: &GeometryWorkBudget<'_>) {
        if self.geometry_dirty {
            budget.clear_blend_frame_cache();
            self.geometry_dirty = false;
        }
    }

    fn flush_coupled(&mut self, budget: &GeometryWorkBudget<'_>) {
        if self.coupled_dirty {
            budget.clear_blend_frame_cache();
            self.coupled_dirty = false;
        }
    }
}

fn collect_blend_dependency_curves(
    ir: &CadIr,
) -> Option<HashSet<ProceduralCurveId, FastBuildHasher>> {
    use cadmpeg_ir::geometry::CurveGeometry;

    let records = TopologyRecords::new(&ir.geometry);

    let mut seen_curves: HashSet<&str, FastBuildHasher> =
        HashSet::with_hasher(FastBuildHasher::default());
    let mut seen_surfaces: HashSet<&str, FastBuildHasher> =
        HashSet::with_hasher(FastBuildHasher::default());
    let mut curve_queue: VecDeque<&CurveId> = VecDeque::new();
    let mut surface_queue: VecDeque<&SurfaceId> = VecDeque::new();
    let mut dependencies: HashSet<ProceduralCurveId, FastBuildHasher> =
        HashSet::with_hasher(FastBuildHasher::default());

    let mut blend_proc_surfaces: HashSet<&str, FastBuildHasher> =
        HashSet::with_hasher(FastBuildHasher::default());
    for procedural in &ir.geometry.procedural_surfaces {
        if let ProceduralSurfaceDefinition::Blend(blend) = procedural.definition() {
            blend_proc_surfaces.insert(procedural.id.as_str());
            if let Some(spine) = blend.spine() {
                if seen_curves.insert(spine.as_str()) {
                    curve_queue.push_back(spine);
                }
            }
            for support in blend.supports().iter().flatten() {
                if seen_surfaces.insert(support.surface.as_str()) {
                    surface_queue.push_back(&support.surface);
                }
            }
        }
    }
    let blend_surface_ids: HashSet<&str, FastBuildHasher> = ir
        .geometry
        .surfaces
        .iter()
        .filter_map(|surface| match &surface.geometry {
            SurfaceGeometry::Procedural { construction, .. }
                if blend_proc_surfaces.contains(construction.as_str()) =>
            {
                Some(surface.id.as_str())
            }
            _ => None,
        })
        .collect();
    for procedural in &ir.geometry.procedural_curves {
        if let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition() {
            if context.sides().iter().any(|side| {
                side.surface
                    .as_ref()
                    .is_some_and(|surface| blend_surface_ids.contains(surface.as_str()))
            }) {
                dependencies.insert(procedural.id.clone());
            }
        }
    }

    while !curve_queue.is_empty() || !surface_queue.is_empty() {
        while let Some(curve_id) = curve_queue.pop_front() {
            let Some(CurveGeometry::Procedural { construction, .. }) = records
                .curves(curve_id.as_str())
                .map(|curve| &curve.geometry)
            else {
                continue;
            };
            dependencies.insert(construction.clone());
            let definition = records
                .procedural_curves(construction.as_str())
                .map(cadmpeg_ir::geometry::ProceduralCurve::definition)?;
            match definition {
                ProceduralCurveDefinition::Intersection { context, .. } => {
                    for side in context.sides() {
                        if let Some(surface_id) = &side.surface {
                            if seen_surfaces.insert(surface_id.as_str()) {
                                surface_queue.push_back(surface_id);
                            }
                        }
                    }
                }
                ProceduralCurveDefinition::Replica { source, .. } => {
                    if seen_curves.insert(source.as_str()) {
                        curve_queue.push_back(source);
                    }
                }
                ProceduralCurveDefinition::Exact { .. } => {}
                _ => return None,
            }
        }
        while let Some(surface_id) = surface_queue.pop_front() {
            let Some(SurfaceGeometry::Procedural { construction, .. }) = records
                .surfaces(surface_id.as_str())
                .map(|surface| &surface.geometry)
            else {
                continue;
            };
            let definition = records
                .procedural_surfaces(construction.as_str())
                .map(cadmpeg_ir::geometry::ProceduralSurface::definition)?;
            match definition {
                ProceduralSurfaceDefinition::Blend(blend) => {
                    if let Some(spine) = blend.spine() {
                        if seen_curves.insert(spine.as_str()) {
                            curve_queue.push_back(spine);
                        }
                    }
                    for support in blend.supports().iter().flatten() {
                        if seen_surfaces.insert(support.surface.as_str()) {
                            surface_queue.push_back(&support.surface);
                        }
                    }
                }
                ProceduralSurfaceDefinition::Offset(offset) => {
                    if seen_surfaces.insert(offset.support().as_str()) {
                        surface_queue.push_back(offset.support());
                    }
                }
                ProceduralSurfaceDefinition::LinearSweep(sweep) => {
                    if seen_curves.insert(sweep.directrix().as_str()) {
                        curve_queue.push_back(sweep.directrix());
                    }
                }
                ProceduralSurfaceDefinition::AxisRevolution(revolution) => {
                    if seen_curves.insert(revolution.directrix().as_str()) {
                        curve_queue.push_back(revolution.directrix());
                    }
                }
                _ => return None,
            }
        }
    }

    Some(dependencies)
}

struct SupportUvAttempts<'inputs, 'd> {
    pending: &'inputs [PendingExt11SupportUv],
    failed_attempts: &'inputs mut BTreeMap<(ProceduralCurveId, usize), FailedLaneAttempt>,
    failed_coupled_attempts: &'inputs mut BTreeMap<
        ProceduralCurveId,
        [Option<cadmpeg_ir::geometry::procedural_curves::SupportPcurve>; 2],
    >,
    endpoint_witnesses: &'inputs mut EndpointWitnesses,
    raises: &'inputs CompletionLedger,
    blend_tracker: &'inputs mut BlendFrameDependencyTracker<'d>,
    lane_work: (SupportUvLaneWork, SupportUvLaneWork),
    read_opposite_lane: bool,
    deferred: &'inputs mut bool,
    workers: usize,
}

fn complete_support_uv_wave(
    ir: &mut CadIr,
    support_uv_attempts: SupportUvAttempts<'_, '_>,
    support_budget: &WorkBudget,
    geometry_budget: &GeometryWorkBudget<'_>,
    coupled_support_budget: &WorkBudget,
    coupled_geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let SupportUvAttempts {
        pending,
        failed_attempts,
        failed_coupled_attempts,
        endpoint_witnesses,
        raises,
        blend_tracker: _,
        lane_work: (lane_work, coupled_lane_work),
        read_opposite_lane,
        deferred,
        workers,
    } = support_uv_attempts;

    let mut lane_geometry_exhausted = false;
    let geometry_exhausted = geometry_budget.exhausted();
    if !support_uv_budget_exhausted(support_budget) && !geometry_exhausted {
        let model_index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        if workers > 1 && pending.len() >= 4 {
            model_index.warm_procedural();
        }
        let owners = ir.geometry.procedural_curve_owners();
        let mut tasks = Vec::new();
        for (procedural_id, samples, fit_tolerance, serialized) in pending {
            let Some(procedural) = model_index
                .procedural_curves(procedural_id.as_str(), cadmpeg_ir::index::StandardIndex)
            else {
                continue;
            };
            let Some(owner) = owners.get(procedural.id.as_str()) else {
                continue;
            };
            let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
            else {
                continue;
            };
            for side in 0..2 {
                if context.sides()[side].pcurve.is_some() {
                    continue;
                }
                let Some(surface_id) = &context.sides()[side].surface else {
                    continue;
                };
                if !read_opposite_lane
                    && blend_side_waits_for_opposite_lane(&model_index, context.sides(), side)
                {
                    *deferred = true;
                    continue;
                }
                let source_pcurve = context.sides()[1 - side].pcurve.as_ref().filter(|pcurve| {
                    read_opposite_lane && !pcurve_holds_null_parameter(&pcurve.geometry)
                });
                let spine_lanes = complete_blend_spine_lane_sides(&model_index, surface_id);
                let Some(surface) =
                    model_index.surfaces(surface_id.as_str(), cadmpeg_ir::index::StandardIndex)
                else {
                    continue;
                };
                let task = LaneTask {
                    procedural_id,
                    samples,
                    fit_tolerance: fit_tolerance.max(LINEAR_RESOLUTION_MM),
                    serialized,
                    side,
                    owner,
                    sides: context.sides(),
                    surface_id,
                    surface,
                    source_pcurve,
                    spine_lanes,
                };
                if !task.failed_before(failed_attempts) {
                    tasks.push(task);
                }
            }
        }
        let wave = WaveModel {
            ir,
            index: &model_index,
            edges_by_curve: std::sync::OnceLock::new(),
        };
        let mut sinks = WaveSinks {
            failed_attempts: &mut *failed_attempts,
            endpoint_witnesses: &mut *endpoint_witnesses,
            raises,
            replacements: Vec::new(),
            lane_geometry_exhausted: false,
        };
        complete_lane_tasks(
            &wave,
            &tasks,
            (support_budget, geometry_budget, lane_work),
            workers,
            &mut sinks,
        )?;
        lane_geometry_exhausted |= sinks.lane_geometry_exhausted;
        let replacements = sinks.replacements;
        drop(tasks);
        drop(wave);
        drop(model_index);
        let cache_backed_constructions = cache_backed_constructions(ir);
        if !replacements.is_empty() {
            let mut procedural_indices = HashMap::with_capacity_and_hasher(
                ir.geometry.procedural_curves.len(),
                FastBuildHasher::default(),
            );
            for (index, procedural) in ir.geometry.procedural_curves.iter().enumerate() {
                procedural_indices.insert(procedural.id.as_str().to_owned(), index);
            }
            for (procedural_id, side, pcurve, effective_fit_tolerance, off_edge_boundary) in
                replacements
            {
                let Some(&index) = procedural_indices.get(procedural_id.as_str()) else {
                    continue;
                };
                let procedural = &mut ir.geometry.procedural_curves[index];
                let completed = procedural.edit_definition(|definition| {
                    let ProceduralCurveDefinition::Intersection { context, .. } = definition else {
                        return false;
                    };
                    if context.sides()[side].pcurve.is_none() {
                        context.set_unmapped_pcurve(side, Some(pcurve));
                        true
                    } else {
                        false
                    }
                });
                if completed {
                    raises.note_chart_completed(&procedural.id, side);
                    support_uv_attempts
                        .blend_tracker
                        .note_completed(&procedural.id);
                }
                if completed && off_edge_boundary {
                    raises.note_off_edge_boundary(&procedural.id, side);
                }
                if completed && cache_backed_constructions.contains(&procedural.id) {
                    raises.require(&procedural.id, effective_fit_tolerance);
                }
            }
        }
    }
    let coupled_geometry_exhausted = coupled_geometry_budget.exhausted();
    if !coupled_geometry_exhausted {
        support_uv_attempts
            .blend_tracker
            .flush_coupled(coupled_geometry_budget);
        lane_geometry_exhausted |= complete_coupled_support_uv_tracking(
            (!read_opposite_lane, ir, pending),
            (
                coupled_support_budget,
                coupled_geometry_budget,
                coupled_lane_work,
            ),
            workers,
            failed_coupled_attempts,
            (endpoint_witnesses, raises),
            |procedural_id| {
                support_uv_attempts
                    .blend_tracker
                    .note_completed(procedural_id);
            },
        )?;
    }
    Ok(lane_geometry_exhausted)
}

#[cfg(test)]
const SPECULATIVE_LANES_PER_WORKER: usize = 32;

struct WaveModel<'w, 'i> {
    ir: &'w CadIr,
    index: &'w cadmpeg_ir::index::ModelIndex<'i>,
    edges_by_curve: std::sync::OnceLock<HashMap<&'w CurveId, Vec<usize>, FastBuildHasher>>,
}

impl<'w> WaveModel<'w, '_> {
    fn edges_by_curve(&self) -> &HashMap<&'w CurveId, Vec<usize>, FastBuildHasher> {
        self.edges_by_curve
            .get_or_init(|| super::pcurves::edge_indices_by_curve(self.ir))
    }
}

struct LaneTask<'t> {
    procedural_id: &'t ProceduralCurveId,
    samples: &'t ChartSamples,
    fit_tolerance: f64,
    serialized: &'t SerializedSupportUv,
    side: usize,
    owner: &'t CurveId,
    sides: &'t [cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide; 2],
    surface_id: &'t SurfaceId,
    surface: &'t cadmpeg_ir::geometry::Surface,
    source_pcurve: Option<&'t cadmpeg_ir::geometry::procedural_curves::SupportPcurve>,
    spine_lanes: usize,
}

impl LaneTask<'_> {
    fn failed_attempt(&self) -> FailedLaneAttempt {
        FailedLaneAttempt {
            opposite: self.source_pcurve.map(|pcurve| pcurve.geometry.clone()),
            spine_lanes: self.spine_lanes,
        }
    }

    fn failed_before(
        &self,
        failed_attempts: &BTreeMap<(ProceduralCurveId, usize), FailedLaneAttempt>,
    ) -> bool {
        failed_attempts
            .get(&(self.procedural_id.clone(), self.side))
            .is_some_and(|previous| {
                previous.opposite.as_ref() == self.source_pcurve.map(|pcurve| &pcurve.geometry)
                    && previous.spine_lanes == self.spine_lanes
            })
    }
}

type OppositeContact<'t> = (
    &'t SurfaceId,
    &'t PcurveGeometry,
    &'t SurfaceGeometry,
    &'t PcurveGeometry,
    usize,
);

pub(super) type BlendGrids = BTreeMap<SurfaceId, Option<Vec<(Point2, Point3)>>>;

pub(super) struct LaneGrids<'g> {
    wave: &'g BlendGrids,
    built: BlendGrids,
    reads: Vec<(SurfaceId, bool)>,
}

impl<'g> LaneGrids<'g> {
    pub(super) fn new(wave: &'g BlendGrids) -> Self {
        Self {
            wave,
            built: BlendGrids::new(),
            reads: Vec::new(),
        }
    }

    pub(super) fn contains(&mut self, surface: &SurfaceId) -> bool {
        if self.built.contains_key(surface) {
            return true;
        }
        let present = self.wave.contains_key(surface);
        self.reads.push((surface.clone(), present));
        present
    }

    pub(super) fn get(&self, surface: &SurfaceId) -> Option<&[(Point2, Point3)]> {
        self.built
            .get(surface)
            .or_else(|| self.wave.get(surface))
            .and_then(Option::as_deref)
    }

    pub(super) fn insert(&mut self, surface: SurfaceId, grid: Option<Vec<(Point2, Point3)>>) {
        self.built.insert(surface, grid);
    }

    pub(super) fn into_parts(self) -> (BlendGrids, Vec<(SurfaceId, bool)>) {
        (self.built, self.reads)
    }
}

enum LaneSolution {
    Solved {
        pcurve: PcurveGeometry,
        fit_tolerance: cadmpeg_ir::geometry::legacy_cache::FitTolerance,
        off_edge_boundary: bool,
        witness: Option<[Point3; 2]>,
    },
    Stopped(LaneAttemptStop),
    Route,
}

struct LaneWork {
    lane: usize,
    serialized: usize,
    exhausted: bool,
}

struct WaveSinks<'s> {
    failed_attempts: &'s mut BTreeMap<(ProceduralCurveId, usize), FailedLaneAttempt>,
    endpoint_witnesses: &'s mut EndpointWitnesses,
    raises: &'s CompletionLedger,
    replacements: Vec<(
        ProceduralCurveId,
        usize,
        PcurveGeometry,
        cadmpeg_ir::geometry::legacy_cache::FitTolerance,
        bool,
    )>,
    lane_geometry_exhausted: bool,
}

struct SpeculativeLane {
    solution: LaneSolution,
    work: LaneWork,
    support_work: usize,
    blend_frames: super::blend::BlendSurfaceFrameCache,
    grid_reads: Vec<(SurfaceId, bool)>,
    built_grids: BlendGrids,
}

pub(super) fn is_blend_surface(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
) -> bool {
    index
        .surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex)
        .is_some_and(|surface| is_blend_surface_geometry(index, &surface.geometry))
}

fn is_blend_surface_geometry(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    geometry: &SurfaceGeometry,
) -> bool {
    match geometry {
        SurfaceGeometry::Procedural { construction, .. } => index
            .procedural_surfaces(construction.as_str(), cadmpeg_ir::index::StandardIndex)
            .is_some_and(|procedural| {
                matches!(
                    procedural.definition(),
                    ProceduralSurfaceDefinition::Blend(_)
                )
            }),
        SurfaceGeometry::Solved(_) => false,
    }
}

fn complete_lane_tasks(
    wave: &WaveModel<'_, '_>,
    tasks: &[LaneTask<'_>],
    (support_budget, parent, lane_work): (&WorkBudget, &GeometryWorkBudget<'_>, SupportUvLaneWork),
    workers: usize,
    sinks: &mut WaveSinks<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let slice = parent.slice_limit(lane_work.slice);
    attempt_in_order_conflict_aware(
        (parent.ctx, workers),
        tasks,
        &mut BlendGrids::new(),
        || {
            (!support_uv_budget_exhausted(support_budget) && parent.remaining() >= slice)
                .then(|| parent.frozen_blend_frame_cache())
                .flatten()
                .map(|frozen| (frozen, support_budget.remaining()))
        },
        (
            |task| {
                [
                    task.sides[0]
                        .surface
                        .as_ref()
                        .filter(|surface| is_blend_surface(wave.index, surface)),
                    task.sides[1]
                        .surface
                        .as_ref()
                        .filter(|surface| is_blend_surface(wave.index, surface)),
                ]
            },
            |grids, surface| {
                grids.contains_key(surface)
                    || parent
                        .blend_frame_cache()
                        .borrow()
                        .has_surface_warm(surface)
            },
        ),
        |ctx, (frozen, support_allowance), grids, task| {
            speculate_lane(wave, task, ctx, (*support_allowance, slice), frozen, grids)
        },
        |grids, task, fork| {
            if support_uv_budget_exhausted(support_budget) {
                return Ok(TakeOutcome::Break);
            }
            if task.failed_before(sinks.failed_attempts) {
                return Ok(TakeOutcome::Committed);
            }
            let admitted = fork.filter(|fork| {
                let lane = &fork.value;
                parent.remaining() >= slice
                    && support_budget.remaining() >= lane.support_work
                    && parent.admits_blend_frame_fork(&lane.blend_frames)
                    && lane
                        .grid_reads
                        .iter()
                        .all(|(surface, present)| grids.contains_key(surface) == *present)
                    && parent.ctx.commit_fork(fork)
            });
            let Some(fork) = admitted else {
                complete_lane_task(
                    wave,
                    task,
                    (support_budget, parent, lane_work),
                    grids,
                    sinks,
                )?;
                return Ok(TakeOutcome::ReplayedSerial);
            };
            let lane = fork.value;
            if lane.support_work > 0 {
                let charged = support_budget.charge_by(lane.support_work);
                debug_assert!(charged);
            }
            parent.absorb_blend_frame_fork(lane.blend_frames);
            grids.extend(lane.built_grids);
            commit_lane(task, lane.solution, &lane.work, parent, sinks);
            Ok(TakeOutcome::Committed)
        },
    )
}

#[cfg(test)]
pub(super) fn attempt_in_order<'t, T: Sync, B: Sync, R: Send>(
    (ctx, workers): (&DecodeContext<'_>, usize),
    tasks: &'t [T],
    grids: &mut BlendGrids,
    ahead: impl Fn() -> Option<B>,
    speculate: impl Fn(&DecodeContext<'_>, &B, &BlendGrids, &'t T) -> Option<R> + Sync,
    mut take: impl FnMut(
        &mut BlendGrids,
        &'t T,
        Option<Forked<R>>,
    ) -> Result<ControlFlow<()>, cadmpeg_core::CodecError>,
) -> Result<(), cadmpeg_core::CodecError> {
    let projections = super::geometry_work::projections::Projections::current();
    for batch in tasks.chunks(SPECULATIVE_LANES_PER_WORKER * workers.max(1)) {
        let batch_workers = workers.min(batch.len() / 2);
        let forks = match (batch_workers > 1 && batch.len() >= 8)
            .then(&ahead)
            .flatten()
        {
            Some(inputs) => {
                let batch_grids = &*grids;
                ctx.fork_each(batch_workers, batch, |fork, task| {
                    super::geometry_work::projections::Projections::scoped(
                        projections.as_ref(),
                        || speculate(fork, &inputs, batch_grids, task),
                    )
                })
            }
            None => Vec::new(),
        };
        let mut forks = forks.into_iter();
        for task in batch {
            if take(grids, task, forks.next())?.is_break() {
                return Ok(());
            }
        }
    }
    Ok(())
}

pub(super) enum TakeOutcome {
    Committed,
    ReplayedSerial,
    Break,
}

enum PrefetchedSlot<R> {
    Pending,
    Failed,
    Ready(Forked<R>),
}

fn newly_warmed_surfaces<'t>(
    surfaces: [Option<&'t SurfaceId>; 2],
    was_warm: [bool; 2],
    grids: &BlendGrids,
    is_warm: &impl Fn(&BlendGrids, &SurfaceId) -> bool,
) -> [Option<&'t SurfaceId>; 2] {
    [
        surfaces[0].filter(|surface| !was_warm[0] && is_warm(grids, surface)),
        surfaces[1].filter(|surface| !was_warm[1] && is_warm(grids, surface)),
    ]
}

fn invalidate_conflicting_prefetched<'t, T, R>(
    prefetched: &mut VecDeque<PrefetchedSlot<R>>,
    remaining_tasks: &'t [T],
    newly_warmed: [Option<&'t SurfaceId>; 2],
    conflict_surfaces: &impl Fn(&'t T) -> [Option<&'t SurfaceId>; 2],
) {
    if !newly_warmed.iter().any(Option::is_some) {
        return;
    }
    for (off, slot) in prefetched.iter_mut().enumerate() {
        if !matches!(slot, PrefetchedSlot::Ready(_)) {
            continue;
        }
        let Some(candidate) = remaining_tasks.get(off) else {
            break;
        };
        let surfaces = conflict_surfaces(candidate);
        let conflicts = surfaces.iter().flatten().any(|surface| {
            newly_warmed
                .iter()
                .flatten()
                .any(|warmed| warmed == surface)
        });
        if conflicts {
            *slot = PrefetchedSlot::Pending;
        }
    }
}

fn commit_conflict_aware_step<'t, T, R>(
    grids: &mut BlendGrids,
    (task, remaining): (&'t T, &'t [T]),
    prefetched: &mut VecDeque<PrefetchedSlot<R>>,
    fork_opt: Option<Forked<R>>,
    (conflict_surfaces, is_warm): (
        &impl Fn(&'t T) -> [Option<&'t SurfaceId>; 2],
        &impl Fn(&BlendGrids, &SurfaceId) -> bool,
    ),
    take: &mut impl FnMut(
        &mut BlendGrids,
        &'t T,
        Option<Forked<R>>,
    ) -> Result<TakeOutcome, cadmpeg_core::CodecError>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let surfaces = conflict_surfaces(task);
    let was_warm = [
        surfaces[0].is_some_and(|surface| is_warm(grids, surface)),
        surfaces[1].is_some_and(|surface| is_warm(grids, surface)),
    ];
    match take(grids, task, fork_opt)? {
        TakeOutcome::Break => Ok(false),
        TakeOutcome::Committed => Ok(true),
        TakeOutcome::ReplayedSerial => {
            let newly_warmed = newly_warmed_surfaces(surfaces, was_warm, grids, is_warm);
            invalidate_conflicting_prefetched(
                prefetched,
                remaining,
                newly_warmed,
                conflict_surfaces,
            );
            Ok(true)
        }
    }
}

pub(super) fn attempt_in_order_conflict_aware<'t, T: Sync, B: Sync, R: Send>(
    (ctx, workers): (&DecodeContext<'_>, usize),
    tasks: &'t [T],
    grids: &mut BlendGrids,
    ahead: impl Fn() -> Option<B>,
    (conflict_surfaces, is_warm): (
        impl Fn(&'t T) -> [Option<&'t SurfaceId>; 2],
        impl Fn(&BlendGrids, &SurfaceId) -> bool,
    ),
    speculate: impl Fn(&DecodeContext<'_>, &B, &BlendGrids, &'t T) -> Option<R> + Sync,
    take: impl FnMut(
        &mut BlendGrids,
        &'t T,
        Option<Forked<R>>,
    ) -> Result<TakeOutcome, cadmpeg_core::CodecError>,
) -> Result<(), cadmpeg_core::CodecError> {
    attempt_in_order_conflict_aware_with_speculation(
        ((ctx, workers), (8 * workers).max(32)),
        tasks,
        grids,
        ahead,
        ((conflict_surfaces, is_warm), (0, &|_| false)),
        speculate,
        take,
    )
}

pub(super) fn evaluate_in_order<'t, T: Sync, R: Send>(
    (tasks, workers): (&'t [T], usize),
    budget: &GeometryWorkBudget<'_>,
    blend_supports: impl Fn(&'t T) -> [Option<&'t SurfaceId>; 2],
    evaluate: impl Fn(&'t T, &GeometryWorkBudget<'_>) -> Result<R, cadmpeg_core::CodecError> + Sync,
) -> Result<Vec<R>, cadmpeg_core::CodecError> {
    let mut values = Vec::new();
    attempt_in_order_conflict_aware(
        (budget.ctx, workers.max(1)),
        tasks,
        &mut BlendGrids::new(),
        || {
            (!budget.exhausted())
                .then(|| budget.frozen_blend_frame_cache())
                .flatten()
                .map(|frozen| (frozen, budget.remaining()))
        },
        (blend_supports, |_, surface| {
            budget
                .blend_frame_cache()
                .borrow()
                .has_surface_warm(surface)
        }),
        |ctx, (frozen, allowance), _, task| {
            let work = GeometryWorkBudget::forked(ctx, *allowance, frozen);
            let value = evaluate(task, &work).ok()?;
            if work.exhausted() {
                return None;
            }
            Some((value, work.consumed(), work.into_blend_frame_fork()?))
        },
        |_, task, fork| {
            let accepted = fork.filter(|fork| {
                let (_, work, frames) = &fork.value;
                !budget.exhausted()
                    && budget.remaining() >= *work
                    && budget.admits_blend_frame_fork(frames)
                    && budget.ctx.commit_fork(fork)
            });
            let (value, outcome) = match accepted {
                Some(fork) => {
                    let (value, work, frames) = fork.value;
                    budget.absorb_blend_frame_fork(frames);
                    let charged = budget.consume_work(work);
                    debug_assert!(charged.is_ok());
                    (value, TakeOutcome::Committed)
                }
                None => (evaluate(task, budget)?, TakeOutcome::ReplayedSerial),
            };
            values.push(value);
            Ok(outcome)
        },
    )?;
    Ok(values)
}

pub(super) fn attempt_in_order_conflict_aware_with_speculation<'t, T: Sync, B: Sync, R: Send>(
    ((ctx, workers), launch_cap): ((&DecodeContext<'_>, usize), usize),
    tasks: &'t [T],
    grids: &mut BlendGrids,
    ahead: impl Fn() -> Option<B>,
    ((conflict_surfaces, is_warm), (speculate_shift, defer_speculative)): (
        (
            impl Fn(&'t T) -> [Option<&'t SurfaceId>; 2],
            impl Fn(&BlendGrids, &SurfaceId) -> bool,
        ),
        (usize, &impl Fn(&'t T) -> bool),
    ),
    speculate: impl Fn(&DecodeContext<'_>, &B, &BlendGrids, &'t T) -> Option<R> + Sync,
    mut take: impl FnMut(
        &mut BlendGrids,
        &'t T,
        Option<Forked<R>>,
    ) -> Result<TakeOutcome, cadmpeg_core::CodecError>,
) -> Result<(), cadmpeg_core::CodecError> {
    if workers <= 1 || tasks.len() <= 1 {
        for task in tasks {
            if matches!(take(grids, task, None)?, TakeOutcome::Break) {
                return Ok(());
            }
        }
        return Ok(());
    }
    let launch_cap = launch_cap.max(workers).max(16);
    let window = launch_cap.max((32 * workers).max(64));
    let projections = super::geometry_work::projections::Projections::current();
    let mut cursor = 0usize;
    let mut prefetched: VecDeque<PrefetchedSlot<R>> = VecDeque::with_capacity(window);
    let mut unwarmed: HashSet<&SurfaceId, FastBuildHasher> =
        HashSet::with_hasher(FastBuildHasher::default());

    while cursor < tasks.len() {
        while matches!(prefetched.front(), Some(PrefetchedSlot::Ready(_))) {
            let fork_opt = match prefetched.pop_front() {
                Some(PrefetchedSlot::Ready(fork)) => Some(fork),
                _ => None,
            };
            if !commit_conflict_aware_step(
                grids,
                (&tasks[cursor], &tasks[cursor + 1..]),
                &mut prefetched,
                fork_opt,
                (&conflict_surfaces, &is_warm),
                &mut take,
            )? {
                return Ok(());
            }
            cursor += 1;
        }
        if cursor >= tasks.len() {
            break;
        }
        let Some(inputs) = ahead() else {
            prefetched.pop_front();
            if !commit_conflict_aware_step(
                grids,
                (&tasks[cursor], &tasks[cursor + 1..]),
                &mut prefetched,
                None,
                (&conflict_surfaces, &is_warm),
                &mut take,
            )? {
                return Ok(());
            }
            cursor += 1;
            continue;
        };

        let max_off = window.min(tasks.len() - cursor);
        let mut launch = Vec::new();
        let mut claimed_cold: HashSet<&SurfaceId, FastBuildHasher> =
            HashSet::with_hasher(FastBuildHasher::default());
        launch.push(0);
        for surface in conflict_surfaces(&tasks[cursor]).into_iter().flatten() {
            if !is_warm(grids, surface) && !unwarmed.contains(surface) {
                claimed_cold.insert(surface);
            }
        }
        if max_off > 1 {
            let span = max_off - 1;
            let stride = (span / 16).max(1);
            let start = (speculate_shift % 16)
                .checked_mul(stride)
                .map_or(0, |offset| offset % span);
            for k in 0..span {
                let off = 1 + (start + k) % span;
                if launch.len() >= launch_cap {
                    break;
                }
                if matches!(prefetched.get(off), Some(PrefetchedSlot::Ready(_))) {
                    continue;
                }
                if defer_speculative(&tasks[cursor + off]) {
                    continue;
                }
                let surfaces = conflict_surfaces(&tasks[cursor + off]);
                let mut conflict = false;
                for surface in surfaces.into_iter().flatten() {
                    if !is_warm(grids, surface)
                        && !unwarmed.contains(surface)
                        && claimed_cold.contains(surface)
                    {
                        conflict = true;
                        break;
                    }
                }
                if conflict {
                    continue;
                }
                for surface in surfaces.into_iter().flatten() {
                    if !is_warm(grids, surface) && !unwarmed.contains(surface) {
                        claimed_cold.insert(surface);
                    }
                }
                launch.push(off);
            }
        }

        if launch.len() < 2 {
            let checked = conflict_surfaces(&tasks[cursor]);
            prefetched.pop_front();
            if !commit_conflict_aware_step(
                grids,
                (&tasks[cursor], &tasks[cursor + 1..]),
                &mut prefetched,
                None,
                (&conflict_surfaces, &is_warm),
                &mut take,
            )? {
                return Ok(());
            }
            for surface in checked.into_iter().flatten() {
                if !is_warm(grids, surface) {
                    unwarmed.insert(surface);
                }
            }
            cursor += 1;
            continue;
        }

        let batch_grids = &*grids;
        let forks = ctx.fork_each_with(
            cadmpeg_core::decode::ForkOptions {
                workers: workers.min(launch.len()),
                max_inflight_weight: None,
            },
            &launch,
            |&off| {
                let mut weight = 0_u64;
                for surface in conflict_surfaces(&tasks[cursor + off])
                    .into_iter()
                    .flatten()
                {
                    weight += if is_warm(batch_grids, surface) { 1 } else { 2 };
                }
                weight
            },
            |fork, &off| {
                super::geometry_work::projections::Projections::scoped(projections.as_ref(), || {
                    speculate(fork, &inputs, batch_grids, &tasks[cursor + off])
                })
            },
        );
        if forks.is_empty() {
            prefetched.pop_front();
            if !commit_conflict_aware_step(
                grids,
                (&tasks[cursor], &tasks[cursor + 1..]),
                &mut prefetched,
                None,
                (&conflict_surfaces, &is_warm),
                &mut take,
            )? {
                return Ok(());
            }
            cursor += 1;
            continue;
        }
        let fork_count = forks.len();
        for (&off, fork) in launch.iter().zip(forks) {
            while prefetched.len() <= off {
                prefetched.push_back(PrefetchedSlot::Pending);
            }
            prefetched[off] = PrefetchedSlot::Ready(fork);
        }
        if fork_count < launch.len() {
            let failed_off = launch[fork_count];
            while prefetched.len() <= failed_off {
                prefetched.push_back(PrefetchedSlot::Pending);
            }
            prefetched[failed_off] = PrefetchedSlot::Failed;
        }
    }
    Ok(())
}

fn speculate_lane(
    wave: &WaveModel<'_, '_>,
    task: &LaneTask<'_>,
    ctx: &DecodeContext<'_>,
    (support_allowance, slice): (usize, usize),
    frozen: &std::sync::Arc<super::blend::BlendSurfaceFrameCache>,
    grids: &BlendGrids,
) -> Option<SpeculativeLane> {
    let opposite_contact = lane_opposite_contact(wave.index, task, ctx).ok()?;
    let support = WorkBudget::new(support_allowance);
    let lane = GeometryWorkBudget::forked(ctx, slice, frozen);
    let serialized = GeometryWorkBudget::from_context(ctx, slice);
    let mut lane_grids = LaneGrids::new(grids);
    let solution = attempt_support_uv_lane(
        wave,
        task,
        opposite_contact,
        (&support, &lane, &serialized),
        &mut lane_grids,
    )
    .ok()?;
    if support.exhausted() {
        return None;
    }
    let work = LaneWork {
        lane: lane.consumed(),
        serialized: serialized.consumed(),
        exhausted: lane.exhausted(),
    };
    drop(serialized);
    let (built, reads) = lane_grids.into_parts();
    Some(SpeculativeLane {
        solution,
        work,
        support_work: support.consumed(),
        blend_frames: lane.into_blend_frame_fork()?,
        grid_reads: reads,
        built_grids: built,
    })
}

fn complete_lane_task(
    wave: &WaveModel<'_, '_>,
    task: &LaneTask<'_>,
    (support_budget, parent, lane_work): (&WorkBudget, &GeometryWorkBudget<'_>, SupportUvLaneWork),
    grids: &mut BlendGrids,
    sinks: &mut WaveSinks<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let opposite_contact = lane_opposite_contact(wave.index, task, parent.ctx)?;
    let Some(lane) = lane_work.admit(parent) else {
        sinks.lane_geometry_exhausted = true;
        sinks
            .raises
            .note_attempt(task.procedural_id, task.side, LaneAttemptStop::Budget);
        return Ok(());
    };
    let serialized = parent.isolated_slice(lane_work.slice);
    let mut lane_grids = LaneGrids::new(grids);
    let solution = attempt_support_uv_lane(
        wave,
        task,
        opposite_contact,
        (support_budget, &lane, &serialized),
        &mut lane_grids,
    )?;
    let work = LaneWork {
        lane: lane.consumed(),
        serialized: serialized.consumed(),
        exhausted: lane.exhausted(),
    };
    drop((lane, serialized));
    grids.extend(lane_grids.into_parts().0);
    commit_lane(task, solution, &work, parent, sinks);
    Ok(())
}

fn lane_opposite_contact<'t>(
    index: &'t cadmpeg_ir::index::ModelIndex<'_>,
    task: &LaneTask<'t>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<OppositeContact<'t>>, ResourceLimit> {
    let Some((other_surface, other_pcurve)) = task.sides[1 - task.side]
        .surface
        .as_ref()
        .zip(task.source_pcurve)
    else {
        return Ok(None);
    };
    let Some(other_geometry) = index
        .surfaces(other_surface.as_str(), cadmpeg_ir::index::StandardIndex)
        .map(|surface| &surface.geometry)
    else {
        return Ok(None);
    };
    let Some(CircularBlendDefinition {
        supports,
        spine,
        radius,
        ..
    }) = blend_surface_definition_with_index(index, task.surface_id)
    else {
        return Ok(None);
    };
    let mut selected = None;
    for (ordinal, candidate) in supports.into_iter().enumerate() {
        if parameterization_equivalent_surfaces_with_index(index, candidate, other_surface)?
            && selected.replace(ordinal).is_some()
        {
            return Ok(None);
        }
    }
    let Some(support_ordinal) = selected else {
        return Ok(None);
    };
    let Some(contact_pcurve) =
        spine_contact_pcurve_with_index(index, other_surface, spine, radius, 0, ctx)?
    else {
        return Ok(None);
    };
    Ok(Some((
        other_surface,
        &other_pcurve.geometry,
        other_geometry,
        contact_pcurve,
        support_ordinal,
    )))
}

fn attempt_support_uv_lane(
    wave: &WaveModel<'_, '_>,
    task: &LaneTask<'_>,
    other_contact: Option<OppositeContact<'_>>,
    (support_budget, geometry_budget, serialized_geometry_budget): (
        &WorkBudget,
        &GeometryWorkBudget<'_>,
        &GeometryWorkBudget<'_>,
    ),
    grids: &mut LaneGrids<'_>,
) -> Result<LaneSolution, cadmpeg_core::CodecError> {
    let model_index = wave.index;
    let ir = wave.ir;
    let &LaneTask {
        samples,
        serialized,
        side,
        owner,
        sides,
        surface_id,
        surface,
        source_pcurve,
        ..
    } = task;
    let points = &samples.points();
    let parameters = &samples.parameters();
    let fit_tolerance = &task.fit_tolerance;
    let source_chart_available = source_pcurve.is_some();
    let other_surface_id = sides[1 - side].surface.as_ref();
    let other_support_geometry = other_surface_id
        .and_then(|id| model_index.surfaces(id.as_str(), cadmpeg_ir::index::StandardIndex))
        .map(|surface| &surface.geometry);
    let linear_offset_surface = match &surface.geometry {
        SurfaceGeometry::Procedural { construction, .. } => model_index
            .procedural_surfaces(construction.as_str(), cadmpeg_ir::index::StandardIndex)
            .is_some_and(|procedural| match procedural.definition() {
                ProceduralSurfaceDefinition::Offset(matched_payload) => {
                    matched_payload.linear_support_extension() == Some(true)
                }
                _ => false,
            }),
        SurfaceGeometry::Solved(_) => false,
    };
    let effective_fit_tolerance =
        blend_spine_cache_fit_tolerance_with_index(model_index, surface_id, *fit_tolerance);
    let solve_tolerances: Vec<f64> = if *fit_tolerance < effective_fit_tolerance {
        vec![*fit_tolerance, effective_fit_tolerance]
    } else {
        vec![effective_fit_tolerance]
    };
    let mut serialized_contact_seeds = BlendContactSeedCache::default();
    let mut contact_seeds = BlendContactSeedCache::default();
    let below_last_tolerance = std::cell::Cell::new(false);
    let off_edge = match other_surface_id {
        Some(_) if blend_surface_definition_with_index(model_index, surface_id).is_some() => {
            chart_samples_off_edges(
                model_index,
                ir,
                owner,
                (parameters, points),
                effective_fit_tolerance,
                wave.edges_by_curve(),
            )?
        }
        _ => Vec::new(),
    };
    let stored_lane = |tolerance: f64| {
        validated_serialized_values_lane_with_budget(
            model_index,
            surface_id,
            points,
            tolerance,
            serialized.values[side].as_ref(),
            (serialized_geometry_budget, support_budget),
        )
        .map(|values| {
            values.map(|uv| SolvedLane {
                uv,
                certified: true,
                off_edge_boundaries: Vec::new(),
            })
        })
    };
    let mut solve_lane = |solve_tolerances: &[f64]| -> Result<
        Result<SolvedLane, LaneAttemptStop>,
        cadmpeg_core::CodecError,
    > {
        let mut uv = Vec::new();
        let mut all_parameters_certified = true;
        let mut off_edge_boundaries = Vec::new();
        for (point_index, point) in points.iter().enumerate() {
            if !support_budget.charge() {
                return Ok(Err(LaneAttemptStop::Budget));
            }
            let serialized_seeds = serialized_support_uv_seed_candidates(
                model_index,
                &surface.geometry,
                serialized,
                side,
                point_index,
            );
            let continuation_seed = uv.last().copied();
            let retained_pcurve_seed = pcurve_control_point_seed(
                sides[side].pcurve.as_ref().map(|pcurve| &pcurve.geometry),
                point_index,
            );
            let opposite_lane_seed =
                source_pcurve
                    .zip(other_support_geometry)
                    .and_then(|(pcurve, opposite)| {
                        opposite_lane_seed(
                            model_index,
                            (&surface.geometry, opposite),
                            &pcurve.geometry,
                            (point_index, points.len()),
                        )
                    });
            let seed_candidates = ordered_support_uv_seed_candidates(
                serialized_seeds,
                opposite_lane_seed,
                retained_pcurve_seed,
                continuation_seed,
                linear_offset_surface,
            )
            .into_iter()
            .filter_map(|(seed, origin)| seed.map(|seed| (Some(seed), origin)))
            .chain([(None, SeedOrigin::Decoded)])
            .collect::<Vec<_>>();
            let mut solved = None;
            let lane_geometry_budget = geometry_budget;
            'tolerances: for (pass, &solve_tolerance) in solve_tolerances.iter().enumerate() {
                let pass_geometry_budget =
                    solve_pass_slice(lane_geometry_budget, pass, solve_tolerances.len());
                let geometry_budget = pass_geometry_budget
                    .as_ref()
                    .unwrap_or(lane_geometry_budget);
                for &(seed, origin) in &seed_candidates {
                    let (geometry_budget, contact_seeds) = match origin {
                        SeedOrigin::Serialized => {
                            (serialized_geometry_budget, &mut serialized_contact_seeds)
                        }
                        SeedOrigin::Decoded => (geometry_budget, &mut contact_seeds),
                    };
                    let sample_parameter = parameters[point_index];
                    let candidate = match &surface.geometry {
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                            if let Some(seed) = seed {
                                let tight = if origin == SeedOrigin::Decoded
                                    && solve_tolerance > LINEAR_RESOLUTION_MM
                                {
                                    fit_nurbs_surface_parameter_locally(
                                        geometry_budget.ctx,
                                        nurbs,
                                        *point,
                                        Some(seed),
                                        LINEAR_RESOLUTION_MM,
                                        geometry_budget,
                                    )?
                                } else {
                                    None
                                };
                                let fitted = match tight {
                                    Some(parameters) => Some(parameters),
                                    None => fit_nurbs_surface_parameter_locally(
                                        geometry_budget.ctx,
                                        nurbs,
                                        *point,
                                        Some(seed),
                                        solve_tolerance,
                                        geometry_budget,
                                    )?,
                                };
                                fitted.map(|parameters| (parameters.get(), true))
                            } else {
                                unseeded_nurbs_surface_parameters_with_index_and_budget(
                                    model_index,
                                    surface_id,
                                    &surface.geometry,
                                    nurbs,
                                    *point,
                                    solve_tolerance,
                                    geometry_budget,
                                )?
                                .map(|parameters| (parameters, true))
                            }
                        }
                        SurfaceGeometry::Procedural { .. } => {
                            let solve_blend_parameters = if source_chart_available {
                                blend_surface_parameters_for_fit_with_source_continuation_and_budget
                            } else {
                                blend_surface_parameters_for_fit_with_grid_and_budget
                            };
                            let grid_section_domain = if source_chart_available {
                                BlendSectionDomain::SourceContinuation
                            } else {
                                BlendSectionDomain::Canonical
                            };
                            let mut parameters =
                                super::swept::swept_surface_parameters_with_index_and_budget(
                                    model_index,
                                    surface_id,
                                    *point,
                                    seed,
                                    solve_tolerance,
                                    geometry_budget,
                                )?;
                            if parameters.is_none() && source_chart_available {
                                if let Some((source_pcurve, source_surface)) =
                                    source_pcurve.zip(other_surface_id)
                                {
                                    parameters = blend_support_parameter_from_source_pcurve(
                                        model_index,
                                        &SourcePcurveSample {
                                            blend: source_surface,
                                            support: surface_id,
                                            source_pcurve: &source_pcurve.geometry,
                                            curve_parameter: sample_parameter,
                                        },
                                        BoundaryInverseTarget {
                                            point: *point,
                                            seed,
                                            tolerance: solve_tolerance,
                                        },
                                        contact_seeds,
                                        geometry_budget,
                                    )?;
                                }
                            }
                            if parameters.is_none() {
                                if let Some((
                                    other_surface,
                                    other_pcurve,
                                    other_geometry,
                                    contact_pcurve,
                                    support_ordinal,
                                )) = other_contact
                                {
                                    parameters = blend_boundary_parameter_from_contact_pcurve(
                                        model_index,
                                        &ContactCurveSample {
                                            support: other_surface,
                                            support_geometry: other_geometry,
                                            contact_pcurve,
                                            blend: surface_id,
                                            support_ordinal,
                                            support_pcurve: other_pcurve,
                                            curve_parameter: sample_parameter,
                                        },
                                        BoundaryInverseTarget {
                                            point: *point,
                                            seed,
                                            tolerance: solve_tolerance,
                                        },
                                        geometry_budget,
                                    )?;
                                }
                            }
                            if parameters.is_none() {
                                parameters =
                                    blend_surface_parameters_from_point_with_index_and_budget(
                                        model_index,
                                        surface_id,
                                        *point,
                                        seed,
                                        solve_tolerance,
                                        contact_seeds,
                                        geometry_budget,
                                    )?;
                            }
                            if parameters.is_none() {
                                if let Some(other_surface) = other_surface_id {
                                    parameters = blend_boundary_parameter_from_support_spine_with_index_and_budget(
                                    model_index, surface_id, other_surface, *point,
                                    seed, solve_tolerance, geometry_budget,
                                )?;
                                }
                            }
                            if parameters.is_none() {
                                parameters = if let Some(seed) = seed {
                                    refine_offset_surface_parameters_with_index_and_budget(
                                        model_index,
                                        surface_id,
                                        *point,
                                        seed,
                                        solve_tolerance,
                                        geometry_budget,
                                    )?
                                } else {
                                    offset_surface_parameters_with_tolerance_with_index_and_budget(
                                        model_index,
                                        surface_id,
                                        *point,
                                        None,
                                        Some(solve_tolerance),
                                        geometry_budget,
                                    )?
                                };
                            }
                            if parameters.is_none() {
                                parameters = solve_blend_parameters(
                                    model_index,
                                    surface_id,
                                    *point,
                                    seed,
                                    solve_tolerance,
                                    BlendParameterGrid::Disabled,
                                    geometry_budget,
                                )?;
                            }
                            if parameters.is_none() && seed.is_none() {
                                let mut uncached_grid = None;
                                if !grids.contains(surface_id) {
                                    let grid = blend_surface_parameter_grid_with_index_and_budget(
                                        model_index,
                                        surface_id,
                                        0,
                                        geometry_budget,
                                    )?;
                                    if !geometry_budget.exhausted()
                                        || lane_geometry_budget.exhausted()
                                    {
                                        grids.insert(surface_id.clone(), grid);
                                    } else {
                                        uncached_grid = grid;
                                    }
                                }
                                if let Some(grid) =
                                    grids.get(surface_id).or(uncached_grid.as_deref())
                                {
                                    parameters =
                                        blend_surface_parameters_from_grid_for_fit_and_budget(
                                            model_index,
                                            surface_id,
                                            *point,
                                            solve_tolerance,
                                            grid,
                                            grid_section_domain,
                                            geometry_budget,
                                        )?;
                                }
                            }
                            parameters.map(|parameters| (parameters, true))
                        }
                        geometry @ SurfaceGeometry::Solved(_) => {
                            analytic_surface_parameters(geometry, *point)
                                .map(|parameters| (Point2::from(parameters), false))
                        }
                    };
                    if candidate.is_some() {
                        solved = candidate;
                        if pass + 1 < solve_tolerances.len() {
                            below_last_tolerance.set(true);
                        }
                        break 'tolerances;
                    }
                }
            }
            if solved.is_none() && off_edge.get(point_index) == Some(&true) {
                if let Some(other_surface) = other_surface_id {
                    solved = blend_boundary_parameter_on_section_circle_with_index_and_budget(
                        model_index,
                        surface_id,
                        other_surface,
                        *point,
                        uv.last().copied(),
                        effective_fit_tolerance,
                        lane_geometry_budget,
                    )?
                    .map(|parameters| (parameters, true));
                    if solved.is_some() {
                        off_edge_boundaries.push(point_index);
                    }
                }
            }
            let Some((parameters, certified)) = solved else {
                return Ok(Err(if lane_geometry_budget.exhausted() {
                    LaneAttemptStop::Budget
                } else if point_index == 0 || point_index + 1 == points.len() {
                    LaneAttemptStop::Geometry(crate::xt::issue::LaneGeometryFailure::ChartEnd)
                } else {
                    LaneAttemptStop::Geometry(crate::xt::issue::LaneGeometryFailure::ChartInterior)
                }));
            };
            all_parameters_certified &= certified;

            uv.push(parameters);
        }
        Ok(Ok(SolvedLane {
            uv,
            certified: all_parameters_certified,
            off_edge_boundaries,
        }))
    };
    let uv = if let Some(lane) = stored_lane(*fit_tolerance)? {
        Ok(lane)
    } else {
        let solved = match solve_lane(&solve_tolerances)? {
            Ok(lane)
                if solve_tolerances.len() > 1
                    && below_last_tolerance.get()
                    && !lane_reaches_edge_vertices(
                        model_index,
                        ir,
                        (owner, surface_id, &surface.geometry),
                        &lane.uv,
                        effective_fit_tolerance,
                        wave.edges_by_curve(),
                        geometry_budget,
                    )? =>
            {
                match solve_lane(&[effective_fit_tolerance])? {
                    Ok(effective_lane) => Ok(effective_lane),
                    Err(_) => Ok(lane),
                }
            }
            lane => lane,
        };
        let stored = if solve_tolerances.len() > 1 {
            stored_lane(effective_fit_tolerance)?
        } else {
            None
        };
        match (solved, stored) {
            (Ok(lane), Some(stored)) => {
                let nearer = solved_lane_is_nearer(
                    model_index,
                    (surface_id, &surface.geometry),
                    points,
                    (&lane.uv, &stored.uv),
                    *fit_tolerance,
                    geometry_budget,
                )?;
                Ok(if nearer { lane } else { stored })
            }
            (Err(_), Some(stored)) => Ok(stored),
            (solved, None) => solved,
        }
    };
    let solution = match uv {
        Ok(lane) => solved_lane_solution(
            model_index,
            task,
            lane,
            effective_fit_tolerance,
            geometry_budget,
        )?,
        Err(stop) => LaneSolution::Stopped(stop),
    };
    geometry_budget.absorb_section_orders_assumed(serialized_geometry_budget);
    Ok(solution)
}

/// The number of periods from which on a solved parameter is a stray of the
/// solver: that far out, the whole periods cost the parameter its digits.
const STRAY_PERIODS: f64 = 1024.0;

/// Bring each sample of a solved lane that lies more than [`STRAY_PERIODS`]
/// periods out into the first period, and state whether there was one. A sample
/// keeps the rounding of its far value, so such a lane has to be compared with
/// its whole chart.
fn return_stray_samples(periods: [Option<f64>; 2], uv: &mut [Point2]) -> bool {
    let mut returned = false;
    for sample in uv {
        for (value, period) in [(&mut sample.u, periods[0]), (&mut sample.v, periods[1])] {
            let Some(period) = period.filter(|period| period.is_finite() && *period > 0.0) else {
                continue;
            };
            if !value.is_finite() || value.abs() <= period * STRAY_PERIODS {
                continue;
            }
            // The evaluation reads an angle through its sine and cosine. Whole
            // multiples of the rounded period would move the point.
            *value = if period == std::f64::consts::TAU {
                let (sine, cosine) = value.sin_cos();
                sine.atan2(cosine)
            } else {
                value.rem_euclid(period)
            };
            returned = true;
        }
    }
    returned
}

fn solved_lane_solution(
    model_index: &cadmpeg_ir::index::ModelIndex<'_>,
    task: &LaneTask<'_>,
    lane: SolvedLane,
    effective_fit_tolerance: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<LaneSolution, cadmpeg_core::CodecError> {
    let &LaneTask {
        samples,
        surface_id,
        surface,
        ..
    } = task;
    let points = &samples.points();
    let parameters = &samples.parameters();
    let SolvedLane {
        mut uv,
        certified: all_parameters_certified,
        off_edge_boundaries,
    } = lane;
    let periods = model_surface_periods(model_index, surface_id);
    let returned = return_stray_samples(periods, &mut uv);
    unwrap_lane(periods, &mut uv);
    let mut endpoint_values = [None, None];
    let reproduces_chart = if !support_uv_spans_chart(&uv, points) {
        false
    } else if all_parameters_certified && !returned {
        for (end, sample_uv) in endpoint_values.iter_mut().zip([uv.first(), uv.last()]) {
            if let Some(sample_uv) = sample_uv {
                *end = decoded_surface_point_with_geometry_and_budget(
                    model_index,
                    surface_id,
                    &surface.geometry,
                    sample_uv.u,
                    sample_uv.v,
                    0,
                    geometry_budget,
                )?;
            }
        }
        let mut certified_ends = endpoint_values;
        if off_edge_boundaries.first() == Some(&0) {
            certified_ends[0] = None;
        }
        if off_edge_boundaries.last() == points.len().checked_sub(1).as_ref() {
            certified_ends[1] = None;
        }
        certified_lane_ends_reproduce_chart(certified_ends, points, effective_fit_tolerance)
    } else {
        let mut reproduces = true;
        for (sample_index, (sample_uv, point)) in uv.iter().zip(points).enumerate() {
            let Some(actual) = decoded_surface_point_with_geometry_and_budget(
                model_index,
                surface_id,
                &surface.geometry,
                sample_uv.u,
                sample_uv.v,
                0,
                geometry_budget,
            )?
            else {
                reproduces = false;
                break;
            };
            if sample_index == 0 {
                endpoint_values[0] = Some(actual);
            }
            if sample_index + 1 == points.len() {
                endpoint_values[1] = Some(actual);
            }
            if Point3::distance(actual, *point) > effective_fit_tolerance
                && !off_edge_boundaries.contains(&sample_index)
            {
                reproduces = false;
                break;
            }
        }
        reproduces
    };
    let admitted_fit_tolerance =
        cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(effective_fit_tolerance).ok();
    let Some(fit_tolerance) = admitted_fit_tolerance.filter(|_| reproduces_chart) else {
        return Ok(LaneSolution::Route);
    };
    let pcurve = linear_pcurve_geometry(parameters, &uv, periods)?;
    let witness = match endpoint_values {
        [Some(first), Some(last)] => Some([first, last]),
        _ if all_parameters_certified && !returned => Some(samples.endpoints()),
        _ => None,
    };
    Ok(LaneSolution::Solved {
        pcurve,
        fit_tolerance,
        off_edge_boundary: !off_edge_boundaries.is_empty(),
        witness,
    })
}

fn commit_lane(
    task: &LaneTask<'_>,
    solution: LaneSolution,
    work: &LaneWork,
    parent: &GeometryWorkBudget<'_>,
    sinks: &mut WaveSinks<'_>,
) {
    let (procedural_id, side) = (task.procedural_id, task.side);
    let stop = match solution {
        LaneSolution::Stopped(stop) => Some(stop),
        LaneSolution::Solved {
            pcurve,
            fit_tolerance,
            off_edge_boundary,
            witness,
        } => {
            if let Some(witness) = witness {
                sinks
                    .endpoint_witnesses
                    .entry((task.owner.clone(), task.surface_id.clone()))
                    .or_default()
                    .push((pcurve.clone(), task.samples.parameter_range(), witness));
            }
            sinks.replacements.push((
                procedural_id.clone(),
                side,
                pcurve,
                fit_tolerance,
                off_edge_boundary,
            ));
            None
        }
        LaneSolution::Route => {
            sinks
                .failed_attempts
                .insert((procedural_id.clone(), side), task.failed_attempt());
            sinks.raises.note_attempt(
                procedural_id,
                side,
                LaneAttemptStop::Geometry(crate::xt::issue::LaneGeometryFailure::Route),
            );
            None
        }
    };
    let lane = parent.consume_work(work.lane);
    let serialized = parent.consume_work(work.serialized);
    let parent_exhausted = lane.is_err() || serialized.is_err();
    sinks.lane_geometry_exhausted |= work.exhausted || parent_exhausted;
    if let Some(stop) = stop {
        sinks.raises.note_attempt(
            procedural_id,
            side,
            if parent_exhausted {
                LaneAttemptStop::Budget
            } else {
                stop
            },
        );
        sinks
            .failed_attempts
            .insert((procedural_id.clone(), side), task.failed_attempt());
    } else if work.exhausted || parent_exhausted {
        sinks
            .raises
            .note_attempt(procedural_id, side, LaneAttemptStop::Budget);
    }
}

fn cache_backed_constructions(ir: &CadIr) -> BTreeSet<ProceduralCurveId> {
    ir.geometry
        .curves
        .iter()
        .filter(|curve| curve.geometry.solved_cache().is_some())
        .filter_map(|curve| curve.geometry.procedural_construction().cloned())
        .collect()
}

fn solve_pass_slice<'b>(
    lane: &'b GeometryWorkBudget<'_>,
    pass: usize,
    passes: usize,
) -> Option<GeometryWorkBudget<'b>> {
    (pass + 1 < passes).then(|| {
        lane.remaining()
            .checked_sub(EFFECTIVE_TOLERANCE_PASS_RESERVE_WORK)
            .map_or_else(|| lane.charging_slice(0), |work| lane.charging_slice(work))
    })
}

fn lane_reaches_edge_vertices(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    ir: &CadIr,
    support: (&CurveId, &SurfaceId, &SurfaceGeometry),
    lane: &[Point2],
    fit_tolerance: f64,
    edges_by_curve: &HashMap<&CurveId, Vec<usize>, FastBuildHasher>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let (owner, surface, geometry) = support;
    let Some([edge_index]) = edges_by_curve.get(owner).map(Vec::as_slice) else {
        return Ok(true);
    };
    let Some(edge) = ir.geometry.edges.get(*edge_index) else {
        return Ok(true);
    };
    let Some((edge_ends, allowance)) = pcurve_edge_endpoint_contract_with_index(index, &edge.id)?
    else {
        return Ok(true);
    };
    let (Some(first), Some(last)) = (lane.first(), lane.last()) else {
        return Ok(false);
    };
    let mut ends = [None, None];
    for (end, parameters) in ends.iter_mut().zip([first, last]) {
        *end = decoded_surface_point_with_geometry_and_budget(
            index,
            surface,
            geometry,
            parameters.u,
            parameters.v,
            0,
            geometry_budget,
        )?;
    }
    Ok(match ends {
        [Some(first), Some(last)] => pcurve_matches_edge_endpoint_contract(
            [first, last],
            edge_ends,
            allowance,
            Some(fit_tolerance),
        ),
        _ => false,
    })
}

fn blend_side_waits_for_opposite_lane(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    sides: &[cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide; 2],
    side: usize,
) -> bool {
    let blend = |side: usize| {
        sides[side]
            .surface
            .as_ref()
            .is_some_and(|surface| blend_surface_definition_with_index(index, surface).is_some())
    };
    blend(side) && !blend(1 - side)
}

// resource-cap: MAX_BLEND_SPINE_DEPENDENCY_DEPTH = 2
const MAX_BLEND_SPINE_DEPENDENCY_DEPTH: usize = 8;

fn blend_spine_lane_dependencies<'a>(
    index: &'a cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
) -> Vec<&'a cadmpeg_ir::geometry::ProceduralCurve> {
    let mut lanes = Vec::new();
    let mut visited = BTreeSet::new();
    let mut frontier = vec![surface.clone()];
    for _ in 0..MAX_BLEND_SPINE_DEPENDENCY_DEPTH {
        let mut next = Vec::new();
        for surface in frontier {
            if !visited.insert(surface.clone()) {
                continue;
            }
            let Some(blend) = blend_surface_definition_with_index(index, &surface) else {
                continue;
            };
            if let Some(spines) = index
                .procedural_curves_for_curve(blend.spine.as_str(), cadmpeg_ir::index::StandardIndex)
            {
                lanes.extend(spines.iter().copied().filter(|spine| {
                    matches!(
                        spine.definition(),
                        ProceduralCurveDefinition::Intersection { .. }
                    )
                }));
            }
            next.extend(blend.supports.into_iter().cloned());
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    lanes
}

fn complete_blend_spine_lane_sides(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
) -> usize {
    blend_spine_lane_dependencies(index, surface)
        .into_iter()
        .filter_map(|spine| match spine.definition() {
            ProceduralCurveDefinition::Intersection { context, .. } => Some(context),
            _ => None,
        })
        .flat_map(|context| context.sides().iter())
        .filter(|support| support.pcurve.is_some())
        .count()
}

struct FailedLaneAttempt {
    opposite: Option<PcurveGeometry>,
    spine_lanes: usize,
}

struct SolvedLane {
    uv: Vec<Point2>,
    certified: bool,
    off_edge_boundaries: Vec<usize>,
}

fn chart_samples_off_edges(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    ir: &CadIr,
    owner: &CurveId,
    (parameters, points): (&[f64], &[Point3]),
    tolerance: f64,
    edges_by_curve: &HashMap<&CurveId, Vec<usize>, FastBuildHasher>,
) -> Result<Vec<bool>, cadmpeg_core::decode::ResourceLimit> {
    let edge_indices = edges_by_curve.get(owner).map_or(&[][..], Vec::as_slice);
    let mut off_edge: Vec<_> = points.iter().map(|_| !edge_indices.is_empty()).collect();
    for edge_index in edge_indices {
        let Some(edge) = ir.geometry.edges.get(*edge_index) else {
            return Ok(points.iter().map(|_| false).collect());
        };
        let (Some(range), Some((ends, _))) = (
            edge.param_range(),
            pcurve_edge_endpoint_contract_with_index(index, &edge.id)?,
        ) else {
            return Ok(points.iter().map(|_| false).collect());
        };
        let [first, last] = range.get();
        for ((off, parameter), point) in off_edge.iter_mut().zip(parameters).zip(points) {
            *off &= (*parameter < first.min(last) || *parameter > first.max(last))
                && ends
                    .iter()
                    .all(|end| Point3::distance(*end, *point) > tolerance);
        }
    }
    Ok(off_edge)
}

fn certified_lane_ends_reproduce_chart(
    ends: [Option<Point3>; 2],
    points: &[Point3],
    tolerance: f64,
) -> bool {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return false;
    };
    ends.into_iter()
        .zip([first, last])
        .all(|(end, point)| end.is_none_or(|end| Point3::distance(end, *point) <= tolerance))
}

#[cfg(test)]
pub(crate) fn blend_spine_cache_fit_tolerance(
    ir: &CadIr,
    surface: &SurfaceId,
    fit_tolerance: f64,
) -> f64 {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    blend_spine_cache_fit_tolerance_with_index(&index, surface, fit_tolerance)
}

pub(super) fn blend_spine_cache_fit_tolerance_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    fit_tolerance: f64,
) -> f64 {
    with_blend_spine_tolerance(index, surface, fit_tolerance, SpineTolerance::Effective)
}

#[derive(Clone, Copy)]
enum SpineTolerance {
    Effective,
    Stated,
}

fn with_blend_spine_tolerance(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    fit_tolerance: f64,
    kind: SpineTolerance,
) -> f64 {
    blend_spine_tolerance(
        index,
        surface,
        MAX_SPINE_TOLERANCE_DEPTH,
        kind,
        &mut HashMap::default(),
    )
    .filter(|tolerance| *tolerance > 0.0)
    .map_or(fit_tolerance, |tolerance| fit_tolerance + tolerance)
}

// resource-cap: MAX_SPINE_TOLERANCE_DEPTH = 2
const MAX_SPINE_TOLERANCE_DEPTH: usize = 8;

fn blend_spine_tolerance<'a>(
    index: &'a cadmpeg_ir::index::ModelIndex<'_>,
    surface: &'a SurfaceId,
    depth: usize,
    kind: SpineTolerance,
    known: &mut HashMap<(&'a SurfaceId, usize), Option<f64>, FastBuildHasher>,
) -> Option<f64> {
    if let Some(tolerance) = known.get(&(surface, depth)) {
        return *tolerance;
    }
    let tolerance = read_blend_spine_tolerance(index, surface, depth, kind, known);
    known.insert((surface, depth), tolerance);
    tolerance
}

fn read_blend_spine_tolerance<'a>(
    index: &'a cadmpeg_ir::index::ModelIndex<'_>,
    surface: &'a SurfaceId,
    depth: usize,
    kind: SpineTolerance,
    known: &mut HashMap<(&'a SurfaceId, usize), Option<f64>, FastBuildHasher>,
) -> Option<f64> {
    let CircularBlendDefinition { spine, .. } =
        blend_surface_definition_with_index(index, surface)?;
    let procedural = index
        .procedural_curves_for_curve(spine.as_str(), cadmpeg_ir::index::StandardIndex)
        .and_then(|procedurals| procedurals.first().copied())?;
    let tolerance = match kind {
        SpineTolerance::Effective => procedural.cache_fit_tolerance(),
        SpineTolerance::Stated => procedural.stated_cache_fit_tolerance(),
    }?
    .get();
    let Some(depth) = depth.checked_sub(1) else {
        return Some(tolerance);
    };
    let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition() else {
        return Some(tolerance);
    };
    let nested = context
        .sides()
        .iter()
        .filter_map(|side| side.surface.as_ref())
        .filter_map(|surface| blend_spine_tolerance(index, surface, depth, kind, known))
        .fold(0.0_f64, f64::max);
    Some(tolerance + nested)
}

// resource-cap: MAX_PENDING_LANE_SUPPORT_DEPTH = 2
const MAX_PENDING_LANE_SUPPORT_DEPTH: usize = 8;

pub(crate) fn blend_check_reads_incomplete_lane(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
) -> bool {
    let mut visited = BTreeSet::new();
    let mut complete = HashSet::default();
    let mut pending = vec![(surface, 0_usize)];
    while let Some((surface, depth)) = pending.pop() {
        if !visited.insert(surface) {
            continue;
        }
        let Some(CircularBlendDefinition { supports, .. }) =
            blend_surface_definition_with_index(index, surface)
        else {
            continue;
        };
        if spine_reads_incomplete_lane(index, surface, MAX_SPINE_TOLERANCE_DEPTH, &mut complete) {
            return true;
        }
        if depth < MAX_PENDING_LANE_SUPPORT_DEPTH {
            pending.extend(supports.into_iter().map(|support| (support, depth + 1)));
        }
    }
    false
}

fn spine_reads_incomplete_lane<'a>(
    index: &'a cadmpeg_ir::index::ModelIndex<'_>,
    surface: &'a SurfaceId,
    depth: usize,
    read: &mut HashSet<(&'a SurfaceId, usize), FastBuildHasher>,
) -> bool {
    if !read.insert((surface, depth)) {
        return false;
    }
    let Some(CircularBlendDefinition { spine, .. }) =
        blend_surface_definition_with_index(index, surface)
    else {
        return false;
    };
    let Some(ProceduralCurveDefinition::Intersection { context, .. }) = index
        .procedural_curves_for_curve(spine.as_str(), cadmpeg_ir::index::StandardIndex)
        .and_then(|procedurals| procedurals.first().copied())
        .map(cadmpeg_ir::geometry::ProceduralCurve::definition)
    else {
        return false;
    };
    let sides = context.sides();
    sides
        .iter()
        .any(|side| side.surface.is_some() && side.pcurve.is_none())
        || depth.checked_sub(1).is_some_and(|depth| {
            sides
                .iter()
                .filter_map(|side| side.surface.as_ref())
                .any(|surface| spine_reads_incomplete_lane(index, surface, depth, read))
        })
}

fn complete_blend_boundary_support_uv_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surfaces: [&SurfaceId; 2],
    points: &[Point3],
    fit_tolerance: f64,
    seeds: [Option<Point2>; 2],
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<[Vec<Point2>; 2]>, cadmpeg_core::CodecError> {
    let mut selected_sides = None;
    for blend_side in 0..2 {
        let Some(CircularBlendDefinition { supports, .. }) =
            blend_surface_definition_with_index(index, surfaces[blend_side])
        else {
            continue;
        };
        let mut support_matches = 0;
        for support in supports {
            if parameterization_equivalent_surfaces_with_index(
                index,
                support,
                surfaces[1 - blend_side],
            )? {
                support_matches += 1;
            }
        }
        if support_matches == 1 {
            selected_sides = Some((blend_side, 1 - blend_side));
            break;
        }
    }
    let Some((blend_side, support_side)) = selected_sides else {
        return Ok(None);
    };
    let mut lanes = [Vec::new(), Vec::new()];
    for point in points {
        let blend_seed = lanes[blend_side].last().copied().or(seeds[blend_side]);
        let support_seed = lanes[support_side].last().copied().or(seeds[support_side]);
        let Some(blend_parameters) =
            blend_boundary_parameter_from_support_spine_with_index_and_budget(
                index,
                surfaces[blend_side],
                surfaces[support_side],
                *point,
                blend_seed,
                fit_tolerance,
                geometry_budget,
            )?
        else {
            return Ok(None);
        };
        let Some(support_parameters) = surface_parameters_for_fit_with_index_and_budget(
            index,
            surfaces[support_side],
            *point,
            support_seed,
            fit_tolerance,
            geometry_budget,
        )?
        else {
            return Ok(None);
        };

        lanes[blend_side].push(blend_parameters);
        lanes[support_side].push(support_parameters);
    }
    Ok(Some(lanes))
}

#[cfg(any(test, feature = "test-support"))]
fn complete_coupled_support_uv(
    defer_blend_sides: bool,
    ir: &mut CadIr,
    pending: &[PendingExt11SupportUv],
    budgets: (&WorkBudget, &GeometryWorkBudget<'_>, SupportUvLaneWork),
    workers: usize,
    failed_attempts: &mut BTreeMap<
        ProceduralCurveId,
        [Option<cadmpeg_ir::geometry::procedural_curves::SupportPcurve>; 2],
    >,
    sinks: (&mut EndpointWitnesses, &CompletionLedger),
) -> Result<bool, cadmpeg_core::CodecError> {
    complete_coupled_support_uv_tracking(
        (defer_blend_sides, ir, pending),
        budgets,
        workers,
        failed_attempts,
        sinks,
        |_| {},
    )
}

fn complete_coupled_support_uv_tracking(
    (defer_blend_sides, ir, pending): (bool, &mut CadIr, &[PendingExt11SupportUv]),
    budgets: (&WorkBudget, &GeometryWorkBudget<'_>, SupportUvLaneWork),
    workers: usize,
    failed_attempts: &mut BTreeMap<
        ProceduralCurveId,
        [Option<cadmpeg_ir::geometry::procedural_curves::SupportPcurve>; 2],
    >,
    sinks: (&mut EndpointWitnesses, &CompletionLedger),
    mut on_completed: impl FnMut(&ProceduralCurveId),
) -> Result<bool, cadmpeg_core::CodecError> {
    let (coupled_support_budget, geometry_budget, lane_work) = budgets;
    let (endpoint_witnesses, ledger) = sinks;
    if geometry_budget.exhausted() {
        return Ok(false);
    }
    let model_index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let owners = ir.geometry.procedural_curve_owners();
    let mut tasks = Vec::new();
    for (procedural_id, samples, fit_tolerance, serialized) in pending {
        let Some(procedural) =
            model_index.procedural_curves(procedural_id.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            continue;
        };
        let Some(owner) = owners.get(procedural.id.as_str()) else {
            continue;
        };
        let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
        else {
            continue;
        };
        let [first_state, second_state] = context.sides().each_ref().map(|side| {
            side.pcurve
                .as_ref()
                .map(|pcurve| {
                    Ok::<_, cadmpeg_core::CodecError>(
                        cadmpeg_ir::geometry::procedural_curves::SupportPcurve::new(
                            pcurve.geometry.clone(),
                            pcurve.parameter_range,
                        ),
                    )
                })
                .transpose()
        });
        let lane_state = [first_state?, second_state?];
        if failed_attempts
            .get(procedural_id)
            .is_some_and(|previous| previous == &lane_state)
        {
            continue;
        }
        let missing = context.sides().each_ref().map(|side| side.pcurve.is_none());
        let [Some(first_surface), Some(second_surface)] =
            context.sides().each_ref().map(|side| side.surface.as_ref())
        else {
            continue;
        };
        let surfaces = [first_surface, second_surface];
        if defer_blend_sides
            && (0..2).any(|side| {
                missing[side]
                    && !missing[1 - side]
                    && blend_side_waits_for_opposite_lane(&model_index, context.sides(), side)
            })
        {
            continue;
        }
        let both_lanes_missing = missing == [true, true];
        let mut has_procedural_support = false;
        for surface in &surfaces {
            if model_index
                .surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex)
                .is_some_and(|surface| {
                    matches!(surface.geometry, SurfaceGeometry::Procedural { .. })
                })
            {
                has_procedural_support = true;
                break;
            }
        }
        let mut seeded_procedural_support = false;
        for side in 0..2 {
            if missing[side]
                && pcurve_control_point_seed(
                    context.sides()[side]
                        .pcurve
                        .as_ref()
                        .map(|pcurve| &pcurve.geometry),
                    0,
                )
                .is_some()
                && model_index
                    .surfaces(surfaces[side].as_str(), cadmpeg_ir::index::StandardIndex)
                    .is_some_and(|surface| {
                        matches!(surface.geometry, SurfaceGeometry::Procedural { .. })
                    })
            {
                seeded_procedural_support = true;
                break;
            }
        }
        let mut sourced_procedural_support = false;
        for side in 0..2 {
            if missing[side]
                && context.sides()[1 - side].pcurve.as_ref().is_some()
                && model_index
                    .surfaces(surfaces[side].as_str(), cadmpeg_ir::index::StandardIndex)
                    .is_some_and(|surface| {
                        matches!(surface.geometry, SurfaceGeometry::Procedural { .. })
                    })
            {
                sourced_procedural_support = true;
                break;
            }
        }
        if !(seeded_procedural_support
            || sourced_procedural_support
            || (both_lanes_missing && has_procedural_support))
        {
            continue;
        }
        let points = samples.points();
        let missing_lanes = missing.iter().filter(|missing| **missing).count();
        let sample_work = points.len().checked_mul(missing_lanes);
        let mut seeds = [None; 2];
        for (side, seed) in seeds.iter_mut().enumerate() {
            let support = &context.sides()[side];
            *seed = pcurve_control_point_seed(
                support.pcurve.as_ref().map(|pcurve| &pcurve.geometry),
                0,
            );
            if seed.is_none() {
                if let Some(surface) =
                    model_index.surfaces(surfaces[side].as_str(), cadmpeg_ir::index::StandardIndex)
                {
                    *seed = serialized_support_uv_seed_for_side(
                        &model_index,
                        &surface.geometry,
                        serialized,
                        side,
                    );
                }
            }
        }
        tasks.push(CoupledTask {
            procedural_id,
            samples,
            points,
            fit_tolerance: fit_tolerance.max(LINEAR_RESOLUTION_MM),
            owner,
            surfaces,
            missing,
            lane_state,
            sample_work,
            seeds,
        });
    }
    let mut sinks = CoupledSinks {
        failed_attempts,
        endpoint_witnesses,
        ledger,
        replacements: Vec::new(),
        lane_geometry_exhausted: false,
    };
    let slice = geometry_budget.slice_limit(lane_work.slice);
    let parent = geometry_budget;
    attempt_in_order_conflict_aware(
        (parent.ctx, workers),
        &tasks,
        &mut BlendGrids::new(),
        || {
            (!support_uv_budget_exhausted(coupled_support_budget) && parent.remaining() >= slice)
                .then(|| parent.frozen_blend_frame_cache())
                .flatten()
        },
        (
            |task| {
                [
                    is_blend_surface(&model_index, task.surfaces[0]).then_some(task.surfaces[0]),
                    is_blend_surface(&model_index, task.surfaces[1]).then_some(task.surfaces[1]),
                ]
            },
            |grids, surface| {
                grids.contains_key(surface)
                    || parent
                        .blend_frame_cache()
                        .borrow()
                        .has_surface_warm(surface)
            },
        ),
        |ctx, frozen, grids, task| {
            let lane = GeometryWorkBudget::forked(ctx, slice, frozen);
            let mut lane_grids = LaneGrids::new(grids);
            let lanes = attempt_coupled_lanes(&model_index, task, &lane, &mut lane_grids).ok()?;
            let work = LaneWork {
                lane: lane.consumed(),
                serialized: 0,
                exhausted: lane.exhausted(),
            };
            let (built, reads) = lane_grids.into_parts();
            Some(SpeculativeCoupledLanes {
                lanes,
                work,
                blend_frames: lane.into_blend_frame_fork()?,
                grid_reads: reads,
                built_grids: built,
            })
        },
        |grids, task, fork| {
            if failed_attempts_hold(sinks.failed_attempts, task) {
                return Ok(TakeOutcome::Committed);
            }
            let Some(sample_work) = task.sample_work else {
                coupled_support_budget.exhaust();
                return Ok(TakeOutcome::Break);
            };
            if !coupled_support_budget.charge_by(work_units(sample_work)) {
                return Ok(TakeOutcome::Break);
            }
            let admitted = fork.filter(|fork| {
                let attempt = &fork.value;
                parent.remaining() >= slice
                    && parent.admits_blend_frame_fork(&attempt.blend_frames)
                    && attempt
                        .grid_reads
                        .iter()
                        .all(|(surface, present)| grids.contains_key(surface) == *present)
                    && parent.ctx.commit_fork(fork)
            });
            match admitted {
                Some(fork) => {
                    let attempt = fork.value;
                    parent.absorb_blend_frame_fork(attempt.blend_frames);
                    grids.extend(attempt.built_grids);
                    commit_coupled_lanes(task, attempt.lanes, &attempt.work, parent, &mut sinks);
                    Ok(TakeOutcome::Committed)
                }
                None => {
                    let Some(lane) = lane_work.admit(parent) else {
                        sinks.lane_geometry_exhausted = true;
                        for side in (0..2).filter(|side| task.missing[*side]) {
                            sinks.ledger.note_attempt(
                                task.procedural_id,
                                side,
                                LaneAttemptStop::Budget,
                            );
                        }
                        return Ok(TakeOutcome::Committed);
                    };
                    let mut lane_grids = LaneGrids::new(grids);
                    let lanes = attempt_coupled_lanes(&model_index, task, &lane, &mut lane_grids)?;
                    let work = LaneWork {
                        lane: lane.consumed(),
                        serialized: 0,
                        exhausted: lane.exhausted(),
                    };
                    drop(lane);
                    let built = lane_grids.built;
                    grids.extend(built);
                    commit_coupled_lanes(task, lanes, &work, parent, &mut sinks);
                    Ok(TakeOutcome::ReplayedSerial)
                }
            }
        },
    )?;
    let lane_geometry_exhausted = sinks.lane_geometry_exhausted;
    let replacements = sinks.replacements;
    drop(tasks);
    drop(model_index);
    let cache_backed_constructions = cache_backed_constructions(ir);
    if !replacements.is_empty() {
        let mut procedural_indices = HashMap::with_capacity_and_hasher(
            ir.geometry.procedural_curves.len(),
            FastBuildHasher::default(),
        );
        for (index, procedural) in ir.geometry.procedural_curves.iter().enumerate() {
            procedural_indices.insert(procedural.id.as_str().to_owned(), index);
        }
        for (procedural_id, side, pcurve, effective_fit_tolerance) in replacements {
            let Some(&index) = procedural_indices.get(procedural_id.as_str()) else {
                continue;
            };
            let procedural = &mut ir.geometry.procedural_curves[index];
            let Some(context) = procedural.intersection_context_mut() else {
                continue;
            };

            if context.sides()[side].pcurve.is_none() {
                context.set_unmapped_pcurve(side, Some(pcurve));
                on_completed(&procedural_id);
                ledger.note_chart_completed(&procedural_id, side);
                if let Some(effective_fit_tolerance) = cache_backed_constructions
                    .contains(&procedural_id)
                    .then(|| {
                        cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(
                            effective_fit_tolerance,
                        )
                        .ok()
                    })
                    .flatten()
                {
                    ledger.require(&procedural_id, effective_fit_tolerance);
                }
            }
        }
    }
    Ok(lane_geometry_exhausted)
}

struct CoupledTask<'t> {
    procedural_id: &'t ProceduralCurveId,
    samples: &'t ChartSamples,
    points: Vec<Point3>,
    fit_tolerance: f64,
    owner: &'t CurveId,
    surfaces: [&'t SurfaceId; 2],
    missing: [bool; 2],
    lane_state: [Option<cadmpeg_ir::geometry::procedural_curves::SupportPcurve>; 2],
    /// The support samples the attempt fits; `None` when the count overflows.
    sample_work: Option<usize>,
    seeds: [Option<Point2>; 2],
}

fn failed_attempts_hold(
    failed_attempts: &BTreeMap<
        ProceduralCurveId,
        [Option<cadmpeg_ir::geometry::procedural_curves::SupportPcurve>; 2],
    >,
    task: &CoupledTask<'_>,
) -> bool {
    failed_attempts
        .get(task.procedural_id)
        .is_some_and(|previous| previous == &task.lane_state)
}

type CoupledLanes = (
    Vec<(ProceduralCurveId, usize, PcurveGeometry, f64)>,
    Vec<(
        (CurveId, SurfaceId),
        (PcurveGeometry, [f64; 2], [Point3; 2]),
    )>,
);

struct SpeculativeCoupledLanes {
    lanes: Option<CoupledLanes>,
    work: LaneWork,
    blend_frames: super::blend::BlendSurfaceFrameCache,
    grid_reads: Vec<(SurfaceId, bool)>,
    built_grids: BlendGrids,
}

struct CoupledSinks<'s> {
    failed_attempts: &'s mut BTreeMap<
        ProceduralCurveId,
        [Option<cadmpeg_ir::geometry::procedural_curves::SupportPcurve>; 2],
    >,
    endpoint_witnesses: &'s mut EndpointWitnesses,
    ledger: &'s CompletionLedger,
    replacements: Vec<(ProceduralCurveId, usize, PcurveGeometry, f64)>,
    lane_geometry_exhausted: bool,
}

fn attempt_coupled_lanes(
    model_index: &cadmpeg_ir::index::ModelIndex<'_>,
    task: &CoupledTask<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
    grids: &mut LaneGrids<'_>,
) -> Result<Option<CoupledLanes>, cadmpeg_core::CodecError> {
    let CoupledTask {
        procedural_id,
        samples,
        points,
        fit_tolerance,
        owner,
        surfaces,
        missing,
        seeds,
        ..
    } = task;
    let parameters = &samples.parameters();
    let mut lanes = complete_blend_boundary_support_uv_with_index_and_budget(
        model_index,
        *surfaces,
        points,
        *fit_tolerance,
        *seeds,
        geometry_budget,
    )?;
    if lanes.is_none() {
        lanes = continue_surface_intersection_parameters_with_index_and_seeds_and_budget_and_grid_cache(
            model_index,
            *surfaces,
            points,
            *fit_tolerance,
            *seeds,
            geometry_budget,
            grids,
        )?;
    }
    let Some(lanes) = lanes else {
        return Ok(None);
    };
    let mut lane_replacements = Vec::new();
    let mut lane_witnesses = Vec::new();
    for side in 0..2 {
        if missing[side] {
            if !support_uv_spans_chart(&lanes[side], points) {
                continue;
            }
            let endpoint_values = if let Some(surface) =
                model_index.surfaces(surfaces[side].as_str(), cadmpeg_ir::index::StandardIndex)
            {
                let first = if let Some(parameters) = lanes[side].first() {
                    decoded_surface_point_with_geometry_and_budget(
                        model_index,
                        surfaces[side],
                        &surface.geometry,
                        parameters.u,
                        parameters.v,
                        0,
                        geometry_budget,
                    )?
                } else {
                    None
                };
                let last = if let Some(parameters) = lanes[side].last() {
                    decoded_surface_point_with_geometry_and_budget(
                        model_index,
                        surfaces[side],
                        &surface.geometry,
                        parameters.u,
                        parameters.v,
                        0,
                        geometry_budget,
                    )?
                } else {
                    None
                };
                Some([first, last])
            } else {
                None
            };
            let parameter_range = samples.parameter_range();
            let periods = model_surface_periods(model_index, surfaces[side]);
            let pcurve = linear_pcurve_geometry(parameters, &lanes[side], periods)?;
            if let Some([Some(first), Some(last)]) = endpoint_values {
                lane_witnesses.push((
                    ((*owner).clone(), surfaces[side].clone()),
                    (pcurve.clone(), parameter_range, [first, last]),
                ));
            }

            let effective_fit_tolerance = blend_spine_cache_fit_tolerance_with_index(
                model_index,
                surfaces[side],
                *fit_tolerance,
            );
            lane_replacements.push((
                (*procedural_id).clone(),
                side,
                pcurve,
                effective_fit_tolerance,
            ));
        }
    }
    Ok(Some((lane_replacements, lane_witnesses)))
}

fn commit_coupled_lanes(
    task: &CoupledTask<'_>,
    lanes: Option<CoupledLanes>,
    work: &LaneWork,
    parent: &GeometryWorkBudget<'_>,
    sinks: &mut CoupledSinks<'_>,
) {
    let missing_sides = (0..2).filter(|side| task.missing[*side]);
    let Some((mut lane_replacements, lane_witnesses)) = lanes else {
        sinks
            .failed_attempts
            .insert(task.procedural_id.clone(), task.lane_state.clone());
        let parent_exhausted = parent.consume_work(work.lane).is_err();
        sinks.lane_geometry_exhausted |= work.exhausted || parent_exhausted;
        let stop = if work.exhausted || parent_exhausted {
            LaneAttemptStop::Budget
        } else {
            LaneAttemptStop::Geometry(crate::xt::issue::LaneGeometryFailure::Route)
        };
        for side in missing_sides {
            sinks.ledger.note_attempt(task.procedural_id, side, stop);
        }
        return;
    };
    let parent_exhausted = parent.consume_work(work.lane).is_err();
    sinks.lane_geometry_exhausted |= work.exhausted || parent_exhausted;
    if parent_exhausted {
        for side in missing_sides {
            sinks
                .ledger
                .note_attempt(task.procedural_id, side, LaneAttemptStop::Budget);
        }
        return;
    }
    for (key, witness) in lane_witnesses {
        sinks
            .endpoint_witnesses
            .entry(key)
            .or_default()
            .push(witness);
    }
    sinks.replacements.append(&mut lane_replacements);
}

pub(crate) fn complete_parameterization_equivalent_support_uv(
    ir: &mut CadIr,
) -> Result<(), cadmpeg_core::CodecError> {
    let replacements = {
        let model_index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let mut replacements = Vec::new();
        for (procedural_index, procedural) in ir.geometry.procedural_curves.iter().enumerate() {
            let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
            else {
                continue;
            };
            let missing = context.sides().each_ref().map(|side| side.pcurve.is_none());
            let target = match missing {
                [true, false] => 0,
                [false, true] => 1,
                _ => continue,
            };
            let source = 1 - target;
            let (Some(target_surface), Some(source_surface), Some(_)) = (
                context.sides()[target].surface.as_ref(),
                context.sides()[source].surface.as_ref(),
                context.sides()[source].pcurve.as_ref(),
            ) else {
                continue;
            };
            if parameterization_equivalent_surfaces_with_index(
                &model_index,
                target_surface,
                source_surface,
            )? {
                replacements.push((procedural_index, target, source));
            }
        }
        replacements
    };
    for (procedural_index, side, source) in replacements {
        let Some(context) =
            ir.geometry.procedural_curves[procedural_index].intersection_context_mut()
        else {
            continue;
        };

        if context.sides()[side].pcurve.is_none() {
            context.copy_pcurve(source, side);
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn parameterization_equivalent_surfaces(
    ir: &CadIr,
    first: &SurfaceId,
    second: &SurfaceId,
) -> bool {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    parameterization_equivalent_surfaces_with_index(&index, first, second).unwrap_or_else(|error| {
        panic!("the parameterization comparison admits the model surfaces: {error:?}")
    })
}

pub(super) fn parameterization_equivalent_surfaces_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    first: &SurfaceId,
    second: &SurfaceId,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    enum Step<'a> {
        Equal,
        Different,
        Follow(&'a SurfaceId, &'a SurfaceId),
    }

    fn step<'a>(
        index: &'a cadmpeg_ir::index::ModelIndex<'_>,
        first: &'a SurfaceId,
        second: &'a SurfaceId,
    ) -> Step<'a> {
        if first == second {
            return Step::Equal;
        }
        let (Some(first_geometry), Some(second_geometry)) = (
            index
                .surfaces(first.as_str(), cadmpeg_ir::index::StandardIndex)
                .map(|surface| &surface.geometry),
            index
                .surfaces(second.as_str(), cadmpeg_ir::index::StandardIndex)
                .map(|surface| &surface.geometry),
        ) else {
            return Step::Different;
        };
        if first_geometry == second_geometry {
            return Step::Equal;
        }
        let (
            Some(ProceduralSurfaceDefinition::Offset(first_payload)),
            Some(ProceduralSurfaceDefinition::Offset(second_payload)),
        ) = (
            index
                .procedural_surface_for_surface(first.as_str(), cadmpeg_ir::index::StandardIndex)
                .map(cadmpeg_ir::geometry::ProceduralSurface::definition),
            index
                .procedural_surface_for_surface(second.as_str(), cadmpeg_ir::index::StandardIndex)
                .map(cadmpeg_ir::geometry::ProceduralSurface::definition),
        )
        else {
            return Step::Different;
        };
        let first_support = first_payload.support();
        let first_distance = first_payload.distance();
        let first_asm = first_payload.asm();
        let first_support_extension = first_payload.linear_support_extension();
        let first_cache = first_payload.legacy_cache();
        let second_support = second_payload.support();
        let second_distance = second_payload.distance();
        let second_asm = second_payload.asm();
        let second_support_extension = second_payload.linear_support_extension();
        let second_cache = second_payload.legacy_cache();
        if first_distance.get().to_bits() == second_distance.get().to_bits()
            && first_asm == second_asm
            && first_support_extension == second_support_extension
            && first_cache == second_cache
        {
            Step::Follow(first_support, second_support)
        } else {
            Step::Different
        }
    }

    let mut slow = (first, second);
    let mut fast = (first, second);
    loop {
        slow = match step(index, slow.0, slow.1) {
            Step::Equal => return Ok(true),
            Step::Different => return Ok(false),
            Step::Follow(first, second) => (first, second),
        };
        for _ in 0..2 {
            fast = match step(index, fast.0, fast.1) {
                Step::Equal => return Ok(true),
                Step::Different => return Ok(false),
                Step::Follow(first, second) => (first, second),
            };
        }
        if slow == fast {
            return Ok(false);
        }
    }
}

/// One stream's ownership and provenance context for deferred intersection-chart
/// attachment.
pub struct IntersectionCompletionSource<'a> {
    /// Identity scope the stream entities are minted under.
    pub scope: XtIdScope,
    /// Identity and annotation profiles the attachment mints through.
    pub profiles: crate::xt::identity::XtProfiles<'a>,
    /// Parsed topology graph of the source stream.
    pub graph: &'a Graph,
    /// Stream handle the chart samples come from.
    pub source_stream: StreamHandle,
    /// Start ordinal of the stream coedges.
    pub coedge_start: usize,
    /// Start ordinal of the stream procedural curves.
    pub procedural_start: usize,
}

fn owning_source(
    sources_by_prefix: &HashMap<String, Vec<usize>, FastBuildHasher>,
    id: &str,
    admits: impl Fn(usize) -> bool,
) -> Option<usize> {
    id.match_indices(':')
        .filter_map(|(end, _)| sources_by_prefix.get(&id[..end]))
        .flatten()
        .copied()
        .filter(|&source| admits(source))
        .min()
}

/// One stream ownership and provenance context for deferred intersection-chart attachment.
pub struct IntersectionStream<'inputs> {
    /// Parsed topology graph of the source stream.
    pub graph: &'inputs Graph,
    /// Identity scope the stream entities are minted under.
    pub scope: &'inputs XtIdScope,
    /// Start ordinal of the stream coedges.
    pub coedge_start: usize,
    /// Start ordinal of the stream procedural curves.
    pub procedural_start: usize,
    /// Stream handle the chart samples come from.
    pub source_stream: cadmpeg_ir::annotations::StreamHandle,
    /// Witnesses already certified for this stream.
    pub validated_endpoint_witnesses: &'inputs EndpointWitnesses,
    /// Identity and annotation profiles the attachment mints through.
    pub profiles: crate::xt::identity::XtProfiles<'inputs>,
    /// Cache fit tolerances the completed lanes require.
    pub raises: &'inputs CompletionLedger,
}

/// Attach charts for one stream without rescanning coedges emitted by an earlier
/// phase.
pub fn attach_completed_intersection_pcurves_for_stream_with_budget(
    ir: &mut CadIr,
    intersection_stream: IntersectionStream<'_>,
    annotations: &mut AnnotationBuilder,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    attach_completed_intersection_pcurves_for_stream_with_budget_and_workers(
        ir,
        intersection_stream,
        annotations,
        geometry_budget,
        cadmpeg_core::parallelism(),
    )
}

pub(crate) fn attach_completed_intersection_pcurves_for_stream_with_budget_and_workers(
    ir: &mut CadIr,
    intersection_stream: IntersectionStream<'_>,
    annotations: &mut AnnotationBuilder,
    geometry_budget: &GeometryWorkBudget<'_>,
    workers: usize,
) -> Result<(), cadmpeg_core::CodecError> {
    let IntersectionStream {
        graph,
        scope,
        coedge_start,
        procedural_start,
        source_stream,
        validated_endpoint_witnesses,
        profiles,
        raises,
    } = intersection_stream;

    let source = IntersectionCompletionSource {
        scope: scope.clone(),
        profiles,
        graph,
        source_stream,
        coedge_start,
        procedural_start,
    };
    attach_completed_intersection_pcurves_for_sources_with_budget(
        ir,
        std::slice::from_ref(&source),
        annotations,
        (validated_endpoint_witnesses, raises),
        geometry_budget,
        workers,
    )?;
    Ok(())
}

/// Re-run chart attachment over the complete model after all stream-owned
/// topology and intersection contexts exist.
pub fn attach_completed_intersection_pcurves_for_model_with_budget(
    ir: &mut CadIr,
    sources: &[IntersectionCompletionSource<'_>],
    annotations: &mut AnnotationBuilder,
    proofs: (&EndpointWitnesses, &CompletionLedger),
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    attach_completed_intersection_pcurves_for_model_with_budget_and_workers(
        ir,
        sources,
        annotations,
        proofs,
        geometry_budget,
        cadmpeg_core::parallelism(),
    )
}

pub(crate) fn attach_completed_intersection_pcurves_for_model_with_budget_and_workers(
    ir: &mut CadIr,
    sources: &[IntersectionCompletionSource<'_>],
    annotations: &mut AnnotationBuilder,
    proofs: (&EndpointWitnesses, &CompletionLedger),
    geometry_budget: &GeometryWorkBudget<'_>,
    workers: usize,
) -> Result<(), cadmpeg_core::CodecError> {
    attach_completed_intersection_pcurves_for_sources_with_budget(
        ir,
        sources,
        annotations,
        proofs,
        geometry_budget,
        workers,
    )?;
    Ok(())
}

fn attach_completed_intersection_pcurves_for_sources_with_budget(
    ir: &mut CadIr,
    sources: &[IntersectionCompletionSource<'_>],
    annotations: &mut AnnotationBuilder,
    proofs: (&EndpointWitnesses, &CompletionLedger),
    geometry_budget: &GeometryWorkBudget<'_>,
    workers: usize,
) -> Result<(), cadmpeg_core::CodecError> {
    let (validated_endpoint_witnesses, raises) = proofs;
    let mut sources_by_prefix = HashMap::<String, Vec<usize>, FastBuildHasher>::default();
    for (source_index, source) in sources.iter().enumerate() {
        sources_by_prefix
            .entry(source.scope.prefix())
            .or_default()
            .push(source_index);
    }
    let mut face_surfaces: HashMap<&cadmpeg_ir::ids::FaceId, &SurfaceId, FastBuildHasher> =
        HashMap::with_capacity_and_hasher(ir.geometry.faces.len(), FastBuildHasher::default());
    for face in &ir.geometry.faces {
        face_surfaces.insert(&face.id, &face.surface);
    }
    let loop_surfaces =
        cadmpeg_ir::topology::owners::loops_from_faces(&face_surfaces, &ir.geometry.loops);
    let mut edge_curves: HashMap<&cadmpeg_ir::ids::EdgeId, &CurveId, FastBuildHasher> =
        HashMap::with_capacity_and_hasher(ir.geometry.edges.len(), FastBuildHasher::default());
    let mut edge_tolerances: HashMap<&cadmpeg_ir::ids::EdgeId, f64, FastBuildHasher> =
        HashMap::with_capacity_and_hasher(ir.geometry.edges.len(), FastBuildHasher::default());
    let mut edge_intervals: HashMap<&cadmpeg_ir::ids::EdgeId, [f64; 2], FastBuildHasher> =
        HashMap::with_capacity_and_hasher(ir.geometry.edges.len(), FastBuildHasher::default());
    for edge in &ir.geometry.edges {
        if let Some(curve) = edge.curve() {
            edge_curves.insert(&edge.id, curve);
        }
        if let Some(tolerance) = edge.tolerance {
            edge_tolerances.insert(&edge.id, tolerance.get());
        }
        if let Some(interval) = edge
            .param_range()
            .and_then(|range| super::pcurves::ordered_parameter_range(range.get()))
        {
            edge_intervals.insert(&edge.id, interval);
        }
    }
    let mut coedge_candidates = Vec::new();
    for (index, coedge) in ir.geometry.coedges.iter().enumerate() {
        if !coedge.pcurves.is_empty() {
            continue;
        }
        let Some(source_index) = owning_source(&sources_by_prefix, coedge.id.as_str(), |source| {
            index >= sources[source].coedge_start
        }) else {
            continue;
        };
        let Some(surface) = loop_surfaces.get(&coedge.owner_loop) else {
            continue;
        };
        let Some(curve) = edge_curves.get(&coedge.edge) else {
            continue;
        };

        coedge_candidates.push((
            &coedge.id,
            &coedge.edge,
            *curve,
            *surface,
            edge_tolerances.get(&coedge.edge).copied(),
            source_index,
        ));
    }
    if coedge_candidates.is_empty() {
        return Ok(());
    }
    let mut required_keys: HashSet<(&CurveId, &SurfaceId), FastBuildHasher> =
        HashSet::with_capacity_and_hasher(coedge_candidates.len(), FastBuildHasher::default());
    for (_, _, curve, surface, _, _) in &coedge_candidates {
        required_keys.insert((*curve, *surface));
    }
    let mut candidates = HashMap::<
        (&CurveId, &SurfaceId),
        Vec<(PcurveGeometry, [f64; 2], Option<f64>)>,
        _,
    >::with_capacity_and_hasher(
        required_keys.len(), FastBuildHasher::default()
    );
    let procedural_start = sources
        .iter()
        .map(|source| source.procedural_start)
        .min()
        .unwrap_or(0);
    let owners = ir.geometry.procedural_curve_owners();
    for procedural in ir.geometry.procedural_curves.iter().skip(procedural_start) {
        let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
        else {
            continue;
        };
        let Some(owner) = owners.get(procedural.id.as_str()) else {
            continue;
        };
        for side in context.sides() {
            let (Some(surface), Some(pcurve)) = (&side.surface, &side.pcurve) else {
                continue;
            };
            let key: (&CurveId, &SurfaceId) = (owner, surface);
            if !required_keys.contains(&key) {
                continue;
            }
            let values = candidates.entry(key).or_default();
            let candidate = (
                pcurve.geometry.clone(),
                context.parameter_range().endpoints(),
                raises
                    .effective(procedural)
                    .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
            );
            if !values.contains(&candidate) {
                values.push(candidate);
            }
        }
    }

    let mut candidates_by_source: Vec<Vec<_>> = sources.iter().map(|_| Vec::new()).collect();
    for candidate in coedge_candidates {
        candidates_by_source[candidate.5].push(candidate);
    }
    let witness_map = validated_endpoint_witnesses
        .iter()
        .map(|((curve, surface), entries)| ((curve, surface), entries.as_slice()))
        .collect::<HashMap<_, _, FastBuildHasher>>();
    let mut replacements = Vec::new();
    let model_index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    for coedge_candidates in candidates_by_source {
        if coedge_candidates.is_empty() {
            continue;
        }
        let mut edge_endpoint_contracts: HashMap<&cadmpeg_ir::ids::EdgeId, _, FastBuildHasher> =
            HashMap::with_capacity_and_hasher(coedge_candidates.len(), FastBuildHasher::default());
        for &(_, edge_id, ..) in &coedge_candidates {
            if edge_endpoint_contracts.contains_key(edge_id) {
                continue;
            }
            if let Some(contract) = pcurve_edge_endpoint_contract_with_index(&model_index, edge_id)?
            {
                edge_endpoint_contracts.insert(edge_id, contract);
            }
        }
        let mut endpoint_admissible_keys: HashSet<(&CurveId, &SurfaceId), FastBuildHasher> =
            HashSet::with_capacity_and_hasher(coedge_candidates.len(), FastBuildHasher::default());
        for &(_, edge_id, curve, surface, edge_tolerance, _) in &coedge_candidates {
            let key = (curve, surface);
            let Some(values) = candidates.get(&key) else {
                continue;
            };
            let [candidate] = values.as_slice() else {
                continue;
            };
            let admissible = if let Some(witness) =
                linear_nurbs_curve_endpoint_witness_with_index(&model_index, curve)
            {
                let Some((edge_endpoints, edge_allowance)) =
                    edge_endpoint_contracts.get(edge_id).copied()
                else {
                    continue;
                };
                let fit_tolerance = candidate.2.or(edge_tolerance);
                pcurve_matches_edge_endpoint_contract(
                    witness,
                    edge_endpoints,
                    edge_allowance,
                    fit_tolerance,
                )
            } else {
                true
            };
            if admissible {
                endpoint_admissible_keys.insert(key);
            }
        }
        let mut witnessed_keys: HashSet<(&CurveId, &SurfaceId), FastBuildHasher> =
            HashSet::with_hasher(FastBuildHasher::default());
        let mut candidate_endpoints: HashMap<(&CurveId, &SurfaceId), _, FastBuildHasher> =
            HashMap::with_capacity_and_hasher(
                endpoint_admissible_keys.len(),
                FastBuildHasher::default(),
            );
        let mut endpoint_tasks = Vec::new();
        for key in endpoint_admissible_keys {
            let Some([candidate]) = candidates.get(&key).map(Vec::as_slice) else {
                continue;
            };
            let witness = witness_map.get(&key).and_then(|entries| {
                entries.iter().find_map(|(cand, cand_range, endpoints)| {
                    (*cand == candidate.0 && *cand_range == candidate.1).then_some(*endpoints)
                })
            });
            if witness.is_some() {
                witnessed_keys.insert(key);
                candidate_endpoints.insert(key, witness);
            } else {
                endpoint_tasks.push((key, &candidate.0));
            }
        }
        endpoint_tasks.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        let endpoints = evaluate_in_order(
            (
                &endpoint_tasks,
                if endpoint_tasks.len() >= 4 {
                    workers
                } else {
                    1
                },
            ),
            geometry_budget,
            |((_, surface), _)| {
                [
                    is_blend_surface(&model_index, surface).then_some(*surface),
                    None,
                ]
            },
            |((_, surface), pcurve), budget| {
                Ok(pcurve_surface_endpoints_with_index_and_budget(
                    &model_index,
                    surface,
                    pcurve,
                    None,
                    budget,
                )?)
            },
        )?;
        for ((key, _), endpoints) in endpoint_tasks.iter().zip(endpoints) {
            candidate_endpoints.insert(*key, endpoints);
        }
        let mut pending = Vec::new();
        let mut owners = Vec::new();
        let default_schedule = Schedule::default();
        let workers = workers.max(1);
        let schedule = Schedule {
            workers,
            serial_span: if coedge_candidates.len() >= 16 && workers > 1 {
                std::time::Duration::ZERO
            } else {
                default_schedule.serial_span
            },
        };
        let started = (!schedule.runs_serially()).then(std::time::Instant::now);
        let mut flush = |pending: &mut Vec<MatchedPcurve<'_>>,
                         owners: &mut Vec<(&cadmpeg_ir::ids::CoedgeId, usize)>|
         -> Result<(), ResourceLimit> {
            measure_departures(&model_index, geometry_budget, pending, schedule, started)?;
            for (statement, (coedge, source_index)) in pending.drain(..).zip(owners.drain(..)) {
                if let Some(metadata) = statement.metadata() {
                    let departure = statement.raised.map(|raised| DepartureStatement {
                        curve: statement.curve.clone(),
                        surface: statement.surface.clone(),
                        interval: statement.interval,
                        trimmed: statement.trimmed,
                        edge_endpoints: statement.edge_endpoints,
                        edge_tolerance: statement.edge_tolerance,
                        raised,
                        stated: metadata.clone(),
                    });
                    replacements.push((
                        coedge.clone(),
                        source_index,
                        (statement.geometry.clone(), metadata),
                        departure,
                    ));
                }
            }
            Ok(())
        };
        for (coedge_id, edge_id, curve, surface, edge_tolerance, source_index) in coedge_candidates
        {
            let key = (curve, surface);
            let Some(candidate_values) = candidates.get(&key) else {
                continue;
            };
            let [candidate] = candidate_values.as_slice() else {
                continue;
            };
            let Some((edge_endpoints, edge_allowance)) =
                edge_endpoint_contracts.get(edge_id).copied()
            else {
                continue;
            };
            let fit_tolerance = candidate.2.or(edge_tolerance);
            let matches = {
                let Some(coincident_surface) =
                    candidate_endpoints.get(&key).and_then(Option::as_ref)
                else {
                    continue;
                };
                pcurve_matches_edge_endpoint_contract(
                    *coincident_surface,
                    edge_endpoints,
                    edge_allowance,
                    fit_tolerance,
                )
            };
            if !matches {
                if !witnessed_keys.remove(&key) {
                    continue;
                }
                flush(&mut pending, &mut owners)?;
                let fallback = pcurve_surface_endpoints_with_index_and_budget(
                    &model_index,
                    key.1,
                    &candidate.0,
                    None,
                    geometry_budget,
                )?;
                let Some(slot) = candidate_endpoints.get_mut(&key) else {
                    continue;
                };
                *slot = fallback;
                let Some(coincident_surface) = slot.as_ref() else {
                    continue;
                };
                if !pcurve_matches_edge_endpoint_contract(
                    *coincident_surface,
                    edge_endpoints,
                    edge_allowance,
                    fit_tolerance,
                ) {
                    continue;
                }
            }
            let interval = edge_intervals
                .get(edge_id)
                .copied()
                .filter(|interval| {
                    let [lower, upper] = candidate.1;
                    let (lower, upper) = (lower.min(upper), lower.max(upper));
                    let noise = (upper - lower) * EDGE_INTERVAL_RELATIVE_NOISE;
                    interval[0] >= lower
                        && interval[1] <= upper
                        && (interval[0] - lower > noise || upper - interval[1] > noise)
                })
                .unwrap_or(candidate.1);
            owners.push((coedge_id, source_index));
            pending.push(MatchedPcurve {
                curve,
                surface,
                geometry: &candidate.0,
                interval,
                trimmed: interval != candidate.1,
                ends: candidate_endpoints.get(&key).copied().flatten(),
                edge_endpoints,
                edge_tolerance,
                raised: candidate.2,
                departure: None,
            });
            if pending.len() == STATEMENT_BATCH {
                flush(&mut pending, &mut owners)?;
            }
        }
        flush(&mut pending, &mut owners)?;
    }
    let mut existing_pcurves: HashSet<PcurveId, FastBuildHasher> =
        HashSet::with_capacity_and_hasher(
            ir.geometry.pcurves.len() + replacements.len(),
            FastBuildHasher::default(),
        );
    for pcurve in &ir.geometry.pcurves {
        existing_pcurves.insert(pcurve.id.clone());
    }
    let mut coedge_indices =
        HashMap::with_capacity_and_hasher(ir.geometry.coedges.len(), FastBuildHasher::default());
    for (index, coedge) in ir.geometry.coedges.iter().enumerate() {
        if coedge.pcurves.is_empty() {
            coedge_indices.entry(coedge.id.clone()).or_insert(index);
        }
    }
    for (coedge_id, source_index, (geometry, metadata), departure) in replacements {
        let source = &sources[source_index];
        let Some(fin_xmt) = coedge_id
            .as_str()
            .rsplit_once('#')
            .and_then(|(_, value)| value.parse::<u32>().ok())
        else {
            continue;
        };
        let pcurve_id: PcurveId = source.scope.id_from_display_kind(
            source
                .profiles
                .identity
                .kind(crate::xt::identity::XtIdentityKind::IntersectionPcurveCompleted),
            fin_xmt,
        )?;
        if !existing_pcurves.insert(pcurve_id.clone()) {
            continue;
        }
        if let Some(fin) = source.graph.get(NodeKind::Fin, fin_xmt) {
            annotations.note(
                &pcurve_id,
                &source.source_stream,
                cadmpeg_core::decode::u64_from_index(fin.pos()),
                Some(crate::xt::identity::XtAnnotationProfile::label(
                    source.profiles.annotation,
                    crate::xt::identity::XtAnnotationSite::IntersectionPcurve,
                )),
            );
        }
        annotations
            .derived(&pcurve_id, "geometry")
            .map_err(cadmpeg_core::CodecError::from)?;
        if metadata.parameter_range().is_some() {
            annotations
                .derived(&pcurve_id, "metadata.form.parameter_range")
                .map_err(cadmpeg_core::CodecError::from)?;
        }
        if metadata.fit_tolerance().is_some() {
            annotations
                .derived(&pcurve_id, "metadata.form.fit_tolerance")
                .map_err(cadmpeg_core::CodecError::from)?;
        }

        if let Some(departure) = departure {
            raises
                .departures
                .borrow_mut()
                .push((pcurve_id.clone(), departure));
        }
        ir.geometry.pcurves.push(Pcurve {
            id: pcurve_id.clone(),
            geometry,
            metadata,
        });
        if let Some(&coedge_index) = coedge_indices.get(&coedge_id) {
            let coedge = &mut ir.geometry.coedges[coedge_index];
            if coedge.pcurves.is_empty() {
                coedge
                    .pcurves
                    .push(cadmpeg_ir::topology::PcurveUse::new(pcurve_id));
            }
        }
    }
    Ok(())
}

const EDGE_INTERVAL_RELATIVE_NOISE: f64 = 1.0e-6;

const COMPLETED_PCURVE_STATEMENT_WORK: usize = 8_000_000;
const COMPLETED_PCURVE_SAMPLES: usize = 32;
const COMPLETED_PCURVE_FOOT_STEPS: usize = 16;
const COMPLETED_PCURVE_FOOT_TRIALS: usize = 13;
/// Central-difference step of the edge curve's derivative, as a share of the
/// lane's parameter range.
const COMPLETED_PCURVE_DIFFERENCE: f64 = 1.0e-7;

const STATEMENT_BATCH: usize = 512;
const DEPARTURES_PER_WORKER: usize = 8;

struct MatchedPcurve<'a> {
    curve: &'a CurveId,
    surface: &'a SurfaceId,
    geometry: &'a PcurveGeometry,
    interval: [f64; 2],
    trimmed: bool,
    ends: Option<[Point3; 2]>,
    edge_endpoints: [Point3; 2],
    edge_tolerance: Option<f64>,
    raised: Option<f64>,
    departure: Option<f64>,
}

/// What the fit tolerance of a completed pcurve was measured from. The
/// measurement depends on the support order of a blend, which can change
/// after completion.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DepartureStatement {
    pub(super) curve: CurveId,
    pub(super) surface: SurfaceId,
    pub(super) interval: [f64; 2],
    pub(super) trimmed: bool,
    pub(super) edge_endpoints: [Point3; 2],
    pub(super) edge_tolerance: Option<f64>,
    pub(super) raised: f64,
    pub(super) stated: cadmpeg_ir::geometry::pcurve::PcurveMetadata,
}

/// Measures the pcurves of `statements` that lie on a blend of `reordered`, or
/// that copy a moved lane of `rails`, again, and states the new fit tolerance on each that still has the stated
/// metadata. A pcurve that the new order moves away from its edge was completed
/// in the earlier order if it is nearer with its section parameter reversed. It
/// is reversed, with the lane that it copies. Only two measured distances
/// decide that, and the reversed one must be within the bound that its
/// completion admitted: a lane outside it both ways has another fault, such as
/// a jump over the seam of a closed blend, and its distance tells no direction.
/// A pcurve that copies a lane of `rails` has its direction from its support.
/// A pcurve that has no measurement in the new order keeps its
/// direction and states the bound that its completion admitted. Returns how
/// many have no measurement or lie outside that bound.
pub(super) fn restate_departures(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    statements: &[(PcurveId, DepartureStatement)],
    (reordered, rails): (&[SurfaceId], &super::blend::RailLanes),
) -> Result<usize, ResourceLimit> {
    struct Restated<'a> {
        position: usize,
        statement: &'a DepartureStatement,
        distance: Option<f64>,
        flipped: Option<PcurveGeometry>,
        on_rail: bool,
    }
    let reordered: BTreeSet<_> = reordered.iter().collect();
    let statements: BTreeMap<_, _> = statements
        .iter()
        .filter(|(_, statement)| {
            reordered.contains(&statement.surface) || rails.contains_key(&statement.surface)
        })
        .map(|(pcurve, statement)| (pcurve, statement))
        .collect();
    if statements.is_empty() {
        return Ok(0);
    }
    let restated: Vec<_> = {
        let held: Vec<_> = ir
            .geometry
            .pcurves
            .iter()
            .enumerate()
            .filter_map(|(position, pcurve)| {
                let statement = *statements.get(&pcurve.id)?;
                let rail = rails
                    .get(&statement.surface)
                    .and_then(|lanes| lanes.iter().find(|lane| lane.geometry == pcurve.geometry));
                let changed =
                    reordered.contains(&statement.surface) || rail.is_some_and(|lane| lane.moved);
                (changed && pcurve.metadata == statement.stated).then_some((
                    position,
                    statement,
                    rail.is_some(),
                ))
            })
            .collect();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let workers = cadmpeg_core::parallelism();
        if workers > 1 && held.len() >= 2 {
            index.warm_procedural();
        }
        let budget =
            GeometryWorkBudget::from_context(ctx, super::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK);
        let measured = |lanes: &[(&DepartureStatement, &PcurveGeometry)]| {
            let mut matched: Vec<_> = lanes
                .iter()
                .map(|(statement, geometry)| statement.lane(geometry))
                .collect();
            let schedule = if lanes.len() >= 2 {
                Schedule::at_once(workers)
            } else {
                Schedule::default()
            };
            measure_departures(
                &index,
                &budget,
                &mut matched,
                schedule,
                Some(std::time::Instant::now()),
            )?;
            Ok::<_, ResourceLimit>(
                matched
                    .iter()
                    .map(MatchedPcurve::distance)
                    .collect::<Vec<_>>(),
            )
        };
        let as_stated: Vec<_> = held
            .iter()
            .map(|&(position, statement, _)| (statement, &ir.geometry.pcurves[position].geometry))
            .collect();
        let mut found: Vec<_> = held
            .iter()
            .zip(measured(&as_stated)?)
            .map(|(&(position, statement, on_rail), distance)| Restated {
                position,
                statement,
                distance,
                flipped: None,
                on_rail,
            })
            .collect();
        let farther: Vec<_> = found
            .iter()
            .enumerate()
            .filter(|(_, lane)| {
                !lane.on_rail
                    && lane
                        .distance
                        .is_some_and(|distance| !lane.statement.confirms(distance))
            })
            .filter_map(|(slot, lane)| {
                let geometry = &ir.geometry.pcurves[lane.position].geometry;
                let flipped = super::blend::section_parameter_flipped(geometry)?;
                Some((slot, lane.statement, flipped))
            })
            .collect();
        let reversed: Vec<_> = farther
            .iter()
            .map(|(_, statement, geometry)| (*statement, geometry))
            .collect();
        let reversed = measured(&reversed)?;
        for ((slot, _, geometry), distance) in farther.into_iter().zip(reversed) {
            let lane = &mut found[slot];
            if distance
                .zip(lane.distance)
                .is_some_and(|(reversed, stated)| {
                    reversed < stated && lane.statement.admits(reversed)
                })
            {
                lane.distance = distance;
                lane.flipped = Some(geometry);
            }
        }
        found
            .into_iter()
            .map(|lane| (lane.position, lane.distance, lane.flipped))
            .collect()
    };
    let mut unconfirmed = 0;
    let mut lanes = Vec::new();
    for (position, distance, flipped) in restated {
        let pcurve = &mut ir.geometry.pcurves[position];
        let statement = statements[&pcurve.id];
        if !distance.is_some_and(|distance| statement.admits(distance)) {
            unconfirmed += 1;
        }
        pcurve.metadata = statement.restated(distance);
        if let Some(flipped) = flipped {
            let surface = &statement.surface;
            let before = std::mem::replace(&mut pcurve.geometry, flipped.clone());
            lanes.push((surface, before, flipped));
        }
    }
    if lanes.is_empty() {
        return Ok(unconfirmed);
    }
    for procedural in &mut ir.geometry.procedural_curves {
        let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
        else {
            continue;
        };
        let copied: Vec<_> = context
            .sides()
            .iter()
            .enumerate()
            .filter_map(|(side, support)| {
                let pcurve = support
                    .pcurve
                    .as_ref()
                    .filter(|pcurve| pcurve.parameter_range.is_none())?;
                let (_, _, flipped) = lanes.iter().find(|(surface, before, _)| {
                    support.surface.as_ref() == Some(*surface) && pcurve.geometry == *before
                })?;
                Some((side, flipped.clone()))
            })
            .collect();
        if copied.is_empty() {
            continue;
        }
        procedural.edit_definition(|definition| {
            if let ProceduralCurveDefinition::Intersection { context, .. } = definition {
                for (side, flipped) in copied {
                    context.set_unmapped_pcurve(side, Some(flipped));
                }
            }
        });
    }
    Ok(unconfirmed)
}

impl DepartureStatement {
    /// Whether a pcurve at `distance` from its edge is as near as it was when
    /// it was completed. A statement of the whole bound can stand for a lane
    /// without a measurement, so it confirms nothing.
    fn confirms(&self, distance: f64) -> bool {
        self.stated
            .fit_tolerance()
            .is_some_and(|fit| distance <= fit.get() && fit.get() < self.raised)
    }

    /// Whether `distance` is within the bound of the completion.
    fn admits(&self, distance: f64) -> bool {
        distance <= self.raised + LINEAR_RESOLUTION_MM
    }

    /// The metadata with `distance` as the fit tolerance, or the bound that the
    /// completion admitted where there is no measured distance.
    fn restated(&self, distance: Option<f64>) -> cadmpeg_ir::geometry::pcurve::PcurveMetadata {
        cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
            None,
            self.stated.parameter_range(),
            cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(
                distance.unwrap_or(self.raised),
            )
            .ok(),
        )
    }

    fn lane<'a>(&'a self, geometry: &'a PcurveGeometry) -> MatchedPcurve<'a> {
        MatchedPcurve {
            curve: &self.curve,
            surface: &self.surface,
            geometry,
            interval: self.interval,
            trimmed: self.trimmed,
            ends: None,
            edge_endpoints: self.edge_endpoints,
            edge_tolerance: self.edge_tolerance,
            raised: Some(self.raised),
            departure: None,
        }
    }
}

impl MatchedPcurve<'_> {
    /// The measured distance from the edge, which its own tolerance and its
    /// ends can raise. `None` where a part of it has no measurement.
    fn distance(&self) -> Option<f64> {
        let (ends, departure) = self.ends.zip(self.departure)?;
        let [a, b] = self.edge_endpoints;
        let along = ends[0].distance(a).max(ends[1].distance(b));
        let across = ends[0].distance(b).max(ends[1].distance(a));
        Some(
            (departure + LINEAR_RESOLUTION_MM)
                .max(along.min(across))
                .max(self.edge_tolerance.unwrap_or(0.0)),
        )
    }

    fn metadata(&self) -> Option<cadmpeg_ir::geometry::pcurve::PcurveMetadata> {
        let parameter_range = (super::pcurves::pcurve_parameter_range(self.geometry)
            != Some(self.interval))
        .then_some(self.interval);
        let fit_tolerance = match (self.raised, self.distance()) {
            (Some(raised), Some(distance)) => Some(raised.min(distance)),
            _ => self.raised.or(self.edge_tolerance),
        };
        Some(cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
            None,
            parameter_range
                .map(|range| cadmpeg_ir::scalar::FiniteVector::new(range).ok_or(()))
                .transpose()
                .ok()?,
            fit_tolerance
                .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new)
                .transpose()
                .ok()?,
        ))
    }

    fn measure(
        &self,
        index: &cadmpeg_ir::index::ModelIndex<'_>,
        budget: &GeometryWorkBudget<'_>,
    ) -> Result<Measured, ResourceLimit> {
        let ends = match self.ends {
            Some(ends) if !self.trimmed => Some(ends),
            _ => {
                let at = |t| pcurve_surface_point(index, self.surface, self.geometry, t, budget);
                let first = at(self.interval[0])?;
                let last = at(self.interval[1])?;
                first.zip(last).map(|(a, b)| [a, b])
            }
        };
        if self.raised.is_none() || ends.is_none() {
            return Ok((ends, None));
        }
        let departure = completed_pcurve_departure(
            index,
            (self.curve, self.surface),
            self.geometry,
            (self.interval, self.trimmed),
            budget,
        )?;
        Ok((ends, departure))
    }

    fn finish(
        &mut self,
        index: &cadmpeg_ir::index::ModelIndex<'_>,
        parent: &GeometryWorkBudget<'_>,
    ) -> Result<(), ResourceLimit> {
        (self.ends, self.departure) =
            self.measure(index, &parent.phase(COMPLETED_PCURVE_STATEMENT_WORK))?;
        Ok(())
    }
}

type Measured = (Option<[Point3; 2]>, Option<f64>);

fn measure_departures(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    budget: &GeometryWorkBudget<'_>,
    statements: &mut [MatchedPcurve<'_>],
    schedule: Schedule,
    started: Option<std::time::Instant>,
) -> Result<(), ResourceLimit> {
    let mut done = 0;
    while done < statements.len() && started.is_none_or(|t| t.elapsed() < schedule.serial_span) {
        statements[done].finish(index, budget)?;
        done += 1;
    }
    let rest = &mut statements[done..];
    let min_parallel = if started.is_none() {
        8
    } else if schedule.serial_span.is_zero() {
        2
    } else {
        4
    };
    if rest.len() < min_parallel || schedule.workers <= 1 {
        for statement in rest {
            statement.finish(index, budget)?;
        }
        return Ok(());
    }
    for batch in rest.chunks_mut(DEPARTURES_PER_WORKER * schedule.workers.max(1)) {
        let forks = budget
            .frozen_blend_frame_cache()
            .map_or_else(Vec::new, |frozen| {
                budget
                    .ctx
                    .fork_each(schedule.workers, batch, |ctx, statement| {
                        let work = GeometryWorkBudget::forked(
                            ctx,
                            COMPLETED_PCURVE_STATEMENT_WORK,
                            &frozen,
                        );
                        let measured = statement.measure(index, &work).ok()?;
                        Some((measured, work.into_blend_frame_fork()?))
                    })
            });
        let mut forks = forks.into_iter();
        for statement in &mut *batch {
            let measured = forks.next().and_then(|fork| {
                (budget.admits_blend_frame_fork(&fork.value.1) && budget.ctx.commit_fork(&fork))
                    .then_some(fork.value)
            });
            match measured {
                Some((measured, cache)) => {
                    budget.absorb_blend_frame_fork(cache);
                    (statement.ends, statement.departure) = measured;
                }
                None => {
                    statement.finish(index, budget)?;
                }
            }
        }
    }
    Ok(())
}

pub(super) fn pcurve_surface_point(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    pcurve: &PcurveGeometry,
    parameter: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
        geometry_budget.ctx,
        pcurve,
        parameter,
    ))?
    else {
        return Ok(None);
    };
    super::blend::decoded_surface_point_inner_with_budget(
        index,
        surface,
        uv.u,
        uv.v,
        0,
        geometry_budget,
    )
}

fn completed_pcurve_departure(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    (curve, surface): (&CurveId, &SurfaceId),
    pcurve: &PcurveGeometry,
    (range, edge_interval): ([f64; 2], bool),
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<f64>, ResourceLimit> {
    let [lower, upper] = range;
    let Some([low, high]) = (if edge_interval {
        Some(range)
    } else {
        super::pcurves::pcurve_parameter_range(pcurve)
    }) else {
        return Ok(None);
    };
    let step = (upper - lower) * COMPLETED_PCURVE_DIFFERENCE;
    if !(step > 0.0 && step.is_finite()) {
        return Ok(None);
    }
    let at = |parameter: f64| {
        super::blend::model_curve_point_with_index_and_budget(
            index,
            curve,
            parameter,
            geometry_budget,
        )
    };
    let jet = |parameter: FiniteReal| {
        let parameter = parameter.get();
        let Some(point) = at(parameter)?.and_then(FinitePoint3::new) else {
            return Ok(None);
        };
        let (behind, ahead) = ((parameter - step).max(lower), (parameter + step).min(upper));
        let tangent = match (at(behind)?, at(ahead)?) {
            (Some(before), Some(after)) => {
                FiniteVector3::new(after.vector_from(before).scale(1.0 / (ahead - behind)))
            }
            _ => None,
        };
        Ok::<_, ResourceLimit>(Some(FootJet {
            partials: tangent.map(|tangent| [tangent]),
            ..FootJet::new(point)
        }))
    };
    let search = FootSearch {
        axes: [FootAxis::between([lower, upper])],
        steps: COMPLETED_PCURVE_FOOT_STEPS,
        trials: COMPLETED_PCURVE_FOOT_TRIALS,
        reach: 0.0,
    };
    let mut departure = 0.0_f64;
    for sample in 0..=COMPLETED_PCURVE_SAMPLES {
        let fraction = cadmpeg_core::convert::f64_from_index(sample).unwrap_or(0.0)
            / cadmpeg_core::convert::f64_from_index(COMPLETED_PCURVE_SAMPLES).unwrap_or(1.0);
        let t = low + (high - low) * fraction;
        let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
            geometry_budget.ctx,
            pcurve,
            t,
        ))?
        else {
            return Ok(None);
        };
        let point = super::blend::direct_surface_point_or(
            index,
            surface,
            uv.u,
            uv.v,
            geometry_budget,
            || {
                super::blend::blend_surface_point_inner_with_index_and_budget(
                    index,
                    surface,
                    uv.u,
                    uv.v,
                    1,
                    geometry_budget,
                )
            },
        )?;
        let Some(point) = point else {
            return Ok(None);
        };
        let Some(t) = FiniteReal::new(t) else {
            return Ok(None);
        };
        let Some(foot) = curve_foot(&search, point, t, &jet)? else {
            return Ok(None);
        };
        departure = departure.max(foot.distance);
    }
    Ok(departure.is_finite().then_some(departure))
}

/// Session-backed test entry point for support-UV completion.
#[cfg(any(test, feature = "test-support"))]
pub fn complete_support_uv(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    pending: &[PendingExt11SupportUv],
) -> Result<bool, cadmpeg_core::CodecError> {
    let support_budget = new_support_uv_budget();
    let coupled_support_budget = new_support_uv_budget();
    let geometry_budget =
        GeometryWorkBudget::from_context(ctx, super::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK);
    complete_support_uv_with_budget(
        ir,
        pending,
        &support_budget,
        &geometry_budget,
        &coupled_support_budget,
        &geometry_budget,
    )
}

/// Session-backed test entry point for coupled support-UV completion with a chosen work limit.
#[cfg(any(test, feature = "test-support"))]
pub fn complete_coupled_support_uv_with_geometry_budget_for_test(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    pending: &[PendingExt11SupportUv],
    geometry_work: usize,
) -> Result<bool, cadmpeg_core::CodecError> {
    let coupled_support_budget = new_support_uv_budget();
    let geometry_budget = GeometryWorkBudget::from_context(ctx, geometry_work);
    let mut failed_attempts = BTreeMap::new();

    complete_coupled_support_uv(
        false,
        ir,
        pending,
        (
            &coupled_support_budget,
            &geometry_budget,
            SupportUvLaneWork::default(),
        ),
        cadmpeg_core::parallelism(),
        &mut failed_attempts,
        (&mut BTreeMap::new(), &CompletionLedger::default()),
    )
}

/// Session-backed test entry point for support-UV completion with explicit budgets.
#[cfg(any(test, feature = "test-support"))]
pub fn complete_support_uv_with_budget(
    ir: &mut CadIr,
    pending: &[PendingExt11SupportUv],
    support_budget: &WorkBudget,
    geometry_budget: &GeometryWorkBudget<'_>,
    coupled_support_budget: &WorkBudget,
    coupled_geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let mut endpoint_witnesses = BTreeMap::new();
    let raises = CompletionLedger::default();
    let exhausted = complete_support_uv_with_budget_and_endpoint_witnesses(
        ir,
        pending,
        (support_budget, geometry_budget),
        (coupled_support_budget, coupled_geometry_budget),
        SupportUvCompletionScope {
            raises: &raises,
            endpoint_witnesses: &mut endpoint_witnesses,
            lane_work: crate::xt::carrier::support_uv::SupportUvLaneWork::default(),
            workers: cadmpeg_core::parallelism(),
        },
    )?;
    Ok(exhausted)
}

/// Session-backed test entry point for EXT11 support-UV completion.
#[cfg(any(test, feature = "test-support"))]
pub fn complete_ext11_support_uv(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    pending: &[PendingExt11SupportUv],
) -> Result<(), cadmpeg_core::CodecError> {
    let geometry_budget =
        GeometryWorkBudget::from_context(ctx, super::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK);

    complete_ext11_support_uv_with_budget(ir, pending, &geometry_budget)
}

/// Session-backed test entry point for support-UV invalidation.
#[cfg(any(test, feature = "test-support"))]
pub fn invalidate_inconsistent_support_uv(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    pending: &[PendingExt11SupportUv],
) -> Result<(), cadmpeg_core::CodecError> {
    let geometry_budget =
        GeometryWorkBudget::from_context(ctx, super::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK);
    let support_budget = WorkBudget::new(MAX_SUPPORT_UV_SAMPLES);

    invalidate_inconsistent_support_uv_with_validated_lanes_and_status(
        ctx,
        ir,
        pending,
        &BTreeSet::new(),
        &support_budget,
        &geometry_budget,
        None,
    )?;
    Ok(())
}

/// Session-backed test entry point for support-UV assignment.
#[cfg(any(test, feature = "test-support"))]
pub fn assign_ext11_support_uv_to_surfaces(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    surfaces: [&SurfaceId; 2],
    points: &[Point3],
    fit_tolerance: f64,
    lanes: &SupportUv,
) -> Result<Option<SupportUv>, cadmpeg_core::CodecError> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let geometry_budget =
        GeometryWorkBudget::from_context(ctx, super::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK);

    assign_ext11_support_uv_to_surfaces_with_index(
        &index,
        surfaces,
        points,
        fit_tolerance,
        lanes,
        &geometry_budget,
    )
}

/// Session-backed test entry point for coupled support-UV completion.
#[cfg(any(test, feature = "test-support"))]
pub fn complete_coupled_support_uv_for_test(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    pending: &[PendingExt11SupportUv],
) -> Result<(), cadmpeg_core::CodecError> {
    complete_coupled_support_uv_with_geometry_budget_for_test(
        ctx,
        ir,
        pending,
        super::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK,
    )?;
    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
fn new_support_uv_budget() -> WorkBudget {
    WorkBudget::new(MAX_SUPPORT_UV_SAMPLES)
}

#[cfg(test)]
mod tests;
