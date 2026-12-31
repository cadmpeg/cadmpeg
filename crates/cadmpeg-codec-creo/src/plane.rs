// SPDX-License-Identifier: Apache-2.0
//! Plane equations, the candidate planes of plane carriers, and the memo that
//! holds the candidates of one scan.

use std::cell::OnceCell;
use std::collections::BTreeMap;

use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::section::plane_plane;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::{parallel, Sense};

use crate::vecmath::unit_direction;

const EPS_PARALLEL_PLANES_SINE: f64 = 1.0e-9;

#[derive(Debug, Clone, Copy)]
pub(crate) struct PlaneEquation {
    pub(crate) origin: [f64; 3],
    pub(crate) normal: [f64; 3],
}

impl PlaneEquation {
    pub(crate) fn of(plane: &PlaneSurface) -> Self {
        Self {
            origin: plane.origin().get().into(),
            normal: (*plane.frame().axis().as_raw()).into(),
        }
    }

    pub(crate) fn directed(self) -> Option<(Point3, UnitVector3)> {
        Some((Point3::from(self.origin), unit_direction(self.normal)?))
    }

    /// [`parallel::planes`] of the two equations.
    pub(crate) fn parallel_to(self, other: Self, sine: f64) -> Option<(Sense, f64)> {
        parallel::planes(self.directed()?, other.directed()?, sine)
    }

    pub(crate) fn line_with(self, other: Self) -> Option<LineCurve> {
        plane_plane(
            self.directed()?,
            other.directed()?,
            EPS_PARALLEL_PLANES_SINE,
        )
    }
}

#[derive(Clone, Copy)]
pub(crate) struct PlaneCandidate {
    pub(crate) equation: PlaneEquation,
    pub(crate) chart: Option<PlaneChart>,
    pub(crate) offset: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct PlaneChart {
    pub(crate) origin: [f64; 3],
    pub(crate) normal: [f64; 3],
    pub(crate) u_axis: [f64; 3],
}

pub(crate) type PlaneCandidateSet = (
    BTreeMap<u32, Vec<PlaneCandidate>>,
    std::collections::BTreeSet<u32>,
);

#[derive(Default)]
pub(crate) struct PlaneCandidateMemo(pub(crate) Option<OnceCell<PlaneCandidateSet>>);

impl PlaneCandidateMemo {
    pub(crate) fn on() -> Self {
        Self(Some(OnceCell::new()))
    }
}
