// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::report::loss::LossNote;

use cadmpeg_parasolid::xt::emitted::project::ApproximationEvent;
use cadmpeg_parasolid::xt::emitted::replay_solves::{ReplaySolves, SupportStamp};

use crate::loss::SldprtLossCode;

const SUPPORT_PROJECTION_WORK: usize = 1_000_000;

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

#[derive(Clone, Default)]
pub(crate) struct ApproximationCounts {
    intersection: Count,
    surface_curve: Count,
    blend: Count,
    inverse_boundary: Count,
    tilted_circle_line: Count,
    absent_tolerance: usize,
    seam_crossings: usize,
    support_deviation: Count,
    support_projection_unresolved: usize,
}

impl ApproximationCounts {
    pub(super) fn intersection_supports(
        &mut self,
        model: &cadmpeg_ir::document::Topology,
        solves: Option<&ReplaySolves>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        use std::collections::HashMap;

        use cadmpeg_core::parallelism::Schedule;
        use cadmpeg_ir::geometry::{procedural_curves::ProceduralCurveDefinition, CurveGeometry};
        use cadmpeg_ir::index::FastBuildHasher;

        type SupportCheck<'a> = (
            &'a CurveGeometry,
            Option<SupportStamp>,
            [Option<(
                &'a cadmpeg_ir::geometry::SurfaceGeometry,
                Option<SupportStamp>,
            )>; 2],
        );

        let procedural_curves: HashMap<_, _, FastBuildHasher> =
            model.procedural_curves.iter().map(|p| (&p.id, p)).collect();
        let surfaces: HashMap<_, _, FastBuildHasher> =
            model.surfaces.iter().map(|s| (&s.id, s)).collect();
        let mut surface_stamps: HashMap<_, Option<SupportStamp>, FastBuildHasher> =
            HashMap::default();
        let mut checks = Vec::new();
        for curve in &model.curves {
            let CurveGeometry::Procedural {
                construction,
                cache: Some(_),
            } = &curve.geometry
            else {
                continue;
            };
            let Some(procedural) = procedural_curves.get(construction) else {
                continue;
            };
            let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
            else {
                continue;
            };
            let curve_stamp = solves.and_then(|solves| solves.support_curve_stamp(&curve.geometry));
            let [first, second] = context.sides();
            let sides = [first, second].map(|side| {
                side.surface.as_ref().and_then(|id| {
                    let surface = surfaces.get(id)?;
                    let stamp = solves.and_then(|solves| {
                        *surface_stamps
                            .entry(id)
                            .or_insert_with(|| solves.support_surface_stamp(&surface.geometry))
                    });
                    Some((&surface.geometry, stamp))
                })
            });
            checks.push((&curve.geometry, curve_stamp, sides));
        }
        if checks.is_empty() {
            return Ok(());
        }
        let check_one = |(curve, curve_stamp, sides): SupportCheck<'_>| {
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
            Ok::<_, cadmpeg_core::decode::ResourceLimit>((maximum, complete))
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
        let ordered = Schedule {
            workers,
            ..Schedule::default()
        }
        .ordered(
            checks.len(),
            |index| check_one(checks[index]),
            || Some(()),
            |(), index| check_one(checks[index]),
        );
        drop(permit);
        for outcome in ordered.serial.into_iter().chain(ordered.parallel) {
            let (maximum, complete) = outcome?;
            if maximum > 1.0e-4 {
                self.support_deviation.add(maximum);
            }
            if !complete {
                self.support_projection_unresolved += 1;
            }
        }
        Ok(())
    }

    pub(super) fn surface_curve(&mut self, tolerance: f64) {
        self.surface_curve.add(tolerance);
    }

    pub(super) fn blend(&mut self, tolerance: f64) {
        self.blend.add(tolerance);
    }

    pub(super) fn inverse_boundary(&mut self, distance: f64) {
        self.inverse_boundary.add(distance);
    }

    pub(super) fn record(&mut self, event: ApproximationEvent) {
        match event {
            ApproximationEvent::Intersection(tolerance) => match tolerance {
                Some(tolerance) if tolerance > 0.0 => self.intersection.add(tolerance),
                Some(_) => {}
                None => self.absent_tolerance += 1,
            },
            ApproximationEvent::SurfaceCurve(tolerance) => self.surface_curve(tolerance),
            ApproximationEvent::Blend(tolerance) => self.blend(tolerance),
            ApproximationEvent::InverseBoundary(distance) => self.inverse_boundary(distance),
            ApproximationEvent::TiltedCircleLine(tolerance) => {
                self.tilted_circle_line.add(tolerance);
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
            notes.push(SldprtLossCode::GeometryCarrierApproximated.note(format!(
                "{} intersection chart curve(s) have sampled support projection distances above 0.0001 mm; largest sampled deviation {} mm; the stored support surfaces are retained.",
                counts.support_deviation.count, counts.support_deviation.largest,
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
    let result = EvaluationAdmission::Standard.within_work_slice(&budget, |admission| {
        for sample in 0..33 {
            let parameter = low + (high - low) * f64::from(sample) / 32.0;
            let point = eval::decode::nurbs_curve_point_at(admission, curve, parameter)?;
            let image = match surface.solved() {
                Some(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                    eval::nurbs_surface_parameter_and_point_near_point(
                        admission,
                        nurbs,
                        point.get(),
                        None,
                    )
                    .map_err(EvaluationFailure::ResourceLimit)?
                    .ok_or(EvaluationFailure::NoValue)?
                    .1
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
