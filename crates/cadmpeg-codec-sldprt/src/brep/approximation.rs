// SPDX-License-Identifier: Apache-2.0

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::parallelism::Schedule;
use cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain;
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::report::loss::LossNote;

use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use cadmpeg_parasolid::xt::emitted::project::ApproximationEvent;
use cadmpeg_parasolid::xt::emitted::replay_solves::{lease_workers, CompactInputKey, ReplaySolves};

use crate::loss::SldprtLossCode;

const SUPPORT_PROJECTION_WORK: usize = 1_000_000;

fn check_schedule(checks: usize, workers: usize) -> Schedule {
    if checks >= 16 {
        Schedule::at_once(workers)
    } else {
        Schedule {
            workers,
            ..Schedule::default()
        }
    }
}

const SIDE_PCURVE_STEPS: u32 = 32;

/// The departure above which the decoder states a sampled support distance:
/// the fit tolerance the construction states, and not less than the linear
/// resolution of the model (`sldprt.md` §7.3).
fn sampled_threshold(stated: Option<f64>) -> f64 {
    stated.map_or(LINEAR_RESOLUTION_MM, |stated| {
        stated.max(LINEAR_RESOLUTION_MM)
    })
}

fn states_coarse_tolerance(stated: Option<f64>) -> bool {
    stated.is_some_and(|stated| stated > LINEAR_RESOLUTION_MM)
}

/// Count a declared fit tolerance, unless it is within the linear resolution:
/// such a cache is exact at that resolution (`sldprt.md` §7.3).
fn count_declared(count: &mut Count, tolerance: f64) {
    if tolerance > LINEAR_RESOLUTION_MM {
        count.add(tolerance);
    }
}

#[derive(Default)]
struct SupportDeviation {
    maximum: f64,
    complete: bool,
}

#[derive(Clone, Default)]
struct Count {
    count: usize,
    largest: f64,
}

fn bump_counter(slot: &mut usize) {
    if let Some(next) = slot.checked_add(1_usize) {
        *slot = next;
    } else {
        debug_assert!(false, "approximation counter overflow");
    }
}

impl Count {
    fn add(&mut self, tolerance: f64) {
        bump_counter(&mut self.count);
        self.largest = self.largest.max(tolerance);
    }
}

#[derive(Clone, Default)]
struct Measured {
    count: usize,
    largest: f64,
    above_stated: usize,
}

impl Measured {
    fn add(&mut self, departure: f64, above_stated: bool) {
        bump_counter(&mut self.count);
        self.largest = self.largest.max(departure);
        if above_stated {
            bump_counter(&mut self.above_stated);
        }
    }
}

fn measured_note(count: &Measured, opening: &str, size: &str, kept: &str) -> String {
    let resolution_alone = match count.count.checked_sub(count.above_stated) {
        Some(diff) => diff,
        None => {
            debug_assert!(false, "above_stated exceeded total measured count");
            0
        }
    };
    format!(
        "{opening} above the bound they carry: {} above the fit tolerance that their construction \
         states, {resolution_alone} above the {LINEAR_RESOLUTION_MM} mm linear resolution alone; \
         largest sampled {size} {} mm; {kept}.",
        count.above_stated, count.largest,
    )
}

#[derive(Clone, Default)]
pub(crate) struct ApproximationCounts {
    intersection: Count,
    surface_curve: Count,
    blend: Count,
    inverse_boundary: Count,
    tilted_circle_line: Count,
    boundary_pcurve: Count,
    absent_tolerance: usize,
    seam_crossings: usize,
    support_deviation: Measured,
    support_projection_unresolved: usize,
    side_pcurve: Measured,
    side_pcurve_unresolved: usize,
}

struct ModelLookups<'a> {
    records: TopologyRecords<'a>,
    surface_stamps: std::collections::HashMap<
        &'a cadmpeg_ir::ids::SurfaceId,
        Option<CompactInputKey>,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >,
}

