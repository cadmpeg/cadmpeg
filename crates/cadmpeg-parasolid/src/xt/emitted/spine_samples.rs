// SPDX-License-Identifier: Apache-2.0
//! The parameter of a blend spine nearest a point.

use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::minimum::{narrowed, Minimum};
use cadmpeg_ir::math::Point3;

/// Least number of equal steps over a whole spine.
const SPINE_STEPS: u32 = 256;
/// Least number of equal steps over a span, for each degree of the spine.
const STEPS_PER_DEGREE: u32 = 4;
/// Golden-section steps that refine the nearest sample.
pub(super) const SPINE_SECTION_STEPS: u32 = 40;

/// The parameter of a line or circle nearest `point`, on a circle the angle in
/// `[-π, π]`. `None` for another curve.
pub(super) fn closed_form_parameter(spine: &CurveGeometry, point: Point3) -> Option<f64> {
    match spine {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) => Some(
            point
                .vector_from(line.origin().get())
                .dot(*line.direction().as_raw()),
        ),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => {
            let offset = point.vector_from(circle.center().get());
            let frame = circle.frame();
            let x = offset.dot(*frame.reference().as_raw());
            let y = offset.dot(*frame.binormal().as_raw());
            Some(y.atan2(x))
        }
        _ => None,
    }
}

/// The squared distance of two points in plain floating-point steps, for the
/// comparisons of a search.
pub(super) fn gap_squared(first: Point3, second: Point3) -> f64 {
    let dx = first.x - second.x;
    let dy = first.y - second.y;
    let dz = first.z - second.z;
    dx * dx + dy * dy + dz * dz
}

/// The points at equal steps on each span of a spine, which every search for a
/// nearest parameter compares.
pub(super) struct SpineSamples {
    domain: [f64; 2],
    wraps: bool,
    samples: Vec<SpineSample>,
}

struct SpineSample {
    parameter: f64,
    /// The parameter step to the samples beside it.
    step: f64,
    point: Point3,
}

impl SpineSamples {
    /// The samples of the spine `point_at` between each pair of `breaks`, the
    /// ends of its domain and the increasing interior knots. Where the spine
    /// `wraps`, `point_at` takes the parameters past an end too, and a search
    /// goes on across it. `None` where the breaks have no span.
    ///
    /// # Errors
    ///
    /// Propagates the error of `point_at`.
    pub(super) fn new<E>(
        breaks: &[f64],
        degree: u32,
        wraps: bool,
        mut point_at: impl FnMut(f64) -> Result<Option<Point3>, E>,
    ) -> Result<Option<Self>, E> {
        let (Some(&first), Some(&last)) = (breaks.first(), breaks.last()) else {
            return Ok(None);
        };
        let spans = breaks.windows(2).filter(|span| span[0] < span[1]);
        let Some(steps) = u32::try_from(spans.clone().count())
            .ok()
            .filter(|count| *count > 0)
            .map(|count| SPINE_STEPS.div_ceil(count))
        else {
            return Ok(None);
        };
        let steps = steps.max(STEPS_PER_DEGREE * degree.min(SPINE_STEPS));
        let mut samples = Vec::new();
        for span in spans {
            let step = (span[1] - span[0]) / f64::from(steps);
            for index in 0..=steps {
                let fraction = f64::from(index) / f64::from(steps);
                let parameter = span[0] * (1.0 - fraction) + span[1] * fraction;
                if let Some(point) = point_at(parameter)? {
                    samples.push(SpineSample {
                        parameter,
                        step,
                        point,
                    });
                }
            }
        }
        Ok(Some(Self {
            domain: [first, last],
            wraps,
            samples,
        }))
    }

    /// The parameter nearest `point`, refined between the samples beside the
    /// nearest one. It may lie past an end of a spine that wraps. `None` where the
    /// spine has no sample.
    ///
    /// # Errors
    ///
    /// Propagates the error of `point_at`.
    pub(super) fn nearest<E>(
        &self,
        point: Point3,
        mut point_at: impl FnMut(f64) -> Result<Option<Point3>, E>,
    ) -> Result<Option<f64>, E> {
        let gap = |sample: &SpineSample| gap_squared(sample.point, point);
        let mut nearest: Option<(usize, f64)> = None;
        for (index, sample) in self.samples.iter().enumerate() {
            let gap = gap(sample);
            if nearest.is_none_or(|(_, least)| gap < least) {
                nearest = Some((index, gap));
            }
        }
        let Some((index, value)) = nearest else {
            return Ok(None);
        };
        // The two ends of a closed spine that does not wrap are one place.
        let last = self.samples.len() - 1;
        let other = match index {
            0 => Some((last, 1)),
            _ if index == last => Some((0, last - 1)),
            _ => None,
        }
        .filter(|&(other, beside)| {
            !self.wraps && gap(&self.samples[other]) < gap(&self.samples[beside])
        })
        .map(|(other, _)| other);
        let mut least = Minimum {
            parameter: self.samples[index].parameter,
            value,
        };
        for index in std::iter::once(index).chain(other) {
            let SpineSample {
                parameter, step, ..
            } = self.samples[index];
            let mut bracket = [parameter - step, parameter + step];
            if !self.wraps {
                bracket = bracket.map(|end| end.clamp(self.domain[0], self.domain[1]));
            }
            least = narrowed(bracket, least, SPINE_SECTION_STEPS, 0.0, |parameter| {
                Ok(point_at(parameter)?.map_or(f64::INFINITY, |at| gap_squared(at, point)))
            })?;
        }
        Ok(Some(least.parameter))
    }
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;

    use super::SpineSamples;
    use cadmpeg_ir::math::Point3;

    /// Three quarters of a turn, or a whole one, of the unit circle.
    fn circle() -> impl Fn(f64) -> Result<Option<Point3>, Infallible> + Copy {
        |parameter| Ok(Some(Point3::new(parameter.cos(), parameter.sin(), 0.0)))
    }

    #[test]
    fn the_nearest_parameter_is_found_in_a_short_span_of_many() {
        let breaks: Vec<f64> = (0..2000)
            .map(|index| 1.0e-6 * f64::from(index))
            .chain([4.5])
            .collect();
        let spine = SpineSamples::new(&breaks, 3, false, circle())
            .unwrap()
            .unwrap();
        for angle in [0.000_7_f64, 0.3, 2.0, 4.499] {
            let point = Point3::new(1.2 * angle.cos(), 1.2 * angle.sin(), 0.5);
            let found = spine.nearest(point, circle()).unwrap().unwrap();
            assert!((found - angle).abs() < 1.0e-7, "{angle} gives {found}");
        }
    }

    #[test]
    fn the_nearest_parameter_goes_past_the_end_of_a_closed_spine_only() {
        let turn = std::f64::consts::TAU;
        let point = Point3::new(0.001_f64.cos(), -(0.001_f64.sin()), 0.0);
        let closed = SpineSamples::new(&[0.0, turn], 1, true, circle())
            .unwrap()
            .unwrap();
        let found = closed.nearest(point, circle()).unwrap().unwrap();
        assert!((found.rem_euclid(turn) - (turn - 0.001)).abs() < 1.0e-7);

        let bounded = SpineSamples::new(&[0.0, turn], 1, false, circle())
            .unwrap()
            .unwrap();
        let found = bounded.nearest(point, circle()).unwrap().unwrap();
        assert!((found - (turn - 0.001)).abs() < 1.0e-7);

        let open = SpineSamples::new(&[0.0, 4.5], 1, false, circle())
            .unwrap()
            .unwrap();
        assert_eq!(open.nearest(point, circle()).unwrap(), Some(0.0));
    }
}
