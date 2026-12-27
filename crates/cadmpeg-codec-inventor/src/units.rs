// SPDX-License-Identifier: Apache-2.0
//! The centimetre length unit and geometric tolerance policy of the stored model.

pub(crate) const MM_PER_CM: f64 = 10.0;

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
