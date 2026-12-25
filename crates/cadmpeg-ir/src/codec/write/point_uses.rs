// SPDX-License-Identifier: Apache-2.0
//! Whether a parameter-space curve stays at one point of its surface, as it
//! does along a pole, where a side of the parameter domain is one point. An
//! edge without a curve that starts and ends at one vertex is such a pole only
//! where this holds: a closed edge whose curve is not known has the same form.

use cadmpeg_core::decode::ResourceLimit;

use super::use_intervals::finite_domain;
use crate::eval::admission::EvaluationAdmission;
use crate::eval::{finite_or_refusal, model_surface_point};
use crate::geometry::pcurve::{Pcurve, PcurveGeometry};
use crate::geometry::procedural_curves::DirectedParameterRange;
use crate::geometry::SurfaceGeometry;
use crate::ids::PcurveId;
use crate::index::ModelIndex;
use crate::math::{interpolate, Point2, Point3};
use crate::topology::PcurveUse;
use crate::units::{FinitePoint3, FiniteVector};

/// How a parameter-space curve fails to stay at a point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Departure {
    /// The curve has no finite parameters at a sample.
    NoParameters,
    /// The surface has no point at the parameters of a sample.
    NoImage,
    /// The image of a sample lies this far from the point.
    Apart(f64),
}

/// How `pcurve` leaves `point` by more than `tolerance` over `interval`, `None`
/// where it stays there. `image` is the surface. A curve without an interval is
/// tested over its own domain, and one without a domain over `[0, 1]`: a line
/// that stays at a point over a part stays there over its whole length.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when an evaluation refuses to continue.
pub fn departure_from_point(
    admission: EvaluationAdmission<'_, '_>,
    pcurve: &PcurveGeometry,
    interval: Option<[f64; 2]>,
    point: Point3,
    tolerance: f64,
    image: impl Fn(Point2) -> Result<Option<Point3>, ResourceLimit>,
) -> Result<Option<Departure>, ResourceLimit> {
    let [first, second] = interval
        .or_else(|| finite_domain(pcurve))
        .unwrap_or([0.0, 1.0]);
    let ascending = [first.min(second), first.max(second)];
    for parameter in span_samples(ascending, pcurve.breaks()) {
        let uv = crate::eval::decode::pcurve_uv(admission, pcurve, parameter);
        let Some(uv) = finite_or_refusal(uv)? else {
            return Ok(Some(Departure::NoParameters));
        };
        let Some(at) = image(uv.get())? else {
            return Ok(Some(Departure::NoImage));
        };
        let distance = at.distance(point);
        if !distance.is_finite() || distance > tolerance {
            return Ok(Some(Departure::Apart(distance)));
        }
    }
    Ok(None)
}

/// Whether each of the parameter-space curves `uses` of an edge stays at
/// `point`, its one vertex, within `tolerance` and the fit tolerance of the
/// curve. A use without curves shows nothing, so it does not.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when an evaluation refuses to continue.
pub fn uses_stay_at_point<'a>(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    surface: &SurfaceGeometry,
    uses: &[PcurveUse],
    pcurve_of: impl Fn(&PcurveId) -> Option<&'a Pcurve>,
    point: Point3,
    tolerance: f64,
) -> Result<bool, ResourceLimit> {
    for use_ in uses {
        let Some(pcurve) = pcurve_of(&use_.pcurve) else {
            return Ok(false);
        };
        let interval = use_
            .parameter_range
            .map(DirectedParameterRange::endpoints)
            .or_else(|| pcurve.parameter_range().map(FiniteVector::get));
        let departure = departure_from_point(
            admission,
            &pcurve.geometry,
            interval,
            point,
            pcurve
                .fit_tolerance()
                .map_or(tolerance, |fit| tolerance.max(fit.get())),
            |uv| {
                let at = model_surface_point(admission, index, surface, uv.u, uv.v);
                Ok(finite_or_refusal(at)?.map(FinitePoint3::get))
            },
        )?;
        if departure.is_some() {
            return Ok(false);
        }
    }
    Ok(!uses.is_empty())
}

/// The equal steps at which each span between two knots is sampled.
const SAMPLES_PER_SPAN: u32 = 16;

/// Parameters that split the ascending `domain` at `knots` into spans, each
/// sampled at sixteen equal steps.
#[must_use]
pub fn span_samples(domain: [f64; 2], knots: &[f64]) -> Vec<f64> {
    let mut breaks = vec![domain[0], domain[1]];
    breaks.extend(
        knots
            .iter()
            .copied()
            .filter(|value| *value > domain[0] && *value < domain[1]),
    );
    breaks.sort_by(f64::total_cmp);
    breaks.dedup();
    let mut samples = Vec::new();
    for span in breaks.windows(2) {
        for step in 0..SAMPLES_PER_SPAN {
            let fraction = f64::from(step) / f64::from(SAMPLES_PER_SPAN);
            if let Some(sample) = interpolate(span[0], span[1], fraction) {
                samples.push(sample.get());
            }
        }
    }
    samples.push(domain[1]);
    samples
}

#[cfg(test)]
mod tests {
    use super::{departure_from_point, Departure};
    use crate::eval::admission::EvaluationAdmission;
    use crate::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use crate::math::{Point2, Point3};

    /// The unit sphere at longitude `u` and latitude `v`.
    fn on_sphere(uv: Point2) -> Point3 {
        Point3::new(uv.v.cos() * uv.u.cos(), uv.v.cos() * uv.u.sin(), uv.v.sin())
    }

    fn parallel(latitude: f64, interval: Option<[f64; 2]>) -> Option<Departure> {
        let line = LinePcurve::try_new(Point2::new(0.0, latitude), Point2::new(1.0, 0.0));
        departure_from_point(
            EvaluationAdmission::Standard,
            &PcurveGeometry::Line(line.expect("a line pcurve")),
            interval,
            on_sphere(Point2::new(0.0, latitude)),
            1.0e-6,
            |uv| Ok(Some(on_sphere(uv))),
        )
        .expect("the evaluation completes")
    }

    #[test]
    fn only_the_parallel_at_a_pole_stays_at_a_point() {
        let turn = [0.0, std::f64::consts::TAU];
        for interval in [Some(turn), Some([turn[1], turn[0]]), None] {
            assert_eq!(parallel(std::f64::consts::FRAC_PI_2, interval), None);
            let ring = parallel(0.5, interval);
            assert!(matches!(ring, Some(Departure::Apart(_))), "{ring:?}");
        }
    }
}
