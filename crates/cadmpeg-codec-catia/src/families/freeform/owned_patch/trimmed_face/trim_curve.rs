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

/// A curve whose clones share the points of its spline.
#[derive(Clone)]
pub(super) struct TrimCurve {
    geometry: PcurveGeometry,
    points: Rc<RefCell<HashMap<u64, Option<[f64; 2]>>>>,
}

impl From<PcurveGeometry> for TrimCurve {
    fn from(geometry: PcurveGeometry) -> Self {
        Self {
            geometry,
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
    pub(super) fn uv(&self, t: f64) -> Option<[f64; 2]> {
        let evaluate = || {
            let point = eval::decode::pcurve_uv(EvaluationAdmission::Standard, &self.geometry, t)
                .ok()?
                .get();
            Some([point.u, point.v])
        };
        if matches!(self.geometry, PcurveGeometry::Line(_)) {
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

    /// Release the points of the finished fits.
    pub(super) fn release(&self) {
        self.points.take();
    }
}