impl<'a> ModelLookups<'a> {
    fn new(model: &'a cadmpeg_ir::brep::Topology) -> Self {
        Self {
            records: TopologyRecords::new(model),
            surface_stamps: std::collections::HashMap::default(),
        }
    }
}

impl ApproximationCounts {
    pub(super) fn measure_model(
        &mut self,
        model: &cadmpeg_ir::brep::Topology,
        solves: Option<&ReplaySolves>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let mut lookups = ModelLookups::new(model);
        self.intersection_supports_with(model, solves, &mut lookups)?;
        let requested = cadmpeg_core::parallelism();
        self.intersection_side_pcurves_with(model, solves, &mut lookups, requested)?;
        self.boundary_pcurves(&lookups.records);
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn intersection_supports(
        &mut self,
        model: &cadmpeg_ir::brep::Topology,
        solves: Option<&ReplaySolves>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let mut lookups = ModelLookups::new(model);
        self.intersection_supports_with(model, solves, &mut lookups)
    }

    fn intersection_supports_with<'a>(
        &mut self,
        model: &'a cadmpeg_ir::brep::Topology,
        solves: Option<&ReplaySolves>,
        lookups: &mut ModelLookups<'a>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        use cadmpeg_ir::geometry::{procedural_curves::ProceduralCurveDefinition, CurveGeometry};

        type SupportCheck<'a> = (
            &'a CurveGeometry,
            Option<CompactInputKey>,
            [Option<(
                &'a cadmpeg_ir::geometry::SurfaceGeometry,
                Option<CompactInputKey>,
            )>; 2],
            Option<f64>,
        );

