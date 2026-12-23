// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::report::loss::LossNote;

use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use cadmpeg_parasolid::xt::emitted::project::ApproximationEvent;
use cadmpeg_parasolid::xt::emitted::replay_solves::{ReplaySolves, SupportStamp};

use crate::loss::SldprtLossCode;

const SUPPORT_PROJECTION_WORK: usize = 1_000_000;

/// Steps across a support pcurve's parameter domain. The measurement samples
/// the 31 interior parameters between the domain ends.
const SIDE_PCURVE_STEPS: u32 = 32;

/// The departure above which the decoder states a sampled support distance:
/// the fit tolerance the construction states, and not less than the linear
/// resolution of the model (`sldprt.md` §7.3).
fn sampled_threshold(stated: Option<f64>) -> f64 {
    stated.map_or(LINEAR_RESOLUTION_MM, |stated| {
        stated.max(LINEAR_RESOLUTION_MM)
    })
}

/// Whether a stated fit tolerance is coarser than the linear resolution, so
/// that a departure above it is above the construction's own statement.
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

impl Count {
    fn add(&mut self, tolerance: f64) {
        self.count += 1;
        self.largest = self.largest.max(tolerance);
    }
}

/// A sampled departure and the bound it exceeded.
#[derive(Clone, Default)]
struct Measured {
    count: usize,
    largest: f64,
    /// Departures above a stated fit tolerance coarser than the linear
    /// resolution; the others are above the linear resolution alone.
    above_stated: usize,
}

impl Measured {
    fn add(&mut self, departure: f64, above_stated: bool) {
        self.count += 1;
        self.largest = self.largest.max(departure);
        self.above_stated += usize::from(above_stated);
    }
}

/// The message of a sampled distance note: the count, how many departures are
/// above the fit tolerance their construction states and how many above the
/// linear resolution alone, and the largest distance (`sldprt.md` §7.3).
///
/// `opening` names the carriers and the sampled distance, and `kept` states
/// what the decoder keeps.
fn measured_note(count: &Measured, opening: &str, size: &str, kept: &str) -> String {
    let resolution_alone = count.count - count.above_stated;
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
    procedural_curves: std::collections::HashMap<
        &'a str,
        &'a cadmpeg_ir::geometry::ProceduralCurve,
        cadmpeg_ir::index::FastBuildHasher,
    >,
    surfaces: std::collections::HashMap<
        &'a cadmpeg_ir::ids::SurfaceId,
        &'a cadmpeg_ir::geometry::Surface,
        cadmpeg_ir::index::FastBuildHasher,
    >,
    surface_stamps: std::collections::HashMap<
        &'a cadmpeg_ir::ids::SurfaceId,
        Option<SupportStamp>,
        cadmpeg_ir::index::FastBuildHasher,
    >,
}

impl<'a> ModelLookups<'a> {
    fn new(model: &'a cadmpeg_ir::document::Topology) -> Self {
        Self {
            procedural_curves: model
                .procedural_curves
                .iter()
                .map(|procedural| (procedural.id.as_str(), procedural))
                .collect(),
            surfaces: model
                .surfaces
                .iter()
                .map(|surface| (&surface.id, surface))
                .collect(),
            surface_stamps: std::collections::HashMap::default(),
        }
    }
}

