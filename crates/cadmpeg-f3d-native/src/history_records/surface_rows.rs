// SPDX-License-Identifier: Apache-2.0
//! Plane, cylinder and cone rows of the faces of one historical state.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::fast_map::FastMap;
use super::keyed_rows::unique_rows;
use super::{
    AsmHistoricalCarrierBinding, AsmHistoricalCone, AsmHistoricalCylinder, AsmHistoricalPlane,
    AsmHistoricalTopology,
};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;
use cadmpeg_ir::topology::Sense;

#[derive(Clone, Copy)]
pub enum Carrier<'a> {
    Plane(&'a AsmHistoricalPlane),
    Cylinder(&'a AsmHistoricalCylinder),
    Cone(&'a AsmHistoricalCone),
}

impl Carrier<'_> {
    pub fn same_surface(self, other: Carrier<'_>, linear: f64, sine: f64) -> Option<Sense> {
        let close = |value: f64| value.abs() <= linear;
        let (sense, distance) = match (self, other) {
            (Carrier::Plane(left), Carrier::Plane(right)) => {
                parallel::planes(left.point_normal()?, right.point_normal()?, sine)?
            }
            (Carrier::Cylinder(left), Carrier::Cylinder(right)) => {
                return parallel::cylinders(
                    (left.axis_line()?, left.radius),
                    (right.axis_line()?, right.radius),
                    linear,
                    sine,
                );
            }
            (Carrier::Cone(left), Carrier::Cone(right)) => {
                let sense = parallel::directions(
                    UnitVector3::normalized(left.axis)?,
                    UnitVector3::normalized(right.axis)?,
                    sine,
                )?;
                if sense != Sense::Forward || (right.half_angle - left.half_angle).abs() > sine {
                    return None;
                }
                (sense, right.apex.vector_from(left.apex).norm())
            }
            _ => return None,
        };
        close(distance).then_some(sense)
    }
}

pub struct StateRows<'a> {
    bindings: FastMap<i64, Option<&'a AsmHistoricalCarrierBinding>>,
    planes: FastMap<i64, Option<&'a AsmHistoricalPlane>>,
    cylinders: FastMap<i64, Option<&'a AsmHistoricalCylinder>>,
    cones: FastMap<i64, Option<&'a AsmHistoricalCone>>,
}

impl<'a> StateRows<'a> {
    pub fn new(topology: &'a AsmHistoricalTopology) -> Self {
        Self {
            bindings: unique_rows(topology.face_surfaces.iter().map(|row| (row.entity, row))),
            planes: unique_rows(topology.surface_planes.iter().map(|row| (row.surface, row))),
            cylinders: unique_rows(
                topology
                    .surface_cylinders
                    .iter()
                    .map(|row| (row.surface, row)),
            ),
            cones: unique_rows(topology.surface_cones.iter().map(|row| (row.surface, row))),
        }
    }

    pub fn surface(&self, face: i64) -> Option<i64> {
        self.bindings
            .get(&face)
            .copied()
            .flatten()
            .map(|binding| binding.carrier)
    }

    pub fn carrier(&self, face: i64) -> Option<Carrier<'a>> {
        self.surface_carrier(self.surface(face)?)
    }

    pub fn surface_carrier(&self, surface: i64) -> Option<Carrier<'a>> {
        match (self.planes.get(&surface), self.cylinders.get(&surface)) {
            (Some(plane), None) => plane.map(Carrier::Plane),
            (None, Some(cylinder)) => cylinder.map(Carrier::Cylinder),
            _ => None,
        }
    }

    pub fn moving_carrier(&self, face: i64) -> Option<Carrier<'a>> {
        if let Some(carrier) = self.carrier(face) {
            return Some(carrier);
        }
        let surface = (*self.bindings.get(&face)?)?.carrier;
        if self.planes.contains_key(&surface) || self.cylinders.contains_key(&surface) {
            return None;
        }
        self.cones.get(&surface)?.map(Carrier::Cone)
    }
}

#[cfg(test)]
mod tests;