        let mut checks = Vec::new();
        for curve in &model.curves {
            let CurveGeometry::Procedural {
                construction,
                cache: Some(_),
            } = &curve.geometry
            else {
                continue;
            };
            let Some(procedural) = lookups.records.procedural_curves(construction.as_str()) else {
                continue;
            };
            let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
            else {
                continue;
            };
            let curve_stamp = solves.and_then(|solves| solves.support_curve_stamp(&curve.geometry));
            let stated = procedural
                .definition()
                .stated_cache_fit_tolerance()
                .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get);
            let [first, second] = context.sides();
            let sides = [first, second].map(|side| {
                side.surface.as_ref().and_then(|id| {
                    let surface = lookups.records.surfaces(id.as_str())?;
                    let stamp = solves.and_then(|solves| {
                        *lookups
                            .surface_stamps
                            .entry(&surface.id)
                            .or_insert_with(|| solves.support_surface_stamp(&surface.geometry))
                    });
                    Some((&surface.geometry, stamp))
                })
            });
            checks.push((&curve.geometry, curve_stamp, sides, stated));
        }
        if checks.is_empty() {
            return Ok(());
        }
        let check_one = |(curve, curve_stamp, sides, stated): SupportCheck<'_>| {
            let mut maximum: f64 = 0.0;
            let mut complete = true;
            for (surface, surface_stamp) in sides.into_iter().flatten() {
                let (side_max, side_complete) = match solves {
                    Some(solves) => solves.support_deviation(curve_stamp, surface_stamp, || {
                        let measured = support_deviation(curve, surface)?;
                        Ok((measured.maximum, measured.complete))
                    })?,
                    None => {
                        let measured = support_deviation(curve, surface)?;
                        (measured.maximum, measured.complete)
                    }
                };
                maximum = maximum.max(side_max);
                complete &= side_complete;
            }
            Ok::<_, cadmpeg_core::decode::ResourceLimit>((maximum, complete, stated))
        };
        let requested = cadmpeg_core::parallelism().min(checks.len());
        let (permit, workers) = lease_workers(solves, requested);
        let schedule = check_schedule(checks.len(), workers);
        let checked = schedule.map(checks.len(), |index| check_one(checks[index]));
        drop(permit);
        for outcome in checked {
            let (maximum, complete, stated) = outcome?;
            if maximum > sampled_threshold(stated) {
                self.support_deviation
                    .add(maximum, states_coarse_tolerance(stated));
            }
            if !complete {
                bump_counter(&mut self.support_projection_unresolved);
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn intersection_side_pcurves(
        &mut self,
        model: &cadmpeg_ir::brep::Topology,
        solves: Option<&ReplaySolves>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let requested = cadmpeg_core::parallelism();
        self.intersection_side_pcurves_with_workers(model, solves, requested)
    }

    #[cfg(test)]
    fn intersection_side_pcurves_with_workers(
        &mut self,
        model: &cadmpeg_ir::brep::Topology,
        solves: Option<&ReplaySolves>,
        requested_workers: usize,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let mut lookups = ModelLookups::new(model);
        self.intersection_side_pcurves_with(model, solves, &mut lookups, requested_workers)
    }

    fn intersection_side_pcurves_with<'a>(
        &mut self,
        model: &'a cadmpeg_ir::brep::Topology,
        solves: Option<&ReplaySolves>,
        lookups: &mut ModelLookups<'a>,
        requested_workers: usize,
    ) -> Result<(), cadmpeg_core::CodecError> {
        use std::collections::HashMap;

        use cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide;
        use cadmpeg_ir::geometry::nurbs::NurbsCurve;
        use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
        use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SurfaceGeometry};
        use cadmpeg_ir::identity_hash::FastBuildHasher;
        use cadmpeg_ir::scalar::DirectedParameterRange;
        use cadmpeg_ir::scalar::ParameterInterval;

        #[derive(Default)]
        struct Lane {
            largest: f64,
            exceeds: bool,
            above_stated: bool,
            unresolved: bool,
        }

        struct Check<'a> {
            construction: &'a str,
            side: usize,
            chart: &'a NurbsCurve,
            pcurve: &'a SupportPcurve,
            support: &'a IntcurveSupportSide,
            surface: &'a SurfaceGeometry,
            solved: ParameterInterval,
            stamps: [Option<CompactInputKey>; 3],
            stated: Option<f64>,
        }

        let mut checks = Vec::new();
        for curve in &model.curves {
            let CurveGeometry::Procedural {
                construction,
                cache: Some(SolvedCurveGeometry::Nurbs(chart)),
            } = &curve.geometry
            else {
                continue;
            };
            let Some(procedural) = lookups.records.procedural_curves(construction.as_str()) else {
                continue;
            };
            let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
            else {
                continue;
            };
            let stated = procedural
                .definition()
                .stated_cache_fit_tolerance()
                .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get);
            let chart_stamp = solves.and_then(|solves| solves.support_curve_stamp(&curve.geometry));
            let solved = context.parameter_range();
            for (side, support) in context.sides().iter().enumerate() {
                let Some(pcurve) = support.pcurve.as_ref() else {
                    continue;
                };
                let Some(surface) = support
                    .surface
                    .as_ref()
                    .and_then(|id| lookups.records.surfaces(id.as_str()))
                else {
                    continue;
                };
                let surface_stamp = solves.and_then(|solves| {
                    *lookups
                        .surface_stamps
                        .entry(&surface.id)
                        .or_insert_with(|| solves.support_surface_stamp(&surface.geometry))
                });
                let pcurve_stamp = solves.and_then(|solves| {
                    solves.support_pcurve_stamp(
                        &pcurve.geometry,
                        solved.endpoints(),
                        support
                            .pcurve_parameter_range()
                            .map(DirectedParameterRange::endpoints),
                    )
                });
                checks.push(Check {
                    construction: construction.as_str(),
                    side,
                    chart,
                    pcurve,
                    support,
                    surface: &surface.geometry,
                    solved,
                    stamps: [chart_stamp, surface_stamp, pcurve_stamp],
                    stated,
                });
            }
        }
        if checks.is_empty() {
            return Ok(());
        }
        let requested = requested_workers.min(checks.len());
        let (permit, workers) = lease_workers(solves, requested);
        let check_one = |check: &Check<'_>| {
            let run = || {
                side_pcurve_departure(
                    check.chart,
                    check.pcurve,
                    check.support,
                    check.surface,
                    check.solved,
                )
                .map(|measured| (measured.maximum, measured.complete))
            };
            let [chart, surface, pcurve] = check.stamps;
            let measured = match solves {
                Some(solves) => solves.support_side_departure(chart, surface, pcurve, run)?,
                None => run()?,
            };
            Ok::<_, cadmpeg_core::decode::ResourceLimit>(measured)
        };
        let schedule = check_schedule(checks.len(), workers);
        let checked = schedule.map(checks.len(), |index| check_one(&checks[index]));
        drop(permit);
        let mut lanes: HashMap<(&str, usize), Lane, FastBuildHasher> = HashMap::default();
        for (check, outcome) in checks.iter().zip(checked) {
            let (maximum, complete) = outcome?;
            let lane = lanes.entry((check.construction, check.side)).or_default();
            lane.largest = lane.largest.max(maximum);
            lane.exceeds |= maximum > sampled_threshold(check.stated);
            lane.above_stated |= lane.exceeds && states_coarse_tolerance(check.stated);
            lane.unresolved |= !complete;
        }
        for lane in lanes.values() {
            if lane.exceeds {
                self.side_pcurve.add(lane.largest, lane.above_stated);
            }
            if lane.unresolved {
                bump_counter(&mut self.side_pcurve_unresolved);
            }
        }
        Ok(())
    }

    pub(super) fn surface_curve(&mut self, tolerance: f64) {
        count_declared(&mut self.surface_curve, tolerance);
    }

    pub(super) fn blend(&mut self, tolerance: f64) {
        count_declared(&mut self.blend, tolerance);
    }

    pub(super) fn inverse_boundary(&mut self, distance: f64) {
        self.inverse_boundary.add(distance);
    }

    fn boundary_pcurves(&mut self, records: &TopologyRecords<'_>) {
        use std::collections::{HashMap, HashSet};

        use cadmpeg_ir::geometry::{procedural_curves::ProceduralCurveDefinition, CurveGeometry};
        use cadmpeg_ir::identity_hash::FastBuildHasher;
        use cadmpeg_parasolid::xt::emitted::fit::FIT_TOLERANCE_MM;

        let model = records.geometry();
        let curve_chart_tolerances: HashMap<_, f64, FastBuildHasher> = model
            .curves
            .iter()
            .filter_map(|curve| {
                let CurveGeometry::Procedural {
                    construction,
                    cache: Some(_),
                } = &curve.geometry
                else {
                    return None;
                };
                let procedural = records.procedural_curves(construction.as_str())?;
                if !matches!(
                    procedural.definition(),
                    ProceduralCurveDefinition::Intersection { .. }
                ) {
                    return None;
                }
                let tolerance = procedural
                    .definition()
                    .stated_cache_fit_tolerance()
                    .map_or(0.0, cadmpeg_ir::geometry::legacy_cache::FitTolerance::get);
                Some((curve.id.as_str(), tolerance))
            })
            .collect();
        let edge_chart_tolerances: HashMap<_, f64, FastBuildHasher> = model
            .edges
            .iter()
            .filter_map(|edge| {
                let tolerance = edge
                    .curve()
                    .and_then(|curve| curve_chart_tolerances.get(curve.as_str()).copied())?;
                Some((edge.id.as_str(), tolerance))
            })
            .collect();
        let mut pcurve_tolerances: HashMap<_, (f64, f64), FastBuildHasher> = HashMap::default();
        let mut ordered_ids: Vec<&str> = Vec::new();
        let mut seen_ids: HashSet<&str, FastBuildHasher> = HashSet::default();
        for coedge in &model.coedges {
            let chart_tolerance = edge_chart_tolerances
                .get(coedge.edge.as_str())
                .copied()
                .unwrap_or(0.0);
            for used in &coedge.pcurves {
                let id = used.pcurve.as_str();
                if id.contains(":pcurve#cylinder:") || id.contains(":pcurve#nurbs-surface-cache:") {
                    continue;
                }
                let Some(pcurve) = records.pcurves(id) else {
                    continue;
                };
                let Some(fit) = pcurve
                    .metadata
                    .fit_tolerance()
                    .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get)
                else {
                    continue;
                };
                if seen_ids.insert(id) {
                    ordered_ids.push(id);
                }
                pcurve_tolerances
                    .entry(id)
                    .and_modify(|(stored_fit, max_chart)| {
                        *stored_fit = stored_fit.max(fit);
                        *max_chart = max_chart.max(chart_tolerance);
                    })
                    .or_insert((fit, chart_tolerance));
            }
        }
        for id in ordered_ids {
            let Some(&(fit, chart_tolerance)) = pcurve_tolerances.get(id) else {
                continue;
            };
            if fit > FIT_TOLERANCE_MM && fit > chart_tolerance {
                self.boundary_pcurve.add(fit);
            }
        }
    }

    pub(super) fn record(&mut self, event: ApproximationEvent) {
        match event {
            ApproximationEvent::Intersection(tolerance) => match tolerance {
                Some(tolerance) => count_declared(&mut self.intersection, tolerance),
                None => bump_counter(&mut self.absent_tolerance),
            },
            ApproximationEvent::SurfaceCurve(tolerance) => self.surface_curve(tolerance),
            ApproximationEvent::Blend(tolerance) => self.blend(tolerance),
            ApproximationEvent::InverseBoundary(distance) => self.inverse_boundary(distance),
            ApproximationEvent::TiltedCircleLine(tolerance) => {
                count_declared(&mut self.tilted_circle_line, tolerance);
            }
            ApproximationEvent::ChartSeamCrossing => bump_counter(&mut self.seam_crossings),
        }
    }

    pub(super) fn take_notes(&mut self) -> Vec<LossNote> {
        let counts = std::mem::take(self);
        let mut notes = Vec::new();
        for (count, kind, size) in [
            (
                counts.intersection,
                "intersection chart curve(s)",
                "fit tolerance",
            ),
            (
                counts.surface_curve,
                "fitted surface-parameter curve(s)",
                "sampled fit tolerance",
            ),
            (counts.blend, "fitted blend surface(s)", "fit tolerance"),
            (
                counts.inverse_boundary,
                "inverse NURBS boundary cache(s)",
                "sampled maximum distance",
            ),
            (
                counts.tilted_circle_line,
                "cylinder line pcurve(s) of circles tilted from the cylinder axis",
                "fit tolerance",
            ),
            (
                counts.boundary_pcurve,
                "boundary pcurve(s)",
                "fit tolerance",
            ),
        ] {
            if count.count > 0 {
                notes.push(SldprtLossCode::GeometryCarrierApproximated.note(format!(
                    "{} {kind} use approximate carriers; largest {size} {} mm.",
                    count.count, count.largest,
                )));
            }
        }
        if counts.seam_crossings > 0 {
            notes.push(
                SldprtLossCode::GeometryChartSeamCrossingAssumed.note(format!(
                "{} bounded intersection curve(s) state a parameter outside the domain of their \
                 closed chart; the chart parameter repeats with the period of the domain.",
                counts.seam_crossings,
            )),
            );
        }
        if counts.support_deviation.count > 0 {
            notes.push(
                SldprtLossCode::GeometryCarrierApproximated.note(measured_note(
                    &counts.support_deviation,
                    &format!(
                        "{} intersection chart curve(s) have sampled support projection distances",
                        counts.support_deviation.count
                    ),
                    "deviation",
                    "the stored support surfaces are retained",
                )),
            );
        }
        if counts.side_pcurve.count > 0 {
            notes.push(
                SldprtLossCode::GeometryCarrierApproximated.note(measured_note(
                    &counts.side_pcurve,
                    &format!(
                    "{} intersection support pcurve(s) depart from the model-space curve between \
                     chart parameters",
                    counts.side_pcurve.count
                ),
                    "departure",
                    "the support surfaces and lanes are retained",
                )),
            );
        }
        if counts.side_pcurve_unresolved > 0 {
            notes.push(SldprtLossCode::GeometryCarrierApproximated.note(format!(
                "{} intersection support pcurve(s) have unresolved samples; their complete departure from the model-space curve is not measured.",
                counts.side_pcurve_unresolved,
            )));
        }
        if counts.support_projection_unresolved > 0 {
            notes.push(SldprtLossCode::GeometryCarrierApproximated.note(format!(
                "{} intersection chart curve(s) have unresolved support projections; their complete support deviation is not measured.",
                counts.support_projection_unresolved,
            )));
        }
        if counts.absent_tolerance > 0 {
            notes.push(SldprtLossCode::GeometryCarrierApproximated.note(format!(
                "{} intersection chart curve(s) use approximate carriers with absent source tolerance; largest fit tolerance unavailable.",
                counts.absent_tolerance,
            )));
        }
        notes
    }
}

