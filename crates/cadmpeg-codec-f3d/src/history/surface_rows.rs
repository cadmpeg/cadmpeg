// SPDX-License-Identifier: Apache-2.0
//! Plane, cylinder and cone rows of the faces of one historical state.

use super::topology_rows::unique_rows;
use crate::history_records::fast_map::FastMap;
use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCone, AsmHistoricalCylinder, AsmHistoricalPlane,
    AsmHistoricalTopology,
};
use cadmpeg_ir::geometry::parallel;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::units::UnitVector3;

#[derive(Clone, Copy)]
pub(crate) enum Carrier<'a> {
    Plane(&'a AsmHistoricalPlane),
    Cylinder(&'a AsmHistoricalCylinder),
    Cone(&'a AsmHistoricalCone),
}

impl Carrier<'_> {
    /// The sense of the direction of `other` against that of this row, where
    /// both state one surface: planes and lines closer than `linear`
    /// millimetres, sizes that differ by no more than `linear`, and directions
    /// whose angle has a sine of at most `sine`. A cone keeps the direction in
    /// which it opens.
    pub(crate) fn same_surface(self, other: Carrier<'_>, linear: f64, sine: f64) -> Option<Sense> {
        let close = |value: f64| value.abs() <= linear;
        let (sense, distance) = match (self, other) {
            (Carrier::Plane(left), Carrier::Plane(right)) => {
                parallel::planes(left.point_normal()?, right.point_normal()?, sine)?
            }
            (Carrier::Cylinder(left), Carrier::Cylinder(right)) => {
                if !close(right.radius - left.radius) {
                    return None;
                }
                parallel::lines(left.axis_line()?, right.axis_line()?, sine)?
            }
            (Carrier::Cone(left), Carrier::Cone(right)) => {
                let sense = parallel::directions(
                    UnitVector3::normalized(left.axis)?,
                    UnitVector3::normalized(right.axis)?,
                    sine,
                )?;
                if sense != Sense::Forward || !close(right.half_angle - left.half_angle) {
                    return None;
                }
                (sense, right.apex.vector_from(left.apex).norm())
            }
            _ => return None,
        };
        close(distance).then_some(sense)
    }
}

/// The face bindings and the plane, cylinder and cone rows of one state.
pub(crate) struct StateRows<'a> {
    bindings: FastMap<i64, Option<&'a AsmHistoricalCarrierBinding>>,
    planes: FastMap<i64, Option<&'a AsmHistoricalPlane>>,
    cylinders: FastMap<i64, Option<&'a AsmHistoricalCylinder>>,
    cones: FastMap<i64, Option<&'a AsmHistoricalCone>>,
}

impl<'a> StateRows<'a> {
    pub(crate) fn new(topology: &'a AsmHistoricalTopology) -> Self {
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

    pub(crate) fn surface(&self, face: i64) -> Option<i64> {
        self.bindings
            .get(&face)
            .copied()
            .flatten()
            .map(|binding| binding.carrier)
    }

    /// The one plane or cylinder row of a face's surface.
    pub(crate) fn carrier(&self, face: i64) -> Option<Carrier<'a>> {
        self.surface_carrier(self.surface(face)?)
    }

    /// The one plane or cylinder row of a surface.
    pub(crate) fn surface_carrier(&self, surface: i64) -> Option<Carrier<'a>> {
        match (self.planes.get(&surface), self.cylinders.get(&surface)) {
            (Some(plane), None) => plane.map(Carrier::Plane),
            (None, Some(cylinder)) => cylinder.map(Carrier::Cylinder),
            _ => None,
        }
    }

    /// The one plane, cylinder or cone row of a face's surface.
    pub(crate) fn moving_carrier(&self, face: i64) -> Option<Carrier<'a>> {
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
