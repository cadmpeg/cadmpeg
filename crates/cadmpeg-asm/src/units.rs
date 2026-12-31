// SPDX-License-Identifier: Apache-2.0
//! The length unit of the model space.

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::PositiveLength;

/// Millimetres per ASM model-space length unit (centimetres).
pub const LEN_TO_MM: f64 = cadmpeg_ir::design::units::UnitSymbol::Cm.canonical().0;

pub(crate) fn millimetres(value: [f64; 3]) -> Point3 {
    Point3::new(
        value[0] * LEN_TO_MM,
        value[1] * LEN_TO_MM,
        value[2] * LEN_TO_MM,
    )
}

/// A stored tolerance as a neutral length.
pub(crate) fn tolerance_length(stored: f64) -> Option<PositiveLength> {
    PositiveLength::new(stored * LEN_TO_MM)
}
