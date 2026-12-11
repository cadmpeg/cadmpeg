// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::report::loss::LossNote;

use cadmpeg_parasolid::xt::emitted::project::ApproximationEvent;

use crate::loss::SldprtLossCode;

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
}

impl ApproximationCounts {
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
        if counts.absent_tolerance > 0 {
            notes.push(SldprtLossCode::GeometryCarrierApproximated.note(format!(
                "{} intersection chart curve(s) use approximate carriers with absent source tolerance; largest fit tolerance unavailable.",
                counts.absent_tolerance,
            )));
        }
        notes
    }
}

#[cfg(test)]
mod tests;
