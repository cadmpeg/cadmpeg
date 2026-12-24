// SPDX-License-Identifier: Apache-2.0
//! Signed offsets from the start face and the target face of an Extrude.
//!
//! The stored offset runs along the outward normal of the face. The neutral
//! offset runs along the travel direction.

use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Length;

use crate::history_records::AsmHistoricalTopology;

/// The offset along `travel` that moves a planar face onto its plane offset
/// by `stored` along `outward`, when `outward` is not perpendicular to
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

/// The distance along `travel` at which an end at `stored` from the face
/// `slot` lies. A face without a sense keeps the stored sign.
pub(super) fn along_face(
    topology: &AsmHistoricalTopology,
    slot: i64,
    stored: f64,
    travel: Vector3,
    angular_tolerance: f64,
) -> f64 {
    topology
        .outward_normal(slot)
        .zip(Length::new(stored))
        .and_then(|(outward, stored)| along_travel(stored, outward, travel, angular_tolerance))
        .map_or(stored, Length::get)
}

#[cfg(test)]
mod tests;
