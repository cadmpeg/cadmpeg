// SPDX-License-Identifier: Apache-2.0
//! Numbers as the records store them: f64 values, lengths in metres.

use cadmpeg_core::decode::View;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::FinitePoint3;

/// The millimetres in a stored metre.
pub(crate) const NATIVE_TO_IR: f64 = 1000.0;
/// The factor from the millimetres of the model to stored metres.
pub(crate) const IR_TO_NATIVE: f64 = 0.001;

pub(crate) fn finite_f64(bytes: &[u8], at: usize) -> Option<f64> {
    View::f64_le_at(bytes, at).filter(|value| value.is_finite())
}

/// The three finite numbers at `at`.
pub(crate) fn triple(bytes: &[u8], at: usize) -> Option<[f64; 3]> {
    let value = |index: usize| finite_f64(bytes, at.checked_add(8 * index)?);
    Some([value(0)?, value(1)?, value(2)?])
}

pub(crate) fn vector(bytes: &[u8], at: usize) -> Option<Vector3> {
    triple(bytes, at).map(Vector3::from)
}

/// The point at `at`, in millimetres.
pub(crate) fn point(bytes: &[u8], at: usize) -> Option<Point3> {
    millimetres(triple(bytes, at)?).map(FinitePoint3::get)
}

/// The point that `metres` states, in millimetres.
pub(crate) fn millimetres(metres: [f64; 3]) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::from(metres.map(|value| value * NATIVE_TO_IR)))
}
