// SPDX-License-Identifier: Apache-2.0
//! Signed start offsets of selected-face Extrude starts.
//!
//! The stored offset of a selected-face start runs along the outward normal
//! of the start face. The neutral offset runs along the travel direction.

use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Length;

use crate::history_records::AsmHistoricalTopology;

/// The offset along `travel` that moves a planar start face onto its plane
/// offset by `stored` along `outward`, when `outward` is not perpendicular to
/// `travel`.
pub(crate) fn along_travel(
    stored: Length,
    outward: Vector3,
    travel: Vector3,
    angular_tolerance: f64,
) -> Option<Length> {
    let cosine = outward.unit()?.dot(travel.unit()?);
    if cosine.abs() <= angular_tolerance {
        return None;
    }
    Length::new(stored.get() / cosine)
}

fn sole<T>(mut rows: impl Iterator<Item = T>) -> Option<T> {
    let row = rows.next()?;
    rows.next().is_none().then_some(row)
}

/// The outward normal of a planar face slot in a historical topology.
pub(super) fn historical_outward(topology: &AsmHistoricalTopology, slot: i64) -> Option<Vector3> {
    if !topology.faces.contains(&slot) {
        return None;
    }
    let surface = sole(
        topology
            .face_surfaces
            .iter()
            .filter(|binding| binding.entity == slot)
            .map(|binding| binding.carrier),
    )?;
    let normal = sole(
        topology
            .surface_planes
            .iter()
            .filter(|plane| plane.surface == surface)
            .map(|plane| plane.normal),
    )?;
    let forward = sole(
        topology
            .face_senses
            .iter()
            .filter(|sense| sense.face == slot)
            .map(|sense| sense.forward),
    )?;
    Some(if forward { normal } else { normal.scale(-1.0) })
}

/// The distance along `travel` at which a start at `stored` from the face
/// `slot` lies.
pub(super) fn along_face(
    topology: &AsmHistoricalTopology,
    slot: i64,
    stored: f64,
    travel: Vector3,
    angular_tolerance: f64,
) -> f64 {
    historical_outward(topology, slot)
        .zip(Length::new(stored))
        .and_then(|(outward, stored)| along_travel(stored, outward, travel, angular_tolerance))
        .map_or(stored, Length::get)
}

#[cfg(test)]
mod tests;
