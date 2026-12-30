// SPDX-License-Identifier: Apache-2.0
//! The parameter curve of a trim with the points that ring fits read again.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Deref;
use std::rc::Rc;

use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;

// resource-cap: MAX_KEPT_POINTS = N
const MAX_KEPT_POINTS: usize = 4096;

#[derive(Clone)]
pub(super) struct TrimCurve {
    geometry: PcurveGeometry,
    /// The chart lengths in one parameter unit of `geometry`.
    scale: f64,
    points: Rc<RefCell<HashMap<u64, Option<[f64; 2]>>>>,
}

impl From<PcurveGeometry> for TrimCurve {
    fn from(geometry: PcurveGeometry) -> Self {
        Self::scaled(geometry, 1.0)
    }
}

impl TrimCurve {
    pub(super) fn scaled(geometry: PcurveGeometry, scale: f64) -> Self {
        Self {
            geometry,
            scale,
            points: Rc::default(),
        }
    }
}

impl Deref for TrimCurve {
    type Target = PcurveGeometry;

    fn deref(&self) -> &PcurveGeometry {
        &self.geometry
    }
}

impl TrimCurve {
    pub(super) fn is_line(&self) -> bool {
        matches!(self.geometry, PcurveGeometry::Line(_))
    }

    pub(super) fn uv(&self, t: f64) -> Option<[f64; 2]> {
        let evaluate = || {
            let point = eval::decode::pcurve_uv(EvaluationAdmission::Standard, &self.geometry, t)
                .ok()?
                .get();
            Some([point.u, point.v].map(|at| at * self.scale))
        };
        if self.is_line() {
            return evaluate();
        }
        if let Some(&point) = self.points.borrow().get(&t.to_bits()) {
            return point;
        }
        let point = evaluate();
        let mut points = self.points.borrow_mut();
        if points.len() < MAX_KEPT_POINTS {
            points.insert(t.to_bits(), point);
        }
        point
    }

    pub(super) fn release(&self) {
        self.points.take();
    }
}
