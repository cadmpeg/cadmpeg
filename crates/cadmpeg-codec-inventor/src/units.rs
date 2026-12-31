// SPDX-License-Identifier: Apache-2.0
//! The centimetre length unit and geometric tolerance policy of the stored model.

use cadmpeg_ir::math::Point3;

pub(crate) const MM_PER_CM: f64 = cadmpeg_ir::design::units::UnitSymbol::Cm.canonical().0;
/// The point in millimetres of stored centimetre coordinates.
pub(crate) fn point_mm(stored: &[impl Copy + Into<f64>; 3]) -> Point3 {
    let [x, y, z] = stored.map(|value| value.into() * MM_PER_CM);
    Point3::new(x, y, z)
}

/// Tight agreement for stored orthonormal frames and unit directions.
pub(crate) const EPS_FRAME_TIGHT: f64 = 1.0e-10;
/// Exact agreement for stored unit values, axes, ratios, and parameter ranges.
pub(crate) const EPS_EXACT: f64 = 1.0e-9;
/// Coarse direction, frame, tangent, or millimetre offset agreement.
pub(crate) const EPS_COARSE: f64 = 1.0e-6;
/// Point-agreement tolerance in Inventor internal centimetres (`1e-5 mm`).
pub(crate) const EPS_POINT_CM: f64 = 1.0e-6;
/// Point-agreement tolerance in millimetres (`1e-6 cm`).
pub(crate) const EPS_POINT_MM: f64 = 1.0e-5;
