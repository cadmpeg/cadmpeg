// SPDX-License-Identifier: Apache-2.0
//! Plane, cylinder and cone rows of the faces of one historical state.

use super::topology_rows::unique_rows;
use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCone, AsmHistoricalCylinder, AsmHistoricalPlane,
    AsmHistoricalTopology,
};
use std::collections::HashMap;

type FastMap<K, V> = HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;

#[derive(Clone, Copy)]
pub(crate) enum Carrier<'a> {
    Plane(&'a AsmHistoricalPlane),
    Cylinder(&'a AsmHistoricalCylinder),
    Cone(&'a AsmHistoricalCone),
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
        let surface = (*self.bindings.get(&face)?)?.carrier;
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
