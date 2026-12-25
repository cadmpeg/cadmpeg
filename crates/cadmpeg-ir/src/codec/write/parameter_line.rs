// SPDX-License-Identifier: Apache-2.0
//! The straight parameter curve that a writer states for an edge.

use cadmpeg_core::decode::ResourceLimit;

use crate::eval::admission::EvaluationAdmission;
use crate::eval::decode::curve_point;
use crate::eval::{finite_or_refusal, model_surface_point};
use crate::geometry::pcurve::{LinePcurve, PcurveNurbs};
use crate::geometry::{CurveGeometry, SurfaceGeometry};
use crate::index::ModelIndex;
use crate::math::Point2;
use crate::topology::Sense;

/// The intervals into which the range of an edge is divided to compare the
/// edge with its parameter line.
const CHECKED_INTERVALS: u32 = 8;

/// The parameter line `uv(t) = place + (t - near)·rate` of an edge over its
/// range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParameterLine {
    range: [f64; 2],
    near: f64,
    place: Point2,
    rate: Point2,
}

impl ParameterLine {
    /// The line at `place` for the parameter `near`, over `range`.
    #[must_use]
    pub const fn new(range: [f64; 2], near: f64, place: Point2, rate: Point2) -> Self {
        Self {
            range,
            near,
            place,
            rate,
        }
    }

    /// `line` over `range`, stated from its place at the parameter `near`.
    #[must_use]
    pub fn of(line: &LinePcurve, range: [f64; 2], near: f64) -> Self {
        let (origin, rate) = (line.origin().get(), *line.direction().as_raw());
        let place = Point2::new(
            rate.u.mul_add(near, origin.u),
            rate.v.mul_add(near, origin.v),
        );
        Self::new(range, near, place, rate)
    }

    /// The range of the edge.
    #[must_use]
    pub const fn range(&self) -> [f64; 2] {
        self.range
    }

    /// The surface parameters at the edge parameter `t`.
    #[must_use]
    pub fn at(&self, t: f64) -> Point2 {
        Point2::new(
            self.rate.u.mul_add(t - self.near, self.place.u),
            self.rate.v.mul_add(t - self.near, self.place.v),
        )
    }

    /// The surface parameters where a coedge with `sense` starts and ends.
    #[must_use]
    pub fn ends(&self, sense: Sense) -> [Point2; 2] {
        let [first, last] = self.range.map(|t| self.at(t));
        match sense {
            Sense::Forward => [first, last],
            Sense::Reversed => [last, first],
        }
    }

    /// Moves the line by `shift`.
    pub fn shift(&mut self, [u, v]: [f64; 2]) {
        self.place = Point2::new(self.place.u + u, self.place.v + v);
    }

    /// Whether the image of the line on `surface` lies within `tolerance` of
    /// `curve`, the curve of the edge, at each checked parameter.
    ///
    /// # Errors
    ///
    /// Returns [`ResourceLimit`] when an evaluation refuses to continue.
    pub fn follows(
        &self,
        admission: EvaluationAdmission<'_, '_>,
        index: &ModelIndex<'_>,
        surface: &SurfaceGeometry,
        curve: &CurveGeometry,
        tolerance: f64,
    ) -> Result<bool, ResourceLimit> {
        let [first, last] = self.range;
        for step in 0..=CHECKED_INTERVALS {
            let fraction = f64::from(step) / f64::from(CHECKED_INTERVALS);
            let t = (last - first).mul_add(fraction, first);
            let uv = self.at(t);
            let on_edge = finite_or_refusal(curve_point(admission, curve, t))?;
            let on_surface =
                finite_or_refusal(model_surface_point(admission, index, surface, uv.u, uv.v))?;
            let meets = on_edge
                .zip(on_surface)
                .is_some_and(|(edge, surface)| edge.get().distance(surface.get()) <= tolerance);
            if !meets {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The line as a spline of degree one over the range of the edge. `None`
    /// for an empty range and a pole that is not finite.
    #[must_use]
    pub fn spline(&self) -> Option<PcurveNurbs> {
        let [first, last] = self.range;
        PcurveNurbs::from_lanes(
            1,
            vec![first, first, last, last],
            self.ends(Sense::Forward).to_vec(),
            None,
            false,
        )
        .ok()
    }
}

#[cfg(test)]
mod tests;
