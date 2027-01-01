// SPDX-License-Identifier: Apache-2.0
//! The metre length unit of the stored model.

use cadmpeg_ir::scalar::PositiveLength;

pub(crate) const MM_PER_M: f64 = cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get();

/// A positive length stored in metres, in millimetres.
pub(crate) fn positive_mm(metres: f64, what: &str) -> Result<PositiveLength, String> {
    PositiveLength::new(metres * MM_PER_M)
        .ok_or_else(|| format!("the {what} {metres} is not a positive length"))
}
