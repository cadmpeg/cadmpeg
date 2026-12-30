// SPDX-License-Identifier: Apache-2.0
//! Raw pcurve lanes for geometry evaluation.

use super::PcurveNurbsPoles;
use crate::math::Point2;
use crate::scalar::FinitePoint2;

/// Raw evaluator copies of a pcurve's positions and weights.
#[derive(Debug)]
pub struct PcurveEvaluatorLanes {
    points: Vec<Point2>,
    weights: Option<Vec<f64>>,
}

impl PcurveEvaluatorLanes {
    /// Copy positions and rational weights.
    pub fn new(poles: &PcurveNurbsPoles<FinitePoint2>) -> Self {
        let points = poles.points().into_iter().map(FinitePoint2::get).collect();
        let weights = poles.weights();
        Self { points, weights }
    }

    /// Raw positions in source order.
    pub fn points(&self) -> &[Point2] {
        &self.points
    }

    /// Raw rational weights in source order, absent for polynomial poles.
    pub fn weights(&self) -> Option<&[f64]> {
        self.weights.as_deref()
    }
}