impl ApproximationCounts {
    /// Run intersection support, support pcurve, and boundary pcurve checks
    /// against one shared set of whole-model lookup maps and surface stamps.
    pub(super) fn measure_model(
        &mut self,
        model: &cadmpeg_ir::document::Topology,
        solves: Option<&ReplaySolves>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let mut lookups = ModelLookups::new(model);
        self.intersection_supports_with(model, solves, &mut lookups)?;
        let requested = cadmpeg_core::parallelism();
        self.intersection_side_pcurves_with(model, solves, &mut lookups, requested)?;
        self.boundary_pcurves_with(model, &lookups.procedural_curves);
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn intersection_supports(
        &mut self,
        model: &cadmpeg_ir::document::Topology,
        solves: Option<&ReplaySolves>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let mut lookups = ModelLookups::new(model);
        self.intersection_supports_with(model, solves, &mut lookups)
    }

    fn intersection_supports_with<'a>(
        &mut self,
        model: &'a cadmpeg_ir::document::Topology,
        solves: Option<&ReplaySolves>,
        lookups: &mut ModelLookups<'a>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        use cadmpeg_core::parallelism::Schedule;
        use cadmpeg_ir::geometry::{procedural_curves::ProceduralCurveDefinition, CurveGeometry};

        type SupportCheck<'a> = (
            &'a CurveGeometry,
            Option<SupportStamp>,
            [Option<(
                &'a cadmpeg_ir::geometry::SurfaceGeometry,
                Option<SupportStamp>,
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
            let Some(procedural) = lookups.procedural_curves.get(construction.as_str()) else {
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
                    let surface = lookups.surfaces.get(id)?;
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
        let permit = solves.map(|solves| solves.fit_workers(requested));
        let workers = permit
            .as_ref()
            .map_or(
                requested,
                cadmpeg_parasolid::xt::emitted::replay_solves::FitWorkers::count,
            )
            .max(1);
        let default_schedule = Schedule::default();
        let ordered = Schedule {
            serial_span: if checks.len() >= 16 && workers > 1 {
                std::time::Duration::ZERO
            } else {
                default_schedule.serial_span
            },
            workers,
        }
        .ordered(
            checks.len(),
            |index| check_one(checks[index]),
            || Some(()),
            |(), index| check_one(checks[index]),
        );
        drop(permit);
        for outcome in ordered.serial.into_iter().chain(ordered.parallel) {
            let (maximum, complete, stated) = outcome?;
            if maximum > sampled_threshold(stated) {
                self.support_deviation
                    .add(maximum, states_coarse_tolerance(stated));
            }
            if !complete {
                self.support_projection_unresolved += 1;
            }
        }
        Ok(())
    }

    /// Measure each support pcurve of a charted intersection curve against the
    /// model-space curve between the chart parameters.
    ///
    /// A support lane holds one parameter pair per chart point, so its pcurve is
    /// degree one in the support parameters and its image departs from the
    /// intersection between those points. A pcurve built by inversion departs
    /// in the same way, because its mapped-segment bound holds it to the
    /// model-space chord and not to the curve between the chord's ends.
    ///
    /// Each lane is one support side of one construction, measured over every
    /// curve record of that construction. Its departure is compared against
    /// [`sampled_threshold`]. One pass runs its measurements on one schedule,
    /// repeats an exact one from the site's solve memo, and gives each check
    /// its own work budget so results do not depend on thread scheduling.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource limit.
    #[cfg(test)]
    pub(super) fn intersection_side_pcurves(
        &mut self,
        model: &cadmpeg_ir::document::Topology,
        solves: Option<&ReplaySolves>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let requested = cadmpeg_core::parallelism();
        self.intersection_side_pcurves_with_workers(model, solves, requested)
    }

    #[cfg(test)]
    fn intersection_side_pcurves_with_workers(
        &mut self,
        model: &cadmpeg_ir::document::Topology,
        solves: Option<&ReplaySolves>,
        requested_workers: usize,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let mut lookups = ModelLookups::new(model);
        self.intersection_side_pcurves_with(model, solves, &mut lookups, requested_workers)
    }

    fn intersection_side_pcurves_with<'a>(
        &mut self,
        model: &'a cadmpeg_ir::document::Topology,
        solves: Option<&ReplaySolves>,
        lookups: &mut ModelLookups<'a>,
        requested_workers: usize,
    ) -> Result<(), cadmpeg_core::CodecError> {
        use std::collections::HashMap;

        use cadmpeg_core::parallelism::Schedule;
        use cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide;
        use cadmpeg_ir::geometry::nurbs::NurbsCurve;
        use cadmpeg_ir::geometry::procedural_curves::{
            DirectedParameterRange, ProceduralCurveDefinition, SupportPcurve,
        };
        use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SurfaceGeometry};
        use cadmpeg_ir::index::FastBuildHasher;
        use cadmpeg_ir::topology::ParameterInterval;
        use cadmpeg_parasolid::xt::emitted::replay_solves::FitWorkers;

        /// The measurement of one support lane, over the curve records of its
        /// construction.
        #[derive(Default)]
        struct Lane {
            largest: f64,
            exceeds: bool,
            /// The departure is above a stated fit tolerance coarser than the
            /// linear resolution.
            above_stated: bool,
            unresolved: bool,
        }

        /// One curve record measured against one support pcurve of its
        /// construction.
        struct Check<'a> {
            construction: &'a str,
            side: usize,
            chart: &'a NurbsCurve,
            pcurve: &'a SupportPcurve,
            support: &'a IntcurveSupportSide,
            surface: &'a SurfaceGeometry,
            solved: ParameterInterval,
            /// The exact stamps of the chart, the surface, and the pcurve.
            stamps: [Option<SupportStamp>; 3],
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
            let Some(procedural) = lookups.procedural_curves.get(construction.as_str()) else {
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
                    .and_then(|id| lookups.surfaces.get(id))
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
        let permit = solves.map(|solves| solves.fit_workers(requested));
        let workers = permit.as_ref().map_or(requested, FitWorkers::count).max(1);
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
        let default_schedule = Schedule::default();
        let ordered = Schedule {
            serial_span: if checks.len() >= 16 && workers > 1 {
                std::time::Duration::ZERO
            } else {
                default_schedule.serial_span
            },
            workers,
        }
        .ordered(
            checks.len(),
            |index| check_one(&checks[index]),
            || Some(()),
            |(), index| check_one(&checks[index]),
        );
        drop(permit);
        let mut lanes: HashMap<(&str, usize), Lane, FastBuildHasher> = HashMap::default();
        for (check, outcome) in checks
            .iter()
            .zip(ordered.serial.into_iter().chain(ordered.parallel))
        {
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
                self.side_pcurve_unresolved += 1;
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

    #[cfg(test)]
    pub(super) fn boundary_pcurves(&mut self, model: &cadmpeg_ir::document::Topology) {
        use std::collections::HashMap;

        use cadmpeg_ir::index::FastBuildHasher;

        let procedural_curves: HashMap<_, _, FastBuildHasher> = model
            .procedural_curves
            .iter()
            .map(|procedural| (procedural.id.as_str(), procedural))
            .collect();
        self.boundary_pcurves_with(model, &procedural_curves);
    }

    fn boundary_pcurves_with<'a>(
        &mut self,
        model: &'a cadmpeg_ir::document::Topology,
        procedural_curves: &std::collections::HashMap<
            &'a str,
            &'a cadmpeg_ir::geometry::ProceduralCurve,
            cadmpeg_ir::index::FastBuildHasher,
        >,
    ) {
        use std::collections::{HashMap, HashSet};

        use cadmpeg_ir::geometry::{procedural_curves::ProceduralCurveDefinition, CurveGeometry};
        use cadmpeg_ir::index::FastBuildHasher;
        use cadmpeg_parasolid::xt::emitted::fit::FIT_TOLERANCE_MM;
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
                let procedural = procedural_curves.get(construction.as_str())?;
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
        let pcurves: HashMap<_, _, FastBuildHasher> = model
            .pcurves
            .iter()
            .map(|pcurve| (pcurve.id.as_str(), pcurve))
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
                let Some(pcurve) = pcurves.get(id) else {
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
                None => self.absent_tolerance += 1,
            },
            ApproximationEvent::SurfaceCurve(tolerance) => self.surface_curve(tolerance),
            ApproximationEvent::Blend(tolerance) => self.blend(tolerance),
            ApproximationEvent::InverseBoundary(distance) => self.inverse_boundary(distance),
            ApproximationEvent::TiltedCircleLine(tolerance) => {
                count_declared(&mut self.tilted_circle_line, tolerance);
            }
            ApproximationEvent::ChartSeamCrossing => self.seam_crossings += 1,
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

/// The largest sampled distance between a charted intersection curve and the
/// support image of one of its side pcurves, over the interior of the curve's
/// parameter domain.
///
/// The endpoints are certified by the attachment rule, so they are not
/// sampled. A sample that no evaluator resolves leaves the departure over the
/// other samples and makes the measurement incomplete.
fn side_pcurve_departure(
    chart: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    pcurve: &cadmpeg_ir::geometry::procedural_curves::SupportPcurve,
    side: &cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide,
    surface: &cadmpeg_ir::geometry::SurfaceGeometry,
    solved: cadmpeg_ir::topology::ParameterInterval,
) -> Result<SupportDeviation, cadmpeg_core::decode::ResourceLimit> {
    use cadmpeg_ir::eval::{self, admission::EvaluationAdmission, EvaluationFailure};
    use cadmpeg_ir::math::{Point2, Point3};

    let mut measured = SupportDeviation {
        maximum: 0.0,
        complete: true,
    };
    let Some(domain) = eval::nurbs_curve_parameter_domain(chart) else {
        return Ok(SupportDeviation::default());
    };
    let [low, high] = domain.endpoints();
    let budget = cadmpeg_core::decode::WorkBudget::new(SUPPORT_PROJECTION_WORK);
    // A parameter-space query reaches a surface parameter, not a point.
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
            for sample in 1..SIDE_PCURVE_STEPS {
                let parameter =
                    low + (high - low) * f64::from(sample) / f64::from(SIDE_PCURVE_STEPS);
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

fn support_deviation(
    curve: &cadmpeg_ir::geometry::CurveGeometry,
    surface: &cadmpeg_ir::geometry::SurfaceGeometry,
) -> Result<SupportDeviation, cadmpeg_core::decode::ResourceLimit> {
    use cadmpeg_ir::eval::{self, admission::EvaluationAdmission, EvaluationFailure};
    use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
    let Some(SolvedCurveGeometry::Nurbs(curve)) = curve.solved() else {
        return Ok(SupportDeviation::default());
    };
    let Some(domain) = eval::nurbs_curve_parameter_domain(curve) else {
        return Ok(SupportDeviation::default());
    };
    let [low, high] = domain.endpoints();
    let budget = cadmpeg_core::decode::WorkBudget::new(SUPPORT_PROJECTION_WORK);
    let mut measured = SupportDeviation::default();
    let mut seed: Option<cadmpeg_ir::math::Point2> = None;
    let result = EvaluationAdmission::Standard.within_work_slice(&budget, |admission| {
        for sample in 0..33 {
            let parameter = low + (high - low) * f64::from(sample) / 32.0;
            let point = eval::decode::nurbs_curve_point_at(admission, curve, parameter)?;
            let image = match surface.solved() {
                Some(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                    let seeded = match seed {
                        Some(prev) => eval::nurbs_surface_parameter_and_point_near_point(
                            admission,
                            nurbs,
                            point.get(),
                            Some(prev),
                        )
                        .map_err(EvaluationFailure::ResourceLimit)?,
                        None => None,
                    };
                    if let Some((uv, found)) = seeded {
                        if point.get().distance(found.get())
                            <= cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM
                        {
                            seed = Some(uv.get());
                            found
                        } else {
                            let fallback = eval::nurbs_surface_parameter_and_point_near_point(
                                admission,
                                nurbs,
                                point.get(),
                                None,
                            )
                            .map_err(EvaluationFailure::ResourceLimit)?;
                            let (best_uv, best_point) = match fallback {
                                Some((f_uv, f_pt))
                                    if point.get().distance(f_pt.get())
                                        < point.get().distance(found.get()) =>
                                {
                                    (f_uv, f_pt)
                                }
                                _ => (uv, found),
                            };
                            seed = Some(best_uv.get());
                            best_point
                        }
                    } else {
                        let (uv, found) = eval::nurbs_surface_parameter_and_point_near_point(
                            admission,
                            nurbs,
                            point.get(),
                            None,
                        )
                        .map_err(EvaluationFailure::ResourceLimit)?
                        .ok_or(EvaluationFailure::NoValue)?;
                        seed = Some(uv.get());
                        found
                    }
                }
                _ => {
                    let uv = eval::analytic_surface_parameters(surface, point.get())
                        .ok_or(EvaluationFailure::NoValue)?
                        .get();
                    eval::decode::surface_point(admission, surface, uv.u, uv.v)?
                }
            };
            let distance = point.get().distance(image.get());
            if !distance.is_finite() {
                return Err(EvaluationFailure::NoValue);
            }
            measured.maximum = measured.maximum.max(distance);
        }
        Ok(())
    });
    measured.complete = eval::finite_or_refusal(result)?.is_some();
    Ok(measured)
}

#[cfg(test)]
mod tests;
