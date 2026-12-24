// SPDX-License-Identifier: Apache-2.0
//! The rigid placement that a `_Position` property stores.

use cadmpeg_ir::transform::Transform;

/// The transform whose stored coefficients are three axes and an origin. `None`
/// where they state no proper rigid motion.
pub(super) fn transform_from_stored(coeffs: &[f64; 12]) -> Option<Transform> {
    let transform = Transform::affine([
        [coeffs[0], coeffs[3], coeffs[6], coeffs[9]],
        [coeffs[1], coeffs[4], coeffs[7], coeffs[10]],
        [coeffs[2], coeffs[5], coeffs[8], coeffs[11]],
    ])?;
    transform.is_proper_rigid().then_some(transform)
}

#[cfg(test)]
mod tests;