fn side_pcurve_departure(
    chart: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    pcurve: &cadmpeg_ir::geometry::procedural_curves::SupportPcurve,
    side: &cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide,
    surface: &cadmpeg_ir::geometry::SurfaceGeometry,
    solved: cadmpeg_ir::scalar::ParameterInterval,
) -> Result<SupportDeviation, cadmpeg_core::decode::ResourceLimit> {
    use cadmpeg_ir::eval::{self, admission::EvaluationAdmission, EvaluationFailure};
    use cadmpeg_ir::math::{Point2, Point3};

    let mut measured = SupportDeviation {
        maximum: 0.0,
        complete: true,
    };
    let Some(domain) = nurbs_curve_parameter_domain(chart) else {
        return Ok(SupportDeviation::default());
    };
    let [low, high] = domain.endpoints();
    let budget = cadmpeg_core::decode::WorkBudget::new(SUPPORT_PROJECTION_WORK);
    let without_point = |failure: EvaluationFailure<Point2>| match failure {
        EvaluationFailure::NoValue | EvaluationFailure::NonFinite(_) => EvaluationFailure::NoValue,
        EvaluationFailure::WorkExhausted => EvaluationFailure::WorkExhausted,
        EvaluationFailure::ResourceLimit(limit) => EvaluationFailure::ResourceLimit(limit),
    };
    let result: Result<(), EvaluationFailure<Point3>> = EvaluationAdmission::Standard
        .within_work_slice(&budget, |admission| {
            let distance_at = |parameter: f64| -> Result<f64, EvaluationFailure<Point3>> {
                let Some(pcurve_parameter) = side.pcurve_parameter(solved, parameter) else {
                    return Err(EvaluationFailure::NoValue);
                };
                let point = eval::decode::nurbs_curve_point_at(admission, chart, parameter)?;
                let uv =
                    eval::decode::pcurve_uv(admission, &pcurve.geometry, pcurve_parameter.get())
                        .map_err(without_point)?;
                let image = eval::decode::surface_point(admission, surface, uv.u, uv.v)?;
                let distance = point.get().distance(image.get());
                distance
                    .is_finite()
                    .then_some(distance)
                    .ok_or(EvaluationFailure::NoValue)
            };
            let uniform = (1..SIDE_PCURVE_STEPS).map(|sample| {
                low + (high - low) * f64::from(sample) / f64::from(SIDE_PCURVE_STEPS)
            });
            // The side pcurve turns at its knots, which the map between the
            // two parameters takes back to the chart.
            let ends = side
                .pcurve_parameter(solved, low)
                .zip(side.pcurve_parameter(solved, high))
                .map(|(a, b)| [a.get(), b.get()])
                .filter(|[a, b]| a != b);
            let knots = ends.into_iter().flat_map(|[a, b]| {
                pcurve
                    .geometry
                    .breaks_between(a.min(b), a.max(b))
                    .map(move |knot| low + (high - low) * (knot - a) / (b - a))
            });
            // Only a uniform sample without a value leaves the measure
            // incomplete: a knot adds to what the uniform samples cover.
            let samples = uniform
                .map(|parameter| (parameter, false))
                .chain(knots.map(|parameter| (parameter, true)));
            for (parameter, knot) in samples {
                match distance_at(parameter) {
                    Ok(distance) => measured.maximum = measured.maximum.max(distance),
                    Err(EvaluationFailure::ResourceLimit(limit)) => {
                        return Err(EvaluationFailure::ResourceLimit(limit));
                    }
                    Err(_) => measured.complete &= knot,
                }
            }
            Ok(())
        });
    eval::finite_or_refusal(result).map(|_| ())?;
    Ok(measured)
}

