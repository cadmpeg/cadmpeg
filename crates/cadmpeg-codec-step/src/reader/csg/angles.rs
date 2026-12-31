// SPDX-License-Identifier: Apache-2.0
//! Plane-angle values of CSG items, read against the turn of their unit.

use std::f64::consts::TAU;

use super::super::geometry::GeometryData;

pub(in crate::reader) const FULL_TURN_RELATIVE_TOLERANCE: f64 = 1.0e-9;

/// Whether `value` is within [`FULL_TURN_RELATIVE_TOLERANCE`] of one `turn`.
pub(in crate::reader) fn near_turn(value: f64, turn: f64) -> bool {
    (value - turn).abs() <= FULL_TURN_RELATIVE_TOLERANCE * turn
}

pub(super) struct AngleUnits<'a> {
    geometry: &'a GeometryData,
}

impl<'a> AngleUnits<'a> {
    pub(super) fn new(geometry: &'a GeometryData) -> Self {
        Self { geometry }
    }

    fn units_per_turn(&self, record: u64) -> f64 {
        TAU / self.geometry.units.angle([record]).get()
    }

    pub(super) fn radians(&self, record: u64, value: f64) -> f64 {
        value * self.geometry.units.angle([record]).get()
    }

    pub(super) fn sweep(&self, record: u64, value: f64) -> Option<f64> {
        let turn = self.units_per_turn(record);
        if near_turn(value, turn) {
            return Some(TAU);
        }
        (value < turn).then(|| self.radians(record, value))
    }
}