fn support_deviation(
    curve: &cadmpeg_ir::geometry::CurveGeometry,
    surface: &cadmpeg_ir::geometry::SurfaceGeometry,
) -> Result<SupportDeviation, cadmpeg_core::decode::ResourceLimit> {
    use cadmpeg_ir::eval::{self, admission::EvaluationAdmission, EvaluationFailure};
    use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
    use cadmpeg_ir::math::Point3;
    let Some(SolvedCurveGeometry::Nurbs(curve)) = curve.solved() else {
        return Ok(SupportDeviation::default());
    };
    let Some(domain) = nurbs_curve_parameter_domain(curve) else {
        return Ok(SupportDeviation::default());
    };
    let [low, high] = domain.endpoints();
    let budget = cadmpeg_core::decode::WorkBudget::new(SUPPORT_PROJECTION_WORK);
    let mut measured = SupportDeviation {
        complete: true,
        ..SupportDeviation::default()
    };
    let mut seed: Option<cadmpeg_ir::math::Point2> = None;
    let result: Result<(), EvaluationFailure<Point3>> = EvaluationAdmission::Standard
        .within_work_slice(&budget, |admission| {
            let mut distance_at = |parameter: f64| -> Result<f64, EvaluationFailure<Point3>> {
                let point = eval::decode::nurbs_curve_point_at(admission, curve, parameter)?;
                let image = match surface.solved() {
                    Some(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                        let nearest = |start| {
                            eval::nurbs_surface_parameter_and_point_near_point(
                                admission,
                                nurbs,
                                point.get(),
                                start,
                            )
                            .map_err(EvaluationFailure::ResourceLimit)
                        };
                        let miss = |found: &Option<(_, cadmpeg_ir::scalar::FinitePoint3)>| {
                            found.map_or(f64::INFINITY, |(_, on)| on.get().distance(point.get()))
                        };
                        let mut found = match seed {
                            Some(_) => nearest(seed)?,
                            None => None,
                        };
                        // A seeded search can stop on another turn of the surface.
                        if miss(&found)
                            > cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM
                        {
                            let other = nearest(None)?;
                            if miss(&other) < miss(&found) {
                                found = other;
                            }
                        }
                        let (uv, on) = found.ok_or(EvaluationFailure::NoValue)?;
                        seed = Some(uv.get());
                        on
                    }
                    _ => {
                        let uv = eval::analytic_surface_parameters(surface, point.get())
                            .ok_or(EvaluationFailure::NoValue)?
                            .get();
                        eval::decode::surface_point(admission, surface, uv.u, uv.v)?
                    }
                };
                let distance = point.get().distance(image.get());
                distance
                    .is_finite()
                    .then_some(distance)
                    .ok_or(EvaluationFailure::NoValue)
            };
            for sample in 0..33 {
                let parameter = low + (high - low) * f64::from(sample) / 32.0;
                match distance_at(parameter) {
                    Ok(distance) => measured.maximum = measured.maximum.max(distance),
                    Err(EvaluationFailure::ResourceLimit(limit)) => {
                        return Err(EvaluationFailure::ResourceLimit(limit));
                    }
                    Err(_) => measured.complete = false,
                }
            }
            Ok(())
        });
    eval::finite_or_refusal(result).map(|_| ())?;
    Ok(measured)
}

#[cfg(test)]
mod tests;
